//! Persistent update-check cache and install-result files under
//! `<data-root>/state/`.
//!
//! `update-state.json` records the last check time, ETag and latest release so
//! automatic startup checks are throttled (default: once every 24 hours) and
//! support conditional GitHub requests (`If-None-Match`). `update-result.json`
//! is written by the detached installer helper so a failed install can be
//! reported on the next GUI launch.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::release::UpdateInfo;

pub const STATE_FILE_NAME: &str = "update-state.json";
pub const RESULT_FILE_NAME: &str = "update-result.json";
pub const UPDATES_DIR_NAME: &str = "updates";
pub const STATE_SCHEMA_VERSION: u32 = 1;
/// Automatic startup checks run at most once per 24 hours unless manually
/// triggered (manual checks bypass this throttle).
pub const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Delay after GUI startup before the first automatic check so it never
/// competes with window creation and session restore.
pub const AUTO_CHECK_DELAY: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateState {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub last_checked_at_ms: Option<u64>,
    #[serde(default)]
    pub etag: Option<String>,
    /// Newest offerable release from the last successful check (`None` when
    /// the installed version was up to date).
    #[serde(default)]
    pub last_release: Option<UpdateInfo>,
    /// Sanitized error summary from the last failed check (never contains
    /// secrets; diagnostics only).
    #[serde(default)]
    pub last_error: Option<String>,
}

fn default_schema_version() -> u32 {
    STATE_SCHEMA_VERSION
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            last_checked_at_ms: None,
            etag: None,
            last_release: None,
            last_error: None,
        }
    }
}

/// Result written by the detached installer helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateResult {
    /// `installed` or `failed`.
    pub status: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub timestamp_ms: Option<u64>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn updates_dir_in(state_dir: &Path) -> PathBuf {
    state_dir.join(UPDATES_DIR_NAME)
}

pub fn state_file_in(state_dir: &Path) -> PathBuf {
    state_dir.join(STATE_FILE_NAME)
}

pub fn result_file_in(state_dir: &Path) -> PathBuf {
    state_dir.join(RESULT_FILE_NAME)
}

pub fn updates_dir() -> PathBuf {
    updates_dir_in(&rabby_paths::state_dir())
}

pub fn state_file() -> PathBuf {
    state_file_in(&rabby_paths::state_dir())
}

pub fn result_file() -> PathBuf {
    result_file_in(&rabby_paths::state_dir())
}

/// Load the cached state. Missing or corrupt files fall back to defaults (a
/// corrupt cache must never block the GUI or update checks).
pub fn load_state(path: &Path) -> UpdateState {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return UpdateState::default(),
    };
    match serde_json::from_str::<UpdateState>(&text) {
        Ok(state) if state.schema_version == STATE_SCHEMA_VERSION => state,
        _ => UpdateState::default(),
    }
}

/// Atomically save the state file (temp file + rename), creating parent dirs.
pub fn save_state(path: &Path, state: &UpdateState) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    let json = serde_json::to_string_pretty(state)
        .map_err(|err| io::Error::new(io::ErrorKind::Other, err))?;
    fs::write(&tmp, json)?;
    if fs::rename(&tmp, path).is_err() {
        // Windows can reject rename over an existing file; replace explicitly.
        let _ = fs::remove_file(path);
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
    }
    Ok(())
}

/// True when an automatic check is due. Manual checks bypass this.
pub fn should_auto_check(state: &UpdateState, now_ms: u64, interval: Duration) -> bool {
    let interval_ms = interval.as_millis().min(u64::MAX as u128) as u64;
    match state.last_checked_at_ms {
        None => true,
        Some(last) => now_ms.saturating_sub(last) >= interval_ms,
    }
}

/// Record a successful check response. `release` is the newest offerable
/// release, or `None` when the installed version is current.
pub fn record_success(
    state: &mut UpdateState,
    now_ms: u64,
    etag: Option<String>,
    release: Option<UpdateInfo>,
) {
    state.schema_version = STATE_SCHEMA_VERSION;
    state.last_checked_at_ms = Some(now_ms);
    state.etag = etag;
    state.last_release = release;
    state.last_error = None;
}

/// Record a failed check (throttles retries and keeps the last cached release).
pub fn record_failure(state: &mut UpdateState, now_ms: u64, message: String) {
    state.schema_version = STATE_SCHEMA_VERSION;
    state.last_checked_at_ms = Some(now_ms);
    state.last_error = Some(message);
}

/// Read an installer result if present; removes the file after reading so a
/// failure is reported once and cannot loop.
pub fn take_result(path: &Path) -> Option<UpdateResult> {
    let text = fs::read_to_string(path).ok()?;
    let _ = fs::remove_file(path);
    serde_json::from_str(&text).ok()
}

/// Remove stale partial downloads, helper scripts and old artifacts from the
/// updates cache directory, optionally keeping one active file.
pub fn cleanup_updates_dir(dir: &Path, keep: Option<&Path>) -> io::Result<()> {
    let keep_name = keep.and_then(|path| path.file_name()).map(|name| name.to_os_string());
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(keep_name) = &keep_name {
            if path.file_name().is_some_and(|name| name == keep_name.as_os_str()) {
                continue;
            }
        }
        if path.is_file() {
            let _ = fs::remove_file(path);
        } else if path.is_dir() {
            let _ = fs::remove_dir_all(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::release::{ReleaseAsset, UpdateInfo};

    fn sample_release(version: &str) -> UpdateInfo {
        UpdateInfo {
            version: version.to_string(),
            tag: format!("v{version}"),
            html_url: format!("https://github.com/example/rabby/releases/tag/v{version}"),
            installer: Some(ReleaseAsset {
                name: format!("Rabby-{version}-windows-x64-setup.exe"),
                url: "https://github.com/example/rabby/releases/download/v0.2.0/Rabby-0.2.0-windows-x64-setup.exe".into(),
                size: 100,
            }),
            portable: None,
            checksums: None,
        }
    }

    #[test]
    fn auto_check_throttles_by_last_check_time() {
        let mut state = UpdateState::default();
        let day = Duration::from_secs(24 * 60 * 60);
        let now = day.as_millis() as u64 + 10_000;
        assert!(should_auto_check(&state, now, day));
        state.last_checked_at_ms = Some(now - 1_000);
        assert!(!should_auto_check(&state, now, day));
        state.last_checked_at_ms = Some(now - day.as_millis() as u64 + 1);
        assert!(!should_auto_check(&state, now, day));
        state.last_checked_at_ms = Some(now - day.as_millis() as u64);
        assert!(should_auto_check(&state, now, day));
        // Clock moved backwards: stay throttled rather than hammering.
        state.last_checked_at_ms = Some(now + 5_000);
        assert!(!should_auto_check(&state, now, day));
    }

    #[test]
    fn state_records_etag_release_and_failures() {
        let mut state = UpdateState::default();
        let release = sample_release("0.2.0");
        record_success(&mut state, 1234, Some("W/\"etag-1\"".into()), Some(release.clone()));
        assert_eq!(state.last_checked_at_ms, Some(1234));
        assert_eq!(state.etag.as_deref(), Some("W/\"etag-1\""));
        assert_eq!(state.last_release, Some(release.clone()));
        assert!(state.last_error.is_none());

        // Up-to-date response clears the cached release but keeps the ETag.
        record_success(&mut state, 2234, Some("W/\"etag-2\"".into()), None);
        assert_eq!(state.last_release, None);
        assert_eq!(state.etag.as_deref(), Some("W/\"etag-2\""));

        record_failure(&mut state, 3234, "network".into());
        assert_eq!(state.last_error.as_deref(), Some("network"));
        assert_eq!(state.last_checked_at_ms, Some(3234));
        // Failure keeps the previously cached ETag/release for conditional retry.
        let mut cached = UpdateState::default();
        record_success(&mut cached, 100, Some("etag".into()), Some(release));
        record_failure(&mut cached, 200, "offline".into());
        assert_eq!(cached.etag.as_deref(), Some("etag"));
        assert!(cached.last_release.is_some());
    }

    #[test]
    fn state_roundtrips_atomically_and_corrupt_cache_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = state_file_in(dir.path());
        let mut state = UpdateState::default();
        record_success(&mut state, 42, Some("etag".into()), Some(sample_release("0.3.0")));
        save_state(&path, &state).unwrap();
        assert_eq!(load_state(&path), state);

        // Overwriting an existing state file works (Windows rename fallback).
        record_success(&mut state, 43, None, None);
        save_state(&path, &state).unwrap();
        assert_eq!(load_state(&path), state);

        fs::write(&path, "{ not json").unwrap();
        assert_eq!(load_state(&path), UpdateState::default());
        fs::write(&path, r#"{"schema_version": 99}"#).unwrap();
        assert_eq!(load_state(&path), UpdateState::default());
        assert_eq!(load_state(&dir.path().join("missing.json")), UpdateState::default());
    }

    #[test]
    fn take_result_reads_once_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = result_file_in(dir.path());
        assert!(take_result(&path).is_none());
        let result = UpdateResult {
            status: "failed".into(),
            version: Some("0.2.0".into()),
            message: Some("installer exited with code 1".into()),
            timestamp_ms: Some(5),
        };
        fs::write(&path, serde_json::to_string(&result).unwrap()).unwrap();
        assert_eq!(take_result(&path), Some(result));
        assert!(!path.exists());
        // Malformed result is removed silently.
        fs::write(&path, "garbage").unwrap();
        assert!(take_result(&path).is_none());
        assert!(!path.exists());
    }

    #[test]
    fn cleanup_removes_stale_files_but_keeps_active_artifact() {
        let dir = tempfile::tempdir().unwrap();
        let updates = updates_dir_in(dir.path());
        fs::create_dir_all(&updates).unwrap();
        let keep = updates.join("keep.exe");
        fs::write(&keep, b"keep").unwrap();
        fs::write(updates.join("old.part"), b"old").unwrap();
        fs::write(updates.join("old.exe"), b"old").unwrap();
        fs::create_dir_all(updates.join("subdir")).unwrap();
        fs::write(updates.join("subdir").join("x"), b"x").unwrap();
        cleanup_updates_dir(&updates, Some(&keep)).unwrap();
        assert!(keep.exists());
        assert!(!updates.join("old.part").exists());
        assert!(!updates.join("old.exe").exists());
        assert!(!updates.join("subdir").exists());
        // Missing directory is not an error.
        cleanup_updates_dir(&updates.join("missing"), None).unwrap();
    }
}
