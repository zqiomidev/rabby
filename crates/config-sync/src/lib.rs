//! Core-managed configuration sync/backup backend (docs/14-config-sync).
//!
//! Two transports share one three-way manifest engine:
//! - **folder**: a user-chosen local directory (OneDrive / Dropbox / 坚果云 sync
//!   drive, etc.);
//! - **webdav**: an HTTP(S) WebDAV collection with Basic auth; the password is
//!   resolved by Core from the OS keychain and passed in memory only.
//!
//! Scope: user Profile YAML files (`*.yaml` / `*.yml`) directly in the user
//! Profile directory. Built-in/auto-detected Profiles, session logs, plugins,
//! runtime state and the manifest itself are never uploaded.
//!
//! Security invariants:
//! - plaintext secrets (e.g. a non-`secret://` MCP HTTP `token_secret` or a
//!   Profile password/passphrase/token field) are detected before any upload
//!   or download and reported as structured `sync_plaintext_secret` errors;
//!   their values are never echoed in errors/logs;
//! - neither side is silently overwritten when both changed relative to the
//!   last synced manifest (conflicts are returned for manual resolution);
//! - missing folders/directories, network/auth failures and corrupt manifests
//!   return structured errors without modifying local configuration.

mod engine;
mod folder;
mod manifest;
mod secret_scan;
mod webdav;

use std::path::Path;

use rabby_profile::{SyncConfig, SyncMode};
use rabby_protocol::{SyncConflict, SyncStatus};

pub use manifest::{is_sync_file_name, MANIFEST_FILE, MAX_SYNC_FILE_BYTES};
pub use secret_scan::{find_plaintext_secrets, SecretFinding};

/// Stable structured sync error; messages never contain secret values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct SyncError {
    pub code: &'static str,
    pub message: String,
}

impl SyncError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_config(message: impl Into<String>) -> Self {
        Self::new("sync_invalid_config", message)
    }
}

/// Outcome of one sync run (counts and per-file conflicts; no file contents).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub uploaded: u32,
    pub downloaded: u32,
    pub deleted_local: u32,
    pub deleted_remote: u32,
    pub conflicts: Vec<SyncConflict>,
}

impl SyncReport {
    pub fn has_conflicts(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

/// Run one bidirectional sync for `config` against Core's user Profile directory.
///
/// `password` is the WebDAV password resolved from the OS keychain by Core;
/// it is only used in memory for Basic auth and never logged or returned.
pub fn run_sync(
    profiles_dir: &Path,
    config: &SyncConfig,
    password: Option<&str>,
) -> Result<SyncReport, SyncError> {
    engine::run(profiles_dir, config, password)
}

/// Build the protocol status snapshot for a config section without running a
/// sync (used before/after runs and on initial page load). `password_configured`
/// is supplied by Core from keychain presence.
pub fn status_from_config(
    config: Option<&SyncConfig>,
    password_configured: bool,
) -> SyncStatus {
    let mut status = SyncStatus {
        password_configured,
        ..SyncStatus::default()
    };
    let Some(config) = config else {
        return status;
    };
    status.enabled = config.enabled;
    status.mode = match config.mode {
        SyncMode::Folder => "folder".to_string(),
        SyncMode::Webdav => "webdav".to_string(),
    };
    status.auto_sync = config.auto_sync;
    status.phase = if config.enabled {
        "idle".to_string()
    } else {
        "disabled".to_string()
    };
    status
}

/// Selected backend mode string (`folder` / `webdav`).
pub fn mode_name(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Folder => "folder",
        SyncMode::Webdav => "webdav",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::WebDavSyncConfig;

    #[test]
    fn status_from_config_maps_fields_without_secret_material() {
        let disabled = status_from_config(None, false);
        assert!(!disabled.enabled);
        assert_eq!(disabled.phase, "disabled");
        assert_eq!(disabled.mode, "folder");

        let config = SyncConfig {
            enabled: true,
            mode: SyncMode::Webdav,
            auto_sync: false,
            folder: None,
            webdav: Some(WebDavSyncConfig {
                url: "https://dav.example.com/rabby".into(),
                username: Some("alice".into()),
                remote_path: Some("devices/pc1".into()),
                password_secret: Some("secret://sync/webdav/password".into()),
            }),
        };
        let status = status_from_config(Some(&config), true);
        assert!(status.enabled);
        assert_eq!(status.mode, "webdav");
        assert!(!status.auto_sync);
        assert_eq!(status.phase, "idle");
        assert!(status.password_configured);
        // Status never serializes the secret reference or any credential.
        let json = serde_json::to_string(&status).unwrap();
        assert!(!json.contains("secret://"));
        assert!(!json.contains("alice"));
        assert_eq!(mode_name(SyncMode::Webdav), "webdav");
        assert_eq!(mode_name(SyncMode::Folder), "folder");
    }

    #[test]
    fn sync_file_names_allow_only_direct_yaml_profiles() {
        for valid in ["global.yaml", "work.YML", "my work.yaml", "a-b_c.yaml"] {
            assert!(is_sync_file_name(valid), "{valid}");
        }
        for invalid in [
            "",
            ".hidden.yaml",
            "sub/work.yaml",
            "..\\work.yaml",
            "../work.yaml",
            "work.yaml.bak",
            "work.json",
            MANIFEST_FILE,
            &"a".repeat(256),
        ] {
            assert!(!is_sync_file_name(invalid), "{invalid}");
        }
    }
}
