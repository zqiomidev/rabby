//! Shared buttons and badges (`docs/12-ui-design.md` §3): buttons, icon
//! buttons, badges, key hints, chips and row action buttons.

use std::rc::Rc;

use rabby_theme::MetricsKey;
use gpui::{
    div, relative, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Rgba, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
};
use gpui_kit::base::Button as BaseButton;

use super::super::icons::{ui_icon, ui_icon_inline, IconTier};
use super::super::util::{mono_font, rp, tip, Palette};
use super::super::GuiApp;
use super::border_w;

// Pointer clicks on the old plain control divs bubbled to the root focus
// handle; keyboard activation stays on the control itself. Restoring root
// focus for pointer clicks keeps Esc/global shortcuts routed after dialogs
// close while gpui-base controls remain Tab-focusable and Enter/Space aware.
pub(super) fn pointer_click_focus_root(
    app: &mut GuiApp,
    event: &ClickEvent,
    window: &mut Window,
    cx: &mut Context<GuiApp>,
) {
    if matches!(event, ClickEvent::Mouse(_)) {
        if let Some(handle) = app.root_focus.clone() {
            window.focus(&handle, cx);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::gpu_app) enum ButtonVariant {
    Primary,
    Secondary,
    Danger,
}

#[derive(Clone)]
pub(in crate::gpu_app) struct ButtonOptions {
    pub variant: ButtonVariant,
    pub icon: Option<&'static str>,
    pub trailing_icon: Option<&'static str>,
    pub enabled: bool,
    pub tooltip: Option<String>,
    pub expanded: Option<bool>,
    /// Overlay trigger: toggle on left mouse-down and keyboard activation;
    /// mouse-up clicks are ignored so one press toggles exactly once and an
    /// occluding backdrop close cannot be followed by a ghost reopen.
    pub toggle_on_press: bool,
}

impl Default for ButtonOptions {
    fn default() -> Self {
        Self {
            variant: ButtonVariant::Secondary,
            icon: None,
            trailing_icon: None,
            enabled: true,
            tooltip: None,
            expanded: None,
            toggle_on_press: false,
        }
    }
}

/// Base button widget shared by settings pages, connection modals, dialogs
/// and empty states. Height/padding/radius/typography and icons all come from
/// metrics tokens.
pub(in crate::gpu_app) fn button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    opts: ButtonOptions,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let ButtonOptions {
        variant,
        icon: icon_name,
        trailing_icon,
        enabled,
        tooltip,
        expanded,
        toggle_on_press,
    } = opts;
    let (bg, border, fg, icon_fg, weight) = match variant {
        ButtonVariant::Primary => (
            p.accent,
            p.accent,
            p.text_inverse,
            p.text_inverse,
            FontWeight::MEDIUM,
        ),
        ButtonVariant::Secondary => (
            p.bg_surface,
            p.border_default,
            p.text_primary,
            p.text_secondary,
            FontWeight::NORMAL,
        ),
        ButtonVariant::Danger => (
            p.danger,
            p.danger,
            p.text_inverse,
            p.text_inverse,
            FontWeight::MEDIUM,
        ),
    };
    let label_for_aria = label.clone();
    let id: SharedString = id.into();
    let palette = *p;
    let entity = cx.entity();
    let press_entity = entity.clone();
    let on_click: Rc<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>)> = Rc::new(on_click);
    let click_handler = Rc::clone(&on_click);
    let press_handler = Rc::clone(&on_click);
    let mut el = BaseButton::new(id.clone())
        .disabled(!enabled)
        .accessibility_label(label_for_aria)
        .accessibility_id(id)
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .h(p.metric_rem(MetricsKey::ControlHeight))
        .px(p.metric_rem(MetricsKey::ButtonPaddingX))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .bg(if enabled { bg } else { p.bg_active })
        .border(border_w(p))
        .border_color(if enabled { border } else { p.border_subtle })
        .text_size(p.text_metric(MetricsKey::TextBody))
        .line_height(p.text_metric(MetricsKey::LineHeightBody))
        .font_weight(weight)
        .text_color(if enabled { fg } else { p.text_muted })
        .cursor_pointer()
        .focus_visible(move |style| style.border_color(palette.focus_ring));
    if let Some(expanded) = expanded {
        el = el.aria_expanded(expanded);
    }
    if variant == ButtonVariant::Secondary {
        el = el.hover(move |style| {
            if enabled {
                style.bg(p.bg_hover).border_color(p.border_strong)
            } else {
                style
            }
        });
    } else {
        el = el.hover(move |style| {
            if enabled {
                style.opacity(0.92)
            } else {
                style
            }
        });
    }
    el = el.on_click(move |event, window, cx| {
        if !enabled || (toggle_on_press && matches!(event, ClickEvent::Mouse(_))) {
            return;
        }
        let handler = Rc::clone(&click_handler);
        entity.update(cx, |this, cx| {
            pointer_click_focus_root(this, event, window, cx);
            handler(this, window, cx);
        });
    });
    if toggle_on_press {
        el = el.on_mouse_down(MouseButton::Left, move |_event, window, cx| {
            if !enabled {
                return;
            }
            let handler = Rc::clone(&press_handler);
            press_entity.update(cx, |this, cx| {
                if let Some(handle) = this.root_focus.clone() {
                    window.focus(&handle, cx);
                }
                handler(this, window, cx);
            });
        });
    }
    if let Some(icon_name) = icon_name {
        el = el.child(ui_icon_inline(
            icon_name,
            p,
            if enabled { icon_fg } else { p.text_muted },
        ));
    }
    el = el.child(SharedString::from(label));
    if let Some(trailing) = trailing_icon {
        el = el.child(ui_icon_inline(
            trailing,
            p,
            if enabled { icon_fg } else { p.text_muted },
        ));
    }
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}

pub(in crate::gpu_app) fn primary_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    icon_name: Option<&'static str>,
    enabled: bool,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    button(
        p,
        id,
        label,
        ButtonOptions {
            variant: ButtonVariant::Primary,
            icon: icon_name,
            enabled,
            ..Default::default()
        },
        cx,
        on_click,
    )
}

pub(in crate::gpu_app) fn secondary_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    icon_name: Option<&'static str>,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    button(
        p,
        id,
        label,
        ButtonOptions {
            variant: ButtonVariant::Secondary,
            icon: icon_name,
            ..Default::default()
        },
        cx,
        on_click,
    )
}

pub(in crate::gpu_app) fn danger_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    button(
        p,
        id,
        label,
        ButtonOptions {
            variant: ButtonVariant::Danger,
            ..Default::default()
        },
        cx,
        on_click,
    )
}

/// Shared icon-only button (top-bar actions, window controls, row actions,
/// input affixes, search overlays). Optional tooltip / group-hover reveal /
/// outline states.
///
/// - `width`/`height` of `0.0` (default) resolve to `metrics.icon_button.size`
///   (36, also the 36px input affix height); hit areas are clamped to at least
///   `metrics.icon_button.size_small` (32) so inline 16 icons keep an
///   accessible click target.
/// - `icon_tier` chooses the icon token: [`IconTier::Inline`] (default, 16px
///   `metrics.icon.size.inline`) for button/row/affix icons, or
///   [`IconTier::Nav`] (24px `metrics.icon.size.nav`) for standalone primary
///   actions. Use [`IconButtonOptions::tier`] to switch tiers without writing
///   sizes at call sites.
/// - The rendered icon always follows `icon_tier`.
#[derive(Clone)]
pub(in crate::gpu_app) struct IconButtonOptions {
    /// `0.0` = `metrics.icon_button.size`.
    pub width: f32,
    /// `0.0` = `metrics.icon_button.size`.
    pub height: f32,
    /// Icon size tier (`Inline` default = 16px; `Nav` = 24px for standalone
    /// primary actions).
    pub icon_tier: IconTier,
    pub tooltip: Option<String>,
    pub aria_label: Option<String>,
    pub active: bool,
    /// Optional icon tint used while `active` is true (defaults to
    /// `text.primary`).
    pub active_color: Option<Rgba>,
    pub close_hover: bool,
    pub outlined: bool,
    pub disabled: bool,
    /// Reveal only while hovering the named `group(...)` container.
    pub group_hover: Option<&'static str>,
    pub window_control_area: Option<WindowControlArea>,
    /// Overlay trigger: toggle on left mouse-down and keyboard activation;
    /// mouse-up clicks are ignored (single toggle per press, no ghost reopen).
    pub toggle_on_press: bool,
}

impl Default for IconButtonOptions {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            icon_tier: IconTier::Inline,
            tooltip: None,
            aria_label: None,
            active: false,
            active_color: None,
            close_hover: false,
            outlined: false,
            disabled: false,
            group_hover: None,
            window_control_area: None,
            toggle_on_press: false,
        }
    }
}

impl IconButtonOptions {
    /// Select the icon size tier (`Inline` 16px or `Nav` 24px).
    #[allow(dead_code)]
    pub fn tier(mut self, tier: IconTier) -> Self {
        self.icon_tier = tier;
        self
    }
}

pub(in crate::gpu_app) fn icon_button(
    p: &Palette,
    id: impl Into<SharedString>,
    icon_name: &'static str,
    opts: IconButtonOptions,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let IconButtonOptions {
        width,
        height,
        icon_tier,
        tooltip,
        aria_label,
        active,
        active_color,
        close_hover,
        outlined,
        disabled,
        group_hover,
        window_control_area,
        toggle_on_press,
    } = opts;
    let min_hit = p.metric(MetricsKey::IconButtonSizeSmall);
    let width = if width > 0.0 { width } else { p.metric(MetricsKey::IconButtonSize) }.max(min_hit);
    let height = if height > 0.0 { height } else { p.metric(MetricsKey::IconButtonSize) }.max(min_hit);
    let id: SharedString = id.into();
    let aria = aria_label.unwrap_or_else(|| id.to_string());
    let icon_color = if disabled {
        p.text_muted
    } else if active {
        active_color.unwrap_or(p.text_primary)
    } else {
        p.text_secondary
    };
    let hover_bg = if close_hover { p.danger } else { p.bg_hover };
    let palette = *p;
    let entity = cx.entity();
    let press_entity = entity.clone();
    let on_click: Rc<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>)> = Rc::new(on_click);
    let click_handler = Rc::clone(&on_click);
    let press_handler = Rc::clone(&on_click);
    let mut el = BaseButton::new(id.clone())
        .disabled(disabled)
        .accessibility_label(aria)
        .accessibility_id(id)
        .w(rp(width))
        .h(rp(height))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .border(border_w(p))
        .border_color(if outlined {
            p.border_default
        } else {
            p.focus_ring.alpha(0.0)
        })
        .focus_visible(move |style| style.border_color(palette.focus_ring))
        .cursor_pointer();
    if outlined {
        el = el.bg(p.bg_surface);
    } else if active {
        el = el.bg(p.bg_active);
    }
    if let Some(group) = group_hover {
        el = el
            .opacity(0.0)
            .group_hover(group, |style| style.opacity(1.0));
    }
    if disabled {
        el = el.opacity(0.5);
    }
    el = el.hover(move |style| style.bg(hover_bg));
    if let Some(area) = window_control_area {
        // OS caption buttons are resolved through the window-control hitbox;
        // no GPUI click listener is attached (matches native caption behavior).
        el = el
            .focusable(false)
            .tab_stop(false)
            .window_control_area(area);
    } else {
        el = el.on_click(move |event, window, cx| {
            if disabled || (toggle_on_press && matches!(event, ClickEvent::Mouse(_))) {
                return;
            }
            let handler = Rc::clone(&click_handler);
            entity.update(cx, |this, cx| {
                pointer_click_focus_root(this, event, window, cx);
                handler(this, window, cx);
            });
        });
        if toggle_on_press {
            el = el.on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                if disabled {
                    return;
                }
                let handler = Rc::clone(&press_handler);
                press_entity.update(cx, |this, cx| {
                    if let Some(handle) = this.root_focus.clone() {
                        window.focus(&handle, cx);
                    }
                    handler(this, window, cx);
                });
            });
        }
    }
    el = el.child(ui_icon(icon_name, icon_tier, p, icon_color));
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}

/// Compact status badge (SSH / Serial / Telnet labels).
pub(in crate::gpu_app) fn badge(label: impl Into<String>, bg: Rgba, fg: Rgba, p: &Palette) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(p.metric_rem(MetricsKey::BadgeHeight))
        .px(p.metric_rem(MetricsKey::BadgePaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(bg)
        .text_size(p.text_metric(MetricsKey::BadgeFontSize))
        .line_height(p.text_metric(MetricsKey::LineHeightSmall))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .flex_shrink_0()
        .child(SharedString::from(label.into()))
        .into_any_element()
}

/// Shared thin determinate progress bar (`metrics.progress.height` track,
/// `radius.full`, `bg.active` track + `accent.primary` fill). `fraction` is
/// clamped to `0.0..=1.0`; callers pair it with a textual percentage so the
/// progress is readable without relying on color alone.
pub(in crate::gpu_app) fn progress_bar(p: &Palette, id: &'static str, fraction: f32) -> AnyElement {
    progress_bar_with_id(p, id, fraction)
}

/// Shared progress bar with a caller-supplied unique element id (lists render
/// one bar per transfer row while reusing [`progress_bar`]'s styling).
pub(in crate::gpu_app) fn progress_bar_with_id(
    p: &Palette,
    id: impl Into<SharedString>,
    fraction: f32,
) -> AnyElement {
    let fraction = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
    div()
        .id(id.into())
        .w_full()
        .h(p.metric_rem(MetricsKey::ProgressHeight))
        .rounded(p.metric_rem(MetricsKey::RadiusFull))
        .bg(p.bg_active)
        .overflow_hidden()
        .child(
            div()
                .h(p.metric_rem(MetricsKey::ProgressHeight))
                .w(relative(fraction))
                .rounded(p.metric_rem(MetricsKey::RadiusFull))
                .bg(p.accent),
        )
        .into_any_element()
}

/// Tabby-style key hint badge (`BACKSPACE`, `ENTER →`) used by the picker and
/// baud dialogs.
pub(in crate::gpu_app) fn key_badge(
    p: &Palette,
    label: impl Into<String>,
    icon_name: Option<&'static str>,
) -> AnyElement {
    let mut el = div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::KeyBadgeGap))
        .flex_shrink_0()
        .px(p.metric_rem(MetricsKey::KeyBadgePaddingX))
        .h(p.metric_rem(MetricsKey::KeyBadgeHeight))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(p.bg_canvas)
        .text_size(p.text_metric(MetricsKey::KeyBadgeFontSize))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_primary)
        .child(SharedString::from(label.into()));
    if let Some(icon_name) = icon_name {
        el = el.child(ui_icon_inline(icon_name, p, p.text_primary));
    }
    el.into_any_element()
}

/// Compact quick-command chip (bottom command bar). Active chips use the accent
/// border/active surface; hover brightens the surface; optional right-click
/// handler powers edit-on-right-click. Sizes come from `metrics.chip.*`.
pub(in crate::gpu_app) fn chip(
    p: &Palette,
    id: impl Into<SharedString>,
    label: impl Into<String>,
    active: bool,
    tooltip: Option<String>,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
    on_right_click: Option<Box<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static>>,
) -> AnyElement {
    let id: SharedString = id.into();
    let label: String = label.into();
    let mut el = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .h(p.metric_rem(MetricsKey::ChipHeight))
        .px(p.metric_rem(MetricsKey::ChipPaddingX))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .border(border_w(p))
        .border_color(if active { p.accent } else { p.border_default })
        .bg(if active { p.bg_active } else { p.bg_elevated })
        .cursor_pointer()
        .font_family(mono_font())
        .text_size(p.text_metric(MetricsKey::ChipFontSize))
        .text_color(if active { p.accent } else { p.text_primary })
        .hover(|s| {
            s.bg(p.bg_hover)
                .border_color(p.border_strong)
                .text_color(p.text_primary)
        })
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            on_click(this, window, cx);
        }));
    if let Some(handler) = on_right_click {
        el = el.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                handler(this, window, cx);
            }),
        );
    }
    el = el.child(SharedString::from(label));
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}

/// Compact list-row action icon button: inline 16px icon inside a ≥32×32 hit
/// area (`metrics.list.action_size`), tooltip + aria label, optional danger
/// hover. Shared by settings panels, connection rows and hotkey chips.
pub(in crate::gpu_app) fn row_icon_button(
    p: &Palette,
    id: impl Into<SharedString>,
    icon_name: &'static str,
    label: impl Into<String>,
    danger: bool,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    row_icon_button_active(p, id, icon_name, label, danger, false, None, cx, on_click)
}

/// Like [`row_icon_button`] with an explicit active/toggled visual state
/// (e.g. the default-group star). Active rows use `bg.active` and the optional
/// `active_color` icon tint.
#[allow(clippy::too_many_arguments)]
pub(in crate::gpu_app) fn row_icon_button_active(
    p: &Palette,
    id: impl Into<SharedString>,
    icon_name: &'static str,
    label: impl Into<String>,
    danger: bool,
    active: bool,
    active_color: Option<Rgba>,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let label = label.into();
    let size = p.metric(MetricsKey::ListActionSize);
    icon_button(
        p,
        id,
        icon_name,
        IconButtonOptions {
            width: size,
            height: size,
            tooltip: Some(label.clone()),
            aria_label: Some(label),
            active,
            active_color,
            close_hover: danger,
            ..Default::default()
        },
        cx,
        on_click,
    )
}
