//! Tabby-style frameless top bar: compact tabs (colored shell badge + name),
//! overflow, 配置 selector button, help button (? opens the anchored help
//! popover), settings gear (opens the built-in settings surface) and custom
//! Windows caption buttons. Acts as the window title bar.
//! Per-session actions (command-bar toggle / reconnect / log recording) live
//! in the tmux-style segmented status bar at the bottom of the main column.

use gpui::{
    div, px, AnyElement, AppContext as _, Context, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, WindowControlArea,
};
use dotterm_ui_kit::layout;

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color};
use super::settings_widgets::{elevated_panel, icon_button, IconButtonOptions};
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

impl GuiApp {
    /// Visible/hidden tab split plus the computed x offset (in logical px) of
    /// the overflow button. Shared by the top bar and the root overlay popup.
    fn tab_overflow_metrics(&self) -> (Vec<usize>, Vec<usize>, f32, f32, f32) {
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
        let overflow_button_width = TOP_ACTION_WIDTH * factor;
        let (visible, hidden) =
            self.tab_bar
                .overflow_layout(avail, tab_w, overflow_button_width);
        let overflow_x = visible.len() as f32 * tab_w + settings_tab_width;
        (visible, hidden, tab_w, bar_h, overflow_x)
    }

    /// Window-space x/y/width/height of the top-bar help button.
    pub(super) fn help_button_rect(&self) -> (f32, f32, f32, f32) {
        let vw = self.viewport.0;
        let factor = self.ui_scale_factor();
        let bar_h = TOP_BAR_HEIGHT * factor;
        let windows_controls = if cfg!(target_os = "windows") {
            WINDOW_CONTROL_WIDTH * factor * 3.0
        } else {
            0.0
        };
        let x = vw
            - windows_controls
            - (HELP_ACTION_WIDTH + GEAR_ACTION_WIDTH) * factor;
        (x, 0.0, HELP_ACTION_WIDTH * factor, bar_h)
    }

    /// Window-space x/y/width/height of the top-bar profile-picker button.
    pub(super) fn picker_button_rect(&self) -> (f32, f32, f32, f32) {
        let factor = self.ui_scale_factor();
        let (_visible, hidden, _tab_w, bar_h, overflow_x) = self.tab_overflow_metrics();
        let overflow_button_width = TOP_ACTION_WIDTH * factor;
        let overflow_width = if hidden.is_empty() {
            0.0
        } else {
            overflow_button_width
        };
        let x = overflow_x + overflow_width + TOP_ACTION_WIDTH * factor;
        (x, 0.0, TOP_ACTION_WIDTH * factor, bar_h)
    }

    fn tab_display_rows(
        &self,
    ) -> Vec<(usize, String, String, String, bool, super::profile_icons::ShellIconKind)> {
        self.tab_bar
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
            .collect()
    }

    /// Root-level overflow dropdown layer (sibling above the terminal so it
    /// is never covered by the main surface). Clicking outside or Esc closes.
    pub(super) fn render_tab_overflow_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.overflow_open {
            return None;
        }
        let (_visible, hidden_idx, tab_w, bar_h, overflow_x) = self.tab_overflow_metrics();
        if hidden_idx.is_empty() {
            return None;
        }
        let _ = tab_w;
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let factor = self.ui_scale_factor();
        let overflow_button_width = TOP_ACTION_WIDTH * factor;
        let panel_w = 260.0f32.min((vw - 16.0).max(120.0));
        let left = ((overflow_x + overflow_button_width - panel_w).max(8.0))
            .min((vw - panel_w - 8.0).max(8.0));
        let tabs_data = self.tab_display_rows();
        let mut rows: Vec<AnyElement> = Vec::new();
        for idx in hidden_idx.iter().copied() {
            let Some((_idx, session_id, name, badge, active, icon_kind)) = tabs_data.get(idx).cloned()
            else {
                continue;
            };
            let click_id = session_id.clone();
            let close_id = session_id.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("overflow-tab-{session_id}")))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .flex()
                    .items_center()
                    .gap(gpui::rems(8.0 / 13.0))
                    .px(gpui::rems(10.0 / 13.0))
                    .h(gpui::rems(34.0 / 13.0))
                    .rounded(gpui::rems(4.0 / 13.0))
                    .bg(if active { p.bg_active } else { p.bg_elevated })
                    .hover(|style| style.bg(p.bg_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                        this.overflow_open = false;
                        this.on_tab_click(click_id.clone(), window, cx);
                    }))
                    .child(shell_badge(icon_kind, 15.0, Some(&self.theme), None, None))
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
                            .text_size(gpui::rems(11.0 / 13.0))
                            .text_color(p.text_muted)
                            .child(SharedString::from(type_label(&badge))),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("overflow-close-{session_id}")))
                            .role(Role::Button)
                            .aria_label(t("topbar.close_tab"))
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
                                this.overflow_open = false;
                                this.close_session(&close_id.clone(), window, cx);
                            }))
                            .child(icon("close", 13.0, p.text_muted)),
                    )
                    .into_any_element(),
            );
        }
        let panel = elevated_panel(&p, 4.0)
            .id("overflow-popup")
            .absolute()
            .top(px(bar_h))
            .left(px(left))
            .w(px(panel_w))
            .p(gpui::rems(4.0 / 13.0))
            .gap(gpui::rems(1.0 / 13.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows)
            .into_any_element();
        Some(
            div()
                .id("tab-overflow-backdrop")
                .role(Role::Menu)
                .absolute()
                .left(gpui::rems(0.0 / 13.0))
                .top(gpui::rems(0.0 / 13.0))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                        // Clicking the overflow trigger itself must let its
                        // click handler toggle closed instead of reopening.
                        let pos = event.position;
                        let on_trigger = pos.x >= px(overflow_x)
                            && pos.x <= px(overflow_x + overflow_button_width)
                            && pos.y >= px(0.0)
                            && pos.y <= px(bar_h);
                        if !on_trigger {
                            this.overflow_open = false;
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.overflow_open = false;
                        cx.notify();
                    }),
                )
                .child(panel)
                .into_any_element(),
        )
    }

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
        let overflow_button_width = TOP_ACTION_WIDTH * factor;
        let (visible_idx, hidden_idx) =
            self.tab_bar
                .overflow_layout(avail, tab_w, overflow_button_width);
        if self.overflow_open && hidden_idx.is_empty() {
            self.overflow_open = false;
        }

        // Tabs show only the colored shell badge + session/profile name
        // (no numeric index/count prefix).
        let tabs_data = self.tab_display_rows();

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
        let overflow_button: Option<AnyElement> = if hidden_count > 0 {
            Some(icon_button(
                &p,
                "tab-overflow",
                "chevron-down",
                IconButtonOptions {
                    width: TOP_ACTION_WIDTH,
                    height: TOP_BAR_HEIGHT,
                    icon_size: TOP_ICON_SIZE,
                    tooltip: Some(t("topbar.more_tabs")),
                    aria_label: Some(t("topbar.more_tabs")),
                    active: self.overflow_open,
                    ..Default::default()
                },
                cx,
                |this, _window, cx| {
                    this.overflow_open = !this.overflow_open;
                    cx.notify();
                },
            ))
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
            .child(icon_button(
                &p,
                "new-default-tab",
                "plus",
                IconButtonOptions {
                    width: TOP_ACTION_WIDTH,
                    height: TOP_BAR_HEIGHT,
                    icon_size: TOP_ICON_SIZE,
                    tooltip: Some(new_terminal_tip),
                    aria_label: Some(t("topbar.new_default_terminal")),
                    ..Default::default()
                },
                cx,
                |this, window, cx| {
                    this.open_default_terminal(window, cx);
                },
            ))
            .child(icon_button(
                &p,
                "open-profile-picker",
                "browsers",
                IconButtonOptions {
                    width: TOP_ACTION_WIDTH,
                    height: TOP_BAR_HEIGHT,
                    icon_size: TOP_ICON_SIZE,
                    tooltip: Some(t("topbar.select_profile")),
                    aria_label: Some(t("topbar.select_profile")),
                    ..Default::default()
                },
                cx,
                |this, window, cx| {
                    if this.profile_picker_open {
                        this.close_profile_picker(window, cx);
                    } else {
                        this.open_profile_picker(window, cx);
                    }
                },
            ))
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
                    .child(icon_button(
                        &p,
                        "open-help",
                        "help",
                        IconButtonOptions {
                            width: HELP_ACTION_WIDTH,
                            height: TOP_BAR_HEIGHT,
                            icon_size: HELP_ICON_SIZE,
                            tooltip: Some(t("topbar.help")),
                            aria_label: Some(t("topbar.help")),
                            ..Default::default()
                        },
                        cx,
                        |this, _window, cx| {
                            this.help_open = !this.help_open;
                            cx.notify();
                        },
                    ))
                    .on_children_prepainted(move |bounds, _window, _cx| {
                        if let Some(bounds) = bounds.first() {
                            *help_anchor.borrow_mut() = Some(*bounds);
                        }
                    })
            })
            // Settings gear sits next to the window controls and opens the
            // built-in settings UI. The command-bar toggle lives in the
            // bottom status-bar action segment instead of the top bar.
            .child(icon_button(
                &p,
                "open-global",
                "gear",
                IconButtonOptions {
                    width: GEAR_ACTION_WIDTH,
                    height: TOP_BAR_HEIGHT,
                    icon_size: GEAR_ICON_SIZE,
                    tooltip: Some(t("topbar.global_config")),
                    aria_label: Some(t("topbar.global_config")),
                    ..Default::default()
                },
                cx,
                |this, window, cx| {
                    this.toggle_settings(window, cx);
                },
            ));

        if cfg!(target_os = "windows") {
            for (id, icon_name, area, close) in [
                ("win-min", "min", WindowControlArea::Min, false),
                ("win-max", "max", WindowControlArea::Max, false),
                ("win-close", "close", WindowControlArea::Close, true),
            ] {
                bar = bar.child(icon_button(
                    &p,
                    id,
                    icon_name,
                    IconButtonOptions {
                        width: WINDOW_CONTROL_WIDTH,
                        height: TOP_BAR_HEIGHT,
                        icon_size: WINDOW_CONTROL_ICON_SIZE,
                        close_hover: close,
                        window_control_area: Some(area),
                        ..Default::default()
                    },
                    cx,
                    |_this, _window, _cx| {},
                ));
            }
        }

        bar.into_any_element()
    }
}
