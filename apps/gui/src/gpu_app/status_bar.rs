//! tmux-style segmented session status bar at the bottom of the main column
//! (`docs/03` §8 / §9). One flat bar: active-session block (state dot + name +
//! state), connection target, traffic rates, then right-aligned reconnect and
//! log-recording segments (the only session-action entry points).
//!
//! All chrome text uses the monospace UI family so the bar reads like a
//! classic terminal statusline rather than a toolbar card.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use dotterm_protocol::{SessionState, SessionStats};
use dotterm_ui_kit::layout;

use super::icons::icon;
use super::util::{mono_font, status_dot, tip, Palette};
use super::GuiApp;

const RECONNECT_SEG_WIDTH: f32 = 92.0;
const RECORDING_SEG_WIDTH: f32 = 76.0;

/// Sampled per-session counters plus derived byte rates (GUI-only view state).
#[derive(Debug, Default)]
pub(crate) struct StatsView {
    pub stats: SessionStats,
    pub input_rate: f64,
    pub output_rate: f64,
    last_sample: Option<(std::time::Instant, u64, u64)>,
}

impl StatsView {
    pub fn apply_sample(&mut self, stats: SessionStats, now: std::time::Instant) {
        if let Some((at, prev_in, prev_out)) = self.last_sample {
            let secs = now.duration_since(at).as_secs_f64();
            if secs >= 0.05 {
                self.input_rate = stats.input_bytes.saturating_sub(prev_in) as f64 / secs;
                self.output_rate = stats.output_bytes.saturating_sub(prev_out) as f64 / secs;
            }
        }
        self.stats = stats;
        self.last_sample = Some((now, stats.input_bytes, stats.output_bytes));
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

pub(super) fn format_rate(bytes_per_sec: f64) -> String {
    let rounded = if bytes_per_sec.is_finite() && bytes_per_sec > 0.0 {
        bytes_per_sec.round() as u64
    } else {
        0
    };
    format!("{}/s", format_bytes(rounded))
}

fn state_label(state: &SessionState) -> &'static str {
    match state {
        SessionState::Starting => "连接中",
        SessionState::Connected => "已连接",
        SessionState::Disconnected => "已断开",
        SessionState::Reconnecting => "重连中",
        SessionState::Failed => "失败",
        SessionState::Closed => "已关闭",
    }
}

fn shorten(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

impl GuiApp {
    pub(super) fn render_status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let Some(session_id) = self.active_session_id() else {
            return div().into_any_element();
        };
        let plugin_more = self.render_session_plugin_more(&session_id, cx);
        let Some(session) = self.sessions.get(&session_id) else {
            return div().into_any_element();
        };
        let state = session.info.state.clone();
        let recording = session.info.recording;
        let profile_id = session.info.profile_id.clone();
        let raw_name = if session.name.trim().is_empty() {
            profile_id.clone()
        } else {
            session.name.clone()
        };
        let name = shorten(&raw_name, 22);
        let label = state_label(&state);
        let (block_bg, state_color) = match state {
            SessionState::Connected => (p.success_tint, p.success),
            SessionState::Starting | SessionState::Reconnecting => (p.warning_tint, p.warning),
            SessionState::Disconnected | SessionState::Failed => (p.danger_tint, p.danger),
            SessionState::Closed => (p.bg_active, p.text_muted),
        };

        let meta = self.profile_meta.get(&profile_id);
        let target = meta
            .and_then(|m| {
                m.host.as_ref().map(|host| match m.port {
                    Some(port) => format!("{host}:{port}"),
                    None => host.clone(),
                })
            })
            .or_else(|| meta.and_then(|m| m.shell_program.clone()))
            .or_else(|| meta.and_then(|m| m.connection_type.clone()))
            .unwrap_or_else(|| profile_id.clone());
        let target = shorten(&target, 34);

        let identity = tip(
            div()
                .id("status-identity")
                .flex()
                .items_center()
                .gap(px(7.))
                .h_full()
                .px(px(10.))
                .flex_shrink_0()
                .bg(block_bg)
                .child(status_dot(state_color, 6.0))
                .child(
                    div()
                        .max_w(px(170.))
                        .overflow_hidden()
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(name.clone())),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(state_color)
                        .child(SharedString::from(label)),
                ),
            format!("{raw_name} · {label} · {profile_id}"),
            &p,
        );

        let target_seg = tip(
            div()
                .id("status-target")
                .flex()
                .items_center()
                .h_full()
                .px(px(10.))
                .border_r_1()
                .border_color(p.border_subtle)
                .min_w(px(0.))
                .overflow_hidden()
                .text_size(px(13.))
                .text_color(p.text_secondary)
                .child(SharedString::from(target.clone())),
            format!("连接目标：{target}（{profile_id}）"),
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
                .gap(px(12.))
                .h_full()
                .px(px(10.))
                .flex_shrink_0()
                .text_size(px(13.))
                .text_color(p.text_secondary)
                .child(SharedString::from(stats_line)),
            format!(
                "上行/下行速率；累计输入 {} / 输出 {}；控制事件 {}；带外应答 {}（{} 字节）",
                format_bytes(stats.input_bytes),
                format_bytes(stats.output_bytes),
                stats.control_events,
                stats.oob_events,
                stats.oob_bytes
            ),
            &p,
        );

        let can_reconnect = matches!(state, SessionState::Disconnected | SessionState::Failed);
        let reconnect_color = if can_reconnect { p.text_primary } else { p.text_secondary };
        let reconnect_id = session_id.clone();
        let reconnect_tip = if can_reconnect {
            "重新连接当前会话（保留标签与输出）"
        } else {
            "重新连接当前会话"
        };
        let reconnect = tip(
            div()
                .id("status-reconnect")
                .role(Role::Button)
                .aria_label("重新连接")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .w(px(RECONNECT_SEG_WIDTH))
                .h_full()
                .flex_shrink_0()
                .border_l_1()
                .border_color(p.border_subtle)
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.reconnect_session(&reconnect_id, cx);
                }))
                .child(icon("rotate", 14.0, reconnect_color))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(reconnect_color)
                        .child(SharedString::from("重连")),
                ),
            reconnect_tip,
            &p,
        );

        let rec_id = session_id.clone();
        let (rec_icon, rec_color, rec_tip, rec_label, rec_aria) = if recording {
            ("pause", p.danger, "录制中：点击暂停录制", "暂停", "暂停录制")
        } else {
            ("play", p.text_secondary, "点击开始录制会话输出", "录制", "开始录制")
        };
        let mut rec_button = div()
            .id("status-recording")
            .role(Role::Button)
            .aria_label(rec_aria)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.))
            .w(px(RECORDING_SEG_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_l_1()
            .border_color(p.border_subtle)
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.toggle_session_logging(&rec_id, cx);
            }))
            .child(icon(rec_icon, 14.0, rec_color))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rec_color)
                    .child(SharedString::from(rec_label)),
            );
        if recording {
            rec_button = rec_button.bg(p.danger_tint);
        }
        let recording = tip(rec_button, rec_tip, &p);

        div()
            .id("session-status-bar")
            .flex()
            .items_stretch()
            .h(px(layout::STATUS_BAR_HEIGHT as f32))
            .w_full()
            .flex_shrink_0()
            .bg(p.bg_surface)
            .border_t_1()
            .border_color(p.border_subtle)
            .font_family(mono_font())
            .child(identity)
            .child(target_seg)
            .child(div().flex_1().min_w(px(4.)))
            .child(stats_group)
            .children(plugin_more)
            .child(reconnect)
            .child(recording)
            .into_any_element()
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
    fn stats_view_computes_rates_from_cumulative_samples() {
        let mut view = StatsView::default();
        let t0 = Instant::now();
        view.apply_sample(
            SessionStats { input_bytes: 100, output_bytes: 1000, ..Default::default() },
            t0,
        );
        // First sample has no previous baseline -> zero rates.
        assert_eq!(view.input_rate, 0.0);
        assert_eq!(view.output_rate, 0.0);
        view.apply_sample(
            SessionStats { input_bytes: 300, output_bytes: 3000, ..Default::default() },
            t0 + Duration::from_secs(1),
        );
        assert!((view.input_rate - 200.0).abs() < 1.0, "{}", view.input_rate);
        assert!((view.output_rate - 2000.0).abs() < 1.0, "{}", view.output_rate);
        assert_eq!(view.stats.output_bytes, 3000);
    }

    #[test]
    fn state_labels_cover_all_session_states() {
        assert_eq!(state_label(&SessionState::Starting), "连接中");
        assert_eq!(state_label(&SessionState::Connected), "已连接");
        assert_eq!(state_label(&SessionState::Disconnected), "已断开");
        assert_eq!(state_label(&SessionState::Reconnecting), "重连中");
        assert_eq!(state_label(&SessionState::Failed), "失败");
        assert_eq!(state_label(&SessionState::Closed), "已关闭");
    }

    #[test]
    fn shorten_keeps_short_text_and_ellipsizes_long_text() {
        assert_eq!(shorten("ubuntu", 10), "ubuntu");
        assert_eq!(shorten("0123456789", 5), "0123…");
    }
}
