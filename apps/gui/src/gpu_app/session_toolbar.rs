//! Per-session toolbar shown directly below the window top bar at the top of
//! every terminal pane (Tabby-style secondary bar).
//!
//! Right-aligned session actions: in-place reconnect and session log
//! recording toggle (play triangle when idle, pause bars while recording).
//! State and traffic statistics stay in the read-only bottom status bar.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use dotterm_protocol::SessionState;

use super::icons::icon;
use super::util::{tip, Palette};
use super::{GuiApp, SESSION_TOOLBAR_HEIGHT};

const TOOLBAR_ACTION_HEIGHT: f32 = 26.0;
const TOOLBAR_ACTION_GAP: f32 = 4.0;
const RECONNECT_ACTION_WIDTH: f32 = 96.0;
const RECORDING_ACTION_WIDTH: f32 = 76.0;

impl GuiApp {
    pub(super) fn render_session_toolbar(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let Some(session) = self.sessions.get(session_id) else {
            return div().into_any_element();
        };
        let state = session.info.state.clone();
        let recording = session.info.recording;
        let can_reconnect = matches!(state, SessionState::Disconnected | SessionState::Failed);
        let reconnect_color = if can_reconnect { p.text_primary } else { p.text_secondary };

        let reconnect_id = session_id.to_string();
        let reconnect_tip = if can_reconnect {
            "重新连接当前会话（保留标签与输出）"
        } else {
            "重新连接当前会话"
        };
        let reconnect = tip(
            div()
                .id("session-toolbar-reconnect")
                .role(Role::Button)
                .aria_label("重新连接")
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .w(px(RECONNECT_ACTION_WIDTH))
                .h(px(TOOLBAR_ACTION_HEIGHT))
                .flex_shrink_0()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.reconnect_session(&reconnect_id.clone(), cx);
                }))
                .child(icon("rotate", 15.0, reconnect_color))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(reconnect_color)
                        .child(SharedString::from("重新连接")),
                ),
            reconnect_tip,
            &p,
        );

        let rec_id = session_id.to_string();
        let (rec_icon, rec_color, rec_tip, rec_label, rec_aria) = if recording {
            ("pause", p.danger, "录制中：点击暂停录制", "暂停", "暂停录制")
        } else {
            ("play", p.text_secondary, "点击开始录制会话输出", "录制", "开始录制")
        };
        let mut rec_button = div()
            .id("session-toolbar-logging")
            .role(Role::Button)
            .aria_label(rec_aria)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.))
            .w(px(RECORDING_ACTION_WIDTH))
            .h(px(TOOLBAR_ACTION_HEIGHT))
            .flex_shrink_0()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.toggle_session_logging(&rec_id.clone(), cx);
            }))
            .child(icon(rec_icon, 15.0, rec_color))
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
            .id("session-toolbar")
            .flex()
            .items_center()
            .justify_end()
            .gap(px(TOOLBAR_ACTION_GAP))
            .h(px(SESSION_TOOLBAR_HEIGHT))
            .px(px(8.))
            .flex_shrink_0()
            .bg(p.bg_surface)
            .border_b_1()
            .border_color(p.border_subtle)
            .child(reconnect)
            .child(recording)
            .into_any_element()
    }
}
