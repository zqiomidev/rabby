//! Tabby-style frameless top bar: compact tabs (colored shell badge + name),
//! overflow, `+` new-terminal action, right-side profile selector pill +
//! settings pill (opens the built-in settings surface) and custom Windows
//! caption buttons. Acts as the window title bar.
//! Help moved into the dedicated About & Help settings page.
//! Per-session actions (command-bar toggle / reconnect / log recording) live
//! in the tmux-style segmented status bar at the bottom of the main column.

use gpui::{
    div, px, AnyElement, AppContext as _, Context, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, WindowControlArea,
};
use dotterm_theme::MetricsKey;
use dotterm_ui_kit::layout;

use super::icons::{ui_icon_inline, IconTier};
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color};
use super::widgets::*;
use super::util::{rp, tip, type_label, DragGhost};
use super::{GuiApp, TabDrag};
use crate::i18n::{t, t_args};
use dotterm_protocol::ConnectionType;

/// Base (unscaled) top-bar action sizes shared by layout math and rendering.
#[derive(Clone, Copy, Debug)]
struct TopBarActionSizes {
    /// Width of the `+` new-terminal action and the overflow button.
    action: f32,
    /// Fixed width of the profile selector pill.
    picker: f32,
    /// Fixed width of the settings pill.
    settings: f32,
    /// Pill button height (≥32 hit target).
    pill_height: f32,
    /// OS caption button width.
    window_control: f32,
    /// Horizontal gap between right-side items and the divider.
    gap: f32,
    /// Divider stroke width.
    divider: f32,
}

impl TopBarActionSizes {
    /// Width of the right action group: profile pill + gap + settings pill +
    /// gap + divider + trailing gap before the OS caption buttons.
    fn right_group_width(self) -> f32 {
        self.picker + self.settings + self.divider + self.gap * 3.0
    }
}

impl GuiApp {
    /// Base (unscaled) top-bar hit sizes derived from metrics tokens. All
    /// layout math (tab overflow, picker rect, overflow popup) uses these same
    /// values and the rendered pills consume the exact same width/height
    /// tokens, so there is a single source of truth.
    fn top_bar_action_sizes(&self) -> TopBarActionSizes {
        let p = self.palette();
        TopBarActionSizes {
            action: p.metric(MetricsKey::TopBarActionWidth),
            picker: p.metric(MetricsKey::TopBarPillPickerWidth),
            settings: p.metric(MetricsKey::TopBarPillSettingsWidth),
            pill_height: p.metric(MetricsKey::TopBarPillHeight),
            window_control: p.metric(MetricsKey::WindowControlWidth),
            gap: p.metric(MetricsKey::SpaceSm),
            divider: p.metric(MetricsKey::BorderWidth),
        }
    }

    /// Visible/hidden tab split plus the computed x offset (in logical px) of
    /// the overflow button. Shared by the top bar and the root overlay popup.
    fn tab_overflow_metrics(&self) -> (Vec<usize>, Vec<usize>, f32, f32, f32) {
        let vw = self.viewport.0;
        let factor = self.ui_scale_factor();
        let p = self.palette();
        let bar_h = p.metric(MetricsKey::TopBarHeight) * factor;
        let tab_w = layout::TAB_WIDTH as f32 * factor;
        let sizes = self.top_bar_action_sizes();
        let windows_controls = if cfg!(target_os = "windows") {
            sizes.window_control * factor * 3.0
        } else {
            0.0
        };
        let left_actions = sizes.action * factor;
        let right_actions = sizes.right_group_width() * factor + windows_controls;
        let settings_tab_width = if self.settings_ui.tab_open { tab_w } else { 0.0 };
        let avail = (vw - left_actions - right_actions - settings_tab_width).max(tab_w);
        let overflow_button_width = sizes.action * factor;
        let (visible, hidden) =
            self.tab_bar
                .overflow_layout(avail, tab_w, overflow_button_width);
        let overflow_x = visible.len() as f32 * tab_w + settings_tab_width;
        (visible, hidden, tab_w, bar_h, overflow_x)
    }

    /// Window-space x/y/width/height of the top-bar profile-picker pill.
    /// The pill sits at the left edge of the right action group, immediately
    /// before the settings pill, divider and OS caption buttons.
    pub(super) fn picker_button_rect(&self) -> (f32, f32, f32, f32) {
        let factor = self.ui_scale_factor();
        let p = self.palette();
        let sizes = self.top_bar_action_sizes();
        let bar_h = p.metric(MetricsKey::TopBarHeight) * factor;
        let windows_controls = if cfg!(target_os = "windows") {
            sizes.window_control * factor * 3.0
        } else {
            0.0
        };
        let right_group = sizes.right_group_width() * factor;
        let width = sizes.picker * factor;
        let height = sizes.pill_height * factor;
        let x = (self.viewport.0 - windows_controls - right_group).max(0.0);
        let y = ((bar_h - height) * 0.5).max(0.0);
        (x, y, width, height)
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
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let factor = self.ui_scale_factor();
        let sizes = self.top_bar_action_sizes();
        let space_sm = p.metric(MetricsKey::SpaceSm);
        let overflow_button_width = sizes.action * factor;
        let panel_w = p.metric(MetricsKey::MenuWidth).min(
            (vw - space_sm * 2.0).max(p.metric(MetricsKey::ControlWidthNumeric)),
        );
        let left = ((overflow_x + overflow_button_width - panel_w).max(space_sm))
            .min((vw - panel_w - space_sm).max(space_sm));
        let tabs_data = self.tab_display_rows();
        let close_hit = p.metric(MetricsKey::IconButtonSizeSmall);
        let mut rows: Vec<AnyElement> = Vec::new();
        for idx in hidden_idx.iter().copied() {
            let Some((_idx, session_id, name, badge, active, icon_kind)) = tabs_data.get(idx).cloned()
            else {
                continue;
            };
            let click_id = session_id.clone();
            let close_button_id = format!("overflow-close-{session_id}");
            let close_id = session_id.clone();
            let trailing = div()
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(type_label(&badge))),
                )
                .child(icon_button(
                    &p,
                    close_button_id,
                    "close",
                    IconButtonOptions {
                        width: close_hit,
                        height: close_hit,
                        tooltip: Some(t("topbar.close_tab")),
                        aria_label: Some(t("topbar.close_tab")),
                        ..Default::default()
                    },
                    cx,
                    move |this, window, cx| {
                        cx.stop_propagation();
                        this.overflow_open = false;
                        this.close_session(&close_id.clone(), window, cx);
                    },
                ));
            rows.push(menu_row(
                &p,
                MenuRow::new(format!("overflow-tab-{session_id}"), name.clone())
                    .leading(shell_badge(icon_kind, Some(&self.theme), None, None))
                    .trailing(trailing)
                    .selected(active)
                    .on_click(move |this, window, cx| {
                        this.overflow_open = false;
                        this.on_tab_click(click_id.clone(), window, cx);
                    }),
                cx,
            ));
        }
        let panel = menu_panel(&p, "overflow-popup")
            .absolute()
            .top(px(bar_h))
            .left(px(left))
            .w(px(panel_w))
            .children(rows)
            .into_any_element();
        Some(
            div()
                .id("tab-overflow-backdrop")
                .role(Role::Menu)
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                        // The backdrop occludes the overflow trigger, so a
                        // repeat click on it hits this handler rather than the
                        // trigger click listener; close unconditionally so the
                        // popup collapses instead of staying open/reopening.
                        let pos = event.position;
                        let on_trigger = pos.x >= px(overflow_x)
                            && pos.x <= px(overflow_x + overflow_button_width)
                            && pos.y >= px(0.0)
                            && pos.y <= px(bar_h);
                        let _ = on_trigger;
                        this.overflow_open = false;
                        cx.notify();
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
        let p = self.palette();
        let top_bar_base_h = p.metric(MetricsKey::TopBarHeight);
        let vw = self.viewport.0;
        let factor = self.ui_scale_factor();
        let bar_h = p.metric(MetricsKey::TopBarHeight) * factor;
        let tab_w = layout::TAB_WIDTH as f32 * factor;
        let sizes = self.top_bar_action_sizes();
        let action_w = sizes.action;
        let window_control_w = sizes.window_control;
        let tab_close_size = p.metric(MetricsKey::IconButtonSizeSmall);
        let windows_controls = if cfg!(target_os = "windows") {
            window_control_w * factor * 3.0
        } else {
            0.0
        };
        let left_actions = action_w * factor;
        let right_actions = sizes.right_group_width() * factor + windows_controls;
        let settings_tab_width = if self.settings_ui.tab_open { tab_w } else { 0.0 };
        let avail = (vw - left_actions - right_actions - settings_tab_width).max(tab_w);
        let overflow_button_width = action_w * factor;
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
            let close_button_id = format!("tab-close-{session_id}");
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
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .px(p.metric_rem(MetricsKey::SpaceSm))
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
                    cx.new(|_| DragGhost::new(drag_label.clone(), &p))
                })
                .on_drop::<TabDrag>(cx.listener(move |this, drag: &TabDrag, _window, cx| {
                    if drag.session_id != drop_id && this.tab_bar.reorder_before(&drag.session_id, &drop_id) {
                        cx.notify();
                    }
                }))
                .child(shell_badge(icon_kind, Some(&self.theme),
                    tab_icon_color,
                    tab_custom_svg.as_deref(),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(rp(0.0))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TabFontSize))
                        .text_color(if active { p.text_primary } else { p.text_secondary })
                        .child(SharedString::from(name)),
                )
                .child(icon_button(
                    &p,
                    close_button_id,
                    "close",
                    IconButtonOptions {
                        width: tab_close_size,
                        height: tab_close_size,
                        tooltip: Some(t("topbar.close_tab")),
                        aria_label: Some(t("topbar.close_tab")),
                        group_hover: Some("tab"),
                        ..Default::default()
                    },
                    cx,
                    move |this, window, cx| {
                        cx.stop_propagation();
                        this.close_session(&close_id.clone(), window, cx);
                    },
                ));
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
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .px(p.metric_rem(MetricsKey::SpaceSm))
                .bg(if settings_active { p.bg_terminal } else { p.bg_canvas })
                .text_color(if settings_active { p.text_primary } else { p.text_secondary })
                .hover(|style| {
                    style.bg(if settings_active { p.bg_terminal } else { p.bg_hover })
                })
                .cursor_pointer()
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                    this.open_settings(window, cx);
                }))
                .child(ui_icon_inline("gear", &p, settings_icon_color))
                .child(
                    div()
                        .flex_1()
                        .min_w(rp(0.0))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TabFontSize))
                        .child(SharedString::from(settings_title)),
                )
                .child(icon_button(
                    &p,
                    "tab-settings-close",
                    "close",
                    IconButtonOptions {
                        width: tab_close_size,
                        height: tab_close_size,
                        tooltip: Some(t("topbar.close_tab")),
                        aria_label: Some(t("topbar.close_tab")),
                        group_hover: Some("tab"),
                        ..Default::default()
                    },
                    cx,
                    |this, window, cx| {
                        cx.stop_propagation();
                        this.close_settings(window, cx);
                    },
                ));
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
                    width: action_w,
                    height: top_bar_base_h,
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
            // Left side keeps only the `+` new-terminal action; profile
            // selection and settings moved into labeled pills on the right.
            .child(icon_button(
                &p,
                "new-default-tab",
                "plus",
                IconButtonOptions {
                    width: action_w,
                    height: top_bar_base_h,
                    tooltip: Some(new_terminal_tip),
                    aria_label: Some(t("topbar.new_default_terminal")),
                    ..Default::default()
                }
                .tier(IconTier::Nav),
                cx,
                |this, window, cx| {
                    this.open_default_terminal(window, cx);
                },
            ))
            // Empty title-bar area drags the window; double-click maximizes (OS).
            .child(
                div()
                    .id("titlebar-drag")
                    .flex_1()
                    .min_w(p.metric_rem(MetricsKey::SpaceLg))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            // Right action group: profile selector pill, settings pill and a
            // subtle divider separating app actions from OS caption buttons.
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .child(pill_button(
                        &p,
                        "open-profile-picker",
                        t("topbar.select_profile"),
                        PillButtonOptions {
                            icon: "browsers",
                            trailing_icon: Some("chevron-down"),
                            width: sizes.picker,
                            height: sizes.pill_height,
                            active: self.profile_picker_open,
                            tooltip: Some(t("topbar.select_profile_tip")),
                            aria_label: Some(t("topbar.select_profile_tip")),
                            expanded: Some(self.profile_picker_open),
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
                    .child(pill_button(
                        &p,
                        "open-global",
                        t("topbar.global_config"),
                        PillButtonOptions {
                            icon: "gear",
                            trailing_icon: None,
                            width: sizes.settings,
                            height: sizes.pill_height,
                            active: self.settings_ui.open,
                            tooltip: Some(t("topbar.global_config")),
                            aria_label: Some(t("topbar.global_config")),
                            expanded: None,
                        },
                        cx,
                        |this, window, cx| {
                            this.toggle_settings(window, cx);
                        },
                    ))
                    .child(
                        div()
                            .w(p.metric_rem(MetricsKey::BorderWidth))
                            .h(p.metric_rem(MetricsKey::SpaceLg))
                            .flex_shrink_0()
                            .bg(p.border_subtle)
                            .mr(p.metric_rem(MetricsKey::SpaceSm)),
                    ),
            );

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
                        width: window_control_w,
                        height: top_bar_base_h,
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

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_protocol::{ConnectionType, SessionState};

    fn app_with_tabs(count: usize) -> GuiApp {
        let mut app = GuiApp::new();
        for idx in 0..count {
            app.tab_bar.tabs.push(dotterm_ui_kit::TabItem::new(
                format!("tab-{idx}"),
                format!("Tab {idx}"),
                SessionState::Connected,
                ConnectionType::Local,
            ));
        }
        app
    }

    fn windows_controls_width(app: &GuiApp, sizes: TopBarActionSizes) -> f32 {
        if cfg!(target_os = "windows") {
            sizes.window_control * app.ui_scale_factor() * 3.0
        } else {
            0.0
        }
    }

    #[test]
    fn top_bar_action_sizes_follow_metrics_tokens() {
        let app = GuiApp::new();
        let p = app.palette();
        let sizes = app.top_bar_action_sizes();
        assert_eq!(sizes.action, p.metric(MetricsKey::TopBarActionWidth));
        assert_eq!(sizes.picker, p.metric(MetricsKey::TopBarPillPickerWidth));
        assert_eq!(sizes.settings, p.metric(MetricsKey::TopBarPillSettingsWidth));
        assert_eq!(sizes.pill_height, p.metric(MetricsKey::TopBarPillHeight));
        assert_eq!(sizes.window_control, p.metric(MetricsKey::WindowControlWidth));
        assert!(sizes.pill_height >= 32.0, "pill hit area must stay ≥32");
        assert_eq!(
            sizes.right_group_width(),
            sizes.picker + sizes.settings + sizes.divider + sizes.gap * 3.0
        );
    }

    #[test]
    fn picker_button_rect_matches_right_group_layout() {
        let mut app = GuiApp::new();
        app.viewport = (1440.0, 900.0);
        let factor = app.ui_scale_factor();
        let p = app.palette();
        let sizes = app.top_bar_action_sizes();
        let (x, y, w, h) = app.picker_button_rect();
        let expected_x =
            1440.0 - windows_controls_width(&app, sizes) - sizes.right_group_width() * factor;
        let expected_y =
            ((p.metric(MetricsKey::TopBarHeight) - sizes.pill_height) * factor * 0.5).max(0.0);
        assert!((x - expected_x).abs() < 0.01, "picker x {x} != {expected_x}");
        assert!((y - expected_y).abs() < 0.01, "picker y {y} != {expected_y}");
        assert!((w - sizes.picker * factor).abs() < 0.01);
        assert!((h - sizes.pill_height * factor).abs() < 0.01);
        // The picker pill sits to the left of the settings pill and divider,
        // not next to the  action on the left side.
        assert!(x + w < 1440.0 - windows_controls_width(&app, sizes) + 0.01);
        assert!(x > sizes.action * factor);
    }

    #[test]
    fn overflow_layout_reserves_only_plus_on_the_left_and_pills_on_the_right() {
        let mut app = app_with_tabs(3);
        let factor = app.ui_scale_factor();
        let sizes = app.top_bar_action_sizes();
        let tab_w = layout::TAB_WIDTH as f32 * factor;
        let left = sizes.action * factor;
        let right = sizes.right_group_width() * factor + windows_controls_width(&app, sizes);
        // Just wide enough for 3 tabs + single left  + right pill group; a
        // second left action would force overflow here.
        let vw = tab_w * 3.0 + left + right + 1.0;
        app.viewport = (vw, 900.0);
        let (visible, hidden, _, _, overflow_x) = app.tab_overflow_metrics();
        assert_eq!(visible.len(), 3);
        assert!(hidden.is_empty());
        assert!((overflow_x - tab_w * 3.0).abs() < 0.01);

        // Narrowing by one tab forces the overflow button right after the
        // visible tabs/settings tab slot.
        app.viewport = (vw - tab_w, 900.0);
        let (visible, hidden, _, _, overflow_x) = app.tab_overflow_metrics();
        assert!(!hidden.is_empty());
        assert_eq!(overflow_x, visible.len() as f32 * tab_w);

        // The settings tab occupies the trailing tab slot before overflow.
        app.settings_ui.tab_open = true;
        let (visible_s, hidden_s, _, _, overflow_x_s) = app.tab_overflow_metrics();
        assert!(!hidden_s.is_empty());
        assert_eq!(overflow_x_s, visible_s.len() as f32 * tab_w + tab_w);
    }
}
