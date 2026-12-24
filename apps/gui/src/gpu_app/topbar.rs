//! Tabby-style frameless top bar: compact tabs (colored shell badge + name),
//! overflow, connection selector (`+`), session actions (reconnect / log
//! recording) on the upper-right, sidebar/bottom-bar toggles, global config
//! gear and custom Windows caption buttons. Acts as the window title bar.

use gpui::{
    div, px, AnyElement, AppContext as _, Context, Div, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, WindowControlArea,
};
use dotterm_ui_kit::{layout, TabBarState};

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for};
use super::util::{tip, type_label, DragGhost, Palette};
use super::{GuiApp, TabDrag, TOP_BAR_HEIGHT};
use dotterm_protocol::{ConnectionType, SessionState};

const TOP_ACTION_WIDTH: f32 = 36.0;
const TOP_ICON_SIZE: f32 = 18.0;
const GEAR_ACTION_WIDTH: f32 = 42.0;
const GEAR_ICON_SIZE: f32 = 21.0;
const SESSION_ACTION_WIDTH: f32 = 36.0;
const RECONNECT_ACTION_WIDTH: f32 = 104.0;
const WINDOW_CONTROL_WIDTH: f32 = 46.0;

fn action_button(
    id: &'static str,
    icon_name: &'static str,
    p: &Palette,
    tooltip: impl Into<gpui::SharedString>,
    active: bool,
    width: f32,
    icon_size: f32,
) -> Stateful<Div> {
    let color = if active { p.text_primary } else { p.text_secondary };
    tip(
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(width))
            .h(px(TOP_BAR_HEIGHT))
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .child(icon(icon_name, icon_size, color)),
        tooltip,
        p,
    )
}

fn tab_action_button(
    id: &'static str,
    icon_name: &'static str,
    p: &Palette,
    tooltip: impl Into<gpui::SharedString>,
    active: bool,
) -> Stateful<Div> {
    action_button(id, icon_name, p, tooltip, active, TOP_ACTION_WIDTH, TOP_ICON_SIZE)
}

fn window_control_button(
    id: &'static str,
    icon_name: &'static str,
    p: &Palette,
    area: WindowControlArea,
    close: bool,
    icon_size: f32,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(WINDOW_CONTROL_WIDTH))
        .h(px(TOP_BAR_HEIGHT))
        .flex_shrink_0()
        .cursor_pointer()
        .window_control_area(area)
        .child(icon(icon_name, icon_size, p.text_secondary));
    if close {
        base.hover(|s| s.bg(p.danger))
    } else {
        base.hover(|s| s.bg(p.bg_hover))
    }
}

impl GuiApp {
    pub(super) fn render_top_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let vw = self.viewport.0;
        let windows_controls = if cfg!(target_os = "windows") {
            WINDOW_CONTROL_WIDTH * 3.0
        } else {
            0.0
        };
        let active_session = if self.show_editor {
            None
        } else {
            self.active_session_id().and_then(|id| {
                self.sessions
                    .get(&id)
                    .map(|s| (id, s.info.state.clone(), s.info.recording))
            })
        };
        let reconnect_visible = active_session
            .as_ref()
            .is_some_and(|(_, state, _)| matches!(state, SessionState::Disconnected | SessionState::Failed));
        let logging_visible = active_session.is_some();
        let session_actions_width = if logging_visible { SESSION_ACTION_WIDTH } else { 0.0 }
            + if reconnect_visible { RECONNECT_ACTION_WIDTH } else { 0.0 };
        let left_actions = TOP_ACTION_WIDTH * 2.0;
        let right_actions = session_actions_width
            + TOP_ACTION_WIDTH * 2.0
            + GEAR_ACTION_WIDTH
            + windows_controls;
        let avail = (vw - left_actions - right_actions).max(layout::TAB_WIDTH as f32);
        let max_visible = TabBarState::max_visible_tabs(avail, layout::TAB_WIDTH as f32);
        let (visible_idx, hidden_idx) = self.tab_bar.overflow_split(max_visible);

        // Tabs show only the colored shell badge + session/profile name
        // (no numeric index/count prefix).
        let tabs_data: Vec<(usize, String, String, String, bool, super::profile_icons::ShellIconKind)> = self
            .tab_bar
            .tabs
            .iter()
            .enumerate()
            .map(|(idx, tab)| {
                let active = self.tab_bar.active_index == Some(idx) && !self.show_editor;
                let icon_kind = self
                    .sessions
                    .get(&tab.session_id)
                    .map(|session| {
                        let profile_id = session.info.profile_id.as_str();
                        let meta = self.profile_meta.get(profile_id);
                        let badge = meta
                            .and_then(|m| m.badge())
                            .unwrap_or(match session.info.connection_type {
                                ConnectionType::Ssh => "SSH",
                                ConnectionType::Wsl => "WSL",
                                ConnectionType::Serial => "SERIAL",
                                ConnectionType::Telnet => "TELNET",
                                ConnectionType::Local => "LOCAL",
                            });
                        kind_for(profile_id, &tab.name, badge, meta, None)
                    })
                    .unwrap_or(super::profile_icons::ShellIconKind::Local);
                (
                    idx,
                    tab.session_id.clone(),
                    tab.name.clone(),
                    tab.connection_badge().to_string(),
                    active,
                    icon_kind,
                )
            })
            .collect();

        let mut tab_elements: Vec<AnyElement> = Vec::new();
        for idx in visible_idx {
            let Some((_idx, session_id, name, badge_label, active, icon_kind)) = tabs_data.get(idx).cloned()
            else {
                continue;
            };
            let click_id = session_id.clone();
            let middle_id = session_id.clone();
            let close_id = session_id.clone();
            let drop_id = session_id.clone();
            let drag_id = session_id.clone();
            let drag_label = name.clone();
            let tab_tip = format!("{name} · {}", type_label(&badge_label));
            let tab = div()
                .id(SharedString::from(format!("tab-{session_id}")))
                .role(Role::Tab)
                .aria_label(tab_tip.clone())
                .aria_selected(active)
                .group("tab")
                .relative()
                .w(px(layout::TAB_WIDTH as f32))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .bg(if active { p.bg_terminal } else { p.bg_canvas })
                .hover(|style| style.bg(if active { p.bg_terminal } else { p.bg_hover }))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                    this.on_tab_click(click_id.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_session(&middle_id.clone(), window, cx);
                    }),
                )
                .on_drag(TabDrag { session_id: drag_id }, move |_drag, _offset, _window, cx| {
                    cx.new(|_| DragGhost::new(drag_label.clone()))
                })
                .on_drop::<TabDrag>(cx.listener(move |this, drag: &TabDrag, _window, cx| {
                    if drag.session_id != drop_id && this.tab_bar.reorder_before(&drag.session_id, &drop_id) {
                        cx.notify();
                    }
                }))
                .child(shell_badge(icon_kind, 15.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .pr(px(18.))
                        .text_size(px(13.))
                        .text_color(if active { p.text_primary } else { p.text_secondary })
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tab-close-{session_id}")))
                        .role(Role::Button)
                        .aria_label("关闭标签")
                        .absolute()
                        .right(px(6.))
                        .w(px(20.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .opacity(0.0)
                        .group_hover("tab", |style| style.opacity(1.0))
                        .text_size(px(15.))
                        .text_color(p.text_muted)
                        .hover(|style| style.bg(p.bg_active).text_color(p.text_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_session(&close_id.clone(), window, cx);
                        }))
                        .child(icon("close", 13.0, p.text_muted)),
                );
            tab_elements.push(tip(tab, tab_tip, &p).into_any_element());
        }

        // Editor tab (compact badge-less: name only; YAML only).
        if let Some(editor) = &self.editor {
            let active = self.show_editor;
            let label = editor
                .id
                .rsplit('/')
                .next()
                .unwrap_or(&editor.id)
                .to_string();
            let (state_label, state_text) = match &editor.save_state {
                crate::editor_logic::SaveState::Saved => ("已保存", "已保存"),
                crate::editor_logic::SaveState::Unsaved => ("未保存", "未保存"),
                crate::editor_logic::SaveState::Saving => ("保存中", "保存中"),
                crate::editor_logic::SaveState::Error(_) => ("保存失败", "保存失败"),
                crate::editor_logic::SaveState::Conflict => ("保存冲突", "保存冲突"),
            };
            let _ = state_label;
            let editor_tab = div()
                .id("editor-tab")
                .group("tab")
                .relative()
                .w(px(layout::TAB_WIDTH as f32))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .bg(if active { p.bg_terminal } else { p.bg_canvas })
                .hover(|style| style.bg(if active { p.bg_terminal } else { p.bg_hover }))
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                    this.show_editor = true;
                    this.profile_picker_open = false;
                    this.overflow_open = false;
                    this.focus_editor(window, cx);
                    this.refresh_theme(cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .pr(px(18.))
                        .text_size(px(13.))
                        .text_color(if active { p.text_primary } else { p.text_secondary })
                        .child(SharedString::from(label.clone())),
                )
                .child(
                    div()
                        .id("editor-tab-close")
                        .absolute()
                        .right(px(6.))
                        .w(px(20.))
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .opacity(0.0)
                        .group_hover("tab", |style| style.opacity(1.0))
                        .text_size(px(15.))
                        .text_color(p.text_muted)
                        .hover(|style| style.bg(p.bg_active).text_color(p.text_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_editor(window, cx);
                        }))
                        .child(icon("close", 13.0, p.text_muted)),
                );
            tab_elements.push(tip(editor_tab, format!("{label} · {state_text}"), &p).into_any_element());
        }

        // Overflow dropdown button + popup.
        let hidden_count = hidden_idx.len();
        let overflow_button = if hidden_count > 0 {
            let active_hidden = self
                .tab_bar
                .active_index
                .map(|i| hidden_idx.contains(&i))
                .unwrap_or(false);
            Some(
                tab_action_button(
                    "tab-overflow",
                    "chevron-down",
                    &p,
                    "更多标签",
                    self.overflow_open || active_hidden,
                )
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                    this.overflow_open = !this.overflow_open;
                    cx.notify();
                })),
            )
        } else {
            None
        };
        let overflow_popup = if self.overflow_open && hidden_count > 0 {
            let mut rows: Vec<AnyElement> = Vec::new();
            for idx in hidden_idx.iter().copied() {
                let Some((_idx, session_id, name, _badge, active, _icon_kind)) = tabs_data.get(idx).cloned()
                else {
                    continue;
                };
                let click_id = session_id.clone();
                let close_id = session_id.clone();
                rows.push(
                    div()
                        .id(SharedString::from(format!("overflow-tab-{session_id}")))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .h(px(34.))
                        .bg(if active { p.bg_active } else { p.bg_elevated })
                        .hover(|style| style.bg(p.bg_hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                            this.overflow_open = false;
                            this.on_tab_click(click_id.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(13.))
                                .text_color(p.text_primary)
                                .child(SharedString::from(name)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("overflow-close-{session_id}")))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(22.))
                                .h(px(22.))
                                .text_size(px(15.))
                                .text_color(p.text_muted)
                                .hover(|style| style.text_color(p.danger))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.close_session(&close_id.clone(), window, cx);
                                }))
                                .child(icon("close", 13.0, p.text_muted)),
                        )
                        .into_any_element(),
                );
            }
            Some(
                div()
                    .id("overflow-popup")
                    .absolute()
                    .top(px(TOP_BAR_HEIGHT))
                    .left(px(4.))
                    .w(px(260.))
                    .p(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .rounded(px(4.))
                    .bg(p.bg_elevated)
                    .border_1()
                    .border_color(p.border_default)
                    .shadow_md()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(rows),
            )
        } else {
            None
        };

        let picker_open = self.profile_picker_open;
        let sidebar_hidden = self.settings.layout.sidebar_collapsed;
        let bottom_visible = self.bottom_bar_visible();
        let new_terminal_tip = self
            .resolve_default_profile()
            .map(|id| format!("新建默认终端：{}", self.profile_display_name(&id)))
            .unwrap_or_else(|| "新建默认终端".to_string());

        // Session-level actions live in the top bar's upper-right action group
        // (reconnect appears only when disconnected/failed; recording toggles
        // between record and pause icons). The bottom status bar is read-only.
        let mut session_actions: Vec<AnyElement> = Vec::new();
        if let Some((session_id, state, recording)) = active_session {
            if matches!(state, SessionState::Disconnected | SessionState::Failed) {
                let sid = session_id.clone();
                session_actions.push(
                    tip(
                        div()
                            .id("top-reconnect-session")
                            .role(Role::Button)
                            .aria_label("重新连接")
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .h(px(28.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .bg(p.bg_elevated)
                            .border_1()
                            .border_color(p.border_default)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover))
                            .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _window, cx| {
                                this.reconnect_session(&sid.clone(), cx);
                            }))
                            .child(icon("rotate", 15.0, p.text_primary))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_primary)
                                    .child(SharedString::from("重新连接")),
                            ),
                        "重新连接当前会话（保留标签与输出）",
                        &p,
                    )
                    .into_any_element(),
                );
            }

            let rec_id = session_id.clone();
            let (rec_icon, rec_color, rec_tip, rec_state_label) = if recording {
                ("pause", p.danger, "录制中：点击暂停录制", "暂停录制")
            } else {
                ("play", p.text_secondary, "点击开始录制会话输出", "开始录制")
            };
            let mut rec_button = div()
                .id("top-recording-toggle")
                .role(Role::Button)
                .aria_label(rec_state_label)
                .flex()
                .items_center()
                .justify_center()
                .w(px(SESSION_ACTION_WIDTH))
                .h(px(28.))
                .flex_shrink_0()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _window, cx| {
                    this.toggle_session_logging(&rec_id.clone(), cx);
                }))
                .child(icon(rec_icon, 17.0, rec_color));
            if recording {
                rec_button = rec_button.bg(p.danger_tint);
            }
            session_actions.push(tip(rec_button, rec_tip, &p).into_any_element());
        }

        let mut bar = div()
            .relative()
            .h(px(TOP_BAR_HEIGHT))
            .flex()
            .items_center()
            .flex_shrink_0()
            .bg(p.bg_canvas)
            .children(tab_elements)
            .children(overflow_button)
            // `+` creates a new default terminal; the adjacent browsers button
            // opens the quick Profile selector (Tabby-style split).
            .child(
                tab_action_button("new-default-tab", "plus", &p, new_terminal_tip, false)
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                        this.open_default_terminal(window, cx);
                    })),
            )
            .child(
                tab_action_button(
                    "open-profile-picker",
                    "browsers",
                    &p,
                    "选择 Profile",
                    picker_open,
                )
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                    if this.profile_picker_open {
                        this.close_profile_picker(window, cx);
                    } else {
                        this.open_profile_picker(window, cx);
                    }
                })),
            )
            // Empty title-bar area drags the window; double-click maximizes (OS).
            .child(
                div()
                    .id("titlebar-drag")
                    .flex_1()
                    .min_w(px(24.))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            // Session actions (reconnect / recording) sit on the upper-right,
            // next to the panel toggles, config gear and caption buttons.
            .children(session_actions)
            .child(
                tab_action_button(
                    "toggle-bottom-bar",
                    "panel-bottom",
                    &p,
                    if bottom_visible { "隐藏命令栏" } else { "显示命令栏" },
                    bottom_visible,
                )
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                    this.toggle_bottom_bar(cx);
                })),
            )
            // Sidebar toggle + config button sit together on the far right.
            .child(
                tab_action_button(
                    "toggle-sidebar",
                    "panel-left",
                    &p,
                    if sidebar_hidden { "显示侧栏" } else { "隐藏侧栏" },
                    !sidebar_hidden,
                )
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                    this.focus_mode = false;
                    this.settings.layout.toggle_collapsed();
                    this.mark_settings_dirty();
                    this.save_settings_now(cx);
                    cx.notify();
                })),
            )
            .child(
                action_button(
                    "open-global",
                    "gear",
                    &p,
                    "全局配置",
                    false,
                    GEAR_ACTION_WIDTH,
                    GEAR_ICON_SIZE,
                )
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                    this.open_profile_editor("global", cx);
                })),
            );

        if cfg!(target_os = "windows") {
            bar = bar
                .child(window_control_button(
                    "win-min",
                    "min",
                    &p,
                    WindowControlArea::Min,
                    false,
                    14.0,
                ))
                .child(window_control_button(
                    "win-max",
                    "max",
                    &p,
                    WindowControlArea::Max,
                    false,
                    13.0,
                ))
                .child(window_control_button(
                    "win-close",
                    "close",
                    &p,
                    WindowControlArea::Close,
                    true,
                    14.0,
                ));
        }

        bar.children(overflow_popup).into_any_element()
    }
}
