//! Settings state, persistence & interactions — inputs.

use super::*;

/// Which settings page owns a given text field (PERF-15 lazy input creation).
fn page_for_field(field: SettingsField) -> SettingsPage {
    match field {
        SettingsField::HotkeySearch => SettingsPage::Hotkeys,
        SettingsField::FontFamily
        | SettingsField::FontSize
        | SettingsField::LineHeight
        | SettingsField::UiFont
        | SettingsField::UiSize => SettingsPage::Appearance,
        SettingsField::ScrollbackLines => SettingsPage::Terminal,
        SettingsField::SyncWebdavUrl
        | SettingsField::SyncWebdavUsername
        | SettingsField::SyncWebdavRemotePath
        | SettingsField::SyncWebdavPassword => SettingsPage::ConfigSync,
        SettingsField::McpBind
        | SettingsField::McpBindPort
        | SettingsField::McpTokenSecret
        | SettingsField::McpAccessAllow
        | SettingsField::McpAccessDeny
        | SettingsField::McpAllowedHosts
        | SettingsField::McpAllowedOrigins
        | SettingsField::McpTrustedProxies
        | SettingsField::McpMaxBodyBytes
        | SettingsField::McpMaxConcurrent
        | SettingsField::McpRequestTimeout
        | SettingsField::McpRateLimit => SettingsPage::Mcp,
        SettingsField::WasmDefaultMemory
        | SettingsField::WasmDefaultFuel
        | SettingsField::WasmDefaultTimeout => SettingsPage::Plugins,
    }
}

impl GuiApp {
    /// Lazily create the input entities and subscriptions needed by `page`.
    /// Called at the start of each settings render; startup never pays for all
    /// 34 entities/subscriptions up front, while each field keeps its stable
    /// entity (focus, UIA id) and subscription for the whole session.
    pub(in crate::gpu_app) fn ensure_settings_inputs_for_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut created = false;
        for field in SettingsField::ALL {
            if page_for_field(field) != page || self.settings_ui.inputs.contains_key(&field) {
                continue;
            }
            let placeholder = field.placeholder();
            let input = cx.new(|cx| {
                let state = InputState::new(window, cx).placeholder(placeholder);
                if field == SettingsField::SyncWebdavPassword {
                    state.masked(true)
                } else {
                    state
                }
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |this, input, event, window, cx| {
                    this.on_settings_input_event(field, input, event, window, cx);
                },
            );
            self.subscriptions.push(subscription);
            self.settings_ui.inputs.insert(field, input);
            created = true;
        }
        if page == SettingsPage::ConfigFile && self.settings_ui.config_input.is_none() {
            let config_input = cx.new(|cx| TextareaState::new(window, cx));
            let subscription = cx.subscribe_in(
                &config_input,
                window,
                |this, input, event, window, cx| {
                    this.on_settings_config_event(input, event, window, cx);
                },
            );
            self.subscriptions.push(subscription);
            self.settings_ui.config_input = Some(config_input);
            created = true;
        }
        if created {
            self.settings_ui.pending_input_sync = true;
            self.apply_pending_input_sync(window, cx);
        }
    }

}
impl GuiApp {
    pub(super) fn input_entity(&self, field: SettingsField) -> Option<Entity<InputState>> {
        self.settings_ui.inputs.get(&field).cloned()
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn settings_input(&self, field: SettingsField) -> Option<Entity<InputState>> {
        self.input_entity(field)
    }

}
impl GuiApp {
    pub(super) fn on_settings_input_event(
        &mut self,
        field: SettingsField,
        input: &Entity<InputState>,
        event: &BaseInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BaseInputEvent::Change => {
                let value = input.read(cx).value().to_string();
                self.handle_settings_field_change(field, value, cx);
            }
            BaseInputEvent::PressEnter { .. } => {
                if field == SettingsField::SyncWebdavPassword {
                    self.save_sync_password(window, cx);
                    return;
                }
                // Apply debounced text edits immediately on Enter.
                if matches!(
                    field,
                    SettingsField::FontFamily
                        | SettingsField::FontSize
                        | SettingsField::LineHeight
                        | SettingsField::UiFont
                        | SettingsField::UiSize
                        | SettingsField::McpBind
                        | SettingsField::McpBindPort
                        | SettingsField::McpTokenSecret
                        | SettingsField::McpAccessAllow
                        | SettingsField::McpAccessDeny
                        | SettingsField::McpAllowedHosts
                        | SettingsField::McpAllowedOrigins
                        | SettingsField::McpTrustedProxies
                        | SettingsField::McpMaxBodyBytes
                        | SettingsField::McpMaxConcurrent
                        | SettingsField::McpRequestTimeout
                        | SettingsField::McpRateLimit
                        | SettingsField::WasmDefaultMemory
                        | SettingsField::WasmDefaultFuel
                        | SettingsField::WasmDefaultTimeout
                        | SettingsField::ScrollbackLines
                        | SettingsField::SyncWebdavUrl
                        | SettingsField::SyncWebdavUsername
                        | SettingsField::SyncWebdavRemotePath
                ) {
                    self.flush_global_save(cx);
                }
            }
            _ => {}
        }
    }

}
impl GuiApp {
    pub(super) fn on_settings_config_event(
        &mut self,
        input: &Entity<TextareaState>,
        event: &BaseInputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let BaseInputEvent::Change = event {
            self.settings_ui.config_text = input.read(cx).value().to_string();
            self.settings_ui.config_dirty = true;
            self.settings_ui.save_status = SaveStatus::Dirty;
            self.settings_ui.save_error = None;
            cx.notify();
        }
    }

}
impl GuiApp {
    /// Push current model values into the persistent input entities. Called at
    /// the start of a render when `pending_input_sync` is set (settings open,
    /// page switch, external reload) so typing is never interrupted by saves.
    pub(in crate::gpu_app) fn apply_pending_input_sync(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.settings_ui.pending_input_sync {
            return;
        }
        self.settings_ui.pending_input_sync = false;
        let mut values: Vec<(SettingsField, String)> = vec![
            (SettingsField::HotkeySearch, self.settings_ui.hotkey_filter.clone()),
            (SettingsField::FontFamily, self.settings.mono_font.clone()),
            (SettingsField::FontSize, format_float(self.settings.mono_size)),
            (SettingsField::LineHeight, format_float(self.settings.line_height)),
            (SettingsField::UiFont, self.settings.ui_font.clone()),
            (SettingsField::UiSize, format_float(self.settings.ui_size)),
            (
                SettingsField::ScrollbackLines,
                self.terminal_ui.scrollback_lines.to_string(),
            ),
        ];
        let sync_form = self.settings_ui.sync_form.clone();
        values.extend([
            (SettingsField::SyncWebdavUrl, sync_form.webdav_url),
            (SettingsField::SyncWebdavUsername, sync_form.webdav_username),
            (
                SettingsField::SyncWebdavRemotePath,
                sync_form.webdav_remote_path,
            ),
            // Write-only password: always clear the masked input on sync.
            (SettingsField::SyncWebdavPassword, String::new()),
        ]);
        let form = self.settings_ui.mcp_form.clone();
        values.extend([
            (SettingsField::McpBind, split_mcp_bind(&form.bind).0),
            (SettingsField::McpBindPort, split_mcp_bind(&form.bind).1),
            (SettingsField::McpTokenSecret, form.token_secret),
            (SettingsField::McpAccessAllow, form.access_allow),
            (SettingsField::McpAccessDeny, form.access_deny),
            (SettingsField::McpAllowedHosts, form.allowed_hosts),
            (SettingsField::McpAllowedOrigins, form.allowed_origins),
            (SettingsField::McpTrustedProxies, form.trusted_proxies),
            (SettingsField::McpMaxBodyBytes, form.max_body_bytes),
            (SettingsField::McpMaxConcurrent, form.max_concurrent_requests),
            (SettingsField::McpRequestTimeout, form.request_timeout_ms),
            (SettingsField::McpRateLimit, form.rate_limit_per_minute),
            (
                SettingsField::WasmDefaultMemory,
                format_wasm_memory_mib(self.wasm_defaults.max_memory_bytes),
            ),
            (
                SettingsField::WasmDefaultFuel,
                self.wasm_defaults.max_fuel.to_string(),
            ),
            (
                SettingsField::WasmDefaultTimeout,
                self.wasm_defaults.timeout_ms.to_string(),
            ),
        ]);
        for (field, value) in values {
            if let Some(entity) = self.input_entity(field) {
                entity.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
        let config_text = self.settings_ui.config_text.clone();
        if let Some(entity) = self.settings_ui.config_input.clone() {
            entity.update(cx, |state, cx| state.set_value(config_text, window, cx));
        }
    }

    // ------------------------------------------------------------------
    // Open / close / navigation
    // ------------------------------------------------------------------

}

