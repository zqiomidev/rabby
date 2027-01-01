//! GuiApp SFTP controller: state machine, RPC dispatch, response/event handling
//! and drag-and-drop upload/download logic (docs/15 §7).

use std::path::PathBuf;
use std::time::Duration;

use gpui::{Context, Focusable, PathPromptOptions, SharedString, Window};
use gpui_kit::base::input::InputEvent as BaseInputEvent;
use rabby_profile::SftpSidebarSide;
use rabby_protocol::{
    ConnectionType, Response, SftpFileEntry, SftpStagedPath, SftpTransferDirection,
    SftpTransferInfo, SftpTransferState,
};
use rabby_theme::MetricsKey;

use super::state::{
    clamp_width, is_internal_staging, is_transfer_active, join_path, parent_path,
    resolve_input_path, should_apply_list_response, SftpConflictOp, SftpDialog, SftpInputMode,
    SftpRowMenu,
};
use crate::gpu_app::{GuiApp, Pending};
use crate::i18n::{t, t_args};
use crate::workspace_config::patch_workspace_sftp_sidebar_side;

/// Completed/cancelled transfers stay briefly in the收纳 panel, then prune.
const TRANSFER_DONE_TTL: Duration = Duration::from_secs(4);

impl GuiApp {
    /// Whether the active session is a real (non-placeholder) SSH session.
    pub(in crate::gpu_app) fn sftp_is_available(&self) -> bool {
        self.active_session_id()
            .and_then(|id| self.sessions.get(&id))
            .map(|s| s.info.connection_type == ConnectionType::Ssh && !s.pending_open)
            .unwrap_or(false)
    }

    /// Whether the sidebar should currently be rendered (active SSH session + open).
    pub(in crate::gpu_app) fn sftp_visible(&self) -> bool {
        self.sftp.open
            && self.sftp_is_available()
            && self.active_session_id().as_deref() == self.sftp.session_id.as_deref()
    }

    /// Current sidebar width in logical pixels, clamped to theme metrics.
    pub(in crate::gpu_app) fn sftp_sidebar_width(&self) -> f32 {
        let p = self.palette();
        let default = p.metric(MetricsKey::SftpSidebarWidth);
        let min = p.metric(MetricsKey::SftpSidebarMinWidth);
        let max = p.metric(MetricsKey::SftpSidebarMaxWidth);
        clamp_width(self.sftp.width.unwrap_or(default), min, max)
    }

    /// Persisted SFTP sidebar dock side (`workspace.sftp_sidebar_side`).
    pub(in crate::gpu_app) fn sftp_dock_side(&self) -> SftpSidebarSide {
        self.settings.sftp_sidebar_side
    }

    /// Reconcile sidebar state with session switches / closes before rendering.
    pub(in crate::gpu_app) fn sftp_sync_session(&mut self, cx: &mut Context<Self>) {
        if !self.sftp.open {
            return;
        }
        let active = self.active_session_id();
        let valid = active
            .as_deref()
            .and_then(|id| self.sessions.get(id))
            .map(|s| {
                s.info.connection_type == ConnectionType::Ssh
                    && !s.pending_open
                    && !s.sftp_unsupported
            })
            .unwrap_or(false);
        if !valid || active.as_deref() != self.sftp.session_id.as_deref() {
            let old = self.sftp.session_id.take();
            let was_open = self.sftp.open;
            self.sftp.reset_for_session(if valid { active.clone() } else { None });
            if was_open {
                if let Some(old_id) = old {
                    let _ = self.ipc.sftp_close(&old_id);
                }
                if valid {
                    if let Some(id) = active {
                        self.sftp.open = true;
                        self.sftp.session_id = Some(id.clone());
                        self.sftp.loading = true;
                        let rid = self.ipc.sftp_open(&id);
                        self.track(rid, Pending::SftpOpen { session_id: id });
                    }
                }
                cx.notify();
            }
        }
    }

    /// Whether `sftp_unsupported` was recorded for the active session.
    pub(in crate::gpu_app) fn sftp_active_unsupported(&self) -> bool {
        self.active_session_id()
            .and_then(|id| self.sessions.get(&id))
            .is_some_and(|s| s.sftp_unsupported)
    }

    /// Status bar SFTP button handler: open/close sidebar for active SSH session.
    pub(in crate::gpu_app) fn sftp_toggle(&mut self, cx: &mut Context<Self>) {
        if !self.sftp_is_available() || self.sftp_active_unsupported() {
            return;
        }
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if self.sftp.open && self.sftp.session_id.as_deref() == Some(session_id.as_str()) {
            self.sftp_close(cx);
            return;
        }
        let old = self.sftp.session_id.take();
        if let Some(old_id) = old {
            let _ = self.ipc.sftp_close(&old_id);
        }
        self.sftp.reset_for_session(Some(session_id.clone()));
        self.sftp.open = true;
        self.sftp.loading = true;
        let rid = self.ipc.sftp_open(&session_id);
        self.track(rid, Pending::SftpOpen { session_id });
        cx.notify();
    }

    fn sftp_close(&mut self, cx: &mut Context<Self>) {
        let old = self.sftp.session_id.take();
        self.sftp.reset_for_session(None);
        if let Some(old_id) = old {
            let rid = self.ipc.sftp_close(&old_id);
            self.track(rid, Pending::Ignore);
        }
        cx.notify();
    }

    fn sftp_session_id(&self) -> Option<String> {
        (self.sftp_visible())
            .then(|| self.sftp.session_id.clone())
            .flatten()
    }

    /// Request a directory listing (keeps current path on error).
    pub(in crate::gpu_app) fn sftp_list_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            self.sftp.action_error = Some(t("sftp.invalid_path"));
            cx.notify();
            return;
        }
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let path = trimmed.to_string();
        self.sftp.loading = true;
        self.sftp.requested_path = Some(path.clone());
        self.sftp.list_seq = self.sftp.list_seq.wrapping_add(1);
        let seq = self.sftp.list_seq;
        self.sftp.error = None;
        self.sftp.action_error = None;
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        let rid = self.ipc.sftp_list(&session_id, &path);
        self.track(
            rid,
            Pending::SftpList {
                session_id,
                path,
                seq,
            },
        );
        cx.notify();
    }

    pub(in crate::gpu_app) fn sftp_refresh(&mut self, cx: &mut Context<Self>) {
        let path = self.sftp.path.clone();
        self.sftp_list_path(&path, cx);
    }

    pub(in crate::gpu_app) fn sftp_navigate_up(&mut self, cx: &mut Context<Self>) {
        let Some(parent) = parent_path(&self.sftp.path) else {
            return;
        };
        self.sftp_list_path(&parent, cx);
    }

    pub(in crate::gpu_app) fn sftp_enter(&mut self, file: &SftpFileEntry, cx: &mut Context<Self>) {
        if file.is_dir {
            let path = file.path.clone();
            self.sftp_list_path(&path, cx);
        } else {
            self.sftp.selected = Some(file.path.clone());
            self.sftp.more_menu_open = false;
            self.sftp.context_menu = None;
            cx.notify();
        }
    }

    /// Toggle inline path editing in the header (Enter jumps, Esc cancels).
    pub(in crate::gpu_app) fn sftp_edit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        self.sftp.input_mode = SftpInputMode::Path;
        let text = self.sftp.path.clone();
        if let Some(input) = &self.sftp_input {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
            window.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Open the shared create-directory dialog.
    pub(in crate::gpu_app) fn sftp_open_mkdir_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        self.sftp.dialog = Some(SftpDialog::Mkdir);
        self.sftp.dialog_error = None;
        self.sftp.input_mode = SftpInputMode::Mkdir;
        if let Some(input) = &self.sftp_input {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
            window.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Open the shared rename dialog for a file/directory.
    pub(in crate::gpu_app) fn sftp_open_rename_dialog(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = path.rsplit('/').next().unwrap_or("").to_string();
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        self.sftp.dialog = Some(SftpDialog::Rename {
            path: path.to_string(),
        });
        self.sftp.dialog_error = None;
        self.sftp.input_mode = SftpInputMode::Rename;
        if let Some(input) = &self.sftp_input {
            input.update(cx, |state, cx| state.set_value(name, window, cx));
            window.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Open the shared delete confirmation dialog (recursive for directories).
    pub(in crate::gpu_app) fn sftp_open_delete_dialog(
        &mut self,
        path: &str,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) {
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        self.sftp.dialog = Some(SftpDialog::Delete {
            path: path.to_string(),
            is_dir,
        });
        self.sftp.dialog_error = None;
        cx.notify();
    }

    /// Submit the shared SFTP single-line input (path / mkdir / rename).
    pub(in crate::gpu_app) fn sftp_submit_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .sftp_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let value = value.trim().to_string();
        match self.sftp.input_mode {
            SftpInputMode::Path => {
                self.sftp.input_mode = SftpInputMode::None;
                if value.is_empty() {
                    self.sftp.action_error = Some(t("sftp.invalid_path"));
                    cx.notify();
                } else {
                    let current = self.sftp.path.clone();
                    let target = resolve_input_path(&current, &value);
                    self.sftp_list_path(&target, cx);
                }
            }
            SftpInputMode::Mkdir => self.sftp_submit_mkdir_value(&value, cx),
            SftpInputMode::Rename => self.sftp_submit_rename_value(&value, cx),
            SftpInputMode::None => {}
        }
        let _ = window;
    }

    /// Shared input entity event handler (Enter / Esc / change).
    pub(in crate::gpu_app) fn on_sftp_input_event(
        &mut self,
        _input: &gpui::Entity<gpui_kit::base::input::InputState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::PressEnter { shift, .. } if !*shift => {
                self.sftp_submit_input(window, cx);
            }
            BaseInputEvent::Change => cx.notify(),
            _ => {}
        }
    }

    fn sftp_submit_mkdir_value(&mut self, value: &str, cx: &mut Context<Self>) {
        if value.is_empty() || value.contains('/') || value == "." || value == ".." {
            self.sftp.dialog_error = Some(t("sftp.invalid_name"));
            cx.notify();
            return;
        }
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let path = join_path(&self.sftp.path, value);
        self.sftp.dialog = None;
        self.sftp.dialog_error = None;
        self.sftp.input_mode = SftpInputMode::None;
        self.sftp.loading = true;
        self.sftp.action_error = None;
        let rid = self.ipc.sftp_mkdir(&session_id, &path);
        self.track(
            rid,
            Pending::SftpMkdir {
                session_id,
                path,
            },
        );
        cx.notify();
    }

    fn sftp_submit_rename_value(&mut self, value: &str, cx: &mut Context<Self>) {
        let Some(SftpDialog::Rename { path }) = self.sftp.dialog.clone() else {
            return;
        };
        if value.is_empty() || value.contains('/') || value == "." || value == ".." {
            self.sftp.dialog_error = Some(t("sftp.invalid_name"));
            cx.notify();
            return;
        }
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let parent = parent_path(&path).unwrap_or_else(|| "/".into());
        let to = join_path(&parent, value);
        self.sftp.dialog = None;
        self.sftp.dialog_error = None;
        self.sftp.input_mode = SftpInputMode::None;
        self.sftp.loading = true;
        self.sftp.action_error = None;
        let rid = self.ipc.sftp_rename(&session_id, &path, &to, false);
        self.track(
            rid,
            Pending::SftpRename {
                session_id,
                from: path,
                to,
            },
        );
        cx.notify();
    }

    /// Confirm the active SFTP modal dialog (mkdir/rename/delete/overwrite).
    pub(in crate::gpu_app) fn sftp_confirm_dialog(&mut self, cx: &mut Context<Self>) {
        match self.sftp.dialog.clone() {
            Some(SftpDialog::Mkdir | SftpDialog::Rename { .. }) => {
                self.sftp_submit_input_from_button(cx);
            }
            Some(SftpDialog::Delete { path, is_dir }) => {
                let Some(session_id) = self.sftp_session_id() else {
                    return;
                };
                self.sftp.dialog = None;
                self.sftp.dialog_error = None;
                self.sftp.loading = true;
                self.sftp.action_error = None;
                let rid = self.ipc.sftp_delete(&session_id, &path, is_dir);
                self.track(
                    rid,
                    Pending::SftpDelete {
                        session_id,
                        path,
                    },
                );
                cx.notify();
            }
            Some(SftpDialog::Overwrite { operation, .. }) => {
                self.sftp.dialog = None;
                self.sftp.dialog_error = None;
                self.sftp_retry_conflict(operation, true, cx);
            }
            None => {}
        }
    }

    fn sftp_submit_input_from_button(&mut self, cx: &mut Context<Self>) {
        // Reuse the same validation/dispatch as Enter without a Window handle.
        let value = self
            .sftp_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let value = value.trim().to_string();
        match self.sftp.input_mode {
            SftpInputMode::Mkdir => self.sftp_submit_mkdir_value(&value, cx),
            SftpInputMode::Rename => self.sftp_submit_rename_value(&value, cx),
            _ => {}
        }
    }

    pub(in crate::gpu_app) fn sftp_cancel_dialog(&mut self, cx: &mut Context<Self>) {
        self.sftp.dialog = None;
        self.sftp.dialog_error = None;
        self.sftp.input_mode = SftpInputMode::None;
        cx.notify();
    }

    /// Native file chooser for uploading files (or directories) into current path.
    pub(in crate::gpu_app) fn sftp_choose_upload(
        &mut self,
        directories: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let remote_dir = self.sftp.path.clone();
        let options = PathPromptOptions {
            files: !directories,
            directories,
            multiple: true,
            prompt: Some(SharedString::from(
                if directories { t("sftp.upload_folder") } else { t("sftp.upload_files") },
            )),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let local_paths: Vec<String> = paths
                .into_iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            if local_paths.is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.sftp_upload_paths(&session_id, local_paths, &remote_dir, false, cx);
            });
        })
        .detach();
    }

    /// Upload local paths (from native chooser or OS drag-in) to `remote_dir`.
    pub(in crate::gpu_app) fn sftp_upload_paths(
        &mut self,
        session_id: &str,
        local_paths: Vec<String>,
        remote_dir: &str,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        if local_paths.is_empty() || self.sftp.session_id.as_deref() != Some(session_id) {
            return;
        }
        let rid = self.ipc.sftp_upload(session_id, local_paths.clone(), remote_dir, overwrite);
        self.track(
            rid,
            Pending::SftpUpload {
                session_id: session_id.to_string(),
                local_paths,
                remote_dir: remote_dir.to_string(),
            },
        );
        cx.notify();
    }

    /// Native directory chooser for reliable downloads (files and folders).
    pub(in crate::gpu_app) fn sftp_choose_download(
        &mut self,
        remote_paths: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        if remote_paths.is_empty() {
            return;
        }
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(t("sftp.download_prompt"))),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = receiver.await else {
                return;
            };
            let Some(local_dir) = paths.pop() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.sftp_download_to(&session_id, remote_paths, &local_dir, false, cx);
            });
        })
        .detach();
    }

    pub(in crate::gpu_app) fn sftp_download_to(
        &mut self,
        session_id: &str,
        remote_paths: Vec<String>,
        local_dir: &PathBuf,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        if remote_paths.is_empty() || self.sftp.session_id.as_deref() != Some(session_id) {
            return;
        }
        let local_dir = local_dir.to_string_lossy().to_string();
        let rid = self.ipc.sftp_download(session_id, remote_paths.clone(), &local_dir, overwrite);
        self.track(
            rid,
            Pending::SftpDownload {
                session_id: session_id.to_string(),
                remote_paths,
                local_dir,
            },
        );
        cx.notify();
    }

    /// Stage remote entries into Core's local cache for outbound drag. Called
    /// only when a drag gesture actually starts (never on row hover) so idle
    /// mouse movement produces no background downloads or transfers.
    pub(in crate::gpu_app) fn sftp_stage_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let mut pending: Vec<String> = Vec::new();
        for path in paths {
            if self.sftp.staging.contains(&path) {
                continue;
            }
            if self
                .sftp
                .staged
                .get(&path)
                .is_some_and(|local| PathBuf::from(local).exists())
            {
                continue;
            }
            // Drop stale/failed staged paths so a fresh drag can retry staging.
            self.sftp.staged.remove(&path);
            self.sftp.staging.insert(path.clone());
            pending.push(path);
        }
        if pending.is_empty() {
            return;
        }
        let rid = self.ipc.sftp_stage_download(&session_id, pending.clone());
        self.track(
            rid,
            Pending::SftpStage {
                session_id,
                remote_paths: pending,
            },
        );
        cx.notify();
    }

    pub(in crate::gpu_app) fn sftp_cancel_transfer(&mut self, transfer_id: &str, cx: &mut Context<Self>) {
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let rid = self.ipc.sftp_cancel(&session_id, transfer_id);
        self.track(rid, Pending::SftpCancel);
        cx.notify();
    }

    /// Toggle the收纳 transfer panel from the compact footer summary bar.
    pub(in crate::gpu_app) fn sftp_toggle_transfers(&mut self, cx: &mut Context<Self>) {
        self.sftp.transfers_open = !self.sftp.transfers_open;
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        cx.notify();
    }

    /// Clear all finished/failed/cancelled user transfer rows; running
    /// transfers keep running and stay listed.
    pub(in crate::gpu_app) fn sftp_clear_finished_transfers(&mut self, cx: &mut Context<Self>) {
        self.sftp
            .transfers
            .retain(|_, transfer| !is_internal_staging(transfer) && is_transfer_active(transfer));
        let transfers = &self.sftp.transfers;
        self.sftp
            .transfer_ops
            .retain(|id, _| transfers.get(id).is_some_and(is_transfer_active));
        if self.sftp.transfers.is_empty() {
            self.sftp.transfers_open = false;
        }
        cx.notify();
    }

    fn sftp_prune_transfer(&mut self, transfer_id: &str, cx: &mut Context<Self>) {
        let remove = self.sftp.transfers.get(transfer_id).is_some_and(|transfer| {
            matches!(
                transfer.state,
                SftpTransferState::Done | SftpTransferState::Cancelled
            )
        });
        if remove {
            self.sftp.transfers.remove(transfer_id);
        }
        self.sftp.transfer_ops.remove(transfer_id);
        if self.sftp.transfers.is_empty() {
            self.sftp.transfers_open = false;
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn sftp_dismiss_action_error(&mut self, cx: &mut Context<Self>) {
        self.sftp.action_error = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn sftp_toggle_more_menu(&mut self, cx: &mut Context<Self>) {
        self.sftp.more_menu_open = !self.sftp.more_menu_open;
        self.sftp.context_menu = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn sftp_close_menus(&mut self, cx: &mut Context<Self>) {
        let changed = self.sftp.more_menu_open || self.sftp.context_menu.is_some();
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        if changed {
            cx.notify();
        }
    }

    pub(in crate::gpu_app) fn sftp_open_row_menu(
        &mut self,
        path: String,
        is_dir: bool,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        self.sftp.selected = Some(path.clone());
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = Some(SftpRowMenu {
            path,
            is_dir,
            x,
            y,
        });
        cx.notify();
    }

    /// Persist the sidebar dock side to `workspace.sftp_sidebar_side` through
    /// Core `profile.save` (optimistic local update; survives restart).
    pub(in crate::gpu_app) fn sftp_set_dock_side(
        &mut self,
        side: SftpSidebarSide,
        cx: &mut Context<Self>,
    ) {
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
        if self.settings.sftp_sidebar_side == side {
            cx.notify();
            return;
        }
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_workspace_sftp_sidebar_side(yaml, side)
        });
    }

    /// OS file drop into the sidebar (or terminal area while sidebar is open).
    /// Accepts `ExternalPaths` synthesized by gpui from `FileDropEvent::Entered`.
    pub(in crate::gpu_app) fn sftp_on_external_drop(
        &mut self,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        self.sftp.drop_highlight = false;
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let local_paths: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let remote_dir = self.sftp.path.clone();
        self.sftp_upload_paths(&session_id, local_paths, &remote_dir, false, cx);
    }

    fn sftp_retry_conflict(
        &mut self,
        op: SftpConflictOp,
        overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        match op {
            SftpConflictOp::Upload {
                local_paths,
                remote_dir,
            } => {
                let rid = self.ipc.sftp_upload(&session_id, local_paths.clone(), &remote_dir, overwrite);
                self.track(
                    rid,
                    Pending::SftpUpload {
                        session_id,
                        local_paths,
                        remote_dir,
                    },
                );
            }
            SftpConflictOp::Download {
                remote_paths,
                local_dir,
            } => {
                let rid = self
                    .ipc
                    .sftp_download(&session_id, remote_paths.clone(), &local_dir, overwrite);
                self.track(
                    rid,
                    Pending::SftpDownload {
                        session_id,
                        remote_paths,
                        local_dir,
                    },
                );
            }
            SftpConflictOp::Rename { from, to } => {
                let rid = self.ipc.sftp_rename(&session_id, &from, &to, overwrite);
                self.track(
                    rid,
                    Pending::SftpRename {
                        session_id,
                        from,
                        to,
                    },
                );
            }
        }
        cx.notify();
    }

    /// Handle `sftp.*` responses; called from `controller/ipc_events.rs`.
    pub(in crate::gpu_app) fn sftp_handle_response(
        &mut self,
        pending: Pending,
        response: Response,
        cx: &mut Context<Self>,
    ) -> bool {
        match (pending, response) {
            (
                Pending::SftpOpen { session_id },
                Response::SftpListed {
                    session_id: listed_sid,
                    path,
                    files,
                },
            ) => {
                if self.sftp.session_id.as_deref() == Some(&session_id)
                    && session_id == listed_sid
                {
                    self.sftp_apply_listing(path, files);
                    cx.notify();
                }
                true
            }
            (
                Pending::SftpList {
                    session_id,
                    seq,
                    ..
                },
                Response::SftpListed {
                    session_id: listed_sid,
                    path,
                    files,
                },
            ) => {
                if self.sftp.session_id.as_deref() == Some(&session_id)
                    && session_id == listed_sid
                    && should_apply_list_response(self.sftp.list_seq, seq)
                {
                    self.sftp_apply_listing(path, files);
                    cx.notify();
                }
                true
            }
            (Pending::SftpOpen { session_id }, Response::Ok) => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    self.sftp.loading = false;
                    let path = self.sftp.path.clone();
                    self.sftp_list_path(&path, cx);
                }
                true
            }
            (
                Pending::SftpMkdir { session_id, .. }
                | Pending::SftpRename { session_id, .. }
                | Pending::SftpDelete { session_id, .. },
                Response::Ok,
            ) => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    let path = self.sftp.path.clone();
                    self.sftp_list_path(&path, cx);
                }
                true
            }
            (
                Pending::SftpUpload {
                    session_id,
                    local_paths,
                    remote_dir,
                },
                Response::SftpTransfer { transfer },
            ) => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    self.sftp.transfer_ops.insert(
                        transfer.transfer_id.clone(),
                        SftpConflictOp::Upload {
                            local_paths,
                            remote_dir,
                        },
                    );
                }
                self.sftp_apply_transfer(transfer, cx);
                true
            }
            (
                Pending::SftpDownload {
                    session_id,
                    remote_paths,
                    local_dir,
                },
                Response::SftpTransfer { transfer },
            ) => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    self.sftp.transfer_ops.insert(
                        transfer.transfer_id.clone(),
                        SftpConflictOp::Download {
                            remote_paths,
                            local_dir,
                        },
                    );
                }
                self.sftp_apply_transfer(transfer, cx);
                true
            }
            (Pending::SftpStage { session_id, remote_paths }, Response::SftpStaged { entries }) => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    for path in &remote_paths {
                        self.sftp.staging.remove(path);
                    }
                    self.sftp_apply_staged(&entries);
                    cx.notify();
                }
                true
            }
            (Pending::SftpCancel, Response::Ok) => true,
            _ => false,
        }
    }

    /// Handle error responses for `sftp.*` pending operations.
    /// Returns true when handled.
    pub(in crate::gpu_app) fn sftp_handle_error(
        &mut self,
        pending: Pending,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        // Internal drag-out staging failures never disturb the file view or
        // loading state; the drag falls back to the Download menu action.
        if let Pending::SftpStage {
            session_id,
            remote_paths,
        } = &pending
        {
            let same_session = self.sftp.session_id.as_deref() == Some(session_id.as_str());
            if same_session {
                for path in remote_paths {
                    self.sftp.staging.remove(path);
                    self.sftp.staged.remove(path);
                }
                self.notice_warning(t("sftp.stage_failed"), cx);
            }
            return true;
        }

        if code == "sftp_unsupported" {
            let session_id = match &pending {
                Pending::SftpOpen { session_id } => Some(session_id.clone()),
                Pending::SftpList { session_id, .. } => Some(session_id.clone()),
                _ => self.sftp.session_id.clone(),
            };
            if let Some(session_id) = session_id.as_deref() {
                if let Some(session) = self.sessions.get_mut(session_id) {
                    session.sftp_unsupported = true;
                }
            }
            let same_session = self.sftp.session_id.as_deref() == session_id.as_deref();
            if same_session {
                match &pending {
                    Pending::SftpOpen { .. } | Pending::SftpList { .. } => {
                        self.sftp.loading = false;
                        self.sftp.requested_path = None;
                        self.sftp.error = Some(t("sftp.unsupported"));
                    }
                    _ => {
                        self.sftp.action_error = Some(t("sftp.unsupported"));
                    }
                }
            }
            cx.notify();
            return true;
        }

        let conflict_op = self.sftp_conflict_operation(&pending);
        let formatted = || t_args("sftp.error", &[("message", message.to_string())]);
        match pending {
            Pending::SftpOpen { session_id } => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    self.sftp.loading = false;
                    self.sftp.requested_path = None;
                    self.sftp.error = Some(formatted());
                }
            }
            Pending::SftpList {
                session_id, seq, ..
            } => {
                if self.sftp.session_id.as_deref() == Some(&session_id)
                    && should_apply_list_response(self.sftp.list_seq, seq)
                {
                    self.sftp.loading = false;
                    self.sftp.requested_path = None;
                    self.sftp.list_seq = self.sftp.list_seq.wrapping_add(1);
                    self.sftp.error = Some(formatted());
                }
            }
            Pending::SftpMkdir { session_id, .. }
            | Pending::SftpRename { session_id, .. }
            | Pending::SftpDelete { session_id, .. } => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    self.sftp.loading = false;
                    if code == "sftp_conflict" {
                        if let Some(operation) = conflict_op {
                            self.sftp.dialog = Some(SftpDialog::Overwrite {
                                operation,
                                message: message.to_string(),
                            });
                        } else {
                            self.sftp.action_error = Some(formatted());
                        }
                    } else {
                        self.sftp.action_error = Some(formatted());
                    }
                }
            }
            Pending::SftpUpload { session_id, .. }
            | Pending::SftpDownload { session_id, .. } => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    if code == "sftp_conflict" {
                        if let Some(operation) = conflict_op {
                            self.sftp.dialog = Some(SftpDialog::Overwrite {
                                operation,
                                message: message.to_string(),
                            });
                        } else {
                            self.sftp.action_error = Some(formatted());
                        }
                    } else {
                        self.sftp.action_error = Some(formatted());
                    }
                }
            }
            Pending::SftpCancel => {}
            Pending::SftpStage { .. } => {}
            _ => {}
        }
        cx.notify();
        true
    }

    fn sftp_conflict_operation(&self, pending: &Pending) -> Option<SftpConflictOp> {
        match pending {
            Pending::SftpUpload {
                local_paths,
                remote_dir,
                ..
            } => Some(SftpConflictOp::Upload {
                local_paths: local_paths.clone(),
                remote_dir: remote_dir.clone(),
            }),
            Pending::SftpDownload {
                remote_paths,
                local_dir,
                ..
            } => Some(SftpConflictOp::Download {
                remote_paths: remote_paths.clone(),
                local_dir: local_dir.clone(),
            }),
            Pending::SftpRename { from, to, .. } => Some(SftpConflictOp::Rename {
                from: from.clone(),
                to: to.clone(),
            }),
            _ => None,
        }
    }

    fn sftp_conflict_op_from_transfer(&self, transfer: &SftpTransferInfo) -> Option<SftpConflictOp> {
        match transfer.direction {
            SftpTransferDirection::Upload => Some(SftpConflictOp::Upload {
                local_paths: vec![transfer.source.clone()],
                remote_dir: transfer.target.clone(),
            }),
            SftpTransferDirection::Download => Some(SftpConflictOp::Download {
                remote_paths: vec![transfer.source.clone()],
                local_dir: transfer.target.clone(),
            }),
        }
    }

    /// Handle Core `Event::SftpTransferProgress`.
    pub(in crate::gpu_app) fn sftp_handle_core_event(
        &mut self,
        transfer: SftpTransferInfo,
        cx: &mut Context<Self>,
    ) {
        self.sftp_apply_transfer(transfer, cx);
    }

    fn sftp_apply_listing(&mut self, path: String, files: Vec<SftpFileEntry>) {
        self.sftp.path = path;
        self.sftp.files = files;
        self.sftp.loading = false;
        self.sftp.requested_path = None;
        self.sftp.list_seq = self.sftp.list_seq.wrapping_add(1);
        self.sftp.error = None;
        self.sftp.action_error = None;
        self.sftp.selected = None;
        self.sftp.input_mode = SftpInputMode::None;
        self.sftp.more_menu_open = false;
        self.sftp.context_menu = None;
    }

    fn sftp_apply_transfer(&mut self, transfer: SftpTransferInfo, cx: &mut Context<Self>) {
        if self.sftp.session_id.as_deref() != Some(transfer.session_id.as_str()) {
            return;
        }
        // Core no longer emits progress for internal staging; guard the GUI
        // queue defensively so a stale/internal marker can never leak in.
        if is_internal_staging(&transfer) {
            return;
        }
        let terminal = !matches!(transfer.state, SftpTransferState::Running);
        let transfer_id = transfer.transfer_id.clone();
        // A fast transfer can emit its terminal progress event before the RPC
        // response carrying the initial Running snapshot arrives; never let
        // that late Running snapshot overwrite a terminal state.
        if !terminal
            && self.sftp.transfers.get(&transfer_id).is_some_and(|existing| {
                !matches!(existing.state, SftpTransferState::Running)
            })
        {
            return;
        }
        let state = transfer.state;
        let direction = transfer.direction;
        let target = transfer.target.clone();

        if terminal && state == SftpTransferState::Error && transfer.error_code.as_deref() == Some("sftp_conflict") {
            if self.sftp.dialog.is_none() {
                if let Some(operation) = self
                    .sftp
                    .transfer_ops
                    .remove(&transfer_id)
                    .or_else(|| self.sftp_conflict_op_from_transfer(&transfer))
                {
                    self.sftp.dialog = Some(SftpDialog::Overwrite {
                        operation,
                        message: transfer
                            .error_message
                            .clone()
                            .unwrap_or_else(|| t("sftp.dialog_overwrite")),
                    });
                }
            }
        } else if terminal {
            self.sftp.transfer_ops.remove(&transfer_id);
        }

        self.sftp
            .transfers
            .insert(transfer_id.clone(), transfer);

        if terminal && matches!(state, SftpTransferState::Done | SftpTransferState::Cancelled) {
            let prune_id = transfer_id.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TRANSFER_DONE_TTL).await;
                let _ = this.update(cx, |this, cx| this.sftp_prune_transfer(&prune_id, cx));
            })
            .detach();
        }

        if terminal
            && state == SftpTransferState::Done
            && direction == SftpTransferDirection::Upload
            && self.sftp.path == target
            && !self.sftp.loading
            && self.sftp.requested_path.is_none()
        {
            let path = self.sftp.path.clone();
            self.sftp_list_path(&path, cx);
        }
        cx.notify();
    }

    fn sftp_apply_staged(&mut self, entries: &[SftpStagedPath]) {
        for entry in entries {
            self.sftp
                .staged
                .insert(entry.remote_path.clone(), entry.local_path.clone());
        }
    }
}
