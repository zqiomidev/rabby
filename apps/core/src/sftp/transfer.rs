//! SFTP transfer execution: chunked upload/download, recursive directories,
//! overwrite conflict detection, cancellation, throttled progress and staging.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

use rabby_adapter_ssh::sftp::SftpClient;
use rabby_protocol::{
    Event, SftpStagedPath, SftpTransferDirection, SftpTransferInfo, SftpTransferState,
};
use tokio::{io::AsyncReadExt, sync::broadcast};

use super::model::{safe_local_join, staging_target, SftpRpcError};

const CHUNK_SIZE: u32 = 64 * 1024;
const PROGRESS_INTERVAL_MS: u64 = 150;
const MAX_DEPTH: usize = 32;
const MAX_ENTRIES: usize = 20_000;

const FXF_READ: u32 = 0x0000_0001;
const FXF_WRITE: u32 = 0x0000_0002;
const FXF_CREAT: u32 = 0x0000_0008;
const FXF_TRUNC: u32 = 0x0000_0010;

/// Cooperative cancellation flag for one transfer (or all transfers of a session).
#[derive(Debug, Default)]
pub(crate) struct TransferControl {
    cancelled: AtomicBool,
}

impl TransferControl {
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Throttled progress emitter. Final states are always emitted immediately.
pub(crate) struct Progress {
    info: Arc<Mutex<SftpTransferInfo>>,
    events: broadcast::Sender<Event>,
    control: Arc<TransferControl>,
    /// Internal drag-out staging stays invisible to user transfer progress.
    emit_events: bool,
    last_emit: Mutex<Instant>,
}

impl Progress {
    pub(crate) fn new(
        info: SftpTransferInfo,
        events: broadcast::Sender<Event>,
        control: Arc<TransferControl>,
        emit_events: bool,
    ) -> Self {
        Self {
            info: Arc::new(Mutex::new(info)),
            events,
            control,
            emit_events,
            last_emit: Mutex::new(Instant::now()),
        }
    }

    fn snapshot(&self) -> SftpTransferInfo {
        self.info.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub(crate) fn advance(&self, bytes: u64) {
        {
            let mut info = self.info.lock().unwrap_or_else(|p| p.into_inner());
            info.transferred = info.transferred.saturating_add(bytes);
        }
        let should_emit = {
            let mut last = self.last_emit.lock().unwrap_or_else(|p| p.into_inner());
            if last.elapsed().as_millis() >= u128::from(PROGRESS_INTERVAL_MS) {
                *last = Instant::now();
                true
            } else {
                false
            }
        };
        if should_emit && self.emit_events {
            let _ = self.events.send(Event::SftpTransferProgress(self.snapshot()));
        }
    }

    pub(crate) fn finish(&self, state: SftpTransferState, error: Option<(&'static str, String)>) {
        {
            let mut info = self.info.lock().unwrap_or_else(|p| p.into_inner());
            info.state = state;
            info.error_code = error.as_ref().map(|(c, _)| (*c).to_string());
            info.error_message = error.map(|(_, m)| m);
        }
        if self.emit_events {
            let _ = self.events.send(Event::SftpTransferProgress(self.snapshot()));
        }
    }

    pub(crate) fn check_cancel(&self) -> Result<(), SftpRpcError> {
        if self.control.is_cancelled() {
            return Err(SftpRpcError::new("sftp_cancelled", "transfer cancelled"));
        }
        Ok(())
    }
}

pub(crate) enum TransferKind {
    Upload {
        local_paths: Vec<PathBuf>,
        remote_dir: String,
        overwrite: bool,
    },
    Download {
        remote_paths: Vec<String>,
        local_dir: PathBuf,
        overwrite: bool,
    },
    Stage {
        remote_paths: Vec<String>,
        staging_root: PathBuf,
    },
}

pub(crate) struct TransferJob {
    pub(crate) info: SftpTransferInfo,
    pub(crate) control: Arc<TransferControl>,
    pub(crate) client: Arc<SftpClient>,
    pub(crate) events: broadcast::Sender<Event>,
    pub(crate) kind: TransferKind,
}

impl TransferJob {
    /// Run the transfer to completion, emitting throttled progress and one
    /// final `SftpTransferProgress` event (done / cancelled / error).
    pub(crate) async fn run(self) {
        let emit_events = !matches!(&self.kind, TransferKind::Stage { .. });
        let progress = Progress::new(
            self.info.clone(),
            self.events.clone(),
            Arc::clone(&self.control),
            emit_events,
        );
        let result = match self.kind {
            TransferKind::Upload {
                local_paths,
                remote_dir,
                overwrite,
            } => {
                upload_all(
                    &self.client,
                    &local_paths,
                    &remote_dir,
                    overwrite,
                    &progress,
                )
                .await
            }
            TransferKind::Download {
                remote_paths,
                local_dir,
                overwrite,
            } => {
                download_all(
                    &self.client,
                    &remote_paths,
                    &local_dir,
                    overwrite,
                    &progress,
                )
                .await
            }
            TransferKind::Stage {
                remote_paths,
                staging_root,
            } => {
                stage_all(
                    &self.client,
                    &self.info.session_id,
                    &remote_paths,
                    &staging_root,
                    &progress,
                )
                .await
            }
        };
        match result {
            Ok(()) => progress.finish(SftpTransferState::Done, None),
            Err(e) => {
                let state = if e.code == "sftp_cancelled" {
                    SftpTransferState::Cancelled
                } else {
                    SftpTransferState::Error
                };
                progress.finish(state, Some((e.code, e.message)));
            }
        }
    }
}

/// A scheduled transfer: either SFTP (over a cached session) or SCP (one-shot
/// SSH connection). Both share cancellation, progress events and lifecycle.
pub(crate) enum Job {
    Sftp(TransferJob),
    Scp(ScpJob),
}

impl Job {
    pub(crate) async fn run(self) {
        match self {
            Job::Sftp(job) => job.run().await,
            Job::Scp(job) => job.run().await,
        }
    }
}

/// One-shot SCP transfer job (docs/15 §SCP).
pub(crate) struct ScpJob {
    pub(crate) info: SftpTransferInfo,
    pub(crate) control: Arc<TransferControl>,
    pub(crate) events: broadcast::Sender<Event>,
    pub(crate) spec: rabby_adapter_ssh::SshSpawnSpec,
    pub(crate) resolver: rabby_secrets::SecretResolver,
    pub(crate) kind: ScpJobKind,
}

pub(crate) enum ScpJobKind {
    Upload {
        local_paths: Vec<PathBuf>,
        remote_target: String,
        recursive: bool,
        preserve_times: bool,
    },
    Download {
        remote_paths: Vec<String>,
        local_target: PathBuf,
        recursive: bool,
    },
}

impl ScpJob {
    pub(crate) async fn run(self) {
        use rabby_adapter_ssh::scp::ScpSession;
        let progress = Arc::new(Progress::new(
            self.info.clone(),
            self.events.clone(),
            Arc::clone(&self.control),
            true,
        ));
        let result: Result<(), SftpRpcError> = async {
            let (sink, recursive, remote_paths) = match &self.kind {
                ScpJobKind::Upload { remote_target, recursive, .. } => {
                    (true, *recursive, vec![remote_target.clone()])
                }
                ScpJobKind::Download { remote_paths, recursive, .. } => {
                    (false, *recursive, remote_paths.clone())
                }
            };
            let mut session = ScpSession::connect(
                &self.spec,
                &self.resolver,
                sink,
                recursive,
                matches!(self.kind, ScpJobKind::Upload { preserve_times: true, .. }),
                &remote_paths,
            )
            .await
            .map_err(map_adapter)?;
            let out = match self.kind {
                ScpJobKind::Upload { local_paths, recursive, preserve_times, .. } => {
                    let on_progress: Arc<dyn Fn(u64) + Send + Sync> = {
                        let p = Arc::clone(&progress);
                        Arc::new(move |bytes| p.advance(bytes))
                    };
                    let is_cancelled: Arc<dyn Fn() -> bool + Send + Sync> = {
                        let c = Arc::clone(&self.control);
                        Arc::new(move || c.is_cancelled())
                    };
                    session.run_upload(&local_paths, recursive, preserve_times, on_progress, is_cancelled).await
                }
                ScpJobKind::Download { local_target, .. } => {
                    let on_progress: Arc<dyn Fn(u64) + Send + Sync> = {
                        let p = Arc::clone(&progress);
                        Arc::new(move |bytes| p.advance(bytes))
                    };
                    let is_cancelled: Arc<dyn Fn() -> bool + Send + Sync> = {
                        let c = Arc::clone(&self.control);
                        Arc::new(move || c.is_cancelled())
                    };
                    session.run_download(&local_target, on_progress, is_cancelled).await
                }
            };
            session.disconnect().await;
            out.map_err(map_adapter)
        }
        .await;
        match result {
            Ok(()) => progress.finish(SftpTransferState::Done, None),
            Err(e) => {
                let state = if e.code == "scp_cancelled" || e.code == "sftp_cancelled" {
                    SftpTransferState::Cancelled
                } else {
                    SftpTransferState::Error
                };
                progress.finish(state, Some((e.code, e.message)));
            }
        }
    }
}

/// Estimate total bytes for a transfer (bounded work; failure falls back to 0).
pub(crate) async fn estimate_upload_total(paths: &[PathBuf]) -> u64 {
    let mut total = 0u64;
    let mut entries = 0usize;
    for path in paths {
        total = total.saturating_add(
            estimate_local_size(path, 0, &mut entries)
                .await
                .unwrap_or(0),
        );
    }
    total
}

fn estimate_local_size<'a>(
    path: &'a Path,
    depth: usize,
    entries: &'a mut usize,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<u64>> + Send + 'a>> {
    Box::pin(async move {
        if depth > MAX_DEPTH || *entries > MAX_ENTRIES {
            return Ok(0);
        }
        let meta = tokio::fs::metadata(path).await?;
        *entries += 1;
        if !meta.is_dir() {
            return Ok(meta.len());
        }
        let mut rd = tokio::fs::read_dir(path).await?;
        let mut sum = 0u64;
        while let Some(entry) = rd.next_entry().await? {
            sum = sum.saturating_add(
                estimate_local_size(&entry.path(), depth + 1, entries)
                    .await
                    .unwrap_or(0),
            );
        }
        Ok(sum)
    })
}

pub(crate) async fn estimate_download_total(client: &SftpClient, paths: &[String]) -> u64 {
    let mut total = 0u64;
    let mut entries = 0usize;
    for path in paths {
        total = total.saturating_add(
            estimate_remote_size(client, path, 0, &mut entries)
                .await
                .unwrap_or(0),
        );
    }
    total
}

async fn estimate_remote_size(
    client: &SftpClient,
    path: &str,
    depth: usize,
    entries: &mut usize,
) -> Result<u64, SftpRpcError> {
    if depth > MAX_DEPTH || *entries > MAX_ENTRIES {
        return Ok(0);
    }
    let attrs = client.stat(path, false).await.map_err(map_adapter)?;
    *entries += 1;
    if !attrs.is_dir() {
        return Ok(attrs.size);
    }
    let mut sum = 0u64;
    for entry in client.readdir(path).await.map_err(map_adapter)? {
        if entry.is_symlink {
            continue;
        }
        sum = sum.saturating_add(
            Box::pin(estimate_remote_size(client, &entry.path, depth + 1, entries))
                .await
                .unwrap_or(0),
        );
    }
    Ok(sum)
}

fn map_adapter(e: rabby_adapter_ssh::AdapterError) -> SftpRpcError {
    SftpRpcError {
        code: e.code(),
        message: e.to_string(),
    }
}

fn remote_join(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

async fn upload_all(
    client: &SftpClient,
    paths: &[PathBuf],
    remote_dir: &str,
    overwrite: bool,
    progress: &Progress,
) -> Result<(), SftpRpcError> {
    for local in paths {
        progress.check_cancel()?;
        let meta = tokio::fs::metadata(local)
            .await
            .map_err(|e| SftpRpcError::new("sftp_not_found", format!("cannot read local path: {e}")))?;
        let name = local
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| SftpRpcError::new("sftp_invalid_path", "invalid local file name"))?;
        let remote = remote_join(remote_dir, name);
        if meta.is_dir() {
            upload_dir(client, local, &remote, overwrite, progress, 0).await?;
        } else {
            upload_file(client, local, &remote, overwrite, progress).await?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn upload_dir(
    client: &SftpClient,
    local_dir: &Path,
    remote_dir: &str,
    overwrite: bool,
    progress: &Progress,
    depth: usize,
) -> Result<(), SftpRpcError> {
    if depth > MAX_DEPTH {
        return Err(SftpRpcError::new("sftp_limit_exceeded", "directory depth limit exceeded"));
    }
    if client.stat(remote_dir, true).await.is_err() {
        client.mkdir(remote_dir).await.map_err(map_adapter)?;
    }
    let mut rd = tokio::fs::read_dir(local_dir)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot read local directory: {e}")))?;
    while let Some(entry) = rd
        .next_entry()
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot read local directory: {e}")))?
    {
        progress.check_cancel()?;
        let name = entry
            .file_name()
            .to_str()
            .ok_or_else(|| SftpRpcError::new("sftp_invalid_path", "non-UTF-8 local file name"))?
            .to_string();
        let child_local = entry.path();
        let child_remote = remote_join(remote_dir, &name);
        let meta = entry
            .metadata()
            .await
            .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot stat local entry: {e}")))?;
        if meta.is_dir() {
            Box::pin(upload_dir(client, &child_local, &child_remote, overwrite, progress, depth + 1)).await?;
        } else {
            upload_file(client, &child_local, &child_remote, overwrite, progress).await?;
        }
    }
    Ok(())
}

async fn upload_file(
    client: &SftpClient,
    local: &Path,
    remote: &str,
    overwrite: bool,
    progress: &Progress,
) -> Result<(), SftpRpcError> {
    let exists = client.stat(remote, true).await.is_ok();
    if exists && !overwrite {
        return Err(SftpRpcError::new(
            "sftp_conflict",
            "target already exists (use overwrite to replace)",
        ));
    }
    let temp = format!("{}.rabby-upload", remote);
    let handle = client
        .open(&temp, FXF_WRITE | FXF_CREAT | FXF_TRUNC)
        .await
        .map_err(map_adapter)?;
    let mut file = tokio::fs::File::open(local)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot open local file: {e}")))?;
    let mut offset = 0u64;
    let mut buf = vec![0u8; CHUNK_SIZE as usize];
    let result: Result<(), SftpRpcError> = async {
        loop {
            progress.check_cancel()?;
            let n = file
                .read(&mut buf)
                .await
                .map_err(|e| SftpRpcError::new("sftp_io_error", format!("read failed: {e}")))?;
            if n == 0 {
                break;
            }
            client
                .write(&handle, offset, &buf[..n])
                .await
                .map_err(map_adapter)?;
            offset += n as u64;
            progress.advance(n as u64);
        }
        Ok(())
    }
    .await;
    let close_result = client.close(&handle).await.map_err(map_adapter);
    if let Err(e) = result {
        let _ = client.remove(&temp).await;
        return Err(e);
    }
    close_result?;
    if exists {
        client.remove(remote).await.map_err(map_adapter)?;
    }
    if let Err(e) = client.rename(&temp, remote).await {
        let _ = client.remove(&temp).await;
        return Err(map_adapter(e));
    }
    Ok(())
}

async fn download_all(
    client: &SftpClient,
    paths: &[String],
    local_dir: &Path,
    overwrite: bool,
    progress: &Progress,
) -> Result<(), SftpRpcError> {
    for remote in paths {
        progress.check_cancel()?;
        let name = remote.rsplit('/').next().unwrap_or("");
        let local = safe_local_join(local_dir, name).ok_or_else(|| {
            SftpRpcError::new("sftp_invalid_path", "invalid remote file name")
        })?;
        let attrs = client.stat(remote, false).await.map_err(map_adapter)?;
        if attrs.is_dir() {
            download_dir(client, remote, &local, overwrite, progress, 0).await?;
        } else {
            download_file(client, remote, &local, overwrite, progress).await?;
        }
    }
    Ok(())
}

async fn download_dir(
    client: &SftpClient,
    remote_dir: &str,
    local_dir: &Path,
    overwrite: bool,
    progress: &Progress,
    depth: usize,
) -> Result<(), SftpRpcError> {
    if depth > MAX_DEPTH {
        return Err(SftpRpcError::new("sftp_limit_exceeded", "directory depth limit exceeded"));
    }
    tokio::fs::create_dir_all(local_dir)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot create local directory: {e}")))?;
    for entry in client.readdir(remote_dir).await.map_err(map_adapter)? {
        progress.check_cancel()?;
        if entry.is_symlink {
            continue;
        }
        let local = safe_local_join(local_dir, &entry.name).ok_or_else(|| {
            SftpRpcError::new("sftp_invalid_path", "invalid remote entry name")
        })?;
        if entry.is_dir {
            Box::pin(download_dir(client, &entry.path, &local, overwrite, progress, depth + 1)).await?;
        } else {
            download_file(client, &entry.path, &local, overwrite, progress).await?;
        }
    }
    Ok(())
}

/// Stream a remote handle into a local file using a bounded READ window.
/// Preserves chunk order, offset progression, cancellation checks, throttled
/// progress and EOF semantics while hiding per-chunk SFTP RTT behind
/// `READ_WINDOW` outstanding requests (≤ 512 KiB in flight by default).
const READ_WINDOW: usize = 8;

async fn read_handle_to_file(
    client: &SftpClient,
    handle: &str,
    file: &mut tokio::fs::File,
    progress: &Progress,
) -> Result<(), SftpRpcError> {
    use tokio::io::AsyncWriteExt;
    let mut offset = 0u64;
    loop {
        progress.check_cancel()?;
        let chunks = client
            .read_window(handle, offset, CHUNK_SIZE, READ_WINDOW)
            .await
            .map_err(map_adapter)?;
        let mut eof = false;
        for chunk in chunks {
            if chunk.is_empty() {
                eof = true;
                break;
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| SftpRpcError::new("sftp_io_error", format!("write failed: {e}")))?;
            offset += chunk.len() as u64;
            progress.advance(chunk.len() as u64);
        }
        if eof {
            break;
        }
    }
    Ok(())
}

async fn download_file(
    client: &SftpClient,
    remote: &str,
    local: &Path,
    overwrite: bool,
    progress: &Progress,
) -> Result<(), SftpRpcError> {
    if local.exists() && !overwrite {
        return Err(SftpRpcError::new(
            "sftp_conflict",
            "local target already exists (use overwrite to replace)",
        ));
    }
    if let Some(parent) = local.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| {
            SftpRpcError::new("sftp_io_error", format!("cannot create local directory: {e}"))
        })?;
    }
    let temp = local.with_file_name(format!(
        "{}.rabby-download",
        local.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    let handle = client.open(remote, FXF_READ).await.map_err(map_adapter)?;
    let mut file = tokio::fs::File::create(&temp)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot create local file: {e}")))?;
    let result = read_handle_to_file(client, &handle, &mut file, progress).await;
    let close_result = client.close(&handle).await.map_err(map_adapter);
    drop(file);
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(e);
    }
    close_result?;
    if local.exists() {
        tokio::fs::remove_file(local)
            .await
            .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot replace local file: {e}")))?;
    }
    tokio::fs::rename(&temp, local)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot finalize local file: {e}")))?;
    Ok(())
}

async fn stage_all(
    client: &SftpClient,
    session_id: &str,
    paths: &[String],
    staging_root: &Path,
    progress: &Progress,
) -> Result<(), SftpRpcError> {
    for remote in paths {
        progress.check_cancel()?;
        let local = staging_target(staging_root, session_id, remote);
        let attrs = client.stat(remote, false).await.map_err(map_adapter)?;
        if attrs.is_dir() {
            stage_dir(client, session_id, remote, &local, staging_root, progress, 0).await?;
        } else {
            stage_file(client, remote, &local, progress).await?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn stage_dir(
    client: &SftpClient,
    session_id: &str,
    remote_dir: &str,
    local_dir: &Path,
    staging_root: &Path,
    progress: &Progress,
    depth: usize,
) -> Result<(), SftpRpcError> {
    if depth > MAX_DEPTH {
        return Err(SftpRpcError::new("sftp_limit_exceeded", "directory depth limit exceeded"));
    }
    tokio::fs::create_dir_all(local_dir)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot create staging directory: {e}")))?;
    for entry in client.readdir(remote_dir).await.map_err(map_adapter)? {
        progress.check_cancel()?;
        if entry.is_symlink {
            continue;
        }
        let child_local = staging_target(staging_root, session_id, &entry.path);
        if entry.is_dir {
            Box::pin(stage_dir(
                client,
                session_id,
                &entry.path,
                &child_local,
                staging_root,
                progress,
                depth + 1,
            ))
            .await?;
        } else {
            stage_file(client, &entry.path, &child_local, progress).await?;
        }
    }
    Ok(())
}

async fn stage_file(
    client: &SftpClient,
    remote: &str,
    local: &Path,
    progress: &Progress,
) -> Result<(), SftpRpcError> {
    if let Some(parent) = local.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|e| {
            SftpRpcError::new("sftp_io_error", format!("cannot create staging directory: {e}"))
        })?;
    }
    let temp = local.with_file_name(format!(
        "{}.rabby-stage",
        local.file_name().and_then(|n| n.to_str()).unwrap_or("file")
    ));
    let handle = client.open(remote, FXF_READ).await.map_err(map_adapter)?;
    let mut file = tokio::fs::File::create(&temp)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot stage file: {e}")))?;
    let result = read_handle_to_file(client, &handle, &mut file, progress).await;
    let close_result = client.close(&handle).await.map_err(map_adapter);
    drop(file);
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(e);
    }
    close_result?;
    if local.exists() {
        tokio::fs::remove_file(local)
            .await
            .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot replace staged file: {e}")))?;
    }
    tokio::fs::rename(&temp, local)
        .await
        .map_err(|e| SftpRpcError::new("sftp_io_error", format!("cannot finalize staged file: {e}")))?;
    Ok(())
}

/// Map staged remote paths to real on-disk paths for `ExternalDragPayload`.
pub(crate) async fn staged_entries(
    session_id: &str,
    paths: &[String],
    staging_root: &Path,
) -> Vec<SftpStagedPath> {
    let mut out = Vec::new();
    for remote in paths {
        let local = staging_target(staging_root, session_id, remote);
        let is_dir = tokio::fs::metadata(&local)
            .await
            .map(|m| m.is_dir())
            .unwrap_or(false);
        out.push(SftpStagedPath {
            remote_path: remote.clone(),
            local_path: local.to_string_lossy().to_string(),
            is_dir,
        });
    }
    out
}

/// Direction label used for transfer info display.
pub(crate) fn direction_of(kind: &TransferKind) -> SftpTransferDirection {
    match kind {
        TransferKind::Upload { .. } => SftpTransferDirection::Upload,
        TransferKind::Download { .. } | TransferKind::Stage { .. } => {
            SftpTransferDirection::Download
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_info() -> SftpTransferInfo {
        SftpTransferInfo {
            transfer_id: "t-test".into(),
            session_id: "s-test".into(),
            direction: SftpTransferDirection::Download,
            source: "/home/u/a.txt".into(),
            target: "C:/tmp".into(),
            transferred: 0,
            total: 10,
            state: SftpTransferState::Running,
            error_code: None,
            error_message: None,
        }
    }

    #[test]
    fn internal_stage_progress_never_emits_user_transfer_events() {
        let (tx, mut rx) = broadcast::channel(8);
        let progress = Progress::new(
            sample_info(),
            tx,
            Arc::new(TransferControl::default()),
            false,
        );
        progress.advance(10);
        progress.finish(SftpTransferState::Done, None);
        assert!(
            rx.try_recv().is_err(),
            "internal staging must not broadcast transfer progress"
        );
    }

    #[test]
    fn user_transfer_progress_still_emits_terminal_state() {
        let (tx, mut rx) = broadcast::channel(8);
        let progress = Progress::new(
            sample_info(),
            tx,
            Arc::new(TransferControl::default()),
            true,
        );
        progress.finish(SftpTransferState::Done, None);
        match rx.try_recv() {
            Ok(Event::SftpTransferProgress(info)) => {
                assert_eq!(info.state, SftpTransferState::Done);
            }
            other => panic!("expected terminal progress event, got {other:?}"),
        }
    }
}
