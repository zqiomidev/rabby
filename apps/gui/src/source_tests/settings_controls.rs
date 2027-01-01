//! Source assertion tests: settings_controls.

use super::*;

#[test]
fn ui_feedback_controls_use_uniform_select_width_and_trigger_toggle() {
    let view = source("gpu_app/settings_view");
    let widgets = source("gpu_app/widgets");
    let connections = source("gpu_app/connections");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");
    assert!(widgets.contains("fn anchored_select"));
    assert!(!widgets.contains("SELECT_CONTROL_WIDTH"));
    assert!(widgets.contains(
        ".flex_1()\n                .min_w(gpui::rems(0.0 / 13.0))\n                .truncate()"
    ));
    assert!(view.contains(".width(p.metric(MetricsKey::SelectWidth))"));
    assert!(view.contains("t(\"settings.plugins.empty\")"));
    assert!(!view.contains(".children(status),"));
    assert_eq!(view.matches("render_save_status(").count(), 0);
    // Overlay triggers toggle once on mouse-down (mouse-up clicks ignored)
    // while the occluding backdrop closes unconditionally, so a repeat press
    // cannot close and reopen the same panel.
    assert!(widgets.contains("toggle_on_press"));
    assert!(widgets.contains("matches!(event, ClickEvent::Mouse(_))"));
    assert!(connections.contains("toggle_on_press: true"));
    assert!(connections.contains("MetricsKey::DropdownOffsetY"));
    let picker = source("gpu_app/picker.rs");
    let topbar = source("gpu_app/topbar.rs");
    assert!(picker.contains("picker_button_rect"));
    assert!(topbar.contains("fn picker_button_rect("));
    assert!(!topbar.contains("open-help"));
    assert!(zh.contains("empty: \"当前暂无已安装的插件\""));
    assert!(en.contains("empty: \"No plugins installed yet\""));
    // Profile names in the connections list use the control-width token,
    // never a hard-coded 180px truncation.
    assert!(connections.contains(".max_w(p.metric_rem(MetricsKey::ControlWidth))"));
    assert!(!connections.contains(".max_w(px(180.))"));
    assert!(!connections.contains(".max_w(rp(180.))"));
}

#[test]
fn native_command_bar_and_logging_own_dock_and_status_segments() {
    let lib = source("lib.rs");
    let qc = source("quick_commands.rs");
    let app = source("gpu_app");
    let bottom = source("gpu_app/bottom.rs");
    let status_bar = source("gpu_app/status_bar.rs");
    let topbar = source("gpu_app/topbar.rs");
    let settings = source("gpu_app/settings");
    let settings_view = source("gpu_app/settings_view");
    let settings_widgets = source("gpu_app/widgets");
    let config = source("settings_config");
    let dialogs = source("gpu_app/connection_dialogs.rs");
    let picker = source("gpu_app/picker.rs");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");

    // Quick-command data is a Core-managed `quick-commands` Profile (YAML,
    // read/saved over IPC); no local JSON file path remains.
    assert!(lib.contains("pub mod quick_commands;"));
    assert!(!lib.contains("pub mod plugin_host;"));
    assert!(qc.contains("QUICK_COMMANDS_PROFILE_ID"));
    assert!(qc.contains("load_from_profile("));
    assert!(qc.contains("apply_local("));
    assert!(!qc.contains("quick_commands.json"));
    assert!(!qc.contains("std::fs"));
    assert!(!qc.contains("state_dir"));
    assert!(!qc.contains("legacy_data_file_path"));
    assert!(!qc.contains("LEGACY_COMMAND_BAR_PLUGIN_ID"));
    assert!(qc.contains("toggle_visible"));
    let quick_controller = source("gpu_app/controller/quick_profile.rs");
    assert!(quick_controller.contains("profile_read("));
    assert!(quick_controller.contains("profile_save("));
    assert!(quick_controller.contains("profile_create("));
    assert!(quick_controller.contains("QUICK_COMMANDS_PROFILE_ID"));

    // App wiring: native dock state, native session.logging RPC, no plugin
    // delegates for command-bar / logging.
    assert!(app.contains("quick_commands_store: QuickCommandsStore"));
    assert!(app.contains("session_logging("));
    assert!(app.contains("apply_plugin_list"));
    assert!(app.contains("quick_not_editable"));
    assert!(app.contains("display_quick_chips"));
    assert!(!app.contains("plugin_host"));
    assert!(!app.contains("command_bar_plugin_disabled"));
    assert!(!app.contains("logging_plugin_disabled"));
    assert!(bottom.contains("set_session_bottom_bar_visible"));
    assert!(bottom.contains("resolve_group_for"));

    // Status-bar right action order is strictly plugin-more -> native
    // segments (command-bar toggle then logging) -> external plugin segments
    // -> serial baud action (serial sessions only) -> reconnect (rightmost).
    let more_at = status_bar
        .find(".children(plugin_more)")
        .expect("plugin_more in status bar");
    let segments_at = status_bar
        .find(".children(plugin_segments)")
        .expect("plugin_segments in status bar");
    let baud_at = status_bar
        .find(".children(serial_baud_action)")
        .expect("serial baud action in status bar");
    let reconnect_at = status_bar
        .find(".children(reconnect)")
        .expect("reconnect in status bar");
    assert!(
        more_at < segments_at && segments_at < baud_at && baud_at < reconnect_at,
        "status bar action segment order"
    );
    assert!(status_bar.contains("render_command_bar_segment"));
    assert!(status_bar.contains("render_recording_segment"));
    assert!(status_bar.contains("status-dock-toggle"));
    assert!(status_bar.contains("status-recording"));
    assert!(status_bar.contains("status-baud"));
    assert!(status_bar.contains("status-reconnect"));
    assert!(status_bar.contains("topbar.hide_quick_commands"));
    assert!(status_bar.contains("topbar.show_quick_commands"));
    assert!(!topbar.contains("toggle-bottom-bar"));

    // Settings → Plugins renders Core plugin.list rows (external + WASM)
    // with a comment-preserving enable toggle plus editable WASM default
    // resource limits; stale empty-state/description copy is gone.
    assert!(settings_view.contains("settings-plugin-toggle-"));
    assert!(settings_view.contains("settings-plugins-folder"));
    assert!(settings_view.contains("open_plugins_folder"));
    assert!(settings.contains("open_plugins_folder"));
    assert!(settings_view.contains("set_plugin_enabled"));
    assert!(settings_view.contains("settings.plugins.folder"));
    assert!(settings_view.contains("settings.plugins.kind.wasm"));
    assert!(settings_view.contains("settings.plugins.kind.external"));
    assert!(settings_view.contains("settings.plugins.state.enabled"));
    assert!(settings_view.contains("settings.plugins.state.disabled"));
    assert!(settings_view.contains("settings.plugins.state.invalid"));
    assert!(settings_view.contains("settings.plugins.diagnostic.error"));
    assert!(settings_view.contains("settings.plugins.diagnostic.warning"));
    assert!(settings_view.contains("settings.plugins.last_error"));
    assert!(settings_view.contains("settings.plugins.wasm.title"));
    assert!(settings_view.contains("settings.plugins.wasm.memory_desc"));
    assert!(settings_view.contains("settings.plugins.wasm.fuel_desc"));
    assert!(settings_view.contains("settings.plugins.wasm.timeout_desc"));
    assert!(settings_view.contains("settings.plugins.installed"));
    assert!(settings_view.contains("settings-plugins-installed-list"));
    assert!(settings_view.contains("SettingsField::WasmDefaultMemory"));
    assert!(settings_view.contains("SettingsField::WasmDefaultFuel"));
    assert!(settings_view.contains("SettingsField::WasmDefaultTimeout"));
    assert!(!settings_view.contains("plugin_contributions_summary"));
    assert!(!settings_view.contains("settings.plugins.description"));
    assert!(!settings_view.contains("settings.plugins.empty_title"));
    assert!(!settings_view.contains("settings.plugins.empty_desc"));
    assert!(!settings_view.contains("settings.plugins.contributions"));
    assert!(settings_view.contains("PluginKind::Wasm"));
    assert!(settings.contains("set_plugin_enabled"));
    assert!(settings.contains("patch_plugin_enabled"));
    assert!(settings.contains("patch_wasm_default_max_memory_bytes"));
    assert!(settings.contains("patch_wasm_default_max_fuel"));
    assert!(settings.contains("patch_wasm_default_timeout_ms"));
    assert!(config.contains("pub fn patch_plugin_enabled"));
    assert!(config.contains("pub fn patch_wasm_default_max_memory_bytes"));
    assert!(config.contains("pub fn patch_wasm_default_max_fuel"));
    assert!(config.contains("pub fn patch_wasm_default_timeout_ms"));

    // Picker, password and baud dialogs share the top-centered Tabby
    // floating-card chrome via the shared Dialog/elevated panel (no dark
    // scrim).
    for source in [picker, dialogs] {
        assert!(source.contains("Dialog::new("));
        assert!(source.contains(".top(top_bar_h)"));
        assert!(!source.contains("elevated_panel("));
    }
    assert!(settings_widgets.contains("fn elevated_panel"));
    assert!(settings_widgets.contains("DialogPlacement::Top"));
    assert!(settings_widgets.contains("DialogPlacement::Top => 0.0"));
    assert!(settings_widgets.contains("bg(p.bg_elevated)"));
    assert!(settings_widgets.contains("border_color(p.border_default)"));
    assert!(settings_widgets.contains("shadow_md()"));
    assert!(settings_widgets.contains("MetricsKey::RadiusLg"));
    assert!(!picker.contains("rgba("));
    assert!(!dialogs.contains("rgba("));
    assert!(!dialogs.contains("0x00000059"));
    assert!(dialogs.contains("password-dialog"));
    assert!(dialogs.contains("baud-dialog"));
    assert!(dialogs.contains("default_baud_index"));

    // Locale keys for plugin controls/degrades exist in both locales;
    // stale plugin UI contribution/empty-state copy is gone.
    for text in [zh, en] {
        for key in [
            "plugin_disabled:",
            "wasm:",
            "memory:",
            "memory_desc:",
            "fuel:",
            "fuel_desc:",
            "timeout:",
            "timeout_desc:",
            "installed:",
            "kind:",
            "diagnostic:",
            "last_error:",
        ] {
            assert!(text.contains(key), "missing locale key {key}");
        }
        assert!(!text.contains("targets:"));
        assert!(!text.contains("contributions:"));
        assert!(!text.contains("empty_title:"));
        assert!(!text.contains("empty_desc:"));
        assert!(!text.contains("global.yaml"));
        assert!(!text.contains("MCP Client"));
        assert!(!text.contains("MCP client"));
        assert!(!text.contains("日志录制与底部命令栏为原生功能"));
        assert!(!text.contains("Logging and the bottom command bar are native features"));
    }
}

#[test]
fn regular_settings_controls_are_wired_and_inert_ones_removed() {
    let app = source("gpu_app");
    let settings = source("gpu_app/settings");
    let view = source("gpu_app/settings_view");
    let config = source("settings_config");
    let topbar = source("gpu_app/topbar.rs");
    let about = source("gpu_app/about.rs");

    // Every retained page/control id and the state + Core patch it drives.
    let wired: &[(&str, &[&str])] = &[
        (
            "general/language",
            &[
                "\"settings-language\"",
                "SettingsDropdownKind::Language",
                "set_app_locale",
                "patch_app_locale",
            ],
        ),
        (
            "general/layout-controls",
            &[
                "\"settings-window-restore-layout\"",
                "set_restore_layout",
                "patch_workspace_restore_layout",
            ],
        ),
        (
            "appearance/interface-controls",
            &[
                "\"settings-window-density\"",
                "\"settings-window-ui-font\"",
                "\"settings-window-ui-size\"",
                "\"settings-window-ui-scale\"",
                "\"settings-appearance-show-tab-icons\"",
                "set_show_tab_icons",
                "patch_app_show_tab_icons",
                "SettingsField::UiFont",
                "SettingsField::UiSize",
                "SettingsDropdownKind::UiScale",
                "set_density",
                "patch_app_density",
                "patch_font_ui",
                "patch_font_ui_size",
            ],
        ),
        (
            "appearance/tabs",
            &[
                "AppearanceTab",
                "appearance_tab",
                "set_appearance_tab",
                "\"settings-appearance-tab-{}\"",
                "settings.appearance.tab.interface",
                "settings.appearance.tab.font",
                "settings.appearance.tab.colors",
            ],
        ),
        (
            "appearance/font-controls",
            &[
                "\"settings-appearance-ligatures\"",
                "SettingsField::FontFamily",
                "SettingsField::FontSize",
                "SettingsField::LineHeight",
                "set_font_ligatures",
                "patch_font_mono",
                "patch_font_mono_size",
                "patch_font_line_height",
            ],
        ),
        (
            "appearance/system-fonts",
            &[
                "installed_system_fonts",
                "merge_font_family_choices",
                "merge_ui_font_choices",
                "windows_font_registry_names",
                "OnceLock",
            ],
        ),
        (
            "appearance/theme-import",
            &[
                "\"settings-theme-import\"",
                "\"theme-import-dialog\"",
                "\"theme-import-overwrite\"",
                "\"theme-import-rename\"",
                "\"theme-import-cancel\"",
                "choose_theme_import_file",
                "crate::file_dialog::pick_theme_file",
                "ThemeImportFormat::from_path",
                "MissingExtension",
                "read_theme_import",
                "Pending::ThemeImportSave",
                "Pending::ThemeImportConflictFetch",
                "register_yaml",
            ],
        ),
        (
            "appearance/colors-controls",
            &[
                "\"settings-color-mode\"",
                "\"settings-colors-tab-dark\"",
                "\"settings-colors-tab-light\"",
                "\"settings-theme-{}",
                "set_theme_mode_pref",
                "select_color_theme",
                "toggle_color_tab",
            ],
        ),
        (
            "terminal/controls",
            &[
                "\"settings-terminal-scroll-on-input\"",
                "\"settings-terminal-scroll-on-output\"",
                "\"settings-terminal-right-click\"",
                "\"settings-terminal-middle-paste\"",
                "\"settings-terminal-copy-on-select\"",
                "\"settings-terminal-warn-multiline-paste\"",
                "\"settings-terminal-trim-paste-whitespace\"",
                "\"settings-terminal-bracketed-paste\"",
                "SettingsDropdownKind::RightClick",
                "set_terminal_right_click",
                "set_terminal_scroll_on_input",
                "set_terminal_scroll_on_output",
                "set_terminal_paste_on_middle_click",
                "set_terminal_copy_on_select",
                "set_terminal_warn_on_multiline_paste",
                "set_terminal_trim_whitespace_on_paste",
                "set_terminal_bracketed_paste",
            ],
        ),
        (
            "hotkeys/controls",
            &[
                "\"hotkey-add-{}",
                "\"hotkey-remove-{}-{}",
                "\"hotkey-remove-default-{}-{}",
                "\"hotkey-capture-{}",
                "SettingsField::HotkeySearch",
                "begin_hotkey_capture",
                "remove_hotkey_binding",
                "disable_default_hotkey",
                "default_binding_disabled_for",
                "handle_hotkey_capture",
                "combo_conflicts",
                "patch_keymap_bindings",
                "patch_keymap_disabled_bindings",
            ],
        ),
        (
            "config-file/controls",
            &[
                "\"settings-config-editor\"",
                "\"settings-config-save\"",
                "\"settings-config-open-folder\"",
                "save_config_text",
                "open_profiles_folder",
                "strip_yaml_comments",
            ],
        ),
        (
            "config-sync/page",
            &[
                "render_settings_config_sync",
                "settings.nav.config_sync",
                "\"settings-sync-enabled\"",
                "\"settings-sync-mode\"",
                "\"settings-config-sync-folder\"",
                "\"settings-sync-password-save\"",
                "\"settings-sync-now\"",
                "SettingsDropdownKind::SyncMode",
                "set_sync_enabled",
                "set_sync_auto_sync",
                "set_sync_mode",
                "choose_sync_folder",
                "save_sync_password",
                "sync_now",
                "parse_sync_settings",
                "patch_sync_enabled",
                "patch_sync_mode",
                "patch_sync_folder",
                "patch_sync_webdav_url",
                "sync_set_password",
            ],
        ),
        (
            "about/help-page",
            &[
                "\"settings-about-check-update\"",
                "\"settings-about-github\"",
                "\"settings-about-issues\"",
                "\"settings-about-config-folder\"",
                "render_settings_about",
                "open_external_url",
                "open_profiles_folder",
            ],
        ),
        (
            "plugins/wasm-limits",
            &[
                "SettingsField::WasmDefaultMemory",
                "SettingsField::WasmDefaultFuel",
                "SettingsField::WasmDefaultTimeout",
                "parse_wasm_memory_mib",
                "patch_wasm_default_max_memory_bytes",
                "patch_wasm_default_max_fuel",
                "patch_wasm_default_timeout_ms",
                "\"settings-plugins-folder\"",
            ],
        ),
    ];
    for (name, needles) in wired {
        for needle in *needles {
            let haystacks = [app, settings, view, config, topbar, about];
            assert!(
                haystacks.iter().any(|source| source.contains(needle)),
                "{name}: control/wiring missing: {needle}"
            );
        }
    }
    // Inert animation toggle and its state were removed; interactive
    // controls never render disabled placeholders or fake switches.
    // Config file page: no description/defaults button, editor fills window
    // height directly, comments are stripped for display, folder button.
    assert!(view.contains(
            ".id(\"settings-config-editor\")\n            .flex()\n            .flex_col()\n            .flex_1()\n            .w_full()"
        ));
    assert!(!view.contains("settings-config-defaults"));
    assert!(!view.contains("settings-config-show-defaults"));
    assert!(!view.contains("settings.config_file.description"));
    assert!(settings.contains("strip_yaml_comments"));
    assert!(!view.contains("settings-animations"));
    assert!(!view.contains("enable_animations"));
    assert!(!settings.contains("set_animations_enabled"));
    assert!(!settings.contains("reduce_motion"));
    assert!(!source("gpu_app").contains("reduce_motion"));
    // Config sync page: real folder/WebDAV controls, keychain-only password
    // field, manual sync and conflict/status UI (no placeholder info card).
    assert!(view.contains("settings-config-sync-folder"));
    assert!(view.contains("settings-sync-enabled"));
    assert!(view.contains("settings-sync-mode"));
    assert!(view.contains("settings-sync-auto"));
    assert!(view.contains("settings-sync-now"));
    assert!(view.contains("settings-sync-password-save"));
    assert!(view.contains("settings.config_sync.section.password"));
    assert!(view.contains("!password_in_flight && !password_empty"));
    assert!(view.contains("save_sync_password"));
    assert!(view.contains("sync_now"));
    assert!(view.contains("SettingsDropdownKind::SyncMode"));
    assert!(!view.contains("settings-link-folder"));
    assert!(about.contains("settings-about-config-folder"));
    // Binding-table dropdown overlay is anchored/deferred at window root.
    assert!(source("gpu_app/config_panels").contains("deferred("));
    assert!(source("gpu_app/config_panels").contains("anchored()"));
    assert!(!source("gpu_app/topbar.rs").contains("open-help"));
}

#[test]
fn shell_integration_and_terminal_appearance_controls_are_wired() {
    let app = source("gpu_app");
    let view = source("gpu_app/settings_view");
    let settings = source("gpu_app/settings");
    let config = source("settings_config");
    let shell = source("shell_integration.rs");
    let terminal = source("terminal_element.rs");
    let layout = source("terminal_layout.rs");
    let protocol = file("../../crates/protocol/src/lib.rs");
    let core_rpc = file("../../apps/core/src/rpc.rs");

    // Appearance: font weight dropdowns, cursor shape dropdown,
    // cursor blink toggle, PreviewStyle reflects weights/cursor and px units.
    for needle in [
        "\"settings-appearance-font-weight\"",
        "\"settings-appearance-font-weight-bold\"",
        "\"settings-appearance-cursor-shape\"",
        "\"settings-appearance-cursor-blink\"",
        "SettingsDropdownKind::FontWeight",
        "SettingsDropdownKind::FontWeightBold",
        "SettingsDropdownKind::CursorShape",
        "settings.appearance.font_weight",
        "settings.appearance.font_weight_bold",
        "settings.appearance.cursor_shape",
        "settings.appearance.cursor_blink",
        "set_font_weight",
        "set_font_weight_bold",
        "set_terminal_cursor_shape",
        "set_terminal_cursor_blink",
        "pixel_label(self.settings.mono_size)",
        "pixel_label(self.settings.ui_size)",
        "cursor_rect(style.cursor_shape",
        "cursor_blink_visible",
    ] {
        let found = [view, settings]
            .iter()
            .any(|source| source.contains(needle));
        assert!(found, "appearance control/wiring missing: {needle}");
    }
    assert!(!view.contains(
        "segmented_control(\n            p,\n            \"settings-appearance-cursor-shape\""
    ));
    assert!(settings.contains("pixel_choices(FONT_SIZE_CHOICES"));
    assert!(settings.contains("pixel_choices(UI_SIZE_CHOICES"));
    assert!(settings.contains("parse_px_f32"));
    assert!(view.contains("cursor_shape_label(cursor_shape)"));
    assert!(view.contains("render_font_preview("));
    for needle in [
        "pub fn patch_font_weight",
        "pub fn patch_font_weight_bold",
        "pub fn patch_terminal_cursor_shape",
        "pub fn patch_terminal_cursor_blink",
        "CursorShapePref",
    ] {
        assert!(config.contains(needle), "settings_config missing {needle}");
    }
    assert!(layout.contains("font_weight"));
    assert!(layout.contains("cursor_rect"));
    assert!(terminal.contains("with_cursor_shape"));
    assert!(terminal.contains("bold_weight"));
    assert!(terminal.contains("cursor_rect("));
    assert!(app.contains("cursor_blink_visible"));
    assert!(app.contains("cursor_visible"));

    // Shell integration: Windows registry install/uninstall, `--open-dir`
    // CLI argument, single-instance GUI handoff and Core folder open.
    for needle in [
        r"Software\Classes\Directory\Background\shell\Rabby",
        r"Software\Classes\Directory\shell\Rabby",
        "--open-dir",
        "forward_open_directory",
        "start_gui_listener",
        "gui_socket_name",
        "RegCreateKeyW",
        "RegDeleteTreeW",
    ] {
        assert!(shell.contains(needle), "shell_integration missing {needle}");
    }
    assert!(view.contains("\"settings-shell-integration\""));
    assert!(app.contains("set_shell_integration"));
    assert!(app.contains("parse_open_directory"));
    assert!(app.contains("start_gui_listener"));
    assert!(app.contains("on_open_directory_request"));
    assert!(app.contains("pending_open_directories"));
    assert!(app.contains("session_open_directory"));
    assert!(protocol.contains("SessionOpenDirectory"));
    assert!(core_rpc.contains("SessionOpenDirectory"));
    assert!(core_rpc.contains("shell_integration_profile"));
    assert!(config.contains("pub fn patch_terminal_cursor_shape"));
    assert!(config.contains("pub fn patch_terminal_cursor_blink"));

    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");
    for text in [zh, en] {
        for key in [
            "font_weight:",
            "font_weight_bold:",
            "cursor_shape:",
            "cursor_shape_option:",
            "cursor_blink:",
            "shell_integration:",
            "shell_integration_desc:",
            "shell_integration_failed:",
        ] {
            assert!(text.contains(key), "missing locale key {key}");
        }
    }
}

#[test]
fn feature_master_switches_gate_pages_status_segments_and_dock() {
    let app = source("gpu_app");
    let panels = source("gpu_app/config_panels");
    let settings = source("gpu_app/settings");
    let view = source("gpu_app/settings_view");
    let status_bar = source("gpu_app/status_bar.rs");
    let bottom = source("gpu_app/bottom.rs");
    let input = source("gpu_app/controller/input.rs");
    let qc = source("quick_commands.rs");
    let logging_cfg = file("../../crates/logging/src/config.rs");
    let core_rpc = file("../../apps/core/src/rpc.rs");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");

    // One shared master-switch helper renders the same top-of-page card for
    // all four feature pages; turning a switch off returns the page with only
    // that card (tabs/configuration hidden) while keeping persisted settings.
    assert!(panels.contains("fn feature_master_switch("));
    for (id, source_name) in [
        ("settings-logging-enabled", "config_panels/logging.rs"),
        ("settings-highlights-enabled", "config_panels/highlights.rs"),
        ("settings-quick-commands-enabled", "config_panels/commands.rs"),
        ("settings-mcp-enabled", "settings_view/mcp.rs"),
    ] {
        let page = source(&format!("gpu_app/{source_name}"));
        assert!(
            page.contains(id),
            "missing feature master switch id {id} in {source_name}"
        );
        assert!(
            page.contains("return PageShell::new("),
            "master switch off must hide page content in {source_name}"
        );
    }
    assert!(view.contains("settings-mcp-enabled"));
    assert!(panels.contains("toggle_logging_enabled"));
    assert!(panels.contains("toggle_highlights_enabled"));
    assert!(panels.contains("toggle_quick_commands_enabled"));
    assert!(settings.contains("session_logging_enabled"));

    // Session logging master switch: Core config field, default false,
    // auto-record + explicit enable gate (`logging_disabled`) and hot reload.
    assert!(logging_cfg.contains("pub feature_enabled: bool"));
    assert!(logging_cfg.contains("feature_enabled: false"));
    assert!(core_rpc.contains("session_logging_feature_enabled"));
    assert!(core_rpc.contains("reload_session_logging"));
    assert!(core_rpc.contains("logging_disabled"));

    // Quick commands master switch: persisted `enabled` default false in the
    // `quick-commands` Profile, saved via Core, and gates the bottom dock,
    // status-bar segment and Ctrl+L shortcut.
    assert!(qc.contains("pub enabled: bool"));
    assert!(qc.contains("fn feature_enabled("));
    assert!(qc.contains("fn load_from_profile("));
    assert!(app.contains("commit_quick_commands_profile"));
    assert!(app.contains("fn quick_commands_enabled("));
    assert!(bottom.contains("if !self.quick_commands_enabled()"));
    assert!(input.contains("if !self.quick_commands_enabled()"));

    // Status bar hides the command-bar and recording segments from the same
    // master switches while keeping their strict left-to-right order.
    assert!(status_bar.contains("fn status_action_segments("));
    assert!(status_bar.contains("struct StatusActionSegments"));
    assert!(status_bar.contains("if segments.command_bar"));
    assert!(status_bar.contains("if segments.recording"));

    // Session-logging navigation icon uses the monochrome log document icon.
    assert!(settings.contains("Self::Logging => \"file-text\""));
    assert!(source("gpu_app/icons.rs").contains("\"file-text\" =>"));

    for text in [zh, en] {
        for key in [
            "feature_enabled:",
            "feature_enabled_desc:",
            "master_desc:",
            "enabled_desc:",
        ] {
            assert!(text.contains(key), "missing master-switch locale key {key}");
        }
    }
}

#[test]
fn windows_tray_and_close_behavior_setting_are_wired_and_localized() {
    let app = source("gpu_app");
    let tray = source("tray.rs");
    let view = source("gpu_app/settings_view");
    let settings = source("gpu_app/settings");
    let config = source("settings_config");
    let cargo = file("Cargo.toml");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");
    let profile_model = file("../../crates/profile/src/model.rs");
    let lib = source("lib.rs");

    // Native Windows tray: embedded exe icon resource 1, hidden message
    // window, Shell_NotifyIconW + TrackPopupMenu, cleanup on shutdown/quit.
    assert!(lib.contains("pub mod tray;"));
    for needle in [
        "Shell_NotifyIconW",
        "NIM_ADD",
        "NIM_DELETE",
        "NIF_ICON",
        "NIF_MESSAGE",
        "NIF_TIP",
        "TrackPopupMenu",
        "CreatePopupMenu",
        "AppendMenuW",
        "WM_TRAY_ICON",
        "LoadImageW",
        "ICON_RESOURCE_ID",
        "CreateWindowExW",
        "RegisterClassExW",
        "ShowWindowAsync",
        "SW_HIDE",
        "SW_SHOW",
        "SW_RESTORE",
        "TaskbarCreated",
        "PostQuitMessage",
        "rabby_brand::DISPLAY_NAME",
        "TrayEvent::ShowMainWindow",
        "TrayEvent::Quit",
        "should_hide_on_close",
        "native_window_id",
        "raw_window_handle",
    ] {
        assert!(tray.contains(needle), "tray.rs missing {needle}");
    }
    assert!(cargo.contains("Win32_UI_Shell"));
    assert!(cargo.contains("raw-window-handle"));
    for needle in [
        "on_window_should_close",
        "on_main_window_should_close",
        "restore_main_window_from_tray",
        "quit_from_tray",
        "shutdown_tray",
        "sync_tray_labels",
        "main_hwnd",
        "current_tray_labels",
    ] {
        assert!(app.contains(needle), "gpu_app missing tray wiring {needle}");
    }

    // `app.close_behavior` schema + GUI parser/patcher + settings dropdown.
    assert!(profile_model.contains("pub enum CloseBehaviorPreference"));
    assert!(profile_model.contains("pub close_behavior: Option<CloseBehaviorPreference>"));
    assert!(profile_model.contains("pub exit_daemon_on_gui_close: bool"));
    assert!(config.contains("pub enum CloseBehavior"));
    assert!(config.contains("pub fn patch_app_close_behavior"));
    assert!(config.contains("pub fn patch_app_exit_daemon_on_gui_close"));
    assert!(settings.contains("set_close_behavior"));
    assert!(settings.contains("set_exit_daemon_on_gui_close"));
    assert!(settings.contains("patch_app_close_behavior"));
    assert!(settings.contains("patch_app_exit_daemon_on_gui_close"));
    assert!(settings.contains("SettingsDropdownKind::CloseBehavior"));
    assert!(view.contains("\"settings-general-close-behavior\""));
    assert!(view.contains("\"settings-general-exit-daemon\""));
    assert!(view.contains("SettingsDropdownKind::CloseBehavior"));
    assert!(view.contains("close_behavior_label"));
    assert!(view.contains("settings.general.close_behavior"));
    assert!(view.contains("settings.general.exit_daemon_on_gui_close"));

    // Close/exit flow: graceful Core shutdown RPC + bounded exit sequence.
    assert!(lib.contains("pub mod exit_flow;"));
    assert!(app.contains("begin_gui_exit"));
    assert!(app.contains("finish_gui_exit"));
    assert!(app.contains("core_exiting_for_gui"));
    assert!(app.contains("system_shutdown"));
    let exit_flow = source("exit_flow.rs");
    assert!(exit_flow.contains("should_shutdown_core_on_gui_exit"));
    assert!(exit_flow.contains("main_window_close_action"));
    assert!(exit_flow.contains("DAEMON_EXIT_TIMEOUT_MS"));

    for text in [zh, en] {
        for key in [
            "close_behavior:",
            "close_behavior_desc:",
            "close_behavior_option:",
            "exit_daemon_on_gui_close:",
            "exit_daemon_on_gui_close_desc:",
            "tray:",
            "show_window:",
            "quit_app:",
        ] {
            assert!(text.contains(key), "missing tray/close locale key {key}");
        }
    }
    assert!(zh.contains("最小化到托盘"));
    assert!(zh.contains("退出 %{app}"));
    assert!(en.contains("Minimize to tray"));
    assert!(en.contains("Quit %{app}"));
}

#[test]
fn about_update_controls_are_wired_and_use_shared_progress_bar() {
    let about = source("gpu_app/about.rs");
    let widgets = source("gpu_app/widgets");
    let update = source("update");
    let app = source("gpu_app");
    let ipc_events = source("gpu_app/controller/ipc_events.rs");
    let profile_model = file("../../crates/profile/src/model.rs");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");

    // About update UI: stable ids + real worker methods + shared progress bar.
    for id in [
        "\"settings-about-check-update\"",
        "\"settings-about-auto-update\"",
        "\"settings-about-update-status\"",
        "\"settings-about-progress\"",
        "\"settings-about-download-update\"",
        "\"settings-about-cancel-download\"",
        "\"settings-about-install-update\"",
        "\"settings-about-discard-update\"",
        "\"settings-about-retry-download\"",
        "\"settings-about-retry-install\"",
        "\"settings-about-open-release\"",
    ] {
        assert!(about.contains(id), "about.rs missing update control id {id}");
    }
    for method in [
        "schedule_auto_update_check",
        "start_update_check_inner",
        "start_download_from_current",
        "cancel_update_download",
        "discard_downloaded_update",
        "start_install_from_current",
        "handle_update_startup",
        "render_update_status",
        "FailedRetry",
    ] {
        assert!(about.contains(method), "about.rs missing update flow {method}");
    }
    assert!(about.contains("progress_bar("));
    assert!(widgets.contains("pub(in crate::gpu_app) fn progress_bar("));
    assert!(widgets.contains("MetricsKey::ProgressHeight"));
    assert!(!about.contains("std::process::Command::new"));
    // Background worker flow: auto check after startup, installing state must
    // not trigger the fatal offline dialog, and Core shutdown is requested.
    assert!(app.contains("auto_update_wiring"));
    assert!(app.contains("handle_update_startup"));
    assert!(ipc_events.contains("about.is_installing()"));
    for needle in [
        "parse_sha256sums",
        "verify_sha256_file",
        "download_and_verify",
        "is_offerable",
        "Request::SystemShutdown",
        "shutdown_core_gracefully",
        "UPDATES_DIR_NAME",
        "AUTO_CHECK_INTERVAL",
    ] {
        assert!(update.contains(needle), "update module missing {needle}");
    }
    // Core schema accepts `app.auto_update` (otherwise saving the toggle fails validation).
    assert!(profile_model.contains("pub auto_update: bool"));
    for text in [zh, en] {
        for key in [
            "download_update:",
            "downloading:",
            "verifying:",
            "downloaded:",
            "install_restart:",
            "installing:",
            "verify_failed:",
            "checksum_missing:",
            "download_failed:",
            "asset_unavailable:",
            "install_failed:",
            "retry_download:",
            "retry_install:",
        ] {
            assert!(text.contains(key), "missing update locale key {key}");
        }
    }
}

#[test]
fn appearance_terminal_preview_is_pinned_and_reuses_terminal_font_resolution() {
    let appearance = source("gpu_app/settings_view/appearance.rs");
    let preview = source("gpu_app/settings_view/preview.rs");
    let layout = source("gpu_app/widgets/layout.rs");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");

    // PageShell supports pinned children above an independently scrolling body.
    assert!(layout.contains("pinned: Vec<AnyElement>"));
    assert!(layout.contains("pub fn pinned("));
    assert!(layout.contains("min_h(rp(0.0))"));
    assert!(layout.contains("flex_shrink_0()"));
    assert!(layout.contains("overflow_y_scroll()"));

    // Appearance → Terminal pins title + tabs + preview card outside the scroll
    // area while the three settings cards form the scrolling controls child.
    let shell_start = appearance
        .find("fn render_settings_appearance")
        .expect("render_settings_appearance");
    let shell_end = appearance
        .find("fn render_appearance_interface_tab")
        .expect("render_appearance_interface_tab");
    let shell_fn = &appearance[shell_start..shell_end];
    assert!(shell_fn.contains("PageShell::new"));
    assert!(shell_fn.contains(".pinned(tabs)"));
    assert!(shell_fn.contains(".pinned(parts.preview)"));
    assert!(shell_fn.contains(".child(parts.controls)"));
    assert!(!shell_fn.contains("render_font_preview("));

    let tab_start = appearance
        .find("fn render_appearance_terminal_tab")
        .expect("render_appearance_terminal_tab");
    let tab_fn = &appearance[tab_start..];
    assert!(tab_fn.contains("render_font_preview("));
    assert!(tab_fn.contains("settings.appearance.preview"));
    assert!(tab_fn.contains("TerminalTabParts { preview: preview_card, controls }"));
    for section in [
        "settings.appearance.section.terminal_font",
        "settings.appearance.section.style",
        "settings.appearance.section.cursor",
    ] {
        assert!(tab_fn.contains(section), "terminal tab missing {section}");
    }
    // The preview card precedes the control cards in source order so it stays
    // pinned while the controls scroll.
    assert!(
        tab_fn.find("preview_card").unwrap() < tab_fn.find("let controls").unwrap(),
        "preview card must be constructed as the pinned part before controls"
    );

    // Preview uses the shared terminal font spec + GPUI text metrics instead of
    // raw family strings or approximate cell widths.
    assert!(preview.contains("fn preview_font_spec("));
    assert!(preview.contains("terminal_font_spec(settings, appearance)"));
    assert!(preview.contains("cached_terminal_metrics(window, &spec)"));
    assert!(preview.contains("TerminalMetricsCache"));
    assert!(preview.contains("font_preview_lines("));
    assert!(preview.contains("FALLBACK_SAMPLE"));
    assert!(preview.contains("preview_font_weight("));
    assert!(preview.contains("preview_summary"));
    assert!(preview.contains("preview_sample_locale"));
    assert!(!preview.contains("font_size * 0.6"));
    assert!(!preview.contains("style.font_family"));
    assert!(!preview.contains("settings.mono_font"));

    // Locale samples + summary strings exist in both locales and differ by language.
    for text in [zh, en] {
        for key in ["preview_summary:", "preview_sample_locale:"] {
            assert!(text.contains(key), "missing preview locale key {key}");
        }
    }
    assert!(zh.contains("快速终端"));
    assert!(en.contains("The quick brown fox"));
    for placeholder in ["%{family}", "%{size}", "%{weight}", "%{bold}", "%{line_height}"] {
        assert!(zh.contains(placeholder) && en.contains(placeholder), "missing {placeholder}");
    }
}

#[test]
fn folder_open_choose_and_import_controls_use_shared_component_and_icons() {
    let widgets = source("gpu_app/widgets");
    let path_field = source("gpu_app/widgets/path_field.rs");
    let logging_panel = source("gpu_app/config_panels/logging.rs");
    let sync_view = source("gpu_app/settings_view/sync.rs");
    let appearance = source("gpu_app/settings_view/appearance.rs");
    let editor_kinds = source("gpu_app/connections/editor_kinds.rs");
    let file_dialog = source("file_dialog.rs");
    let theme_import = source("gpu_app/settings/theme_import.rs");

    // Shared path control exposes semantic actions: open folder -> folder-open,
    // choose folder -> folder; page-specific icons/wrappers are not defined.
    assert!(path_field.contains("pub(in crate::gpu_app) enum OpenFolderAction"));
    assert!(path_field.contains("Self::Open => FOLDER_OPEN_ICON"));
    assert!(path_field.contains("Self::Choose => FOLDER_CHOOSE_ICON"));
    assert!(widgets.contains("pub(super) use path_field::*;"));
    assert!(widgets.contains("FOLDER_OPEN_ICON"));
    assert!(widgets.contains("FOLDER_CHOOSE_ICON"));
    assert!(widgets.contains("IMPORT_ICON"));

    // Logging directory: read-only path + choose button (existing id) + open
    // button (new id), both through the shared control, wired to real Core
    // config/default path resolution.
    assert!(logging_panel.contains("OpenFolderField::new("));
    assert!(logging_panel.contains("\"log-sess-dir-choose\""));
    assert!(logging_panel.contains("\"log-sess-dir-open\""));
    assert!(logging_panel.contains("OpenFolderAction::Choose"));
    assert!(logging_panel.contains("OpenFolderAction::Open"));
    assert!(logging_panel.contains("open_logging_dir"));
    assert!(logging_panel.contains("choose_logging_dir"));
    assert!(logging_panel.contains("logging_dir_target"));
    assert!(logging_panel.contains("settings.logging.dir_open"));

    // Sync folder chooses via shared control; conflict "open profiles folder"
    // reuses OpenFolderField instead of a one-off button with a raw icon.
    assert!(sync_view.contains(".action(OpenFolderAction::Choose)"));
    assert!(sync_view.contains("OpenFolderField::new("));
    assert!(sync_view.contains("\"settings-sync-open-profiles\""));
    assert!(!sync_view.contains("Some(\"folder\"),"));
    assert!(!sync_view.contains("secondary_button(\n                    p,\n                    \"settings-sync-open-profiles\""));

    // Open-folder entries (About log/config folders, config file page,
    // plugins, empty state) rely on OpenFolderField's default Open action.
    for source_name in [
        "gpu_app/about.rs",
        "gpu_app/settings_view/config.rs",
        "gpu_app/settings_view/plugins.rs",
        "gpu_app/main_panel.rs",
    ] {
        assert!(source(source_name).contains("OpenFolderField::new("), "{source_name}");
    }

    // Import action (theme import) uses the shared upload icon; theme picker
    // uses the precise native filter helper derived from supported extensions.
    assert!(appearance.contains("icons::IMPORT_ICON"));
    assert!(theme_import.contains("crate::file_dialog::pick_theme_file"));
    assert!(file_dialog.contains("THEME_IMPORT_EXTENSIONS"));
    assert!(file_dialog.contains("theme_file_dialog_filter"));
    let file_dialog_prod = file_dialog.split("#[cfg(test)]").next().unwrap_or(file_dialog);
    assert!(!file_dialog_prod.contains("*.pdf"));
    assert!(!file_dialog_prod.contains("*.*"));
    // Connection editor cwd browse uses the shared choose-folder icon.
    assert!(editor_kinds.contains("FOLDER_CHOOSE_ICON"));
}
