//! Headless coverage for newly restored Tabby connection controls:
//! modal click blocking, SSH proxy/advanced/ciphers/colors/scripts/input tabs,
//! Serial/Telnet stream processing and Local elevation/theme settings.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use serde_yaml::Value;

use super::harness::HeadlessConnectionsEnv;

fn isolated_data_dirs() -> &'static Mutex<Vec<tempfile::TempDir>> {
    static DIRS: OnceLock<Mutex<Vec<tempfile::TempDir>>> = OnceLock::new();
    DIRS.get_or_init(|| Mutex::new(Vec::new()))
}

fn open_env(cx: &mut TestAppContext) -> HeadlessConnectionsEnv {
    let data_dir = tempfile::tempdir().expect("isolated DOTTERM_DATA_DIR");
    std::env::set_var("DOTTERM_DATA_DIR", data_dir.path());
    isolated_data_dirs()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(data_dir);
    let mut env = HeadlessConnectionsEnv::new(cx);
    env.open_settings_connections(cx);
    env
}

fn modal_field(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    key: &str,
) -> Option<String> {
    env.app_read(cx, |app, _| app.test_connections_modal_field(key))
}

fn click_tab(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, tab: &str) {
    env.click(cx, &format!("connection-tab-{tab}"));
    env.wait_app(cx, 3000, &format!("modal tab {tab}"), |app, _| {
        app.test_connections_modal_tab() == Some(tab)
    });
}

fn yaml_doc(content: &str) -> Value {
    serde_yaml::from_str(content).unwrap_or(Value::Null)
}

fn yaml_get<'a>(doc: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = doc;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

fn yaml_str<'a>(doc: &'a Value, path: &[&str]) -> Option<&'a str> {
    yaml_get(doc, path).and_then(Value::as_str)
}

fn wait_profile_by_name(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    name: &str,
) -> (String, String) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        cx.run_until_parked();
        env.pump_ipc(cx);
        for id in env.profile_ids() {
            if let Some(content) = env.profile_content(&id) {
                if yaml_str(&yaml_doc(&content), &["name"]) == Some(name) {
                    return (id, content);
                }
            }
        }
        if Instant::now() > deadline {
            panic!("timed out waiting for profile {name}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_profile_content(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    id: &str,
    mut pred: impl FnMut(&str) -> bool,
) -> String {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        cx.run_until_parked();
        env.pump_ipc(cx);
        if let Some(content) = env.profile_content(id) {
            if pred(&content) {
                return content;
            }
        }
        if Instant::now() > deadline {
            panic!("timed out waiting for profile {id}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[gpui_kit::test]
fn modal_backdrop_blocks_main_page_clicks(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    env.open_new_template(cx, 0);
    env.wait_element(cx, "connection-modal-save", true, 3000, "ssh modal open");
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_present()));

    // Clicking a main-page control behind the modal must hit the backdrop
    // only: the underlying "+ New" menu must not open.
    env.click(cx, "connections-new");
    cx.run_until_parked();
    env.pump_ipc(cx);
    env.frame(cx);
    env.pump_ipc(cx);
    assert!(!env.app_read(cx, |app, _| app.test_connections_new_menu_open()));
}

#[gpui_kit::test]
fn dropdown_trigger_click_reopens_and_collapses(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    env.open_new_template(cx, 0);
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "ssh modal");

    // Clicking the trigger opens the anchored panel.
    env.click(cx, "ui-select-ConnectionMode");
    env.wait_element(cx, "ui-dropdown-row-0", true, 2500, "connection mode open");

    // Repeat click on the same trigger collapses it (the backdrop occludes
    // the trigger, so it must close on that press instead of staying open or
    // closing then being reopened by the trigger click).
    env.click(cx, "ui-select-ConnectionMode");
    env.wait_element(
        cx,
        "ui-dropdown-row-0",
        false,
        2500,
        "connection mode collapsed by trigger",
    );
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_dropdown()),
        None
    );

    // It can be opened again and a row click still selects/closes.
    env.click(cx, "ui-select-ConnectionMode");
    env.wait_element(cx, "ui-dropdown-row-0", true, 2500, "connection mode reopened");
    env.click(cx, "ui-dropdown-row-2");
    env.wait_element(cx, "ui-dropdown-row-0", false, 2500, "connection mode row selected");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_connection_mode()),
        Some("jump_host")
    );

    // The script options gear button (shared anchored trigger + popup panel)
    // collapses on repeat click too.
    click_tab(&mut env, cx, "login-scripts");
    env.click(cx, "ui-script-add");
    env.wait_element(cx, "ui-script-menu-0", true, 2500, "script menu trigger");
    env.click(cx, "ui-script-menu-0");
    env.wait_element(cx, "ui-dropdown-row-0", true, 2500, "script menu open");
    env.click(cx, "ui-script-menu-0");
    env.wait_element(cx, "ui-dropdown-row-0", false, 2500, "script menu collapsed by trigger");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_dropdown()),
        None
    );
}

#[gpui_kit::test]
fn overlay_triggers_toggle_once_per_press_and_close_sources(cx: &mut TestAppContext) {
    let mut env = open_env(cx);

    // --- New menu (shared button with `toggle_on_press`) ---
    env.click(cx, "connections-new");
    env.wait_app(cx, 2500, "new menu open", |app, _| {
        app.test_connections_new_menu_open()
    });
    env.click(cx, "connections-new");
    env.wait_app(cx, 2500, "new menu collapsed by repeat press", |app, _| {
        !app.test_connections_new_menu_open()
    });
    // The close must stick after the pointer release settles (no reopen).
    env.frame(cx);
    env.pump_ipc(cx);
    assert!(!env.app_read(cx, |app, _| app.test_connections_new_menu_open()));

    env.click(cx, "connections-new");
    env.wait_app(cx, 2500, "new menu reopened", |app, _| {
        app.test_connections_new_menu_open()
    });
    env.click_point(cx, 5.0, 5.0);
    env.wait_app(cx, 2500, "new menu closed by outside press", |app, _| {
        !app.test_connections_new_menu_open()
    });
    env.click(cx, "connections-new");
    env.wait_app(cx, 2500, "new menu open for Esc", |app, _| {
        app.test_connections_new_menu_open()
    });
    env.press(cx, "escape");
    env.wait_app(cx, 2500, "new menu closed by Esc", |app, _| {
        !app.test_connections_new_menu_open()
    });

    // --- Connections default-profile anchored select ---
    env.click(cx, "connections-default-profile");
    env.wait_element(cx, "ui-dropdown-row-1", true, 2500, "default profile dropdown open");
    env.click(cx, "connections-default-profile");
    env.wait_element(
        cx,
        "ui-dropdown-row-1",
        false,
        2500,
        "default profile dropdown collapsed by repeat press",
    );
    env.frame(cx);
    env.pump_ipc(cx);
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_dropdown()),
        None
    );
    env.click(cx, "connections-default-profile");
    env.wait_element(cx, "ui-dropdown-row-1", true, 2500, "default profile reopened");
    env.click_point(cx, 5.0, 5.0);
    env.wait_element(
        cx,
        "ui-dropdown-row-1",
        false,
        2500,
        "default profile closed by outside press",
    );
    env.click(cx, "connections-default-profile");
    env.wait_element(cx, "ui-dropdown-row-1", true, 2500, "default profile open for Esc");
    env.press(cx, "escape");
    env.wait_element(cx, "ui-dropdown-row-1", false, 2500, "default profile closed by Esc");

    // --- Settings page anchored select (`settings_ui.dropdown` overlay) ---
    env.click(cx, "settings-nav-general");
    env.wait_element(cx, "settings-language", true, 3000, "general settings page");
    env.click(cx, "settings-language");
    env.wait_element(cx, "settings-dropdown-0", true, 2500, "language dropdown open");
    env.click(cx, "settings-language");
    env.wait_element(
        cx,
        "settings-dropdown-0",
        false,
        2500,
        "language dropdown collapsed by repeat press",
    );
    env.click(cx, "settings-language");
    env.wait_element(cx, "settings-dropdown-0", true, 2500, "language dropdown reopened");
    env.click_point(cx, 5.0, 5.0);
    env.wait_element(
        cx,
        "settings-dropdown-0",
        false,
        2500,
        "language dropdown closed by outside press",
    );
    env.click(cx, "settings-language");
    env.wait_element(cx, "settings-dropdown-0", true, 2500, "language dropdown open for Esc");
    env.press(cx, "escape");
    env.wait_element(cx, "settings-dropdown-0", false, 2500, "language dropdown closed by Esc");

    // --- Config panel anchored select (logging format overlay) ---
    env.click(cx, "settings-nav-logging");
    env.wait_element(cx, "log-sess-format", true, 3000, "logging record tab");
    env.click(cx, "log-sess-format");
    env.wait_element(
        cx,
        "config-panel-dropdown-row-0",
        true,
        2500,
        "logging format dropdown open",
    );
    env.click(cx, "log-sess-format");
    env.wait_element(
        cx,
        "config-panel-dropdown-row-0",
        false,
        2500,
        "logging format collapsed by repeat press",
    );
    env.click(cx, "log-sess-format");
    env.wait_element(
        cx,
        "config-panel-dropdown-row-0",
        true,
        2500,
        "logging format reopened",
    );
    env.press(cx, "escape");
    env.wait_element(
        cx,
        "config-panel-dropdown-row-0",
        false,
        2500,
        "logging format closed by Esc",
    );
}

#[gpui_kit::test]
fn ssh_proxy_advanced_ciphers_theme_scripts_and_input_persist(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    env.open_new_template(cx, 0);
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "ssh modal");
    env.click_and_type(cx, "cu-input:modal.name", "SSH 代理偏好 E2E");
    env.click_and_type(cx, "cu-input:modal.host", "target.example");
    env.click_and_type(cx, "cu-input:modal.username", "root");

    // Proxy modes: SOCKS proxy selected and filled.
    env.select_dropdown(cx, "ui-select-ConnectionMode", 3);
    env.wait_element(cx, "cu-input:modal.socks_host", true, 3000, "socks host input");
    assert_eq!(modal_field(&mut env, cx, "proxy_command").as_deref(), Some(""));
    env.click_and_type(cx, "cu-input:modal.socks_host", "127.0.0.1");
    env.click_and_type(cx, "cu-input:modal.socks_port", "1080");

    // Proxy command mode hides host/port and validates the command.
    env.select_dropdown(cx, "ui-select-ConnectionMode", 1);
    env.wait_element(cx, "cu-input:modal.proxy_command", true, 3000, "proxy command input");
    assert!(!env.exists(cx, "cu-input:modal.host"));
    env.select_dropdown(cx, "ui-select-ConnectionMode", 4);
    env.wait_element(cx, "cu-input:modal.http_host", true, 3000, "http host input");
    env.select_dropdown(cx, "ui-select-ConnectionMode", 3);
    env.wait_element(cx, "cu-input:modal.socks_host", true, 3000, "socks host input back");

    // Advanced toggles + terminal type.
    click_tab(&mut env, cx, "advanced");
    env.wait_element(cx, "ui-ssh-x11", true, 3000, "x11 toggle");
    env.click(cx, "ui-ssh-x11");
    env.click(cx, "ui-ssh-skip-banner");
    env.click(cx, "ui-ssh-reuse-session");
    env.click_and_type(cx, "cu-input:modal.term", "vt100");
    assert_eq!(modal_field(&mut env, cx, "x11").as_deref(), Some("true"));
    assert_eq!(modal_field(&mut env, cx, "skip_banner").as_deref(), Some("true"));
    assert_eq!(modal_field(&mut env, cx, "reuse_session").as_deref(), Some("false"));

    // Ciphers tab: uncheck one default cipher.
    click_tab(&mut env, cx, "ciphers");
    env.wait_element(cx, "ui-alg-chacha20_poly1305_openssh_com", true, 3000, "cipher checkbox");
    env.click(cx, "ui-alg-chacha20_poly1305_openssh_com");

    // Colors tab: pick the first non-default color scheme.
    click_tab(&mut env, cx, "colors");
    env.select_dropdown(cx, "ui-select-Theme", 1);
    let chosen_theme = modal_field(&mut env, cx, "theme").expect("theme id");
    assert!(!chosen_theme.is_empty());

    // Login scripts tab: exact + regex/optional script rows.
    click_tab(&mut env, cx, "login-scripts");
    env.click(cx, "ui-script-add");
    env.wait_element(cx, "cu-input:modal.script.0.expect", true, 3000, "script 0 expect");
    env.click_and_type(cx, "cu-input:modal.script.0.expect", "login:");
    env.click_and_type(cx, "cu-input:modal.script.0.send", "root\\n");
    env.click(cx, "ui-script-add");
    env.wait_element(cx, "cu-input:modal.script.1.expect", true, 3000, "script 1 expect");
    env.click_and_type(cx, "cu-input:modal.script.1.expect", "Password:");
    env.click_and_type(cx, "cu-input:modal.script.1.send", "secret");
    env.click(cx, "ui-script-menu-1");
    env.wait_element(cx, "ui-dropdown-row-1", true, 2500, "script menu open");
    env.click(cx, "ui-dropdown-row-1");
    env.wait_element(cx, "ui-dropdown-row-1", false, 2500, "script menu closed");
    env.click(cx, "ui-script-menu-1");
    env.wait_element(cx, "ui-dropdown-row-2", true, 2500, "script menu open optional");
    env.click(cx, "ui-dropdown-row-2");
    env.wait_element(cx, "ui-dropdown-row-2", false, 2500, "script menu closed optional");
    let scripts = env.app_read(cx, |app, _| app.test_connections_modal_scripts());
    assert_eq!(scripts.len(), 2);
    assert_eq!(scripts[1].0, "Password:");
    assert!(scripts[1].2 && scripts[1].3, "regex+optional: {scripts:?}");

    // Input tab: backspace mode.
    click_tab(&mut env, cx, "input");
    env.select_dropdown(cx, "ui-select-Backspace", 2);
    assert_eq!(modal_field(&mut env, cx, "backspace").as_deref(), Some("ctrl-?"));

    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let (id, content) = wait_profile_by_name(&mut env, cx, "SSH 代理偏好 E2E");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_str(&doc, &["connection", "host"]), Some("target.example"));
    assert_eq!(yaml_str(&doc, &["connection", "socks_proxy_host"]), Some("127.0.0.1"));
    assert_eq!(yaml_get(&doc, &["connection", "socks_proxy_port"]).and_then(Value::as_u64), Some(1080));
    assert_eq!(yaml_get(&doc, &["connection", "x11"]).and_then(Value::as_bool), Some(true));
    assert_eq!(yaml_get(&doc, &["connection", "skip_banner"]).and_then(Value::as_bool), Some(true));
    assert_eq!(yaml_get(&doc, &["connection", "reuse_session"]).and_then(Value::as_bool), Some(false));
    assert_eq!(yaml_str(&doc, &["connection", "term"]), Some("vt100"));
    assert_eq!(yaml_str(&doc, &["appearance", "theme"]), Some(chosen_theme.as_str()));
    assert_eq!(
        yaml_str(&doc, &["connection", "input", "backspace"]),
        Some("ctrl-?")
    );
    let saved_scripts = yaml_get(&doc, &["connection", "scripts"])
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();
    assert_eq!(saved_scripts.len(), 2);
    assert_eq!(saved_scripts[1].get("is_regex").and_then(Value::as_bool), Some(true));
    assert_eq!(saved_scripts[1].get("optional").and_then(Value::as_bool), Some(true));
    let ciphers = yaml_get(&doc, &["connection", "algorithms", "ciphers"])
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();
    assert!(
        !ciphers
            .iter()
            .any(|v| v.as_str() == Some("chacha20-poly1305@openssh.com")),
        "unchecked cipher still saved: {ciphers:?}"
    );

    // Reopen and verify the controls echo saved state.
    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "connection-modal-save", true, 5000, "edit modal open");
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "edit host input");
    assert_eq!(modal_field(&mut env, cx, "socks_host").as_deref(), Some("127.0.0.1"));
    assert_eq!(modal_field(&mut env, cx, "x11").as_deref(), Some("true"));
    assert_eq!(modal_field(&mut env, cx, "theme").as_deref(), Some(chosen_theme.as_str()));
    assert_eq!(modal_field(&mut env, cx, "backspace").as_deref(), Some("ctrl-?"));
    let reopened_scripts = env.app_read(cx, |app, _| app.test_connections_modal_scripts());
    assert_eq!(reopened_scripts.len(), 2);
}

#[gpui_kit::test]
fn serial_telnet_stream_and_local_controls_persist(cx: &mut TestAppContext) {
    let mut env = open_env(cx);

    // Serial: stream processing General tab + XOFF/Xany/parity Advanced tab.
    env.open_new_template(cx, 2);
    env.wait_element(cx, "cu-input:modal.device", true, 3000, "serial modal");
    env.click_and_type(cx, "cu-input:modal.name", "串口流控 E2E");
    env.click_and_type(cx, "cu-input:modal.device", "COM3");
    env.select_dropdown(cx, "ui-select-InputMode", 2);
    env.select_dropdown(cx, "ui-select-InputNewlines", 1);
    env.select_dropdown(cx, "ui-select-OutputMode", 1);
    env.select_dropdown(cx, "ui-select-OutputNewlines", 4);
    assert_eq!(modal_field(&mut env, cx, "input_mode").as_deref(), Some("readline"));
    assert_eq!(modal_field(&mut env, cx, "input_newlines").as_deref(), Some("strip"));
    assert_eq!(modal_field(&mut env, cx, "output_mode").as_deref(), Some("hex"));
    assert_eq!(modal_field(&mut env, cx, "output_newlines").as_deref(), Some("crlf"));

    click_tab(&mut env, cx, "advanced");
    env.wait_element(cx, "ui-serial-xoff", true, 3000, "xoff toggle");
    env.click(cx, "ui-serial-xoff");
    env.click(cx, "ui-serial-xany");
    if cfg!(windows) {
        env.select_dropdown(cx, "ui-select-Parity", 3);
        assert_eq!(modal_field(&mut env, cx, "parity").as_deref(), Some("mark"));
    }
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let (serial_id, serial_content) = wait_profile_by_name(&mut env, cx, "串口流控 E2E");
    let serial_doc = yaml_doc(&serial_content);
    assert_eq!(yaml_str(&serial_doc, &["connection", "input_mode"]), Some("readline"));
    assert_eq!(yaml_str(&serial_doc, &["connection", "input_newlines"]), Some("strip"));
    assert_eq!(yaml_str(&serial_doc, &["connection", "output_mode"]), Some("hex"));
    assert_eq!(yaml_str(&serial_doc, &["connection", "output_newlines"]), Some("crlf"));
    assert_eq!(yaml_get(&serial_doc, &["connection", "xoff"]).and_then(Value::as_bool), Some(true));
    assert_eq!(yaml_get(&serial_doc, &["connection", "xany"]).and_then(Value::as_bool), Some(true));
    if cfg!(windows) {
        assert_eq!(yaml_str(&serial_doc, &["connection", "parity"]), Some("mark"));
    }
    env.wait_element(cx, &format!("conn-row-{serial_id}"), true, 5000, "serial row");

    // Telnet: Tabby template defaults (readline + CRLF) and tabs present.
    env.open_new_template(cx, 1);
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "telnet modal");
    assert_eq!(modal_field(&mut env, cx, "input_mode").as_deref(), Some("readline"));
    assert_eq!(modal_field(&mut env, cx, "output_newlines").as_deref(), Some("crlf"));
    assert!(env.exists(cx, "connection-tab-login-scripts"));
    assert!(env.exists(cx, "connection-tab-input"));
    assert!(!env.exists(cx, "connection-tab-colors"));
    env.click_and_type(cx, "cu-input:modal.name", "Telnet 流配置 E2E");
    env.click_and_type(cx, "cu-input:modal.host", "127.0.0.1");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let (_telnet_id, telnet_content) = wait_profile_by_name(&mut env, cx, "Telnet 流配置 E2E");
    let telnet_doc = yaml_doc(&telnet_content);
    assert_eq!(yaml_str(&telnet_doc, &["connection", "input_mode"]), Some("readline"));
    assert_eq!(yaml_str(&telnet_doc, &["connection", "output_newlines"]), Some("crlf"));

    // Local: Colors tab + run-as-administrator toggle on the fixture profile.
    env.wait_element(cx, "conn-row-gui-local", true, 5000, "local fixture row");
    env.click(cx, "conn-row-gui-local");
    env.wait_element(cx, "cu-input:modal.local_command", true, 5000, "local modal");
    click_tab(&mut env, cx, "colors");
    env.select_dropdown(cx, "ui-select-Theme", 1);
    let local_theme = modal_field(&mut env, cx, "theme").expect("local theme");
    click_tab(&mut env, cx, "general");
    env.wait_element(cx, "ui-local-run-admin", true, 3000, "local admin toggle");
    env.click(cx, "ui-local-run-admin");
    assert_eq!(modal_field(&mut env, cx, "run_as_admin").as_deref(), Some("true"));
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let local_content = wait_profile_content(&mut env, cx, "gui-local", |c| {
        c.contains("run_as_administrator: true")
    });
    let local_doc = yaml_doc(&local_content);
    assert_eq!(
        yaml_get(&local_doc, &["connection", "run_as_administrator"]).and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        yaml_str(&local_doc, &["appearance", "theme"]),
        Some(local_theme.as_str())
    );
}

#[gpui_kit::test]
fn shared_dialog_scrolls_long_tabs_and_header_close_closes_modal(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    env.open_new_template(cx, 0);
    env.wait_element(cx, "connection-modal-save", true, 3000, "ssh modal");
    // Shared Dialog header renders the close icon button (`{id}-close`).
    env.wait_element(cx, "connection-modal-close", true, 3000, "dialog close");
    // Shared Dialog body keeps a bounded scroll region for long forms.
    assert!(env.exists(cx, "connection-modal-tab-content"));

    click_tab(&mut env, cx, "ciphers");
    env.wait_element(
        cx,
        "ui-alg-chacha20_poly1305_openssh_com",
        true,
        3000,
        "cipher checklist",
    );
    // The last compression option starts below the dialog viewport.
    assert_eq!(env.try_find(cx, "ui-alg-none").map(|s| s.visible()), Some(false));
    env.scroll_element(cx, "connection-modal-tab-content", 0.0, -4000.0);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !env.try_find(cx, "ui-alg-none").is_some_and(|s| s.visible()) {
        assert!(Instant::now() < deadline, "dialog body did not scroll to compression list");
        std::thread::sleep(Duration::from_millis(20));
        env.frame(cx);
    }
    assert_eq!(env.find(cx, "ui-alg-none").selected(), Some(true));
    env.click(cx, "ui-alg-none");
    assert_eq!(env.find(cx, "ui-alg-none").selected(), Some(false));

    env.click(cx, "connection-modal-close");
    env.wait_modal_closed(cx);
}
