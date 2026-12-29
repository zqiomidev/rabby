//! GUI self-update support (`docs/09-naming-and-packaging.md` §5.6).
//!
//! - [`semver`]: SemVer parsing/comparison (including pre-releases).
//! - [`release`]: GitHub Releases payload parsing, asset selection and
//!   `SHA256SUMS.txt` lookup.
//! - [`state`]: throttled check cache (`update-state.json`) and installer
//!   result (`update-result.json`) under `<data-root>/state/`.
//! - [`fetch`]: conditional GitHub API requests via system `curl`.
//! - [`download`]: cancellable asset download + SHA-256 verification.
//! - [`check`]: throttle/cache + conditional request orchestration.
//! - [`install`]: detached PowerShell installer helper and Core graceful
//!   shutdown request.
//!
//! Everything here is GPUI-free so the modules stay unit-testable and keep
//! the GUI render thread free of network/disk work.

pub mod check;
pub mod download;
pub mod fetch;
pub mod install;
pub mod release;
pub mod semver;
pub mod state;

pub use check::{run_check, CheckResult};
pub use download::{
    download_and_verify, sha256_file, verify_sha256_file, DownloadError, DownloadNotice,
    DownloadedArtifact,
};
pub use fetch::{FetchError, FetchOutcome};
pub use install::{
    current_install_layout, detect_install_layout, preferred_artifact_kind,
    shutdown_core_gracefully, spawn_update_helper, write_abort_file, InstallHelperRequest,
    InstallLayout,
};
pub use release::{
    parse_releases, parse_sha256sums, expected_sha256, safe_asset_file_name,
    select_assets, select_download_target, validate_release_url, ArtifactKind, DownloadTarget,
    ReleaseAsset, TargetError, UpdateInfo,
};
pub use state::{
    cleanup_updates_dir, load_state, now_ms, record_failure, record_success, result_file,
    result_file_in, save_state, should_auto_check, state_file, state_file_in, take_result,
    updates_dir, updates_dir_in, UpdateResult, UpdateState, AUTO_CHECK_DELAY, AUTO_CHECK_INTERVAL,
    RESULT_FILE_NAME, STATE_FILE_NAME, UPDATES_DIR_NAME,
};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Repository slug (`owner/repo`) derived from Cargo metadata.
pub fn repo_slug() -> String {
    let repo = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    let mut parts: Vec<&str> = repo.rsplit('/').take(2).collect();
    parts.reverse();
    parts.join("/")
}

/// Current GUI version from Cargo metadata.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Candidate `curl` binaries (system `curl.exe`/`curl`).
pub(crate) fn curl_programs() -> &'static [&'static str] {
    if cfg!(windows) {
        &["curl.exe", "curl"]
    } else {
        &["curl"]
    }
}

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Process-unique short id for scratch/helper file names.
pub(crate) fn unique_id() -> String {
    let counter = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{}-{}", std::process::id(), nanos, counter)
}

/// Unique scratch path under `dir` (path is not created).
pub(crate) fn unique_temp_path(dir: &Path, prefix: &str, extension: &str) -> PathBuf {
    dir.join(format!("{prefix}-{}.{extension}", unique_id()))
}

/// Clean up stale update downloads/helper scripts at GUI startup. Any active
/// download state is in-memory only, so everything in the cache dir is stale.
pub fn cleanup_after_startup() {
    let state_dir = rabby_paths::state_dir();
    let _ = state::cleanup_updates_dir(&updates_dir_in(&state_dir), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_slug_and_current_version_come_from_cargo_metadata() {
        let slug = repo_slug();
        let mut parts = slug.split('/');
        assert!(parts.next().is_some_and(|p| !p.is_empty()));
        assert!(parts.next().is_some_and(|p| !p.is_empty()));
        assert_eq!(parts.next(), None);
        assert_eq!(current_version(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn unique_paths_are_distinct_and_under_dir() {
        let dir = Path::new("/tmp/rabby-update-test");
        let a = unique_temp_path(dir, "x", "tmp");
        let b = unique_temp_path(dir, "x", "tmp");
        assert_ne!(a, b);
        assert_eq!(a.parent(), Some(dir));
        assert!(a.extension().is_some());
    }
}
