//! Shared overlays and modal dialog (`docs/12-ui-design.md` §3.6): backdrop,
//! elevated surfaces, toast surface and the reusable `Dialog`.

use std::rc::Rc;

use dotterm_theme::MetricsKey;
use gpui::{
    div, px, relative, AnyElement, App, Context, Div, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, RenderOnce, Rgba, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_kit::base::FocusTrapElement as _;

use super::super::util::{rp, Palette};
use super::super::GuiApp;
use super::controls::{icon_button, IconButtonOptions};
use super::border_w;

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

/// Full-window overlay backdrop (`dim` adds the modal scrim). Shared by
/// `Dialog` and transparent occluding overlays (top pickers, menus).
pub(in crate::gpu_app) fn overlay_backdrop(vw: f32, vh: f32, dim: bool) -> Div {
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
pub(in crate::gpu_app) fn floating_surface(p: &Palette, radius: MetricsKey) -> Div {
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

/// Floating elevated card chrome (modals, anchored panels, popup menus, top
/// overlays); [`Dialog`] shares [`elevated_card`].
pub(in crate::gpu_app) fn elevated_panel(p: &Palette) -> Div {
    elevated_card(p).border_color(p.border_default)
}

/// Shared compact toast surface (single-line notice above the status bar):
/// elevated panel chrome, `metrics.toast.height` / `metrics.toast.max_width`
/// and pointer containment. Callers position it (e.g. absolute bottom-right).
pub(in crate::gpu_app) fn toast_surface(
    p: &Palette,
    id: impl Into<SharedString>,
) -> gpui::Stateful<Div> {
    elevated_panel(p)
        .id(id.into())
        .flex_row()
        .items_center()
        .h(p.metric_rem(MetricsKey::ToastHeight))
        .max_w(p.metric_rem(MetricsKey::ToastMaxWidth))
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .pl(p.metric_rem(MetricsKey::SpaceSm))
        .pr(p.metric_rem(MetricsKey::SpaceXs))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Where a [`Dialog`] is placed on screen.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::gpu_app) enum DialogPlacement {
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
pub(in crate::gpu_app) enum DialogWidth {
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

/// Backdrop mouse-down handler for trigger-aware overlays: receives the press
/// position so callers can ignore clicks on their own trigger button (e.g. the
/// top-bar selector button) while still closing on outside clicks.
type DialogBackdropCallback =
    Rc<dyn Fn(&mut GuiApp, &gpui::MouseDownEvent, &mut Window, &mut Context<GuiApp>)>;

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
/// - **Focus**: the card is wrapped in `gpui_base`'s focus trap
///   (`FocusTrapElement::focus_trap`), receives initial focus when the dialog
///   opens unless a child control already holds focus, and paints a
///   `p.focus_ring` border when focus-visible; Tab/Shift+Tab cycle inside the
///   dialog instead of leaking to the page underneath. App-level focus restore
///   on close follows the existing close callbacks.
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
pub(in crate::gpu_app) struct Dialog {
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
    on_backdrop: Option<DialogBackdropCallback>,
}

/// Per-dialog focus state retained across consecutive rendered frames:
/// a stable focus handle for the focus trap and whether initial focus has been
/// requested since the dialog opened.
struct DialogFocusState {
    focus: gpui::FocusHandle,
    auto_focused: bool,
}

/// Dialog card host: wraps the card in `gpui_base`'s focus trap and moves
/// initial focus into the dialog when it opens (unless a child already holds
/// focus, e.g. the password prompt input).
#[derive(IntoElement)]
struct DialogHost {
    p: Palette,
    id: SharedString,
    title: Option<String>,
    width_rem: gpui::Rems,
    max_height: f32,
    card_children: Vec<AnyElement>,
    backdrop: gpui::Stateful<Div>,
}

impl RenderOnce for DialogHost {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let state = window.use_keyed_state(
            SharedString::from(format!("{id}-dialog-focus")),
            cx,
            |_, cx| DialogFocusState {
                focus: cx.focus_handle(),
                auto_focused: false,
            },
        );
        let (focus, focus_now) = state.update(cx, |state, _| {
            if state.auto_focused {
                (state.focus.clone(), false)
            } else {
                state.auto_focused = true;
                (state.focus.clone(), true)
            }
        });
        if focus_now {
            let focus = focus.clone();
            window.defer(cx, move |window, cx| {
                if !focus.contains_focused(window, cx) {
                    focus.focus(window, cx);
                }
            });
        }
        let p = self.p;
        let mut card = elevated_card(&p)
            .id(id.clone())
            .w(self.width_rem)
            .max_w(relative(1.0))
            .max_h(rp(self.max_height))
            .border_color(p.border_subtle)
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .role(Role::Dialog);
        if let Some(title) = self.title {
            card = card.aria_label(title);
        }
        let card = card
            .focus_visible(move |style| style.border_color(p.focus_ring))
            .children(self.card_children)
            .focus_trap(id, &focus);
        let backdrop = self.backdrop;
        backdrop.child(card).into_any_element()
    }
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
            on_backdrop: None,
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

    /// Selects [`DialogPlacement::Top`] with a top inset in window logical
    /// pixels (already scaled, e.g. `GuiApp::top_bar_height()`). The value is
    /// applied directly as `px(offset)` and never rem-scaled a second time.
    pub fn top(mut self, offset: f32) -> Self {
        self.placement = DialogPlacement::Top;
        self.top_offset = offset;
        self
    }

    /// Maximum height budget (base logical px) for scrollable dialog body
    /// content inside a dialog capped at `metrics.dialog.max_height`.
    /// Subtracts the fixed header, the footer when present, vertical body
    /// padding and any fixed body chrome (tab strip, search row); floors at two
    /// list rows. Replaces per-dialog `max_h` arithmetic.
    pub fn body_max_height(p: &Palette, has_footer: bool, extra_chrome: f32) -> f32 {
        let mut inner = p.metric(MetricsKey::DialogMaxHeight)
            - p.metric(MetricsKey::DialogHeaderHeight)
            - p.metric(MetricsKey::DialogPaddingY) * 2.0
            - extra_chrome;
        if has_footer {
            inner -= p.metric(MetricsKey::DialogFooterHeight);
        }
        inner.max(p.metric(MetricsKey::ListRowHeight) * 2.0)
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

    /// Trigger-aware backdrop mouse-down handler. When set (and backdrop
    /// closing is enabled) it replaces the default `on_close` backdrop click,
    /// receiving the press position so clicks on the overlay's trigger can be
    /// ignored instead of closing/reopening. The header close button still uses
    /// [`Dialog::on_close`].
    pub fn on_backdrop(
        mut self,
        handler: impl Fn(&mut GuiApp, &gpui::MouseDownEvent, &mut Window, &mut Context<GuiApp>)
            + 'static,
    ) -> Self {
        self.on_backdrop = Some(Rc::new(handler));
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
            on_backdrop,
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
        let title_a11y = title_text.clone();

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

        let mut card_children: Vec<AnyElement> = Vec::new();
        if header_has_content {
            card_children.push(header.into_any_element());
        }
        if !body_is_empty {
            card_children.push(body_el.into_any_element());
        }
        if !footer_is_empty {
            card_children.push(footer_el.into_any_element());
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
                if top_offset > 0.0 {
                    // `top_offset` is already window logical px (callers pass
                    // `GuiApp::top_bar_height()`), so never rem-scale it again.
                    backdrop.pt(px(top_offset))
                } else {
                    backdrop.pt(p.metric_rem(MetricsKey::SpaceXl))
                }
            }
        };
        if close_on_backdrop {
            if let Some(handler) = on_backdrop {
                backdrop = backdrop.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        handler(this, event, window, cx)
                    }),
                );
            } else if let Some(handler) = on_close {
                backdrop = backdrop.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        handler(this, window, cx)
                    }),
                );
            }
        }
        DialogHost {
            p: *p,
            id,
            title: title_a11y,
            width_rem,
            max_height,
            card_children,
            backdrop,
        }
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_theme::ThemeRegistry;

    fn test_palette() -> Palette {
        let registry = ThemeRegistry::with_builtins();
        let theme = registry.resolve("graphite-dark").expect("graphite-dark");
        Palette::from_theme(&theme)
    }

    #[test]
    fn dialog_top_offset_is_window_pixels_not_rem_scaled() {
        let dialog = Dialog::new("top-dialog").top(43.7);
        assert_eq!(dialog.placement, DialogPlacement::Top);
        assert_eq!(dialog.top_offset, 43.7);
        // `GuiApp::top_bar_height()` is already scaled; render must consume the
        // offset directly as px instead of rem-scaling it a second time.
        let source = include_str!("dialog.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        assert!(prod.contains("backdrop.pt(px(top_offset))"));
        assert!(!prod.contains("rp(top_offset)"));
    }

    #[test]
    fn body_max_height_subtracts_dialog_chrome() {
        let p = test_palette();
        let no_footer = Dialog::body_max_height(&p, false, 0.0);
        let with_footer = Dialog::body_max_height(&p, true, 0.0);
        assert_eq!(
            no_footer - with_footer,
            p.metric(MetricsKey::DialogFooterHeight)
        );
        assert_eq!(
            with_footer,
            p.metric(MetricsKey::DialogMaxHeight)
                - p.metric(MetricsKey::DialogHeaderHeight)
                - p.metric(MetricsKey::DialogFooterHeight)
                - p.metric(MetricsKey::DialogPaddingY) * 2.0
        );
        let with_tabs = Dialog::body_max_height(&p, true, p.metric(MetricsKey::TabHeight));
        assert_eq!(with_footer - with_tabs, p.metric(MetricsKey::TabHeight));
    }

    #[test]
    fn dialog_stores_trigger_aware_backdrop_handler() {
        let dialog = Dialog::new("trigger-overlay").on_backdrop(|_, _, _, _| {});
        assert!(dialog.on_backdrop.is_some());
        assert!(dialog.on_close.is_none());
    }

    #[test]
    fn dialog_card_uses_gpui_base_focus_trap_and_focus_ring() {
        let source = include_str!("dialog.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        assert!(prod.contains("use gpui_kit::base::FocusTrapElement as _;"));
        assert!(prod.contains("window.use_keyed_state("));
        assert!(prod.contains("focus.contains_focused(window, cx)"));
        assert!(prod.contains(".focus_visible(move |style| style.border_color(p.focus_ring))"));
        assert!(prod.contains(".focus_trap(id, &focus)"));
        // Existing stable ids and close/backdrop semantics remain intact.
        assert!(prod.contains("format!(\"{}-backdrop\", id)"));
        assert!(prod.contains("format!(\"{}-close\", id)"));
        assert!(prod.contains("close_on_backdrop"));
        assert!(prod.contains("on_backdrop"));
    }
}
