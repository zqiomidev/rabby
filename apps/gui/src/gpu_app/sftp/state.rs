//! Pure state and helpers for the SFTP file sidebar (docs/15 §6).
//!
//! The sidebar never holds SSH/SFTP connections or secrets; all remote state
//! arrives from Core via `sftp.*` responses and `sftpTransferProgress` events.

use std::collections::BTreeMap;

use rabby_protocol::{SftpFileEntry, SftpTransferInfo, SftpTransferState};

/// Which purpose the shared single-line SFTP input currently serves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::gpu_app) enum SftpInputMode {
    #[default]
    None,
    Path,
    Mkdir,
    Rename,
}

/// Operation that triggered an overwrite conflict and can be retried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::gpu_app) enum SftpConflictOp {
    Upload {
        local_paths: Vec<String>,
        remote_dir: String,
    },
    Download {
        remote_paths: Vec<String>,
        local_dir: String,
    },
    Rename {
        from: String,
        to: String,
    },
}

/// Active modal dialog on the SFTP sidebar (rendered with the shared `Dialog`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::gpu_app) enum SftpDialog {
    Mkdir,
    Rename { path: String },
    Delete { path: String, is_dir: bool },
    Overwrite { operation: SftpConflictOp, message: String },
}

/// Per-active-session SFTP UI state.
pub struct SftpPanelState {
    /// Sidebar visibility for the active session.
    pub(in crate::gpu_app) open: bool,
    /// Session this state belongs to; reset when switching sessions.
    pub(in crate::gpu_app) session_id: Option<String>,
    pub(in crate::gpu_app) path: String,
    pub(in crate::gpu_app) files: Vec<SftpFileEntry>,
    pub(in crate::gpu_app) loading: bool,
    pub(in crate::gpu_app) error: Option<String>,
    pub(in crate::gpu_app) input_mode: SftpInputMode,
    pub(in crate::gpu_app) filter: String,
    /// Width in logical px, clamped by `metrics.sftp.sidebar_*`.
    pub(in crate::gpu_app) width: Option<f32>,
    pub(in crate::gpu_app) transfers: BTreeMap<String, SftpTransferInfo>,
    /// Remote path -> staged real local path (prepared for outbound drag).
    pub(in crate::gpu_app) staged: BTreeMap<String, String>,
    pub(in crate::gpu_app) drop_highlight: bool,
    pub(in crate::gpu_app) dialog: Option<SftpDialog>,
    pub(in crate::gpu_app) selected: Option<String>,
}

impl Default for SftpPanelState {
    fn default() -> Self {
        Self {
            open: false,
            session_id: None,
            path: "/".into(),
            files: Vec::new(),
            loading: false,
            error: None,
            input_mode: SftpInputMode::None,
            filter: String::new(),
            width: None,
            transfers: BTreeMap::new(),
            staged: BTreeMap::new(),
            drop_highlight: false,
            dialog: None,
            selected: None,
        }
    }
}

impl SftpPanelState {
    /// Reset all transient state when switching to a different session or
    /// closing the sidebar (width preference survives).
    pub(in crate::gpu_app) fn reset_for_session(&mut self, session_id: Option<String>) {
        let width = self.width;
        *self = Self {
            session_id,
            width,
            ..Self::default()
        };
    }
}

/// Human-readable byte size with binary units.
pub(in crate::gpu_app) fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Unix epoch seconds -> `YYYY-MM-DD HH:MM` UTC.
pub(in crate::gpu_app) fn format_modified(secs: u32) -> String {
    let days = u64::from(secs) / 86_400;
    let rem = u64::from(secs) % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}

/// Parent directory of a normalized absolute POSIX path (`/` -> `None`).
pub(in crate::gpu_app) fn parent_path(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let idx = trimmed.rfind('/')?;
    if idx == 0 {
        Some("/".into())
    } else {
        Some(trimmed[..idx].to_string())
    }
}

/// Join a directory and an entry name in POSIX form.
pub(in crate::gpu_app) fn join_path(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

/// Breadcrumb segments of an absolute remote path, including root `/`.
pub(in crate::gpu_app) fn breadcrumbs(path: &str) -> Vec<(String, String)> {
    let mut parts = vec![("/".to_string(), "/".to_string())];
    let mut acc = String::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        acc.push('/');
        acc.push_str(seg);
        parts.push((seg.to_string(), acc.clone()));
    }
    parts
}

/// Filter + sort files (directories first, then case-insensitive name).
pub(in crate::gpu_app) fn visible_files(files: &[SftpFileEntry], filter: &str) -> Vec<SftpFileEntry> {
    let needle = filter.trim().to_lowercase();
    let mut list: Vec<SftpFileEntry> = files
        .iter()
        .filter(|f| needle.is_empty() || f.name.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    list.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

pub(in crate::gpu_app) fn is_transfer_active(transfer: &SftpTransferInfo) -> bool {
    matches!(transfer.state, SftpTransferState::Running)
}

pub(in crate::gpu_app) fn transfer_state_key(transfer: &SftpTransferInfo) -> &'static str {
    match transfer.state {
        SftpTransferState::Running => "sftp.transfer_running",
        SftpTransferState::Done => "sftp.transfer_done",
        SftpTransferState::Cancelled => "sftp.transfer_cancelled",
        SftpTransferState::Error => "sftp.transfer_error",
    }
}

/// Clamp a sidebar width to `metrics.sftp.sidebar_*` bounds.
pub(in crate::gpu_app) fn clamp_width(width: f32, min: f32, max: f32) -> f32 {
    width.clamp(min.min(max), max.max(min))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool) -> SftpFileEntry {
        SftpFileEntry {
            name: name.into(),
            path: format!("/home/u/{name}"),
            is_dir,
            is_symlink: false,
            size: 10,
            modified: 0,
            mode: 0o644,
            mode_string: "-rw-r--r--".into(),
        }
    }

    #[test]
    fn size_and_time_formatting() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1536), "1.5 KiB");
        assert_eq!(format_modified(0), "1970-01-01 00:00");
        assert_eq!(format_modified(1_704_067_200), "2024-01-01 00:00");
    }

    #[test]
    fn paths_and_breadcrumbs() {
        assert_eq!(parent_path("/"), None);
        assert_eq!(parent_path("/home").as_deref(), Some("/"));
        assert_eq!(parent_path("/home/user/docs").as_deref(), Some("/home/user"));
        assert_eq!(join_path("/home/", "a.txt"), "/home/a.txt");
        assert_eq!(
            breadcrumbs("/home/user"),
            vec![
                ("/".into(), "/".into()),
                ("home".into(), "/home".into()),
                ("user".into(), "/home/user".into())
            ]
        );
    }

    #[test]
    fn visible_files_sorts_dirs_first_and_filters() {
        let files = vec![entry("zeta.txt", false), entry("alpha", true), entry("beta.log", false)];
        let all = visible_files(&files, "");
        assert_eq!(all.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["alpha", "beta.log", "zeta.txt"]);
        let filtered = visible_files(&files, "LOG");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "beta.log");
    }

    #[test]
    fn clamp_width_respects_bounds() {
        assert_eq!(clamp_width(100.0, 240.0, 560.0), 240.0);
        assert_eq!(clamp_width(900.0, 240.0, 560.0), 560.0);
        assert_eq!(clamp_width(350.0, 240.0, 560.0), 350.0);
    }
}
