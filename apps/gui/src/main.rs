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
        // docs/03 §8: top row quick commands, below a full-width command input block.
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
        assert!(app.contains("builtin_quick_commands"));
        // Sidebar supports drag-resize 180–480 and can be hidden from top bar.
        let sidebar = include_str!("gpu_app/sidebar.rs");
        assert!(sidebar.contains("sidebar-resizer"));
        assert!(sidebar.contains("set_sidebar_width"));
        // Top bar keeps only tabs + connection selector/config/sidebar/bottom.
        let topbar = include_str!("gpu_app/topbar.rs");
        for id in [
            "new-default-tab",
            "open-profile-picker",
            "open-global",
            "toggle-sidebar",
            "toggle-bottom-bar",
        ] {
            assert!(topbar.contains(id), "missing top-bar action: {id}");
        }
        assert!(topbar.contains("browsers"));
        assert!(topbar.contains("open_default_terminal"));
        assert!(!topbar.contains("open-picker"));
        assert!(!topbar.contains("theme-toggle"));
        assert!(!topbar.contains("new-local-tab"));
        assert!(!topbar.contains("⌕"));
        // Frameless Tabby titlebar: OS drag area + custom caption buttons.
        assert!(topbar.contains("window_control_area"));
        assert!(topbar.contains("titlebar-drag"));
        assert!(topbar.contains("WindowControlArea::Close"));
    }

    #[cfg(feature = "gpu")]
    #[test]
    fn gpu_app_encodes_ctrl_c_and_uses_builtin_theme() {
        let app = dotterm_gui::gpu_app::GuiApp::new();
        assert_eq!(app.ctrl_c_bytes(), vec![0x03]);
        assert_eq!(app.ipc().protocol_version, dotterm_protocol::PROTOCOL_VERSION);
    }

    #[test]
    fn gui_chrome_is_de_noised_and_yaml_only() {
        let app = include_str!("gpu_app.rs");
        let topbar = include_str!("gpu_app/topbar.rs");
        let sidebar = include_str!("gpu_app/sidebar.rs");
        let bottom = include_str!("gpu_app/bottom.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let editor_view = include_str!("gpu_app/editor_view.rs");
        let editor_logic = include_str!("editor_logic.rs");
        let profile_parse = include_str!("profile_parse.rs");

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
            for source in [app, topbar, sidebar, bottom, main_panel, editor_view] {
                assert!(!source.contains(forbidden), "forbidden UI copy: {forbidden}");
            }
        }
        // No permanent shortcut strings in chrome (tooltips/menus keep them).
        assert!(!bottom.contains("Ctrl+Shift+P 选择"));
        assert!(!topbar.contains("Ctrl+Shift+P") || topbar.contains("tooltip") || topbar.contains("icon_button"));
        // Sidebar rows no longer render the type badge / status dot/status line,
        // and the search box + old controls are gone.
        assert!(!sidebar.contains("row.badge.clone(), p.bg_elevated"));
        assert!(!sidebar.contains("status_text"));
        assert!(!sidebar.contains("status_dot"));
        assert!(!sidebar.contains("status_label"));
        assert!(!sidebar.contains("搜索"));
        assert!(!sidebar.contains("sidebar-expand"));
        // Tabs no longer render a numeric index / count prefix.
        assert!(!topbar.contains("number.to_string"));
        assert!(!topbar.contains("idx + 1"));
        // Empty state is short: no TOML option and no quick-connect profile grid.
        assert!(!main_panel.contains("first-toml"));
        assert!(!main_panel.contains("quick-connect"));
        assert!(!main_panel.contains("Ctrl+N"));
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
        // Flat docked tmux-style bottom bar: no floating card/rounded corners,
        // monospace bracketed quick commands and flat prompt input.
        assert!(bottom.contains("bottom-shell"));
        assert!(bottom.contains("border_t_1"));
        assert!(!bottom.contains("rounded(px(12.))"));
        assert!(!bottom.contains("BOTTOM_CARD_SIDE_MARGIN"));
        assert!(bottom.contains("[+]"));
        // Input has no prompt glyph; focused Textarea renders a blinking caret.
        assert!(!bottom.contains("❯"));
        assert!(app.contains("bottom.placeholder"));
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
        // Frameless Tabby title bar + searchable connection selector dropdown.
        assert!(app.contains("appears_transparent"));
        let picker = include_str!("gpu_app/picker.rs");
        // UI copy now comes from embedded locale resources (docs/16-i18n.md).
        assert!(app.contains("picker.placeholder"));
        assert!(picker.contains("BACKSPACE"));
        assert!(picker.contains("ENTER →"));
        assert!(picker.contains("picker.clear_recent"));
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
        // GUI editor / metadata parsing only speak YAML.
        assert!(!editor_view.to_lowercase().contains("toml"));
        assert!(!editor_logic.to_lowercase().contains("toml"));
        assert!(!profile_parse.to_lowercase().contains("toml"));
        // Editor chrome is simplified: text toggles + Save buttons only.
        assert!(!editor_view.contains("editor-validate"));
        assert!(!editor_view.contains("editor-format"));
        assert!(!editor_view.contains("editor-reload"));
        assert!(!editor_view.contains("editor-summary-state"));
        assert!(editor_view.contains("editor-toggle-outline"));
        assert!(editor_view.contains("editor-toggle-problems"));
        // Icons are crisp inline SVGs, not emoji/unicode glyphs.
        let icons = include_str!("gpu_app/icons.rs");
        assert!(icons.contains("<svg"));
        assert!(!sidebar.contains("type_glyph"));
        // Colored shell badges + multi-size editor + in-box command hints.
        let profile_icons = include_str!("gpu_app/profile_icons.rs");
        assert!(profile_icons.contains("ShellIconKind"));
        assert!(sidebar.contains("profile_icons"));
        assert!(editor_view.contains("text_size(px(14.5))"));
        assert!(editor_view.contains("w(px(252.))"));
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
    }

    #[test]
    fn picker_enter_has_single_handler_and_layout_save_is_timer_armed() {
        let app = include_str!("gpu_app.rs");
        // Enter in the connection picker must only be handled by the global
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
    }
}
