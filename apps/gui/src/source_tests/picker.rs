//! Source assertion tests: picker.

use super::*;

#[test]
fn builtin_template_entries_open_new_config_modal() {
    let app = source("gpu_app");
    let connections = source("gpu_app/connections");
    let picker = source("gpu_app/picker.rs");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");
    assert!(connections.contains("pub(in crate::gpu_app) const BUILTIN_SSH_TEMPLATE_ID"));
    assert!(connections.contains("pub(in crate::gpu_app) const BUILTIN_TELNET_TEMPLATE_ID"));
    assert!(connections.contains("pub(in crate::gpu_app) const BUILTIN_SERIAL_TEMPLATE_ID"));
    assert!(connections.contains("pub(in crate::gpu_app) const BUILTIN_RAW_TEMPLATE_ID"));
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
    assert!(app.contains("connections::BUILTIN_TEMPLATES"));
    assert!(app.contains("open_builtin_template_by_id"));
    assert!(picker.contains("open_picked_profile(click_id.clone(), window, cx)"));
    assert!(!zh.contains("telnet_template_desc:"));
    assert!(!en.contains("telnet_template_desc:"));
    // Existing "+ New" picker already offers the Telnet template.
    assert!(connections.contains("connections_ui.tpl_telnet"));
}

#[test]
fn tabby_picker_quick_connect_password_and_baud_sources() {
    let app = source("gpu_app");
    let main_panel = source("gpu_app/main_panel.rs");
    let picker = source("gpu_app/picker.rs");
    let quick = source("gpu_app/quick_connect");
    let dialogs = source("gpu_app/connection_dialogs.rs");
    let ui_kit = file("../../crates/ui-kit/src/lib.rs");
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");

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
    let reconnect = source("gpu_app/controller/reconnect.rs");
    assert!(!main_panel.contains("render_pending_session"));
    assert!(reconnect.contains("render_connect_stream"));
    assert!(reconnect.contains("notices.connecting_profile"));
    for key in ["pending_open_connections:", "connect_stream:"] {
        assert!(zh.contains(key), "missing zh key {key}");
        assert!(en.contains(key), "missing en key {key}");
    }
    assert!(!picker.contains("picker.open_folder"));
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
        "notices.daemon_offline_open",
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
fn config_page_profile_picker_keeps_settings_page_open() {
    let app = source("gpu_app");
    let dialogs = source("gpu_app/connection_dialogs.rs");
    let topbar = source("gpu_app/topbar.rs");
    let picker = source("gpu_app/picker.rs");

    // Opening the top-bar selector keeps the current settings/config page
    // mounted behind the overlay; closing without a choice returns to it.
    let open_picker = app
        .split("fn open_profile_picker(")
        .nth(1)
        .and_then(|rest| rest.split("fn close_profile_picker(").next())
        .expect("open_profile_picker present");
    assert!(!open_picker.contains("settings_ui.hide()"));
    assert!(open_picker.contains("self.profile_picker_open = true"));

    let close_picker = app
        .split("fn close_profile_picker(")
        .nth(1)
        .and_then(|rest| rest.split("fn clear_recent_profiles(").next())
        .expect("close_profile_picker present");
    assert!(!close_picker.contains("settings_ui.hide()"));
    assert!(close_picker.contains("if self.settings_ui.is_open()"));
    assert!(close_picker.contains("self.focus_root(window, cx)"));
    assert!(close_picker.contains("self.focus_terminal(window, cx)"));

    // Explicitly picking a profile still opens its session and leaves settings.
    let open_session = app
        .split("fn open_session_for_profile_inner(")
        .nth(1)
        .and_then(|rest| rest.split("fn retry_pending_session(").next())
        .expect("open_session_for_profile_inner present");
    assert!(open_session.contains("self.settings_ui.hide()"));

    // Picker keyboard shortcuts must take precedence while layered over settings.
    assert!(app.contains("if self.settings_ui.is_open() && !self.profile_picker_open {"));

    // Cancelling the serial baud prompt opened from the picker keeps focus in settings.
    let cancel_baud = dialogs
        .split("fn cancel_baud_dialog(")
        .nth(1)
        .and_then(|rest| rest.split("pub(super) fn confirm_baud_dialog(").next())
        .expect("cancel_baud_dialog present");
    assert!(cancel_baud.contains("if self.settings_ui.is_open()"));
    assert!(cancel_baud.contains("self.focus_root(window, cx)"));

    // The button next to `+` toggles the picker; row selection closes it first.
    let topbar_picker = topbar
        .split("\"open-profile-picker\"")
        .nth(1)
        .expect("open-profile-picker button present");
    assert!(topbar_picker.contains("this.open_profile_picker(window, cx)"));
    assert!(picker.contains("this.close_profile_picker(window, cx)"));
}
