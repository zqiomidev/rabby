//! Shared link/info cards (`docs/12-ui-design.md` §2/§4).

use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::base::Button;

use super::super::icons::{ui_icon_nav};
use super::super::util::{rp, Palette};
use super::super::GuiApp;
use super::border_w;
use super::layout::focus_ring_shadow;

// ---------------------------------------------------------------------------
// Cards / links / status
// ---------------------------------------------------------------------------

#[allow(dead_code)]
pub(in crate::gpu_app) fn link_card(
    p: &Palette,
    id: &'static str,
    icon_name: &'static str,
    title: String,
    description: String,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let entity = cx.weak_entity();
    Button::new(SharedString::from(id))
        .accessibility_id(id)
        .accessibility_label(title.clone())
        .justify_start()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::LinkCardGap))
        .w_full()
        .h(p.metric_rem(MetricsKey::LinkCardHeight))
        .px(p.metric_rem(MetricsKey::LinkCardPaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .cursor_pointer()
        .hover(move |style| style.bg(p.bg_hover))
        .focus_visible(move |style| style.shadow(vec![focus_ring_shadow(p)]))
        .on_click(move |_event, _window, cx| {
            let _ = entity.update(cx, |this, cx| on_click(this, cx));
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(p.metric_rem(MetricsKey::IconSizeNav))
                .child(ui_icon_nav(icon_name, p, p.text_secondary)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceXxs))
                .flex_1()
                .min_w(rp(0.0))
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextBody))
                        .line_height(p.text_metric(MetricsKey::LineHeightBody))
                        .text_color(p.text_primary)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(description)),
                ),
        )
        .into_any_element()
}

pub(in crate::gpu_app) fn info_card(
    p: &Palette,
    icon_name: &'static str,
    title: String,
    description: String,
    action: Option<AnyElement>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(p.metric_rem(MetricsKey::EmptyStateGap))
        .w_full()
        .py(p.metric_rem(MetricsKey::EmptyStatePaddingY))
        .px(p.metric_rem(MetricsKey::EmptyStatePaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusLg))
        .bg(p.bg_card)
        .border(border_w(p))
        .border_color(p.border_subtle)
        .child(ui_icon_nav(icon_name, p, p.text_secondary))
        .child(
            div()
                .text_size(p.text_metric(MetricsKey::TextHeading))
                .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .max_w(p.metric_rem(MetricsKey::EmptyStateMaxWidth))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.text_muted)
                .child(SharedString::from(description)),
        )
        .children(action.map(|el| {
            div()
                .mt(p.metric_rem(MetricsKey::SpaceXs))
                .child(el)
        }))
        .into_any_element()
}
