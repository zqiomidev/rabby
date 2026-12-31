//! Focus origin capture, validation and restoration helpers.

use super::*;
use crate::gpu_app::config_panels::TriggerTab;
use gpui::{App, Context, Focusable as _, Window};
use std::hash::{Hash, Hasher};

impl GuiApp {
    // ------------------------------------------------------------------
    // Focus capture / restoration
    // ------------------------------------------------------------------

    /// Capture the effective focus origin from the currently focused GPUI
    /// handle. Known persistent input entities are recognized exactly; any
    /// other widget handle becomes `Other` with the current UI scope token.
    pub(super) fn current_focus_origin(&self, window: &Window, cx: &App) -> Option<FocusOrigin> {
        if self
            .terminal_focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
        {
            return Some(FocusOrigin::Terminal);
        }
        if self
            .root_focus
            .as_ref()
            .is_some_and(|handle| handle.is_focused(window))
        {
            return Some(FocusOrigin::Root);
        }
        if self
            .command_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::CommandInput);
        }
        if self
            .picker_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::PickerInput);
        }
        if self
            .term_search_entity
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::TermSearchInput);
        }
        if self
            .password_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::PasswordInput);
        }
        if self
            .quick_name_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::QuickNameInput);
        }
        if self
            .quick_command_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::QuickCommandInput);
        }
        if self
            .tab_rename_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::TabRenameInput);
        }
        for (field, input) in &self.settings_ui.inputs {
            if input.read(cx).focus_handle(cx).is_focused(window) {
                return Some(FocusOrigin::SettingsInput(*field));
            }
        }
        if self
            .settings_ui
            .config_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
        {
            return Some(FocusOrigin::SettingsConfigInput);
        }
        for (key, input) in &self.settings_ui.config_panels.inputs {
            if input.read(cx).focus_handle(cx).is_focused(window) {
                return Some(FocusOrigin::PanelInput(key.clone()));
            }
        }
        for (key, input) in &self.connections_ui.inputs {
            if input.read(cx).focus_handle(cx).is_focused(window) {
                return Some(FocusOrigin::ConnectionsInput(key.clone()));
            }
        }
        window.focused(cx).map(|handle| FocusOrigin::Other {
            handle,
            scope: self.focus_scope_key(),
        })
    }

    pub(super) fn live_other(&self, origin: &Option<FocusOrigin>) -> bool {
        matches!(
            origin,
            Some(FocusOrigin::Other { scope, .. }) if *scope == self.focus_scope_key()
        )
    }

    pub(super) fn modal_root_focus_valid(&self, origin: Option<&FocusOrigin>) -> bool {
        match origin {
            Some(FocusOrigin::Root) => true,
            Some(FocusOrigin::Other { .. }) => true,
            _ => false,
        }
    }

    pub(super) fn connections_modal_focus_valid(&self, origin: Option<&FocusOrigin>) -> bool {
        match origin {
            Some(FocusOrigin::ConnectionsInput(key)) if key.starts_with("modal.") => {
                self.connections_input_visible(key, Some(FocusLayer::ConnectionsModal))
            }
            Some(FocusOrigin::ConnectionsInput(key)) if key.starts_with("group.") => {
                self.connections_input_visible(key, Some(FocusLayer::ConnectionsGroupModal))
            }
            Some(FocusOrigin::Other { .. }) => true,
            _ => false,
        }
    }

    pub(super) fn connections_group_focus_valid(&self, origin: Option<&FocusOrigin>) -> bool {
        match origin {
            Some(FocusOrigin::ConnectionsInput(key)) if key.starts_with("group.") => {
                self.connections_input_visible(key, Some(FocusLayer::ConnectionsGroupModal))
            }
            Some(FocusOrigin::Other { .. }) => true,
            _ => false,
        }
    }

    pub(super) fn connections_picker_focus_valid(&self, origin: Option<&FocusOrigin>) -> bool {
        match origin {
            Some(FocusOrigin::ConnectionsInput(key)) if key == "picker.search" => {
                self.connections_input_visible(key, Some(FocusLayer::ConnectionsPicker))
            }
            Some(FocusOrigin::Other { .. }) => true,
            _ => false,
        }
    }

    pub(super) fn password_dialog_focus_valid(&self, origin: Option<&FocusOrigin>) -> bool {
        match origin {
            Some(FocusOrigin::PasswordInput) => true,
            Some(FocusOrigin::Other { .. }) => true,
            _ => false,
        }
    }

    pub(super) fn config_dialog_focus_valid(&self, origin: Option<&FocusOrigin>) -> bool {
        match origin {
            Some(FocusOrigin::PanelInput(key)) => {
                self.panel_input_visible(key, Some(FocusLayer::ConfigPanelDialog))
            }
            Some(FocusOrigin::Other { .. }) => true,
            _ => false,
        }
    }

    pub(super) fn settings_field_visible(&self, field: SettingsField) -> bool {
        let page = self.settings_ui.page;
        match field {
            SettingsField::HotkeySearch => page == SettingsPage::Hotkeys,
            SettingsField::FontFamily | SettingsField::FontSize | SettingsField::LineHeight => {
                page == SettingsPage::Appearance
                    && self.settings_ui.appearance_tab == AppearanceTab::Terminal
            }
            SettingsField::UiFont | SettingsField::UiSize => {
                page == SettingsPage::Appearance
                    && self.settings_ui.appearance_tab == AppearanceTab::Interface
            }
            SettingsField::ScrollbackLines => page == SettingsPage::Terminal,
            SettingsField::McpBind
            | SettingsField::McpBindPort
            | SettingsField::McpTokenSecret => {
                page == SettingsPage::Mcp && self.settings_ui.mcp_tab == McpTab::Basic
            }
            SettingsField::McpAccessAllow
            | SettingsField::McpAccessDeny
            | SettingsField::McpAllowedHosts
            | SettingsField::McpAllowedOrigins
            | SettingsField::McpTrustedProxies
            | SettingsField::McpMaxBodyBytes
            | SettingsField::McpMaxConcurrent
            | SettingsField::McpRequestTimeout
            | SettingsField::McpRateLimit => {
                page == SettingsPage::Mcp && self.settings_ui.mcp_tab == McpTab::Access
            }
            SettingsField::WasmDefaultMemory
            | SettingsField::WasmDefaultFuel
            | SettingsField::WasmDefaultTimeout => page == SettingsPage::Plugins,
            SettingsField::SyncWebdavUrl
            | SettingsField::SyncWebdavUsername
            | SettingsField::SyncWebdavRemotePath
            | SettingsField::SyncWebdavPassword => {
                page == SettingsPage::ConfigSync
                    && self.settings_ui.sync_form.mode
                        == crate::settings_config::SyncMethod::Webdav
            }
        }
    }

    pub(super) fn panel_input_visible(&self, key: &str, top: Option<FocusLayer>) -> bool {
        if !self.settings_ui.is_open()
            || !self.settings_ui.config_panels.inputs.contains_key(key)
        {
            return false;
        }
        let page = self.settings_ui.page;
        if key.starts_with("hl-d-") {
            return top == Some(FocusLayer::ConfigPanelDialog)
                && page == SettingsPage::Highlights
                && self.settings_ui.config_panels.hl_rule_dialog.is_some();
        }
        if key == "hl-g-name" {
            return top == Some(FocusLayer::ConfigPanelDialog)
                && page == SettingsPage::Highlights
                && self.settings_ui.config_panels.hl_group_dialog.is_some();
        }
        if key == "hl-def-g-name" {
            return top == Some(FocusLayer::ConfigPanelDialog)
                && page == SettingsPage::Highlights
                && self.settings_ui.config_panels.hl_default_name_dialog.is_some();
        }
        if key == "cmd-g-name" {
            return top == Some(FocusLayer::ConfigPanelDialog)
                && page == SettingsPage::QuickCommands
                && self.settings_ui.config_panels.cmd_group_dialog.is_some();
        }
        if matches!(
            key,
            "log-sess-size" | "log-sess-files" | "log-sess-age" | "log-sess-duration" | "log-sess-lines" | "log-sess-filename"
        ) {
            return settings_surface_top(top)
                && page == SettingsPage::Logging
                && self.settings_ui.config_panels.log_tab == LogTab::Rotate;
        }
        if matches!(key, "log-sess-ts-template") {
            return settings_surface_top(top)
                && page == SettingsPage::Logging
                && self.settings_ui.config_panels.log_tab == LogTab::Record;
        }
        if key == "trg-bind-search" {
            return settings_surface_top(top)
                && page == SettingsPage::Triggers
                && self.settings_ui.config_panels.triggers.tab == TriggerTab::Binding;
        }
        if matches!(key, "trg-d-name" | "trg-d-delay") {
            return top == Some(FocusLayer::ConfigPanelDialog)
                && page == SettingsPage::Triggers
                && self.settings_ui.config_panels.triggers.rule_dialog.is_some();
        }
        settings_surface_top(top)
            && matches!(
                page,
                SettingsPage::Logging
                    | SettingsPage::Highlights
                    | SettingsPage::QuickCommands
                    | SettingsPage::Triggers
            )
    }

    pub(super) fn connections_modal_key_visible(&self, key: &str) -> bool {
        let Some(modal) = self.connections_ui.modal.as_ref() else {
            return false;
        };
        let tab = modal.current_tab();
        if matches!(key, "modal.name" | "modal.icon" | "modal.color") {
            return !modal.defaults_mode;
        }
        if key.starts_with("modal.forward.") || key.starts_with("modal.new_forward.") {
            return tab == UiModalTab::Ports;
        }
        if key.starts_with("modal.script.") {
            return tab == UiModalTab::LoginScripts;
        }
        if matches!(
            key,
            "modal.term"
                | "modal.keepalive_interval"
                | "modal.keepalive_count"
                | "modal.ready_timeout"
                | "modal.data_bits"
                | "modal.stop_bits"
                | "modal.flow_control"
        ) {
            return tab == UiModalTab::Advanced;
        }
        if key == "modal.password" {
            return tab == UiModalTab::General && modal.password_editor_open;
        }
        if matches!(
            key,
            "modal.host"
                | "modal.port"
                | "modal.username"
                | "modal.proxy_command"
                | "modal.socks_host"
                | "modal.socks_port"
                | "modal.http_host"
                | "modal.http_port"
                | "modal.device"
                | "modal.baud"
                | "modal.local_command"
                | "modal.local_program"
                | "modal.cwd"
                | "modal.wsl_distro"
                | "modal.wsl_user"
                | "modal.wsl_program"
                | "modal.wsl_args"
        ) || key.starts_with("modal.privkey.")
            || key.starts_with("modal.local_arg.")
            || key.starts_with("modal.env.")
        {
            return tab == UiModalTab::General;
        }
        self.ui_input_specs().iter().any(|(k, _, _, _)| k == key)
    }

    pub(super) fn connections_input_visible(&self, key: &str, top: Option<FocusLayer>) -> bool {
        if !self.settings_ui.is_open()
            || self.settings_ui.page != SettingsPage::Connections
            || !self.connections_ui.inputs.contains_key(key)
        {
            return false;
        }
        if key == "picker.search" {
            return top == Some(FocusLayer::ConnectionsPicker)
                && self.connections_ui.picker_open;
        }
        if key.starts_with("modal.") {
            if !matches!(
                top,
                Some(FocusLayer::ConnectionsModal) | Some(FocusLayer::ConnectionsDropdown)
            ) || self.connections_ui.modal.is_none()
            {
                return false;
            }
            return self
                .ui_input_specs()
                .iter()
                .any(|(k, _, _, _)| k == key)
                && self.connections_modal_key_visible(key);
        }
        if key.starts_with("group.") {
            return matches!(
                top,
                Some(FocusLayer::ConnectionsGroupModal)
                    | Some(FocusLayer::ConnectionsDropdown)
            ) && self.connections_ui.group_modal.is_some()
                && self.ui_input_specs().iter().any(|(k, _, _, _)| k == key);
        }
        if key == "page.filter" {
            return settings_surface_top(top)
                && self.connections_ui.page_tab == UiPageTab::Configs;
        }
        if key == "advanced.show_recent" {
            return settings_surface_top(top)
                && self.connections_ui.page_tab == UiPageTab::Advanced;
        }
        false
    }

    /// Validate that a recorded focus origin still refers to a mounted,
    /// visible control in the current layer context.
    pub(super) fn origin_is_valid_for_top(
        &self,
        origin: Option<&FocusOrigin>,
        top: Option<FocusLayer>,
    ) -> bool {
        let Some(origin) = origin else {
            return false;
        };
        let settings_open = self.settings_ui.is_open();
        let settings_surface = settings_surface_top(top)
            || (top == Some(FocusLayer::OverflowMenu) && settings_open)
            || (top.is_none() && settings_open);
        match origin {
            FocusOrigin::Terminal => {
                self.terminal_surface_mounted()
                    && !settings_open
                    && matches!(
                        top,
                        None | Some(FocusLayer::CommandDock)
                            | Some(FocusLayer::BottomMenu)
                            | Some(FocusLayer::TermMenu)
                            | Some(FocusLayer::OverflowMenu)
                    )
            }
            FocusOrigin::Root => true,
            FocusOrigin::CommandInput => {
                !settings_open
                    && self.bottom_bar_visible()
                    && matches!(
                        top,
                        None | Some(FocusLayer::CommandDock)
                            | Some(FocusLayer::BottomMenu)
                            | Some(FocusLayer::TermMenu)
                            | Some(FocusLayer::OverflowMenu)
                    )
            }
            FocusOrigin::PickerInput => {
                self.profile_picker_open && top == Some(FocusLayer::ProfilePicker)
            }
            FocusOrigin::TermSearchInput => {
                self.term_search.open && top == Some(FocusLayer::TerminalSearch)
            }
            FocusOrigin::PasswordInput => {
                self.password_dialog.is_some() && top == Some(FocusLayer::PasswordDialog)
            }
            FocusOrigin::QuickNameInput | FocusOrigin::QuickCommandInput => {
                self.quick_dialog.is_some() && top == Some(FocusLayer::QuickCommandDialog)
            }
            FocusOrigin::TabRenameInput => {
                self.tab_rename.is_some() && top == Some(FocusLayer::TabRenameDialog)
            }
            FocusOrigin::SettingsInput(field) => {
                settings_open
                    && settings_surface
                    && self.settings_ui.inputs.contains_key(field)
                    && self.settings_field_visible(*field)
            }
            FocusOrigin::SettingsConfigInput => {
                settings_open
                    && settings_surface
                    && self.settings_ui.page == SettingsPage::ConfigFile
                    && self.settings_ui.config_input.is_some()
            }
            FocusOrigin::PanelInput(key) => self.panel_input_visible(key, top),
            FocusOrigin::ConnectionsInput(key) => self.connections_input_visible(key, top),
            FocusOrigin::Other { scope, .. } => *scope == self.focus_scope_key(),
        }
    }

    pub(super) fn focus_scope_key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.settings_ui.main_view.hash(&mut hasher);
        self.settings_ui.page.id().hash(&mut hasher);
        self.settings_ui.appearance_tab.id().hash(&mut hasher);
        (self.settings_ui.color_tab == ColorSchemeTab::Light).hash(&mut hasher);
        self.settings_ui.mcp_tab.id().hash(&mut hasher);
        self.settings_ui.config_panels.log_tab.id().hash(&mut hasher);
        self.settings_ui.config_panels.hl_tab.id().hash(&mut hasher);
        self.settings_ui.config_panels.cmd_tab.id().hash(&mut hasher);
        self.settings_ui.config_panels.dropdown.is_some().hash(&mut hasher);
        self.settings_ui.config_panels.pending_delete.is_some().hash(&mut hasher);
        self.settings_ui.config_panels.hl_rule_dialog.is_some().hash(&mut hasher);
        self.settings_ui.config_panels.hl_group_dialog.is_some().hash(&mut hasher);
        self.settings_ui
            .config_panels
            .hl_default_name_dialog
            .is_some()
            .hash(&mut hasher);
        self.settings_ui.config_panels.cmd_group_dialog.is_some().hash(&mut hasher);
        self.settings_ui.dropdown.is_some().hash(&mut hasher);
        self.settings_ui.hotkey_capture.is_some().hash(&mut hasher);
        self.settings_ui.mcp_connections_open.hash(&mut hasher);
        self.settings_ui.theme_import.is_some().hash(&mut hasher);
        self.settings_ui.reset_defaults_dialog.hash(&mut hasher);
        self.profile_picker_open.hash(&mut hasher);
        self.connections_ui.modal.is_some().hash(&mut hasher);
        if let Some(modal) = &self.connections_ui.modal {
            modal.active_tab.id().hash(&mut hasher);
            modal.defaults_mode.hash(&mut hasher);
            modal.password_editor_open.hash(&mut hasher);
        }
        self.connections_ui.group_modal.is_some().hash(&mut hasher);
        self.connections_ui.delete_profile.is_some().hash(&mut hasher);
        self.connections_ui.delete_group.is_some().hash(&mut hasher);
        self.connections_ui.picker_open.hash(&mut hasher);
        self.connections_ui.new_menu_open.hash(&mut hasher);
        self.connections_ui.dropdown.is_some().hash(&mut hasher);
        (self.connections_ui.page_tab == UiPageTab::Advanced).hash(&mut hasher);
        self.password_dialog.is_some().hash(&mut hasher);
        self.baud_dialog.is_some().hash(&mut hasher);
        self.quick_dialog.is_some().hash(&mut hasher);
        if let Some(dialog) = &self.quick_dialog {
            dialog.group_id.hash(&mut hasher);
            dialog.edit_id.hash(&mut hasher);
        }
        self.paste_confirm.is_some().hash(&mut hasher);
        self.term_search.open.hash(&mut hasher);
        self.bottom_menu_open.hash(&mut hasher);
        self.term_menu.is_some().hash(&mut hasher);
        self.overflow_open.hash(&mut hasher);
        self.active_session_id().hash(&mut hasher);
        self.bottom_bar_visible().hash(&mut hasher);
        hasher.finish()
    }

    /// Focus a recorded origin if it is still valid; otherwise fall back to
    /// the best focus target for the current top layer.
    pub(super) fn restore_focus_origin(
        &mut self,
        origin: FocusOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layers = self.active_focus_layers();
        let top = layers.last().copied();
        if self.origin_is_valid_for_top(Some(&origin), top) {
            if self.apply_focus_origin(&origin, window, cx) {
                return;
            }
        }
        self.fallback_focus(window, cx);
    }

    pub(super) fn apply_focus_origin(
        &mut self,
        origin: &FocusOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match origin {
            FocusOrigin::Terminal => {
                if self.terminal_surface_mounted() {
                    self.focus_terminal(window, cx);
                    true
                } else {
                    false
                }
            }
            FocusOrigin::Root => {
                self.focus_root(window, cx);
                true
            }
            FocusOrigin::CommandInput => {
                if self.command_input.is_none() {
                    return false;
                }
                self.focus_command_input(window, cx);
                true
            }
            FocusOrigin::PickerInput => {
                if self.picker_input.is_none() {
                    return false;
                }
                self.focus_picker_input(window, cx);
                true
            }
            FocusOrigin::TermSearchInput => {
                if self.term_search_entity.is_none() {
                    return false;
                }
                self.focus_term_search(window, cx);
                true
            }
            FocusOrigin::PasswordInput => {
                if self.password_input.is_none() {
                    return false;
                }
                self.focus_password_input(window, cx);
                true
            }
            FocusOrigin::QuickNameInput => {
                if self.quick_name_input.is_none() {
                    return false;
                }
                self.focus_quick_name(window, cx);
                true
            }
            FocusOrigin::QuickCommandInput => {
                if let Some(input) = self.quick_command_input.clone() {
                    input.update(cx, |state, cx| state.focus(window, cx));
                    true
                } else {
                    false
                }
            }
            FocusOrigin::TabRenameInput => {
                if self.tab_rename_input.is_none() {
                    return false;
                }
                self.focus_tab_rename_input(window, cx);
                true
            }
            FocusOrigin::SettingsInput(field) => {
                if let Some(input) = self.settings_ui.inputs.get(field).cloned() {
                    input.update(cx, |state, cx| state.focus(window, cx));
                    true
                } else {
                    false
                }
            }
            FocusOrigin::SettingsConfigInput => {
                if let Some(input) = self.settings_ui.config_input.clone() {
                    input.update(cx, |state, cx| state.focus(window, cx));
                    true
                } else {
                    false
                }
            }
            FocusOrigin::PanelInput(key) => {
                if let Some(input) = self.settings_ui.config_panels.inputs.get(key).cloned() {
                    input.update(cx, |state, cx| state.focus(window, cx));
                    true
                } else {
                    false
                }
            }
            FocusOrigin::ConnectionsInput(key) => {
                if let Some(input) = self.connections_ui.inputs.get(key).cloned() {
                    input.update(cx, |state, cx| state.focus(window, cx));
                    true
                } else {
                    false
                }
            }
            FocusOrigin::Other { handle, .. } => {
                window.focus(handle, cx);
                true
            }
        }
    }

    pub(super) fn fallback_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let layers = self.active_focus_layers();
        let top = layers.last().copied();
        match top {
            Some(FocusLayer::ConnectionsModal) => {
                self.ensure_connections_modal_focus(window, cx)
            }
            Some(FocusLayer::ConnectionsGroupModal) => {
                self.ensure_connections_group_focus(window, cx)
            }
            Some(FocusLayer::ConnectionsPicker) => {
                self.ensure_connections_picker_focus(window, cx)
            }
            Some(FocusLayer::PasswordDialog) => {
                self.ensure_password_dialog_focus(window, cx)
            }
            Some(FocusLayer::QuickCommandDialog) => self.focus_quick_name(window, cx),
            Some(FocusLayer::TabRenameDialog) => self.focus_tab_rename_input(window, cx),
            Some(FocusLayer::ConfigPanelDialog) => {
                self.ensure_config_dialog_focus(window, cx)
            }
            Some(FocusLayer::ProfilePicker) => self.ensure_picker_focus(window, cx),
            Some(FocusLayer::TerminalSearch) => self.ensure_term_search_focus(window, cx),
            Some(
                FocusLayer::Settings
                | FocusLayer::SettingsDropdown
                | FocusLayer::SettingsHotkeyCapture
                | FocusLayer::PanelDropdown
                | FocusLayer::PendingPanelDelete
                | FocusLayer::McpConnectionsDialog
                | FocusLayer::ConnectionsDeleteConfirm
                | FocusLayer::BaudDialog,
            ) => self.focus_root(window, cx),
            Some(_) => {
                if self.settings_ui.is_open() {
                    self.focus_root(window, cx);
                } else if self.terminal_surface_mounted() {
                    self.focus_terminal(window, cx);
                } else {
                    self.focus_root(window, cx);
                }
            }
            None => {
                if self.terminal_surface_mounted() {
                    self.focus_terminal(window, cx);
                } else {
                    self.focus_root(window, cx);
                }
            }
        }
    }

    pub(super) fn ensure_picker_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker_input.is_some() {
            self.focus_picker_input(window, cx);
        } else {
            self.focus_root(window, cx);
        }
    }

    pub(super) fn ensure_term_search_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.term_search_entity.is_some() {
            self.focus_term_search(window, cx);
        } else {
            self.focus_root(window, cx);
        }
    }

    pub(super) fn ensure_password_dialog_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_input.is_some() {
            self.focus_password_input(window, cx);
        } else {
            self.focus_root(window, cx);
        }
    }

    pub(super) fn focus_connections_input_prefix(
        &mut self,
        prefix: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = self
            .ui_input_specs()
            .into_iter()
            .find(|(k, _, _, _)| k.starts_with(prefix))
            .map(|(k, _, _, _)| k);
        let Some(key) = key else {
            return false;
        };
        let Some(entity) = self.connections_ui.inputs.get(&key).cloned() else {
            return false;
        };
        entity.update(cx, |state, cx| state.focus(window, cx));
        true
    }

    pub(super) fn ensure_connections_modal_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_connections_input_prefix("modal.", window, cx) {
            self.focus_root(window, cx);
        }
    }

    pub(super) fn ensure_connections_group_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_connections_input_prefix("group.", window, cx) {
            self.focus_root(window, cx);
        }
    }

    pub(super) fn ensure_connections_picker_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_connections_input_prefix("picker.", window, cx) {
            self.focus_root(window, cx);
        }
    }

    pub(super) fn ensure_config_dialog_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = if self.settings_ui.config_panels.hl_rule_dialog.is_some() {
            Some("hl-d-name")
        } else if self.settings_ui.config_panels.hl_group_dialog.is_some() {
            Some("hl-g-name")
        } else if self.settings_ui.config_panels.hl_default_name_dialog.is_some() {
            Some("hl-def-g-name")
        } else if self.settings_ui.config_panels.cmd_group_dialog.is_some() {
            Some("cmd-g-name")
        } else {
            None
        };
        if let Some(key) = key {
            if let Some(entity) = self.settings_ui.config_panels.inputs.get(key).cloned() {
                entity.update(cx, |state, cx| state.focus(window, cx));
                return;
            }
        }
        self.focus_root(window, cx);
    }
}
