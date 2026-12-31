//! Core-persisted quick-commands Profile controller: `profile.read` bootstrap,
//! serialized `profile.save`/`profile.create` queue, error rollback and reload.

use super::super::*;

use gpui::Context;
use rabby_protocol::ProfileDocument;

use crate::i18n::{t, t_args};
use crate::ipc_client::ConnectionStatus;
use crate::quick_commands::{
    QuickCommandsProfile, QUICK_COMMANDS_PROFILE_ID,
};

impl GuiApp {
    /// Ask Core for the authoritative quick-commands Profile document.
    pub(crate) fn request_quick_commands_profile(&mut self) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        if self.quick_commands_save_in_flight {
            return;
        }
        if self
            .pending
            .values()
            .any(|pending| matches!(pending, Pending::QuickCommandsRead))
        {
            return;
        }
        let rid = self.ipc.profile_read(QUICK_COMMANDS_PROFILE_ID);
        self.track(rid, Pending::QuickCommandsRead);
    }

    /// Apply a Core `profile.read` document for the quick-commands Profile.
    pub(crate) fn handle_quick_commands_document(
        &mut self,
        doc: ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        if doc.id != QUICK_COMMANDS_PROFILE_ID {
            return;
        }
        // A response arriving while a local save is pending may be stale
        // relative to the optimistic Profile; keep the local copy until the
        // save response resolves.
        if self.quick_commands_save_in_flight {
            return;
        }
        match self.quick_commands_store.load_from_profile(&doc.content, doc.revision) {
            Ok(changed) => {
                if changed {
                    self.on_quick_commands_profile_changed(cx);
                }
            }
            Err(message) => {
                self.notice_error(
                    t_args(
                        "notices.read_profile_for_quick_failed",
                        &[
                            ("config", QUICK_COMMANDS_PROFILE_ID.to_string()),
                            ("message", message),
                        ],
                    ),
                    cx,
                );
            }
        }
    }

    /// Refresh UI derived from the quick-commands Profile (dock chips, picker,
    /// selected group, open dialogs, per-profile dock visibility).
    pub(crate) fn on_quick_commands_profile_changed(&mut self, cx: &mut Context<Self>) {
        self.quick_bar.set_chips(Vec::new());
        self.applied_chip = None;
        let profile = self.quick_commands_store.profile();
        if !profile.enabled {
            self.bottom_menu_open = false;
            self.quick_dialog = None;
            self.dock_dropdown = None;
            self.quick_manage_mode = false;
        }
        if !profile
            .groups
            .iter()
            .any(|group| group.id == self.settings_ui.config_panels.cmd_group)
        {
            self.settings_ui.config_panels.cmd_group = profile.default_group.clone();
        }
        if let Some(group_id) = self.settings_ui.config_panels.cmd_rename_group.clone() {
            if !profile.groups.iter().any(|group| group.id == group_id) {
                self.settings_ui.config_panels.cmd_rename_group = None;
                let key = format!("cmd-g-name-{group_id}");
                self.settings_ui.config_panels.values.remove(&key);
                self.settings_ui.config_panels.inputs.remove(&key);
            }
        }
        self.sync_bottom_bar_visibility_from_profile();
        self.sync_command_rows(cx);
        self.refresh_quick_picker_items();
        cx.notify();
    }

    /// Push per-profile command-bar expansion preferences into each session's
    /// cached `bottom_bar_visible` flag (used by layout/focus checks).
    pub(crate) fn sync_bottom_bar_visibility_from_profile(&mut self) {
        let mut updates: Vec<(String, bool)> = Vec::new();
        for (id, session) in &self.sessions {
            let profile_id = session.info.profile_id.trim();
            updates.push((id.clone(), self.quick_commands_store.visible_for(profile_id)));
        }
        for (id, visible) in updates {
            if let Some(session) = self.sessions.get_mut(&id) {
                session.bottom_bar_visible = visible;
            }
        }
    }

    /// Persist the current in-memory quick-commands Profile (after mutating UI
    /// preferences in the store) through the serialized Core save queue.
    pub(crate) fn persist_quick_commands_ui_change(&mut self, cx: &mut Context<Self>) {
        self.quick_bar.set_chips(Vec::new());
        self.applied_chip = None;
        self.sync_bottom_bar_visibility_from_profile();
        self.quick_ui_save_at = None;
        self.quick_commands_save_queue.push(QuickCommandsSaveAction::UiState);
        self.drive_quick_commands_save(cx);
        cx.notify();
    }

    /// Debounce dragged input-height writes (each drag move mutates the local
    /// Profile immediately; persistence happens after the drag settles).
    pub(crate) fn schedule_quick_commands_ui_save(&mut self, cx: &mut Context<Self>) {
        self.quick_ui_save_at = Some(Instant::now());
        self.sync_bottom_bar_visibility_from_profile();
        self.sync_command_rows(cx);
        let at = self.quick_ui_save_at;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = this.update(cx, |app, cx| {
                if app.quick_ui_save_at == at {
                    app.persist_quick_commands_ui_change(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Optimistically apply a locally mutated quick-commands Profile and queue
    /// its Core persistence (never writes files directly).
    pub(crate) fn commit_quick_commands_profile(
        &mut self,
        profile: QuickCommandsProfile,
        action: QuickCommandsSaveAction,
        cx: &mut Context<Self>,
    ) {
        let sanitized = match self.quick_commands_store.apply_local(profile) {
            Ok(profile) => profile,
            Err(message) => {
                self.fail_quick_commands_actions(vec![action], &message, cx);
                cx.notify();
                return;
            }
        };
        self.quick_bar.set_chips(Vec::new());
        self.applied_chip = None;
        if !sanitized.enabled {
            self.bottom_menu_open = false;
            self.dock_dropdown = None;
            self.quick_manage_mode = false;
            if !matches!(action, QuickCommandsSaveAction::Dialog { .. }) {
                self.quick_dialog = None;
            }
        }
        if !self
            .quick_commands_store
            .profile()
            .groups
            .iter()
            .any(|group| group.id == self.settings_ui.config_panels.cmd_group)
        {
            self.settings_ui.config_panels.cmd_group = sanitized.default_group.clone();
        }
        self.sync_bottom_bar_visibility_from_profile();
        self.sync_command_rows(cx);
        self.quick_commands_save_queue.push(action);
        self.drive_quick_commands_save(cx);
        cx.notify();
    }

    fn drive_quick_commands_save(&mut self, cx: &mut Context<Self>) {
        if self.quick_commands_save_in_flight {
            return;
        }
        if self.quick_commands_save_queue.is_empty() {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            let actions = std::mem::take(&mut self.quick_commands_save_queue);
            let _ = self.quick_commands_store.revert_to_persisted();
            self.on_quick_commands_profile_changed(cx);
            self.fail_quick_commands_actions(
                actions,
                &t("notices.daemon_offline_save_quick"),
                cx,
            );
            return;
        }
        let content = match self.quick_commands_store.profile_yaml() {
            Ok(content) => content,
            Err(message) => {
                let actions = std::mem::take(&mut self.quick_commands_save_queue);
                let _ = self.quick_commands_store.revert_to_persisted();
                self.on_quick_commands_profile_changed(cx);
                self.fail_quick_commands_actions(actions, &message, cx);
                return;
            }
        };
        let actions = std::mem::take(&mut self.quick_commands_save_queue);
        let sent_seq = self.quick_commands_store.edit_seq();
        self.quick_commands_save_in_flight = true;
        let (rid, pending) =
            if let Some(revision) = self.quick_commands_store.revision() {
                (
                    self.ipc
                        .profile_save(QUICK_COMMANDS_PROFILE_ID, revision, &content),
                    Pending::QuickCommandsSave {
                        sent_seq,
                        actions,
                    },
                )
            } else {
                (
                    self.ipc
                        .profile_create(QUICK_COMMANDS_PROFILE_ID, &content),
                    Pending::QuickCommandsCreate {
                        sent_seq,
                        actions,
                    },
                )
            };
        self.track(rid, pending);
    }

    /// Retry the queued mutations as `profile.create` (used when the built-in
    /// `quick-commands` Profile is still read-only or was missing).
    pub(crate) fn start_quick_commands_create(&mut self, cx: &mut Context<Self>) {
        if self.quick_commands_save_queue.is_empty() {
            self.request_quick_commands_profile();
            return;
        }
        let content = match self.quick_commands_store.profile_yaml() {
            Ok(content) => content,
            Err(message) => {
                let actions = std::mem::take(&mut self.quick_commands_save_queue);
                let _ = self.quick_commands_store.revert_to_persisted();
                self.on_quick_commands_profile_changed(cx);
                self.fail_quick_commands_actions(actions, &message, cx);
                return;
            }
        };
        let actions = std::mem::take(&mut self.quick_commands_save_queue);
        let sent_seq = self.quick_commands_store.edit_seq();
        self.quick_commands_save_in_flight = true;
        let rid = self
            .ipc
            .profile_create(QUICK_COMMANDS_PROFILE_ID, &content);
        self.track(
            rid,
            Pending::QuickCommandsCreate {
                sent_seq,
                actions,
            },
        );
    }

    /// Handle a Core `Response::Saved` for a quick-commands Profile mutation.
    pub(crate) fn handle_quick_commands_saved(
        &mut self,
        sent_seq: u64,
        actions: Vec<QuickCommandsSaveAction>,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.quick_commands_store.set_revision(revision, sent_seq);
        self.quick_commands_save_in_flight = false;
        self.finish_quick_commands_actions(actions, cx);
        if !self.quick_commands_save_queue.is_empty() {
            self.drive_quick_commands_save(cx);
        } else if self.quick_commands_store.edit_seq() > sent_seq {
            // A local edit landed without an action (should not happen, but
            // never leave Core behind the in-memory Profile).
            self.quick_commands_save_queue.push(QuickCommandsSaveAction::Commit);
            self.drive_quick_commands_save(cx);
        }
    }

    fn finish_quick_commands_actions(
        &mut self,
        actions: Vec<QuickCommandsSaveAction>,
        cx: &mut Context<Self>,
    ) {
        for action in actions {
            match action {
                QuickCommandsSaveAction::Commit => {
                    self.notice_success(t("settings.quick_commands.saved"), cx);
                }
                QuickCommandsSaveAction::ToggleEnabled { enabled } => {
                    if !enabled {
                        self.bottom_menu_open = false;
                        self.quick_dialog = None;
                    }
                    self.notice_success(t("settings.quick_commands.saved"), cx);
                }
                QuickCommandsSaveAction::Dialog { origin, command_id } => {
                    self.quick_dialog = None;
                    self.quick_bar.set_chips(Vec::new());
                    self.applied_chip = None;
                    if origin == QuickDialogOrigin::Bottom {
                        // Saving from the dock returns to run mode.
                        self.quick_manage_mode = false;
                    }
                    let profile_id = self.quick_profile_id().unwrap_or_default();
                    self.pending_focus = Some(
                        if origin == QuickDialogOrigin::Settings || self.settings_ui.is_open() {
                            FocusTarget::Root
                        } else if self.bottom_bar_visible()
                            && self.quick_commands_store.send_input_visible_for(&profile_id)
                        {
                            FocusTarget::Command
                        } else {
                            FocusTarget::Terminal
                        },
                    );
                    if origin == QuickDialogOrigin::Settings {
                        self.notice_success(t("settings.quick_commands.saved"), cx);
                    } else {
                        self.notice_success(
                            t_args(
                                "notices.saved_quick_command",
                                &[("command", command_id)],
                            ),
                            cx,
                        );
                    }
                }
                QuickCommandsSaveAction::UiState => {}
                QuickCommandsSaveAction::ResetDefaults => {}
            }
        }
    }

    /// Roll back optimistic edits, surface the structured error and notify the
    /// actions that were waiting on the failed persistence.
    pub(crate) fn fail_quick_commands_actions(
        &mut self,
        actions: Vec<QuickCommandsSaveAction>,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        let mut notice: Option<String> = None;
        for action in actions {
            let text = match action {
                QuickCommandsSaveAction::Dialog { origin, .. } => {
                    let text = if origin == QuickDialogOrigin::Settings {
                        t_args(
                            "settings.quick_commands.save_failed",
                            &[("message", message.to_string())],
                        )
                    } else {
                        t_args(
                            "notices.save_quick_failed",
                            &[("message", message.to_string())],
                        )
                    };
                    if let Some(dialog) = self.quick_dialog.as_mut() {
                        dialog.busy = false;
                        dialog.error = Some(text.clone());
                    }
                    text
                }
                QuickCommandsSaveAction::ResetDefaults => t_args(
                    "notices.reset_quick_commands_failed",
                    &[("message", message.to_string())],
                ),
                QuickCommandsSaveAction::Commit
                | QuickCommandsSaveAction::ToggleEnabled { .. }
                | QuickCommandsSaveAction::UiState => t_args(
                    "settings.quick_commands.save_failed",
                    &[("message", message.to_string())],
                ),
            };
            if notice.is_none() {
                notice = Some(text);
            }
        }
        if let Some(text) = notice {
            self.notice_error(text, cx);
        }
    }

    /// Handle an IPC request error (connection drop/timeout) for a pending
    /// quick-commands Profile request.
    pub(crate) fn on_quick_commands_request_error(
        &mut self,
        pending: Pending,
        message: String,
        cx: &mut Context<Self>,
    ) {
        match pending {
            Pending::QuickCommandsRead => {
                self.notice_error(
                    t_args(
                        "notices.read_profile_for_quick_failed",
                        &[
                            ("config", QUICK_COMMANDS_PROFILE_ID.to_string()),
                            ("message", message),
                        ],
                    ),
                    cx,
                );
            }
            Pending::QuickCommandsSave { actions, .. }
            | Pending::QuickCommandsCreate { actions, .. } => {
                self.quick_commands_save_in_flight = false;
                let mut all = actions;
                all.extend(self.quick_commands_save_queue.drain(..));
                let _ = self.quick_commands_store.revert_to_persisted();
                self.on_quick_commands_profile_changed(cx);
                self.fail_quick_commands_actions(all, &message, cx);
                self.request_quick_commands_profile();
            }
            _ => {}
        }
    }
}
