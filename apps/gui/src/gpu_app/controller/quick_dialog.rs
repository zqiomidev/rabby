//! Command bar history, draft submission and the shared quick-command dialog.

use std::collections::BTreeMap;

use super::super::*;

use gpui::{
    App, Context, Window,
};

use crate::i18n::t;
use crate::ipc_client::ConnectionStatus;
use crate::quickbar_logic::{
    has_serial_line_rhythm, parse_command_template, resolve_newline, resolve_target,
    CommandWrite, COMMAND_HISTORY_CAPACITY,
};
use crate::settings_config::unique_id_from_name;


impl GuiApp {
    /// Per-tab command history key (the active session id, or a fallback bucket
    /// when no session is active). Each tab keeps at most 50 entries in memory.
    pub(crate) fn command_history_key(&self) -> String {
        self.active_session_id()
            .unwrap_or_else(|| "__default__".to_string())
    }

    fn command_history_entry(&mut self, key: &str) -> &mut CommandHistory {
        self.command_histories
            .entry(key.to_string())
            .or_insert_with(|| CommandHistory::with_capacity(COMMAND_HISTORY_CAPACITY))
    }

    pub(crate) fn record_command_history(&mut self, key: &str, command: &str) {
        self.command_history_entry(key).record(command);
    }

    pub(crate) fn command_history_prev(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.command_draft(cx);
        let key = self.command_history_key();
        let previous = self
            .command_history_entry(&key)
            .previous(&draft);
        if let Some(prev) = previous {
            self.set_command_draft(&prev, window, cx);
        }
    }

    pub(crate) fn command_history_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.command_history_key();
        let next = self.command_history_entry(&key).next();
        if let Some(next) = next {
            self.set_command_draft(&next, window, cx);
        }
    }

    /// Collapse the one-shot input area (Esc in the input) and restore focus
    /// to the previous input location (handled by the CommandDock focus layer
    /// closing when the input unmounts). When the input is already collapsed,
    /// fall back to hiding the whole command bar.
    pub(crate) fn hide_bottom_bar_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bottom_bar_visible() {
            return;
        }
        let profile_id = self.quick_profile_id().unwrap_or_default();
        self.bottom_menu_open = false;
        self.dock_dropdown = None;
        if self.quick_commands_store.send_input_visible_for(&profile_id) {
            self.quick_commands_store
                .set_send_input_visible(&profile_id, false);
            self.persist_quick_commands_ui_change(cx);
            self.sync_command_rows(cx);
            self.focus_terminal(window, cx);
            cx.notify();
            return;
        }
        if let Some(active_id) = self.active_session_id() {
            self.set_session_bottom_bar_visible(&active_id, false, cx);
        }
        self.sync_command_rows(cx);
        self.focus_terminal(window, cx);
        cx.notify();
    }

    pub(crate) fn command_draft(&self, cx: &App) -> String {
        self.command_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .or_else(|| Some(self.quick_bar.draft.clone()))
            .unwrap_or_default()
    }

    pub(crate) fn set_command_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.command_input {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        self.quick_bar.draft = text.to_string();
        cx.notify();
    }

    /// Effective connection type + shell hint for a session (used by newline
    /// auto-detection and serial send rhythm).
    fn command_session_context(&self, session_id: &str) -> (Option<String>, Option<String>) {
        let session = self.sessions.get(session_id);
        let connection_type = session
            .map(|session| match session.info.connection_type {
                rabby_protocol::ConnectionType::Local => "local",
                rabby_protocol::ConnectionType::Ssh => "ssh",
                rabby_protocol::ConnectionType::Wsl => "wsl",
                rabby_protocol::ConnectionType::Serial => "serial",
                rabby_protocol::ConnectionType::Telnet => "telnet",
            })
            .map(str::to_string);
        let profile_id = session
            .map(|session| session.info.profile_id.clone())
            .or_else(|| self.active_profile_id())
            .unwrap_or_default();
        let shell_hint = self.profile_meta.get(&profile_id).map(|meta| {
            [
                meta.shell.as_deref().unwrap_or(""),
                meta.shell_program.as_deref().unwrap_or(""),
            ]
            .join(" ")
            .trim()
            .to_string()
        });
        (connection_type, shell_hint)
    }

    fn command_newline_terminator(&self, session_id: &str) -> Vec<u8> {
        let (connection_type, shell_hint) = self.command_session_context(session_id);
        resolve_newline(
            self.quick_commands_store.newline(),
            connection_type.as_deref(),
            shell_hint.as_deref(),
        )
        .to_vec()
    }

    /// Parse a quick-command template using the session's newline detection
    /// and serial rhythm (shared by saved commands and the one-shot input).
    pub(crate) fn parse_command_for_session(
        &self,
        session_id: &str,
        template: &str,
        auto_newline: bool,
    ) -> crate::quickbar_logic::ParsedCommand {
        let terminator = self.command_newline_terminator(session_id);
        let (connection_type, _) = self.command_session_context(session_id);
        let serial = has_serial_line_rhythm(connection_type.as_deref());
        parse_command_template(template, auto_newline, &terminator, serial)
    }

    pub(crate) fn send_session_input_writes(
        &mut self,
        session_id: String,
        target: rabby_protocol::Target,
        writes: Vec<CommandWrite>,
        cx: &mut Context<Self>,
    ) {
        if writes.is_empty() {
            return;
        }
        if writes.iter().all(|write| write.delay_before_ms == 0) {
            for write in writes {
                let rid = self.ipc.session_input(&session_id, target.clone(), &write.bytes);
                self.track(
                    rid,
                    Pending::SessionInput {
                        session_id: session_id.clone(),
                    },
                );
            }
            return;
        }
        cx.spawn(async move |this, cx| {
            for write in writes {
                if write.delay_before_ms > 0 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(write.delay_before_ms))
                        .await;
                }
                let _ = this.update(cx, |app, _cx| {
                    if !matches!(app.connection, ConnectionStatus::Online { .. }) {
                        return;
                    }
                    let rid = app
                        .ipc
                        .session_input(&session_id, target.clone(), &write.bytes);
                    app.track(
                        rid,
                        Pending::SessionInput {
                            session_id: session_id.clone(),
                        },
                    );
                });
            }
        })
        .detach();
    }

    pub(crate) fn send_command(&mut self, force_all_splits: bool, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.command_draft(cx);
        self.quick_bar.draft = draft.clone();
        if draft.trim().is_empty() {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_send"), cx);
            cx.notify();
            return;
        }
        let Some(active_id) = self.active_session_id() else {
            self.notice_warning(t("notices.no_active_session_open_profile"), cx);
            cx.notify();
            return;
        };
        if self
            .sessions
            .get(&active_id)
            .is_some_and(|session| session.pending_open)
        {
            return;
        }
        let target = resolve_target(force_all_splits, self.quick_bar.target.as_ref());
        let cmd_target = match target {
            rabby_protocol::Target::Active => rabby_protocol::Target::Session(active_id.clone()),
            other => other,
        };
        let parsed = self.parse_command_for_session(&active_id, &draft, true);
        if parsed.is_empty() {
            return;
        }
        self.send_session_input_writes(active_id.clone(), cmd_target, parsed.writes, cx);
        let history_key = active_id.clone();
        self.record_command_history(&history_key, &draft);
        if let Some(input) = &self.command_input {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.quick_bar.take_draft();
        self.applied_chip = None;
        cx.notify();
    }

    pub(crate) fn display_quick_chips(&self) -> Vec<rabby_ui_kit::QuickChip> {
        let profile_id = self
            .active_profile_id()
            .or_else(|| self.profiles.selected.clone())
            .unwrap_or_default();
        let commands = if self.profile_is_bindable_session(&profile_id) {
            let profile_group = self.profile_binding_group(&profile_id);
            self.quick_commands_store
                .resolve_commands_for(&profile_id, profile_group.as_deref())
        } else {
            self.quick_commands_store.quick_commands()
        };
        commands
            .into_iter()
            .map(|item| {
                let label = item.name.clone().unwrap_or_else(|| item.id.clone());
                let needs_args = item.command.contains("${");
                let confirm = item
                    .extra
                    .get("confirm")
                    .and_then(serde_yaml::Value::as_bool)
                    .unwrap_or(false);
                rabby_ui_kit::QuickChip {
                    id: item.id,
                    label,
                    template: item.command,
                    needs_args,
                    confirm,
                    target: None,
                    auto_newline: item.auto_newline,
                }
            })
            .collect()
    }

    /// Command group currently displayed for the active session (resolved from
    /// session/profile-group binding or the default fallback).
    pub(crate) fn active_command_group(&self) -> Option<crate::quick_commands::QuickCommandGroup> {
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let file = self.quick_commands_store.profile();
        if self.profile_is_bindable_session(&profile_id) {
            let profile_group = self.profile_binding_group(&profile_id);
            file.resolve_group_for(&profile_id, profile_group.as_deref())
                .cloned()
        } else {
            file.groups
                .iter()
                .find(|group| group.id == file.default_group)
                .or_else(|| file.groups.first())
                .cloned()
        }
    }

    pub(crate) fn quick_profile_id(&self) -> Option<String> {
        self.active_profile_id().or_else(|| self.profiles.selected.clone())
    }

    /// Command group that the bottom command dock is currently showing for the
    /// active session (explicit session binding -> profile group -> default).
    /// Initialize the three shared quick-command dialog inputs and their
    /// event subscriptions (kept out of `gpu_app.rs` for the line budget).
    pub(crate) fn init_quick_dialog_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t("bottom.name_placeholder")));
        let command = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder(t("bottom.command_placeholder"))
        });
        self.subscriptions.push(cx.subscribe_in(
            &name,
            window,
            |this, input, event, window, cx| this.on_quick_name_event(input, event, window, cx),
        ));
        self.subscriptions.push(cx.subscribe_in(
            &command,
            window,
            |this, input, event, window, cx| this.on_quick_command_event(input, event, window, cx),
        ));
        self.quick_name_input = Some(name);
        self.quick_command_input = Some(command);
    }

    pub(crate) fn quick_dialog_group_for_profile(&self, profile_id: &str) -> String {
        let file = self.quick_commands_store.profile();
        if profile_id.is_empty() || !self.profile_is_bindable_session(profile_id) {
            return file.default_group.clone();
        }
        let profile_group = self.profile_binding_group(profile_id);
        file.resolve_group_for(profile_id, profile_group.as_deref())
            .map(|group| group.id.clone())
            .unwrap_or(file.default_group)
    }

    /// Open the shared quick-command dialog from the Settings -> Quick commands
    /// page for a specific command group (same window as the bottom dock).
    pub(crate) fn open_settings_quick_command_dialog(
        &mut self,
        group_id: &str,
        edit_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = edit_id.and_then(|id| {
            self.quick_commands_store
                .profile()
                .groups
                .into_iter()
                .find(|g| g.id == group_id)
                .and_then(|g| g.commands.into_iter().find(|c| c.id == id))
        });
        let (edit_id, name, command, auto_newline) = match existing {
            Some(c) => (
                Some(c.id),
                c.name.unwrap_or_default(),
                c.command,
                c.auto_newline,
            ),
            None => (None, String::new(), String::new(), true),
        };
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                origin: QuickDialogOrigin::Settings,
                group_id: group_id.to_string(),
                edit_id,
                name,
                command,
                auto_newline,
                error: None,
                busy: false,
            },
        );
    }

    pub(crate) fn save_draft_as_quick_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_quick_add_dialog(window, cx);
    }

    /// Open the shared command dialog in add mode for the active session's
    /// command group (used by the command bar's "+ 添加命令" button).
    pub(crate) fn open_quick_add_command_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let group_id = self.quick_dialog_group_for_profile(&profile_id);
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                origin: QuickDialogOrigin::Bottom,
                group_id,
                edit_id: None,
                name: String::new(),
                command: String::new(),
                auto_newline: true,
                error: None,
                busy: false,
            },
        );
    }

    pub(crate) fn open_quick_add_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.command_draft(cx);
        let name: String = if draft.trim().is_empty() {
            String::new()
        } else {
            draft
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(24)
                .collect::<String>()
                .trim()
                .to_string()
        };
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let group_id = self.quick_dialog_group_for_profile(&profile_id);
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                origin: QuickDialogOrigin::Bottom,
                group_id,
                edit_id: None,
                name,
                command: draft,
                auto_newline: true,
                error: None,
                busy: false,
            },
        );
    }

    pub(crate) fn open_quick_edit_dialog(
        &mut self,
        chip_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chip) = self.display_quick_chips().into_iter().find(|c| c.id == chip_id) else {
            return;
        };
        let edit_id = if chip.id.starts_with("builtin:") {
            None
        } else {
            Some(chip.id.clone())
        };
        let profile_id = self.quick_profile_id().unwrap_or_default();
        let group_id = self.quick_dialog_group_for_profile(&profile_id);
        self.open_quick_dialog(
            window,
            cx,
            QuickCommandDialog {
                origin: QuickDialogOrigin::Bottom,
                group_id,
                edit_id,
                name: chip.label,
                command: chip.template,
                auto_newline: chip.auto_newline,
                error: None,
                busy: false,
            },
        );
    }

    pub(crate) fn open_quick_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        dialog: QuickCommandDialog,
    ) {
        if let Some(input) = &self.quick_name_input {
            input.update(cx, |state, cx| state.set_value(dialog.name.clone(), window, cx));
        }
        if let Some(input) = &self.quick_command_input {
            input.update(cx, |state, cx| state.set_value(dialog.command.clone(), window, cx));
        }
        self.quick_dialog = Some(dialog);
        self.bottom_menu_open = false;
        self.focus_quick_name(window, cx);
        cx.notify();
    }

    pub(crate) fn close_quick_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.quick_dialog.take() else {
            return;
        };
        if !self.restore_closed_layer(super::focus::FocusLayer::QuickCommandDialog, window, cx) {
            let profile_id = self.quick_profile_id().unwrap_or_default();
            if dialog.origin == QuickDialogOrigin::Settings || self.settings_ui.is_open() {
                self.focus_root(window, cx);
            } else if self.bottom_bar_visible()
                && self.quick_commands_store.send_input_visible_for(&profile_id)
            {
                self.focus_command_input(window, cx);
            } else {
                self.focus_terminal(window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn submit_quick_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.quick_dialog.clone() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let name = dialog.name.trim().to_string();
        let command = dialog.command.trim().to_string();
        if name.is_empty() || command.is_empty() {
            if let Some(active) = self.quick_dialog.as_mut() {
                active.error = Some(t("notices.quick_fields_required"));
            }
            cx.notify();
            return;
        }
        // Quick commands live in the Core-managed `quick-commands` Profile.
        // The shared dialog edits the group it was opened for and persists
        // through `profile.save` / `profile.create` asynchronously.
        let mut file = self.quick_commands_store.profile();
        let target_group = if file.groups.iter().any(|g| g.id == dialog.group_id) {
            dialog.group_id.clone()
        } else {
            file.default_group.clone()
        };
        let Some(group) = file.groups.iter_mut().find(|g| g.id == target_group) else {
            let msg = t("notices.quick_not_editable");
            if let Some(active) = self.quick_dialog.as_mut() {
                active.busy = false;
                active.error = Some(msg.clone());
            }
            self.notice_warning(msg, cx);
            cx.notify();
            return;
        };
        let existing_ids: Vec<String> = group.commands.iter().map(|c| c.id.clone()).collect();
        let command_id = match &dialog.edit_id {
            Some(id) => {
                let Some(existing) = group.commands.iter_mut().find(|item| &item.id == id) else {
                    let msg = t("notices.quick_not_editable");
                    if let Some(active) = self.quick_dialog.as_mut() {
                        active.busy = false;
                        active.error = Some(msg.clone());
                    }
                    self.notice_warning(msg, cx);
                    cx.notify();
                    return;
                };
                existing.name = Some(name);
                existing.command = command;
                existing.auto_newline = dialog.auto_newline;
                id.clone()
            }
            None => {
                let id = unique_id_from_name(&name, "cmd", |candidate| {
                    existing_ids.iter().any(|existing| existing == candidate)
                });
                group.commands.push(crate::quick_commands::QuickCommandItem {
                    id: id.clone(),
                    name: Some(name),
                    command,
                    description: None,
                    enabled: true,
                    auto_newline: dialog.auto_newline,
                    extra: BTreeMap::new(),
                });
                id
            }
        };
        let origin = dialog.origin;
        if let Some(active) = self.quick_dialog.as_mut() {
            active.busy = true;
            active.error = None;
        }
        let _ = window;
        self.commit_quick_commands_profile(
            file,
            QuickCommandsSaveAction::Dialog { origin, command_id },
            cx,
        );
        cx.notify();
    }
}
