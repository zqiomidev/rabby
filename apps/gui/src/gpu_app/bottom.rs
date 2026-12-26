//! tmux-style bottom command dock: a flat, edge-to-edge panel with two stacked
//! regions — bracketed monospace quick commands on top and the borderless
//! command input below. Enter sends, Shift+Enter inserts a newline; there is no
//! send button and no persistent key-hint strip. Quick commands can be
//! added/edited through one shared two-field dialog (name + command). Resizable
//! 96–320 px (default 108 px), hideable from the top bar; the segmented status
//! bar below owns identity/actions. The quiet notice toast lives here too.

use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use dotterm_ui_kit::layout;

use super::icons::icon;
use super::util::{mono_font, status_dot, tip, DragGhost, Palette};
use super::{DragKind, GuiApp, NoticeKind, TOP_BAR_HEIGHT};
use crate::i18n::{t, t_args};
use crate::quickbar_logic::draft_args_hint;

impl GuiApp {
    pub(super) fn toggle_bottom_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active_id) = self.active_session_id() else {
            return;
        };
        if !self.plugin_host.command_bar_enabled() {
            self.notice_warning(t("notices.command_bar_plugin_disabled"), cx);
            cx.notify();
            return;
        }
        let visible = match self.plugin_host.toggle_command_bar(&active_id) {
            Ok(visible) => visible,
            Err(err) => {
                self.notice_command_bar_error(err, cx);
                return;
            }
        };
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
        let p = Palette::from_theme(&self.theme);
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
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(5.))
                .flex_shrink_0()
                .rounded(px(3.))
                .cursor_pointer()
                .font_family(mono_font())
                .text_size(px(13.))
                .text_color(if applied { p.accent } else { p.text_secondary })
                .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.on_chip_click(click_id.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        this.open_quick_edit_dialog(&edit_id, window, cx);
                    }),
                )
                .child(div().text_color(p.text_muted).child(SharedString::from("[")))
                .child(SharedString::from(label))
                .child(div().text_color(p.text_muted).child(SharedString::from("]")));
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

        let add_button = tip(
            div()
                .id("quick-add")
                .flex()
                .items_center()
                .justify_center()
                .h(px(24.))
                .px(px(5.))
                .flex_shrink_0()
                .rounded(px(3.))
                .cursor_pointer()
                .font_family(mono_font())
                .text_size(px(13.))
                .text_color(p.text_muted)
                .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_quick_add_dialog(window, cx);
                }))
                .child(SharedString::from("[+]")),
            &t("bottom.add_quick"),
            &p,
        );

        let quick_row = div()
            .h(px(layout::QUICK_COMMANDS_ROW_HEIGHT as f32))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .children(chip_elements),
            )
            .children(args_hint.map(|hint| {
                div()
                    .flex_shrink_0()
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(13.))
                    .font_family(mono_font())
                    .text_color(p.warning)
                    .child(SharedString::from(hint))
            }))
            .child(add_button);

        let command_input = self.command_input.clone();
        let show_input = self
            .plugin_host
            .command_bar_show_input()
            .unwrap_or(true);
        let input_row = div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .items_start()
            .px(px(14.))
            .pt(px(8.))
            .pb(px(8.))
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
                    .min_w(px(0.))
                    .h_full()
                    .overflow_hidden()
                    .text_size(px(13.))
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
                    .h(px(bottom_height))
                    .bg(p.bg_surface)
                    .border_t_1()
                    .border_color(p.border_subtle)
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
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let width = 460.0_f32.min((vw - 32.0).max(280.0));
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - 268.0) / 2.0).max(TOP_BAR_HEIGHT + 24.0);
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

        Some(
            div()
                .id("quick-dialog-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        this.close_quick_dialog(window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        this.close_quick_dialog(window, cx);
                    }),
                )
                .child(
                    div()
                        .id("quick-dialog")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(width))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .p(px(16.))
                        .rounded(px(10.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_default)
                        .shadow_md()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .id("quick-dialog-name")
                                .flex()
                                .items_center()
                                .h(px(36.))
                                .px(px(10.))
                                .rounded(px(8.))
                                .bg(p.bg_canvas)
                                .border_1()
                                .border_color(p.border_subtle)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(px(13.))
                                        .text_color(p.text_primary)
                                        .children(name_input.map(|input| {
                                            super::util::input_widget(&input)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("quick-dialog-command")
                                .flex()
                                .flex_col()
                                .h(px(104.))
                                .px(px(10.))
                                .py(px(8.))
                                .rounded(px(8.))
                                .bg(p.bg_canvas)
                                .border_1()
                                .border_color(p.border_subtle)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex()
                                        .flex_1()
                                        .min_h(px(0.))
                                        .items_start()
                                        .text_size(px(13.))
                                        .text_color(p.text_primary)
                                        .children(command_input.map(|input| {
                                            super::util::textarea_widget(&input)
                                        })),
                                ),
                        )
                        .children(error.map(|message| {
                            div()
                                .text_size(px(13.))
                                .text_color(p.danger)
                                .child(SharedString::from(message))
                        }))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("quick-dialog-cancel")
                                        .flex()
                                        .items_center()
                                        .h(px(30.))
                                        .px(px(12.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .text_size(px(13.))
                                        .text_color(p.text_secondary)
                                        .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.close_quick_dialog(window, cx);
                                            },
                                        ))
                                        .child(SharedString::from(t("bottom.cancel"))),
                                )
                                .child(
                                    div()
                                        .id("quick-dialog-save")
                                        .flex()
                                        .items_center()
                                        .h(px(30.))
                                        .px(px(14.))
                                        .rounded(px(6.))
                                        .bg(if can_save { p.accent } else { p.bg_active })
                                        .text_size(px(13.))
                                        .text_color(if can_save {
                                            p.text_inverse
                                        } else {
                                            p.text_muted
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.submit_quick_dialog(window, cx);
                                            },
                                        ))
                                        .child(SharedString::from(t("bottom.save"))),
                                ),
                        ),
                )
                .into_any_element(),
        )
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
        let p = Palette::from_theme(&self.theme);
        let (color, icon_name) = match notice.kind {
            NoticeKind::Info => (p.info, None),
            NoticeKind::Success => (p.success, Some("check")),
            NoticeKind::Warning => (p.warning, Some("alert")),
            NoticeKind::Error => (p.danger, Some("alert")),
        };
        let text = notice.text.clone();
        // Sits just above the tmux-style status bar in the bottom-right corner.
        let bottom_offset = self.bottom_chrome_height() + 10.0;
        let lead = match icon_name {
            Some(name) => icon(name, 15.0, color).into_any_element(),
            None => status_dot(color, 7.0).into_any_element(),
        };
        let toast = div()
            .id("notice-toast")
            .absolute()
            .right(px(12.))
            .bottom(px(bottom_offset))
            .h(px(34.))
            .max_w(px(340.))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(11.))
            .pr(px(7.))
            .rounded(px(8.))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(lead)
            .child(
                div()
                    .min_w(px(0.))
                    .max_w(px(268.))
                    .truncate()
                    .text_size(px(13.))
                    .text_color(p.text_primary)
                    .child(SharedString::from(text.clone())),
            )
            .child(
                div()
                    .id("notice-close")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(22.))
                    .h(px(22.))
                    .rounded(px(5.))
                    .text_color(p.text_muted)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.clear_notice(cx);
                    }))
                    .child(icon("close", 13.0, p.text_muted)),
            );
        Some(tip(toast, text, &p).into_any_element())
    }
}
