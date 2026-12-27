//! Flat status-bar segment widget (`docs/12-ui-design.md` §4): shared by the
//! tmux-style session status bar and plugin toolbar "more" entry.

use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, Rgba, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::TestSupportExt as _;

use super::super::icons::ui_icon_inline;
use super::super::util::{mono_font, tip, Palette};
use super::super::GuiApp;

/// Flat status-bar segment: optional inline 16px icon + label, full-height
/// clickable hit area, left divider, hover/active surface and tooltip.
pub(in crate::gpu_app) struct StatusSegment {
    id: SharedString,
    label: String,
    icon: Option<String>,
    color: Option<Rgba>,
    background: Option<Rgba>,
    tooltip: Option<String>,
    aria_label: Option<String>,
    on_click: Option<Box<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static>>,
}

impl StatusSegment {
    pub fn new(id: impl Into<SharedString>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            color: None,
            background: None,
            tooltip: None,
            aria_label: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    /// Shared icon + label color (defaults to `text.secondary`).
    pub fn color(mut self, color: Rgba) -> Self {
        self.color = Some(color);
        self
    }

    pub fn background(mut self, color: Option<Rgba>) -> Self {
        self.background = color;
        self
    }

    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

pub(in crate::gpu_app) fn status_segment(
    p: &Palette,
    segment: StatusSegment,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let StatusSegment {
        id,
        label,
        icon,
        color,
        background,
        tooltip,
        aria_label,
        on_click,
    } = segment;
    let color = color.unwrap_or(p.text_secondary);
    let aria = aria_label.unwrap_or_else(|| label.clone());
    let mut el = div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(aria)
        .flex()
        .items_center()
        .justify_center()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .h_full()
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .flex_shrink_0()
        .border_l(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle)
        .cursor_pointer()
        .font_family(mono_font())
        .hover(|s| s.bg(p.bg_hover));
    if let Some(background) = background {
        el = el.bg(background);
    }
    if let Some(handler) = on_click {
        el = el.on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
            handler(this, window, cx);
        }));
    }
    if let Some(icon) = icon {
        el = el.child(ui_icon_inline(&icon, p, color));
    }
    el = el.child(
        div()
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .text_color(color)
            .child(SharedString::from(label)),
    );
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}
