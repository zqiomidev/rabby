//! GPUI rendering and state for the SSH password prompt (Tabby
//! `promptModal`) and the serial baud-rate selector (Tabby
//! `tabby-serial/profiles.ts` + `BAUD_RATES`).
//!
//! - Password dialog: masked input (`InputState::masked(true)` supports
//!   IME/paste), "记住密码" checkbox (default follows Tabby: unchecked), OK /
//!   Cancel, short error text. Writing the password to the OS keychain happens
//!   in `submit_password_dialog` via `dotterm_secrets::SecretResolver::set`
//!   (write-only; the GUI never reads secrets or logs/echoes the value).
//! - Baud dialog: Tabby selector-style panel listing `BAUD_RATES` with 115200
//!   pre-selected; ↑/↓/PageUp/PageDown/Enter/Esc/click handled by
//!   `on_global_key_down` and row clicks.
//!
//! Both dialogs use the same top-centered Tabby floating-card style as the
//! connection picker (transparent backdrop without a dark scrim, `bg.elevated`,
//! 4px radius, thin border and shadow).

use gpui::{
    div, px, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};

use super::icons::icon;
use super::quick_connect::{
    default_baud_index, ProfileDraft, QuickConnect, BAUD_RATES,
};
use super::util::{input_widget, Palette};
use super::{FocusTarget, GuiApp};
use crate::i18n::{t, t_args};

const PASSWORD_DIALOG_WIDTH: f32 = 420.0;
const BAUD_DIALOG_WIDTH: f32 = 340.0;
const BAUD_ROW_HEIGHT: f32 = 34.0;
const BAUD_LIST_MAX_HEIGHT: f32 = 420.0;

/// State of the SSH password modal.
#[derive(Clone)]
pub(crate) struct PasswordDialog {
    pub profile_id: String,
    /// Placeholder tab created before connecting; reused for auth retries.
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
                .name("dotterm-secret-cleanup".into())
                .spawn(move || {
                    let _ = dotterm_secrets::SecretResolver::default().delete(&secret_ref);
                });
        }
        self.clear_password_input(window, cx);
        self.focus_terminal(window, cx);
        if !dialog.placeholder_id.is_empty() {
            let cancelled = t("connection.password_cancelled");
            self.fail_pending_session(
                &dialog.placeholder_id,
                &dialog.profile_id,
                &cancelled,
                cx,
            );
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
                active.error = Some(t("notices.core_offline_open"));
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
        let resolver = dotterm_secrets::SecretResolver::default();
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

    pub(super) fn cancel_baud_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.baud_dialog.take().is_none() {
            return;
        }
        self.focus_terminal(window, cx);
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
        }
        cx.notify();
    }

    pub(super) fn render_connection_dialogs(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.render_password_dialog(cx)
            .or_else(|| self.render_baud_dialog(cx))
    }

    pub(super) fn render_password_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.password_dialog.clone()?;
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        // Tabby-style top floating card (same chrome as the selector/baud
        // panel: no full-screen dark scrim, centered below the top bar).
        let factor = self.ui_scale_factor();
        let width = (PASSWORD_DIALOG_WIDTH * factor).min((vw - 16.0).max(280.0));
        let left = ((vw - width) / 2.0).clamp(8.0, (vw - width - 8.0).max(8.0));
        let top_bar_h = self.top_bar_height();
        let title = dialog.title();
        let password_input = self.password_input.clone();
        let error = dialog.error.clone();
        let remember = dialog.remember;
        let busy = dialog.busy;

        Some(
            div()
                .id("password-dialog-backdrop")
                .absolute()
                .left(gpui::rems(0.0 / 13.0))
                .top(gpui::rems(0.0 / 13.0))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        this.cancel_password_dialog(window, cx);
                    }),
                )
                .child(
                    div()
                        .id("password-dialog")
                        .absolute()
                        .left(px(left))
                        .top(px(top_bar_h))
                        .w(px(width))
                        .flex()
                        .flex_col()
                        .rounded(gpui::rems(4.0 / 13.0))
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
                                .flex_col()
                                .gap(gpui::rems(2.0 / 13.0))
                                .px(gpui::rems(14.0 / 13.0))
                                .pt(gpui::rems(12.0 / 13.0))
                                .pb(gpui::rems(8.0 / 13.0))
                                .border_b_1()
                                .border_color(p.border_subtle)
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(gpui::rems(15.0 / 13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(SharedString::from(title)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(gpui::rems(10.0 / 13.0))
                                .p(gpui::rems(14.0 / 13.0))
                                .child(
                                    div()
                                        .id("password-dialog-input")
                                        .flex()
                                        .items_center()
                                        .h(gpui::rems(40.0 / 13.0))
                                        .px(gpui::rems(12.0 / 13.0))
                                        .rounded(gpui::rems(4.0 / 13.0))
                                        .bg(p.bg_surface)
                                        .border_1()
                                        .border_color(if error.is_some() {
                                            p.danger
                                        } else {
                                            p.accent
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(gpui::rems(0.0 / 13.0))
                                                .text_size(gpui::rems(14.0 / 13.0))
                                                .text_color(p.text_primary)
                                                .children(password_input.map(|input| {
                                                    input_widget(&input)
                                                })),
                                        ),
                                )
                                .children(error.map(|message| {
                                    div()
                                        .text_size(gpui::rems(1.0))
                                        .text_color(p.danger)
                                        .child(SharedString::from(message))
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(gpui::rems(8.0 / 13.0))
                                        .child(
                                            div()
                                                .id("password-dialog-remember")
                                                .flex()
                                                .items_center()
                                                .gap(gpui::rems(8.0 / 13.0))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, window, cx| {
                                                        if let Some(dialog) =
                                                            this.password_dialog.as_mut()
                                                        {
                                                            dialog.remember = !dialog.remember;
                                                        }
                                                        this.focus_password_input(window, cx);
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .w(gpui::rems(16.0 / 13.0))
                                                        .h(gpui::rems(16.0 / 13.0))
                                                        .rounded(gpui::rems(3.0 / 13.0))
                                                        .bg(if remember {
                                                            p.accent
                                                        } else {
                                                            p.bg_canvas
                                                        })
                                                        .border_1()
                                                        .border_color(if remember {
                                                            p.accent
                                                        } else {
                                                            p.border_strong
                                                        })
                                                        .children(remember.then(|| {
                                                            icon("check", 12.0, p.text_inverse)
                                                        })),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(gpui::rems(1.0))
                                                        .text_color(p.text_primary)
                                                        .child(SharedString::from(t(
                                                            "connection.password_remember",
                                                        ))),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(gpui::rems(8.0 / 13.0))
                                                .child(
                                                    div()
                                                        .id("password-dialog-cancel")
                                                        .flex()
                                                        .items_center()
                                                        .h(gpui::rems(32.0 / 13.0))
                                                        .px(gpui::rems(12.0 / 13.0))
                                                        .rounded(gpui::rems(4.0 / 13.0))
                                                        .cursor_pointer()
                                                        .text_size(gpui::rems(1.0))
                                                        .text_color(p.text_secondary)
                                                        .hover(|s| {
                                                            s.bg(p.bg_hover)
                                                                .text_color(p.text_primary)
                                                        })
                                                        .on_click(cx.listener(
                                                            |this,
                                                             _: &ClickEvent,
                                                             window,
                                                             cx| {
                                                                this.cancel_password_dialog(
                                                                    window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(SharedString::from(t(
                                                            "connection.cancel",
                                                        ))),
                                                )
                                                .child(
                                                    div()
                                                        .id("password-dialog-ok")
                                                        .flex()
                                                        .items_center()
                                                        .h(gpui::rems(32.0 / 13.0))
                                                        .px(gpui::rems(14.0 / 13.0))
                                                        .rounded(gpui::rems(4.0 / 13.0))
                                                        .bg(if busy {
                                                            p.bg_active
                                                        } else {
                                                            p.accent
                                                        })
                                                        .text_size(gpui::rems(1.0))
                                                        .text_color(if busy {
                                                            p.text_muted
                                                        } else {
                                                            p.text_inverse
                                                        })
                                                        .cursor_pointer()
                                                        .hover(|s| s.opacity(0.92))
                                                        .on_click(cx.listener(
                                                            |this,
                                                             _: &ClickEvent,
                                                             window,
                                                             cx| {
                                                                this.submit_password_dialog(
                                                                    window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(SharedString::from(t(
                                                            "connection.ok",
                                                        ))),
                                                ),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_baud_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.baud_dialog.clone()?;
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let factor = self.ui_scale_factor();
        let width = (BAUD_DIALOG_WIDTH * factor).min((vw - 16.0).max(240.0));
        let left = ((vw - width) / 2.0).clamp(8.0, (vw - width - 8.0).max(8.0));
        let top_bar_h = self.top_bar_height();
        let max_h = (vh - top_bar_h - 24.0 * factor)
            .clamp(180.0, (BAUD_LIST_MAX_HEIGHT + 72.0) * factor);
        let selected = dialog.selected.min(BAUD_RATES.len().saturating_sub(1));
        let error = dialog.error.clone();
        let device = dialog.device.clone();

        let rows = BAUD_RATES
            .iter()
            .enumerate()
            .map(|(index, rate)| {
                let is_selected = index == selected;
                div()
                    .id(SharedString::from(format!("baud-row-{rate}")))
                    .flex()
                    .items_center()
                    .gap(gpui::rems(8.0 / 13.0))
                    .w_full()
                    .h(gpui::rems(BAUD_ROW_HEIGHT / 13.0))
                    .px(gpui::rems(14.0 / 13.0))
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
                            .min_w(gpui::rems(0.0 / 13.0))
                            .truncate()
                            .text_size(gpui::rems(1.0))
                            .text_color(p.text_primary)
                            .child(SharedString::from(rate.to_string())),
                    )
                    .children(is_selected.then(|| {
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .px(gpui::rems(6.0 / 13.0))
                            .h(gpui::rems(22.0 / 13.0))
                            .rounded(gpui::rems(3.0 / 13.0))
                            .bg(p.bg_canvas)
                            .text_size(gpui::rems(12.0 / 13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from("ENTER →"))
                    }))
            })
            .collect::<Vec<_>>();

        Some(
            div()
                .id("baud-dialog-backdrop")
                .absolute()
                .left(gpui::rems(0.0 / 13.0))
                .top(gpui::rems(0.0 / 13.0))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        this.cancel_baud_dialog(window, cx);
                    }),
                )
                .child(
                    div()
                        .id("baud-dialog")
                        .absolute()
                        .top(px(top_bar_h))
                        .left(px(left))
                        .w(px(width))
                        .max_h(px(max_h))
                        .flex()
                        .flex_col()
                        .rounded(gpui::rems(4.0 / 13.0))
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
                                .flex_col()
                                .gap(gpui::rems(2.0 / 13.0))
                                .px(gpui::rems(14.0 / 13.0))
                                .pt(gpui::rems(12.0 / 13.0))
                                .pb(gpui::rems(8.0 / 13.0))
                                .border_b_1()
                                .border_color(p.border_subtle)
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(gpui::rems(15.0 / 13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(SharedString::from(t("connection.baud_title"))),
                                )
                                .child(
                                    div()
                                        .text_size(gpui::rems(1.0))
                                        .text_color(p.text_secondary)
                                        .child(SharedString::from(t_args(
                                            "connection.baud_for_device",
                                            &[("device", device)],
                                        ))),
                                ),
                        )
                        .children(error.map(|message| {
                            div()
                                .px(gpui::rems(14.0 / 13.0))
                                .pt(gpui::rems(8.0 / 13.0))
                                .text_size(gpui::rems(1.0))
                                .text_color(p.danger)
                                .child(SharedString::from(message))
                        }))
                        .child(
                            div()
                                .id("baud-dialog-list")
                                .flex_1()
                                .min_h(gpui::rems(0.0 / 13.0))
                                .overflow_y_scroll()
                                .py(gpui::rems(6.0 / 13.0))
                                .children(rows),
                        ),
                )
                .into_any_element(),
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
