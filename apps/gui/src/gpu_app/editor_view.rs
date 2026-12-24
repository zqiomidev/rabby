//! Profile editor surface (YAML only): minimal header with file/save state,
//! text toggles for Outline/Diagnostics and Save buttons, conflict banner,
//! collapsible Outline (+ secret refs), embedded `gpui-base` code editor
//! (YAML highlighting, line numbers, folding, diagnostics, completion, hover)
//! and a Diagnostics panel.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::base::input::{Editor as BaseEditor, Position, RopeExt as _};

use super::util::{status_dot, tip, Palette};
use super::GuiApp;
use crate::editor_logic::{DiagnosticView, FlatOutline, SaveState};
use crate::i18n::{t, t_args};

impl GuiApp {
    fn jump_editor_to(&mut self, line: u32, column: u32, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(state) = &self.editor_state {
            let max_line = state.read(cx).text().lines_len().saturating_sub(1) as u32;
            let line = line.min(max_line);
            state.update(cx, |state, cx| {
                state.unfold_at(Position::new(line, 0), cx);
                state.set_cursor_position(Position::new(line, column), window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn render_editor(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let Some(editor) = &self.editor else {
            return div().into_any_element();
        };
        let id = editor.id.clone();
        let path = editor.path.clone();
        let revision = editor.revision;
        let save_state = editor.save_state.clone();
        let is_new = editor.is_new;
        let overwrite_armed = editor.overwrite_armed;
        let show_outline = editor.show_outline;
        let show_problems = editor.show_problems;
        let outline: Vec<FlatOutline> = editor.outline.clone();
        let problems: Vec<DiagnosticView> = editor.diagnostics.clone();
        let problems_visible = show_problems && !problems.is_empty();
        let secrets = editor.secret_refs.clone();
        let display_name = std::path::Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{id}.yaml"));
        let (cursor_line, _cursor_col) = self
            .editor_state
            .as_ref()
            .map(|s| {
                let pos = s.read(cx).cursor_position();
                (pos.line, pos.character)
            })
            .unwrap_or((0, 0));

        // Save state: dot + normal-size short label (details in tooltip).
        let (state_label, state_color, state_tip) = match &save_state {
            SaveState::Saved => (t("editor.saved"), p.success, t("editor.saved_detail")),
            SaveState::Unsaved => (t("editor.unsaved"), p.warning, t("editor.unsaved_detail")),
            SaveState::Saving => (t("editor.saving"), p.info, t("editor.saving_detail")),
            SaveState::Conflict => (t("editor.conflict"), p.danger, t("editor.conflict_detail")),
            SaveState::Error(message) => (
                t("editor.error"),
                p.danger,
                t_args("editor.error_detail", &[("message", message.clone())]),
            ),
        };

        let save_button = tip(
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
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.text_inverse)
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.save_editor(false, window, cx);
                }))
                .child(SharedString::from(t("common.save"))),
            t("editor.save_tooltip"),
            &p,
        );
        let save_connect_button = tip(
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
                    this.save_editor(true, window, cx);
                }))
                .child(SharedString::from(t("common.save_connect"))),
            t("editor.save_connect_tooltip"),
            &p,
        );

        let header = div()
            .h(px(48.))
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
                    .gap(px(12.))
                    .min_w(px(0.))
                    .child(
                        tip(
                            div()
                                .id("editor-file-name")
                                .truncate()
                                .text_size(px(15.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from(display_name)),
                            format!(
                                "{id}.yaml · rev {revision}{}",
                                if is_new { format!(" · {}", t("editor.draft_suffix")) } else { String::new() }
                            ),
                            &p,
                        ),
                    )
                    .child(
                        tip(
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
                        ),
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
                            .id("editor-toggle-outline")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(6.))
                            .bg(if show_outline { p.bg_active } else { p.bg_surface })
                            .text_size(px(13.5))
                            .text_color(if show_outline { p.text_primary } else { p.text_secondary })
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                if let Some(editor) = &mut this.editor {
                                    editor.show_outline = !editor.show_outline;
                                }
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
                            .text_color(if problems_visible { p.text_primary } else { p.text_secondary })
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                if let Some(editor) = &mut this.editor {
                                    if !editor.diagnostics.is_empty() {
                                        editor.show_problems = !editor.show_problems;
                                    }
                                }
                                cx.notify();
                            }))
                            .child(SharedString::from(if problems.is_empty() {
                                t("editor.diagnostics")
                            } else {
                                t_args("editor.diagnostics_count", &[("count", problems.len().to_string())])
                            })),
                    )
                    .child(div().w(px(4.)))
                    .child(save_button)
                    .child(save_connect_button),
            );

        // Conflict banner
        let conflict_banner = save_state.is_conflict().then(|| {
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
            let current_line = cursor_line;
            outline_children.push(
                div()
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("editor.outline")))
                    .into_any_element(),
            );
            let mut outline_rows: Vec<AnyElement> = Vec::new();
            for node in &outline {
                let line = node.line as u32;
                let active = node.line as u32 == current_line;
                let indent = 14.0 + node.depth as f32 * 16.0;
                let label = if node.has_children {
                    format!(
                        "{} {}",
                        if node.kind == crate::editor_logic::OutlineKind::List { "▾" } else { "▸" },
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
            // Secret references (only when present; long limitation note lives in tooltip).
            if !secrets.is_empty() {
                outline_children.push(
                    div()
                        .flex_shrink_0()
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            tip(
                                div()
                                    .id("editor-secrets-header")
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child(SharedString::from(t("editor.secret_refs"))),
                                t("editor.secret_refs_hint"),
                                &p,
                            ),
                        )
                        .children(secrets.iter().enumerate().map(|(index, secret)| {
                            let confirming = self.confirm_clear_secret == Some(index);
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
                                        .text_color(if confirming { p.text_inverse } else { p.text_secondary })
                                        .text_size(px(13.))
                                        .cursor_pointer()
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
                );
            }
        }

        // Problems panel content.
        let mut problem_rows: Vec<AnyElement> = Vec::new();
        for (index, diag) in problems.iter().enumerate() {
            let line = diag.line;
            let col = diag.column;
            let color = if diag.is_error() { p.danger } else { p.warning };
            let bg = if diag.is_error() { p.danger_tint } else { p.warning_tint };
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
                                .font_weight(gpui::FontWeight::SEMIBOLD)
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
                    .children(self.editor_state.as_ref().map(|entity| {
                        div()
                            .size_full()
                            .px(px(10.))
                            .py(px(8.))
                            .text_size(px(14.5))
                            .child(BaseEditor::new(entity))
                            .into_any_element()
                    })),
            );

        let problems_element = if problems_visible { Some(problems_panel(narrow)) } else { None };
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

        div()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .bg(p.bg_terminal)
            .child(header)
            .children(conflict_banner)
            .child(body_row)
            .into_any_element()
    }
}
