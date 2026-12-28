//! Shared labeled pill action button (top-bar profile selector / settings).

use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::base::Button as BaseButton;

use super::super::icons::ui_icon_inline;
use super::super::util::{rp, tip, Palette};
use super::super::GuiApp;
use super::border_w;
use super::controls::pointer_click_focus_root;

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
