//! Session UI state persistence and tab rename dialog helpers (split for guard).

use super::super::*;
use std::rc::Rc;

use gpui::{
    div, AnyElement, AppContext, Context, ParentElement, SharedString, Styled as _, Window,
};
use super::super::widgets::{
    field_label, input_box_styled, primary_button, secondary_button, Dialog, DialogWidth,
    InputBoxStyle,
};
use rabby_protocol::SessionInfo;

use crate::i18n::t;
use crate::ipc_client::ConnectionStatus;

impl GuiApp {
    /// Apply persisted per-session GUI state (command dock visibility) to all
    /// open sessions. Keyed by immutable session id so same-name sessions and
    /// restored sessions (which reuse their persisted id) keep independent
    /// state across restarts (ISSUE-003).
    pub(crate) fn apply_session_ui_state(&mut self) {
        let ids: Vec<String> = self.sessions.keys().cloned().collect();
        for id in ids {
            self.apply_session_ui_state_for(&id);
        }
    }

    pub(crate) fn apply_session_ui_state_for(&mut self, session_id: &str) {
        let visible = self
            .settings
            .bottom_bar_visible_sessions
            .iter()
            .any(|id| id == session_id);
        let pending = self
            .sessions
            .get(session_id)
            .map(|session| session.pending_open)
            .unwrap_or(true);
        if !pending {
            if let Some(session) = self.sessions.get_mut(session_id) {
                session.bottom_bar_visible = visible;
            }
            self.quick_commands_store.set_visible(session_id, visible);
        }
    }

    /// Update a session's bottom command dock visibility and persist the
    /// per-session id list into `workspace.bottom_bar_visible_sessions`.
    pub(crate) fn set_session_bottom_bar_visible(
        &mut self,
        session_id: &str,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        self.quick_commands_store.set_visible(session_id, visible);
        let pending = self
            .sessions
            .get(session_id)
            .map(|session| session.pending_open)
            .unwrap_or(true);
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.bottom_bar_visible = visible;
        }
        if pending {
            // Client-side placeholder ids never reach Core persistence.
            return;
        }
        let mut changed = false;
        let contains = self
            .settings
            .bottom_bar_visible_sessions
            .iter()
            .any(|id| id == session_id);
        if visible && !contains {
            self.settings
                .bottom_bar_visible_sessions
                .push(session_id.to_string());
            changed = true;
        } else if !visible && contains {
            self.settings
                .bottom_bar_visible_sessions
                .retain(|id| id != session_id);
            changed = true;
        }
        if changed && self.settings_loaded && self.global_doc.is_some() {
            self.mark_settings_dirty();
            self.save_settings_now(cx);
        }
    }

    /// Drop persisted per-session UI state when a session closes permanently.
    pub(crate) fn forget_session_ui_state(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let before = self.settings.bottom_bar_visible_sessions.len();
        self.settings
            .bottom_bar_visible_sessions
            .retain(|id| id != session_id);
        if self.settings.bottom_bar_visible_sessions.len() != before
            && self.settings_loaded
            && self.global_doc.is_some()
        {
            self.mark_settings_dirty();
            self.save_settings_now(cx);
        }
    }

    /// Authoritative display name for a session snapshot/event: Core resolves
    /// alias > Profile name > Profile id (OSC titles are observation-only);
    /// the GUI only falls back to its local Profile name for placeholders/older
    /// payloads.
    pub(crate) fn session_display_name(&self, info: &SessionInfo) -> String {
        let resolved = info.display_name.trim();
        if !resolved.is_empty() {
            return resolved.to_string();
        }
        self.profile_display_name(&info.profile_id)
    }

    pub(crate) fn set_tab_name(&mut self, session_id: &str, name: &str) {
        if let Some(tab) = self
            .tab_bar
            .tabs
            .iter_mut()
            .find(|tab| tab.session_id == session_id)
        {
            tab.name = name.to_string();
        }
    }
    // ------------------------------------------------------------------
    // Tab rename dialog (shared Dialog + InputState; alias is display-only,
    // session addressing always stays on the immutable session id)
    // ------------------------------------------------------------------

    pub(crate) fn open_tab_rename_dialog(
        &mut self,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get(&session_id) else {
            return;
        };
        if session.pending_open {
            return;
        }
        let current_name = self.session_display_name(&session.info);
        let value = session
            .info
            .alias
            .clone()
            .unwrap_or_else(|| current_name.clone());
        if let Some(input) = &self.tab_rename_input {
            input.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
        }
        self.tab_rename = Some(TabRenameDialog {
            session_id,
            current_name,
            value,
            error: None,
            busy: false,
        });
        self.overflow_open = false;
        self.bottom_menu_open = false;
        self.term_menu = None;
        self.focus_tab_rename_input(window, cx);
        cx.notify();
    }

    pub(crate) fn close_tab_rename_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab_rename.take().is_none() {
            return;
        }
        if !self.restore_closed_layer(super::focus::FocusLayer::TabRenameDialog, window, cx) {
            if self.terminal_surface_mounted() {
                self.focus_terminal(window, cx);
            } else {
                self.focus_root(window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn submit_tab_rename_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.tab_rename.clone() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let trimmed = dialog.value.trim().to_string();
        if trimmed.chars().count() > 128 || trimmed.chars().any(char::is_control) {
            if let Some(active) = self.tab_rename.as_mut() {
                active.error = Some(t("topbar.rename_tab_invalid"));
            }
            cx.notify();
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            if let Some(active) = self.tab_rename.as_mut() {
                active.error = Some(t("topbar.rename_tab_offline"));
            }
            cx.notify();
            return;
        }
        let alias = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        if let Some(active) = self.tab_rename.as_mut() {
            active.busy = true;
            active.error = None;
        }
        let rid = self.ipc.session_rename(&dialog.session_id, alias.as_deref());
        self.track(
            rid,
            Pending::SessionRename {
                session_id: dialog.session_id.clone(),
            },
        );
        cx.notify();
    }

    pub(crate) fn render_tab_rename_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.tab_rename.clone()?;
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let input = self.tab_rename_input.clone();
        let can_save = !dialog.busy;
        let mut body = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(p.metric_rem(rabby_theme::MetricsKey::SpaceSm))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(p.metric_rem(rabby_theme::MetricsKey::SpaceXs))
                    .child(field_label(t("topbar.rename_tab_alias"), &p))
                    .child(input_box_styled(
                        &p,
                        input,
                        InputBoxStyle {
                            id: Some("tab-rename-input".into()),
                            ..Default::default()
                        },
                    ))
                    .child(
                        div()
                            .text_size(p.text_metric(rabby_theme::MetricsKey::TextDesc))
                            .line_height(p.text_metric(rabby_theme::MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("topbar.rename_tab_hint"))),
                    ),
            );
        if let Some(message) = dialog.error.clone() {
            body = body.child(
                div()
                    .text_size(p.text_metric(rabby_theme::MetricsKey::TextDesc))
                    .line_height(p.text_metric(rabby_theme::MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        Some(
            Dialog::new("tab-rename-dialog")
                .title(t("topbar.rename_tab"))
                .width(DialogWidth::Small)
                .body(body)
                .footer_items([
                    secondary_button(
                        &p,
                        "tab-rename-cancel",
                        t("common.cancel"),
                        None,
                        cx,
                        |this, window, cx| this.close_tab_rename_dialog(window, cx),
                    ),
                    primary_button(
                        &p,
                        "tab-rename-save",
                        t("common.save"),
                        None,
                        can_save,
                        cx,
                        |this, window, cx| this.submit_tab_rename_dialog(window, cx),
                    ),
                ])
                .on_close(|this, window, cx| this.close_tab_rename_dialog(window, cx))
                .render(&p, vw, vh, cx),
        )
    }

}
