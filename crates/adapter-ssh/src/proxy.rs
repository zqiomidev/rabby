//! Proxy transports for the first SSH hop: `proxy_command` child process,
//! SOCKS5 (no authentication) and HTTP CONNECT tunnels.
//!
//! All helpers are generic over `AsyncRead + AsyncWrite` so the protocol
//! handshakes can be exercised against local `TcpListener` mocks.

use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr},
    pin::Pin,
    process::Stdio,
    task::{Context, Poll},
};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    process::{Child, ChildStdin, ChildStdout, Command},
};

/// Maximum HTTP CONNECT response header size accepted from a proxy.
const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;

/// Bidirectional stream backed by a spawned proxy command's stdin/stdout.
///
/// The child is killed on drop (including when the connection setup times out).
pub struct ProxyCommandStream {
    stdin: ChildStdin,
    stdout: ChildStdout,
    child: Child,
}

impl ProxyCommandStream {
    /// Spawn `command` through the platform shell (`sh -c` on Unix,
    /// `cmd.exe /C` on Windows) with piped stdin/stdout; stderr is discarded.
    pub fn spawn(command: &str) -> io::Result<Self> {
        let mut cmd = proxy_command(command);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::Other, "proxy command stdin pipe unavailable")
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            io::Error::new(io::ErrorKind::Other, "proxy command stdout pipe unavailable")
        })?;
        Ok(Self {
            stdin,
            stdout,
            child,
        })
    }
}

#[cfg(windows)]
fn proxy_command(command: &str) -> Command {
    let shell = std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into());
    let mut cmd = Command::new(shell);
    cmd.arg("/C").arg(command);
    cmd
}

#[cfg(not(windows))]
fn proxy_command(command: &str) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command);
    cmd
}

impl AsyncRead for ProxyCommandStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for ProxyCommandStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().stdin).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stdin).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stdin).poll_shutdown(cx)
    }
}

impl Drop for ProxyCommandStream {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Perform a SOCKS5 no-authentication CONNECT handshake for `host:port`.
///
/// Supports IPv4, IPv6 and domain-name destinations. Any non-zero reply code,
/// wrong protocol version or unsupported auth method is reported as an error.
pub async fn socks5_handshake<S>(stream: &mut S, host: &str, port: u16) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // Greeting: version 5, one method, no authentication (0x00).
    stream
        .write_all(&[0x05, 0x01, 0x00])
        .await
        .map_err(|e| format!("SOCKS5 greeting write failed: {e}"))?;
    stream
        .flush()
        .await
        .map_err(|e| format!("SOCKS5 greeting flush failed: {e}"))?;

    let mut greeting_reply = [0u8; 2];
    stream
        .read_exact(&mut greeting_reply)
        .await
        .map_err(|e| format!("SOCKS5 greeting read failed: {e}"))?;
    if greeting_reply[0] != 0x05 {
        return Err(format!(
            "SOCKS5 proxy replied with unsupported version {}",
            greeting_reply[0]
        ));
    }
    match greeting_reply[1] {
        0x00 => {}
        0xFF => {
            return Err("SOCKS5 proxy rejected the no-authentication method".into());
        }
        other => {
            return Err(format!(
                "SOCKS5 proxy selected unsupported authentication method {other:#04x}"
            ));
        }
    }

    let mut request = Vec::with_capacity(7 + host.len());
    request.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        request.push(0x01);
        request.extend_from_slice(&v4.octets());
    } else if let Ok(v6) = host.parse::<Ipv6Addr>() {
        request.push(0x04);
        request.extend_from_slice(&v6.octets());
    } else {
        let bytes = host.as_bytes();
        if bytes.is_empty() || bytes.len() > 255 {
            return Err(format!(
                "SOCKS5 destination host '{host}' must be 1..=255 bytes"
            ));
        }
        request.push(0x03);
        request.push(bytes.len() as u8);
        request.extend_from_slice(bytes);
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream
        .write_all(&request)
        .await
        .map_err(|e| format!("SOCKS5 CONNECT request write failed: {e}"))?;
    stream
        .flush()
        .await
        .map_err(|e| format!("SOCKS5 CONNECT request flush failed: {e}"))?;

    let mut reply = [0u8; 4];
    stream
        .read_exact(&mut reply)
        .await
        .map_err(|e| format!("SOCKS5 CONNECT reply read failed: {e}"))?;
    if reply[0] != 0x05 {
        return Err(format!(
            "SOCKS5 proxy replied with unsupported version {}",
            reply[0]
        ));
    }
    if reply[1] != 0x00 {
        return Err(format!(
            "SOCKS5 CONNECT to {host}:{port} failed: {}",
            socks5_reply_error(reply[1])
        ));
    }
    let bound_addr_len = match reply[3] {
        0x01 => 4usize,
        0x04 => 16usize,
        0x03 => {
            let mut len = [0u8; 1];
            stream
                .read_exact(&mut len)
                .await
                .map_err(|e| format!("SOCKS5 CONNECT reply address read failed: {e}"))?;
            usize::from(len[0])
        }
        other => {
            return Err(format!(
                "SOCKS5 proxy replied with unsupported address type {other:#04x}"
            ));
        }
    };
    let mut skip = vec![0u8; bound_addr_len + 2];
    stream
        .read_exact(&mut skip)
        .await
        .map_err(|e| format!("SOCKS5 CONNECT reply trailer read failed: {e}"))?;
    Ok(())
}

fn socks5_reply_error(code: u8) -> String {
    let reason = match code {
        0x01 => "general SOCKS server failure",
        0x02 => "connection not allowed by ruleset",
        0x03 => "network unreachable",
        0x04 => "host unreachable",
        0x05 => "connection refused",
        0x06 => "TTL expired",
        0x07 => "command not supported",
        0x08 => "address type not supported",
        _ => "unknown error",
    };
    format!("{reason} (code {code:#04x})")
}

/// Send `CONNECT host:port HTTP/1.1` and require a 2xx response status.
///
/// The response is read one byte at a time up to `\r\n\r\n` so no bytes after
/// the header (for example an SSH banner sent immediately) are consumed.
pub async fn http_connect_handshake<S>(stream: &mut S, host: &str, port: u16) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let authority = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let request = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|e| format!("HTTP proxy CONNECT request write failed: {e}"))?;
    stream
        .flush()
        .await
        .map_err(|e| format!("HTTP proxy CONNECT request flush failed: {e}"))?;

    let mut response = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte).await.map_err(|e| {
            format!("HTTP proxy closed the connection before completing the CONNECT response: {e}")
        })?;
        response.push(byte[0]);
        if response.len() >= 4 && response.ends_with(b"\r\n\r\n") {
            break;
        }
        if response.len() >= MAX_HTTP_HEADER_BYTES {
            return Err(format!(
                "HTTP proxy response headers exceeded {MAX_HTTP_HEADER_BYTES} bytes"
            ));
        }
    }
    let text = String::from_utf8_lossy(&response);
    let status_line = text.lines().next().unwrap_or("").trim_end_matches('\r');
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    let code = parts.next().and_then(|code| code.parse::<u16>().ok());
    if !version.starts_with("HTTP/1.") {
        return Err(format!("HTTP proxy returned an invalid status line: {status_line}"));
    }
    match code {
        Some(code) if (200..300).contains(&code) => Ok(()),
        Some(code) => Err(format!(
            "HTTP proxy CONNECT to {authority} failed with status {code}"
        )),
        None => Err(format!("HTTP proxy returned an invalid status line: {status_line}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::AsyncWriteExt,
        net::{TcpListener, TcpStream},
    };

    #[tokio::test]
    async fn socks5_no_auth_handshake_succeeds_for_domain_ipv4_and_ipv6() {
        let cases = [
            ("example.com", 22u16, 0x03u8),
            ("127.0.0.1", 2200, 0x01),
            ("::1", 2222, 0x04),
        ];
        for (host, port, expected_atyp) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut greeting = [0u8; 3];
                socket.read_exact(&mut greeting).await.unwrap();
                assert_eq!(greeting, [0x05, 0x01, 0x00]);
                socket.write_all(&[0x05, 0x00]).await.unwrap();

                let mut head = [0u8; 4];
                socket.read_exact(&mut head).await.unwrap();
                assert_eq!(&head[..3], &[0x05, 0x01, 0x00]);
                assert_eq!(head[3], expected_atyp);
                let addr_len = match head[3] {
                    0x01 => 4,
                    0x04 => 16,
                    _ => {
                        let mut len = [0u8; 1];
                        socket.read_exact(&mut len).await.unwrap();
                        usize::from(len[0])
                    }
                };
                let mut rest = vec![0u8; addr_len + 2];
                socket.read_exact(&mut rest).await.unwrap();
                let got_port = u16::from_be_bytes([rest[addr_len], rest[addr_len + 1]]);
                assert_eq!(got_port, port);
                if expected_atyp == 0x03 {
                    assert_eq!(&rest[..addr_len], host.as_bytes());
                }
                // Success reply with a dummy IPv4 bound address.
                socket
                    .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0x04, 0x38])
                    .await
                    .unwrap();
            });

            let mut stream = TcpStream::connect(addr).await.unwrap();
            socks5_handshake(&mut stream, host, port).await.unwrap();
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn socks5_handshake_reports_auth_and_reply_failures() {
        // Proxy selects username/password auth -> explicit error.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut greeting = [0u8; 3];
            socket.read_exact(&mut greeting).await.unwrap();
            socket.write_all(&[0x05, 0x02]).await.unwrap();
        });
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let err = socks5_handshake(&mut stream, "example.com", 22).await.unwrap_err();
        assert!(err.contains("authentication"), "{err}");
        server.await.unwrap();

        // CONNECT reply code 5 (connection refused).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut greeting = [0u8; 3];
            socket.read_exact(&mut greeting).await.unwrap();
            socket.write_all(&[0x05, 0x00]).await.unwrap();
            // CONNECT request for IPv4 127.0.0.1:22 (4 header + 4 addr + 2 port).
            let mut req = [0u8; 10];
            socket.read_exact(&mut req).await.unwrap();
            socket
                .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
        });
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let err = socks5_handshake(&mut stream, "127.0.0.1", 22).await.unwrap_err();
        assert!(err.contains("connection refused"), "{err}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn http_connect_accepts_2xx_and_rejects_non_2xx() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                socket.read_exact(&mut byte).await.unwrap();
                buf.push(byte[0]);
                if buf.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let text = String::from_utf8(buf).unwrap();
            assert!(text.starts_with("CONNECT example.com:22 HTTP/1.1\r\n"), "{text}");
            assert!(text.contains("\r\nHost: example.com:22\r\n"), "{text}");
            socket
                .write_all(b"HTTP/1.1 200 Connection Established\r\nProxy-Agent: mock\r\n\r\n")
                .await
                .unwrap();
        });
        let mut stream = TcpStream::connect(addr).await.unwrap();
        http_connect_handshake(&mut stream, "example.com", 22)
            .await
            .unwrap();
        server.await.unwrap();

        // Non-2xx status is rejected with the status code in the message.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                socket.read_exact(&mut byte).await.unwrap();
                buf.push(byte[0]);
                if buf.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            socket
                .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .await
                .unwrap();
        });
        let mut stream = TcpStream::connect(addr).await.unwrap();
        let err = http_connect_handshake(&mut stream, "example.com", 22)
            .await
            .unwrap_err();
        assert!(err.contains("407"), "{err}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn http_connect_brackets_ipv6_authority_and_leaves_trailing_data() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                socket.read_exact(&mut byte).await.unwrap();
                buf.push(byte[0]);
                if buf.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            let text = String::from_utf8(buf).unwrap();
            assert!(
                text.starts_with("CONNECT [::1]:2222 HTTP/1.1\r\n"),
                "{text}"
            );
            // Trailing bytes after headers must stay in the stream for SSH.
            socket
                .write_all(b"HTTP/1.1 200 OK\r\n\r\nSSH-2.0-test\r\n")
                .await
                .unwrap();
        });
        let mut stream = TcpStream::connect(addr).await.unwrap();
        http_connect_handshake(&mut stream, "::1", 2222)
            .await
            .unwrap();
        let mut trailing = [0u8; 12];
        stream.read_exact(&mut trailing).await.unwrap();
        assert_eq!(&trailing, b"SSH-2.0-test");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn proxy_command_stream_pipes_stdout_and_stdin() {
        #[cfg(unix)]
        let command = "cat";
        #[cfg(windows)]
        let command = "more";

        let mut stream = ProxyCommandStream::spawn(command).unwrap();
        stream.write_all(b"ping-through-proxy\n").await.unwrap();
        stream.flush().await.unwrap();
        stream.shutdown().await.unwrap();

        let mut buf = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut buf),
        )
        .await
        .unwrap()
        .unwrap();
        let text = String::from_utf8_lossy(&buf);
        assert!(text.contains("ping-through-proxy"), "{text:?}");
        drop(stream);
    }

    #[tokio::test]
    async fn proxy_command_stream_reads_command_output() {
        #[cfg(windows)]
        let command = "echo proxy-ok";
        #[cfg(not(windows))]
        let command = "printf proxy-ok";

        let mut stream = ProxyCommandStream::spawn(command).unwrap();
        let mut buf = Vec::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut buf),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']),
            "proxy-ok"
        );
    }
}
