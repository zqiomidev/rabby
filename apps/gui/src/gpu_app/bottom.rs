//! tmux-style bottom command dock: a flat, edge-to-edge panel with two stacked
//! regions — bracketed monospace quick commands on top and the borderless
//! command input below. Enter sends, Shift+Enter inserts a newline; there is no
//! send button and no persistent key-hint strip. Quick commands can be
//! added/edited through one shared two-field dialog (name + command). Resizable
//! 96–320 px (default 108 px), hideable from the top bar; the segmented status
//! bar below owns identity/actions. The quiet notice toast lives here too.

use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use dotterm_theme::MetricsKey;
use dotterm_ui_kit::layout;

use super::icons::{ui_icon_inline, IconTier};
use super::settings_widgets::{
    elevated_panel, field_label, icon_button, input_box_styled, primary_button, secondary_button,
    textarea_box, Dialog, DialogWidth, IconButtonOptions, InputBoxStyle,
};
use super::util::{mono_font, rp, status_dot, tip, DragGhost};
use super::{DragKind, GuiApp, NoticeKind};
use crate::i18n::{t, t_args};
use crate::quickbar_logic::draft_args_hint;

impl GuiApp {
    pub(super) fn toggle_bottom_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active_id) = self.active_session_id() else {
            return;
        };
        let visible = self.quick_commands_store.toggle_visible(&active_id);
        if let Some(session) = self.sessions.get_mut(&active_id) {
            session.bottom_bar_visible = visible;
        }
        self.bottom_menu_open = false;
        self.sync_command_rows(cx);
        if visible {
            self.focus_command_input(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    pub(super) fn render_bottom_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let bottom_height = self.settings.layout.bottom_bar_height as f32;
        let draft = self
            .command_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_else(|| self.quick_bar.draft.clone());

        // Quick-command area: Profile chips, or two built-in fallbacks when the
        // active Profile defines none. `+` opens the add dialog.
        let chips: Vec<(String, String, bool, bool, String)> = self
            .display_quick_chips()
            .into_iter()
            .map(|chip| (chip.id, chip.label, chip.needs_args, chip.confirm, chip.template))
            .collect();
        let mut chip_elements: Vec<AnyElement> = Vec::new();
        for (chip_id, label, needs_args, confirm, template) in chips {
            let click_id = chip_id.clone();
            let edit_id = chip_id.clone();
            let applied = self.applied_chip.as_deref() == Some(chip_id.as_str());
            let direct = !needs_args && !confirm && !template.contains("${");
            let preview = template.lines().next().unwrap_or("").to_string();
            let mut chip_tip = if direct {
                t_args("bottom.click_send", &[("cmd", preview)])
            } else {
                t_args("bottom.click_fill", &[("cmd", preview)])
            };
            if needs_args || template.contains("${") {
                chip_tip.push_str(&t("bottom.needs_args"));
            }
            if confirm {
                chip_tip.push_str(&t("bottom.needs_confirm"));
            }
            chip_tip.push_str(&t("bottom.right_click_edit"));
            let safe_id = chip_id.replace(':', "-");
            let chip = div()
                .id(SharedString::from(format!("chip-{safe_id}")))
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .items_center()
                .h(p.metric_rem(MetricsKey::ChipHeight))
                .px(p.metric_rem(MetricsKey::ChipPaddingX))
                .flex_shrink_0()
                .rounded(p.metric_rem(MetricsKey::RadiusMd))
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(if applied { p.accent } else { p.border_default })
                .bg(if applied { p.bg_active } else { p.bg_elevated })
                .cursor_pointer()
                .font_family(mono_font())
                .text_size(p.text_metric(MetricsKey::ChipFontSize))
                .text_color(if applied { p.accent } else { p.text_primary })
                .hover(|s| s.bg(p.bg_hover).border_color(p.border_strong).text_color(p.text_primary))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.on_chip_click(click_id.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        this.open_quick_edit_dialog(&edit_id, window, cx);
                    }),
                )
                .child(SharedString::from(label));
            chip_elements.push(tip(chip, chip_tip, &p).into_any_element());
        }

        // Parameter hints for `${arg}` placeholders (only while relevant).
        let params: Vec<String> = self
            .active_profile_id()
            .and_then(|id| self.profile_meta.get(&id))
            .map(|meta| {
                let mut all: Vec<String> = Vec::new();
                for chip in &meta.quick_commands {
                    for name in meta.params_for(&chip.id) {
                        if !all.contains(name) {
                            all.push(name.clone());
                        }
                    }
                }
                all
            })
            .unwrap_or_default();
        let args_hint = draft_args_hint(&draft, &params);

        let quick_add_anchor = self.quick_add_anchor.clone();
        let add_size = p.metric(MetricsKey::IconButtonSize);
        let add_button = div()
            .flex_shrink_0()
            .on_children_prepainted(move |bounds, _window, _cx| {
                if let Some(bounds) = bounds.first() {
                    *quick_add_anchor.borrow_mut() = Some(*bounds);
                }
            })
            .child(icon_button(
                &p,
                "quick-add",
                "plus",
                IconButtonOptions {
                    width: add_size,
                    height: add_size,
                    tooltip: Some(t("bottom.add_quick")),
                    aria_label: Some(t("bottom.add_quick")),
                    outlined: true,
                    ..Default::default()
                }
                .tier(IconTier::Nav),
                cx,
                |this, window, cx| {
                    if this.quick_dialog.is_some() {
                        this.close_quick_dialog(window, cx);
                    } else {
                        this.open_quick_add_dialog(window, cx);
                    }
                },
            ));

        let quick_row = div()
            .h(rp(layout::QUICK_COMMANDS_ROW_HEIGHT as f32))
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .flex_shrink_0()
            .border_b(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceXxs))
                    .flex_1()
                    .min_w(rp(0.0))
                    .overflow_hidden()
                    .children(chip_elements),
            )
            .children(args_hint.map(|hint| {
                div()
                    .flex_shrink_0()
                    .px(p.metric_rem(MetricsKey::BadgePaddingX))
                    .py(p.metric_rem(MetricsKey::SpaceXxs))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .font_family(mono_font())
                    .text_color(p.warning)
                    .child(SharedString::from(hint))
            }))
            .child(add_button);

        let command_input = self.command_input.clone();
        let show_input = self.quick_commands_store.show_input();
        let input_row = div()
            .flex()
            .flex_1()
            .min_h(rp(0.0))
            .items_start()
            .px(p.metric_rem(MetricsKey::InputPaddingX))
            .py(p.metric_rem(MetricsKey::InputPaddingY))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.bottom_menu_open = true;
                    this.term_menu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .h_full()
                    .overflow_hidden()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .text_color(p.text_primary)
                    .children(command_input.map(|input| super::util::textarea_widget(&input))),
            );

        // Flat dock flush to the main column/status bar (tmux-style); the
        // segmented status bar below owns identity, traffic and session actions.
        div()
            .id("bottom-shell")
            .w_full()
            .flex_shrink_0()
            .child(
                div()
                    .id("bottom-bar")
                    .key_context("CommandBar")
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .h(rp(bottom_height))
                    .bg(p.bg_surface)
                    .border_t(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_subtle)
                    .overflow_hidden()
                    // Top resize handle (drag 96–320 px, double click resets to default).
                    .child(
                        div()
                            .id("bottom-resizer")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(p.metric_rem(MetricsKey::SpaceXs))
                            .w_full()
                            .cursor_row_resize()
                            .hover(|s| s.bg(p.accent))
                            .on_drag(DragKind::BottomBarResize, move |_drag, _offset, _window, cx| {
                                cx.new(|_| DragGhost::resize(&p))
                            })
                            .on_click(cx.listener(|this, ev: &ClickEvent, _window, cx| {
                                if ev.click_count() >= 2 {
                                    this.settings
                                        .layout
                                        .set_bottom_bar_height(layout::BOTTOM_BAR_DEFAULT_HEIGHT);
                                    this.mark_settings_dirty();
                                    this.sync_command_rows(cx);
                                    this.save_settings_now(cx);
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .w(p.metric_rem(MetricsKey::IconButtonSize))
                                    .h(p.metric_rem(MetricsKey::SpaceXxs))
                                    .rounded_full()
                                    .bg(p.border_subtle),
                            ),
                    )
                    .child(quick_row)
                    .children(show_input.then_some(input_row)),
            )
            .into_any_element()
    }

    pub(super) fn render_quick_dialog_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.quick_dialog.clone()?;
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let title = if dialog.edit_id.is_some() {
            t("bottom.dialog_edit_title")
        } else {
            t("bottom.dialog_add_title")
        };
        let can_save = !dialog.busy
            && !dialog.name.trim().is_empty()
            && !dialog.command.trim().is_empty();
        let error = dialog.error.clone();
        let name_input = self.quick_name_input.clone();
        let command_input = self.quick_command_input.clone();

        let mut body = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .child(field_label(t("settings.quick_commands.field.name"), &p))
                    .child(input_box_styled(
                        &p,
                        name_input,
                        InputBoxStyle {
                            id: Some("quick-dialog-name".into()),
                            ..Default::default()
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .child(field_label(t("settings.quick_commands.field.command"), &p))
                    .child(textarea_box(
                        &p,
                        command_input,
                        InputBoxStyle {
                            id: Some("quick-dialog-command".into()),
                            ..Default::default()
                        },
                    )),
            );
        if let Some(message) = error {
            body = body.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        Some(
            Dialog::new("quick-dialog")
                .title(title)
                .width(DialogWidth::Medium)
                .body(body)
                .footer_items([
                    secondary_button(
                        &p,
                        "quick-dialog-cancel",
                        t("bottom.cancel"),
                        None,
                        cx,
                        |this, window, cx| this.close_quick_dialog(window, cx),
                    ),
                    primary_button(
                        &p,
                        "quick-dialog-save",
                        t("bottom.save"),
                        None,
                        can_save,
                        cx,
                        |this, window, cx| this.submit_quick_dialog(window, cx),
                    ),
                ])
                .on_close(|this, window, cx| this.close_quick_dialog(window, cx))
                .render(&p, vw, vh, cx),
        )
    }

    pub(super) fn render_bottom_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.bottom_menu_open {
            return None;
        }
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let bottom_h = self.bottom_chrome_height();
        let menu_w = p.metric(MetricsKey::NavWidth);
        let menu_h = p.metric(MetricsKey::DropdownRowHeight)
            + p.metric(MetricsKey::DropdownPadding) * 2.0;
        let margin = p.metric(MetricsKey::SpaceSm);
        let left = (vw - menu_w - margin).max(margin);
        let top = (vh - bottom_h - menu_h - margin).max(margin);
        let draft_empty = self
            .command_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().is_empty())
            .unwrap_or_else(|| self.quick_bar.draft.trim().is_empty());
        Some(
            div()
                .id("bottom-menu-backdrop")
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.bottom_menu_open = false;
                        this.term_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.bottom_menu_open = false;
                        this.term_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    elevated_panel(&p)
                        .id("bottom-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(menu_w))
                        .p(p.metric_rem(MetricsKey::DropdownPadding))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .id("bottom-menu-save-quick")
                                .flex()
                                .items_center()
                                .px(p.metric_rem(MetricsKey::DropdownRowPaddingX))
                                .py(p.metric_rem(MetricsKey::DropdownRowPaddingY))
                                .min_h(p.metric_rem(MetricsKey::DropdownRowHeight))
                                .rounded(p.metric_rem(MetricsKey::RadiusSm))
                                .text_size(p.text_metric(MetricsKey::TextBody))
                                .text_color(if draft_empty { p.text_muted } else { p.text_primary })
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_hover))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.bottom_menu_open = false;
                                    this.open_quick_add_dialog(window, cx);
                                }))
                                .child(SharedString::from(t("bottom.save_as_quick"))),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_notice_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let p = self.palette();
        let (color, icon_name) = match notice.kind {
            NoticeKind::Info => (p.info, None),
            NoticeKind::Success => (p.success, Some("check")),
            NoticeKind::Warning => (p.warning, Some("alert")),
            NoticeKind::Error => (p.danger, Some("alert")),
        };
        let text = notice.text.clone();
        // Sits just above the tmux-style status bar in the bottom-right corner.
        let bottom_offset = self.bottom_chrome_height() + p.metric(MetricsKey::SpaceSm);
        let lead = match icon_name {
            Some(name) => ui_icon_inline(name, &p, color).into_any_element(),
            None => status_dot(color, p.metric(MetricsKey::TabDot)).into_any_element(),
        };
        let close_hit = p.metric(MetricsKey::IconButtonSizeSmall);
        let toast = elevated_panel(&p)
            .id("notice-toast")
            .flex_row()
            .items_center()
            .absolute()
            .right(p.metric_rem(MetricsKey::ListRowPaddingX))
            .bottom(px(bottom_offset))
            .h(p.metric_rem(MetricsKey::ControlHeight))
            .max_w(p.metric_rem(MetricsKey::ControlWidth))
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .pl(p.metric_rem(MetricsKey::SpaceSm))
            .pr(p.metric_rem(MetricsKey::SpaceXs))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_primary)
                    .child(SharedString::from(text.clone())),
            )
            .child(icon_button(
                &p,
                "notice-close",
                "close",
                IconButtonOptions {
                    width: close_hit,
                    height: close_hit,
                    ..Default::default()
                },
                cx,
                |this, _window, cx| this.clear_notice(cx),
            ));
        Some(tip(toast, text, &p).into_any_element())
    }
}
