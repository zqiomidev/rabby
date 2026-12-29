//! Core-managed configuration sync/backup lifecycle (docs/14-config-sync).
//!
//! Core is the sole owner of sync configuration, keychain password resolution
//! and file synchronization. GUI/CLI only read status and trigger operations
//! over IPC (`sync.status`, `sync.run`, `sync.setPassword`).
//!
//! The manager never exposes the WebDAV password or any secret value in
//! status, errors, events or logs. Status is persisted (without secrets) to
//! `<state-dir>/sync-status.json`.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rabby_config_sync::{run_sync, status_from_config, SyncError};
use rabby_profile::{SyncConfig, SyncMode, SYNC_WEBDAV_PASSWORD_SECRET};
use rabby_profile_store::ProfileStore;
use rabby_protocol::{Event, SyncStatus};
use rabby_secrets::{SecretResolver, SecretsError};
use tokio::sync::broadcast;
use tracing::{info, warn};

/// File under `<state-dir>` where the last (secret-free) sync status is stored.
pub const STATUS_FILE: &str = "sync-status.json";

/// Minimum quiet period after a sync run before an auto-triggered sync runs
/// again; prevents self-trigger loops from downloaded Profile file changes.
const AUTO_SYNC_COOLDOWN: Duration = Duration::from_secs(1);

pub struct SyncManager {
    profiles_dir: Option<PathBuf>,
    state_dir: Option<PathBuf>,
    resolver: SecretResolver,
    status: Mutex<SyncStatus>,
    run_lock: tokio::sync::Mutex<()>,
    last_finished: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for SyncManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncManager")
            .field("profiles_dir", &self.profiles_dir)
            .field("state_dir", &self.state_dir)
            .finish()
    }
}

impl SyncManager {
    /// In-memory manager without data directories (unit-test CoreState default).
    pub fn noop() -> Self {
        Self {
            profiles_dir: None,
            state_dir: None,
            resolver: SecretResolver::default(),
            status: Mutex::new(SyncStatus::default()),
            run_lock: tokio::sync::Mutex::new(()),
            last_finished: Mutex::new(None),
        }
    }

    /// Attach Core's user Profile directory and state directory; loads the
    /// persisted secret-free status snapshot when present.
    pub fn new(profiles_dir: PathBuf, state_dir: PathBuf) -> Self {
        let mut initial = SyncStatus::default();
        let path = state_dir.join(STATUS_FILE);
        if let Ok(bytes) = std::fs::read(&path) {
            if let Ok(mut persisted) = serde_json::from_slice::<SyncStatus>(&bytes) {
                // Never trust a stale "syncing" phase across Core restarts.
                if persisted.phase == "syncing" {
                    persisted.phase = "idle".to_string();
                }
                persisted.error_code = None;
                persisted.error_message = None;
                initial = persisted;
            }
        }
        Self {
            profiles_dir: Some(profiles_dir),
            state_dir: Some(state_dir),
            resolver: SecretResolver::default(),
            status: Mutex::new(initial),
            run_lock: tokio::sync::Mutex::new(()),
            last_finished: Mutex::new(None),
        }
    }

    fn readonly_config(store: &ProfileStore) -> Option<SyncConfig> {
        Self::readonly_config_checked(store).ok().flatten()
    }

    /// Strictly read the `sync` section: a malformed section is an explicit
    /// `sync_invalid_config` error instead of being silently treated as
    /// "sync not configured". Messages never include field values.
    fn readonly_config_checked(store: &ProfileStore) -> Result<Option<SyncConfig>, &'static str> {
        let Ok(doc) = store.read_document("global") else {
            return Ok(None);
        };
        let Ok(value) = serde_yaml::from_str::<serde_json::Value>(&doc.content) else {
            return Err("global configuration is not valid YAML; fix it before syncing");
        };
        rabby_profile::parse_sync_config_strict(&value)
            .map_err(|_| "sync configuration is invalid; fix the sync section in global.yaml")
    }

    fn password_uri(config: Option<&SyncConfig>) -> String {
        config
            .and_then(|c| c.webdav.as_ref())
            .and_then(|w| w.password_secret.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| SYNC_WEBDAV_PASSWORD_SECRET.to_string())
    }

    fn needs_password(config: Option<&SyncConfig>) -> bool {
        config
            .and_then(|c| c.webdav.as_ref())
            .and_then(|w| w.username.as_deref())
            .map(|u| !u.trim().is_empty())
            .unwrap_or(false)
    }

    fn password_configured(&self, config: Option<&SyncConfig>) -> bool {
        if !Self::needs_password(config) {
            return false;
        }
        let uri = Self::password_uri(config);
        self.resolver.is_configured(&uri)
    }

    /// Current status snapshot (config-derived fields + last run result).
    pub fn status(&self, store: &ProfileStore) -> SyncStatus {
        let checked = Self::readonly_config_checked(store);
        let config = checked.as_ref().ok().and_then(|config| config.as_ref());
        let password_configured = self.password_configured(config);
        let mut stored = self.status.lock().expect("sync status lock").clone();
        if let Err(message) = &checked {
            stored.phase = "error".to_string();
            stored.error_code = Some("sync_invalid_config".to_string());
            stored.error_message = Some((*message).to_string());
            return stored;
        }
        let base = status_from_config(config, password_configured);
        stored.enabled = base.enabled;
        stored.mode = base.mode;
        stored.auto_sync = base.auto_sync;
        stored.password_configured = base.password_configured;
        if !stored.enabled {
            stored.phase = "disabled".to_string();
            stored.conflicts.clear();
            stored.error_code = None;
            stored.error_message = None;
        } else if stored.phase.is_empty() || stored.phase == "disabled" {
            stored.phase = "idle".to_string();
        }
        stored
    }

    fn persist(&self, status: &SyncStatus) {
        let Some(state_dir) = &self.state_dir else {
            return;
        };
        if let Err(e) = std::fs::create_dir_all(state_dir) {
            warn!(error = %e, "failed to create state directory for sync status");
            return;
        }
        let path = state_dir.join(STATUS_FILE);
        let temp = state_dir.join(format!(".{STATUS_FILE}.tmp-{}", std::process::id()));
        match serde_json::to_vec_pretty(status) {
            Ok(bytes) => {
                if let Err(e) = std::fs::write(&temp, &bytes).and_then(|_| std::fs::rename(&temp, &path)) {
                    let _ = std::fs::remove_file(&temp);
                    warn!(error = %e, "failed to persist sync status");
                }
            }
            Err(e) => warn!(error = %e, "failed to encode sync status"),
        }
    }

    fn publish(&self, status: SyncStatus, events: &broadcast::Sender<Event>) {
        {
            let mut guard = self.status.lock().expect("sync status lock");
            *guard = status.clone();
        }
        self.persist(&status);
        let _ = events.send(Event::SyncStatus(status));
    }

    fn update_status<F: FnOnce(&mut SyncStatus)>(
        &self,
        store: &ProfileStore,
        events: &broadcast::Sender<Event>,
        mutate: F,
    ) -> SyncStatus {
        let mut current = self.status.lock().expect("sync status lock").clone();
        let config = Self::readonly_config(store);
        let base = status_from_config(config.as_ref(), self.password_configured(config.as_ref()));
        current.enabled = base.enabled;
        current.mode = base.mode;
        current.auto_sync = base.auto_sync;
        current.password_configured = base.password_configured;
        mutate(&mut current);
        self.publish(current.clone(), events);
        current
    }

    /// Store the WebDAV password in the OS keychain (never in `global.yaml`).
    pub async fn set_password(
        &self,
        store: &ProfileStore,
        password: &str,
        events: &broadcast::Sender<Event>,
    ) -> Result<SyncStatus, (&'static str, String)> {
        if self.profiles_dir.is_none() {
            return Err((
                "sync_invalid_config",
                "configuration sync backend is not initialized".into(),
            ));
        }
        if password.is_empty() {
            return Err((
                "sync_password_invalid",
                "WebDAV password must not be empty".into(),
            ));
        }
        let config = Self::readonly_config(store);
        let uri = Self::password_uri(config.as_ref());
        let resolver = self.resolver.clone();
        // Keep the secret value only in memory; never log or echo it.
        let value = password.to_string();
        let result = tokio::task::spawn_blocking(move || resolver.set(&uri, &value))
            .await
            .map_err(|_| {
                (
                    "sync_keychain_error",
                    "failed to store WebDAV password in the OS keychain".to_string(),
                )
            })?;
        if let Err(e) = result {
            // SecretsError displays the reference URI/backend state, never a value.
            return Err((
                "sync_keychain_error",
                format!("failed to store WebDAV password in the OS keychain: {e}"),
            ));
        }
        let status = self.update_status(store, events, |st| {
            st.password_configured = true;
            if st.enabled && (st.phase.is_empty() || st.phase == "disabled") {
                st.phase = "idle".to_string();
            }
        });
        Ok(status)
    }

    async fn resolve_password(
        &self,
        config: &SyncConfig,
    ) -> Result<Option<rabby_secrets::SecretValue>, (&'static str, String)> {
        if config.mode != SyncMode::Webdav || !Self::needs_password(Some(config)) {
            return Ok(None);
        }
        let uri = Self::password_uri(Some(config));
        let resolver = self.resolver.clone();
        let result = tokio::task::spawn_blocking(move || resolver.resolve(&uri))
            .await
            .map_err(|_| {
                (
                    "sync_keychain_error",
                    "failed to read WebDAV password from the OS keychain".to_string(),
                )
            })?;
        match result {
            Ok(value) => Ok(Some(value)),
            Err(SecretsError::NotFound(_)) => Err((
                "sync_password_missing",
                "WebDAV password is not configured; enter it in Settings > Config Sync (stored in the system keychain)".into(),
            )),
            Err(e) => Err((
                "sync_keychain_error",
                format!("failed to read WebDAV password from the OS keychain: {e}"),
            )),
        }
    }

    async fn run_locked(
        &self,
        store: &ProfileStore,
        events: &broadcast::Sender<Event>,
    ) -> Result<SyncStatus, (&'static str, String)> {
        let Some(profiles_dir) = self.profiles_dir.clone() else {
            return Err((
                "sync_invalid_config",
                "configuration sync backend is not initialized".into(),
            ));
        };
        let config = match Self::readonly_config_checked(store) {
            Ok(Some(config)) => config,
            Ok(None) => {
                return Err((
                    "sync_disabled",
                    "configuration sync is not configured; set it up in Settings > Config Sync".into(),
                ));
            }
            Err(message) => {
                self.update_status(store, events, |st| {
                    st.phase = "error".to_string();
                    st.error_code = Some("sync_invalid_config".to_string());
                    st.error_message = Some(message.to_string());
                });
                *self.last_finished.lock().expect("sync finish lock") = Some(Instant::now());
                return Err(("sync_invalid_config", message.to_string()));
            }
        };
        if !config.enabled {
            return Err((
                "sync_disabled",
                "configuration sync is disabled; enable it in Settings > Config Sync".into(),
            ));
        }
        // Mark syncing (without exposing secrets) and notify listeners.
        self.update_status(store, events, |st| {
            st.phase = "syncing".to_string();
            st.uploaded = 0;
            st.downloaded = 0;
            st.deleted_local = 0;
            st.deleted_remote = 0;
            st.error_code = None;
            st.error_message = None;
        });

        let password = match self.resolve_password(&config).await {
            Ok(p) => p,
            Err((code, message)) => {
                let status = self.update_status(store, events, |st| {
                    st.phase = "error".to_string();
                    st.error_code = Some(code.to_string());
                    st.error_message = Some(message.clone());
                });
                let _ = status;
                *self.last_finished.lock().expect("sync finish lock") = Some(Instant::now());
                return Err((code, message));
            }
        };
        let run_config = config.clone();
        let profiles_dir_for_task = profiles_dir.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let password_ref = password.as_ref().map(|value| value.expose());
            run_sync(&profiles_dir_for_task, &run_config, password_ref)
        })
        .await;
        let result = match joined {
            Ok(result) => result,
            Err(_) => Err(SyncError::new(
                "sync_io_error",
                "configuration sync task failed unexpectedly",
            )),
        };
        *self.last_finished.lock().expect("sync finish lock") = Some(Instant::now());

        match result {
            Ok(report) => {
                let changed = report.uploaded + report.downloaded + report.deleted_local + report.deleted_remote > 0;
                let status = self.update_status(store, events, |st| {
                    st.phase = if report.conflicts.is_empty() {
                        "ok".to_string()
                    } else {
                        "conflict".to_string()
                    };
                    st.last_sync_unix_secs = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .ok()
                        .map(|d| d.as_secs());
                    st.uploaded = report.uploaded;
                    st.downloaded = report.downloaded;
                    st.deleted_local = report.deleted_local;
                    st.deleted_remote = report.deleted_remote;
                    st.conflicts = report.conflicts.clone();
                    st.error_code = None;
                    st.error_message = None;
                });
                if changed {
                    if let Err(e) = store.reload() {
                        warn!(error = %e, "failed to reload Profile store after sync");
                    }
                    // Publish ProfileChanged/Diagnostics for files changed on disk.
                    for summary in store.list_summaries() {
                        let revision = store
                            .read_document(&summary.id)
                            .map(|doc| doc.revision)
                            .unwrap_or(0);
                        let _ = events.send(Event::ProfileChanged {
                            id: summary.id.clone(),
                            revision,
                        });
                        let diagnostics = store.diagnostics(&summary.id).unwrap_or_default();
                        let _ = events.send(Event::ProfileDiagnostics {
                            id: summary.id.clone(),
                            diagnostics,
                        });
                    }
                }
                info!(
                    uploaded = status.uploaded,
                    downloaded = status.downloaded,
                    deleted_local = status.deleted_local,
                    deleted_remote = status.deleted_remote,
                    conflicts = status.conflicts.len(),
                    "configuration sync finished"
                );
                Ok(status)
            }
            Err(err) => {
                let status = self.update_status(store, events, |st| {
                    st.phase = "error".to_string();
                    st.error_code = Some(err.code.to_string());
                    st.error_message = Some(err.message.clone());
                });
                let _ = status;
                warn!(code = err.code, error = %err.message, "configuration sync failed");
                Err((err.code, err.message))
            }
        }
    }

    /// Manual sync (RPC `sync.run`).
    pub async fn run(
        &self,
        store: &ProfileStore,
        events: &broadcast::Sender<Event>,
    ) -> Result<SyncStatus, (&'static str, String)> {
        let _guard = self.run_lock.lock().await;
        self.run_locked(store, events).await
    }

    /// Change-triggered sync: only when `sync.enabled && sync.auto_sync`, and
    /// skipped while another run is active or within the post-run cooldown.
    pub async fn run_auto(
        &self,
        store: &ProfileStore,
        events: &broadcast::Sender<Event>,
    ) -> Option<SyncStatus> {
        let Ok(_guard) = self.run_lock.try_lock() else {
            return None;
        };
        let config = Self::readonly_config(store)?;
        if !config.enabled || !config.auto_sync {
            return None;
        }
        if let Some(last) = *self.last_finished.lock().expect("sync finish lock") {
            if last.elapsed() < AUTO_SYNC_COOLDOWN {
                return None;
            }
        }
        match self.run_locked(store, events).await {
            Ok(status) => Some(status),
            Err((code, _message)) => {
                // Errors are recorded in status and broadcast by run_locked.
                if code != "sync_disabled" {
                    warn!(code, "auto configuration sync failed");
                }
                None
            }
        }
    }

    /// True when the config is currently eligible for automatic sync (used to
    /// avoid spawning unnecessary work after ordinary Profile edits).
    pub fn auto_sync_enabled(&self, store: &ProfileStore) -> bool {
        Self::readonly_config(store)
            .map(|c| c.enabled && c.auto_sync)
            .unwrap_or(false)
    }
}

impl Default for SyncManager {
    fn default() -> Self {
        Self::noop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile_store::ProfileScope;

    fn write_global(profiles_dir: &std::path::Path, folder: &std::path::Path) {
        write_global_with_auto(profiles_dir, folder, false);
    }

    fn write_global_with_auto(
        profiles_dir: &std::path::Path,
        folder: &std::path::Path,
        auto_sync: bool,
    ) {
        let folder = folder.to_string_lossy().replace('\\', "/");
        let yaml = format!(
            "schema_version: 1\nid: global\nkind: global\nname: Global\nsync:\n  enabled: true\n  mode: folder\n  auto_sync: {auto_sync}\n  folder: '{folder}'\n"
        );
        std::fs::write(profiles_dir.join("global.yaml"), yaml).unwrap();
    }

    fn user_profile_yaml(name: &str, marker: &str) -> String {
        format!(
            "schema_version: 1\nid: {name}\nkind: terminal\nname: {marker}\nconnection:\n  type: local\n"
        )
    }

    fn test_store(profiles_dir: &std::path::Path) -> ProfileStore {
        ProfileStore::with_dirs(vec![(profiles_dir.to_path_buf(), ProfileScope::User)])
    }

    #[tokio::test]
    async fn folder_sync_uploads_downloads_conflicts_and_persists_secret_free_status() {
        let root = tempfile::tempdir().unwrap();
        let profiles_dir = root.path().join("profiles");
        let state_dir = root.path().join("state");
        let remote_dir = root.path().join("sync-folder");
        std::fs::create_dir_all(&profiles_dir).unwrap();
        std::fs::create_dir_all(&remote_dir).unwrap();
        write_global(&profiles_dir, &remote_dir);
        std::fs::write(profiles_dir.join("work.yaml"), user_profile_yaml("work", "Local")).unwrap();

        let store = test_store(&profiles_dir);
        let manager = SyncManager::new(profiles_dir.clone(), state_dir.clone());
        let (events, mut rx) = broadcast::channel(64);

        let before = manager.status(&store);
        assert!(before.enabled);
        assert_eq!(before.mode, "folder");
        assert_eq!(before.phase, "idle");

        let status = manager.run(&store, &events).await.expect("initial sync");
        assert_eq!(status.phase, "ok");
        assert_eq!(status.uploaded, 2);
        // Status transitions are broadcast as secret-free SyncStatus events.
        let mut phases = Vec::new();
        while let Ok(Event::SyncStatus(evt)) = rx.try_recv() {
            assert!(!serde_json::to_string(&evt).unwrap().contains("secret://"));
            phases.push(evt.phase);
        }
        assert_eq!(phases, vec!["syncing".to_string(), "ok".to_string()]);
        assert_eq!(status.downloaded, 0);
        assert!(status.last_sync_unix_secs.is_some());
        assert!(status.error_code.is_none());
        assert!(status.conflicts.is_empty());
        assert!(remote_dir.join("global.yaml").is_file());
        assert!(remote_dir.join("work.yaml").is_file());
        assert!(remote_dir.join(".rabby-sync-manifest.json").is_file());
        // Status snapshot is persisted without any secret-bearing fields.
        let persisted = std::fs::read_to_string(state_dir.join(STATUS_FILE)).unwrap();
        assert!(persisted.contains("\"phase\": \"ok\""), "{persisted}");
        assert!(persisted.contains("\"password_configured\": false"));
        assert!(!persisted.contains("\"password\""), "{persisted}");
        assert!(!persisted.contains("\"secret\""), "{persisted}");

        // A new remote file downloads into the local Profile directory.
        std::fs::write(remote_dir.join("extra.yaml"), user_profile_yaml("extra", "Remote")).unwrap();
        let status = manager.run(&store, &events).await.expect("download sync");
        assert_eq!(status.downloaded, 1);
        assert_eq!(status.uploaded, 0);
        assert!(profiles_dir.join("extra.yaml").is_file());

        // Editing the same file on both sides yields an explicit conflict,
        // preserves both versions and never silently overwrites either side.
        std::fs::write(profiles_dir.join("work.yaml"), user_profile_yaml("work", "LocalEdit")).unwrap();
        std::fs::write(remote_dir.join("work.yaml"), user_profile_yaml("work", "RemoteEdit")).unwrap();
        let status = manager.run(&store, &events).await.expect("conflict sync");
        assert_eq!(status.phase, "conflict");
        assert_eq!(status.conflicts.len(), 1);
        assert_eq!(status.conflicts[0].file, "work.yaml");
        assert_eq!(
            std::fs::read_to_string(profiles_dir.join("work.yaml")).unwrap(),
            user_profile_yaml("work", "LocalEdit")
        );
        assert_eq!(
            std::fs::read_to_string(remote_dir.join("work.yaml")).unwrap(),
            user_profile_yaml("work", "RemoteEdit")
        );
    }

    #[tokio::test]
    async fn plaintext_secret_blocks_sync_without_leaking_value() {
        let root = tempfile::tempdir().unwrap();
        let profiles_dir = root.path().join("profiles");
        let state_dir = root.path().join("state");
        let remote_dir = root.path().join("sync-folder");
        std::fs::create_dir_all(&profiles_dir).unwrap();
        std::fs::create_dir_all(&remote_dir).unwrap();
        write_global(&profiles_dir, &remote_dir);
        let secret = "plain-secret-token-should-not-leak";
        std::fs::write(
            profiles_dir.join("nodepass.yaml"),
            format!(
                "schema_version: 1\nid: nodepass\nkind: terminal\nconnection:\n  type: local\nmcp_server:\n  http:\n    auth:\n      token_secret: {secret}\n"
            ),
        )
        .unwrap();

        let store = test_store(&profiles_dir);
        let manager = SyncManager::new(profiles_dir.clone(), state_dir);
        let (events, _rx) = broadcast::channel(64);
        let (code, message) = manager.run(&store, &events).await.expect_err("secret must block sync");
        assert_eq!(code, "sync_plaintext_secret");
        assert!(!message.contains(secret), "error leaked secret: {message}");
        assert!(message.contains("nodepass.yaml"), "error should name file: {message}");

        let status = manager.status(&store);
        assert_eq!(status.phase, "error");
        assert_eq!(status.error_code.as_deref(), Some("sync_plaintext_secret"));
        let status_message = status.error_message.as_deref().unwrap_or_default();
        assert!(!status_message.contains(secret), "status leaked secret: {status_message}");
        // Nothing was uploaded to the sync folder.
        assert!(std::fs::read_dir(&remote_dir).unwrap().next().is_none());
    }

    #[tokio::test]
    async fn disabled_config_and_password_validation_return_structured_errors() {
        let root = tempfile::tempdir().unwrap();
        let profiles_dir = root.path().join("profiles");
        let state_dir = root.path().join("state");
        std::fs::create_dir_all(&profiles_dir).unwrap();
        std::fs::write(
            profiles_dir.join("global.yaml"),
            "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: false\n  mode: folder\n",
        )
        .unwrap();
        let store = test_store(&profiles_dir);
        let manager = SyncManager::new(profiles_dir, state_dir.clone());
        let (events, _rx) = broadcast::channel(16);

        let status = manager.status(&store);
        assert!(!status.enabled);
        assert_eq!(status.phase, "disabled");

        let (code, _) = manager.run(&store, &events).await.expect_err("disabled run");
        assert_eq!(code, "sync_disabled");

        let (code, message) = manager
            .set_password(&store, "", &events)
            .await
            .expect_err("empty password");
        assert_eq!(code, "sync_password_invalid");
        assert!(!message.contains("password="));

        let noop = SyncManager::noop();
        assert_eq!(noop.status(&store).phase, "disabled");
        let (code, _) = noop.run(&store, &events).await.expect_err("noop run");
        assert_eq!(code, "sync_invalid_config");

        // Restart clears stale syncing phase and errors from persisted status.
        write_global(&root.path().join("profiles"), &root.path().join("sync"));
        store.reload().unwrap();
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(
            state_dir.join(STATUS_FILE),
            r#"{"enabled":true,"mode":"folder","auto_sync":true,"phase":"syncing","last_sync_unix_secs":null,"uploaded":0,"downloaded":0,"deleted_local":0,"deleted_remote":0,"conflicts":[],"error_code":"sync_io_error","error_message":"stale","password_configured":false}"#,
        )
        .unwrap();
        let restarted = SyncManager::new(root.path().join("profiles"), state_dir);
        let restored = restarted.status(&store);
        assert_eq!(restored.phase, "idle");
        assert!(restored.error_code.is_none());
        assert!(restored.error_message.is_none());
    }

    #[tokio::test]
    async fn auto_sync_runs_only_when_enabled_and_skips_after_recent_run() {
        let root = tempfile::tempdir().unwrap();
        let profiles_dir = root.path().join("profiles");
        let state_dir = root.path().join("state");
        let remote_dir = root.path().join("sync-folder");
        std::fs::create_dir_all(&profiles_dir).unwrap();
        std::fs::create_dir_all(&remote_dir).unwrap();
        write_global_with_auto(&profiles_dir, &remote_dir, true);
        std::fs::write(profiles_dir.join("work.yaml"), user_profile_yaml("work", "Auto")).unwrap();
        let store = test_store(&profiles_dir);
        let manager = SyncManager::new(profiles_dir.clone(), state_dir);
        let (events, _rx) = broadcast::channel(32);

        assert!(manager.auto_sync_enabled(&store));
        let status = manager.run_auto(&store, &events).await.expect("auto sync");
        assert_eq!(status.phase, "ok");
        assert_eq!(status.uploaded, 2);
        assert!(remote_dir.join("work.yaml").is_file());
        // A second trigger right after a run is skipped by the cooldown so
        // downloaded files cannot cause a sync loop.
        assert!(manager.run_auto(&store, &events).await.is_none());

        // With auto_sync disabled the scheduler never runs automatically.
        write_global_with_auto(&profiles_dir, &remote_dir, false);
        store.reload().unwrap();
        assert!(!manager.auto_sync_enabled(&store));
        assert!(manager.run_auto(&store, &events).await.is_none());
    }

    #[tokio::test]
    async fn malformed_sync_section_reports_invalid_config_without_leaking_values() {
        let root = tempfile::tempdir().unwrap();
        let profiles_dir = root.path().join("profiles");
        let state_dir = root.path().join("state");
        let remote_dir = root.path().join("sync-folder");
        std::fs::create_dir_all(&profiles_dir).unwrap();
        std::fs::create_dir_all(&remote_dir).unwrap();
        std::fs::write(
            profiles_dir.join("global.yaml"),
            "schema_version: 1\nid: global\nkind: global\nsync:\n  enabled: true\n  mode: bogus-mode-value\n",
        )
        .unwrap();
        std::fs::write(profiles_dir.join("work.yaml"), user_profile_yaml("work", "Local")).unwrap();
        let store = test_store(&profiles_dir);
        let manager = SyncManager::new(profiles_dir, state_dir);
        let (events, _rx) = broadcast::channel(16);

        let status = manager.status(&store);
        assert_eq!(status.phase, "error");
        assert_eq!(status.error_code.as_deref(), Some("sync_invalid_config"));
        assert!(!status
            .error_message
            .as_deref()
            .unwrap_or_default()
            .contains("bogus-mode-value"));

        let (code, message) = manager.run(&store, &events).await.expect_err("invalid config");
        assert_eq!(code, "sync_invalid_config");
        assert!(!message.contains("bogus-mode-value"));
        assert!(std::fs::read_dir(&remote_dir).unwrap().next().is_none());
    }

    #[test]
    fn webdav_password_ref_defaults_to_fixed_keychain_reference() {
        let default_config = SyncConfig::default();
        assert_eq!(
            SyncManager::password_uri(Some(&default_config)),
            SYNC_WEBDAV_PASSWORD_SECRET
        );
        let custom = SyncConfig {
            webdav: Some(rabby_profile::WebDavSyncConfig {
                url: "https://dav.example.com/rabby".into(),
                username: Some("alice".into()),
                remote_path: None,
                password_secret: Some("secret://custom/webdav/password".into()),
            }),
            ..SyncConfig::default()
        };
        assert_eq!(
            SyncManager::password_uri(Some(&custom)),
            "secret://custom/webdav/password"
        );
        assert!(SyncManager::needs_password(Some(&custom)));
        assert!(!SyncManager::needs_password(Some(&default_config)));
        assert_eq!(SyncManager::password_uri(None), SYNC_WEBDAV_PASSWORD_SECRET);
    }
}
