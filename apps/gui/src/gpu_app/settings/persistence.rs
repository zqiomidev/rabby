//! Settings state, persistence & interactions — persistence.

use super::*;

impl GuiApp {
    /// Switch the main content view to Settings (settings is not a tab; the
    /// terminal tabs/sessions stay intact underneath and return on close).
    pub(in crate::gpu_app) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.is_open() {
            if let Some(handle) = &self.root_focus {
                window.focus(handle, cx);
            }
            return;
        }
        self.settings_ui.show();
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.hotkey_capture_error = None;
        self.profile_picker_open = false;
        self.term_menu = None;
        self.bottom_menu_open = false;
        self.overflow_open = false;
        self.quick_dialog = None;
        if self.global_doc.is_none() && matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
        }
        self.sync_settings_ui_from_doc();
        self.apply_pending_input_sync(window, cx);
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            // Refresh the profile list on entry so deferred auto-detected
            // Profiles (e.g. background WSL detection) appear in binding lists.
            let rid = self.ipc.profile_list();
            self.track(rid, Pending::Profiles);
            let rid = self.ipc.profile_validate("global");
            self.track(rid, Pending::SettingsValidate);
        }
        if self.settings_ui.page == SettingsPage::Plugins {
            self.request_plugin_list();
        }
        if self.settings_ui.page == SettingsPage::Mcp {
            self.request_mcp_status();
        }
        if self.settings_ui.page == SettingsPage::ConfigSync {
            self.request_sync_status();
        }
        if let Some(handle) = &self.root_focus {
            window.focus(handle, cx);
        }
        self.notify_with_reason("settings_open", cx);
    }

}
impl GuiApp {
    /// Leave the Settings main view and return to the preserved terminal
    /// surface (Esc / Ctrl+W / clicking a terminal tab). Sessions are not
    /// reconnected and their grid/focus state stays untouched.
    pub(in crate::gpu_app) fn deactivate_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.is_open() {
            return;
        }
        self.settings_ui.hide();
        self.settings_ui.dropdown = None;
        self.settings_ui.hotkey_capture = None;
        self.settings_ui.mcp_connections_open = false;
        self.settings_ui.hotkey_capture_error = None;
        self.focus_terminal(window, cx);
        self.notify_with_reason("settings_close", cx);
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_ui.is_open() {
            self.deactivate_settings(window, cx);
        } else {
            self.open_settings(window, cx);
        }
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.page != page {
            self.settings_ui.page = page;
            self.settings_ui.dropdown = None;
            self.settings_ui.hotkey_capture = None;
            self.settings_ui.mcp_connections_open = false;
            self.settings_ui.hotkey_capture_error = None;
        }
        if page == SettingsPage::Mcp {
            self.sync_mcp_form_from_doc();
        }
        if page == SettingsPage::ConfigSync {
            self.sync_sync_form_from_doc();
        }
        if page == SettingsPage::ConfigFile && !self.settings_ui.config_dirty {
            self.sync_config_text_from_doc();
        }
        if page == SettingsPage::Plugins {
            self.request_plugin_list();
        }
        if page == SettingsPage::General {
            // Registry is the source of truth for system integration switches.
            self.shell_integration_installed = crate::shell_integration::is_installed();
            self.autostart_enabled = crate::shell_integration::autostart_is_installed();
            if self.settings_ui.general_tab == GeneralTab::About {
                self.sync_about_tab_on_enter(cx);
            }
        }
        if matches!(
            page,
            SettingsPage::General
                | SettingsPage::Logging
                | SettingsPage::Highlights
                | SettingsPage::QuickCommands
                | SettingsPage::Triggers
        ) {
            let yaml = self.ui_global_yaml();
            self.sync_config_panels(&yaml, cx);
        }
        if page == SettingsPage::Mcp {
            self.request_mcp_status();
        }
        if page == SettingsPage::ConfigSync {
            self.request_sync_status();
        }
        self.settings_ui.pending_input_sync = true;
        if let Some(handle) = &self.root_focus {
            window.focus(handle, cx);
        }
        self.apply_pending_input_sync(window, cx);
        self.notify_with_reason("settings_page", cx);
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn open_section(&mut self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.is_open() {
            self.open_settings(window, cx);
        }
        self.set_settings_page(page, window, cx);
    }

    // ------------------------------------------------------------------
    // Document sync
    // ------------------------------------------------------------------

}
impl GuiApp {
    pub(super) fn doc_content(&self) -> Option<String> {
        self.global_doc.as_ref().map(|d| d.content.clone())
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn sync_settings_ui_from_doc(&mut self) {
        let content = self.doc_content();
        let data = parse_mcp_settings(content.as_deref().unwrap_or(""));
        let form = self.with_default_mcp_token(McpForm::from_data(&data));
        self.settings_ui.mcp_form = form;
        self.settings_ui.mcp_issues.clear();
        self.settings_ui.sync_form = parse_sync_settings(content.as_deref().unwrap_or(""));
        self.clear_sync_field_errors();
        if !self.settings_ui.config_dirty {
            let text = content.unwrap_or_else(|| {
                crate::workspace_config::global_template_with_theme("graphite-dark")
            });
            self.settings_ui.config_text = strip_yaml_comments(&text);
        }
        self.settings_ui.pending_input_sync = true;
    }

}
impl GuiApp {
    pub(super) fn sync_mcp_form_from_doc(&mut self) {
        // Prefer the optimistic desired document so a pending local write is
        // not snapshotted back to an older confirmed revision on page switch.
        let content = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default();
        let data = parse_mcp_settings(&content);
        let form = self.with_default_mcp_token(McpForm::from_data(&data));
        self.settings_ui.mcp_form = form;
        self.settings_ui.mcp_issues.clear();
        self.settings_ui.pending_input_sync = true;
    }

}
impl GuiApp {
    pub(super) fn sync_config_text_from_doc(&mut self) {
        let text = self.doc_content().unwrap_or_else(|| {
            crate::workspace_config::global_template_with_theme("graphite-dark")
        });
        self.settings_ui.config_text = strip_yaml_comments(&text);
        self.settings_ui.pending_input_sync = true;
    }

}
impl GuiApp {
    /// Clear local recording indicators when the session-logging feature master
    /// switch is off. Core stops active recordings on global reload; clearing
    /// the local flag keeps the UI consistent (the recording segment is hidden
    /// and a later re-enable starts from the real stopped state).
    pub(in crate::gpu_app) fn sync_session_logging_feature_gate(&mut self) {
        if self.settings.session_logging_enabled {
            return;
        }
        for session in self.sessions.values_mut() {
            session.info.recording = false;
        }
    }

    /// Re-apply locally parsed settings after a settings patch or a saved /
    /// reloaded `global` document. Preserves in-flight workspace layout edits.
    pub(in crate::gpu_app) fn apply_global_content_locally(
        &mut self,
        content: &str,
        cx: &mut Context<Self>,
    ) {
        let preserve_layout = self.settings_dirty;
        let previous_layout = self.settings.layout.clone();
        let previous_bottom_bar_sessions = self.settings.bottom_bar_visible_sessions.clone();
        // One YAML parse feeds both settings views (PERF-10); keystrokes no
        // longer deserialize the entire `global.yaml` twice.
        let value = serde_yaml::from_str::<serde_yaml::Value>(content)
            .unwrap_or(serde_yaml::Value::Null);
        let parsed: GuiSettings = parse_global_settings_from_value(&value);
        apply_locale(parsed.locale.as_deref());
        self.sync_tray_labels();
        self.settings = parsed;
        if preserve_layout {
            self.settings.layout = previous_layout;
            self.settings.bottom_bar_visible_sessions = previous_bottom_bar_sessions;
        }
        self.sync_session_logging_feature_gate();
        self.apply_session_ui_state();
        self.keymap_bindings = KeymapBindings::from_profile(
            &self.settings.keymap_bindings,
            &self.settings.keymap_disabled_bindings,
        );
        self.highlight_cache.invalidate();
        let extra: ExtraSettings = parse_extra_settings_from_value(&value, content);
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
        self.base_theme_id = self
            .settings
            .theme
            .clone()
            .unwrap_or_else(|| "graphite-dark".to_string());
        // `refresh_theme` already no-ops when the resolved theme id is
        // unchanged. Clearing `theme_id` (and invalidating font metrics) on
        // every keystroke forced a full theme rebuild even for unrelated edits.
        if self.resolve_active_theme_id() != self.theme_id {
            self.cached_metrics = None;
        }
        self.refresh_theme(cx);
        self.sync_command_rows(cx);
        self.rebuild_picker_items();
        self.refresh_quick_picker_items();
        if matches!(
            self.settings_ui.page,
            SettingsPage::General
                | SettingsPage::Logging
                | SettingsPage::Highlights
                | SettingsPage::QuickCommands
                | SettingsPage::Triggers
        ) {
            self.sync_config_panels(content, cx);
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Save queue (shared with workspace layout persistence)
    // ------------------------------------------------------------------

}
impl GuiApp {
    /// Patch the current desired `global.yaml` content and update local state
    /// optimistically. `immediate` flushes immediately; otherwise a short
    /// debounce coalesces text-field keystrokes.
    pub(in crate::gpu_app) fn settings_apply_patch(
        &mut self,
        cx: &mut Context<Self>,
        immediate: bool,
        patch: impl FnOnce(&str) -> String,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.daemon_offline"));
            self.notice_warning(t("settings.daemon_offline"), cx);
            cx.notify();
            return;
        }
        if self.global_doc.is_none() {
            if !self.pending.values().any(|p| matches!(p, Pending::GlobalRead)) {
                let rid = self.ipc.profile_read("global");
                self.track(rid, Pending::GlobalRead);
            }
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.daemon_offline_read"));
            self.notice_warning(t("settings.daemon_offline_read"), cx);
            self.settings_ui.pending_input_sync = true;
            cx.notify();
            return;
        }
        let base = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default();
        let next = patch(&base);
        if self.settings_ui.desired_content.is_none()
            && self.global_doc.as_ref().is_some_and(|d| d.content == next)
        {
            self.settings_ui.save_status = SaveStatus::Saved;
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.settings_ui.desired_content = Some(next.clone());
        self.settings_ui.save_seq = self.settings_ui.save_seq.wrapping_add(1);
        self.settings_ui.save_status = SaveStatus::Dirty;
        self.settings_ui.save_error = None;
        self.apply_global_content_locally(&next, cx);
        if immediate {
            self.settings_ui.save_debounce_at = None;
            self.flush_global_save(cx);
        } else {
            self.settings_ui.save_debounce_at = Some(Instant::now());
            cx.notify();
        }
    }

}
impl GuiApp {
    /// Send the latest desired content with optimistic locking; called from the
    /// settings patch path and from `save_settings_now` (workspace layout).
    pub(in crate::gpu_app) fn flush_global_save(&mut self, cx: &mut Context<Self>) {
        if self.settings_save_in_flight {
            return;
        }
        let Some(desired) = self.settings_ui.desired_content.clone() else {
            return;
        };
        let Some(doc) = &self.global_doc else {
            return;
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.daemon_offline"));
            cx.notify();
            return;
        }
        if desired == doc.content {
            self.settings_ui.desired_content = None;
            self.settings_ui.save_status = SaveStatus::Saved;
            self.settings_ui.save_error = None;
            if self.settings_dirty {
                self.save_settings_now(cx);
            }
            cx.notify();
            return;
        }
        let revision = doc.revision;
        let layout = self.settings.layout.clone();
        let theme = self.resolve_base_theme_id();
        let seq = self.settings_ui.save_seq;
        let rid = self.ipc.profile_save("global", revision, &desired);
        self.settings_save_in_flight = true;
        self.settings_ui.save_status = SaveStatus::Saving;
        self.settings_ui.save_error = None;
        self.track(
            rid,
            Pending::GlobalSave {
                content: desired,
                layout,
                theme,
                settings_seq: seq,
            },
        );
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn flush_settings_ui_debounce(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.settings_ui.save_debounce_at else {
            return;
        };
        let debounce = Duration::from_millis(300);
        if at.elapsed() >= debounce {
            self.settings_ui.save_debounce_at = None;
            self.flush_global_save(cx);
            return;
        }
        if self.settings_save_in_flight {
            return;
        }
        let remaining = debounce.saturating_sub(at.elapsed());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(remaining).await;
            let _ = this.update(cx, |this, cx| {
                if this.settings_ui.save_debounce_at == Some(at) {
                    this.settings_ui.save_debounce_at = None;
                    this.flush_global_save(cx);
                }
            });
        })
        .detach();
    }

}
impl GuiApp {
    /// Called after Core confirmed a global save/create.
    pub(in crate::gpu_app) fn on_global_saved(
        &mut self,
        content: String,
        revision: u64,
        created: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(doc) = &mut self.global_doc {
            doc.revision = revision;
            doc.content = content.clone();
        }
        self.settings_save_in_flight = false;
        self.settings_ui.save_status = SaveStatus::Saved;
        self.settings_ui.save_error = None;
        let has_newer = self.settings_ui.desired_content.is_some()
            && self.settings_ui.desired_content.as_deref() != Some(content.as_str());
        if self.settings_ui.desired_content.as_deref() == Some(content.as_str()) {
            self.settings_ui.desired_content = None;
        }
        if !has_newer {
            self.apply_global_content_locally(&content, cx);
        }
        if matches!(self.connection, ConnectionStatus::Online { .. }) {
            let rid = self.ipc.profile_validate("global");
            self.track(rid, Pending::SettingsValidate);
            self.request_plugin_list();
        }
        if created {
            // Refresh path/revision metadata for the newly materialised
            // user global.yaml (builtin path is replaced by the user file).
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
        }
        if self.settings_ui.desired_content.is_some() {
            self.flush_global_save(cx);
        } else if self.settings_dirty {
            self.save_settings_now(cx);
        } else {
            self.settings_dirty = false;
            self.settings_save_at = None;
        }
        if self.settings_ui.page == SettingsPage::ConfigSync {
            self.schedule_sync_status_refresh(600, cx);
        }
        if self.settings_ui.mcp_start_after_save
            && self.settings_ui.desired_content.is_none()
        {
            self.settings_ui.mcp_start_after_save = false;
            // The enabling write is now in Core; start the embedded listener
            // explicitly so a previous manual stop override cannot keep the
            // freshly enabled service down.
            if self.settings_ui.mcp_form.enabled
                && matches!(self.connection, ConnectionStatus::Online { .. })
            {
                self.control_mcp_service("start", cx);
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Page controls
    // ------------------------------------------------------------------

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_field_error(
        &mut self,
        field: &'static str,
        message: Option<String>,
    ) {
        match message {
            Some(msg) => {
                self.settings_ui.field_errors.insert(field, msg);
            }
            None => {
                self.settings_ui.field_errors.remove(field);
            }
        }
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn settings_field_error(&self, field: &'static str) -> Option<String> {
        self.settings_ui.field_errors.get(field).cloned()
    }

}
impl GuiApp {
    pub(super) fn handle_settings_field_change(
        &mut self,
        field: SettingsField,
        value: String,
        cx: &mut Context<Self>,
    ) {
        match field {
            SettingsField::HotkeySearch => {
                self.settings_ui.hotkey_filter = value;
                cx.notify();
            }
            SettingsField::FontFamily => {
                let trimmed = value.trim().to_string();
                if trimmed.is_empty() {
                    self.set_field_error(
                        "font_family",
                        Some(t("settings.appearance.font_required")),
                    );
                    cx.notify();
                    return;
                }
                self.set_field_error("font_family", None);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_font_mono(yaml, &trimmed)
                });
            }
            SettingsField::FontSize => match parse_px_f32(&value, 6.0, 48.0) {
                Some(size) => {
                    self.set_field_error("font_size", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_font_mono_size(yaml, size)
                    });
                }
                None => {
                    self.set_field_error(
                        "font_size",
                        Some(t("settings.appearance.invalid_size")),
                    );
                    cx.notify();
                }
            },
            SettingsField::LineHeight => match parse_range_f32(&value, 0.8, 2.5) {
                Some(line_height) => {
                    self.set_field_error("line_height", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_font_line_height(yaml, line_height)
                    });
                }
                None => {
                    self.set_field_error(
                        "line_height",
                        Some(t("settings.appearance.invalid_line_height")),
                    );
                    cx.notify();
                }
            },
            SettingsField::UiFont => {
                let trimmed = value.trim().to_string();
                self.set_field_error("ui_font", None);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_font_ui(yaml, &trimmed)
                });
            }
            SettingsField::UiSize => match parse_px_f32(&value, 8.0, 20.0) {
                Some(size) => {
                    self.set_field_error("ui_size", None);
                    self.settings_apply_patch(cx, false, move |yaml| patch_font_ui_size(yaml, size));
                }
                None => {
                    self.set_field_error(
                        "ui_size",
                        Some(t("settings.window.invalid_ui_size")),
                    );
                    cx.notify();
                }
            },
            SettingsField::ScrollbackLines => match parse_scrollback_lines(&value) {
                Some(lines) => {
                    self.set_field_error("scrollback_lines", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_terminal_scrollback_lines(yaml, lines)
                    });
                }
                None => {
                    self.set_field_error(
                        "scrollback_lines",
                        Some(t_args(
                            "settings.terminal.scrollback_invalid",
                            &[
                                ("min", MIN_SCROLLBACK_LINES.to_string()),
                                ("max", MAX_SCROLLBACK_LINES.to_string()),
                            ],
                        )),
                    );
                    cx.notify();
                }
            },
            SettingsField::WasmDefaultMemory => match parse_wasm_memory_mib(&value) {
                Some(bytes) => {
                    self.set_field_error("wasm_memory", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_wasm_default_max_memory_bytes(yaml, bytes)
                    });
                }
                None => {
                    self.set_field_error(
                        "wasm_memory",
                        Some(t("settings.plugins.wasm.error.memory")),
                    );
                    cx.notify();
                }
            },
            SettingsField::WasmDefaultFuel => match value.trim().parse::<u64>() {
                Ok(fuel) if (MIN_WASM_MAX_FUEL..=MAX_WASM_MAX_FUEL).contains(&fuel) => {
                    self.set_field_error("wasm_fuel", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_wasm_default_max_fuel(yaml, fuel)
                    });
                }
                _ => {
                    self.set_field_error(
                        "wasm_fuel",
                        Some(t("settings.plugins.wasm.error.fuel")),
                    );
                    cx.notify();
                }
            },
            SettingsField::WasmDefaultTimeout => match value.trim().parse::<u64>() {
                Ok(timeout) if (MIN_WASM_TIMEOUT_MS..=MAX_WASM_TIMEOUT_MS).contains(&timeout) => {
                    self.set_field_error("wasm_timeout", None);
                    self.settings_apply_patch(cx, false, move |yaml| {
                        patch_wasm_default_timeout_ms(yaml, timeout)
                    });
                }
                _ => {
                    self.set_field_error(
                        "wasm_timeout",
                        Some(t("settings.plugins.wasm.error.timeout")),
                    );
                    cx.notify();
                }
            },
            other => {
                if matches!(
                    other,
                    SettingsField::SyncWebdavUrl
                        | SettingsField::SyncWebdavUsername
                        | SettingsField::SyncWebdavRemotePath
                        | SettingsField::SyncWebdavPassword
                ) {
                    self.apply_sync_text_field(other, value, cx);
                    return;
                }
                {
                    let form = &mut self.settings_ui.mcp_form;
                    match other {
                        SettingsField::McpBind => {
                            let (_, port) = split_mcp_bind(&form.bind);
                            form.bind = join_mcp_bind(&value, &port);
                        }
                        SettingsField::McpBindPort => {
                            let (ip, _) = split_mcp_bind(&form.bind);
                            form.bind = join_mcp_bind(&ip, &value);
                        }
                        SettingsField::McpTokenSecret => form.token_secret = value,
                        SettingsField::McpAccessAllow => form.access_allow = value,
                        SettingsField::McpAccessDeny => form.access_deny = value,
                        SettingsField::McpAllowedHosts => form.allowed_hosts = value,
                        SettingsField::McpAllowedOrigins => form.allowed_origins = value,
                        SettingsField::McpTrustedProxies => form.trusted_proxies = value,
                        SettingsField::McpMaxBodyBytes => form.max_body_bytes = value,
                        SettingsField::McpMaxConcurrent => form.max_concurrent_requests = value,
                        SettingsField::McpRequestTimeout => form.request_timeout_ms = value,
                        SettingsField::McpRateLimit => form.rate_limit_per_minute = value,
                        _ => {}
                    }
                }
                self.clear_mcp_diagnostics();
                self.settings_ui.save_error = None;
                // Listen/auth fields, access lists and limits all apply
                // immediately (debounced while typing); invalid input stays
                // inline and is never persisted.
                self.apply_mcp_immediate_text_field(other, cx);
            }
        }
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn save_config_text(&mut self, cx: &mut Context<Self>) {
        if !config_text_is_valid(&self.settings_ui.config_text) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.config_file.invalid_syntax"));
            cx.notify();
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.daemon_offline"));
            self.notice_warning(t("settings.daemon_offline"), cx);
            cx.notify();
            return;
        }
        if self.global_doc.is_none() {
            let rid = self.ipc.profile_read("global");
            self.track(rid, Pending::GlobalRead);
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.daemon_offline_read"));
            cx.notify();
            return;
        }
        let content = self.settings_ui.config_text.clone();
        self.settings_ui.desired_content = Some(content.clone());
        self.settings_ui.save_seq = self.settings_ui.save_seq.wrapping_add(1);
        self.settings_ui.config_dirty = false;
        self.settings_ui.save_status = SaveStatus::Dirty;
        self.settings_ui.save_error = None;
        self.apply_global_content_locally(&content, cx);
        self.flush_global_save(cx);
    }

    // ------------------------------------------------------------------
    // Hotkey capture and binding edits
    // ------------------------------------------------------------------

}

