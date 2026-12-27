//! GUI client entry point. GPUI is isolated behind the `gpu` feature.

fn main() {
    #[cfg(feature = "gpu")]
    dotterm_gui::gpu_app::run();

    #[cfg(not(feature = "gpu"))]
    {
        let client = dotterm_gui::ipc_client::IpcClient::default();
        println!(
            "gui: GPUI disabled (build with --features gpu); \
             protocol v{} IPC client skeleton ready",
            client.protocol_version
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bottom_command_bar_is_vertical_with_full_width_input_block() {
        // Bottom command bar: top row quick commands, below a full-width input block.
        let app = include_str!("gpu_app.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let bottom = include_str!("gpu_app/bottom.rs");
        assert!(app.contains("mod bottom;"));
        assert!(main_panel.contains("flex_col"));
        assert!(bottom.contains("flex_col"));
        assert!(bottom.contains("QUICK_COMMANDS_ROW_HEIGHT"));
        assert!(bottom.contains("render_quick_dialog_overlay"));
        assert!(bottom.contains("bottom-resizer"));
        assert!(bottom.contains("quick-add"));
        // Single panel with two stacked regions: no nested input box, no send
        // button, no persistent hint strip.
        assert!(!bottom.contains("send-button"));
        assert!(!bottom.contains("hints_row"));
        assert!(!bottom.contains("input_box_h"));
        assert!(app.contains("open_quick_add_dialog"));
        assert!(app.contains("open_quick_edit_dialog"));
        assert!(app.contains("display_quick_chips"));
        // Built-in sidebar and YAML editor UI are gone; only pure logic stays.
        assert!(!app.contains("mod sidebar"));
        assert!(!app.contains("mod editor_view"));
        assert!(!app.contains("EditorState"));
        assert!(!app.contains("show_editor"));
        assert!(!app.contains("sidebar_menu"));
        assert!(!main_panel.contains("render_sidebar"));
        assert!(!main_panel.contains("render_editor"));
        assert!(!main_panel.contains("render_sidebar_menu"));
        // Top bar: tabs + new default terminal + selector + title drag +
        // settings gear + window controls (command-bar toggle lives in the
        // bottom status bar).
        let topbar = include_str!("gpu_app/topbar.rs");
        for id in [
            "new-default-tab",
            "open-profile-picker",
            "open-global",
        ] {
            assert!(topbar.contains(id), "missing top-bar action: {id}");
        }
        assert!(
            !topbar.contains("toggle-bottom-bar"),
            "command-bar toggle must live in the status bar, not the top bar"
        );
        assert!(!topbar.contains("hide_command_bar"));
        assert!(!topbar.contains("show_command_bar"));
        assert!(!topbar.contains("toggle-sidebar"));
        assert!(!topbar.contains("editor-tab"));
        assert!(topbar.contains("browsers"));
        assert!(topbar.contains("open_default_terminal"));
        assert!(!topbar.contains("open_profiles_folder"));
        assert!(!topbar.contains("open_profile_editor"));
        assert!(!topbar.contains("open-picker"));
        assert!(!topbar.contains("theme-toggle"));
        assert!(!topbar.contains("new-local-tab"));
        assert!(!topbar.contains("⌕"));
        // Frameless Tabby titlebar: OS drag area + custom caption buttons.
        assert!(topbar.contains("window_control_area"));
        assert!(topbar.contains("titlebar-drag"));
        assert!(topbar.contains("WindowControlArea::Close"));
        // Profile selector lists real connectable Profiles only (no Built-in
        // templates), single click connects, has open-folder footer and no
        // right-click context menu.
        let picker = include_str!("gpu_app/picker.rs");
        assert!(app.contains("picker.placeholder"));
        assert!(!picker.contains("Built-in"));
        assert!(!picker.contains("connection_templates_localized"));
        assert!(!picker.contains("new-connection-"));
        assert!(picker.contains("picker-open-folder"));
        assert!(picker.contains("picker.open_folder"));
        assert!(!picker.contains("picker-menu"));
        assert!(!picker.contains("render_picker_menu"));
        assert!(!picker.contains("open_profile_in_editor"));
        assert!(!picker.contains("MouseButton::Right"));
        assert!(picker.contains("open_profiles_folder"));
        assert!(picker.contains("BACKSPACE"));
        assert!(picker.contains("ENTER →"));
        assert!(picker.contains("picker.clear_recent"));
        // External editor + folder helpers are wired through a pure module.
        assert!(include_str!("lib.rs").contains("pub mod external_open;"));
        assert!(include_str!("external_open.rs").contains("DOTTERM_EDITOR"));
        assert!(include_str!("workspace_config.rs").contains("pub editor: Option<String>"));
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_app_encodes_ctrl_c_and_uses_builtin_theme() {
        let app = dotterm_gui::gpu_app::GuiApp::new();
        assert_eq!(app.ctrl_c_bytes(), vec![0x03]);
        assert_eq!(app.ipc().protocol_version, dotterm_protocol::PROTOCOL_VERSION);
    }

    #[test]
    fn focus_terminal_falls_back_to_root_for_pending_placeholder_tabs() {
        let app = include_str!("gpu_app.rs");
        let block = app
            .split("pub(super) fn focus_terminal(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn focus_root(").next())
            .expect("focus_terminal block present");
        // Placeholder tabs (connecting / failed) render a card without
        // `terminal_focus`; focusing the absent handle would drop all global
        // shortcuts, so only mounted sessions focus the terminal container.
        assert!(block.contains("pending_open"));
        assert!(block.contains("terminal_mounted"));
        assert!(block.contains("self.terminal_focus.as_ref()"));
        assert!(block.contains("self.root_focus.as_ref()"));
        assert!(
            block.find("self.root_focus.as_ref()").unwrap()
                > block.find("terminal_mounted").unwrap(),
            "root focus must be the fallback when the terminal surface is not mounted"
        );
        let main_panel = include_str!("gpu_app/main_panel.rs");
        assert!(main_panel.contains("fn render_pending_session("));
        assert!(main_panel.contains("if session.pending_open {"));
    }

    #[test]
    fn local_default_compat_profile_hidden_and_default_uses_concrete_shell() {
        let app = include_str!("gpu_app.rs");
        let connections = include_str!("gpu_app/connections_ui.rs");
        let core = include_str!("../../core/src/rpc.rs");
        assert!(app.contains("pub(super) fn hidden_compat_profile"));
        assert!(app.contains("preferred_concrete_shell_profile"));
        assert!(app.contains("\"auto-shell-powershell\""));
        assert!(app.contains("!hidden_compat_profile(id)"));
        assert!(connections.contains("hidden_compat_profile(&summary.id)"));
        assert!(connections.contains("hidden_compat_profile(&s.id)"));
        assert!(core.contains("id != \"local-default\""));
        // Bash / Git Bash resolve to the same shell per platform: keep one
        // visible (Windows: git-bash; POSIX: local-bash), hide the duplicate.
        assert!(app.contains("\"local-bash\" => cfg!(windows)"));
        assert!(app.contains("\"git-bash\" => !cfg!(windows)"));
    }

    #[test]
    fn ui_default_zoom_115_and_font_size_decoupled_from_rem_layout() {
        let app = include_str!("gpu_app.rs");
        let util = include_str!("gpu_app/util.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let settings = include_str!("gpu_app/settings.rs");
        let config = include_str!("settings_config/mod.rs");
        // Default zoom is 115% for missing/invalid/Default values.
        assert!(config.contains("pub const DEFAULT_UI_SCALE: f32 = 1.15"));
        assert!(config.contains("ui_scale: DEFAULT_UI_SCALE"));
        assert!(config.contains(".unwrap_or(DEFAULT_UI_SCALE)"));
        assert!(app.contains("ui_scale: crate::settings_config::DEFAULT_UI_SCALE"));
        assert!(settings.contains("const UI_SCALE_CHOICES: &[f32] = &[1.0, 1.1, 1.15, 1.25, 1.5]"));
        // Layout rem base follows only `app.ui_scale`; text helper follows
        // `ui_size/13 * ui_scale`.
        let factor = app
            .split("pub(super) fn ui_scale_factor(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn ui_text_scale(").next())
            .expect("ui_scale_factor block present");
        let factor_body = factor
            .split('{')
            .nth(1)
            .and_then(|rest| rest.split('}').next())
            .expect("ui_scale_factor body");
        assert!(factor_body.contains("self.ui_scale.clamp(1.0, 1.5)"));
        assert!(!factor_body.contains("ui_size"), "layout factor must not include ui_size");
        let text_scale = app
            .split("pub(super) fn ui_text_scale(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn palette(").next())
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
        assert!(main_panel.contains(".text_size(p.text(13.0))"));
        assert!(util.contains("pub fn text(&self, base_px: f32) -> gpui::Pixels"));
        assert!(util.contains("gpui::px(base_px * self.text_scale)"));
        // Every UI text size/line height goes through the helper; only the
        // terminal font preview keeps its mono font size in raw px.
        for source in [
            include_str!("gpu_app/about.rs"),
            include_str!("gpu_app/bottom.rs"),
            include_str!("gpu_app/config_panels.rs"),
            include_str!("gpu_app/connection_dialogs.rs"),
            include_str!("gpu_app/connections.rs"),
            include_str!("gpu_app/connections_ui.rs"),
            include_str!("gpu_app/main_panel.rs"),
            include_str!("gpu_app/picker.rs"),
            include_str!("gpu_app/plugin_actions.rs"),
            include_str!("gpu_app/settings_view.rs"),
            include_str!("gpu_app/settings_widgets.rs"),
            include_str!("gpu_app/status_bar.rs"),
            include_str!("gpu_app/term_menu.rs"),
            include_str!("gpu_app/topbar.rs"),
        ] {
            assert!(!source.contains(".text_size(gpui::rems("), "raw rem text size remains");
            assert!(!source.contains(".line_height(gpui::rems("), "raw rem line height remains");
            assert!(!source.contains(".line_height(px("), "raw px line height remains");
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
        assert!(include_str!("gpu_app/settings_view.rs").contains(".text_size(px(style.font_size))"));
        // Terminal grid geometry uses mono size, not UI text scale.
        let terminal_layout = include_str!("terminal_layout.rs");
        assert!(!terminal_layout.contains("text_scale"));
        assert!(!terminal_layout.contains("ui_size"));
    }

    #[test]
    fn builtin_template_entries_open_new_config_modal() {
        let app = include_str!("gpu_app.rs");
        let connections = include_str!("gpu_app/connections_ui.rs");
        let picker = include_str!("gpu_app/picker.rs");
        let zh = include_str!("../locales/zh-CN.yaml");
        let en = include_str!("../locales/en-US.yaml");
        assert!(connections.contains("pub(super) const BUILTIN_SSH_TEMPLATE_ID"));
        assert!(connections.contains("pub(super) const BUILTIN_TELNET_TEMPLATE_ID"));
        assert!(connections.contains("pub(super) const BUILTIN_SERIAL_TEMPLATE_ID"));
        assert!(connections.contains("pub(super) const BUILTIN_RAW_TEMPLATE_ID"));
        assert!(connections.contains("BUILTIN_TEMPLATES"));
        assert!(connections.contains("open_builtin_template_by_id"));
        assert!(connections.contains("open_builtin_telnet_template"));
        assert!(connections.contains("modal.port = \"23\".to_string()") == false);
        assert!(connections.contains(".unwrap_or(\"23\")"));
        assert!(connections.contains("this.ui_open_template_opts(tpl.kind, Some(tpl), cx)"));
        // Synthetic rows live in the built-in bucket and are searchable.
        assert!(connections.contains("buckets\n                    .entry(\"builtin\".to_string())"));
        assert!(connections.contains("conn_kind.filter_keywords()"));
        // The top profile selector shows the same entries and routes selection
        // to the New config modal instead of session.open.
        assert!(app.contains("connections_ui::BUILTIN_TEMPLATES"));
        assert!(app.contains("open_builtin_template_by_id"));
        assert!(picker.contains("open_picked_profile(click_id.clone(), window, cx)"));
        assert!(!zh.contains("telnet_template_desc:"));
        assert!(!en.contains("telnet_template_desc:"));
        // Existing "+ New" picker already offers the Telnet template.
        assert!(connections.contains("connections_ui.tpl_telnet"));
    }

    #[test]
    fn tab_overflow_popup_uses_root_overlay_and_terminal_padding_is_centered() {
        let topbar = include_str!("gpu_app/topbar.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let app = include_str!("gpu_app.rs");
        assert!(topbar.contains("fn render_tab_overflow_overlay("));
        assert!(topbar.contains("overflow_layout("));
        assert!(main_panel.contains("self.render_tab_overflow_overlay(cx)"));
        assert!(main_panel.contains(".children(tab_overflow_overlay)"));
        assert!(!topbar.contains("bar.children(overflow_popup)"));
        assert!(app.contains("let vpad = pad * 0.5;"));
        assert!(app.contains("shape_generation"));
        assert!(main_panel.contains("session.shape_generation.hash"));
        assert!(app.contains("vertical_slack * 0.5"));
        assert!(main_panel.contains("self.term_geometry.origin_y - self.top_bar_height()"));
    }

    #[test]
    fn ui_feedback_controls_use_uniform_select_width_and_trigger_toggle() {
        let view = include_str!("gpu_app/settings_view.rs");
        let widgets = include_str!("gpu_app/settings_widgets.rs");
        let connections = include_str!("gpu_app/connections_ui.rs");
        let zh = include_str!("../locales/zh-CN.yaml");
        let en = include_str!("../locales/en-US.yaml");
        assert!(widgets.contains("SELECT_CONTROL_WIDTH: f32 = 200.0"));
        assert!(widgets.contains(".flex_1()\n                .min_w(gpui::rems(0.0 / 13.0))\n                .truncate()"));
        assert!(view.contains(".width(SELECT_CONTROL_WIDTH)"));
        assert!(view.contains("t(\"settings.plugins.empty\")"));
        assert!(!view.contains(".children(status),"));
        assert_eq!(view.matches("render_save_status(").count(), 0);
        assert!(connections.contains("let on_trigger = anchors.borrow().get(&kind)"));
        assert!(connections.contains(".mt(rp(12.))"));
        // All other toggle-trigger overlays share the same trigger-aware
        // backdrop behavior instead of closing on mouse-down and reopening.
        let picker = include_str!("gpu_app/picker.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        for source in [connections, picker, topbar] {
            assert!(source.contains("on_trigger"));
        }
        assert!(picker.contains("picker_button_rect"));
        assert!(topbar.contains("fn picker_button_rect("));
        assert!(!topbar.contains("open-help"));
        assert!(zh.contains("empty: \"当前暂无已安装的插件\""));
        assert!(en.contains("empty: \"No plugins installed yet\""));
        // Profile names in the connections list must not truncate at 180px.
        assert!(connections.contains(".max_w(rp(320.))"));
        assert!(!connections.contains(".max_w(px(180.))"));
        assert!(!connections.contains(".max_w(rp(180.))"));
    }

    #[test]
    fn all_static_locale_keys_exist_in_both_locales() {
        fn flatten_keys(
            value: &serde_yaml::Value,
            prefix: &str,
            out: &mut std::collections::BTreeSet<String>,
        ) {
            if let serde_yaml::Value::Mapping(map) = value {
                for (k, v) in map {
                    let Some(key) = k.as_str() else { continue };
                    let full = if prefix.is_empty() {
                        key.to_string()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    flatten_keys(v, &full, out);
                }
            } else {
                out.insert(prefix.to_string());
            }
        }
        fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read src dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    collect_rs_files(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        fn check_source(
            source: &str,
            zh: &std::collections::BTreeSet<String>,
            en: &std::collections::BTreeSet<String>,
            missing: &mut Vec<String>,
        ) {
            let bytes = source.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] != b't' {
                    i += 1;
                    continue;
                }
                if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
                    i += 1;
                    continue;
                }
                let rest = &source[i..];
                let open = if rest.starts_with("t_args(") {
                    7
                } else if rest.starts_with("t(") {
                    2
                } else {
                    i += 1;
                    continue;
                };
                let mut j = i + open;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    let start = j + 1;
                    if let Some(len) = source[start..].find('"') {
                        let key = &source[start..start + len];
                        if !key.is_empty()
                            && key
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                            && (!zh.contains(key) || !en.contains(key))
                        {
                            missing.push(key.to_string());
                        }
                    }
                }
                i += 1;
            }
        }
        let zh: std::collections::BTreeSet<String> = {
            let value: serde_yaml::Value =
                serde_yaml::from_str(include_str!("../locales/zh-CN.yaml")).expect("zh yaml");
            let mut keys = std::collections::BTreeSet::new();
            flatten_keys(&value, "", &mut keys);
            keys
        };
        let en: std::collections::BTreeSet<String> = {
            let value: serde_yaml::Value =
                serde_yaml::from_str(include_str!("../locales/en-US.yaml")).expect("en yaml");
            let mut keys = std::collections::BTreeSet::new();
            flatten_keys(&value, "", &mut keys);
            keys
        };
        let mut files = Vec::new();
        collect_rs_files(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        let mut missing = Vec::new();
        for file in files {
            let source = std::fs::read_to_string(&file).expect("read rust source");
            let before = missing.len();
            check_source(&source, &zh, &en, &mut missing);
            for key in &mut missing[before..] {
                *key = format!("{key} ({})", file.display());
            }
        }
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "static locale keys missing from locales: {missing:#?}"
        );
    }

    #[test]
    fn gui_chrome_is_de_noised_and_yaml_only() {
        let app = include_str!("gpu_app.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        let bottom = include_str!("gpu_app/bottom.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let picker = include_str!("gpu_app/picker.rs");
        let profile_parse = include_str!("profile_parse.rs");
        let profile_templates = include_str!("profile_templates.rs");

        // Decorative / duplicated micro-copy from the first screenshot is gone.
        for forbidden in [
            "profiles, not settings",
            "PROFILES 4",
            "快速连接",
            "Enter 发送 · Shift+Enter 换行",
            "git-bash · valid",
            "0e · 0w",
            "目标：当前会话",
        ] {
            for source in [app, topbar, bottom, main_panel, picker] {
                assert!(!source.contains(forbidden), "forbidden UI copy: {forbidden}");
            }
        }
        // No permanent shortcut strings in chrome (tooltips/menus keep them).
        assert!(!bottom.contains("Ctrl+Shift+P 选择"));
        assert!(!topbar.contains("Ctrl+Shift+P") || topbar.contains("tooltip") || topbar.contains("icon_button"));
        // Tabs no longer render a numeric index / count prefix.
        assert!(!topbar.contains("number.to_string"));
        assert!(!topbar.contains("idx + 1"));
        // Empty state is short: no TOML option and no quick-connect profile grid.
        assert!(!main_panel.contains("first-toml"));
        assert!(!main_panel.contains("quick-connect"));
        assert!(!main_panel.contains("Ctrl+N"));
        assert!(main_panel.contains("open_profiles_folder"));
        assert!(!main_panel.contains("open_new_profile_editor"));
        // tmux-style segmented status bar lives at the bottom of the main column
        // (below the docked command bar) and stays visible when the dock hides;
        // it owns session identity, traffic and the reconnect/record actions.
        let status_bar = include_str!("gpu_app/status_bar.rs");
        let term_menu = include_str!("gpu_app/term_menu.rs");
        assert!(!app.contains("recompute_status_bar"));
        assert!(!app.contains("mod session_toolbar"));
        assert!(main_panel.contains("render_status_bar"));
        assert!(!main_panel.contains("render_session_toolbar"));
        assert!(status_bar.contains("render_status_bar"));
        assert!(status_bar.contains("status-stats"));
        assert!(status_bar.contains("已连接"));
        assert!(status_bar.contains("重连中"));
        assert!(status_bar.contains("session-status-bar"));
        assert!(status_bar.contains("status-reconnect"));
        assert!(status_bar.contains("status-recording"));
        assert!(status_bar.contains("on_click"));
        assert!(status_bar.contains("重新连接"));
        assert!(status_bar.contains("录制中：点击暂停录制"));
        assert!(status_bar.contains("暂停"));
        assert!(status_bar.contains("font_family(mono_font())"));
        assert!(!topbar.contains("top-reconnect-session"));
        assert!(!topbar.contains("top-recording-toggle"));
        assert!(topbar.contains("GEAR_ICON_SIZE"));
        let icons = include_str!("gpu_app/icons.rs");
        assert!(icons.contains("\"pause\""));
        assert!(icons.contains("\"folder\""));
        assert!(icons.contains("\"help\""));
        // Flat docked tmux-style bottom bar: no floating card/rounded corners,
        // monospace bracketed quick commands and flat prompt input.
        assert!(bottom.contains("bottom-shell"));
        assert!(bottom.contains("border_t_1"));
        assert!(!bottom.contains("rounded(px(12.))"));
        assert!(!bottom.contains("BOTTOM_CARD_SIDE_MARGIN"));
        assert!(bottom.contains("icon(\"plus\""));
        assert!(bottom.contains("rp(30.)"));
        assert!(bottom.contains("icon(\"plus\", 18.0"));
        // Input has no prompt glyph; focused Textarea renders a blinking caret.
        assert!(!bottom.contains("❯"));
        assert!(app.contains("quick_commands_store.placeholder()"));
        assert!(app.contains("bottom_bar_visible"));
        assert!(bottom.contains("font_family(mono_font())"));
        // Right-click terminal context menu.
        assert!(term_menu.contains("term-menu-backdrop"));
        assert!(term_menu.contains("term-menu-copy"));
        assert!(term_menu.contains("term-menu-paste"));
        assert!(term_menu.contains("term-menu-select-all"));
        assert!(term_menu.contains("term-menu-search"));
        assert!(term_menu.contains("term-menu-clear"));
        assert!(term_menu.contains("term-menu-reconnect"));
        assert!(term_menu.contains("clear_screen_local"));
        assert!(!app.contains("sidebar_search"));
        // Frameless Tabby title bar + searchable Profile selector dropdown.
        assert!(app.contains("appears_transparent"));
        // UI copy now comes from embedded locale resources (docs/11-i18n.md).
        assert!(app.contains("picker.placeholder"));
        assert!(picker.contains("picker.no_matching"));
        // Brand block / old top-bar controls are gone; bottom has no target selector.
        assert!(!topbar.contains("Dotterm"));
        assert!(!topbar.contains("theme_glyph"));
        assert!(!bottom.contains("target-selector"));
        // Quick command chips send directly (args/confirm fill input first).
        assert!(bottom.contains("bottom.click_send") && bottom.contains("bottom.click_fill"));
        // Bottom dock visibility is per-session (default hidden, follows tabs).
        assert!(bottom.contains("toggle_bottom_bar"));
        assert!(bottom.contains("bottom_menu_open") || bottom.contains("bottom-menu"));
        assert!(app.contains("bottom_bar_visible"));
        // GUI YAML parsing only speaks YAML.
        assert!(!profile_templates.to_lowercase().contains("toml"));
        assert!(!profile_parse.to_lowercase().contains("toml"));
        // Icons are crisp inline SVGs, not emoji/unicode glyphs.
        assert!(icons.contains("<svg"));
        // Colored shell badges in picker rows and tabs.
        let profile_icons = include_str!("gpu_app/profile_icons.rs");
        assert!(profile_icons.contains("ShellIconKind"));
        assert!(picker.contains("profile_icons"));
        assert!(topbar.contains("profile_icons"));
        // No visible shortcut/hint strip in the command bar; Enter/Shift+Enter
        // behavior lives in the textarea handler, not as text in the UI.
        for forbidden in ["bottom.hint_prev", "bottom.hint_next", "bottom.hint_send", "bottom.hint_close", "send-button"] {
            assert!(!bottom.contains(forbidden), "unexpected bottom-bar hint {forbidden}");
        }
        assert!(bottom.contains("key_context(\"CommandBar\")"));
        assert!(bottom.contains("quick-dialog-name"));
        assert!(bottom.contains("quick-dialog-command"));
        assert!(bottom.contains("quick-dialog-save"));
        assert!(app.contains("sync_open_profiles"));
        assert!(app.contains("open_profiles"));
        // Compact auto-dismiss toast: single-line, 34px tall, max 340px,
        // neutral bg + thin border + small colored icon, tooltip with full text.
        assert!(bottom.contains("notice-toast"));
        assert!(bottom.contains("max_w(gpui::rems(340.0 / 13.0))"));
        assert!(bottom.contains("h(gpui::rems(34.0 / 13.0))"));
        assert!(bottom.contains(".truncate()"));
        assert!(bottom.contains("tip(toast, text"));
        assert!(bottom.contains("notice-close"));
        assert!(bottom.contains("clear_notice"));
        assert!(!bottom.contains("max_w(gpui::rems(560.0 / 13.0))"));
        assert!(!bottom.contains("status_dot(border"));
        assert!(app.contains("notice_seq"));
        assert!(app.contains("auto_dismiss"));
        assert!(app.contains("Duration::from_millis(2000)"));
        assert!(app.contains("Duration::from_millis(4000)"));
        // Redundant notices are gone (back-to-bottom, copy/paste success,
        // focus-mode toggle, editor save/format notices).
        for removed in [
            "notices.back_to_bottom",
            "notices.copy_done",
            "notices.paste_done",
            "notices.focus_on",
            "notices.focus_off",
            "notices.format_done",
            "notices.format_already",
        ] {
            assert!(!app.contains(removed), "removed notice still triggered: {removed}");
            assert!(!bottom.contains(removed), "removed notice still triggered: {removed}");
        }
        // Necessary warnings/errors remain (Core offline / shutdown, quick save,
        // plugin failures, layout/global save).
        for kept in [
            "notices.core_offline_send",
            "notices.core_shutting_down",
            "notices.core_offline_reconnect",
            "notices.core_offline_logging",
            "notices.core_offline_plugin",
            "notices.plugin_action_failed",
            "notices.global_builtin_readonly",
            "notices.layout_save_conflict",
            "notices.reconnect_failed_code",
        ] {
            let source = if kept == "notices.core_offline_plugin" {
                include_str!("gpu_app/plugin_actions.rs")
            } else {
                app
            };
            assert!(source.contains(kept), "required notice removed: {kept}");
        }
    }

    #[test]
    fn connections_management_page_and_modal_are_wired_to_core() {
        let app = include_str!("gpu_app.rs");
        let connections = include_str!("gpu_app/connections.rs");
        let config_edit = include_str!("config_file_edit/mod.rs");
        let icons = include_str!("gpu_app/icons.rs");

        // Self-contained module declaration + state field + pending responses.
        assert!(app.contains("mod connections;"));
        assert!(app.contains("connections::ConnectionsState"));
        assert!(app.contains("init_connections_inputs"));
        assert!(app.contains("connections_overlay_key"));
        for pending in [
            "ConnectionsEditFetch",
            "ConnectionsDuplicateFetch",
            "ConnectionsCreate",
            "ConnectionsSave",
            "ConnectionsDelete",
            "ConnectionsValidate",
        ] {
            assert!(app.contains(pending), "missing Pending variant: {pending}");
        }

        // Entry points for the settings shell + modals at window root.
        assert!(connections.contains("pub(super) fn render_connections_page"));
        assert!(connections.contains("pub(super) fn render_connections_modals"));
        for id in [
            "connections-new",
            "connections-list",
            "connections-filter-box",
            "connections-title",
            "conn-row-",
            "conn-default-",
            "conn-play-",
            "conn-edit-",
            "conn-dup-",
            "conn-del-",
            "connection-modal",
            "connection-modal-save",
            "connection-modal-cancel",
            "connection-modal-close",
            "connection-modal-tab-content",
            "connection-kind-row",
            "connection-tabs",
            "connection-tab-",
            "conn-kind-",
            "conn-choice-",
            "conn-field-",
            "conn-left-",
            "conn-icon-preset-",
            "connection-delete-confirm",
        ] {
            assert!(connections.contains(id), "missing connections UI id: {id}");
        }
        // Tab split + per-field validation location wiring.
        assert!(connections.contains("tabs_for_kind"));
        assert!(connections.contains("tab_for_field"));
        assert!(connections.contains("error_field"));
        assert!(connections.contains("active_tab"));
        assert!(connections.contains("set_connection_tab"));
        assert!(connections.contains("switch_new_connection_kind"));
        // Retired monolithic form helpers are gone (replaced by tabbed form rows
        // and 2-column choice grids).
        for removed in ["fn pair_fields", "fn kind_choice_field(", "fn choice_field("] {
            assert!(!connections.contains(removed), "retired helper still present: {removed}");
        }
        assert!(connections.contains("set_default_profile"));

        // All Core profile operations go through IPC (never direct file writes).
        for op in [
            "profile_list",
            "profile_read",
            "profile_validate",
            "profile_save",
            "profile_create",
            "profile_delete",
        ] {
            assert!(
                connections.contains(&format!("ipc.{op}")),
                "missing Core IPC op: {op}"
            );
        }
        assert!(!connections.contains("std::fs::write"));
        assert!(!connections.contains("fs::write"));
        assert!(connections.contains("open_session_for_profile"));
        // Read-only built-in/auto rows only expose launch/duplicate; user rows
        // additionally expose edit/delete.
        assert!(connections.contains("item.is_read_only()"));
        assert!(connections.contains("connections_read_only"));

        // Pure YAML patching / id generation / grouping / form validation.
        for item in [
            "pub fn patch_yaml_fields",
            "pub fn replace_top_level_id",
            "pub fn suggest_connection_id",
            "pub fn duplicate_profile_id",
            "pub fn build_connection_groups",
            "pub fn from_template",
            "pub fn validate(&self)",
            "new_connection_template",
        ] {
            assert!(config_edit.contains(item), "missing pure logic: {item}");
        }
        assert!(icons.contains("\"trash\""));

        // Locale terminology: no user-facing "Profile" wording and no leftover
        // built-in-editor section/keys.
        let zh = include_str!("../locales/zh-CN.yaml");
        let en = include_str!("../locales/en-US.yaml");
        assert!(!zh.contains("\neditor:"), "old editor locale section still present (zh)");
        assert!(!en.contains("\neditor:"), "old editor locale section still present (en)");
        assert!(!zh.contains("内置编辑器"));
        assert!(!en.to_lowercase().contains("built-in editor"));
        for key in [
            "notices.format_done",
            "notices.format_already",
            "notices.secret_cleared",
            "notices.merged_conflicts",
            "notices.no_editable_profile",
            "notices.validate_failed_code",
            "notices.new_profile_written",
            "notices.unsaved_cancel_reload",
        ] {
            assert!(!zh.contains(key), "editor leftover in zh-CN: {key}");
            assert!(!en.contains(key), "editor leftover in en-US: {key}");
        }
        for text in [zh, en] {
            for key in [
                "title",
                "filter_placeholder",
                "group_ungrouped",
                "group_ssh_config",
                "group_builtin",
                "read_only_hint",
                "copy_name",
                "delete_confirm",
                "modal_new_title",
                "modal_edit_title",
                "validation_warning",
            ] {
                assert!(text.contains(key), "missing connections locale key: {key}");
            }
        }
        for line in zh.lines().chain(en.lines()) {
            if let Some((_, value)) = line.split_once(": \"") {
                assert!(
                    !value.contains("Profile") && !value.contains("profile"),
                    "user-facing Profile wording left: {line}"
                );
            }
        }
        assert!(zh.contains("显示配置文件"));
        assert!(en.contains("Show config file"));
        assert!(!zh.contains("编辑 Profile"));
        assert!(!en.contains("Edit Profile"));
        assert!(!zh.contains("\nsidebar:"));
        assert!(!en.contains("\nsidebar:"));
        assert!(!zh.contains("edit_file:"));
        assert!(!en.contains("edit_file:"));
        assert!(!zh.contains("hide_sidebar"));
        assert!(!en.contains("hide_sidebar"));
        assert!(!zh.contains("edit_profile:"));
        assert!(!en.contains("edit_profile:"));

        // Removed built-in editor UI and selector/gear right-click editing stay removed.
        let main_panel = include_str!("gpu_app/main_panel.rs");
        assert!(!main_panel.contains("editor_window"));
        assert!(!main_panel.contains("editor_view"));
        assert!(!main_panel.contains("open_profile_in_editor"));
        assert!(!main_panel.contains("render_picker_menu"));
        assert!(main_panel.contains("failed-open-connections"));
        assert!(main_panel.contains("SettingsPage::Connections"));
        assert!(!app.contains("picker_menu"));
        assert!(!app.contains("PickerMenu"));
        assert!(!app.contains("open_profile_in_editor"));
        assert!(!connections.contains("editor_view"));
        assert!(!connections.contains("editor_window"));
    }

    #[test]
    fn tabby_picker_quick_connect_password_and_baud_sources() {
        let app = include_str!("gpu_app.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let picker = include_str!("gpu_app/picker.rs");
        let quick = concat!(
            include_str!("gpu_app/quick_connect/model.rs"),
            include_str!("gpu_app/quick_connect/parse.rs"),
            include_str!("gpu_app/quick_connect/yaml.rs"),
            include_str!("gpu_app/quick_connect/ids.rs"),
            include_str!("gpu_app/quick_connect/metadata.rs"),
        );
        let dialogs = include_str!("gpu_app/connection_dialogs.rs");
        let ui_kit = include_str!("../../../crates/ui-kit/src/lib.rs");
        let zh = include_str!("../locales/zh-CN.yaml");
        let en = include_str!("../locales/en-US.yaml");

        // Selector: Tabby-style grouped rows + quick-connect rows, no dark
        // scrim, localized group headers, selected BACKSPACE/ENTER badges.
        assert!(app.contains("mod quick_connect;"));
        assert!(app.contains("mod connection_dialogs;"));
        assert!(app.contains("refresh_quick_picker_items"));
        assert!(app.contains("confirm_picker_selection"));
        assert!(app.contains("PickerRow"));
        assert!(picker.contains("can_edit_selection"));
        assert!(app.contains("\"pageup\"") && app.contains("\"pagedown\""));
        assert!(picker.contains(".rows()"));
        assert!(picker.contains("group.locale_key()"));
        // Picker groups follow user-configured groups (ungrouped / group path),
        // ~/.ssh/config imports and built-ins; connecting/errors open inside a
        // new placeholder session tab.
        assert!(picker.contains("item.group_label"));
        assert!(app.contains("profile_group_path"));
        assert!(app.contains("PickerGroup::Ungrouped"));
        assert!(app.contains("create_pending_session_tab"));
        assert!(app.contains("finish_pending_session"));
        assert!(app.contains("fail_pending_session"));
        assert!(app.contains("notices.open_profile_failed"));
        assert!(main_panel.contains("render_pending_session"));
        assert!(main_panel.contains("notices.connecting_profile"));
        assert!(main_panel.contains("main.pending_failed_title"));
        for key in ["pending_failed_title:", "pending_open_connections:"] {
            assert!(zh.contains(key), "missing zh key {key}");
            assert!(en.contains(key), "missing en key {key}");
        }
        assert!(picker.contains("picker.open_folder"));
        assert!(!picker.contains("picker-menu-edit"));
        assert!(!picker.contains("PickerMenu"));
        assert!(picker.contains("BACKSPACE"));
        assert!(picker.contains("ENTER →"));
        assert!(picker.contains("picker.clear_recent"));
        assert!(picker.contains("picker.no_matching"));
        assert!(!picker.contains("rgba("));
        assert!(ui_kit.contains("PickerQuickItem"));
        assert!(ui_kit.contains("pub fn rows(&self)"));
        assert!(ui_kit.contains("can_edit_selection"));
        for key in ["group_recent:", "group_pc:", "group_builtin:"] {
            assert!(zh.contains(key), "missing zh key {key}");
            assert!(en.contains(key), "missing en key {key}");
        }
        assert!(zh.contains("placeholder: \"选择配置或输入地址\""));
        assert!(en.contains("placeholder: \"Select a config or enter an address\""));

        // Quick connect: SSH/Telnet/Serial parsing, YAML generation with
        // password secret reference, id uniquing, reuse, password decisions.
        for needle in [
            "parse_quick_connect_as",
            "parse_quick_connect_with_default_user",
            "default_quick_kind",
            "quick_connect_string",
            "parse_profile_connection",
            "build_profile_yaml",
            "patch_serial_baud_and_id",
            "unique_profile_id",
            "next_suffixed_id",
            "matches_quick",
            "password_prompt_for_error",
            "BAUD_RATES",
        ] {
            assert!(quick.contains(needle), "quick_connect missing {needle}");
        }
        assert!(quick.contains("DEFAULT_SSH_PORT: u16 = 22"));
        assert!(quick.contains("DEFAULT_TELNET_PORT: u16 = 23"));
        assert!(quick.contains("method: password"));
        assert!(quick.contains("secret://ssh/{id}/password"));
        assert!(quick.contains("ssh_secret_error"));
        assert!(quick.contains("ssh_auth_failed"));
        assert!(quick.contains("\"jump host\""));
        assert!(quick.contains("115200"));
        assert!(quick.contains("default_baud_index"));

        // App wiring: quick connect creation retry, reused profiles, password
        // prompt fetch, auto serial baud fetch, selectable baud + password flow.
        for needle in [
            "Pending::ProfileCreate",
            "Pending::AuthPromptFetch",
            "Pending::SerialBaudFetch",
            "begin_quick_connect",
            "submit_profile_draft",
            "quick_connect_from_picker",
            "open_picked_profile",
            "needs_baud_dialog_for_profile",
            "request_serial_baud_for_profile",
            "find_reusable_quick_profile",
            "profile_create",
            "connection_info",
            "password_dialog",
            "baud_dialog",
            "password_input",
            "on_password_input_event",
            ".masked(true)",
            "FocusTarget::Password",
            "FocusTarget::Root",
            "notices.core_offline_open",
            "already_exists",
        ] {
            assert!(app.contains(needle), "gpu_app missing {needle}");
        }
        // Dialogs are rendered above everything else in the root overlay.
        assert!(main_panel.contains("render_connection_dialogs"));
        for needle in [
            "render_password_dialog",
            "render_baud_dialog",
            "password-dialog-input",
            "password-dialog-remember",
            "password-dialog-ok",
            "password-dialog-cancel",
            "baud-row-",
            "connection.password_remember",
            "connection.password_title",
            "connection.baud_title",
            "SecretResolver::default()",
            ".set(&dialog.secret_ref, &password)",
            "ENTER →",
        ] {
            assert!(dialogs.contains(needle), "dialogs missing {needle}");
        }
        // Keychain writes are write-only (`set` + best-effort `delete`), never
        // read back or logged.
        assert!(!dialogs.contains(".resolve("));
        assert!(app.contains("SecretResolver::default()"));
        assert!(app.contains(".delete(&secret_ref)"));
        // Localized terminology: 配置 / 配置文件 instead of Profile in this module.
        for key in [
            "password_title:",
            "password_remember:",
            "password_wrong:",
            "baud_title:",
            "kind_serial:",
            "connect_to:",
            "parse_failed:",
            "create_failed:",
        ] {
            assert!(zh.contains(key), "missing zh key {key}");
            assert!(en.contains(key), "missing en key {key}");
        }
        assert!(zh.contains("连接到 \\\"%{query}\\\"..."));
        assert!(en.contains("Connect to \\\"%{query}\\\"..."));
        assert!(zh.contains("串口"));
        assert!(zh.contains("密码错误"));
        assert!(en.contains("Wrong password"));
        assert!(zh.contains("show_folder: \"显示配置文件所在文件夹\""));
    }

    #[test]
    fn picker_enter_has_single_handler_and_layout_save_is_timer_armed() {
        let app = include_str!("gpu_app.rs");
        // Enter in the Profile picker must only be handled by the global
        // Confirm shortcut (handling it in the input callback too opened two
        // sessions for one Enter press).
        let picker_fn = app
            .split("fn on_picker_input_event")
            .nth(1)
            .expect("on_picker_input_event present");
        let picker_body = picker_fn
            .split("fn on_term_search_event")
            .next()
            .unwrap_or(picker_fn);
        assert!(!picker_body.contains("PressEnter"));
        // Drag-resize debounce must arm a timer so an idle window still saves.
        assert!(app.contains("background_executor().timer(remaining)"));
        // Command-bar Up/Down/Esc must shadow the textarea keymap via actions.
        assert!(app.contains("CommandBarHistoryPrevious"));
        assert!(app.contains("CommandBarCloseBottom"));
        assert!(app.contains("CommandBar > Input"));
        // Sidebar/editor shortcuts are removed from the keymap.
        let keymap = include_str!("keymap.rs");
        for removed in [
            "ToggleSidebar",
            "SaveProfile",
            "FormatDocument",
            "editor_open",
        ] {
            assert!(!keymap.contains(removed), "removed shortcut still in keymap: {removed}");
        }
    }

    #[test]
    fn config_page_profile_picker_keeps_settings_page_open() {
        let app = include_str!("gpu_app.rs");
        let dialogs = include_str!("gpu_app/connection_dialogs.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        let picker = include_str!("gpu_app/picker.rs");

        // Opening the top-bar selector keeps the current settings/config page
        // mounted behind the overlay; closing without a choice returns to it.
        let open_picker = app
            .split("pub(super) fn open_profile_picker(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn close_profile_picker(").next())
            .expect("open_profile_picker present");
        assert!(!open_picker.contains("settings_ui.open = false"));
        assert!(open_picker.contains("self.profile_picker_open = true"));

        let close_picker = app
            .split("pub(super) fn close_profile_picker(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn clear_recent_profiles(").next())
            .expect("close_profile_picker present");
        assert!(!close_picker.contains("settings_ui.open = false"));
        assert!(close_picker.contains("if self.settings_ui.open"));
        assert!(close_picker.contains("self.focus_root(window, cx)"));
        assert!(close_picker.contains("self.focus_terminal(window, cx)"));

        // Explicitly picking a profile still opens its session and leaves settings.
        let open_session = app
            .split("fn open_session_for_profile_inner(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn retry_pending_session(").next())
            .expect("open_session_for_profile_inner present");
        assert!(open_session.contains("self.settings_ui.open = false"));

        // Picker keyboard shortcuts must take precedence while layered over settings.
        assert!(app.contains("if self.settings_ui.open && !self.profile_picker_open {"));

        // Cancelling the serial baud prompt opened from the picker keeps focus in settings.
        let cancel_baud = dialogs
            .split("fn cancel_baud_dialog(")
            .nth(1)
            .and_then(|rest| rest.split("pub(super) fn confirm_baud_dialog(").next())
            .expect("cancel_baud_dialog present");
        assert!(cancel_baud.contains("if self.settings_ui.open"));
        assert!(cancel_baud.contains("self.focus_root(window, cx)"));

        // The button next to `+` toggles the picker; row selection closes it first.
        let topbar_picker = topbar
            .split("\"open-profile-picker\"")
            .nth(1)
            .expect("open-profile-picker button present");
        assert!(topbar_picker.contains("this.open_profile_picker(window, cx)"));
        assert!(picker.contains("this.close_profile_picker(window, cx)"));
    }

    #[test]
    fn settings_page_allows_alt_number_tab_switch() {
        let app = include_str!("gpu_app.rs");
        let keymap = include_str!("keymap.rs");
        assert!(keymap.contains("Alt+1..9 switch tabs"));
        let settings_block = app
            .split("if self.settings_ui.open && !self.profile_picker_open {")
            .nth(1)
            .and_then(|rest| rest.split("// Tabby selector keyboard").next())
            .expect("settings keyboard block present");
        assert!(settings_block.contains("Shortcut::SwitchSurface(_)"));
        assert!(settings_block.contains(
            "resolve_shortcut_with_bindings(&key, mods, ctx, &self.keymap_bindings)"
        ));
        let switch_surface = app
            .split("fn switch_surface(")
            .nth(1)
            .and_then(|rest| rest.split("fn absorb_session(").next())
            .expect("switch_surface present");
        assert!(switch_surface.contains("self.settings_ui.dropdown = None"));
        assert!(switch_surface.contains("self.settings_ui.hotkey_capture = None"));
    }

    #[test]
    fn native_command_bar_and_logging_own_dock_and_status_segments() {
        let lib = include_str!("lib.rs");
        let qc = include_str!("quick_commands.rs");
        let app = include_str!("gpu_app.rs");
        let bottom = include_str!("gpu_app/bottom.rs");
        let status_bar = include_str!("gpu_app/status_bar.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        let settings = include_str!("gpu_app/settings.rs");
        let settings_view = include_str!("gpu_app/settings_view.rs");
        let settings_widgets = include_str!("gpu_app/settings_widgets.rs");
        let config = include_str!("settings_config/mod.rs");
        let dialogs = include_str!("gpu_app/connection_dialogs.rs");
        let picker = include_str!("gpu_app/picker.rs");
        let zh = include_str!("../locales/zh-CN.yaml");
        let en = include_str!("../locales/en-US.yaml");

        // Native command-bar data lives in `<data-root>/state/quick_commands.json`
        // with a read-only migration from the legacy command-bar plugin dir.
        assert!(lib.contains("pub mod quick_commands;"));
        assert!(!lib.contains("pub mod plugin_host;"));
        assert!(qc.contains("QUICK_COMMANDS_FILE"));
        assert!(qc.contains("quick_commands.json"));
        assert!(qc.contains("state_dir"));
        assert!(qc.contains("legacy_data_file_path"));
        assert!(qc.contains("LEGACY_COMMAND_BAR_PLUGIN_ID"));
        assert!(qc.contains("toggle_visible"));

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
        assert!(bottom.contains("quick_commands_store.toggle_visible"));
        assert!(bottom.contains("display_quick_chips"));

        // Status-bar right action order is strictly plugin-more -> native
        // segments (command-bar toggle then logging) -> external plugin segments
        // -> reconnect (rightmost).
        let more_at = status_bar
            .find(".children(plugin_more)")
            .expect("plugin_more in status bar");
        let segments_at = status_bar
            .find(".children(plugin_segments)")
            .expect("plugin_segments in status bar");
        let reconnect_at = status_bar
            .find(".child(reconnect)")
            .expect("reconnect in status bar");
        assert!(
            more_at < segments_at && segments_at < reconnect_at,
            "status bar action segment order"
        );
        assert!(status_bar.contains("render_command_bar_segment"));
        assert!(status_bar.contains("render_recording_segment"));
        assert!(status_bar.contains("status-dock-toggle"));
        assert!(status_bar.contains("status-recording"));
        assert!(status_bar.contains("status-reconnect"));
        assert!(status_bar.contains("topbar.hide_command_bar"));
        assert!(status_bar.contains("topbar.show_command_bar"));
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
        // floating-card chrome via the shared elevated panel (no dark scrim).
        for source in [picker, dialogs] {
            assert!(source.contains("top(px(top_bar_h))"));
            assert!(source.contains("elevated_panel("));
        }
        assert!(settings_widgets.contains("pub(super) fn elevated_panel"));
        assert!(settings_widgets.contains("bg(p.bg_elevated)"));
        assert!(settings_widgets.contains("border_color(p.border_default)"));
        assert!(settings_widgets.contains("shadow_md()"));
        assert!(settings_widgets.contains("rounded(p.metric_rem(MetricsKey::RadiusLg))"));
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
    fn settings_surface_uses_tabby_navigation_and_core_backed_global_saves() {
        let app = include_str!("gpu_app.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let settings = include_str!("gpu_app/settings.rs");
        let settings_view = include_str!("gpu_app/settings_view.rs");
        let settings_widgets = include_str!("gpu_app/settings_widgets.rs");
        let about = include_str!("gpu_app/about.rs");
        let config = include_str!("settings_config/mod.rs");
        let zh = include_str!("../locales/zh-CN.yaml");
        let en = include_str!("../locales/en-US.yaml");

        // Settings shell modules and integration points.
        assert!(app.contains("mod settings;"));
        assert!(app.contains("mod settings_view;"));
        assert!(app.contains("mod settings_widgets;"));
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
        assert!(topbar.contains("tab-settings"));
        assert!(topbar.contains("close_settings"));

        // Tabby category order + icons. Application + Window are merged into
        // General and Color scheme moved into Appearance tabs; Vault / Shell /
        // SSH placeholder pages were removed.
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
            "About",
        ];
        let mut last = 0usize;
        for page in order {
            let needle = format!("SettingsPage::{page}");
            let idx = settings
                .find(&needle)
                .unwrap_or_else(|| panic!("missing nav category {needle}"));
            assert!(idx >= last, "navigation order broken at {needle}");
            last = idx;
        }
        for removed in ["Shell", "Ssh", "Vault", "Application", "ColorScheme", "Window"] {
            assert!(
                !settings.contains(&format!("SettingsPage::{removed}")),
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
            assert!(!settings.contains(removed), "removed nav title key still present: {removed}");
            assert!(!zh.contains(removed), "removed nav locale key still present (zh): {removed}");
            assert!(!en.contains(removed), "removed nav locale key still present (en): {removed}");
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
            assert!(!zh.contains(removed), "removed zh locale section still present: {removed}");
            assert!(!en.contains(removed), "removed en locale section still present: {removed}");
        }
        for removed in [
            "link_github:",
            "link_github_desc:",
            "link_issues:",
            "link_issues_desc:",
            "link_folder:",
            "link_folder_desc:",
        ] {
            assert!(!zh.contains(removed), "removed app-page locale key still present (zh): {removed}");
            assert!(!en.contains(removed), "removed app-page locale key still present (en): {removed}");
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
        assert!(include_str!("gpu_app/config_panels.rs").contains("deferred("));
        assert!(!app.contains("render_help_overlay"));

        // Shared Tabby widgets: FormRow grid, TabStrip tabs, anchored
        // SelectDropdown (attached to trigger bounds, never click coordinates).
        assert!(settings_widgets.contains("pub(super) struct FormRow"));
        assert!(settings_widgets.contains("pub(super) fn tab_strip"));
        assert!(settings_widgets.contains("pub(super) fn select_dropdown"));
        assert!(settings_widgets.contains("select_dropdown_panel"));
        assert!(settings_widgets.contains("on_children_prepainted"));
        assert!(settings_widgets.contains("CONTENT_MAX_WIDTH: f32 = 820.0"));
        let connections_ui = include_str!("gpu_app/connections_ui.rs");
        assert!(connections_ui.contains("CONTENT_MAX_WIDTH / 13.0"));
        assert!(connections_ui.contains("CONTENT_PADDING_X / 13.0"));
        assert!(!connections_ui.contains("CONTENT_MAX_W: f32"));
        assert!(settings_widgets.contains("CONTROL_WIDTH: f32 = 320.0"));
        assert!(settings_widgets.contains("WIDE_CONTROL_WIDTH: f32 = 400.0"));
        assert!(settings_widgets.contains("DROPDOWN_ROW_HEIGHT"));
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
        assert!(settings.contains("patch_mcp_settings"));
        assert!(settings.contains("patch_keymap_bindings"));
        assert!(settings.contains("patch_keymap_disabled_bindings"));
        assert!(settings.contains("disable_default_hotkey"));
        assert!(settings.contains("parse_mcp_form"));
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
            assert!(config.contains(field), "MCP field missing from settings_config: {field}");
        }
        assert!(settings_view.contains("settings.mcp.token_secret"));
        assert!(settings_view.contains("render_connections_page"));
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
        assert!(settings_view.contains("end_slot: Some(token_eye.into_any_element())"));
        assert!(settings_view.contains("masked_mcp_token(&form.token_secret)"));
        assert!(settings_view.contains("render_mcp_connections_overlay"));
        assert!(settings_view.contains("mcp_section_card"));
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

        // MCP page: 4-tab Tabby strip with inline field errors, aligned form
        // rows and right-aligned save; drafts survive tab switches.
        for needle in [
            "settings-mcp-tab-",
            "mcp_tab_strip",
            "mcp_form_row",
            "mcp_inline_errors",
            "settings-mcp-save",
            "this.set_mcp_tab(tab, window, cx)",
            "McpTab::ALL",
            "MCP_TAB_WIDTH",
            "MCP_ROW_HEIGHT",
        ] {
            assert!(settings_view.contains(needle), "MCP tabbed UI missing {needle}");
        }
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
        assert!(settings.contains("pub(super) enum McpTab"));
        assert!(settings.contains("pub mcp_tab: McpTab"));
        assert!(settings.contains("set_mcp_tab"));
        assert!(settings.contains("McpTab::for_issue_field"));
        assert!(config.contains("pub fn mcp_tab_for_issue_field"));
        assert!(config.contains("pub fn mcp_issue_field_for_pointer"));
        let zh_locale = include_str!("../locales/zh-CN.yaml");
        let en_locale = include_str!("../locales/en-US.yaml");
        for key in [
            "connect:",
            "saved_toast:",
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
            assert!(zh_locale.contains(label), "missing zh MCP tab label {label}");
        }
        for label in [
            "Basic",
            "Access control",
            "Session binding",
        ] {
            assert!(en_locale.contains(label), "missing en MCP tab label {label}");
        }
        for text in [
            include_str!("../locales/zh-CN.yaml"),
            include_str!("../locales/en-US.yaml"),
        ] {
            assert!(
                !text.contains("    section:\n      http:"),
                "removed mcp.section locale block still present"
            );
            assert!(
                !text.contains("    field:\n      transports:"),
                "removed mcp.field locale block still present"
            );
            assert!(!text.contains("    note: \""), "removed plugins.note locale line still present");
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
            assert!(!settings.contains(removed), "settings.rs references removed editor: {removed}");
            assert!(!settings_view.contains(removed), "settings_view.rs references removed editor: {removed}");
        }
    }

    #[test]
    fn regular_settings_controls_are_wired_and_inert_ones_removed() {
        let settings = include_str!("gpu_app/settings.rs");
        let view = include_str!("gpu_app/settings_view.rs");
        let config = include_str!("settings_config/mod.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        let about = include_str!("gpu_app/about.rs");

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
                "general/controls",
                &[
                    "\"settings-window-density\"",
                    "\"settings-window-restore-layout\"",
                    "SettingsField::UiFont",
                    "SettingsField::UiSize",
                    "set_density",
                    "patch_app_density",
                    "set_restore_layout",
                    "patch_workspace_restore_layout",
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
                    "SettingsField::FontFallback",
                    "SettingsField::LineHeight",
                    "set_font_ligatures",
                    "patch_font_mono",
                    "patch_font_mono_size",
                    "patch_font_cjk_fallback",
                    "patch_font_line_height",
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
                    "SettingsField::ColorSearch",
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
                    "SettingsDropdownKind::RightClick",
                    "set_terminal_right_click",
                    "set_terminal_scroll_on_input",
                    "set_terminal_scroll_on_output",
                    "set_terminal_paste_on_middle_click",
                    "set_terminal_copy_on_select",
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
                &["render_settings_config_sync", "settings.nav.config_sync"],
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
                let haystacks = [settings, view, config, topbar, about];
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
        assert!(view.contains("fills_height"));
        assert!(!view.contains("settings-config-defaults"));
        assert!(!view.contains("settings-config-show-defaults"));
        assert!(!view.contains("settings.config_file.description"));
        assert!(settings.contains("strip_yaml_comments"));
        assert!(!view.contains("settings-animations"));
        assert!(!view.contains("enable_animations"));
        assert!(!settings.contains("set_animations_enabled"));
        assert!(!settings.contains("reduce_motion"));
        assert!(!include_str!("gpu_app.rs").contains("reduce_motion"));
        // Config sync keeps only its info card; folder opening lives in the
        // About & Help page and the config-file page.
        assert!(!view.contains("settings-config-sync-folder"));
        assert!(!view.contains("settings-link-folder"));
        assert!(about.contains("settings-about-config-folder"));
        // Binding-table dropdown overlay is anchored/deferred at window root.
        assert!(include_str!("gpu_app/config_panels.rs").contains("deferred("));
        assert!(include_str!("gpu_app/config_panels.rs").contains("anchored()"));
        assert!(!include_str!("gpu_app/topbar.rs").contains("open-help"));
    }

    #[test]
    fn shell_integration_and_terminal_appearance_controls_are_wired() {
        let app = include_str!("gpu_app.rs");
        let view = include_str!("gpu_app/settings_view.rs");
        let settings = include_str!("gpu_app/settings.rs");
        let config = include_str!("settings_config/mod.rs");
        let shell = include_str!("shell_integration.rs");
        let terminal = include_str!("terminal_element.rs");
        let layout = include_str!("terminal_layout.rs");
        let protocol = include_str!("../../../crates/protocol/src/lib.rs");
        let core_rpc = include_str!("../../../apps/core/src/rpc.rs");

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
            let found = [view, settings].iter().any(|source| source.contains(needle));
            assert!(found, "appearance control/wiring missing: {needle}");
        }
        assert!(!view.contains("segmented_control(\n            p,\n            \"settings-appearance-cursor-shape\""));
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
            r"Software\Classes\Directory\Background\shell\Dotterm",
            r"Software\Classes\Directory\shell\Dotterm",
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

        let zh = include_str!("../locales/zh-CN.yaml");
        let en = include_str!("../locales/en-US.yaml");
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
    fn connections_ui_overlays_keep_dialogs_visible_under_dropdowns() {
        let ui = include_str!("gpu_app/connections_ui.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let settings_view = include_str!("gpu_app/settings_view.rs");

        let start = ui
            .find("pub(super) fn render_connections_ui_overlays(")
            .expect("connections overlay entry point");
        let end = ui[start..]
            .find("\n    fn render_ui_new_menu_layer(")
            .map(|offset| start + offset)
            .expect("overlay function end");
        let body = &ui[start..end];

        // The overlay entry returns stacked layers instead of one exclusive
        // Option: a dropdown is painted above the modal/picker/menu underneath
        // so opening a select inside a dialog never hides the dialog.
        assert!(body.contains("-> Vec<AnyElement>"));
        assert!(!body.contains("return Some(self.render_ui_dropdown_layer"));
        for needle in [
            "layers.push(self.render_ui_group_modal_layer(",
            "layers.push(self.render_ui_edit_modal_layer(",
            "layers.push(self.render_ui_delete_group_layer(",
            "layers.push(self.render_ui_delete_profile_layer(",
            "layers.push(self.render_ui_picker_layer_real(",
            "layers.push(self.render_ui_new_menu_layer(",
            "layers.push(self.render_ui_dropdown_layer(",
        ] {
            assert!(body.contains(needle), "overlay layer missing: {needle}");
        }
        let modal_at = body.find("render_ui_edit_modal_layer").unwrap();
        let group_at = body.find("render_ui_group_modal_layer").unwrap();
        let picker_at = body.find("render_ui_picker_layer_real").unwrap();
        let dropdown_at = body.find("render_ui_dropdown_layer").unwrap();
        assert!(modal_at < dropdown_at, "dropdown must paint above edit modal");
        assert!(group_at < dropdown_at, "dropdown must paint above group modal");
        assert!(picker_at < dropdown_at, "dropdown must paint above picker");
        // Both modal layers stay rendered while a dropdown is open.
        assert!(body.contains("if let Some(modal) = self.connections_ui.modal.clone()"));
        assert!(body.contains("if let Some(group) = self.connections_ui.group_modal.clone()"));
        assert!(body.contains("if self.connections_ui.dropdown.is_some()"));

        // Root composes all connection-UI layers as root children in order.
        assert!(main_panel.contains(".children(connections_ui_overlays)"));
        assert!(main_panel.contains("let connections_ui_overlays = self.render_connections_ui_overlays(window, cx);"));
        // Settings anchored dropdown is a separate root overlay after the
        // settings page, never replacing the page.
        assert!(settings_view.contains("pub(super) fn render_settings_overlay"));
        assert!(settings_view.contains("select_dropdown_panel("));
        assert!(main_panel.contains(".children(settings_overlay)"));

        // Dropdown triggers record prepaint bounds and panels have an
        // explicit elevated surface (never click-coordinate menus).
        let widgets = include_str!("gpu_app/settings_widgets.rs");
        assert!(widgets.contains("on_children_prepainted"));
        assert!(widgets.contains("pub(super) fn dropdown_panel"));
        assert!(widgets.contains("pub(super) fn anchored_select"));
        assert!(!ui.contains("dd.x"));
        assert!(!ui.contains("dd.y"));
    }

    #[test]
    fn gui_controls_use_shared_widgets_without_duplicate_definitions() {
        let widgets = include_str!("gpu_app/settings_widgets.rs");
        let conn = include_str!("gpu_app/connections_ui.rs");
        let dialogs = include_str!("gpu_app/connection_dialogs.rs");
        let picker = include_str!("gpu_app/picker.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let settings_view = include_str!("gpu_app/settings_view.rs");
        let bottom = include_str!("gpu_app/bottom.rs");

        for needle in [
            "pub(super) struct FormRow",
            "pub(super) struct TabStripItem",
            "pub(super) fn tab_strip",
            "pub(super) fn input_box_styled",
            "pub(super) fn textarea_box",
            "pub(super) fn readonly_field",
            "pub(super) fn toggle_switch",
            "pub(super) fn checkbox",
            "pub(super) fn segmented_control",
            "pub(super) fn button(",
            "pub(super) fn primary_button",
            "pub(super) fn secondary_button",
            "pub(super) fn danger_button",
            "pub(super) fn icon_button",
            "pub(super) struct DropdownItem",
            "pub(super) fn dropdown_panel",
            "pub(super) fn anchored_select",
            "pub(super) fn badge(",
            "pub(super) fn key_badge",
            "pub(super) fn elevated_panel",
            "pub(super) fn overlay_backdrop",
        ] {
            assert!(widgets.contains(needle), "shared widget missing: {needle}");
        }
        // Multi-line inputs must stretch the inner textarea across the framed
        // box; a column wrapper with items_start otherwise collapses its width
        // and clicks fall through without focusing the field.
        assert!(
            widgets.contains("pub(super) fn textarea_box")
                && widgets.contains(
                    "let content = div()
        .flex()
        .flex_1()
        .w_full()"
                ),
            "textarea_box must give its inner textarea full width"
        );

        // connections_ui must reuse the shared base widgets instead of
        // re-implementing its own button/input/toggle/select/row clones.
        for duplicate in [
            "fn static_input(",
            "fn select_box(",
            "fn toggle_switch_action(",
            "fn toggle_switch_ui(",
            "fn primary_button(",
            "fn danger_button(",
            "fn secondary_button(",
            "fn badge_element(",
            "fn form_row(",
            "fn required_checkbox(",
            "fn anchored_select_control(",
            "fn anchored_input_control(",
            "fn clickable_anchored(",
            "fn anchor_wrap(",
            "fn compact_select_control(",
            "struct DropOption",
        ] {
            assert!(
                !conn.contains(duplicate),
                "duplicate local control definition left in connections_ui: {duplicate}"
            );
        }
        for needle in [
            "super::settings_widgets",
            "input_box_styled(",
            "toggle_switch(",
            "FormRow::new(",
            "tab_strip(",
            "anchored_select(",
            "dropdown_panel(",
            "icon_button(",
            "button(",
            "primary_button(",
            "secondary_button(",
            "danger_button(",
            "badge(",
            "key_badge(",
            "elevated_panel(",
            "overlay_backdrop(",
        ] {
            assert!(conn.contains(needle), "connections_ui missing shared widget {needle}");
        }

        for (name, source, needles) in [
            (
                "connection_dialogs",
                dialogs,
                &[
                    "super::settings_widgets",
                    "checkbox(",
                    "input_box_styled(",
                    "key_badge(",
                    "primary_button(",
                    "secondary_button(",
                    "elevated_panel(",
                ] as &[&str],
            ),
            (
                "picker",
                picker,
                &["input_box_styled(", "key_badge(", "elevated_panel("],
            ),
            ("topbar", topbar, &["icon_button(", "IconButtonOptions"]),
            (
                "main_panel",
                main_panel,
                &["icon_button(", "input_box_styled(", "button(", "ButtonOptions"],
            ),
            (
                "bottom",
                bottom,
                &[
                    "elevated_panel(",
                    "input_box_styled(",
                    "textarea_box(",
                    "primary_button(",
                    "secondary_button(",
                ],
            ),
            (
                "settings_view",
                settings_view,
                &[
                    "FormRow::new",
                    "tab_strip(",
                    "select_dropdown(",
                    "icon_button(", 
                    "input_box_styled(",
                    "text_input_control(",
                ],
            ),
        ] {
            for needle in needles {
                assert!(
                    source.contains(needle),
                    "{name} missing shared widget usage: {needle}"
                );
            }
        }
        // No duplicated select-with-error wrapper or hand-rolled MCP row/tab
        // markup remains in settings_view.
        assert!(!settings_view.contains("select_with_error"));
        assert!(settings_view.contains("mcp_tab_strip"));
        assert!(settings_view.contains("mcp_form_row"));
        // Local topbar button factories are gone.
        assert!(!topbar.contains("fn action_button("));
        assert!(!topbar.contains("fn tab_action_button("));
        assert!(!topbar.contains("fn window_control_button("));
        // Picker/dialog inputs no longer reach into raw input widgets directly.
        assert!(!picker.contains("input_widget("));
        assert!(!dialogs.contains("input_widget("));
    }

    #[test]
    fn gui_corner_radius_uses_unified_tokens() {
        let util = include_str!("gpu_app/util.rs");
        assert!(util.contains("pub(super) const RADIUS_SM: f32 = 6.0;"));
        assert!(util.contains("pub(super) const RADIUS_MD: f32 = 8.0;"));
        assert!(util.contains("pub(super) const RADIUS_LG: f32 = 12.0;"));
        let widgets = include_str!("gpu_app/settings_widgets.rs");
        assert!(widgets.contains("pub(super) fn elevated_panel(p: &Palette)"));
        assert!(!widgets.contains("pub radius: f32"));
        let sources = [
            util,
            widgets,
            include_str!("gpu_app/bottom.rs"),
            include_str!("gpu_app/config_panels.rs"),
            include_str!("gpu_app/connections.rs"),
            include_str!("gpu_app/connections_ui.rs"),
            include_str!("gpu_app/connection_dialogs.rs"),
            include_str!("gpu_app/about.rs"),
            include_str!("gpu_app/main_panel.rs"),
            include_str!("gpu_app/picker.rs"),
            include_str!("gpu_app/plugin_actions.rs"),
            include_str!("gpu_app/profile_icons.rs"),
            include_str!("gpu_app/settings_view.rs"),
            include_str!("gpu_app/term_menu.rs"),
            include_str!("gpu_app/topbar.rs"),
        ];
        for source in sources {
            for marker in [".rounded(px(", ".rounded(gpui::rems("] {
                let mut rest = source;
                while let Some(pos) = rest.find(marker) {
                    let after = &rest[pos + marker.len()..];
                    assert!(
                        !after.chars().next().is_some_and(|c| c.is_ascii_digit()),
                        "hard-coded corner radius literal found after {marker}"
                    );
                    rest = after;
                }
            }
            for forbidden in [".rounded_md()", ".rounded_sm()", ".rounded_lg()", "pub radius: f32"] {
                assert!(!source.contains(forbidden), "non-token radius usage: {forbidden}");
            }
        }
        for source in [
            widgets,
            include_str!("gpu_app/picker.rs"),
            include_str!("gpu_app/connection_dialogs.rs"),
            include_str!("gpu_app/topbar.rs"),
            include_str!("gpu_app/bottom.rs"),
            include_str!("gpu_app/connections_ui.rs"),
        ] {
            assert!(source.contains("elevated_panel("));
            assert!(!source.contains("elevated_panel(&p,"));
            assert!(!source.contains("elevated_panel(p,"));
        }
    }

    #[test]
    fn config_panels_use_dropdowns_switches_default_highlights_and_scope_bindings() {
        let panels = include_str!("gpu_app/config_panels.rs");
        let settings_view = include_str!("gpu_app/settings_view.rs");
        let about = include_str!("gpu_app/about.rs");
        let config = include_str!("settings_config/mod.rs");
        let defaults = include_str!("highlight_defaults.rs");
        let workspace = include_str!("workspace_config.rs");
        let profile = include_str!("../../../crates/profile/src/model.rs");
        let mcp_server = include_str!("../../../crates/mcp-server/src/server.rs");

        // Logging: format/timezone/schedule are anchored dropdowns, path uses
        // the native folder picker (read-only field), and session/group
        // defaults are switches.
        assert!(panels.contains("PanelDropdown::LogFormat"));
        assert!(panels.contains("PanelDropdown::LogTimezone"));
        assert!(panels.contains("PanelDropdown::LogSchedule"));
        assert!(!panels.contains("log-sess-sched\",\n                            &[\"hourly\""));
        assert!(about.contains("PanelDropdown::LogLevel"));
        assert!(!about.contains("segmented_control("));
        // All four session binding/permission pages share one card-style list.
        assert!(panels.contains("panel_binding_list("));
        assert!(settings_view.contains("panel_binding_list("));
        assert!(!panels.contains("panel_table_group_row"));
        assert!(!panels.contains("panel_table_child_row"));
        // Binding cards have stable row ids (immediate hover repaint) and
        // collapsible profile groups.
        assert!(panels.contains("binding-group-row-"));
        assert!(panels.contains("binding-group-toggle-"));
        assert!(panels.contains("binding-child-"));
        assert!(panels.contains("binding_collapsed"));
        assert!(panels.contains("\"chevron-right\""));
        // Highlight group rows no longer duplicate the global/binding off
        // controls with a per-group switch; every group uses the same marker.
        assert!(!panels.contains("toggle_highlight_group_enabled"));
        assert!(!panels.contains("hl-group-enabled-"));
        // Quick-command default group uses an explicit badge + star action
        // instead of raw "★" / checkmark iconography.
        assert!(panels.contains("settings.quick_commands.default_badge"));
        assert!(panels.contains("\"star-fill\""));
        assert!(panels.contains("\"star\""));
        assert!(!panels.contains("SharedString::from(\"★\")"));
        assert!(!panels.contains("SharedString::from(format!(\"cmd-group-default-{idx}\")),\n                                \"check\""));
        // Row action hit areas are 30px with 15px icons and accessible ids.
        assert!(panels.contains("icon(icon_name, 15.0, p.text_secondary)"));
        // Quick-command rows show name + command on one line.
        assert!(panels.contains("cmd-edit-"));
        assert!(!panels.contains(".flex_col()\n                                    .flex_1\n                                    .min_w(rp(0.))\n                                    .gap(gpui::rems(1.0 / 13.0))"));
        assert!(panels.contains("choose_logging_dir"));
        assert!(!panels.contains("reset_logging_dir"));
        assert!(!panels.contains("log-sess-dir-reset"));
        assert!(panels.contains("prompt_for_paths"));
        assert!(panels.contains("directories: true"));
        assert!(panels.contains("readonly_field("));
        assert!(panels.contains("set_logging_group_default"));
        assert!(panels.contains("set_logging_profile_default"));
        assert!(panels.contains("log-group-enabled-"));
        assert!(panels.contains("log-profile-enabled-"));
        assert!(!panels.contains("PanelDropdown::LogGroup"));
        assert!(!panels.contains("PanelDropdown::LogProfile"));

        // Highlights: common rules live directly in the default group; no
        // separate "built-in" templates layer or user-facing ID fields.
        assert!(defaults.contains("pub fn default_highlight_rules"));
        assert!(defaults.contains("\"timestamp\""));
        assert!(defaults.contains("\"ipv4\""));
        assert!(defaults.contains("\"mac\""));
        assert!(defaults.contains("\"info\""));
        assert!(defaults.contains("\"error\""));
        assert!(workspace.contains("highlights: default_highlight_rules()"));
        assert!(workspace.contains("None => default_highlight_rules()"));
        assert!(!panels.contains("builtin_templates"));
        assert!(!panels.contains("highlight_templates"));
        assert!(!panels.contains("add_highlight_template"));
        assert!(panels.contains("settings.common.highlight_off"));
        assert!(config.contains("pub fn unique_id_from_name"));
        for removed in ["hl-d-id", "hl-g-id", "cmd-d-id", "cmd-g-id"] {
            assert!(!panels.contains(removed), "user-facing id field still present: {removed}");
        }

        // Quick commands: name + command only; the same shared dialog window
        // is reused by the bottom command dock and Settings -> Quick commands.
        let bottom_source = include_str!("gpu_app/bottom.rs");
        assert!(bottom_source.contains("settings.quick_commands.field.name"));
        assert!(bottom_source.contains("settings.quick_commands.field.command"));
        assert!(panels.contains("open_settings_quick_command_dialog"));
        assert!(!panels.contains("CmdDialog"));
        assert!(!panels.contains("settings.quick_commands.field.id"));
        assert!(panels.contains("PanelDropdown::CmdGroup"));
        assert!(panels.contains("PanelDropdown::CmdSession"));

        // MCP: session access has per-group and per-session switches enforced
        // by the server; tool permissions stay separate.
        assert!(settings_view.contains("set_mcp_session_group"));
        assert!(settings_view.contains("set_mcp_session_profile"));
        assert!(settings_view.contains("settings-mcp-session-profile-"));
        assert!(config.contains("session_profiles"));
        assert!(config.contains("session_access.profiles"));
        assert!(profile.contains("pub fn allows_session("));
        assert!(mcp_server.contains("allows_session(&info.profile_id"));
        assert!(mcp_server.contains("allows_session(&params.profile_id"));
    }
}
