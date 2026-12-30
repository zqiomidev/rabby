//! Conservative runtime-state persistence foundation for session / workspace
//! recovery (docs/03 §10 `runtime.restore`, docs/10 §5 phase 3).
//!
//! Scope boundary: this module persists session metadata and the active
//! session-id list as one atomically-replaced JSON file. Workspace layout
//! itself stays in `global.yaml` and remains GUI-owned (docs/02 §7); Core never
//! interprets or writes layout there. Opt-in scrollback persistence
//! (`runtime.restore.include_scrollback`) is stored as bounded plain text
//! (no style table, no control sequences) on each session entry; Core captures
//! it only on graceful shutdown and re-injects it when restoring the session.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use rabby_protocol::{ConnectionType, SessionInfo, SessionState};
use serde::{Deserialize, Serialize};

/// Current persisted-state schema version.
pub const RUNTIME_STATE_SCHEMA_VERSION: u32 = 2;

/// Default state file name inside the configured state directory.
pub const RUNTIME_STATE_FILE_NAME: &str = "runtime-state.json";

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, thiserror::Error)]
pub enum PersistenceError {
    #[error("runtime state I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("runtime state is corrupt: {0}")]
    Corrupt(String),
    #[error("unsupported runtime state schema version {0} (expected {RUNTIME_STATE_SCHEMA_VERSION})")]
    UnsupportedVersion(u32),
}

/// Bounded scrollback text persisted for `runtime.restore.include_scrollback`.
/// Plain rendered text only (no style table, no OSC/control sequences, no
/// secret values injected from the keychain). Stored only when the Profile
/// opts in (`runtime.restore.enabled` + `include_scrollback`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedScrollback {
    #[serde(default)]
    pub text: String,
    /// True when older lines/stdout were omitted to honor `max_scrollback_mb`.
    #[serde(default)]
    pub truncated: bool,
}

/// One session descriptor captured in the runtime state file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedSession {
    pub id: String,
    pub profile_id: String,
    pub connection_type: ConnectionType,
    pub profile_revision: u64,
    pub state: SessionState,
    /// Per-session live log recording state; restored to the same value when
    /// the session is reopened on `--restore-sessions`.
    #[serde(default)]
    pub recording: bool,
    /// Explicit per-session display alias set via `session.rename`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Optional scrollback text captured on graceful shutdown
    /// (`runtime.restore.include_scrollback`). Absent when not opted in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrollback: Option<PersistedScrollback>,
}

impl PersistedSession {
    pub fn from_info(info: &SessionInfo) -> Self {
        Self {
            id: info.id.clone(),
            profile_id: info.profile_id.clone(),
            connection_type: info.connection_type,
            profile_revision: info.profile_revision,
            state: info.state.clone(),
            recording: info.recording,
            alias: info.alias.clone(),
            scrollback: None,
        }
    }
}

/// Runtime workspace pointer: which sessions were active. Layout stays GUI-owned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedWorkspace {
    #[serde(default)]
    pub active_session_ids: Vec<String>,
}

/// Full contents of the runtime state file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedRuntimeState {
    pub schema_version: u32,
    #[serde(default)]
    pub saved_at_unix_seconds: u64,
    #[serde(default)]
    pub sessions: Vec<PersistedSession>,
    #[serde(default)]
    pub workspace: PersistedWorkspace,
}

impl Default for PersistedRuntimeState {
    fn default() -> Self {
        Self {
            schema_version: RUNTIME_STATE_SCHEMA_VERSION,
            saved_at_unix_seconds: 0,
            sessions: Vec::new(),
            workspace: PersistedWorkspace::default(),
        }
    }
}

impl PersistedRuntimeState {
    /// Snapshot the current supervisor state into a persistable document.
    pub fn capture(sessions: Vec<SessionInfo>) -> Self {
        let saved_at_unix_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let active_session_ids: Vec<String> = sessions
            .iter()
            .filter(|s| s.state != SessionState::Closed)
            .map(|s| s.id.clone())
            .collect();
        let persisted_sessions = sessions
            .iter()
            .map(PersistedSession::from_info)
            .collect();
        Self {
            schema_version: RUNTIME_STATE_SCHEMA_VERSION,
            saved_at_unix_seconds,
            sessions: persisted_sessions,
            workspace: PersistedWorkspace {
                active_session_ids,
            },
        }
    }
}

/// File-backed store for the runtime state document.
#[derive(Debug, Clone)]
pub struct RuntimeStateStore {
    dir: PathBuf,
    path: PathBuf,
}

impl RuntimeStateStore {
    /// Create a store rooted at `state_dir` (file: `runtime-state.json`).
    pub fn new(state_dir: impl AsRef<Path>) -> Self {
        let dir = state_dir.as_ref().to_path_buf();
        let path = dir.join(RUNTIME_STATE_FILE_NAME);
        Self { dir, path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Load the state file. Returns `Ok(None)` when no file exists yet.
    pub fn load(&self) -> Result<Option<PersistedRuntimeState>, PersistenceError> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let state: PersistedRuntimeState = serde_json::from_slice(&bytes)
            .map_err(|e| PersistenceError::Corrupt(e.to_string()))?;
        if state.schema_version != RUNTIME_STATE_SCHEMA_VERSION {
            return Err(PersistenceError::UnsupportedVersion(state.schema_version));
        }
        Ok(Some(state))
    }

    /// Atomically write the state file (temp file in the same directory,
    /// `sync_all`, then rename over the target).
    pub fn save(&self, state: &PersistedRuntimeState) -> Result<(), PersistenceError> {
        fs::create_dir_all(&self.dir)?;
        let json = serde_json::to_vec_pretty(state)
            .map_err(|e| PersistenceError::Corrupt(e.to_string()))?;
        let unique = format!(
            "{}.tmp-{}-{}",
            RUNTIME_STATE_FILE_NAME,
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let tmp_path = self.dir.join(unique);
        let write_result = (|| -> io::Result<()> {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&json)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp_path, &self.path)
        })();
        if let Err(e) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.into());
        }
        Ok(())
    }

    /// Convenience: capture `sessions` and write them atomically.
    pub fn save_sessions(&self, sessions: Vec<SessionInfo>) -> Result<(), PersistenceError> {
        self.save(&PersistedRuntimeState::capture(sessions))
    }

    /// Remove the state file if present.
    pub fn clear(&self) -> Result<(), PersistenceError> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, profile: &str, conn: ConnectionType, state: SessionState) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            profile_id: profile.into(),
            state,
            connection_type: conn,
            profile_revision: 3,
            recording: false,
            display_name: profile.into(),
            alias: None,
        }
    }

    #[test]
    fn capture_and_roundtrip_metadata_and_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let store = RuntimeStateStore::new(dir.path());
        assert!(store.load().unwrap().is_none());

        let sessions = vec![
            info("s-1", "ssh-dev", ConnectionType::Ssh, SessionState::Connected),
            info("s-2", "local", ConnectionType::Local, SessionState::Reconnecting),
            info("s-3", "telnet", ConnectionType::Telnet, SessionState::Closed),
        ];
        store.save_sessions(sessions.clone()).unwrap();
        assert!(store.path().is_file());
        assert_eq!(store.path().file_name().unwrap(), "runtime-state.json");

        let loaded = store.load().unwrap().expect("state file");
        assert_eq!(loaded.schema_version, RUNTIME_STATE_SCHEMA_VERSION);
        assert_eq!(loaded.sessions.len(), 3);
        assert_eq!(loaded.sessions[0].profile_id, "ssh-dev");
        assert_eq!(loaded.sessions[0].connection_type, ConnectionType::Ssh);
        assert_eq!(loaded.sessions[0].profile_revision, 3);
        assert_eq!(loaded.sessions[1].state, SessionState::Reconnecting);
        // Closed sessions are metadata but not "active" workspace pointers.
        assert_eq!(loaded.workspace.active_session_ids, vec!["s-1", "s-2"]);
        assert!(loaded.saved_at_unix_seconds > 0);
    }

    #[test]
    fn repeated_saves_are_atomic_and_leave_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = RuntimeStateStore::new(dir.path().join("nested").join("state"));
        store
            .save_sessions(vec![info("s-1", "a", ConnectionType::Ssh, SessionState::Connected)])
            .unwrap();
        store
            .save_sessions(vec![
                info("s-1", "a", ConnectionType::Ssh, SessionState::Connected),
                info("s-2", "b", ConnectionType::Local, SessionState::Connected),
            ])
            .unwrap();
        let loaded = store.load().unwrap().unwrap();
        assert_eq!(loaded.sessions.len(), 2);
        let entries: Vec<String> = fs::read_dir(store.dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["runtime-state.json".to_string()]);
    }

    #[test]
    fn corrupt_or_unsupported_state_reports_explicit_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = RuntimeStateStore::new(dir.path());
        fs::write(store.path(), b"{not json").unwrap();
        assert!(matches!(store.load(), Err(PersistenceError::Corrupt(_))));

        fs::write(store.path(), br#"{"schema_version": 99, "sessions": []}"#).unwrap();
        assert!(matches!(store.load(), Err(PersistenceError::UnsupportedVersion(99))));

        store.clear().unwrap();
        store.clear().unwrap(); // idempotent
        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn scrollback_persists_only_when_set_and_is_optional_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let store = RuntimeStateStore::new(dir.path());
        let mut state = PersistedRuntimeState::capture(vec![
            info("s-1", "local", ConnectionType::Local, SessionState::Connected),
            info("s-2", "remote", ConnectionType::Ssh, SessionState::Connected),
        ]);
        state.sessions[0].scrollback = Some(PersistedScrollback {
            text: "line-1\nline-2".into(),
            truncated: false,
        });
        store.save(&state).unwrap();
        let raw = fs::read_to_string(store.path()).unwrap();
        assert!(raw.contains("\"scrollback\""));
        assert!(!raw.contains("s-2") || !raw.contains("\"text\":\"\""));
        let loaded = store.load().unwrap().unwrap();
        assert_eq!(
            loaded.sessions[0].scrollback,
            Some(PersistedScrollback { text: "line-1\nline-2".into(), truncated: false })
        );
        assert_eq!(loaded.sessions[1].scrollback, None);

        // The optional scrollback field may be omitted.
        fs::write(
            store.path(),
            br#"{"schema_version":2,"sessions":[{"id":"s-9","profile_id":"p","connection_type":"local","profile_revision":1,"state":"Connected"}]}"#,
        )
        .unwrap();
        let loaded = store.load().unwrap().unwrap();
        assert_eq!(loaded.sessions[0].scrollback, None);
        assert_eq!(loaded.sessions[0].id, "s-9");
    }

    #[test]
    fn unknown_fields_and_missing_schema_version_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let store = RuntimeStateStore::new(dir.path());
        for raw in [
            br#"{"schema_version":2,"saved_at_unix_seconds":7,"extra_field":true,"sessions":[]}"#.as_slice(),
            br#"{"schema_version":2,"sessions":[{"id":"s-9","profile_id":"p","connection_type":"ssh","profile_revision":2,"state":"Connected","future":1}]}"#.as_slice(),
            br#"{"schema_version":2,"workspace":{"active_session_ids":["s-9"],"layout_hint":"extra"}}"#.as_slice(),
            br#"{"sessions":[]}"#.as_slice(),
        ] {
            fs::write(store.path(), raw).unwrap();
            assert!(
                matches!(store.load(), Err(PersistenceError::Corrupt(_))),
                "expected Corrupt for {}",
                String::from_utf8_lossy(raw)
            );
        }
    }
}
