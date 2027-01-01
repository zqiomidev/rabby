//! Async SFTP v3 client over a russh `ChannelStream`.
//!
//! The client serializes request/response packets on one mutex-guarded channel
//! and keeps all file attributes/paths plain data (never secrets). Every
//! channel operation is bounded by [`DEFAULT_OPERATION_TIMEOUT`]; a stalled or
//! broken server marks the client closed so it can never hold a lock or block
//! the session/SFTP lifecycle indefinitely.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use russh::client::Msg;
use russh::ChannelStream;
use tokio::sync::Mutex;

use super::pipeline::{assemble_window, WindowResponse, DEFAULT_READ_WINDOW};
use super::protocol::*;
use crate::AdapterError;

/// Upper bound for one SFTP channel request/response round trip (and for one
/// pipelined READ window). A server that stops answering mid-session is
/// treated as a lost connection instead of holding the channel mutex forever.
pub(crate) const DEFAULT_OPERATION_TIMEOUT: Duration = Duration::from_secs(5);

/// A decoded remote file/directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpFile {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: u32,
    pub mode: u32,
    pub mode_string: String,
}

impl SftpFile {
    fn from_name(dir: &str, entry: NameEntry) -> Result<Self, AdapterError> {
        let path = join_remote_path(dir, &entry.filename)?;
        Ok(Self {
            name: entry.filename,
            path,
            is_dir: entry.attrs.is_dir(),
            is_symlink: entry.attrs.is_symlink(),
            size: entry.attrs.size,
            modified: entry.attrs.mtime,
            mode: entry.attrs.permissions & 0o7777,
            mode_string: entry.attrs.mode_string(),
        })
    }
}

fn closed_error() -> AdapterError {
    sftp_err("sftp_connection_lost", "SFTP connection is closed")
}

/// Minimal SFTP v3 client bound to one `sftp` subsystem channel.
pub struct SftpClient {
    /// `None` once the connection was marked closed after a timeout/IO failure.
    stream: Mutex<Option<ChannelStream<Msg>>>,
    next_id: AtomicU32,
    operation_timeout: Duration,
    closed: AtomicBool,
}

impl SftpClient {
    /// Perform the SSH_FXP_INIT / SSH_FXP_VERSION handshake and bind the
    /// channel to `operation_timeout` for every subsequent request/window.
    pub(crate) async fn new_with_timeout(
        mut stream: ChannelStream<Msg>,
        operation_timeout: Duration,
    ) -> Result<Self, AdapterError> {
        let mut init = Vec::new();
        put_u32(&mut init, PROTOCOL_VERSION);
        write_packet(&mut stream, SSH_FXP_INIT, &init).await?;
        let (kind, payload) = read_packet(&mut stream).await?;
        if kind != SSH_FXP_VERSION {
            return Err(sftp_err(
                "sftp_protocol_error",
                "expected SSH_FXP_VERSION handshake",
            ));
        }
        let version = parse_version(&payload)?;
        if version < PROTOCOL_VERSION {
            return Err(sftp_err(
                "sftp_unsupported",
                format!("remote SFTP version {version} is below v3"),
            ));
        }
        Ok(Self {
            stream: Mutex::new(Some(stream)),
            next_id: AtomicU32::new(1),
            operation_timeout,
            closed: AtomicBool::new(false),
        })
    }

    fn alloc_id(&self) -> u32 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Reserve `n` consecutive request ids, returning the first one.
    fn alloc_ids(&self, n: u32) -> u32 {
        self.next_id.fetch_add(n, Ordering::Relaxed)
    }

    /// True once a timeout or transport/protocol failure poisoned the stream.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    async fn lock_stream(
        &self,
    ) -> Result<tokio::sync::MutexGuard<'_, Option<ChannelStream<Msg>>>, AdapterError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(closed_error());
        }
        let guard = self.stream.lock().await;
        if guard.is_none() || self.closed.load(Ordering::SeqCst) {
            return Err(closed_error());
        }
        Ok(guard)
    }

    /// Poison the client and drop the channel stream. Uses `try_lock` so the
    /// timeout path itself can never wait on another blocked operation.
    async fn fail_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.stream.try_lock() {
            let _ = guard.take();
        }
    }

    /// Run one channel operation with a hard deadline. On timeout, IO error or
    /// protocol corruption the stream is desynchronized and must not be reused.
    async fn timed<T, F>(&self, future: F) -> Result<T, AdapterError>
    where
        F: std::future::Future<Output = Result<T, AdapterError>>,
    {
        match tokio::time::timeout(self.operation_timeout, future).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => {
                if matches!(
                    error.code(),
                    "sftp_io_error" | "sftp_connection_lost" | "sftp_protocol_error"
                ) {
                    self.fail_closed().await;
                }
                Err(error)
            }
            Err(_) => {
                self.fail_closed().await;
                Err(sftp_err(
                    "sftp_connection_lost",
                    format!(
                        "SFTP operation timed out after {} ms",
                        self.operation_timeout.as_millis()
                    ),
                ))
            }
        }
    }

    /// Send one request and wait for the matching response packet. Any status
    /// response other than OK/EOF is mapped to a stable `sftp_*` error.
    async fn request(
        &self,
        kind: u8,
        payload: &[u8],
    ) -> Result<(u8, Vec<u8>), AdapterError> {
        let id = self.alloc_id();
        let mut body = Vec::with_capacity(4 + payload.len());
        put_u32(&mut body, id);
        body.extend_from_slice(payload);
        let call = async {
            let mut guard = self.lock_stream().await?;
            let stream = guard.as_mut().ok_or_else(closed_error)?;
            write_packet(stream, kind, &body).await?;
            loop {
                let (resp_kind, resp_payload) = read_packet(stream).await?;
                let resp_id = resp_payload
                    .get(0..4)
                    .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
                    .ok_or_else(short_payload)?;
                if resp_id != id {
                    return Err(sftp_err(
                        "sftp_protocol_error",
                        "out-of-order SFTP response",
                    ));
                }
                if resp_kind == SSH_FXP_STATUS {
                    let status = parse_status(&resp_payload)?;
                    if !status.is_ok() && !status.is_eof() {
                        return Err(status_to_error(&status));
                    }
                }
                return Ok((resp_kind, resp_payload));
            }
        };
        self.timed(call).await
    }

    /// Resolve `.` / `~` / relative paths to an absolute remote path.
    pub async fn realpath(&self, path: &str) -> Result<String, AdapterError> {
        let mut payload = Vec::new();
        put_str(&mut payload, path);
        let (kind, body) = self.request(SSH_FXP_REALPATH, &payload).await?;
        if kind != SSH_FXP_NAME {
            return Err(sftp_err(
                "sftp_protocol_error",
                "expected SSH_FXP_NAME for realpath",
            ));
        }
        let names = parse_names(&body)?;
        let first = names.into_iter().next().ok_or_else(|| {
            sftp_err("sftp_not_found", "realpath returned no entry")
        })?;
        normalize_remote_path(&first.filename)
    }

    /// List a directory, filtering `.` and `..` self-entries.
    pub async fn readdir(&self, dir: &str) -> Result<Vec<SftpFile>, AdapterError> {
        let dir = normalize_remote_path(dir)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &dir);
        let (kind, body) = self.request(SSH_FXP_OPENDIR, &payload).await?;
        if kind != SSH_FXP_HANDLE {
            return Err(sftp_err(
                "sftp_protocol_error",
                "expected SSH_FXP_HANDLE for opendir",
            ));
        }
        let handle = parse_handle(&body)?;
        let mut files = Vec::new();
        loop {
            let mut req = Vec::new();
            put_str(&mut req, &handle);
            let (resp_kind, resp_body) = self.request(SSH_FXP_READDIR, &req).await?;
            match resp_kind {
                SSH_FXP_NAME => {
                    for entry in parse_names(&resp_body)? {
                        if entry.filename == "." || entry.filename == ".." {
                            continue;
                        }
                        files.push(SftpFile::from_name(&dir, entry)?);
                    }
                }
                SSH_FXP_STATUS => {
                    let status = parse_status(&resp_body)?;
                    if status.is_eof() {
                        break;
                    }
                    return Err(status_to_error(&status));
                }
                _ => {
                    return Err(sftp_err(
                        "sftp_protocol_error",
                        "unexpected packet for readdir",
                    ))
                }
            }
        }
        let mut close_req = Vec::new();
        put_str(&mut close_req, &handle);
        let _ = self.request(SSH_FXP_CLOSE, &close_req).await;
        files.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(files)
    }

    pub async fn stat(&self, path: &str, follow_symlinks: bool) -> Result<FileAttrs, AdapterError> {
        let path = normalize_remote_path(path)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &path);
        let kind = if follow_symlinks {
            SSH_FXP_STAT
        } else {
            SSH_FXP_LSTAT
        };
        let (resp_kind, body) = self.request(kind, &payload).await?;
        if resp_kind != SSH_FXP_ATTRS {
            return Err(sftp_err(
                "sftp_protocol_error",
                "expected SSH_FXP_ATTRS for stat",
            ));
        }
        parse_attrs(&body)
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), AdapterError> {
        let path = normalize_remote_path(path)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &path);
        put_empty_attrs(&mut payload);
        let _ = self.request(SSH_FXP_MKDIR, &payload).await?;
        Ok(())
    }

    pub async fn rmdir(&self, path: &str) -> Result<(), AdapterError> {
        let path = normalize_remote_path(path)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &path);
        let _ = self.request(SSH_FXP_RMDIR, &payload).await?;
        Ok(())
    }

    pub async fn remove(&self, path: &str) -> Result<(), AdapterError> {
        let path = normalize_remote_path(path)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &path);
        let _ = self.request(SSH_FXP_REMOVE, &payload).await?;
        Ok(())
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), AdapterError> {
        let from = normalize_remote_path(from)?;
        let to = normalize_remote_path(to)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &from);
        put_str(&mut payload, &to);
        let _ = self.request(SSH_FXP_RENAME, &payload).await?;
        Ok(())
    }

    pub async fn readlink(&self, path: &str) -> Result<String, AdapterError> {
        let path = normalize_remote_path(path)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &path);
        let (kind, body) = self.request(SSH_FXP_READLINK, &payload).await?;
        if kind != SSH_FXP_NAME {
            return Err(sftp_err(
                "sftp_protocol_error",
                "expected SSH_FXP_NAME for readlink",
            ));
        }
        let names = parse_names(&body)?;
        Ok(names
            .into_iter()
            .next()
            .map(|n| n.filename)
            .unwrap_or_default())
    }

    pub async fn open(&self, path: &str, pflags: u32) -> Result<String, AdapterError> {
        let path = normalize_remote_path(path)?;
        let mut payload = Vec::new();
        put_str(&mut payload, &path);
        put_u32(&mut payload, pflags);
        put_empty_attrs(&mut payload);
        let (kind, body) = self.request(SSH_FXP_OPEN, &payload).await?;
        if kind != SSH_FXP_HANDLE {
            return Err(sftp_err(
                "sftp_protocol_error",
                "expected SSH_FXP_HANDLE for open",
            ));
        }
        parse_handle(&body)
    }

    pub async fn read(&self, handle: &str, offset: u64, len: u32) -> Result<Vec<u8>, AdapterError> {
        let mut payload = Vec::new();
        put_str(&mut payload, handle);
        put_u64(&mut payload, offset);
        put_u32(&mut payload, len);
        let (kind, body) = self.request(SSH_FXP_READ, &payload).await?;
        match kind {
            SSH_FXP_DATA => parse_data(&body),
            SSH_FXP_STATUS => {
                let status = parse_status(&body)?;
                if status.is_eof() {
                    Ok(Vec::new())
                } else {
                    Err(status_to_error(&status))
                }
            }
            _ => Err(sftp_err(
                "sftp_protocol_error",
                "unexpected packet for read",
            )),
        }
    }

    /// Send `count` ordered `SSH_FXP_READ` requests in one mutex acquisition
    /// and collect all responses, returning data in request order. This hides
    /// per-chunk RTT behind a bounded in-flight window (memory cap:
    /// `count * len` bytes). An EOF status is represented by an empty `Vec<u8>`
    /// at that slot; callers stop writing on the first empty chunk. The whole
    /// window is bounded by the client operation timeout.
    pub async fn read_window(
        &self,
        handle: &str,
        offset: u64,
        len: u32,
        count: usize,
    ) -> Result<Vec<Vec<u8>>, AdapterError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let count = count.clamp(1, DEFAULT_READ_WINDOW);
        let base_id = self.alloc_ids(count as u32);
        let call = async {
            let mut guard = self.lock_stream().await?;
            let stream = guard.as_mut().ok_or_else(closed_error)?;
            for i in 0..count {
                let mut body = Vec::with_capacity(4 + handle.len() + 8 + 4);
                put_u32(&mut body, base_id.wrapping_add(i as u32));
                put_str(&mut body, handle);
                put_u64(&mut body, offset.saturating_add((i as u64) * u64::from(len)));
                put_u32(&mut body, len);
                write_packet(stream, SSH_FXP_READ, &body).await?;
            }
            let mut responses = Vec::with_capacity(count);
            for _ in 0..count {
                let (kind, payload) = read_packet(stream).await?;
                responses.push(WindowResponse { kind, payload });
            }
            Ok(responses)
        };
        let responses = self.timed(call).await?;
        let assembled = assemble_window(base_id, count, responses);
        if assembled.is_err() {
            self.fail_closed().await;
        }
        assembled
    }

    pub async fn write(
        &self,
        handle: &str,
        offset: u64,
        data: &[u8],
    ) -> Result<(), AdapterError> {
        let mut payload = Vec::new();
        put_str(&mut payload, handle);
        put_u64(&mut payload, offset);
        put_bytes(&mut payload, data);
        let _ = self.request(SSH_FXP_WRITE, &payload).await?;
        Ok(())
    }

    pub async fn close(&self, handle: &str) -> Result<(), AdapterError> {
        let mut payload = Vec::new();
        put_str(&mut payload, handle);
        let _ = self.request(SSH_FXP_CLOSE, &payload).await?;
        Ok(())
    }
}

impl std::fmt::Debug for SftpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpClient")
            .field("closed", &self.is_closed())
            .finish_non_exhaustive()
    }
}
