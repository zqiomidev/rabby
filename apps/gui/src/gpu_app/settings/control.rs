//! Settings state, persistence & interactions — control.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn set_app_locale(&mut self, locale: Option<&'static str>, cx: &mut Context<Self>) {
        let locale = locale.map(str::to_string);
        self.settings_ui.dropdown = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_app_locale(yaml, locale.as_deref())
        });
    }

    // ------------------------------------------------------------------
    // Anchored select dropdowns
    // ------------------------------------------------------------------

}
impl GuiApp {
    pub(in crate::gpu_app) fn settings_dropdown_options(
        &self,
        kind: SettingsDropdownKind,
    ) -> Vec<(String, bool)> {
        match kind {
            SettingsDropdownKind::Language => {
                let current = self.settings.locale.as_deref();
                let normalized = current.and_then(crate::i18n::normalize_locale);
                vec![
                    (t("settings.language.auto"), current.is_none()),
                    ("中文（简体）".to_string(), normalized == Some("zh-CN")),
                    ("English".to_string(), normalized == Some("en-US")),
                ]
            }
            SettingsDropdownKind::RightClick => {
                let current = self.terminal_ui.right_click;
                [
                    (RightClickMode::Off, t("settings.terminal.right_click.off")),
                    (RightClickMode::Menu, t("settings.terminal.right_click.menu")),
                    (RightClickMode::Paste, t("settings.terminal.right_click.paste")),
                    (
                        RightClickMode::Clipboard,
                        t("settings.terminal.right_click.clipboard"),
                    ),
                ]
                .into_iter()
                .map(|(mode, label)| (label, current == mode))
                .collect()
            }
            SettingsDropdownKind::FontFamily => {
                let current = self.settings.mono_font.clone();
                font_family_choices(&current)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::FontSize => {
                let current = pixel_label(self.settings.mono_size);
                pixel_choices(FONT_SIZE_CHOICES, self.settings.mono_size)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::LineHeight => {
                let current = format_float(self.settings.line_height);
                numeric_choices(LINE_HEIGHT_CHOICES, self.settings.line_height)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::FontWeight => weight_choices(self.settings.font_weight),
            SettingsDropdownKind::FontWeightBold => {
                weight_choices(self.settings.font_weight_bold)
            }
            SettingsDropdownKind::CursorShape => {
                let current = self.terminal_ui.cursor_shape;
                cursor_shape_choices()
                    .into_iter()
                    .map(|(label, shape)| (label, shape == current))
                    .collect()
            }
            SettingsDropdownKind::Density => density_choices()
                .into_iter()
                .map(|(label, density)| (label, density == self.density))
                .collect(),
            SettingsDropdownKind::UiFont => {
                let current_system = is_system_ui_font(&self.settings.ui_font);
                let current = self.settings.ui_font.trim().to_string();
                ui_font_choices(&self.settings.ui_font)
                    .into_iter()
                    .map(|(label, value)| {
                        let selected = if value.is_empty() {
                            current_system
                        } else {
                            value == current
                        };
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::UiSize => {
                let current = pixel_label(self.settings.ui_size);
                pixel_choices(UI_SIZE_CHOICES, self.settings.ui_size)
                    .into_iter()
                    .map(|label| {
                        let selected = label == current;
                        (label, selected)
                    })
                    .collect()
            }
            SettingsDropdownKind::UiScale => ui_scale_choices()
                .into_iter()
                .map(|(label, scale)| (label, (scale - self.ui_scale).abs() < 1e-4))
                .collect(),
            SettingsDropdownKind::CloseBehavior => close_behavior_choices()
                .into_iter()
                .map(|(label, behavior)| (label, behavior == self.close_behavior))
                .collect(),
            SettingsDropdownKind::SyncMode => {
                let current = self.settings_ui.sync_form.mode;
                SyncMethod::ALL
                    .into_iter()
                    .map(|method| (t(method.label_key()), method == current))
                    .collect()
            }
        }
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn toggle_settings_dropdown(
        &mut self,
        kind: SettingsDropdownKind,
        cx: &mut Context<Self>,
    ) {
        if self
            .settings_ui
            .dropdown
            .is_some_and(|open| open.kind == kind)
        {
            self.settings_ui.dropdown = None;
            cx.notify();
            return;
        }
        let options = self.settings_dropdown_options(kind);
        let highlighted = options
            .iter()
            .position(|(_, selected)| *selected)
            .unwrap_or(0);
        self.settings_ui.dropdown = Some(SettingsDropdown { kind, highlighted });
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn move_settings_dropdown_highlight(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(open) = self.settings_ui.dropdown else {
            return;
        };
        if delta == 0 {
            return;
        }
        let len = self.settings_dropdown_options(open.kind).len();
        if len == 0 {
            return;
        }
        let next = (open.highlighted as i32 + delta).rem_euclid(len as i32) as usize;
        self.settings_ui.dropdown = Some(SettingsDropdown {
            kind: open.kind,
            highlighted: next,
        });
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn confirm_settings_dropdown_highlight(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.settings_ui.dropdown else {
            return;
        };
        self.apply_settings_dropdown_choice(open.kind, open.highlighted, window, cx);
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn apply_settings_dropdown_choice(
        &mut self,
        kind: SettingsDropdownKind,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.dropdown = None;
        match kind {
            SettingsDropdownKind::Language => match index {
                0 => self.set_app_locale(None, cx),
                1 => self.set_app_locale(Some("zh-CN"), cx),
                _ => self.set_app_locale(Some("en-US"), cx),
            },
            SettingsDropdownKind::RightClick => {
                let mode = match index {
                    0 => RightClickMode::Off,
                    1 => RightClickMode::Menu,
                    2 => RightClickMode::Paste,
                    _ => RightClickMode::Clipboard,
                };
                self.set_terminal_right_click(mode, cx);
            }
            SettingsDropdownKind::FontFamily => {
                if let Some(family) = font_family_choices(&self.settings.mono_font).get(index).cloned() {
                    self.handle_settings_field_change(SettingsField::FontFamily, family, cx);
                }
            }
            SettingsDropdownKind::FontSize => {
                if let Some(size) = numeric_choices(FONT_SIZE_CHOICES, self.settings.mono_size)
                    .get(index)
                    .cloned()
                {
                    self.handle_settings_field_change(SettingsField::FontSize, size, cx);
                }
            }
            SettingsDropdownKind::LineHeight => {
                if let Some(line_height) =
                    numeric_choices(LINE_HEIGHT_CHOICES, self.settings.line_height)
                        .get(index)
                        .cloned()
                {
                    self.handle_settings_field_change(SettingsField::LineHeight, line_height, cx);
                }
            }
            SettingsDropdownKind::FontWeight => {
                if let Some((label, _)) = weight_choices(self.settings.font_weight).get(index) {
                    if let Ok(weight) = label.parse::<u32>() {
                        self.set_font_weight(weight, cx);
                    }
                }
            }
            SettingsDropdownKind::FontWeightBold => {
                if let Some((label, _)) =
                    weight_choices(self.settings.font_weight_bold).get(index)
                {
                    if let Ok(weight) = label.parse::<u32>() {
                        self.set_font_weight_bold(weight, cx);
                    }
                }
            }
            SettingsDropdownKind::CursorShape => {
                if let Some(shape) = cursor_shape_choices()
                    .get(index)
                    .map(|(_, shape)| *shape)
                {
                    self.set_terminal_cursor_shape(shape, cx);
                }
            }
            SettingsDropdownKind::Density => {
                let density = match index {
                    0 => UiDensity::Compact,
                    1 => UiDensity::Cozy,
                    _ => UiDensity::Comfortable,
                };
                self.set_density(density, cx);
            }
            SettingsDropdownKind::UiFont => {
                if let Some((_, value)) = ui_font_choices(&self.settings.ui_font)
                    .get(index)
                    .cloned()
                {
                    self.handle_settings_field_change(SettingsField::UiFont, value, cx);
                }
            }
            SettingsDropdownKind::UiSize => {
                if let Some(size) = numeric_choices(UI_SIZE_CHOICES, self.settings.ui_size)
                    .get(index)
                    .cloned()
                {
                    self.handle_settings_field_change(SettingsField::UiSize, size, cx);
                }
            }
            SettingsDropdownKind::UiScale => {
                if let Some((_, scale)) = ui_scale_choices().get(index).cloned() {
                    self.set_ui_scale(scale, cx);
                }
            }
            SettingsDropdownKind::CloseBehavior => {
                let behavior = match index {
                    0 => CloseBehavior::Tray,
                    _ => CloseBehavior::Exit,
                };
                self.set_close_behavior(behavior, cx);
            }
            SettingsDropdownKind::SyncMode => {
                if let Some(method) = SyncMethod::ALL.get(index).copied() {
                    self.set_sync_mode(method, cx);
                }
            }
        }
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_density(&mut self, density: UiDensity, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| patch_app_density(yaml, density));
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_close_behavior(
        &mut self,
        behavior: CloseBehavior,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| patch_app_close_behavior(yaml, behavior));
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_exit_daemon_on_gui_close(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_app_exit_daemon_on_gui_close(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_show_fps(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| patch_app_show_fps(yaml, enabled));
    }

    pub(in crate::gpu_app) fn set_show_tab_icons(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_app_show_tab_icons(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_font_weight(&mut self, weight: u32, cx: &mut Context<Self>) {
        let weight = weight.clamp(100, 900);
        self.settings_apply_patch(cx, true, move |yaml| patch_font_weight(yaml, weight));
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_font_weight_bold(&mut self, weight: u32, cx: &mut Context<Self>) {
        let weight = weight.clamp(100, 900);
        self.settings_apply_patch(cx, true, move |yaml| patch_font_weight_bold(yaml, weight));
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_cursor_shape(
        &mut self,
        shape: CursorShapePref,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_cursor_shape(yaml, shape)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_cursor_blink(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !enabled {
            self.cursor_blink_visible = true;
        }
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_cursor_blink(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_ui_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        let scale = scale.clamp(1.0, 1.5);
        self.settings_apply_patch(cx, true, move |yaml| patch_app_ui_scale(yaml, scale));
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_general_tab(
        &mut self,
        tab: GeneralTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.general_tab != tab {
            self.settings_ui.general_tab = tab;
            self.release_settings_transient_focus(window, cx);
            if tab == GeneralTab::About {
                self.sync_about_tab_on_enter(cx);
            }
            cx.notify();
        }
    }

    pub(in crate::gpu_app) fn set_restore_layout(&mut self, restore: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_workspace_restore_layout(yaml, restore)
        });
    }

    pub(in crate::gpu_app) fn set_restore_sessions(&mut self, restore: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            crate::workspace_config::patch_workspace_restore_sessions(yaml, restore)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_font_ligatures(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_font_ligatures(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_copy_on_select(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_copy_on_select(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_right_click(&mut self, mode: RightClickMode, cx: &mut Context<Self>) {
        self.settings_ui.dropdown = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_right_click(yaml, mode)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_paste_on_middle_click(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_paste_on_middle_click(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_warn_on_multiline_paste(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_warn_on_multiline_paste(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_trim_whitespace_on_paste(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_trim_whitespace_on_paste(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_bracketed_paste(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_bracketed_paste(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_scroll_on_input(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_scroll_on_input(yaml, enabled)
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_terminal_scroll_on_output(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_terminal_scroll_on_output(yaml, enabled)
        });
    }

}
impl GuiApp {
    /// Enable/disable an external or WASM plugin by patching
    /// `plugins.entries.<id>.enabled` in `global.yaml` (comment-preserving,
    /// via the shared Core-backed settings save queue). Core `plugin.list`
    /// re-syncs after the save / `plugin.changed` reload.
    pub(in crate::gpu_app) fn set_plugin_enabled(
        &mut self,
        plugin_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_warning(t("settings.daemon_offline"), cx);
            cx.notify();
            return;
        }
        let id = plugin_id.to_string();
        // Optimistic immediate effect (also applied when the YAML reloads).
        for row in &mut self.plugins {
            if row.id == id {
                row.enabled = enabled;
                row.state = if enabled {
                    rabby_protocol::PluginRuntimeState::Running
                } else {
                    rabby_protocol::PluginRuntimeState::Disabled
                };
            }
        }
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_plugin_enabled(yaml, &id, enabled)
        });
        self.request_plugin_list();
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_theme_mode_pref(&mut self, mode: ThemeModePref, cx: &mut Context<Self>) {
        self.settings_apply_patch(cx, true, move |yaml| patch_app_theme_mode(yaml, mode));
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn select_color_theme(
        &mut self,
        theme_id: String,
        tab: ColorSchemeTab,
        cx: &mut Context<Self>,
    ) {
        self.settings_apply_patch(cx, true, move |yaml| match tab {
            ColorSchemeTab::Dark => patch_app_theme(yaml, &theme_id),
            ColorSchemeTab::Light => patch_app_theme_light(yaml, &theme_id),
        });
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn toggle_color_tab(&mut self, tab: ColorSchemeTab, cx: &mut Context<Self>) {
        self.settings_ui.color_tab = tab;
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_appearance_tab(
        &mut self,
        tab: AppearanceTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.appearance_tab != tab {
            self.settings_ui.appearance_tab = tab;
            // Switching the outer tab hides the active tab's inputs (notably
            // the color search box); release focus so typing cannot leak into
            // a hidden field, and drop transient menu/capture state.
            self.settings_ui.dropdown = None;
            self.settings_ui.hotkey_capture = None;
            self.settings_ui.hotkey_capture_error = None;
            if let Some(handle) = &self.root_focus {
                window.focus(handle, cx);
            }
            cx.notify();
        }
    }

    // ------------------------------------------------------------------
    // MCP save / reset
    // ------------------------------------------------------------------

}
impl GuiApp {
    pub(in crate::gpu_app) fn set_mcp_tab(
        &mut self,
        tab: McpTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.mcp_tab != tab {
            self.settings_ui.mcp_tab = tab;
            // Switching tabs must keep form drafts, but any hidden input that
            // still owns focus has to release it so typing cannot leak into
            // another tab's field.
            if let Some(handle) = &self.root_focus {
                window.focus(handle, cx);
            }
            cx.notify();
        }
    }

}


impl GuiApp {
    /// Restore default settings (destructive): ask for confirmation first.
    pub(in crate::gpu_app) fn open_reset_defaults_dialog(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.reset_defaults_dialog = true;
        self.settings_ui.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn cancel_reset_defaults(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.reset_defaults_dialog = false;
        cx.notify();
    }

    /// Write the authoritative default global template through Core, then
    /// reset the native quick-commands store. User connection profiles and
    /// keychain secrets are never touched.
    pub(in crate::gpu_app) fn confirm_reset_defaults(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.reset_defaults_dialog = false;
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_error(t("settings.daemon_offline"), cx);
            cx.notify();
            return;
        }
        // Drop any optimistic local edits so Core's authoritative template
        // becomes the single source of truth.
        self.settings_ui.desired_content = None;
        self.settings_ui.save_debounce_at = None;
        self.settings_ui.save_status = SaveStatus::Idle;
        self.settings_ui.save_error = None;
        self.settings_ui.field_errors.clear();
        self.settings_save_in_flight = false;
        self.settings_dirty = false;
        self.settings_save_at = None;
        let rid = self.ipc.profile_read("global");
        self.track(rid, Pending::ResetDefaultsFetch { attempt: 0 });
        cx.notify();
    }

    /// Called after Core confirms the default global template landed.
    pub(in crate::gpu_app) fn finish_reset_defaults(&mut self, cx: &mut Context<Self>) {
        self.commit_quick_commands_profile(
            crate::quick_commands::QuickCommandsProfile::default(),
            QuickCommandsSaveAction::ResetDefaults,
            cx,
        );
        self.sync_config_panels(&crate::workspace_config::default_global_template(), cx);
        self.refresh_quick_picker_items();
        self.rebuild_picker_items();
        if self.settings_ui.page == SettingsPage::Mcp {
            self.sync_mcp_form_from_doc();
            self.request_mcp_status();
        }
        if self.settings_ui.page == SettingsPage::ConfigSync {
            self.sync_sync_form_from_doc();
            self.request_sync_status();
        }
        self.notice_info(t("settings.general.reset_done"), cx);
        cx.notify();
    }
}
