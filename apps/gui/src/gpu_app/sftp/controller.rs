//! GuiApp SFTP controller: state machine, RPC dispatch, response/event handling
//! and drag-and-drop upload/download logic (docs/15 §6).

use std::path::PathBuf;

use gpui::{Context, Focusable, PathPromptOptions, SharedString, Window};
use gpui_kit::base::input::InputEvent as BaseInputEvent;
use rabby_protocol::{
    ConnectionType, Response, SftpFileEntry, SftpStagedPath, SftpTransferInfo,
    SftpTransferState,
};
use rabby_theme::MetricsKey;

use super::state::{
    clamp_width, join_path, parent_path, SftpConflictOp, SftpDialog, SftpInputMode,
};
use crate::gpu_app::{GuiApp, Pending};
use crate::i18n::{t, t_args};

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
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        self.sftp.loading = true;
        self.sftp.error = None;
        let rid = self.ipc.sftp_list(&session_id, path);
        self.track(
            rid,
            Pending::SftpList {
                session_id,
                path: path.to_string(),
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
            cx.notify();
        }
    }

    /// Toggle inline path editing in the header (Enter jumps, Esc cancels).
    pub(in crate::gpu_app) fn sftp_edit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sftp.input_mode = SftpInputMode::Path;
        let text = self.sftp.path.clone();
        if let Some(input) = &self.sftp_input {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
            window.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Open the shared create-directory dialog.
    pub(in crate::gpu_app) fn sftp_open_mkdir_dialog(&mut self, cx: &mut Context<Self>) {
        self.sftp.dialog = Some(SftpDialog::Mkdir);
        self.sftp.input_mode = SftpInputMode::Mkdir;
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
        self.sftp.dialog = Some(SftpDialog::Rename {
            path: path.to_string(),
        });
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
        self.sftp.dialog = Some(SftpDialog::Delete {
            path: path.to_string(),
            is_dir,
        });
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
        let mode = self.sftp.input_mode;
        match mode {
            SftpInputMode::Path => {
                self.sftp.input_mode = SftpInputMode::None;
                if !value.is_empty() {
                    self.sftp_list_path(&value, cx);
                } else {
                    cx.notify();
                }
            }
            SftpInputMode::Mkdir => {
                if value.is_empty() || value.contains('/') || value == "." || value == ".." {
                    self.sftp.error = Some(t("sftp.invalid_name"));
                    cx.notify();
                    return;
                }
                let Some(session_id) = self.sftp_session_id() else {
                    return;
                };
                let path = join_path(&self.sftp.path, &value);
                self.sftp.dialog = None;
                self.sftp.input_mode = SftpInputMode::None;
                self.sftp.loading = true;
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
            SftpInputMode::Rename => {
                let Some(SftpDialog::Rename { path }) = self.sftp.dialog.clone() else {
                    return;
                };
                if value.is_empty() || value.contains('/') || value == "." || value == ".." {
                    self.sftp.error = Some(t("sftp.invalid_name"));
                    cx.notify();
                    return;
                }
                let Some(session_id) = self.sftp_session_id() else {
                    return;
                };
                let parent = parent_path(&path).unwrap_or_else(|| "/".into());
                let to = join_path(&parent, &value);
                self.sftp.dialog = None;
                self.sftp.input_mode = SftpInputMode::None;
                self.sftp.loading = true;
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
                self.sftp.loading = true;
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
        let mode = self.sftp.input_mode;
        match mode {
            SftpInputMode::Mkdir => {
                if value.is_empty() || value.contains('/') || value == "." || value == ".." {
                    self.sftp.error = Some(t("sftp.invalid_name"));
                    cx.notify();
                    return;
                }
                let Some(session_id) = self.sftp_session_id() else {
                    return;
                };
                let path = join_path(&self.sftp.path, &value);
                self.sftp.dialog = None;
                self.sftp.input_mode = SftpInputMode::None;
                self.sftp.loading = true;
                let rid = self.ipc.sftp_mkdir(&session_id, &path);
                self.track(rid, Pending::SftpMkdir { session_id, path });
                cx.notify();
            }
            SftpInputMode::Rename => {
                let Some(SftpDialog::Rename { path }) = self.sftp.dialog.clone() else {
                    return;
                };
                if value.is_empty() || value.contains('/') || value == "." || value == ".." {
                    self.sftp.error = Some(t("sftp.invalid_name"));
                    cx.notify();
                    return;
                }
                let Some(session_id) = self.sftp_session_id() else {
                    return;
                };
                let parent = parent_path(&path).unwrap_or_else(|| "/".into());
                let to = join_path(&parent, &value);
                self.sftp.dialog = None;
                self.sftp.input_mode = SftpInputMode::None;
                self.sftp.loading = true;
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
            _ => {}
        }
    }

    pub(in crate::gpu_app) fn sftp_cancel_dialog(&mut self, cx: &mut Context<Self>) {
        self.sftp.dialog = None;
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

    /// Stage remote entries into Core's local cache for outbound drag. Used on
    /// row hover / drag start so `external_drag_payload` can offer real files.
    pub(in crate::gpu_app) fn sftp_stage_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let Some(session_id) = self.sftp_session_id() else {
            return;
        };
        let pending: Vec<String> = paths
            .iter()
            .filter(|p| !self.sftp.staged.contains_key(*p))
            .cloned()
            .collect();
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
                Pending::SftpOpen { session_id }
                | Pending::SftpList { session_id, .. }
                | Pending::SftpMkdir { session_id, .. }
                | Pending::SftpRename { session_id, .. }
                | Pending::SftpDelete { session_id, .. },
                Response::SftpListed {
                    session_id: listed_sid,
                    path,
                    files,
                },
            ) => {
                if self.sftp.session_id.as_deref() == Some(&session_id)
                    && session_id == listed_sid
                {
                    self.sftp.path = path;
                    self.sftp.files = files;
                    self.sftp.loading = false;
                    self.sftp.error = None;
                    self.sftp.selected = None;
                }
                true
            }
            (Pending::SftpOpen { session_id }, Response::Ok) => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    self.sftp.loading = false;
                    let rid = self.ipc.sftp_list(&session_id, &self.sftp.path.clone());
                    self.track(rid, Pending::SftpList { session_id, path: self.sftp.path.clone() });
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
                Pending::SftpUpload { .. }
                | Pending::SftpDownload { .. }
                | Pending::SftpStage { .. },
                Response::SftpTransfer { transfer },
            ) => {
                self.sftp_apply_transfer(transfer, cx);
                true
            }
            (Pending::SftpStage { session_id, remote_paths }, Response::SftpStaged { entries }) => {
                if self.sftp.session_id.as_deref() == Some(&session_id) {
                    self.sftp_apply_staged(&entries);
                }
                let _ = remote_paths;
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
        let conflict_op = self.sftp_conflict_operation(&pending);
        self.sftp.loading = false;
        if code == "sftp_unsupported" {
            let session_id = match &pending {
                Pending::SftpOpen { session_id } => Some(session_id.clone()),
                _ => self.sftp.session_id.clone(),
            };
            if let Some(session_id) = session_id {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.sftp_unsupported = true;
                }
            }
            // Localized hint (never the raw server error) plus the disabled
            // `status-sftp` segment until the next reconnect.
            self.sftp.error = Some(t("sftp.unsupported"));
            cx.notify();
            return true;
        }
        if code == "sftp_conflict" {
            if let Some(operation) = conflict_op {
                self.sftp.dialog = Some(SftpDialog::Overwrite {
                    operation,
                    message: message.to_string(),
                });
                cx.notify();
                return true;
            }
        }
        self.sftp.error = Some(t_args("sftp.error", &[("message", message.to_string())]));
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

    /// Handle Core `Event::SftpTransferProgress`.
    pub(in crate::gpu_app) fn sftp_handle_core_event(
        &mut self,
        transfer: SftpTransferInfo,
        cx: &mut Context<Self>,
    ) {
        self.sftp_apply_transfer(transfer, cx);
    }

    fn sftp_apply_transfer(&mut self, transfer: SftpTransferInfo, cx: &mut Context<Self>) {
        if self.sftp.session_id.as_deref() != Some(transfer.session_id.as_str()) {
            return;
        }
        let terminal = !matches!(transfer.state, SftpTransferState::Running);
        self.sftp
            .transfers
            .insert(transfer.transfer_id.clone(), transfer.clone());
        if terminal && !transfer.error_code.as_deref().unwrap_or("").is_empty() {
            self.sftp.error = transfer.error_message.clone();
        }
        if terminal {
            // Any completed upload / download changes the remote directory.
            let path = self.sftp.path.clone();
            if path == transfer.target || transfer.direction == rabby_protocol::SftpTransferDirection::Upload {
                self.sftp_list_path(&path, cx);
            }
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
