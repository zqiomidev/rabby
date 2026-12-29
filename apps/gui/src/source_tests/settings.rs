//! Source assertion tests: settings.

use super::*;

#[test]
fn ui_default_zoom_100_and_font_size_decoupled_from_rem_layout() {
    let app = source("gpu_app");
    let util = source("gpu_app/util.rs");
    let main_panel = source("gpu_app/main_panel.rs");
    let settings = source("gpu_app/settings");
    let config = source("settings_config");
    // Default zoom is 100% for missing/invalid/Default values.
    assert!(config.contains("pub const DEFAULT_UI_SCALE: f32 = 1.0"));
    assert!(!config.contains("pub const DEFAULT_UI_SCALE: f32 = 1.15"));
    assert!(config.contains("ui_scale: DEFAULT_UI_SCALE"));
    assert!(config.contains(".unwrap_or(DEFAULT_UI_SCALE)"));
    assert!(app.contains("ui_scale: crate::settings_config::DEFAULT_UI_SCALE"));
    assert!(settings.contains("const UI_SCALE_CHOICES: &[f32] = &[1.0, 1.1, 1.15, 1.25, 1.5]"));
    // Layout rem base follows only `app.ui_scale`; text helper follows
    // `ui_size/13 * ui_scale`.
    let factor = app
        .split("fn ui_scale_factor(")
        .nth(1)
        .and_then(|rest| rest.split("fn ui_text_scale(").next())
        .expect("ui_scale_factor block present");
    let factor_body = factor
        .split('{')
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("ui_scale_factor body");
    assert!(factor_body.contains("self.ui_scale.clamp(1.0, 1.5)"));
    assert!(
        !factor_body.contains("ui_size"),
        "layout factor must not include ui_size"
    );
    let text_scale = app
        .split("fn ui_text_scale(")
        .nth(1)
        .and_then(|rest| rest.split("fn palette(").next())
        .expect("ui_text_scale block present");
    let text_scale_body = text_scale
        .split('{')
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("ui_text_scale body");
    assert!(text_scale_body.contains("self.settings.ui_size.clamp(8.0, 20.0) / 13.0"));
    assert!(text_scale_body.contains("self.ui_scale.clamp(1.0, 1.5)"));
    assert!(main_panel.contains("window.set_rem_size(px(13.0 * self.ui_scale_factor()))"));
    assert!(!main_panel.contains("set_rem_size(px(ui_text_size))"));
    assert!(main_panel.contains(".text_size(p.text_metric(MetricsKey::TextBody))"));
    assert!(util.contains("pub fn text_metric(&self, key: MetricsKey) -> gpui::Pixels"));
    assert!(util.contains("pub fn text(&self, base_px: f32) -> gpui::Pixels"));
    assert!(util.contains("gpui::px(base_px * self.text_scale)"));
    // Every UI text size/line height goes through the helper; only the
    // terminal font preview keeps its mono font size in raw px.
    for source in [
        source("gpu_app/about.rs"),
        source("gpu_app/bottom.rs"),
        source("gpu_app/config_panels"),
        source("gpu_app/connection_dialogs.rs"),
        source("gpu_app/connections"),
        source("gpu_app/connections"),
        source("gpu_app/main_panel.rs"),
        source("gpu_app/picker.rs"),
        source("gpu_app/plugin_actions.rs"),
        source("gpu_app/settings_view"),
        source("gpu_app/widgets"),
        source("gpu_app/status_bar.rs"),
        source("gpu_app/term_menu.rs"),
        source("gpu_app/topbar.rs"),
    ] {
        assert!(
            !source.contains(".text_size(gpui::rems("),
            "raw rem text size remains"
        );
        assert!(
            !source.contains(".line_height(gpui::rems("),
            "raw rem line height remains"
        );
        assert!(
            !source.contains(".line_height(px("),
            "raw px line height remains"
        );
        for (idx, line) in source.lines().enumerate() {
            if line.contains(".text_size(px(") {
                assert!(
                    line.contains("style.font_size"),
                    "raw px text size at line {}: {line}",
                    idx + 1
                );
            }
        }
    }
    assert!(source("gpu_app/settings_view").contains(".text_size(px(style.font_size))"));
    // Terminal grid geometry uses mono size, not UI text scale.
    let terminal_layout = source("terminal_layout.rs");
    assert!(!terminal_layout.contains("text_scale"));
    assert!(!terminal_layout.contains("ui_size"));
}

#[test]
fn settings_page_allows_alt_number_tab_switch() {
    let app = source("gpu_app");
    let keymap = source("keymap.rs");
    assert!(keymap.contains("Alt+1..9 switch tabs"));
    let settings_block = app
        .split("if self.settings_ui.is_open() && !self.profile_picker_open {")
        .nth(1)
        .and_then(|rest| rest.split("// Tabby selector keyboard").next())
        .expect("settings keyboard block present");
    assert!(settings_block.contains("Shortcut::SwitchSurface(_)"));
    assert!(settings_block
        .contains("resolve_shortcut_with_bindings(&key, mods, ctx, &self.keymap_bindings)"));
    // Ctrl+W in the settings view only returns to the preserved terminal
    // surface; it must never close the active terminal tab.
    let ctrl_w = settings_block
        .split("key == \"w\"")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("Ctrl+W branch present");
    assert!(ctrl_w.contains("deactivate_settings"));
    assert!(!ctrl_w.contains("close_session"));
    assert!(!ctrl_w.contains("close_active_surface"));
    let switch_surface = app
        .split("fn switch_surface(")
        .nth(1)
        .and_then(|rest| rest.split("fn absorb_session(").next())
        .expect("switch_surface present");
    assert!(switch_surface.contains("self.settings_ui.dropdown = None"));
    assert!(switch_surface.contains("self.settings_ui.hotkey_capture = None"));
}

#[test]
fn settings_surface_uses_tabby_navigation_and_core_backed_global_saves() {
    let app = source("gpu_app");
    let topbar = source("gpu_app/topbar.rs");
    let main_panel = source("gpu_app/main_panel.rs");
    let settings = source("gpu_app/settings");
    let settings_model = source("gpu_app/settings/model.rs");
    let settings_view = source("gpu_app/settings_view");
    let settings_widgets = source("gpu_app/widgets");
    let about = source("gpu_app/about.rs");
    let config = source("settings_config");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");

    // Settings shell modules and integration points.
    assert!(app.contains("mod settings;"));
    assert!(app.contains("mod settings_view;"));
    assert!(app.contains("mod widgets;"));
    assert!(app.contains("mod about;"));
    assert!(app.contains("settings_ui: settings::SettingsUi"));
    assert!(app.contains("handle_hotkey_capture"));
    assert!(settings.contains("AboutUi"));
    assert!(main_panel.contains("render_main"));
    assert!(main_panel.contains("render_settings_view"));
    assert!(main_panel.contains("render_settings_overlay"));
    assert!(main_panel.contains("render_config_panel_overlay"));
    assert!(main_panel.contains("apply_pending_input_sync"));
    assert!(main_panel.contains("on_terminal_middle_click"));
    // Top-bar gear toggles the built-in settings page; help moved into the
    // dedicated About & Help page (no top-right help button/popover).
    assert!(topbar.contains("toggle_settings"));
    assert!(!topbar.contains("open-help"));
    assert!(!topbar.contains("HELP_ACTION_WIDTH"));
    assert!(!topbar.contains("HELP_ICON_SIZE"));
    assert!(!topbar.contains("open_profiles_folder"));
    assert!(settings_view.contains("open_profiles_folder"));
    // Settings is a main-content view (explicit MainView::Terminal|Settings),
    // not a tab: no settings tab/slot/width in the top bar or tab strip.
    assert!(!topbar.contains("tab-settings"));
    assert!(!topbar.contains("settings_tab_width"));
    assert!(!topbar.contains("close_settings"));
    assert!(settings.contains("MainView"));
    assert!(settings.contains("pub fn is_open(&self) -> bool"));
    assert!(settings.contains("pub fn show(&mut self)"));
    assert!(settings.contains("pub fn hide(&mut self)"));
    assert!(!settings.contains("tab_open"));
    let settings_persistence = source("gpu_app/settings/persistence.rs");
    let open_block = settings_persistence
        .split("fn open_settings(")
        .nth(1)
        .and_then(|rest| rest.split("fn deactivate_settings(").next())
        .expect("open_settings present");
    assert!(open_block.contains("self.settings_ui.show()"));
    assert!(!open_block.contains("tab_open"));
    let close_block = settings_persistence
        .split("fn deactivate_settings(")
        .nth(1)
        .and_then(|rest| rest.split("fn toggle_settings(").next())
        .expect("deactivate_settings present");
    assert!(close_block.contains("self.settings_ui.hide()"));
    assert!(close_block.contains("self.focus_terminal(window, cx)"));
    assert!(!close_block.contains("session_open"));
    assert!(!close_block.contains("session_reconnect"));
    assert!(!close_block.contains("tab_bar"));
    assert!(!settings_persistence.contains("fn close_settings"));
    // The settings pill toggles between the Settings and Terminal main views.
    let toggle_block = settings_persistence
        .split("fn toggle_settings(")
        .nth(1)
        .and_then(|rest| rest.split("fn set_settings_page(").next())
        .expect("toggle_settings present");
    assert!(toggle_block.contains("self.deactivate_settings(window, cx)"));
    assert!(toggle_block.contains("self.open_settings(window, cx)"));
    // Terminal tab clicks leave settings and restore the terminal surface.
    let sessions_src = source("gpu_app/controller/sessions.rs");
    let tab_click = sessions_src
        .split("fn on_tab_click(")
        .nth(1)
        .and_then(|rest| rest.split("fn close_session(").next())
        .expect("on_tab_click present");
    assert!(tab_click.contains("self.settings_ui.hide()"));
    assert!(tab_click.contains("self.focus_terminal(window, cx)"));

    // Tabby category order + icons. Application + Window are merged into
    // General, About & Help is a General tab, and Color scheme moved into
    // Appearance tabs; Vault / Shell / SSH placeholder pages were removed.
    let order = [
        "General",
        "Appearance",
        "Connections",
        "Terminal",
        "ConfigSync",
        "Hotkeys",
        "Plugins",
        "ConfigFile",
        "Logging",
        "Highlights",
        "QuickCommands",
        "Mcp",
    ];
    let mut last = 0usize;
    for page in order {
        let needle = format!("SettingsPage::{page}");
        let idx = settings_model
            .find(&needle)
            .unwrap_or_else(|| panic!("missing nav category {needle}"));
        assert!(idx >= last, "navigation order broken at {needle}");
        last = idx;
    }
    for removed in [
        "Shell",
        "Ssh",
        "Vault",
        "Application",
        "ColorScheme",
        "Window",
        "About",
    ] {
        assert!(
            !settings_model.contains(&format!("SettingsPage::{removed}")),
            "removed placeholder/merged page still present: {removed}"
        );
    }
    for key in [
        "settings.nav.general",
        "settings.nav.appearance",
        "settings.nav.connections",
        "settings.nav.terminal",
        "settings.nav.config_sync",
        "settings.nav.hotkeys",
        "settings.nav.mcp",
        "settings.nav.plugins",
        "settings.nav.config_file",
        "settings.nav.logging",
        "settings.nav.highlights",
        "settings.nav.quick_commands",
        "settings.nav.about",
    ] {
        assert!(settings.contains(key), "missing nav title key {key}");
    }
    for removed in [
        "settings.nav.application",
        "settings.nav.color_scheme",
        "settings.nav.window",
    ] {
        assert!(
            !settings.contains(removed),
            "removed nav title key still present: {removed}"
        );
        assert!(
            !zh.contains(removed),
            "removed nav locale key still present (zh): {removed}"
        );
        assert!(
            !en.contains(removed),
            "removed nav locale key still present (en): {removed}"
        );
    }
    for removed in [
        "settings.nav.shell",
        "settings.nav.ssh",
        "settings.nav.vault",
        "render_settings_shell",
        "render_settings_ssh",
        "render_settings_vault",
        "render_settings_application",
        "render_settings_window",
        "render_settings_colors",
        "settings.app.enable_animations",
        "settings-terminal-render",
        "render_note",
    ] {
        assert!(
            !settings_view.contains(removed),
            "removed placeholder/merged control/page still rendered: {removed}"
        );
    }
    for removed in ["\n  vault:", "\n  shell:", "\n  ssh:", "\n  app:\n"] {
        assert!(
            !zh.contains(removed),
            "removed zh locale section still present: {removed}"
        );
        assert!(
            !en.contains(removed),
            "removed en locale section still present: {removed}"
        );
    }
    for removed in [
        "link_github:",
        "link_github_desc:",
        "link_issues:",
        "link_issues_desc:",
        "link_folder:",
        "link_folder_desc:",
    ] {
        assert!(
            !zh.contains(removed),
            "removed app-page locale key still present (zh): {removed}"
        );
        assert!(
            !en.contains(removed),
            "removed app-page locale key still present (en): {removed}"
        );
    }
    assert!(zh.contains("\nhelp:\n  github:"));
    assert!(en.contains("\nhelp:\n  github:"));
    assert!(zh.contains("general: \"常规\""));
    assert!(en.contains("general: \"General\""));
    assert!(zh.contains("help: \"帮助\""));
    assert!(en.contains("help: \"Help\""));
    assert!(about.contains("render_settings_about"));
    assert!(about.contains("settings-about-github"));
    assert!(about.contains("settings-about-issues"));
    assert!(about.contains("settings-about-check-update"));
    assert!(about.contains("settings-about-config-folder"));
    assert!(about.contains("open_external_url"));
    assert!(about.contains("open_profiles_folder"));
    assert!(source("gpu_app/config_panels").contains("deferred("));
    assert!(!app.contains("render_help_overlay"));

    // Shared Tabby widgets: FormRow grid, TabStrip tabs, anchored
    // SelectDropdown (attached to trigger bounds, never click coordinates).
    assert!(settings_widgets.contains("struct FormRow"));
    assert!(settings_widgets.contains("fn tab_strip"));
    assert!(settings_widgets.contains("fn select_dropdown"));
    assert!(settings_widgets.contains("select_dropdown_panel"));
    assert!(settings_widgets.contains("on_children_prepainted"));
    assert!(settings_widgets.contains("MetricsKey::ContentMaxWidth"));
    let connections_ui = source("gpu_app/connections");
    assert!(connections_ui.contains("PageShell::new"));
    assert!(connections_ui.contains("render_connections_ui_page"));
    assert!(!connections_ui.contains("CONTENT_MAX_W: f32"));
    assert!(settings_widgets.contains("MetricsKey::ControlWidth"));
    assert!(settings_view.contains("MetricsKey::ControlWidthWide"));
    assert!(settings_widgets.contains("MetricsKey::DropdownRowHeight"));
    assert!(settings_view.contains("anchored()"));
    assert!(settings_view.contains("FormRow::new"));
    assert!(settings_view.contains("tab_strip("));
    assert!(settings_view.contains("select_dropdown("));
    assert!(!settings_view.contains("select_button"));
    assert!(!settings_view.contains("dd.x"));
    assert!(!settings_view.contains("dd.y"));
    assert!(settings.contains("SettingsDropdownKind::Language"));
    assert!(settings.contains("SettingsDropdownKind::RightClick"));
    assert!(settings.contains("move_settings_dropdown_highlight"));
    assert!(settings.contains("confirm_settings_dropdown_highlight"));
    assert!(settings.contains("combo_conflicts"));
    assert!(config.contains("pub fn combo_conflicts"));
    assert!(zh.contains("no_matches:"));
    assert!(en.contains("no_matches:"));
    assert!(zh.contains("config_file:\n    save:"));
    assert!(en.contains("config_file:\n    save:"));
    assert!(zh.contains("font_size:"));
    assert!(en.contains("font_size:"));
    assert!(zh.contains("  config_sync:\n    title:"));
    assert!(en.contains("  config_sync:\n    title:"));

    // Core-backed persistence: comment-preserving patches, builtin global
    // materialisation via profile.create, revision conflict handling.
    assert!(settings.contains("profile_read"));
    assert!(settings.contains("flush_global_save"));
    assert!(settings.contains("on_global_saved"));
    assert!(app.contains("profile_create(\"global\""));
    assert!(app.contains("Pending::GlobalCreate"));
    assert!(app.contains("SettingsValidate"));
    assert!(settings.contains("patch_mcp_token_secret"));
    assert!(settings.contains("patch_mcp_service_toggle"));
    assert!(settings.contains("patch_keymap_bindings"));
    assert!(settings.contains("patch_keymap_disabled_bindings"));
    assert!(settings.contains("disable_default_hotkey"));
    assert!(settings.contains("parse_mcp_settings"));
    assert!(config.contains("pub fn patch_yaml_path"));
    assert!(config.contains("pub fn patch_mcp_settings"));
    assert!(config.contains("pub fn patch_keymap_bindings"));
    assert!(config.contains("pub fn patch_keymap_disabled_bindings"));
    assert!(config.contains("pub fn binding_disabled"));
    assert!(config.contains("pub fn parse_mcp_settings"));
    assert!(config.contains("pub fn format_hotkey_combo"));

    // MCP form covers the documented mcp_server fields; token supports a
    // generated 64-char base64 plaintext value or a secret:// reference.
    for field in [
        "enabled",
        "transports",
        "auto_start",
        "bind",
        "allow_non_loopback",
        "auth",
        "token_secret",
        "allowed_hosts",
        "allowed_origins",
        "trusted_proxies",
        "max_body_bytes",
        "max_concurrent_requests",
        "request_timeout_ms",
        "rate_limit_per_minute",
        "permissions",
    ] {
        assert!(
            config.contains(field),
            "MCP field missing from settings_config: {field}"
        );
    }
    assert!(settings_view.contains("settings.mcp.token_secret"));
    assert!(settings_view.contains("render_connections_ui_page"));
    // MCP page: 3 compact tabs, service status/controls + active-connection
    // popup, split bind IP/port, default-generated token (masked head/tail,
    // eye inside field, regenerate outside), constant JSON config preview,
    // merged access-control tab (network + tool groups + limits).
    assert!(settings_view.contains("mcp_form_row"));
    assert!(!settings_view.contains("settings-mcp-bind-ip"));
    assert!(!settings.contains("McpBindIp"));
    assert!(!settings.contains("mcp_bind_ip_presets"));
    assert!(!settings.contains("set_mcp_bind_ip"));
    assert!(settings_view.contains("InputBoxStyle {"));
    assert!(settings_view.contains("end_slot: Some(token_eye)"));
    assert!(settings_view.contains("masked_mcp_token(&form.token_secret)"));
    assert!(settings_view.contains("render_mcp_connections_overlay"));
    assert!(settings_view.contains("section_card("));
    assert!(settings_view.contains("control_mcp_service"));
    assert!(settings.contains("apply_mcp_status_response"));
    assert!(settings.contains("request_mcp_status"));
    assert!(settings.contains("mcp_install_preview"));
    assert!(settings_view.contains("mcp_install_preview()"));
    assert!(!settings_view.contains("收起预览"));
    assert!(!settings_view.contains("复制给外部 Agent 使用"));
    assert!(settings_view.contains("settings-mcp-token-eye"));
    assert!(settings_view.contains("settings-mcp-token-generate"));
    assert!(settings_view.contains("settings-mcp-install-prompt"));
    assert!(settings_view.contains("MCP_TOOL_GROUPS"));
    assert!(settings.contains("generate_mcp_token"));
    assert!(settings.contains("fresh_mcp_token"));
    assert!(settings.contains("with_default_mcp_token"));
    assert!(settings.contains("copy_mcp_install_prompt"));
    assert!(settings.contains("set_mcp_tool_group"));
    assert!(config.contains("MCP_TOOL_GROUPS"));
    assert!(config.contains("fn mcp_group_states"));

    // MCP page: 3-tab Tabby strip with inline field errors and aligned
    // form rows; changes apply immediately (no save button) and drafts
    // survive tab switches.
    for needle in [
        "settings-mcp-tab-",
        "mcp_tab_strip",
        "mcp_form_row",
        "mcp_inline_errors",
        "this.set_mcp_tab(tab, window, cx)",
        "McpTab::ALL",
    ] {
        assert!(
            settings_view.contains(needle),
            "MCP tabbed UI missing {needle}"
        );
    }
    assert!(
        !settings_view.contains("settings-mcp-save"),
        "MCP settings apply immediately; the old save button must stay removed"
    );
    assert!(settings.contains("settings.mcp.tab.basic"));
    assert!(settings.contains("settings.mcp.tab.access"));
    assert!(settings.contains("settings.mcp.tab.sessions"));
    assert!(!settings.contains("settings.mcp.tab.connect"));
    assert!(settings_view.contains("settings.mcp.section.access"));
    assert!(settings_view.contains("McpTab::Access"));
    assert!(settings_view.contains("McpTab::Sessions"));
    assert!(!settings_view.contains("McpTab::Connect"));
    assert!(!settings_view.contains("McpTab::Permissions"));
    assert!(!settings_view.contains("McpTab::Limits"));
    assert!(!settings_view.contains("settings-mcp-reset"));
    assert!(!settings.contains("reset_mcp_form"));
    assert!(config.contains("\"session_access\" | \"session_access.groups\""));
    assert!(!settings_view.contains("settings.mcp.section.sessions"));
    assert!(settings_view.contains("panel_binding_setting_row"));
    assert!(settings.contains("enum McpTab"));
    assert!(settings.contains("pub mcp_tab: McpTab"));
    assert!(settings.contains("set_mcp_tab"));
    assert!(settings.contains("pub fn for_issue_field"));
    assert!(settings_view.contains("McpTab::for_issue_field"));
    assert!(config.contains("pub fn mcp_tab_for_issue_field"));
    assert!(config.contains("pub fn mcp_issue_field_for_pointer"));
    let zh_locale = file("locales/zh-CN.yaml");
    let en_locale = file("locales/en-US.yaml");
    for key in [
        "connect:",
        "applied_toast:",
        "folder:",
        "memory:",
        "fuel:",
        "timeout:",
        "state:",
        "kind:",
        "diagnostic:",
    ] {
        assert!(zh_locale.contains(key), "missing zh locale key {key}");
        assert!(en_locale.contains(key), "missing en locale key {key}");
    }
    for label in ["基本", "访问控制", "会话绑定"] {
        assert!(
            zh_locale.contains(label),
            "missing zh MCP tab label {label}"
        );
    }
    for label in ["Basic", "Access control", "Session binding"] {
        assert!(
            en_locale.contains(label),
            "missing en MCP tab label {label}"
        );
    }
    for text in [file("locales/zh-CN.yaml"), file("locales/en-US.yaml")] {
        assert!(
            !text.contains("    section:\n      http:"),
            "removed mcp.section locale block still present"
        );
        assert!(
            !text.contains("    field:\n      transports:"),
            "removed mcp.field locale block still present"
        );
        assert!(
            !text.contains("    note: \""),
            "removed plugins.note locale line still present"
        );
        assert!(!text.contains("内置插件默认启用，外部插件以独立进程运行"));
        assert!(!text.contains("Built-in plugins are enabled by default and external plugins run as isolated processes"));
        assert!(!text.contains("本产品不提供 MCP Client"));
        assert!(!text.contains("this product is not an MCP client"));
        assert!(!text.contains("状态保存在 global.yaml"));
        assert!(!text.contains("State is stored in global.yaml"));
        assert!(!text.contains("当前配置仅保存在本机的 global.yaml"));
        assert!(!text.contains("Edit global.yaml directly"));
    }

    // Real GUI behaviours wired to terminal defaults.
    assert!(app.contains("RightClickMode::Paste"));
    assert!(app.contains("copy_selection_silent"));
    assert!(app.contains("terminal_ui.scroll_on_input"));
    assert!(app.contains("terminal_ui.scroll_on_output"));
    assert!(app.contains("if scroll_on_output {"));
    assert!(app.contains("theme_mode"));
    assert!(app.contains("theme_light"));
    assert!(app.contains("density.terminal_padding"));
    assert!(app.contains("WindowAppearance::Dark"));

    // No deleted built-in editor modules are referenced by the new UI.
    for removed in ["editor_window", "editor_view", "EditorState", "show_editor"] {
        assert!(
            !settings.contains(removed),
            "settings.rs references removed editor: {removed}"
        );
        assert!(
            !settings_view.contains(removed),
            "settings_view.rs references removed editor: {removed}"
        );
    }
}
