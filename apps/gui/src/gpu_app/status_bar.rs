//! Session status bar at the bottom-right of the main column (below the
//! floating command bar, always visible while a session is active).
//!
//! Left: connection state (dot + normal-size text), in-place "重新连接" action
//! when disconnected/failed, and the live session-log recording toggle.
//! Right: up/down rates, cumulative I/O bytes, control and out-of-band counts
//! sampled from Core (`session.stats`). No duplicated status, no tiny text and
//! no shortcut strings (tooltips only).

use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use dotterm_protocol::{SessionState, SessionStats};
use dotterm_ui_kit::layout;

use super::icons::icon;
use super::util::{status_dot, tip, Palette};
use super::GuiApp;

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

impl GuiApp {
    pub(super) fn render_status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let Some(session_id) = self.active_session_id() else {
            return div().into_any_element();
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return div().into_any_element();
        };
        let state = session.info.state.clone();
        let recording = session.info.recording;
        let label = state_label(&state);
        let state_color = match state {
            SessionState::Connected => p.success,
            SessionState::Starting | SessionState::Reconnecting => p.warning,
            SessionState::Disconnected | SessionState::Failed => p.danger,
            SessionState::Closed => p.text_muted,
        };
        let can_reconnect = matches!(state, SessionState::Disconnected | SessionState::Failed);

        let mut left = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(status_dot(state_color, 7.0))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(label)),
                    ),
            );

        if can_reconnect {
            let sid = session_id.clone();
            left = left.child(tip(
                div()
                    .id("status-reconnect")
                    .role(Role::Button)
                    .aria_label("重新连接")
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(p.bg_elevated)
                    .border_1()
                    .border_color(p.border_default)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.reconnect_session(&sid.clone(), cx);
                    }))
                    .child(icon("rotate", 14.0, p.text_primary))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_primary)
                            .child(SharedString::from("重新连接")),
                    ),
                "重新连接当前会话（保留标签与输出）",
                &p,
            ));
        }

        // Live session-log recording toggle: click starts, click again stops.
        let rec_id = session_id.clone();
        let (rec_icon, rec_color, rec_tip) = if recording {
            ("record", p.danger, "录制中：点击停止录制")
        } else {
            ("record-ring", p.text_muted, "点击开始录制会话输出")
        };
        left = left.child(tip(
            div()
                .id("status-recording")
                .role(Role::Button)
                .aria_label(if recording { "停止录制" } else { "开始录制" })
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.))
                .h(px(24.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.toggle_session_logging(&rec_id.clone(), cx);
                }))
                .child(icon(rec_icon, 15.0, rec_color)),
            rec_tip,
            &p,
        ));

        let view = self.session_stats.get(&session_id);
        let stats = view.map(|v| v.stats).unwrap_or_default();
        let in_rate = view.map(|v| v.input_rate).unwrap_or(0.0);
        let out_rate = view.map(|v| v.output_rate).unwrap_or(0.0);
        let stats_line = format!(
            "↑ {}  ↓ {}   ↑ {}  ↓ {}   控制 {}  带外 {}",
            format_rate(in_rate),
            format_rate(out_rate),
            format_bytes(stats.input_bytes),
            format_bytes(stats.output_bytes),
            stats.control_events,
            stats.oob_events,
        );
        let stats_group = tip(
            div()
                .id("status-stats")
                .flex()
                .items_center()
                .min_w(px(0.))
                .overflow_hidden()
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

        div()
            .id("session-status-bar")
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(layout::STATUS_BAR_HEIGHT as f32))
            .px(px(12.))
            .flex_shrink_0()
            .bg(p.bg_surface)
            .border_t_1()
            .border_color(p.border_subtle)
            .child(left)
            .child(div().flex_1().min_w(px(4.)))
            .child(stats_group)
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
}
