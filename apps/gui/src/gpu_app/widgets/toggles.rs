//! Shared toggles (`docs/12-ui-design.md` §3): switch, checkbox and segmented
//! controls.

use std::rc::Rc;

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::base::{Checkbox, CheckboxIndicator, Switch, Toggle, ToggleGroup};

use super::super::icons::ui_icon_inline;
use super::super::util::Palette;
use super::super::GuiApp;
use super::border_w;
use super::controls::pointer_click_focus_root;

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
