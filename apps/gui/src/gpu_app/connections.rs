//! "配置和连接" management page (Tabby `profilesSettingsTab` parity) and the
//! new/edit connection modal (Tabby `editProfileModal` + per-type settings).
//!
//! Self-contained module: the settings shell (another branch) only needs to
//! call [`GuiApp::render_connections_page`] for the page body and
//! [`GuiApp::render_connections_modals`] once at the window root for the
//! editor / delete-confirm overlays. All Core interaction goes through the
//! existing `IpcClient` profile requests and `Pending` responses.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Rgba, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState, TextareaState};
use dotterm_protocol::ProfileDocument;
use dotterm_theme::Color;

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color, semantic_kind, ShellIconKind};
use super::util::{input_widget, textarea_widget, tip, to_gpui, Palette, RADIUS_LG, RADIUS_MD, RADIUS_SM};
use super::{GuiApp, Pending};
use crate::config_file_edit::{
    build_connection_groups, duplicate_profile_id, is_valid_secret_ref, patch_yaml_fields,
    replace_top_level_id, suggest_connection_id, tab_for_field, tabs_for_kind,
    validate_profile_id_full, ConnectionForm, ConnectionGroupKind, ConnectionKind, ConnectionTab,
    FieldPatch, FormField, AUTH_METHODS, FLOW_CONTROLS, KNOWN_HOSTS_POLICIES, LINE_ENDINGS,
    LOCAL_SHELL_PRESETS, PARITIES, STOP_BITS, WSL_SHELL_PRESETS,
};
use crate::i18n::{t, t_args};

const MODAL_WIDTH: f32 = 840.0;
const MODAL_MIN_WIDTH: f32 = 340.0;
const MODAL_HEIGHT_MAX: f32 = 720.0;
const MODAL_HEIGHT_MIN: f32 = 420.0;
const MODAL_HEADER_H: f32 = 52.0;
const MODAL_FOOTER_H: f32 = 56.0;
const MODAL_PAD_X: f32 = 24.0;
const MODAL_LEFT_WIDTH: f32 = 250.0;
const MODAL_COL_GAP: f32 = 24.0;
const MODAL_CONTROL_WIDTH: f32 = 320.0;
const MODAL_TAB_WIDTH: f32 = 112.0;
const MODAL_TAB_STRIP_H: f32 = 40.0;
const MODAL_KIND_ROW_H: f32 = 30.0;
const MODAL_KIND_CHIP_W: f32 = 88.0;
const MODAL_KIND_CHIP_GAP: f32 = 6.0;
const MODAL_KIND_LABEL_W: f32 = 30.0;
const MODAL_LEFT_INPUT_H: f32 = 56.0;
const MODAL_LEFT_ICON_H: f32 = 86.0;
const MODAL_LEFT_GAP: f32 = 12.0;
const MODAL_ROW_INPUT_H: f32 = 48.0;
const MODAL_ROW_TEXTAREA_H: f32 = 88.0;
const MODAL_ROW_GAP: f32 = 6.0;
const MODAL_CHOICE_CHIP_W: f32 = 156.0;
const MODAL_CHOICE_CHIP_H: f32 = 30.0;
const MODAL_CHOICE_GAP: f32 = 8.0;
const CONNECTIONS_CONTENT_MAX_WIDTH: f32 = 780.0;
const CONNECTIONS_ICON_PRESETS: &[&str] = &[
    "terminal", "local", "ssh", "serial", "telnet", "wsl", "ubuntu", "bash",
];

#[derive(Clone)]
pub(super) enum ConnectionModalMode {
    New { kind: ConnectionKind },
    Edit { id: String, revision: u64, original: String },
}

#[derive(Clone)]
pub(super) struct ConnectionModal {
    pub mode: ConnectionModalMode,
    pub form: ConnectionForm,
    pub error: Option<String>,
    /// Field that caused the last local validation error; drives both the
    /// active tab and the inline red error under that control.
    pub error_field: Option<FormField>,
    pub active_tab: ConnectionTab,
    pub busy: bool,
    pub needs_sync: bool,
}

#[derive(Clone)]
pub(super) struct ConnectionDeleteConfirm {
    pub id: String,
    pub name: String,
}

/// Self-contained state for the connections page + modal. Default has no
/// input entities (state-only `GuiApp::new()` smoke tests); `GuiApp::new_in`
/// calls `init_connections_inputs` once a window exists.
#[derive(Default)]
pub(super) struct ConnectionsState {
    pub filter: String,
    pub search_input: Option<Entity<InputState>>,
    pub inputs: HashMap<FormField, Entity<InputState>>,
    pub textareas: HashMap<FormField, Entity<TextareaState>>,
    pub subscriptions: Vec<Subscription>,
    pub modal: Option<ConnectionModal>,
    pub delete_confirm: Option<ConnectionDeleteConfirm>,
}

impl GuiApp {
    // ------------------------------------------------------------------
    // Initialization
    // ------------------------------------------------------------------

    /// Create the search box and modal field inputs once (called from
    /// `GuiApp::new_in`). State-only constructors leave them empty.
    pub(super) fn init_connections_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("connections.filter_placeholder")));
        let sub = cx.subscribe_in(&search, window, |this, input, event, _window, cx| {
            if let BaseInputEvent::Change = event {
                this.connections.filter = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        self.connections.subscriptions.push(sub);
        self.connections.search_input = Some(search);

        for &field in FormField::INPUT_FIELDS {
            if field.is_choice() {
                continue;
            }
            let hint_key = field.hint_key();
            let placeholder = if hint_key.is_empty() {
                t(field.label_key())
            } else {
                t(hint_key)
            };
            if field.is_multiline() {
                let entity = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(2, 6)
                        .placeholder(placeholder)
                });
                let sub = cx.subscribe_in(&entity, window, move |this, input, event, _window, cx| {
                    if let BaseInputEvent::Change = event {
                        let value = input.read(cx).value().to_string();
                        if let Some(modal) = this.connections.modal.as_mut() {
                            modal.form.set_field_text(field, value);
                            modal.error = None;
                            modal.error_field = None;
                        }
                        cx.notify();
                    }
                });
                self.connections.subscriptions.push(sub);
                self.connections.textareas.insert(field, entity);
            } else {
                let entity = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                let sub = cx.subscribe_in(&entity, window, move |this, input, event, _window, cx| {
                    if let BaseInputEvent::Change = event {
                        let value = input.read(cx).value().to_string();
                        if let Some(modal) = this.connections.modal.as_mut() {
                            modal.form.set_field_text(field, value);
                            modal.error = None;
                            modal.error_field = None;
                        }
                        cx.notify();
                    }
                });
                self.connections.subscriptions.push(sub);
                self.connections.inputs.insert(field, entity);
            }
        }
    }

    fn sync_connection_modal_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.connections.modal.as_ref().map(|m| m.form.clone()) else {
            return;
        };
        let inputs: Vec<(FormField, Entity<InputState>)> = self
            .connections
            .inputs
            .iter()
            .map(|(field, entity)| (*field, entity.clone()))
            .collect();
        for (field, entity) in inputs {
            let value = form.field_text(field);
            entity.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        let textareas: Vec<(FormField, Entity<TextareaState>)> = self
            .connections
            .textareas
            .iter()
            .map(|(field, entity)| (*field, entity.clone()))
            .collect();
        for (field, entity) in textareas {
            let value = form.field_text(field);
            entity.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        if let Some(modal) = self.connections.modal.as_mut() {
            modal.needs_sync = false;
        }
        if let Some(entity) = self.connections.inputs.get(&FormField::Name).cloned() {
            entity.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    fn collect_connection_form_from_inputs(&mut self, cx: &mut Context<Self>) {
        let values: Vec<(FormField, String)> = self
            .connections
            .inputs
            .iter()
            .map(|(field, entity)| (*field, entity.read(cx).value().to_string()))
            .collect();
        let areas: Vec<(FormField, String)> = self
            .connections
            .textareas
            .iter()
            .map(|(field, entity)| (*field, entity.read(cx).value().to_string()))
            .collect();
        if let Some(modal) = self.connections.modal.as_mut() {
            for (field, value) in values {
                modal.form.set_field_text(field, value);
            }
            for (field, value) in areas {
                modal.form.set_field_text(field, value);
            }
        }
    }

    fn set_connection_field(
        &mut self,
        field: FormField,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.connections.modal.as_mut() {
            modal.form.set_field_text(field, value.clone());
            modal.error = None;
            modal.error_field = None;
        }
        if let Some(entity) = self.connections.inputs.get(&field).cloned() {
            entity.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
        } else if let Some(entity) = self.connections.textareas.get(&field).cloned() {
            entity.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        // Choice chips / icon presets are not focusable; if clicking one hides
        // the previously focused input (e.g. switching auth method), keep the
        // root focused so global keys (Esc / Ctrl+Enter) still work.
        self.focus_root(window, cx);
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Page actions
    // ------------------------------------------------------------------

    fn open_new_connection_modal(&mut self, kind: ConnectionKind, cx: &mut Context<Self>) {
        self.connections.delete_confirm = None;
        let form = ConnectionForm::from_template(kind);
        self.connections.modal = Some(ConnectionModal {
            mode: ConnectionModalMode::New { kind },
            form,
            error: None,
            error_field: None,
            active_tab: ConnectionTab::General,
            busy: false,
            needs_sync: true,
        });
        cx.notify();
    }

    fn switch_new_connection_kind(
        &mut self,
        kind: ConnectionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.connections.modal.as_mut() else {
            return;
        };
        let ConnectionModalMode::New { .. } = modal.mode else {
            return;
        };
        if modal.form.kind == kind {
            return;
        }
        let old_kind = modal.form.kind;
        let old_name = modal.form.name.trim().to_string();
        let mut next = ConnectionForm::from_template(kind);
        let default_names = ["New Profile", "New Config", "SSH", "Serial", "WSL", "Telnet"];
        let keep_name = !old_name.is_empty() && !default_names.contains(&old_name.as_str());
        if keep_name {
            next.name = modal.form.name.clone();
        }
        if !modal.form.id.trim().is_empty() && !old_id_is_default(old_kind, &modal.form.id) {
            next.id = modal.form.id.clone();
        }
        next.tags = modal.form.tags.clone();
        next.icon = modal.form.icon.clone();
        next.icon_color = modal.form.icon_color.clone();
        modal.mode = ConnectionModalMode::New { kind };
        modal.form = next;
        modal.error = None;
        modal.error_field = None;
        modal.active_tab = ConnectionTab::General;
        modal.needs_sync = true;
        self.focus_root(window, cx);
        cx.notify();
    }

    fn set_connection_tab(
        &mut self,
        tab: ConnectionTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.connections.modal.as_mut() {
            if modal.active_tab != tab {
                modal.active_tab = tab;
            }
        }
        // Switching tabs unmounts the previous tab's inputs; focus the root so
        // Escape / Ctrl+Enter keep working until the next field is clicked.
        self.focus_root(window, cx);
        cx.notify();
    }

    fn open_edit_connection_modal(&mut self, id: &str, cx: &mut Context<Self>) {
        let read_only = self.connections_read_only(id);
        if read_only {
            self.notice_info(t("connections.read_only_hint"), cx);
            return;
        }
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_read_profile"), cx);
            return;
        }
        self.connections.delete_confirm = None;
        let rid = self.ipc.profile_read(id);
        self.track(rid, Pending::ConnectionsEditFetch { id: id.to_string() });
        cx.notify();
    }

    fn connections_read_only(&self, id: &str) -> bool {
        let summary = self.profile_summaries.iter().find(|p| p.id == id);
        let meta = self.profile_meta.get(id);
        let auto = summary.map(|s| s.auto).unwrap_or(false);
        let path = meta.and_then(|m| m.path.as_deref());
        crate::config_file_edit::profile_origin(id, auto, path).is_read_only()
    }

    fn duplicate_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.core_offline_read_profile"), cx);
            return;
        }
        let rid = self.ipc.profile_read(id);
        self.track(rid, Pending::ConnectionsDuplicateFetch { source_id: id.to_string() });
        cx.notify();
    }

    fn ask_delete_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        let name = self.profile_display_name(id);
        self.connections.delete_confirm = Some(ConnectionDeleteConfirm {
            id: id.to_string(),
            name,
        });
        cx.notify();
    }

    fn confirm_delete_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        self.connections.delete_confirm = None;
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_delete(id);
        self.track(rid, Pending::ConnectionsDelete { id: id.to_string() });
        cx.notify();
    }

    fn close_connection_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connections.modal.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        if self.connections.modal.take().is_some() {
            self.focus_root(window, cx);
            cx.notify();
        }
    }

    fn close_delete_confirm(&mut self, cx: &mut Context<Self>) {
        if self.connections.delete_confirm.take().is_some() {
            cx.notify();
        }
    }

    /// Global keyboard handling while the connection modal / delete confirm is
    /// open. `Some(true)` = consume + stop propagation, `Some(false)` = consume
    /// without stopping (typed keys still reach the focused input), `None` =
    /// not handled.
    pub(super) fn connections_overlay_key(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if self.connections.delete_confirm.is_some() {
            if key == "escape" {
                self.close_delete_confirm(cx);
                return Some(true);
            }
            return Some(false);
        }
        if self.connections.modal.is_some() {
            if key == "escape" {
                self.close_connection_modal(window, cx);
                return Some(true);
            }
            if key == "enter" && ctrl && !shift && !alt {
                self.submit_connection_modal(window, cx);
                return Some(true);
            }
            return Some(false);
        }
        None
    }

    fn submit_connection_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connections.modal.as_ref().is_none_or(|m| m.busy) {
            return;
        }
        self.collect_connection_form_from_inputs(cx);
        self.focus_root(window, cx);
        let Some(modal) = self.connections.modal.as_ref() else {
            return;
        };
        if let Err(err) = modal.form.validate() {
            let kind = modal.form.kind;
            let tabs = tabs_for_kind(kind);
            let target = tab_for_field(kind, err.field)
                .filter(|tab| tabs.contains(tab))
                .unwrap_or(tabs[0]);
            if let Some(modal) = self.connections.modal.as_mut() {
                modal.error = Some(t(err.key));
                modal.error_field = Some(err.field);
                modal.active_tab = target;
            }
            cx.notify();
            return;
        }
        let mode = modal.mode.clone();
        let form = modal.form.clone();
        match mode {
            ConnectionModalMode::New { kind: _ } => {
                let existing: HashSet<String> = self.profile_summaries.iter().map(|p| p.id.clone()).collect();
                let id_input = form.id.trim().to_string();
                let id = if id_input.is_empty() {
                    suggest_connection_id(form.kind, &form.name, form.id_hint_endpoint(), &existing)
                } else {
                    if !validate_profile_id_full(&id_input) {
                        if let Some(modal) = self.connections.modal.as_mut() {
                            modal.error = Some(t("connections.error.id_invalid"));
                            modal.error_field = Some(FormField::Id);
                            modal.active_tab = ConnectionTab::General;
                        }
                        cx.notify();
                        return;
                    }
                    id_input
                };
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.form.id = id.clone();
                }
                let content = form.to_yaml_new(&id);
                if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
                    if let Some(modal) = self.connections.modal.as_mut() {
                        modal.error = Some(t("connections.error.core_offline"));
                        modal.error_field = None;
                    }
                    cx.notify();
                    return;
                }
                let rid = self.ipc.profile_create(&id, &content);
                self.track(rid, Pending::ConnectionsCreate { id, duplicate: false });
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.busy = true;
                    modal.error = None;
                    modal.error_field = None;
                }
                cx.notify();
            }
            ConnectionModalMode::Edit { id, revision, original } => {
                let content = form.apply_to_existing(&original);
                if content == original {
                    self.connections.modal = None;
                    cx.notify();
                    return;
                }
                if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
                    if let Some(modal) = self.connections.modal.as_mut() {
                        modal.error = Some(t("connections.error.core_offline"));
                        modal.error_field = None;
                    }
                    cx.notify();
                    return;
                }
                let rid = self.ipc.profile_save(&id, revision, &content);
                self.track(rid, Pending::ConnectionsSave { id });
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.busy = true;
                    modal.error = None;
                    modal.error_field = None;
                }
                cx.notify();
            }
        }
    }

    // ------------------------------------------------------------------
    // Core response handlers (called from gpu_app.rs dispatch)
    // ------------------------------------------------------------------

    pub(super) fn on_connections_edit_document(
        &mut self,
        id: String,
        doc: ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let kind = ConnectionForm::detect_kind(&doc.content)
            .or_else(|| crate::config_file_edit::connection_kind_from_meta(self.profile_meta.get(&id)));
        let Some(kind) = kind else {
            self.notice_warning(t("connections.error.unsupported_kind"), cx);
            return;
        };
        let form = ConnectionForm::from_yaml(kind, &doc.content);
        self.connections.delete_confirm = None;
        self.connections.modal = Some(ConnectionModal {
            mode: ConnectionModalMode::Edit {
                id,
                revision: doc.revision,
                original: doc.content,
            },
            form,
            error: None,
            error_field: None,
            active_tab: ConnectionTab::General,
            busy: false,
            needs_sync: true,
        });
        cx.notify();
    }

    pub(super) fn on_connections_duplicate_document(
        &mut self,
        source_id: String,
        doc: ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let existing: HashSet<String> = self.profile_summaries.iter().map(|p| p.id.clone()).collect();
        let new_id = duplicate_profile_id(&source_id, &existing);
        let kind = ConnectionForm::detect_kind(&doc.content).unwrap_or(ConnectionKind::Local);
        let source_form = ConnectionForm::from_yaml(kind, &doc.content);
        let base_name = if source_form.name.trim().is_empty() {
            self.profile_display_name(&source_id)
        } else {
            source_form.name.trim().to_string()
        };
        let new_name = t_args("connections.copy_name", &[("name", base_name)]);
        let content = replace_top_level_id(&doc.content, &new_id).unwrap_or_else(|| doc.content.clone());
        let content = patch_yaml_fields(&content, &[FieldPatch::scalar("name", new_name)]);
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("connections.error.core_offline"), cx);
            return;
        }
        let rid = self.ipc.profile_create(&new_id, &content);
        self.track(rid, Pending::ConnectionsCreate { id: new_id, duplicate: true });
        cx.notify();
    }

    pub(super) fn on_connections_fetch_error(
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

    pub(super) fn on_connections_created(
        &mut self,
        id: String,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) {
        self.connections.modal = None;
        self.refresh_connections_after_write(&id);
        if duplicate {
            self.notice_success(t_args("connections.copied", &[("id", id)]), cx);
        } else {
            self.notice_success(t_args("connections.created", &[("id", id)]), cx);
        }
    }

    pub(super) fn on_connections_saved(&mut self, id: String, cx: &mut Context<Self>) {
        self.connections.modal = None;
        self.refresh_connections_after_write(&id);
        self.notice_success(t_args("connections.saved", &[("id", id)]), cx);
    }

    fn refresh_connections_after_write(&mut self, id: &str) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.profile_read(id);
        self.track(rid, Pending::ProfileMeta { id: id.to_string() });
        let rid = self.ipc.profile_validate(id);
        self.track(rid, Pending::ConnectionsValidate { id: id.to_string() });
    }

    pub(super) fn on_connections_validated(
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

    pub(super) fn on_connections_save_error(
        &mut self,
        duplicate: bool,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if duplicate {
            // Copy-to-custom never has an open modal; surface as a toast.
            self.notice_error(t_args("notices.duplicate_failed", &[("message", message.to_string())]), cx);
            return;
        }
        let text = match code {
            "already_exists" => t("connections.error.already_exists"),
            "revision_conflict" => t("connections.error.revision_conflict"),
            "builtin_read_only" => t("connections.error.read_only"),
            _ => t_args(
                "connections.error.save_failed_code",
                &[("code", code.to_string()), ("message", message.to_string())],
            ),
        };
        if let Some(modal) = self.connections.modal.as_mut() {
            modal.busy = false;
            modal.error = Some(text);
            modal.error_field = None;
        } else {
            self.notice_error(text, cx);
        }
        cx.notify();
    }

    pub(super) fn on_connections_delete_error(
        &mut self,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if code == "builtin_read_only" {
            self.notice_warning(t("connections.error.read_only"), cx);
        } else {
            self.notice_error(
                t_args("connections.error.delete_failed", &[("message", message.to_string())]),
                cx,
            );
        }
    }

    pub(super) fn on_connections_deleted(&mut self, id: String, cx: &mut Context<Self>) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        self.notice_success(t_args("connections.deleted", &[("id", id)]), cx);
        cx.notify();
    }

    /// Transport-level failure (`ClientEvent::RequestError`) for one of our
    /// requests: unlock the modal / dismiss busy state so the UI never hangs.
    pub(super) fn on_connections_request_error(
        &mut self,
        pending: Pending,
        message: String,
        cx: &mut Context<Self>,
    ) {
        match pending {
            Pending::ConnectionsCreate { id, duplicate: true } | Pending::ConnectionsSave { id } => {
                let _ = id;
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.busy = false;
                    modal.error = Some(message);
                    modal.error_field = None;
                } else {
                    self.notice_error(message, cx);
                }
                cx.notify();
            }
            Pending::ConnectionsCreate { id: _, duplicate: false } => {
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.busy = false;
                    modal.error = Some(message);
                    modal.error_field = None;
                } else {
                    self.notice_error(message, cx);
                }
                cx.notify();
            }
            Pending::ConnectionsEditFetch { .. } | Pending::ConnectionsDuplicateFetch { .. } => {
                if !message.is_empty() {
                    self.notice_error(message, cx);
                }
            }
            Pending::ConnectionsDelete { .. } => {
                if !message.is_empty() {
                    self.notice_error(message, cx);
                }
            }
            _ => {
                if !message.is_empty() {
                    self.notice_error(message, cx);
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Page rendering
    // ------------------------------------------------------------------

    pub(super) fn render_connections_page(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let filter_empty = self.connections.filter.trim().is_empty();
        let groups = build_connection_groups(
            &self.profile_summaries,
            &self.profile_meta,
            &self.connections.filter,
        );

        // Search box (Tabby input group: icon + input).
        let search_input = self.connections.search_input.clone();
        let search_box = div()
            .id("connections-filter-box")
            .flex()
            .items_center()
            .gap(gpui::rems(8.0 / 13.0))
            .flex_1()
            .min_w(gpui::rems(0.0 / 13.0))
            .h(gpui::rems(34.0 / 13.0))
            .px(gpui::rems(10.0 / 13.0))
            .rounded(gpui::rems(RADIUS_SM / 13.0))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_default)
            .child(icon("search", 15.0, p.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w(gpui::rems(0.0 / 13.0))
                    .overflow_hidden()
                    .text_size(gpui::rems(1.0))
                    .text_color(p.text_primary)
                    .children(search_input.map(|input| input_widget(&input))),
            );

        let new_button = div()
            .id("connections-new")
            .role(Role::Button)
            .aria_label(t("connections.new"))
            .flex()
            .items_center()
            .gap(gpui::rems(6.0 / 13.0))
            .h(gpui::rems(34.0 / 13.0))
            .px(gpui::rems(14.0 / 13.0))
            .ml(gpui::rems(12.0 / 13.0))
            .flex_shrink_0()
            .rounded(gpui::rems(RADIUS_MD / 13.0))
            .bg(p.accent)
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.open_new_connection_modal(ConnectionKind::Local, cx);
            }))
            .child(icon("plus", 14.0, p.text_inverse))
            .child(
                div()
                    .text_size(gpui::rems(1.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.text_inverse)
                    .child(SharedString::from(t("connections.new"))),
            );

        let header = div().flex().items_center().w_full().mb(gpui::rems(14.0 / 13.0)).child(search_box).child(new_button);

        let mut list_children: Vec<AnyElement> = Vec::new();
        for group in groups {
            let title = match group.kind {
                ConnectionGroupKind::User => group
                    .tag
                    .clone()
                    .unwrap_or_else(|| t("connections.group_ungrouped")),
                ConnectionGroupKind::Pc => t("connections.group_pc"),
                ConnectionGroupKind::SshConfig => t("connections.group_ssh_config"),
                ConnectionGroupKind::Wsl => t("connections.group_wsl"),
                ConnectionGroupKind::Serial => t("connections.group_serial"),
                ConnectionGroupKind::Autodetect => t("connections.group_auto"),
                ConnectionGroupKind::Builtin => t("connections.group_builtin"),
            };
            list_children.push(
                div()
                    .flex()
                    .items_center()
                    .gap(gpui::rems(8.0 / 13.0))
                    .h(gpui::rems(34.0 / 13.0))
                    .px(gpui::rems(12.0 / 13.0))
                    .child(icon("folder", 15.0, p.text_muted))
                    .child(
                        div()
                            .text_size(gpui::rems(1.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(title)),
                    )
                    .into_any_element(),
            );

            for item in group.items {
                let meta = self.profile_meta.get(&item.id);
                let badge = meta
                    .and_then(|m| m.badge())
                    .unwrap_or_else(|| match item.kind {
                        Some(ConnectionKind::Ssh) => "SSH",
                        Some(ConnectionKind::Serial) => "SERIAL",
                        Some(ConnectionKind::Telnet) => "TELNET",
                        Some(ConnectionKind::Wsl) => "WSL",
                        _ => "LOCAL",
                    });
                let icon_kind = kind_for(&item.id, &item.name, badge, meta, None);
                let icon_color = parse_icon_color(meta);
                let custom_svg = meta.and_then(|m| m.custom_icon_svg.clone());
                let read_only = item.is_read_only();

                let row_id = SharedString::from(format!("conn-row-{}", item.id));
                let mut row = div()
                    .id(row_id)
                    .group("conn-row")
                    .flex()
                    .items_center()
                    .gap(gpui::rems(10.0 / 13.0))
                    .w_full()
                    .h(gpui::rems(40.0 / 13.0))
                    .pl(gpui::rems(22.0 / 13.0))
                    .pr(gpui::rems(12.0 / 13.0))
                    .hover(|s| s.bg(p.bg_hover));
                if read_only {
                    row = row.on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.notice_info(t("connections.read_only_hint"), cx);
                    }));
                } else {
                    let edit_id = item.id.clone();
                    row = row.cursor_pointer().on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| {
                            this.open_edit_connection_modal(&edit_id, cx);
                        },
                    ));
                }

                let is_default =
                    self.resolve_default_profile().as_deref() == Some(item.id.as_str());
                let default_id = item.id.clone();
                let default_label = if is_default {
                    t("common.default_terminal")
                } else {
                    t("common.set_default_terminal")
                };
                let default_btn = tip(
                    div()
                        .id(SharedString::from(format!("conn-default-{}", item.id)))
                        .role(Role::Button)
                        .aria_label(default_label.clone())
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(gpui::rems(26.0 / 13.0))
                        .h(gpui::rems(26.0 / 13.0))
                        .rounded(gpui::rems(RADIUS_MD / 13.0))
                        .opacity(if is_default { 1.0 } else { 0.0 })
                        .group_hover("conn-row", |s| s.opacity(1.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.bg_active))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            this.set_default_profile(&default_id.clone(), cx);
                        }))
                        .child(icon(
                            if is_default { "check" } else { "terminal" },
                            14.0,
                            if is_default { p.accent } else { p.text_secondary },
                        )),
                    default_label,
                    &p,
                );

                let play_id = item.id.clone();
                let play = tip(
                    div()
                        .id(SharedString::from(format!("conn-play-{}", item.id)))
                        .role(Role::Button)
                        .aria_label(t("connections.launch"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(gpui::rems(26.0 / 13.0))
                        .h(gpui::rems(26.0 / 13.0))
                        .rounded(gpui::rems(RADIUS_MD / 13.0))
                        .opacity(0.0)
                        .group_hover("conn-row", |s| s.opacity(1.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.bg_active))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            this.open_session_for_profile(&play_id.clone(), cx);
                        }))
                        .child(icon("play", 14.0, p.text_secondary)),
                    t("connections.launch"),
                    &p,
                );

                row = row
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(gpui::rems(20.0 / 13.0))
                            .h(gpui::rems(20.0 / 13.0))
                            .flex_shrink_0()
                            .child(shell_badge(
                                icon_kind,
                                19.0,
                                Some(&self.theme),
                                icon_color,
                                custom_svg.as_deref(),
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(gpui::rems(210.0 / 13.0))
                            .truncate()
                            .text_size(gpui::rems(1.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(item.name.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(gpui::rems(0.0 / 13.0))
                            .truncate()
                            .text_size(gpui::rems(1.0))
                            .text_color(p.text_muted)
                            .child(SharedString::from(item.description.clone())),
                    );

                // Row actions (hover reveal, Tabby style). Right-to-left slot
                // order: delete, duplicate, edit, play, default.
                let mut actions = div()
                    .flex()
                    .items_center()
                    .gap(gpui::rems(2.0 / 13.0))
                    .flex_shrink_0()
                    .child(default_btn)
                    .child(play);
                if !read_only {
                    let edit_id = item.id.clone();
                    actions = actions.child(tip(
                        div()
                            .id(SharedString::from(format!("conn-edit-{}", item.id)))
                            .role(Role::Button)
                            .aria_label(t("connections.edit"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(gpui::rems(26.0 / 13.0))
                            .h(gpui::rems(26.0 / 13.0))
                            .rounded(gpui::rems(RADIUS_MD / 13.0))
                            .opacity(0.0)
                            .group_hover("conn-row", |s| s.opacity(1.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_active))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                                this.open_edit_connection_modal(&edit_id.clone(), cx);
                            }))
                            .child(icon("edit", 14.0, p.text_secondary)),
                        t("connections.edit"),
                        &p,
                    ));
                }
                let dup_id = item.id.clone();
                actions = actions.child(tip(
                    div()
                        .id(SharedString::from(format!("conn-dup-{}", item.id)))
                        .role(Role::Button)
                        .aria_label(t("connections.duplicate"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(gpui::rems(26.0 / 13.0))
                        .h(gpui::rems(26.0 / 13.0))
                        .rounded(gpui::rems(RADIUS_MD / 13.0))
                        .opacity(0.0)
                        .group_hover("conn-row", |s| s.opacity(1.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.bg_active))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            this.duplicate_connection(&dup_id.clone(), cx);
                        }))
                        .child(icon("copy", 14.0, p.text_secondary)),
                    t("connections.duplicate"),
                    &p,
                ));
                if !read_only {
                    let del_id = item.id.clone();
                    actions = actions.child(tip(
                        div()
                            .id(SharedString::from(format!("conn-del-{}", item.id)))
                            .role(Role::Button)
                            .aria_label(t("connections.delete"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(gpui::rems(26.0 / 13.0))
                            .h(gpui::rems(26.0 / 13.0))
                            .rounded(gpui::rems(RADIUS_MD / 13.0))
                            .opacity(0.0)
                            .group_hover("conn-row", |s| s.opacity(1.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_active))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                                this.ask_delete_connection(&del_id.clone(), cx);
                            }))
                            .child(icon("trash", 14.0, p.text_secondary)),
                        t("connections.delete"),
                        &p,
                    ));
                }
                row = row.child(actions);

                if item.diagnostic_errors > 0 || item.diagnostic_warnings > 0 {
                    let (color, label) = if item.diagnostic_errors > 0 {
                        (
                            p.danger,
                            t_args("connections.errors_count", &[("count", item.diagnostic_errors.to_string())]),
                        )
                    } else {
                        (
                            p.warning,
                            t_args(
                                "connections.warnings_count",
                                &[("count", item.diagnostic_warnings.to_string())],
                            ),
                        )
                    };
                    row = row.child(tip(
                        div()
                            .id(SharedString::from(format!("conn-diag-{}", item.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(gpui::rems(20.0 / 13.0))
                            .h(gpui::rems(20.0 / 13.0))
                            .flex_shrink_0()
                            .child(icon("alert", 15.0, color)),
                        label,
                        &p,
                    ));
                }

                if let Some(badge_el) = connection_type_badge(item.kind, &p) {
                    row = row.child(badge_el);
                }
                list_children.push(row.into_any_element());
            }
        }

        let list = if list_children.is_empty() {
            div()
                .id("connections-list")
                .flex()
                .flex_1()
                .min_h(gpui::rems(160.0 / 13.0))
                .flex_col()
                .items_center()
                .justify_center()
                .gap(gpui::rems(8.0 / 13.0))
                .rounded(gpui::rems(RADIUS_LG / 13.0))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .child(icon("terminal", 26.0, p.text_muted))
                .child(
                    div()
                        .text_size(gpui::rems(1.0))
                        .text_color(p.text_muted)
                        .child(SharedString::from(if filter_empty {
                            t("connections.empty")
                        } else {
                            t("connections.no_matching")
                        })),
                )
                .into_any_element()
        } else {
            div()
                .id("connections-list")
                .flex()
                .flex_1()
                .min_h(gpui::rems(0.0 / 13.0))
                .w_full()
                .flex_col()
                .rounded(gpui::rems(RADIUS_LG / 13.0))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_y_scroll()
                .py(gpui::rems(6.0 / 13.0))
                .children(list_children)
                .into_any_element()
        };

        let page_title = div()
            .id("connections-title")
            .flex()
            .items_center()
            .h(gpui::rems(32.0 / 13.0))
            .w_full()
            .mb(gpui::rems(16.0 / 13.0))
            .text_size(gpui::rems(24.0 / 13.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(p.text_primary)
            .child(SharedString::from(t("connections.title")));

        div()
            .id("connections-page")
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg_canvas)
            .child(
                div()
                    .w_full()
                    .max_w(px(CONNECTIONS_CONTENT_MAX_WIDTH))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(gpui::rems(0.0 / 13.0))
                    .px(gpui::rems(30.0 / 13.0))
                    .pt(gpui::rems(20.0 / 13.0))
                    .pb(gpui::rems(40.0 / 13.0))
                    .child(page_title)
                    .child(header)
                    .child(list),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------------
    // Modal rendering
    // ------------------------------------------------------------------

    pub(super) fn render_connections_modals(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self
            .connections
            .modal
            .as_ref()
            .is_some_and(|modal| modal.needs_sync)
        {
            self.sync_connection_modal_inputs(window, cx);
        }
        if let Some(confirm) = self.connections.delete_confirm.clone() {
            return Some(self.render_delete_confirm(&confirm, cx));
        }
        let modal = self.connections.modal.clone()?;
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let width = MODAL_WIDTH.min((vw - 32.0).max(MODAL_MIN_WIDTH));
        let height = (vh - 48.0).clamp(MODAL_HEIGHT_MIN, MODAL_HEIGHT_MAX);
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - height) / 2.0).max(12.0);
        let theme = self.theme.clone();
        let inputs = self.connections.inputs.clone();
        let textareas = self.connections.textareas.clone();

        let is_new = matches!(modal.mode, ConnectionModalMode::New { .. });
        let title = if is_new {
            t("connections.modal_new_title")
        } else {
            t("connections.modal_edit_title")
        };
        let header_meta = match &modal.mode {
            ConnectionModalMode::Edit { id, .. } => {
                format!("{id} · {}", kind_label(modal.form.kind))
            }
            ConnectionModalMode::New { .. } => String::new(),
        };

        let form = &modal.form;
        let kind = form.kind;
        let error_field = modal.error_field;
        let field_error = |field: FormField| -> Option<String> {
            if error_field == Some(field) {
                modal.error.clone()
            } else {
                None
            }
        };

        // ----- left column: fixed base information -----
        let mut left_col = div()
            .id("connection-modal-base")
            .w(px(MODAL_LEFT_WIDTH))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(MODAL_LEFT_GAP))
            .overflow_y_scroll();
        if is_new {
            left_col = left_col.child(modal_left_text_field(
                FormField::Id,
                inputs.get(&FormField::Id).cloned(),
                field_error(FormField::Id),
                &p,
            ));
        }
        left_col = left_col
            .child(modal_left_text_field(
                FormField::Name,
                inputs.get(&FormField::Name).cloned(),
                field_error(FormField::Name),
                &p,
            ))
            .child(modal_left_text_field(
                FormField::Tags,
                inputs.get(&FormField::Tags).cloned(),
                field_error(FormField::Tags),
                &p,
            ))
            .child(modal_left_icon_field(
                form,
                inputs.get(&FormField::Icon).cloned(),
                field_error(FormField::Icon),
                &theme,
                &p,
                cx,
            ))
            .child(modal_left_color_field(
                form,
                inputs.get(&FormField::IconColor).cloned(),
                field_error(FormField::IconColor),
                &p,
            ));

        // ----- right column: type-specific TabStrip + fields -----
        let mut right_col = div().flex().flex_1().min_w(gpui::rems(0.0 / 13.0)).flex_col();
        if is_new {
            right_col = right_col.child(modal_kind_selector_row(kind, &p, cx));
        }
        let tabs = tabs_for_kind(kind);
        let active_tab = if tabs.contains(&modal.active_tab) {
            modal.active_tab
        } else {
            tabs[0]
        };
        if tabs.len() > 1 {
            right_col = right_col.child(modal_tab_strip(tabs, active_tab, &p, cx));
        }

        let text_row = |field: FormField| -> AnyElement {
            modal_text_row(
                field,
                None,
                field_error(field),
                inputs.get(&field).cloned(),
                &p,
            )
        };
        let textarea_row = |field: FormField| -> AnyElement {
            modal_textarea_row(
                field,
                field_error(field),
                textareas.get(&field).cloned(),
                &p,
            )
        };
        let secret_row = |field: FormField, base: String, value: &str| -> AnyElement {
            modal_text_row(
                field,
                Some(secret_hint_with_status(base, value)),
                field_error(field),
                inputs.get(&field).cloned(),
                &p,
            )
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        match (kind, active_tab) {
            (ConnectionKind::Ssh, ConnectionTab::General) => {
                rows.push(text_row(FormField::Host));
                rows.push(text_row(FormField::Port));
                rows.push(text_row(FormField::Username));
            }
            (ConnectionKind::Ssh, ConnectionTab::Auth) => {
                rows.push(modal_choice_row(
                    FormField::AuthMethod,
                    auth_method_options(),
                    &form.auth_method,
                    field_error(FormField::AuthMethod),
                    &p,
                    cx,
                ));
                let method = form.auth_method.trim();
                let method = if method.is_empty() { "agent" } else { method };
                match method {
                    "private_key" => {
                        rows.push(text_row(FormField::PrivateKey));
                        rows.push(secret_row(
                            FormField::PassphraseSecret,
                            t("connections.hint.secret"),
                            &form.passphrase_secret,
                        ));
                    }
                    "password" => {
                        rows.push(secret_row(
                            FormField::PasswordSecret,
                            t("connections.hint.password_secret_required"),
                            &form.password_secret,
                        ));
                    }
                    "keyboard-interactive" => {
                        rows.push(secret_row(
                            FormField::PasswordSecret,
                            t("connections.hint.password_secret_optional"),
                            &form.password_secret,
                        ));
                    }
                    _ => {}
                }
            }
            (ConnectionKind::Ssh, ConnectionTab::Security) => {
                rows.push(modal_choice_row(
                    FormField::KnownHostsPolicy,
                    known_hosts_options(),
                    &form.known_hosts_policy,
                    field_error(FormField::KnownHostsPolicy),
                    &p,
                    cx,
                ));
                rows.push(text_row(FormField::KnownHostsPath));
            }
            (ConnectionKind::Local, ConnectionTab::General)
            | (ConnectionKind::Wsl, ConnectionTab::Environment) => {
                let presets = shell_preset_options(kind);
                rows.push(modal_choice_row(
                    FormField::ShellPreset,
                    presets,
                    &form.shell_preset,
                    field_error(FormField::ShellPreset),
                    &p,
                    cx,
                ));
                rows.push(text_row(FormField::ShellProgram));
                rows.push(textarea_row(FormField::ShellArgs));
                rows.push(text_row(FormField::Cwd));
                rows.push(textarea_row(FormField::Env));
            }
            (ConnectionKind::Wsl, ConnectionTab::General) => {
                rows.push(text_row(FormField::Distro));
                rows.push(text_row(FormField::Username));
            }
            (ConnectionKind::Serial, ConnectionTab::General) => {
                rows.push(text_row(FormField::Device));
            }
            (ConnectionKind::Serial, ConnectionTab::SerialParams) => {
                rows.push(text_row(FormField::BaudRate));
                rows.push(text_row(FormField::DataBits));
                rows.push(modal_choice_row(
                    FormField::Parity,
                    parity_options(),
                    &form.parity,
                    field_error(FormField::Parity),
                    &p,
                    cx,
                ));
                rows.push(modal_choice_row(
                    FormField::StopBits,
                    stop_bits_options(),
                    &form.stop_bits,
                    field_error(FormField::StopBits),
                    &p,
                    cx,
                ));
                rows.push(modal_choice_row(
                    FormField::FlowControl,
                    flow_control_options(),
                    &form.flow_control,
                    field_error(FormField::FlowControl),
                    &p,
                    cx,
                ));
                rows.push(text_row(FormField::Encoding));
                rows.push(modal_choice_row(
                    FormField::LineEnding,
                    line_ending_options(),
                    &form.line_ending,
                    field_error(FormField::LineEnding),
                    &p,
                    cx,
                ));
            }
            (ConnectionKind::Telnet, ConnectionTab::General) => {
                rows.push(text_row(FormField::Host));
                rows.push(text_row(FormField::Port));
            }
            (ConnectionKind::Telnet, ConnectionTab::Connection) => {
                rows.push(text_row(FormField::Encoding));
            }
            _ => {}
        }

        right_col = right_col.child(
            div()
                .id("connection-modal-tab-content")
                .flex()
                .flex_col()
                .gap(px(MODAL_ROW_GAP))
                .flex_1()
                .min_h(gpui::rems(0.0 / 13.0))
                .pt(gpui::rems(16.0 / 13.0))
                .overflow_y_scroll()
                .children(rows),
        );

        let error_el = if modal.error_field.is_none() {
            modal.error.clone().map(|message| {
                div()
                    .flex()
                    .items_center()
                    .gap(gpui::rems(8.0 / 13.0))
                    .px(px(MODAL_PAD_X))
                    .pb(gpui::rems(10.0 / 13.0))
                    .flex_shrink_0()
                    .text_size(gpui::rems(1.0))
                    .text_color(p.danger)
                    .child(icon("alert", 15.0, p.danger))
                    .child(SharedString::from(message))
            })
        } else {
            None
        };

        let close_btn = div()
            .id("connection-modal-close")
            .role(Role::Button)
            .aria_label(t("connections.cancel"))
            .flex()
            .items_center()
            .justify_center()
            .w(gpui::rems(28.0 / 13.0))
            .h(gpui::rems(28.0 / 13.0))
            .rounded(gpui::rems(RADIUS_MD / 13.0))
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_connection_modal(window, cx);
            }))
            .child(icon("close", 14.0, p.text_muted));

        let mut header_title = div()
            .flex()
            .items_center()
            .gap(gpui::rems(10.0 / 13.0))
            .min_w(gpui::rems(0.0 / 13.0))
            .child(
                div()
                    .text_size(gpui::rems(16.0 / 13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            );
        if !header_meta.is_empty() {
            header_title = header_title.child(
                div()
                    .min_w(gpui::rems(0.0 / 13.0))
                    .truncate()
                    .text_size(gpui::rems(1.0))
                    .text_color(p.text_muted)
                    .child(SharedString::from(header_meta)),
            );
        }

        let cancel_label = t("connections.cancel");
        let save_label = if modal.busy {
            t("connections.saving")
        } else {
            t("connections.save")
        };
        let can_save = !modal.busy;
        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(gpui::rems(8.0 / 13.0))
            .h(px(MODAL_FOOTER_H))
            .px(px(MODAL_PAD_X))
            .flex_shrink_0()
            .border_t_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .id("connection-modal-cancel")
                    .role(Role::Button)
                    .aria_label(cancel_label.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(gpui::rems(32.0 / 13.0))
                    .px(gpui::rems(14.0 / 13.0))
                    .rounded(gpui::rems(RADIUS_MD / 13.0))
                    .cursor_pointer()
                    .text_size(gpui::rems(1.0))
                    .text_color(p.text_secondary)
                    .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_connection_modal(window, cx);
                    }))
                    .child(SharedString::from(cancel_label)),
            )
            .child(
                div()
                    .id("connection-modal-save")
                    .role(Role::Button)
                    .aria_label(save_label.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(gpui::rems(32.0 / 13.0))
                    .px(gpui::rems(16.0 / 13.0))
                    .rounded(gpui::rems(RADIUS_MD / 13.0))
                    .bg(if can_save { p.accent } else { p.bg_active })
                    .cursor_pointer()
                    .text_size(gpui::rems(1.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(if can_save { p.text_inverse } else { p.text_muted })
                    .hover(|s| s.opacity(0.92))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.submit_connection_modal(window, cx);
                    }))
                    .child(SharedString::from(save_label)),
            );

        let card = div()
            .id("connection-modal")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .rounded(gpui::rems(RADIUS_LG / 13.0))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(gpui::rems(12.0 / 13.0))
                    .h(px(MODAL_HEADER_H))
                    .px(px(MODAL_PAD_X))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(p.border_subtle)
                    .child(header_title)
                    .child(close_btn),
            )
            .child(
                div()
                    .id("connection-modal-body")
                    .flex()
                    .flex_1()
                    .min_h(gpui::rems(0.0 / 13.0))
                    .gap(px(MODAL_COL_GAP))
                    .px(px(MODAL_PAD_X))
                    .py(gpui::rems(16.0 / 13.0))
                    .child(left_col)
                    .child(right_col),
            )
            .children(error_el)
            .child(footer);

        Some(
            div()
                .id("connection-modal-backdrop")
                .absolute()
                .left(gpui::rems(0.0 / 13.0))
                .top(gpui::rems(0.0 / 13.0))
                .w(px(vw))
                .h(px(vh))
                .bg(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.48 })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        this.close_connection_modal(window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        this.close_connection_modal(window, cx);
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }
    fn render_delete_confirm(
        &mut self,
        confirm: &ConnectionDeleteConfirm,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let width = 360.0_f32.min((vw - 32.0).max(260.0));
        let height = 176.0_f32;
        let left = ((vw - width) / 2.0).max(8.0);
        let top = ((vh - height) / 2.0).max(12.0);
        let title = t_args("connections.delete_confirm", &[("name", confirm.name.clone())]);
        let del_id = confirm.id.clone();
        let card = div()
            .id("connection-delete-dialog")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .flex()
            .flex_col()
            .gap(gpui::rems(10.0 / 13.0))
            .p(gpui::rems(18.0 / 13.0))
            .rounded(gpui::rems(RADIUS_LG / 13.0))
            .bg(p.bg_elevated)
            .border_1()
            .border_color(p.border_default)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(gpui::rems(9.0 / 13.0))
                    .child(icon("alert", 18.0, p.warning))
                    .child(
                        div()
                            .flex_1()
                            .min_w(gpui::rems(0.0 / 13.0))
                            .text_size(gpui::rems(15.0 / 13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(title)),
                    ),
            )
            .child(
                div()
                    .text_size(gpui::rems(1.0))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections.delete_confirm_hint"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(gpui::rems(8.0 / 13.0))
                    .mt(gpui::rems(6.0 / 13.0))
                    .child(
                        div()
                            .id("connection-delete-cancel")
                            .role(Role::Button)
                            .aria_label(t("connections.keep"))
                            .flex()
                            .items_center()
                            .h(gpui::rems(32.0 / 13.0))
                            .px(gpui::rems(14.0 / 13.0))
                            .rounded(gpui::rems(RADIUS_MD / 13.0))
                            .cursor_pointer()
                            .text_size(gpui::rems(1.0))
                            .text_color(p.text_secondary)
                            .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.close_delete_confirm(cx);
                            }))
                            .child(SharedString::from(t("connections.keep"))),
                    )
                    .child(
                        div()
                            .id("connection-delete-confirm")
                            .role(Role::Button)
                            .aria_label(t("connections.delete"))
                            .flex()
                            .items_center()
                            .h(gpui::rems(32.0 / 13.0))
                            .px(gpui::rems(14.0 / 13.0))
                            .rounded(gpui::rems(RADIUS_MD / 13.0))
                            .bg(p.danger)
                            .cursor_pointer()
                            .text_size(gpui::rems(1.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.text_inverse)
                            .hover(|s| s.opacity(0.92))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                let id = del_id.clone();
                                this.confirm_delete_connection(&id, cx);
                            }))
                            .child(SharedString::from(t("connections.delete"))),
                    ),
            );
        div()
            .id("connection-delete-backdrop")
            .absolute()
            .left(gpui::rems(0.0 / 13.0))
            .top(gpui::rems(0.0 / 13.0))
            .w(px(vw))
            .h(px(vh))
            .bg(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.48 })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.close_delete_confirm(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                    this.close_delete_confirm(cx);
                }),
            )
            .child(card)
            .into_any_element()
    }
}

fn old_id_is_default(kind: ConnectionKind, id: &str) -> bool {
    let trimmed = id.trim().to_ascii_lowercase();
    trimmed.is_empty()
        || trimmed == kind.id_prefix()
        || trimmed == "new-config"
        || trimmed == "new"
}

fn secret_hint_with_status(base: String, value: &str) -> String {
    let trimmed = value.trim();
    let status = if trimmed.is_empty() {
        t("connections.secret_not_set")
    } else if is_valid_secret_ref(trimmed) {
        t("connections.secret_set")
    } else {
        t("connections.error.secret_invalid")
    };
    format!("{base} · {status}")
}

fn preview_icon_kind(form: &ConnectionForm) -> ShellIconKind {
    if let Some(kind) = semantic_kind(&form.icon) {
        return kind;
    }
    match form.kind {
        ConnectionKind::Local => ShellIconKind::Local,
        ConnectionKind::Ssh => ShellIconKind::Ssh,
        ConnectionKind::Wsl => ShellIconKind::Wsl,
        ConnectionKind::Serial => ShellIconKind::Serial,
        ConnectionKind::Telnet => ShellIconKind::Telnet,
    }
}

fn kind_label(kind: ConnectionKind) -> String {
    match kind {
        ConnectionKind::Local => t("connections.kind.local"),
        ConnectionKind::Ssh => t("connections.kind.ssh"),
        ConnectionKind::Wsl => t("connections.kind.wsl"),
        ConnectionKind::Serial => t("connections.kind.serial"),
        ConnectionKind::Telnet => t("connections.kind.telnet"),
    }
}

fn connection_type_badge(kind: Option<ConnectionKind>, p: &Palette) -> Option<AnyElement> {
    let (label, bg) = match kind? {
        ConnectionKind::Ssh => (t("connections.badge.ssh"), p.info),
        ConnectionKind::Serial => (t("connections.badge.serial"), p.success),
        ConnectionKind::Telnet => (t("connections.badge.telnet"), p.accent_secondary),
        // Local terminal has no badge in Tabby's list; WSL is identified by
        // its icon + description.
        ConnectionKind::Local | ConnectionKind::Wsl => return None,
    };
    Some(
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(gpui::rems(18.0 / 13.0))
            .px(gpui::rems(7.0 / 13.0))
            .rounded(gpui::rems(RADIUS_SM / 13.0))
            .bg(bg)
            .text_size(gpui::rems(12.0 / 13.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(p.text_inverse)
            .flex_shrink_0()
            .child(SharedString::from(label))
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Connection modal widgets
// ---------------------------------------------------------------------------

fn modal_error_text(message: String, p: &Palette) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(gpui::rems(4.0 / 13.0))
        .w_full()
        .min_w(gpui::rems(0.0 / 13.0))
        .text_size(gpui::rems(1.0))
        .text_color(p.danger)
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .h(gpui::rems(18.0 / 13.0))
                .child(icon("alert", 14.0, p.danger)),
        )
        .child(
            div()
                .flex_1()
                .min_w(gpui::rems(0.0 / 13.0))
                .whitespace_normal()
                .child(SharedString::from(message)),
        )
        .into_any_element()
}

fn modal_input_box(
    p: &Palette,
    input: Option<Entity<InputState>>,
    invalid: bool,
) -> AnyElement {
    div()
        .w_full()
        .h(gpui::rems(34.0 / 13.0))
        .flex()
        .items_center()
        .px(gpui::rems(10.0 / 13.0))
        .rounded(gpui::rems(RADIUS_SM / 13.0))
        .bg(p.bg_canvas)
        .border_1()
        .border_color(if invalid { p.danger } else { p.border_default })
        .text_size(gpui::rems(1.0))
        .text_color(p.text_primary)
        .child(
            div()
                .flex_1()
                .min_w(gpui::rems(0.0 / 13.0))
                .overflow_hidden()
                .children(input.map(|input| input_widget(&input))),
        )
        .into_any_element()
}

fn modal_textarea_box(
    p: &Palette,
    input: Option<Entity<TextareaState>>,
    invalid: bool,
) -> AnyElement {
    div()
        .w_full()
        .h(gpui::rems(76.0 / 13.0))
        .flex()
        .flex_col()
        .px(gpui::rems(8.0 / 13.0))
        .py(gpui::rems(6.0 / 13.0))
        .rounded(gpui::rems(RADIUS_SM / 13.0))
        .bg(p.bg_canvas)
        .border_1()
        .border_color(if invalid { p.danger } else { p.border_default })
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_h(gpui::rems(0.0 / 13.0))
                .items_start()
                .text_size(gpui::rems(1.0))
                .text_color(p.text_primary)
                .children(input.map(|input| textarea_widget(&input))),
        )
        .into_any_element()
}

fn modal_left_text_field(
    field: FormField,
    input: Option<Entity<InputState>>,
    error: Option<String>,
    p: &Palette,
) -> AnyElement {
    let invalid = error.is_some();
    div()
        .id(SharedString::from(format!("conn-left-{:?}", field)))
        .flex()
        .flex_col()
        .gap(gpui::rems(4.0 / 13.0))
        .w_full()
        .min_h(px(MODAL_LEFT_INPUT_H))
        .child(
            div()
                .h(gpui::rems(18.0 / 13.0))
                .text_size(gpui::rems(1.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(SharedString::from(t(field.label_key()))),
        )
        .child(modal_input_box(p, input, invalid))
        .children(error.map(|msg| modal_error_text(msg, p)))
        .into_any_element()
}

fn modal_left_icon_field(
    form: &ConnectionForm,
    input: Option<Entity<InputState>>,
    error: Option<String>,
    theme: &dotterm_theme::ResolvedTheme,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let preview_kind = preview_icon_kind(form);
    let preview_color = form.icon_color.trim().parse::<Color>().ok();
    let current_icon = form.icon.trim().to_ascii_lowercase();
    let mut presets = div().flex().items_center().gap(gpui::rems(6.0 / 13.0));
    for preset in CONNECTIONS_ICON_PRESETS {
        let preset_kind = semantic_kind(preset).unwrap_or(ShellIconKind::Local);
        let value = (*preset).to_string();
        let selected = current_icon == *preset;
        let btn = div()
            .id(SharedString::from(format!("conn-icon-preset-{preset}")))
            .role(Role::Button)
            .aria_label((*preset).to_string())
            .aria_selected(selected)
            .flex()
            .items_center()
            .justify_center()
            .w(gpui::rems(24.0 / 13.0))
            .h(gpui::rems(24.0 / 13.0))
            .rounded(gpui::rems(RADIUS_MD / 13.0))
            .bg(if selected { p.accent_tint } else { p.bg_canvas })
            .border_1()
            .border_color(if selected { p.accent } else { p.border_subtle })
            .cursor_pointer()
            .hover(|s| s.border_color(p.border_strong))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.set_connection_field(FormField::Icon, value.clone(), window, cx);
            }))
            .child(shell_badge(preset_kind, 19.0, Some(theme), preview_color, None));
        presets = presets.child(tip(btn, (*preset).to_string(), p));
    }
    let invalid = error.is_some();
    div()
        .id(SharedString::from(format!("conn-left-{:?}", FormField::Icon)))
        .flex()
        .flex_col()
        .gap(gpui::rems(4.0 / 13.0))
        .w_full()
        .min_h(px(MODAL_LEFT_ICON_H))
        .child(
            div()
                .h(gpui::rems(18.0 / 13.0))
                .text_size(gpui::rems(1.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(SharedString::from(t(FormField::Icon.label_key()))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(gpui::rems(8.0 / 13.0))
                .w_full()
                .child(div().flex_1().min_w(gpui::rems(0.0 / 13.0)).child(modal_input_box(p, input, invalid)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(gpui::rems(30.0 / 13.0))
                        .h(gpui::rems(30.0 / 13.0))
                        .flex_shrink_0()
                        .rounded(gpui::rems(RADIUS_SM / 13.0))
                        .bg(p.bg_canvas)
                        .border_1()
                        .border_color(p.border_subtle)
                        .child(shell_badge(
                            preview_kind,
                            22.0,
                            Some(theme),
                            preview_color,
                            None,
                        )),
                ),
        )
        .child(div().mt(gpui::rems(2.0 / 13.0)).child(presets))
        .children(error.map(|msg| modal_error_text(msg, p)))
        .into_any_element()
}

fn modal_left_color_field(
    form: &ConnectionForm,
    input: Option<Entity<InputState>>,
    error: Option<String>,
    p: &Palette,
) -> AnyElement {
    let preview_color = form.icon_color.trim().parse::<Color>().ok();
    let invalid = error.is_some();
    div()
        .id(SharedString::from(format!(
            "conn-left-{:?}",
            FormField::IconColor
        )))
        .flex()
        .flex_col()
        .gap(gpui::rems(4.0 / 13.0))
        .w_full()
        .min_h(px(MODAL_LEFT_INPUT_H))
        .child(
            div()
                .h(gpui::rems(18.0 / 13.0))
                .text_size(gpui::rems(1.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(SharedString::from(t(FormField::IconColor.label_key()))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(gpui::rems(8.0 / 13.0))
                .w_full()
                .child(div().flex_1().min_w(gpui::rems(0.0 / 13.0)).child(modal_input_box(p, input, invalid)))
                .child(
                    div()
                        .w(gpui::rems(30.0 / 13.0))
                        .h(gpui::rems(30.0 / 13.0))
                        .flex_shrink_0()
                        .rounded(gpui::rems(RADIUS_SM / 13.0))
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(preview_color.map(to_gpui).unwrap_or(p.bg_canvas)),
                ),
        )
        .children(error.map(|msg| modal_error_text(msg, p)))
        .into_any_element()
}

fn modal_form_row(
    field: FormField,
    title: String,
    control: AnyElement,
    error: Option<String>,
    p: &Palette,
    min_h: f32,
) -> AnyElement {
    div()
        .id(SharedString::from(format!("conn-field-{:?}", field)))
        .flex()
        .items_center()
        .gap(gpui::rems(16.0 / 13.0))
        .w_full()
        .min_h(px(min_h))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(gpui::rems(2.0 / 13.0))
                .flex_1()
                .min_w(gpui::rems(0.0 / 13.0))
                .child(
                    div()
                        .text_size(gpui::rems(14.0 / 13.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .child(SharedString::from(title)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(gpui::rems(4.0 / 13.0))
                .w(px(MODAL_CONTROL_WIDTH))
                .flex_shrink_0()
                .child(control)
                .children(error.map(|msg| modal_error_text(msg, p))),
        )
        .into_any_element()
}

fn modal_text_row(
    field: FormField,
    note: Option<String>,
    error: Option<String>,
    input: Option<Entity<InputState>>,
    p: &Palette,
) -> AnyElement {
    let invalid = error.is_some();
    let has_note = note.is_some();
    let control = div()
        .flex()
        .flex_col()
        .gap(gpui::rems(4.0 / 13.0))
        .w_full()
        .child(modal_input_box(p, input, invalid))
        .children(note.map(|text| {
            div()
                .w_full()
                .truncate()
                .text_size(gpui::rems(1.0))
                .text_color(p.text_muted)
                .child(SharedString::from(text))
        }))
        .into_any_element();
    modal_form_row(
        field,
        t(field.label_key()),
        control,
        error,
        p,
        if has_note { 60.0 } else { MODAL_ROW_INPUT_H },
    )
}

fn modal_textarea_row(
    field: FormField,
    error: Option<String>,
    input: Option<Entity<TextareaState>>,
    p: &Palette,
) -> AnyElement {
    let invalid = error.is_some();
    modal_form_row(
        field,
        t(field.label_key()),
        modal_textarea_box(p, input, invalid),
        error,
        p,
        MODAL_ROW_TEXTAREA_H,
    )
}

fn modal_choice_height(option_count: usize) -> f32 {
    let rows = option_count.max(1).div_ceil(2);
    let chips = rows as f32 * MODAL_CHOICE_CHIP_H
        + rows.saturating_sub(1) as f32 * MODAL_CHOICE_GAP;
    (chips + 8.0).max(44.0)
}

/// Top offset of the chip grid inside a choice row (the control column is
/// vertically centered against the row's minimum height).
fn modal_choice_top(option_count: usize) -> f32 {
    let rows = option_count.max(1).div_ceil(2);
    let chips = rows as f32 * MODAL_CHOICE_CHIP_H
        + rows.saturating_sub(1) as f32 * MODAL_CHOICE_GAP;
    (modal_choice_height(option_count) - chips) / 2.0
}

fn modal_choice_grid(
    field: FormField,
    options: Vec<(&'static str, String)>,
    current: &str,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let mut grid = div()
        .flex()
        .flex_wrap()
        .gap(px(MODAL_CHOICE_GAP))
        .w(px(MODAL_CONTROL_WIDTH));
    for (value, text) in options {
        let selected = value == current;
        let value_owned = value.to_string();
        let chip = div()
            .id(SharedString::from(format!("conn-choice-{:?}-{}", field, value)))
            .role(Role::Button)
            .aria_label(text.clone())
            .aria_selected(selected)
            .flex()
            .items_center()
            .justify_center()
            .w(px(MODAL_CHOICE_CHIP_W))
            .h(px(MODAL_CHOICE_CHIP_H))
            .px(gpui::rems(8.0 / 13.0))
            .rounded(gpui::rems(RADIUS_MD / 13.0))
            .bg(if selected { p.accent } else { p.bg_canvas })
            .border_1()
            .border_color(if selected { p.accent } else { p.border_default })
            .text_size(gpui::rems(1.0))
            .text_color(if selected { p.text_inverse } else { p.text_secondary })
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.set_connection_field(field, value_owned.clone(), window, cx);
            }))
            .child(
                div()
                    .min_w(gpui::rems(0.0 / 13.0))
                    .truncate()
                    .child(SharedString::from(text)),
            );
        grid = grid.child(chip);
    }
    grid.into_any_element()
}

fn modal_choice_row(
    field: FormField,
    options: Vec<(&'static str, String)>,
    current: &str,
    error: Option<String>,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let row_h = modal_choice_height(options.len());
    let grid = modal_choice_grid(field, options, current, p, cx);
    modal_form_row(field, t(field.label_key()), grid, error, p, row_h)
}

fn modal_kind_selector_row(
    current: ConnectionKind,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let mut row = div()
        .id("connection-kind-row")
        .flex()
        .items_center()
        .gap(gpui::rems(8.0 / 13.0))
        .h(px(MODAL_KIND_ROW_H))
        .mb(gpui::rems(10.0 / 13.0))
        .child(
            div()
                .w(px(MODAL_KIND_LABEL_W))
                .flex_shrink_0()
                .text_size(gpui::rems(1.0))
                .text_color(p.text_muted)
                .child(SharedString::from(t("connections.type_heading"))),
        );
    for kind in ConnectionKind::ALL {
        let selected = kind == current;
        let label = kind_label(kind);
        let chip = div()
            .id(SharedString::from(format!("conn-kind-{}", kind.as_str())))
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_selected(selected)
            .flex()
            .items_center()
            .justify_center()
            .w(px(MODAL_KIND_CHIP_W))
            .h(px(MODAL_KIND_ROW_H - 2.0))
            .rounded(gpui::rems(RADIUS_MD / 13.0))
            .bg(if selected { p.accent } else { p.bg_canvas })
            .border_1()
            .border_color(if selected { p.accent } else { p.border_default })
            .text_size(gpui::rems(1.0))
            .text_color(if selected { p.text_inverse } else { p.text_secondary })
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.switch_new_connection_kind(kind, window, cx);
            }))
            .child(SharedString::from(label));
        row = row.child(chip);
    }
    row.into_any_element()
}

fn modal_tab_strip(
    tabs: &'static [ConnectionTab],
    active: ConnectionTab,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let mut strip = div()
        .id("connection-tabs")
        .flex()
        .items_center()
        .h(px(MODAL_TAB_STRIP_H))
        .border_b_1()
        .border_color(p.border_subtle);
    for tab in tabs {
        let label = t(tab.label_key());
        let is_active = *tab == active;
        let button = div()
            .id(SharedString::from(format!("connection-tab-{}", tab.id())))
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_selected(is_active)
            .flex()
            .flex_col()
            .items_center()
            .w(px(MODAL_TAB_WIDTH))
            .h(px(MODAL_TAB_STRIP_H))
            .cursor_pointer()
            .text_size(gpui::rems(1.0))
            .font_weight(if is_active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_color(if is_active { p.text_primary } else { p.text_secondary })
            .hover(|s| s.text_color(p.text_primary))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.set_connection_tab(*tab, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(SharedString::from(label)),
            )
            .child(
                div()
                    .w_full()
                    .h(gpui::rems(2.0 / 13.0))
                    .bg(if is_active { p.accent } else { p.bg_elevated }),
            );
        strip = strip.child(button);
    }
    strip.into_any_element()
}

fn auth_method_options() -> Vec<(&'static str, String)> {
    AUTH_METHODS
        .iter()
        .map(|value| {
            let key = format!("connections.option.auth_{}", value.replace('-', "_"));
            (*value, t(&key))
        })
        .collect()
}

fn known_hosts_options() -> Vec<(&'static str, String)> {
    KNOWN_HOSTS_POLICIES
        .iter()
        .map(|value| {
            let key = format!("connections.option.known_hosts_{}", value.replace('-', "_"));
            (*value, t(&key))
        })
        .collect()
}

fn parity_options() -> Vec<(&'static str, String)> {
    PARITIES
        .iter()
        .map(|value| (*value, t(&format!("connections.option.parity_{value}"))))
        .collect()
}

fn stop_bits_options() -> Vec<(&'static str, String)> {
    STOP_BITS
        .iter()
        .map(|value| (*value, t(&format!("connections.option.stop_bits_{value}"))))
        .collect()
}

fn flow_control_options() -> Vec<(&'static str, String)> {
    FLOW_CONTROLS
        .iter()
        .map(|value| (*value, t(&format!("connections.option.flow_{value}"))))
        .collect()
}

fn line_ending_options() -> Vec<(&'static str, String)> {
    LINE_ENDINGS
        .iter()
        .map(|value| (*value, t(&format!("connections.option.line_ending_{value}"))))
        .collect()
}

fn shell_preset_options(kind: ConnectionKind) -> Vec<(&'static str, String)> {
    let presets: &[&str] = match kind {
        ConnectionKind::Wsl => WSL_SHELL_PRESETS,
        _ => LOCAL_SHELL_PRESETS,
    };
    presets
        .iter()
        .map(|value| {
            let key = format!("connections.option.shell_{}", value.replace('-', "_"));
            (*value, t(&key))
        })
        .collect()
}