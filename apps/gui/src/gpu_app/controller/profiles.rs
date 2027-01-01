//! Profile list handling, default/startup open, Profile document handling and Core events.

use super::super::*;
use std::collections::HashSet;

use gpui::{
    Context, Window,
};
use rabby_protocol::{
    Event, ProfileDocument, ProfileSummary, SessionState,
};

use crate::i18n::{apply_locale, t, t_args};
use crate::ipc_client::ConnectionStatus;
use crate::keymap::KeymapBindings;
use crate::profile_parse::{
    is_terminal_kind, parse_profile_meta, parse_serial_transport_config,
    serial_session_transport_changed,
};
use crate::quickbar_logic::{
    add_quick_command_yaml as append_quick_command,
    update_quick_command_yaml,
};
use crate::workspace_config::parse_global_settings;
use crate::settings_config::{
    parse_extra_settings, ExtraSettings,
};


impl GuiApp {
    pub(crate) fn handle_profiles(&mut self, list: Vec<ProfileSummary>, cx: &mut Context<Self>) {
        let terminal_profiles: Vec<ProfileSummary> = list
            .iter()
            .filter(|p| is_terminal_kind(&p.kind))
            .cloned()
            .collect();
        let theme_profiles: Vec<String> = list
            .iter()
            .filter(|p| p.kind == "theme")
            .map(|p| p.id.clone())
            .collect();
        let previous_selected = self.profiles.selected.clone();
        let favorites = self.profiles.favorites.clone();
        self.profiles.favorites = favorites;
        self.profiles.set_profiles(terminal_profiles.clone());
        if let Some(selected) = previous_selected {
            if self.profiles.profiles.iter().any(|e| e.summary.id == selected) {
                self.profiles.select(Some(&selected));
            } else {
                self.profiles.select(None);
            }
        }
        if self.profiles.selected.is_none() {
            if let Some(first) = self.profiles.profiles.first() {
                let id = first.summary.id.clone();
                self.profiles.select(Some(&id));
            }
        }
        self.profile_summaries = terminal_profiles;
        let terminal_ids: HashSet<String> = self
            .profile_summaries
            .iter()
            .map(|p| p.id.clone())
            .collect();
        self.connection_info
            .retain(|id, _| terminal_ids.contains(id));
        self.profile_meta.retain(|id, _| {
            id == "global"
                || self.profiles.profiles.iter().any(|e| &e.summary.id == id)
                || self.theme_registry.get(id).is_some() && theme_profiles.contains(id)
        });
        let missing: Vec<String> = self
            .profiles
            .profiles
            .iter()
            .filter(|e| !self.profile_meta.contains_key(&e.summary.id))
            .map(|e| e.summary.id.clone())
            .collect();
        for profile_id in missing {
            let rid = self.ipc.profile_read(&profile_id);
            self.track(rid, Pending::ProfileMeta { id: profile_id });
        }
        // Always reload theme documents so user themes (including user
        // overrides of built-in theme ids and freshly imported/saved themes)
        // stay in sync with Core; invalid documents fail registration silently.
        for theme_id in theme_profiles {
            let already_pending = self.pending.values().any(|pending| {
                matches!(pending, Pending::ThemeDoc { id } if id == &theme_id)
            });
            if !already_pending {
                let rid = self.ipc.profile_read(&theme_id);
                self.track(rid, Pending::ThemeDoc { id: theme_id });
            }
        }
        self.rebuild_picker_items();
        if let Some(selected) = self.active_profile_id().or_else(|| self.profiles.selected.clone()) {
            self.apply_meta_for_profile(&selected);
        }
        self.profiles_loaded = true;
        self.refresh_theme(cx);
        self.maybe_restore_startup_sessions(cx);
    }

    /// Profile opened on startup and by the top-bar `+` button: the configured
    /// `workspace.default_profile` when it still exists, otherwise a concrete
    /// detected local shell, otherwise the first discovered terminal.
    pub(crate) fn resolve_default_profile(&self) -> Option<String> {
        if let Some(id) = self.settings.layout.default_profile.as_deref() {
            if !is_platform_duplicate_bash(id)
                && self.profile_summaries.iter().any(|p| p.id == id)
            {
                return Some(id.to_string());
            }
        }
        if let Some(id) = self.preferred_concrete_shell_profile() {
            return Some(id);
        }
        self.profile_summaries.first().map(|p| p.id.clone())
    }

    /// Concrete shell profile used when no default terminal is configured.
    pub(crate) fn preferred_concrete_shell_profile(&self) -> Option<String> {
        let has = |id: &str| self.profile_summaries.iter().any(|p| p.id == id);
        #[cfg(windows)]
        let candidates: &[&str] = &[
            "auto-shell-powershell",
            "auto-shell-pwsh",
            "auto-shell-cmd",
            "windows-pwsh",
            "git-bash",
            "local-bash",
        ];
        #[cfg(not(windows))]
        let candidates: &[&str] = &[
            "auto-shell-zsh",
            "auto-shell-fish",
            "local-bash",
            "git-bash",
            "auto-shell-pwsh",
            "windows-pwsh",
        ];
        candidates
            .iter()
            .find(|id| has(id))
            .map(|id| (*id).to_string())
    }

    /// Persist the currently open session profiles (tab order) into
    /// `workspace.open_profiles` so the next GUI start can reconnect them.
    pub(crate) fn sync_open_profiles(&mut self, cx: &mut Context<Self>) {
        if !self.settings_loaded || self.global_doc.is_none() || !self.sessions_synced {
            return;
        }
        // Wait for a batch of startup/session-open responses so we do not
        // overwrite the saved list with a partial set while restoring.
        if self
            .pending
            .values()
            .any(|p| matches!(p, Pending::SessionOpen { .. }))
        {
            return;
        }
        let open: Vec<String> = self
            .tab_bar
            .tabs
            .iter()
            .filter_map(|tab| {
                self.sessions
                    .get(&tab.session_id)
                    .filter(|session| !session.pending_open)
                    .map(|session| session.info.profile_id.clone())
            })
            .collect();
        if self.settings.layout.open_profiles == open {
            return;
        }
        self.settings.layout.open_profiles = open;
        self.mark_settings_dirty();
        self.save_settings_now(cx);
    }

    /// On the first connection, restore the sessions recorded in
    /// `workspace.open_profiles` (falling back to the default terminal). Waits
    /// for profiles, settings and the initial session list so sessions that
    /// are already alive in Core are adopted instead of duplicated.
    pub(crate) fn maybe_restore_startup_sessions(&mut self, cx: &mut Context<Self>) {
        if self.startup_open_checked
            || !self.settings_loaded
            || !self.profiles_loaded
            || !self.sessions_synced
        {
            return;
        }
        if self.pending.values().any(|p| {
            matches!(
                p,
                Pending::SessionOpen { .. } | Pending::SessionOpenDirectory { .. }
            )
        }) {
            return;
        }
        self.startup_open_checked = true;
        if !self.pending_open_directories.is_empty() {
            let dirs: Vec<String> = self.pending_open_directories.drain(..).collect();
            for dir in dirs {
                self.open_terminal_in_directory(dir, cx);
            }
            self.sync_open_profiles(cx);
            return;
        }
        if !self.sessions.is_empty() {
            // Core already holds sessions (e.g. GUI was restarted while Core
            // kept running): adopt them and mirror their profiles.
            self.sync_open_profiles(cx);
            return;
        }
        let existing: HashSet<String> =
            self.profile_summaries.iter().map(|p| p.id.clone()).collect();
        let desired = startup_desired_profiles(
            self.settings.restore_sessions,
            &self.settings.layout.open_profiles,
            &existing,
            self.resolve_default_profile().as_deref(),
        );
        for profile_id in desired {
            self.open_session_for_profile_inner(&profile_id, false, cx);
        }
    }

    pub(crate) fn open_default_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(profile_id) = self.resolve_default_profile() {
            self.profile_picker_open = false;
            self.profiles.select(Some(&profile_id));
            self.open_session_for_profile(&profile_id, cx);
        } else {
            self.open_profile_picker(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn handle_profile_document(&mut self, doc: ProfileDocument, pending: Pending, cx: &mut Context<Self>) {
        let mut meta = parse_profile_meta(&doc.content);
        meta.custom_icon_svg = doc.icon_svg.clone();
        meta.path = Some(doc.path.clone());
        let doc_id = doc.id.clone();
        if doc_id != "global" {
            let conn = quick_connect::parse_profile_connection(&doc.content);
            if conn.kind.is_some() {
                self.connection_info.insert(doc_id.clone(), conn);
            } else {
                self.connection_info.remove(&doc_id);
            }
        }
        let preserve_local = self.settings_loaded
            && (self.settings_ui.desired_content.is_some() || self.settings_save_in_flight);
        if doc_id == "global" && !preserve_local {
            let parsed = parse_global_settings(&doc.content);
            // Hot-switch UI language without restart (docs/11-i18n.md).
            apply_locale(parsed.locale.as_deref());
            self.sync_tray_labels();
            self.settings.highlights = parsed.highlights.clone();
            self.settings.highlights_enabled = parsed.highlights_enabled;
            self.settings.session_logging_enabled = parsed.session_logging_enabled;
            self.sync_session_logging_feature_gate();
            self.settings.highlight_groups = parsed.highlight_groups.clone();
            self.settings.highlight_default_group = parsed.highlight_default_group.clone();
            self.settings.highlight_default_name = parsed.highlight_default_name.clone();
            self.settings.highlight_disabled_groups = parsed.highlight_disabled_groups.clone();
            self.settings.highlight_disabled_sessions = parsed.highlight_disabled_sessions.clone();
            self.settings.highlight_enabled_profiles = parsed.highlight_enabled_profiles.clone();
            self.settings.highlight_bindings = parsed.highlight_bindings.clone();
            self.settings.auto_update = parsed.auto_update;
            self.highlight_cache.invalidate();
            self.keymap_bindings = KeymapBindings::from_profile(
                &parsed.keymap_bindings,
                &parsed.keymap_disabled_bindings,
            );
            let extra: ExtraSettings = parse_extra_settings(&doc.content);
            self.theme_light = extra.theme_light;
            self.theme_mode = extra.theme_mode;
            self.density = extra.density;
            self.ui_scale = extra.ui_scale;
            self.close_behavior = extra.close_behavior;
            self.exit_daemon_on_gui_close = extra.exit_daemon_on_gui_close;
            self.show_fps = extra.show_fps;
            self.show_tab_icons = extra.show_tab_icons;
            self.terminal_ui = extra.terminal;
            self.wasm_defaults = extra.wasm_defaults;
            self.base_theme_id = parsed
                .theme
                .clone()
                .unwrap_or_else(|| "graphite-dark".to_string());
        }
        self.profile_meta.insert(doc_id.clone(), meta.clone());
        if meta.serial_transport.is_some() {
            // Backfill the open-session baseline once the Profile metadata
            // arrives, but only for sessions opened at this exact revision.
            for session in self.sessions.values_mut() {
                if session.info.profile_id == doc_id
                    && session.serial_transport.is_none()
                    && session.info.profile_revision != 0
                    && session.info.profile_revision == doc.revision
                {
                    session.serial_transport = meta.serial_transport.clone();
                }
            }
        }
        if let Some(summary) = self.profile_summaries.iter_mut().find(|p| p.id == doc_id) {
            summary.favorite = summary.favorite || meta.favorite;
        }
        if let Some(entry) = self.profiles.profiles.iter_mut().find(|e| e.summary.id == doc_id) {
            entry.summary.favorite = entry.summary.favorite || meta.favorite;
            if entry.group.is_none() {
                if let Some(tag) = meta.tags.first() {
                    entry.group = Some(tag.clone());
                }
            }
        }
        // Keep the resolved theme list in sync with the actual document.
        if let Some(theme_id) = &meta.theme {
            if self.theme_registry.get(theme_id).is_none() && doc_id == "global" {
                // Unknown custom theme: keep builtin fallback silently.
                let _ = theme_id;
            }
        }

        match pending {
            Pending::GlobalRead => {
                let was_loaded = self.settings_loaded;
                let changed = self
                    .global_doc
                    .as_ref()
                    .map(|old| old.content != doc.content || old.revision != doc.revision)
                    .unwrap_or(true);
                if !was_loaded {
                    self.settings_loaded = true;
                    self.apply_global_content_locally(&doc.content, cx);
                    self.sync_settings_ui_from_doc();
                    self.global_doc = Some(doc);
                    // Delayed automatic update check after startup (controlled
                    // by `app.auto_update`; never blocks the UI).
                    self.schedule_auto_update_check(cx);
                } else {
                    let preserve = self.settings_ui.desired_content.is_some()
                        || self.settings_save_in_flight;
                    if !preserve {
                        self.global_doc = Some(doc.clone());
                        if changed {
                            self.apply_global_content_locally(&doc.content, cx);
                            self.settings_ui.desired_content = None;
                            self.settings_ui.save_status = settings::SaveStatus::Idle;
                            self.sync_settings_ui_from_doc();
                        }
                    }
                    // While local edits are pending/in-flight keep the local
                    // document; a read response may be stale relative to the
                    // optimistic content.
                }
                if self.settings_dirty {
                    self.save_settings_now(cx);
                }
                self.maybe_restore_startup_sessions(cx);
            }
            Pending::ResetDefaultsFetch { attempt } => {
                let template = crate::workspace_config::default_global_template();
                let builtin = doc.path.starts_with("builtin://");
                self.settings_ui.desired_content = None;
                self.settings_save_in_flight = true;
                self.settings_ui.save_status = settings::SaveStatus::Saving;
                self.settings_ui.save_error = None;
                let rid = if builtin {
                    self.ipc.profile_create("global", &template)
                } else {
                    self.ipc.profile_save("global", doc.revision, &template)
                };
                self.track(
                    rid,
                    Pending::ResetDefaultsSave {
                        attempt,
                        created: builtin,
                    },
                );
                cx.notify();
            }
            Pending::GlobalSave { .. } | Pending::GlobalCreate { .. } => {}
            Pending::QuickCommandsRead => {
                self.handle_quick_commands_document(doc, cx);
            }
            Pending::TriggersRead => {
                self.handle_triggers_document(doc, cx);
            }
            Pending::ThemeDoc { id } => {
                let _ = self.theme_registry.register_yaml(&doc.content);
                let base = self.resolve_base_theme_id();
                let active_override = self
                    .active_profile_id()
                    .and_then(|profile_id| self.profile_meta.get(&profile_id))
                    .and_then(|meta| meta.theme.clone());
                if id == self.base_theme_id
                    || id == self.theme_id
                    || id == base
                    || self.theme_light.as_deref() == Some(id.as_str())
                    || active_override.as_deref() == Some(id.as_str())
                {
                    self.theme_id.clear();
                    self.refresh_theme(cx);
                }
                self.rebuild_picker_items();
            }
            Pending::ThemeImportConflictFetch { theme, target_id } => {
                self.on_theme_import_conflict_document(theme, target_id, doc, cx);
            }
            Pending::SerialBaudFetch { profile_id } => {
                let conn = quick_connect::parse_profile_connection(&doc.content);
                let device = conn
                    .device
                    .clone()
                    .or_else(|| self.connection_info.get(&profile_id).and_then(|c| c.device.clone()));
                match device {
                    Some(device) => {
                        let name = conn
                            .name
                            .clone()
                            .unwrap_or_else(|| self.profile_display_name(&profile_id));
                        let dialog = connection_dialogs::BaudDialog::new_auto(
                            profile_id,
                            doc.content.clone(),
                            device,
                            name,
                        );
                        self.open_baud_dialog(dialog, cx);
                    }
                    None => self.notice_error(t("connection.serial_no_device"), cx),
                }
            }
            Pending::SerialBaudChangeFetch {
                session_id,
                profile_id,
                baud_rate,
            } => {
                // Patch only `connection.baud_rate` (comments and every other
                // field preserved), then save via Core; the save completion
                // reopens this serial session so the adapter binds the new baud.
                let conn = quick_connect::parse_profile_connection(&doc.content);
                let current = conn.baud_rate;
                if current == Some(baud_rate) {
                    self.pending_focus = Some(FocusTarget::Terminal);
                    cx.notify();
                } else if !matches!(self.connection, ConnectionStatus::Online { .. }) {
                    self.notice_error(t("notices.daemon_offline_read_profile"), cx);
                    self.pending_focus = Some(FocusTarget::Terminal);
                } else {
                    let read_only = doc.path.starts_with("auto://")
                        || doc.path.starts_with("builtin://")
                        || self
                            .profile_summaries
                            .iter()
                            .find(|p| p.id == profile_id)
                            .is_some_and(|p| p.auto);
                    if read_only {
                        // Auto-detected serial Profiles are read-only in Core
                        // (`profile.save` returns builtin_read_only): materialize
                        // a writable `serial-<port>` user Profile instead.
                        let device = conn
                            .device
                            .clone()
                            .or_else(|| {
                                self.connection_info
                                    .get(&profile_id)
                                    .and_then(|c| c.device.clone())
                            })
                            .map(|device| device.trim().to_string())
                            .filter(|device| !device.is_empty());
                        let Some(device) = device else {
                            self.notice_error(t("connection.serial_no_device"), cx);
                            self.pending_focus = Some(FocusTarget::Terminal);
                            cx.notify();
                            return;
                        };
                        let quick =
                            quick_connect::QuickConnect::serial(device.clone(), baud_rate);
                        if let Some(existing) = self.find_reusable_quick_profile(&quick) {
                            self.restart_session_with_profile(&session_id, &existing, cx);
                            self.notice_success(
                                t_args(
                                    "notices.serial_baud_updated",
                                    &[("baud", baud_rate.to_string())],
                                ),
                                cx,
                            );
                        } else {
                            let draft = quick_connect::ProfileDraft::SerialFromAuto {
                                base_content: doc.content.clone(),
                                device,
                                name: conn
                                    .name
                                    .clone()
                                    .unwrap_or_else(|| self.profile_display_name(&profile_id)),
                                baud_rate,
                            };
                            let existing_ids: HashSet<String> = self
                                .profile_summaries
                                .iter()
                                .map(|summary| summary.id.clone())
                                .collect();
                            let base_id = quick_connect::ProfileDraft::base_id(&draft);
                            let new_id =
                                quick_connect::unique_profile_id(&base_id, &existing_ids);
                            let content = quick_connect::ProfileDraft::yaml_for_id(&draft, &new_id);
                            let rid = self.ipc.profile_create(&new_id, &content);
                            self.track(
                                rid,
                                Pending::SerialBaudCreate {
                                    session_id,
                                    profile_id: new_id,
                                    attempt: 1,
                                    draft,
                                    baud_rate,
                                },
                            );
                        }
                    } else {
                        let updated = quick_connect::patch_serial_baud_and_id(
                            &doc.content,
                            &doc_id,
                            baud_rate,
                        );
                        if updated == doc.content {
                            self.pending_focus = Some(FocusTarget::Terminal);
                            cx.notify();
                        } else {
                            let serial_transport = parse_serial_transport_config(&updated);
                            let rid = self.ipc.profile_save(&profile_id, doc.revision, &updated);
                            self.track(
                                rid,
                                Pending::SerialBaudSave {
                                    session_id,
                                    profile_id,
                                    baud_rate,
                                    serial_transport,
                                },
                            );
                        }
                    }
                }
            }
            Pending::SerialReconnectFetch {
                session_id,
                profile_id,
            } => {
                // A manual reconnect on a Serial session refreshes the Profile
                // first: changed transport parameters (e.g. baud edited in the
                // config editor) require close+reopen in the same tab; an
                // unchanged Profile keeps the in-place reconnect (history kept).
                let Some(session) = self.sessions.get(&session_id) else {
                    return;
                };
                let refreshed = parse_serial_transport_config(&doc.content);
                let changed = serial_session_transport_changed(
                    session.serial_transport.as_ref(),
                    refreshed.as_ref(),
                    session.info.profile_revision,
                    doc.revision,
                );
                if changed {
                    self.restart_session_with_profile(&session_id, &profile_id, cx);
                } else {
                    if let Some(session) = self.sessions.get_mut(&session_id) {
                        session.serial_transport = refreshed;
                        session.reconnect_requested = false;
                    }
                    self.request_in_place_reconnect(&session_id, cx);
                }
            }
            Pending::AuthPromptFetch {
                profile_id,
                placeholder_id,
                code,
                message,
            } => {
                let conn = quick_connect::parse_profile_connection(&doc.content);
                if let Some(info) = quick_connect::password_prompt_for_error(
                    &conn,
                    &quick_connect::default_os_user(),
                    &code,
                    &message,
                ) {
                    self.open_password_dialog(
                        profile_id,
                        placeholder_id,
                        info.secret_ref,
                        info.user,
                        info.host,
                        info.wrong_password,
                        cx,
                    );
                } else {
                    self.fail_pending_or_retained_session(
                        &placeholder_id,
                        &profile_id,
                        Some(&code),
                        &message,
                        cx,
                    );
                }
            }
            Pending::QuickCommandFetch { profile_id, edit_id, command_id, label, command } => {
                let updated = match &edit_id {
                    Some(id) => update_quick_command_yaml(&doc.content, id, &label, &command),
                    None => {
                        let next = append_quick_command(&doc.content, &command_id, &label, &command);
                        if next == doc.content {
                            None
                        } else {
                            Some(next)
                        }
                    }
                };
                match updated {
                    None => {
                        let msg = if edit_id.is_some() {
                            t("notices.quick_not_editable")
                        } else {
                            t("notices.quick_inline_cannot_append")
                        };
                        if let Some(dialog) = self.quick_dialog.as_mut() {
                            dialog.busy = false;
                            dialog.error = Some(msg.clone());
                        }
                        self.notice_warning(msg, cx);
                    }
                    Some(updated) => {
                        if matches!(self.connection, ConnectionStatus::Online { .. }) {
                            let rid = self.ipc.profile_save(&profile_id, doc.revision, &updated);
                            self.track(rid, Pending::QuickCommandSave { profile_id, command_id });
                        } else {
                            let msg = t("notices.daemon_offline_save_quick");
                            if let Some(dialog) = self.quick_dialog.as_mut() {
                                dialog.busy = false;
                                dialog.error = Some(msg.clone());
                            }
                            self.notice_error(msg, cx);
                        }
                    }
                }
            }
            Pending::ConnectionsEditFetch { id } => {
                self.on_connections_ui_edit_document(id, doc, cx);
            }
            Pending::ConnectionsDuplicateFetch { source_id } => {
                self.on_connections_ui_duplicate_document(source_id, doc, cx);
            }
            Pending::ConnectionsGroupMoveFetch { id } => {
                self.on_connections_ui_group_move_document(id, doc, cx);
            }
            _ => {
                let target = self.active_profile_id().or_else(|| self.profiles.selected.clone());
                if target.as_deref() == Some(doc_id.as_str()) {
                    self.apply_meta_for_profile(&doc_id);
                }
                self.rebuild_picker_items();
                self.refresh_theme(cx);
            }
        }
    }

    pub(crate) fn handle_saved(&mut self, pending: Pending, revision: u64, cx: &mut Context<Self>) {
        match pending {
            Pending::ProfileCreate {
                profile_id, draft, ..
            } => {
                let content = draft.yaml_for_id(&profile_id);
                let mut meta = parse_profile_meta(&content);
                if meta.path.is_none() {
                    meta.path = Some(
                        rabby_paths::profiles_dir()
                            .join(format!("{profile_id}.yaml"))
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                let conn = quick_connect::parse_profile_connection(&content);
                self.connection_info.insert(profile_id.clone(), conn);
                self.profile_meta.insert(profile_id.clone(), meta);
                self.open_session_for_profile(&profile_id, cx);
            }
            Pending::GlobalSave { content, .. } => {
                self.on_global_saved(content, revision, false, cx);
            }
            Pending::GlobalCreate { content, .. } => {
                self.on_global_saved(content, revision, true, cx);
            }
            Pending::ResetDefaultsSave { created, .. } => {
                self.on_global_saved(crate::workspace_config::default_global_template(), revision, created, cx);
                self.finish_reset_defaults(cx);
            }
            Pending::QuickCommandsSave { sent_seq, actions }
            | Pending::QuickCommandsCreate { sent_seq, actions } => {
                self.handle_quick_commands_saved(sent_seq, actions, revision, cx);
            }
            Pending::TriggersSave { sent_seq, actions }
            | Pending::TriggersCreate { sent_seq, actions } => {
                self.handle_triggers_saved(sent_seq, actions, revision, cx);
            }
            Pending::ThemeImportSave { theme, .. } => {
                let id = theme.id.clone();
                let name = theme.name.clone();
                self.on_theme_import_saved(id, name, cx);
            }
            Pending::QuickCommandSave { profile_id, command_id } => {
                if self.quick_dialog.is_some() {
                    self.quick_dialog = None;
                    self.pending_focus = Some(if self.bottom_bar_visible() {
                        FocusTarget::Command
                    } else {
                        FocusTarget::Terminal
                    });
                }
                let rid = self.ipc.profile_read(&profile_id);
                self.track(rid, Pending::ProfileMeta { id: profile_id.clone() });
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
                if self.active_profile_id().as_deref() == Some(profile_id.as_str()) {
                    self.quick_bar.set_chips(Vec::new());
                }
                self.notice_success(
                    t_args(
                        "notices.saved_quick_command",
                        &[("command", command_id.to_string())],
                    ),
                    cx,
                );
            }
            Pending::ConnectionsCreate { id, duplicate } => {
                let _ = revision;
                if duplicate {
                    self.on_connections_ui_saved_duplicate(id, cx);
                } else {
                    self.on_connections_ui_saved(id, true, cx);
                }
            }
            Pending::ConnectionsSave { id } => {
                let _ = revision;
                self.on_connections_ui_saved(id, false, cx);
            }
            Pending::ConnectionsGroupMoveSave { id } => {
                let _ = revision;
                self.on_connections_ui_group_move_saved(id, cx);
            }
            Pending::SerialBaudSave {
                session_id,
                profile_id,
                baud_rate,
                serial_transport,
            } => {
                let _ = revision;
                if let Some(meta) = self.profile_meta.get_mut(&profile_id) {
                    meta.baud_rate = Some(baud_rate);
                    if serial_transport.is_some() {
                        meta.serial_transport = serial_transport;
                    }
                }
                if let Some(conn) = self.connection_info.get_mut(&profile_id) {
                    conn.baud_rate = Some(baud_rate);
                }
                self.restart_session_with_profile(&session_id, &profile_id, cx);
                self.notice_success(
                    t_args(
                        "notices.serial_baud_updated",
                        &[("baud", baud_rate.to_string())],
                    ),
                    cx,
                );
            }
            Pending::SerialBaudCreate {
                session_id,
                profile_id,
                draft,
                baud_rate,
                ..
            } => {
                let _ = revision;
                let content = draft.yaml_for_id(&profile_id);
                let mut meta = parse_profile_meta(&content);
                if meta.path.is_none() {
                    meta.path = Some(
                        rabby_paths::profiles_dir()
                            .join(format!("{profile_id}.yaml"))
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                let conn = quick_connect::parse_profile_connection(&content);
                self.connection_info.insert(profile_id.clone(), conn);
                self.profile_meta.insert(profile_id.clone(), meta);
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
                self.restart_session_with_profile(&session_id, &profile_id, cx);
                self.notice_success(
                    t_args(
                        "notices.serial_baud_updated",
                        &[("baud", baud_rate.to_string())],
                    ),
                    cx,
                );
            }
            _ => {}
        }
    }

    pub(crate) fn handle_core_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::ProfileChanged { id, .. } => {
                let rid = self.ipc.profile_list();
                self.track(rid, Pending::Profiles);
                if id == "global" {
                    // Hot-reload global display settings (e.g. logging.highlights)
                    // and plugin enablement (`plugins.entries.<id>.enabled`).
                    let rid = self.ipc.profile_read("global");
                    self.track(rid, Pending::GlobalRead);
                    self.request_plugin_list();
                }
                if id == crate::quick_commands::QUICK_COMMANDS_PROFILE_ID {
                    self.request_quick_commands_profile();
                }
                let active_or_selected = self.active_profile_id().as_deref() == Some(id.as_str())
                    || self.profiles.selected.as_deref() == Some(id.as_str());
                if active_or_selected {
                    let rid = self.ipc.profile_read(&id);
                    self.track(rid, Pending::ProfileMeta { id });
                }
            }
            Event::ProfileDiagnostics { id, diagnostics } => {
                if id == "global" {
                    self.settings_ui.diagnostics = diagnostics;
                }
            }
            Event::SessionCreated(info) => {
                // When a client-side placeholder tab is waiting for this
                // `session.open` response, let Response::Session convert that
                // tab in place; absorbing here would append a duplicate tab.
                let awaiting_placeholder = self
                    .sessions
                    .values()
                    .any(|s| s.pending_open && s.info.profile_id == info.profile_id);
                if !awaiting_placeholder {
                    self.absorb_session(info, false, cx);
                }
            }
            Event::SessionRenamed {
                session_id,
                display_name,
                alias,
            } => {
                // Core resolves alias > Profile name > Profile id (OSC titles
                // are observation-only); tabs and dialogs consume this value.
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.info.display_name = display_name.clone();
                    session.info.alias = alias.clone();
                    session.name = display_name.clone();
                }
                if let Some(tab) = self
                    .tab_bar
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.session_id == session_id)
                {
                    tab.name = display_name.clone();
                }
                if let Some(dialog) = self.tab_rename.as_mut() {
                    if dialog.session_id == session_id {
                        dialog.current_name = display_name;
                    }
                }
                cx.notify();
            }
            Event::SessionStateChanged { session_id, state } => {
                self.record_connect_state_change(&session_id, &state);
                let profile_id = self
                    .sessions
                    .get(&session_id)
                    .map(|s| s.info.profile_id.clone());
                let meta = profile_id
                    .as_deref()
                    .and_then(|id| self.profile_meta.get(id))
                    .cloned();
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.info.state = state.clone();
                    session.reconnect_requested = false;
                    // Keep the last failed progress for the "session closed /
                    // press any key" overlay; clear stale progress otherwise.
                    if !matches!(state, SessionState::Failed) {
                        session.connect_progress = None;
                    }
                    // No technical debug text in the UI; the status bar and
                    // session toolbar express the state itself.
                    session.last_error = None;
                    if !matches!(state, SessionState::Closed) {
                        session.session_end_handled = false;
                    }
                    if matches!(state, SessionState::Reconnecting) {
                        session.cleared_on_connect = false;
                    }
                    if matches!(state, SessionState::Connected) && !session.cleared_on_connect {
                        // Tabby defaults: SSH clears viewport/history after the
                        // new connection is open; Serial/Telnet keep old output.
                        let clear_on_connect = meta
                            .as_ref()
                            .map(|m| m.clear_service_messages_on_connect)
                            .unwrap_or(matches!(
                                session.info.connection_type,
                                rabby_protocol::ConnectionType::Ssh
                            ));
                        if clear_on_connect {
                            session.cleared_on_connect = true;
                            session.grid.clear_screen_local();
                        }
                    }
                }
                if matches!(state, SessionState::Connected) {
                    self.handle_connected_for_password(&session_id, cx);
                } else if matches!(state, SessionState::Failed) {
                    self.handle_failed_for_password(&session_id, cx);
                }
                self.tab_bar.set_state(&session_id, state.clone());
                if matches!(state, SessionState::Closed) {
                    let behavior = meta
                        .as_ref()
                        .map(|m| m.behavior_on_session_end.as_str())
                        .unwrap_or("auto");
                    let already_handled = self
                        .sessions
                        .get(&session_id)
                        .map(|s| s.session_end_handled)
                        .unwrap_or(true);
                    if !already_handled {
                        if let Some(session) = self.sessions.get_mut(&session_id) {
                            session.session_end_handled = true;
                        }
                        match behavior {
                            "close" => {
                                self.sessions.remove(&session_id);
                                self.tab_bar.close(&session_id);
                                if self.tab_bar.active_index.is_none() {
                                    self.pending_focus = Some(FocusTarget::Terminal);
                                }
                                self.sync_open_profiles(cx);
                            }
                            "reconnect" => {
                                if matches!(self.connection, ConnectionStatus::Online { .. })
                                    && self.sessions.contains_key(&session_id)
                                {
                                    self.reconnect_session(&session_id, cx);
                                }
                            }
                            _ => {
                                self.pending_focus = Some(FocusTarget::Terminal);
                            }
                        }
                    }
                }
            }
            Event::SessionConnectProgress(progress) => {
                self.handle_reconnect_progress_for_password(&progress, cx);
                self.record_connect_progress(&progress);
                if let Some(session) = self.sessions.get_mut(&progress.session_id) {
                    session.connect_progress = Some(progress);
                }
                cx.notify();
            }
            Event::TerminalDelta(delta) => self.queue_delta(delta, cx),
            Event::TerminalResync { session_id, .. } => {
                // The bounded client queue overflowed; drop any buffered
                // deltas for this session and recover from a fresh snapshot.
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    session.snapshot_in_flight = false;
                }
                self.request_snapshot(&session_id);
            }
            Event::TerminalTitleChanged { session_id: _, title: _ } => {
                // Raw OSC titles are observation-only: display names resolve
                // alias > Profile name > Profile id and never follow console
                // titles (e.g. cmd.exe/powershell.exe paths).
            }
            Event::TerminalBell { .. } => {}
            // Converted to TerminalDelta by the IPC worker after reading the
            // shared-memory ring; never expected directly on the UI thread.
            Event::TerminalDeltaShm { .. } => {}
            Event::HookEvent(_) => {}
            Event::SyncStatus(status) => {
                let phase = status.phase.clone();
                self.settings_ui.sync_status = Some(status);
                if phase != "syncing" {
                    self.settings_ui.sync_in_flight = false;
                }
                if self.settings_ui.is_open()
                    && self.settings_ui.page == crate::gpu_app::settings::SettingsPage::ConfigSync
                {
                    cx.notify();
                }
            }
            Event::SftpTransferProgress(transfer) => {
                self.sftp_handle_core_event(transfer, cx);
            }
            Event::CoreShutdown => {
                if self.core_exiting_for_gui {
                    self.finish_gui_exit(cx);
                } else {
                    self.notice_warning(t("notices.daemon_shutting_down"), cx);
                }
            }
        }
    }
}

/// Pure startup session decision (Core already-live sessions are adopted
/// before this runs, so this function only chooses which profiles to open).
///
/// - `restore_sessions = true`: reopen saved `open_profiles` that still exist,
///   falling back to the default terminal when none survive.
/// - `restore_sessions = false`: ignore saved `open_profiles`; open only the
///   default terminal (when available).
fn startup_desired_profiles(
    restore_sessions: bool,
    open_profiles: &[String],
    existing: &HashSet<String>,
    default_profile: Option<&str>,
) -> Vec<String> {
    let mut desired: Vec<String> = Vec::new();
    if restore_sessions {
        for id in open_profiles {
            if existing.contains(id) && !desired.contains(id) {
                desired.push(id.clone());
            }
        }
    }
    if desired.is_empty() {
        if let Some(default) = default_profile {
            desired.push(default.to_string());
        }
    }
    desired
}

#[cfg(test)]
mod startup_restore_tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn restore_sessions_enabled_reopens_saved_profiles_and_falls_back_to_default() {
        let existing = set(&["work", "home", "default"]);
        let saved = vec!["work".to_string(), "missing".to_string(), "home".to_string()];
        assert_eq!(
            startup_desired_profiles(true, &saved, &existing, Some("default")),
            vec!["work".to_string(), "home".to_string()]
        );
        assert_eq!(
            startup_desired_profiles(true, &["missing".to_string()], &existing, Some("default")),
            vec!["default".to_string()]
        );
        assert!(startup_desired_profiles(true, &[], &existing, None).is_empty());
        // Duplicates in the saved list never launch the same profile twice.
        assert_eq!(
            startup_desired_profiles(
                true,
                &["work".to_string(), "work".to_string()],
                &existing,
                Some("default")
            ),
            vec!["work".to_string()]
        );
    }

    #[test]
    fn restore_sessions_disabled_ignores_saved_profiles_and_opens_only_default() {
        let existing = set(&["work", "home", "default"]);
        let saved = vec!["work".to_string(), "home".to_string()];
        assert_eq!(
            startup_desired_profiles(false, &saved, &existing, Some("default")),
            vec!["default".to_string()]
        );
        assert!(startup_desired_profiles(false, &saved, &existing, None).is_empty());
    }
}
