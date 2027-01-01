//! Session lifecycle, tabs, snapshots/deltas, stats and data-plane attach.

use super::super::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext, Context, Window,
};
use rabby_protocol::{
    ConnectionType, SessionInfo, SessionState, TerminalDelta,
};
use rabby_terminal_render::TerminalGrid;
use rabby_ui_kit::TabItem;

use crate::external_open;
use crate::frame_pipeline::{
    flush_delay, delta_flush_requires_repaint, FRAME_FLUSH_INTERVAL,
};
use crate::i18n::{t, t_args};
use crate::ipc_client::ConnectionStatus;


impl GuiApp {
    /// Effective scrollback line capacity for a session opened under
    /// `profile_id`: explicit Profile `terminal.scrollback_lines` wins over the
    /// global `terminal.scrollback_lines` value (same resolution as Core).
    pub(crate) fn session_scrollback_lines(&self, profile_id: &str) -> usize {
        let profile_override = self
            .profile_meta
            .get(profile_id)
            .and_then(|meta| meta.scrollback_lines);
        rabby_profile::effective_scrollback_lines(Some(self.terminal_ui.scrollback_lines), profile_override)
    }

    fn new_session_grid(&self, profile_id: &str, cols: u16, rows: u16) -> (TerminalGrid, usize) {
        let scrollback_lines = self.session_scrollback_lines(profile_id);
        let mut grid = TerminalGrid::new(cols, rows);
        grid.set_max_history(scrollback_lines);
        (grid, scrollback_lines)
    }
}

impl GuiApp {
    pub(crate) fn open_session_for_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        self.open_session_for_profile_inner(profile_id, true, cx);
    }

    pub(crate) fn profile_connection_type(&self, profile_id: &str) -> ConnectionType {
        let kind = self
            .profile_meta
            .get(profile_id)
            .and_then(|m| m.connection_type.as_deref())
            .or_else(|| {
                self.connection_info
                    .get(profile_id)
                    .and_then(|c| c.kind)
                    .map(|k| k.as_str())
            });
        match kind {
            Some("ssh") => ConnectionType::Ssh,
            Some("wsl") => ConnectionType::Wsl,
            Some("serial") => ConnectionType::Serial,
            Some("telnet") => ConnectionType::Telnet,
            _ => ConnectionType::Local,
        }
    }

    /// Create a new session tab immediately so connecting/errors happen inside
    /// their own tab (Tabby-style) instead of blocking or failing silently.
    pub(crate) fn create_pending_session_tab(&mut self, profile_id: &str) -> String {
        self.next_pending_session_id = self.next_pending_session_id.wrapping_add(1);
        let placeholder_id = format!("pending-{}", self.next_pending_session_id);
        let name = self.profile_display_name(profile_id);
        let connection_type = self.profile_connection_type(profile_id);
        let info = SessionInfo {
            id: placeholder_id.clone(),
            profile_id: profile_id.to_string(),
            state: SessionState::Starting,
            connection_type,
            profile_revision: 0,
            recording: false,
            display_name: name.clone(),
            alias: None,
        };
        let (grid, scrollback_lines) = self.new_session_grid(profile_id, 80, 24);
        let view = SessionView {
            info: info.clone(),
            name: name.clone(),
            grid,
            has_snapshot: false,
            subscribed: false,
            snapshot_in_flight: false,
            history_loaded: false,
            history_in_flight: false,
            history_dirty: false,
            pending_history: None,
            core_history_len: 0, pending_scroll_offset: None,
            history_truncated: false, history_requested_at: None,
            scrollback_lines,
            sent_size: None,
            selection: None,
            selecting: false,
            last_error: None, connect_log: Vec::new(),
            bottom_bar_visible: false,
            sftp_unsupported: false,
            connect_progress: None,
            reconnect_requested: false,
            cleared_on_connect: false,
            session_end_handled: false,
            pending_open: true,
            serial_transport: self
                .profile_meta
                .get(profile_id)
                .and_then(|meta| meta.serial_transport.clone()),
            shape_cache: Rc::new(RefCell::new(
                crate::terminal_element::TerminalShapeCache::default(),
            )),
            shape_generation: 0,
        };
        self.sessions.insert(placeholder_id.clone(), view);
        self.tab_bar.tabs.push(TabItem::new(
            placeholder_id.clone(),
            name,
            SessionState::Starting,
            connection_type,
        ));
        self.tab_bar.active_index = Some(self.tab_bar.tabs.len().saturating_sub(1));
        self.overflow_open = false;
        placeholder_id
    }

    pub(crate) fn open_session_for_profile_inner(
        &mut self,
        profile_id: &str,
        _announce: bool,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.failed_open = Some((profile_id.to_string(), t("notices.daemon_offline_open")));
            self.notice_error(t("notices.daemon_offline_open"), cx);
            cx.notify();
            return;
        }
        // Repeated clicks while the same connection attempt is in flight just
        // focus its existing placeholder tab instead of queueing another open.
        if let Some(existing) = self.sessions.iter().find_map(|(id, session)| {
            (session.pending_open
                && session.info.profile_id == profile_id
                && matches!(session.info.state, SessionState::Starting))
            .then(|| id.clone())
        }) {
            if let Some(index) = self
                .tab_bar
                .tabs
                .iter()
                .position(|tab| tab.session_id == existing)
            {
                self.tab_bar.active_index = Some(index);
            }
            self.overflow_open = false;
            self.profile_picker_open = false;
            self.settings_ui.hide();
            self.settings_ui.dropdown = None;
            self.settings_ui.hotkey_capture = None;
            self.term_menu = None;
            cx.notify();
            return;
        }
        self.failed_open = None;
        let placeholder_id = self.create_pending_session_tab(profile_id);
        // Opening a connection always switches to the new session tab first.
        self.settings_ui.hide();
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.profile_picker_open = false;
        self.term_menu = None;
        self.bottom_menu_open = false;
        self.pending_focus = Some(FocusTarget::Terminal);
        let rid = self.ipc.session_open(profile_id);
        self.track(
            rid,
            Pending::SessionOpen {
                profile_id: profile_id.to_string(),
                placeholder_id,
            },
        );
        self.refresh_theme(cx);
        cx.notify();
    }

    /// Retry a failed placeholder tab in place (keeps the same tab).
    pub(crate) fn retry_pending_session(&mut self, placeholder_id: &str, cx: &mut Context<Self>) {
        let Some(profile_id) = self
            .sessions
            .get(placeholder_id)
            .filter(|s| s.pending_open)
            .map(|s| s.info.profile_id.clone())
        else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_open"), cx);
            return;
        }
        if self.pending.values().any(|pending| {
            matches!(pending, Pending::SessionOpen { placeholder_id: id, .. } if id == placeholder_id)
        }) {
            return;
        }
        if let Some(session) = self.sessions.get_mut(placeholder_id) {
            session.info.state = SessionState::Starting;
            session.last_error = None;
            session.subscribed = false;
            session.snapshot_in_flight = false;
        }
        if let Some(tab) = self
            .tab_bar
            .tabs
            .iter_mut()
            .find(|tab| tab.session_id == placeholder_id)
        {
            tab.state = SessionState::Starting;
        }
        self.failed_open = None;
        let rid = self.ipc.session_open(&profile_id);
        self.track(
            rid,
            Pending::SessionOpen {
                profile_id,
                placeholder_id: placeholder_id.to_string(),
            },
        );
        self.refresh_theme(cx);
        cx.notify();
    }

    pub(crate) fn mark_pending_session_failed(&mut self, placeholder_id: &str, message: &str) -> bool {
        let Some(session) = self.sessions.get_mut(placeholder_id) else {
            return false;
        };
        if !session.pending_open {
            return false;
        }
        session.info.state = SessionState::Failed;
        session.last_error = Some(message.to_string());
        session.subscribed = false;
        session.snapshot_in_flight = false;
        if let Some(tab) = self
            .tab_bar
            .tabs
            .iter_mut()
            .find(|tab| tab.session_id == placeholder_id)
        {
            tab.state = SessionState::Failed;
        }
        if self.stats_session.as_deref() == Some(placeholder_id) {
            self.stats_session = None;
            self.stats_last_poll = None;
            self.stats_in_flight = false;
        }
        true
    }

    /// Mark a placeholder tab as failed and show the error inside that tab.
    pub(crate) fn fail_pending_session(
        &mut self,
        placeholder_id: &str,
        profile_id: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if !placeholder_id.is_empty() {
            if let Some(session) = self.sessions.get_mut(placeholder_id) {
                if session.pending_open {
                    session.info.state = SessionState::Failed;
                    session.last_error = Some(message.to_string());
                    session.subscribed = false;
                    session.snapshot_in_flight = false;
                    if let Some(tab) = self
                        .tab_bar
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.session_id == placeholder_id)
                    {
                        tab.state = SessionState::Failed;
                    }
                    if self.stats_session.as_deref() == Some(placeholder_id) {
                        self.stats_session = None;
                        self.stats_last_poll = None;
                        self.stats_in_flight = false;
                    }
                    self.failed_open = None;
                    self.sync_open_profiles(cx);
                    cx.notify();
                    return;
                }
            }
        }
        self.failed_open = Some((profile_id.to_string(), message.to_string()));
        let name = self.profile_display_name(profile_id);
        self.notice_error(
            t_args(
                "notices.open_profile_failed",
                &[("name", name), ("message", message.to_string())],
            ),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn finish_pending_session(
        &mut self,
        placeholder_id: &str,
        info: SessionInfo,
        cx: &mut Context<Self>,
    ) {
        if placeholder_id.is_empty() {
            self.absorb_session(info, true, cx);
            return;
        }
        let had_placeholder = self
            .sessions
            .get(placeholder_id)
            .is_some_and(|session| session.pending_open);
        if !had_placeholder {
            // The user closed the placeholder tab while the request was in
            // flight: discard the newly connected Core session quietly.
            if matches!(self.connection, ConnectionStatus::Online { .. }) {
                let rid = self.ipc.session_close(&info.id);
                self.track(rid, Pending::Ignore);
            }
            return;
        }
        self.sessions.remove(placeholder_id);
        let name = self.session_display_name(&info);
        if let Some(tab) = self
            .tab_bar
            .tabs
            .iter_mut()
            .find(|tab| tab.session_id == placeholder_id)
        {
            tab.session_id = info.id.clone();
            tab.name = name;
            tab.state = info.state.clone();
            tab.connection_type = info.connection_type;
        }
        if self.stats_session.as_deref() == Some(placeholder_id) {
            self.stats_session = Some(info.id.clone());
            self.stats_last_poll = None;
            self.stats_in_flight = false;
        }
        self.absorb_session(info, true, cx);
    }

    /// Shell integration: open a local terminal in `directory` via Core (Core
    /// picks the local shell profile and falls back from non-local defaults).
    pub(crate) fn open_terminal_in_directory(
        &mut self,
        directory: String,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.pending_open_directories.push_back(directory);
            return;
        }
        self.failed_open = None;
        self.pending_focus = Some(FocusTarget::Terminal);
        let rid = self.ipc.session_open_directory(&directory);
        self.track(rid, Pending::SessionOpenDirectory { directory });
        cx.notify();
    }

    pub(crate) fn on_open_directory_request(&mut self, directory: String, cx: &mut Context<Self>) {
        if let Some(hwnd) = self.main_hwnd {
            crate::tray::show_window(hwnd);
        }
        if let Some(handle) = self.window_handle {
            let _ = cx.update_window(handle, |_, window, _| window.activate_window());
        }
        self.open_terminal_in_directory(directory, cx);
    }

    /// Toggle Windows Explorer Shell integration (per-user registry entries).
    pub(crate) fn set_shell_integration(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let result = if enabled {
            crate::shell_integration::install()
        } else {
            crate::shell_integration::uninstall()
        };
        self.shell_integration_installed = crate::shell_integration::is_installed();
        if let Err(err) = result {
            self.notice_error(
                t_args("notices.shell_integration_failed", &[("message", err)]),
                cx,
            );
        }
        cx.notify();
    }

    /// Toggle Windows launch-at-startup (HKCU Run). Registry is authoritative:
    /// re-read after the write so a failure cannot leave a stale UI switch.
    pub(crate) fn set_autostart(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !crate::shell_integration::autostart_is_supported() {
            self.autostart_enabled = false;
            cx.notify();
            return;
        }
        let result = if enabled {
            crate::shell_integration::autostart_enable()
        } else {
            crate::shell_integration::autostart_disable()
        };
        self.autostart_enabled = crate::shell_integration::autostart_is_installed();
        if let Err(err) = result {
            self.notice_error(
                t_args("notices.autostart_failed", &[("message", err)]),
                cx,
            );
        }
        cx.notify();
    }

    pub(crate) fn open_profiles_folder(&mut self, cx: &mut Context<Self>) {
        let dir = rabby_paths::profiles_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err.to_string())]),
                cx,
            );
            return;
        }
        if let Err(err) = external_open::open_folder(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err)]),
                cx,
            );
        }
    }

    pub(crate) fn set_default_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let already = self.settings.layout.default_profile.as_deref() == Some(profile_id);
        self.settings.layout.default_profile = Some(profile_id.to_string());
        self.mark_settings_dirty();
        self.save_settings_now(cx);
        let name = self.profile_display_name(profile_id);
        if already {
            self.notice_info(
                t_args("notices.default_terminal_named", &[("name", name)]),
                cx,
            );
        } else {
            self.notice_success(
                t_args("notices.set_default_terminal_named", &[("name", name)]),
                cx,
            );
        }
    }

    // ------------------------------------------------------------------
    // Tabs / sessions
    // ------------------------------------------------------------------

    pub(crate) fn active_session_id(&self) -> Option<String> {
        self.tab_bar.active_tab().map(|tab| tab.session_id.clone())
    }

    pub(crate) fn active_profile_id(&self) -> Option<String> {
        self.active_session_id().and_then(|id| {
            self.sessions.get(&id).map(|session| session.info.profile_id.clone())
        })
    }

    /// Tell Core which session the GUI has focused so CLI/MCP calls using
    /// `target: active` (or no session id) follow the visible tab.
    pub(crate) fn sync_core_focus(&mut self) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        if let Some(active_id) = self.active_session_id() {
            if self
                .sessions
                .get(&active_id)
                .is_some_and(|session| session.pending_open)
            {
                return;
            }
            let rid = self.ipc.session_focus(&active_id);
            self.track(rid, Pending::Ignore);
        }
    }

    pub(crate) fn ensure_stats_timer(&mut self, cx: &mut Context<Self>) {
        if self.stats_timer_started {
            return;
        }
        self.stats_timer_started = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(900))
                    .await;
                let alive = this
                    .update(cx, |app, _cx| {
                        // Notify is driven by the SessionStats response only
                        // when the displayed values actually change (PERF-05).
                        app.poll_active_session_stats();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// Poll the active session's I/O/control counters about once per second
    /// so the status bar can show up/down rates and cumulative/OOB stats.
    pub(crate) fn poll_active_session_stats(&mut self) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if self
            .sessions
            .get(&session_id)
            .is_some_and(|session| session.pending_open)
        {
            return;
        }
        if self.stats_session.as_deref() != Some(session_id.as_str()) {
            self.stats_session = Some(session_id.clone());
            self.stats_last_poll = None;
            self.stats_in_flight = false;
        }
        if self.stats_in_flight
            || !matches!(self.connection, ConnectionStatus::Online { .. })
            || !self.sessions.contains_key(&session_id)
        {
            return;
        }
        let now = Instant::now();
        if self
            .stats_last_poll
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(800))
        {
            return;
        }
        self.stats_last_poll = Some(now);
        self.stats_in_flight = true;
        let rid = self.ipc.session_stats(&session_id);
        self.track(rid, Pending::SessionStats { session_id });
    }

    /// Reopen the current tab's profile after a serial baud-rate change.
    ///
    /// Core binds Serial adapter parameters (`SerialSpawnSpec`) when opening
    /// the session and captures them in the reconnect factory, so a same-id
    /// `session.reconnect` would keep the old baud rate. Close the old Core
    /// session and open a fresh one in the same tab slot (tab order and active
    /// tab state preserved); the new adapter uses the updated Profile.
    pub(crate) fn restart_session_with_profile(
        &mut self,
        old_session_id: &str,
        profile_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(old) = self.sessions.remove(old_session_id) else {
            return;
        };
        let old_index = self
            .tab_bar
            .tabs
            .iter()
            .position(|tab| tab.session_id == old_session_id);
        let active_before = self.active_session_id();
        let old_was_active = active_before.as_deref() == Some(old_session_id);
        self.tab_bar.close(old_session_id);
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.session_close(old_session_id);
            self.track(rid, Pending::Ignore);
        }
        let placeholder_id = self.create_pending_session_tab(profile_id);
        if let Some(view) = self.sessions.get_mut(&placeholder_id) {
            view.bottom_bar_visible = old.bottom_bar_visible;
        }
        // The old session is being replaced: drop its persisted dock state so
        // the fresh session id does not inherit another session's state.
        self.forget_session_ui_state(old_session_id, cx);
        if let Some(index) = old_index {
            self.tab_bar.reorder(&placeholder_id, index);
        }
        if old_was_active {
            self.tab_bar.activate(&placeholder_id);
        } else if let Some(active_id) = active_before {
            self.tab_bar.activate(&active_id);
        }
        self.failed_open = None;
        self.pending_focus = Some(FocusTarget::Terminal);
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.session_open(profile_id);
            self.track(
                rid,
                Pending::SessionOpen {
                    profile_id: profile_id.to_string(),
                    placeholder_id,
                },
            );
        }
        self.stats_session = None;
        self.stats_last_poll = None;
        self.stats_in_flight = false;
        self.refresh_theme(cx);
        cx.notify();
    }

    /// Request reconnect (Tabby: disconnect old transport first even while
    /// connected, then rebuild). Serial refreshes Profile first; same session id/tab.
    pub(crate) fn reconnect_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_reconnect"), cx);
            return;
        }
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        if session.pending_open {
            self.retry_pending_session(session_id, cx);
            return;
        }
        // Tabby parity: local terminals (pwsh/cmd/shell) and WSL have no
        // reconnect entry in the GUI; SSH/Serial/Telnet do.
        if !Self::connection_type_supports_reconnect(session.info.connection_type) {
            return;
        }
        // Ignore repeated triggers (key presses / button clicks) while a
        // reconnect attempt is already pending or in progress.
        if session.reconnect_requested || matches!(session.info.state, SessionState::Reconnecting) {
            return;
        }
        if session.info.connection_type == ConnectionType::Serial {
            let profile_id = session.info.profile_id.clone();
            if let Some(session) = self.sessions.get_mut(session_id) {
                session.reconnect_requested = true;
            }
            let rid = self.ipc.profile_read(&profile_id);
            self.track(
                rid,
                Pending::SerialReconnectFetch {
                    session_id: session_id.to_string(),
                    profile_id,
                },
            );
            cx.notify();
            return;
        }
        self.request_in_place_reconnect(session_id, cx);
    }

    /// Send `session.reconnect` without refreshing Profile (Core disconnects
    /// old transport then reconnects; same session id/tab/history).
    pub(crate) fn request_in_place_reconnect(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_reconnect"), cx);
            return;
        }
        if let Some(session) = self.sessions.get_mut(session_id) {
            if !Self::connection_type_supports_reconnect(session.info.connection_type)
                || session.reconnect_requested
                || matches!(session.info.state, SessionState::Reconnecting)
            {
                return;
            }
            session.reconnect_requested = true;
        }
        let rid = self.ipc.session_reconnect(session_id);
        self.track(rid, Pending::SessionReconnect { session_id: session_id.to_string() });
        cx.notify();
    }

    /// Toggle live session-log recording for a session through Core's native
    /// `session.logging` RPC (executed by Core with the GUI connection's fixed
    /// `source=gui`; the GUI never writes log files directly).
    pub(crate) fn toggle_session_logging(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_logging"), cx);
            cx.notify();
            return;
        }
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        if session.pending_open {
            return;
        }
        let next = !session.info.recording;
        let rid = self.ipc.session_logging(session_id, Some(next));
        self.track(
            rid,
            Pending::LoggingToggle {
                session_id: session_id.to_string(),
            },
        );
        cx.notify();
    }

    /// Apply a `SessionInfo` update (reconnect/rename) to local view + tab.
    pub(crate) fn apply_session_update(&mut self, session: SessionInfo, cx: &mut Context<Self>) {
        let id = session.id.clone();
        let name = self.session_display_name(&session);
        if let Some(view) = self.sessions.get_mut(&id) {
            view.info = session.clone();
            view.name = name.clone();
            view.reconnect_requested = false;
            if !matches!(session.state, SessionState::Failed) {
                view.last_error = None;
            }
            // Keep live Reconnecting progress (events may race ahead of reply).
            if matches!(session.state, SessionState::Connected | SessionState::Disconnected | SessionState::Closed) {
                view.connect_progress = None;
            }
        }
        self.tab_bar.set_state(&id, session.state.clone());
        self.set_tab_name(&id, &name);
        if self.tab_rename.as_ref().is_some_and(|dialog| dialog.session_id == id) {
            // Keep an open rename dialog in sync with the latest alias/name.
            if let Some(dialog) = self.tab_rename.as_mut() {
                dialog.current_name = name;
            }
        }
        self.refresh_theme(cx);
    }



    pub(crate) fn profile_display_name(&self, profile_id: &str) -> String {
        self.profile_summaries
            .iter()
            .find(|p| p.id == profile_id)
            .map(|p| p.name.clone())
            .or_else(|| self.profile_meta.get(profile_id).and_then(|m| m.name.clone()))
            .unwrap_or_else(|| profile_id.to_string())
    }

    pub(crate) fn on_tab_click(&mut self, session_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.profile_picker_open = false;
        self.settings_ui.hide();
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.overflow_open = false;
        self.term_menu = None;
        if self.tab_bar.activate(&session_id) {
            let mut connected_profile = None;
            if let Some((profile_id, pending_open)) = self
                .sessions
                .get(&session_id)
                .map(|session| (session.info.profile_id.clone(), session.pending_open))
            {
                self.apply_meta_for_profile(&profile_id);
                if !pending_open {
                    connected_profile = Some(profile_id);
                }
            }
            if let Some(profile_id) = connected_profile {
                self.push_recent(&profile_id);
            }
            self.refresh_term_search_keep_query();
            self.focus_terminal(window, cx);
            self.refresh_theme(cx);
            self.sync_core_focus();
            cx.notify();
        }
    }

    pub(crate) fn close_session(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pending_open = self
            .sessions
            .get(session_id)
            .is_some_and(|session| session.pending_open);
        self.sessions.remove(session_id);
        self.tab_bar.close(session_id);
        if !pending_open && matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.session_close(session_id);
            self.track(rid, Pending::SessionClose { session_id: session_id.to_string() });
        }
        if self.tab_bar.active_index.is_none() {
            self.pending_focus = Some(FocusTarget::Terminal);
        }
        self.focus_terminal(window, cx);
        self.refresh_theme(cx);
        self.sync_core_focus();
        self.sync_open_profiles(cx);
        self.forget_session_ui_state(session_id, cx);
        cx.notify();
    }

    pub(crate) fn close_active_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_session_id() {
            self.close_session(&id, window, cx);
        }
    }

    pub(crate) fn switch_surface(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let session_ids: Vec<String> = self.tab_bar.tabs.iter().map(|t| t.session_id.clone()).collect();
        if let Some(id) = session_ids.get(index) {
            if self.tab_bar.activate(id) {
                self.profile_picker_open = false;
                self.settings_ui.hide();
                self.settings_ui.dropdown = None;
                self.settings_ui.hotkey_capture = None;
                self.settings_ui.hotkey_capture_error = None;
                self.overflow_open = false;
                self.term_menu = None;
                if let Some(profile_id) = self.sessions.get(id).map(|s| s.info.profile_id.clone()) {
                    self.apply_meta_for_profile(&profile_id);
                }
                self.focus_terminal(window, cx);
                self.refresh_theme(cx);
                self.sync_core_focus();
            }
        }
        cx.notify();
    }

    pub(crate) fn absorb_session(&mut self, info: SessionInfo, activate: bool, cx: &mut Context<Self>) {
        let id = info.id.clone();
        let profile_id = info.profile_id.clone();
        let name = self.session_display_name(&info);
        if let Some(session) = self.sessions.get_mut(&id) {
            session.info = info.clone();
            session.name = name.clone();
        } else {
            let (grid, scrollback_lines) = self.new_session_grid(&profile_id, 80, 24);
            let session = SessionView {
                info: info.clone(),
                name: name.clone(),
                grid,
                has_snapshot: false,
                subscribed: false,
                snapshot_in_flight: false,
                history_loaded: false,
                history_in_flight: false,
                history_dirty: false,
                pending_history: None,
                core_history_len: 0, pending_scroll_offset: None,
                history_truncated: false, history_requested_at: None,
                scrollback_lines,
                sent_size: None,
                selection: None,
                selecting: false,
                last_error: None, connect_log: Vec::new(),
                bottom_bar_visible: false,
                sftp_unsupported: false,
                connect_progress: None,
                reconnect_requested: false,
                cleared_on_connect: false,
                session_end_handled: false,
                pending_open: false,
                serial_transport: self
                    .profile_meta
                    .get(&profile_id)
                    .and_then(|meta| meta.serial_transport.clone()),
                shape_cache: Rc::new(RefCell::new(
                    crate::terminal_element::TerminalShapeCache::default(),
                )),
                shape_generation: 0,
            };
            self.sessions.insert(id.clone(), session);
        }
        if let Some(tab) = self.tab_bar.tabs.iter_mut().find(|t| t.session_id == id) {
            tab.state = info.state.clone();
            tab.connection_type = info.connection_type;
            tab.name = name.clone();
        } else {
            let tab_name = name.clone();
            self.tab_bar.tabs.push(TabItem::new(
                id.clone(),
                tab_name,
                info.state.clone(),
                info.connection_type,
            ));
            if self.tab_bar.active_index.is_none() {
                self.tab_bar.active_index = Some(self.tab_bar.tabs.len() - 1);
            }
        }
        if activate {
            self.tab_bar.activate(&id);
            self.overflow_open = false;
        }
        self.apply_session_ui_state_for(&id);
        let need_subscribe = self.sessions.get(&id).map(|s| !s.subscribed).unwrap_or(false);
        if need_subscribe {
            let last_seq = self.sessions.get(&id).map(|s| s.grid.seq()).unwrap_or(0);
            if let Some(session) = self.sessions.get_mut(&id) {
                session.subscribed = true;
            }
            let rid = self.ipc.session_subscribe(&id, last_seq);
            self.track(rid, Pending::SessionSubscribe { session_id: id.clone() });
        }
        if activate {
            self.apply_meta_for_profile(&profile_id);
            self.push_recent(&profile_id);
            self.refresh_theme(cx);
            self.sync_core_focus();
        }
        self.sync_open_profiles(cx);
    }

    pub(crate) fn sync_sessions(&mut self, list: Vec<SessionInfo>, cx: &mut Context<Self>) {
        let listed: HashSet<String> = list.iter().map(|info| info.id.clone()).collect();
        for info in list {
            self.absorb_session(info, false, cx);
        }
        let has_pending_open = self.pending.values().any(|p| matches!(p, Pending::SessionOpen { .. }));
        if !self.sessions_synced && !has_pending_open {
            let stale: Vec<String> = self
                .sessions
                .iter()
                .filter(|(id, session)| !listed.contains(*id) && !session.pending_open)
                .map(|(id, _)| id.clone())
                .collect();
            for id in stale {
                self.sessions.remove(&id);
                self.tab_bar.close(&id);
            }
            self.sessions_synced = true;
        }
        if self.tab_bar.active_index.is_none() {
            if let Some(first) = self.tab_bar.tabs.first() {
                let id = first.session_id.clone();
                self.tab_bar.active_index = Some(0);
                if let Some(profile_id) = self.sessions.get(&id).map(|s| s.info.profile_id.clone()) {
                    self.apply_meta_for_profile(&profile_id);
                }
            }
        }
        self.refresh_theme(cx);
        self.maybe_restore_startup_sessions(cx);
    }

    pub(crate) fn apply_meta_for_profile(&mut self, profile_id: &str) {
        let active = self.active_profile_id();
        if active.as_deref().is_some_and(|active| active != profile_id) {
            return;
        }
        // Quick commands are owned by the Core-managed `quick-commands`
        // Profile; keep the per-profile cache empty so the Profile data is
        // always authoritative.
        self.quick_bar.set_chips(Vec::new());
        self.applied_chip = None;
    }

    pub(crate) fn push_recent(&mut self, profile_id: &str) {
        if profile_id == "global" {
            return;
        }
        self.recent_profiles.retain(|id| id != profile_id);
        self.recent_profiles.insert(0, profile_id.to_string());
        self.recent_profiles.truncate(50);
        self.rebuild_picker_items();
    }

    pub(crate) fn apply_delta(&mut self, delta: &TerminalDelta) {
        let outcome = self.apply_delta_inner(delta);
        if outcome == DeltaOutcome::Applied
            && self.active_session_id().as_deref() == Some(delta.session_id.as_str())
        {
            self.refresh_term_search_keep_query();
        }
        if outcome == DeltaOutcome::NeedSnapshot {
            self.request_snapshot(&delta.session_id);
        }
    }

    fn apply_delta_inner(&mut self, delta: &TerminalDelta) -> DeltaOutcome {
        let mut need_snapshot = false;
        let mut applied = false;
        let scroll_on_output = self.terminal_ui.scroll_on_output;
        if let Some(session) = self.sessions.get_mut(&delta.session_id) {
            if session.has_snapshot {
                if delta.seq <= session.grid.seq() {
                    // Stale replay from before the snapshot; ignore.
                } else if delta.seq > session.grid.seq().saturating_add(1) {
                    need_snapshot = true;
                } else if session.grid.apply_delta(delta).is_err() {
                    need_snapshot = true;
                } else {
                    // Core's authoritative retained scrollback count keeps the
                    // terminal scrollbar thumb in sync with every output frame,
                    // even while the full local history is only captured
                    // heuristically.
                    session.core_history_len = delta.history_len;
                    if delta.history_len == 0 && session.grid.history_len() > 0 { session.grid.clear_history(); }
                    if scroll_on_output {
                        session.grid.scroll_to_bottom();
                    }
                    session.history_dirty = true;
                    if let Some(pending) = session.pending_history.take() {
                        match session.grid.seq().cmp(&pending.seq) {
                            std::cmp::Ordering::Equal => {
                                super::history::apply_history_snapshot(session, pending);
                            }
                            std::cmp::Ordering::Less => {
                                session.pending_history = Some(pending);
                            }
                            std::cmp::Ordering::Greater => {
                                session.history_in_flight = false;
                                session.history_dirty = true;
                            }
                        }
                    }
                    applied = true;
                }
            }
        }
        if applied {
            self.ipc.observe_delta(&delta.session_id, delta.seq);
            DeltaOutcome::Applied
        } else if need_snapshot {
            DeltaOutcome::NeedSnapshot
        } else {
            DeltaOutcome::Skipped
        }
    }

    /// Queue an incoming delta and schedule one coalesced frame flush.
    ///
    /// Leading-edge throttle: if no flush happened within the refresh
    /// interval, apply + notify immediately (isolated echo); otherwise batch
    /// until the interval elapses so bursts still merge into one frame.
    pub(crate) fn queue_delta(&mut self, delta: TerminalDelta, cx: &mut Context<Self>) {
        self.probe.delta_recv(&delta.session_id, delta.seq);
        let schedule = self.delta_coalescer.push(delta);
        if !schedule || self.delta_flush_scheduled {
            return;
        }
        let elapsed = self
            .delta_last_flush
            .map(|at| at.elapsed())
            .unwrap_or(FRAME_FLUSH_INTERVAL);
        match flush_delay(elapsed, FRAME_FLUSH_INTERVAL) {
            None => self.flush_coalesced_deltas(cx),
            Some(delay) => {
                self.delta_flush_scheduled = true;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    this.update(cx, |app, cx| app.flush_coalesced_deltas(cx)).ok();
                })
                .detach();
            }
        }
    }

    /// Apply every delta buffered since the last frame in one pass and notify
    /// once. Search is refreshed at most once per session batch.
    pub(crate) fn flush_coalesced_deltas(&mut self, cx: &mut Context<Self>) {
        self.delta_flush_scheduled = false;
        let batches = self.delta_coalescer.drain();
        if batches.is_empty() {
            return;
        }
        self.delta_last_flush = Some(Instant::now());
        let started = Instant::now();
        let active = self.active_session_id();
        let mut active_changed = false;
        let mut non_active_state_changed = false;
        for (session_id, deltas) in batches {
            let mut needs_snapshot = false;
            let mut last_seq = 0u64;
            let was_pending = self
                .sessions
                .get(&session_id)
                .is_some_and(|session| session.pending_open);
            for delta in &deltas {
                last_seq = delta.seq;
                match self.apply_delta_inner(delta) {
                    DeltaOutcome::Applied => {
                        if active.as_deref() == Some(session_id.as_str()) {
                            active_changed = true;
                        }
                    }
                    DeltaOutcome::NeedSnapshot => {
                        needs_snapshot = true;
                        break;
                    }
                    DeltaOutcome::Skipped => {}
                }
            }
            let is_pending = self
                .sessions
                .get(&session_id)
                .is_some_and(|session| session.pending_open);
            if was_pending != is_pending {
                non_active_state_changed = true;
            }
            if needs_snapshot {
                self.request_snapshot(&session_id);
            } else if last_seq > 0 {
                self.probe.delta_applied(
                    &session_id,
                    last_seq,
                    deltas.len(),
                    started.elapsed().as_secs_f64() * 1000.0,
                );
            }
        }
        if active_changed {
            self.refresh_term_search_keep_query();
        }
        self.apply_timing
            .record_ms(started.elapsed().as_secs_f64() * 1000.0);
        // Non-active session grid updates do not affect the visible UI (tabs
        // only show name/state, updated via SessionStateChanged events); avoid
        // a full-window repaint unless the active session or its state changed.
        if delta_flush_requires_repaint(active_changed, non_active_state_changed) {
            self.probe.notify("delta_flush");
            cx.notify();
        }
    }

    /// Tell Core which session is visible; when a hidden session becomes
    /// visible again, fetch a snapshot to catch up on skipped deltas.
    pub(crate) fn sync_visible_sessions(&mut self, cx: &mut Context<Self>) {
        let desired: Vec<String> = self
            .active_session_id()
            .filter(|id| {
                self.sessions
                    .get(id)
                    .is_some_and(|session| !session.pending_open)
            })
            .into_iter()
            .collect();
        if self.visible_initialized && desired == self.visible_sessions {
            self.ensure_data_plane_attach(&desired);
            return;
        }
        let newly_visible: Vec<String> = desired
            .iter()
            .filter(|id| !self.visible_sessions.contains(id))
            .cloned()
            .collect();
        let changed = desired != self.visible_sessions;
        self.visible_sessions = desired.clone();
        self.visible_initialized = true;
        if matches!(self.connection, ConnectionStatus::Online { .. }) && changed {
            let rid = self.ipc.session_set_visible(&desired);
            self.pending.insert(rid, Pending::Ignore);
        }
        for session_id in newly_visible {
            self.request_snapshot(&session_id);
        }
        self.ensure_data_plane_attach(&desired);
        let _ = cx;
    }

    /// Opt in to the optional shared-memory data plane for visible sessions
    /// when Core advertises the capability. Failures are silent and fall back
    /// to the JSON delta stream.
    pub(crate) fn ensure_data_plane_attach(&mut self, desired: &[String]) {
        if !self.data_plane_supported {
            return;
        }
        for session_id in desired {
            if self.sessions.contains_key(session_id)
                && !self.data_plane_attached.contains(session_id)
            {
                self.data_plane_attached.insert(session_id.clone());
                let rid = self.ipc.data_plane_attach(session_id);
                self.track(
                    rid,
                    Pending::DataPlaneAttach {
                        session_id: session_id.clone(),
                    },
                );
            }
        }
    }

    pub(crate) fn request_snapshot(&mut self, session_id: &str) {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        if session.snapshot_in_flight {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        session.snapshot_in_flight = true;
        let rid = self.ipc.session_snapshot(session_id);
        self.track(rid, Pending::SessionSnapshot { session_id: session_id.to_string() });
    }

    // ------------------------------------------------------------------
    // Profile picker / favorites / menu
    // ------------------------------------------------------------------

}
