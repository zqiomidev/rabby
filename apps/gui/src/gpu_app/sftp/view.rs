//! SFTP file sidebar renderer (docs/15 §7, docs/12 §4).
//!
//! Uses only shared widgets (`compact_button`, `icon_button`, `input_box_styled`,
//! `menu_panel`/`menu_row`, `progress_bar_with_id`, `Dialog`) and theme tokens;
//! no private basic controls, raw colors, raw sizes or Unicode/emoji icons.

use std::{cell::RefCell, collections::BTreeMap, path::PathBuf, rc::Rc};

use gpui::{
    div, AnyElement, AppContext as _, ClickEvent, Context, ExternalDragPayload, ExternalPaths,
    FileDragPaths, FontWeight, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rabby_profile::SftpSidebarSide;
use rabby_protocol::{SftpFileEntry, SftpTransferInfo};
use rabby_theme::MetricsKey;

use super::state::{
    display_breadcrumbs, format_modified, format_size, has_terminal_transfers, is_transfer_active,
    parent_path, sorted_transfers, summary_percent, transfer_direction_icon,
    transfer_display_name, transfer_display_percent, transfer_error_text, transfer_state_key,
    transfer_summary, visible_files, SftpConflictOp, SftpDialog, SftpInputMode,
};
use crate::gpu_app::icons::ui_icon_inline;
use crate::gpu_app::util::{rp, tip, tip_wrap, DragGhost, Palette};
use crate::gpu_app::widgets::{
    button, compact_button, icon_button, input_box_styled, menu_panel, menu_row,
    overlay_backdrop, progress_bar_with_id, ButtonOptions, ButtonVariant, Dialog, DialogWidth,
    IconButtonOptions, InputBoxStyle, MenuRow,
};
use crate::gpu_app::{DragKind, GuiApp};
use crate::i18n::{t, t_args};

/// Payload carried by an internal drag from a sidebar file row.
#[derive(Clone)]
struct SftpDragItem {
    remote_path: String,
    is_dir: bool,
}

fn icon_opts(tip: String) -> IconButtonOptions {
    IconButtonOptions {
        tooltip: Some(tip.clone()),
        aria_label: Some(tip),
        ..Default::default()
    }
}

fn compact_icon_opts(p: &Palette, tip: String) -> IconButtonOptions {
    let size = p.metric(MetricsKey::IconButtonSizeSmall);
    IconButtonOptions {
        width: size,
        height: size,
        ..icon_opts(tip)
    }
}

/// Render the docked SFTP sidebar (left or right) plus its resize handle.
pub(in crate::gpu_app) fn render_sftp_dock(
    this: &mut GuiApp,
    window: &mut Window,
    cx: &mut Context<GuiApp>,
) -> Option<AnyElement> {
    if !this.sftp_visible() {
        return None;
    }
    let p = this.palette();
    let width = rp(this.sftp_sidebar_width());
    let side = this.sftp_dock_side();
    let staged_map: Rc<RefCell<BTreeMap<String, String>>> =
        Rc::new(RefCell::new(this.sftp.staged.clone()));

    let resizer = div()
        .id("sftp-sidebar-resizer")
        .flex_shrink_0()
        .w(p.metric_rem(MetricsKey::SpaceXs))
        .h_full()
        .cursor_col_resize()
        .hover(|s| s.bg(p.accent))
        .on_drag(
            DragKind::SftpSidebarResize,
            move |_drag, _offset, _window, cx| cx.new(|_| DragGhost::resize(&p)),
        );

    let panel = div()
        .id("sftp-sidebar")
        .relative()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(width)
        .h_full()
        .bg(p.bg_surface);
    let panel = if side == SftpSidebarSide::Right {
        panel.border_l(p.metric_rem(MetricsKey::BorderWidth))
    } else {
        panel.border_r(p.metric_rem(MetricsKey::BorderWidth))
    };
    let panel = panel
        .border_color(p.border_subtle)
        .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
            let list: Vec<PathBuf> = paths.paths().to_vec();
            this.sftp_on_external_drop(&list, cx);
        }))
        .on_drag_move::<ExternalPaths>(cx.listener(|this, _, _, cx| {
            if !this.sftp.drop_highlight {
                this.sftp.drop_highlight = true;
                cx.notify();
            }
        }))
        .on_file_drop_exit(cx.listener(|this, _, _, cx| {
            this.sftp.drop_highlight = false;
            cx.notify();
        }))
        .child(render_header(this, &p, cx))
        .child(render_drop_hint(this, &p))
        .child(render_action_error(this, &p, cx))
        .child(render_body(this, &p, staged_map, window, cx))
        .child(render_footer(this, &p, cx));

    let dock = div()
        .id("sftp-dock")
        .flex()
        .flex_row()
        .flex_shrink_0()
        .h_full();
    let dock = if side == SftpSidebarSide::Left {
        dock.child(panel).child(resizer)
    } else {
        dock.child(resizer).child(panel)
    };
    Some(dock.into_any_element())
}

fn render_header(this: &mut GuiApp, p: &Palette, cx: &mut Context<GuiApp>) -> AnyElement {
    let path = this.sftp.path.clone();
    let editing = this.sftp.input_mode == SftpInputMode::Path;
    let close_button = icon_button(
        p,
        "sftp-close",
        "close",
        compact_icon_opts(p, t("sftp.close")),
        cx,
        |this, _window, cx| this.sftp_toggle(cx),
    );

    let content: AnyElement = if editing {
        let entity = this.sftp_input.clone();
        input_box_styled(
            p,
            entity,
            InputBoxStyle {
                id: Some("sftp-path-input".into()),
                aria_label: Some(t("sftp.path_placeholder")),
                ..Default::default()
            },
        )
    } else {
        let crumbs: Vec<AnyElement> = display_breadcrumbs(&path, 4)
            .into_iter()
            .map(|(label, target)| match target {
                Some(target) => {
                    let elem_id = SharedString::from(format!("sftp-crumb-{target}"));
                    let is_current = target == path;
                    let click_target = target.clone();
                    compact_button(
                        p,
                        elem_id,
                        label,
                        None,
                        is_current,
                        true,
                        None,
                        cx,
                        move |this, _window, cx| this.sftp_list_path(&click_target, cx),
                    )
                }
                None => div()
                    .px(p.metric_rem(MetricsKey::SpaceXxs))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(label))
                    .into_any_element(),
            })
            .collect();
        div()
            .id("sftp-breadcrumbs")
            .flex()
            .flex_1()
            .min_w(rp(0.0))
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXxs))
            .overflow_hidden()
            .children(crumbs)
            .into_any_element()
    };

    // Input mode fills the row; otherwise wrap it so edit/more stay reachable.
    let content = if editing {
        div()
            .flex()
            .flex_1()
            .min_w(rp(0.0))
            .child(content)
            .into_any_element()
    } else {
        content
    };

    let mut row = div()
        .id("sftp-header")
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .h(p.metric_rem(MetricsKey::ControlHeight))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .border_b(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle)
        .overflow_hidden()
        .child(content);
    if !editing {
        row = row.child(icon_button(
            p,
            "sftp-edit-path",
            "edit",
            compact_icon_opts(p, t("sftp.edit_path")),
            cx,
            |this, window, cx| this.sftp_edit_path(window, cx),
        ));
    }
    row.child(close_button).into_any_element()
}

fn render_drop_hint(this: &GuiApp, p: &Palette) -> AnyElement {
    if !this.sftp.drop_highlight {
        return div().into_any_element();
    }
    div()
        .id("sftp-drop-hint")
        .flex()
        .items_center()
        .justify_center()
        .h(p.metric_rem(MetricsKey::ControlHeight))
        .bg(p.accent_tint)
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .text_color(p.accent)
        .child(t("sftp.drop_hint"))
        .into_any_element()
}

fn render_action_error(
    this: &mut GuiApp,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let Some(error) = this.sftp.action_error.clone() else {
        return div().into_any_element();
    };
    div()
        .id("sftp-action-error")
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .bg(p.danger_tint)
        .border_b(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle)
        .child(ui_icon_inline("alert", p, p.danger))
        .child(
            div()
                .flex_1()
                .min_w(rp(0.0))
                .truncate()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.danger)
                .child(error),
        )
        .child(icon_button(
            p,
            "sftp-action-error-dismiss",
            "close",
            icon_opts(t("sftp.dismiss")),
            cx,
            |this, _window, cx| this.sftp_dismiss_action_error(cx),
        ))
        .into_any_element()
}

fn render_body(
    this: &mut GuiApp,
    p: &Palette,
    staged_map: Rc<RefCell<BTreeMap<String, String>>>,
    window: &mut Window,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    if let Some(error) = &this.sftp.error {
        let message = error.clone();
        return div()
            .id("sftp-error")
            .flex()
            .flex_1()
            .min_h(rp(0.0))
            .flex_col()
            .items_center()
            .justify_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .px(p.metric_rem(MetricsKey::SpaceLg))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.danger)
                    .child(message),
            )
            .child(compact_button(
                p,
                "sftp-error-retry",
                t("sftp.retry"),
                Some("refresh"),
                false,
                true,
                Some(t("sftp.refresh")),
                cx,
                |this, _window, cx| this.sftp_refresh(cx),
            ))
            .into_any_element();
    }
    if this.sftp.loading {
        return div()
            .id("sftp-loading")
            .flex()
            .flex_1()
            .min_h(rp(0.0))
            .items_center()
            .justify_center()
            .text_size(p.text_metric(MetricsKey::TextBody))
            .line_height(p.text_metric(MetricsKey::LineHeightBody))
            .text_color(p.text_muted)
            .child(t("sftp.loading"))
            .into_any_element();
    }
    let files = visible_files(&this.sftp.files, "");
    let mut rows: Vec<AnyElement> = Vec::with_capacity(files.len() + 1);
    if parent_path(&this.sftp.path).is_some() {
        rows.push(render_parent_row(p, cx));
    }
    if files.is_empty() {
        rows.push(
            div()
                .id("sftp-empty")
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .py(p.metric_rem(MetricsKey::SpaceLg))
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .text_color(p.text_muted)
                .child(t("sftp.empty"))
                .into_any_element(),
        );
    } else {
        for file in &files {
            rows.push(render_file_row(this, p, file, Rc::clone(&staged_map), window, cx));
        }
    }
    div()
        .id("sftp-file-list")
        .flex()
        .flex_1()
        .min_h(rp(0.0))
        .flex_col()
        .overflow_y_scroll()
        .children(rows)
        .into_any_element()
}

fn render_parent_row(p: &Palette, cx: &mut Context<GuiApp>) -> AnyElement {
    let tip_text = t("sftp.up");
    let row = div()
        .id("sftp-parent-row")
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .py(p.metric_rem(MetricsKey::SpaceXxs))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(tip_text.clone())
        .hover(|s| s.bg(p.bg_hover))
        .text_size(p.text_metric(MetricsKey::TextBody))
        .line_height(p.text_metric(MetricsKey::LineHeightBody))
        .text_color(p.text_primary)
        .on_click(cx.listener(|this, ev: &ClickEvent, _window, cx| {
            if ev.click_count() <= 1 {
                this.sftp_navigate_up(cx);
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .w(p.metric_rem(MetricsKey::IconSizeInline))
                .text_color(p.text_secondary)
                .child(SharedString::from("..")),
        )
        .child(div().flex_1().min_w(rp(0.0)));
    tip(row, tip_text, p).into_any_element()
}

fn render_file_row(
    this: &mut GuiApp,
    p: &Palette,
    file: &SftpFileEntry,
    staged_map: Rc<RefCell<BTreeMap<String, String>>>,
    _window: &mut Window,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let path = file.path.clone();
    let name = file.name.clone();
    let is_dir = file.is_dir;
    let is_symlink = file.is_symlink;
    let icon = if is_dir { "folder" } else { "file-text" };
    let meta = if is_dir {
        format_modified(file.modified)
    } else {
        format!("{} · {}", format_size(file.size), format_modified(file.modified))
    };
    let mode_label = file.mode_string.clone();
    let selected = this.sftp.selected.as_deref() == Some(path.as_str());
    let drag_item = SftpDragItem {
        remote_path: path.clone(),
        is_dir,
    };
    let click_path = path.clone();
    let menu_path = path.clone();
    let menu_is_dir = is_dir;
    let stage_path = path.clone();
    let stage_entity = cx.entity();
    let p_row = *p;

    let row = div()
        .id(SharedString::from(format!("sftp-row-{path}")))
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .py(p.metric_rem(MetricsKey::SpaceXxs))
        .bg(if selected { p.bg_active } else { p.bg_surface })
        .hover(|s| s.bg(p.bg_hover))
        .cursor_pointer()
        .text_size(p.text_metric(MetricsKey::TextBody))
        .line_height(p.text_metric(MetricsKey::LineHeightBody))
        .text_color(p.text_primary)
        .on_click(cx.listener(move |this, ev: &ClickEvent, _window, cx| {
            if let Some(entry) = this.sftp.files.iter().find(|f| f.path == click_path).cloned() {
                if ev.click_count() >= 2 && entry.is_dir {
                    this.sftp_enter(&entry, cx);
                } else {
                    this.sftp.selected = Some(entry.path);
                    this.sftp.more_menu_open = false;
                    this.sftp.context_menu = None;
                    cx.notify();
                }
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.sftp_open_row_menu(
                    menu_path.clone(),
                    menu_is_dir,
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    cx,
                );
            }),
        )
        .on_drag(drag_item, move |_drag, _offset, _window, cx| {
            let stage_path = stage_path.clone();
            let entity = stage_entity.clone();
            entity.update(cx, |this, cx| {
                this.sftp_stage_paths(vec![stage_path], cx);
            });
            cx.new(|_| DragGhost::hidden(&p_row))
        })
        .external_drag_payload(move |item: &SftpDragItem, _, _| {
            let local = staged_map.borrow().get(&item.remote_path)?.clone();
            let local_path = PathBuf::from(&local);
            if !local_path.exists() {
                return None;
            }
            Some(ExternalDragPayload::Files(FileDragPaths::new([(
                local_path,
                item.is_dir,
            )])))
        })
        .child(ui_icon_inline(icon, p, p.text_secondary))
        .child(
            div()
                .flex_1()
                .min_w(rp(0.0))
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceXxs))
                .child(
                    div()
                        .min_w(rp(0.0))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TextBody))
                        .line_height(p.text_metric(MetricsKey::LineHeightBody))
                        .font_weight(if is_dir {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(p.text_primary)
                        .child(name),
                )
                .child(
                    div()
                        .min_w(rp(0.0))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.text_muted)
                        .child(meta),
                ),
        );
    let row = if is_symlink {
        row.child(ui_icon_inline("external-link", p, p.text_muted))
    } else {
        row
    };
    let tooltip = if mode_label.is_empty() {
        path
    } else {
        format!("{path} · {mode_label}")
    };
    tip_wrap(row, tooltip, p).into_any_element()
}

fn render_footer(this: &mut GuiApp, p: &Palette, cx: &mut Context<GuiApp>) -> AnyElement {
    let summary = transfer_summary(&this.sftp.transfers);
    let open = this.sftp.transfers_open;
    let percent = summary.as_ref().map(summary_percent).unwrap_or(0);
    let (toggle_label, toggle_icon) = match summary {
        Some(summary) => {
            let label = if summary.active > 0 {
                t_args(
                    "sftp.transfers_active",
                    &[
                        ("active", summary.active.to_string()),
                        ("percent", percent.to_string()),
                    ],
                )
            } else if summary.failed > 0 {
                t_args(
                    "sftp.transfers_failed_summary",
                    &[("count", summary.failed.to_string())],
                )
            } else {
                t_args(
                    "sftp.transfers_done_summary",
                    &[("count", summary.completed.to_string())],
                )
            };
            let icon = if summary.active > 0 {
                "download"
            } else if summary.failed > 0 {
                "alert"
            } else {
                "check"
            };
            (label, icon)
        }
        None => (t("sftp.transfers_list"), "list"),
    };

    let mut footer = div()
        .id("sftp-footer")
        .flex()
        .flex_col()
        .flex_shrink_0()
        .border_t(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle);

    if open {
        let clear_enabled = has_terminal_transfers(&this.sftp.transfers);
        let transfers = sorted_transfers(&this.sftp.transfers);
        let rows: Vec<AnyElement> = if transfers.is_empty() {
            vec![div()
                .id("sftp-transfers-empty")
                .px(p.metric_rem(MetricsKey::SpaceSm))
                .py(p.metric_rem(MetricsKey::SpaceSm))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.text_muted)
                .child(t("sftp.transfers_empty"))
                .into_any_element()]
        } else {
            transfers
                .iter()
                .map(|transfer| render_transfer_row(p, transfer, cx))
                .collect()
        };
        let header = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .px(p.metric_rem(MetricsKey::SpaceSm))
            .py(p.metric_rem(MetricsKey::SpaceXs))
            .child(
                div()
                    .flex_1()
                    .min_w(rp(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .child(t("sftp.transfers_list")),
            )
            .child(compact_button(
                p,
                "sftp-transfers-clear",
                t("sftp.clear_transfers"),
                Some("trash"),
                false,
                clear_enabled,
                Some(t("sftp.clear_transfers")),
                cx,
                |this, _window, cx| this.sftp_clear_finished_transfers(cx),
            ));
        footer = footer.child(
            div()
                .id("sftp-transfers-panel")
                .flex()
                .flex_col()
                .flex_shrink_0()
                .max_h(p.metric_rem(MetricsKey::PreviewHeight))
                .overflow_y_scroll()
                .border_b(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_subtle)
                .child(header)
                .children(rows),
        );
    }

    let toggle_tip = format!("{} · {}", toggle_label, t("sftp.transfers_tip"));
    let toggle = icon_button(
        p,
        "sftp-transfers-toggle",
        toggle_icon,
        IconButtonOptions {
            active: open,
            tooltip: Some(toggle_tip),
            aria_label: Some(toggle_label),
            ..compact_icon_opts(p, String::new())
        },
        cx,
        |this, _window, cx| this.sftp_toggle_transfers(cx),
    );
    let actions = div()
        .id("sftp-actions")
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .py(p.metric_rem(MetricsKey::SpaceXs))
        .child(icon_button(
            p,
            "sftp-upload-files",
            "upload",
            compact_icon_opts(p, t("sftp.upload_files")),
            cx,
            |this, _window, cx| this.sftp_choose_upload(false, cx),
        ))
        .child(icon_button(
            p,
            "sftp-mkdir",
            "plus",
            compact_icon_opts(p, t("sftp.mkdir")),
            cx,
            |this, window, cx| this.sftp_open_mkdir_dialog(window, cx),
        ))
        .child(icon_button(
            p,
            "sftp-refresh",
            "refresh",
            compact_icon_opts(p, t("sftp.refresh")),
            cx,
            |this, _window, cx| this.sftp_refresh(cx),
        ))
        .child(div().flex_1())
        .child(toggle)
        .child(icon_button(
            p,
            "sftp-more",
            "bars",
            IconButtonOptions {
                active: this.sftp.more_menu_open,
                ..compact_icon_opts(p, t("sftp.more"))
            },
            cx,
            |this, _window, cx| this.sftp_toggle_more_menu(cx),
        ));
    footer = footer.child(actions);
    if let Some(fraction) = summary.and_then(|summary| summary.fraction) {
        footer = footer.child(
            div()
                .px(p.metric_rem(MetricsKey::SpaceSm))
                .pb(p.metric_rem(MetricsKey::SpaceXs))
                .child(progress_bar_with_id(
                    p,
                    "sftp-transfers-overall-progress",
                    fraction,
                )),
        );
    }
    footer.into_any_element()
}

fn render_transfer_row(
    p: &Palette,
    transfer: &SftpTransferInfo,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let active = is_transfer_active(transfer);
    let pct = transfer_display_percent(transfer);
    let state_label = t(transfer_state_key(transfer));
    let direction_label = t(match transfer.direction {
        rabby_protocol::SftpTransferDirection::Upload => "sftp.direction_upload",
        rabby_protocol::SftpTransferDirection::Download => "sftp.direction_download",
    });
    let name = transfer_display_name(transfer);
    let error = transfer_error_text(transfer);
    let cancel_id = transfer.transfer_id.clone();
    let progress_id = SharedString::from(format!(
        "sftp-transfer-progress-{}",
        transfer.transfer_id
    ));
    let error_id = SharedString::from(format!("sftp-transfer-error-{}", transfer.transfer_id));

    let mut row = div()
        .id(SharedString::from(format!(
            "sftp-transfer-{}",
            transfer.transfer_id
        )))
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .py(p.metric_rem(MetricsKey::SpaceSm))
        .border_b(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle)
        .child(
            div()
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceXs))
                .child(ui_icon_inline(
                    transfer_direction_icon(transfer),
                    p,
                    p.text_secondary,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(rp(0.0))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TextBody))
                        .line_height(p.text_metric(MetricsKey::LineHeightBody))
                        .text_color(p.text_primary)
                        .child(name),
                )
                .children(if active {
                    Some(icon_button(
                        p,
                        format!("sftp-cancel-transfer-{cancel_id}"),
                        "close",
                        icon_opts(t("sftp.cancel_transfer")),
                        cx,
                        move |this, _window, cx| this.sftp_cancel_transfer(&cancel_id, cx),
                    ))
                } else {
                    None
                }),
        );
    if active {
        row = row.child(progress_bar_with_id(p, progress_id, pct as f32 / 100.0));
    }
    let meta = if active && transfer.total > 0 {
        format!("{direction_label} · {state_label} {pct}%")
    } else {
        format!("{direction_label} · {state_label}")
    };
    row = row.child(
        div()
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .text_color(if transfer.state == rabby_protocol::SftpTransferState::Error {
                p.danger
            } else {
                p.text_secondary
            })
            .child(meta),
    );
    if let Some(reason) = error {
        let tip_text = reason.clone();
        row = row.child(
            tip_wrap(
                div()
                    .id(error_id)
                    .min_w(rp(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(reason),
                tip_text,
                p,
            )
            .into_any_element(),
        );
    }
    row.into_any_element()
}

/// More menu (upload / mkdir / refresh / dock side) and row context menu
/// overlays, rendered at the root so their backdrop closes on outside clicks.
pub(in crate::gpu_app) fn render_sftp_menus(
    this: &mut GuiApp,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<GuiApp>,
) -> Vec<AnyElement> {
    if !this.sftp_visible() {
        return Vec::new();
    }
    let vw = this.viewport.0;
    let vh = this.viewport.1;
    let factor = this.ui_scale_factor().max(0.01);
    let margin = p.metric(MetricsKey::SpaceXs) * factor;

    if let Some(menu) = this.sftp.context_menu.clone() {
        let menu_w = p.metric(MetricsKey::MenuWidth) * factor;
        let rows_count = 3usize;
        let row_h = p.metric(MetricsKey::MenuRowHeight) * factor;
        let gap = p.metric(MetricsKey::SpaceXxs) * factor;
        let pad = p.metric(MetricsKey::MenuPadding) * factor;
        let menu_h = pad * 2.0
            + rows_count as f32 * row_h
            + rows_count.saturating_sub(1) as f32 * gap;
        let left = menu.x.min(vw - menu_w - margin).max(margin);
        let top = menu.y.min(vh - menu_h - margin).max(margin);
        let path = menu.path.clone();
        let is_dir = menu.is_dir;
        let download_path = path.clone();
        let rename_path = path.clone();
        let delete_path = path.clone();
        let rows = vec![
            menu_row(
                p,
                MenuRow::new("sftp-menu-download", t("sftp.download"))
                    .icon("download")
                    .on_click(move |this, _window, cx| {
                        this.sftp_close_menus(cx);
                        this.sftp_choose_download(vec![download_path.clone()], cx);
                    }),
                cx,
            ),
            menu_row(
                p,
                MenuRow::new("sftp-menu-rename", t("sftp.rename"))
                    .icon("pencil")
                    .on_click(move |this, window, cx| {
                        this.sftp_open_rename_dialog(&rename_path, window, cx);
                    }),
                cx,
            ),
            menu_row(
                p,
                MenuRow::new("sftp-menu-delete", t("sftp.delete"))
                    .icon("trash")
                    .icon_color(p.danger)
                    .on_click(move |this, _window, cx| {
                        this.sftp_open_delete_dialog(&delete_path, is_dir, cx);
                    }),
                cx,
            ),
        ];
        let backdrop = overlay_backdrop(vw, vh, false)
            .id("sftp-menu-backdrop")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                    this.sftp_close_menus(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                    this.sftp_close_menus(cx);
                }),
            )
            .child(
                menu_panel(p, "sftp-row-menu")
                    .absolute()
                    .left(gpui::px(left))
                    .top(gpui::px(top))
                    .w(p.metric_rem(MetricsKey::MenuWidth))
                    .children(rows),
            );
        return vec![backdrop.into_any_element()];
    }

    if !this.sftp.more_menu_open {
        return Vec::new();
    }

    let panel_w = this.sftp_sidebar_width() * factor;
    let panel_right = match this.sftp_dock_side() {
        SftpSidebarSide::Left => panel_w,
        SftpSidebarSide::Right => vw,
    };
    let menu_w = p.metric(MetricsKey::MenuWidth) * factor;
    let panel_bottom = vh - this.status_bar_height();
    let actions_h = (p.metric(MetricsKey::IconButtonSizeSmall)
        + p.metric(MetricsKey::SpaceXs) * 2.0)
        * factor;
    let progress_h = if transfer_summary(&this.sftp.transfers)
        .and_then(|summary| summary.fraction)
        .is_some()
    {
        (p.metric(MetricsKey::ProgressHeight) + p.metric(MetricsKey::SpaceXs)) * factor
    } else {
        0.0
    };
    let footer_offset = actions_h + progress_h + margin;
    let left = (panel_right - menu_w - margin).clamp(margin, (vw - menu_w - margin).max(margin));
    let rows_count = 3usize;
    let row_h = p.metric(MetricsKey::MenuRowHeight) * factor;
    let gap = p.metric(MetricsKey::SpaceXxs) * factor;
    let pad = p.metric(MetricsKey::MenuPadding) * factor;
    let menu_h = pad * 2.0
        + rows_count as f32 * row_h
        + rows_count.saturating_sub(1) as f32 * gap;
    let top = (panel_bottom - footer_offset - menu_h - margin).max(margin);

    let current_side = this.sftp_dock_side();
    let dock_row = |id: &'static str, label: String, side: SftpSidebarSide, icon: &'static str| {
        let selected = current_side == side;
        let mut row = MenuRow::new(id, label)
            .icon(icon)
            .selected(selected)
            .on_click(move |this, _window, cx| this.sftp_set_dock_side(side, cx));
        if selected {
            row = row.trailing(ui_icon_inline("check", p, p.text_primary));
        }
        row
    };
    let rows = vec![
        menu_row(
            p,
            MenuRow::new("sftp-upload-folder", t("sftp.upload_folder"))
                .icon("folder")
                .on_click(|this, _window, cx| {
                    this.sftp_close_menus(cx);
                    this.sftp_choose_upload(true, cx);
                }),
            cx,
        ),
        menu_row(
            p,
            dock_row(
                "sftp-dock-left",
                t("sftp.dock_left"),
                SftpSidebarSide::Left,
                "panel-left",
            ),
            cx,
        ),
        menu_row(
            p,
            dock_row(
                "sftp-dock-right",
                t("sftp.dock_right"),
                SftpSidebarSide::Right,
                "panel-right",
            ),
            cx,
        ),
    ];
    let backdrop = overlay_backdrop(vw, vh, false)
        .id("sftp-menu-backdrop")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                this.sftp_close_menus(cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                this.sftp_close_menus(cx);
            }),
        )
        .child(
            menu_panel(p, "sftp-more-menu")
                .absolute()
                .left(gpui::px(left))
                .top(gpui::px(top))
                .w(p.metric_rem(MetricsKey::MenuWidth))
                .children(rows),
        );
    vec![backdrop.into_any_element()]
}

/// Shared `Dialog` for mkdir / rename / delete confirmation / overwrite.
pub(in crate::gpu_app) fn render_sftp_dialog(
    this: &mut GuiApp,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<GuiApp>,
) -> Option<AnyElement> {
    let dialog = this.sftp.dialog.clone()?;
    let dialog_error = this.sftp.dialog_error.clone();
    let (id, title, body, confirm_label, confirm_danger): (
        &'static str,
        String,
        AnyElement,
        String,
        bool,
    ) = match &dialog {
        SftpDialog::Mkdir => (
            "sftp-mkdir-dialog",
            t("sftp.dialog_mkdir"),
            render_dialog_input(
                p,
                this.sftp_input.clone(),
                "sftp-dialog-input",
                t("sftp.name_placeholder"),
                dialog_error,
            ),
            t("sftp.confirm"),
            false,
        ),
        SftpDialog::Rename { .. } => (
            "sftp-rename-dialog",
            t("sftp.dialog_rename"),
            render_dialog_input(
                p,
                this.sftp_input.clone(),
                "sftp-rename-input",
                t("sftp.name_placeholder"),
                dialog_error,
            ),
            t("sftp.confirm"),
            false,
        ),
        SftpDialog::Delete { path, is_dir } => {
            let name = path.rsplit('/').next().unwrap_or(path).to_string();
            let hint = if *is_dir {
                t("sftp.dialog_delete_recursive")
            } else {
                String::new()
            };
            (
                "sftp-delete-dialog",
                t("sftp.dialog_delete"),
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.text_primary)
                    .child(t_args(
                        "sftp.dialog_delete_body",
                        &[("name", name), ("hint", hint)],
                    ))
                    .into_any_element(),
                t("sftp.delete"),
                true,
            )
        }
        SftpDialog::Overwrite { operation, .. } => {
            let (key, name) = match operation {
                SftpConflictOp::Upload { local_paths, .. } => (
                    "sftp.dialog_overwrite_remote",
                    local_paths
                        .first()
                        .and_then(|path| path.rsplit(['/', '\\']).next())
                        .unwrap_or("")
                        .to_string(),
                ),
                SftpConflictOp::Download { remote_paths, .. } => (
                    "sftp.dialog_overwrite_local",
                    remote_paths
                        .first()
                        .and_then(|path| path.rsplit('/').next())
                        .unwrap_or("")
                        .to_string(),
                ),
                SftpConflictOp::Rename { to, .. } => (
                    "sftp.dialog_overwrite_rename",
                    to.rsplit('/').next().unwrap_or(to).to_string(),
                ),
            };
            let body_text = if name.is_empty() {
                t("sftp.dialog_overwrite_body")
            } else {
                t_args(key, &[("name", name)])
            };
            (
                "sftp-overwrite-dialog",
                t("sftp.dialog_overwrite"),
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.text_primary)
                    .child(SharedString::from(body_text))
                    .into_any_element(),
                t("sftp.overwrite"),
                true,
            )
        }
    };
    let cancel = button(
        p,
        format!("{id}-cancel"),
        t("sftp.cancel"),
        ButtonOptions::default(),
        cx,
        |this, _window, cx| this.sftp_cancel_dialog(cx),
    );
    let confirm = button(
        p,
        format!("{id}-confirm"),
        confirm_label,
        ButtonOptions {
            variant: if confirm_danger {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Primary
            },
            ..Default::default()
        },
        cx,
        |this, _window, cx| this.sftp_confirm_dialog(cx),
    );
    Some(
        Dialog::new(id)
            .title(title)
            .width(DialogWidth::Small)
            .body(body)
            .footer_items([cancel, confirm])
            .on_close(|this, _window, cx| this.sftp_cancel_dialog(cx))
            .render(p, this.viewport.0, this.viewport.1, cx),
    )
}

fn render_dialog_input(
    p: &Palette,
    entity: Option<gpui::Entity<gpui_kit::base::input::InputState>>,
    id: &'static str,
    placeholder: String,
    error: Option<String>,
) -> AnyElement {
    let mut body = div().flex().flex_col().gap(p.metric_rem(MetricsKey::SpaceSm)).w_full().child(
        input_box_styled(
            p,
            entity,
            InputBoxStyle {
                id: Some(id.into()),
                aria_label: Some(placeholder),
                invalid: error.is_some(),
                ..Default::default()
            },
        ),
    );
    if let Some(message) = error {
        body = body.child(
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.danger)
                .child(message),
        );
    }
    body.into_any_element()
}
