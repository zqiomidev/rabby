//! Shared group/item rows for the highlight and quick-command config panels.
//!
//! Both panels use the same row grammar: identifying information on the left
//! (dot/name or swatch/name), a concise one-line description in the middle,
//! and right-aligned actions (default star, enabled/sleep toggle, edit,
//! delete, etc.). Keeping the builders here avoids duplicated layout code
//! between `highlights.rs` and `commands.rs`.

use super::*;
use gpui::Rgba;

/// One group row (highlight group or command group): selectable row with a
/// leading dot, name, middle description, default-group star and actions.
pub(in crate::gpu_app) struct PanelGroupRow {
    pub row_id: String,
    pub aria_label: String,
    pub selected: bool,
    pub dot: Rgba,
    pub name: String,
    /// Optional inline editor replacing the static name label (inline rename).
    pub name_editor: Option<AnyElement>,
    pub description: String,
    pub first: bool,
    pub is_default: bool,
    pub star_id: String,
    pub default_label: String,
    pub set_default_label: String,
    pub active_color: Rgba,
    pub on_select: Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
    pub on_set_default: Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
    pub actions: Vec<AnyElement>,
}

pub(in crate::gpu_app) fn panel_group_row(
    p: &Palette,
    props: PanelGroupRow,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let PanelGroupRow {
        row_id,
        aria_label,
        selected,
        dot,
        name,
        name_editor,
        description,
        first,
        is_default,
        star_id,
        default_label,
        set_default_label,
        active_color,
        on_select,
        on_set_default,
        actions,
    } = props;
    let dot_size = p.metric_rem(MetricsKey::SpaceSm);
    let mut row = div()
        .id(SharedString::from(row_id.clone()))
        .accessibility_id(row_id)
        .test_support()
        .role(Role::Button)
        .aria_label(aria_label)
        .aria_selected(selected)
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .cursor_pointer()
        .bg(if selected { p.bg_active } else { p.bg_card })
        .hover(|style| style.bg(p.bg_hover))
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
            on_select(this, cx);
            cx.notify();
        }));
    if !first {
        row = row
            .border_t(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle);
    }
    let star_label = if is_default {
        default_label
    } else {
        set_default_label
    };
    let star = row_icon_button_active(
        p,
        SharedString::from(star_id),
        "star",
        star_label,
        false,
        is_default,
        Some(active_color),
        cx,
        move |this, _window, cx| {
            on_set_default(this, cx);
            cx.notify();
        },
    );
    row.child(
        div()
            .w(dot_size)
            .h(dot_size)
            .rounded_full()
            .flex_shrink_0()
            .bg(dot),
    )
    .child(match name_editor {
        Some(editor) => div()
            .flex_shrink_0()
            .w(p.metric_rem(MetricsKey::SelectWidth))
            .child(editor)
            .into_any_element(),
        None => div()
            .flex_shrink_0()
            .max_w(p.metric_rem(MetricsKey::SelectWidth))
            .text_size(p.text_metric(MetricsKey::TextBody))
            .line_height(p.text_metric(MetricsKey::LineHeightBody))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_primary)
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(SharedString::from(name))
            .into_any_element(),
    })
    .child(
        div()
            .flex_1()
            .min_w(rp(0.0))
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .text_color(p.text_muted)
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(SharedString::from(description)),
    )
    .child(star)
    .children(actions)
    .into_any_element()
}

/// Toggle switch placed in the right-hand action area of an item row.
pub(in crate::gpu_app) struct PanelItemToggle {
    pub id: SharedString,
    pub checked: bool,
    pub on_toggle: Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
}

/// One item row (highlight rule or quick command): optional leading marker,
/// name, optional badge, middle description, right-aligned toggle + actions.
pub(in crate::gpu_app) struct PanelItemRow {
    pub row_id: String,
    pub first: bool,
    pub leading: Vec<AnyElement>,
    pub name: String,
    pub name_muted: bool,
    pub badge: Option<AnyElement>,
    pub description: String,
    pub description_mono: bool,
    pub toggle: Option<PanelItemToggle>,
    pub actions: Vec<AnyElement>,
}

pub(in crate::gpu_app) fn panel_item_row(
    p: &Palette,
    props: PanelItemRow,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let PanelItemRow {
        row_id,
        first,
        leading,
        name,
        name_muted,
        badge,
        description,
        description_mono,
        toggle,
        actions,
    } = props;
    let mut description_el = div()
        .flex_1()
        .min_w(rp(0.0))
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .text_color(p.text_muted)
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(SharedString::from(description));
    if description_mono {
        description_el = description_el.font_family(mono_font());
    }
    let mut row = panel_row_container(p, first)
        .id(SharedString::from(row_id))
        .hover(|style| style.bg(p.bg_hover))
        .children(leading)
        .child(
            div()
                .flex_shrink_0()
                .max_w(p.metric_rem(MetricsKey::SelectWidth))
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if name_muted {
                    p.text_muted
                } else {
                    p.text_primary
                })
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(name)),
        )
        .children(badge)
        .child(description_el);
    if let Some(toggle) = toggle {
        let PanelItemToggle {
            id,
            checked,
            on_toggle,
        } = toggle;
        row = row.child(toggle_switch(id, p, checked, cx, move |this, cx| {
            on_toggle(this, cx);
        }));
    }
    row.children(actions).into_any_element()
}
