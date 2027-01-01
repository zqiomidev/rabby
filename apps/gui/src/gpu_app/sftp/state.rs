//! Pure state and helpers for the SFTP file sidebar (docs/15 §7).
//!
//! The sidebar never holds SSH/SFTP connections or secrets; all remote state
//! arrives from Core via `sftp.*` responses and `sftpTransferProgress` events.

use std::collections::{BTreeMap, BTreeSet};

use rabby_protocol::{
    SftpFileEntry, SftpTransferDirection, SftpTransferInfo, SftpTransferState,
};

/// Target marker Core assigns to internal drag-out staging jobs. Internal
/// staging is never shown as a user transfer (docs/15 §5/§7).
pub(in crate::gpu_app) const INTERNAL_STAGE_TARGET: &str = "sftp-drag";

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

/// Anchored row context menu (download / rename / delete).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::gpu_app) struct SftpRowMenu {
    pub(in crate::gpu_app) path: String,
    pub(in crate::gpu_app) is_dir: bool,
    pub(in crate::gpu_app) x: f32,
    pub(in crate::gpu_app) y: f32,
}

/// Aggregated transfer summary shown in the sidebar footer bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::gpu_app) struct SftpTransferSummary {
    pub(in crate::gpu_app) active: usize,
    pub(in crate::gpu_app) failed: usize,
    pub(in crate::gpu_app) completed: usize,
    /// Aggregate progress of active transfers (`None` when nothing is active).
    pub(in crate::gpu_app) fraction: Option<f32>,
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
    /// Latest list path requested by the user (guards stale responses).
    pub(in crate::gpu_app) requested_path: Option<String>,
    /// Monotonic list request sequence; responses with an older seq are ignored.
    pub(in crate::gpu_app) list_seq: u64,
    /// Directory listing error (shown in the body with a retry action).
    pub(in crate::gpu_app) error: Option<String>,
    /// Non-navigation operation error (banner above the list).
    pub(in crate::gpu_app) action_error: Option<String>,
    pub(in crate::gpu_app) input_mode: SftpInputMode,
    /// Width in logical px, clamped by `metrics.sftp.sidebar_*`.
    pub(in crate::gpu_app) width: Option<f32>,
    /// User-visible transfers (upload/download); internal staging excluded.
    pub(in crate::gpu_app) transfers: BTreeMap<String, SftpTransferInfo>,
    /// Conflict retry context keyed by transfer id (resolved from RPC response
    /// before the asynchronous job can report `sftp_conflict`).
    pub(in crate::gpu_app) transfer_ops: BTreeMap<String, SftpConflictOp>,
    /// Whether the收纳式 transfer panel is expanded.
    pub(in crate::gpu_app) transfers_open: bool,
    /// Remote path -> staged real local path (prepared for outbound drag).
    pub(in crate::gpu_app) staged: BTreeMap<String, String>,
    /// Remote paths with an in-flight staging RPC.
    pub(in crate::gpu_app) staging: BTreeSet<String>,
    pub(in crate::gpu_app) drop_highlight: bool,
    pub(in crate::gpu_app) dialog: Option<SftpDialog>,
    /// Inline validation error for the mkdir/rename dialog input.
    pub(in crate::gpu_app) dialog_error: Option<String>,
    pub(in crate::gpu_app) selected: Option<String>,
    /// Header "more" menu (upload / mkdir / refresh / dock side).
    pub(in crate::gpu_app) more_menu_open: bool,
    /// Row right-click context menu.
    pub(in crate::gpu_app) context_menu: Option<SftpRowMenu>,
}

impl Default for SftpPanelState {
    fn default() -> Self {
        Self {
            open: false,
            session_id: None,
            path: "/".into(),
            files: Vec::new(),
            loading: false,
            requested_path: None,
            list_seq: 0,
            error: None,
            action_error: None,
            input_mode: SftpInputMode::None,
            width: None,
            transfers: BTreeMap::new(),
            transfer_ops: BTreeMap::new(),
            transfers_open: false,
            staged: BTreeMap::new(),
            staging: BTreeSet::new(),
            drop_highlight: false,
            dialog: None,
            dialog_error: None,
            selected: None,
            more_menu_open: false,
            context_menu: None,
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

/// Resolve text entered in the path bar: absolute paths pass through,
/// relative paths resolve against the current directory.
pub(in crate::gpu_app) fn resolve_input_path(current: &str, input: &str) -> String {
    let input = input.trim();
    if input.starts_with('/') {
        input.to_string()
    } else {
        join_path(current, input)
    }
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

/// Compact breadcrumb list for the narrow sidebar: keeps root, an ellipsis
/// marker and the last segments when the path is too deep. `None` target marks
/// the non-clickable ellipsis separator.
pub(in crate::gpu_app) fn display_breadcrumbs(
    path: &str,
    max_visible: usize,
) -> Vec<(String, Option<String>)> {
    let all = breadcrumbs(path);
    let limit = max_visible.max(2);
    if all.len() <= limit {
        return all.into_iter().map(|(label, target)| (label, Some(target))).collect();
    }
    let tail = limit.saturating_sub(2).max(1);
    let mut out: Vec<(String, Option<String>)> = Vec::with_capacity(tail + 2);
    out.push((all[0].0.clone(), Some(all[0].1.clone())));
    out.push(("…".to_string(), None));
    for (label, target) in all.into_iter().skip(1).rev().take(tail).collect::<Vec<_>>().into_iter().rev() {
        out.push((label, Some(target)));
    }
    out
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

/// Clamp a sidebar width to `metrics.sftp.sidebar_*` bounds.
pub(in crate::gpu_app) fn clamp_width(width: f32, min: f32, max: f32) -> f32 {
    width.clamp(min.min(max), max.max(min))
}

/// True for Core's internal drag-out staging jobs (never user-visible).
pub(in crate::gpu_app) fn is_internal_staging(transfer: &SftpTransferInfo) -> bool {
    transfer.target == INTERNAL_STAGE_TARGET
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

/// Percentage (0–100) for a transfer when its total size is known.
pub(in crate::gpu_app) fn transfer_percent(transfer: &SftpTransferInfo) -> Option<u32> {
    if transfer.total > 0 {
        let ratio = (transfer.transferred as f64 / transfer.total as f64).clamp(0.0, 1.0);
        Some((ratio * 100.0).floor() as u32)
    } else if transfer.state == SftpTransferState::Done {
        Some(100)
    } else {
        None
    }
}

/// Percent displayed for a single transfer row (running with unknown total
/// reports 0%).
pub(in crate::gpu_app) fn transfer_display_percent(transfer: &SftpTransferInfo) -> u32 {
    transfer_percent(transfer).unwrap_or(0)
}

/// Direction icon name for a transfer row.
pub(in crate::gpu_app) fn transfer_direction_icon(transfer: &SftpTransferInfo) -> &'static str {
    match transfer.direction {
        SftpTransferDirection::Upload => "upload",
        SftpTransferDirection::Download => "download",
    }
}

/// User-visible transfers sorted for the transfer panel: active first, then
/// failed, then completed/cancelled; stable by transfer id inside a group.
pub(in crate::gpu_app) fn sorted_transfers(
    transfers: &BTreeMap<String, SftpTransferInfo>,
) -> Vec<SftpTransferInfo> {
    let mut list: Vec<SftpTransferInfo> = transfers
        .values()
        .filter(|t| !is_internal_staging(t))
        .cloned()
        .collect();
    list.sort_by(|a, b| {
        let rank = |t: &SftpTransferInfo| match t.state {
            SftpTransferState::Running => 0u8,
            SftpTransferState::Error => 1,
            SftpTransferState::Done | SftpTransferState::Cancelled => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.transfer_id.cmp(&b.transfer_id))
    });
    list
}

/// Aggregate visible transfers into a compact footer summary. Returns `None`
/// when no user-visible transfers exist (internal staging never counts).
pub(in crate::gpu_app) fn transfer_summary(
    transfers: &BTreeMap<String, SftpTransferInfo>,
) -> Option<SftpTransferSummary> {
    let mut active = 0usize;
    let mut failed = 0usize;
    let mut completed = 0usize;
    let mut transferred = 0u64;
    let mut total = 0u64;
    for transfer in transfers.values().filter(|t| !is_internal_staging(t)) {
        match transfer.state {
            SftpTransferState::Running => {
                active += 1;
                transferred = transferred.saturating_add(transfer.transferred);
                total = total.saturating_add(transfer.total);
            }
            SftpTransferState::Error => failed += 1,
            SftpTransferState::Done | SftpTransferState::Cancelled => completed += 1,
        }
    }
    if active == 0 && failed == 0 && completed == 0 {
        return None;
    }
    let fraction = if active > 0 {
        Some(if total > 0 {
            (transferred as f64 / total as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        })
    } else {
        None
    };
    Some(SftpTransferSummary {
        active,
        failed,
        completed,
        fraction,
    })
}

/// Summary percentage for the footer label/progress bar.
pub(in crate::gpu_app) fn summary_percent(summary: &SftpTransferSummary) -> u32 {
    summary
        .fraction
        .map(|fraction| (fraction.clamp(0.0, 1.0) * 100.0).round() as u32)
        .unwrap_or(0)
}

/// Display name of a transfer (basename of its source path).
pub(in crate::gpu_app) fn transfer_display_name(transfer: &SftpTransferInfo) -> String {
    transfer
        .source
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(&transfer.source)
        .to_string()
}

/// Error text shown under a failed transfer row.
pub(in crate::gpu_app) fn transfer_error_text(transfer: &SftpTransferInfo) -> Option<String> {
    if transfer.state != SftpTransferState::Error {
        return None;
    }
    if let Some(message) = transfer.error_message.as_ref().filter(|m| !m.trim().is_empty()) {
        return Some(message.clone());
    }
    transfer
        .error_code
        .as_ref()
        .filter(|code| !code.trim().is_empty())
        .cloned()
}

/// True when there are terminal (finished/failed/cancelled) entries to clear.
pub(in crate::gpu_app) fn has_terminal_transfers(
    transfers: &BTreeMap<String, SftpTransferInfo>,
) -> bool {
    transfers
        .values()
        .any(|t| !is_internal_staging(t) && !is_transfer_active(t))
}

/// Whether a list response/error for `pending_seq` should update the view
/// given the latest user-requested sequence. Stale responses after quick
/// navigation/refresh are ignored so they cannot overwrite the newer
/// directory or reset loading.
pub(in crate::gpu_app) fn should_apply_list_response(latest_seq: u64, pending_seq: u64) -> bool {
    pending_seq != 0 && latest_seq == pending_seq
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

    fn transfer(id: &str, state: SftpTransferState, target: &str) -> SftpTransferInfo {
        SftpTransferInfo {
            transfer_id: id.into(),
            session_id: "s-1".into(),
            direction: SftpTransferDirection::Download,
            source: "/home/u/a.txt".into(),
            target: target.into(),
            transferred: 5,
            total: 10,
            state,
            error_code: None,
            error_message: None,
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
        assert_eq!(resolve_input_path("/home/user", "docs"), "/home/user/docs");
        assert_eq!(resolve_input_path("/home/user", "/etc"), "/etc");
        assert_eq!(resolve_input_path("/home/user", ".."), "/home/user/..");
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
    fn display_breadcrumbs_keeps_root_and_tail_when_deep() {
        let crumbs = display_breadcrumbs("/home/user/projects/app/src", 4);
        assert_eq!(crumbs[0], ("/".into(), Some("/".into())));
        assert_eq!(crumbs[1], ("…".into(), None));
        assert_eq!(crumbs[2], ("app".into(), Some("/home/user/projects/app".into())));
        assert_eq!(crumbs[3], ("src".into(), Some("/home/user/projects/app/src".into())));
        let shallow = display_breadcrumbs("/home/user", 4);
        assert_eq!(shallow.len(), 3);
        assert!(shallow.iter().all(|(_, target)| target.is_some()));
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

    #[test]
    fn internal_staging_is_excluded_from_transfer_queue_and_summary() {
        let mut transfers = BTreeMap::new();
        transfers.insert(
            "t-stage".into(),
            transfer("t-stage", SftpTransferState::Running, INTERNAL_STAGE_TARGET),
        );
        assert!(transfer_summary(&transfers).is_none());
        assert!(sorted_transfers(&transfers).is_empty());
        assert!(!has_terminal_transfers(&transfers));

        transfers.insert(
            "t-up".into(),
            transfer("t-up", SftpTransferState::Running, "/home/u"),
        );
        transfers.insert(
            "t-err".into(),
            transfer("t-err", SftpTransferState::Error, "C:/tmp"),
        );
        transfers.insert(
            "t-done".into(),
            transfer("t-done", SftpTransferState::Done, "C:/tmp"),
        );
        let summary = transfer_summary(&transfers).expect("visible summary");
        assert_eq!(summary.active, 1);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.completed, 1);
        assert_eq!(summary_percent(&summary), 50);
        let sorted = sorted_transfers(&transfers);
        assert_eq!(
            sorted.iter().map(|t| t.transfer_id.as_str()).collect::<Vec<_>>(),
            vec!["t-up", "t-err", "t-done"]
        );
        assert!(has_terminal_transfers(&transfers));
    }

    #[test]
    fn stale_list_responses_are_ignored() {
        assert!(should_apply_list_response(2, 2));
        assert!(!should_apply_list_response(3, 2));
        assert!(!should_apply_list_response(0, 0));
        assert!(!should_apply_list_response(1, 0));
    }

    #[test]
    fn reset_for_session_clears_transient_ui_state_but_keeps_width() {
        let mut state = SftpPanelState::default();
        state.width = Some(400.0);
        state.more_menu_open = true;
        state.transfers_open = true;
        state.action_error = Some("err".into());
        state.reset_for_session(Some("s-2".into()));
        assert_eq!(state.session_id.as_deref(), Some("s-2"));
        assert_eq!(state.width, Some(400.0));
        assert!(!state.more_menu_open);
        assert!(!state.transfers_open);
        assert!(state.action_error.is_none());
        assert!(state.transfers.is_empty());
    }
}
