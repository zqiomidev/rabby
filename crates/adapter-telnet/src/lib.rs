//! Telnet terminal adapter on Tokio TCP (docs/05 §8).
//!
//! The `telnet` crate is small, synchronous and blocking, which does not fit
//! the async `TerminalIo` contract (timeouts, cancellation, NAWS resize). Per
//! docs/05 §8.3 this adapter uses a controlled subset on Tokio TCP: a pure
//! [`codec::TelnetCodec`] handles IAC parsing, WILL/WONT/DO/DONT negotiation,
//! NAWS/TTYPE subnegotiation, NVT line endings and 0xFF escaping, while a
//! background task owns the socket halves and forwards application data into
//! a cancel-safe channel.

mod config;
pub mod codec;

use std::io;

use async_trait::async_trait;
use rabby_session::{TerminalIo, TransportStatus};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{
        tcp::{OwnedReadHalf, OwnedWriteHalf},
        TcpStream,
    },
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

pub use codec::{
    TelnetCodec, TelnetOutput, DONT, DO, IAC, OPT_BINARY, OPT_ECHO, OPT_NAWS, OPT_SGA, OPT_TTYPE,
    SB, SE, TTYPE_IS, TTYPE_SEND, WILL, WONT,
};
pub use config::{
    TelnetEncoding, TelnetSpawnSpec, DEFAULT_CONNECT_TIMEOUT_SECONDS, DEFAULT_ENCODING,
    DEFAULT_TERMINAL_TYPE, DEFAULT_TELNET_PORT,
};

/// Errors produced while preparing, connecting or starting a Telnet session.
#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("Profile has no telnet connection")]
    NotTelnet,
    #[error("invalid telnet configuration: {0}")]
    Config(String),
    #[error("telnet connection to {host}:{port} failed: {detail}")]
    Connect {
        host: String,
        port: u16,
        detail: String,
    },
    #[error("telnet session setup failed: {0}")]
    SessionSetup(String),
    #[error("telnet I/O error: {0}")]
    Io(#[from] io::Error),
}

impl AdapterError {
    /// Stable RPC error code surfaced by `apps/core` (`session.open`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotTelnet | Self::Config(_) => "telnet_config_error",
            Self::Connect { .. } => "telnet_connect_failed",
            Self::SessionSetup(_) => "telnet_session_failed",
            Self::Io(_) => "telnet_io_error",
        }
    }
}

enum TelnetCommand {
    Input {
        data: Vec<u8>,
        ack: oneshot::Sender<io::Result<()>>,
    },
    Resize {
        cols: u16,
        rows: u16,
        ack: oneshot::Sender<io::Result<()>>,
    },
    Close {
        ack: oneshot::Sender<()>,
    },
}

/// Telnet adapter implementing [`TerminalIo`].
pub struct TelnetAdapter {
    cmd_tx: mpsc::Sender<TelnetCommand>,
    read_rx: mpsc::UnboundedReceiver<io::Result<Vec<u8>>>,
    reader_task: JoinHandle<()>,
    closed: bool,
    status: TransportStatus,
}

impl TelnetAdapter {
    /// Connect to the Telnet server with the configured timeout and start
    /// option negotiation.
    pub async fn connect(spec: &TelnetSpawnSpec) -> Result<Self, AdapterError> {
        let timeout = spec.connect_timeout;
        let stream = match tokio::time::timeout(
            timeout,
            TcpStream::connect((spec.host.as_str(), spec.port)),
        )
        .await
        {
            Ok(Ok(stream)) => stream,
            Ok(Err(e)) => {
                return Err(AdapterError::Connect {
                    host: spec.host.clone(),
                    port: spec.port,
                    detail: e.to_string(),
                })
            }
            Err(_) => {
                return Err(AdapterError::Connect {
                    host: spec.host.clone(),
                    port: spec.port,
                    detail: format!("timed out after {}s", timeout.as_secs()),
                })
            }
        };
        let _ = stream.set_nodelay(true);
        let (read_half, mut write_half) = stream.into_split();
        let mut codec = TelnetCodec::new(spec.cols, spec.rows, spec.terminal_type.clone());
        if !spec.naws {
            codec.set_naws_enabled(false);
        }
        let initial = codec.initial_wire();
        if !initial.is_empty() {
            write_half.write_all(&initial).await.map_err(|e| {
                AdapterError::SessionSetup(format!(
                    "sending initial telnet negotiation failed: {e}"
                ))
            })?;
            write_half.flush().await.map_err(|e| {
                AdapterError::SessionSetup(format!(
                    "sending initial telnet negotiation failed: {e}"
                ))
            })?;
        }

        let (read_tx, read_rx) = mpsc::unbounded_channel::<io::Result<Vec<u8>>>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<TelnetCommand>(64);
        let reader_task = tokio::spawn(run_connection(read_half, write_half, codec, read_tx, cmd_rx));

        Ok(Self {
            cmd_tx,
            read_rx,
            reader_task,
            closed: false,
            status: TransportStatus::Connected,
        })
    }

    /// Whether the writer task is still reachable.
    pub fn is_connected(&self) -> bool {
        !self.closed && !self.reader_task.is_finished()
    }
}

/// Background task owning the socket halves and the codec state machine.
async fn run_connection(
    mut read_half: OwnedReadHalf,
    mut write_half: OwnedWriteHalf,
    mut codec: TelnetCodec,
    read_tx: mpsc::UnboundedSender<io::Result<Vec<u8>>>,
    mut cmd_rx: mpsc::Receiver<TelnetCommand>,
) {
    let mut buf = vec![0u8; 4096];
    loop {
        tokio::select! {
            read = read_half.read(&mut buf) => {
                match read {
                    Ok(0) => break, // server closed the connection
                    Ok(n) => {
                        let out = codec.feed(&buf[..n]);
                        if !out.wire.is_empty() {
                            if let Err(e) = write_half.write_all(&out.wire).await {
                                let _ = read_tx.send(Err(io::Error::other(format!(
                                    "telnet negotiation write failed: {e}"
                                ))));
                                break;
                            }
                        }
                        if !out.data.is_empty() && read_tx.send(Ok(out.data)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = read_tx.send(Err(e));
                        break;
                    }
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(TelnetCommand::Input { data, ack }) => {
                        let bytes = codec.encode_outgoing(&data);
                        let result = async {
                            if !bytes.is_empty() {
                                write_half.write_all(&bytes).await?;
                            }
                            write_half.flush().await
                        }
                        .await;
                        let failed = result.is_err();
                        let _ = ack.send(result);
                        if failed {
                            break;
                        }
                    }
                    Some(TelnetCommand::Resize { cols, rows, ack }) => {
                        let wire = codec.resize(cols, rows);
                        let result = async {
                            if !wire.is_empty() {
                                write_half.write_all(&wire).await?;
                                write_half.flush().await?;
                            }
                            Ok(())
                        }
                        .await;
                        let failed = result.is_err();
                        let _ = ack.send(result);
                        if failed {
                            break;
                        }
                    }
                    Some(TelnetCommand::Close { ack }) => {
                        let _ = write_half.shutdown().await;
                        let _ = ack.send(());
                        break;
                    }
                    None => break,
                }
            }
        }
    }
}

#[async_trait]
impl TerminalIo for TelnetAdapter {
    async fn read_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        match self.read_rx.recv().await {
            Some(Ok(chunk)) => Ok(Some(chunk)),
            Some(Err(e)) => {
                if !self.closed {
                    self.status = TransportStatus::Failed;
                }
                Err(e)
            }
            None => {
                if !self.closed {
                    self.status = TransportStatus::Closed;
                }
                Ok(None)
            }
        }
    }

    async fn write_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "telnet connection is closed",
            ));
        }
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .cmd_tx
            .send(TelnetCommand::Input {
                data: data.to_vec(),
                ack: ack_tx,
            })
            .await
            .is_err()
        {
            self.status = TransportStatus::Failed;
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "telnet connection is closed",
            ));
        }
        match ack_rx.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => {
                self.status = TransportStatus::Failed;
                Err(e)
            }
            Err(_) => {
                self.status = TransportStatus::Failed;
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "telnet writer stopped",
                ))
            }
        }
    }

    async fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        _pixel_width: u16,
        _pixel_height: u16,
    ) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        let (ack_tx, ack_rx) = oneshot::channel();
        if self
            .cmd_tx
            .send(TelnetCommand::Resize {
                cols,
                rows,
                ack: ack_tx,
            })
            .await
            .is_err()
        {
            // Connection already gone; resize is best effort.
            return Ok(());
        }
        match ack_rx.await {
            Ok(Ok(())) | Err(_) => Ok(()),
            Ok(Err(e)) => {
                self.status = TransportStatus::Failed;
                Err(e)
            }
        }
    }

    async fn close(&mut self) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.status = TransportStatus::Closed;
        let (ack_tx, ack_rx) = oneshot::channel();
        if self.cmd_tx.send(TelnetCommand::Close { ack: ack_tx }).await.is_ok() {
            let _ = ack_rx.await;
        }
        self.reader_task.abort();
        Ok(())
    }

    fn status(&self) -> TransportStatus {
        self.status
    }
}

impl Drop for TelnetAdapter {
    fn drop(&mut self) {
        // Aborting the task drops both socket halves and closes the TCP stream.
        self.reader_task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::Profile;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn telnet_profile(port: u16, timeout: u32) -> Profile {
        let yaml = format!(
            "schema_version: 1\nid: telnet-it\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: {timeout}\n"
        );
        let parsed = rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "telnet-it.yaml").unwrap();
        rabby_profile::from_value(parsed.value).unwrap()
    }

    fn spec(port: u16, timeout: u32) -> TelnetSpawnSpec {
        TelnetSpawnSpec::from_profile(&telnet_profile(port, timeout), 80, 24).unwrap()
    }

    async fn read_until(adapter: &mut TelnetAdapter, needle: &[u8]) -> Vec<u8> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut out = Vec::new();
        while !out.windows(needle.len()).any(|w| w == needle) {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for {:?}; collected {:?}",
                String::from_utf8_lossy(needle),
                String::from_utf8_lossy(&out)
            );
            match tokio::time::timeout(remaining, adapter.read_bytes()).await {
                Ok(Ok(Some(chunk))) => out.extend_from_slice(&chunk),
                Ok(Ok(None)) => panic!(
                    "unexpected EOF; collected {:?}",
                    String::from_utf8_lossy(&out)
                ),
                Ok(Err(e)) => panic!("read error: {e}"),
                Err(_) => panic!(
                    "timed out waiting for {:?}; collected {:?}",
                    String::from_utf8_lossy(needle),
                    String::from_utf8_lossy(&out)
                ),
            }
        }
        out
    }

    async fn wait_until(mut cond: impl FnMut() -> bool, what: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !cond() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn error_codes_are_stable() {
        assert_eq!(AdapterError::NotTelnet.code(), "telnet_config_error");
        assert_eq!(AdapterError::Config("x".into()).code(), "telnet_config_error");
        assert_eq!(
            AdapterError::Connect {
                host: "h".into(),
                port: 23,
                detail: "d".into()
            }
            .code(),
            "telnet_connect_failed"
        );
        assert_eq!(
            AdapterError::SessionSetup("x".into()).code(),
            "telnet_session_failed"
        );
        assert_eq!(
            AdapterError::Io(io::Error::other("x")).code(),
            "telnet_io_error"
        );
    }

    #[tokio::test]
    async fn local_server_negotiation_output_input_resize_close() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::<u8>::new()));
        let srv_received = Arc::clone(&received);
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            // Negotiation mixed with application data: the client must filter
            // the IAC bytes and reply DO ECHO / NAWS.
            let banner = [IAC, WILL, OPT_ECHO, b'h', b'i', b'\r', b'\n', IAC, DO, OPT_NAWS];
            socket.write_all(&banner).await.unwrap();
            let mut buf = [0u8; 512];
            let mut pong_sent = false;
            loop {
                match socket.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let got_ping = {
                            let mut guard = srv_received.lock().unwrap();
                            guard.extend_from_slice(&buf[..n]);
                            contains(&guard, b"ping\r\n")
                        };
                        if got_ping && !pong_sent {
                            pong_sent = true;
                            let _ = socket.write_all(b"pong\r\n").await;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let mut adapter = TelnetAdapter::connect(&spec(port, 5)).await.unwrap();
        assert_eq!(adapter.status(), TransportStatus::Connected);
        assert!(adapter.is_connected());

        // Incoming data has telnet control bytes filtered out.
        let out = read_until(&mut adapter, b"hi\r\n").await;
        assert_eq!(out, b"hi\r\n");

        // Initial WILL NAWS and negotiation replies reached the server.
        wait_until(
            || received.lock().unwrap().windows(3).any(|w| w == [IAC, WILL, OPT_NAWS]),
            "initial WILL NAWS",
        )
        .await;
        wait_until(
            || contains(&received.lock().unwrap(), &[IAC, DO, OPT_ECHO]),
            "DO ECHO reply",
        )
        .await;
        // DO NAWS was answered with the current 80x24 size.
        wait_until(
            || {
                contains(
                    &received.lock().unwrap(),
                    &[IAC, SB, OPT_NAWS, 0x00, 0x50, 0x00, 0x18, IAC, SE],
                )
            },
            "NAWS 80x24",
        )
        .await;

        // Input goes out with strict NVT line endings (bare LF -> CRLF) and
        // triggers pong.
        adapter.write_bytes(b"ping\n").await.unwrap();
        wait_until(
            || contains(&received.lock().unwrap(), b"ping\r\n"),
            "server received input",
        )
        .await;
        let out = read_until(&mut adapter, b"pong\r\n").await;
        assert!(String::from_utf8_lossy(&out).contains("pong"));

        // Resize sends an NAWS subnegotiation (100 x 30).
        adapter.resize(100, 30, 0, 0).await.unwrap();
        wait_until(
            || {
                contains(
                    &received.lock().unwrap(),
                    &[IAC, SB, OPT_NAWS, 0x00, 0x64, 0x00, 0x1E, IAC, SE],
                )
            },
            "NAWS 100x30",
        )
        .await;

        // Close is idempotent and rejects further writes.
        adapter.close().await.unwrap();
        adapter.close().await.unwrap();
        assert_eq!(adapter.status(), TransportStatus::Closed);
        assert!(adapter.write_bytes(b"x").await.is_err());
        assert!(adapter.resize(10, 10, 0, 0).await.is_ok());
        let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
    }

    #[tokio::test]
    async fn server_eof_surfaces_as_none_and_closed_status() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let _ = socket.write_all(b"bye").await;
            let _ = socket.shutdown().await;
        });
        let mut adapter = TelnetAdapter::connect(&spec(port, 5)).await.unwrap();
        let chunk = adapter.read_bytes().await.unwrap().unwrap();
        assert_eq!(chunk, b"bye");
        // Wait for the reader task to observe EOF and close the channel.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            match tokio::time::timeout_at(deadline, adapter.read_bytes()).await {
                Ok(Ok(None)) => break,
                Ok(Ok(Some(_))) => continue,
                Ok(Err(e)) => panic!("unexpected read error: {e}"),
                Err(_) => panic!("timed out waiting for EOF"),
            }
        }
        assert_eq!(adapter.status(), TransportStatus::Closed);
        assert!(adapter.write_bytes(b"x").await.is_err());
        let _ = server.await;
    }

    #[tokio::test]
    async fn connect_to_closed_port_reports_connect_failed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let err = match TelnetAdapter::connect(&spec(port, 1)).await {
            Ok(_) => panic!("expected connect failure"),
            Err(e) => e,
        };
        assert_eq!(err.code(), "telnet_connect_failed");
        let message = err.to_string();
        assert!(message.contains("127.0.0.1"));
        assert!(message.contains(&port.to_string()));
    }
}
