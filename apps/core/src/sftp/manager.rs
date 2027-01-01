//! Core-side SFTP lifecycle manager: one independent SSH/SFTP connection per
//! active SSH session, bounded concurrent transfers, cancellation and cleanup.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, RwLock,
    },
};

use rabby_adapter_ssh::{
    sftp::{SftpClient, SftpSession},
    SshSpawnSpec,
};
use rabby_protocol::{
    Event, SftpFileEntry, SftpStagedPath, SftpTransferInfo, SftpTransferState,
};
use rabby_secrets::SecretResolver;
use tokio::sync::{broadcast, Semaphore};

use super::{
    model::{staging_root, validate_local_path, SftpRpcError},
    transfer::{
        direction_of, estimate_download_total, estimate_upload_total, staged_entries,
        Job, ScpJob, ScpJobKind, TransferControl, TransferJob, TransferKind,
    },
};

const MAX_CONCURRENT_TRANSFERS: usize = 2;
const MAX_PENDING_TRANSFERS: usize = 8;
/// Internal drag-out staging runs on its own single slot so it never consumes
/// user transfer capacity, never appears in `sftp.transfers` and never emits
/// user-visible transfer progress events (docs/15 §5/§7).
const MAX_PENDING_STAGE_TRANSFERS: usize = 4;

/// Manages SFTP sessions and transfers for Core (docs/15 §3).
pub struct SftpManager {
    sessions: RwLock<HashMap<String, Arc<SftpSession>>>,
    /// Sessions whose SSH server explicitly rejected the `sftp` subsystem.
    /// Negative-cached until the session closes/reconnects so retries return
    /// the stable `sftp_unsupported` error immediately instead of reconnecting.
    unsupported: RwLock<HashMap<String, String>>,
    /// Monotonic per-session lifecycle generation bumped by `close_session`
    /// (session close/reconnect). A slow SFTP connect that completes after a
    /// reconnect/close must not repopulate the connection or unsupported cache.
    generations: Mutex<HashMap<String, u64>>,
    transfers: Arc<Mutex<HashMap<String, Arc<TransferControl>>>>,
    active_infos: Arc<Mutex<HashMap<String, SftpTransferInfo>>>,
    events: broadcast::Sender<Event>,
    staging_root: PathBuf,
    semaphore: Arc<Semaphore>,
    pending: Arc<AtomicUsize>,
    stage_semaphore: Arc<Semaphore>,
    stage_pending: Arc<AtomicUsize>,
    next_transfer_id: AtomicU64,
}

impl SftpManager {
    pub fn new(events: broadcast::Sender<Event>) -> Self {
        Self::with_staging_root(events, staging_root())
    }

    pub fn with_staging_root(events: broadcast::Sender<Event>, staging_root: PathBuf) -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            unsupported: RwLock::new(HashMap::new()),
            generations: Mutex::new(HashMap::new()),
            transfers: Arc::new(Mutex::new(HashMap::new())),
            active_infos: Arc::new(Mutex::new(HashMap::new())),
            events,
            staging_root,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSFERS)),
            pending: Arc::new(AtomicUsize::new(0)),
            stage_semaphore: Arc::new(Semaphore::new(1)),
            stage_pending: Arc::new(AtomicUsize::new(0)),
            next_transfer_id: AtomicU64::new(1),
        }
    }

    fn unsupported_error(&self, session_id: &str) -> Option<SftpRpcError> {
        self.unsupported
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .cloned()
            .map(|message| SftpRpcError::new("sftp_unsupported", message))
    }

    fn generation(&self, session_id: &str) -> u64 {
        self.generations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .copied()
            .unwrap_or(0)
    }

    fn bump_generation(&self, session_id: &str) -> u64 {
        let mut generations = self.generations.lock().unwrap_or_else(|p| p.into_inner());
        let entry = generations.entry(session_id.to_string()).or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    }

    fn cache_unsupported_if_generation(&self, session_id: &str, generation: u64, message: String) {
        if self.generation(session_id) != generation {
            return;
        }
        self.unsupported
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(session_id.to_string(), message);
    }

    fn remove_session_if_client(
        &self,
        session_id: &str,
        client: &Arc<SftpClient>,
    ) -> Option<Arc<SftpSession>> {
        let mut sessions = self.sessions.write().unwrap_or_else(|p| p.into_inner());
        let matches = sessions
            .get(session_id)
            .is_some_and(|session| Arc::ptr_eq(&session.client(), client));
        if matches {
            sessions.remove(session_id)
        } else {
            None
        }
    }

    async fn invalidate_if_connection_error(
        &self,
        session_id: &str,
        client: &Arc<SftpClient>,
        error: &SftpRpcError,
    ) {
        if matches!(
            error.code,
            "sftp_connection_lost" | "sftp_io_error" | "sftp_protocol_error"
        ) {
            if let Some(session) = self.remove_session_if_client(session_id, client) {
                session.disconnect().await;
            }
        }
    }

    async fn session(&self, session_id: &str) -> Result<Arc<SftpSession>, SftpRpcError> {
        if let Some(err) = self.unsupported_error(session_id) {
            return Err(err);
        }
        let existing = self
            .sessions
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .cloned();
        match existing {
            Some(session) if !session.client().is_closed() => Ok(session),
            Some(session) => {
                let client = session.client();
                if let Some(removed) = self.remove_session_if_client(session_id, &client) {
                    removed.disconnect().await;
                }
                Err(SftpRpcError::new(
                    "sftp_connection_lost",
                    "SFTP connection was lost; reopen SFTP to reconnect",
                ))
            }
            None => Err(SftpRpcError::new(
                "sftp_unavailable",
                "SFTP is not open for this session (only SSH sessions support SFTP)",
            )),
        }
    }

    async fn connect_session(
        &self,
        session_id: &str,
        generation: u64,
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
    ) -> Result<Arc<SftpSession>, SftpRpcError> {
        let session = match SftpSession::connect(spec, resolver).await {
            Ok(session) => Arc::new(session),
            Err(e) => {
                if self.generation(session_id) != generation {
                    return Err(SftpRpcError::new(
                        "sftp_cancelled",
                        "SFTP open was cancelled because the session closed or reconnected",
                    ));
                }
                let code = e.code();
                let message = e.to_string();
                if code == "sftp_unsupported" {
                    self.cache_unsupported_if_generation(session_id, generation, message.clone());
                }
                return Err(SftpRpcError { code, message });
            }
        };
        if self.generation(session_id) != generation {
            session.disconnect().await;
            return Err(SftpRpcError::new(
                "sftp_cancelled",
                "SFTP open was cancelled because the session closed or reconnected",
            ));
        }
        self.sessions
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(session_id.to_string(), Arc::clone(&session));
        Ok(session)
    }

    /// Lazily establish the SFTP connection for an SSH session and return the
    /// initial directory listing (home directory via `realpath(".")`).
    pub async fn open(
        &self,
        session_id: &str,
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
    ) -> Result<(String, Vec<SftpFileEntry>), SftpRpcError> {
        if let Some(err) = self.unsupported_error(session_id) {
            return Err(err);
        }
        let generation = self.generation(session_id);
        let existing = self
            .sessions
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .cloned();
        let session = match existing {
            Some(session) if !session.client().is_closed() => session,
            Some(session) => {
                let client = session.client();
                if let Some(removed) = self.remove_session_if_client(session_id, &client) {
                    removed.disconnect().await;
                }
                self.connect_session(session_id, generation, spec, resolver).await?
            }
            None => self.connect_session(session_id, generation, spec, resolver).await?,
        };
        let client = session.client();
        let result: Result<(String, Vec<SftpFileEntry>), SftpRpcError> = async {
            let home = client.realpath(".").await.map_err(map_adapter)?;
            let files = client.readdir(&home).await.map_err(map_adapter)?;
            Ok((home, to_entries(files)))
        }
        .await;
        if let Err(err) = &result {
            self.invalidate_if_connection_error(session_id, &client, err).await;
        }
        result
    }

    pub async fn list(&self, session_id: &str, path: &str) -> Result<Vec<SftpFileEntry>, SftpRpcError> {
        let session = self.session(session_id).await?;
        let client = session.client();
        let result = client.readdir(path).await.map_err(map_adapter).map(to_entries);
        if let Err(err) = &result {
            self.invalidate_if_connection_error(session_id, &client, err).await;
        }
        result
    }

    pub async fn mkdir(&self, session_id: &str, path: &str) -> Result<(), SftpRpcError> {
        let session = self.session(session_id).await?;
        let client = session.client();
        let result = client.mkdir(path).await.map_err(map_adapter);
        if let Err(err) = &result {
            self.invalidate_if_connection_error(session_id, &client, err).await;
        }
        result
    }

    pub async fn rename(
        &self,
        session_id: &str,
        from: &str,
        to: &str,
        overwrite: bool,
    ) -> Result<(), SftpRpcError> {
        let session = self.session(session_id).await?;
        let client = session.client();
        let result = async {
            if overwrite && client.stat(to, true).await.is_ok() {
                let attrs = client.stat(to, false).await.map_err(map_adapter)?;
                if attrs.is_dir() {
                    delete_recursive(&client, to, 0).await?;
                } else {
                    client.remove(to).await.map_err(map_adapter)?;
                }
            }
            client.rename(from, to).await.map_err(map_adapter)
        }
        .await;
        if let Err(err) = &result {
            self.invalidate_if_connection_error(session_id, &client, err).await;
        }
        result
    }

    pub async fn delete(
        &self,
        session_id: &str,
        path: &str,
        recursive: bool,
    ) -> Result<(), SftpRpcError> {
        let session = self.session(session_id).await?;
        let client = session.client();
        let result = async {
            let attrs = client.stat(path, false).await.map_err(map_adapter)?;
            if attrs.is_dir() {
                if recursive {
                    delete_recursive(&client, path, 0).await
                } else {
                    // Non-empty directories fail with a clear SFTP error (empty dirs succeed).
                    client.rmdir(path).await.map_err(map_adapter)
                }
            } else {
                client.remove(path).await.map_err(map_adapter)
            }
        }
        .await;
        if let Err(err) = &result {
            self.invalidate_if_connection_error(session_id, &client, err).await;
        }
        result
    }

    pub async fn upload(
        &self,
        session_id: &str,
        local_paths: &[String],
        remote_dir: &str,
        overwrite: bool,
    ) -> Result<SftpTransferInfo, SftpRpcError> {
        let session = self.session(session_id).await?;
        let client = session.client();
        if local_paths.is_empty() {
            return Err(SftpRpcError::new("sftp_invalid_path", "no local paths provided"));
        }
        let paths = local_paths
            .iter()
            .map(|p| validate_local_path(p))
            .collect::<Result<Vec<_>, _>>()?;
        let total = estimate_upload_total(&paths).await;
        let source = paths
            .first()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let kind = TransferKind::Upload {
            local_paths: paths,
            remote_dir: remote_dir.to_string(),
            overwrite,
        };
        let info = self.new_info(session_id, direction_of(&kind), source, remote_dir, total);
        self.start_transfer(info, client, kind).await
    }

    pub async fn download(
        &self,
        session_id: &str,
        remote_paths: &[String],
        local_dir: &str,
        overwrite: bool,
    ) -> Result<SftpTransferInfo, SftpRpcError> {
        let session = self.session(session_id).await?;
        let client = session.client();
        if remote_paths.is_empty() {
            return Err(SftpRpcError::new("sftp_invalid_path", "no remote paths provided"));
        }
        let local = validate_local_path(local_dir)?;
        let total = estimate_download_total(&client, remote_paths).await;
        if client.is_closed() {
            let lost = SftpRpcError::new(
                "sftp_connection_lost",
                "SFTP connection was lost while preparing the download",
            );
            self.invalidate_if_connection_error(session_id, &client, &lost).await;
            return Err(lost);
        }
        let kind = TransferKind::Download {
            remote_paths: remote_paths.to_vec(),
            local_dir: local.clone(),
            overwrite,
        };
        let info = self.new_info(
            session_id,
            direction_of(&kind),
            remote_paths.first().cloned().unwrap_or_default(),
            &local.to_string_lossy(),
            total,
        );
        self.start_transfer(info, client, kind).await
    }

    /// Stage remote files/directories into `<data-root>/cache/sftp-drag` so GUI
    /// can hand real local paths to the platform outbound drag API.
    ///
    /// Staging is internal and must not block interactive RPCs: it never runs
    /// the recursive size estimate inline, bypasses the per-connection request
    /// queue (`rpc::sftp_request_serialized`), uses its own single transfer
    /// slot, is excluded from `active_transfers`, and emits no user-visible
    /// `SftpTransferProgress` events.
    pub async fn stage_download(
        &self,
        session_id: &str,
        remote_paths: &[String],
    ) -> Result<Vec<SftpStagedPath>, SftpRpcError> {
        let session = self.session(session_id).await?;
        let client = session.client();
        if remote_paths.is_empty() {
            return Err(SftpRpcError::new("sftp_invalid_path", "no remote paths provided"));
        }
        if client.is_closed() {
            let lost = SftpRpcError::new(
                "sftp_connection_lost",
                "SFTP connection was lost while preparing the staging download",
            );
            self.invalidate_if_connection_error(session_id, &client, &lost).await;
            return Err(lost);
        }
        let kind = TransferKind::Stage {
            remote_paths: remote_paths.to_vec(),
            staging_root: self.staging_root.clone(),
        };
        let info = self.new_info(
            session_id,
            direction_of(&kind),
            remote_paths.first().cloned().unwrap_or_default(),
            "sftp-drag",
            0,
        );
        let job = Job::Sftp(TransferJob {
            info: info.clone(),
            control: Arc::new(TransferControl::default()),
            client,
            events: self.events.clone(),
            kind,
        });
        self.schedule(info, job, true)?;
        // Staged local paths are deterministic; compute them immediately so GUI
        // can bind them to drag payloads as soon as the stage transfer finishes.
        let entries = staged_entries(session_id, remote_paths, &self.staging_root).await;
        Ok(entries)
    }

    /// Copy local files/directories to a remote target via SCP v1 (`scp -t`).
    pub async fn scp_upload(
        &self,
        session_id: &str,
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
        local_paths: &[String],
        remote_target: &str,
        recursive: bool,
        preserve_times: bool,
    ) -> Result<SftpTransferInfo, SftpRpcError> {
        if local_paths.is_empty() {
            return Err(SftpRpcError::new("scp_invalid_path", "no local paths provided"));
        }
        let paths = local_paths
            .iter()
            .map(|p| validate_local_path(p))
            .collect::<Result<Vec<_>, _>>()?;
        let total = estimate_upload_total(&paths).await;
        let info = self.new_info(
            session_id,
            rabby_protocol::SftpTransferDirection::Upload,
            paths
                .first()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            remote_target,
            total,
        );
        let job = Job::Scp(ScpJob {
            info: info.clone(),
            control: Arc::new(TransferControl::default()),
            events: self.events.clone(),
            spec: spec.clone(),
            resolver: resolver.clone(),
            kind: ScpJobKind::Upload {
                local_paths: paths,
                remote_target: remote_target.to_string(),
                recursive,
                preserve_times,
            },
        });
        self.schedule(info, job, false)
    }

    /// Copy remote files/directories into a local directory via SCP v1 (`scp -f`).
    pub async fn scp_download(
        &self,
        session_id: &str,
        spec: &SshSpawnSpec,
        resolver: &SecretResolver,
        remote_paths: &[String],
        local_target: &str,
        recursive: bool,
    ) -> Result<SftpTransferInfo, SftpRpcError> {
        if remote_paths.is_empty() {
            return Err(SftpRpcError::new("scp_invalid_path", "no remote paths provided"));
        }
        let local = validate_local_path(local_target)?;
        let info = self.new_info(
            session_id,
            rabby_protocol::SftpTransferDirection::Download,
            remote_paths.first().cloned().unwrap_or_default(),
            &local.to_string_lossy(),
            0,
        );
        let job = Job::Scp(ScpJob {
            info: info.clone(),
            control: Arc::new(TransferControl::default()),
            events: self.events.clone(),
            spec: spec.clone(),
            resolver: resolver.clone(),
            kind: ScpJobKind::Download {
                remote_paths: remote_paths.to_vec(),
                local_target: local,
                recursive,
            },
        });
        self.schedule(info, job, false)
    }

    fn new_info(
        &self,
        session_id: &str,
        direction: rabby_protocol::SftpTransferDirection,
        source: String,
        target: &str,
        total: u64,
    ) -> SftpTransferInfo {
        let id = format!(
            "t-{}",
            self.next_transfer_id.fetch_add(1, Ordering::Relaxed)
        );
        SftpTransferInfo {
            transfer_id: id,
            session_id: session_id.to_string(),
            direction,
            source,
            target: target.to_string(),
            transferred: 0,
            total,
            state: SftpTransferState::Running,
            error_code: None,
            error_message: None,
        }
    }

    async fn start_transfer(
        &self,
        info: SftpTransferInfo,
        client: Arc<rabby_adapter_ssh::sftp::SftpClient>,
        kind: TransferKind,
    ) -> Result<SftpTransferInfo, SftpRpcError> {
        let job = Job::Sftp(TransferJob {
            info: info.clone(),
            control: Arc::new(TransferControl::default()),
            client,
            events: self.events.clone(),
            kind,
        });
        self.schedule(info, job, false)
    }

    fn schedule(
        &self,
        info: SftpTransferInfo,
        job: Job,
        internal: bool,
    ) -> Result<SftpTransferInfo, SftpRpcError> {
        if internal {
            if self.stage_pending.load(Ordering::SeqCst) >= MAX_PENDING_STAGE_TRANSFERS {
                return Err(SftpRpcError::new(
                    "sftp_limit_exceeded",
                    "too many pending SFTP staging transfers",
                ));
            }
        } else if self.pending.load(Ordering::SeqCst) >= MAX_PENDING_TRANSFERS {
            return Err(SftpRpcError::new(
                "sftp_limit_exceeded",
                "too many pending SFTP transfers",
            ));
        }
        let control = Arc::clone(&job_control(&job));
        let key = format!("{}:{}", info.session_id, info.transfer_id);
        self.transfers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.clone(), Arc::clone(&control));
        if internal {
            self.stage_pending.fetch_add(1, Ordering::SeqCst);
        } else {
            self.active_infos
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(key.clone(), info.clone());
            self.pending.fetch_add(1, Ordering::SeqCst);
        }

        let semaphore = if internal {
            Arc::clone(&self.stage_semaphore)
        } else {
            Arc::clone(&self.semaphore)
        };
        let transfers = Arc::clone(&self.transfers);
        let pending = Arc::clone(&self.pending);
        let active_infos = Arc::clone(&self.active_infos);
        let stage_pending = Arc::clone(&self.stage_pending);
        tokio::spawn(async move {
            let _permit = semaphore.acquire_owned().await;
            job.run().await;
            let _ = transfers.lock().unwrap_or_else(|p| p.into_inner()).remove(&key);
            if internal {
                stage_pending.fetch_sub(1, Ordering::SeqCst);
            } else {
                let _ = active_infos.lock().unwrap_or_else(|p| p.into_inner()).remove(&key);
                pending.fetch_sub(1, Ordering::SeqCst);
            }
        });
        Ok(info)
    }

    pub fn cancel(&self, session_id: &str, transfer_id: &str) -> Result<(), SftpRpcError> {
        let key = format!("{session_id}:{transfer_id}");
        let control = self
            .transfers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key)
            .cloned()
            .ok_or_else(|| SftpRpcError::new("sftp_not_found", "transfer not found"))?;
        control.cancel();
        Ok(())
    }

    pub fn active_transfers(&self, session_id: &str) -> Vec<SftpTransferInfo> {
        let prefix = format!("{session_id}:");
        self.active_infos
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// Close one session's SFTP connection, cancel its transfers and remove
    /// its staging directory. Idempotent. Also clears any negative
    /// `sftp_unsupported` cache for the session (e.g. before/after reconnect).
    pub async fn close_session(&self, session_id: &str) {
        // Invalidate any in-flight SFTP connect for this session before
        // clearing caches: a late success/failure must not repopulate them.
        self.bump_generation(session_id);
        self.unsupported
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(session_id);
        let prefix = format!("{session_id}:");
        {
            let mut active = self.active_infos.lock().unwrap_or_else(|p| p.into_inner());
            active.retain(|k, _| !k.starts_with(&prefix));
            let transfers = self.transfers.lock().unwrap_or_else(|p| p.into_inner());
            let keys: Vec<String> = transfers
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .cloned()
                .collect();
            for key in keys {
                if let Some(control) = transfers.get(&key) {
                    control.cancel();
                }
            }
        }
        let session = self
            .sessions
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(session_id);
        if let Some(session) = session {
            session.disconnect().await;
        }
        let staging_dir = self.staging_root.join(format!(
            "s-{}",
            super::model::path_hash(session_id)
        ));
        let _ = tokio::fs::remove_dir_all(staging_dir).await;
    }

    /// Close all SFTP sessions (called on Core graceful shutdown).
    pub async fn close_all(&self) {
        let mut ids: HashSet<String> = self
            .sessions
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .cloned()
            .collect();
        ids.extend(
            self.unsupported
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .keys()
                .cloned(),
        );
        ids.extend(
            self.generations
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .keys()
                .cloned(),
        );
        for id in ids {
            self.close_session(&id).await;
        }
    }

    /// Test helper: pre-populate the negative unsupported cache.
    #[cfg(test)]
    pub(crate) fn mark_unsupported_for_test(&self, session_id: &str, message: &str) {
        self.unsupported
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(session_id.to_string(), message.to_string());
    }
}

fn to_entries(files: Vec<rabby_adapter_ssh::sftp::SftpFile>) -> Vec<SftpFileEntry> {
    files
        .into_iter()
        .map(|f| SftpFileEntry {
            name: f.name,
            path: f.path,
            is_dir: f.is_dir,
            is_symlink: f.is_symlink,
            size: f.size,
            modified: f.modified,
            mode: f.mode,
            mode_string: f.mode_string,
        })
        .collect()
}

fn map_adapter(e: rabby_adapter_ssh::AdapterError) -> SftpRpcError {
    SftpRpcError {
        code: e.code(),
        message: e.to_string(),
    }
}

async fn delete_recursive(
    client: &rabby_adapter_ssh::sftp::SftpClient,
    path: &str,
    depth: usize,
) -> Result<(), SftpRpcError> {
    const MAX_DEPTH: usize = 32;
    if depth > MAX_DEPTH {
        return Err(SftpRpcError::new(
            "sftp_limit_exceeded",
            "directory depth limit exceeded",
        ));
    }
    for entry in client.readdir(path).await.map_err(map_adapter)? {
        if entry.is_symlink {
            client.remove(&entry.path).await.map_err(map_adapter)?;
        } else if entry.is_dir {
            // The recursive call removes the child directory itself (rmdir at
            // the end of delete_recursive); calling rmdir again here would fail
            // with `sftp_not_found` after the first nested directory and abort
            // the whole recursive delete.
            Box::pin(delete_recursive(client, &entry.path, depth + 1)).await?;
        } else {
            client.remove(&entry.path).await.map_err(map_adapter)?;
        }
    }
    client.rmdir(path).await.map_err(map_adapter)
}

fn job_control(job: &Job) -> Arc<TransferControl> {
    match job {
        Job::Sftp(j) => Arc::clone(&j.control),
        Job::Scp(j) => Arc::clone(&j.control),
    }
}
