//! Profile editor window surface (YAML only): minimal header with clickable
//! file switcher, save state, Outline/Diagnostics toggles and Save buttons;
//! read-only/error banner; conflict banner; collapsible Outline (+ secret
//! references, never resolved plaintext), embedded `gpui-base` editor (YAML
//! highlighting, line numbers, folding, diagnostics, completion, hover), a
//! Diagnostics panel, lightweight unsaved-changes modal and compact toast.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::base::input::Editor as BaseEditor;

use super::editor_window::{ConfirmRequest, EditorWindow};
use super::icons::icon;
use super::util::{status_dot, tip, Palette};
use crate::editor_logic::{DiagnosticView, FlatOutline, SaveState};
use crate::i18n::{t, t_args};

const HEADER_HEIGHT: f32 = 48.0;
const FILE_MENU_LEFT: f32 = 16.0;
const FILE_MENU_TOP: f32 = HEADER_HEIGHT;
const FILE_MENU_WIDTH: f32 = 250.0;
const FILE_MENU_ROW_HEIGHT: f32 = 30.0;
const CONFIRM_CARD_WIDTH: f32 = 420.0;
const CONFIRM_CARD_HEIGHT: f32 = 176.0;
const CONFIRM_BUTTON_HEIGHT: f32 = 32.0;

impl EditorWindow {
    fn render_recent_secret_refs(
        &mut self,
        secrets: &[crate::editor_logic::SecretRef],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if secrets.is_empty() {
            return None;
        }
        let p = Palette::from_theme(&self.theme);
        Some(
            div()
                .flex_shrink_0()
                .border_t_1()
                .border_color(p.border_subtle)
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(tip(
                    div()
                        .id("editor-secrets-header")
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_muted)
                        .child(SharedString::from(t("editor.secret_refs"))),
                    t("editor.secret_refs_hint"),
                    &p,
                ))
                .children(secrets.iter().enumerate().map(|(index, secret)| {
                    let confirming = self.confirm_clear_secret == Some(index);
                    let can_clear = !self.loading
                        && !self.materializing
                        && self.read_only.is_none();
                    div()
                        .id(SharedString::from(format!("secret-{index}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .p(px(6.))
                        .rounded(px(6.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(13.))
                                .text_color(p.warning)
                                .child(SharedString::from(secret.uri.clone())),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("secret-clear-{index}")))
                                .flex_shrink_0()
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(4.))
                                .bg(if confirming { p.danger } else { p.bg_surface })
                                .text_color(if confirming {
                                    p.text_inverse
                                } else if can_clear {
                                    p.text_secondary
                                } else {
                                    p.text_muted
                                })
                                .text_size(px(13.))
                                .cursor_pointer()
                                .opacity(if can_clear { 1.0 } else { 0.5 })
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.clear_secret_ref_at(index, window, cx);
                                }))
                                .child(SharedString::from(if confirming {
                                    t("common.confirm_clear")
                                } else {
                                    t("common.clear")
                                })),
                        )
                        .into_any_element()
                }))
                .into_any_element(),
        )
    }

    fn render_file_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.file_menu_open {
            return None;
        }
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let files = self.profile_files.clone();
        let current = self.profile_id.clone();
        let can_format = !self.loading
            && !self.materializing
            && self.read_only.is_none()
            && !self.save_state.is_conflict();
        let can_external = !self.loading
            && !self.materializing
            && !self.path.is_empty()
            && !self.path.starts_with("builtin://")
            && !self.path.starts_with("auto://")
            && crate::external_open::external_editor_configured(self.settings.editor.as_deref());

        let mut rows: Vec<AnyElement> = Vec::new();
        if files.is_empty() {
            rows.push(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("editor.file_menu_empty")))
                    .into_any_element(),
            );
        }
        for file in files {
            let is_current = file == current;
            let target = file.clone();
            let row_icon = if is_current { "check" } else { "edit" };
            let row_color = if is_current { p.accent } else { p.text_secondary };
            rows.push(
                div()
                    .id(SharedString::from(format!("editor-file-option-{file}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(FILE_MENU_ROW_HEIGHT))
                    .px(px(10.))
                    .rounded(px(5.))
                    .bg(if is_current { p.bg_active } else { p.bg_elevated })
                    .hover(|s| s.bg(p.bg_hover))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(if is_current {
                        p.text_primary
                    } else {
                        p.text_secondary
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.request_switch_file(&target.clone(), window, cx);
                    }))
                    .child(icon(row_icon, 14.0, row_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .child(SharedString::from(format!("{file}.yaml"))),
                    )
                    .into_any_element(),
            );
        }
        if can_format || can_external {
            rows.push(
                div()
                    .h(px(1.))
                    .mx(px(6.))
                    .my(px(4.))
                    .bg(p.border_subtle)
                    .into_any_element(),
            );
        }
        if can_format {
            let format_row = div()
                .id("editor-file-format")
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(FILE_MENU_ROW_HEIGHT))
                .px(px(10.))
                .rounded(px(5.))
                .text_size(px(13.))
                .text_color(p.text_primary)
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.file_menu_open = false;
                    this.format_editor(window, cx);
                }))
                .child(icon("rotate", 14.0, p.text_secondary))
                .child(SharedString::from(t("editor.format_document")));
            rows.push(tip(format_row, t("editor.format_tooltip"), &p).into_any_element());
        }
        if can_external {
            rows.push(
                div()
                    .id("editor-file-external")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(FILE_MENU_ROW_HEIGHT))
                    .px(px(10.))
                    .rounded(px(5.))
                    .text_size(px(13.))
                    .text_color(p.text_primary)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.open_external_file(cx);
                    }))
                    .child(icon("folder", 14.0, p.text_secondary))
                    .child(SharedString::from(t("editor.open_external")))
                    .into_any_element(),
            );
        }

        let max_list_height = (vh - FILE_MENU_TOP - 16.0).clamp(120.0, 300.0);
        Some(
            div()
                .id("editor-file-menu-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.close_file_menu(cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.close_file_menu(cx);
                    }),
                )
                .child(
                    div()
                        .id("editor-file-menu")
                        .absolute()
                        .left(px(FILE_MENU_LEFT))
                        .top(px(FILE_MENU_TOP))
                        .w(px(FILE_MENU_WIDTH))
                        .p(px(5.))
                        .flex()
                        .flex_col()
                        .rounded(px(8.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_default)
                        .shadow_md()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .id("editor-file-menu-list")
                                .max_h(px(max_list_height))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .children(rows),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_confirm_modal(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let request = self.confirm.clone()?;
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let file = self.display_name();
        let body = match request {
            ConfirmRequest::Close => {
                t_args("editor.unsaved_close_body", &[("file", file)])
            }
            ConfirmRequest::Switch { .. } => {
                t_args("editor.unsaved_switch_body", &[("file", file)])
            }
        };
        let make_button = |id: &'static str,
                           label: String,
                           width: f32,
                           primary: bool,
                           danger: bool,
                           p: Palette| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(width))
                .h(px(CONFIRM_BUTTON_HEIGHT))
                .rounded(px(6.))
                .border_1()
                .border_color(if danger {
                    p.danger
                } else if primary {
                    p.accent
                } else {
                    p.border_default
                })
                .bg(if primary {
                    p.accent
                } else if danger {
                    p.bg_elevated
                } else {
                    p.bg_elevated
                })
                .text_size(px(13.))
                .font_weight(if primary {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if primary {
                    p.text_inverse
                } else if danger {
                    p.danger
                } else {
                    p.text_primary
                })
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .child(SharedString::from(label))
        };
        let cancel = make_button(
            "editor-confirm-cancel",
            t("editor.cancel"),
            72.0,
            false,
            false,
            p,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
            this.confirm_cancel(cx);
        }));
        let discard = make_button(
            "editor-confirm-discard",
            t("editor.discard"),
            84.0,
            false,
            true,
            p,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.confirm_discard(window, cx);
        }));
        let save = make_button("editor-confirm-save", t("common.save"), 84.0, true, false, p)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.confirm_save(window, cx);
            }));

        Some(
            div()
                .id("editor-confirm-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(vw))
                .h(px(vh))
                .flex()
                .items_center()
                .justify_center()
                .bg(Rgba {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.35,
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.confirm_cancel(cx);
                    }),
                )
                .child(
                    div()
                        .id("editor-confirm-card")
                        .w(px(CONFIRM_CARD_WIDTH))
                        .h(px(CONFIRM_CARD_HEIGHT))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .rounded(px(10.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_default)
                        .shadow_md()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("editor-confirm-title")
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(SharedString::from(t("editor.unsaved_title"))),
                                )
                                .child(
                                    div()
                                        .id("editor-confirm-body")
                                        .h(px(42.))
                                        .overflow_hidden()
                                        .text_size(px(13.))
                                        .text_color(p.text_secondary)
                                        .child(SharedString::from(body)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.))
                                .child(cancel)
                                .child(discard)
                                .child(save),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_notice_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let p = Palette::from_theme(&self.theme);
        let (color, icon_name) = match notice.kind {
            super::NoticeKind::Info => (p.info, None),
            super::NoticeKind::Success => (p.success, Some("check")),
            super::NoticeKind::Warning => (p.warning, Some("alert")),
            super::NoticeKind::Error => (p.danger, Some("alert")),
        };
        let text = notice.text.clone();
        let lead = match icon_name {
            Some(name) => icon(name, 15.0, color).into_any_element(),
            None => status_dot(color, 7.0).into_any_element(),
        };
        let toast = div()
            .id("notice-toast")
            .absolute()
            .right(px(12.))
            .bottom(px(12.))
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

    pub(super) fn render_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let display_name = self.display_name();
        let save_state = self.save_state.clone();
        let overwrite_armed = self.overwrite_armed;
        let show_outline = self.show_outline;
        let show_problems = self.show_problems;
        let outline: Vec<FlatOutline> = self.outline.clone();
        let problems: Vec<DiagnosticView> = self.diagnostics.clone();
        let problems_visible = show_problems && !problems.is_empty();
        let secrets = self.secret_refs.clone();
        let can_edit = !self.loading && !self.materializing && self.read_only.is_none();
        let (cursor_line, _cursor_col) = {
            let pos = self.editor_state.read(cx).cursor_position();
            (pos.line, pos.character)
        };

        // Save state: dot + normal-size short label (details in tooltip).
        let (state_label, state_color, state_tip) = if self.loading {
            let label = if self.materializing {
                t("editor.materializing")
            } else {
                t("editor.loading")
            };
            (label.clone(), p.info, label)
        } else if let Some(reason) = &self.read_only {
            if matches!(self.save_state, SaveState::Error(_)) {
                (t("editor.error"), p.danger, reason.clone())
            } else {
                (t("editor.read_only"), p.warning, reason.clone())
            }
        } else {
            match &save_state {
                SaveState::Saved => (t("editor.saved"), p.success, t("editor.saved_detail")),
                SaveState::Unsaved => (t("editor.unsaved"), p.warning, t("editor.unsaved_detail")),
                SaveState::Saving => (t("editor.saving"), p.info, t("editor.saving_detail")),
                SaveState::Conflict => (t("editor.conflict"), p.danger, t("editor.conflict_detail")),
                SaveState::Error(message) => (
                    t("editor.error"),
                    p.danger,
                    t_args("editor.error_detail", &[("message", message.clone())]),
                ),
            }
        };

        let file_button = tip(
            div()
                .id("editor-file-name")
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(30.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.toggle_file_menu(cx);
                }))
                .child(
                    div()
                        .max_w(px(260.))
                        .truncate()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(display_name)),
                )
                .child(icon("chevron-down", 14.0, p.text_secondary)),
            t("editor.files_tooltip"),
            &p,
        );

        let mut header_right = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                div()
                    .id("editor-toggle-outline")
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(30.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .bg(if show_outline { p.bg_active } else { p.bg_surface })
                    .text_size(px(13.5))
                    .text_color(if show_outline {
                        p.text_primary
                    } else {
                        p.text_secondary
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.show_outline = !this.show_outline;
                        cx.notify();
                    }))
                    .child(SharedString::from(t("editor.outline"))),
            )
            .child(
                div()
                    .id("editor-toggle-problems")
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(30.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .bg(if problems_visible { p.bg_active } else { p.bg_surface })
                    .text_size(px(13.5))
                    .text_color(if problems_visible {
                        p.text_primary
                    } else {
                        p.text_secondary
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        if !this.diagnostics.is_empty() {
                            this.show_problems = !this.show_problems;
                        }
                        cx.notify();
                    }))
                    .child(SharedString::from(if problems.is_empty() {
                        t("editor.diagnostics")
                    } else {
                        t_args(
                            "editor.diagnostics_count",
                            &[("count", problems.len().to_string())],
                        )
                    })),
            );
        if can_edit {
            header_right = header_right.child(div().w(px(4.))).child(
                tip(
                    div()
                        .id("editor-save")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(30.))
                        .px(px(14.))
                        .rounded(px(6.))
                        .bg(p.accent)
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_inverse)
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.confirm = None;
                            this.save_editor(false, window, cx);
                        }))
                        .child(SharedString::from(t("common.save"))),
                    t("editor.save_tooltip"),
                    &p,
                ),
            );
            if self.is_terminal {
                header_right = header_right.child(tip(
                    div()
                        .id("editor-save-connect")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(30.))
                        .px(px(14.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.accent)
                        .bg(p.bg_elevated)
                        .text_size(px(13.5))
                        .text_color(p.accent)
                        .cursor_pointer()
                        .hover(|s| s.bg(p.accent_tint))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.confirm = None;
                            this.save_editor(true, window, cx);
                        }))
                        .child(SharedString::from(t("common.save_connect"))),
                    t("editor.save_connect_tooltip"),
                    &p,
                ));
            }
        }

        let header = div()
            .h(px(HEADER_HEIGHT))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .px(px(16.))
            .flex_shrink_0()
            .bg(p.bg_surface)
            .border_b_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_w(px(0.))
                    .child(file_button)
                    .child(tip(
                        div()
                            .id("editor-save-state")
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .flex_shrink_0()
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .child(status_dot(state_color, 6.5))
                            .child(SharedString::from(state_label)),
                        state_tip,
                        &p,
                    )),
            )
            .child(header_right);

        // Read-only / loading-error banner (never shown while loading).
        let readonly_banner = (!self.loading && !self.materializing)
            .then(|| self.read_only.clone())
            .flatten()
            .map(|reason| {
                let color = if matches!(self.save_state, SaveState::Error(_)) {
                    p.danger
                } else {
                    p.warning
                };
                let bg = if matches!(self.save_state, SaveState::Error(_)) {
                    p.danger_tint
                } else {
                    p.warning_tint
                };
                div()
                    .id("editor-readonly-banner")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .flex_shrink_0()
                    .bg(bg)
                    .border_b_1()
                    .border_color(color)
                    .child(icon("alert", 15.0, color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .text_color(p.text_primary)
                            .child(SharedString::from(reason)),
                    )
            });

        // Conflict banner
        let conflict_banner = (!self.loading && save_state.is_conflict()).then(|| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .flex_shrink_0()
                .bg(p.danger_tint)
                .border_b_1()
                .border_color(p.danger)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w(px(0.))
                        .child(status_dot(p.danger, 7.0))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("editor.conflict_banner"))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("conflict-reload")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(p.border_default)
                                .bg(p.bg_elevated)
                                .text_size(px(13.))
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_hover))
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.request_conflict_reload(cx);
                                }))
                                .child(SharedString::from(t("common.reload"))),
                        )
                        .child(
                            div()
                                .id("conflict-merge")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(p.border_default)
                                .bg(p.bg_elevated)
                                .text_size(px(13.))
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .hover(|s| s.bg(p.bg_hover))
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.request_conflict_merge(cx);
                                }))
                                .child(SharedString::from(t("common.merge"))),
                        )
                        .child(
                            div()
                                .id("conflict-overwrite")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(p.danger)
                                .text_size(px(13.))
                                .text_color(p.text_inverse)
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.request_conflict_overwrite(cx);
                                }))
                                .child(SharedString::from(if overwrite_armed {
                                    t("editor.confirm_overwrite")
                                } else {
                                    t("editor.overwrite_disk")
                                })),
                        ),
                )
        });

        // Body: outline | editor | problems
        let narrow = self.viewport.0 < 1120.0;

        let mut outline_children: Vec<AnyElement> = Vec::new();
        if show_outline {
            outline_children.push(
                div()
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("editor.outline")))
                    .into_any_element(),
            );
            let mut outline_rows: Vec<AnyElement> = Vec::new();
            for node in &outline {
                let line = node.line as u32;
                let active = node.line as u32 == cursor_line;
                let indent = 14.0 + node.depth as f32 * 16.0;
                let label = if node.has_children {
                    format!(
                        "{} {}",
                        if node.kind == crate::editor_logic::OutlineKind::List {
                            "▾"
                        } else {
                            "▸"
                        },
                        node.label
                    )
                } else {
                    format!("  {}", node.label)
                };
                outline_rows.push(
                    div()
                        .id(SharedString::from(format!("outline-{}-{}", node.line, node.label)))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pl(px(indent))
                        .pr(px(10.))
                        .py(px(5.))
                        .mx(px(6.))
                        .rounded(px(5.))
                        .bg(if active { p.bg_active } else { p.bg_surface })
                        .cursor_pointer()
                        .hover(|s| s.bg(p.bg_hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.jump_editor_to(line, 0, window, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(14.))
                                .text_color(match node.kind {
                                    crate::editor_logic::OutlineKind::Scalar => p.text_secondary,
                                    _ => p.text_primary,
                                })
                                .child(SharedString::from(label)),
                        )
                        .children(node.preview.clone().map(|preview| {
                            div()
                                .flex_shrink_0()
                                .max_w(px(86.))
                                .truncate()
                                .text_size(px(13.))
                                .text_color(p.text_muted)
                                .child(SharedString::from(preview))
                        }))
                        .into_any_element(),
                );
            }
            if outline_rows.is_empty() {
                outline_rows.push(
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(13.))
                        .text_color(p.text_muted)
                        .child(SharedString::from(t("editor.no_outline")))
                        .into_any_element(),
                );
            }
            outline_children.push(
                div()
                    .id("editor-outline-list")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .py(px(4.))
                    .children(outline_rows)
                    .into_any_element(),
            );
            if let Some(secret_panel) = self.render_recent_secret_refs(&secrets, cx) {
                outline_children.push(secret_panel);
            }
        }

        // Problems panel content.
        let mut problem_rows: Vec<AnyElement> = Vec::new();
        for (index, diag) in problems.iter().enumerate() {
            let line = diag.line;
            let col = diag.column;
            let color = if diag.is_error() { p.danger } else { p.warning };
            let bg = if diag.is_error() {
                p.danger_tint
            } else {
                p.warning_tint
            };
            problem_rows.push(
                div()
                    .id(SharedString::from(format!("problem-{index}")))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .mx(px(8.))
                    .my(px(2.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(bg)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.92))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.jump_editor_to(line, col, window, cx);
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .pt(px(1.))
                            .child(status_dot(color, 7.0)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(p.text_secondary)
                                    .child(SharedString::from(diag.message.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(color)
                                    .child(SharedString::from(format!(
                                        "{} · {}",
                                        diag.location_label(),
                                        diag.code
                                    ))),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if problem_rows.is_empty() {
            problem_rows.push(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("editor.no_diagnostics")))
                    .into_any_element(),
            );
        }
        let problems_panel = |vertical: bool| -> AnyElement {
            let errors = problems.iter().filter(|d| d.is_error()).count();
            let warnings = problems.len().saturating_sub(errors);
            let count_label = if problems.is_empty() {
                String::new()
            } else if errors > 0 && warnings > 0 {
                t_args(
                    "editor.errors_warnings",
                    &[
                        ("errors", errors.to_string()),
                        ("warnings", warnings.to_string()),
                    ],
                )
            } else if errors > 0 {
                t_args("editor.errors_only", &[("errors", errors.to_string())])
            } else {
                t_args("editor.warnings_only", &[("warnings", warnings.to_string())])
            };
            let mut panel = div()
                .flex()
                .flex_col()
                .bg(p.bg_surface)
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(12.))
                        .py(px(8.))
                        .flex_shrink_0()
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_muted)
                                .child(SharedString::from(t("editor.diagnostics"))),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(p.text_muted)
                                .child(SharedString::from(count_label)),
                        ),
                )
                .child(
                    div()
                        .id("editor-problems-list")
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_y_scroll()
                        .py(px(6.))
                        .children(problem_rows),
                );
            if vertical {
                panel = panel
                    .w_full()
                    .h(px(150.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(p.border_subtle);
            } else {
                panel = panel
                    .w(px(280.))
                    .h_full()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(p.border_subtle);
            }
            panel.into_any_element()
        };

        let font_size = (self.settings.mono_size + 1.5).clamp(13.0, 28.0);
        let mono_family = if self.settings.mono_font.trim().is_empty() {
            super::util::mono_font().to_string()
        } else {
            self.settings.mono_font.clone()
        };
        let editor_area = div()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .bg(p.bg_terminal)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .child(
                        div()
                            .size_full()
                            .px(px(10.))
                            .py(px(8.))
                            .text_size(px(font_size))
                            .font_family(mono_family)
                            .child(BaseEditor::new(&self.editor_state)),
                    ),
            );

        let problems_element = if problems_visible {
            Some(problems_panel(narrow))
        } else {
            None
        };
        let mut body = div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(editor_area);
        let mut bottom_problems: Option<AnyElement> = None;
        if let Some(panel) = problems_element {
            if narrow {
                bottom_problems = Some(panel);
            } else {
                body = body.child(panel);
            }
        }
        let mut body_row = div().flex().flex_1().min_h(px(0.)).min_w(px(0.));
        if show_outline {
            body_row = body_row.child(
                div()
                    .id("editor-outline")
                    .w(px(252.))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .bg(p.bg_surface)
                    .border_r_1()
                    .border_color(p.border_subtle)
                    .children(outline_children),
            );
        }
        body_row = body_row.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .min_h(px(0.))
                .child(body)
                .children(bottom_problems),
        );

        let file_menu = self.render_file_menu(cx);
        let notice = self.render_notice_overlay(cx);
        let confirm = self.render_confirm_modal(cx);

        let ui_font = self.settings.ui_font.clone();
        let mut root = div()
            .id("editor-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg_terminal)
            .text_color(p.text_primary);
        if !ui_font.is_empty() && ui_font != ".SystemUIFont" {
            root = root.font_family(ui_font);
        }
        let root_focus = self.root_focus.clone();
        root = root
            .child(header)
            .children(readonly_banner)
            .children(conflict_banner)
            .child(body_row)
            .track_focus(&root_focus)
            .capture_key_down(cx.listener(EditorWindow::on_key_down))
            .children(file_menu)
            .children(notice)
            .children(confirm);
        root.into_any_element()
    }
}
