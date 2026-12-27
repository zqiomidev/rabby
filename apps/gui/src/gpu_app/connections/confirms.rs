//! Delete/confirm, saved/error result handlers and toasts for connection-UI operations.


use gpui::{
    Context,
};

use super::super::{GuiApp, Pending};
use crate::config_file_edit::{
    connection_kind_from_meta, patch_yaml_fields, FieldPatch,
};
use crate::i18n::{t, t_args};

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn on_connections_ui_edit_document(
        &mut self,
        id: String,
        doc: dotterm_protocol::ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = crate::config_file_edit::ConnectionForm::detect_kind(&doc.content)
            .or_else(|| connection_kind_from_meta(self.profile_meta.get(&id)))
        else {
            self.notice_warning(t("connections.error.unsupported_kind"), cx);
            return;
        };
        let modal = modal_from_yaml(
            ui_kind_from_connection(kind),
            &doc.content,
            false,
            &id,
            doc.revision,
        );
        self.connections_ui.modal = Some(modal);
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_connections_ui_duplicate_document(
        &mut self,
        source_id: String,
        doc: dotterm_protocol::ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = crate::config_file_edit::ConnectionForm::detect_kind(&doc.content)
            .or_else(|| connection_kind_from_meta(self.profile_meta.get(&source_id)))
        else {
            self.notice_warning(t("connections.error.unsupported_kind"), cx);
            return;
        };
        let summary = self.profile_summaries.iter().find(|p| p.id == source_id);
        let builtin = summary.is_some_and(|s| s.auto)
            || doc.path.starts_with("builtin://")
            || doc.path.starts_with("auto://")
            || self
                .profile_meta
                .get(&source_id)
                .and_then(|m| m.path.as_deref())
                .is_some_and(|p| p.starts_with("builtin://") || p.starts_with("auto://"));
        let mut modal = modal_from_yaml(
            ui_kind_from_connection(kind),
            &doc.content,
            true,
            "",
            0,
        );
        modal.original_content = doc.content.clone();
        modal.profile_id.clear();
        if !builtin {
            let base = if modal.name.trim().is_empty() {
                source_id.clone()
            } else {
                modal.name.clone()
            };
            modal.name = t_args("connections.copy_name", &[("name", base)]);
        }
        // Keep the source name for built-ins; templates keep their name too.
        if builtin && modal.name.trim().is_empty() {
            modal.name = self.profile_display_name(&source_id);
        }
        modal.is_new = true;
        self.connections_ui.modal = Some(modal);
        self.connections_ui.picker_open = false;
        self.connections_ui.new_menu_open = false;
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_open_edit_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_read(id);
        self.track(
            rid,
            Pending::ConnectionsEditFetch {
                id: id.to_string(),
            },
        );
    }

    pub(in crate::gpu_app) fn ui_open_duplicate_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_read(id);
        self.track(
            rid,
            Pending::ConnectionsDuplicateFetch {
                source_id: id.to_string(),
            },
        );
    }

    pub(in crate::gpu_app) fn ui_toggle_blacklist(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut ui = self.ui_global_profiles_ui();
        if let Some(pos) = ui.blacklist.iter().position(|x| x == id) {
            ui.blacklist.remove(pos);
        } else {
            ui.blacklist.push(id.to_string());
        }
        self.ui_patch_global(
            cx,
            vec![FieldPatch::list("profiles.blacklist", ui.blacklist)],
            true,
        );
        self.rebuild_picker_items();
    }

    pub(in crate::gpu_app) fn ui_ask_delete_profile(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        self.connections_ui.delete_profile = Some(UiDeleteProfile {
            id: id.to_string(),
            name,
        });
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_confirm_delete_profile(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.connections_ui.delete_profile.take() else {
            return;
        };
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.connections_ui.delete_profile = Some(confirm);
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_delete(&confirm.id);
        self.track(rid, Pending::ConnectionsDelete { id: confirm.id });
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_connections_ui_saved(&mut self, id: String, created: bool, cx: &mut Context<Self>) {
        self.connections_ui.modal = None;
        self.connections_ui.dropdown = None;
        self.connections_ui.inputs.remove("modal.password");
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ProfileMeta { id: id.clone() });
        let rid = self.ipc.profile_validate(&id);
        self.track(rid, Pending::ConnectionsValidate { id: id.clone() });
        if created {
            self.notice_success(t_args("connections.created", &[("id", id)]), cx);
        } else {
            self.notice_success(t_args("connections.saved", &[("id", id)]), cx);
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_connections_ui_saved_duplicate(&mut self, id: String, cx: &mut Context<Self>) {
        self.connections_ui.modal = None;
        self.connections_ui.dropdown = None;
        self.connections_ui.inputs.remove("modal.password");
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ProfileMeta { id: id.clone() });
        self.notice_success(t_args("connections.copied", &[("id", id)]), cx);
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_connections_ui_save_error(&mut self, code: &str, message: &str, cx: &mut Context<Self>) {
        let text = match code {
            "already_exists" => t("connections.error.already_exists"),
            "revision_conflict" => t("connections.error.revision_conflict"),
            "builtin_read_only" => t("connections.error.read_only"),
            _ => t_args(
                "connections.error.save_failed_code",
                &[("code", code.to_string()), ("message", message.to_string())],
            ),
        };
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.busy = false;
            modal.error = Some(text);
        } else {
            self.notice_error(text, cx);
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_connections_ui_delete_error(&mut self, code: &str, message: &str, cx: &mut Context<Self>) {
        if code == "builtin_read_only" {
            self.notice_warning(t("connections.error.read_only"), cx);
        } else {
            self.notice_error(
                t_args("connections.error.delete_failed", &[("message", message.to_string())]),
                cx,
            );
        }
    }

    pub(in crate::gpu_app) fn on_connections_ui_deleted(&mut self, id: String, cx: &mut Context<Self>) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        self.recent_profiles.retain(|p| p != &id);
        let ui = self.ui_global_profiles_ui();
        if ui.blacklist.iter().any(|p| p == &id) {
            let remaining: Vec<String> = ui
                .blacklist
                .into_iter()
                .filter(|p| p != &id)
                .collect();
            self.ui_patch_global(
                cx,
                vec![FieldPatch::list("profiles.blacklist", remaining)],
                true,
            );
        }
        self.rebuild_picker_items();
        self.notice_success(t_args("connections.deleted", &[("id", id)]), cx);
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_connections_ui_group_move_document(
        &mut self,
        id: String,
        doc: dotterm_protocol::ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let content = patch_yaml_fields(&doc.content, &[FieldPatch::remove("group")]);
        if content == doc.content {
            return;
        }
        if matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            let rid = self.ipc.profile_save(&id, doc.revision, &content);
            self.track(rid, Pending::ConnectionsGroupMoveSave { id });
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_connections_ui_group_move_saved(&mut self, _id: String, cx: &mut Context<Self>) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_modal_sync_after_row_change(&mut self) {
        self.connections_ui.sync_inputs = true;
    }


    pub(in crate::gpu_app) fn on_connections_ui_request_error(
        &mut self,
        pending: Pending,
        message: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.busy = false;
            if !message.is_empty() {
                modal.error = Some(message.clone());
            }
        }
        if !message.is_empty() {
            self.notice_error(message, cx);
        }
        match pending {
            Pending::ConnectionsDelete { .. } => {
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
            }
            _ => {}
        }
        cx.notify();
    }
}

impl GuiApp {
    /// Profile read failure surfaced as a short-lived toast.
    pub(in crate::gpu_app) fn on_connections_fetch_error(
        &mut self,
        duplicate: bool,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        let text = if duplicate {
            t_args("notices.duplicate_failed", &[("message", message.to_string())])
        } else if code == "builtin_read_only" {
            t("connections.read_only_hint")
        } else {
            t_args("notices.profile_read_failed", &[("message", message.to_string())])
        };
        self.notice_error(text, cx);
    }

    /// Validation diagnostics reported after a profile write.
    pub(in crate::gpu_app) fn on_connections_validated(
        &mut self,
        id: String,
        diagnostics: Vec<dotterm_protocol::Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        let _ = id;
        if let Some(diag) = diagnostics.iter().find(|d| d.severity == "error") {
            let detail = format!("{}: {}", diag.code, diag.message);
            self.notice_warning(
                t_args("connections.validation_warning", &[("message", detail)]),
                cx,
            );
        }
    }
}
