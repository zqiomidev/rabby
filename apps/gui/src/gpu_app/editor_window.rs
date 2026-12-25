//! Independent in-process GPUI window that edits one Profile YAML document.
//!
//! The window owns its own [`IpcClient`] (source is fixed to `gui` by the
//! adapter), talks to Core through `profile.read` / `profile.save` /
//! `profile.validate` / `profile.watch` and reacts to `ProfileChanged` /
//! `ProfileDiagnostics` events. Core remains the single source of truth for
//! Profile content, revisions and diagnostics; the editor never saves files
//! directly. The only local write is creating a brand-new user copy of a
//! built-in Profile (`create_new`, never overwriting) so Core's watcher can
//! take over the file.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, Subscription, Window,
};
use gpui_kit::base::input::{EditorState, InputEvent as BaseInputEvent, Position, RopeExt as _};
use dotterm_protocol::{Diagnostic, Event, ProfileDocument, ProfileSummary, Response};
use dotterm_theme::ResolvedTheme;

use super::{GuiApp, Notice, NoticeKind};
use crate::editor_logic::{
    clear_secret_ref, completion_entries, default_user_profiles_dir, diagnostic_view,
    flatten_outline_nodes, format_document, list_profile_file_ids, local_diagnostics,
    local_to_view, merge_diagnostics, outline, secret_refs, three_way_merge, word_at_cursor,
    DiagnosticView, FlatOutline, KnownIds, LocalDiagnostic, SaveState, SecretRef,
};
use crate::editor_support::{
    apply_editor_diagnostics, editor_style, ProfileCompletionProvider, ProfileHighlighter,
    ProfileHoverProvider,
};
use crate::i18n::{t, t_args};
use crate::ipc_client::{ClientEvent, ConnectionStatus, IpcClient};
use crate::profile_parse::parse_profile_meta;
use crate::workspace_config::GuiSettings;

/// How many retry reads we schedule while waiting for Core's watcher to pick
/// up a freshly created user config for a built-in Profile (120 ms apart).
const LOAD_MATERIALIZE_RETRIES: u8 = 30;
const LOAD_RETRY_INTERVAL_MS: u64 = 120;

/// A pending response from the editor window's private IPC client.
#[derive(Clone)]
pub(super) enum EditorPending {
    Ignore,
    Load { id: String, retries: u8 },
    Reload { id: String },
    Profiles,
    Validate { id: String },
    Save { id: String, content: String, connect: bool },
    ConflictReload { id: String },
    ConflictMerge { id: String },
    ConflictOverwriteFetch { id: String },
    SessionOpen,
}

/// Unsaved-changes confirmation shown by the lightweight in-window modal.
#[derive(Clone)]
pub(super) enum ConfirmRequest {
    Close,
    Switch { target: String },
}

impl ConfirmRequest {
    fn into_pending_after_save(self) -> PendingAfterSave {
        match self {
            Self::Close => PendingAfterSave::Close,
            Self::Switch { target } => PendingAfterSave::Switch { target },
        }
    }
}

/// Action to run once a Save initiated from the unsaved-changes modal succeeds.
#[derive(Clone)]
pub(super) enum PendingAfterSave {
    Close,
    Switch { target: String },
}

impl PendingAfterSave {
    fn into_confirm(self) -> ConfirmRequest {
        match self {
            Self::Close => ConfirmRequest::Close,
            Self::Switch { target } => ConfirmRequest::Switch { target },
        }
    }
}

pub(crate) struct EditorWindow {
    main: gpui::WeakEntity<GuiApp>,
    ipc: IpcClient,
    pending: HashMap<u64, EditorPending>,
    pub(super) editor_state: Entity<EditorState>,
    pub(super) root_focus: FocusHandle,
    subscriptions: Vec<Subscription>,

    // Document identity / state
    pub(super) profile_id: String,
    pub(super) path: String,
    pub(super) revision: u64,
    baseline: String,
    pub(super) dirty: bool,
    pub(super) loading: bool,
    pub(super) materializing: bool,
    materialize_attempted: bool,
    pub(super) read_only: Option<String>,
    pub(super) save_state: SaveState,
    pub(super) overwrite_armed: bool,
    force_close: bool,
    online: bool,
    load_seq: u64,

    // Derived editor state (pure editor_logic)
    pub(super) diagnostics_local: Vec<LocalDiagnostic>,
    pub(super) diagnostics_core: Vec<DiagnosticView>,
    pub(super) diagnostics: Vec<DiagnosticView>,
    pub(super) outline: Vec<FlatOutline>,
    pub(super) secret_refs: Vec<SecretRef>,
    pub(super) is_terminal: bool,

    // UI state
    pub(super) show_outline: bool,
    pub(super) show_problems: bool,
    pub(super) confirm_clear_secret: Option<usize>,
    pub(super) file_menu_open: bool,
    pub(super) profile_files: Vec<String>,
    pub(super) confirm: Option<ConfirmRequest>,
    pending_after_save: Option<PendingAfterSave>,
    pub(super) theme: ResolvedTheme,
    pub(super) settings: GuiSettings,
    pub(super) profiles: Vec<ProfileSummary>,
    known_themes: Vec<String>,
    pub(super) notice: Option<Notice>,
    notice_seq: u64,
    pending_focus: bool,
    pub(super) viewport: (f32, f32),
}

impl EditorWindow {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        profile_id: String,
        theme: ResolvedTheme,
        settings: GuiSettings,
        main: gpui::WeakEntity<GuiApp>,
        online: bool,
    ) -> Self {
        let mut ipc = IpcClient::new(None);
        let events_rx = ipc.take_event_receiver();
        let root_focus = cx.focus_handle();
        let initial_theme = theme.clone();
        let editor_state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language("yaml")
                .line_number(true)
                .folding(true)
                .auto_close(true)
                .smart_indent(true)
                .placeholder(t("editor.placeholder"));
            state.set_highlighter_factory(
                Rc::new(|_lang: &str| {
                    Some(Box::new(ProfileHighlighter::new())
                        as Box<dyn gpui_kit::base::input::InputHighlighter>)
                }),
                cx,
            );
            state.set_editor_style(editor_style(&initial_theme));
            state.lsp_mut().completion_provider = Some(Rc::new(ProfileCompletionProvider {
                known: KnownIds::default(),
            }));
            state.lsp_mut().hover_provider = Some(Rc::new(ProfileHoverProvider));
            state.set_readonly(true, cx);
            state
        });

        let mut view = Self {
            main,
            ipc,
            pending: HashMap::new(),
            editor_state: editor_state.clone(),
            root_focus,
            subscriptions: Vec::new(),
            profile_id,
            path: String::new(),
            revision: 0,
            baseline: String::new(),
            dirty: false,
            loading: true,
            materializing: false,
            materialize_attempted: false,
            read_only: None,
            save_state: SaveState::Saving,
            overwrite_armed: false,
            force_close: false,
            online,
            load_seq: 0,
            diagnostics_local: Vec::new(),
            diagnostics_core: Vec::new(),
            diagnostics: Vec::new(),
            outline: Vec::new(),
            secret_refs: Vec::new(),
            is_terminal: false,
            show_outline: false,
            show_problems: false,
            confirm_clear_secret: None,
            file_menu_open: false,
            profile_files: Vec::new(),
            confirm: None,
            pending_after_save: None,
            theme,
            settings,
            profiles: Vec::new(),
            known_themes: dotterm_theme::ThemeRegistry::with_builtins()
                .ids()
                .into_iter()
                .map(str::to_string)
                .collect(),
            notice: None,
            notice_seq: 0,
            pending_focus: false,
            viewport: (1180.0, 760.0),
        };

        let target = view.profile_id.clone();
        view.start_load(&target, window, cx);
        let subscription =
            cx.subscribe_in(&editor_state, window, |this, _editor, event, window, cx| {
                this.on_editor_input_event(event, window, cx);
            });
        view.subscriptions.push(subscription);

        let weak = cx.weak_entity();
        window.on_window_should_close(&**cx, move |_window, cx| {
            weak.update(cx, |view, cx| view.allow_close(cx)).unwrap_or(true)
        });

        if let Some(mut rx) = events_rx {
            cx.spawn_in(window, async move |this, cx| {
                while let Some(event) = rx.recv().await {
                    if this
                        .update_in(cx, |view, window, cx| view.on_client_event(event, window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        view
    }

    pub(super) fn profile_id(&self) -> &str {
        &self.profile_id
    }

    pub(super) fn display_name(&self) -> String {
        if !self.path.is_empty()
            && !self.path.starts_with("builtin://")
            && !self.path.starts_with("auto://")
        {
            if let Some(name) = std::path::Path::new(&self.path)
                .file_name()
                .and_then(|name| name.to_str())
            {
                if !name.is_empty() {
                    return name.to_string();
                }
            }
        }
        format!("{}.yaml", self.profile_id)
    }

    pub(super) fn blocks_main_close(&self) -> bool {
        if self.loading || self.materializing {
            return false;
        }
        self.dirty || matches!(self.save_state, SaveState::Saving)
    }

    pub(super) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
        window.activate_window();
        cx.notify();
    }

    pub(super) fn close_now(&mut self, window: &mut Window) {
        self.force_close = true;
        window.remove_window();
    }

    pub(super) fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_state.update(cx, |state, cx| state.focus(window, cx));
    }

    pub(super) fn apply_appearance(
        &mut self,
        theme: ResolvedTheme,
        settings: GuiSettings,
        cx: &mut Context<Self>,
    ) {
        self.theme = theme;
        self.settings = settings;
        let style = editor_style(&self.theme);
        self.editor_state.update(cx, |state, cx| {
            state.set_editor_style(style);
            state.refresh(cx);
        });
        cx.notify();
    }

    fn update_window_title(&self, window: &mut Window) {
        window.set_window_title(&format!("Dotterm — {}", self.display_name()));
    }

    fn refresh_file_list(&mut self) {
        let files = default_user_profiles_dir()
            .map(|dir| list_profile_file_ids(&dir))
            .unwrap_or_default();
        self.profile_files = files;
    }

    fn online_count(&self) -> bool {
        self.online
    }



    fn show_notice(&mut self, kind: NoticeKind, text: String, cx: &mut Context<Self>) {
        let id = self.notice_seq.wrapping_add(1);
        self.notice_seq = id;
        self.notice = Some(Notice { id, text, kind });
        if let Some(delay) = kind.auto_dismiss() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |view, cx| {
                    if view.notice.as_ref().is_some_and(|notice| notice.id == id) {
                        view.notice = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn notice_info(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Info, text.into(), cx);
    }

    fn notice_warning(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Warning, text.into(), cx);
    }

    fn notice_error(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Error, text.into(), cx);
    }

    pub(super) fn clear_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }

    // ------------------------------------------------------------------
    // IPC events
    // ------------------------------------------------------------------

    fn on_client_event(&mut self, event: ClientEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ClientEvent::Connection(status) => self.on_connection(status, window, cx),
            ClientEvent::Response { id, body } => self.handle_response(id, body, window, cx),
            ClientEvent::Event(event) => self.handle_event(event, window, cx),
            ClientEvent::RequestError { id, message } => {
                let pending = self.pending.remove(&id).unwrap_or(EditorPending::Ignore);
                self.handle_request_error(pending, &message, window, cx);
            }
            ClientEvent::CoreLaunch(_) => {}
        }
    }

    fn on_connection(
        &mut self,
        status: ConnectionStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let online = matches!(status, ConnectionStatus::Online { .. });
        self.online = online;
        if !online {
            return;
        }
        let rid = self.ipc.profile_watch();
        self.pending.insert(rid, EditorPending::Ignore);
        let rid = self.ipc.profile_list();
        self.pending.insert(rid, EditorPending::Profiles);
        if self.loading && !self.pending.values().any(|p| matches!(p, EditorPending::Load { .. })) {
            let retries = LOAD_MATERIALIZE_RETRIES;
            let target = self.profile_id.clone();
            let rid = self.ipc.profile_read(&target);
            self.pending.insert(rid, EditorPending::Load { id: target, retries });
        } else if !self.loading
            && !self.dirty
            && !self.materializing
            && matches!(self.save_state, SaveState::Error(_))
        {
            let id = self.profile_id.clone();
            let rid = self.ipc.profile_read(&id);
            self.pending.insert(rid, EditorPending::Reload { id });
        }
        let _ = window;
        cx.notify();
    }

    fn handle_response(
        &mut self,
        id: u64,
        body: Response,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self.pending.remove(&id).unwrap_or(EditorPending::Ignore);
        match body {
            Response::Ok => {}
            Response::Error { code, message } => {
                self.handle_error_response(pending, &code, &message, window, cx);
            }
            Response::Profile(doc) => self.handle_profile_document(doc, pending, window, cx),
            Response::Diagnostics(diagnostics) => {
                if let EditorPending::Validate { id } = pending {
                    if id == self.profile_id && !self.dirty && !self.loading {
                        self.diagnostics_core = diagnostics
                            .iter()
                            .map(diagnostic_view)
                            .collect::<Vec<DiagnosticView>>();
                        let content = self.editor_state.read(cx).value().to_string();
                        self.refresh_derived(&content, cx);
                    }
                }
            }
            Response::Saved { revision } => self.handle_saved(pending, revision, window, cx),
            Response::Profiles(list) => self.handle_profiles(list, cx),
            Response::Session(_) => {}
            _ => {}
        }
    }

    fn handle_request_error(
        &mut self,
        pending: EditorPending,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pending {
            EditorPending::Ignore => {}
            EditorPending::Load { .. } => {
                let reason = t("notices.core_offline_read_profile");
                self.loading = false;
                self.materializing = false;
                self.materialize_attempted = false;
                self.read_only = Some(reason.clone());
                self.save_state = SaveState::Error(message.to_string());
                self.editor_state.update(cx, |state, cx| state.set_readonly(true, cx));
                self.notice_error(reason, cx);
            }
            EditorPending::Reload { .. } | EditorPending::ConflictReload { .. } | EditorPending::ConflictMerge { .. } | EditorPending::ConflictOverwriteFetch { .. } => {
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
            }
            EditorPending::Validate { .. } => {
                self.notice_warning(
                    t_args("notices.validate_failed_code", &[("code", "core_offline".to_string()), ("message", message.to_string())]),
                    cx,
                );
            }
            EditorPending::Save { .. } => {
                self.save_state = SaveState::Error(message.to_string());
                self.notice_error(t("notices.core_offline_save_profile"), cx);
                if let Some(request) = self.pending_after_save.take() {
                    self.confirm = Some(request.into_confirm());
                }
            }
            EditorPending::Profiles | EditorPending::SessionOpen => {}
        }
        let _ = window;
        cx.notify();
    }

    fn handle_error_response(
        &mut self,
        pending: EditorPending,
        code: &str,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pending {
            EditorPending::Ignore | EditorPending::Profiles | EditorPending::SessionOpen => {}
            EditorPending::Load { id, .. } => {
                self.loading = false;
                self.materializing = false;
                self.materialize_attempted = false;
                let reason = t_args("notices.profile_read_failed", &[("message", message.to_string())]);
                self.read_only = Some(reason.clone());
                self.save_state = SaveState::Error(message.to_string());
                self.editor_state.update(cx, |state, cx| state.set_readonly(true, cx));
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
                let _ = id;
            }
            EditorPending::Reload { .. }
            | EditorPending::ConflictReload { .. }
            | EditorPending::ConflictMerge { .. }
            | EditorPending::ConflictOverwriteFetch { .. } => {
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
            }
            EditorPending::Validate { .. } => {
                self.notice_warning(
                    t_args(
                        "notices.validate_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            EditorPending::Save { id, .. } => {
                if id == self.profile_id {
                    if code == "revision_conflict" {
                        self.save_state = SaveState::Conflict;
                        self.overwrite_armed = false;
                        self.notice_warning(t("notices.save_conflict_global"), cx);
                    } else {
                        self.save_state = SaveState::Error(message.to_string());
                        self.notice_error(
                            t_args(
                                "notices.save_failed_code",
                                &[("code", code.to_string()), ("message", message.to_string())],
                            ),
                            cx,
                        );
                    }
                    if let Some(request) = self.pending_after_save.take() {
                        self.confirm = Some(request.into_confirm());
                    }
                }
            }
        }
        let _ = window;
        cx.notify();
    }

    fn handle_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::ProfileChanged { id, revision } => {
                if id != self.profile_id || self.loading || self.materializing {
                    return;
                }
                if matches!(self.save_state, SaveState::Saving) {
                    return;
                }
                if self.dirty {
                    if revision != self.revision
                        && !matches!(self.save_state, SaveState::Conflict)
                    {
                        self.save_state = SaveState::Conflict;
                        self.overwrite_armed = false;
                        cx.notify();
                    }
                } else {
                    let rid = self.ipc.profile_read(&id);
                    self.pending.insert(rid, EditorPending::Reload { id });
                }
            }
            Event::ProfileDiagnostics { id, diagnostics } => {
                if id == self.profile_id
                    && !self.dirty
                    && !self.loading
                    && !self.materializing
                {
                    self.diagnostics_core =
                        diagnostics.iter().map(diagnostic_view).collect::<Vec<DiagnosticView>>();
                    let content = self.editor_state.read(cx).value().to_string();
                    self.refresh_derived(&content, cx);
                }
            }
            Event::CoreShutdown => {
                self.notice_warning(t("notices.core_shutting_down"), cx);
            }
            _ => {}
        }
        let _ = window;
    }

    fn handle_profiles(&mut self, list: Vec<ProfileSummary>, cx: &mut Context<Self>) {
        self.profiles = list;
        for profile in &self.profiles {
            if profile.kind == "theme" && !self.known_themes.iter().any(|t| t == &profile.id) {
                self.known_themes.push(profile.id.clone());
            }
        }
        if !self.loading && !self.materializing {
            let content = self.editor_state.read(cx).value().to_string();
            self.refresh_derived(&content, cx);
        }
    }

    // ------------------------------------------------------------------
    // Loading / materialization
    // ------------------------------------------------------------------

    fn start_load(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.load_seq = self.load_seq.wrapping_add(1);
        self.loading = true;
        self.materializing = false;
        self.materialize_attempted = false;
        self.read_only = None;
        self.dirty = false;
        self.save_state = SaveState::Saving;
        self.file_menu_open = false;
        self.confirm = None;
        self.pending_after_save = None;
        self.overwrite_armed = false;
        self.confirm_clear_secret = None;
        self.pending.clear();
        self.editor_state.update(cx, |state, cx| state.set_readonly(true, cx));
        let rid = self.ipc.profile_read(id);
        self.pending.insert(
            rid,
            EditorPending::Load {
                id: id.to_string(),
                retries: LOAD_MATERIALIZE_RETRIES,
            },
        );
        let rid = self.ipc.profile_list();
        self.pending.insert(rid, EditorPending::Profiles);
        let rid = self.ipc.profile_watch();
        self.pending.insert(rid, EditorPending::Ignore);
        self.update_window_title(window);
        cx.notify();
    }

    fn schedule_load_retry(
        &mut self,
        id: &str,
        retries: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seq = self.load_seq;
        let id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(LOAD_RETRY_INTERVAL_MS))
                .await;
            let _ = this.update_in(cx, |view, _window, cx| {
                if view.load_seq == seq && view.loading {
                    let rid = view.ipc.profile_read(&id);
                    view.pending.insert(rid, EditorPending::Load { id, retries });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Create a brand-new user config for a built-in Profile so Core can load
    /// it from the user directory. Never writes built-in or auto files and
    /// never overwrites an existing user file.
    fn materialize_builtin(&mut self, doc: &ProfileDocument, cx: &mut Context<Self>) -> bool {
        self.materialize_attempted = true;
        let Some(dir) = default_user_profiles_dir() else {
            self.materializing = false;
            self.notice_error(t("notices.no_home_dir"), cx);
            return false;
        };
        match crate::editor_logic::write_new_profile_file(&dir, &doc.id, &doc.content) {
            Ok(_) => {
                self.materializing = true;
                true
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                // Another writer created it; wait for Core's watcher to load it.
                self.materializing = true;
                true
            }
            Err(err) => {
                self.materializing = false;
                self.notice_error(
                    t_args("notices.write_new_profile_failed", &[("error", err.to_string())]),
                    cx,
                );
                false
            }
        }
    }

    fn handle_profile_document(
        &mut self,
        doc: ProfileDocument,
        pending: EditorPending,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pending {
            EditorPending::Load { id, retries } => {
                let _ = id;
                if doc.path.starts_with("builtin://") {
                    let can_wait = if self.materialize_attempted {
                        self.materializing
                    } else {
                        self.materialize_builtin(&doc, cx)
                    };
                    if can_wait && retries > 0 {
                        self.schedule_load_retry(&doc.id, retries - 1, window, cx);
                        cx.notify();
                        return;
                    }
                    self.materialize_attempted = false;
                    self.materializing = false;
                    let reason = t("editor.read_only_builtin");
                    self.apply_fresh_document(doc, Some(reason), window, cx);
                    return;
                }
                self.materialize_attempted = false;
                self.materializing = false;
                self.apply_fresh_document(doc, None, window, cx);
            }
            EditorPending::Reload { id } => {
                if id != self.profile_id && doc.id != self.profile_id {
                    return;
                }
                self.apply_reload_document(doc, window, cx);
            }
            EditorPending::ConflictReload { id } => {
                if id != self.profile_id && doc.id != self.profile_id {
                    return;
                }
                if doc.path.starts_with("builtin://") || doc.path.starts_with("auto://") {
                    let reason = if doc.path.starts_with("auto://") {
                        t("editor.read_only_auto")
                    } else {
                        t("editor.read_only_builtin")
                    };
                    self.apply_fresh_document(doc, Some(reason), window, cx);
                } else {
                    self.apply_fresh_document(doc, None, window, cx);
                }
            }
            EditorPending::ConflictMerge { id } => {
                if id != self.profile_id && doc.id != self.profile_id {
                    return;
                }
                self.apply_conflict_merge(doc, window, cx);
            }
            EditorPending::ConflictOverwriteFetch { id } => {
                if id != self.profile_id && doc.id != self.profile_id {
                    return;
                }
                let content = self.editor_state.read(cx).value().to_string();
                let expected_revision = doc.revision;
                self.save_state = SaveState::Saving;
                self.overwrite_armed = false;
                let target = if doc.id.is_empty() { id } else { doc.id };
                let rid = self.ipc.profile_save(&target, expected_revision, &content);
                self.pending.insert(
                    rid,
                    EditorPending::Save {
                        id: target,
                        content,
                        connect: false,
                    },
                );
                cx.notify();
            }
            _ => {}
        }
    }

    fn apply_fresh_document(
        &mut self,
        doc: ProfileDocument,
        read_only: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profile_id = doc.id.clone();
        self.path = doc.path.clone();
        self.revision = doc.revision;
        self.baseline = doc.content.clone();
        self.dirty = false;
        self.loading = false;
        self.materializing = false;
        self.materialize_attempted = false;
        self.read_only = read_only;
        self.save_state = SaveState::Saved;
        self.overwrite_armed = false;
        self.confirm_clear_secret = None;
        self.diagnostics_core.clear();
        self.file_menu_open = false;
        self.confirm = None;
        self.pending_after_save = None;
        self.refresh_file_list();

        let readonly = self.read_only.is_some();
        let content = doc.content;
        let known = self.known_ids(&content);
        let style = editor_style(&self.theme);
        self.editor_state.update(cx, |state, cx| {
            state.set_highlighter("yaml", cx);
            state.set_editor_style(style);
            state.lsp_mut().completion_provider = Some(Rc::new(ProfileCompletionProvider { known }));
            state.lsp_mut().hover_provider = Some(Rc::new(ProfileHoverProvider));
            state.set_value(content, window, cx);
            state.set_readonly(readonly, cx);
            state.refresh(cx);
        });
        let baseline = self.baseline.clone();
        self.refresh_derived(&baseline, cx);
        self.update_window_title(window);
        self.pending_focus = true;

        let id = self.profile_id.clone();
        if !self.path.starts_with("auto://") {
            let rid = self.ipc.profile_validate(&id);
            self.pending.insert(rid, EditorPending::Validate { id });
        }
        let rid = self.ipc.profile_list();
        self.pending.insert(rid, EditorPending::Profiles);
        cx.notify();
    }

    fn apply_reload_document(
        &mut self,
        doc: ProfileDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if doc.path.starts_with("builtin://") || doc.path.starts_with("auto://") {
            let reason = if doc.path.starts_with("auto://") {
                t("editor.read_only_auto")
            } else {
                t("editor.read_only_builtin")
            };
            self.apply_fresh_document(doc, Some(reason), window, cx);
            return;
        }
        let current = self.editor_state.read(cx).value().to_string();
        if self.profile_id == doc.id
            && self.revision == doc.revision
            && self.baseline == doc.content
            && current == doc.content
            && self.read_only.is_none()
        {
            self.path = doc.path;
            self.dirty = false;
            self.loading = false;
            self.materializing = false;
            self.save_state = SaveState::Saved;
            self.update_window_title(window);
            cx.notify();
            return;
        }
        self.apply_fresh_document(doc, None, window, cx);
    }

    fn apply_conflict_merge(
        &mut self,
        doc: ProfileDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ours = self.editor_state.read(cx).value().to_string();
        let outcome = three_way_merge(&self.baseline, &ours, &doc.content);
        let merged_text = outcome.text;
        let conflicts = outcome.conflicts;
        self.profile_id = doc.id.clone();
        self.path = doc.path.clone();
        self.revision = doc.revision;
        self.baseline = doc.content.clone();
        self.loading = false;
        self.materializing = false;
        self.read_only = None;
        self.overwrite_armed = false;
        self.materialize_attempted = false;
        self.confirm = None;
        self.pending_after_save = None;
        self.diagnostics_core.clear();
        self.confirm_clear_secret = None;
        self.refresh_file_list();

        let known = self.known_ids(&merged_text);
        let style = editor_style(&self.theme);
        self.editor_state.update(cx, |state, cx| {
            state.set_editor_style(style);
            state.lsp_mut().completion_provider = Some(Rc::new(ProfileCompletionProvider { known }));
            state.lsp_mut().hover_provider = Some(Rc::new(ProfileHoverProvider));
            state.set_readonly(false, cx);
            state.replace_all(merged_text.clone(), window, cx);
            state.refresh(cx);
        });
        self.dirty = merged_text != self.baseline;
        self.save_state = if self.dirty { SaveState::Unsaved } else { SaveState::Saved };
        self.refresh_derived(&merged_text, cx);
        self.update_window_title(window);
        self.pending_focus = true;

        let id = self.profile_id.clone();
        let rid = self.ipc.profile_validate(&id);
        self.pending.insert(rid, EditorPending::Validate { id });
        let rid = self.ipc.profile_list();
        self.pending.insert(rid, EditorPending::Profiles);
        if conflicts > 0 {
            self.notice_warning(
                t_args("notices.merged_conflicts", &[("count", conflicts.to_string())]),
                cx,
            );
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Save / conflict / close confirmation
    // ------------------------------------------------------------------

    fn handle_saved(
        &mut self,
        pending: EditorPending,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let EditorPending::Save {
            id,
            content,
            connect,
        } = pending
        else {
            return;
        };
        if id != self.profile_id {
            return;
        }
        self.revision = revision;
        self.baseline = content.clone();
        self.overwrite_armed = false;
        self.read_only = None;
        self.diagnostics_core.clear();
        let current = self.editor_state.read(cx).value().to_string();
        let now_dirty = current != content;
        self.dirty = now_dirty;
        self.save_state = if now_dirty { SaveState::Unsaved } else { SaveState::Saved };
        self.refresh_derived(&current, cx);

        let rid = self.ipc.profile_validate(&id);
        self.pending.insert(rid, EditorPending::Validate { id: id.clone() });
        let rid = self.ipc.profile_list();
        self.pending.insert(rid, EditorPending::Profiles);

        if !now_dirty {
            if let Some(after) = self.pending_after_save.take() {
                match after {
                    PendingAfterSave::Close => {
                        self.force_close = true;
                        window.remove_window();
                        return;
                    }
                    PendingAfterSave::Switch { target } => {
                        self.start_load(&target, window, cx);
                        return;
                    }
                }
            }
        } else if let Some(after) = self.pending_after_save.take() {
            // New edits arrived while saving; ask again instead of losing them.
            self.confirm = Some(after.into_confirm());
        }

        if connect && self.is_terminal {
            let target = id.clone();
            let sent = self
                .main
                .update(cx, |app, cx| app.open_session_for_profile(&target, cx))
                .is_ok();
            if !sent {
                let rid = self.ipc.session_open(&id);
                self.pending.insert(rid, EditorPending::SessionOpen);
            }
        }
        cx.notify();
    }

    /// Send a profile.save through Core. Returns true when a request was sent.
    pub(super) fn save_editor(
        &mut self,
        connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let _ = window;
        if self.loading
            || self.materializing
            || self.save_state.is_conflict()
            || matches!(self.save_state, SaveState::Saving)
            || self.is_read_only()
        {
            if let Some(reason) = self.read_only.clone() {
                self.notice_warning(reason, cx);
            }
            return false;
        }
        let content = self.editor_state.read(cx).value().to_string();
        if content == self.baseline {
            self.dirty = false;
            if !self.save_state.is_conflict() {
                self.save_state = SaveState::Saved;
            }
            cx.notify();
            return false;
        }
        let local = local_diagnostics(&content);
        if local.iter().any(|d| d.severity == "error") {
            // The Core diagnostics belong to the last saved revision; showing
            // them against an unparseable buffer would point at stale lines.
            self.refresh_derived(&content, cx);
            self.save_state = SaveState::Error(t("editor.syntax_error"));
            self.notice_error(t("notices.syntax_error_block_save"), cx);
            return false;
        }
        if !self.online_count() {
            self.save_state = SaveState::Error("Core offline".into());
            self.notice_error(t("notices.core_offline_save_profile"), cx);
            return false;
        }
        self.save_state = SaveState::Saving;
        self.overwrite_armed = false;
        let id = self.profile_id.clone();
        let revision = self.revision;
        let connect = connect && self.is_terminal;
        let rid = self.ipc.profile_save(&id, revision, &content);
        self.pending.insert(
            rid,
            EditorPending::Save {
                id,
                content,
                connect,
            },
        );
        cx.notify();
        true
    }

    fn is_read_only(&self) -> bool {
        self.read_only.is_some()
    }

    pub(super) fn format_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        if self.loading || self.materializing || self.is_read_only() || self.save_state.is_conflict() {
            cx.notify();
            return;
        }
        let current = self.editor_state.read(cx).value().to_string();
        match format_document(&current) {
            Ok(formatted) => {
                if formatted != current {
                    self.editor_state.update(cx, |state, cx| {
                        state.replace_all(formatted.clone(), window, cx);
                    });
                    self.dirty = formatted != self.baseline;
                    if !matches!(self.save_state, SaveState::Conflict | SaveState::Saving) {
                        self.save_state = if self.dirty {
                            SaveState::Unsaved
                        } else {
                            SaveState::Saved
                        };
                    }
                    self.refresh_derived(&formatted, cx);
                }
            }
            Err(message) => self.notice_warning(message, cx),
        }
        cx.notify();
    }

    pub(super) fn request_conflict_reload(&mut self, cx: &mut Context<Self>) {
        let id = self.profile_id.clone();
        let rid = self.ipc.profile_read(&id);
        self.pending.insert(rid, EditorPending::ConflictReload { id });
        cx.notify();
    }

    pub(super) fn request_conflict_merge(&mut self, cx: &mut Context<Self>) {
        let id = self.profile_id.clone();
        let rid = self.ipc.profile_read(&id);
        self.pending.insert(rid, EditorPending::ConflictMerge { id });
        cx.notify();
    }

    pub(super) fn request_conflict_overwrite(&mut self, cx: &mut Context<Self>) {
        if !self.overwrite_armed {
            self.overwrite_armed = true;
            self.notice_warning(t("notices.overwrite_confirm"), cx);
            return;
        }
        self.overwrite_armed = false;
        let id = self.profile_id.clone();
        let rid = self.ipc.profile_read(&id);
        self.pending.insert(rid, EditorPending::ConflictOverwriteFetch { id });
        cx.notify();
    }

    pub(super) fn clear_secret_ref_at(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading || self.materializing || self.is_read_only() {
            return;
        }
        if self.confirm_clear_secret != Some(index) {
            self.confirm_clear_secret = Some(index);
            cx.notify();
            return;
        }
        self.confirm_clear_secret = None;
        let Some(reference) = self.secret_refs.get(index).cloned() else {
            return;
        };
        let current = self.editor_state.read(cx).value().to_string();
        let cleared = clear_secret_ref(&current, &reference);
        self.editor_state
            .update(cx, |state, cx| state.set_value(cleared.clone(), window, cx));
        self.refresh_derived(&cleared, cx);
        self.dirty = cleared != self.baseline;
        if !matches!(self.save_state, SaveState::Conflict | SaveState::Saving) {
            self.save_state = if self.dirty {
                SaveState::Unsaved
            } else {
                SaveState::Saved
            };
        }
        self.notice_info(t("notices.secret_cleared"), cx);
    }

    pub(super) fn jump_editor_to(
        &mut self,
        line: u32,
        column: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let max_line = self.editor_state.read(cx).text().lines_len().saturating_sub(1) as u32;
        let line = line.min(max_line);
        self.editor_state.update(cx, |state, cx| {
            state.unfold_at(Position::new(line, 0), cx);
            state.set_cursor_position(Position::new(line, column), window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    fn request_completion(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.materializing || self.is_read_only() {
            return;
        }
        let (content, cursor) = {
            let state = self.editor_state.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let known = self.known_ids(&content);
        let entries = completion_entries(&content, cursor, &known);
        if entries.is_empty() {
            self.notice_info(t("notices.no_completion"), cx);
            return;
        }
        let (word_start, word) = word_at_cursor(&content, cursor);
        let items: Vec<lsp_types::CompletionItem> = entries
            .into_iter()
            .map(|entry| lsp_types::CompletionItem {
                label: entry.label,
                detail: (!entry.detail.is_empty()).then_some(entry.detail),
                kind: Some(lsp_types::CompletionItemKind::VALUE),
                ..Default::default()
            })
            .collect();
        self.editor_state.update(cx, |state, cx| {
            state.present_completion_items(word_start, word.to_string(), items, cx);
        });
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Editor derived state
    // ------------------------------------------------------------------

    fn known_ids(&self, content: &str) -> KnownIds {
        let meta = parse_profile_meta(content);
        KnownIds {
            profiles: self
                .profiles
                .iter()
                .map(|profile| profile.id.clone())
                .filter(|id| id != &self.profile_id)
                .collect(),
            themes: self.known_themes.clone(),
            commands: meta.quick_commands.into_iter().map(|command| command.id).collect(),
        }
    }

    pub(super) fn refresh_derived(&mut self, content: &str, cx: &mut Context<Self>) {
        let local = local_diagnostics(content);
        let core = self.diagnostics_core.clone();
        let merged = if local.iter().any(|d| d.severity == "error") {
            // Core diagnostics target the last saved revision; while the local
            // YAML is unparseable, only the local syntax error is meaningful.
            local.iter().map(local_to_view).collect::<Vec<_>>()
        } else {
            merge_diagnostics(&local, &core)
        };
        let outline_flat = flatten_outline_nodes(&outline(content));
        let refs = secret_refs(content);
        let known = self.known_ids(content);
        let meta = parse_profile_meta(content);
        self.is_terminal = meta.is_terminal();
        self.diagnostics_local = local;
        self.diagnostics = merged.clone();
        self.outline = outline_flat;
        self.secret_refs = refs;
        self.editor_state.update(cx, |state, cx| {
            state.lsp_mut().completion_provider = Some(Rc::new(ProfileCompletionProvider { known }));
            state.lsp_mut().hover_provider = Some(Rc::new(ProfileHoverProvider));
            apply_editor_diagnostics(state, &merged, cx);
        });
        cx.notify();
    }

    fn on_editor_input_event(
        &mut self,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, BaseInputEvent::Change) {
            return;
        }
        if self.loading || self.materializing || self.is_read_only() {
            return;
        }
        let content = self.editor_state.read(cx).value().to_string();
        self.refresh_derived(&content, cx);
        self.dirty = content != self.baseline;
        if !matches!(self.save_state, SaveState::Conflict | SaveState::Saving) {
            self.save_state = if self.dirty {
                SaveState::Unsaved
            } else {
                SaveState::Saved
            };
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Window close / unsaved confirm / file switching
    // ------------------------------------------------------------------

    fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.force_close || self.loading || self.materializing {
            return true;
        }
        if matches!(self.save_state, SaveState::Saving) {
            self.notice_warning(t("editor.saving"), cx);
            return false;
        }
        if self.dirty {
            if self.confirm.is_none() {
                self.confirm = Some(ConfirmRequest::Close);
            }
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn toggle_file_menu(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.materializing {
            return;
        }
        if !self.file_menu_open {
            self.refresh_file_list();
        }
        self.file_menu_open = !self.file_menu_open;
        cx.notify();
    }

    pub(super) fn close_file_menu(&mut self, cx: &mut Context<Self>) {
        if self.file_menu_open {
            self.file_menu_open = false;
            cx.notify();
        }
    }

    pub(super) fn request_switch_file(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_menu_open = false;
        if self.loading || self.materializing || target == self.profile_id {
            cx.notify();
            return;
        }
        if self.dirty {
            self.confirm = Some(ConfirmRequest::Switch {
                target: target.to_string(),
            });
            cx.notify();
            return;
        }
        self.start_load(target, window, cx);
    }

    pub(super) fn open_external_file(&mut self, cx: &mut Context<Self>) {
        self.file_menu_open = false;
        if self.path.is_empty()
            || self.path.starts_with("builtin://")
            || self.path.starts_with("auto://")
        {
            self.notice_warning(t("editor.read_only_builtin"), cx);
            return;
        }
        if let Err(err) = crate::external_open::open_in_editor(
            std::path::Path::new(&self.path),
            self.settings.editor.as_deref(),
        ) {
            self.notice_error(
                t_args("notices.open_file_failed", &[("message", err)]),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn confirm_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.confirm.take() else {
            return;
        };
        if self.save_editor(false, window, cx) {
            self.pending_after_save = Some(request.into_pending_after_save());
        } else {
            self.confirm = Some(request);
        }
        cx.notify();
    }

    pub(super) fn confirm_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.confirm.take() else {
            return;
        };
        match request {
            ConfirmRequest::Close => {
                self.force_close = true;
                window.remove_window();
            }
            ConfirmRequest::Switch { target } => {
                self.start_load(&target, window, cx);
            }
        }
    }

    pub(super) fn confirm_cancel(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Keyboard
    // ------------------------------------------------------------------

    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;
        let alt = ks.modifiers.alt;
        let key = ks.key.to_ascii_lowercase();

        if self.confirm.is_some() {
            if key == "escape" && !ctrl && !alt {
                self.confirm_cancel(cx);
                cx.stop_propagation();
            }
            return;
        }
        if key == "escape" && !ctrl && !alt && self.file_menu_open {
            self.file_menu_open = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if ctrl && !alt {
            if key == "s" && !shift {
                self.save_editor(false, window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "enter" && !shift {
                self.save_editor(true, window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "f" && shift {
                self.format_editor(window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "m" && shift {
                if !self.diagnostics.is_empty() {
                    self.show_problems = !self.show_problems;
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
            if key == "o" && shift {
                self.show_outline = !self.show_outline;
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if key == " " && !shift {
                self.request_completion(cx);
                cx.stop_propagation();
                return;
            }
        }
    }
}

impl gpui::Render for EditorWindow {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let vp = window.viewport_size();
        self.viewport = (f32::from(vp.width), f32::from(vp.height));
        if self.pending_focus {
            self.pending_focus = false;
            self.focus_editor(window, cx);
        }
        self.render_editor(cx)
    }
}

// Keep the unused import warning away for types only referenced through
// `render_editor` / diagnostics helpers in this module.
#[allow(dead_code)]
fn _diagnostic_type_hint(_d: &Diagnostic) {}
