//! SFTP file sidebar renderer (docs/15 §6, docs/12).
//!
//! Uses only shared widgets (`button`, `icon_button`, `Input`, `Dialog`) and
//! theme tokens; no private controls, raw colors or hard-coded sizes.

use std::{cell::RefCell, collections::BTreeMap, path::PathBuf, rc::Rc};

use gpui::{
    div, AnyElement, AppContext as _, Context, ExternalDragPayload, ExternalPaths, FileDragPaths,
    InteractiveElement as _, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use rabby_protocol::{SftpFileEntry, SftpTransferInfo};
use rabby_theme::MetricsKey;

use super::state::{
    breadcrumbs, format_modified, format_size, is_transfer_active, transfer_state_key,
    visible_files, SftpDialog,
};
use crate::gpu_app::util::{rp, DragGhost, Palette};
use crate::gpu_app::icons::ui_icon_inline;
use crate::gpu_app::widgets::{
    button, icon_button, ButtonOptions, ButtonVariant, Dialog, DialogWidth,
    IconButtonOptions,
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

/// Render the right-docked SFTP sidebar plus its resize handle.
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
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(width)
        .h_full()
        .bg(p.bg_surface)
        .border_l(p.metric_rem(MetricsKey::BorderWidth))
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
        .child(render_header(this, &p, window, cx))
        .child(render_drop_hint(this, &p))
        .child(render_body(this, &p, staged_map, window, cx))
        .child(render_transfers(this, &p, cx));

    Some(
        div()
            .id("sftp-dock")
            .flex()
            .flex_row()
            .flex_shrink_0()
            .h_full()
            .child(resizer)
            .child(panel)
            .into_any_element(),
    )
}

fn render_header(
    this: &mut GuiApp,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let path = this.sftp.path.clone();
    let input_entity = this.sftp_input.clone();
    let editing = this.sftp.input_mode == super::state::SftpInputMode::Path;

    let close_button = icon_button(
        p,
        "sftp-close",
        "close",
        icon_opts(t("sftp.close")),
        cx,
        |this, _window, cx| this.sftp_toggle(cx),
    );

    let crumbs: Vec<AnyElement> = breadcrumbs(&path)
        .into_iter()
        .map(|(label, target)| {
            let elem_id = SharedString::from(format!("sftp-crumb-{target}"));
            button(
                p,
                elem_id,
                label,
                ButtonOptions {
                    variant: ButtonVariant::Secondary,
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| this.sftp_list_path(&target, cx),
            )
        })
        .collect();

    // Breadcrumb row: up + clickable segments + close.
    let crumb_row = div()
        .id("sftp-breadcrumbs")
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .py(p.metric_rem(MetricsKey::SpaceXs))
        .border_b(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle)
        .child(icon_button(
            p,
            "sftp-up",
            "chevron-up",
            icon_opts(t("sftp.up")),
            cx,
            |this, _window, cx| this.sftp_navigate_up(cx),
        ))
        .children(crumbs)
        .child(div().flex_1())
        .child(close_button);

    let path_row = if editing {
        let entity = input_entity.clone();
        div()
            .id("sftp-path-edit")
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .px(p.metric_rem(MetricsKey::SpaceSm))
            .py(p.metric_rem(MetricsKey::SpaceXs))
            .child(entity.map(|e| crate::gpu_app::widgets::text_input_control(p, Some(e), p.metric(MetricsKey::ControlWidthWide), None)).unwrap_or_else(|| div().into_any_element()))
    } else {
        div()
            .id("sftp-path-display")
            .flex()
            .items_center()
            .px(p.metric_rem(MetricsKey::SpaceSm))
            .py(p.metric_rem(MetricsKey::SpaceXs))
            .text_size(p.text_metric(MetricsKey::TextBody))
            .text_color(p.text_secondary)
            .child(div().flex_1().overflow_hidden().text_ellipsis().child(path))
            .child(icon_button(
                p,
                "sftp-edit-path",
                "edit",
                icon_opts(t("sftp.path_placeholder")),
                cx,
                |this, window, cx| this.sftp_edit_path(window, cx),
            ))
    };

    // Toolbar: refresh / mkdir / upload files / upload folder.
    let _ = input_entity;
    let toolbar = div()
        .id("sftp-toolbar")
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .px(p.metric_rem(MetricsKey::SpaceSm))
        .py(p.metric_rem(MetricsKey::SpaceXs))
        .border_b(p.metric_rem(MetricsKey::BorderWidth))
        .border_color(p.border_subtle)
        .child(icon_button(
            p,
            "sftp-refresh",
            "refresh",
            icon_opts(t("sftp.refresh")),
            cx,
            |this, _window, cx| this.sftp_refresh(cx),
        ))
        .child(icon_button(
            p,
            "sftp-mkdir",
            "plus",
            icon_opts(t("sftp.mkdir")),
            cx,
            |this, _window, cx| this.sftp_open_mkdir_dialog(cx),
        ))
        .child(icon_button(
            p,
            "sftp-upload-files",
            "upload",
            icon_opts(t("sftp.upload_files")),
            cx,
            |this, _window, cx| this.sftp_choose_upload(false, cx),
        ))
        .child(icon_button(
            p,
            "sftp-upload-folder",
            "folder",
            icon_opts(t("sftp.upload_folder")),
            cx,
            |this, _window, cx| this.sftp_choose_upload(true, cx),
        ))
        .child(div().flex_1());

    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .child(crumb_row)
        .child(path_row)
        .child(toolbar)
        .into_any_element()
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
        .h(p.metric_rem(MetricsKey::RowMinHeight))
        .bg(p.accent_tint)
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .text_color(p.accent)
        .child(t("sftp.drop_hint"))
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
        return div()
            .id("sftp-error")
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .px(p.metric_rem(MetricsKey::SpaceLg))
            .text_size(p.text_metric(MetricsKey::TextBody))
            .text_color(p.danger)
            .child(error.clone())
            .into_any_element();
    }
    if this.sftp.loading {
        return div()
            .id("sftp-loading")
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .text_size(p.text_metric(MetricsKey::TextBody))
            .text_color(p.text_muted)
            .child(t("sftp.loading"))
            .into_any_element();
    }
    let files = visible_files(&this.sftp.files, &this.sftp.filter);
    if files.is_empty() {
        let key = if this.sftp.filter.trim().is_empty() {
            "sftp.empty"
        } else {
            "sftp.no_match"
        };
        return div()
            .id("sftp-empty")
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .text_size(p.text_metric(MetricsKey::TextBody))
            .text_color(p.text_muted)
            .child(t(key))
            .into_any_element();
    }

    let mut rows: Vec<AnyElement> = Vec::with_capacity(files.len());
    for file in files {
        rows.push(render_file_row(this, p, &file, Rc::clone(&staged_map), window, cx));
    }
    div()
        .id("sftp-file-list")
        .flex()
        .flex_1()
        .flex_col()
        .overflow_y_scroll()
        .children(rows)
        .into_any_element()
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
    let size_label = if is_dir {
        String::new()
    } else {
        format_size(file.size)
    };
    let mtime_label = format_modified(file.modified);
    let mode_label = file.mode_string.clone();
    let selected = this.sftp.selected.as_deref() == Some(path.as_str());
    let drag_item = SftpDragItem {
        remote_path: path.clone(),
        is_dir,
    };
    let click_path = path.clone();
    let stage_path = path.clone();
    let download_paths = vec![path.clone()];
    let rename_path = path.clone();
    let delete_path = path.clone();
    let p_row = *p;

    let row = div()
        .id(SharedString::from(format!("sftp-row-{path}")))
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .h(p.metric_rem(MetricsKey::ListRowHeight))
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .bg(if selected { p.bg_active } else { p.bg_surface })
        .hover(|s| s.bg(p.bg_hover))
        .text_size(p.text_metric(MetricsKey::TextBody))
        .text_color(p.text_primary)
        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _window, cx| {
            if let Some(entry) = this.sftp.files.iter().find(|f| f.path == click_path) {
                let entry = entry.clone();
                if ev.click_count() >= 2 {
                    this.sftp_enter(&entry, cx);
                } else {
                    this.sftp.selected = Some(entry.path);
                    cx.notify();
                }
            }
        }))
        .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
            if *hovered && !this.sftp.staged.contains_key(&stage_path) {
                this.sftp_stage_paths(vec![stage_path.clone()], cx);
            }
        }))
        .on_drag(drag_item, move |_drag, _offset, _window, cx| {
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
        .child(div().flex_1().min_w(rp(0.0)).overflow_hidden().text_ellipsis().child(name))
        .child(
            div()
                .w(p.metric_rem(MetricsKey::ControlWidthNumeric))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .text_color(p.text_muted)
                .child(size_label),
        )
        .child(
            div()
                .w(p.metric_rem(MetricsKey::ControlWidthWide))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .text_color(p.text_muted)
                .child(mtime_label),
        )
        .child(
            div()
                .w(p.metric_rem(MetricsKey::ControlWidth))
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .text_color(p.text_muted)
                .child(mode_label),
        );

    let actions = div()
        .id(SharedString::from(format!("sftp-row-actions-{rename_path}")))
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .child(icon_button(
            p,
            format!("sftp-download-{path}"),
            "download",
            icon_opts(t("sftp.download")),
            cx,
            move |this, _window, cx| this.sftp_choose_download(download_paths.clone(), cx),
        ))
        .child(icon_button(
            p,
            format!("sftp-rename-{rename_path}"),
            "pencil",
            icon_opts(t("sftp.rename")),
            cx,
            move |this, window, cx| this.sftp_open_rename_dialog(&rename_path, window, cx),
        ))
        .child(icon_button(
            p,
            format!("sftp-delete-{delete_path}"),
            "trash",
            icon_opts(t("sftp.delete")),
            cx,
            move |this, _window, cx| {
                this.sftp_open_delete_dialog(&delete_path, is_dir, cx);
            },
        ))
        .child(if is_symlink {
            ui_icon_inline("external-link", p, p.text_muted).into_any_element()
        } else {
            div().into_any_element()
        });

    div()
        .flex()
        .items_center()
        .child(row.flex_1())
        .child(actions)
        .into_any_element()
}

fn render_transfers(this: &mut GuiApp, p: &Palette, cx: &mut Context<GuiApp>) -> AnyElement {
    let transfers: Vec<SftpTransferInfo> = this.sftp.transfers.values().cloned().collect();
    if transfers.is_empty() {
        return div().into_any_element();
    }
    let mut rows: Vec<AnyElement> = Vec::new();
    for transfer in transfers {
        let pct = if transfer.total > 0 {
            ((transfer.transferred as f64 / transfer.total as f64) * 100.0).min(100.0) as u32
        } else if is_transfer_active(&transfer) {
            0
        } else {
            100
        };
        let name = transfer
            .source
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&transfer.source)
            .to_string();
        let state_label = t(transfer_state_key(&transfer));
        let cancel_id = transfer.transfer_id.clone();
        let row = div()
            .id(SharedString::from(format!("sftp-transfer-{cancel_id}")))
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .px(p.metric_rem(MetricsKey::SpaceSm))
            .py(p.metric_rem(MetricsKey::SpaceXxs))
            .border_t(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .text_color(if transfer.error_code.is_some() {
                p.danger
            } else {
                p.text_secondary
            })
            .child(div().flex_1().min_w(rp(0.0)).overflow_hidden().text_ellipsis().child(format!("{name} · {state_label} {pct}%")))
            .child(if is_transfer_active(&transfer) {
                icon_button(
                    p,
                    format!("sftp-cancel-transfer-{cancel_id}"),
                    "close",
                    icon_opts(t("sftp.cancel_transfer")),
                    cx,
                    move |this, _window, cx| this.sftp_cancel_transfer(&cancel_id, cx),
                )
            } else {
                div().into_any_element()
            });
        rows.push(row.into_any_element());
    }
    div()
        .id("sftp-transfers")
        .flex()
        .flex_col()
        .flex_shrink_0()
        .max_h(p.metric_rem(MetricsKey::PreviewHeight))
        .overflow_y_scroll()
        .children(rows)
        .into_any_element()
}

/// Shared `Dialog` for mkdir / rename / delete confirmation / overwrite.
pub(in crate::gpu_app) fn render_sftp_dialog(
    this: &mut GuiApp,
    p: &Palette,
    _window: &mut Window,
    cx: &mut Context<GuiApp>,
) -> Option<AnyElement> {
    let dialog = this.sftp.dialog.clone()?;
    let (id, title, body, confirm_label, confirm_danger): (
        &'static str,
        String,
        AnyElement,
        String,
        bool,
    ) = match &dialog {
        SftpDialog::Mkdir => {
            let entity = this.sftp_input.clone();
            (
                "sftp-mkdir-dialog",
                t("sftp.dialog_mkdir"),
                entity
                    .map(|e| crate::gpu_app::widgets::text_input_control(p, Some(e), p.metric(MetricsKey::ControlWidthWide), None))
                    .unwrap_or_else(|| div().into_any_element()),
                t("sftp.confirm"),
                false,
            )
        }
        SftpDialog::Rename { .. } => {
            let entity = this.sftp_input.clone();
            (
                "sftp-rename-dialog",
                t("sftp.dialog_rename"),
                entity
                    .map(|e| crate::gpu_app::widgets::text_input_control(p, Some(e), p.metric(MetricsKey::ControlWidthWide), None))
                    .unwrap_or_else(|| div().into_any_element()),
                t("sftp.confirm"),
                false,
            )
        }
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
        SftpDialog::Overwrite { message, .. } => (
            "sftp-overwrite-dialog",
            t("sftp.dialog_overwrite"),
            div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .text_color(p.text_primary)
                .child(t_args("sftp.dialog_overwrite_body", &[("message", message.clone())]))
                .into_any_element(),
            t("sftp.overwrite"),
            true,
        ),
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
