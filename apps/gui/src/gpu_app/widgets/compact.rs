//! Shared compact inline action button (bottom command-bar actions).

use std::rc::Rc;

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::base::Button as BaseButton;
use gpui_kit::TestSupportExt as _;

use super::super::icons::ui_icon_inline;
use super::super::util::{tip, Palette};
use super::super::GuiApp;
use super::border_w;
use super::controls::pointer_click_focus_root;

/// Compact inline action button (bottom command-bar row: add / manage / send /
/// complete). Height is the ≥32 hit target (`icon_button.size_small`), inline
/// 16px icon + normal-size text, active state uses `bg.active` + accent text.
#[allow(clippy::too_many_arguments)]
pub(in crate::gpu_app) fn compact_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: impl Into<String>,
    icon_name: Option<&'static str>,
    active: bool,
    enabled: bool,
    tooltip: Option<String>,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let label: String = label.into();
    let aria = label.clone();
    let palette = *p;
    let entity = cx.entity();
    let on_click: Rc<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>)> = Rc::new(on_click);
    let click_handler = Rc::clone(&on_click);
    let fg = if !enabled {
        p.text_muted
    } else if active {
        p.accent
    } else {
        p.text_secondary
    };
    let mut el = BaseButton::new(id.clone())
        .disabled(!enabled)
        .accessibility_label(aria)
        .accessibility_id(id)
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .h(p.metric_rem(MetricsKey::IconButtonSizeSmall))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .border(border_w(p))
        .border_color(if active { p.border_strong } else { p.border_default })
        .bg(if active { p.bg_active } else { p.bg_surface })
        .cursor_pointer()
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .text_color(if !enabled {
            p.text_muted
        } else if active {
            p.accent
        } else {
            p.text_primary
        })
        .focus_visible(move |style| style.border_color(palette.focus_ring))
        .hover(move |style| {
            if enabled {
                style.bg(p.bg_hover).border_color(p.border_strong)
            } else {
                style
            }
        })
        .on_click(move |event, window, cx| {
            if !enabled {
                return;
            }
            let handler = Rc::clone(&click_handler);
            entity.update(cx, |this, cx| {
                pointer_click_focus_root(this, event, window, cx);
                handler(this, window, cx);
            });
        });
    if let Some(icon_name) = icon_name {
        el = el.child(ui_icon_inline(icon_name, p, fg));
    }
    el = el.child(SharedString::from(label));
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}

/// Compact inline text toggle (terminal search `Aa` / `ab` / `.*`): ≥32px hit
/// target, active state uses `bg.active` + accent text + strong border, and
/// exposes `aria_selected`, tooltip and a stable accessibility id.
#[allow(clippy::too_many_arguments)]
pub(in crate::gpu_app) fn compact_toggle_button(
    p: &Palette,
    id: impl Into<SharedString>,
    label: impl Into<String>,
    aria_label: impl Into<String>,
    active: bool,
    tooltip: Option<String>,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let label: String = label.into();
    let aria: String = aria_label.into();
    let palette = *p;
    let el = div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(aria)
        .aria_selected(active)
        .flex()
        .items_center()
        .justify_center()
        .h(p.metric_rem(MetricsKey::IconButtonSizeSmall))
        .min_w(p.metric_rem(MetricsKey::IconButtonSizeSmall))
        .px(p.metric_rem(MetricsKey::SpaceXs))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .border(border_w(p))
        .border_color(if active { p.border_strong } else { p.border_default })
        .bg(if active { p.bg_active } else { p.bg_surface })
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .text_color(if active { p.accent } else { p.text_secondary })
        .cursor_pointer()
        .hover(move |style| {
            if active {
                style.bg(palette.bg_active).border_color(palette.border_strong)
            } else {
                style
                    .bg(palette.bg_hover)
                    .border_color(palette.border_strong)
                    .text_color(palette.text_primary)
            }
        })
        .on_click(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
            on_click(this, window, cx);
            cx.notify();
        }))
        .child(SharedString::from(label));
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}
