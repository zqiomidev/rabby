//! GPUI rendering and state for the SSH password prompt (Tabby
//! `promptModal`) and the serial baud-rate selector (Tabby
//! `tabby-serial/profiles.ts` + `BAUD_RATES`).
//!
//! - Password dialog: masked input (`InputState::masked(true)` supports
//!   IME/paste), "记住密码" checkbox (default follows Tabby: unchecked), OK /
//!   Cancel, short error text. Writing the password to the OS keychain happens
//!   in `submit_password_dialog` via `rabby_secrets::SecretResolver::set`
//!   (write-only; the GUI never reads secrets or logs/echoes the value).
//! - Baud dialog: Tabby selector-style panel listing `BAUD_RATES` with 115200
//!   pre-selected; ↑/↓/PageUp/PageDown/Enter/Esc/click handled by
//!   `on_global_key_down` and row clicks.
//!
//! Both dialogs use the same top-centered Tabby floating-card style as the
//! connection picker (transparent backdrop without a dark scrim, `bg.elevated`,
//! 8px radius, thin border and shadow).

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};

use super::quick_connect::{
    default_baud_index, ProfileDraft, QuickConnect, BAUD_RATES,
};
use super::widgets::*;
use super::util::rp;
use super::{FocusTarget, GuiApp};
use rabby_protocol::SessionState;
use crate::i18n::{t, t_args};

/// State of the SSH password modal.
#[derive(Clone)]
pub(crate) struct PasswordDialog {
    pub profile_id: String,
    /// Target session: the retained `Failed` session id for connectable
    /// initial failures (retried through `session.reconnect`), or the pending
    /// placeholder id for legacy non-retained prompt paths.
    pub placeholder_id: String,
    pub secret_ref: String,
    pub user: String,
    pub host: String,
    /// Tabby's prompt modal starts with the "记住密码" checkbox unchecked.
    pub remember: bool,
    pub password: String,
    pub error: Option<String>,
    pub busy: bool,
    /// True once this dialog wrote a password to the keychain (used to clean
    /// up an un-remembered temporary secret if the user cancels after a retry).
    pub submitted: bool,
}

impl PasswordDialog {
    pub fn new(
        profile_id: String,
        placeholder_id: String,
        secret_ref: String,
        user: String,
        host: String,
        wrong_password: bool,
    ) -> Self {
        Self {
            profile_id,
            placeholder_id,
            secret_ref,
            user,
            host,
            remember: false,
            password: String::new(),
            error: wrong_password.then(|| t("connection.password_wrong")),
            busy: false,
            submitted: false,
        }
    }

    pub fn title(&self) -> String {
        t_args(
            "connection.password_title",
            &[("user", self.user.clone()), ("host", self.host.clone())],
        )
    }
}

/// Where a confirmed baud rate should be persisted/connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BaudSource {
    /// Quick connect `COM3` without `@baud`: create a new `serial-<port>` config.
    Quick { device: String },
    /// Auto-detected read-only serial profile: patch its YAML and materialize a
    /// writable `serial-<port>` user config.
    AutoProfile {
        profile_id: String,
        base_content: String,
        name: String,
    },
    /// Change the baud rate of an active serial session: patch its Profile in
    /// Core and reopen the session so the new transport parameters take effect
    /// (Core captures serial adapter parameters at `session.open`).
    ActiveSession { session_id: String, profile_id: String },
}

/// State of the serial baud-rate selector.
#[derive(Clone)]
pub(crate) struct BaudDialog {
    pub source: BaudSource,
    pub device: String,
    pub selected: usize,
    pub busy: bool,
    pub error: Option<String>,
}

impl BaudDialog {
    pub fn new_quick(device: impl Into<String>) -> Self {
        let device = device.into();
        Self {
            source: BaudSource::Quick {
                device: device.clone(),
            },
            device,
            selected: default_baud_index(),
            busy: false,
            error: None,
        }
    }

    pub fn new_auto(
        profile_id: String,
        base_content: String,
        device: String,
        name: String,
    ) -> Self {
        Self {
            source: BaudSource::AutoProfile {
                profile_id,
                base_content,
                name,
            },
            device,
            selected: default_baud_index(),
            busy: false,
            error: None,
        }
    }

    pub fn new_active(
        session_id: String,
        profile_id: String,
        device: String,
        current_rate: Option<u32>,
    ) -> Self {
        let selected = current_rate
            .and_then(|rate| BAUD_RATES.iter().position(|candidate| *candidate == rate))
            .unwrap_or_else(default_baud_index);
        Self {
            source: BaudSource::ActiveSession {
                session_id,
                profile_id,
            },
            device,
            selected,
            busy: false,
            error: None,
        }
    }

    pub fn selected_rate(&self) -> u32 {
        let index = self.selected.min(BAUD_RATES.len().saturating_sub(1));
        BAUD_RATES.get(index).copied().unwrap_or(super::quick_connect::DEFAULT_BAUD_RATE)
    }

    pub fn move_selection(&mut self, delta: isize) {
        if BAUD_RATES.is_empty() {
            return;
        }
        let len = BAUD_RATES.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
    }
}

impl GuiApp {
    pub(super) fn open_password_dialog(
        &mut self,
        profile_id: String,
        placeholder_id: String,
        secret_ref: String,
        user: String,
        host: String,
        wrong_password: bool,
        cx: &mut Context<Self>,
    ) {
        self.password_dialog = Some(PasswordDialog::new(
            profile_id,
            placeholder_id,
            secret_ref,
            user,
            host,
            wrong_password,
        ));
        self.failed_open = None;
        self.pending_focus = Some(FocusTarget::Password);
        cx.notify();
    }

    pub(super) fn focus_password_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.password_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(super) fn clear_password_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.password_input.clone() {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }

    pub(super) fn cancel_password_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .password_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.busy)
        {
            return;
        }
        let Some(dialog) = self.password_dialog.take() else {
            return;
        };
        if dialog.submitted && !dialog.remember {
            let secret_ref = dialog.secret_ref;
            let _ = std::thread::Builder::new()
                .name("rabby-secret-cleanup".into())
                .spawn(move || {
                    let _ = rabby_secrets::SecretResolver::default().delete(&secret_ref);
                });
        }
        self.clear_password_input(window, cx);
        self.focus_terminal(window, cx);
        if !dialog.placeholder_id.is_empty() {
            let cancelled = t("connection.password_cancelled");
            let retained = self.apply_failed_session_reason(
                &dialog.placeholder_id,
                Some("password_cancelled"),
                &cancelled,
                cx,
            );
            if !retained {
                if self
                    .sessions
                    .get(&dialog.placeholder_id)
                    .is_some_and(|session| session.pending_open)
                {
                    self.fail_pending_session(
                        &dialog.placeholder_id,
                        &dialog.profile_id,
                        &cancelled,
                        cx,
                    );
                } else {
                    self.notice_info(cancelled, cx);
                }
            }
        } else {
            self.notice_info(t("connection.password_cancelled"), cx);
        }
        cx.notify();
    }

    /// Store the typed password into the OS keychain (write-only) and retry
    /// `session.open`. The dialog stays open (busy) until Core answers so an
    /// authentication failure can re-prompt with a short error.
    pub(super) fn submit_password_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.password_dialog.clone() else {
            return;
        };
        if dialog.busy {
            return;
        }
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            if let Some(active) = self.password_dialog.as_mut() {
                active.error = Some(t("notices.daemon_offline_open"));
            }
            cx.notify();
            return;
        }
        let password = self
            .password_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or(dialog.password);
        if password.is_empty() {
            if let Some(active) = self.password_dialog.as_mut() {
                active.error = Some(t("connection.password_required"));
            }
            cx.notify();
            return;
        }
        let resolver = rabby_secrets::SecretResolver::default();
        if let Err(err) = resolver.set(&dialog.secret_ref, &password) {
            if let Some(active) = self.password_dialog.as_mut() {
                active.error = Some(t_args(
                    "connection.password_store_failed",
                    &[("message", err.to_string())],
                ));
            }
            cx.notify();
            return;
        }
        // Never keep the plaintext around after it reached the keychain.
        self.clear_password_input(window, cx);
        if let Some(active) = self.password_dialog.as_mut() {
            active.busy = true;
            active.error = None;
            active.password.clear();
            active.submitted = true;
        }
        let retained_target = self
            .sessions
            .get(&dialog.placeholder_id)
            .is_some_and(|session| !session.pending_open);
        if retained_target {
            // Unified reconnect flow: retry on the same retained Failed session
            // (same id/tab, reconnect factory rebuilds the transport and emits
            // progress/error_code; no new session id is created).
            self.reconnect_session(&dialog.placeholder_id, cx);
            let sent = self.sessions.get(&dialog.placeholder_id).is_some_and(|session| {
                session.reconnect_requested
                    || matches!(session.info.state, SessionState::Reconnecting)
            });
            if !sent {
                if let Some(active) = self.password_dialog.as_mut() {
                    active.busy = false;
                    active.error = Some(t("notices.daemon_offline_reconnect"));
                }
            }
            cx.notify();
            return;
        }
        let rid = self.ipc.session_open(&dialog.profile_id);
        self.track(
            rid,
            super::Pending::SessionOpen {
                profile_id: dialog.profile_id.clone(),
                placeholder_id: dialog.placeholder_id.clone(),
            },
        );
        cx.notify();
    }

    pub(super) fn open_baud_dialog(&mut self, dialog: BaudDialog, cx: &mut Context<Self>) {
        self.baud_dialog = Some(dialog);
        self.failed_open = None;
        self.pending_focus = Some(FocusTarget::Root);
        cx.notify();
    }

    /// Open the shared baud selector for the active serial session. The
    /// confirmed rate is persisted to the session's Profile and the session is
    /// reopened (Core binds serial parameters when opening the adapter, so a
    /// same-id `session.reconnect` would keep the old baud rate).
    pub(super) fn open_active_serial_baud_dialog(
        &mut self,
        session_id: &str,
        profile_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_read_profile"), cx);
            return;
        }
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        if session.info.connection_type != rabby_protocol::ConnectionType::Serial {
            return;
        }
        let meta = self.profile_meta.get(profile_id);
        let conn = self.connection_info.get(profile_id);
        let device = meta
            .and_then(|m| m.device.clone())
            .or_else(|| conn.and_then(|c| c.device.clone()))
            .map(|device| device.trim().to_string())
            .filter(|device| !device.is_empty())
            .unwrap_or_else(|| self.profile_display_name(profile_id));
        let current_rate = meta
            .and_then(|m| m.baud_rate)
            .or_else(|| conn.and_then(|c| c.baud_rate));
        let dialog = BaudDialog::new_active(
            session_id.to_string(),
            profile_id.to_string(),
            device,
            current_rate,
        );
        self.open_baud_dialog(dialog, cx);
    }

    pub(super) fn cancel_baud_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.baud_dialog.take().is_none() {
            return;
        }
        if self.settings_ui.is_open() {
            self.focus_root(window, cx);
        } else {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    pub(super) fn confirm_baud_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.baud_dialog.as_ref() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let rate = dialog.selected_rate();
        let source = dialog.source.clone();
        let device = dialog.device.clone();
        self.baud_dialog = None;
        match source {
            BaudSource::Quick { device: quick_device } => {
                let quick = QuickConnect::serial(quick_device, rate);
                self.begin_quick_connect(quick, cx);
            }
            BaudSource::AutoProfile {
                profile_id,
                base_content,
                name,
            } => {
                let _ = profile_id;
                let draft = ProfileDraft::SerialFromAuto {
                    base_content,
                    device,
                    name,
                    baud_rate: rate,
                };
                self.submit_profile_draft(draft, cx);
            }
            BaudSource::ActiveSession {
                session_id,
                profile_id,
            } => {
                if !matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
                    self.notice_error(t("notices.daemon_offline_read_profile"), cx);
                    self.pending_focus = Some(FocusTarget::Terminal);
                } else {
                    let rid = self.ipc.profile_read(&profile_id);
                    self.track(
                        rid,
                        super::Pending::SerialBaudChangeFetch {
                            session_id,
                            profile_id,
                            baud_rate: rate,
                        },
                    );
                    self.pending_focus = Some(FocusTarget::Terminal);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn render_connection_dialogs(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.render_password_dialog(cx)
            .or_else(|| self.render_baud_dialog(cx))
    }

    pub(super) fn render_password_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.password_dialog.clone()?;
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let top_bar_h = self.top_bar_height();
        let title = dialog.title();
        let password_input = self.password_input.clone();
        let error = dialog.error.clone();
        let remember = dialog.remember;
        let busy = dialog.busy;

        let input = div().id("password-dialog-input").w_full().child(input_box_styled(
            &p,
            password_input,
            InputBoxStyle {
                invalid: error.is_some(),
                accent: error.is_none(),
                ..Default::default()
            },
        ));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(input);
        if let Some(message) = error {
            body = body.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        body = body.child(checkbox(
            &p,
            "password-dialog-remember",
            t("connection.password_remember"),
            remember,
            cx,
            |this, window, cx| {
                if let Some(dialog) = this.password_dialog.as_mut() {
                    dialog.remember = !dialog.remember;
                }
                this.focus_password_input(window, cx);
            },
        ));

        let cancel = secondary_button(
            &p,
            "password-dialog-cancel",
            t("connection.cancel"),
            None,
            cx,
            |this, window, cx| {
                this.cancel_password_dialog(window, cx);
            },
        );
        let ok = primary_button(
            &p,
            "password-dialog-ok",
            t("connection.ok"),
            None,
            !busy,
            cx,
            |this, window, cx| {
                this.submit_password_dialog(window, cx);
            },
        );
        Some(
            Dialog::new("password-dialog")
                .title(title)
                .top(top_bar_h)
                .width(DialogWidth::Small)
                .body(body)
                .footer_items([cancel, ok])
                .on_close(|this, window, cx| this.cancel_password_dialog(window, cx))
                .render(&p, vw, vh, cx),
        )
    }

    pub(super) fn render_baud_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.baud_dialog.clone()?;
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let top_bar_h = self.top_bar_height();
        let selected = dialog.selected.min(BAUD_RATES.len().saturating_sub(1));
        let error = dialog.error.clone();
        let device = dialog.device.clone();

        let rows: Vec<AnyElement> = BAUD_RATES
            .iter()
            .enumerate()
            .map(|(index, rate)| {
                let is_selected = index == selected;
                div()
                    .id(SharedString::from(format!("baud-row-{rate}")))
                    .accessibility_id(format!("baud-row-{rate}"))
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .h(p.metric_rem(MetricsKey::ListRowHeight))
                    .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                    .rounded(p.metric_rem(MetricsKey::RadiusMd))
                    .bg(if is_selected { p.bg_selection } else { p.bg_elevated })
                    .hover(move |s| {
                        if is_selected {
                            s.bg(p.bg_selection)
                        } else {
                            s.bg(p.bg_hover)
                        }
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        if let Some(dialog) = this.baud_dialog.as_mut() {
                            dialog.selected = index;
                        }
                        this.confirm_baud_dialog(cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(rp(0.0))
                            .truncate()
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .text_color(p.text_primary)
                            .child(SharedString::from(rate.to_string())),
                    )
                    .children(is_selected.then(|| key_badge(&p, "ENTER →", None)))
                    .into_any_element()
            })
            .collect();

        let mut body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t_args(
                        "connection.baud_for_device",
                        &[("device", device)],
                    ))),
            );
        if let Some(message) = error {
            body = body.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        body = body.child(
            div()
                .id("baud-dialog-list")
                .flex()
                .flex_col()
                .gap(p.metric_rem(MetricsKey::SpaceXs))
                .w_full()
                .children(rows),
        );
        Some(
            Dialog::new("baud-dialog")
                .title(t("connection.baud_title"))
                .top(top_bar_h)
                .width(DialogWidth::Small)
                .body(body)
                .on_close(|this, window, cx| this.cancel_baud_dialog(window, cx))
                .render(&p, vw, vh, cx),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baud_dialog_defaults_to_115200_and_wraps_selection() {
        let mut dialog = BaudDialog::new_quick("COM3");
        assert_eq!(dialog.selected_rate(), 115200);
        dialog.move_selection(-1);
        assert_eq!(dialog.selected_rate(), 57600);
        dialog.move_selection(1);
        assert_eq!(dialog.selected_rate(), 115200);
        dialog.move_selection(10_000);
        assert!(BAUD_RATES.contains(&dialog.selected_rate()));
        assert_eq!(dialog.device, "COM3");
    }

    #[test]
    fn active_session_baud_dialog_selects_current_rate() {
        let dialog = BaudDialog::new_active(
            "s1".into(),
            "serial-com3".into(),
            "COM3".into(),
            Some(9600),
        );
        assert_eq!(dialog.selected_rate(), 9600);
        assert!(matches!(
            dialog.source,
            BaudSource::ActiveSession { .. }
        ));
        // Unknown/absent current rates fall back to the default highlighted rate.
        let fallback = BaudDialog::new_active(
            "s1".into(),
            "serial-com3".into(),
            "COM3".into(),
            Some(12345),
        );
        assert_eq!(fallback.selected_rate(), 115200);
    }

    #[test]
    fn password_dialog_starts_unchecked_with_localized_title() {
        let dialog = PasswordDialog::new(
            "ssh-dev".into(),
            String::new(),
            "secret://ssh/ssh-dev/password".into(),
            "dev".into(),
            "example.com".into(),
            false,
        );
        assert!(!dialog.remember);
        assert!(dialog.error.is_none());
        assert!(dialog.title().contains("dev@example.com"));
        let wrong = PasswordDialog::new(
            "ssh-dev".into(),
            String::new(),
            "secret://ssh/ssh-dev/password".into(),
            "dev".into(),
            "example.com".into(),
            true,
        );
        assert!(wrong.error.is_some());
    }
}
