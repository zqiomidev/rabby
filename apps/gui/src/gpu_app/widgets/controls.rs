//! Shared controls (`docs/12-ui-design.md` §3): inputs, toggles, checkboxes,
//! segmented controls, buttons, icon buttons, badges, key hints and chips.

use std::rc::Rc;

use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, ClickEvent, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Pixels, Rgba, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
};
use gpui_kit::base::input::{InputState, TextareaState};
use gpui_kit::base::{
    Button as BaseButton, Checkbox, CheckboxIndicator, Switch, Toggle, ToggleGroup,
};
use gpui_kit::TestSupportExt as _;

use super::super::icons::{ui_icon, ui_icon_inline, IconTier};
use super::super::util::{mono_font, rp, tip, Palette, REM_BASE_PX};
use super::super::GuiApp;
use super::border_w;

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// Shared single-line input styling. `width: None` fills the parent; `height`
/// and `text_size` use `0.0` as "use the metrics default" (`control.height`,
/// `text.body`). Legacy explicit values (`text_size` in 13px rem units) stay
/// supported until Wave 2 migrates callers to metrics.
pub(in crate::gpu_app) struct InputBoxStyle {
    pub id: Option<SharedString>,
    pub width: Option<f32>,
    pub height: f32,
    /// Legacy font size factor (`1.0` = 13px baseline); `0.0` = `metrics.text.body`.
    pub text_size: f32,
    pub invalid: bool,
    pub accent: bool,
    pub mono: bool,
    /// `false` renders a borderless inline input embedded in a framed bar.
    pub framed: bool,
    /// Optional widget rendered inside the framed control on the right
    /// (e.g. reveal/regenerate icons for token inputs).
    pub end_slot: Option<AnyElement>,
}

impl Default for InputBoxStyle {
    fn default() -> Self {
        Self {
            id: None,
            width: None,
            height: 0.0,
            text_size: 0.0,
            invalid: false,
            accent: false,
            mono: false,
            framed: true,
            end_slot: None,
        }
    }
}

fn resolve_text_style(p: &Palette, text_size: f32) -> Pixels {
    if text_size > 0.0 {
        p.text(text_size * REM_BASE_PX)
    } else {
        p.text_metric(MetricsKey::TextBody)
    }
}

pub(in crate::gpu_app) fn input_box_styled(
    p: &Palette,
    entity: Option<Entity<InputState>>,
    style: InputBoxStyle,
) -> AnyElement {
    let InputBoxStyle {
        id,
        width,
        height,
        text_size,
        invalid,
        accent,
        mono,
        framed,
        end_slot,
    } = style;
    let height = if height > 0.0 {
        height
    } else {
        p.metric(MetricsKey::ControlHeight)
    };
    let mut el = div().flex().items_center().min_w(rp(0.0));
    el = match width {
        Some(width) => el.w(rp(width)),
        None => el.w_full(),
    };
    el = el.h(rp(height));
    if framed {
        el = el
            .px(p.metric_rem(MetricsKey::InputPaddingX))
            .rounded(p.metric_rem(MetricsKey::RadiusSm))
            .bg(p.bg_surface)
            .border(border_w(p))
            .border_color(if invalid {
                p.danger
            } else if accent {
                p.accent
            } else {
                p.border_default
            });
    }
    el = el
        .text_size(resolve_text_style(p, text_size))
        .text_color(p.text_primary);
    if mono {
        el = el.font_family(mono_font());
    }
    let accessibility_id = id.clone().or_else(|| {
        entity.as_ref().map(|input| {
            SharedString::from(format!("input-{}", input.entity_id()))
        })
    });
    let content = div()
        .flex_1()
        .min_w(rp(0.0))
        .overflow_hidden()
        .children(entity.map(|input| super::super::util::input_widget(&input)));
    let mut base = el.child(content);
    if let Some(slot) = end_slot {
        base = base.child(slot);
    }
    match accessibility_id {
        Some(id) => base
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::TextInput)
            .test_support()
            .into_any_element(),
        None => base.into_any_element(),
    }
}

pub(in crate::gpu_app) fn input_box(
    p: &Palette,
    entity: Option<Entity<InputState>>,
    width: f32,
    invalid: bool,
) -> AnyElement {
    input_box_styled(
        p,
        entity,
        InputBoxStyle {
            width: Some(width),
            invalid,
            ..Default::default()
        },
    )
}

/// Multi-line textarea with the same frame/typography as [`input_box_styled`].
pub(in crate::gpu_app) fn textarea_box(
    p: &Palette,
    entity: Option<Entity<TextareaState>>,
    style: InputBoxStyle,
) -> AnyElement {
    let InputBoxStyle {
        id,
        width,
        height,
        text_size,
        invalid,
        accent,
        mono,
        framed,
        end_slot: _,
    } = style;
    let height = if height > 0.0 {
        height
    } else {
        p.metric(MetricsKey::TextareaMinHeight)
    };
    let mut el = div()
        .flex()
        .flex_col()
        .items_start()
        .min_w(rp(0.0));
    el = match width {
        Some(width) => el.w(rp(width)),
        None => el.w_full(),
    };
    el = el.h(rp(height));
    if framed {
        el = el
            .px(p.metric_rem(MetricsKey::InputPaddingX))
            .py(p.metric_rem(MetricsKey::InputPaddingY))
            .rounded(p.metric_rem(MetricsKey::RadiusSm))
            .bg(p.bg_surface)
            .border(border_w(p))
            .border_color(if invalid {
                p.danger
            } else if accent {
                p.accent
            } else {
                p.border_default
            });
    }
    el = el
        .text_size(resolve_text_style(p, text_size))
        .text_color(p.text_primary)
        .overflow_hidden();
    if mono {
        el = el.font_family(mono_font());
    }
    let accessibility_id = id.clone().or_else(|| {
        entity.as_ref().map(|input| {
            SharedString::from(format!("textarea-{}", input.entity_id()))
        })
    });
    let content = div()
        .flex()
        .flex_1()
        .w_full()
        .min_w(rp(0.0))
        .min_h(rp(0.0))
        .items_start()
        .children(entity.map(|input| super::super::util::textarea_widget(&input)));
    match accessibility_id {
        Some(id) => el.id(id.clone()).accessibility_id(id).role(Role::TextInput).test_support().child(content).into_any_element(),
        None => el.child(content).into_any_element(),
    }
}

/// Read-only styled field (select trigger placeholders, masked tokens).
#[allow(dead_code)]
pub(in crate::gpu_app) fn readonly_field(
    p: &Palette,
    value: &str,
    placeholder: &str,
    width: Option<f32>,
    height: f32,
    invalid: bool,
    mono: bool,
) -> AnyElement {
    readonly_field_with_slot(p, value, placeholder, width, height, invalid, mono, None)
}

/// Read-only styled field with an optional trailing widget embedded inside the
/// frame (e.g. the reveal icon button affix of a masked secret field).
#[allow(dead_code)]
pub(in crate::gpu_app) fn readonly_field_with_slot(
    p: &Palette,
    value: &str,
    placeholder: &str,
    width: Option<f32>,
    height: f32,
    invalid: bool,
    mono: bool,
    end_slot: Option<AnyElement>,
) -> AnyElement {
    let height = if height > 0.0 {
        height
    } else {
        p.metric(MetricsKey::ControlHeight)
    };
    let (text, color) = if value.is_empty() {
        (placeholder.to_string(), p.text_muted)
    } else {
        (value.to_string(), p.text_primary)
    };
    let has_slot = end_slot.is_some();
    let mut el = div().flex().items_center().min_w(rp(0.0));
    el = match width {
        Some(width) => el.w(rp(width)),
        None => el.w_full(),
    };
    el = el.h(rp(height));
    el = if has_slot {
        el.pl(p.metric_rem(MetricsKey::InputPaddingX))
            .pr(p.metric_rem(MetricsKey::SpaceXs))
    } else {
        el.px(p.metric_rem(MetricsKey::InputPaddingX))
    };
    el = el
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(p.bg_surface)
        .border(border_w(p))
        .border_color(if invalid { p.danger } else { p.border_default })
        .overflow_hidden();
    if mono {
        el = el.font_family(mono_font());
    }
    el = el.child(
        div()
            .flex_1()
            .min_w(rp(0.0))
            .truncate()
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .text_color(color)
            .child(SharedString::from(text)),
    );
    if let Some(slot) = end_slot {
        el = el.child(slot);
    }
    el.into_any_element()
}

/// Input + optional 13px danger error message below it.
#[allow(dead_code)]
pub(in crate::gpu_app) fn text_input_control(
    p: &Palette,
    entity: Option<Entity<InputState>>,
    width: f32,
    error: Option<String>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .w_full()
        .child(input_box(p, entity, width, error.is_some()))
        .children(error.map(|msg| {
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.danger)
                .child(SharedString::from(msg))
        }))
        .into_any_element()
}

fn search_input_box_inner(
    p: &Palette,
    id: Option<SharedString>,
    entity: Option<Entity<InputState>>,
) -> AnyElement {
    let el = div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::InputGap))
        .w_full()
        .h(p.metric_rem(MetricsKey::ControlHeight))
        .px(p.metric_rem(MetricsKey::InputPaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(p.bg_surface)
        .border(border_w(p))
        .border_color(p.border_default);
    let content = (
        ui_icon_inline("search", p, p.text_secondary),
        div()
            .flex_1()
            .min_w(rp(0.0))
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .text_color(p.text_primary)
            .children(entity.map(|input| super::super::util::input_widget(&input))),
    );
    match id {
        Some(id) => el.id(id.clone()).accessibility_id(id).role(Role::TextInput).test_support().child(content.0).child(content.1).into_any_element(),
        None => el.child(content.0).child(content.1).into_any_element(),
    }
}

pub(in crate::gpu_app) fn search_input_box_with_id(
    p: &Palette,
    id: impl Into<SharedString>,
    entity: Option<Entity<InputState>>,
) -> AnyElement {
    search_input_box_inner(p, Some(id.into()), entity)
}

// ---------------------------------------------------------------------------
// Toggle / Segmented / Buttons / Select
// ---------------------------------------------------------------------------

// Pointer clicks on the old plain control divs bubbled to the root focus
// handle; keyboard activation stays on the control itself. Restoring root
// focus for pointer clicks keeps Esc/global shortcuts routed after dialogs
// close while gpui-base controls remain Tab-focusable and Enter/Space aware.
fn pointer_click_focus_root(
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

pub(in crate::gpu_app) fn toggle_switch(
    id: impl Into<SharedString>,
    p: &Palette,
    checked: bool,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let palette = *p;
    let entity = cx.entity();
    let inset = p.metric_rem(MetricsKey::ToggleInset);
    let knob = div()
        .absolute()
        .top(inset)
        .w(p.metric_rem(MetricsKey::ToggleKnob))
        .h(p.metric_rem(MetricsKey::ToggleKnob))
        .rounded_full()
        .bg(if checked { p.text_inverse } else { p.text_secondary });
    let knob = if checked { knob.right(inset) } else { knob.left(inset) };
    Switch::new(id.clone())
        .checked(checked)
        .accessibility_label(id.clone())
        .accessibility_id(id)
        .aria_selected(checked)
        .relative()
        .flex()
        .items_center()
        .w(p.metric_rem(MetricsKey::ToggleWidth))
        .h(p.metric_rem(MetricsKey::ToggleHeight))
        .flex_shrink_0()
        .rounded_full()
        .bg(if checked { p.accent } else { p.bg_active })
        .border(border_w(p))
        .border_color(if checked { p.accent } else { p.border_default })
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .focus_visible(move |style| style.border_color(palette.focus_ring))
        .on_change(move |_next, event, window, cx| {
            entity.update(cx, |this, cx| {
                pointer_click_focus_root(this, event, window, cx);
                on_toggle(this, cx);
                cx.notify();
            });
        })
        .child(knob)
        .into_any_element()
}

/// Shared checkbox row (used by the SSH password prompt and modal forms).
pub(in crate::gpu_app) fn checkbox(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    checked: bool,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let palette = *p;
    let entity = cx.entity();
    let label_for_aria = label.clone();
    let indicator = CheckboxIndicator::new()
        .checked(checked)
        .flex()
        .items_center()
        .justify_center()
        .w(p.metric_rem(MetricsKey::CheckboxSize))
        .h(p.metric_rem(MetricsKey::CheckboxSize))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(if checked { p.accent } else { p.bg_canvas })
        .border(border_w(p))
        .border_color(if checked { p.accent } else { p.border_strong })
        .child(if checked {
            ui_icon_inline("check", p, p.text_inverse).into_any_element()
        } else {
            div().into_any_element()
        });
    Checkbox::new(id.clone())
        .checked(checked)
        .accessibility_label(label_for_aria)
        .accessibility_id(id)
        .aria_selected(checked)
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::CheckboxGap))
        .h(p.metric_rem(MetricsKey::CheckboxRowHeight))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .border(border_w(p))
        .border_color(p.focus_ring.alpha(0.0))
        .cursor_pointer()
        .focus_visible(move |style| style.border_color(palette.focus_ring))
        .on_change(move |_state, event, window, cx| {
            entity.update(cx, |this, cx| {
                pointer_click_focus_root(this, event, window, cx);
                on_toggle(this, window, cx);
                cx.notify();
            });
        })
        .child(indicator)
        .child(
            div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .text_color(p.text_primary)
                .child(SharedString::from(label)),
        )
        .into_any_element()
}

pub(in crate::gpu_app) fn segmented_control(
    p: &Palette,
    id_prefix: &'static str,
    options: Vec<(String, bool)>,
    cx: &mut Context<GuiApp>,
    on_select: impl Fn(&mut GuiApp, usize, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let ids: Vec<String> = (0..options.len())
        .map(|idx| format!("{id_prefix}-{idx}"))
        .collect();
    segmented_control_with_ids(p, ids, options, cx, on_select)
}

/// Segmented control variant with caller-supplied stable element ids, used
/// when each option needs a semantic id (e.g. the MCP HTTP / stdio client
/// access switch).
pub(in crate::gpu_app) fn segmented_control_with_ids(
    p: &Palette,
    ids: Vec<String>,
    options: Vec<(String, bool)>,
    cx: &mut Context<GuiApp>,
    on_select: impl Fn(&mut GuiApp, usize, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let palette = *p;
    let entity = cx.entity();
    let on_select = Rc::new(on_select);
    let group_id = SharedString::from(format!(
        "{}-group",
        ids.first().cloned().unwrap_or_else(|| "segmented".to_string())
    ));
    let options: Vec<(String, bool)> = options;
    let mut children: Vec<AnyElement> = Vec::new();
    for (idx, (label, selected)) in options.into_iter().enumerate() {
        let cb = Rc::clone(&on_select);
        let entity = entity.clone();
        let element_id = ids
            .get(idx)
            .cloned()
            .unwrap_or_else(|| format!("segmented-option-{idx}"));
        children.push(
            Toggle::new(SharedString::from(element_id.clone()))
                .pressed(selected)
                .accessibility_label(label.clone())
                .accessibility_id(element_id)
                .aria_selected(selected)
                .flex_1()
                .h(p.metric_rem(MetricsKey::ControlHeight))
                .px(p.metric_rem(MetricsKey::ButtonPaddingX))
                .rounded(p.metric_rem(MetricsKey::RadiusMd))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .text_color(if selected { p.text_inverse } else { p.text_secondary })
                .bg(if selected { p.accent } else { p.bg_surface })
                .border(border_w(p))
                .border_color(if selected { p.accent } else { p.border_default })
                .cursor_pointer()
                .hover(move |style| {
                    if selected {
                        style.opacity(0.92)
                    } else {
                        style.bg(p.bg_hover).text_color(p.text_primary)
                    }
                })
                .focus_visible(move |style| style.border_color(palette.focus_ring))
                .on_change(move |_pressed, event, window, cx| {
                    entity.update(cx, |this, cx| {
                        pointer_click_focus_root(this, event, window, cx);
                        cb(this, idx, cx);
                    });
                })
                .child(SharedString::from(label))
                .into_any_element(),
        );
    }
    ToggleGroup::new(group_id)
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .w_full()
        .children(children)
        .into_any_element()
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

/// Labeled pill action button (top-bar profile selector / settings). Fixed
/// width/height come from metrics tokens; the label truncates so both zh-CN
/// and en-US fit. Leading and trailing icons use the inline 16px tier and the
/// hit area height is ≥32.
#[derive(Clone)]
pub(in crate::gpu_app) struct PillButtonOptions {
    pub icon: &'static str,
    pub trailing_icon: Option<&'static str>,
    pub width: f32,
    pub height: f32,
    pub active: bool,
    pub tooltip: Option<String>,
    pub aria_label: Option<String>,
    pub expanded: Option<bool>,
}

pub(in crate::gpu_app) fn pill_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    opts: PillButtonOptions,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let PillButtonOptions {
        icon,
        trailing_icon,
        width,
        height,
        active,
        tooltip,
        aria_label,
        expanded,
    } = opts;
    let id: SharedString = id.into();
    let aria = aria_label.unwrap_or_else(|| label.clone());
    let palette = *p;
    let entity = cx.entity();
    let icon_color = if active { p.text_primary } else { p.text_secondary };
    let mut el = BaseButton::new(id.clone())
        .accessibility_label(aria)
        .accessibility_id(id)
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w(rp(width))
        .h(rp(height))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusFull))
        .bg(if active { p.bg_active } else { p.bg_surface })
        .border(border_w(p))
        .border_color(if active { p.border_default } else { p.border_subtle })
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active { p.text_primary } else { p.text_secondary })
        .cursor_pointer()
        .focus_visible(move |style| style.border_color(palette.focus_ring));
    if let Some(expanded) = expanded {
        el = el.aria_expanded(expanded);
    }
    el = el.hover(move |style| {
        if active {
            style.bg(p.bg_active).border_color(p.border_default)
        } else {
            style
                .bg(p.bg_hover)
                .border_color(p.border_default)
                .text_color(p.text_primary)
        }
    });
    el = el.on_click(move |event, window, cx| {
        entity.update(cx, |this, cx| {
            pointer_click_focus_root(this, event, window, cx);
            on_click(this, window, cx);
        });
    });
    el = el.child(ui_icon_inline(icon, p, icon_color));
    el = el.child(
        div()
            .flex_1()
            .min_w(rp(0.0))
            .truncate()
            .child(SharedString::from(label)),
    );
    if let Some(trailing) = trailing_icon {
        el = el.child(ui_icon_inline(trailing, p, icon_color));
    }
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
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
