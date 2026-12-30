//! Command bar history, draft submission and the shared quick-command dialog.

use std::collections::BTreeMap;

use super::super::*;

use gpui::{
    App, Context, Window,
};

use crate::i18n::t;
use crate::ipc_client::ConnectionStatus;
use crate::quickbar_logic::{
    encode_command_input, resolve_target,
};
use crate::settings_config::unique_id_from_name;


impl GuiApp {
    pub(crate) fn command_history_prev(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.command_draft(cx);
        if let Some(prev) = self.command_history.previous(&draft) {
            self.set_command_draft(&prev, window, cx);
        }
    }

    pub(crate) fn command_history_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.command_history.next() {
            self.set_command_draft(&next, window, cx);
        }
    }

    pub(crate) fn hide_bottom_bar_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bottom_bar_visible() {
            return;
        }
        if let Some(active_id) = self.active_session_id() {
            let visible = self.quick_commands_store.toggle_visible(&active_id);
            if let Some(session) = self.sessions.get_mut(&active_id) {
                session.bottom_bar_visible = visible;
            }
        }
        self.bottom_menu_open = false;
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

    pub(crate) fn send_command(&mut self, force_all_splits: bool, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.command_draft(cx);
        self.quick_bar.draft = draft.clone();
        if draft.trim().is_empty() {
            return;
        }
        let text = draft.clone();
        if text.trim().is_empty() {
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
        let sent_draft = draft.clone();
        let bytes = encode_command_input(&text);
        let rid = self.ipc.session_input(&active_id, target, &bytes);
        self.track(rid, Pending::SessionInput { session_id: active_id });
        self.command_history.record(&sent_draft);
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
                rabby_ui_kit::QuickChip {
                    id: item.id,
                    label,
                    template: item.command,
                    needs_args,
                    confirm: false,
                    target: None,
                }
            })
            .collect()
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
        let trigger = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("settings.quick_commands.trigger_pattern_placeholder"))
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
        self.subscriptions.push(cx.subscribe_in(
            &trigger,
            window,
            |this, input, event, window, cx| this.on_quick_trigger_event(input, event, window, cx),
        ));
        self.quick_name_input = Some(name);
        self.quick_command_input = Some(command);
        self.quick_trigger_input = Some(trigger);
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
        let (edit_id, name, command, trigger) = match existing {
            Some(c) => {
                let t = crate::quick_commands::CommandTriggerEdit::from_extra(&c.extra);
                (Some(c.id), c.name.unwrap_or_default(), c.command, t)
            }
            None => (None, String::new(), String::new(), Default::default()),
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
                trigger_pattern: trigger.pattern,
                trigger_regex: trigger.regex,
                raw: trigger.raw,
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
                trigger_pattern: String::new(),
                trigger_regex: true,
                raw: false,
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
                trigger_pattern: String::new(),
                trigger_regex: true,
                raw: false,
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
        if let Some(input) = &self.quick_trigger_input {
            input.update(cx, |state, cx| state.set_value(dialog.trigger_pattern.clone(), window, cx));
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
            if dialog.origin == QuickDialogOrigin::Settings || self.settings_ui.is_open() {
                self.focus_root(window, cx);
            } else if self.bottom_bar_visible() {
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
        let trigger_edit = if dialog.origin == QuickDialogOrigin::Settings {
            crate::quick_commands::CommandTriggerEdit {
                pattern: dialog.trigger_pattern.clone(),
                regex: dialog.trigger_regex,
                raw: dialog.raw,
            }
        } else {
            crate::quick_commands::CommandTriggerEdit::default()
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
                if dialog.origin == QuickDialogOrigin::Settings {
                    trigger_edit.apply_to_extra(&mut existing.extra);
                }
                id.clone()
            }
            None => {
                let id = unique_id_from_name(&name, "cmd", |candidate| {
                    existing_ids.iter().any(|existing| existing == candidate)
                });
                let mut extra = BTreeMap::new();
                if dialog.origin == QuickDialogOrigin::Settings {
                    trigger_edit.apply_to_extra(&mut extra);
                }
                group.commands.push(crate::quick_commands::QuickCommandItem {
                    id: id.clone(),
                    name: Some(name),
                    command,
                    description: None,
                    enabled: true,
                    extra,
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
