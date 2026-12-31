//! Core-persisted triggers Profile controller: `profile.read` bootstrap,
//! serialized `profile.save`/`profile.create` queue, error rollback and reload.

use super::super::*;

use gpui::Context;
use rabby_protocol::ProfileDocument;

use crate::i18n::{t, t_args};
use crate::ipc_client::ConnectionStatus;
use crate::triggers::{TriggersProfile, TRIGGERS_PROFILE_ID};

impl GuiApp {
    /// Ask Core for the authoritative triggers Profile document.
    pub(crate) fn request_triggers_profile(&mut self) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        if self.triggers_save_in_flight {
            return;
        }
        if self
            .pending
            .values()
            .any(|pending| matches!(pending, Pending::TriggersRead))
        {
            return;
        }
        let rid = self.ipc.profile_read(TRIGGERS_PROFILE_ID);
        self.track(rid, Pending::TriggersRead);
    }

    /// Apply a Core `profile.read` document for the triggers Profile.
    pub(crate) fn handle_triggers_document(
        &mut self,
        doc: ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        if doc.id != TRIGGERS_PROFILE_ID {
            return;
        }
        if self.triggers_save_in_flight {
            return;
        }
        match self
            .triggers_store
            .load_from_profile(&doc.content, doc.revision)
        {
            Ok(changed) => {
                if changed {
                    self.on_triggers_profile_changed(cx);
                }
            }
            Err(message) => {
                self.notice_error(
                    t_args(
                        "notices.read_profile_for_triggers_failed",
                        &[
                            ("config", TRIGGERS_PROFILE_ID.to_string()),
                            ("message", message),
                        ],
                    ),
                    cx,
                );
            }
        }
    }

    /// Refresh UI derived from the triggers Profile.
    pub(crate) fn on_triggers_profile_changed(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.config_panels.triggers.on_profile_changed(
            &self.triggers_store.profile(),
        );
        cx.notify();
    }

    /// Optimistically apply a locally mutated triggers Profile and queue its
    /// Core persistence (never writes files directly).
    pub(crate) fn commit_triggers_profile(
        &mut self,
        profile: TriggersProfile,
        action: TriggersSaveAction,
        cx: &mut Context<Self>,
    ) {
        if let Err(message) = self.triggers_store.apply_local(profile) {
            self.fail_triggers_actions(vec![action], &message, cx);
            cx.notify();
            return;
        }
        self.on_triggers_profile_changed(cx);
        self.triggers_save_queue.push(action);
        self.drive_triggers_save(cx);
        cx.notify();
    }

    fn drive_triggers_save(&mut self, cx: &mut Context<Self>) {
        if self.triggers_save_in_flight {
            return;
        }
        if self.triggers_save_queue.is_empty() {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            let actions = std::mem::take(&mut self.triggers_save_queue);
            let _ = self.triggers_store.revert_to_persisted();
            self.on_triggers_profile_changed(cx);
            self.fail_triggers_actions(
                actions,
                &t("notices.daemon_offline_save_triggers"),
                cx,
            );
            return;
        }
        let content = match self.triggers_store.profile_yaml() {
            Ok(content) => content,
            Err(message) => {
                let actions = std::mem::take(&mut self.triggers_save_queue);
                let _ = self.triggers_store.revert_to_persisted();
                self.on_triggers_profile_changed(cx);
                self.fail_triggers_actions(actions, &message, cx);
                return;
            }
        };
        let actions = std::mem::take(&mut self.triggers_save_queue);
        let sent_seq = self.triggers_store.edit_seq();
        self.triggers_save_in_flight = true;
        let (rid, pending) = if let Some(revision) = self.triggers_store.revision() {
            (
                self.ipc.profile_save(TRIGGERS_PROFILE_ID, revision, &content),
                Pending::TriggersSave { sent_seq, actions },
            )
        } else {
            (
                self.ipc.profile_create(TRIGGERS_PROFILE_ID, &content),
                Pending::TriggersCreate { sent_seq, actions },
            )
        };
        self.track(rid, pending);
    }

    /// Retry queued mutations as `profile.create` when the built-in triggers
    /// Profile is still read-only or missing.
    pub(crate) fn start_triggers_create(&mut self, cx: &mut Context<Self>) {
        if self.triggers_save_queue.is_empty() {
            self.request_triggers_profile();
            return;
        }
        let content = match self.triggers_store.profile_yaml() {
            Ok(content) => content,
            Err(message) => {
                let actions = std::mem::take(&mut self.triggers_save_queue);
                let _ = self.triggers_store.revert_to_persisted();
                self.on_triggers_profile_changed(cx);
                self.fail_triggers_actions(actions, &message, cx);
                return;
            }
        };
        let actions = std::mem::take(&mut self.triggers_save_queue);
        let sent_seq = self.triggers_store.edit_seq();
        self.triggers_save_in_flight = true;
        let rid = self.ipc.profile_create(TRIGGERS_PROFILE_ID, &content);
        self.track(
            rid,
            Pending::TriggersCreate { sent_seq, actions },
        );
    }

    /// Handle a Core `Response::Saved` for a triggers Profile mutation.
    pub(crate) fn handle_triggers_saved(
        &mut self,
        sent_seq: u64,
        actions: Vec<TriggersSaveAction>,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.triggers_store.set_revision(revision, sent_seq);
        self.triggers_save_in_flight = false;
        self.finish_triggers_actions(actions, cx);
        if !self.triggers_save_queue.is_empty() {
            self.drive_triggers_save(cx);
        } else if self.triggers_store.edit_seq() > sent_seq {
            self.triggers_save_queue.push(TriggersSaveAction::Commit);
            self.drive_triggers_save(cx);
        }
    }

    fn finish_triggers_actions(
        &mut self,
        actions: Vec<TriggersSaveAction>,
        cx: &mut Context<Self>,
    ) {
        for action in actions {
            match action {
                TriggersSaveAction::Dialog { rule_id } => {
                    self.settings_ui
                        .config_panels
                        .triggers
                        .rule_saved(&rule_id);
                    self.settings_ui.config_panels.dropdown = None;
                    self.clear_config_panel_inputs(&["trg-d-name", "trg-d-delay"]);
                    self.notice_success(t("settings.triggers.saved"), cx);
                }
                TriggersSaveAction::Commit
                | TriggersSaveAction::ToggleEnabled { .. }
                | TriggersSaveAction::ToggleSession { .. } => {
                    self.notice_success(t("settings.triggers.saved"), cx);
                }
            }
        }
    }

    /// Roll back optimistic edits and surface the structured error.
    pub(crate) fn fail_triggers_actions(
        &mut self,
        actions: Vec<TriggersSaveAction>,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        let mut notice: Option<String> = None;
        for action in actions {
            if let TriggersSaveAction::Dialog { .. } = action {
                if self.settings_ui.config_panels.triggers.rule_dialog.is_some() {
                    self.settings_ui
                        .config_panels
                        .triggers
                        .set_dialog_error(Some(
                            t_args(
                                "settings.triggers.save_failed",
                                &[("message", message.to_string())],
                            ),
                        ));
                    continue;
                }
            }
            notice = Some(t_args(
                "settings.triggers.save_failed",
                &[("message", message.to_string())],
            ));
        }
        if let Some(text) = notice {
            self.notice_error(text, cx);
        }
    }

    /// Handle an IPC request error for a pending triggers Profile request.
    pub(crate) fn on_triggers_request_error(
        &mut self,
        pending: Pending,
        message: String,
        cx: &mut Context<Self>,
    ) {
        match pending {
            Pending::TriggersRead => {
                self.notice_error(
                    t_args(
                        "notices.read_profile_for_triggers_failed",
                        &[
                            ("config", TRIGGERS_PROFILE_ID.to_string()),
                            ("message", message),
                        ],
                    ),
                    cx,
                );
            }
            Pending::TriggersSave { actions, .. } => {
                if message.contains("builtin_read_only") || message.contains("not_found") {
                    self.triggers_save_in_flight = false;
                    let mut all = actions;
                    all.extend(self.triggers_save_queue.drain(..));
                    self.triggers_save_queue = all;
                    self.start_triggers_create(cx);
                    return;
                }
                self.triggers_save_in_flight = false;
                let mut all = actions;
                all.extend(self.triggers_save_queue.drain(..));
                let _ = self.triggers_store.revert_to_persisted();
                self.on_triggers_profile_changed(cx);
                self.fail_triggers_actions(all, &message, cx);
                self.request_triggers_profile();
            }
            Pending::TriggersCreate { actions, .. } => {
                self.triggers_save_in_flight = false;
                let mut all = actions;
                all.extend(self.triggers_save_queue.drain(..));
                let _ = self.triggers_store.revert_to_persisted();
                self.on_triggers_profile_changed(cx);
                self.fail_triggers_actions(all, &message, cx);
                self.request_triggers_profile();
            }
            _ => {}
        }
    }
}
