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
    /// Apply per-profile command-bar preferences to all open sessions (the
    /// expanded state is remembered per terminal Profile in the quick-commands
    /// Profile `ui.expanded_profiles`, docs/03 §5).
    pub(crate) fn apply_session_ui_state(&mut self) {
        let ids: Vec<String> = self.sessions.keys().cloned().collect();
        for id in ids {
            self.apply_session_ui_state_for(&id);
        }
    }

    pub(crate) fn apply_session_ui_state_for(&mut self, session_id: &str) {
        let Some(session) = self.sessions.get(session_id) else {
            return;
        };
        let pending = session.pending_open;
        let profile_id = session.info.profile_id.trim().to_string();
        let visible = self.quick_commands_store.visible_for(&profile_id);
        if !pending {
            if let Some(session) = self.sessions.get_mut(session_id) {
                session.bottom_bar_visible = visible;
            }
        }
    }

    /// Update the active Profile's command-bar expanded state. Every open
    /// session backed by the same Profile follows immediately; persistence
    /// goes through the quick-commands Profile (`ui.expanded_profiles`).
    pub(crate) fn set_session_bottom_bar_visible(
        &mut self,
        session_id: &str,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(profile_id) = self
            .sessions
            .get(session_id)
            .map(|session| session.info.profile_id.trim().to_string())
            .filter(|id| !id.is_empty())
        else {
            return;
        };
        if self.quick_commands_store.visible_for(&profile_id) == visible {
            self.sync_bottom_bar_visibility_from_profile();
            return;
        }
        self.quick_commands_store.set_visible(&profile_id, visible);
        self.persist_quick_commands_ui_change(cx);
    }

    /// Per-profile command-bar preferences survive closing a session; only the
    /// closed tab's in-memory command history is released.
    pub(crate) fn forget_session_ui_state(&mut self, session_id: &str, _cx: &mut Context<Self>) {
        self.command_histories.remove(session_id);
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
