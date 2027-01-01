//! Tabby-style terminal connection stream, any-key reconnect and progress for
//! SSH / Serial / Telnet sessions (docs/12). Connection states are rendered as
//! terminal text lines (no modal/card overlay) so every attempt remains
//! readable and shares the terminal surface/status bar design language.

use super::super::*;
use gpui::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use rabby_protocol::{
    ConnectStage, ConnectionType, SessionConnectProgress, SessionInfo, SessionState,
};
use rabby_theme::MetricsKey;

use super::super::settings::SettingsPage;
use super::super::util::{rp, Palette};
use super::super::widgets::{button, ButtonOptions, ButtonVariant};
use crate::i18n::{t, t_args};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectLogTone {
    Info,
    Success,
    Warning,
    Error,
    Muted,
    Prompt,
}

#[derive(Clone)]
pub(crate) struct ConnectLogEntry {
    pub(crate) text: String,
    pub(crate) tone: ConnectLogTone,
}

impl GuiApp {
    /// Connection types that expose reconnect in the GUI (Tabby's
    /// ConnectableTerminalTab equivalents): SSH, Serial and Telnet. Local
    /// terminals (pwsh/cmd/shell) and WSL are non-connectable local sessions:
    /// they never show a reconnect button/menu item/any-key prompt.
    pub(crate) fn connection_type_supports_reconnect(connection_type: ConnectionType) -> bool {
        matches!(
            connection_type,
            ConnectionType::Ssh | ConnectionType::Serial | ConnectionType::Telnet
        )
    }

    /// Session types with an independent transport that support manual
    /// reconnect and should show the closed prompt / reconnect progress.
    pub(crate) fn session_reconnectable(session: &SessionView) -> bool {
        !session.pending_open
            && Self::connection_type_supports_reconnect(session.info.connection_type)
    }

    /// Status-bar reconnect button is busy (disabled) while a manual request is
    /// pending or a reconnect is in progress.
    pub(crate) fn reconnect_button_busy(state: &SessionState, requested: bool) -> bool {
        requested || matches!(state, SessionState::Reconnecting)
    }

    /// Status-bar reconnect button is enabled for connectable sessions while
    /// connected/disconnected/failed (Tabby reconnect also works while
    /// connected by disconnecting the old transport first); disabled while
    /// reconnecting/pending; non-connectable Local/WSL never show it.
    pub(crate) fn reconnect_button_enabled(
        connection_type: ConnectionType,
        state: &SessionState,
        requested: bool,
    ) -> bool {
        Self::connection_type_supports_reconnect(connection_type)
            && !Self::reconnect_button_busy(state, requested)
            && matches!(
                state,
                SessionState::Connected | SessionState::Disconnected | SessionState::Failed
            )
    }

    /// True while the terminal owns the keyboard and the active reconnectable
    /// session is closed/failed/reconnecting (read-only guard for other key
    /// handlers such as F2 tab rename).
    pub(crate) fn terminal_reconnect_prompt_active(
        &self,
        window: &Window,
        cx: &gpui::App,
    ) -> bool {
        // The connection stream can own either the terminal focus handle or
        // root focus (e.g. right after a failed initial open), so accept both.
        let owns_keyboard = self.terminal_focused(window, cx)
            || self
                .root_focus
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window));
        if !owns_keyboard {
            return false;
        }
        if !self.active_focus_layers().is_empty()
            || self.password_dialog.is_some()
            || self.sftp.dialog.is_some()
            || self.sftp.more_menu_open
            || self.sftp.context_menu.is_some()
            || self.sftp.input_mode != super::super::sftp::SftpInputMode::None
        {
            return false;
        }
        let Some(session) = self
            .active_session_id()
            .and_then(|id| self.sessions.get(&id))
        else {
            return false;
        };
        Self::session_reconnectable(session)
            && matches!(
                session.info.state,
                SessionState::Disconnected
                    | SessionState::Failed
                    | SessionState::Reconnecting
            )
    }

    /// Any-key reconnect when the terminal itself is focused and no input,
    /// dialog, menu, picker or settings layer owns the keyboard. Returns true
    /// when the key was consumed (either by starting reconnect or because a
    /// reconnect is already in progress/pending).
    pub(crate) fn maybe_reconnect_on_any_key(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.terminal_reconnect_prompt_active(window, cx) {
            return false;
        }
        let Some(session_id) = self.active_session_id() else {
            return false;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return false;
        };
        if !Self::session_reconnectable(session) {
            return false;
        }
        match session.info.state {
            SessionState::Disconnected | SessionState::Failed => {
                if session.reconnect_requested {
                    return true;
                }
                self.reconnect_session(&session_id, cx);
                true
            }
            // Reconnect already in progress: ignore repeated triggers and keep
            // keys away from the disconnected terminal actor.
            SessionState::Reconnecting => true,
            _ => false,
        }
    }

    /// Terminal text-input path (printable keys / IME commits): when the
    /// active reconnectable session is closed/failed, start the same reconnect
    /// flow instead of forwarding input; while reconnecting, drop the text.
    pub(crate) fn terminal_text_input_while_reconnecting(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session_id) = self.active_session_id() else {
            return false;
        };
        let Some(session) = self.sessions.get(&session_id) else {
            return false;
        };
        if !Self::session_reconnectable(session) {
            return false;
        }
        match session.info.state {
            SessionState::Disconnected | SessionState::Failed => {
                if !session.reconnect_requested {
                    self.reconnect_session(&session_id, cx);
                }
                true
            }
            SessionState::Reconnecting => true,
            _ => false,
        }
    }

    fn reconnect_target_fallback(&self, session: &SessionView) -> Option<String> {
        let meta = self.profile_meta.get(&session.info.profile_id);
        match session.info.connection_type {
            ConnectionType::Ssh => {
                let meta = meta?;
                let host = meta.host.as_deref()?;
                let port = meta.port.unwrap_or(22);
                Some(match meta.username.as_deref().filter(|u| !u.is_empty()) {
                    Some(user) => format!("{user}@{host}:{port}"),
                    None => format!("{host}:{port}"),
                })
            }
            ConnectionType::Serial => {
                let device = meta
                    .and_then(|m| m.device.clone())
                    .or_else(|| session.serial_transport.as_ref().map(|s| s.device.clone()))?;
                let baud = meta
                    .and_then(|m| m.baud_rate)
                    .or_else(|| session.serial_transport.as_ref().and_then(|s| s.baud_rate))
                    .unwrap_or(115200);
                Some(format!("{device} @ {baud}"))
            }
            ConnectionType::Telnet => {
                let meta = meta?;
                let host = meta.host.as_deref()?;
                Some(format!("{host}:{}", meta.port.unwrap_or(23)))
            }
            _ => None,
        }
    }

    fn auth_method_label(method: &str) -> String {
        match method {
            "password" => t("connect_stream.auth_password"),
            "private_key" => t("connect_stream.auth_private_key"),
            "agent" => t("connect_stream.auth_agent"),
            "keyboard-interactive" => t("connect_stream.auth_keyboard_interactive"),
            "auto" => t("connect_stream.auth_auto"),
            other if !other.is_empty() => other.to_string(),
            _ => t("connect_stream.auth_generic"),
        }
    }

    fn spawn_secret_cleanup(secret_ref: String) {
        let _ = std::thread::Builder::new()
            .name("rabby-secret-cleanup".into())
            .spawn(move || {
                let _ = rabby_secrets::SecretResolver::default().delete(&secret_ref);
            });
    }

    fn failed_progress(
        session_id: &str,
        previous: Option<&SessionConnectProgress>,
        code: &str,
        message: &str,
    ) -> SessionConnectProgress {
        SessionConnectProgress {
            session_id: session_id.to_string(),
            stage: ConnectStage::Failed,
            target: previous.and_then(|p| p.target.clone()),
            fingerprint: None,
            auth_method: None,
            key_path: None,
            attempt: None,
            message: Some(message.to_string()),
            error_code: Some(code.to_string()),
        }
    }

    /// Convert a GUI placeholder tab to the real Core `Failed` session retained
    /// by `session.open` for SSH/Serial/Telnet initial connection failures.
    /// Keeps the tab/id in place and arms the unified reconnect flow
    /// (any-key / status-bar / context menu / password prompt).
    pub(crate) fn adopt_retained_failed_session(
        &mut self,
        placeholder_id: &str,
        info: SessionInfo,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let pending_log = self
            .sessions
            .get(placeholder_id)
            .map(|session| session.connect_log.clone())
            .unwrap_or_default();
        let target_id = info.id.clone();
        let pending_name = self
            .sessions
            .get(placeholder_id)
            .map(|session| session.name.clone())
            .unwrap_or_default();
        self.finish_pending_session(placeholder_id, info, cx);
        {
            let Some(view) = self.sessions.get_mut(&target_id) else {
                return false;
            };
            view.connect_log = pending_log;
            view.pending_open = false;
            view.info.state = SessionState::Failed;
            view.last_error = Some(message.to_string());
            view.connect_progress = Some(Self::failed_progress(&target_id, None, code, message));
            view.reconnect_requested = false;
            view.cleared_on_connect = false;
            view.session_end_handled = false;
            self.tab_bar.set_state(&target_id, SessionState::Failed);
        }
        self.failed_open = None;
        if self
            .sessions
            .get(&target_id)
            .is_some_and(|view| view.connect_log.is_empty())
        {
            let name = self
                .sessions
                .get(&target_id)
                .map(|view| view.name.clone())
                .unwrap_or(pending_name);
            self.push_connect_log(
                &target_id,
                ConnectLogTone::Info,
                t_args("notices.connecting_profile", &[("name", name)]),
            );
        }
        self.pending_focus = Some(FocusTarget::Terminal);
        self.record_connect_failure(&target_id, message);
        cx.notify();
        true
    }

    /// Keep a retained Failed session (not a placeholder) in Failed state with
    /// a fresh reason/progress (password cancel, auth profile fallback, etc.).
    pub(crate) fn apply_failed_session_reason(
        &mut self,
        session_id: &str,
        code: Option<&str>,
        message: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.sessions.get_mut(session_id) else {
            return false;
        };
        if view.pending_open {
            return false;
        }
        let previous = view.connect_progress.clone();
        let error_code = code
            .map(str::to_string)
            .or_else(|| previous.as_ref().and_then(|p| p.error_code.clone()))
            .unwrap_or_default();
        view.info.state = SessionState::Failed;
        view.last_error = Some(message.to_string());
        view.connect_progress = Some(Self::failed_progress(
            session_id,
            previous.as_ref(),
            &error_code,
            message,
        ));
        view.reconnect_requested = false;
        self.tab_bar.set_state(session_id, SessionState::Failed);
        self.failed_open = None;
        if self.active_session_id().as_deref() == Some(session_id) {
            self.pending_focus = Some(FocusTarget::Terminal);
        }
        self.record_connect_failure(session_id, message);
        cx.notify();
        true
    }

    /// Failure path shared by `session.open` / auth-profile fallbacks: retained
    /// Failed sessions keep their reconnect entry; placeholders keep the
    /// existing retry card.
    pub(crate) fn fail_pending_or_retained_session(
        &mut self,
        target_id: &str,
        profile_id: &str,
        code: Option<&str>,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if !target_id.is_empty() && self.apply_failed_session_reason(target_id, code, message, cx) {
            return;
        }
        self.fail_pending_session(target_id, profile_id, message, cx);
    }

    fn password_dialog_targets(&self, session_id: &str) -> bool {
        self.password_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.placeholder_id == session_id)
    }

    fn dismiss_password_dialog_without_notice(&mut self) {
        let Some(dialog) = self.password_dialog.take() else {
            return;
        };
        if dialog.submitted && !dialog.remember {
            Self::spawn_secret_cleanup(dialog.secret_ref);
        }
        self.password_clear_pending = true;
        self.pending_focus = Some(FocusTarget::Terminal);
    }

    /// Password reconnect attempt outcome (driven by Core `failed` progress
    /// carrying a stable `error_code`): auth errors re-prompt in place; other
    /// failures close the modal and leave the Failed reconnect hint visible.
    pub(crate) fn on_password_reconnect_failed(
        &mut self,
        session_id: &str,
        code: &str,
        cx: &mut Context<Self>,
    ) {
        if !self.password_dialog_targets(session_id) {
            return;
        }
        if code == "ssh_secret_error" || code == "ssh_auth_failed" {
            if let Some(dialog) = self.password_dialog.as_mut() {
                dialog.busy = false;
                dialog.error = Some(if code == "ssh_auth_failed" {
                    t("connection.password_wrong")
                } else {
                    t("connection.password_required")
                });
                dialog.password.clear();
            }
            self.password_clear_pending = true;
            self.pending_focus = Some(FocusTarget::Password);
            cx.notify();
        } else {
            self.dismiss_password_dialog_without_notice();
            cx.notify();
        }
    }

    pub(crate) fn handle_reconnect_progress_for_password(
        &mut self,
        progress: &SessionConnectProgress,
        cx: &mut Context<Self>,
    ) {
        if progress.stage == ConnectStage::Failed {
            let code = progress.error_code.as_deref().unwrap_or("");
            self.on_password_reconnect_failed(&progress.session_id, code, cx);
        }
    }

    pub(crate) fn handle_connected_for_password(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        if self.password_dialog_targets(session_id) {
            self.dismiss_password_dialog_without_notice();
            cx.notify();
        }
    }

    pub(crate) fn handle_failed_for_password(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.password_dialog.as_ref() else {
            return;
        };
        if dialog.placeholder_id != session_id || !dialog.busy {
            return;
        }
        let Some(progress) = self
            .sessions
            .get(session_id)
            .and_then(|session| session.connect_progress.clone())
        else {
            return;
        };
        if progress.stage != ConnectStage::Failed {
            return;
        }
        let code = progress.error_code.as_deref().unwrap_or("");
        self.on_password_reconnect_failed(session_id, code, cx);
    }

    fn connect_stream_prefix(connection_type: ConnectionType) -> String {
        let kind = match connection_type {
            ConnectionType::Ssh => t("connection.kind_ssh"),
            ConnectionType::Serial => t("connection.kind_serial"),
            ConnectionType::Telnet => t("connection.kind_telnet"),
            _ => t("common.terminal"),
        };
        format!("[{kind}] ")
    }

    pub(crate) fn push_connect_log(
        &mut self,
        session_id: &str,
        tone: ConnectLogTone,
        body: impl Into<String>,
    ) {
        let body = body.into();
        let Some(session) = self.sessions.get_mut(session_id) else {
            return;
        };
        if !Self::connection_type_supports_reconnect(session.info.connection_type) {
            return;
        }
        let prefix = Self::connect_stream_prefix(session.info.connection_type);
        let text = format!("{prefix}{body}");
        if session
            .connect_log
            .last()
            .is_some_and(|entry| entry.text == text && entry.tone == tone)
        {
            return;
        }
        if session.connect_log.len() >= 200 {
            session.connect_log.remove(0);
        }
        session.connect_log.push(ConnectLogEntry { text, tone });
    }

    pub(crate) fn record_connect_failure(&mut self, session_id: &str, message: &str) {
        let last_is_error = self
            .sessions
            .get(session_id)
            .and_then(|session| session.connect_log.last())
            .is_some_and(|entry| entry.tone == ConnectLogTone::Error);
        if !last_is_error {
            self.push_connect_log(
                session_id,
                ConnectLogTone::Error,
                t("connect_stream.stage_failed"),
            );
        }
        if let Some(message) = (!message.trim().is_empty()).then_some(message.trim()) {
            self.push_connect_log(
                session_id,
                ConnectLogTone::Error,
                t_args(
                    "connect_stream.failure",
                    &[("message", message.to_string())],
                ),
            );
        }
    }

    pub(crate) fn record_connect_progress(&mut self, progress: &SessionConnectProgress) {
        let id = progress.session_id.as_str();
        if !self.sessions.contains_key(id) {
            return;
        }
        match progress.stage {
            ConnectStage::Connecting => {
                if let Some(target) = progress
                    .target
                    .as_deref()
                    .filter(|target| !target.trim().is_empty())
                {
                    self.push_connect_log(
                        id,
                        ConnectLogTone::Info,
                        t_args(
                            "connect_stream.connecting_target",
                            &[("target", target.to_string())],
                        ),
                    );
                } else {
                    self.push_connect_log(
                        id,
                        ConnectLogTone::Info,
                        t("connect_stream.stage_connecting"),
                    );
                }
            }
            ConnectStage::Handshake => self.push_connect_log(
                id,
                ConnectLogTone::Info,
                t("connect_stream.stage_handshake"),
            ),
            ConnectStage::HostKey => {
                self.push_connect_log(
                    id,
                    ConnectLogTone::Info,
                    t("connect_stream.stage_host_key"),
                );
                if let Some(fingerprint) = progress
                    .fingerprint
                    .as_deref()
                    .filter(|value| !value.trim().is_empty())
                {
                    self.push_connect_log(
                        id,
                        ConnectLogTone::Muted,
                        t_args(
                            "connect_stream.fingerprint",
                            &[("fingerprint", fingerprint.to_string())],
                        ),
                    );
                }
            }
            ConnectStage::Auth => {
                let method = Self::auth_method_label(
                    progress.auth_method.as_deref().unwrap_or(""),
                );
                self.push_connect_log(
                    id,
                    ConnectLogTone::Info,
                    t_args("connect_stream.stage_auth", &[("method", method)]),
                );
            }
            ConnectStage::AuthAttempt => {
                let method = progress.auth_method.as_deref().unwrap_or("");
                let attempt = progress.attempt.unwrap_or(1).to_string();
                let line = if method == "private_key" {
                    match progress.key_path.as_deref() {
                        Some(path) => t_args(
                            "connect_stream.auth_attempt_key",
                            &[("attempt", attempt), ("path", path.to_string())],
                        ),
                        None => t_args(
                            "connect_stream.auth_attempt_key_only",
                            &[("attempt", attempt)],
                        ),
                    }
                } else if method == "agent" {
                    match progress.key_path.as_deref() {
                        Some(name) => t_args(
                            "connect_stream.auth_attempt_agent",
                            &[("attempt", attempt), ("name", name.to_string())],
                        ),
                        None => t_args(
                            "connect_stream.auth_attempt_agent_only",
                            &[("attempt", attempt)],
                        ),
                    }
                } else {
                    t_args(
                        "connect_stream.auth_attempt_generic",
                        &[("attempt", attempt)],
                    )
                };
                self.push_connect_log(id, ConnectLogTone::Muted, line);
            }
            ConnectStage::Opening => self.push_connect_log(
                id,
                ConnectLogTone::Info,
                t("connect_stream.stage_opening"),
            ),
            ConnectStage::Connected => self.push_connect_log(
                id,
                ConnectLogTone::Success,
                t("connect_stream.stage_connected"),
            ),
            ConnectStage::Failed => {
                let message = progress.message.as_deref().unwrap_or("");
                self.record_connect_failure(id, message);
            }
        }
    }

    pub(crate) fn record_connect_state_change(
        &mut self,
        session_id: &str,
        state: &SessionState,
    ) {
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        if !Self::connection_type_supports_reconnect(session.info.connection_type) {
            return;
        }
        match state {
            SessionState::Reconnecting => {
                self.push_connect_log(
                    session_id,
                    ConnectLogTone::Info,
                    t("connect_stream.reconnecting"),
                );
            }
            SessionState::Disconnected => {
                let manual = self
                    .sessions
                    .get(session_id)
                    .is_some_and(|session| session.reconnect_requested);
                if !manual {
                    self.push_connect_log(
                        session_id,
                        ConnectLogTone::Warning,
                        t("connect_stream.disconnected"),
                    );
                }
            }
            SessionState::Failed => {
                let last_is_error = self
                    .sessions
                    .get(session_id)
                    .and_then(|session| session.connect_log.last())
                    .is_some_and(|entry| entry.tone == ConnectLogTone::Error);
                if !last_is_error {
                    self.push_connect_log(
                        session_id,
                        ConnectLogTone::Error,
                        t("connect_stream.stage_failed"),
                    );
                }
            }
            SessionState::Connected => {
                self.push_connect_log(
                    session_id,
                    ConnectLogTone::Success,
                    t("connect_stream.stage_connected"),
                );
            }
            _ => {}
        }
    }

    /// Unified terminal-area connection stream for pending / reconnecting /
    /// disconnected / failed sessions: monospace log lines rendered directly on
    /// the terminal surface (Tabby-style), replacing the old centered cards.
    pub(crate) fn render_connect_stream(
        &mut self,
        p: &Palette,
        terminal_bg: gpui::Rgba,
        session_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let session = self.sessions.get(session_id)?;
        let state = session.info.state.clone();
        let pending = session.pending_open;
        let connectable = Self::connection_type_supports_reconnect(session.info.connection_type);
        // Local/WSL terminals show a plain terminal surface while opening:
        // connection prompts/stages are only meaningful for remote transports.
        // A genuine local startup failure still renders its error line.
        let local_failed = !connectable && matches!(state, SessionState::Failed);
        let visible = if connectable {
            pending
                || matches!(
                    state,
                    SessionState::Starting
                        | SessionState::Reconnecting
                        | SessionState::Disconnected
                        | SessionState::Failed
                )
        } else {
            local_failed
        };
        if !visible {
            return None;
        }
        let name = if session.info.display_name.trim().is_empty() {
            session.name.clone()
        } else {
            session.info.display_name.clone()
        };
        let prefix = Self::connect_stream_prefix(session.info.connection_type);
        let mut lines: Vec<ConnectLogEntry> = session.connect_log.clone();
        let target = self.reconnect_target_fallback(session);
        let error_message = session
            .connect_progress
            .as_ref()
            .filter(|progress| progress.stage == ConnectStage::Failed)
            .and_then(|progress| progress.message.clone())
            .or_else(|| session.last_error.clone());
        if lines.is_empty() {
            match state {
                SessionState::Starting => {
                    let body = match target.as_deref() {
                        Some(target) => t_args(
                            "connect_stream.connecting_target",
                            &[("target", target.to_string())],
                        ),
                        None => t_args("notices.connecting_profile", &[("name", name)]),
                    };
                    lines.push(ConnectLogEntry {
                        text: format!("{prefix}{body}"),
                        tone: ConnectLogTone::Info,
                    });
                }
                SessionState::Reconnecting => lines.push(ConnectLogEntry {
                    text: format!("{prefix}{}", t("connect_stream.reconnecting")),
                    tone: ConnectLogTone::Info,
                }),
                SessionState::Disconnected => lines.push(ConnectLogEntry {
                    text: format!("{prefix}{}", t("connect_stream.disconnected")),
                    tone: ConnectLogTone::Warning,
                }),
                SessionState::Failed => {
                    lines.push(ConnectLogEntry {
                        text: format!("{prefix}{}", t("connect_stream.stage_failed")),
                        tone: ConnectLogTone::Error,
                    });
                    if let Some(message) = error_message
                        .as_deref()
                        .filter(|message| !message.trim().is_empty())
                    {
                        lines.push(ConnectLogEntry {
                            text: format!(
                                "{prefix}{}",
                                t_args(
                                    "connect_stream.failure",
                                    &[("message", message.to_string())],
                                )
                            ),
                            tone: ConnectLogTone::Error,
                        });
                    }
                }
                _ => {}
            }
        }
        let waiting = matches!(&state, SessionState::Disconnected | SessionState::Failed);
        if waiting && connectable && !pending {
            lines.push(ConnectLogEntry {
                text: " ".to_string(),
                tone: ConnectLogTone::Muted,
            });
            lines.push(ConnectLogEntry {
                text: format!("{prefix}{}", t("connect_stream.press_any_key")),
                tone: ConnectLogTone::Prompt,
            });
        }
        let visible_rows = self.term_geometry.rows.max(8) as usize;
        if lines.len() > visible_rows {
            lines = lines.split_off(lines.len() - visible_rows);
        }
        let spec = self.terminal_font_spec();
        let line_height = px((spec.size * spec.line_height_ratio).max(spec.size));
        let text_size = px(spec.size);
        let padding = self.active_terminal_padding();
        let mut stream = div()
            .id("connect-stream")
            .flex()
            .flex_col()
            .flex_1()
            .min_w(rp(0.0))
            .min_h(rp(0.0))
            .w_full()
            .overflow_y_scroll()
            .px(px(padding))
            .pt(p.metric_rem(MetricsKey::SpaceSm));
        for line in lines {
            let color = match line.tone {
                ConnectLogTone::Info => p.text_primary,
                ConnectLogTone::Success => p.success,
                ConnectLogTone::Warning => p.warning,
                ConnectLogTone::Error => p.danger,
                ConnectLogTone::Muted => p.text_muted,
                ConnectLogTone::Prompt => p.accent,
            };
            stream = stream.child(
                div()
                    .flex_none()
                    .w_full()
                    .font_family(spec.family.clone())
                    .text_size(text_size)
                    .line_height(line_height)
                    .text_color(color)
                    .child(SharedString::from(line.text)),
            );
        }
        let mut screen = div()
            .id("connect-stream-screen")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(rp(0.0))
            .min_h(rp(0.0))
            .bg(terminal_bg)
            .on_key_down(cx.listener(GuiApp::on_terminal_key_down));
        if let Some(handle) = self.terminal_focus.clone() {
            screen = screen.track_focus(&handle);
        }
        let screen = screen
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                    this.focus_terminal(window, cx);
                    cx.notify();
                }),
            )
            .child(stream);
        if pending && matches!(&state, SessionState::Failed) {
            let retry_id = session_id.to_string();
            let actions = div()
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .flex_shrink_0()
                .px(px(padding))
                .pb(p.metric_rem(MetricsKey::SpaceLg))
                .child(button(
                    p,
                    "pending-retry",
                    t("common.retry"),
                    ButtonOptions {
                        variant: ButtonVariant::Primary,
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| this.retry_pending_session(&retry_id, cx),
                ))
                .child(button(
                    p,
                    "pending-open-connections",
                    t("main.pending_open_connections"),
                    ButtonOptions::default(),
                    cx,
                    move |this, window, cx| {
                        this.open_section(SettingsPage::Connections, window, cx);
                    },
                ));
            return Some(screen.child(actions).into_any_element());
        }
        Some(screen.into_any_element())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_entry_is_limited_to_connectable_tab_types() {
        // Tabby parity: ConnectableTerminalTab types (SSH / Serial / Telnet)
        // offer reconnect; local terminals (pwsh/cmd/shell) and WSL do not.
        for supported in [
            ConnectionType::Ssh,
            ConnectionType::Serial,
            ConnectionType::Telnet,
        ] {
            assert!(GuiApp::connection_type_supports_reconnect(supported));
        }
        for unsupported in [ConnectionType::Local, ConnectionType::Wsl] {
            assert!(!GuiApp::connection_type_supports_reconnect(unsupported));
        }
    }

    #[test]
    fn status_bar_reconnect_button_state_matrix() {
        use rabby_protocol::SessionState;
        for supported in [
            ConnectionType::Ssh,
            ConnectionType::Serial,
            ConnectionType::Telnet,
        ] {
            assert!(GuiApp::reconnect_button_enabled(
                supported,
                &SessionState::Connected,
                false
            ));
            assert!(GuiApp::reconnect_button_enabled(
                supported,
                &SessionState::Disconnected,
                false
            ));
            assert!(GuiApp::reconnect_button_enabled(
                supported,
                &SessionState::Failed,
                false
            ));
            assert!(!GuiApp::reconnect_button_enabled(
                supported,
                &SessionState::Reconnecting,
                false
            ));
            assert!(!GuiApp::reconnect_button_enabled(
                supported,
                &SessionState::Connected,
                true
            ));
            assert!(GuiApp::reconnect_button_busy(
                &SessionState::Reconnecting,
                false
            ));
            assert!(GuiApp::reconnect_button_busy(&SessionState::Connected, true));
        }
        for unsupported in [ConnectionType::Local, ConnectionType::Wsl] {
            for state in [
                SessionState::Connected,
                SessionState::Disconnected,
                SessionState::Failed,
                SessionState::Reconnecting,
            ] {
                assert!(!GuiApp::reconnect_button_enabled(
                    unsupported,
                    &state,
                    false
                ));
            }
        }
    }

    #[test]
    fn failed_progress_carries_stable_error_code_for_password_retry() {
        let previous = SessionConnectProgress {
            session_id: "s-1".into(),
            stage: ConnectStage::Connecting,
            target: Some("dev@127.0.0.1:2222".into()),
            fingerprint: None,
            auth_method: None,
            key_path: None,
            attempt: None,
            message: None,
            error_code: None,
        };
        let failed = GuiApp::failed_progress(
            "s-1",
            Some(&previous),
            "ssh_auth_failed",
            "authentication failed",
        );
        assert_eq!(failed.stage, ConnectStage::Failed);
        assert_eq!(failed.target.as_deref(), Some("dev@127.0.0.1:2222"));
        assert_eq!(failed.error_code.as_deref(), Some("ssh_auth_failed"));
        assert_eq!(failed.message.as_deref(), Some("authentication failed"));
    }
}
