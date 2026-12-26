//! Tabby-style frameless top bar: compact tabs (colored shell badge + name),
//! overflow, 配置 selector button, help button (? opens the anchored help
//! popover), settings gear (opens the built-in settings surface) and custom
//! Windows caption buttons. Acts as the window title bar.
//! Per-session actions (command-bar toggle / reconnect / log recording) live
//! in the tmux-style segmented status bar at the bottom of the main column.

use gpui::{
    div, px, AnyElement, AppContext as _, Context, Div, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, WindowControlArea,
};
use dotterm_ui_kit::{layout, TabBarState};

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color};
use super::util::{tip, type_label, DragGhost, Palette};
use super::{GuiApp, TabDrag, TOP_BAR_HEIGHT};
use crate::i18n::{t, t_args};
use dotterm_protocol::ConnectionType;

const TOP_ACTION_WIDTH: f32 = 38.0;
const TOP_ICON_SIZE: f32 = 18.0;
const GEAR_ACTION_WIDTH: f32 = 42.0;
const GEAR_ICON_SIZE: f32 = 20.0;
const HELP_ACTION_WIDTH: f32 = 42.0;
const HELP_ICON_SIZE: f32 = 20.0;
const WINDOW_CONTROL_WIDTH: f32 = 46.0;
const WINDOW_CONTROL_ICON_SIZE: f32 = 14.0;

fn action_button(
    id: &'static str,
    icon_name: &'static str,
    p: &Palette,
    tooltip: impl Into<gpui::SharedString>,
    width: f32,
    icon_size: f32,
) -> Stateful<Div> {
    tip(
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .w(gpui::rems(width / 13.0))
            .h(gpui::rems(TOP_BAR_HEIGHT / 13.0))
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .child(icon(icon_name, icon_size, p.text_secondary)),
        tooltip,
        p,
    )
}

fn tab_action_button(
    id: &'static str,
    icon_name: &'static str,
    p: &Palette,
    tooltip: impl Into<gpui::SharedString>,
) -> Stateful<Div> {
    action_button(id, icon_name, p, tooltip, TOP_ACTION_WIDTH, TOP_ICON_SIZE)
}

fn window_control_button(
    id: &'static str,
    icon_name: &'static str,
    p: &Palette,
    area: WindowControlArea,
    close: bool,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(gpui::rems(WINDOW_CONTROL_WIDTH / 13.0))
        .h(gpui::rems(TOP_BAR_HEIGHT / 13.0))
        .flex_shrink_0()
        .cursor_pointer()
        .window_control_area(area)
        .child(icon(icon_name, WINDOW_CONTROL_ICON_SIZE, p.text_secondary));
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
        let factor = self.ui_scale_factor();
        let bar_h = TOP_BAR_HEIGHT * factor;
        let tab_w = layout::TAB_WIDTH as f32 * factor;
        let windows_controls = if cfg!(target_os = "windows") {
            WINDOW_CONTROL_WIDTH * factor * 3.0
        } else {
            0.0
        };
        let left_actions = TOP_ACTION_WIDTH * factor * 2.0;
        let right_actions = (HELP_ACTION_WIDTH + GEAR_ACTION_WIDTH) * factor + windows_controls;
        let settings_tab_width = if self.settings_ui.tab_open { tab_w } else { 0.0 };
        let avail = (vw - left_actions - right_actions - settings_tab_width).max(tab_w);
        let max_visible = TabBarState::max_visible_tabs(avail, tab_w);
        let (visible_idx, hidden_idx) = self.tab_bar.overflow_split(max_visible);

        // Tabs show only the colored shell badge + session/profile name
        // (no numeric index/count prefix).
        let tabs_data: Vec<(usize, String, String, String, bool, super::profile_icons::ShellIconKind)> = self
            .tab_bar
            .tabs
            .iter()
            .enumerate()
            .map(|(idx, tab)| {
                let active = self.tab_bar.active_index == Some(idx) && !self.settings_ui.open;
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
            let tab_meta = self
                .sessions
                .get(&session_id)
                .and_then(|s| self.profile_meta.get(&s.info.profile_id));
            let tab_icon_color = parse_icon_color(tab_meta);
            let tab_custom_svg = tab_meta.and_then(|m| m.custom_icon_svg.clone());
            let tab_tip = format!("{name} · {}", type_label(&badge_label));
            let tab = div()
                .id(SharedString::from(format!("tab-{session_id}")))
                .role(Role::Tab)
                .aria_label(tab_tip.clone())
                .aria_selected(active)
                .group("tab")
                .relative()
                .w(px(tab_w))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(gpui::rems(8.0 / 13.0))
                .px(gpui::rems(10.0 / 13.0))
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
                .child(shell_badge(
                    icon_kind,
                    15.0,
                    Some(&self.theme),
                    tab_icon_color,
                    tab_custom_svg.as_deref(),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(gpui::rems(0.0 / 13.0))
                        .truncate()
                        .pr(gpui::rems(18.0 / 13.0))
                        .text_size(gpui::rems(1.0))
                        .text_color(if active { p.text_primary } else { p.text_secondary })
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("tab-close-{session_id}")))
                        .role(Role::Button)
                        .aria_label(t("topbar.close_tab"))
                        .absolute()
                        .right(gpui::rems(6.0 / 13.0))
                        .w(gpui::rems(20.0 / 13.0))
                        .h(gpui::rems(20.0 / 13.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(gpui::rems(4.0 / 13.0))
                        .opacity(0.0)
                        .group_hover("tab", |style| style.opacity(1.0))
                        .text_size(gpui::rems(15.0 / 13.0))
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

        // Settings tab behaves like a normal tab: it stays in the tab strip
        // when switching to a terminal tab and can be re-selected or closed.
        if self.settings_ui.tab_open {
            let settings_title = t("settings.title");
            let settings_active = self.settings_ui.open;
            let settings_icon_color = if settings_active { p.text_primary } else { p.text_secondary };
            let settings_tab = div()
                .id("tab-settings")
                .role(Role::Tab)
                .aria_label(settings_title.clone())
                .aria_selected(settings_active)
                .group("tab")
                .relative()
                .w(px(tab_w))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(gpui::rems(8.0 / 13.0))
                .px(gpui::rems(10.0 / 13.0))
                .bg(if settings_active { p.bg_terminal } else { p.bg_canvas })
                .text_color(if settings_active { p.text_primary } else { p.text_secondary })
                .hover(|style| {
                    style.bg(if settings_active { p.bg_terminal } else { p.bg_hover })
                })
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                    this.open_settings(window, cx);
                }))
                .child(icon("gear", 15.0, settings_icon_color))
                .child(
                    div()
                        .flex_1()
                        .min_w(gpui::rems(0.0 / 13.0))
                        .truncate()
                        .pr(gpui::rems(18.0 / 13.0))
                        .text_size(gpui::rems(1.0))
                        .child(SharedString::from(settings_title)),
                )
                .child(
                    div()
                        .id("tab-settings-close")
                        .role(Role::Button)
                        .aria_label(t("topbar.close_tab"))
                        .absolute()
                        .right(gpui::rems(6.0 / 13.0))
                        .w(gpui::rems(20.0 / 13.0))
                        .h(gpui::rems(20.0 / 13.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(gpui::rems(4.0 / 13.0))
                        .opacity(0.0)
                        .group_hover("tab", |style| style.opacity(1.0))
                        .text_color(p.text_muted)
                        .hover(|style| style.bg(p.bg_active).text_color(p.text_primary))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_settings(window, cx);
                        }))
                        .child(icon("close", 13.0, p.text_muted)),
                );
            tab_elements.push(settings_tab.into_any_element());
        }

        // Overflow dropdown button + popup.
        let hidden_count = hidden_idx.len();
        let overflow_button = if hidden_count > 0 {
            Some(
                tab_action_button(
                    "tab-overflow",
                    "chevron-down",
                    &p,
                    t("topbar.more_tabs"),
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
                        .gap(gpui::rems(8.0 / 13.0))
                        .px(gpui::rems(10.0 / 13.0))
                        .h(gpui::rems(34.0 / 13.0))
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
                                .min_w(gpui::rems(0.0 / 13.0))
                                .truncate()
                                .text_size(gpui::rems(1.0))
                                .text_color(p.text_primary)
                                .child(SharedString::from(name)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("overflow-close-{session_id}")))
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(gpui::rems(22.0 / 13.0))
                                .h(gpui::rems(22.0 / 13.0))
                                .text_size(gpui::rems(15.0 / 13.0))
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
                    .top(px(bar_h))
                    .left(gpui::rems(4.0 / 13.0))
                    .w(gpui::rems(260.0 / 13.0))
                    .p(gpui::rems(4.0 / 13.0))
                    .flex()
                    .flex_col()
                    .gap(gpui::rems(1.0 / 13.0))
                    .rounded(gpui::rems(4.0 / 13.0))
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

        let new_terminal_tip = self
            .resolve_default_profile()
            .map(|id| {
                t_args(
                    "topbar.new_default_terminal_named",
                    &[("name", self.profile_display_name(&id))],
                )
            })
            .unwrap_or_else(|| t("topbar.new_default_terminal"));

        let mut bar = div()
            .relative()
            .h(px(bar_h))
            .flex()
            .items_center()
            .flex_shrink_0()
            .bg(p.bg_canvas)
            .children(tab_elements)
            .children(overflow_button)
            // `+` creates a new default terminal; the adjacent browsers button
            // opens the quick Profile selector (Tabby-style split).
            .child(
                tab_action_button("new-default-tab", "plus", &p, new_terminal_tip)
                    .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                        this.open_default_terminal(window, cx);
                    })),
            )
            .child(
                tab_action_button(
                    "open-profile-picker",
                    "browsers",
                    &p,
                    t("topbar.select_profile"),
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
                    .min_w(gpui::rems(24.0 / 13.0))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            // Help popover button sits immediately left of the settings gear.
            // Its bounds are captured for the anchored overlay at window root
            // so the top bar never clips the floating card.
            .child({
                let help_anchor = self.help_anchor.clone();
                div()
                    .flex()
                    .flex_shrink_0()
                    .child(
                        action_button(
                            "open-help",
                            "help",
                            &p,
                            t("topbar.help"),
                            HELP_ACTION_WIDTH,
                            HELP_ICON_SIZE,
                        )
                        .role(Role::Button)
                        .aria_label(t("topbar.help"))
                        .on_click(cx.listener(|this, _: &gpui::ClickEvent, _window, cx| {
                            this.help_open = !this.help_open;
                            cx.notify();
                        })),
                    )
                    .on_children_prepainted(move |bounds, _window, _cx| {
                        if let Some(bounds) = bounds.first() {
                            *help_anchor.borrow_mut() = Some(*bounds);
                        }
                    })
            })
            // Settings gear sits next to the window controls and opens the
            // built-in settings UI. The command-bar toggle lives in the
            // bottom status-bar action segment instead of the top bar.
            .child(
                action_button(
                    "open-global",
                    "gear",
                    &p,
                    t("topbar.global_config"),
                    GEAR_ACTION_WIDTH,
                    GEAR_ICON_SIZE,
                )
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                    this.toggle_settings(window, cx);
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
                ))
                .child(window_control_button(
                    "win-max",
                    "max",
                    &p,
                    WindowControlArea::Max,
                    false,
                ))
                .child(window_control_button(
                    "win-close",
                    "close",
                    &p,
                    WindowControlArea::Close,
                    true,
                ));
        }

        bar.children(overflow_popup).into_any_element()
    }
}
