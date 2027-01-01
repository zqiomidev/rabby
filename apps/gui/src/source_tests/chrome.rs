//! Source assertion tests: chrome.

use super::*;

#[test]
fn bottom_command_bar_is_vertical_with_full_width_input_block() {
    // Bottom command bar: top row quick commands, below a full-width input block.
    let app = source("gpu_app");
    let main_panel = source("gpu_app/main_panel.rs");
    let bottom = source("gpu_app/bottom.rs");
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
    let topbar = source("gpu_app/topbar.rs");
    for id in ["new-default-tab", "open-profile-picker", "open-global"] {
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
    let picker = source("gpu_app/picker.rs");
    assert!(app.contains("picker.placeholder"));
    assert!(!picker.contains("Built-in"));
    assert!(!picker.contains("connection_templates_localized"));
    assert!(!picker.contains("new-connection-"));
    assert!(!picker.contains("picker-open-folder"));
    assert!(!picker.contains("picker.open_folder"));
    assert!(!picker.contains("picker-menu"));
    assert!(!picker.contains("render_picker_menu"));
    assert!(!picker.contains("open_profile_in_editor"));
    assert!(!picker.contains("MouseButton::Right"));
    assert!(!picker.contains("open_profiles_folder"));
    assert!(picker.contains("BACKSPACE"));
    assert!(picker.contains("ENTER →"));
    assert!(picker.contains("picker.clear_recent"));
    assert!(picker.contains("picker-manage-config") && picker.contains("picker.manage_config"));
    // External editor + folder helpers are wired through a pure module.
    assert!(source("lib.rs").contains("pub mod external_open;"));
    assert!(!source("external_open.rs").contains("RABBY_EDITOR"));
    assert!(source("external_open.rs").contains("open_folder"));
    assert!(!source("workspace_config.rs").contains("pub editor: Option<String>"));
}

#[test]
fn focus_terminal_falls_back_to_root_for_pending_placeholder_tabs() {
    let app = source("gpu_app");
    let block = app
        .split("fn focus_terminal(")
        .nth(1)
        .and_then(|rest| rest.split("fn focus_root(").next())
        .expect("focus_terminal block present");
    // Placeholder tabs (connecting / failed) render a card without
    // `terminal_focus`; focusing the absent handle would drop all global
    // shortcuts, so only mounted sessions focus the terminal container.
    assert!(block.contains("pending_open"));
    assert!(block.contains("terminal_mounted"));
    assert!(block.contains("self.terminal_focus.as_ref()"));
    assert!(block.contains("self.root_focus.as_ref()"));
    assert!(
        block.find("self.root_focus.as_ref()").unwrap() > block.find("terminal_mounted").unwrap(),
        "root focus must be the fallback when the terminal surface is not mounted"
    );
    let main_panel = source("gpu_app/main_panel.rs");
    let reconnect = source("gpu_app/controller/reconnect.rs");
    // Unified connection surface: pending/failed/reconnecting sessions render
    // through the same terminal-area stream, not a separate centered card.
    assert!(!main_panel.contains("fn render_pending_session("));
    assert!(main_panel.contains("render_connect_stream"));
    assert!(reconnect.contains("connect-stream-screen"));
    assert!(reconnect.contains("record_connect_progress"));
}

#[test]
fn tab_overflow_popup_uses_root_overlay_and_terminal_padding_is_centered() {
    let topbar = source("gpu_app/topbar.rs");
    let main_panel = source("gpu_app/main_panel.rs");
    let app = source("gpu_app");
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
fn gui_chrome_is_de_noised_and_yaml_only() {
    let app = source("gpu_app");
    let app_root = source("gpu_app.rs");
    let topbar = source("gpu_app/topbar.rs");
    let bottom = source("gpu_app/bottom.rs");
    let main_panel = source("gpu_app/main_panel.rs");
    let picker = source("gpu_app/picker.rs");
    let profile_parse = source("profile_parse.rs");
    let profile_templates = source("profile_templates.rs");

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
        for source in [app_root, topbar, bottom, main_panel, picker] {
            assert!(
                !source.contains(forbidden),
                "forbidden UI copy: {forbidden}"
            );
        }
    }
    // No permanent shortcut strings in chrome (tooltips/menus keep them).
    assert!(!bottom.contains("Ctrl+Shift+P 选择"));
    assert!(
        !topbar.contains("Ctrl+Shift+P")
            || topbar.contains("tooltip")
            || topbar.contains("icon_button")
    );
    // Tabs show a 1-based ordinal and no shell/profile icons.
    assert!(topbar.contains("tab_number"));
    assert!(topbar.contains("idx + 1"));
    assert!(!topbar.contains("shell_badge("));
    assert!(!topbar.contains("show_tab_icons"));
    // Empty state is short: no TOML option and no quick-connect profile grid.
    assert!(!main_panel.contains("first-toml"));
    assert!(!main_panel.contains("quick-connect"));
    assert!(!main_panel.contains("Ctrl+N"));
    assert!(main_panel.contains("open_profiles_folder"));
    assert!(!main_panel.contains("open_new_profile_editor"));
    // tmux-style segmented status bar lives at the bottom of the main column
    // (below the docked command bar) and stays visible when the dock hides;
    // it owns session identity, traffic and the reconnect/record actions.
    let status_bar = source("gpu_app/status_bar.rs");
    let term_menu = source("gpu_app/term_menu.rs");
    assert!(!app.contains("recompute_status_bar"));
    assert!(!app.contains("mod session_toolbar"));
    assert!(main_panel.contains("render_status_bar"));
    assert!(!main_panel.contains("render_session_toolbar"));
    assert!(status_bar.contains("render_status_bar"));
    assert!(status_bar.contains("status-stats"));
    assert!(status_bar.contains("common.connected"));
    assert!(status_bar.contains("common.reconnecting"));
    assert!(status_bar.contains("session-status-bar"));
    assert!(status_bar.contains("status-reconnect"));
    assert!(status_bar.contains("status-recording"));
    assert!(status_bar.contains("on_click"));
    assert!(status_bar.contains("statusbar.reconnect"));
    assert!(status_bar.contains("statusbar.reconnect_tip_busy"));
    assert!(status_bar.contains("reconnect_button_enabled"));
    assert!(status_bar.contains("statusbar.recording_pause_tip"));
    assert!(status_bar.contains("statusbar.recording_pause"));
    // Initial connect failure is retained as a real Failed session and enters
    // the same reconnect flow; password prompt retries via session.reconnect.
    let reconnect = source("gpu_app/controller/reconnect.rs");
    let ipc_events = source("gpu_app/controller/ipc_events.rs");
    let dialogs = source("gpu_app/connection_dialogs.rs");
    let profiles = source("gpu_app/controller/profiles.rs");
    assert!(reconnect.contains("adopt_retained_failed_session"));
    assert!(reconnect.contains("handle_reconnect_progress_for_password"));
    assert!(reconnect.contains("connect_stream.press_any_key"));
    assert!(reconnect.contains("record_connect_state_change"));
    assert!(profiles.contains("record_connect_progress"));
    assert!(profiles.contains("record_connect_state_change"));
    assert!(ipc_events.contains("adopt_retained_failed_session"));
    assert!(ipc_events.contains("details.get(\"session\")"));
    assert!(dialogs.contains("retained_target"));
    assert!(dialogs.contains("reconnect_session"));
    assert!(profiles.contains("handle_reconnect_progress_for_password"));
    assert!(profiles.contains("handle_connected_for_password"));
    assert!(profiles.contains("clear_screen_local"));
    assert!(status_bar.contains("font_family(mono_font())"));
    assert!(!topbar.contains("top-reconnect-session"));
    assert!(!topbar.contains("top-recording-toggle"));
    assert!(topbar.contains("pill_button("));
    assert!(topbar.contains("MetricsKey::TopBarPillHeight"));
    let icons = source("gpu_app/icons.rs");
    assert!(icons.contains("\"pause\""));
    assert!(icons.contains("\"folder\""));
    assert!(icons.contains("\"help\""));
    // Flat docked tmux-style bottom bar: no floating card/rounded corners,
    // monospace bracketed quick commands and flat prompt input.
    assert!(bottom.contains("bottom-shell"));
    assert!(bottom.contains(".border_t(p.metric_rem(MetricsKey::BorderWidth))"));
    assert!(!bottom.contains("rounded(px(12.))"));
    assert!(!bottom.contains("BOTTOM_CARD_SIDE_MARGIN"));
    assert!(bottom.contains("compact_button"));
    assert!(bottom.contains("MetricsKey::IconButtonSize"));
    assert!(bottom.contains("MetricsKey::SpaceSm"));
    assert!(!topbar.contains("Some(\"chevron-down\")"));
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
    assert!(term_menu.contains("connection_type_supports_reconnect"));
    assert!(term_menu.contains("term_menu.copy"));
    assert!(term_menu.contains("term_menu.paste"));
    assert!(term_menu.contains("term_menu.select_all"));
    assert!(term_menu.contains("term_menu.search"));
    assert!(term_menu.contains("term_menu.clear"));
    assert!(term_menu.contains("term_menu.reconnect"));
    assert!(term_menu.contains("clear_screen_local"));
    assert!(!app.contains("sidebar_search"));
    // Frameless Tabby title bar + searchable Profile selector dropdown.
    assert!(app.contains("appears_transparent"));
    // UI copy now comes from embedded locale resources (docs/11-i18n.md).
    assert!(app.contains("picker.placeholder"));
    assert!(picker.contains("picker.no_matching"));
    // Brand block / old top-bar controls are gone; bottom has no target selector.
    assert!(!topbar.contains("Rabby"));
    assert!(!topbar.contains("theme_glyph"));
    assert!(!bottom.contains("target-selector"));
    // Quick command chips send directly (args/confirm fill input first).
    assert!(bottom.contains("bottom.click_send") && bottom.contains("bottom.click_fill"));
    // Bottom dock visibility is per-profile and remembered in the
    // quick-commands Profile; group switch / manage / one-shot input actions.
    assert!(bottom.contains("toggle_bottom_bar"));
    assert!(!bottom.contains("dock-group-select"));
    assert!(bottom.contains("quick-manage"));
    assert!(!bottom.contains("quick-send-toggle"));
    assert!(!bottom.contains("send_command"));
    assert!(bottom.contains("bottom_menu_open") || bottom.contains("bottom-menu"));
    assert!(app.contains("bottom_bar_visible"));
    // GUI YAML parsing only speaks YAML.
    assert!(!profile_templates.to_lowercase().contains("toml"));
    assert!(!profile_parse.to_lowercase().contains("toml"));
    // Icons are crisp inline SVGs, not emoji/unicode glyphs.
    assert!(icons.contains("<svg"));
    // Colored shell badges in picker rows and tabs.
    let profile_icons = source("gpu_app/profile_icons.rs");
    assert!(profile_icons.contains("ShellIconKind"));
    assert!(picker.contains("profile_icons"));
    assert!(topbar.contains("profile_icons"));
    // No visible shortcut/hint strip in the command bar; Enter/Shift+Enter
    // behavior lives in the textarea handler, not as text in the UI.
    for forbidden in [
        "bottom.hint_prev",
        "bottom.hint_next",
        "bottom.hint_send",
        "bottom.hint_close",
        "send-button",
    ] {
        assert!(
            !bottom.contains(forbidden),
            "unexpected bottom-bar hint {forbidden}"
        );
    }
    assert!(bottom.contains("key_context(\"CommandBar\")"));
    assert!(bottom.contains("quick-dialog-name"));
    assert!(bottom.contains("quick-dialog-command"));
    assert!(bottom.contains("quick-dialog-save"));
    assert!(app.contains("sync_open_profiles"));
    assert!(app.contains("open_profiles"));
    // Compact auto-dismiss toast: single-line, 34px tall, max 340px,
    // neutral bg + thin border + small colored icon, tooltip with full text.
    assert!(bottom.contains("toast_surface(&p, \"notice-toast\")"));
    let widgets = source("gpu_app/widgets");
    assert!(widgets.contains("MetricsKey::ToastMaxWidth"));
    assert!(widgets.contains("MetricsKey::ToastHeight"));
    assert!(bottom.contains(".truncate()"));
    assert!(bottom.contains("tip(toast, text"));
    assert!(bottom.contains("notice-close"));
    assert!(bottom.contains("clear_notice"));
    assert!(!bottom.contains("max_w(gpui::rems(560.0 / 13.0))"));
    assert!(!bottom.contains("status_dot(border"));
    assert!(app.contains("notice_seq"));
    assert!(app.contains("auto_dismiss"));
    assert!(app.contains("Duration::from_millis(1600)"));
    assert!(app.contains("Duration::from_millis(2000)"));
    assert!(app.contains("Duration::from_millis(4000)"));
    assert!(app.contains("Duration::from_millis(8000)"));
    // Copy shows a bottom-centered plain-text toast (transparent background,
    // no icon/close button) that auto-dismisses in ~1.6s; settings/error
    // notices stay bottom-right with the shared toast surface.
    assert!(app.contains("notices.copy_done"));
    assert!(app.contains("NoticeKind::Copied"));
    assert!(app.contains("notice_copied"));
    assert!(bottom.contains("justify_center()"));
    assert!(bottom.contains("if notice.kind == NoticeKind::Copied"));
    assert!(bottom.contains("no icon/close button"));
    assert!(bottom.contains("right(p.metric_rem(MetricsKey::ListRowPaddingX))"));
    // Stale Core sessions (closed by CLI/another client) are dropped silently
    // instead of producing a persistent `not_found` error toast.
    assert!(app.contains("drop_stale_session"));
    assert!(app.contains("if code == \"not_found\""));
    for removed in [
        "notices.paste_done",
        "notices.focus_on",
        "notices.focus_off",
        "notices.format_done",
        "notices.format_already",
    ] {
        assert!(
            !app.contains(removed),
            "removed notice still triggered: {removed}"
        );
        assert!(
            !bottom.contains(removed),
            "removed notice still triggered: {removed}"
        );
    }
    // Necessary warnings/errors remain (Core offline / shutdown, quick save,
    // plugin failures, layout/global save).
    for kept in [
        "notices.daemon_offline_send",
        "notices.daemon_shutting_down",
        "notices.daemon_offline_reconnect",
        "notices.daemon_offline_logging",
        "notices.daemon_offline_plugin",
        "notices.plugin_action_failed",
        "notices.global_builtin_readonly",
        "notices.layout_save_conflict",
        "notices.reconnect_failed_code",
    ] {
        let source = if kept == "notices.daemon_offline_plugin" {
            source("gpu_app/plugin_actions.rs")
        } else {
            app
        };
        assert!(source.contains(kept), "required notice removed: {kept}");
    }
}

#[test]
fn terminal_scrollback_indicator_is_removed_and_scrollbar_is_tokenized() {
    let app = source("gpu_app");
    let main_panel = source("gpu_app/main_panel.rs");
    for removed in [
        "scrollback-indicator",
        "scroll-to-bottom",
        "main.rolled_back",
        "main.back_to_bottom",
        "notices.back_to_bottom",
    ] {
        assert!(
            !app.contains(removed),
            "removed scrollback indicator still referenced: {removed}"
        );
        assert!(
            !main_panel.contains(removed),
            "removed scrollback indicator still in main_panel: {removed}"
        );
    }
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");
    for removed_key in ["rolled_back:", "back_to_bottom:"] {
        assert!(
            !zh.contains(removed_key),
            "removed scrollback locale key still present (zh): {removed_key}"
        );
        assert!(
            !en.contains(removed_key),
            "removed scrollback locale key still present (en): {removed_key}"
        );
    }
    // Lightweight scrollbar: themed metric tokens only, no bare colors/sizes;
    // ~10px Tabby-width track floating inset from the right edge with rounded
    // pill ends, driven by Core's authoritative history count.
    let scrollbar_section = main_panel
        .split("// Lightweight vertical scrollbar")
        .nth(1)
        .expect("scrollbar render section");
    let scrollbar_section = scrollbar_section
        .split("container.child(content)")
        .next()
        .unwrap_or(scrollbar_section);
    assert!(main_panel.contains("term-scrollbar"));
    assert!(main_panel.contains("term-scrollbar-thumb"));
    assert!(main_panel.contains("DragKind::TerminalScrollbar"));
    assert!(main_panel.contains("seek_terminal_scrollbar"));
    assert!(main_panel.contains("session.core_history_len.max(session.grid.history_len())"));
    assert!(scrollbar_section.contains("MetricsKey::ScrollbarWidth"));
    assert!(scrollbar_section.contains("MetricsKey::SpaceMd"));
    assert!(scrollbar_section.contains("MetricsKey::SpaceLg"));
    assert!(!scrollbar_section.contains("MetricsKey::SpaceXs"));
    assert!(scrollbar_section.contains(".justify_end()"));
    assert!(scrollbar_section.contains(".right(p.metric_rem(MetricsKey::SpaceMd))"));
    assert!(scrollbar_section.contains("rounded(p.metric_rem(MetricsKey::RadiusFull))"));
    assert!(!scrollbar_section.contains(".right(rp(0.0))"));
    assert!(scrollbar_section.contains(".bg(p.border_subtle)"));
    assert!(scrollbar_section.contains(".bg(p.border_strong)"));
    assert!(!main_panel.contains("rgb("));
}

#[test]
fn picker_enter_has_single_handler_and_layout_save_is_timer_armed() {
    let app = source("gpu_app");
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
    // History recall / template fill must place the caret at the command tail
    // (TextareaState::set_value resets multi-line selection to 0..0).
    assert!(app.contains("set_selected_range(end..end"));
    // Sidebar/editor shortcuts are removed from the keymap.
    let keymap = source("keymap.rs");
    for removed in [
        "ToggleSidebar",
        "SaveProfile",
        "FormatDocument",
        "editor_open",
    ] {
        assert!(
            !keymap.contains(removed),
            "removed shortcut still in keymap: {removed}"
        );
    }
}

#[test]
fn terminal_clipboard_paste_and_bracketed_paste_are_wired() {
    let app = source("gpu_app");
    let keymap = source("keymap.rs");
    let settings_config = source("settings_config");
    // Single clipboard pipeline shared by shortcuts/mouse/menu/native paste.
    assert!(app.contains("request_clipboard_paste_text"));
    assert!(app.contains("prepare_paste_text("));
    assert!(app.contains("paste_target_ready"));
    assert!(app.contains("send_paste_to_session"));
    assert!(app.contains("self.confirm_paste_confirm"));
    assert!(app.contains("self.cancel_paste_confirm"));
    assert!(app.contains("render_paste_confirm_dialog"));
    assert!(app.contains("Dialog::new(\"paste-confirm-dialog\")"));
    // GPUI native paste routes through the shared pipeline (no raw send).
    let input = source("gpu_app/controller/input.rs");
    let paste_impl = input
        .split("fn paste(")
        .nth(1)
        .and_then(|rest| rest.split("fn replace_text_in_range").next())
        .expect("EntityInputHandler::paste body");
    assert!(paste_impl.contains("request_clipboard_paste_text"));
    assert!(!paste_impl.contains("session_input"));
    // Bracketed paste combines user config with actual DECSET 2004 state.
    assert!(app.contains("self.terminal_ui.bracketed_paste && session.grid.bracketed_paste()"));
    assert!(app.contains("config.application_cursor_keys = modes.application_cursor_keys"));
    // Intelligent Ctrl+C + Windows/Linux Insert shortcuts are configurable.
    assert!(keymap.contains("Shortcut::IntelligentCtrlC"));
    assert!(keymap.contains("terminal.ctrl_c"));
    assert!(keymap.contains("if key == \"insert\" && !mods.alt"));
    assert!(settings_config.contains("terminal.ctrl_c"));
    assert!(settings_config.contains("\"Ctrl+Insert\""));
    assert!(settings_config.contains("\"Shift+Insert\""));
    // New terminal settings are wired to YAML patches.
    assert!(app.contains("warn_on_multiline_paste"));
    assert!(app.contains("trim_whitespace_on_paste"));
    assert!(settings_config.contains("patch_terminal_warn_on_multiline_paste"));
    assert!(settings_config.contains("patch_terminal_bracketed_paste"));
}

#[test]
fn windows_gui_uses_gui_subsystem_and_embeds_multi_size_icon() {
    let main_src = file("src/main.rs");
    assert!(main_src.contains("windows_subsystem = \"windows\""));
    assert!(main_src.contains("not(test)"));
    let build_rs = file("build.rs");
    assert!(build_rs.contains("assets/rabby.rc"));
    assert!(build_rs.contains("embed_resource::compile"));
    let rc = file("assets/rabby.rc");
    assert!(rc.contains("1 ICON \"rabby.ico\""));
    let ico = std::fs::read(manifest_dir().join("assets/rabby.ico")).expect("rabby.ico");
    assert_eq!(&ico[..4], &[0, 0, 1, 0], "ICO header");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert_eq!(count, 9, "expected 9 icon sizes in rabby.ico");
    let mut ico_sizes: Vec<u32> = (0..count)
        .map(|i| {
            let width = ico[6 + i * 16];
            if width == 0 { 256 } else { u32::from(width) }
        })
        .collect();
    ico_sizes.sort_unstable();
    assert_eq!(
        ico_sizes,
        vec![16, 20, 24, 32, 40, 48, 64, 128, 256],
        "multi-size ICO entries"
    );
    for size in [16u32, 20, 24, 32, 40, 48, 64, 128, 256, 512] {
        let png = manifest_dir().join(format!("assets/icons/rabby-{size}.png"));
        let bytes = std::fs::read(&png)
            .unwrap_or_else(|err| panic!("missing icon size {}: {err}", png.display()));
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature for {size}");
    }
    // Scheme C icon: stacked dark rounded tile + white prompt + blue cursor.
    let svg = file("assets/rabby.svg");
    assert!(svg.contains("viewBox=\"0 0 1024 1024\""));
    assert!(svg.contains("#131A24"));
    assert!(svg.contains("#263141"));
    assert!(svg.contains("#F4F8FF"));
    assert!(svg.contains("#4AA8FF"));
    assert!(svg.contains("M 340 342 L 566 512 L 340 682"));
    // NSIS installer/uninstaller and shortcuts reuse the multi-size ICO.
    let nsi = read_file(&manifest_dir().join("../../scripts/packaging/windows-installer.nsi"));
    assert!(nsi.contains("MUI_ICON \"${ICON_PATH}\""));
    assert!(nsi.contains("MUI_UNICON \"${ICON_PATH}\""));
    assert!(nsi.contains("Icon \"${ICON_PATH}\""));
    assert!(nsi.contains("UninstallIcon \"${ICON_PATH}\""));
    assert!(nsi.contains("CreateShortCut \"$SMPROGRAMS\\${APP_NAME}\\${APP_NAME}.lnk\" \"$INSTDIR\\${APP_EXE}\" \"\" \"$INSTDIR\\${APP_EXE}\""));
    let packaging = read_file(&manifest_dir().join("../../scripts/packaging/package-windows.sh"));
    assert!(packaging.contains("ICON_SOURCE=\"$ROOT/apps/gui/assets/rabby.ico\""));
    assert!(packaging.contains("-DICON_PATH="));
}

#[test]
fn tab_rename_and_per_session_dock_state_use_shared_controls_and_session_ids() {
    let sessions = source("gpu_app/controller/sessions.rs");
    let session_ui = source("gpu_app/controller/session_ui.rs");
    let topbar = source("gpu_app/topbar.rs");
    let status_bar = source("gpu_app/status_bar.rs");
    let ipc_events = source("gpu_app/controller/ipc_events.rs");
    let workspace = file("src/workspace_config.rs");
    let app = source("gpu_app.rs");

    // Shared Dialog + InputBoxStyle rename modal with double-click/F2 entry.
    assert!(session_ui.contains("Dialog::new(\"tab-rename-dialog\")"));
    assert!(session_ui.contains("input_box_styled("));
    assert!(session_ui.contains("tab-rename-input"));
    assert!(session_ui.contains("DialogWidth::Small"));
    assert!(session_ui.contains("rename_tab_invalid"));
    assert!(session_ui.contains("ipc.session_rename("));
    assert!(topbar.contains("event.click_count() >= 2"));
    assert!(topbar.contains("open_tab_rename_dialog"));
    assert!(ipc_events.contains("Response::SessionRenamed"));
    assert!(ipc_events.contains("Pending::SessionRename"));
    assert!(app.contains("TabRenameDialog"));

    // Top-bar tab tooltips keep `{name} · {type}` (no short session id) and
    // the status bar identity block shows only the state dot + state label.
    let topbar_prod = topbar.split("#[cfg(test)]").next().unwrap_or(topbar);
    assert!(!topbar_prod.contains("short_session_id"));
    let status_prod = status_bar.split("#[cfg(test)]").next().unwrap_or(status_bar);
    assert!(status_bar.contains("session_display_name"));
    assert!(!status_prod.contains("short_session_id"));
    assert!(!status_prod.contains("shorten(&raw_name, 24)"));
    assert!(status_bar.contains("sftp_unsupported"));
    assert!(session_ui.contains("pub(crate) fn session_display_name"));

    // Command dock expanded state is remembered per terminal Profile in the
    // quick-commands Profile (`ui.expanded_profiles`) and synced to all open
    // sessions; the workspace patch helper remains for legacy layout fields.
    assert!(workspace.contains("bottom_bar_visible_sessions"));
    assert!(workspace.contains("patch_workspace_bottom_bar_visible_sessions"));
    assert!(session_ui.contains("set_session_bottom_bar_visible"));
    assert!(session_ui.contains("apply_session_ui_state"));
    assert!(session_ui.contains("forget_session_ui_state"));
    assert!(session_ui.contains("quick_commands_store.visible_for"));
    assert!(sessions.contains("session_display_name"));
    // Toggles route through the shared setter (no ad-hoc visibility writes).
    let bottom = source("gpu_app/bottom.rs");
    assert!(bottom.contains("set_session_bottom_bar_visible"));
    assert!(!bottom.contains("quick_commands_store.toggle_visible"));
    // Core session recording state is persisted/restored by session id too.
    let persistence = file("../../crates/session/src/persistence.rs");
    assert!(persistence.contains("pub recording: bool"));
    assert!(persistence.contains("pub alias: Option<String>"));
}

#[test]
fn perf_hot_path_caches_and_notify_gating_stay_wired() {
    // PERF-05: blink/stats/delta/IPC notify gating.
    let app = source("gpu_app");
    assert!(app.contains("cursor_blink_should_animate"));
    assert!(app.contains("delta_flush_requires_repaint(active_changed, non_active_state_changed)"));
    assert!(app.contains("delta_event"));
    assert!(app.contains("notify = self"));
    // PERF-12: preview metrics cache replaces per-render measurement.
    let preview = source("gpu_app/settings_view/preview.rs");
    assert!(preview.contains("PREVIEW_METRICS_CACHE"));
    assert!(preview.contains("get_or_measure"));
    assert!(!preview.contains("TerminalMetrics::measure(window, &spec)"));
    assert!(source("gpu_app/chrome/render.rs").contains("font_spec_cache_key"));
    // PERF-03/04: frame sharing, no dead glyph keys, highlight row cache.
    let element = source("terminal_element.rs");
    assert!(element.contains("cached_highlighted_line"));
    assert!(!element.contains("glyph_keys"));
    let render_lib = file("../../crates/terminal-render/src/lib.rs");
    assert!(!render_lib.contains("glyph_keys"));
    assert!(render_lib.contains("frame_lines: Option<Rc<[DrawLine]>>"));
    assert!(render_lib.contains("MAX_HISTORY_BYTES"));
    assert!(render_lib.contains("MAX_STYLE_ENTRIES"));
    // PERF-08: coalescer bounds.
    let pipeline = source("frame_pipeline.rs");
    assert!(pipeline.contains("MAX_PENDING_DELTAS_PER_SESSION"));
    assert!(pipeline.contains("deltas_dropped"));
}
