//! Page/section layout primitives (`docs/12-ui-design.md` §2): centered
//! `PageShell`, grouped `section_card`, `section_header_row`, `list_card`,
//! `FormRow`, `TabStrip` and modal field wrappers.

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::base::{Tab, Tabs};

use super::super::util::{rp, Palette};
use super::super::GuiApp;

/// Shared 1px/configured border width in rem.
pub(in crate::gpu_app) fn border_w(p: &Palette) -> gpui::Rems {
    p.metric_rem(MetricsKey::BorderWidth)
}

// ---------------------------------------------------------------------------
// Page shell (scheme A centered content column)
// ---------------------------------------------------------------------------

/// Centered page column (`docs/12-ui-design.md` §2.2): horizontal centering,
/// max width `metrics.content.max_width`, unified scroll container and
/// page title/optional one-line description. Settings pages and full-page
/// views compose their sections inside it.
#[allow(dead_code)]
pub(in crate::gpu_app) struct PageShell {
    title: String,
    description: Option<String>,
    actions: Vec<AnyElement>,
    pinned: Vec<AnyElement>,
    children: Vec<AnyElement>,
}

#[allow(dead_code)]
impl PageShell {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: None,
            actions: Vec::new(),
            pinned: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Optional single-line muted description below the page title.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.trim().is_empty() {
            self.description = Some(text);
        }
        self
    }

    /// Optional right-aligned action rendered on the page-title row (e.g. the
    /// Plugins page "plugin directory" button).
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Child fixed above the scroll area (title/pinned region never scrolls
    /// with the remaining children). Non-empty pinned content splits the
    /// shell into a fixed top column and an independently scrolling body.
    pub fn pinned(mut self, child: impl IntoElement) -> Self {
        self.pinned.push(child.into_any_element());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = AnyElement>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn render(self, p: &Palette) -> AnyElement {
        let title_row = if self.actions.is_empty() {
            page_title(&self.title, p)
        } else {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(p.metric_rem(MetricsKey::SpaceLg))
                .w_full()
                .mb(p.metric_rem(MetricsKey::SpaceLg))
                .child(
                    div()
                        .flex_1()
                        .min_w(rp(0.0))
                        .text_size(p.text_metric(MetricsKey::TextTitle))
                        .line_height(p.text_metric(MetricsKey::LineHeightTitle))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(self.title)),
                )
                .children(self.actions)
        };
        if self.pinned.is_empty() {
            let column = shell_intro(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(p.metric_rem(MetricsKey::ContentMaxWidth)),
                title_row,
                self.description,
                p,
            )
            .children(self.children);
            // Outer scroll container with symmetric `space.xl` padding; the
            // inner column is full width up to `content.max_width` and centered.
            return div()
                .id("page-shell-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .w_full()
                .h_full()
                .overflow_y_scroll()
                .items_center()
                .px(p.metric_rem(MetricsKey::SpaceXl))
                .pt(p.metric_rem(MetricsKey::SpaceXl))
                .pb(p.metric_rem(MetricsKey::SpaceXl))
                .child(column)
                .into_any_element();
        }
        // Pinned shell: the title/description/pinned region keeps its natural
        // height (`flex_shrink_0`) so it is never squished when the window is
        // short; only the remaining children scroll, with `min_h(0)` allowing
        // the flex child to shrink to the available height.
        let fixed = shell_intro(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(p.metric_rem(MetricsKey::ContentMaxWidth)),
            title_row,
            self.description,
            p,
        )
        .children(self.pinned);
        let column = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(p.metric_rem(MetricsKey::ContentMaxWidth))
            .children(self.children);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .h_full()
            .min_h(rp(0.0))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_shrink_0()
                    .w_full()
                    .px(p.metric_rem(MetricsKey::SpaceXl))
                    .pt(p.metric_rem(MetricsKey::SpaceXl))
                    .child(fixed),
            )
            .child(
                div()
                    .id("page-shell-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .min_h(rp(0.0))
                    .overflow_y_scroll()
                    .items_center()
                    .px(p.metric_rem(MetricsKey::SpaceXl))
                    .pb(p.metric_rem(MetricsKey::SpaceXl))
                    .child(column),
            )
            .into_any_element()
    }
}

fn shell_intro(
    column: Div,
    title_row: Div,
    description: Option<String>,
    p: &Palette,
) -> Div {
    let mut column = column.child(title_row);
    if let Some(description) = description {
        column = column.child(
            div()
                .mb(p.metric_rem(MetricsKey::SpaceLg))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.text_muted)
                .child(SharedString::from(description)),
        );
    }
    column
}

// ---------------------------------------------------------------------------
// Page / section headers
// ---------------------------------------------------------------------------

pub(in crate::gpu_app) fn page_title(text: &str, p: &Palette) -> Div {
    div()
        .mb(p.metric_rem(MetricsKey::SpaceLg))
        .text_size(p.text_metric(MetricsKey::TextTitle))
        .line_height(p.text_metric(MetricsKey::LineHeightTitle))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_primary)
        .child(SharedString::from(text.to_string()))
}

/// Field label used above vertical modal fields and small control groups.
pub(in crate::gpu_app) fn field_label(text: impl Into<String>, p: &Palette) -> Div {
    div()
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_primary)
        .child(SharedString::from(text.into()))
}

// ---------------------------------------------------------------------------
// Scheme A grouped card
// ---------------------------------------------------------------------------

/// Scheme A grouped card: optional section title outside above (`text.body`
/// semibold, `space.sm` below), rounded `bg.card` container with
/// `border.subtle` border, `metrics.card.padding_x/y` padding and thin
/// `border.subtle` dividers between rows. Each row is typically a
/// [`FormRow::render`] element; arbitrary children are supported too.
///
/// The returned group includes `metrics.card.gap` bottom margin so cards stack
/// with consistent spacing. Rows passed as `Vec<AnyElement>` keep their own
/// internal layout; dividers are inserted between consecutive rows.
#[allow(dead_code)]
pub(in crate::gpu_app) fn section_card(p: &Palette, title: Option<&str>, rows: Vec<AnyElement>) -> AnyElement {
    let mut card = div()
        .flex()
        .flex_col()
        .w_full()
        .px(p.metric_rem(MetricsKey::CardPaddingX))
        .py(p.metric_rem(MetricsKey::CardPaddingY))
        .rounded(p.metric_rem(MetricsKey::RadiusLg))
        .bg(p.bg_card)
        .border(border_w(p))
        .border_color(p.border_subtle);
    for (index, row) in rows.into_iter().enumerate() {
        if index == 0 {
            card = card.child(row);
        } else {
            card = card.child(
                div()
                    .w_full()
                    .border_t(border_w(p))
                    .border_color(p.border_subtle)
                    .child(row),
            );
        }
    }
    let mut group = div()
        .flex()
        .flex_col()
        .w_full()
        .mb(p.metric_rem(MetricsKey::CardGap));
    if let Some(title) = title {
        if !title.trim().is_empty() {
            group = group.child(
                div()
                    .mb(p.metric_rem(MetricsKey::SpaceSm))
                    .px(p.metric_rem(MetricsKey::SpaceXxs))
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title.to_string())),
            );
        }
    }
    group.child(card).into_any_element()
}

/// Section heading with an optional right-aligned action (card-external
/// headings and list card headers). Keeps the title/action row aligned across
/// settings panels, highlights, quick commands and plugins.
pub(in crate::gpu_app) fn section_header_row(
    p: &Palette,
    title: impl Into<String>,
    action: Option<AnyElement>,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .mb(p.metric_rem(MetricsKey::SpaceSm))
        .child(
            div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(SharedString::from(title.into())),
        )
        .children(action)
        .into_any_element()
}

/// List card chrome: `bg.card` + subtle border + `radius.lg` per scheme A.
/// Rows carry their own list padding; overlays clip to the rounded card.
pub(in crate::gpu_app) fn list_card(p: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(p.metric_rem(MetricsKey::RadiusLg))
        .bg(p.bg_card)
        .border(border_w(p))
        .border_color(p.border_subtle)
        .overflow_hidden()
}

/// Vertical modal field wrapper (label above the control).
pub(in crate::gpu_app) fn modal_field(
    p: &Palette,
    label: impl Into<String>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .w_full()
        .child(field_label(label, p))
        .child(control)
}

/// Compact modal on/off row (label left, shared toggle right, optional 1-line
/// description underneath) used where tall page-style `FormRow`s would push
/// dialog controls below the fold.
pub(in crate::gpu_app) fn modal_toggle_field(
    p: &Palette,
    label: impl Into<String>,
    description: Option<String>,
    toggle: AnyElement,
) -> AnyElement {
    let mut field = div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .child(field_label(label, p))
                .child(toggle),
        );
    if let Some(description) = description {
        field = field.child(
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.text_muted)
                .child(SharedString::from(description)),
        );
    }
    field.into_any_element()
}

// ---------------------------------------------------------------------------
// FormRow
// ---------------------------------------------------------------------------

/// Two-column form row: label + optional 1–2 line description on the left,
/// a fixed-width control column on the right (`docs/12-ui-design.md` §2).
///
/// Defaults come from metrics tokens (`control.width`, `row.min_height`,
/// `row.padding_y`, `space.lg` column gap). Supports optional inline
/// validation messages under the control and top-aligned layouts (long
/// MCP/wasm forms) without duplicating row markup.
pub(in crate::gpu_app) struct FormRow {
    title: String,
    description: Option<String>,
    /// `0.0` means use `metrics.control.width`.
    control_width: f32,
    control: Option<AnyElement>,
    errors: Vec<(String, bool)>,
    align_start: bool,
}

impl FormRow {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: None,
            control_width: 0.0,
            control: None,
            errors: Vec::new(),
            align_start: false,
        }
    }

    pub fn description(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.description = Some(text);
        }
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.control_width = width;
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    /// Inline validation messages shown under the control column.
    /// Each item is `(message, is_error)` (`true` = danger, `false` = warning).
    pub fn errors(mut self, errors: Vec<(String, bool)>) -> Self {
        self.errors = errors;
        self
    }

    /// Top-align the label/control columns (used when rows may grow with
    /// inline errors).
    pub fn align_start(mut self) -> Self {
        self.align_start = true;
        self
    }

    pub fn render(self, p: &Palette) -> AnyElement {
        let control_width = if self.control_width > 0.0 {
            self.control_width
        } else {
            p.metric(MetricsKey::ControlWidth)
        };
        let mut label = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceXxs))
            .flex_1()
            .min_w(rp(0.0));
        if self.align_start {
            label = label.pt(p.metric_rem(MetricsKey::SpaceSm));
        }
        let label = label
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(self.title)),
            )
            .children(self.description.map(|desc| {
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(desc))
            }));
        let mut control_col = div()
            .flex()
            .flex_col()
            .items_end()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w(rp(control_width))
            .flex_shrink_0();
        if self.align_start {
            control_col = control_col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .w_full()
                    .min_h(p.metric_rem(MetricsKey::ControlHeight))
                    .children(self.control),
            );
        } else {
            control_col = control_col.children(self.control);
        }
        let control_col = control_col.children(self.errors.into_iter().map(|(message, is_error)| {
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(if is_error { p.danger } else { p.warning })
                .child(SharedString::from(message))
        }));
        let row = div()
            .flex()
            .w_full()
            .gap(p.metric_rem(MetricsKey::SpaceLg))
            .min_h(p.metric_rem(MetricsKey::RowMinHeight))
            .py(p.metric_rem(MetricsKey::RowPaddingY));
        let row = if self.align_start {
            row.items_start()
        } else {
            row.items_center()
        };
        row.child(label).child(control_col).into_any_element()
    }
}

// ---------------------------------------------------------------------------
// TabStrip
// ---------------------------------------------------------------------------

/// Keyboard focus-visible ring using the `focus.ring` token: a zero-blur
/// shadow spread by `metrics.border.width` so focus never shifts layout.
pub(super) fn focus_ring_shadow(p: &Palette) -> gpui::BoxShadow {
    gpui_kit::base::box_shadow(
        gpui::px(0.0),
        gpui::px(0.0),
        gpui::px(0.0),
        gpui::px(p.metric(MetricsKey::BorderWidth)),
        p.focus_ring.into(),
    )
}

/// One tab in a [`tab_strip`].
pub(in crate::gpu_app) struct TabStripItem {
    pub id: String,
    pub label: String,
    pub active: bool,
    pub error: bool,
    pub on_click: Box<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>)>,
}

impl TabStripItem {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        active: bool,
        on_click: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active,
            error: false,
            on_click: Box::new(on_click),
        }
    }

    /// Small danger dot for a tab that owns validation errors.
    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }
}

/// Tabby-style underline tab strip (metrics `tab.height`, labels ≥13px, accent
/// underline for the active tab). Reusable by settings pages, MCP and
/// connection modals.
///
/// Rendered with `gpui_kit::base::Tabs`/`Tab` for the ARIA tab-list keyboard
/// contract: one tab stop per list (entering on the selected tab), Left/Right
/// move focus across enabled tabs with wrap, Home/End jump to the outer tabs,
/// Enter/Space activate, and activation keeps focus. Every tab keeps its stable
/// UIA AutomationId (`item.id`) on the tab root.
pub(in crate::gpu_app) fn tab_strip(
    p: &Palette,
    items: Vec<TabStripItem>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    // Stable list id derived from the first tab so multiple strips on one
    // page (e.g. appearance tabs + dark/light color tabs) never share state.
    let strip_id = SharedString::from(format!(
        "tab-strip:{}",
        items
            .first()
            .map(|item| item.id.as_str())
            .unwrap_or("empty")
    ));
    let count = items.len();
    let entity = cx.weak_entity();
    let tabs = items.into_iter().enumerate().map(move |(index, item)| {
        let on_click = item.on_click;
        let entity = entity.clone();
        let item_id = SharedString::from(item.id.clone());
        Tab::new(item_id)
            .selected(item.active)
            .set_position(index + 1, count)
            .accessibility_label(item.label.clone())
            .accessibility_id(item.id)
            .on_click(move |_event, window, cx| {
                let _ = entity.update(cx, |this, cx| on_click(this, window, cx));
            })
            .relative()
            .flex()
            .items_center()
            .h(p.metric_rem(MetricsKey::TabHeight))
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(p.text_metric(MetricsKey::TabFontSize))
            .line_height(p.text_metric(MetricsKey::LineHeightBody))
            .font_weight(if item.active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if item.active {
                p.text_primary
            } else {
                p.text_secondary
            })
            .hover(move |style| style.text_color(p.text_primary))
            .focus_visible(move |style| style.shadow(vec![focus_ring_shadow(p)]))
            .px(p.metric_rem(MetricsKey::TabPaddingX))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .child(SharedString::from(item.label))
                    .children(item.error.then(|| {
                        div()
                            .w(p.metric_rem(MetricsKey::TabDot))
                            .h(p.metric_rem(MetricsKey::TabDot))
                            .rounded_full()
                            .bg(p.danger)
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left(rp(0.0))
                    .right(rp(0.0))
                    .bottom(rp(0.0))
                    .h(p.metric_rem(MetricsKey::TabUnderlineHeight))
                    .rounded_full()
                    .bg(if item.active { p.accent } else { p.bg_canvas }),
            )
    });
    Tabs::new(strip_id)
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::TabGap))
        .w_full()
        .border_b(border_w(p))
        .border_color(p.border_subtle)
        .children(tabs)
        .into_any_element()
}
