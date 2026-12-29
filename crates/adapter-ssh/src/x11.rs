//! Minimal X11 forwarding support: resolve `DISPLAY`, load a matching
//! `MIT-MAGIC-COOKIE-1` from Xauthority, relay accepted `x11` channels to the
//! local X server.

use std::{
    io, path::PathBuf, pin::Pin, task::{Context, Poll},
};

use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};

/// Local X server endpoint to relay forwarded X11 connections to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum X11Target {
    Tcp { host: String, port: u16 },
    #[cfg(unix)]
    Unix { path: PathBuf },
}

/// Resolved X11 request parameters and relay target.
#[derive(Debug, Clone)]
pub struct X11Spec {
    pub target: X11Target,
    pub protocol: String,
    pub cookie: String,
    pub screen: u32,
}

/// Stream connected to the local X server (TCP or Unix socket).
pub enum X11Stream {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
}

impl AsyncRead for X11Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_read(cx, buf),
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for X11Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_write(cx, buf),
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_flush(cx),
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(stream) => Pin::new(stream).poll_shutdown(cx),
            #[cfg(unix)]
            Self::Unix(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

/// Connect to the local X server described by `target`.
pub async fn connect(target: &X11Target) -> io::Result<X11Stream> {
    match target {
        X11Target::Tcp { host, port } => {
            let stream = TcpStream::connect((host.as_str(), *port)).await?;
            Ok(X11Stream::Tcp(stream))
        }
        #[cfg(unix)]
        X11Target::Unix { path } => {
            let stream = tokio::net::UnixStream::connect(path).await?;
            Ok(X11Stream::Unix(stream))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedDisplay {
    host: Option<String>,
    display: u32,
    screen: u32,
}

/// Parse `DISPLAY` values such as `:0`, `:0.1`, `localhost:10.0`,
/// `unix:0.0` and macOS launchd socket paths (`/path/org.xquartz:0`).
fn parse_display(raw: &str) -> Result<ParsedDisplay, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("DISPLAY is empty".into());
    }
    let Some(colon) = raw.rfind(':') else {
        return Err(format!("DISPLAY '{raw}' is missing ':display'"));
    };
    let (host_part, rest) = raw.split_at(colon);
    let rest = &rest[1..];
    let (display_part, screen_part) = match rest.split_once('.') {
        Some((display, screen)) => (display, Some(screen)),
        None => (rest, None),
    };
    let display: u32 = display_part
        .parse()
        .map_err(|_| format!("DISPLAY '{raw}' has an invalid display number"))?;
    let screen: u32 = match screen_part {
        Some(screen) => screen
            .parse()
            .map_err(|_| format!("DISPLAY '{raw}' has an invalid screen number"))?,
        None => 0,
    };
    let host = if host_part.is_empty() || host_part == "unix" {
        None
    } else {
        Some(host_part.to_string())
    };
    Ok(ParsedDisplay {
        host,
        display,
        screen,
    })
}

fn display_port(display: u32) -> Result<u16, String> {
    let port = 6000u32
        .checked_add(display)
        .filter(|port| *port <= u32::from(u16::MAX))
        .ok_or_else(|| format!("DISPLAY number {display} is out of range"))?;
    Ok(port as u16)
}

fn target_from_display(display: &ParsedDisplay) -> Result<X11Target, String> {
    match display.host.as_deref() {
        Some(host) if host.starts_with('/') => {
            #[cfg(unix)]
            {
                Ok(X11Target::Unix {
                    path: PathBuf::from(host),
                })
            }
            #[cfg(not(unix))]
            {
                let _ = host;
                Err("X11 forwarding over a local socket path is not supported on this platform"
                    .into())
            }
        }
        Some(host) => Ok(X11Target::Tcp {
            host: host.to_string(),
            port: display_port(display.display)?,
        }),
        None => {
            #[cfg(unix)]
            {
                Ok(X11Target::Unix {
                    path: PathBuf::from(format!("/tmp/.X11-unix/X{}", display.display)),
                })
            }
            #[cfg(not(unix))]
            {
                Ok(X11Target::Tcp {
                    host: "127.0.0.1".into(),
                    port: display_port(display.display)?,
                })
            }
        }
    }
}

struct XauthEntry {
    number: String,
    name: String,
    data: Vec<u8>,
}

fn parse_xauthority(data: &[u8]) -> Result<Vec<XauthEntry>, String> {
    let mut entries = Vec::new();
    let mut offset = 0usize;
    let read_u16 = |offset: &mut usize| -> Result<usize, String> {
        let end = offset
            .checked_add(2)
            .filter(|end| *end <= data.len())
            .ok_or_else(|| "truncated Xauthority entry".to_string())?;
        let value = usize::from(u16::from_be_bytes([data[*offset], data[*offset + 1]]));
        *offset = end;
        Ok(value)
    };
    let read_bytes = |offset: &mut usize, len: usize| -> Result<Vec<u8>, String> {
        let end = offset
            .checked_add(len)
            .filter(|end| *end <= data.len())
            .ok_or_else(|| "truncated Xauthority entry".to_string())?;
        let bytes = data[*offset..end].to_vec();
        *offset = end;
        Ok(bytes)
    };
    while offset < data.len() {
        // family
        let _family = read_u16(&mut offset)?;
        let address_len = read_u16(&mut offset)?;
        let _address = read_bytes(&mut offset, address_len)?;
        let number_len = read_u16(&mut offset)?;
        let number = read_bytes(&mut offset, number_len)?;
        let name_len = read_u16(&mut offset)?;
        let name = read_bytes(&mut offset, name_len)?;
        let data_len = read_u16(&mut offset)?;
        let data = read_bytes(&mut offset, data_len)?;
        entries.push(XauthEntry {
            number: String::from_utf8_lossy(&number).to_string(),
            name: String::from_utf8_lossy(&name).to_string(),
            data,
        });
    }
    Ok(entries)
}

fn load_cookie(display: u32) -> Result<(String, String), String> {
    let path = std::env::var_os("XAUTHORITY")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| crate::config::home_dir().map(|home| home.join(".Xauthority")))
        .ok_or_else(|| "X11 forwarding: cannot determine the Xauthority path".to_string())?;
    let bytes = std::fs::read(&path).map_err(|e| {
        format!(
            "X11 forwarding: cannot read Xauthority file '{}': {e}",
            path.display()
        )
    })?;
    let entries = parse_xauthority(&bytes)?;
    let wanted_number = display.to_string();
    let entry = entries
        .into_iter()
        .find(|entry| entry.name == "MIT-MAGIC-COOKIE-1" && entry.number == wanted_number)
        .ok_or_else(|| {
            format!(
                "X11 forwarding: no MIT-MAGIC-COOKIE-1 entry for display {display} in '{}'",
                path.display()
            )
        })?;
    Ok((
        "MIT-MAGIC-COOKIE-1".to_string(),
        data_encoding::HEXLOWER.encode(&entry.data),
    ))
}

/// Resolve X11 forwarding parameters from the local environment.
pub fn resolve() -> Result<X11Spec, String> {
    let raw = std::env::var("DISPLAY")
        .map_err(|_| "X11 forwarding requires the DISPLAY environment variable".to_string())?;
    let display = parse_display(&raw)?;
    let target = target_from_display(&display)?;
    let (protocol, cookie) = load_cookie(display.display)?;
    Ok(X11Spec {
        target,
        protocol,
        cookie,
        screen: display.screen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_display_forms() {
        assert_eq!(
            parse_display(":0").unwrap(),
            ParsedDisplay {
                host: None,
                display: 0,
                screen: 0
            }
        );
        assert_eq!(
            parse_display("localhost:10.2").unwrap(),
            ParsedDisplay {
                host: Some("localhost".into()),
                display: 10,
                screen: 2
            }
        );
        assert_eq!(
            parse_display("unix:1").unwrap(),
            ParsedDisplay {
                host: None,
                display: 1,
                screen: 0
            }
        );
        assert_eq!(
            parse_display("/tmp/launch-abc/org.xquartz:0").unwrap().host,
            Some("/tmp/launch-abc/org.xquartz".into())
        );
        assert!(parse_display("").is_err());
        assert!(parse_display("localhost").is_err());
        assert!(parse_display(":abc").is_err());
        assert!(display_port(70_000).is_err());
    }

    #[test]
    fn parses_xauthority_cookie_entries() {
        let mut raw = Vec::new();
        // family 256 (Local), address "host", number "0",
        // name "MIT-MAGIC-COOKIE-1", data [0xde, 0xad, 0xbe, 0xef]
        raw.extend_from_slice(&256u16.to_be_bytes());
        raw.extend_from_slice(&4u16.to_be_bytes());
        raw.extend_from_slice(b"host");
        raw.extend_from_slice(&1u16.to_be_bytes());
        raw.extend_from_slice(b"0");
        raw.extend_from_slice(&18u16.to_be_bytes());
        raw.extend_from_slice(b"MIT-MAGIC-COOKIE-1");
        raw.extend_from_slice(&4u16.to_be_bytes());
        raw.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
        let entries = parse_xauthority(&raw).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].number, "0");
        assert_eq!(entries[0].name, "MIT-MAGIC-COOKIE-1");
        assert_eq!(entries[0].data, vec![0xde, 0xad, 0xbe, 0xef]);

        let mut truncated = raw.clone();
        truncated.pop();
        assert!(parse_xauthority(&truncated).is_err());
    }
}
