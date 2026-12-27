//! Shared Tabby-style settings widgets and layout primitives.
//!
//! Every regular settings page (and later the MCP / plugin pages) composes
//! [`PageShell`], [`section_card`], [`FormRow`], [`tab_strip`],
//! [`toggle_switch`], [`segmented_control`], [`Dialog`] and the anchored
//! [`GuiApp::select_dropdown`] so spacing, widths, typography and states stay
//! identical across pages. Colors come exclusively from [`Palette`] (theme
//! tokens) and every visible size comes from `metrics:` tokens
//! (`docs/07-theme-design.md` §2.7 / `docs/12-ui-design.md` §2).

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use dotterm_theme::MetricsKey;
use gpui::{
    div, px, relative, AnyElement, Bounds, ClickEvent, Context, Div, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Pixels, Rgba, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
};
use gpui_kit::base::input::{InputState, TextareaState};
use gpui_kit::TestSupportExt as _;

use super::icons::{ui_icon, ui_icon_inline, ui_icon_nav, IconTier};
use super::settings::SettingsDropdownKind;
use super::util::{mono_font, rp, tip, Palette, REM_BASE_PX};
use super::GuiApp;

// ---------------------------------------------------------------------------
// Legacy compatibility constants
//
// Wave 2 migrates the page files to `Palette::metric(_ / _rem)` and removes
// these constants. They stay here so un-migrated pages keep compiling.
// ---------------------------------------------------------------------------

/// Legacy settings content column max width; new code uses `PageShell`
/// (`metrics.content.max_width`, default 680).
pub(super) const CONTENT_MAX_WIDTH: f32 = 820.0;
/// Legacy horizontal page padding inside the content column.
pub(super) const CONTENT_PADDING_X: f32 = 32.0;
/// Legacy standard right-hand control column width (`metrics.control.width`).
#[allow(dead_code)]
pub(super) const CONTROL_WIDTH: f32 = 320.0;
/// Legacy wide input column width (`metrics.control.width_wide`).
pub(super) const WIDE_CONTROL_WIDTH: f32 = 400.0;
/// Legacy compact numeric/enum control width (`metrics.control.width_numeric`).
pub(super) const NUMERIC_CONTROL_WIDTH: f32 = 160.0;
/// Legacy uniform select trigger width (`metrics.select.width`).
pub(super) const SELECT_CONTROL_WIDTH: f32 = 200.0;
/// Legacy control height passed into [`InputBoxStyle`] by un-migrated pages.
pub(super) const CONTROL_HEIGHT: f32 = 34.0;
/// Legacy anchored dropdown option row height (`metrics.dropdown.row_height`).
#[allow(dead_code)]
pub(super) const DROPDOWN_ROW_HEIGHT: f32 = 34.0;
/// Legacy vertical offset between trigger and dropdown panel.
pub(super) const DROPDOWN_OFFSET_Y: f32 = 4.0;
/// Legacy dropdown panel max height (`metrics.dropdown.max_height`).
#[allow(dead_code)]
pub(super) const DROPDOWN_MAX_HEIGHT: f32 = 240.0;
/// Legacy dropdown panel padding (`metrics.dropdown.padding`).
#[allow(dead_code)]
pub(super) const DROPDOWN_PADDING: f32 = 4.0;

/// Shared 1px/configured border width in rem.
fn border_w(p: &Palette) -> gpui::Rems {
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
pub(super) struct PageShell {
    title: String,
    description: Option<String>,
    children: Vec<AnyElement>,
}

#[allow(dead_code)]
impl PageShell {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: None,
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

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = AnyElement>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn render(self, p: &Palette) -> AnyElement {
        let mut column = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(p.metric_rem(MetricsKey::ContentMaxWidth))
            .child(page_title(&self.title, p));
        if let Some(description) = self.description {
            column = column.child(
                div()
                    .mb(p.metric_rem(MetricsKey::SpaceLg))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(description)),
            );
        }
        column = column.children(self.children);
        // Outer scroll container with symmetric `space.xl` padding; the inner
        // column is full width up to `content.max_width` and centered.
        div()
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
            .into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Page / section headers
// ---------------------------------------------------------------------------

pub(super) fn page_title(text: &str, p: &Palette) -> Div {
    div()
        .mb(p.metric_rem(MetricsKey::SpaceLg))
        .text_size(p.text_metric(MetricsKey::TextTitle))
        .line_height(p.text_metric(MetricsKey::LineHeightTitle))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_primary)
        .child(SharedString::from(text.to_string()))
}

/// Section heading (`metrics.text.section` semibold).
pub(super) fn section_title(text: &str, p: &Palette) -> Div {
    div()
        .mt(p.metric_rem(MetricsKey::SpaceLg))
        .mb(p.metric_rem(MetricsKey::SpaceSm))
        .text_size(p.text_metric(MetricsKey::TextSection))
        .line_height(p.text_metric(MetricsKey::LineHeightSection))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_primary)
        .child(SharedString::from(text))
}

/// Field label used above vertical modal fields and small control groups.
pub(super) fn field_label(text: impl Into<String>, p: &Palette) -> Div {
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
pub(super) fn section_card(p: &Palette, title: Option<&str>, rows: Vec<AnyElement>) -> AnyElement {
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
pub(super) struct FormRow {
    title: String,
    description: Option<String>,
    /// `0.0` means use `metrics.control.width`.
    control_width: f32,
    control: Option<AnyElement>,
    errors: Vec<(String, bool)>,
    /// `0.0` means use `metrics.row.min_height`.
    min_height: f32,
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
            min_height: 0.0,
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

    /// Minimum row height override (callers normally leave the metric default).
    pub fn min_height(mut self, height: f32) -> Self {
        self.min_height = height;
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
        let min_height = if self.min_height > 0.0 {
            self.min_height
        } else {
            p.metric(MetricsKey::RowMinHeight)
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
            .min_h(rp(min_height))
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

/// One tab in a [`tab_strip`].
pub(super) struct TabStripItem {
    pub id: String,
    pub label: String,
    pub active: bool,
    pub width: Option<f32>,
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
            width: None,
            error: false,
            on_click: Box::new(on_click),
        }
    }

    /// Fixed-width tab (MCP 5-tab strip).
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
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
pub(super) fn tab_strip(
    p: &Palette,
    items: Vec<TabStripItem>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let fixed = items.iter().any(|item| item.width.is_some());
    let tabs = items.into_iter().map(|item| {
        let on_click = item.on_click;
        let mut tab = div()
            .id(SharedString::from(item.id.clone()))
            .accessibility_id(item.id)
            .test_support()
            .role(Role::Button)
            .aria_label(item.label.clone())
            .aria_selected(item.active)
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
            .hover(|style| style.text_color(p.text_primary))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                on_click(this, window, cx);
            }));
        tab = match item.width {
            Some(width) => tab.w(rp(width)).justify_center(),
            None => tab.px(p.metric_rem(MetricsKey::TabPaddingX)),
        };
        tab.child(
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
        .into_any_element()
    });
    div()
        .flex()
        .items_center()
        .gap(if fixed {
            rp(0.0)
        } else {
            p.metric_rem(MetricsKey::TabGap)
        })
        .w_full()
        .border_b(border_w(p))
        .border_color(p.border_subtle)
        .children(tabs)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// Shared single-line input styling. `width: None` fills the parent; `height`
/// and `text_size` use `0.0` as "use the metrics default" (`control.height`,
/// `text.body`). Legacy explicit values (`text_size` in 13px rem units) stay
/// supported until Wave 2 migrates callers to metrics.
pub(super) struct InputBoxStyle {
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

pub(super) fn input_box_styled(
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
    let content = div()
        .flex_1()
        .min_w(rp(0.0))
        .overflow_hidden()
        .children(entity.map(|input| super::util::input_widget(&input)));
    let mut base = el.child(content);
    if let Some(slot) = end_slot {
        base = base.child(slot);
    }
    match id {
        Some(id) => base
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::TextInput)
            .test_support()
            .into_any_element(),
        None => base.into_any_element(),
    }
}

pub(super) fn input_box(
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
pub(super) fn textarea_box(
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
    let content = div()
        .flex()
        .flex_1()
        .w_full()
        .min_w(rp(0.0))
        .min_h(rp(0.0))
        .items_start()
        .children(entity.map(|input| super::util::textarea_widget(&input)));
    match id {
        Some(id) => el.id(id.clone()).accessibility_id(id).role(Role::TextInput).test_support().child(content).into_any_element(),
        None => el.child(content).into_any_element(),
    }
}

/// Read-only styled field (select trigger placeholders, masked tokens).
#[allow(dead_code)]
pub(super) fn readonly_field(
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
pub(super) fn readonly_field_with_slot(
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
pub(super) fn text_input_control(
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
            .children(entity.map(|input| super::util::input_widget(&input))),
    );
    match id {
        Some(id) => el.id(id.clone()).accessibility_id(id).role(Role::TextInput).test_support().child(content.0).child(content.1).into_any_element(),
        None => el.child(content.0).child(content.1).into_any_element(),
    }
}

pub(super) fn search_input_box(
    p: &Palette,
    entity: Option<Entity<InputState>>,
) -> AnyElement {
    search_input_box_inner(p, None, entity)
}

pub(super) fn search_input_box_with_id(
    p: &Palette,
    id: impl Into<SharedString>,
    entity: Option<Entity<InputState>>,
) -> AnyElement {
    search_input_box_inner(p, Some(id.into()), entity)
}

// ---------------------------------------------------------------------------
// Toggle / Segmented / Buttons / Select
// ---------------------------------------------------------------------------

pub(super) fn toggle_switch(
    id: impl Into<SharedString>,
    p: &Palette,
    checked: bool,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    let inset = p.metric_rem(MetricsKey::ToggleInset);
    let knob = div()
        .absolute()
        .top(inset)
        .w(p.metric_rem(MetricsKey::ToggleKnob))
        .h(p.metric_rem(MetricsKey::ToggleKnob))
        .rounded_full()
        .bg(if checked { p.text_inverse } else { p.text_secondary });
    let knob = if checked { knob.right(inset) } else { knob.left(inset) };
    div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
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
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
            on_toggle(this, cx);
            cx.notify();
        }))
        .child(knob)
        .into_any_element()
}

/// Shared checkbox row (used by the SSH password prompt and modal forms).
pub(super) fn checkbox(
    p: &Palette,
    id: impl Into<SharedString>,
    label: String,
    checked: bool,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_selected(checked)
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::CheckboxGap))
        .h(p.metric_rem(MetricsKey::CheckboxRowHeight))
        .flex_shrink_0()
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            on_toggle(this, window, cx);
            cx.notify();
        }))
        .child(
            div()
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
                }),
        )
        .child(
            div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .text_color(p.text_primary)
                .child(SharedString::from(label)),
        )
        .into_any_element()
}

pub(super) fn segmented_control(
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
pub(super) fn segmented_control_with_ids(
    p: &Palette,
    ids: Vec<String>,
    options: Vec<(String, bool)>,
    cx: &mut Context<GuiApp>,
    on_select: impl Fn(&mut GuiApp, usize, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let on_select = Rc::new(on_select);
    let options: Vec<(String, bool)> = options;
    let mut children: Vec<AnyElement> = Vec::new();
    for (idx, (label, selected)) in options.into_iter().enumerate() {
        let cb = Rc::clone(&on_select);
        let element_id = ids
            .get(idx)
            .cloned()
            .unwrap_or_else(|| format!("segmented-option-{idx}"));
        children.push(
            div()
                .id(SharedString::from(element_id.clone()))
                .accessibility_id(element_id)
                .test_support()
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_selected(selected)
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(p.metric_rem(MetricsKey::ControlHeight))
                .px(p.metric_rem(MetricsKey::ButtonPaddingX))
                .rounded(p.metric_rem(MetricsKey::RadiusMd))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .text_color(if selected { p.text_inverse } else { p.text_secondary })
                .bg(if selected { p.accent } else { p.bg_surface })
                .border(border_w(p))
                .border_color(if selected { p.accent } else { p.border_default })
                .cursor_pointer()
                .hover(|style| {
                    if selected {
                        style.opacity(0.92)
                    } else {
                        style.bg(p.bg_hover).text_color(p.text_primary)
                    }
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    cb(this, idx, cx);
                }))
                .child(SharedString::from(label))
                .into_any_element(),
        );
    }
    div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .w_full()
        .children(children)
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ButtonVariant {
    Primary,
    Secondary,
    Danger,
}

#[derive(Clone)]
pub(super) struct ButtonOptions {
    pub variant: ButtonVariant,
    pub icon: Option<&'static str>,
    pub trailing_icon: Option<&'static str>,
    pub enabled: bool,
    pub tooltip: Option<String>,
    pub expanded: Option<bool>,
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
        }
    }
}

/// Base button widget shared by settings pages, connection modals, dialogs
/// and empty states. Height/padding/radius/typography and icons all come from
/// metrics tokens.
pub(super) fn button(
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
    let mut el = div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label_for_aria)
        .flex()
        .items_center()
        .justify_center()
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
        .cursor_pointer();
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
    el = el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
        if enabled {
            on_click(this, window, cx);
        }
    }));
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

pub(super) fn primary_button(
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

pub(super) fn secondary_button(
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

pub(super) fn danger_button(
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
/// - `icon_size` is a legacy field kept for un-migrated callers; the rendered
///   icon always follows `icon_tier`.
#[derive(Clone)]
pub(super) struct IconButtonOptions {
    /// `0.0` = `metrics.icon_button.size`.
    pub width: f32,
    /// `0.0` = `metrics.icon_button.size`.
    pub height: f32,
    /// Legacy field; the rendered icon always follows [`Self::icon_tier`].
    #[allow(dead_code)]
    pub icon_size: f32,
    /// Icon size tier (`Inline` default = 16px; `Nav` = 24px for standalone
    /// primary actions).
    pub icon_tier: IconTier,
    pub tooltip: Option<String>,
    pub aria_label: Option<String>,
    pub active: bool,
    pub close_hover: bool,
    pub outlined: bool,
    pub disabled: bool,
    /// Reveal only while hovering the named `group(...)` container.
    pub group_hover: Option<&'static str>,
    pub window_control_area: Option<WindowControlArea>,
}

impl Default for IconButtonOptions {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            icon_size: 0.0,
            icon_tier: IconTier::Inline,
            tooltip: None,
            aria_label: None,
            active: false,
            close_hover: false,
            outlined: false,
            disabled: false,
            group_hover: None,
            window_control_area: None,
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

pub(super) fn icon_button(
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
        icon_size: _,
        icon_tier,
        tooltip,
        aria_label,
        active,
        close_hover,
        outlined,
        disabled,
        group_hover,
        window_control_area,
    } = opts;
    let min_hit = p.metric(MetricsKey::IconButtonSizeSmall);
    let width = if width > 0.0 { width } else { p.metric(MetricsKey::IconButtonSize) }.max(min_hit);
    let height = if height > 0.0 { height } else { p.metric(MetricsKey::IconButtonSize) }.max(min_hit);
    let id: SharedString = id.into();
    let aria = aria_label.unwrap_or_else(|| id.to_string());
    let icon_color = if disabled {
        p.text_muted
    } else if active {
        p.text_primary
    } else {
        p.text_secondary
    };
    let hover_bg = if close_hover { p.danger } else { p.bg_hover };
    let mut el = div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(aria)
        .flex()
        .items_center()
        .justify_center()
        .w(rp(width))
        .h(rp(height))
        .flex_shrink_0()
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .cursor_pointer();
    if outlined {
        el = el
            .bg(p.bg_surface)
            .border(border_w(p))
            .border_color(p.border_default);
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
        el = el.window_control_area(area);
    } else {
        el = el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }));
    }
    el = el.child(ui_icon(icon_name, icon_tier, p, icon_color));
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}

/// Compact status badge (SSH / Serial / Telnet labels).
pub(super) fn badge(label: impl Into<String>, bg: Rgba, fg: Rgba, p: &Palette) -> AnyElement {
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
pub(super) fn key_badge(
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

/// Anchored select trigger shared by settings pages, connection forms and
/// page-level filters: same height as inputs, current value + chevron, open
/// state reflected via accent border and `aria_expanded`.
///
/// The trigger's window bounds are recorded during prepaint so the dropdown
/// panel can attach directly below it with the same width. `width: None`
/// fills the parent column; `muted` renders placeholder text.
pub(super) fn anchored_select<K>(
    p: &Palette,
    id: impl Into<SharedString>,
    label: impl Into<String>,
    width: Option<f32>,
    open: bool,
    disabled: bool,
    muted: bool,
    kind: K,
    anchors: Rc<RefCell<HashMap<K, Bounds<Pixels>>>>,
    cx: &mut Context<GuiApp>,
    on_toggle: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement
where
    K: Copy + Eq + Hash + 'static,
{
    let label: String = label.into();
    let id: SharedString = id.into();
    let trigger = div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_expanded(open)
        .flex()
        .items_center()
        .justify_between()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .h(p.metric_rem(MetricsKey::ControlHeight))
        .px(p.metric_rem(MetricsKey::InputPaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(p.bg_surface)
        .border(border_w(p))
        .border_color(if open { p.accent } else { p.border_default })
        .cursor_pointer()
        .text_size(p.text_metric(MetricsKey::TextBody))
        .text_color(if disabled || muted {
            p.text_muted
        } else {
            p.text_primary
        })
        .opacity(if disabled { 0.6 } else { 1.0 })
        .hover(|style| style.border_color(if open { p.accent } else { p.border_strong }))
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
            if !disabled {
                on_toggle(this, cx);
            }
        }))
        .child(
            div()
                .flex_1()
                .min_w(gpui::rems(0.0 / 13.0))
                .truncate()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .text_color(if disabled || muted {
                    p.text_muted
                } else {
                    p.text_primary
                })
                .child(SharedString::from(label)),
        )
        .child(
            div()
                .flex_shrink_0()
                .child(ui_icon_inline(
                    if open { "chevron-up" } else { "chevron-down" },
                    p,
                    p.text_secondary,
                )),
        );
    let mut wrapper = div().flex_shrink_0();
    wrapper = match width {
        Some(width) => wrapper.w(rp(width)),
        None => wrapper.w_full(),
    };
    wrapper
        .child(trigger)
        .on_children_prepainted(move |bounds, _window, _cx| {
            if let Some(b) = bounds.first() {
                anchors.borrow_mut().insert(kind, *b);
            }
        })
        .into_any_element()
}

/// One entry in a shared anchored dropdown panel.
#[derive(Clone)]
pub(super) struct DropdownItem {
    pub label: String,
    pub description: Option<String>,
    pub selected: bool,
    pub header: bool,
}

/// Shared anchored dropdown panel body (no backdrop). Used by the settings
/// pages, connection modal selects and the default-profile picker.
pub(super) fn dropdown_panel(
    p: &Palette,
    panel_id: impl Into<SharedString>,
    row_id_prefix: &'static str,
    width: f32,
    max_height: f32,
    items: Vec<DropdownItem>,
    highlighted: Option<usize>,
    cx: &mut Context<GuiApp>,
    on_select: impl Fn(&mut GuiApp, usize, &str, &mut Window, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    let on_select: Rc<dyn Fn(&mut GuiApp, usize, &str, &mut Window, &mut Context<GuiApp>)> =
        Rc::new(on_select);
    let rows = items.into_iter().enumerate().map(|(idx, item)| {
        if item.header {
            return div()
                .px(p.metric_rem(MetricsKey::DropdownRowPaddingX))
                .pt(p.metric_rem(MetricsKey::SpaceSm))
                .pb(p.metric_rem(MetricsKey::SpaceXs))
                .w_full()
                .truncate()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_muted)
                .child(SharedString::from(item.label))
                .into_any_element();
        }
        let is_highlighted = highlighted == Some(idx);
        let is_selected = item.selected;
        let label = item.label.clone();
        let label_for_click = label.clone();
        let callback = Rc::clone(&on_select);
        let row_height = if item.description.is_some() {
            p.metric(MetricsKey::DropdownRowHeightDescription)
        } else {
            p.metric(MetricsKey::DropdownRowHeight)
        };
        let mut row = div()
            .id(SharedString::from(format!("{row_id_prefix}-{idx}")))
            .accessibility_id(format!("{row_id_prefix}-{idx}"))
            .test_support()
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_selected(is_selected)
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .min_h(rp(row_height))
            .px(p.metric_rem(MetricsKey::DropdownRowPaddingX))
            .py(p.metric_rem(MetricsKey::DropdownRowPaddingY))
            .rounded(p.metric_rem(MetricsKey::RadiusSm))
            .text_size(p.text_metric(MetricsKey::TextBody))
            .text_color(if is_selected || is_highlighted {
                p.text_primary
            } else {
                p.text_secondary
            })
            .bg(if is_highlighted {
                p.bg_hover
            } else {
                p.bg_elevated
            })
            .cursor_pointer()
            .hover(|style| style.bg(p.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                callback(this, idx, &label_for_click, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(p.metric_rem(MetricsKey::IconSizeInline))
                    .flex_shrink_0()
                    .child(if is_selected {
                        ui_icon_inline("check", p, p.accent).into_any_element()
                    } else {
                        div().into_any_element()
                    }),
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
                            .w_full()
                            .min_w(rp(0.0))
                            .truncate()
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .text_color(if is_selected {
                                p.text_primary
                            } else {
                                p.text_secondary
                            })
                            .child(SharedString::from(label)),
                    ),
            );
        if let Some(desc) = item.description {
            row = row.child(
                div()
                    .min_w(rp(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(desc)),
            );
        }
        row.into_any_element()
    });
    let max_height = if max_height > 0.0 {
        max_height
    } else {
        p.metric(MetricsKey::DropdownMaxHeight)
    };
    floating_surface(p, MetricsKey::RadiusMd)
        .id(panel_id.into())
        .w(px(width))
        .max_h(rp(max_height))
        .overflow_y_scroll()
        .p(p.metric_rem(MetricsKey::DropdownPadding))
        .border_color(p.border_default)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(rows)
        .into_any_element()
}

impl GuiApp {
    pub(super) fn select_dropdown(
        &self,
        p: &Palette,
        id: &'static str,
        label: String,
        kind: SettingsDropdownKind,
        open: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anchors = self.settings_ui.dropdown_anchors.clone();
        anchored_select(
            p,
            id,
            label,
            None,
            open,
            disabled,
            false,
            kind,
            anchors,
            cx,
            move |this, cx| this.toggle_settings_dropdown(kind, cx),
        )
    }

    /// Anchored dropdown panel body (no backdrop). Attached below the trigger
    /// by `render_settings_overlay`.
    pub(super) fn select_dropdown_panel(
        &self,
        p: &Palette,
        kind: SettingsDropdownKind,
        width: f32,
        options: Vec<(String, bool)>,
        highlighted: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = options
            .into_iter()
            .map(|(label, selected)| DropdownItem {
                label,
                description: None,
                selected,
                header: false,
            })
            .collect();
        dropdown_panel(
            p,
            "settings-dropdown",
            "settings-dropdown",
            width,
            p.metric(MetricsKey::DropdownMaxHeight),
            items,
            Some(highlighted),
            cx,
            move |this, idx, _label, window, cx| {
                this.apply_settings_dropdown_choice(kind, idx, window, cx);
            },
        )
    }
}

// ---------------------------------------------------------------------------
// Cards / links / status
// ---------------------------------------------------------------------------

#[allow(dead_code)]
pub(super) fn link_card(
    p: &Palette,
    id: &'static str,
    icon_name: &'static str,
    title: String,
    description: String,
    cx: &mut Context<GuiApp>,
    on_click: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(title.clone())
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::LinkCardGap))
        .w_full()
        .h(p.metric_rem(MetricsKey::LinkCardHeight))
        .px(p.metric_rem(MetricsKey::LinkCardPaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusMd))
        .cursor_pointer()
        .hover(|style| style.bg(p.bg_hover))
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| on_click(this, cx)))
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

pub(super) fn info_card(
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

// ---------------------------------------------------------------------------
// Overlays / floating panels / modal dialog
// ---------------------------------------------------------------------------

/// Backdrop opacity for modal dialogs (`metrics.overlay.dim_alpha`).
fn overlay_backdrop_alpha(vw: f32, vh: f32, alpha: f32) -> Div {
    let bg = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: alpha.clamp(0.0, 1.0),
    };
    div()
        .absolute()
        .left(px(0.))
        .top(px(0.))
        .w(px(vw))
        .h(px(vh))
        .bg(bg)
        .occlude()
}

/// Full-window overlay backdrop (`dim` adds the modal scrim). Legacy wrapper
/// kept for un-migrated page overlay code; new dialogs use [`Dialog`] which
/// resolves the dim alpha from the active theme's metrics.
pub(super) fn overlay_backdrop(vw: f32, vh: f32, dim: bool) -> Div {
    let alpha = if dim {
        MetricsKey::OverlayDimAlpha.default_value()
    } else {
        0.0
    };
    overlay_backdrop_alpha(vw, vh, alpha)
}

/// Shared floating surface chrome (dialogs, anchored dropdown panels,
/// overlays): elevated surface + tokenized border width + shadow. Callers
/// pick their radius tier and border color.
fn floating_surface(p: &Palette, radius: MetricsKey) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(p.metric_rem(radius))
        .bg(p.bg_elevated)
        .border(border_w(p))
        .shadow_md()
}

/// Shared elevated card chrome for modal dialogs and floating overlays.
fn elevated_card(p: &Palette) -> Div {
    floating_surface(p, MetricsKey::RadiusLg)
}

/// Floating elevated card chrome (modals, anchored panels, top overlays).
/// Legacy helper kept for un-migrated page overlays; Wave 2 switches modals to
/// [`Dialog`], which shares [`elevated_card`].
pub(super) fn elevated_panel(p: &Palette) -> Div {
    elevated_card(p).border_color(p.border_default)
}

/// Where a [`Dialog`] is placed on screen.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DialogPlacement {
    /// Centered modal with the tokenized scrim (`overlay_backdrop(..., true)`),
    /// used by edit config / confirm / group / command / MCP dialogs.
    Center,
    /// Tabby-style top-centered floating panel with a transparent occluding
    /// backdrop (no dark scrim), used by the profile selector, SSH password
    /// prompt and serial baud selector. Use [`Dialog::top`] to set the offset
    /// below the top bar.
    Top,
}

/// Width tier for [`Dialog`]; resolves to `metrics.dialog.width_*` /
/// `metrics.overlay.width` (or a legacy explicit base px width).
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum DialogWidth {
    /// `metrics.dialog.width_small` (420): confirms, password, baud.
    Small,
    /// `metrics.overlay.width` (520): top selector/picker overlays.
    Overlay,
    /// `metrics.dialog.width_medium` (640): group/command forms.
    Medium,
    /// `metrics.dialog.width_large` (800): edit config modal.
    Large,
    /// Legacy explicit width in base logical px.
    Custom(f32),
}

impl Default for DialogWidth {
    fn default() -> Self {
        Self::Medium
    }
}

#[allow(dead_code)]
type DialogCallback = Rc<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>)>;

/// Shared reusable modal dialog (`docs/12-ui-design.md` §3.6).
///
/// One implementation covers centered modal dialogs and Tabby-style
/// top-centered floating panels:
/// - **Structure**: fixed header (optional title + optional close icon button
///   sized by `metrics.icon.size.inline` inside a ≥32 hit area), scrollable body, right-aligned
///   optional footer action bar; card radius `metrics.radius.lg`, surface
///   `bg.elevated`, `border.subtle` border, `shadow_md`, header/footer
///   separators and sizes from `metrics.dialog.*`.
/// - **Stacking**: renders a full-window absolute backdrop
///   (`overlay_backdrop_alpha(...).occlude()`, `metrics.overlay.dim_alpha` for
///   `Center`, transparent for `Top`) as the root overlay layer; the card is
///   centered / top-centered inside it and stops left mouse-down propagation.
///   Callers mount the returned element in the existing root overlay chain
///   (after page content, before anchored dropdown layers that must paint
///   above it).
/// - **Caller-provided actions**: build footer buttons with the shared
///   `button` / `primary_button` / `secondary_button` / `danger_button`
///   helpers and pass them via [`Dialog::footer`] / [`Dialog::footer_items`];
///   pass [`Dialog::on_close`] for the header close button / backdrop click
///   (default `close_on_backdrop = true`, header close shown when a title and
///   handler exist; override with [`Dialog::show_close`] /
///   [`Dialog::close_on_backdrop`]).
///
/// Minimal usage:
/// ```ignore
/// Dialog::new("connection-modal")
///     .title(title)
///     .width(DialogWidth::Large)
///     .body(body_element)
///     .footer(div().flex().gap(p.metric_rem(MetricsKey::SpaceSm))
///         .child(secondary_button(p, "cancel", cancel_label, None, cx, |this, _, cx| {
///             this.close_modal(cx);
///         }))
///         .child(primary_button(p, "save", save_label, None, true, cx, |this, window, cx| {
///             this.save_modal(window, cx);
///         })))
///     .on_close(|this, window, cx| this.close_modal(window, cx))
///     .render(&p, vw, vh, cx)
/// ```
///
/// Top overlay example (picker/password/baud):
/// ```ignore
/// Dialog::new("password-dialog")
///     .title(title)
///     .top(self.top_bar_height())
///     .width(DialogWidth::Small)
///     .body(form)
///     .footer(actions)
///     .on_close(|this, window, cx| this.cancel_modal(window, cx))
///     .render(&p, vw, vh, cx)
/// ```
#[allow(dead_code)]
pub(super) struct Dialog {
    id: SharedString,
    title: Option<String>,
    placement: DialogPlacement,
    width: DialogWidth,
    top_offset: f32,
    max_height: Option<f32>,
    body: Vec<AnyElement>,
    footer: Vec<AnyElement>,
    show_close: Option<bool>,
    close_on_backdrop: bool,
    on_close: Option<DialogCallback>,
}

#[allow(dead_code)]
impl Dialog {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: None,
            placement: DialogPlacement::Center,
            width: DialogWidth::default(),
            top_offset: 0.0,
            max_height: None,
            body: Vec::new(),
            footer: Vec::new(),
            show_close: None,
            close_on_backdrop: true,
            on_close: None,
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn placement(mut self, placement: DialogPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Selects [`DialogPlacement::Top`] with `offset` (base logical px, e.g.
    /// `self.top_bar_height()`) above the floating card.
    pub fn top(mut self, offset: f32) -> Self {
        self.placement = DialogPlacement::Top;
        self.top_offset = offset;
        self
    }

    pub fn width(mut self, width: DialogWidth) -> Self {
        self.width = width;
        self
    }

    pub fn max_height(mut self, height: f32) -> Self {
        self.max_height = Some(height);
        self
    }

    pub fn body(mut self, body: impl IntoElement) -> Self {
        self.body.push(body.into_any_element());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer.push(footer.into_any_element());
        self
    }

    /// Convenience for a footer built from already-created shared buttons.
    pub fn footer_items(mut self, items: impl IntoIterator<Item = AnyElement>) -> Self {
        self.footer.extend(items);
        self
    }

    /// Override the default close-button visibility (shown when a title and
    /// [`Dialog::on_close`] are present).
    pub fn show_close(mut self, show: bool) -> Self {
        self.show_close = Some(show);
        self
    }

    /// Whether clicking the backdrop invokes [`Dialog::on_close`] (default true).
    pub fn close_on_backdrop(mut self, close: bool) -> Self {
        self.close_on_backdrop = close;
        self
    }

    /// Handler for the header close button and (when enabled) backdrop clicks.
    pub fn on_close(
        mut self,
        handler: impl Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static,
    ) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    /// Render the full-window overlay (backdrop + card). Call from the root
    /// overlay layer with the current viewport size `(vw, vh)` and palette.
    pub fn render(
        self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<GuiApp>,
    ) -> AnyElement {
        let Dialog {
            id,
            title,
            placement,
            width,
            top_offset,
            max_height,
            body,
            footer,
            show_close,
            close_on_backdrop,
            on_close,
        } = self;
        let width_rem = match width {
            DialogWidth::Small => p.metric_rem(MetricsKey::DialogWidthSmall),
            DialogWidth::Overlay => p.metric_rem(MetricsKey::OverlayWidth),
            DialogWidth::Medium => p.metric_rem(MetricsKey::DialogWidthMedium),
            DialogWidth::Large => p.metric_rem(MetricsKey::DialogWidthLarge),
            DialogWidth::Custom(base_px) => rp(base_px),
        };
        let max_height = max_height.unwrap_or_else(|| p.metric(MetricsKey::DialogMaxHeight));
        let show_close = show_close.unwrap_or(title.is_some() && on_close.is_some());
        let title_text = title.filter(|t| !t.trim().is_empty());

        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .flex_shrink_0()
            .h(p.metric_rem(MetricsKey::DialogHeaderHeight))
            .px(p.metric_rem(MetricsKey::DialogPaddingX))
            .border_b(border_w(p))
            .border_color(p.border_subtle);
        let mut header_has_content = false;
        if let Some(title) = title_text {
            header = header.child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::DialogTitleSize))
                    .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            );
            header_has_content = true;
        } else {
            header = header.child(div().flex_1());
        }
        if show_close {
            if let Some(handler) = on_close.clone() {
                let close_id = format!("{}-close", id);
                let close = icon_button(
                    p,
                    close_id,
                    "close",
                    IconButtonOptions::default(),
                    cx,
                    move |this, window, cx| handler(this, window, cx),
                );
                header = header.child(close);
                header_has_content = true;
            }
        }

        let body_is_empty = body.is_empty();
        let body_el = div()
            .id(format!("{}-body", id))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(rp(0.0))
            .gap(p.metric_rem(MetricsKey::DialogGap))
            .px(p.metric_rem(MetricsKey::DialogPaddingX))
            .py(p.metric_rem(MetricsKey::DialogPaddingY))
            .overflow_y_scroll()
            .children(body);

        let footer_is_empty = footer.is_empty();
        let footer_el = div()
            .flex()
            .items_center()
            .justify_end()
            .flex_shrink_0()
            .h(p.metric_rem(MetricsKey::DialogFooterHeight))
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .px(p.metric_rem(MetricsKey::DialogPaddingX))
            .border_t(border_w(p))
            .border_color(p.border_subtle)
            .children(footer);

        let mut card = elevated_card(p)
            .id(id.clone())
            .w(width_rem)
            .max_w(relative(1.0))
            .max_h(rp(max_height))
            .border_color(p.border_subtle)
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if header_has_content {
            card = card.child(header);
        }
        if !body_is_empty {
            card = card.child(body_el);
        }
        if !footer_is_empty {
            card = card.child(footer_el);
        }

        let dim_alpha = match placement {
            DialogPlacement::Center => p.metric(MetricsKey::OverlayDimAlpha),
            DialogPlacement::Top => 0.0,
        };
        let mut backdrop = overlay_backdrop_alpha(vw, vh, dim_alpha)
            .id(format!("{}-backdrop", id))
            .flex()
            .flex_col()
            .items_center()
            .px(p.metric_rem(MetricsKey::SpaceLg));
        backdrop = match placement {
            DialogPlacement::Center => backdrop.justify_center(),
            DialogPlacement::Top => {
                let top = if top_offset > 0.0 {
                    rp(top_offset)
                } else {
                    p.metric_rem(MetricsKey::SpaceXl)
                };
                backdrop.pt(top)
            }
        };
        if close_on_backdrop {
            if let Some(handler) = on_close {
                backdrop = backdrop.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        handler(this, window, cx)
                    }),
                );
            }
        }
        backdrop.child(card).into_any_element()
    }
}
