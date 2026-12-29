//! Update-check orchestration: throttle state, conditional GitHub request,
//! SemVer filtering and cache persistence.

use std::path::Path;
use std::time::Duration;

use super::fetch::{self, FetchError, FetchOutcome};
use super::release::{parse_releases, UpdateInfo};
use super::state::{self, UpdateState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckResult {
    UpToDate {
        checked_at_ms: u64,
    },
    Available {
        info: UpdateInfo,
        checked_at_ms: u64,
    },
    Failed {
        message: String,
    },
}

impl CheckResult {
    pub fn is_up_to_date(&self) -> bool {
        matches!(self, Self::UpToDate { .. })
    }
}

/// Decide whether `state` already answers an automatic check without hitting
/// the network, returning the cached outcome when throttled.
pub fn cached_outcome_if_throttled(
    state: &UpdateState,
    current_version: &str,
    now_ms: u64,
    interval: Duration,
) -> Option<CheckResult> {
    if state::should_auto_check(state, now_ms, interval) {
        return None;
    }
    let checked_at_ms = state.last_checked_at_ms.unwrap_or(now_ms);
    let release = state.last_release.as_ref().filter(|info| {
        super::semver::is_newer_version(&info.version, current_version)
    });
    if let Some(info) = release {
        return Some(CheckResult::Available {
            info: info.clone(),
            checked_at_ms,
        });
    }
    if let Some(error) = &state.last_error {
        return Some(CheckResult::Failed {
            message: error.clone(),
        });
    }
    Some(CheckResult::UpToDate { checked_at_ms })
}

/// Run an update check.
///
/// `force` bypasses the automatic throttle (manual "Check for updates").
/// Network errors are recorded in the state file (sanitized) and returned as
/// `Failed` so the UI can show a clear retryable message.
pub fn run_check(
    repo_slug: &str,
    current_version: &str,
    state_path: &Path,
    temp_dir: &Path,
    now_ms: u64,
    force: bool,
    interval: Duration,
) -> CheckResult {
    run_check_with(
        repo_slug,
        current_version,
        state_path,
        now_ms,
        force,
        interval,
        |etag| fetch::fetch_releases(repo_slug, etag, Duration::from_secs(15), temp_dir),
    )
}

/// Testable core of [`run_check`] with an injected fetch closure.
pub fn run_check_with<F>(
    repo_slug: &str,
    current_version: &str,
    state_path: &Path,
    now_ms: u64,
    force: bool,
    interval: Duration,
    mut fetch: F,
) -> CheckResult
where
    F: FnMut(Option<&str>) -> Result<FetchOutcome, FetchError>,
{
    let mut state = state::load_state(state_path);
    if !force {
        if let Some(cached) =
            cached_outcome_if_throttled(&state, current_version, now_ms, interval)
        {
            return cached;
        }
    }
    let old_etag = state.etag.clone();
    let old_release = state.last_release.clone();
    let outcome = match fetch(old_etag.as_deref()) {
        Ok(FetchOutcome::NotModified) => {
            if old_release.is_some() {
                Ok((old_etag.clone(), old_release.clone()))
            } else {
                // No cached payload to reuse: retry unconditionally once.
                match fetch(None) {
                    Ok(FetchOutcome::Modified { body, etag }) => {
                        match parse_releases(&body, current_version, repo_slug) {
                            Ok(release) => Ok((etag, release)),
                            Err(err) => Err(err),
                        }
                    }
                    Ok(FetchOutcome::NotModified) => Err("not modified without cache".to_string()),
                    Err(err) => Err(err.to_string()),
                }
            }
        }
        Ok(FetchOutcome::Modified { body, etag }) => {
            match parse_releases(&body, current_version, repo_slug) {
                Ok(release) => Ok((etag, release)),
                Err(err) => Err(err),
            }
        }
        Err(err) => Err(err.to_string()),
    };
    match outcome {
        Ok((etag, release)) => {
            let release = release.filter(|info| {
                super::semver::is_newer_version(&info.version, current_version)
            });
            state::record_success(&mut state, now_ms, etag, release.clone());
            let _ = state::save_state(state_path, &state);
            match release {
                Some(info) => CheckResult::Available {
                    info,
                    checked_at_ms: now_ms,
                },
                None => CheckResult::UpToDate {
                    checked_at_ms: now_ms,
                },
            }
        }
        Err(message) => {
            let sanitized = sanitize_error(&message);
            state::record_failure(&mut state, now_ms, sanitized);
            let _ = state::save_state(state_path, &state);
            CheckResult::Failed { message }
        }
    }
}

/// Keep persisted/logged error text short and free of response bodies/URLs.
fn sanitize_error(message: &str) -> String {
    let trimmed: String = message.chars().take(200).collect();
    trimmed.replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::release::{ArtifactKind, ReleaseAsset, UpdateInfo};

    fn release_body(tag: &str) -> String {
        serde_json::json!([{
            "tag_name": tag,
            "html_url": format!("https://github.com/example/rabby/releases/tag/{tag}"),
            "draft": false,
            "prerelease": tag.contains("beta"),
            "assets": [
                {
                    "name": format!("Rabby-{}-windows-x64-setup.exe", tag.trim_start_matches('v')),
                    "browser_download_url": format!("https://github.com/example/rabby/releases/download/{tag}/Rabby-{}-windows-x64-setup.exe", tag.trim_start_matches('v')),
                    "size": 1024
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": format!("https://github.com/example/rabby/releases/download/{tag}/SHA256SUMS.txt"),
                    "size": 65
                }
            ]
        }])
        .to_string()
    }

    #[test]
    fn first_check_fetches_and_persists_available_release_and_etag() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("update-state.json");
        let mut calls = 0;
        let result = run_check_with(
            "example/rabby",
            "0.1.0",
            &state_path,
            1_000,
            false,
            Duration::from_secs(100),
            |etag| {
                calls += 1;
                assert_eq!(etag, None);
                Ok(FetchOutcome::Modified {
                    body: release_body("v0.2.0"),
                    etag: Some("\"e1\"".into()),
                })
            },
        );
        assert_eq!(calls, 1);
        let CheckResult::Available { info, checked_at_ms } = result else {
            panic!("expected available, got {result:?}");
        };
        assert_eq!(info.version, "0.2.0");
        assert_eq!(checked_at_ms, 1_000);
        let saved = state::load_state(&state_path);
        assert_eq!(saved.last_checked_at_ms, Some(1_000));
        assert_eq!(saved.etag.as_deref(), Some("\"e1\""));
        assert_eq!(saved.last_release.unwrap().version, "0.2.0");
    }

    #[test]
    fn auto_check_is_throttled_and_uses_cache_without_network() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("update-state.json");
        let mut state = UpdateState::default();
        state::record_success(
            &mut state,
            1_000,
            Some("\"e1\"".into()),
            Some(UpdateInfo {
                version: "0.2.0".into(),
                tag: "v0.2.0".into(),
                html_url: "https://github.com/example/rabby/releases/tag/v0.2.0".into(),
                installer: Some(ReleaseAsset {
                    name: "Rabby-0.2.0-windows-x64-setup.exe".into(),
                    url: "https://github.com/example/rabby/releases/download/v0.2.0/Rabby-0.2.0-windows-x64-setup.exe".into(),
                    size: 10,
                }),
                portable: None,
                checksums: None,
            }),
        );
        state::save_state(&state_path, &state).unwrap();

        let result = run_check_with(
            "example/rabby",
            "0.1.0",
            &state_path,
            2_000,
            false,
            Duration::from_secs(3_600),
            |_| panic!("throttled auto check must not call GitHub"),
        );
        let CheckResult::Available { info, checked_at_ms } = result else {
            panic!("expected cached available");
        };
        assert_eq!(info.version, "0.2.0");
        assert_eq!(checked_at_ms, 1_000);

        // Interval elapsed: automatic check fetches again.
        let mut calls = 0;
        let result = run_check_with(
            "example/rabby",
            "0.1.0",
            &state_path,
            3_601_000,
            false,
            Duration::from_secs(3_600),
            |etag| {
                calls += 1;
                assert_eq!(etag, Some("\"e1\""));
                Ok(FetchOutcome::NotModified)
            },
        );
        assert_eq!(calls, 1);
        assert!(matches!(result, CheckResult::Available { .. }));

        // Manual check bypasses the throttle and sends the stored ETag.
        let mut calls = 0;
        let result = run_check_with(
            "example/rabby",
            "0.1.0",
            &state_path,
            2_100,
            true,
            Duration::from_secs(3_600),
            |etag| {
                calls += 1;
                assert_eq!(etag, Some("\"e1\""));
                Ok(FetchOutcome::NotModified)
            },
        );
        assert_eq!(calls, 1);
        assert!(matches!(result, CheckResult::Available { .. }));
    }

    #[test]
    fn up_to_date_and_failure_states_are_cached() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("update-state.json");
        let result = run_check_with(
            "example/rabby",
            "0.2.0",
            &state_path,
            100,
            true,
            Duration::from_secs(3_600),
            |_| Ok(FetchOutcome::Modified { body: release_body("v0.2.0"), etag: Some("e".into()) }),
        );
        assert!(result.is_up_to_date());
        let saved = state::load_state(&state_path);
        assert!(saved.last_release.is_none());
        assert_eq!(saved.etag.as_deref(), Some("e"));

        // Subsequent throttled auto check reports up to date from cache.
        let result = run_check_with(
            "example/rabby",
            "0.2.0",
            &state_path,
            200,
            false,
            Duration::from_secs(3_600),
            |_| panic!("must use cache"),
        );
        assert!(result.is_up_to_date());

        // A failure records the attempt time/error and returns Failed.
        let result = run_check_with(
            "example/rabby",
            "0.2.0",
            &state_path,
            300,
            true,
            Duration::from_secs(3_600),
            |_| Err(FetchError::HttpStatus(503)),
        );
        assert!(matches!(result, CheckResult::Failed { .. }));
        let saved = state::load_state(&state_path);
        assert_eq!(saved.last_checked_at_ms, Some(300));
        assert!(saved.last_error.as_deref().is_some_and(|e| e.contains("503")));
        // Failure throttles automatic retries and reports the cached failure
        // instead of pretending the install is up to date.
        let result = run_check_with(
            "example/rabby",
            "0.2.0",
            &state_path,
            400,
            false,
            Duration::from_secs(3_600),
            |_| panic!("failure should still throttle"),
        );
        assert!(matches!(result, CheckResult::Failed { .. }));
    }

    #[test]
    fn not_modified_without_cache_retries_then_uses_modified_result() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("update-state.json");
        let mut calls = 0;
        let result = run_check_with(
            "example/rabby",
            "0.1.0",
            &state_path,
            100,
            true,
            Duration::from_secs(3_600),
            |etag| {
                calls += 1;
                if calls == 1 {
                    assert_eq!(etag, None);
                    Ok(FetchOutcome::NotModified)
                } else {
                    assert_eq!(etag, None);
                    Ok(FetchOutcome::Modified { body: release_body("v0.2.0"), etag: Some("e".into()) })
                }
            },
        );
        assert_eq!(calls, 2);
        assert!(matches!(result, CheckResult::Available { .. }));

        // Persistent 304 without cache is a failure, not a false success.
        let dir2 = tempfile::tempdir().unwrap();
        let state2 = dir2.path().join("update-state.json");
        let result = run_check_with(
            "example/rabby",
            "0.1.0",
            &state2,
            100,
            true,
            Duration::from_secs(3_600),
            |_| Ok(FetchOutcome::NotModified),
        );
        assert!(matches!(result, CheckResult::Failed { .. }));
    }

    #[test]
    fn stale_cached_release_is_not_offered_when_current_is_newer() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("update-state.json");
        let mut state = UpdateState::default();
        state::record_success(
            &mut state,
            1000,
            Some("e".into()),
            Some(UpdateInfo {
                version: "0.2.0".into(),
                tag: "v0.2.0".into(),
                html_url: "https://github.com/example/rabby/releases/tag/v0.2.0".into(),
                installer: None,
                portable: None,
                checksums: None,
            }),
        );
        state::save_state(&state_path, &state).unwrap();
        let result = run_check_with(
            "example/rabby",
            "0.3.0",
            &state_path,
            2000,
            false,
            Duration::from_secs(3_600),
            |_| panic!("cached"),
        );
        assert!(result.is_up_to_date());
    }

    #[test]
    fn download_target_selection_works_from_check_result() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("update-state.json");
        let result = run_check_with(
            "example/rabby",
            "0.1.0",
            &state_path,
            1,
            true,
            Duration::from_secs(60),
            |_| Ok(FetchOutcome::Modified { body: release_body("v0.2.0"), etag: None }),
        );
        let CheckResult::Available { info, .. } = result else {
            panic!("expected available");
        };
        let target = crate::update::release::select_download_target(&info, false).unwrap();
        assert_eq!(target.kind, ArtifactKind::Installer);
        assert_eq!(target.file_name, "Rabby-0.2.0-windows-x64-setup.exe");
    }
}
