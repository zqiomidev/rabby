//! SCP v1 client over a russh `exec` channel.
//!
//! Drives the remote `scp` binary in sink (`-t`) or source (`-f`) mode,
//! multiplexing stdout control/data, stderr diagnostics and exit status from
//! the same channel. All transfers are bounded, cancellable via `is_cancelled`
//! and report byte counts through `on_progress`.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
};

use russh::{client::Msg, Channel, ChannelMsg};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::protocol::*;
use crate::AdapterError;

pub(crate) type ProgressHook = Arc<dyn Fn(u64) + Send + Sync>;
pub(crate) type CancelHook = Arc<dyn Fn() -> bool + Send + Sync>;

const CHUNK_SIZE: usize = 64 * 1024;
const MAX_STDERR: usize = 16 * 1024;

/// One open `scp` exec channel. Reads stdout/stderr/exit status through
/// `Channel::wait` while writing protocol bytes through `make_writer`.
pub(crate) struct ScpChannel {
    channel: Channel<Msg>,
    writer: Box<dyn AsyncWrite + Send + Unpin>,
    stdout: VecDeque<u8>,
    stderr: Vec<u8>,
    exit_status: Option<u32>,
    eof: bool,
}

impl ScpChannel {
    pub(crate) fn new(channel: Channel<Msg>) -> Self {
        let writer = Box::new(channel.make_writer());
        Self {
            channel,
            writer,
            stdout: VecDeque::new(),
            stderr: Vec::new(),
            exit_status: None,
            eof: false,
        }
    }

    /// Pump channel messages into the stdout/stderr buffers until at least
    /// `minimum` stdout bytes are available or the channel reaches EOF.
    async fn pump(&mut self, minimum: usize) -> Result<(), AdapterError> {
        while self.stdout.len() < minimum && !self.eof {
            let msg = match self.channel.wait().await {
                Some(msg) => msg,
                None => {
                    self.eof = true;
                    break;
                }
            };
            match msg {
                ChannelMsg::Data { data } => self.stdout.extend(data),
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    let room = MAX_STDERR.saturating_sub(self.stderr.len());
                    self.stderr.extend(data.iter().take(room).copied());
                }
                ChannelMsg::ExtendedData { .. } => {}
                ChannelMsg::Eof => self.eof = true,
                ChannelMsg::ExitStatus { exit_status } => self.exit_status = Some(exit_status),
                ChannelMsg::Close => self.eof = true,
                _ => {}
            }
        }
        Ok(())
    }

    /// Read one byte from stdout, or `None` on EOF.
    async fn read_byte(&mut self) -> Result<Option<u8>, AdapterError> {
        self.pump(1).await?;
        Ok(self.stdout.pop_front())
    }

    /// Read an ACK byte (`0` ok, `1` warning, `2` fatal).
    async fn read_ack(&mut self) -> Result<(), AdapterError> {
        match self.read_byte().await? {
            Some(ACK_OK) => Ok(()),
            Some(ACK_WARN) | Some(ACK_ERROR) => {
                self.pump(usize::MAX).await?;
                let detail = String::from_utf8_lossy(&self.stderr).trim().to_string();
                Err(scp_err(
                    "scp_remote_error",
                    if detail.is_empty() {
                        "remote scp reported an error".to_string()
                    } else {
                        detail
                    },
                ))
            }
            Some(other) => Err(scp_err(
                "scp_protocol_error",
                format!("unexpected SCP ack byte: {other}"),
            )),
            None => Err(scp_err(
                "scp_connection_lost",
                "remote scp closed stdout before acknowledgment",
            )),
        }
    }

    /// Read one CRLF/LF-terminated control line (including the terminator).
    async fn read_control_line(&mut self) -> Result<Option<Vec<u8>>, AdapterError> {
        let mut line = Vec::new();
        loop {
            match self.read_byte().await? {
                Some(b) => {
                    line.push(b);
                    if b == b'\n' {
                        return Ok(Some(line));
                    }
                    if line.len() > MAX_CONTROL_LINE {
                        return Err(scp_err("scp_protocol_error", "SCP control line too long"));
                    }
                }
                None => {
                    if line.is_empty() {
                        return Ok(None);
                    }
                    return Err(scp_err(
                        "scp_protocol_error",
                        "unterminated SCP control line",
                    ));
                }
            }
        }
    }

    async fn write_all(&mut self, data: &[u8]) -> Result<(), AdapterError> {
        self.writer
            .write_all(data)
            .await
            .map_err(scp_io_error)?;
        self.writer.flush().await.map_err(scp_io_error)?;
        Ok(())
    }

    async fn write_ack(&mut self) -> Result<(), AdapterError> {
        self.write_all(&[ACK_OK]).await
    }

    /// Read exactly `len` bytes from stdout (used for file payloads).
    async fn read_exact(&mut self, len: u64) -> Result<Vec<u8>, AdapterError> {
        let mut out = Vec::with_capacity(len.min(CHUNK_SIZE as u64) as usize);
        while (out.len() as u64) < len {
            self.pump(1).await?;
            let need = (len - out.len() as u64).min(CHUNK_SIZE as u64) as usize;
            let take = need.min(self.stdout.len());
            if take == 0 {
                return Err(scp_err(
                    "scp_connection_lost",
                    "remote scp closed stdout during file transfer",
                ));
            }
            for _ in 0..take {
                if let Some(b) = self.stdout.pop_front() {
                    out.push(b);
                }
            }
        }
        Ok(out)
    }

    /// Drain trailing channel messages and check the remote exit status.
    async fn finish(&mut self) -> Result<(), AdapterError> {
        let _ = self.writer.shutdown().await;
        self.pump(usize::MAX).await?;
        if let Some(code) = self.exit_status {
            if code != 0 {
                let detail = String::from_utf8_lossy(&self.stderr).trim().to_string();
                return Err(scp_err(
                    "scp_remote_error",
                    if detail.is_empty() {
                        format!("remote scp exited with status {code}")
                    } else {
                        detail
                    },
                ));
            }
        }
        Ok(())
    }
}

fn scp_io_error(e: std::io::Error) -> AdapterError {
    scp_err("scp_connection_lost", format!("SCP channel error: {e}"))
}

fn check_cancel(cancel: &CancelHook) -> Result<(), AdapterError> {
    if cancel() {
        Err(scp_err("scp_cancelled", "SCP transfer cancelled"))
    } else {
        Ok(())
    }
}

fn local_permissions(meta: &std::fs::Metadata, dir: bool) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        if dir { 0o755 } else { 0o644 }
    }
}

fn file_mtimes(meta: &std::fs::Metadata) -> (u64, u64) {
    fn secs(t: std::time::SystemTime) -> u64 {
        t.duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
    (secs(meta.modified().unwrap_or(std::time::UNIX_EPOCH)), secs(meta.accessed().unwrap_or(std::time::UNIX_EPOCH)))
}

/// Upload local files/directories to the already-open remote SCP sink (`scp -t`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn upload(
    channel: &mut ScpChannel,
    local_paths: &[PathBuf],
    recursive: bool,
    preserve_times: bool,
    on_progress: ProgressHook,
    is_cancelled: CancelHook,
) -> Result<(), AdapterError> {
    if local_paths.is_empty() {
        return Err(scp_err("scp_invalid_path", "no local paths provided"));
    }
    let scp = channel;
    let mut entries = 0usize;
    for local in local_paths {
        check_cancel(&is_cancelled)?;
        upload_entry(
            scp,
            local,
            recursive,
            preserve_times,
            &on_progress,
            &is_cancelled,
            0,
            &mut entries,
        )
        .await?;
    }
    scp.finish().await
}

#[allow(clippy::too_many_arguments)]
fn upload_entry<'a>(
    scp: &'a mut ScpChannel,
    local: &'a Path,
    recursive: bool,
    preserve_times: bool,
    on_progress: &'a ProgressHook,
    is_cancelled: &'a CancelHook,
    depth: usize,
    entries: &'a mut usize,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), AdapterError>> + Send + 'a>> {
    Box::pin(async move {
        if depth > MAX_DEPTH || *entries > MAX_ENTRIES {
            return Err(scp_err("scp_limit_exceeded", "SCP depth/entry limit exceeded"));
        }
        *entries += 1;
        let meta = tokio::fs::metadata(local).await.map_err(|e| {
            scp_err("scp_not_found", format!("cannot read local path: {e}"))
        })?;
        let name = local
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| scp_err("scp_invalid_path", "invalid local file name"))?;
        super::protocol::validate_entry_name(name)?;
        let mode = local_permissions(&meta, meta.is_dir());
        if preserve_times {
            let (mtime, atime) = file_mtimes(&meta);
            scp.write_all(format_time_header(mtime, atime).as_bytes())
                .await?;
            scp.read_ack().await?;
        }
        if meta.is_dir() {
            if !recursive {
                return Err(scp_err(
                    "scp_invalid_path",
                    "cannot upload a directory without recursive mode",
                ));
            }
            scp.write_all(format_entry_header(true, mode, 0, name).as_bytes())
                .await?;
            scp.read_ack().await?;
            let mut rd = tokio::fs::read_dir(local).await.map_err(|e| {
                scp_err("scp_io_error", format!("cannot read local directory: {e}"))
            })?;
            while let Some(child) = rd.next_entry().await.map_err(|e| {
                scp_err("scp_io_error", format!("cannot read local directory: {e}"))
            })? {
                check_cancel(is_cancelled)?;
                Box::pin(upload_entry(
                    scp,
                    &child.path(),
                    recursive,
                    preserve_times,
                    on_progress,
                    is_cancelled,
                    depth + 1,
                    entries,
                ))
                .await?;
            }
            scp.write_all(b"E\n").await?;
            scp.read_ack().await?;
        } else {
            let size = meta.len();
            scp.write_all(format_entry_header(false, mode, size, name).as_bytes())
                .await?;
            scp.read_ack().await?;
            let mut file = tokio::fs::File::open(local).await.map_err(|e| {
                scp_err("scp_io_error", format!("cannot open local file: {e}"))
            })?;
            let mut buf = vec![0u8; CHUNK_SIZE];
            let mut sent = 0u64;
            loop {
                check_cancel(is_cancelled)?;
                let n = file.read(&mut buf).await.map_err(|e| {
                    scp_err("scp_io_error", format!("read failed: {e}"))
                })?;
                if n == 0 {
                    break;
                }
                scp.write_all(&buf[..n]).await?;
                sent += n as u64;
                on_progress(n as u64);
            }
            if sent != size {
                return Err(scp_err(
                    "scp_io_error",
                    "local file changed size during upload",
                ));
            }
            scp.write_all(&[0]).await?;
            scp.read_ack().await?;
        }
        Ok(())
    })
}

/// Download from a remote SCP source (`scp -f`) into `local_dir`.
pub(crate) async fn download(
    channel: &mut ScpChannel,
    local_dir: &Path,
    on_progress: ProgressHook,
    is_cancelled: CancelHook,
) -> Result<(), AdapterError> {
    tokio::fs::create_dir_all(local_dir).await.map_err(|e| {
        scp_err("scp_io_error", format!("cannot create local directory: {e}"))
    })?;
    let scp = channel;
    // Source mode requires an initial ACK from the receiver.
    scp.write_ack().await?;
    let mut entries = 0usize;
    download_entries(scp, local_dir, &on_progress, &is_cancelled, 0, &mut entries).await?;
    scp.finish().await
}

#[allow(clippy::too_many_arguments)]
fn download_entries<'a>(
    scp: &'a mut ScpChannel,
    local_dir: &'a Path,
    on_progress: &'a ProgressHook,
    is_cancelled: &'a CancelHook,
    depth: usize,
    entries: &'a mut usize,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), AdapterError>> + Send + 'a>> {
    Box::pin(async move {
        if depth > MAX_DEPTH {
            return Err(scp_err("scp_limit_exceeded", "SCP depth limit exceeded"));
        }
        while let Some(line) = scp.read_control_line().await? {
            check_cancel(is_cancelled)?;
            if *entries > MAX_ENTRIES {
                return Err(scp_err("scp_limit_exceeded", "SCP entry limit exceeded"));
            }
            *entries += 1;
            match parse_control(&line)? {
                Control::Time { .. } => {
                    scp.write_ack().await?;
                }
                Control::File { size, name, .. } => {
                    let local = safe_join(local_dir, &name)?;
                    scp.write_ack().await?;
                    if let Some(parent) = local.parent() {
                        tokio::fs::create_dir_all(parent).await.map_err(|e| {
                            scp_err("scp_io_error", format!("cannot create local directory: {e}"))
                        })?;
                    }
                    let temp = local.with_file_name(format!(
                        "{}.rabby-scp",
                        local.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                    ));
                    let mut file = tokio::fs::File::create(&temp).await.map_err(|e| {
                        scp_err("scp_io_error", format!("cannot create local file: {e}"))
                    })?;
                    let result: Result<(), AdapterError> = async {
                        let mut left = size;
                        while left > 0 {
                            check_cancel(is_cancelled)?;
                            let chunk = scp.read_exact(left.min(CHUNK_SIZE as u64)).await?;
                            file.write_all(&chunk).await.map_err(|e| {
                                scp_err("scp_io_error", format!("write failed: {e}"))
                            })?;
                            left -= chunk.len() as u64;
                            on_progress(chunk.len() as u64);
                        }
                        match scp.read_byte().await? {
                            Some(0) => Ok(()),
                            _ => Err(scp_err(
                                "scp_protocol_error",
                                "missing terminating NUL after SCP file data",
                            )),
                        }
                    }
                    .await;
                    drop(file);
                    if let Err(e) = result {
                        let _ = tokio::fs::remove_file(&temp).await;
                        return Err(e);
                    }
                    tokio::fs::rename(&temp, &local).await.map_err(|e| {
                        scp_err("scp_io_error", format!("cannot finalize local file: {e}"))
                    })?;
                    scp.write_ack().await?;
                }
                Control::Dir { name, .. } => {
                    let local = safe_join(local_dir, &name)?;
                    tokio::fs::create_dir_all(&local).await.map_err(|e| {
                        scp_err("scp_io_error", format!("cannot create local directory: {e}"))
                    })?;
                    scp.write_ack().await?;
                    Box::pin(download_entries(
                        scp,
                        &local,
                        on_progress,
                        is_cancelled,
                        depth + 1,
                        entries,
                    ))
                    .await?;
                }
                Control::EndDir => {
                    scp.write_ack().await?;
                    return Ok(());
                }
            }
        }
        Ok(())
    })
}

fn safe_join(base: &Path, name: &str) -> Result<PathBuf, AdapterError> {
    super::protocol::validate_entry_name(name)?;
    Ok(base.join(name))
}
