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
        // Sidebar stays removed; the built-in YAML editor is now an
        // independent in-process GPUI window (not embedded in the main panel).
        let editor_window = include_str!("gpu_app/editor_window.rs");
        let editor_view = include_str!("gpu_app/editor_view.rs");
        let editor_support = include_str!("editor_support.rs");
        assert!(!app.contains("mod sidebar"));
        assert!(app.contains("mod editor_window;"));
        assert!(app.contains("mod editor_view;"));
        assert!(app.contains("editor_windows"));
        assert!(app.contains("open_editor_window"));
        assert!(app.contains("open_window"));
        assert!(app.contains("on_window_should_close"));
        assert!(app.contains("allow_main_close"));
        assert!(app.contains("push_editor_appearance"));
        assert!(app.contains("configure_editor_languages"));
        assert!(editor_window.contains("EditorState"));
        assert!(editor_view.contains("BaseEditor::new"));
        assert!(editor_support.contains("ProfileHighlighter"));
        assert!(include_str!("lib.rs").contains("pub mod editor_support;"));
        assert!(!app.contains("show_editor"));
        assert!(!app.contains("sidebar_menu"));
        assert!(!main_panel.contains("render_sidebar"));
        assert!(!main_panel.contains("render_editor"));
        assert!(!main_panel.contains("render_sidebar_menu"));
        // Top bar: tabs + new default terminal + selector + bottom toggle +
        // gear (user global.yaml in the built-in editor window) + window controls.
        let topbar = include_str!("gpu_app/topbar.rs");
        for id in [
            "new-default-tab",
            "open-profile-picker",
            "open-global",
            "toggle-bottom-bar",
        ] {
            assert!(topbar.contains(id), "missing top-bar action: {id}");
        }
        assert!(!topbar.contains("toggle-sidebar"));
        assert!(!topbar.contains("editor-tab"));
        assert!(topbar.contains("browsers"));
        assert!(topbar.contains("open_default_terminal"));
        assert!(topbar.contains("open_global_in_editor"));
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
        // templates), single click connects, has open-folder footer and a
        // right-click menu for built-in editing / optional external editing /
        // default terminal (de-duplicated: built-in first, external only when
        // configured).
        let picker = include_str!("gpu_app/picker.rs");
        assert!(app.contains("picker.placeholder"));
        assert!(!picker.contains("Built-in"));
        assert!(!picker.contains("connection_templates_localized"));
        assert!(!picker.contains("new-connection-"));
        assert!(picker.contains("picker-open-folder"));
        assert!(picker.contains("picker.open_folder"));
        assert!(picker.contains("picker-menu-edit"));
        assert!(picker.contains("picker-menu-edit-external"));
        assert!(picker.contains("picker-menu-set-default"));
        assert!(picker.contains("open_profile_in_editor"));
        assert!(picker.contains("open_profile_in_external_editor"));
        assert!(picker.contains("external_editor_configured"));
        let builtin_menu = picker.find("picker-menu-edit").unwrap();
        let external_menu = picker.find("picker-menu-edit-external").unwrap();
        let default_menu = picker.find("picker-menu-set-default").unwrap();
        assert!(builtin_menu < external_menu && external_menu < default_menu);
        assert!(picker.contains("open_profiles_folder"));
        assert!(picker.contains("BACKSPACE"));
        assert!(picker.contains("ENTER →"));
        assert!(picker.contains("picker.clear_recent"));
        // External editor + folder helpers are wired through a pure module.
        assert!(include_str!("lib.rs").contains("pub mod external_open;"));
        assert!(include_str!("external_open.rs").contains("DOTTERM_EDITOR"));
        assert!(include_str!("external_open.rs").contains("external_editor_configured"));
        assert!(include_str!("workspace_config.rs").contains("pub editor: Option<String>"));
        // Built-in editor window: independent IPC client, Core read/save/
        // validate/watch, events, dirty-close modal and file switcher.
        let editor_window = include_str!("gpu_app/editor_window.rs");
        for needle in [
            "EditorWindow",
            "IpcClient::new(None)",
            "profile_read",
            "profile_save",
            "profile_validate",
            "profile_watch",
            "ProfileChanged",
            "ProfileDiagnostics",
            "on_window_should_close",
            "ConfirmRequest",
            "write_new_profile_file",
            "list_profile_file_ids",
            "three_way_merge",
            "secret_refs",
            "format_document",
            "clear_secret_ref",
        ] {
            assert!(editor_window.contains(needle), "editor window missing {needle}");
        }
        let editor_view = include_str!("gpu_app/editor_view.rs");
        for id in [
            "editor-file-name",
            "editor-file-option-",
            "editor-file-format",
            "editor-file-external",
            "editor-save",
            "editor-save-connect",
            "editor-toggle-outline",
            "editor-toggle-problems",
            "editor-outline",
            "editor-problems-list",
            "editor-readonly-banner",
            "editor-confirm-card",
            "editor-confirm-cancel",
            "editor-confirm-discard",
            "editor-confirm-save",
            "conflict-reload",
            "conflict-merge",
            "conflict-overwrite",
            "notice-toast",
        ] {
            assert!(editor_view.contains(id), "editor view missing {id}");
        }
        // Visible UI text must not bake shortcut strings; shortcuts live in
        // tooltips (`editor.save_tooltip` / `editor.format_tooltip`).
        assert!(!editor_view.contains("Ctrl+"));
        assert!(!editor_window.contains("Ctrl+"));
        assert!(editor_window.contains("editor.save_tooltip") || editor_view.contains("editor.save_tooltip"));
        assert!(editor_view.contains("editor.format_tooltip"));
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
        let bottom = include_str!("gpu_app/bottom.rs");
        let main_panel = include_str!("gpu_app/main_panel.rs");
        let picker = include_str!("gpu_app/picker.rs");
        let editor_view = include_str!("gpu_app/editor_view.rs");
        let editor_window = include_str!("gpu_app/editor_window.rs");
        let profile_parse = include_str!("profile_parse.rs");
        let editor_logic = include_str!("editor_logic.rs");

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
            for source in [app, topbar, bottom, main_panel, picker, editor_view, editor_window] {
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
        // Frameless Tabby title bar + searchable Profile selector dropdown.
        assert!(app.contains("appears_transparent"));
        // UI copy now comes from embedded locale resources (docs/16-i18n.md).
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
        assert!(!editor_logic.to_lowercase().contains("toml"));
        assert!(!editor_view.to_lowercase().contains("toml"));
        assert!(!editor_window.to_lowercase().contains("toml"));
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
        assert!(bottom.contains("max_w(px(340.))"));
        assert!(bottom.contains("h(px(34.))"));
        assert!(bottom.contains(".truncate()"));
        assert!(bottom.contains("tip(toast, text"));
        assert!(bottom.contains("notice-close"));
        assert!(bottom.contains("clear_notice"));
        assert!(!bottom.contains("max_w(px(560.))"));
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
}
