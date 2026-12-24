//! Bottom command bar: always-present quick-command row (click sends
//! immediately; templates with args/confirm fill the input first) + full-width
//! multi-line input + normal-size send button + quiet key-hint strip. Resizable
//! 96–320 px (default 152 px) and hideable from the top bar. No status bar and
//! no target selector (splits deferred). The quiet notice toast lives here too.

use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement as _,
    Styled as _,
};
use dotterm_ui_kit::layout;

use super::icons::icon;
use super::util::{status_dot, tip, DragGhost, Palette};
use super::{DragKind, GuiApp, NoticeKind};
use crate::i18n::{t, t_args};
use crate::ipc_client::ConnectionStatus;
use crate::quickbar_logic::draft_args_hint;

impl GuiApp {
    pub(super) fn toggle_bottom_bar(&mut self, cx: &mut Context<Self>) {
        self.settings.layout.toggle_bottom_bar_hidden();
        self.bottom_menu_open = false;
        self.mark_settings_dirty();
        self.sync_command_rows(cx);
        self.save_settings_now(cx);
        cx.notify();
    }

    pub(super) fn render_bottom_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let bottom_height = self.settings.layout.bottom_bar_height as f32;
        let draft = self
            .command_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_else(|| self.quick_bar.draft.clone());

        // Quick-command row is always present; chips come from the active
        // Profile's `quick_commands`, and `+` saves the current input.
        let chips: Vec<(String, String, bool, bool, String)> = self
            .quick_bar
            .chips
            .iter()
            .map(|chip| {
                (
                    chip.id.clone(),
                    chip.label.clone(),
                    chip.needs_args,
                    chip.confirm,
                    chip.template.clone(),
                )
            })
            .collect();
        let mut chip_elements: Vec<AnyElement> = Vec::new();
        for (chip_id, label, needs_args, confirm, template) in chips {
            let id_for_click = chip_id.clone();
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
            let chip = div()
                .id(SharedString::from(format!("chip-{chip_id}")))
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(28.))
                .px(px(12.))
                .flex_shrink_0()
                .rounded_full()
                .bg(if applied { p.accent_tint } else { p.bg_elevated })
                .border_1()
                .border_color(if applied { p.accent } else { p.border_default })
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(if applied { p.accent } else { p.text_secondary })
                .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.on_chip_click(id_for_click.clone(), window, cx);
                }))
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
        let can_send = !draft.trim().is_empty() && matches!(self.connection, ConnectionStatus::Online { .. });

        let command_input = self.command_input.clone();
        let quick_h = layout::QUICK_COMMANDS_ROW_HEIGHT as f32;
        let hints_h = layout::BOTTOM_BAR_HINTS_HEIGHT as f32;
        let reserved = 5.0 + 8.0 + quick_h;
        let input_box_h = (bottom_height - reserved).max(44.0);

        let hint_group = |p: &Palette, key: &str, label: &str| -> AnyElement {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(20.))
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_subtle)
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .child(SharedString::from(key.to_string())),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from(label.to_string())),
                )
                .into_any_element()
        };
        let hints_row = div()
            .h(px(hints_h))
            .px(px(10.))
            .pb(px(4.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(12.))
            .flex_shrink_0()
            .child(hint_group(&p, "↑", &t("bottom.hint_prev")))
            .child(hint_group(&p, "↓", &t("bottom.hint_next")))
            .child(hint_group(&p, "Enter", &t("bottom.hint_send")))
            .child(hint_group(&p, "Esc", &t("bottom.hint_close")));

        let quick_row = div()
            .h(px(layout::QUICK_COMMANDS_ROW_HEIGHT as f32))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .children(chip_elements),
            )
            .children(args_hint.map(|hint| {
                div()
                    .flex_shrink_0()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .bg(p.warning_tint)
                    .text_size(px(13.))
                    .text_color(p.warning)
                    .child(SharedString::from(hint))
            }))
            .child(
                tip(
                    div()
                        .id("quick-add")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.))
                        .h(px(28.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.bg_hover))
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.save_draft_as_quick_command(cx);
                            cx.notify();
                        }))
                        .child(icon("plus", 16.0, p.text_secondary)),
                    &t("bottom.save_input_as_quick"),
                    &p,
                ),
            );

        let send_color = if can_send { p.text_inverse } else { p.text_muted };
        let send_button = div()
            .id("send-button")
            .flex()
            .items_center()
            .justify_center()
            .w(px(34.))
            .h(px(34.))
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(if can_send { p.accent } else { p.bg_active })
            .cursor_pointer()
            .hover(|s| s.opacity(0.9))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.send_command(false, window, cx);
            }))
            .child(icon("send", 17.0, send_color));
        let send_button = tip(send_button, &t("bottom.send"), &p);

        // Floating rounded command-bar card (inset from main-column edges, with
        // border + shadow) above the always-present session status bar.
        div()
            .id("bottom-shell")
            .w_full()
            .flex_shrink_0()
            .px(px(super::BOTTOM_CARD_SIDE_MARGIN))
            .pt(px(super::BOTTOM_CARD_GAP))
            .pb(px(super::BOTTOM_CARD_GAP))
            .child(
                div()
                    .id("bottom-bar")
                    .key_context("CommandBar")
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .h(px(bottom_height))
                    .rounded(px(12.))
                    .bg(p.bg_surface)
                    .border_1()
                    .border_color(p.border_default)
                    .shadow_md()
                    .overflow_hidden()
                    // Top resize handle (drag 96–320 px, double click resets to default).
                    .child(
                        div()
                            .id("bottom-resizer")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(5.))
                            .w_full()
                            .cursor_row_resize()
                            .hover(|s| s.bg(p.accent))
                            .on_drag(DragKind::BottomBarResize, |_drag, _offset, _window, cx| {
                                cx.new(|_| DragGhost::resize())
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
                                    .w(px(36.))
                                    .h(px(1.5))
                                    .rounded_full()
                                    .bg(p.border_default),
                            ),
                    )
                    .child(quick_row)
                    // Full-width multi-line command input block.
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h(px(0.))
                            .px(px(12.))
                            .pb(px(8.))
                            .pt(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w_full()
                                    .h(px(input_box_h))
                                    .bg(p.bg_canvas)
                                    .border_1()
                                    .border_color(p.border_default)
                                    .rounded(px(10.))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                                            this.bottom_menu_open = true;
                                            this.sidebar_menu = None;
                                            this.term_menu = None;
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_1()
                                            .min_h(px(0.))
                                            .items_start()
                                            .gap(px(8.))
                                            .px(px(10.))
                                            .pt(px(5.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .h_full()
                                                    .overflow_hidden()
                                                    .text_size(px(13.))
                                                    .text_color(p.text_primary)
                                                    .children(command_input.map(|input| {
                                                        super::util::textarea_widget(&input)
                                                    })),
                                            )
                                            .child(send_button),
                                    )
                                    .child(hints_row),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_bottom_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.bottom_menu_open {
            return None;
        }
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let bottom_h = self.bottom_chrome_height();
        let left = (vw - 196.0).max(8.0);
        let top = (vh - bottom_h - 54.0).max(8.0);
        let draft_empty = self
            .command_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().is_empty())
            .unwrap_or_else(|| self.quick_bar.draft.trim().is_empty());
        Some(
            div()
                .id("bottom-menu-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(vw))
                .h(px(vh))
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
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(184.))
                        .p(px(5.))
                        .rounded(px(9.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_default)
                        .shadow_md()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .id("bottom-menu-save-quick")
                                .flex()
                                .items_center()
                                .px(px(10.))
                                .py(px(7.))
                                .rounded(px(6.))
                                .text_size(px(13.))
                                .text_color(if draft_empty { p.text_muted } else { p.text_primary })
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_hover))
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.bottom_menu_open = false;
                                    this.save_draft_as_quick_command(cx);
                                    cx.notify();
                                }))
                                .child(SharedString::from(t("bottom.save_as_quick"))),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_notice_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let p = Palette::from_theme(&self.theme);
        let (fg, border, bg) = match notice.kind {
            NoticeKind::Info => (p.info, p.info, p.bg_elevated),
            NoticeKind::Success => (p.success, p.success, p.bg_elevated),
            NoticeKind::Warning => (p.warning, p.warning, p.bg_elevated),
            NoticeKind::Error => (p.danger, p.danger, p.bg_elevated),
        };
        let text = notice.text.clone();
        let bottom_offset = self.bottom_chrome_height() + 12.0;
        Some(
            div()
                .id("notice-toast")
                .absolute()
                .right(px(14.))
                .bottom(px(bottom_offset))
                .max_w(px(560.))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(10.))
                .bg(bg)
                .border_1()
                .border_color(border)
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(status_dot(border, 7.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .text_color(if matches!(notice.kind, NoticeKind::Error | NoticeKind::Warning) {
                            fg
                        } else {
                            p.text_primary
                        })
                        .child(SharedString::from(text)),
                )
                .child(
                    div()
                        .id("notice-close")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(5.))
                        .text_size(px(16.))
                        .text_color(p.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.notice = None;
                            cx.notify();
                        }))
                        .child(icon("close", 13.0, p.text_muted)),
                )
                .into_any_element(),
        )
    }
}
