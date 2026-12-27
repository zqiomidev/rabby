//! Shared Tabby-style settings widgets and layout primitives.
//!
//! Every regular settings page (and later the MCP / plugin pages) composes
//! [`FormRow`], [`page_title`], [`tab_strip`], [`toggle_switch`],
//! [`segmented_control`] and the anchored [`GuiApp::select_dropdown`] so
//! spacing, widths, typography and states stay identical across pages.
//! Colors come exclusively from [`Palette`] (theme tokens).

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use gpui::{
    div, px, AnyElement, Bounds, ClickEvent, Context, Div, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Pixels, Rgba, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
};
use gpui_kit::base::input::{InputState, TextareaState};
use gpui_kit::TestSupportExt as _;

use super::icons::icon;
use super::settings::SettingsDropdownKind;
use super::util::{mono_font, tip, Palette, RADIUS_LG, RADIUS_MD, RADIUS_SM};
use super::GuiApp;
use crate::i18n::t;

/// Settings content column max width (docs/12-ui-design.md §2).
pub(super) const CONTENT_MAX_WIDTH: f32 = 820.0;
/// Horizontal page padding inside the content column.
pub(super) const CONTENT_PADDING_X: f32 = 32.0;
/// Standard right-hand control column width.
pub(super) const CONTROL_WIDTH: f32 = 320.0;
/// Wide input column width (fonts, addresses, paths).
pub(super) const WIDE_CONTROL_WIDTH: f32 = 400.0;
/// Compact select width for short numeric/enum values (font size, spacing).
pub(super) const NUMERIC_CONTROL_WIDTH: f32 = 160.0;
/// Uniform width for select/dropdown triggers across settings pages.
pub(super) const SELECT_CONTROL_WIDTH: f32 = 200.0;
/// Control height shared by inputs, selects and buttons.
pub(super) const CONTROL_HEIGHT: f32 = 34.0;
/// Row height of an option inside an anchored dropdown menu.
pub(super) const DROPDOWN_ROW_HEIGHT: f32 = 34.0;
/// Vertical offset between a select trigger and its dropdown panel.
pub(super) const DROPDOWN_OFFSET_Y: f32 = 4.0;
/// Max height of the scrollable dropdown option list.
pub(super) const DROPDOWN_MAX_HEIGHT: f32 = 240.0;
/// Internal padding of the dropdown panel (border is outside this).
pub(super) const DROPDOWN_PADDING: f32 = 4.0;

// ---------------------------------------------------------------------------
// Page / section headers
// ---------------------------------------------------------------------------

pub(super) fn page_title(text: &str, p: &Palette) -> Div {
    div()
        .mb(gpui::rems(16.0 / 13.0))
        .text_size(p.text(24.0))
        .line_height(p.text(30.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_primary)
        .child(SharedString::from(text.to_string()))
}


/// Section heading (16px semibold), 24px above the previous block.
pub(super) fn section_title(text: &str, p: &Palette) -> Div {
    div()
        .mt(gpui::rems(24.0 / 13.0))
        .mb(gpui::rems(8.0 / 13.0))
        .text_size(p.text(16.0))
        .line_height(p.text(22.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_primary)
        .child(SharedString::from(text))
}

/// 13px medium field label used above vertical modal fields and small
/// control groups.
pub(super) fn field_label(text: impl Into<String>, p: &Palette) -> Div {
    div()
        .text_size(p.text(13.0))
        .line_height(p.text(18.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_primary)
        .child(SharedString::from(text.into()))
}

// ---------------------------------------------------------------------------
// FormRow
// ---------------------------------------------------------------------------

/// Two-column form row: label + optional 1–2 line description on the left,
/// a fixed-width control column on the right (`docs/12-ui-design.md` §2).
///
/// Supports optional inline validation messages under the control and
/// top-aligned layouts (long MCP/wasm forms) without duplicating row markup.
pub(super) struct FormRow {
    title: String,
    description: Option<String>,
    control_width: f32,
    control: Option<AnyElement>,
    errors: Vec<(String, bool)>,
    min_height: f32,
    align_start: bool,
}

impl FormRow {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: None,
            control_width: CONTROL_WIDTH,
            control: None,
            errors: Vec::new(),
            min_height: 48.0,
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

    /// Minimum row height (MCP uses 64px rows).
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
        let mut label = div()
            .flex()
            .flex_col()
            .gap(gpui::rems(2.0 / 13.0))
            .flex_1()
            .min_w(gpui::rems(0.0 / 13.0));
        if self.align_start {
            label = label.pt(gpui::rems(6.0 / 13.0));
        }
        let label = label
            .child(
                div()
                    .text_size(p.text(14.0))
                    .line_height(p.text(20.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(self.title)),
            )
            .children(self.description.map(|desc| {
                div()
                    .text_size(p.text(13.0))
                    .line_height(p.text(18.0))
                    .text_color(p.text_muted)
                    .child(SharedString::from(desc))
            }));
        let mut control_col = div()
            .flex()
            .flex_col()
            .items_end()
            .gap(gpui::rems(4.0 / 13.0))
            .w(gpui::rems(self.control_width / 13.0))
            .flex_shrink_0();
        if self.align_start {
            // Top-aligned rows (MCP) anchor controls to a 34px row even when
            // the control itself is shorter (e.g. toggle).
            control_col = control_col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .w_full()
                    .min_h(gpui::rems(CONTROL_HEIGHT / 13.0))
                    .children(self.control),
            );
        } else {
            control_col = control_col.children(self.control);
        }
        let control_col = control_col.children(self.errors.into_iter().map(|(message, is_error)| {
            div()
                .text_size(p.text(13.0))
                .line_height(p.text(18.0))
                .text_color(if is_error { p.danger } else { p.warning })
                .child(SharedString::from(message))
        }));
        let row = div()
            .flex()
            .w_full()
            .gap(gpui::rems(24.0 / 13.0))
            .min_h(gpui::rems(self.min_height / 13.0))
            .py(gpui::rems(8.0 / 13.0));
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

/// Tabby-style underline tab strip (40px row, ≥13px labels, accent underline
/// for the active tab). Reusable by settings pages, MCP and connection modals.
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
            .h(gpui::rems(40.0 / 13.0))
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(p.text(14.0))
            .line_height(p.text(20.0))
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
            Some(width) => tab
                .w(gpui::rems(width / 13.0))
                .justify_center(),
            None => tab.px(gpui::rems(4.0 / 13.0)),
        };
        tab.child(
            div()
                .flex()
                .items_center()
                .gap(gpui::rems(6.0 / 13.0))
                .child(SharedString::from(item.label))
                .children(item.error.then(|| {
                    div()
                        .w(gpui::rems(6.0 / 13.0))
                        .h(gpui::rems(6.0 / 13.0))
                        .rounded_full()
                        .bg(p.danger)
                })),
        )
            .child(
                div()
                    .absolute()
                    .left(gpui::rems(0.0 / 13.0))
                    .right(gpui::rems(0.0 / 13.0))
                    .bottom(gpui::rems(0.0 / 13.0))
                    .h(gpui::rems(2.0 / 13.0))
                    .rounded_full()
                    .bg(if item.active { p.accent } else { p.bg_canvas }),
            )
            .into_any_element()
    });
    div()
        .flex()
        .items_center()
        .gap(gpui::rems(if fixed { 0.0 } else { 20.0 } / 13.0))
        .w_full()
        .border_b_1()
        .border_color(p.border_subtle)
        .children(tabs)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// Shared single-line input styling. `width: None` fills the parent; all
/// heights and font sizes are logical pixels scaled through rem units.
pub(super) struct InputBoxStyle {
    pub id: Option<SharedString>,
    pub width: Option<f32>,
    pub height: f32,
    /// Font size in rem units (`1.0` = 13px baseline).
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
            height: CONTROL_HEIGHT,
            text_size: 1.0,
            invalid: false,
            accent: false,
            mono: false,
            framed: true,
            end_slot: None,
        }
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
    let mut el = div().flex().items_center().min_w(gpui::rems(0.0 / 13.0));
    el = match width {
        Some(width) => el.w(gpui::rems(width / 13.0)),
        None => el.w_full(),
    };
    el = el.h(gpui::rems(height / 13.0));
    if framed {
        el = el
            .px(gpui::rems(10.0 / 13.0))
            .rounded(gpui::rems(RADIUS_SM / 13.0))
            .bg(p.bg_surface)
            .border_1()
            .border_color(if invalid {
                p.danger
            } else if accent {
                p.accent
            } else {
                p.border_default
            });
    }
    el = el
        .text_size(p.text(text_size * 13.0))
        .text_color(p.text_primary);
    if mono {
        el = el.font_family(mono_font());
    }
    let content = div()
        .flex_1()
        .min_w(gpui::rems(0.0 / 13.0))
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
    let mut el = div()
        .flex()
        .flex_col()
        .items_start()
        .min_w(gpui::rems(0.0 / 13.0));
    el = match width {
        Some(width) => el.w(gpui::rems(width / 13.0)),
        None => el.w_full(),
    };
    el = el.h(gpui::rems(height / 13.0));
    if framed {
        el = el
            .px(gpui::rems(10.0 / 13.0))
            .py(gpui::rems(8.0 / 13.0))
            .rounded(gpui::rems(RADIUS_SM / 13.0))
            .bg(p.bg_surface)
            .border_1()
            .border_color(if invalid {
                p.danger
            } else if accent {
                p.accent
            } else {
                p.border_default
            });
    }
    el = el
        .text_size(p.text(text_size * 13.0))
        .text_color(p.text_primary)
        .overflow_hidden();
    if mono {
        el = el.font_family(mono_font());
    }
    let content = div()
        .flex()
        .flex_1()
        .w_full()
        .min_w(gpui::rems(0.0 / 13.0))
        .min_h(gpui::rems(0.0 / 13.0))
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
    let (text, color) = if value.is_empty() {
        (placeholder.to_string(), p.text_muted)
    } else {
        (value.to_string(), p.text_primary)
    };
    let mut el = div().flex().items_center().min_w(gpui::rems(0.0 / 13.0));
    el = match width {
        Some(width) => el.w(gpui::rems(width / 13.0)),
        None => el.w_full(),
    };
    el = el
        .h(gpui::rems(height / 13.0))
        .px(gpui::rems(10.0 / 13.0))
        .rounded(gpui::rems(RADIUS_SM / 13.0))
        .bg(p.bg_surface)
        .border_1()
        .border_color(if invalid { p.danger } else { p.border_default })
        .overflow_hidden();
    if mono {
        el = el.font_family(mono_font());
    }
    el.child(
        div()
            .flex_1()
            .min_w(gpui::rems(0.0 / 13.0))
            .truncate()
            .text_size(p.text(13.0))
            .text_color(color)
            .child(SharedString::from(text)),
    )
    .into_any_element()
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
        .gap(gpui::rems(4.0 / 13.0))
        .w_full()
        .child(input_box(p, entity, width, error.is_some()))
        .children(error.map(|msg| {
            div()
                .text_size(p.text(13.0))
                .line_height(p.text(18.0))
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
        .gap(gpui::rems(8.0 / 13.0))
        .w_full()
        .h(gpui::rems(CONTROL_HEIGHT / 13.0))
        .px(gpui::rems(10.0 / 13.0))
        .rounded(gpui::rems(RADIUS_SM / 13.0))
        .bg(p.bg_surface)
        .border_1()
        .border_color(p.border_default);
    let content = (
        icon("search", 15.0, p.text_secondary),
        div()
            .flex_1()
            .min_w(gpui::rems(0.0 / 13.0))
            .text_size(p.text(13.0))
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
    let knob = if checked {
        div()
            .absolute()
            .right(gpui::rems(3.0 / 13.0))
            .top(gpui::rems(2.0 / 13.0))
            .w(gpui::rems(14.0 / 13.0))
            .h(gpui::rems(14.0 / 13.0))
            .rounded_full()
            .bg(p.text_inverse)
    } else {
        div()
            .absolute()
            .left(gpui::rems(3.0 / 13.0))
            .top(gpui::rems(2.0 / 13.0))
            .w(gpui::rems(14.0 / 13.0))
            .h(gpui::rems(14.0 / 13.0))
            .rounded_full()
            .bg(p.text_secondary)
    };
    div()
        .id(id.clone())
        .accessibility_id(id)
        .test_support()
        .role(Role::Button)
        .aria_selected(checked)
        .relative()
        .flex()
        .items_center()
        .w(gpui::rems(38.0 / 13.0))
        .h(gpui::rems(20.0 / 13.0))
        .flex_shrink_0()
        .rounded_full()
        .bg(if checked { p.accent } else { p.bg_active })
        .border_1()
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
        .gap(gpui::rems(8.0 / 13.0))
        .h(gpui::rems(26.0 / 13.0))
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
                .w(gpui::rems(15.0 / 13.0))
                .h(gpui::rems(15.0 / 13.0))
                .rounded(gpui::rems(RADIUS_SM / 13.0))
                .bg(if checked { p.accent } else { p.bg_canvas })
                .border_1()
                .border_color(if checked { p.accent } else { p.border_strong })
                .child(if checked {
                    icon("check", 12.0, p.text_inverse).into_any_element()
                } else {
                    div().into_any_element()
                }),
        )
        .child(
            div()
                .text_size(p.text(13.0))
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
    let on_select = Rc::new(on_select);
    let options: Vec<(String, bool)> = options;
    let mut children: Vec<AnyElement> = Vec::new();
    for (idx, (label, selected)) in options.into_iter().enumerate() {
        let cb = Rc::clone(&on_select);
        children.push(
            div()
                .id(SharedString::from(format!("{id_prefix}-{idx}")))
                .accessibility_id(format!("{id_prefix}-{idx}"))
                .test_support()
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_selected(selected)
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(gpui::rems(CONTROL_HEIGHT / 13.0))
                .px(gpui::rems(10.0 / 13.0))
                .rounded(gpui::rems(RADIUS_MD / 13.0))
                .text_size(p.text(13.0))
                .text_color(if selected { p.text_inverse } else { p.text_secondary })
                .bg(if selected { p.accent } else { p.bg_surface })
                .border_1()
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
        .gap(gpui::rems(4.0 / 13.0))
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
/// and empty states.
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
    let (bg, border, fg, icon_fg, padding_x, weight) = match variant {
        ButtonVariant::Primary => (
            p.accent,
            p.accent,
            p.text_inverse,
            p.text_inverse,
            14.0,
            FontWeight::MEDIUM,
        ),
        ButtonVariant::Secondary => (
            p.bg_surface,
            p.border_default,
            p.text_primary,
            p.text_secondary,
            12.0,
            FontWeight::NORMAL,
        ),
        ButtonVariant::Danger => (
            p.danger,
            p.danger,
            p.text_inverse,
            p.text_inverse,
            14.0,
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
        .gap(gpui::rems(6.0 / 13.0))
        .h(gpui::rems(CONTROL_HEIGHT / 13.0))
        .px(gpui::rems(padding_x / 13.0))
        .flex_shrink_0()
        .rounded(gpui::rems(RADIUS_MD / 13.0))
        .bg(if enabled { bg } else { p.bg_active })
        .border_1()
        .border_color(if enabled { border } else { p.border_subtle })
        .text_size(p.text(13.0))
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
        el = el.child(icon(
            icon_name,
            14.0,
            if enabled { icon_fg } else { p.text_muted },
        ));
    }
    el = el.child(SharedString::from(label));
    if let Some(trailing) = trailing_icon {
        el = el.child(icon(
            trailing,
            10.0,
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
/// search overlays). Optional tooltip / group-hover reveal / outline states.
#[derive(Clone)]
pub(super) struct IconButtonOptions {
    pub width: f32,
    pub height: f32,
    pub icon_size: f32,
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
            width: 28.0,
            height: 28.0,
            icon_size: 14.0,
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
        icon_size,
        tooltip,
        aria_label,
        active,
        close_hover,
        outlined,
        disabled,
        group_hover,
        window_control_area,
    } = opts;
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
        .w(gpui::rems(width / 13.0))
        .h(gpui::rems(height / 13.0))
        .flex_shrink_0()
        .rounded(gpui::rems(RADIUS_MD / 13.0))
        .cursor_pointer();
    if outlined {
        el = el
            .bg(p.bg_surface)
            .border_1()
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
    el = el.child(icon(icon_name, icon_size, icon_color));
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
        .h(gpui::rems(18.0 / 13.0))
        .px(gpui::rems(6.0 / 13.0))
        .rounded(gpui::rems(RADIUS_SM / 13.0))
        .bg(bg)
        .text_size(p.text(11.0))
        .line_height(p.text(14.0))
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
        .gap(gpui::rems(4.0 / 13.0))
        .flex_shrink_0()
        .px(gpui::rems(6.0 / 13.0))
        .h(gpui::rems(22.0 / 13.0))
        .rounded(gpui::rems(RADIUS_SM / 13.0))
        .bg(p.bg_canvas)
        .text_size(p.text(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.text_primary)
        .child(SharedString::from(label.into()));
    if let Some(icon_name) = icon_name {
        el = el.child(icon(icon_name, 13.0, p.text_primary));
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
        .gap(gpui::rems(8.0 / 13.0))
        .w_full()
        .h(gpui::rems(CONTROL_HEIGHT / 13.0))
        .px(gpui::rems(10.0 / 13.0))
        .rounded(gpui::rems(RADIUS_SM / 13.0))
        .bg(p.bg_surface)
        .border_1()
        .border_color(if open { p.accent } else { p.border_default })
        .cursor_pointer()
        .text_size(p.text(13.0))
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
                .text_size(p.text(13.0))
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
                .child(icon(
                    if open { "chevron-up" } else { "chevron-down" },
                    14.0,
                    p.text_secondary,
                )),
        );
    let mut wrapper = div().flex_shrink_0();
    wrapper = match width {
        Some(width) => wrapper.w(gpui::rems(width / 13.0)),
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
                .px(gpui::rems(10.0 / 13.0))
                .pt(gpui::rems(8.0 / 13.0))
                .pb(gpui::rems(4.0 / 13.0))
                .w_full()
                .truncate()
                .text_size(p.text(13.0))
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
        let mut row = div()
            .id(SharedString::from(format!("{row_id_prefix}-{idx}")))
            .accessibility_id(format!("{row_id_prefix}-{idx}"))
            .test_support()
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_selected(is_selected)
            .flex()
            .items_center()
            .gap(gpui::rems(8.0 / 13.0))
            .w_full()
            .min_h(gpui::rems(
                if item.description.is_some() {
                    44.0
                } else {
                    DROPDOWN_ROW_HEIGHT
                } / 13.0,
            ))
            .px(gpui::rems(8.0 / 13.0))
            .py(gpui::rems(4.0 / 13.0))
            .rounded(gpui::rems(RADIUS_MD / 13.0))
            .text_size(p.text(13.0))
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
                    .w(gpui::rems(14.0 / 13.0))
                    .flex_shrink_0()
                    .child(if is_selected {
                        icon("check", 13.0, p.accent).into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(gpui::rems(1.0 / 13.0))
                    .flex_1()
                    .min_w(gpui::rems(0.0 / 13.0))
                    .child(
                        div()
                            .w_full()
                            .min_w(gpui::rems(0.0 / 13.0))
                            .truncate()
                            .text_size(p.text(13.0))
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
                    .min_w(gpui::rems(0.0 / 13.0))
                    .truncate()
                    .text_size(p.text(12.0))
                    .line_height(p.text(16.0))
                    .text_color(p.text_muted)
                    .child(SharedString::from(desc)),
            );
        }
        row.into_any_element()
    });
    div()
        .id(panel_id.into())
        .w(px(width))
        .max_h(gpui::rems(max_height / 13.0))
        .overflow_y_scroll()
        .p(gpui::rems(DROPDOWN_PADDING / 13.0))
        .flex()
        .flex_col()
        .rounded(gpui::rems(RADIUS_LG / 13.0))
        .bg(p.bg_elevated)
        .border_1()
        .border_color(p.border_default)
        .shadow_md()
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
            DROPDOWN_MAX_HEIGHT,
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
        .gap(gpui::rems(12.0 / 13.0))
        .w_full()
        .h(gpui::rems(52.0 / 13.0))
        .px(gpui::rems(10.0 / 13.0))
        .rounded(gpui::rems(RADIUS_MD / 13.0))
        .cursor_pointer()
        .hover(|style| style.bg(p.bg_hover))
        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| on_click(this, cx)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(gpui::rems(20.0 / 13.0))
                .child(icon(icon_name, 17.0, p.text_secondary)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(gpui::rems(2.0 / 13.0))
                .flex_1()
                .min_w(gpui::rems(0.0 / 13.0))
                .child(
                    div()
                        .text_size(p.text(14.0))
                        .line_height(p.text(20.0))
                        .text_color(p.text_primary)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .text_size(p.text(13.0))
                        .line_height(p.text(18.0))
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
        .gap(gpui::rems(10.0 / 13.0))
        .w_full()
        .py(gpui::rems(36.0 / 13.0))
        .px(gpui::rems(24.0 / 13.0))
        .rounded(gpui::rems(RADIUS_LG / 13.0))
        .bg(p.bg_surface)
        .border_1()
        .border_color(p.border_subtle)
        .child(icon(icon_name, 38.0, p.text_secondary))
        .child(
            div()
                .text_size(p.text(18.0))
                .line_height(p.text(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(SharedString::from(title)),
        )
        .child(
            div()
                .max_w(gpui::rems(520.0 / 13.0))
                .text_size(p.text(13.0))
                .line_height(p.text(19.0))
                .text_color(p.text_muted)
                .child(SharedString::from(description)),
        )
        .children(action.map(|el| div().mt(gpui::rems(6.0 / 13.0)).child(el)))
        .into_any_element()
}

pub(super) fn render_save_status(
    p: &Palette,
    status: super::settings::SaveStatus,
    error: Option<&str>,
) -> Option<AnyElement> {
    use super::settings::SaveStatus;
    let (text, color) = match status {
        SaveStatus::Idle => return None,
        SaveStatus::Dirty => (t("settings.status.unsaved"), p.text_muted),
        SaveStatus::Saving => (t("settings.status.saving"), p.text_secondary),
        SaveStatus::Saved => (t("settings.status.saved"), p.success),
        SaveStatus::Error => (
            error
                .map(str::to_string)
                .unwrap_or_else(|| t("settings.status.error")),
            p.danger,
        ),
    };
    Some(
        div()
            .text_size(p.text(13.0))
            .line_height(p.text(18.0))
            .text_color(color)
            .child(SharedString::from(text))
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Overlays / floating panels
// ---------------------------------------------------------------------------

/// Full-window overlay backdrop (`dim` adds the modal scrim).
pub(super) fn overlay_backdrop(vw: f32, vh: f32, dim: bool) -> Div {
    let bg = if dim {
        Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.48,
        }
    } else {
        Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }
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

/// Floating elevated card chrome (modals, anchored panels, top overlays).
/// All floating surfaces share the same large corner radius.
pub(super) fn elevated_panel(p: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(gpui::rems(RADIUS_LG / 13.0))
        .bg(p.bg_elevated)
        .border_1()
        .border_color(p.border_default)
        .shadow_md()
}


