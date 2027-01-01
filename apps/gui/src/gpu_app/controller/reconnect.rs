//! Tabby-style session-closed prompt, any-key reconnect and reconnect progress
//! overlay for SSH / Serial / Telnet sessions (docs/12).

use super::super::*;
use gpui::{
    div, px, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, SharedString, Styled as _, Window,
};
use rabby_protocol::{ConnectStage, ConnectionType, SessionState};
use rabby_theme::MetricsKey;

use super::super::util::Palette;
use crate::i18n::{t, t_args};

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
        if !self.terminal_focused(window, cx) {
            return false;
        }
        if !self.active_focus_layers().is_empty()
            || self.sftp.dialog.is_some()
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
            "password" => t("reconnect_overlay.auth_password"),
            "private_key" => t("reconnect_overlay.auth_private_key"),
            "agent" => t("reconnect_overlay.auth_agent"),
            "keyboard-interactive" => t("reconnect_overlay.auth_keyboard_interactive"),
            "auto" => t("reconnect_overlay.auth_auto"),
            other if !other.is_empty() => other.to_string(),
            _ => t("reconnect_overlay.auth_generic"),
        }
    }

    /// Terminal-area overlay: closed/failed hint with press-any-key reconnect,
    /// or live reconnect progress (target / host key / auth / failure reason).
    pub(crate) fn render_reconnect_overlay(
        &self,
        p: &Palette,
        session: &SessionView,
    ) -> Option<AnyElement> {
        if !Self::session_reconnectable(session) {
            return None;
        }
        let reconnecting = matches!(session.info.state, SessionState::Reconnecting);
        let waiting = matches!(
            session.info.state,
            SessionState::Disconnected | SessionState::Failed
        );
        if !reconnecting && !waiting {
            return None;
        }
        let progress = session.connect_progress.as_ref();
        let mut lines: Vec<(String, bool)> = Vec::new();
        let title;
        let mut subtitle: Option<String> = None;
        if waiting {
            title = t("reconnect_overlay.closed_title");
            subtitle = Some(t("reconnect_overlay.press_any_key"));
            if let Some(progress) = progress {
                if progress.stage == ConnectStage::Failed {
                    if let Some(message) = progress.message.as_deref().filter(|m| !m.is_empty()) {
                        lines.push((
                            t_args(
                                "reconnect_overlay.failure",
                                &[("message", message.to_string())],
                            ),
                            true,
                        ));
                    }
                }
            }
        } else {
            title = t("reconnect_overlay.reconnecting_title");
            let target = progress
                .and_then(|p| p.target.clone())
                .or_else(|| self.reconnect_target_fallback(session));
            if let Some(target) = target {
                lines.push((
                    t_args("reconnect_overlay.target", &[("target", target)]),
                    false,
                ));
            }
            match progress {
                Some(progress) => match progress.stage {
                    ConnectStage::Connecting => {
                        lines.push((t("reconnect_overlay.stage_connecting"), false));
                    }
                    ConnectStage::Handshake => {
                        lines.push((t("reconnect_overlay.stage_handshake"), false));
                    }
                    ConnectStage::HostKey => {
                        lines.push((t("reconnect_overlay.stage_host_key"), false));
                        if let Some(fingerprint) = progress.fingerprint.as_deref() {
                            lines.push((
                                t_args(
                                    "reconnect_overlay.fingerprint",
                                    &[("fingerprint", fingerprint.to_string())],
                                ),
                                false,
                            ));
                        }
                    }
                    ConnectStage::Auth => {
                        let method = Self::auth_method_label(
                            progress.auth_method.as_deref().unwrap_or(""),
                        );
                        lines.push((
                            t_args("reconnect_overlay.stage_auth", &[("method", method)]),
                            false,
                        ));
                    }
                    ConnectStage::AuthAttempt => {
                        let method = progress.auth_method.as_deref().unwrap_or("");
                        let attempt = progress.attempt.unwrap_or(1).to_string();
                        let line = if method == "private_key" {
                            match progress.key_path.as_deref() {
                                Some(path) => t_args(
                                    "reconnect_overlay.auth_attempt_key",
                                    &[("attempt", attempt), ("path", path.to_string())],
                                ),
                                None => t_args(
                                    "reconnect_overlay.auth_attempt_key_only",
                                    &[("attempt", attempt)],
                                ),
                            }
                        } else if method == "agent" {
                            match progress.key_path.as_deref() {
                                Some(name) => t_args(
                                    "reconnect_overlay.auth_attempt_agent",
                                    &[("attempt", attempt), ("name", name.to_string())],
                                ),
                                None => t_args(
                                    "reconnect_overlay.auth_attempt_agent_only",
                                    &[("attempt", attempt)],
                                ),
                            }
                        } else {
                            t_args(
                                "reconnect_overlay.auth_attempt_generic",
                                &[("attempt", attempt)],
                            )
                        };
                        lines.push((line, false));
                    }
                    ConnectStage::Opening => {
                        lines.push((t("reconnect_overlay.stage_opening"), false));
                    }
                    ConnectStage::Connected => {
                        lines.push((t("reconnect_overlay.stage_connected"), false));
                    }
                    ConnectStage::Failed => {
                        lines.push((t("reconnect_overlay.stage_failed"), true));
                        if let Some(message) =
                            progress.message.as_deref().filter(|m| !m.is_empty())
                        {
                            lines.push((
                                t_args(
                                    "reconnect_overlay.failure",
                                    &[("message", message.to_string())],
                                ),
                                true,
                            ));
                        }
                    }
                },
                None => lines.push((t("reconnect_overlay.stage_connecting"), false)),
            }
        }

        let mut card = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(p.metric_rem(MetricsKey::EmptyStateGap))
            .max_w(p.metric_rem(MetricsKey::EmptyStateMaxWidth))
            .px(p.metric_rem(MetricsKey::EmptyStatePaddingX))
            .py(p.metric_rem(MetricsKey::EmptyStatePaddingY))
            .rounded(p.metric_rem(MetricsKey::RadiusLg))
            .bg(p.bg_card)
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .shadow_md()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextHeading))
                    .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(title)),
            );
        if let Some(subtitle) = subtitle {
            card = card.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(subtitle)),
            );
        }
        for (text, danger) in lines {
            card = card.child(
                div()
                    .max_w(p.metric_rem(MetricsKey::EmptyStateMaxWidth))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(if danger { p.danger } else { p.text_muted })
                    .child(SharedString::from(text)),
            );
        }
        Some(
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(card)
                .into_any_element(),
        )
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
}
