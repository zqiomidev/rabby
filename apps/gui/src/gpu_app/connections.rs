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
    IntoElement, MouseButton, ParentElement, Rgba, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState, TextareaState};
use dotterm_protocol::ProfileDocument;
use dotterm_theme::Color;

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color, semantic_kind, ShellIconKind};
use super::util::{input_widget, textarea_widget, tip, to_gpui, Palette};
use super::{GuiApp, Pending};
use crate::config_file_edit::{
    build_connection_groups, duplicate_profile_id, is_valid_secret_ref, patch_yaml_fields,
    replace_top_level_id, suggest_connection_id, validate_profile_id_full, ConnectionForm,
    ConnectionGroupKind, ConnectionKind, FieldPatch, FormField, AUTH_METHODS, FLOW_CONTROLS,
    KNOWN_HOSTS_POLICIES, LINE_ENDINGS, LOCAL_SHELL_PRESETS, PARITIES, STOP_BITS,
    WSL_SHELL_PRESETS,
};
use crate::i18n::{t, t_args};

const MODAL_WIDTH: f32 = 780.0;
const MODAL_MIN_WIDTH: f32 = 340.0;
const MODAL_HEIGHT_MAX: f32 = 680.0;
const MODAL_HEIGHT_MIN: f32 = 400.0;
const CONNECTIONS_CONTENT_MAX_WIDTH: f32 = 700.0;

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
        }
        if let Some(entity) = self.connections.inputs.get(&field).cloned() {
            entity.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
        } else if let Some(entity) = self.connections.textareas.get(&field).cloned() {
            entity.update(cx, |state, cx| state.set_value(value, window, cx));
        }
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
            busy: false,
            needs_sync: true,
        });
        cx.notify();
    }

    fn switch_new_connection_kind(&mut self, kind: ConnectionKind, cx: &mut Context<Self>) {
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
        modal.needs_sync = true;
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

    fn close_connection_modal(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.connections.modal.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        if self.connections.modal.take().is_some() {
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

    fn submit_connection_modal(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.connections.modal.as_ref().is_none_or(|m| m.busy) {
            return;
        }
        self.collect_connection_form_from_inputs(cx);
        let Some(modal) = self.connections.modal.as_ref() else {
            return;
        };
        if let Err(err) = modal.form.validate() {
            if let Some(modal) = self.connections.modal.as_mut() {
                modal.error = Some(t(err.key));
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
                    }
                    cx.notify();
                    return;
                }
                let rid = self.ipc.profile_create(&id, &content);
                self.track(rid, Pending::ConnectionsCreate { id, duplicate: false });
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.busy = true;
                    modal.error = None;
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
                    }
                    cx.notify();
                    return;
                }
                let rid = self.ipc.profile_save(&id, revision, &content);
                self.track(rid, Pending::ConnectionsSave { id });
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.busy = true;
                    modal.error = None;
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
                } else {
                    self.notice_error(message, cx);
                }
                cx.notify();
            }
            Pending::ConnectionsCreate { id: _, duplicate: false } => {
                if let Some(modal) = self.connections.modal.as_mut() {
                    modal.busy = false;
                    modal.error = Some(message);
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
        let input_map = self.connections.inputs.clone();
        let textarea_map = self.connections.textareas.clone();
        let _ = (&input_map, &textarea_map);

        // Search box (icon group + input, Tabby style).
        let search_input = self.connections.search_input.clone();
        let search_box = div()
            .flex()
            .items_center()
            .flex_1()
            .min_w(px(0.))
            .h(px(36.))
            .rounded(px(4.))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(34.))
                    .h_full()
                    .flex_shrink_0()
                    .bg(p.bg_elevated)
                    .border_r_1()
                    .border_color(p.border_subtle)
                    .child(icon("search", 15.0, p.text_muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .px(px(8.))
                    .text_size(px(13.))
                    .text_color(p.text_primary)
                    .children(search_input.map(|input| input_widget(&input))),
            );

        let new_button = div()
            .id("connections-new")
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(36.))
            .px(px(14.))
            .ml(px(10.))
            .flex_shrink_0()
            .rounded(px(4.))
            .bg(p.accent)
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.open_new_connection_modal(ConnectionKind::Local, cx);
            }))
            .child(icon("plus", 14.0, p.text_inverse))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(p.text_inverse)
                    .child(SharedString::from(t("connections.new"))),
            );

        let header = div()
            .flex()
            .items_center()
            .w_full()
            .child(search_box)
            .child(new_button);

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
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(12.))
                    .pt(px(2.))
                    .child(icon("folder", 15.0, p.text_muted))
                    .child(
                        div()
                            .text_size(px(13.))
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
                    .gap(px(10.))
                    .w_full()
                    .h(px(40.))
                    .px(px(12.))
                    .hover(|s| s.bg(p.bg_hover));
                if !read_only {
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
                let default_btn = tip(
                    div()
                        .id(SharedString::from(format!("conn-default-{}", item.id)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(26.))
                        .h(px(26.))
                        .rounded(px(4.))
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
                    if is_default {
                        t("common.default_terminal")
                    } else {
                        t("common.set_default_terminal")
                    },
                    &p,
                );

                let play_id = item.id.clone();
                let play = tip(
                    div()
                        .id(SharedString::from(format!("conn-play-{}", item.id)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(26.))
                        .h(px(26.))
                        .rounded(px(4.))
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
                            .w(px(20.))
                            .h(px(20.))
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
                            .max_w(px(210.))
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(item.name.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(item.description.clone())),
                    );

                // Row actions (hover reveal, Tabby style).
                let mut actions = div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .flex_shrink_0()
                    .child(default_btn)
                    .child(play);
                if !read_only {
                    let edit_id = item.id.clone();
                    actions = actions.child(tip(
                        div()
                            .id(SharedString::from(format!("conn-edit-{}", item.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(4.))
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
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(26.))
                        .h(px(26.))
                        .rounded(px(4.))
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
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(4.))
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
                            .w(px(20.))
                            .h(px(20.))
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
                .min_h(px(120.))
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .rounded(px(6.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .child(icon("terminal", 26.0, p.text_muted))
                .child(
                    div()
                        .text_size(px(13.))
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
                .min_h(px(0.))
                .w_full()
                .flex_col()
                .rounded(px(6.))
                .bg(p.bg_surface)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_y_scroll()
                .py(px(6.))
                .children(list_children)
                .into_any_element()
        };

        let page_title = div()
            .pb(px(12.))
            .text_size(px(16.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(p.text_primary)
            .child(SharedString::from(t("connections.title")));

        div()
            .id("connections-page")
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg_canvas)
            .px(px(20.))
            .py(px(16.))
            .child(
                div()
                    .w_full()
                    .max_w(px(CONNECTIONS_CONTENT_MAX_WIDTH))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .child(page_title)
                    .child(header)
                    .child(div().mt(px(14.)).flex().flex_col().flex_1().min_h(px(0.)).child(list)),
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
        let id_suffix = match &modal.mode {
            ConnectionModalMode::Edit { id, .. } => id.clone(),
            ConnectionModalMode::New { .. } => String::new(),
        };

        let form = &modal.form;
        let kind = form.kind;
        let label = |field: FormField| t(field.label_key());
        let hint = |field: FormField| -> String {
            let key = field.hint_key();
            if key.is_empty() {
                String::new()
            } else {
                t(key)
            }
        };

        // ----- left column: common fields -----
        let mut left_col = div().w(px(230.)).flex_shrink_0().flex().flex_col().gap(px(12.));
        if is_new {
            left_col = left_col.child(input_field(
                label(FormField::Id),
                hint(FormField::Id),
                inputs.get(&FormField::Id).cloned(),
                &p,
            ));
        }
        left_col = left_col
            .child(input_field(
                label(FormField::Name),
                hint(FormField::Name),
                inputs.get(&FormField::Name).cloned(),
                &p,
            ))
            .child(input_field(
                label(FormField::Tags),
                hint(FormField::Tags),
                inputs.get(&FormField::Tags).cloned(),
                &p,
            ));

        // Icon field with live preview + semantic icon suggestions.
        let preview_kind = preview_icon_kind(form);
        let preview_color = form.icon_color.trim().parse::<Color>().ok();
        let mut icon_presets = div().flex().flex_wrap().gap(px(6.));
        for preset in ["terminal", "ssh", "serial", "telnet", "wsl", "ubuntu"] {
            let preset_kind = semantic_kind(preset).unwrap_or(ShellIconKind::Local);
            let value = preset.to_string();
            icon_presets = icon_presets.child(
                div()
                    .id(SharedString::from(format!("conn-icon-preset-{preset}")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_connection_field(FormField::Icon, value.clone(), window, cx);
                    }))
                    .child(shell_badge(preset_kind, 20.0, Some(&theme), preview_color, None)),
            );
        }
        let icon_field = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(field_label(label(FormField::Icon), &p))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .items_center()
                            .h(px(34.))
                            .px(px(8.))
                            .rounded(px(5.))
                            .bg(p.bg_canvas)
                            .border_1()
                            .border_color(p.border_subtle)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(13.))
                                    .text_color(p.text_primary)
                                    .children(
                                        inputs
                                            .get(&FormField::Icon)
                                            .cloned()
                                            .map(|input| input_widget(&input)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(30.))
                            .h(px(30.))
                            .rounded(px(5.))
                            .bg(p.bg_canvas)
                            .border_1()
                            .border_color(p.border_subtle)
                            .child(shell_badge(
                                preview_kind,
                                22.0,
                                Some(&theme),
                                preview_color,
                                None,
                            )),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(hint(FormField::Icon))),
            )
            .child(icon_presets);
        left_col = left_col.child(icon_field);

        // Color field with swatch preview.
        let swatch = div()
            .w(px(30.))
            .h(px(30.))
            .flex_shrink_0()
            .rounded(px(5.))
            .border_1()
            .border_color(p.border_subtle)
            .bg(preview_color
                .map(to_gpui)
                .unwrap_or(p.bg_canvas));
        let color_field = div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(field_label(label(FormField::IconColor), &p))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .items_center()
                            .h(px(34.))
                            .px(px(8.))
                            .rounded(px(5.))
                            .bg(p.bg_canvas)
                            .border_1()
                            .border_color(p.border_subtle)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(13.))
                                    .text_color(p.text_primary)
                                    .children(
                                        inputs
                                            .get(&FormField::IconColor)
                                            .cloned()
                                            .map(|input| input_widget(&input)),
                                    ),
                            ),
                    )
                    .child(swatch),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(hint(FormField::IconColor))),
            );
        left_col = left_col.child(color_field);

        // ----- right column: type-specific fields -----
        let mut right_fields: Vec<AnyElement> = Vec::new();

        if is_new {
            right_fields.push(kind_choice_field(kind, &p, cx));
        } else {
            let kind_text = kind_label(kind);
            right_fields.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .child(SharedString::from(t("connections.type_heading"))),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(kind_text)),
                    )
                    .into_any_element(),
            );
        }

        let field_input = |field: FormField| -> AnyElement {
            input_field(
                label(field),
                hint(field),
                inputs.get(&field).cloned(),
                &p,
            )
        };
        let field_textarea = |field: FormField| -> AnyElement {
            textarea_field(
                label(field),
                hint(field),
                textareas.get(&field).cloned(),
                &p,
            )
        };
        let mut choices = |field: FormField, options: Vec<(&'static str, String)>| -> AnyElement {
            let current = form.field_text(field);
            choice_field(label(field), options, &current, field, &p, cx)
        };

        match kind {
            ConnectionKind::Ssh => {
                right_fields.push(pair_fields(
                    field_input(FormField::Host),
                    field_input(FormField::Port),
                ));
                right_fields.push(field_input(FormField::Username));
                right_fields.push(choices(FormField::AuthMethod, auth_method_options()));
                let method = form.auth_method.trim();
                let method = if method.is_empty() { "agent" } else { method };
                match method {
                    "private_key" => {
                        right_fields.push(field_input(FormField::PrivateKey));
                        right_fields.push(input_field(
                            label(FormField::PassphraseSecret),
                            secret_hint_with_status(
                                t("connections.hint.secret"),
                                &form.passphrase_secret,
                            ),
                            inputs.get(&FormField::PassphraseSecret).cloned(),
                            &p,
                        ));
                    }
                    "password" => {
                        right_fields.push(input_field(
                            label(FormField::PasswordSecret),
                            secret_hint_with_status(
                                t("connections.hint.password_secret_required"),
                                &form.password_secret,
                            ),
                            inputs.get(&FormField::PasswordSecret).cloned(),
                            &p,
                        ));
                    }
                    "keyboard-interactive" => {
                        right_fields.push(input_field(
                            label(FormField::PasswordSecret),
                            secret_hint_with_status(
                                t("connections.hint.password_secret_optional"),
                                &form.password_secret,
                            ),
                            inputs.get(&FormField::PasswordSecret).cloned(),
                            &p,
                        ));
                    }
                    _ => {}
                }
                right_fields.push(choices(
                    FormField::KnownHostsPolicy,
                    known_hosts_options(),
                ));
                right_fields.push(field_input(FormField::KnownHostsPath));
            }
            ConnectionKind::Serial => {
                right_fields.push(pair_fields(
                    field_input(FormField::Device),
                    field_input(FormField::BaudRate),
                ));
                right_fields.push(pair_fields(
                    field_input(FormField::DataBits),
                    choices(FormField::Parity, parity_options()),
                ));
                right_fields.push(pair_fields(
                    choices(FormField::StopBits, stop_bits_options()),
                    choices(FormField::FlowControl, flow_control_options()),
                ));
                right_fields.push(pair_fields(
                    field_input(FormField::Encoding),
                    choices(FormField::LineEnding, line_ending_options()),
                ));
            }
            ConnectionKind::Local => {
                right_fields.push(choices(FormField::ShellPreset, shell_preset_options(kind)));
                right_fields.push(field_input(FormField::ShellProgram));
                right_fields.push(field_textarea(FormField::ShellArgs));
                right_fields.push(field_input(FormField::Cwd));
                right_fields.push(field_textarea(FormField::Env));
            }
            ConnectionKind::Wsl => {
                right_fields.push(pair_fields(
                    field_input(FormField::Distro),
                    field_input(FormField::Username),
                ));
                right_fields.push(choices(FormField::ShellPreset, shell_preset_options(kind)));
                right_fields.push(pair_fields(
                    field_input(FormField::ShellProgram),
                    field_input(FormField::Cwd),
                ));
                right_fields.push(field_textarea(FormField::ShellArgs));
                right_fields.push(field_textarea(FormField::Env));
            }
            ConnectionKind::Telnet => {
                right_fields.push(pair_fields(
                    field_input(FormField::Host),
                    field_input(FormField::Port),
                ));
                right_fields.push(field_input(FormField::Encoding));
            }
        }

        let mut right_col = div().flex_1().min_w(px(300.)).flex().flex_col().gap(px(12.));
        right_col = right_col.children(right_fields);

        let error_el = modal.error.clone().map(|message| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(18.))
                .pb(px(10.))
                .text_size(px(13.))
                .text_color(p.danger)
                .child(icon("alert", 15.0, p.danger))
                .child(SharedString::from(message))
        });

        let close_btn = div()
            .id("connection-modal-close")
            .flex()
            .items_center()
            .justify_center()
            .w(px(26.))
            .h(px(26.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_connection_modal(window, cx);
            }))
            .child(icon("close", 14.0, p.text_muted));

        let mut header_title = div().flex().items_center().gap(px(8.)).child(
            div()
                .text_size(px(15.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(SharedString::from(title)),
        );
        if !id_suffix.is_empty() {
            header_title = header_title.child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(id_suffix)),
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
            .gap(px(8.))
            .px(px(18.))
            .py(px(12.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .id("connection-modal-cancel")
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(14.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_size(px(13.))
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
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(16.))
                    .rounded(px(6.))
                    .bg(if can_save { p.accent } else { p.bg_active })
                    .cursor_pointer()
                    .text_size(px(13.))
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
            .rounded(px(10.))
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
                    .px(px(18.))
                    .py(px(14.))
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
                    .min_h(px(0.))
                    .gap(px(20.))
                    .px(px(18.))
                    .py(px(14.))
                    .overflow_y_scroll()
                    .child(left_col)
                    .child(right_col),
            )
            .children(error_el)
            .child(footer);

        Some(
            div()
                .id("connection-modal-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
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
            .gap(px(10.))
            .p(px(18.))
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
                    .items_center()
                    .gap(px(9.))
                    .child(icon("alert", 18.0, p.warning))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(title)),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("connections.delete_confirm_hint"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(6.))
                    .child(
                        div()
                            .id("connection-delete-cancel")
                            .flex()
                            .items_center()
                            .h(px(32.))
                            .px(px(14.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(px(13.))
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
                            .flex()
                            .items_center()
                            .h(px(32.))
                            .px(px(14.))
                            .rounded(px(6.))
                            .bg(p.danger)
                            .cursor_pointer()
                            .text_size(px(13.))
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
            .left(px(0.))
            .top(px(0.))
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
        ConnectionKind::Ssh => (t("connections.badge.ssh"), gpui::rgb(0x555F6B)),
        ConnectionKind::Serial => (t("connections.badge.serial"), gpui::rgb(0x5FB34A)),
        ConnectionKind::Telnet => (t("connections.badge.telnet"), gpui::rgb(0x3D9CD4)),
        // Local terminal has no badge in Tabby's list; WSL is identified by
        // its icon + description.
        ConnectionKind::Local | ConnectionKind::Wsl => return None,
    };
    let _ = p;
    Some(
        div()
            .flex()
            .items_center()
            .justify_center()
            .h(px(18.))
            .px(px(7.))
            .rounded(px(4.))
            .bg(bg)
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(gpui::rgb(0xFFFFFF))
            .flex_shrink_0()
            .child(SharedString::from(label))
            .into_any_element(),
    )
}

fn field_label(text: String, p: &Palette) -> AnyElement {
    div()
        .text_size(px(13.))
        .text_color(p.text_secondary)
        .child(SharedString::from(text))
        .into_any_element()
}

fn input_field(
    label: String,
    hint: String,
    input: Option<Entity<InputState>>,
    p: &Palette,
) -> AnyElement {
    let col = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w(px(0.))
        .child(field_label(label, p))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(34.))
                .px(px(8.))
                .rounded(px(5.))
                .bg(p.bg_canvas)
                .border_1()
                .border_color(p.border_subtle)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(13.))
                        .text_color(p.text_primary)
                        .children(input.map(|input| input_widget(&input))),
                ),
        );
    let _ = hint;
    col.into_any_element()
}

fn textarea_field(
    label: String,
    hint: String,
    input: Option<Entity<TextareaState>>,
    p: &Palette,
) -> AnyElement {
    let col = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .min_w(px(0.))
        .child(field_label(label, p))
        .child(
            div()
                .flex()
                .flex_col()
                .h(px(76.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(5.))
                .bg(p.bg_canvas)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h(px(0.))
                        .items_start()
                        .text_size(px(13.))
                        .text_color(p.text_primary)
                        .children(input.map(|input| textarea_widget(&input))),
                ),
        );
    let _ = hint;
    col.into_any_element()
}

fn pair_fields(left: AnyElement, right: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .child(div().flex_1().min_w(px(0.)).child(left))
        .child(div().flex_1().min_w(px(0.)).child(right))
        .into_any_element()
}

fn choice_field(
    label: String,
    options: Vec<(&'static str, String)>,
    current: &str,
    field: FormField,
    p: &Palette,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let mut chips = div().flex().flex_wrap().gap(px(6.));
    for (value, text) in options {
        let selected = value == current;
        let value_owned = value.to_string();
        let chip = div()
            .id(SharedString::from(format!("conn-choice-{:?}-{}", field, value)))
            .flex()
            .items_center()
            .h(px(28.))
            .px(px(10.))
            .rounded(px(5.))
            .bg(if selected { p.accent } else { p.bg_canvas })
            .border_1()
            .border_color(if selected { p.accent } else { p.border_subtle })
            .text_size(px(13.))
            .text_color(if selected { p.text_inverse } else { p.text_secondary })
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.set_connection_field(field, value_owned.clone(), window, cx);
            }))
            .child(SharedString::from(text));
        chips = chips.child(chip);
    }
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(field_label(label, p))
        .child(chips)
        .into_any_element()
}

fn kind_choice_field(current: ConnectionKind, p: &Palette, cx: &mut Context<GuiApp>) -> AnyElement {
    let mut chips = div().flex().flex_wrap().gap(px(6.));
    for kind in ConnectionKind::ALL {
        let selected = kind == current;
        let chip = div()
            .id(SharedString::from(format!("conn-kind-{}", kind.as_str())))
            .flex()
            .items_center()
            .h(px(28.))
            .px(px(10.))
            .rounded(px(5.))
            .bg(if selected { p.accent } else { p.bg_canvas })
            .border_1()
            .border_color(if selected { p.accent } else { p.border_subtle })
            .text_size(px(13.))
            .text_color(if selected { p.text_inverse } else { p.text_secondary })
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.switch_new_connection_kind(kind, cx);
            }))
            .child(SharedString::from(kind_label(kind)));
        chips = chips.child(chip);
    }
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(field_label(t("connections.type_heading"), p))
        .child(chips)
        .into_any_element()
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
