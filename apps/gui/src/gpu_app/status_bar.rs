//! tmux-style segmented session status bar at the bottom of the main column.
//! One flat bar: active-session block (state dot + name + state), connection
//! target, traffic rates, then right-aligned plugin status segments + reconnect
//! (rightmost) as the session-action entry points.
//!
//! The right action segment order is strictly:
//! `[插件更多（有插件工具栏动作时）] → [SFTP 文件（仅 SSH）] → [命令栏显隐] → [日志录制] → [重新连接]`.
//! The command-bar toggle and logging segment are native GUI features (always
//! available, calling Core's `session.logging` RPC); external plugins may still
//! contribute pure-data status-bar segments.
//!
//! All chrome text uses the monospace UI family so the bar reads like a
//! classic terminal statusline rather than a toolbar card. Colors come from
//! [`Palette`] tokens and every visible size from `metrics:` tokens.

use gpui::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, SharedString,
    Styled as _,
};
use rabby_protocol::{
    ConnectionType, PluginStatusBarItem, SessionState, SessionStats, STATUS_BAR_SLOT_RIGHT,
};
use rabby_theme::MetricsKey;

use super::quick_connect::ProfileConnection;
use super::util::{mono_font, rp, status_dot, tip, Palette};
use crate::profile_parse::ProfileMeta;
use super::widgets::{status_segment, StatusSegment};
use super::GuiApp;
use crate::i18n::{t, t_args};

/// Sampled per-session counters plus derived byte rates (GUI-only view state).
#[derive(Debug, Default)]
pub(crate) struct StatsView {
    pub stats: SessionStats,
    pub input_rate: f64,
    pub output_rate: f64,
    last_sample: Option<(std::time::Instant, u64, u64)>,
}

impl StatsView {
    /// Apply a sampled stats snapshot and return true when any displayed value
    /// (counters or derived byte rates) changed since the previous sample.
    pub fn apply_sample(&mut self, stats: SessionStats, now: std::time::Instant) -> bool {
        let previous_stats = self.stats;
        let previous_input_rate = self.input_rate;
        let previous_output_rate = self.output_rate;
        if let Some((at, prev_in, prev_out)) = self.last_sample {
            let secs = now.duration_since(at).as_secs_f64();
            if secs >= 0.05 {
                self.input_rate = stats.input_bytes.saturating_sub(prev_in) as f64 / secs;
                self.output_rate = stats.output_bytes.saturating_sub(prev_out) as f64 / secs;
            }
        }
        self.stats = stats;
        self.last_sample = Some((now, stats.input_bytes, stats.output_bytes));
        self.stats != previous_stats
            || self.input_rate != previous_input_rate
            || self.output_rate != previous_output_rate
    }
}

/// Compact byte formatting for the status bar (`0 B`, `1.2 KB`, `3.4 MB`).
pub(super) fn format_bytes(bytes: u64) -> String {
    const UNIT: f64 = 1024.0;
    let value = bytes as f64;
    if value < UNIT {
        format!("{bytes} B")
    } else if value < UNIT * UNIT {
        format!("{:.1} KB", value / UNIT)
    } else if value < UNIT * UNIT * UNIT {
        format!("{:.1} MB", value / (UNIT * UNIT))
    } else {
        format!("{:.1} GB", value / (UNIT * UNIT * UNIT))
    }
}

/// Native right-side action segments rendered before external plugin items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct StatusActionSegments {
    pub command_bar: bool,
    pub recording: bool,
}

/// Visibility of the native right-side action segments from the two feature
/// master switches: quick commands (`quick-commands` Profile `enabled`) controls
/// the command-bar toggle, session logging (`logging.sessions.feature_enabled`)
/// controls the recording toggle. Order stays `command_bar` then `recording`.
pub(super) fn status_action_segments(
    quick_commands_enabled: bool,
    session_logging_enabled: bool,
) -> StatusActionSegments {
    StatusActionSegments {
        command_bar: quick_commands_enabled,
        recording: session_logging_enabled,
    }
}

pub(super) fn format_rate(bytes_per_sec: f64) -> String {
    let rounded = if bytes_per_sec.is_finite() && bytes_per_sec > 0.0 {
        bytes_per_sec.round() as u64
    } else {
        0
    };
    format!("{}/s", format_bytes(rounded))
}

fn state_label(state: &SessionState) -> String {
    t(match state {
        SessionState::Starting => "common.connecting",
        SessionState::Connected => "common.connected",
        SessionState::Disconnected => "common.disconnected",
        SessionState::Reconnecting => "common.reconnecting",
        SessionState::Failed => "common.failed",
        SessionState::Closed => "common.closed",
    })
}

fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Format `host:port` for remote endpoints (IPv6 hosts are bracketed).
fn format_endpoint(host: &str, port: u16) -> String {
    let host = host.trim();
    if host.is_empty() {
        return String::new();
    }
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn shell_program_label(program: &str) -> String {
    let program = program.trim();
    let base = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let lower = base.to_ascii_lowercase();
    match lower.as_str() {
        "pwsh" | "pwsh.exe" => t("connections.option.shell_pwsh"),
        "powershell" | "powershell.exe" => t("connections.option.shell_powershell"),
        "cmd" | "cmd.exe" => t("connections.option.shell_cmd"),
        "git-bash" | "git-bash.exe" => t("connections.option.shell_git_bash"),
        "bash" | "bash.exe" => t("connections.option.shell_bash"),
        "zsh" | "zsh.exe" => t("connections.option.shell_zsh"),
        "fish" | "fish.exe" => t("connections.option.shell_fish"),
        _ if lower.contains("git") && lower.contains("bash") => {
            t("connections.option.shell_git_bash")
        }
        _ => base.to_string(),
    }
}

/// Human-readable local shell type/name for the status bar: explicit
/// `connection.shell.program` wins, then the shell preset, then keywords in
/// the profile id/name (auto-detected and built-in local shells).
fn local_shell_label(
    meta: Option<&ProfileMeta>,
    conn: Option<&ProfileConnection>,
    profile_id: &str,
    name: &str,
) -> String {
    if let Some(program) = meta
        .and_then(|m| m.shell_program.as_deref())
        .map(str::trim)
        .filter(|program| !program.is_empty())
    {
        return shell_program_label(program);
    }
    if let Some(preset) = meta
        .and_then(|m| m.shell.as_deref())
        .map(str::trim)
        .filter(|preset| !preset.is_empty())
    {
        match preset.to_ascii_lowercase().as_str() {
            "powershell" => return t("connections.option.shell_powershell"),
            "pwsh" => return t("connections.option.shell_pwsh"),
            "cmd" => return t("connections.option.shell_cmd"),
            "git-bash" => return t("connections.option.shell_git_bash"),
            "bash" => return t("connections.option.shell_bash"),
            "zsh" => return t("connections.option.shell_zsh"),
            "fish" => return t("connections.option.shell_fish"),
            "auto" => {}
            other => return other.to_string(),
        }
    }
    let conn_name = conn.and_then(|c| c.name.as_deref()).unwrap_or("");
    let text = format!("{profile_id} {name} {conn_name}").to_ascii_lowercase();
    if text.contains("git-bash") || text.contains("git bash") || (text.contains("git") && text.contains("bash")) {
        return t("connections.option.shell_git_bash");
    }
    if text.contains("pwsh") || text.contains("powershell 7") || text.contains("windows-pwsh") {
        return t("connections.option.shell_pwsh");
    }
    if text.contains("powershell") {
        return t("connections.option.shell_powershell");
    }
    if text.contains("cmd") || text.contains("command prompt") {
        return t("connections.option.shell_cmd");
    }
    if text.contains("zsh") {
        return t("connections.option.shell_zsh");
    }
    if text.contains("fish") {
        return t("connections.option.shell_fish");
    }
    if text.contains("bash") {
        return t("connections.option.shell_bash");
    }
    let name = name.trim();
    if !name.is_empty() {
        name.to_string()
    } else {
        profile_id.to_string()
    }
}

/// Connection type + endpoint summary shown next to the session state:
/// SSH/Telnet `host:port`, Serial `device · baud`, WSL distribution/type and
/// Local Shell actual shell name.
fn connection_summary(
    connection_type: ConnectionType,
    meta: Option<&ProfileMeta>,
    conn: Option<&ProfileConnection>,
    profile_id: &str,
    name: &str,
) -> String {
    match connection_type {
        ConnectionType::Ssh | ConnectionType::Telnet => {
            let host = meta
                .and_then(|m| m.host.clone())
                .or_else(|| conn.and_then(|c| c.host.clone()))
                .unwrap_or_default();
            let default_port = if connection_type == ConnectionType::Ssh { 22 } else { 23 };
            let port = meta
                .and_then(|m| m.port)
                .or_else(|| conn.and_then(|c| c.port))
                .unwrap_or(default_port);
            let endpoint = format_endpoint(&host, port);
            if endpoint.is_empty() {
                let name = name.trim();
                if !name.is_empty() {
                    name.to_string()
                } else {
                    profile_id.to_string()
                }
            } else {
                endpoint
            }
        }
        ConnectionType::Serial => {
            let device = meta
                .and_then(|m| m.device.clone())
                .or_else(|| conn.and_then(|c| c.device.clone()))
                .map(|device| device.trim().to_string())
                .filter(|device| !device.is_empty());
            let baud = meta
                .and_then(|m| m.baud_rate)
                .or_else(|| conn.and_then(|c| c.baud_rate));
            match (device, baud) {
                (Some(device), Some(baud)) => format!("{device} · {baud}"),
                (None, Some(baud)) => baud.to_string(),
                (Some(device), None) => device,
                (None, None) => t("common.serial"),
            }
        }
        ConnectionType::Wsl => meta
            .and_then(|m| m.distro.clone())
            .map(|distro| distro.trim().to_string())
            .filter(|distro| !distro.is_empty())
            .unwrap_or_else(|| "WSL".to_string()),
        ConnectionType::Local => local_shell_label(meta, conn, profile_id, name),
    }
}

impl GuiApp {
    pub(super) fn render_status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let Some(session_id) = self.active_session_id() else {
            return div().into_any_element();
        };
        let plugin_more = self.render_session_plugin_more(&session_id, cx);
        let Some(session) = self.sessions.get(&session_id) else {
            return div().into_any_element();
        };
        let state = session.info.state.clone();
        let recording = session.info.recording;
        let connection_type = session.info.connection_type;
        let profile_id = session.info.profile_id.clone();
        let sftp_unsupported = session.sftp_unsupported;
        let session_name = self.session_display_name(&session.info);
        let raw_name = if session_name.trim().is_empty() {
            profile_id.clone()
        } else {
            session_name.clone()
        };
        let short_id = super::util::short_session_id(&session_id);
        let label = state_label(&state);
        let (block_bg, state_color) = match state {
            SessionState::Connected => (p.success_tint, p.success),
            SessionState::Starting | SessionState::Reconnecting => (p.warning_tint, p.warning),
            SessionState::Disconnected | SessionState::Failed => (p.danger_tint, p.danger),
            SessionState::Closed => (p.bg_active, p.text_muted),
        };

        let meta = self.profile_meta.get(&profile_id);
        let conn = self.connection_info.get(&profile_id);
        let target = connection_summary(
            connection_type,
            meta,
            conn,
            &profile_id,
            &raw_name,
        );
        let target = shorten(&target, 36);

        let identity = tip(
            div()
                .id("status-identity")
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .h_full()
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .flex_shrink_0()
                .bg(block_bg)
                .child(status_dot(state_color, p.metric(MetricsKey::TabDot)))
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(state_color)
                        .child(SharedString::from(label.clone())),
                )
                .child(
                    div()
                        .min_w(rp(0.0))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_primary)
                        .child(SharedString::from(shorten(&raw_name, 24))),
                ),
            format!("{label} · {raw_name} · #{short_id} · {profile_id}"),
            &p,
        );

        let target_tip = match (meta.and_then(|m| m.username.as_deref()), meta.and_then(|m| m.host.as_deref())) {
            (Some(user), Some(host)) if connection_type == ConnectionType::Ssh && !user.trim().is_empty() => {
                format!("{user}@{host} · {profile_id}")
            }
            _ => t_args(
                "statusbar.target_tip",
                &[("target", target.clone()), ("id", profile_id.clone())],
            ),
        };
        let target_seg = tip(
            div()
                .id("status-target")
                .flex()
                .items_center()
                .h_full()
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .border_r(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_subtle)
                .min_w(rp(0.0))
                .overflow_hidden()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .text_color(p.text_secondary)
                .child(SharedString::from(target.clone())),
            target_tip,
            &p,
        );

        let view = self.session_stats.get(&session_id);
        let stats = view.map(|v| v.stats).unwrap_or_default();
        let in_rate = view.map(|v| v.input_rate).unwrap_or(0.0);
        let out_rate = view.map(|v| v.output_rate).unwrap_or(0.0);
        let stats_line = format!("↑ {}  ↓ {}", format_rate(in_rate), format_rate(out_rate));
        let stats_group = tip(
            div()
                .id("status-stats")
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .h_full()
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .flex_shrink_0()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .text_color(p.text_secondary)
                .child(SharedString::from(stats_line)),
            t_args(
                "statusbar.stats_tip",
                &[
                    ("input", format_bytes(stats.input_bytes)),
                    ("output", format_bytes(stats.output_bytes)),
                    ("control", stats.control_events.to_string()),
                    ("oob", stats.oob_events.to_string()),
                    ("oob_bytes", stats.oob_bytes.to_string()),
                ],
            ),
            &p,
        );

        // Native command-bar toggle (order 30) + native logging recording
        // segment (order 40), followed by external plugin data contributions.
        // Each native segment is omitted entirely when its feature master
        // switch is off; remaining segments keep the same right-aligned order.
        let segments = status_action_segments(
            self.quick_commands_enabled(),
            self.settings.session_logging_enabled,
        );
        let mut plugin_segments: Vec<AnyElement> = Vec::new();
        // SFTP file sidebar toggle (SSH sessions only). Reconnect remains the
        // rightmost segment; this native segment precedes command-bar/recording.
        if connection_type == ConnectionType::Ssh {
            let sftp_active = !sftp_unsupported
                && self.sftp.open
                && self.sftp.session_id.as_deref() == Some(session_id.as_str());
            let mut segment = StatusSegment::new("status-sftp", t("statusbar.sftp"))
                .icon("panel-right")
                .color(if sftp_unsupported {
                    p.text_muted
                } else if sftp_active {
                    p.text_primary
                } else {
                    p.text_secondary
                })
                .background(sftp_active.then_some(p.bg_active))
                .aria_label(t("statusbar.sftp"))
                .tooltip(if sftp_unsupported {
                    t("statusbar.sftp_unsupported_tip")
                } else {
                    t("statusbar.sftp_tip")
                });
            // Unsupported servers render the shared segment disabled (no click
            // handler, muted color, explanatory tooltip) until reconnected.
            if !sftp_unsupported {
                segment = segment.on_click(|this, _window, cx| this.sftp_toggle(cx));
            }
            plugin_segments.push(status_segment(&p, segment, cx));
        }
        if segments.command_bar {
            plugin_segments.push(self.render_command_bar_segment(&p, cx));
        }
        if segments.recording {
            plugin_segments.push(self.render_recording_segment(&session_id, recording, &p, cx));
        }
        let mut external_entries: Vec<(String, PluginStatusBarItem)> = Vec::new();
        for plugin in &self.plugins {
            for item in &plugin.contributions.status_bar {
                if item.slot == STATUS_BAR_SLOT_RIGHT {
                    external_entries.push((plugin.id.clone(), item.clone()));
                }
            }
        }
        external_entries.sort_by(|a, b| {
            a.1.order
                .cmp(&b.1.order)
                .then(a.0.cmp(&b.0))
                .then(a.1.id.cmp(&b.1.id))
        });
        for (plugin_id, item) in external_entries {
            plugin_segments.push(self.render_generic_plugin_segment(
                &session_id,
                &plugin_id,
                &item,
                &p,
                cx,
            ));
        }

        // Serial sessions expose a real "change baud rate" segment in the
        // right action cluster, immediately left of reconnect; every other
        // session type omits it without affecting the fixed segment order.
        let serial_baud_action = if connection_type == ConnectionType::Serial {
            let sid = session_id.clone();
            let pid = profile_id.clone();
            let baud_tip = t("statusbar.change_baud_tip");
            Some(status_segment(
                &p,
                StatusSegment::new("status-baud", t("statusbar.change_baud"))
                    .icon("gear")
                    .color(p.text_primary)
                    .aria_label(t("statusbar.change_baud"))
                    .tooltip(baud_tip)
                    .on_click(move |this, _window, cx| {
                        this.open_active_serial_baud_dialog(&sid, &pid, cx);
                    }),
                cx,
            ))
        } else {
            None
        };

        let can_reconnect = matches!(state, SessionState::Disconnected | SessionState::Failed);
        let reconnect_color = if can_reconnect { p.text_primary } else { p.text_secondary };
        let reconnect_id = session_id.clone();
        let reconnect_tip = if can_reconnect {
            t("statusbar.reconnect_tip_can")
        } else {
            t("statusbar.reconnect_tip")
        };
        let reconnect = status_segment(
            &p,
            StatusSegment::new("status-reconnect", t("statusbar.reconnect"))
                .icon("rotate")
                .color(reconnect_color)
                .aria_label(t("statusbar.reconnect_aria"))
                .tooltip(reconnect_tip)
                .on_click(move |this, _window, cx| {
                    this.reconnect_session(&reconnect_id, cx);
                }),
            cx,
        );

        div()
            .id("session-status-bar")
            .flex()
            .items_stretch()
            .h(p.metric_rem(MetricsKey::StatusBarHeight))
            .w_full()
            .flex_shrink_0()
            .bg(p.bg_surface)
            .border_t(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .font_family(mono_font())
            .child(identity)
            .child(target_seg)
            .child(div().flex_1().min_w(p.metric_rem(MetricsKey::SpaceXs)))
            .child(stats_group)
            .children(plugin_more)
            .children(plugin_segments)
            .children(serial_baud_action)
            .child(reconnect)
            .into_any_element()
    }

    /// Native status-bar command-bar visibility toggle.
    fn render_command_bar_segment(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let visible = self.bottom_bar_visible();
        let tooltip = if visible {
            t("topbar.hide_command_bar")
        } else {
            t("topbar.show_command_bar")
        };
        let color = if visible { p.text_primary } else { p.text_secondary };
        status_segment(
            p,
            StatusSegment::new("status-dock-toggle", t("statusbar.command_bar"))
                .icon("panel-bottom")
                .color(color)
                .aria_label(tooltip.clone())
                .tooltip(tooltip)
                .background(visible.then_some(p.bg_active))
                .on_click(|this, window, cx| {
                    this.toggle_bottom_bar(window, cx);
                }),
            cx,
        )
    }

    /// Native status-bar log-recording toggle (calls Core `session.logging`).
    fn render_recording_segment(
        &mut self,
        session_id: &str,
        recording: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rec_id = session_id.to_string();
        let (rec_icon, rec_color, rec_tip, rec_label, rec_aria) = if recording {
            (
                "pause",
                p.danger,
                t("statusbar.recording_pause_tip"),
                t("statusbar.recording_pause"),
                t("statusbar.recording_pause_aria"),
            )
        } else {
            (
                "play",
                p.text_secondary,
                t("statusbar.recording_start_tip"),
                t("statusbar.recording_start"),
                t("statusbar.recording_start_aria"),
            )
        };
        status_segment(
            p,
            StatusSegment::new("status-recording", rec_label)
                .icon(rec_icon)
                .color(rec_color)
                .aria_label(rec_aria)
                .tooltip(rec_tip)
                .background(recording.then_some(p.danger_tint))
                .on_click(move |this, _window, cx| {
                    this.toggle_session_logging(&rec_id, cx);
                }),
            cx,
        )
    }

    /// Generic external/plugin status-bar entry (pure data contribution).
    fn render_generic_plugin_segment(
        &mut self,
        session_id: &str,
        plugin_id: &str,
        item: &PluginStatusBarItem,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = item
            .text
            .clone()
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| item.id.clone());
        let icon_name = item
            .icon
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "puzzle".to_string());
        let plugin_id = plugin_id.to_string();
        let action_id = item.action.clone();
        let session = session_id.to_string();
        let mut segment = StatusSegment::new(
            format!("status-plugin-{}-{}", plugin_id, item.id),
            label.clone(),
        )
        .icon(icon_name)
        .color(p.text_secondary)
        .aria_label(label.clone())
        .tooltip(label);
        if let Some(action_id) = action_id {
            segment = segment.on_click(move |this, _window, cx| {
                this.invoke_plugin_action(&plugin_id, &action_id, &session, cx);
            });
        }
        status_segment(p, segment, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn formats_bytes_and_rates_compactly() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(999), "999 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_rate(0.0), "0 B/s");
        assert_eq!(format_rate(2048.0), "2.0 KB/s");
        assert_eq!(format_rate(-5.0), "0 B/s");
    }

    #[test]
    fn status_action_segments_follow_feature_master_switches() {
        assert_eq!(
            status_action_segments(true, true),
            StatusActionSegments {
                command_bar: true,
                recording: true
            }
        );
        assert_eq!(
            status_action_segments(false, true),
            StatusActionSegments {
                command_bar: false,
                recording: true
            }
        );
        assert_eq!(
            status_action_segments(true, false),
            StatusActionSegments {
                command_bar: true,
                recording: false
            }
        );
        assert_eq!(
            status_action_segments(false, false),
            StatusActionSegments {
                command_bar: false,
                recording: false
            }
        );
    }

    #[test]
    fn stats_view_computes_rates_from_cumulative_samples() {
        let mut view = StatsView::default();
        let t0 = Instant::now();
        assert!(view.apply_sample(
            SessionStats { input_bytes: 100, output_bytes: 1000, ..Default::default() },
            t0,
        ));
        // First sample has no previous baseline -> zero rates.
        assert_eq!(view.input_rate, 0.0);
        assert_eq!(view.output_rate, 0.0);
        assert!(view.apply_sample(
            SessionStats { input_bytes: 300, output_bytes: 3000, ..Default::default() },
            t0 + Duration::from_secs(1),
        ));
        assert!((view.input_rate - 200.0).abs() < 1.0, "{}", view.input_rate);
        assert!((view.output_rate - 2000.0).abs() < 1.0, "{}", view.output_rate);
        assert_eq!(view.stats.output_bytes, 3000);

        // A repeated poll with unchanged counters changes only when the
        // previously non-zero rate decays to zero, then stays silent.
        let unchanged = SessionStats { input_bytes: 300, output_bytes: 3000, ..Default::default() };
        assert!(view.apply_sample(unchanged, t0 + Duration::from_secs(2)));
        assert_eq!(view.input_rate, 0.0);
        assert_eq!(view.output_rate, 0.0);
        assert!(!view.apply_sample(unchanged, t0 + Duration::from_secs(3)));

        // A zero-valued initial sample is not a visible change either.
        let mut empty = StatsView::default();
        assert!(!empty.apply_sample(SessionStats::default(), t0));
        assert!(!empty.apply_sample(SessionStats::default(), t0 + Duration::from_secs(1)));
    }

    #[test]
    fn state_labels_cover_all_session_states() {
        let _guard = crate::i18n::test_locale_guard();
        crate::i18n::apply_locale(Some("zh-CN"));
        assert_eq!(state_label(&SessionState::Starting), t("common.connecting"));
        assert_eq!(state_label(&SessionState::Connected), t("common.connected"));
        assert_eq!(state_label(&SessionState::Disconnected), t("common.disconnected"));
        assert_eq!(state_label(&SessionState::Reconnecting), t("common.reconnecting"));
        assert_eq!(state_label(&SessionState::Failed), t("common.failed"));
        assert_eq!(state_label(&SessionState::Closed), t("common.closed"));
    }

    #[test]
    fn shorten_keeps_short_text_and_ellipsizes_long_text() {
        assert_eq!(shorten("ubuntu", 10), "ubuntu");
        assert_eq!(shorten("0123456789", 5), "0123…");
    }

    #[test]
    fn connection_summary_maps_type_and_endpoint() {
        let ssh = crate::profile_parse::parse_profile_meta(
            "connection:\n  type: ssh\n  host: 8.220.150.125\n  port: 2222\n  username: root\n",
        );
        assert_eq!(
            connection_summary(ConnectionType::Ssh, Some(&ssh), None, "ssh-x", "SSH"),
            "8.220.150.125:2222"
        );
        let ssh_default = crate::profile_parse::parse_profile_meta(
            "connection:\n  type: ssh\n  host: example.com\n",
        );
        assert_eq!(
            connection_summary(
                ConnectionType::Ssh,
                Some(&ssh_default),
                None,
                "ssh-x",
                "SSH"
            ),
            "example.com:22"
        );
        let telnet = crate::profile_parse::parse_profile_meta(
            "connection:\n  type: telnet\n  host: 10.0.0.5\n",
        );
        assert_eq!(
            connection_summary(
                ConnectionType::Telnet,
                Some(&telnet),
                None,
                "telnet-x",
                "Telnet"
            ),
            "10.0.0.5:23"
        );
        let local_preset = crate::profile_parse::parse_profile_meta(
            "connection:\n  type: local\n  shell:\n    preset: git-bash\n",
        );
        assert_eq!(
            connection_summary(
                ConnectionType::Local,
                Some(&local_preset),
                None,
                "git-bash",
                "Git Bash"
            ),
            t("connections.option.shell_git_bash")
        );
        let local_program = crate::profile_parse::parse_profile_meta(
            "connection:\n  type: local\n  shell:\n    program: C:\\\\Windows\\\\System32\\\\WindowsPowerShell\\\\v1.0\\\\powershell.exe\n",
        );
        assert_eq!(
            connection_summary(
                ConnectionType::Local,
                Some(&local_program),
                None,
                "custom",
                "Custom"
            ),
            t("connections.option.shell_powershell")
        );
        let serial = crate::profile_parse::parse_profile_meta(
            "connection:\n  type: serial\n  device: COM3\n  baud_rate: 9600\n",
        );
        assert_eq!(
            connection_summary(
                ConnectionType::Serial,
                Some(&serial),
                None,
                "serial-com3",
                "CH340"
            ),
            "COM3 · 9600"
        );
        let wsl = crate::profile_parse::parse_profile_meta(
            "connection:\n  type: wsl\n  distro: Ubuntu-24.04\n",
        );
        assert_eq!(
            connection_summary(ConnectionType::Wsl, Some(&wsl), None, "auto-wsl", "WSL"),
            "Ubuntu-24.04"
        );
        assert_eq!(
            connection_summary(ConnectionType::Wsl, None, None, "auto-wsl", "WSL"),
            "WSL"
        );
        // Local fallback when no structured shell fields are loaded.
        assert_eq!(
            connection_summary(
                ConnectionType::Local,
                None,
                None,
                "auto-shell-powershell",
                "PowerShell"
            ),
            t("connections.option.shell_powershell")
        );
        assert_eq!(format_endpoint("2001:db8::1", 22), "[2001:db8::1]:22");
    }

    /// Chrome modules migrated in Wave 2 consume only Palette tokens,
    /// `metrics:` tokens and the shared icon tiers (no raw colors, raw sizes,
    /// italics or legacy explicit-size icon helpers).
    #[test]
    fn chrome_sources_use_tokens_metrics_and_shared_icons() {
        for (name, source) in [
            ("topbar.rs", include_str!("topbar.rs")),
            ("bottom.rs", include_str!("bottom.rs")),
            ("status_bar.rs", include_str!("status_bar.rs")),
            ("main_panel.rs", include_str!("main_panel.rs")),
            ("term_menu.rs", include_str!("term_menu.rs")),
            ("plugin_actions.rs", include_str!("plugin_actions.rs")),
        ] {
            let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
            assert!(
                !prod.contains("use super::icons::icon;"),
                "{name} still imports the legacy icon helper"
            );
            assert!(
                !prod.contains("use super::icons::{icon,") && !prod.contains(", icon}"),
                "{name} still imports the legacy icon helper"
            );
            assert!(!prod.contains(".italic()"), "{name} uses italic text");
            assert!(!prod.contains("rgb("), "{name} uses a raw rgb color");
            assert!(!prod.contains("rgba("), "{name} uses a raw rgba color");
            assert!(!prod.contains("RADIUS_SM"), "{name} uses the legacy RADIUS_SM constant");
            assert!(!prod.contains("RADIUS_MD"), "{name} uses the legacy RADIUS_MD constant");
            assert!(!prod.contains("RADIUS_LG"), "{name} uses the legacy RADIUS_LG constant");
            assert!(
                !prod.contains(".border_1()")
                    && !prod.contains(".border_t_1()")
                    && !prod.contains(".border_l_1()")
                    && !prod.contains(".border_r_1()")
                    && !prod.contains(".border_b_1()"),
                "{name} uses a raw 1px border"
            );
        }
        let status = include_str!("status_bar.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        assert!(status.contains("status_segment("));
        assert!(status.contains("StatusSegment::new("));
        assert!(status.contains("p.metric_rem(MetricsKey::"));
        // Icons and segment chrome live in the shared status widget.
        let status_widget = include_str!("widgets/status.rs");
        assert!(status_widget.contains("ui_icon_inline("));
        assert!(status_widget.contains("line_height(p.text_metric(MetricsKey::LineHeightDesc))"));
        assert!(status_widget.contains("p.metric_rem(MetricsKey::ListRowPaddingX)"));
        let topbar = include_str!("topbar.rs");
        assert!(topbar.contains("IconTier::Nav"));
        // Top-bar right-side pills use the shared `pill_button` widget (which
        // renders its icon via the inline icon tier); no settings-tab-only
        // direct icon rendering remains.
        assert!(topbar.contains("pill_button("));
        assert!(!topbar.contains("tab-settings"));
        assert!(topbar.contains("menu_panel("));
        assert!(topbar.contains("menu_row("));
        let bottom = include_str!("bottom.rs");
        assert!(bottom.contains("Dialog::new("));
        assert!(bottom.contains("chip("));
        assert!(bottom.contains("menu_panel("));
        assert!(bottom.contains("menu_row("));
        assert!(bottom.contains("toast_surface("));
    }
}
