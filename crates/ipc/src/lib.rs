//! Local IPC transport for dotterm.
//!
//! - Windows: Named Pipe (`\\.\pipe\dotterm-<uid-hash>`) with an owner-only DACL.
//! - Unix: Unix Domain Socket (`$XDG_RUNTIME_DIR/dotterm-<uid-hash>.sock`, mode 0600).
//!
//! Wire format: `u32 little-endian length | UTF-8 JSON payload`, capped at
//! [`dotterm_protocol::MAX_FRAME_BYTES`] (8 MiB). Sync and Tokio-friendly APIs share the
//! exact same framing codec.

use std::{
    collections::hash_map::DefaultHasher,
    env,
    hash::{Hash, Hasher},
    io::{self, Read, Write},
    pin::Pin,
    task::{Context, Poll},
};

use interprocess::local_socket::{
    tokio::Stream as TokioLocalStream, GenericFilePath, GenericNamespaced, Name, ToFsName,
    ToNsName,
};
use interprocess::local_socket::traits::{
    tokio::Stream as TokioLocalStreamTrait,
    Stream as SyncLocalStreamTrait,
};
use dotterm_protocol::{Message, Request, Response, MAX_FRAME_BYTES};
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub mod data_plane;

/// Environment variable that overrides the default local socket / pipe name.
pub const SOCKET_ENV_VAR: &str = "DOTTERM_SOCKET";
/// Base name of the local socket / named pipe.
pub const PIPE_BASE_NAME: &str = "dotterm";
/// SDDL granting full access only to the pipe owner (current user).
#[cfg(windows)]
const OWNER_ONLY_SDDL: &str = "D:P(A;;GA;;;OW)";

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("IPC I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("IPC JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("IPC frame is not valid UTF-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
    #[error("IPC frame is not valid UTF-8: {0}")]
    Utf8Str(#[from] std::str::Utf8Error),
    #[error("frame length {len} exceeds maximum {max}")]
    FrameTooLarge { len: u32, max: usize },
    #[error("connection closed before a complete frame was received")]
    UnexpectedEof,
    #[error("protocol error: {0}")]
    Protocol(String),
}

/// Stable 8-hex-char hash of the current user identity, safe for socket names.
fn user_token() -> String {
    let user = env::var("USERNAME")
        .or_else(|_| env::var("USER"))
        .unwrap_or_else(|_| "local".to_string());
    let mut hasher = DefaultHasher::new();
    user.hash(&mut hasher);
    format!("{:08x}", hasher.finish() as u32)
}

/// Default platform-specific socket name (no `\\.\pipe\` prefix on Windows).
pub fn default_socket_name() -> String {
    let token = user_token();
    #[cfg(windows)]
    {
        format!("{PIPE_BASE_NAME}-{token}")
    }
    #[cfg(unix)]
    {
        let dir = env::var("XDG_RUNTIME_DIR")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| env::var("TMPDIR").ok().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "/tmp".to_string());
        format!("{dir}/{PIPE_BASE_NAME}-{token}.sock")
    }
}

/// Resolve socket name in priority order: explicit argument > env var > default.
pub fn resolve_socket_name(explicit: Option<&str>) -> String {
    explicit
        .map(str::to_string)
        .or_else(|| env::var(SOCKET_ENV_VAR).ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(default_socket_name)
}

/// Convert a raw socket name into an `interprocess` local socket `Name`.
pub fn to_socket_name(raw: &str) -> io::Result<Name<'static>> {
    #[cfg(windows)]
    {
        if raw.starts_with(r"\\.\pipe\") || raw.starts_with("//./pipe/") {
            let normalized = raw.replacen("//./pipe/", r"\\.\pipe\", 1);
            normalized.to_fs_name::<GenericFilePath>().map(Name::into_owned)
        } else {
            raw.to_ns_name::<GenericNamespaced>().map(Name::into_owned)
        }
    }
    #[cfg(unix)]
    {
        let _ = GenericNamespaced::is_supported();
        raw.to_fs_name::<GenericFilePath>().map(Name::into_owned)
    }
}

#[cfg(windows)]
fn pipe_path(raw: &str) -> String {
    if raw.starts_with(r"\\.\pipe\") {
        raw.to_string()
    } else if raw.starts_with("//./pipe/") {
        format!(r"\\.\pipe\{}", &raw["//./pipe/".len()..])
    } else {
        format!(r"\\.\pipe\{raw}")
    }
}

// ---------------------------------------------------------------------------
// Framing codec: u32 LE length + UTF-8 JSON payload
// ---------------------------------------------------------------------------

/// Serialize `value` into a length-prefixed frame (without writing to a stream).
pub fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, IpcError> {
    let payload = serde_json::to_vec(value)?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge {
            len: payload.len() as u32,
            max: MAX_FRAME_BYTES,
        });
    }
    Ok(build_frame(&payload))
}

/// Wrap an already-serialized JSON payload in a length-prefixed frame.
pub fn build_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Decode a JSON payload (length prefix already stripped) into a [`Message`].
pub fn decode_frame_payload(payload: &[u8]) -> Result<Message, IpcError> {
    let text = std::str::from_utf8(payload)?;
    Ok(serde_json::from_str(text)?)
}

/// Result of lenient frame decoding: an event name that this build does not
/// know (or whose payload evolved incompatibly) is preserved instead of
/// tearing down the connection (docs/11 §3.2 rule 3).
#[derive(Debug, Clone)]
pub enum LenientFrame {
    /// A well-known request/response/event frame.
    Known(Message),
    /// A well-formed `{"kind":"event","event":name,"data":...}` frame whose
    /// event name is unknown. `raw` is the raw `data` payload.
    UnknownEvent { name: String, raw: serde_json::Value },
}

/// Decode one JSON payload without failing on unknown event names. Unknown
/// request/response frames still surface as JSON errors (SDK capability gating
/// prevents sending them to older Cores).
pub fn decode_frame_payload_lenient(payload: &[u8]) -> Result<LenientFrame, IpcError> {
    let text = std::str::from_utf8(payload)?;
    let value: serde_json::Value = serde_json::from_str(text)?;
    match serde_json::from_value::<Message>(value.clone()) {
        Ok(message) => Ok(LenientFrame::Known(message)),
        Err(err) => {
            let is_event = value.get("kind").and_then(serde_json::Value::as_str) == Some("event");
            if is_event {
                if let Some(name) = value.get("event").and_then(serde_json::Value::as_str) {
                    return Ok(LenientFrame::UnknownEvent {
                        name: name.to_string(),
                        raw: value.get("data").cloned().unwrap_or(serde_json::Value::Null),
                    });
                }
            }
            Err(err.into())
        }
    }
}

/// Encode a [`Message`] into a length-prefixed frame.
pub fn encode_message(msg: &Message) -> Result<Vec<u8>, IpcError> {
    encode_frame(msg)
}

/// Read one frame leniently from a blocking reader (unknown events preserved).
pub fn read_frame_lenient_sync<R: Read>(reader: &mut R) -> Result<LenientFrame, IpcError> {
    let mut len_buf = [0u8; 4];
    read_exact_or_eof(reader, &mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge {
            len: len as u32,
            max: MAX_FRAME_BYTES,
        });
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        read_exact_or_eof(reader, &mut payload)?;
    }
    decode_frame_payload_lenient(&payload)
}

/// Read one frame from a blocking reader.
pub fn read_frame_sync<R: Read>(reader: &mut R) -> Result<Message, IpcError> {
    let mut len_buf = [0u8; 4];
    read_exact_or_eof(reader, &mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge {
            len: len as u32,
            max: MAX_FRAME_BYTES,
        });
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        read_exact_or_eof(reader, &mut payload)?;
    }
    decode_frame_payload(&payload)
}

/// Read one frame from a blocking writer.
pub fn write_frame_sync<W: Write>(writer: &mut W, msg: &Message) -> Result<(), IpcError> {
    writer.write_all(&encode_message(msg)?)?;
    writer.flush()?;
    Ok(())
}

/// Read frames from a blocking reader until the next asynchronous
/// [`dotterm_protocol::Event`], skipping response frames (used by event-stream CLI
/// subcommands such as `profile watch` and `session stream`).
pub fn read_event_sync<R: Read>(reader: &mut R) -> Result<dotterm_protocol::Event, IpcError> {
    loop {
        match read_frame_lenient_sync(reader)? {
            LenientFrame::UnknownEvent { .. } => continue,
            LenientFrame::Known(Message::Event(event)) => return Ok(event),
            LenientFrame::Known(Message::Response { .. }) => continue,
            LenientFrame::Known(Message::Request { .. }) => {
                return Err(IpcError::Protocol("unexpected request from server".into()));
            }
        }
    }
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<(), IpcError> {
    match reader.read_exact(buf) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Err(IpcError::UnexpectedEof),
        Err(e) => Err(e.into()),
    }
}

/// Per-frame transport statistics used by performance P0 metrics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Total wire bytes for the frame (length prefix + JSON payload).
    pub bytes: usize,
    /// Nanoseconds spent serializing / deserializing the JSON payload.
    pub encode_nanos: u64,
    pub decode_nanos: u64,
}

async fn read_payload_async<R: AsyncRead + Unpin>(reader: &mut R) -> Result<(Vec<u8>, usize), IpcError> {
    let mut len_buf = [0u8; 4];
    read_exact_async_or_eof(reader, &mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge {
            len: len as u32,
            max: MAX_FRAME_BYTES,
        });
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        read_exact_async_or_eof(reader, &mut payload).await?;
    }
    Ok((payload, 4 + len))
}

/// Read one frame from a Tokio async reader.
pub async fn read_frame_async<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Message, IpcError> {
    let (payload, _) = read_payload_async(reader).await?;
    decode_frame_payload(&payload)
}

/// Read one frame leniently from a Tokio async reader (unknown events preserved).
pub async fn read_frame_lenient_async<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<LenientFrame, IpcError> {
    let (payload, _) = read_payload_async(reader).await?;
    decode_frame_payload_lenient(&payload)
}

/// Read one frame and report wire bytes + JSON decode time.
pub async fn read_frame_async_stats<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<(Message, FrameStats), IpcError> {
    let (payload, bytes) = read_payload_async(reader).await?;
    let start = std::time::Instant::now();
    let message = decode_frame_payload(&payload)?;
    let stats = FrameStats {
        bytes,
        encode_nanos: 0,
        decode_nanos: start.elapsed().as_nanos().min(u64::MAX as u128) as u64,
    };
    Ok((message, stats))
}

/// Write one frame to a Tokio async writer.
pub async fn write_frame_async<W: AsyncWrite + Unpin>(
    writer: &mut W,
    msg: &Message,
) -> Result<(), IpcError> {
    writer.write_all(&encode_message(msg)?).await?;
    writer.flush().await?;
    Ok(())
}

/// Write one frame and report wire bytes + JSON encode time.
pub async fn write_frame_async_stats<W: AsyncWrite + Unpin>(
    writer: &mut W,
    msg: &Message,
) -> Result<FrameStats, IpcError> {
    let start = std::time::Instant::now();
    let payload = serde_json::to_vec(msg)?;
    let encode_nanos = start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge {
            len: payload.len() as u32,
            max: MAX_FRAME_BYTES,
        });
    }
    let frame = build_frame(&payload);
    let bytes = frame.len();
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(FrameStats {
        bytes,
        encode_nanos,
        decode_nanos: 0,
    })
}

async fn read_exact_async_or_eof<R: AsyncRead + Unpin>(
    reader: &mut R,
    buf: &mut [u8],
) -> Result<(), IpcError> {
    match reader.read_exact(buf).await {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Err(IpcError::UnexpectedEof),
        Err(e) => Err(e.into()),
    }
}

// ---------------------------------------------------------------------------
// Connection & listener
// ---------------------------------------------------------------------------

#[cfg(windows)]
type SecurePipeListener = interprocess::os::windows::named_pipe::tokio::PipeListener<
    interprocess::os::windows::named_pipe::pipe_mode::Bytes,
    interprocess::os::windows::named_pipe::pipe_mode::Bytes,
>;
#[cfg(windows)]
type SecurePipeStream = interprocess::os::windows::named_pipe::tokio::DuplexPipeStream<
    interprocess::os::windows::named_pipe::pipe_mode::Bytes,
>;

enum ConnectionInner {
    #[cfg(windows)]
    OwnerOnlyPipe(SecurePipeStream),
    LocalSocket(TokioLocalStream),
}

/// A single bidirectional Tokio-friendly IPC connection.
pub struct IpcConnection {
    inner: ConnectionInner,
}

impl AsyncRead for IpcConnection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut self.inner {
            #[cfg(windows)]
            ConnectionInner::OwnerOnlyPipe(s) => Pin::new(s).poll_read(cx, buf),
            ConnectionInner::LocalSocket(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for IpcConnection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut self.inner {
            #[cfg(windows)]
            ConnectionInner::OwnerOnlyPipe(s) => Pin::new(s).poll_write(cx, buf),
            ConnectionInner::LocalSocket(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.inner {
            #[cfg(windows)]
            ConnectionInner::OwnerOnlyPipe(s) => Pin::new(s).poll_flush(cx),
            ConnectionInner::LocalSocket(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.inner {
            #[cfg(windows)]
            ConnectionInner::OwnerOnlyPipe(s) => Pin::new(s).poll_shutdown(cx),
            ConnectionInner::LocalSocket(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

impl IpcConnection {
    /// Connect to a Core daemon listening on `raw_name`.
    pub async fn connect(raw_name: &str) -> Result<Self, IpcError> {
        let name = to_socket_name(raw_name)?;
        let stream = TokioLocalStream::connect(name).await?;
        Ok(Self {
            inner: ConnectionInner::LocalSocket(stream),
        })
    }

    /// Read the next framed [`Message`].
    pub async fn read_message(&mut self) -> Result<Message, IpcError> {
        read_frame_async(self).await
    }

    /// Send a framed [`Message`].
    pub async fn write_message(&mut self, msg: &Message) -> Result<(), IpcError> {
        write_frame_async(self, msg).await
    }

    /// Read the next framed message leniently (unknown events are preserved).
    pub async fn read_message_lenient(&mut self) -> Result<LenientFrame, IpcError> {
        read_frame_lenient_async(self).await
    }

    /// Send a single request and await its matching response, skipping async
    /// events (including unknown future event names).
    pub async fn request(&mut self, id: u64, body: Request) -> Result<Response, IpcError> {
        self.write_message(&Message::Request { id, body }).await?;
        loop {
            match self.read_message_lenient().await? {
                LenientFrame::Known(Message::Response { id: rid, body }) if rid == id => {
                    return Ok(body);
                }
                LenientFrame::Known(Message::Event(_))
                | LenientFrame::UnknownEvent { .. } => continue,
                LenientFrame::Known(Message::Response { id: rid, .. }) => {
                    return Err(IpcError::Protocol(format!(
                        "mismatched response id: expected {id}, got {rid}"
                    )));
                }
                LenientFrame::Known(Message::Request { .. }) => {
                    return Err(IpcError::Protocol("unexpected request from server".into()));
                }
            }
        }
    }
}

enum ListenerInner {
    #[cfg(windows)]
    OwnerOnlyPipe(SecurePipeListener),
    #[cfg(unix)]
    LocalSocket(interprocess::local_socket::tokio::Listener),
}

/// Core-side IPC listener.
pub struct IpcListener {
    name: String,
    inner: ListenerInner,
}

impl IpcListener {
    /// Bind the local socket / named pipe identified by `raw_name`.
    pub async fn bind(raw_name: &str) -> Result<Self, IpcError> {
        #[cfg(windows)]
        {
            use interprocess::os::windows::{
                named_pipe::pipe_mode::Bytes,
                security_descriptor::SecurityDescriptor,
            };
            use widestring::U16CString;

            let path = pipe_path(raw_name);
            let sddl = U16CString::from_str(OWNER_ONLY_SDDL)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
            let sd = SecurityDescriptor::deserialize(&sddl)?;
            let listener = interprocess::os::windows::named_pipe::PipeListenerOptions::new()
                .path(path.as_str())
                .security_descriptor(Some(sd))
                .create_tokio_duplex::<Bytes>()?;
            tracing::info!(socket = %path, "IPC named pipe bound (owner-only DACL)");
            Ok(Self {
                name: path,
                inner: ListenerInner::OwnerOnlyPipe(listener),
            })
        }
        #[cfg(unix)]
        {
            use interprocess::local_socket::ListenerOptions;
            let name = to_socket_name(raw_name)?;
            let listener = ListenerOptions::new().name(name).create_tokio()?;
            if !raw_name.starts_with('@') {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(e) = std::fs::set_permissions(raw_name, std::fs::Permissions::from_mode(0o600)) {
                        tracing::warn!(socket = %raw_name, error = %e, "failed to set 0600 socket permissions");
                    }
                }
            }
            tracing::info!(socket = %raw_name, "IPC unix socket bound (0600)");
            Ok(Self {
                name: raw_name.to_string(),
                inner: ListenerInner::LocalSocket(listener),
            })
        }
    }

    /// Socket / pipe name this listener is bound to.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Accept the next client connection.
    pub async fn accept(&self) -> Result<IpcConnection, IpcError> {
        let inner = match &self.inner {
            #[cfg(windows)]
            ListenerInner::OwnerOnlyPipe(l) => {
                ConnectionInner::OwnerOnlyPipe(l.accept().await?)
            }
            #[cfg(unix)]
            ListenerInner::LocalSocket(l) => {
                ConnectionInner::LocalSocket(l.accept().await?)
            }
        };
        Ok(IpcConnection { inner })
    }
}

/// Synchronous blocking connection, used by the CLI client.
pub struct BlockingConnection {
    stream: interprocess::local_socket::Stream,
    next_id: u64,
}

impl BlockingConnection {
    /// Connect to Core and prepare an RPC request sequence.
    pub fn connect(raw_name: &str) -> Result<Self, IpcError> {
        let name = to_socket_name(raw_name)?;
        let stream = interprocess::local_socket::Stream::connect(name)?;
        Ok(Self { stream, next_id: 1 })
    }

    /// Read one framed message.
    pub fn read_message(&mut self) -> Result<Message, IpcError> {
        read_frame_sync(&mut self.stream)
    }

    /// Read the next framed message leniently (unknown events are preserved).
    pub fn read_message_lenient(&mut self) -> Result<LenientFrame, IpcError> {
        read_frame_lenient_sync(&mut self.stream)
    }

    /// Write one framed message.
    pub fn write_message(&mut self, msg: &Message) -> Result<(), IpcError> {
        write_frame_sync(&mut self.stream, msg)
    }

    /// Block until the next asynchronous [`dotterm_protocol::Event`] arrives, skipping
    /// any stray response frames. Existing synchronous `call` semantics are
    /// unchanged.
    pub fn read_event(&mut self) -> Result<dotterm_protocol::Event, IpcError> {
        read_event_sync(&mut self.stream)
    }

    /// Perform one request/response round trip; events (including unknown
    /// future event names) are skipped.
    pub fn call(&mut self, body: Request) -> Result<Response, IpcError> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.write_message(&Message::Request { id, body })?;
        loop {
            match self.read_message_lenient()? {
                LenientFrame::Known(Message::Response { id: rid, body }) if rid == id => {
                    return Ok(body);
                }
                LenientFrame::Known(Message::Event(_))
                | LenientFrame::UnknownEvent { .. } => continue,
                LenientFrame::Known(Message::Response { id: rid, .. }) => {
                    return Err(IpcError::Protocol(format!(
                        "mismatched response id: expected {id}, got {rid}"
                    )));
                }
                LenientFrame::Known(Message::Request { .. }) => {
                    return Err(IpcError::Protocol("unexpected request from server".into()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_protocol::{ClientSource, Event, Target, TerminalDelta, PROTOCOL_VERSION};

    fn sample_request() -> Message {
        Message::Request {
            id: 7,
            body: Request::SystemHello {
                client_name: "cli-test".into(),
                client_source: ClientSource::Cli,
            },
        }
    }

    fn assert_same_message(a: &Message, b: &Message) {
        assert_eq!(
            serde_json::to_value(a).unwrap(),
            serde_json::to_value(b).unwrap()
        );
    }

    #[test]
    fn length_prefix_is_u32_le() {
        let msg = sample_request();
        let frame = encode_message(&msg).unwrap();
        let declared = u32::from_le_bytes(frame[..4].try_into().unwrap()) as usize;
        assert_eq!(declared, frame.len() - 4);
        assert_same_message(&decode_frame_payload(&frame[4..]).unwrap(), &msg);
    }

    #[test]
    fn frame_roundtrip_request_response_event() {
        let messages = vec![
            sample_request(),
            Message::Response {
                id: 7,
                body: Response::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    capabilities: vec!["profile".into(), "session".into()],
                },
            },
            Message::Event(Event::TerminalDelta(TerminalDelta {
                session_id: "s1".into(),
                seq: 11,
                revision: 3,
                lines: vec![],
                cursor_row: 0,
                cursor_column: 0,
                styles: Default::default(),
            })),
            Message::Request {
                id: 8,
                body: Request::SessionInput {
                    session_id: "s1".into(),
                    target: Target::Active,
                    data_base64: "ZWNobyBoaQ==".into(),
                    source: ClientSource::Mcp,
                },
            },
        ];
        for msg in messages {
            let frame = encode_message(&msg).unwrap();
            let mut cursor = io::Cursor::new(frame);
            let decoded = read_frame_sync(&mut cursor).unwrap();
            assert_same_message(&decoded, &msg);
            assert_eq!(cursor.position() as usize, cursor.get_ref().len());
        }
    }

    #[test]
    fn multiple_frames_in_one_stream() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&encode_message(&sample_request()).unwrap());
        buf.extend_from_slice(
            &encode_message(&Message::Response {
                id: 7,
                body: Response::Ok,
            })
            .unwrap(),
        );
        let mut cursor = io::Cursor::new(buf);
        assert!(matches!(read_frame_sync(&mut cursor).unwrap(), Message::Request { id: 7, .. }));
        assert!(matches!(read_frame_sync(&mut cursor).unwrap(), Message::Response { id: 7, body: Response::Ok }));
        assert!(matches!(read_frame_sync(&mut cursor), Err(IpcError::UnexpectedEof)));
    }

    #[test]
    fn oversized_frame_is_rejected() {
        let huge = format!("\"{}\"", "a".repeat(MAX_FRAME_BYTES + 1));
        assert!(matches!(
            encode_frame(&huge),
            Err(IpcError::FrameTooLarge { max: MAX_FRAME_BYTES, .. })
        ));
        let mut cursor = io::Cursor::new(((MAX_FRAME_BYTES + 1) as u32).to_le_bytes());
        assert!(matches!(
            read_frame_sync(&mut cursor),
            Err(IpcError::FrameTooLarge { max: MAX_FRAME_BYTES, .. })
        ));
    }

    #[test]
    fn invalid_json_and_utf8_are_rejected() {
        assert!(matches!(
            decode_frame_payload(b"{not json"),
            Err(IpcError::Json(_))
        ));
        assert!(matches!(
            decode_frame_payload(&[0xff, 0xfe]),
            Err(IpcError::Utf8Str(_))
        ));
    }

    #[test]
    fn truncated_payload_returns_eof() {
        let frame = encode_message(&sample_request()).unwrap();
        let truncated = &frame[..frame.len() - 3];
        let mut cursor = io::Cursor::new(truncated);
        assert!(matches!(read_frame_sync(&mut cursor), Err(IpcError::UnexpectedEof)));
    }

    #[tokio::test]
    async fn tokio_async_frame_roundtrip() {
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        let msg = Message::Response {
            id: 42,
            body: Response::Status {
                version: "0.1.0".into(),
                uptime_seconds: 9,
                session_count: 2,
            },
        };
        write_frame_async(&mut a, &msg).await.unwrap();
        let decoded = read_frame_async(&mut b).await.unwrap();
        assert_same_message(&decoded, &msg);
    }

    #[test]
    fn read_event_sync_skips_responses_and_returns_events() {
        let mut buf = Vec::new();
        buf.extend_from_slice(
            &encode_message(&Message::Response { id: 1, body: Response::Ok }).unwrap(),
        );
        buf.extend_from_slice(
            &encode_message(&Message::Event(Event::ProfileChanged {
                id: "demo".into(),
                revision: 3,
            }))
            .unwrap(),
        );
        buf.extend_from_slice(
            &encode_message(&Message::Event(Event::CoreShutdown)).unwrap(),
        );
        let mut cursor = io::Cursor::new(buf);
        match read_event_sync(&mut cursor).unwrap() {
            Event::ProfileChanged { id, revision } => {
                assert_eq!(id, "demo");
                assert_eq!(revision, 3);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        assert!(matches!(read_event_sync(&mut cursor).unwrap(), Event::CoreShutdown));
        assert!(matches!(read_event_sync(&mut cursor), Err(IpcError::UnexpectedEof)));

        // A stray request from the server is a protocol error, not an event.
        let mut req_buf = encode_message(&sample_request()).unwrap();
        let mut cursor = io::Cursor::new(std::mem::take(&mut req_buf));
        assert!(matches!(read_event_sync(&mut cursor), Err(IpcError::Protocol(_))));
    }

    #[tokio::test]
    async fn async_stats_count_bytes_and_timed_roundtrip() {
        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        let msg = Message::Event(Event::TerminalResync {
            session_id: "s1".into(),
            latest_seq: 99,
        });
        let write = write_frame_async_stats(&mut a, &msg).await.unwrap();
        assert!(write.bytes > 4);
        let (decoded, read) = read_frame_async_stats(&mut b).await.unwrap();
        assert_eq!(read.bytes, write.bytes);
        assert!(matches!(decoded, Message::Event(Event::TerminalResync { latest_seq: 99, .. })));
        assert!(read.decode_nanos > 0 || read.bytes > 0);
    }

    #[test]
    fn socket_name_convention() {
        let name = default_socket_name();
        assert!(name.contains(PIPE_BASE_NAME));
        #[cfg(windows)]
        assert!(!name.contains('/') && !name.contains('\\'));
        #[cfg(unix)]
        assert!(name.ends_with(".sock"));
        assert_eq!(resolve_socket_name(Some("custom-sock")), "custom-sock");
        assert!(to_socket_name(&name).is_ok());
    }

    #[test]
    fn lenient_decode_preserves_unknown_events_and_known_events_stay_strict() {
        let unknown = br#"{"kind":"event","event":"futureEvent","data":{"value":7}}"#;
        match decode_frame_payload_lenient(unknown).unwrap() {
            LenientFrame::UnknownEvent { name, raw } => {
                assert_eq!(name, "futureEvent");
                assert_eq!(raw["value"], 7);
            }
            other => panic!("expected unknown event, got {other:?}"),
        }
        // Unknown event with no data payload still decodes with null raw data.
        let bare = br#"{"kind":"event","event":"futureBare"}"#;
        match decode_frame_payload_lenient(bare).unwrap() {
            LenientFrame::UnknownEvent { name, raw } => {
                assert_eq!(name, "futureBare");
                assert!(raw.is_null());
            }
            other => panic!("expected unknown event, got {other:?}"),
        }
        // Known events and extra unknown fields still decode as Known.
        let known = br#"{"kind":"event","event":"profileChanged","data":{"id":"p","revision":2,"future":1}}"#;
        assert!(matches!(
            decode_frame_payload_lenient(known).unwrap(),
            LenientFrame::Known(Message::Event(Event::ProfileChanged { id, revision: 2 })) if id == "p"
        ));
        // Non-event malformed frames are still errors.
        assert!(matches!(
            decode_frame_payload_lenient(br#"{"kind":"response","id":1,"result":"future"}"#),
            Err(IpcError::Json(_))
        ));
        assert!(matches!(
            decode_frame_payload_lenient(b"{broken"),
            Err(IpcError::Json(_))
        ));
    }

    #[tokio::test]
    async fn lenient_async_and_blocking_readers_skip_unknown_events_cleanly() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&build_frame(
            br#"{"kind":"event","event":"futureEvent","data":{"x":1}}"#,
        ));
        buf.extend_from_slice(
            &encode_message(&Message::Event(Event::CoreShutdown)).unwrap(),
        );
        let mut cursor = io::Cursor::new(buf.clone());
        match read_frame_lenient_sync(&mut cursor).unwrap() {
            LenientFrame::UnknownEvent { name, raw } => {
                assert_eq!(name, "futureEvent");
                assert_eq!(raw["x"], 1);
            }
            other => panic!("expected unknown event, got {other:?}"),
        }
        assert!(matches!(
            read_frame_lenient_sync(&mut cursor).unwrap(),
            LenientFrame::Known(Message::Event(Event::CoreShutdown))
        ));

        let (mut a, mut b) = tokio::io::duplex(64 * 1024);
        a.write_all(&buf).await.unwrap();
        match read_frame_lenient_async(&mut b).await.unwrap() {
            LenientFrame::UnknownEvent { name, .. } => assert_eq!(name, "futureEvent"),
            other => panic!("expected unknown event, got {other:?}"),
        }
        assert!(matches!(
            read_frame_lenient_async(&mut b).await.unwrap(),
            LenientFrame::Known(Message::Event(Event::CoreShutdown))
        ));
    }
}
