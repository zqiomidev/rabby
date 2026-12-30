//! Anchored select triggers/dropdown panels and shared popup menu rows.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use rabby_theme::MetricsKey;
use gpui::{
    div, px, AnyElement, Bounds, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, Pixels, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use gpui_kit::base::Button as BaseButton;
use gpui_kit::TestSupportExt as _;

use super::super::icons::ui_icon_inline;
use super::super::settings::SettingsDropdownKind;
use super::super::util::{rp, tip, Palette};
use super::super::GuiApp;
use super::border_w;
use super::dialog::{elevated_panel, floating_surface};

/// Anchored select trigger shared by settings pages, connection forms and
/// page-level filters: same height as inputs, current value + chevron, open
/// state reflected via accent border and `aria_expanded`.
///
/// Built on `gpui_base::Button` for keyboard focus and Enter/Space activation
/// (`focus_visible` border uses `p.focus_ring`). The trigger's window bounds
/// are recorded during prepaint so the dropdown panel can attach directly below
/// it with the same width. `width: None` fills the parent column; `muted`
/// renders placeholder text.
pub(in crate::gpu_app) fn anchored_select<K>(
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
    // One toggle path per press: pointer presses toggle on mouse-down (the
    // occluding backdrop and the trigger hitbox are mutually exclusive within
    // a single hit-test snapshot), while click activation is reserved for
    // keyboard/touch so mouse-up can never undo or repeat the press.
    let on_toggle: Rc<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)> = Rc::new(on_toggle);
    let toggle_press = Rc::clone(&on_toggle);
    let toggle_click = Rc::clone(&on_toggle);
    let trigger = BaseButton::new(id.clone())
        .accessibility_id(id)
        .accessibility_label(label.clone())
        .aria_expanded(open)
        .disabled(disabled)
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
        .line_height(p.text_metric(MetricsKey::LineHeightBody))
        .text_color(if disabled || muted {
            p.text_muted
        } else {
            p.text_primary
        })
        .opacity(if disabled { 0.6 } else { 1.0 })
        .focus_visible(move |style| style.border_color(p.focus_ring))
        .hover(move |style| style.border_color(if open { p.accent } else { p.border_strong }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &gpui::MouseDownEvent, _window, cx| {
                if !disabled {
                    toggle_press(this, cx);
                }
            }),
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, _window, cx| {
            if !disabled && !matches!(event, ClickEvent::Mouse(_)) {
                toggle_click(this, cx);
            }
        }))
        .child(
            div()
                .flex_1()
                .min_w(gpui::rems(0.0 / 13.0))
                .truncate()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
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
pub(in crate::gpu_app) struct DropdownItem {
    pub label: String,
    pub description: Option<String>,
    pub selected: bool,
    pub header: bool,
}

/// Shared anchored dropdown panel body (no backdrop). Used by the settings
/// pages, connection modal selects and the default-profile picker.
pub(in crate::gpu_app) fn dropdown_panel(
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
            // Section headers must keep their own intrinsic height when the
            // panel hits `dropdown.max_height` and scrolls; without
            // `flex_shrink_0` flexbox compresses them into thin lines.
            return div()
                .px(p.metric_rem(MetricsKey::DropdownRowPaddingX))
                .pt(p.metric_rem(MetricsKey::SpaceSm))
                .pb(p.metric_rem(MetricsKey::SpaceXs))
                .w_full()
                .flex_shrink_0()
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
        let description = item.description.clone();
        let callback = Rc::clone(&on_select);
        let has_description = description.is_some();
        let row_height = if has_description {
            p.metric(MetricsKey::DropdownRowHeightDescription)
        } else {
            p.metric(MetricsKey::DropdownRowHeight)
        };
        // Two-line rows fit label (20) + gap (2) + description (18) plus 2px
        // vertical padding inside `dropdown.row_height_description` (44), so a
        // five-item select still fits `dropdown.max_height` without scrolling.
        let row_padding_y = if has_description {
            MetricsKey::SpaceXxs
        } else {
            MetricsKey::DropdownRowPaddingY
        };
        let mut text_col = div()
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
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .font_weight(if is_selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(p.text_primary)
                    .child(SharedString::from(label.clone())),
            );
        if let Some(desc) = description {
            text_col = text_col.child(
                div()
                    .w_full()
                    .min_w(rp(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(desc)),
            );
        }
        let row = BaseButton::new(SharedString::from(format!("{row_id_prefix}-{idx}")))
            .accessibility_id(format!("{row_id_prefix}-{idx}"))
            .accessibility_label(label.clone())
            .aria_selected(is_selected)
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .flex_shrink_0()
            .min_h(rp(row_height))
            .px(p.metric_rem(MetricsKey::DropdownRowPaddingX))
            .py(p.metric_rem(row_padding_y))
            .rounded(p.metric_rem(MetricsKey::RadiusSm))
            .text_size(p.text_metric(MetricsKey::TextBody))
            .text_color(p.text_primary)
            .bg(if is_highlighted {
                p.bg_hover
            } else {
                p.bg_elevated
            })
            .border(border_w(p))
            .border_color(if is_highlighted {
                p.bg_hover
            } else {
                p.bg_elevated
            })
            .cursor_pointer()
            .focus_visible(move |style| style.border_color(p.focus_ring))
            .hover(move |style| style.bg(p.bg_hover))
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
            .child(text_col);
        row.into_any_element()
    });
    let max_height = if max_height > 0.0 {
        max_height
    } else {
        p.metric(MetricsKey::DropdownMaxHeight)
    };
    // Wrap all rows/headers in a non-shrinking inner column: the outer panel
    // owns `max_h` + scrolling, so the inner column keeps its natural height
    // and flexbox never squeezes headers or rows.
    let rows = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .children(rows);
    floating_surface(p, MetricsKey::RadiusMd)
        .id(panel_id.into())
        .test_support()
        .w(px(width))
        .max_h(rp(max_height))
        .overflow_y_scroll()
        .p(p.metric_rem(MetricsKey::DropdownPadding))
        .border_color(p.border_default)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(rows)
        .into_any_element()
}

impl GuiApp {
    pub(in crate::gpu_app) fn select_dropdown(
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
    pub(in crate::gpu_app) fn select_dropdown_panel(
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

/// Shared popup menu surface: elevated panel chrome, tokenized `menu.padding`
/// and popup click containment. Callers position/size the returned container
/// and append [`menu_row`] children.
pub(in crate::gpu_app) fn menu_panel(
    p: &Palette,
    id: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    elevated_panel(p)
        .id(id.into())
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .p(p.metric_rem(MetricsKey::MenuPadding))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// One popup menu entry: inline 16px icon (or caller-supplied leading widget),
/// label, optional trailing widget (shortcut badge, close button, ...) and
/// optional tooltip. Row height/padding come from `metrics.menu.*`.
pub(in crate::gpu_app) struct MenuRow {
    id: SharedString,
    label: String,
    icon: Option<String>,
    icon_color: Option<Rgba>,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
    selected: bool,
    muted: bool,
    tooltip: Option<String>,
    radius: Option<MetricsKey>,
    on_click: Option<Box<dyn Fn(&mut GuiApp, &mut Window, &mut Context<GuiApp>) + 'static>>,
}

impl MenuRow {
    pub fn new(id: impl Into<SharedString>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            icon_color: None,
            leading: None,
            trailing: None,
            selected: false,
            muted: false,
            tooltip: None,
            radius: Some(MetricsKey::RadiusSm),
            on_click: None,
        }
    }

    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    pub fn icon_color(mut self, color: Rgba) -> Self {
        self.icon_color = Some(color);
        self
    }

    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn rounded_md(mut self) -> Self {
        self.radius = Some(MetricsKey::RadiusMd);
        self
    }

    pub fn unrounded(mut self) -> Self {
        self.radius = None;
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

/// Shared popup menu row (bottom menu, terminal context menu, plugin "more"
/// menu, tab overflow rows and new-config menu). Keeps inline 16 icons,
/// `menu.row_height` rows, consistent hover/selected surfaces and optional
/// tooltip/trailing elements.
pub(in crate::gpu_app) fn menu_row(p: &Palette, row: MenuRow, cx: &mut Context<GuiApp>) -> AnyElement {
    let MenuRow {
        id,
        label,
        icon,
        icon_color,
        leading,
        trailing,
        selected,
        muted,
        tooltip,
        radius,
        on_click,
    } = row;
    let mut el = BaseButton::new(id.clone())
        .accessibility_id(id)
        .accessibility_label(label.clone())
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .min_h(p.metric_rem(MetricsKey::MenuRowHeight))
        .px(p.metric_rem(MetricsKey::DropdownRowPaddingX))
        .py(p.metric_rem(MetricsKey::DropdownRowPaddingY))
        .text_size(p.text_metric(MetricsKey::TextBody))
        .line_height(p.text_metric(MetricsKey::LineHeightBody))
        .text_color(if muted { p.text_muted } else { p.text_primary })
        .bg(if selected { p.bg_active } else { p.bg_elevated })
        .border(border_w(p))
        .border_color(if selected { p.bg_active } else { p.bg_elevated })
        .cursor_pointer()
        .focus_visible(move |style| style.border_color(p.focus_ring))
        .hover(move |style| style.bg(p.bg_hover));
    if let Some(radius) = radius {
        el = el.rounded(p.metric_rem(radius));
    }
    if let Some(handler) = on_click {
        el = el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            handler(this, window, cx);
        }));
    }
    if let Some(leading) = leading {
        el = el.child(leading);
    }
    if let Some(icon) = icon {
        el = el.child(ui_icon_inline(
            &icon,
            p,
            icon_color.unwrap_or(p.text_secondary),
        ));
    }
    el = el.child(
        div()
            .flex_1()
            .min_w(rp(0.0))
            .truncate()
            .text_size(p.text_metric(MetricsKey::TextBody))
            .line_height(p.text_metric(MetricsKey::LineHeightBody))
            .text_color(if muted { p.text_muted } else { p.text_primary })
            .child(SharedString::from(label)),
    );
    if let Some(trailing) = trailing {
        el = el.child(trailing);
    }
    match tooltip {
        Some(text) => tip(el, text, p).into_any_element(),
        None => el.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dropdown_trigger_rows_and_menu_rows_use_gpui_base_buttons() {
        let source = include_str!("dropdown.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        assert!(prod.contains("use gpui_kit::base::Button as BaseButton;"));
        assert_eq!(prod.matches("BaseButton::new(").count(), 3);
        assert!(prod.contains(".focus_visible(move |style| style.border_color(p.focus_ring))"));
        // Public signatures and UIA ids used by callers/e2e stay unchanged.
        assert!(prod.contains("pub(in crate::gpu_app) fn anchored_select<K>"));
        assert!(prod.contains("K: Copy + Eq + Hash + 'static"));
        assert!(prod.contains("format!(\"{row_id_prefix}-{idx}\")"));
        assert!(prod.contains("pub(in crate::gpu_app) fn dropdown_panel("));
        assert!(prod.contains("pub(in crate::gpu_app) fn menu_panel("));
        assert!(prod.contains("pub(in crate::gpu_app) fn menu_row("));
    }

    #[test]
    fn dropdown_panel_stacks_description_below_label() {
        let source = include_str!("dropdown.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        let panel = prod
            .split("pub(in crate::gpu_app) fn dropdown_panel(")
            .nth(1)
            .and_then(|rest| rest.split("impl GuiApp").next())
            .expect("dropdown_panel body");
        // Both label and optional description live inside one vertical text
        // column (`text_col`), so long descriptions no longer sit beside the
        // label as a sibling and squeeze/truncate it to zero width.
        assert!(panel.contains("let mut text_col = div()"));
        assert!(panel.contains(".flex_col()"));
        assert!(panel.contains("text_col = text_col.child("));
        assert!(panel.contains(".child(text_col)"));
        assert!(!panel.contains("row = row.child("));
        assert!(panel.contains("text_color(p.text_primary)"));
        assert!(panel.contains("text_color(p.text_secondary)"));
        assert!(panel.contains("MetricsKey::DropdownRowHeightDescription"));
        assert!(panel.contains("MetricsKey::SpaceXxs"));
    }

    #[test]
    fn dropdown_panel_keeps_headers_and_rows_from_shrinking() {
        let source = include_str!("dropdown.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        let panel = prod
            .split("pub(in crate::gpu_app) fn dropdown_panel(")
            .nth(1)
            .and_then(|rest| rest.split("impl GuiApp").next())
            .expect("dropdown_panel body");
        // Header rows carry `flex_shrink_0` so a max-height panel never
        // compresses group titles into thin lines.
        let header = panel
            .split("if item.header {")
            .nth(1)
            .and_then(|rest| rest.split("let is_highlighted").next())
            .expect("header row body");
        assert!(header.contains(".flex_shrink_0()"));
        // Option rows do not shrink inside the internal column, and the whole
        // column is a non-shrinking child of the scroll container.
        assert!(panel.contains(".w_full()\n            .flex_shrink_0()\n            .min_h(rp(row_height))"));
        assert!(panel.contains("let rows = div()\n        .flex()\n        .flex_col()\n        .flex_shrink_0()\n        .w_full()\n        .children(rows);"));
        assert!(panel.contains(".overflow_y_scroll()"));
        assert!(panel.contains(".child(rows)"));
    }

    #[test]
    fn select_trigger_and_menu_rows_define_body_line_height() {
        // BaseButton sets a neutral 1.0 line height; every text-bearing
        // trigger/row must refine it to line_height.body (20px) so descenders
        // (g/y/p/q, e.g. "English") are not clipped by the control box.
        let source = include_str!("dropdown.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        let trigger = prod
            .split("let trigger = BaseButton::new(id.clone())")
            .nth(1)
            .and_then(|rest| rest.split("let mut wrapper").next())
            .expect("anchored_select trigger");
        assert!(trigger.contains(".line_height(p.text_metric(MetricsKey::LineHeightBody))"));
        let menu_row = prod
            .split("pub(in crate::gpu_app) fn menu_row(")
            .nth(1)
            .expect("menu_row body");
        assert!(menu_row.contains(".line_height(p.text_metric(MetricsKey::LineHeightBody))"));
    }

    #[test]
    fn anchored_select_toggles_once_on_mouse_down_and_click_is_keyboard_only() {
        let source = include_str!("dropdown.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        let trigger = prod
            .split("pub(in crate::gpu_app) fn anchored_select<K>(")
            .nth(1)
            .and_then(|rest| rest.split("struct DropdownItem").next())
            .expect("anchored_select body");
        // Press toggles; click activation skips mouse clicks so the same press
        // can never toggle twice or reopen after the backdrop closed.
        assert!(trigger.contains(".on_mouse_down(\n            MouseButton::Left,"));
        assert!(trigger.contains("toggle_press(this, cx)"));
        assert!(trigger.contains("matches!(event, ClickEvent::Mouse(_))"));
        assert!(trigger.contains("toggle_click(this, cx)"));
        // Shared single-source toggle closure drives both entry points.
        assert!(trigger.contains("let on_toggle: Rc<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)> = Rc::new(on_toggle);"));
    }
}
