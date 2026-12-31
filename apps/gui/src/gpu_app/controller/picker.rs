//! Profile picker items, quick-connect/profile creation and chip actions.

use super::super::*;
use std::collections::HashSet;

use gpui::{
    Context, Window,
};
use rabby_protocol::{
    ProfileSummary,
    Target,
};
use rabby_ui_kit::{
    PickerGroup, PickerItem, PickerQuickItem, PickerRow,
};

use crate::i18n::{t, t_args};
use crate::ipc_client::ConnectionStatus;
use crate::profile_parse::{
    parse_global_profiles_ui, ProfileMeta,
};


impl GuiApp {
    pub(crate) fn open_profile_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Keep any open settings page (e.g. Connections) mounted underneath the
        // picker; closing the picker returns to the same page.
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        // Refresh from Core so deferred auto-detected Profiles (WSL) show up.
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.profile_list();
            self.track(rid, Pending::Profiles);
        }
        self.rebuild_picker_items();
        self.picker.set_query("");
        self.refresh_quick_picker_items();
        self.picker.open();
        self.profile_picker_open = true;
        self.bottom_menu_open = false;
        if let Some(input) = &self.picker_input {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.focus_picker_input(window, cx);
        cx.notify();
    }

    pub(crate) fn close_profile_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker.close();
        self.profile_picker_open = false;
        if !self.restore_closed_layer(super::focus::FocusLayer::ProfilePicker, window, cx) {
            if self.settings_ui.is_open() {
                self.focus_root(window, cx);
            } else if self.terminal_focus.is_some() {
                self.focus_terminal(window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn clear_recent_profiles(&mut self) {
        self.recent_profiles.clear();
        self.rebuild_picker_items();
    }

    pub(crate) fn rebuild_picker_items(&mut self) {
        let global_owned = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.global_doc.as_ref().map(|d| d.content.clone()));
        let ui = parse_global_profiles_ui(global_owned.as_deref().unwrap_or(""));
        let blacklist: HashSet<&str> = ui.blacklist.iter().map(String::as_str).collect();
        let show_recent = ui.show_recent.max(0) as usize;
        let mut items: Vec<PickerItem> = Vec::new();
        // Tabby keeps recent entries in their own group and also leaves them in
        // their normal group (the screenshot shows `ubuntu` under 最近 and PC).
        for (weight, id) in self.recent_profiles.iter().take(show_recent).enumerate() {
            if blacklist.contains(id.as_str()) {
                continue;
            }
            let Some(summary) = self.profile_summaries.iter().find(|p| p.id == *id) else {
                continue;
            };
            if is_platform_duplicate_bash(&summary.id) {
                continue;
            }
            if !ui.show_builtin && self.summary_is_builtin(summary) {
                continue;
            }
            let Some(mut item) = self.build_picker_item_for_id(id) else {
                continue;
            };
            item.group = PickerGroup::Recent;
            item.group_label.clear();
            item.weight = weight as i32;
            items.push(item);
        }
        for summary in &self.profile_summaries {
            if is_platform_duplicate_bash(&summary.id) || blacklist.contains(summary.id.as_str()) {
                continue;
            }
            if !ui.show_builtin && self.summary_is_builtin(summary) {
                continue;
            }
            items.push(self.build_picker_item(summary));
        }
        // Synthetic built-in entries: the profile selector mirrors the
        // Connections page's built-in template rows. Selecting one opens the
        // "New config" modal pre-filled with that template instead of trying
        // to connect with empty endpoints.
        if ui.show_builtin {
            for template in connections::BUILTIN_TEMPLATES {
                if blacklist.contains(template.id) {
                    continue;
                }
                items.push(PickerItem {
                    id: template.id.to_string(),
                    name: t(template.name_key),
                    badge: template.badge.to_string(),
                    group: PickerGroup::Builtin,
                    group_label: String::new(),
                    favorite: false,
                    status: "ok".into(),
                    description: String::new(),
                    free_input: None,
                    weight: 0,
                });
            }
        }
        self.picker.set_items(items);
    }

    pub(crate) fn summary_is_builtin(&self, summary: &ProfileSummary) -> bool {
        summary.auto
            || self
                .profile_meta
                .get(&summary.id)
                .and_then(|m| m.path.as_deref())
                .is_some_and(|path| {
                    path.starts_with("builtin://") || path.starts_with("auto://")
                })
    }

    pub(crate) fn build_picker_item_for_id(&self, id: &str) -> Option<PickerItem> {
        let summary = self.profile_summaries.iter().find(|p| p.id == id)?;
        Some(self.build_picker_item(summary))
    }

    pub(crate) fn build_picker_item(&self, summary: &ProfileSummary) -> PickerItem {
        let meta = self.profile_meta.get(&summary.id);
        let conn = self.connection_info.get(&summary.id);
        let badge = meta
            .and_then(|m| m.badge())
            .map(str::to_string)
            .unwrap_or_else(|| entry_badge_for_kind(&summary.kind).to_string());
        let (group, group_label) = self.picker_group_for(summary, meta);
        PickerItem {
            id: summary.id.clone(),
            name: summary.name.clone(),
            badge,
            group,
            group_label,
            favorite: summary.favorite || self.profiles.favorites.contains(&summary.id),
            status: if summary.diagnostic_error_count > 0 {
                "error".into()
            } else if summary.diagnostic_warning_count > 0 {
                "warning".into()
            } else {
                "ok".into()
            },
            description: self.picker_item_description(&summary.id, meta, conn),
            free_input: conn.and_then(quick_connect::quick_connect_string),
            weight: 0,
        }
    }

    pub(crate) fn picker_group_for(
        &self,
        summary: &ProfileSummary,
        meta: Option<&ProfileMeta>,
    ) -> (PickerGroup, String) {
        let origin = crate::config_file_edit::profile_origin(
            &summary.id,
            summary.auto,
            meta.and_then(|m| m.path.as_deref()),
        );
        match origin {
            crate::config_file_edit::ConnectionOrigin::AutoSsh => (
                PickerGroup::Ssh,
                t("connections.group_ssh_config"),
            ),
            crate::config_file_edit::ConnectionOrigin::User => {
                if summary.favorite || self.profiles.favorites.contains(&summary.id) {
                    return (PickerGroup::Favorites, String::new());
                }
                if let Some(group_id) = meta
                    .and_then(|m| m.group.as_deref())
                    .map(str::trim)
                    .filter(|g| !g.is_empty())
                {
                    if let Some(path) = self.profile_group_path(group_id) {
                        return (PickerGroup::Local, path);
                    }
                }
                (PickerGroup::Ungrouped, String::new())
            }
            _ => (PickerGroup::Builtin, String::new()),
        }
    }

    pub(crate) fn picker_item_description(
        &self,
        id: &str,
        meta: Option<&ProfileMeta>,
        conn: Option<&quick_connect::ProfileConnection>,
    ) -> String {
        if let Some(meta) = meta {
            if let Some(host) = &meta.host {
                let kind = meta.connection_type.as_deref();
                if kind == Some("serial") {
                    if let Some(device) = conn.and_then(|c| c.device.as_deref()) {
                        return device.to_string();
                    }
                }
                let port = conn.and_then(|c| c.port).or(meta.port);
                if let Some(port) = port {
                    let default_port = if kind == Some("telnet") { 23 } else { 22 };
                    if port != default_port {
                        return format!("{host}:{port}");
                    }
                }
                return host.clone();
            }
            if let Some(shell) = &meta.shell {
                return shell.clone();
            }
            if let Some(program) = &meta.shell_program {
                return program.clone();
            }
        }
        if let Some(conn) = conn {
            if let Some(device) = &conn.device {
                return device.clone();
            }
            if let Some(host) = &conn.host {
                if let Some(port) = conn.port {
                    if port != 22 && port != 23 {
                        return format!("{host}:{port}");
                    }
                }
                return host.clone();
            }
        }
        id.to_string()
    }

    /// Build the localized `连接到 "<输入>"...` rows for the current query;
    /// the detected default provider is listed first (SSH unless the query
    /// looks like a serial device / has a `telnet ` prefix).
    pub(crate) fn refresh_quick_picker_items(&mut self) {
        let query = self.picker.query.trim().to_string();
        let global_owned = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.global_doc.as_ref().map(|d| d.content.clone()));
        let configured = parse_global_profiles_ui(global_owned.as_deref().unwrap_or(""))
            .default_quick_connect;
        let configured_kind = match configured.as_deref() {
            Some("telnet") => quick_connect::QuickKind::Telnet,
            Some("serial") => quick_connect::QuickKind::Serial,
            _ => quick_connect::QuickKind::Ssh,
        };
        let default_kind = if query.is_empty() {
            configured_kind
        } else if query.starts_with("ssh ")
            || query.starts_with("ssh://")
            || query.starts_with("telnet ")
            || query.starts_with("telnet://")
            || query.starts_with("serial:")
            || query.starts_with("COM")
        {
            quick_connect::default_quick_kind(&query)
        } else {
            match quick_connect::default_quick_kind(&query) {
                // A bare serial device looks distinct enough to win over the
                // configured default; a bare `user@host` follows it.
                quick_connect::QuickKind::Serial => quick_connect::QuickKind::Serial,
                _ => configured_kind,
            }
        };
        let mut order = vec![default_kind];
        for kind in [
            quick_connect::QuickKind::Ssh,
            quick_connect::QuickKind::Serial,
            quick_connect::QuickKind::Telnet,
        ] {
            if kind != default_kind {
                order.push(kind);
            }
        }
        let pattern = t("quick.connect_to").replace("%{query}", "%s");
        let items = order
            .into_iter()
            .map(|kind| {
                let label = match kind {
                    quick_connect::QuickKind::Ssh => t("connection.kind_ssh"),
                    quick_connect::QuickKind::Serial => t("connection.kind_serial"),
                    quick_connect::QuickKind::Telnet => t("connection.kind_telnet"),
                };
                PickerQuickItem {
                    id: format!("quick:{}", kind.as_str()),
                    title_pattern: pattern.clone(),
                    description: format!("({label})"),
                    kind: kind.as_str().to_string(),
                }
            })
            .collect();
        self.picker.set_quick_items(items);
    }

    pub(crate) fn confirm_picker_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = match self.picker.selected_row() {
            Some(PickerRow::Profile(item)) => PickerRowSelection::Profile(item.id.clone()),
            Some(PickerRow::Quick(item)) => PickerRowSelection::Quick {
                kind: item.kind.clone(),
                query: self.picker.query.clone(),
            },
            None => return,
        };
        self.close_profile_picker(window, cx);
        match selected {
            PickerRowSelection::Profile(profile_id) => {
                self.open_picked_profile(profile_id, window, cx)
            }
            PickerRowSelection::Quick { kind, query } => {
                self.quick_connect_from_picker(kind, query, cx)
            }
        }
    }

    /// Open a Profile chosen from the selector: auto-detected serial Profiles
    /// (and serial Profiles without a baud rate) first show the baud selector;
    /// everything else goes straight to `session.open`. The synthetic built-in
    /// Telnet template row opens the New config modal instead.
    pub(crate) fn open_picked_profile(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if connections::builtin_template_by_id(&profile_id).is_some() {
            self.open_builtin_template_by_id(&profile_id, window, cx);
            return;
        }
        if self.needs_baud_dialog_for_profile(&profile_id) {
            self.request_serial_baud_for_profile(&profile_id, cx);
            return;
        }
        self.open_session_for_profile(&profile_id, cx);
    }

    pub(crate) fn needs_baud_dialog_for_profile(&self, profile_id: &str) -> bool {
        let summary = self.profile_summaries.iter().find(|p| p.id == profile_id);
        let is_serial = self
            .profile_meta
            .get(profile_id)
            .and_then(|m| m.connection_type.as_deref())
            == Some("serial")
            || self.connection_info.get(profile_id).and_then(|c| c.kind)
                == Some(quick_connect::QuickKind::Serial)
            || summary.is_some_and(|s| s.id.starts_with("auto-serial-"));
        if !is_serial {
            return false;
        }
        if summary.is_some_and(|s| s.auto) {
            // Tabby semantics: auto-detected serial entries have no saved baud.
            return true;
        }
        match self.connection_info.get(profile_id) {
            Some(conn) => conn.baud_rate.is_none(),
            // User serial Profiles require `baud_rate` in the schema; if the
            // document is not loaded yet, let Core connect directly.
            None => false,
        }
    }

    pub(crate) fn request_serial_baud_for_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_open"), cx);
            return;
        }
        let rid = self.ipc.profile_read(profile_id);
        self.track(
            rid,
            Pending::SerialBaudFetch {
                profile_id: profile_id.to_string(),
            },
        );
        cx.notify();
    }

    pub(crate) fn quick_connect_from_picker(
        &mut self,
        kind: String,
        query: String,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = quick_connect::QuickKind::from_str(&kind) else {
            return;
        };
        let Some(quick) = quick_connect::parse_quick_connect_as(&query, kind) else {
            self.notice_error(t_args("quick.parse_failed", &[("query", query)]), cx);
            return;
        };
        if quick.kind == quick_connect::QuickKind::Serial && quick.baud_rate.is_none() {
            let device = quick.device.clone().unwrap_or_default();
            if device.is_empty() {
                self.notice_error(t("connection.serial_no_device"), cx);
                return;
            }
            self.open_baud_dialog(connection_dialogs::BaudDialog::new_quick(device), cx);
            return;
        }
        self.begin_quick_connect(quick, cx);
    }

    /// Reuse an existing writable user Profile matching host/port/user/device,
    /// otherwise create one through Core `profile.create` and open it.
    pub(crate) fn begin_quick_connect(
        &mut self,
        quick: quick_connect::QuickConnect,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_open"), cx);
            return;
        }
        if let Some(existing) = self.find_reusable_quick_profile(&quick) {
            self.open_session_for_profile(&existing, cx);
            return;
        }
        self.submit_profile_draft(quick_connect::ProfileDraft::Quick(quick), cx);
    }

    pub(crate) fn find_reusable_quick_profile(&self, quick: &quick_connect::QuickConnect) -> Option<String> {
        for summary in &self.profile_summaries {
            if summary.auto {
                continue;
            }
            if self
                .profile_meta
                .get(&summary.id)
                .and_then(|m| m.path.as_deref())
                .is_some_and(|path| path.starts_with("builtin://"))
            {
                continue;
            }
            if let Some(conn) = self.connection_info.get(&summary.id) {
                if quick_connect::matches_quick(conn, quick) {
                    return Some(summary.id.clone());
                }
            }
        }
        None
    }

    pub(crate) fn submit_profile_draft(
        &mut self,
        draft: quick_connect::ProfileDraft,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("notices.daemon_offline_open"), cx);
            return;
        }
        // A baud-confirmed auto serial device may already have a matching
        // writable `serial-<port>` user Profile (same device + baud).
        if let quick_connect::ProfileDraft::SerialFromAuto {
            device, baud_rate, ..
        } = &draft
        {
            let quick = quick_connect::QuickConnect::serial(device.clone(), *baud_rate);
            if let Some(existing) = self.find_reusable_quick_profile(&quick) {
                self.open_session_for_profile(&existing, cx);
                return;
            }
        }
        let existing: HashSet<String> = self
            .profile_summaries
            .iter()
            .map(|summary| summary.id.clone())
            .collect();
        let base_id = quick_connect::ProfileDraft::base_id(&draft);
        let profile_id = quick_connect::unique_profile_id(&base_id, &existing);
        let content = quick_connect::ProfileDraft::yaml_for_id(&draft, &profile_id);
        let rid = self.ipc.profile_create(&profile_id, &content);
        self.track(
            rid,
            Pending::ProfileCreate {
                profile_id,
                attempt: 1,
                draft,
            },
        );
        cx.notify();
    }

    pub(crate) fn on_chip_click(&mut self, chip_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chip) = self.display_quick_chips().into_iter().find(|c| c.id == chip_id) else {
            return;
        };
        let is_builtin = chip.id.starts_with("builtin:");
        // Templates with arguments or a confirm flag need review/input first.
        if chip.needs_args || chip.template.contains("${") || chip.confirm {
            let template = chip.template.clone();
            let profile_id = self.quick_profile_id().unwrap_or_default();
            if !self.quick_commands_store.send_input_visible_for(&profile_id) {
                self.quick_commands_store
                    .set_send_input_visible(&profile_id, true);
                self.persist_quick_commands_ui_change(cx);
            }
            self.quick_bar.draft = template.clone();
            self.applied_chip = if is_builtin { None } else { Some(chip_id) };
            if let Some(input) = &self.command_input {
                input.update(cx, |state, cx| state.set_value(template, window, cx));
            }
            self.focus_command_input(window, cx);
            cx.notify();
            return;
        }
        // Plain quick command: send parsed writes through the GUI Core client
        // (`source=gui`).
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
        let command = chip.template.clone();
        if command.trim().is_empty() {
            return;
        }
        let target = chip.target.clone().unwrap_or(Target::Active);
        let cmd_target = match target {
            Target::Active => Target::Session(active_id.clone()),
            other => other,
        };
        let parsed = self.parse_command_for_session(&active_id, &command, chip.auto_newline);
        if parsed.is_empty() {
            return;
        }
        self.send_session_input_writes(
            active_id.clone(),
            cmd_target,
            parsed.writes,
            cx,
        );
        let history_key = active_id.clone();
        self.record_command_history(&history_key, &command);
        self.applied_chip = None;
        cx.notify();
    }
}

fn entry_badge_for_kind(kind: &str) -> &'static str {
    match kind {
        "ssh" => "SSH",
        "wsl" => "WSL",
        "serial" => "SERIAL",
        "telnet" => "TELNET",
        "powershell" | "pwsh" => "PWSH",
        "local" => "LOCAL",
        _ => "TERM",
    }
}
