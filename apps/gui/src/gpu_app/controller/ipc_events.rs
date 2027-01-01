//! IPC client events, connection status and Core response/error dispatch.

use super::super::*;
use std::collections::HashSet;
use std::time::Instant;

use gpui::{
    Context,
};
use rabby_protocol::{
    Event, Response, SessionInfo, SessionState,
};

use crate::i18n::{t, t_args};
use crate::ipc_client::{ClientEvent, ConnectionStatus};


impl GuiApp {
    pub(crate) fn track(&mut self, id: u64, pending: Pending) -> u64 {
        self.pending.insert(id, pending);
        id
    }

    pub(crate) fn on_client_event(&mut self, event: ClientEvent, cx: &mut Context<Self>) {
        // Responses that only acknowledge a side-effect-free request (input
        // bytes, focus/visibility sync) do not change the UI; notifying here
        // would schedule an extra pre-echo paint and double input latency.
        // Delta events are applied through the frame coalescer which schedules
        // its own single notify per flush, so the catch-all notify below is
        // suppressed for them (PERF-05).
        let delta_event = matches!(
            &event,
            ClientEvent::Event(Event::TerminalDelta(_))
                | ClientEvent::Event(Event::TerminalDeltaShm { .. })
        );
        let silent_ack = match &event {
            ClientEvent::Response { id, body: Response::Ok } => matches!(
                self.pending.get(id),
                Some(Pending::SessionInput { .. }) | Some(Pending::Ignore)
            ),
            ClientEvent::Response { id, body: Response::DataPlane(_) } => matches!(
                self.pending.get(id),
                Some(Pending::DataPlaneAttach { .. }) | Some(Pending::Ignore)
            ),
            _ => false,
        };
        let event_reason = match &event {
            ClientEvent::Connection(_) => "connection",
            ClientEvent::RequestError { .. } => "request_error",
            ClientEvent::CoreLaunch(_) => "core_launch",
            ClientEvent::Response { .. } => "ipc_response",
            ClientEvent::Event(ev) => match ev {
                Event::TerminalDelta(_) | Event::TerminalDeltaShm { .. } => "delta",
                Event::SessionCreated(_) => "session_created",
                Event::SessionRenamed { .. } => "session_renamed",
                Event::SessionStateChanged { .. } => "session_state",
                Event::SessionConnectProgress(_) => "connect_progress",
                Event::TerminalResync { .. } => "delta_resync",
                Event::TerminalTitleChanged { .. } => "title_changed",
                Event::TerminalBell { .. } => "bell",
                Event::ProfileChanged { .. } => "profile_changed",
                Event::ProfileDiagnostics { .. } => "profile_diagnostics",
                Event::HookEvent(_) => "hook",
                Event::SyncStatus(_) => "sync_status",
                Event::SftpTransferProgress(_) => "sftp_progress",
                Event::CoreShutdown => "core_shutdown",
            },
        };
        let mut notify_reason = event_reason;
        match event {
            ClientEvent::Connection(status) => self.handle_connection(status, cx),
            ClientEvent::RequestError { id, message } => {
                if let Some(pending) = self.pending.remove(&id) {
                    if matches!(pending, Pending::SystemShutdown) {
                        self.finish_gui_exit(cx);
                    } else if matches!(
                        &pending,
                        Pending::ConnectionsEditFetch { .. }
                            | Pending::ConnectionsDuplicateFetch { .. }
                            | Pending::ConnectionsCreate { .. }
                            | Pending::ConnectionsSave { .. }
                            | Pending::ConnectionsDelete { .. }
                            | Pending::ConnectionsValidate { .. }
                            | Pending::ConnectionsGroupMoveFetch { .. }
                            | Pending::ConnectionsGroupMoveSave { .. }
                    ) {
                        self.on_connections_ui_request_error(pending, message, cx);
                    } else if matches!(
                        &pending,
                        Pending::ThemeImportConflictFetch { .. } | Pending::ThemeImportSave { .. }
                    ) {
                        self.on_theme_import_request_error(pending, message, cx);
                    } else if matches!(
                        &pending,
                        Pending::QuickCommandsRead
                            | Pending::QuickCommandsSave { .. }
                            | Pending::QuickCommandsCreate { .. }
                    ) {
                        self.on_quick_commands_request_error(pending, message, cx);
                    } else if matches!(
                        &pending,
                        Pending::TriggersRead
                            | Pending::TriggersSave { .. }
                            | Pending::TriggersCreate { .. }
                    ) {
                        self.on_triggers_request_error(pending, message, cx);
                    } else if !message.is_empty() {
                        self.notice_error(message, cx);
                    }
                } else if !message.is_empty() {
                    self.notice_error(message, cx);
                }
            }
            ClientEvent::Response { id, body } => {
                let reason = if matches!(&body, Response::SessionStats { .. }) {
                    "stats_poll"
                } else {
                    "ipc_response"
                };
                if !self.handle_response(id, body, cx) {
                    return;
                }
                notify_reason = reason;
            }
            ClientEvent::Event(event) => self.handle_core_event(event, cx),
            ClientEvent::CoreLaunch(_) => {}
        }
        if silent_ack {
            return;
        }
        if self.gui_exit_done {
            return;
        }
        self.sync_visible_sessions(cx);
        if delta_event {
            return;
        }
        self.probe.notify(notify_reason);
        cx.notify();
    }

    pub(crate) fn handle_connection(&mut self, status: ConnectionStatus, cx: &mut Context<Self>) {
        match &status {
            ConnectionStatus::Online { capabilities, .. } => {
                self.data_plane_supported = capabilities
                    .iter()
                    .any(|c| c == "session.dataplane.shm");
                self.data_plane_attached.clear();
                self.connection = status;
                self.notice = None;
                self.sessions_synced = false;
                self.settings_save_in_flight = false;
                self.quick_commands_save_in_flight = false;
                self.quick_commands_save_queue.clear();
                self.triggers_save_in_flight = false;
                self.triggers_save_queue.clear();
                self.stats_in_flight = false;
                self.stats_last_poll = None;
                // Re-declare visibility after (re)connect.
                self.visible_initialized = false;
                self.visible_sessions.clear();
                self.bootstrap_requests();
            }
            ConnectionStatus::Offline { reason } => {
                if self.core_exiting_for_gui {
                    // Expected disconnect caused by our own graceful shutdown
                    // request: finish quitting instead of showing the fatal
                    // Core-connection dialog.
                    self.connection = status;
                    self.pending.clear();
                    self.finish_gui_exit(cx);
                    return;
                }
                // During an update install the GUI intentionally quits after
                // Core shuts down gracefully; do not treat that as a fatal
                // connection error or exit before the helper takes over.
                if self.settings_ui.about.is_installing() {
                    self.connection = status;
                    return;
                }
                let reason = reason.clone();
                self.data_plane_supported = false;
                self.data_plane_attached.clear();
                self.connection = status;
                self.pending.clear();
                self.plugins.clear();
                self.plugin_menu_open = false;
                self.settings_save_in_flight = false;
                self.quick_commands_save_in_flight = false;
                self.quick_commands_save_queue.clear();
                self.triggers_save_in_flight = false;
                self.triggers_save_queue.clear();
                self.stats_in_flight = false;
                self.stats_last_poll = None;
                #[cfg(not(all(test, feature = "gpu-test")))]
                {
                    crate::core_launch::fatal_error_dialog(
                        rabby_brand::DISPLAY_NAME,
                        &t_args("notices.daemon_connect_failed_exit", &[("reason", reason)]),
                    );
                    std::process::exit(1);
                }
                #[cfg(all(test, feature = "gpu-test"))]
                let _ = reason;
            }
            ConnectionStatus::Connecting => {
                self.data_plane_supported = false;
                self.data_plane_attached.clear();
                self.connection = status;
                self.pending.clear();
                let offline = t("notices.daemon_offline_open");
                let placeholders: Vec<String> = self
                    .sessions
                    .iter()
                    .filter(|(_, session)| session.pending_open && !matches!(session.info.state, SessionState::Failed))
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in placeholders {
                    self.mark_pending_session_failed(&id, &offline);
                }
                self.settings_save_in_flight = false;
                self.quick_commands_save_in_flight = false;
                self.quick_commands_save_queue.clear();
                self.triggers_save_in_flight = false;
                self.triggers_save_queue.clear();
                self.stats_in_flight = false;
                self.stats_last_poll = None;
            }
        }
        self.refresh_theme(cx);
    }

    /// Request Core's authoritative plugin list (external + WASM statuses).
    pub(crate) fn request_plugin_list(&mut self) {
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.plugin_list();
            self.track(rid, Pending::PluginList);
        }
    }

    /// Apply Core `plugin.list` statuses (external + WASM plugins). Native
    /// command-bar and logging features are always available.
    pub(crate) fn apply_plugin_list(&mut self, plugins: Vec<rabby_protocol::PluginStatus>) {
        self.plugins = plugins;
        if self.plugin_toolbar_items().is_empty() {
            self.plugin_menu_open = false;
        }
    }

    pub(crate) fn bootstrap_requests(&mut self) {
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.session_list();
        self.track(rid, Pending::Sessions);
        self.request_plugin_list();
        let rid = self.ipc.profile_watch();
        self.track(rid, Pending::Ignore);
        if self.global_doc.is_none() && !self.pending.values().any(|p| matches!(p, Pending::GlobalRead)) {
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
        }
        self.request_quick_commands_profile();
        self.request_triggers_profile();
        let subscriptions: Vec<(String, u64)> = self
            .sessions
            .iter_mut()
            .filter(|(_, session)| !session.pending_open)
            .map(|(id, session)| {
                session.subscribed = true;
                session.snapshot_in_flight = false;
                (id.clone(), session.grid.seq())
            })
            .collect();
        for (id, seq) in subscriptions {
            let rid = self.ipc.session_subscribe(&id, seq);
            self.track(rid, Pending::SessionSubscribe { session_id: id });
        }
    }

    /// Apply a Core response. Returns false when the response produced no
    /// visible UI change (e.g. an unchanged stats sample) so the caller can
    /// skip the catch-all repaint notify.
    pub(crate) fn handle_response(&mut self, id: u64, body: Response, cx: &mut Context<Self>) -> bool {
        let pending = self.pending.remove(&id).unwrap_or(Pending::Ignore);
        if Self::is_sftp_pending(&pending) {
            self.sftp_handle_response(pending, body, cx);
            return true;
        }
        let mut notify = true;
        match body {
            Response::Ok => match pending {
                Pending::SessionSubscribe { session_id } => {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.subscribed = true;
                    }
                }
                Pending::ConnectionsDelete { id } => {
                    self.on_connections_ui_deleted(id, cx);
                }
                Pending::SystemShutdown => {
                    // Core accepted the graceful shutdown request; the daemon
                    // completes teardown and exits on its own.
                    self.finish_gui_exit(cx);
                }
                _ => {}
            },
            Response::Error { code, message, details } => {
                self.handle_error_response(pending, &code, &message, details.as_ref(), cx)
            }
            Response::Hello { .. } => {}
            Response::Status { .. } => {}
            Response::Profiles(list) => self.handle_profiles(list, cx),
            Response::Profile(doc) => self.handle_profile_document(doc, pending, cx),
            Response::Diagnostics(diagnostics) => {
                self.settings_ui.diagnostics = diagnostics.clone();
                if let Pending::ConnectionsValidate { id } = pending {
                    self.on_connections_validated(id, diagnostics, cx);
                }
            }
            Response::Saved { revision } => self.handle_saved(pending, revision, cx),
            Response::Session(info) => {
                let profile_id = info.profile_id.clone();
                let placeholder_id = match pending {
                    Pending::SessionOpen { placeholder_id, .. } => Some(placeholder_id),
                    _ => None,
                };
                self.failed_open = None;
                if self
                    .password_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.profile_id == profile_id)
                {
                    if let Some(dialog) = self.password_dialog.take() {
                        if !dialog.remember {
                            // "记住密码" unchecked: remove the temporary secret
                            // after a successful connection (best effort, async).
                            let secret_ref = dialog.secret_ref.clone();
                            let _ = std::thread::Builder::new()
                                .name("rabby-secret-cleanup".into())
                                .spawn(move || {
                                    let _ = rabby_secrets::SecretResolver::default()
                                        .delete(&secret_ref);
                                });
                        }
                    }
                    self.password_clear_pending = true;
                }
                match placeholder_id {
                    Some(placeholder_id) => {
                        self.finish_pending_session(&placeholder_id, info, cx);
                    }
                    None => self.absorb_session(info, true, cx),
                }
                self.profile_picker_open = false;
                self.settings_ui.hide();
                self.settings_ui.dropdown = None;
                self.settings_ui.hotkey_capture = None;
                self.notice = None;
                self.pending_focus = Some(FocusTarget::Terminal);
                if !self.profile_meta.contains_key(&profile_id) {
                    let rid = self.ipc.profile_read(&profile_id);
                    self.track(rid, Pending::ProfileMeta { id: profile_id });
                }
            }
            Response::Sessions(list) => self.sync_sessions(list, cx),
            Response::SessionFocus { .. } => {}
            Response::SessionRenamed(info) => {
                if let Pending::SessionRename { .. } = &pending {
                    // Clear the rename dialog only when it still targets this
                    // session; Core's SessionRenamed event may race the reply.
                    if self
                        .tab_rename
                        .as_ref()
                        .is_some_and(|dialog| dialog.session_id == info.id)
                    {
                        self.tab_rename = None;
                    }
                }
                self.apply_session_update(info, cx);
                cx.notify();
            }
            Response::SessionReconnect { accepted, session } => {
                let _ = accepted;
                if let Some(view) = self.sessions.get_mut(&session.id) {
                    // Core closes the SFTP connection and clears its
                    // unsupported cache on reconnect; allow retrying SFTP.
                    view.sftp_unsupported = false;
                }
                self.apply_session_update(session, cx);
            }
            Response::SessionStats { session_id, stats } => {
                self.stats_in_flight = false;
                notify = self
                    .session_stats
                    .entry(session_id)
                    .or_default()
                    .apply_sample(stats, Instant::now());
            }
            Response::SessionLogging { session_id, recording } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.info.recording = recording;
                }
            }
            Response::Delta(delta) => self.apply_delta(&delta),
            Response::Snapshot(snapshot) => {
                if let Some(session) = self.sessions.get_mut(&snapshot.session_id) {
                    session.snapshot_in_flight = false;
                }
                self.apply_snapshot(&snapshot);
            }
            Response::History(history) => {
                self.apply_history(history);
                if self.term_search_needs_history_retry() {
                    self.schedule_term_search_history_retry(cx);
                }
            }
            Response::McpHttpStatus { servers } => {
                self.apply_mcp_status_response(servers, pending, cx);
            }
            Response::SyncStatus(status) => {
                self.apply_sync_status_response(status, pending, cx);
            }
            Response::DataPlane(_) => {}
            Response::PluginList { plugins } => {
                self.apply_plugin_list(plugins);
            }
            Response::PluginAction(result) => {
                if !result.ok {
                    if let Some(message) = result.message {
                        self.notice_error(message, cx);
                    } else {
                        self.notice_error(
                            t_args("notices.plugin_action_failed", &[("action", result.action_id)]),
                            cx,
                        );
                    }
                }
            }
            Response::PluginHello { .. }
            | Response::PluginStatus(_)
            | Response::ProfileRevision { .. }
            | Response::ProfileImport(_)
            | Response::SessionRead(_)
            | Response::SessionLogsList(_)
            | Response::SessionLogsRead(_)
            | Response::SessionLogsSearch(_)
            | Response::HooksSubscribed { .. } => {}
            // P0: chunked snapshots are consumed by clients that opt into
            // `session.snapshotSlice`; the GUI currently asks for one snapshot.
            Response::SnapshotSlice(_) | Response::Metrics(_) => {}
            Response::SftpListed { .. }
            | Response::SftpTransfer { .. }
            | Response::SftpStaged { .. }
            | Response::SftpTransfers { .. } => {}
        }
        notify
    }

    fn is_sftp_pending(pending: &Pending) -> bool {
        matches!(
            pending,
            Pending::SftpOpen { .. }
                | Pending::SftpList { .. }
                | Pending::SftpMkdir { .. }
                | Pending::SftpRename { .. }
                | Pending::SftpDelete { .. }
                | Pending::SftpUpload { .. }
                | Pending::SftpDownload { .. }
                | Pending::SftpStage { .. }
                | Pending::SftpCancel
        )
    }

    /// Drop a local session/tab whose Core session no longer exists (e.g.
    /// closed through CLI or another client). Stale background responses then
    /// disappear quietly instead of raising a persistent error toast.
    fn drop_stale_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let existed = self.sessions.remove(session_id).is_some();
        self.tab_bar.close(session_id);
        if self.stats_session.as_deref() == Some(session_id) {
            self.stats_session = None;
            self.stats_last_poll = None;
            self.stats_in_flight = false;
        }
        if self
            .tab_rename
            .as_ref()
            .is_some_and(|dialog| dialog.session_id == session_id)
        {
            self.tab_rename = None;
        }
        if self.sftp.session_id.as_deref() == Some(session_id) {
            self.sftp.reset_for_session(None);
        }
        if existed {
            self.forget_session_ui_state(session_id, cx);
        }
        if self.tab_bar.active_index.is_none() {
            self.pending_focus = Some(FocusTarget::Terminal);
        }
        self.sync_open_profiles(cx);
        self.refresh_theme(cx);
        cx.notify();
    }

    pub(crate) fn handle_error_response(
        &mut self,
        pending: Pending,
        code: &str,
        message: &str,
        details: Option<&serde_json::Value>,
        cx: &mut Context<Self>,
    ) {
        if Self::is_sftp_pending(&pending) {
            self.sftp_handle_error(pending, code, message, cx);
            return;
        }
        // A session-scoped request rejected with `not_found` means Core no
        // longer knows this session (closed from CLI/another client, or a
        // stale attach after Core restart). Remove the ghost tab silently.
        if code == "not_found" {
            let stale_session = match &pending {
                Pending::SessionClose { session_id }
                | Pending::SessionSubscribe { session_id }
                | Pending::SessionSnapshot { session_id }
                | Pending::SessionHistory { session_id }
                | Pending::SessionResize { session_id }
                | Pending::SessionReconnect { session_id }
                | Pending::SessionLogging { session_id }
                | Pending::SessionRename { session_id }
                | Pending::SessionStats { session_id }
                | Pending::SessionInput { session_id } => Some(session_id.clone()),
                _ => None,
            };
            if let Some(session_id) = stale_session {
                if matches!(&pending, Pending::SessionStats { .. }) {
                    self.stats_in_flight = false;
                    self.stats_last_poll = None;
                }
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.snapshot_in_flight = false;
                    session.history_in_flight = false;
                    session.reconnect_requested = false;
                }
                self.drop_stale_session(&session_id, cx);
                return;
            }
        }
        match pending {
            Pending::SystemShutdown => {
                // Shutdown RPC failed (or Core rejected it): do not hang the
                // GUI exit; let the bounded timeout / offline path finish.
                self.finish_gui_exit(cx);
            }
            Pending::Ignore | Pending::SettingsValidate => {}
            Pending::McpHttpStatus => {}
            Pending::SyncStatus => {
                // Status polling failure stays quiet; Core offline already has
                // its own connection indicator.
            }
            Pending::SyncRun => {
                self.settings_ui.sync_in_flight = false;
                self.notice_error(
                    t_args(
                        "notices.sync_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
                cx.notify();
            }
            Pending::SyncSetPassword => {
                self.settings_ui.sync_password_in_flight = false;
                self.set_field_error(
                    crate::settings_config::SYNC_FIELD_WEBDAV_PASSWORD,
                    Some(t_args(
                        "settings.config_sync.errors.password_save_failed",
                        &[("message", message.to_string())],
                    )),
                );
                cx.notify();
            }
            Pending::McpHttpControl { action } => {
                self.settings_ui.mcp_control_in_flight = false;
                self.notice_error(
                    t_args(
                        "notices.mcp_control_failed_code",
                        &[("action", action), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            // Plugin list is optional (older Core without plugin capability) and
            // must never surface an error notice in the terminal UI.
            Pending::PluginList => {}
            Pending::PluginAction { plugin_id, action_id } => {
                if code == "plugin_disabled" {
                    self.notice_error(
                        t_args("notices.plugin_disabled", &[("plugin", plugin_id)]),
                        cx,
                    );
                    self.request_plugin_list();
                } else {
                    self.notice_error(
                        t_args("notices.plugin_action_failed", &[("action", action_id)]),
                        cx,
                    );
                }
            }
            Pending::LoggingToggle { .. } => {
                self.notice_error(
                    t_args(
                        "notices.logging_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            // Shared-memory attach failed: stay on JSON deltas silently.
            Pending::DataPlaneAttach { .. } => {}
            Pending::GlobalSave { content, layout, theme, settings_seq } => {
                if code == "builtin_read_only" {
                    // Built-in `global` is read-only: materialise the desired
                    // document as the user's global.yaml, then keep saving
                    // further edits against the new user revision.
                    let rid = self.ipc.profile_create("global", &content);
                    self.track(
                        rid,
                        Pending::GlobalCreate {
                            content,
                            layout,
                            theme,
                            settings_seq,
                        },
                    );
                    self.settings_save_in_flight = true;
                    self.settings_ui.save_status = settings::SaveStatus::Saving;
                    cx.notify();
                    return;
                }
                self.settings_save_in_flight = false;
                self.settings_ui.save_error = Some(message.to_string());
                if code == "revision_conflict" {
                    self.settings_dirty = false;
                    self.settings_save_at = None;
                    self.settings_ui.desired_content = None;
                    self.settings_ui.save_status = settings::SaveStatus::Error;
                    self.notice_warning(
                        t_args(
                            "notices.layout_save_conflict",
                            &[("message", message.to_string())],
                        ),
                        cx,
                    );
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                } else {
                    self.settings_ui.save_status = settings::SaveStatus::Error;
                    self.notice_warning(
                        t_args(
                            "notices.layout_save_conflict",
                            &[("message", message.to_string())],
                        ),
                        cx,
                    );
                }
                // A failed save may have left the optimistic plugin toggle
                // ahead of global.yaml; resync from Core's authoritative list.
                self.request_plugin_list();
            }
            Pending::GlobalCreate { .. } => {
                self.settings_save_in_flight = false;
                self.settings_ui.save_status = settings::SaveStatus::Error;
                self.settings_ui.save_error = Some(message.to_string());
                if code == "already_exists" {
                    self.settings_ui.desired_content = None;
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                }
                self.notice_info(t("notices.global_builtin_readonly"), cx);
                self.request_plugin_list();
            }
            Pending::ResetDefaultsFetch { .. } => {
                self.settings_save_in_flight = false;
                self.settings_ui.save_status = settings::SaveStatus::Error;
                self.notice_error(
                    t_args("settings.general.reset_failed", &[("message", message.to_string())]),
                    cx,
                );
            }
            Pending::ResetDefaultsSave { attempt, created } => {
                if code == "builtin_read_only" && !created {
                    let template = crate::workspace_config::default_global_template();
                    let rid = self.ipc.profile_create("global", &template);
                    self.track(
                        rid,
                        Pending::ResetDefaultsSave {
                            attempt,
                            created: true,
                        },
                    );
                    return;
                }
                if code == "revision_conflict" && attempt < 2 {
                    // Re-read the latest revision and retry the reset once.
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::ResetDefaultsFetch { attempt: attempt + 1 });
                    return;
                }
                self.settings_save_in_flight = false;
                self.settings_ui.save_status = settings::SaveStatus::Error;
                self.notice_error(
                    t_args("settings.general.reset_failed", &[("message", message.to_string())]),
                    cx,
                );
            }
            Pending::SessionOpen { profile_id, placeholder_id } => {
                // GUI opens of SSH/Serial/Telnet retain a real Core `Failed`
                // session on initial connect failure (Returned in
                // `details.session`): convert the placeholder tab in place so
                // any-key / status bar / context menu use session.reconnect.
                let retained = details
                    .and_then(|d| d.get("session"))
                    .and_then(|v| serde_json::from_value::<SessionInfo>(v.clone()).ok())
                    .filter(|info| {
                        info.state == SessionState::Failed
                            && Self::connection_type_supports_reconnect(info.connection_type)
                    });
                let target_id = if let Some(info) = retained {
                    let info_id = info.id.clone();
                    if !self.adopt_retained_failed_session(
                        &placeholder_id,
                        info,
                        code,
                        message,
                        cx,
                    ) {
                        // Placeholder closed while the request was in flight:
                        // the helper closed the retained Core session.
                        return;
                    }
                    info_id
                } else {
                    placeholder_id.clone()
                };
                // The password dialog is waiting on this attempt: keep it open
                // with a short error (never echo the password).
                let mut auth_retry = false;
                let mut close_dialog = false;
                if let Some(dialog) = self.password_dialog.as_mut() {
                    if dialog.profile_id == profile_id && dialog.busy {
                        dialog.placeholder_id = target_id.clone();
                        if code == "ssh_secret_error" || code == "ssh_auth_failed" {
                            dialog.busy = false;
                            dialog.error = Some(if code == "ssh_auth_failed" {
                                t("connection.password_wrong")
                            } else {
                                t("connection.password_required")
                            });
                            dialog.password.clear();
                            auth_retry = true;
                        } else {
                            close_dialog = true;
                        }
                    }
                }
                if close_dialog {
                    self.password_dialog = None;
                    self.password_clear_pending = true;
                    self.fail_pending_or_retained_session(
                        &target_id,
                        &profile_id,
                        Some(code),
                        message,
                        cx,
                    );
                    cx.notify();
                    return;
                }
                if auth_retry {
                    self.password_clear_pending = true;
                    self.pending_focus = Some(FocusTarget::Password);
                    // Keep the placeholder tab in its connecting state while the
                    // password prompt is open; retained Failed sessions already
                    // provide the reconnectable Failed state.
                    let pending_tab = self
                        .sessions
                        .get(&target_id)
                        .is_some_and(|session| session.pending_open);
                    if pending_tab {
                        if let Some(session) = self.sessions.get_mut(&target_id) {
                            session.info.state = SessionState::Starting;
                            session.last_error = None;
                        }
                        if let Some(tab) = self
                            .tab_bar
                            .tabs
                            .iter_mut()
                            .find(|tab| tab.session_id == target_id)
                        {
                            tab.state = SessionState::Starting;
                        }
                    }
                    cx.notify();
                    return;
                }
                if code == "ssh_secret_error" || code == "ssh_auth_failed" {
                    // Fetch the Profile document so the prompt only appears when
                    // this connection actually uses `password_secret`.
                    if self.password_dialog.is_none()
                        && matches!(self.connection, ConnectionStatus::Online { .. })
                    {
                        let rid = self.ipc.profile_read(&profile_id);
                        self.track(
                            rid,
                            Pending::AuthPromptFetch {
                                profile_id,
                                placeholder_id: target_id,
                                code: code.to_string(),
                                message: message.to_string(),
                            },
                        );
                        cx.notify();
                        return;
                    }
                }
                self.fail_pending_or_retained_session(
                    &target_id,
                    &profile_id,
                    Some(code),
                    message,
                    cx,
                );
            }
            Pending::ProfileCreate {
                profile_id,
                attempt,
                draft,
            } => {
                if code == "already_exists" && attempt < 20 {
                    let mut existing: HashSet<String> = self
                        .profile_summaries
                        .iter()
                        .map(|summary| summary.id.clone())
                        .collect();
                    existing.insert(profile_id);
                    let base_id = quick_connect::ProfileDraft::base_id(&draft);
                    let next_id =
                        quick_connect::next_suffixed_id(&base_id, &existing, attempt + 1);
                    let content = quick_connect::ProfileDraft::yaml_for_id(&draft, &next_id);
                    let rid = self.ipc.profile_create(&next_id, &content);
                    self.track(
                        rid,
                        Pending::ProfileCreate {
                            profile_id: next_id,
                            attempt: attempt + 1,
                            draft,
                        },
                    );
                } else {
                    self.notice_error(
                        t_args("quick.create_failed", &[("message", message.to_string())]),
                        cx,
                    );
                    self.pending_focus = Some(FocusTarget::Terminal);
                }
            }
            Pending::AuthPromptFetch {
                profile_id,
                placeholder_id,
                code,
                message: session_message,
            } => {
                self.fail_pending_or_retained_session(
                    &placeholder_id,
                    &profile_id,
                    Some(&code),
                    &session_message,
                    cx,
                );
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
            }
            Pending::SerialBaudFetch { profile_id } => {
                let _ = profile_id;
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
                self.pending_focus = Some(FocusTarget::Terminal);
            }
            Pending::SerialBaudChangeFetch { .. } => {
                self.notice_error(
                    t_args("notices.profile_read_failed", &[("message", message.to_string())]),
                    cx,
                );
                self.pending_focus = Some(FocusTarget::Terminal);
            }
            Pending::SerialBaudSave { .. } => {
                self.notice_error(
                    t_args(
                        "notices.save_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
                self.pending_focus = Some(FocusTarget::Terminal);
            }
            Pending::SerialBaudCreate {
                session_id,
                profile_id,
                attempt,
                draft,
                baud_rate,
            } => {
                if code == "already_exists" && attempt < 20 {
                    let mut existing: HashSet<String> = self
                        .profile_summaries
                        .iter()
                        .map(|summary| summary.id.clone())
                        .collect();
                    existing.insert(profile_id);
                    let base_id = quick_connect::ProfileDraft::base_id(&draft);
                    let next_id =
                        quick_connect::next_suffixed_id(&base_id, &existing, attempt + 1);
                    let content = quick_connect::ProfileDraft::yaml_for_id(&draft, &next_id);
                    let rid = self.ipc.profile_create(&next_id, &content);
                    self.track(
                        rid,
                        Pending::SerialBaudCreate {
                            session_id,
                            profile_id: next_id,
                            attempt: attempt + 1,
                            draft,
                            baud_rate,
                        },
                    );
                } else {
                    self.notice_error(
                        t_args("quick.create_failed", &[("message", message.to_string())]),
                        cx,
                    );
                    self.pending_focus = Some(FocusTarget::Terminal);
                }
            }
            Pending::SerialReconnectFetch { session_id, .. } => {
                // Refreshing the Profile failed: fall back to the in-place
                // reconnect so the action still targets the existing session.
                let rid = self.ipc.session_reconnect(&session_id);
                self.track(
                    rid,
                    Pending::SessionReconnect {
                        session_id,
                    },
                );
            }
            Pending::SessionSnapshot { session_id } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.snapshot_in_flight = false;
                }
            }
            Pending::SessionHistory { session_id } => {
                // Older Core without `session.history`: stop retrying; local
                // scrollback just stays empty.
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.history_in_flight = false;
                    session.history_loaded = true;
                }
                if self.active_session_id().as_deref() == Some(session_id.as_str()) {
                    self.refresh_term_search_keep_query();
                }
            }
            Pending::SessionReconnect { session_id } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.reconnect_requested = false;
                }
                if let Some(dialog) = self.password_dialog.as_mut() {
                    if dialog.placeholder_id == session_id && dialog.busy {
                        dialog.busy = false;
                        dialog.error = Some(message.to_string());
                    }
                }
                self.notice_error(
                    t_args(
                        "notices.reconnect_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            Pending::SessionRename { .. } => {
                if let Some(dialog) = self.tab_rename.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(t_args(
                        "topbar.rename_tab_failed",
                        &[("message", message.to_string())],
                    ));
                }
                cx.notify();
            }
            Pending::SessionLogging { .. } => {
                self.notice_error(
                    t_args(
                        "notices.logging_failed_code",
                        &[("code", code.to_string()), ("message", message.to_string())],
                    ),
                    cx,
                );
            }
            Pending::SessionStats { .. } => {
                self.stats_in_flight = false;
            }
            Pending::TriggersRead => {
                self.notice_error(
                    t_args(
                        "notices.read_profile_for_triggers_failed",
                        &[
                            (
                                "config",
                                crate::triggers::TRIGGERS_PROFILE_ID.to_string(),
                            ),
                            ("message", message.to_string()),
                        ],
                    ),
                    cx,
                );
            }
            Pending::TriggersSave { actions, .. } => {
                if code == "builtin_read_only" || code == "not_found" {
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
                self.fail_triggers_actions(all, message, cx);
                self.request_triggers_profile();
            }
            Pending::TriggersCreate { actions, .. } => {
                self.triggers_save_in_flight = false;
                let mut all = actions;
                all.extend(self.triggers_save_queue.drain(..));
                let _ = self.triggers_store.revert_to_persisted();
                self.on_triggers_profile_changed(cx);
                self.fail_triggers_actions(all, message, cx);
                self.request_triggers_profile();
            }
            Pending::QuickCommandsRead => {
                self.notice_error(
                    t_args(
                        "notices.read_profile_for_quick_failed",
                        &[
                            (
                                "config",
                                crate::quick_commands::QUICK_COMMANDS_PROFILE_ID.to_string(),
                            ),
                            ("message", message.to_string()),
                        ],
                    ),
                    cx,
                );
            }
            Pending::QuickCommandsSave { actions, .. } => {
                if code == "builtin_read_only" || code == "not_found" {
                    // Built-in quick-commands Profile is read-only (or there is
                    // no user file yet): materialise the local Profile via
                    // `profile.create`, preserving queued mutations in order.
                    self.quick_commands_save_in_flight = false;
                    let mut all = actions;
                    all.extend(self.quick_commands_save_queue.drain(..));
                    self.quick_commands_save_queue = all;
                    self.start_quick_commands_create(cx);
                    return;
                }
                self.quick_commands_save_in_flight = false;
                let mut all = actions;
                all.extend(self.quick_commands_save_queue.drain(..));
                let _ = self.quick_commands_store.revert_to_persisted();
                self.on_quick_commands_profile_changed(cx);
                self.fail_quick_commands_actions(all, message, cx);
                self.request_quick_commands_profile();
            }
            Pending::QuickCommandsCreate { actions, .. } => {
                self.quick_commands_save_in_flight = false;
                let mut all = actions;
                all.extend(self.quick_commands_save_queue.drain(..));
                let _ = self.quick_commands_store.revert_to_persisted();
                self.on_quick_commands_profile_changed(cx);
                self.fail_quick_commands_actions(all, message, cx);
                self.request_quick_commands_profile();
            }
            Pending::QuickCommandFetch { profile_id, .. } => {
                let msg = t_args(
                    "notices.read_profile_for_quick_failed",
                    &[("config", profile_id.clone()), ("message", message.to_string())],
                );
                if let Some(dialog) = self.quick_dialog.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(msg.clone());
                } else {
                    self.notice_error(msg, cx);
                }
            }
            Pending::QuickCommandSave { .. } => {
                let msg = t_args("notices.save_quick_failed", &[("message", message.to_string())]);
                if let Some(dialog) = self.quick_dialog.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(msg.clone());
                } else {
                    self.notice_error(msg, cx);
                }
            }
            Pending::ConnectionsEditFetch { .. } | Pending::ConnectionsDuplicateFetch { .. } => {
                self.on_connections_fetch_error(false, code, message, cx);
            }
            Pending::ConnectionsGroupMoveFetch { .. } | Pending::ConnectionsGroupMoveSave { .. } => {
                self.notice_error(format!("{code}: {message}"), cx);
            }
            Pending::ConnectionsCreate { .. } => {
                self.on_connections_ui_save_error(code, message, cx);
            }
            Pending::ConnectionsSave { .. } => {
                self.on_connections_ui_save_error(code, message, cx);
            }
            Pending::ConnectionsDelete { .. } => {
                self.on_connections_ui_delete_error(code, message, cx);
            }
            Pending::ConnectionsValidate { .. } => {}
            Pending::ThemeImportConflictFetch { .. } | Pending::ThemeImportSave { .. } => {
                self.on_theme_import_error(pending, code, message, cx);
            }
            _ => {
                self.notice_error(format!("{code}: {message}"), cx);
            }
        }
    }
}
