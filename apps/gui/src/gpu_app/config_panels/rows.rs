//! Shared group/item rows and tables for the highlight, quick-command and
//! trigger config panels.
//!
//! All three feature pages use the same row grammar: identifying information
//! on the left, a one-line description/preview in the middle, right-aligned
//! toggle and actions. The table primitives here keep column widths, headers,
//! truncation and action alignment consistent across pages while reusing the
//! tokenized metrics from `Palette`.

use super::*;
use gpui::Rgba;

/// One group row (highlight scheme or command group): selectable row with a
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

/// Column definition shared by item tables (highlight rules, quick commands,
/// trigger rules). Fixed columns use metric tokens and flexible content
/// columns shrink with ellipsis so long patterns never squeeze toggles/actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gpu_app) enum PanelTableColumn {
    /// Leading preview / warning icon area.
    Leading,
    /// Fixed-width item name.
    Name,
    /// Flexible content column (one-line ellipsis).
    Content,
    /// Right-aligned enable/sleep switch.
    Toggle,
    /// Right-aligned action buttons (`n` buttons at `list.action_size`).
    Actions(usize),
}

impl PanelTableColumn {
    fn fixed_width(self, p: &Palette) -> Option<gpui::Rems> {
        match self {
            Self::Leading => Some(rp(
                p.metric(MetricsKey::ListActionSize)
                    + p.metric(MetricsKey::IconSizeInline)
                    + p.metric(MetricsKey::SpaceSm),
            )),
            Self::Name => Some(p.metric_rem(MetricsKey::ControlWidthNumeric)),
            Self::Content => None,
            Self::Toggle => Some(p.metric_rem(MetricsKey::ToggleWidth)),
            Self::Actions(count) => {
                let count = count.max(1) as f32;
                Some(rp(
                    p.metric(MetricsKey::ListActionSize) * count
                        + p.metric(MetricsKey::SpaceXxs) * (count - 1.0),
                ))
            }
        }
    }

    fn justify_end(self) -> bool {
        matches!(self, Self::Toggle | Self::Actions(_))
    }

    fn is_text(self) -> bool {
        matches!(self, Self::Leading | Self::Name | Self::Content)
    }
}

fn panel_table_cell(p: &Palette, column: PanelTableColumn, child: AnyElement) -> gpui::Div {
    let mut cell = div().flex().items_center().min_w(rp(0.0));
    match column.fixed_width(p) {
        Some(width) => cell = cell.w(width).flex_shrink_0(),
        None => cell = cell.flex_1(),
    }
    if column.justify_end() {
        cell = cell.justify_end();
    }
    if column.is_text() {
        cell = cell.overflow_hidden();
    }
    cell.child(child)
}

/// Shared table header row placed inside a [`list_card`]. Column widths match
/// [`panel_table_row`] exactly for every module.
pub(in crate::gpu_app) fn panel_table_header(
    p: &Palette,
    columns: &[PanelTableColumn],
    labels: &[String],
) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .h(p.metric_rem(MetricsKey::ListGroupHeight))
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .bg(p.bg_active)
        .border_b(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_default)
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_secondary);
    for (column, label) in columns.iter().zip(labels.iter()) {
        row = row.child(panel_table_cell(
            p,
            *column,
            div()
                .min_w(rp(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(label.clone()))
                .into_any_element(),
        ));
    }
    row.into_any_element()
}

/// Shared item table row: wraps caller-provided cells in the matching column
/// layout, applies hover/row chrome and keeps long text truncated.
pub(in crate::gpu_app) fn panel_table_row(
    p: &Palette,
    row_id: impl Into<SharedString>,
    first: bool,
    columns: &[PanelTableColumn],
    cells: Vec<AnyElement>,
) -> AnyElement {
    let row_id: SharedString = row_id.into();
    let mut row = panel_row_container(p, first)
        .id(row_id)
        .hover(|style| style.bg(p.bg_hover));
    for (column, cell) in columns.iter().zip(cells.into_iter()) {
        row = row.child(panel_table_cell(p, *column, cell));
    }
    row.into_any_element()
}

/// One-line table text cell with ellipsis. `primary` uses body size/medium
/// weight/primary color (name column); otherwise description size/secondary or
/// muted color (content columns).
pub(in crate::gpu_app) fn panel_table_text(
    p: &Palette,
    id: impl Into<SharedString>,
    text: impl Into<String>,
    tooltip: impl Into<String>,
    mono: bool,
    muted: bool,
    primary: bool,
) -> AnyElement {
    let text = text.into();
    let tooltip = tooltip.into();
    let mut el = div()
        .id(id.into())
        .flex_1()
        .min_w(rp(0.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis();
    if primary {
        el = el
            .text_size(p.text_metric(MetricsKey::TextBody))
            .line_height(p.text_metric(MetricsKey::LineHeightBody))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if muted { p.text_muted } else { p.text_primary });
    } else {
        el = el
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .text_color(if muted { p.text_muted } else { p.text_secondary });
    }
    if mono {
        el = el.font_family(mono_font());
    }
    let el = el.child(SharedString::from(text));
    if tooltip.is_empty() {
        el.into_any_element()
    } else {
        tip_wrap(el, tooltip, p).into_any_element()
    }
}

/// Right-aligned action button group used in the `Actions` column.
pub(in crate::gpu_app) fn panel_table_actions(
    p: &Palette,
    actions: Vec<AnyElement>,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .children(actions)
        .into_any_element()
}
