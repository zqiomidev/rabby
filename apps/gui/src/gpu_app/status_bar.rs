//! tmux-style segmented session status bar at the bottom of the main column.
//! One flat bar: active-session block (state dot + name + state), connection
//! target, traffic rates, then right-aligned plugin status segments + reconnect
//! (rightmost) as the session-action entry points.
//!
//! The right action segment order is strictly:
//! `[插件更多（有插件工具栏动作时）] → [命令栏显隐] → [日志录制] → [重新连接]`.
//! The command-bar toggle and logging segment are native GUI features (always
//! available, calling Core's `session.logging` RPC); external plugins may still
//! contribute pure-data status-bar segments.
//!
//! All chrome text uses the monospace UI family so the bar reads like a
//! classic terminal statusline rather than a toolbar card. Colors come from
//! [`Palette`] tokens and every visible size from `metrics:` tokens.

use gpui::{
    div, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use dotterm_protocol::{
    PluginStatusBarItem, SessionState, SessionStats, STATUS_BAR_SLOT_RIGHT,
};
use dotterm_theme::MetricsKey;
use dotterm_ui_kit::layout;

use super::icons::ui_icon_inline;
use super::util::{mono_font, rp, status_dot, tip, Palette};
use super::GuiApp;
use crate::i18n::t;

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
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .h_full()
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .flex_shrink_0()
                .bg(block_bg)
                .child(status_dot(state_color, p.metric(MetricsKey::TabDot)))
                .child(
                    div()
                        .max_w(p.metric_rem(MetricsKey::ControlWidthNumeric))
                        .overflow_hidden()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(name.clone())),
                )
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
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
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .border_r(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_subtle)
                .min_w(rp(0.0))
                .overflow_hidden()
                .text_size(p.text_metric(MetricsKey::TextDesc))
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
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .h_full()
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .flex_shrink_0()
                .text_size(p.text_metric(MetricsKey::TextDesc))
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

        // Native command-bar toggle (order 30) + native logging recording
        // segment (order 40), followed by external plugin data contributions.
        let mut plugin_segments: Vec<AnyElement> = Vec::new();
        plugin_segments.push(self.render_command_bar_segment(&p, cx));
        plugin_segments.push(self.render_recording_segment(&session_id, recording, &p, cx));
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
                .gap(p.metric_rem(MetricsKey::SpaceXs))
                .h_full()
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .flex_shrink_0()
                .border_l(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_subtle)
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.reconnect_session(&reconnect_id, cx);
                }))
                .child(ui_icon_inline("rotate", &p, reconnect_color))
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(reconnect_color)
                        .child(SharedString::from("重连")),
                ),
            reconnect_tip,
            &p,
        );

        div()
            .id("session-status-bar")
            .flex()
            .items_stretch()
            .h(rp(layout::STATUS_BAR_HEIGHT as f32))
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
        let mut button = div()
            .id("status-dock-toggle")
            .role(Role::Button)
            .aria_label(tooltip.clone())
            .flex()
            .items_center()
            .justify_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .h_full()
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .flex_shrink_0()
            .border_l(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_bottom_bar(window, cx);
            }))
            .child(ui_icon_inline("panel-bottom", p, color))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(color)
                    .child(SharedString::from("命令栏")),
            );
        if visible {
            button = button.bg(p.bg_active);
        }
        tip(button, tooltip, p).into_any_element()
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
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .h_full()
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .flex_shrink_0()
            .border_l(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.toggle_session_logging(&rec_id, cx);
            }))
            .child(ui_icon_inline(rec_icon, p, rec_color))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(rec_color)
                    .child(SharedString::from(rec_label)),
            );
        if recording {
            rec_button = rec_button.bg(p.danger_tint);
        }
        tip(rec_button, rec_tip, p).into_any_element()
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
        let mut button = div()
            .id(SharedString::from(format!(
                "status-plugin-{}-{}",
                plugin_id, item.id
            )))
            .role(Role::Button)
            .aria_label(label.clone())
            .flex()
            .items_center()
            .justify_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .h_full()
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .flex_shrink_0()
            .border_l(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .child(ui_icon_inline(&icon_name, p, p.text_secondary))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(label.clone())),
            );
        if let Some(action_id) = action_id {
            button = button.on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.invoke_plugin_action(&plugin_id, &action_id, &session, cx);
            }));
        }
        tip(button, label, p).into_any_element()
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
        assert!(status.contains("ui_icon_inline("));
        assert!(status.contains("p.metric_rem(MetricsKey::"));
        let topbar = include_str!("topbar.rs");
        assert!(topbar.contains("IconTier::Nav"));
        assert!(topbar.contains("ui_icon_inline("));
        let bottom = include_str!("bottom.rs");
        assert!(bottom.contains("Dialog::new("));
        assert!(bottom.contains("elevated_panel("));
    }
}
