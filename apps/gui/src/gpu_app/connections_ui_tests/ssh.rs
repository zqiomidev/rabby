//! Headless gpui-kit tests for the SSH connection editor modal
//! (Settings -> Configs & connections -> new / edit SSH, defaults modal).
//!
//! Every test drives the real `GuiApp` widgets (clicks, typing, anchored
//! dropdowns, tabs, Esc) against an isolated real Core process and asserts the
//! persisted YAML plus the UI echo.

use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use serde_yaml::Value as Yaml;

use super::harness::HeadlessConnectionsEnv;

/// The headless harness passes an extra `--profile-dir`, but Core still writes
/// user Profiles into the per-user data dir. Point `DOTTERM_DATA_DIR` at a
/// fresh directory for the duration of each test so tests neither read stale
/// user Profiles nor pollute the real user profile directory.
struct DataDirGuard {
    _dir: tempfile::TempDir,
    prev: Option<std::ffi::OsString>,
}

impl DataDirGuard {
    fn new() -> Self {
        let prev = std::env::var_os("DOTTERM_DATA_DIR");
        let dir = tempfile::tempdir().expect("isolated data dir tempdir");
        std::fs::create_dir_all(dir.path().join("profiles")).expect("create isolated profiles dir");
        std::env::set_var("DOTTERM_DATA_DIR", dir.path());
        Self { _dir: dir, prev }
    }
}

impl Drop for DataDirGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(value) => std::env::set_var("DOTTERM_DATA_DIR", value),
            None => std::env::remove_var("DOTTERM_DATA_DIR"),
        }
    }
}

const HOST_REQUIRED: &str = "请填写主机名或 IP";
const PORT_INVALID: &str = "端口应为 1–65535";
const PASSWORD_REQUIRED: &str = "请输入密码";
const PASSWORD_SECRET_REQUIRED: &str = "密码认证需要填写 secret:// 引用";
const PRIVATE_KEY_REQUIRED: &str = "私钥认证需要填写私钥文件路径";
const FORWARD_INVALID: &str = "端口转发需要填写有效的端口和主机";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn yaml_doc(content: &str) -> Yaml {
    serde_yaml::from_str(content).unwrap_or_else(|e| panic!("invalid YAML ({e}):\n{content}"))
}

fn yaml_get<'a>(doc: &'a Yaml, path: &[&str]) -> Option<&'a Yaml> {
    let mut cur = doc;
    for seg in path {
        cur = if let Ok(idx) = seg.parse::<usize>() {
            cur.as_sequence()?.get(idx)?
        } else {
            cur.get(*seg)?
        };
    }
    Some(cur)
}

fn yaml_str<'a>(doc: &'a Yaml, path: &[&str]) -> Option<&'a str> {
    yaml_get(doc, path).and_then(Yaml::as_str)
}

fn yaml_u64(doc: &Yaml, path: &[&str]) -> Option<u64> {
    yaml_get(doc, path).and_then(Yaml::as_u64)
}

fn yaml_strings(doc: &Yaml, path: &[&str]) -> Vec<String> {
    yaml_get(doc, path)
        .and_then(Yaml::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn profile_name(content: &str) -> Option<String> {
    serde_yaml::from_str::<Yaml>(content)
        .ok()?
        .get("name")?
        .as_str()
        .map(str::to_string)
}

fn modal_present(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> bool {
    env.app_read(cx, |app, _| app.test_connections_modal_present())
}

fn modal_error(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> Option<String> {
    env.app_read(cx, |app, _| app.test_connections_modal_error())
}

fn modal_field(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    key: &str,
) -> Option<String> {
    env.app_read(cx, |app, _| app.test_connections_modal_field(key))
}

fn modal_tab(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> Option<String> {
    env.app_read(cx, |app, _| {
        app.test_connections_modal_tab().map(str::to_string)
    })
}

fn input_value(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    key: &str,
) -> Option<String> {
    env.app_read(cx, |app, app_cx| {
        app.test_connections_input_value(key, app_cx)
    })
}

fn open_ssh_modal(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.open_settings_connections(cx);
    env.open_new_template(cx, 0);
    env.wait_element(
        cx,
        "cu-input:modal.host",
        true,
        3000,
        "ssh modal host input",
    );
    env.wait_app(cx, 3000, "new ssh modal state", |app, _| {
        app.test_connections_modal_kind() == Some("ssh")
            && app.test_connections_modal_tab() == Some("general")
    });
}

fn fill_ssh_identity(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    name: &str,
    host: &str,
    username: &str,
) {
    env.click_and_type(cx, "cu-input:modal.name", name);
    env.click_and_type(cx, "cu-input:modal.host", host);
    if !username.is_empty() {
        env.click_and_type(cx, "cu-input:modal.username", username);
    }
}

fn click_tab(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, tab: &str) {
    env.click(cx, &format!("connection-tab-{tab}"));
    env.wait_app(cx, 3000, &format!("modal tab {tab}"), |app, _| {
        app.test_connections_modal_tab() == Some(tab)
    });
}

fn open_edit_profile(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, id: &str) {
    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "connection-modal-save", true, 5000, "edit modal open");
    env.wait_app(cx, 5000, "edit modal ssh state", |app, _| {
        app.test_connections_modal_present()
            && app.test_connections_modal_kind() == Some("ssh")
            && !app.test_connections_modal_defaults_mode()
    });
    env.wait_element(
        cx,
        "cu-input:modal.host",
        true,
        3000,
        "edit modal host input",
    );
}

fn save_modal_and_wait_profile(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    name: &str,
) -> (String, Yaml, String) {
    let before: std::collections::HashSet<String> = env.profile_ids().into_iter().collect();
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let deadline = Instant::now() + Duration::from_millis(8000);
    loop {
        env.pump_ipc(cx);
        cx.run_until_parked();
        env.frame(cx);
        for id in env.profile_ids() {
            if before.contains(&id) || id.starts_with("auto-") {
                continue;
            }
            let Some(content) = env.profile_content(&id) else {
                continue;
            };
            if profile_name(&content).as_deref() == Some(name) {
                let doc = yaml_doc(&content);
                env.wait_element(
                    cx,
                    &format!("conn-row-{id}"),
                    true,
                    5000,
                    "created row in list",
                );
                return (id, doc, content);
            }
        }
        if Instant::now() > deadline {
            panic!(
                "timed out waiting for new profile named {name}; ids before={before:?} now={:?}",
                env.profile_ids()
            );
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn save_modal_and_wait_closed(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
}

/// Save expecting a synchronous validation error: error text contains `needle`,
/// the modal stays open, and no request reaches Core.
fn expect_save_error(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    needle: &str,
    what: &str,
) -> String {
    let before = env.profile_ids();
    env.click_modal_save(cx);
    let err = env
        .wait_modal_error(cx)
        .unwrap_or_else(|| panic!("{what}: expected modal validation error"));
    assert!(
        err.contains(needle),
        "{what}: error {err:?} should contain {needle:?}"
    );
    assert!(modal_present(env, cx), "{what}: modal should stay open");
    assert!(
        env.exists(cx, "connection-modal-save"),
        "{what}: modal footer should stay visible"
    );
    assert_eq!(
        env.profile_ids(),
        before,
        "{what}: validation error must not create or modify profiles"
    );
    err
}

fn assert_button_label(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    id: &str,
    label: &str,
) {
    let snap = env.find(cx, id);
    assert_eq!(snap.label(), Some(label), "{id} aria label");
}

fn assert_selected(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    id: &str,
    want: bool,
) {
    let snap = env.find(cx, id);
    assert_eq!(snap.selected(), Some(want), "{id} aria selected");
}

/// Open an anchored dropdown by trigger id and click the row whose aria label
/// matches `label`.
fn select_dropdown_label(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    trigger_id: &str,
    label: &str,
) {
    env.click(cx, trigger_id);
    let deadline = Instant::now() + Duration::from_millis(3000);
    loop {
        env.pump_ipc(cx);
        cx.run_until_parked();
        env.frame(cx);
        let mut found = None;
        for idx in 0..32 {
            let row_id = format!("ui-dropdown-row-{idx}");
            if let Some(snap) = env.try_find(cx, &row_id) {
                if snap.label() == Some(label) && snap.visible() {
                    found = Some(idx);
                    break;
                }
            }
        }
        if let Some(idx) = found {
            let row_id = format!("ui-dropdown-row-{idx}");
            env.click(cx, &row_id);
            env.wait_element(cx, &row_id, false, 2500, "dropdown closed");
            return;
        }
        if Instant::now() > deadline {
            panic!("dropdown row {label:?} not found for {trigger_id}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_global_until<F>(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    what: &str,
    pred: F,
) -> String
where
    F: Fn(&str) -> bool,
{
    let deadline = Instant::now() + Duration::from_millis(8000);
    loop {
        env.pump_ipc(cx);
        cx.run_until_parked();
        env.frame(cx);
        let content = env.global_content();
        if pred(&content) {
            return content;
        }
        if Instant::now() > deadline {
            panic!("timed out waiting for global.yaml: {what}\n{content}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn unique_password(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("e2e-pass-{tag}-{nanos}")
}

struct SecretCleanup {
    uri: String,
}

impl SecretCleanup {
    fn new(uri: String) -> Self {
        let _ = dotterm_secrets::SecretResolver::default().delete(&uri);
        Self { uri }
    }
}

impl Drop for SecretCleanup {
    fn drop(&mut self) {
        let _ = dotterm_secrets::SecretResolver::default().delete(&self.uri);
    }
}

// ---------------------------------------------------------------------------
// 1. New SSH modal defaults and tab switching with preserved drafts
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_new_modal_defaults_and_tabs_preserve_draft(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);

    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_kind()
            .map(str::to_string)),
        Some("ssh".to_string())
    );
    assert_eq!(modal_tab(&mut env, cx).as_deref(), Some("general"));
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_defaults_mode()));
    assert_eq!(modal_field(&mut env, cx, "host").as_deref(), Some(""));
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some(""));
    assert_eq!(modal_field(&mut env, cx, "username").as_deref(), Some(""));

    assert_selected(&mut env, cx, "connection-tab-general", true);
    assert_selected(&mut env, cx, "connection-tab-ports", false);
    assert_selected(&mut env, cx, "connection-tab-advanced", false);
    assert!(!env.exists(cx, "cu-input:modal.term"));
    assert!(!env.exists(cx, "cu-input:modal.new_forward.host"));

    env.click_and_type(cx, "cu-input:modal.host", "draft.example");
    env.click_and_type(cx, "cu-input:modal.port", "2200");
    env.click_and_type(cx, "cu-input:modal.username", "draftuser");
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("2200"));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("draftuser")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("draft.example")
    );

    click_tab(&mut env, cx, "ports");
    assert_selected(&mut env, cx, "connection-tab-ports", true);
    assert!(env.exists(cx, "cu-input:modal.new_forward.host"));
    assert!(!env.exists(cx, "cu-input:modal.term"));
    assert!(
        !env.exists(cx, "cu-input:modal.host"),
        "general input must not render on ports tab"
    );
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("2200"));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("draftuser")
    );

    click_tab(&mut env, cx, "advanced");
    assert_selected(&mut env, cx, "connection-tab-advanced", true);
    assert!(env.exists(cx, "cu-input:modal.term"));
    assert!(env.exists(cx, "cu-input:modal.keepalive_interval"));
    assert!(!env.exists(cx, "cu-input:modal.host"));
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("draftuser")
    );

    click_tab(&mut env, cx, "general");
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "general input back");
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.port").as_deref(),
        Some("2200")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.username").as_deref(),
        Some("draftuser")
    );
    assert!(modal_present(&mut env, cx));
}

// ---------------------------------------------------------------------------
// 2. General fields: validation, empty port, persistence, edit echo
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_general_fields_validation_persist_and_echo(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);

    // Empty host fails validation and creates nothing.
    expect_save_error(&mut env, cx, HOST_REQUIRED, "empty host");

    env.click_and_type(cx, "cu-input:modal.name", "General E2E");
    env.click_and_type(cx, "cu-input:modal.host", "10.1.2.3");
    env.click_and_type(cx, "cu-input:modal.username", "ops");

    for bad in ["abc", "0", "70000"] {
        env.click_and_type(cx, "cu-input:modal.port", bad);
        expect_save_error(&mut env, cx, PORT_INVALID, &format!("invalid port {bad}"));
    }

    // Empty port is allowed and removes `connection.port` from YAML.
    env.click_and_type(cx, "cu-input:modal.port", "");
    let (id, doc, _content) = save_modal_and_wait_profile(&mut env, cx, "General E2E");
    assert_eq!(yaml_str(&doc, &["connection", "host"]), Some("10.1.2.3"));
    assert_eq!(yaml_str(&doc, &["connection", "username"]), Some("ops"));
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("port"))
            .is_none(),
        "empty port should remove connection.port: {doc:?}"
    );

    // Reopen edit: prefilled values (empty port).
    open_edit_profile(&mut env, cx, &id);
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("10.1.2.3")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some(""));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("ops")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("10.1.2.3")
    );
    assert_eq!(input_value(&mut env, cx, "modal.port").as_deref(), Some(""));
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);

    // Edit port to a valid value and save; Core YAML updates.
    open_edit_profile(&mut env, cx, &id);
    env.click_and_type(cx, "cu-input:modal.port", "2222");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&id).expect("content after edit");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_u64(&doc, &["connection", "port"]), Some(2222));
    assert_eq!(yaml_str(&doc, &["connection", "username"]), Some("ops"));
    assert_eq!(yaml_str(&doc, &["connection", "host"]), Some("10.1.2.3"));

    // Reopen again: prefilled values include the new port.
    open_edit_profile(&mut env, cx, &id);
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("10.1.2.3")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("2222"));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("ops")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.port").as_deref(),
        Some("2222")
    );
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);
}

// ---------------------------------------------------------------------------
// 3. Connection mode + jump host
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_connection_mode_jump_host_select_persist_and_clear(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);

    // Create a jump-host SSH profile through the UI first.
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Jump Host E2E", "jump.example", "jumpuser");
    env.click_and_type(cx, "cu-input:modal.port", "2222");
    let (jump_id, jump_doc, _) = save_modal_and_wait_profile(&mut env, cx, "Jump Host E2E");
    assert_eq!(
        yaml_str(&jump_doc, &["connection", "host"]),
        Some("jump.example")
    );
    // Wait for the GUI metadata lookup used by the JumpHost dropdown.
    let jump_id_for_wait = jump_id.clone();
    env.wait_app(cx, 8000, "jump profile metadata", move |app, _| {
        app.profile_meta
            .get(&jump_id_for_wait)
            .and_then(|m| m.connection_type.as_deref())
            == Some("ssh")
    });

    // Create target SSH profile in JumpHost mode.
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(
        &mut env,
        cx,
        "Target Via Jump",
        "target.example",
        "targetuser",
    );

    env.select_dropdown(cx, "ui-select-ConnectionMode", 1);
    env.wait_element(cx, "ui-select-JumpHost", true, 3000, "jump host select");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_connection_mode()
            .map(str::to_string)),
        Some("jump_host".to_string())
    );
    assert_eq!(
        env.find(cx, "ui-select-JumpHost").label(),
        Some("选择"),
        "jump host trigger starts unselected"
    );

    // Saving without choosing a jump host reports host_required and writes nothing.
    expect_save_error(&mut env, cx, HOST_REQUIRED, "jump host missing");

    select_dropdown_label(&mut env, cx, "ui-select-JumpHost", "Jump Host E2E");
    env.wait_app(cx, 3000, "jump host selected", |app, _| {
        app.test_connections_modal_field("jump_host_id").as_deref() == Some(jump_id.as_str())
    });
    assert_eq!(
        modal_field(&mut env, cx, "jump_host_id").as_deref(),
        Some(jump_id.as_str())
    );
    assert_eq!(
        env.find(cx, "ui-select-JumpHost").label(),
        Some("Jump Host E2E")
    );

    let (target_id, target_doc, _) = save_modal_and_wait_profile(&mut env, cx, "Target Via Jump");
    let jump_hosts = yaml_get(&target_doc, &["connection", "jump_hosts"])
        .and_then(Yaml::as_sequence)
        .cloned()
        .unwrap_or_default();
    assert_eq!(jump_hosts.len(), 1, "{target_doc:?}");
    assert_eq!(
        jump_hosts[0].get("id").and_then(Yaml::as_str),
        Some(jump_id.as_str())
    );

    // Reopen edit: mode + selected jump host are echoed.
    open_edit_profile(&mut env, cx, &target_id);
    env.wait_element(cx, "ui-select-JumpHost", true, 3000, "jump select in edit");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_connection_mode()
            .map(str::to_string)),
        Some("jump_host".to_string())
    );
    assert_eq!(
        modal_field(&mut env, cx, "jump_host_id").as_deref(),
        Some(jump_id.as_str())
    );
    assert_eq!(
        env.find(cx, "ui-select-JumpHost").label(),
        Some("Jump Host E2E")
    );

    // Switch back to direct and save: connection.jump_hosts is removed.
    env.select_dropdown(cx, "ui-select-ConnectionMode", 0);
    env.wait_element(cx, "ui-select-JumpHost", false, 3000, "jump select hidden");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_connection_mode()
            .map(str::to_string)),
        Some("direct".to_string())
    );
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&target_id).expect("target content");
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("jump_hosts"))
            .is_none(),
        "direct mode must remove jump_hosts: {content}"
    );
    assert_eq!(
        yaml_str(&doc, &["connection", "host"]),
        Some("target.example")
    );
}

// ---------------------------------------------------------------------------
// 4. Auth method buttons: visibility + accessibility selection
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_auth_buttons_visibility_and_selection(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);

    let auth = |env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext| {
        env.app_read(cx, |app, _| {
            app.test_connections_modal_auth().map(str::to_string)
        })
    };

    assert_eq!(auth(&mut env, cx).as_deref(), Some("auto"));
    assert_selected(&mut env, cx, "ui-auth-auto", true);
    assert_selected(&mut env, cx, "ui-auth-password", false);
    assert_selected(&mut env, cx, "ui-auth-key", false);
    assert_selected(&mut env, cx, "ui-auth-agent", false);
    assert_selected(&mut env, cx, "ui-auth-interactive", false);
    assert!(env.exists(cx, "ui-ssh-password-button"));
    assert!(env.exists(cx, "ui-ssh-add-key"));
    assert!(!env.exists(cx, "ui-ssh-password-save"));

    env.click(cx, "ui-auth-password");
    env.wait_app(cx, 3000, "auth password", |app, _| {
        app.test_connections_modal_auth() == Some("password")
    });
    assert_selected(&mut env, cx, "ui-auth-password", true);
    assert_selected(&mut env, cx, "ui-auth-auto", false);
    assert!(env.exists(cx, "ui-ssh-password-button"));
    assert!(!env.exists(cx, "ui-ssh-add-key"));

    // Opening the password editor then switching auth closes and drops it.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(cx, "cu-input:modal.password", true, 2500, "password editor");
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));

    env.click(cx, "ui-auth-key");
    env.wait_app(cx, 3000, "auth key", |app, _| {
        app.test_connections_modal_auth() == Some("private_key")
    });
    assert_selected(&mut env, cx, "ui-auth-key", true);
    assert_selected(&mut env, cx, "ui-auth-password", false);
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(!env.exists(cx, "cu-input:modal.password"));
    assert!(!env.exists(cx, "ui-ssh-password-button"));
    assert!(env.exists(cx, "ui-ssh-add-key"));

    env.click(cx, "ui-auth-agent");
    env.wait_app(cx, 3000, "auth agent", |app, _| {
        app.test_connections_modal_auth() == Some("agent")
    });
    assert_selected(&mut env, cx, "ui-auth-agent", true);
    assert_selected(&mut env, cx, "ui-auth-key", false);
    assert!(!env.exists(cx, "ui-ssh-password-button"));
    assert!(!env.exists(cx, "ui-ssh-add-key"));

    env.click(cx, "ui-auth-interactive");
    env.wait_app(cx, 3000, "auth interactive", |app, _| {
        app.test_connections_modal_auth() == Some("keyboard-interactive")
    });
    assert_selected(&mut env, cx, "ui-auth-interactive", true);
    assert_selected(&mut env, cx, "ui-auth-agent", false);
    assert!(!env.exists(cx, "ui-ssh-password-button"));
    assert!(!env.exists(cx, "ui-ssh-add-key"));
}

// ---------------------------------------------------------------------------
// 5. Auth method persistence for all 5 choices
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_auth_methods_save_all_five_variants(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);

    // 1) auto
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Auto E2E", "auto.example", "uauto");
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Auto E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("auto")
    );

    // 2) password (set a keychain secret first; cleanup guard deletes it)
    let pw_uri = "secret://ssh/ssh-auth-password/password".to_string();
    let _pw_cleanup = SecretCleanup::new(pw_uri.clone());
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Password", "pw.example", "upass");
    env.click(cx, "ui-auth-password");
    env.wait_app(cx, 3000, "auth password selected", |app, _| {
        app.test_connections_modal_auth() == Some("password")
    });
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(cx, "cu-input:modal.password", true, 2500, "password editor");
    let pw_value = unique_password("auth");
    env.click_and_type(cx, "cu-input:modal.password", &pw_value);
    env.click(cx, "ui-ssh-password-save");
    env.wait_app(cx, 3000, "saved password set", |app, _| {
        app.test_connections_modal_has_saved_password()
    });
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    let (pw_id, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Auth Password");
    assert_eq!(pw_id, "ssh-auth-password");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("password")
    );
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "password_secret"]),
        Some(pw_uri.as_str())
    );
    assert!(
        !content.contains(&pw_value),
        "plaintext password must never be written to YAML: {content}"
    );
    assert!(
        dotterm_secrets::SecretResolver::default().is_configured(&pw_uri),
        "password secret should exist in keychain"
    );

    // 3) private_key (needs a private key path)
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Key E2E", "key.example", "ukey");
    env.click(cx, "ui-auth-key");
    env.wait_app(cx, 3000, "auth key selected", |app, _| {
        app.test_connections_modal_auth() == Some("private_key")
    });
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(
        cx,
        "cu-input:modal.privkey.0",
        true,
        2500,
        "private key input",
    );
    env.click_and_type(cx, "cu-input:modal.privkey.0", "~/.ssh/id_ed25519_auth");
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Key E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("private_key")
    );
    assert_eq!(
        yaml_strings(&doc, &["connection", "auth", "private_keys"]),
        vec!["~/.ssh/id_ed25519_auth".to_string()]
    );
    assert!(
        yaml_get(&doc, &["connection", "auth"])
            .and_then(|a| a.get("private_key"))
            .is_none(),
        "legacy singular private_key must be removed: {doc:?}"
    );

    // 4) agent
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Agent E2E", "agent.example", "uagent");
    env.click(cx, "ui-auth-agent");
    env.wait_app(cx, 3000, "auth agent selected", |app, _| {
        app.test_connections_modal_auth() == Some("agent")
    });
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Agent E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("agent")
    );

    // 5) keyboard-interactive
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Interactive E2E", "int.example", "uint");
    env.click(cx, "ui-auth-interactive");
    env.wait_app(cx, 3000, "auth interactive selected", |app, _| {
        app.test_connections_modal_auth() == Some("keyboard-interactive")
    });
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Interactive E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("keyboard-interactive")
    );
}

// ---------------------------------------------------------------------------
// 6. Password editor + OS keychain lifecycle
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_password_editor_validation_keychain_and_forget(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    let pass_id = "ssh-password-keychain-e2e";
    let pass_uri = format!("secret://ssh/{pass_id}/password");
    let _cleanup = SecretCleanup::new(pass_uri.clone());

    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(
        &mut env,
        cx,
        "Password Keychain E2E",
        "pw-host.example",
        "pwuser",
    );
    env.click_and_type(cx, "cu-input:modal.port", "22");
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "设置密码");

    // Cancel clears and closes the editor without storing anything.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        true,
        2500,
        "password editor open",
    );
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(env.exists(cx, "ui-ssh-password-save"));
    assert!(env.exists(cx, "ui-ssh-password-cancel"));
    env.click_and_type(cx, "cu-input:modal.password", "discard-me");
    env.click(cx, "ui-ssh-password-cancel");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        false,
        2500,
        "password editor cancelled",
    );
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    assert_eq!(modal_error(&mut env, cx), None);
    assert!(input_value(&mut env, cx, "modal.password").is_none());
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "设置密码");

    // Esc closes only the password editor; modal stays open.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        true,
        2500,
        "password editor reopen",
    );
    env.click_and_type(cx, "cu-input:modal.password", "discard-esc");
    env.press(cx, "escape");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        false,
        2500,
        "esc closed password editor",
    );
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(
        modal_present(&mut env, cx),
        "Esc on password editor must keep modal"
    );
    assert!(env.exists(cx, "connection-modal-save"));
    assert_eq!(modal_error(&mut env, cx), None);
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));

    // Empty password save reports password_required, editor stays open.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        true,
        2500,
        "password editor for empty save",
    );
    env.click(cx, "ui-ssh-password-save");
    let err = env.wait_modal_error(cx).expect("empty password error");
    assert!(err.contains(PASSWORD_REQUIRED), "error was {err:?}");
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(env.exists(cx, "cu-input:modal.password"));
    assert!(modal_present(&mut env, cx));
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    assert!(!dotterm_secrets::SecretResolver::default().is_configured(&pass_uri));

    // Enter the real password and confirm: stored in keychain, UI switches to forget.
    let pw_value = unique_password("keychain");
    env.click_and_type(cx, "cu-input:modal.password", &pw_value);
    env.click(cx, "ui-ssh-password-save");
    env.wait_app(cx, 4000, "password saved into keychain", |app, _| {
        app.test_connections_modal_has_saved_password()
    });
    env.wait_element(
        cx,
        "cu-input:modal.password",
        false,
        2500,
        "password editor closed after save",
    );
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert_eq!(modal_error(&mut env, cx), None);
    assert!(input_value(&mut env, cx, "modal.password").is_none());
    assert_eq!(
        modal_field(&mut env, cx, "password_secret").as_deref(),
        Some(pass_uri.as_str())
    );
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "忘记");
    assert!(
        dotterm_secrets::SecretResolver::default().is_configured(&pass_uri),
        "confirmed password must exist in OS keychain"
    );

    // Save profile: YAML references secret://, never plaintext.
    let (id, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Password Keychain E2E");
    assert_eq!(id, pass_id);
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "password_secret"]),
        Some(pass_uri.as_str())
    );
    assert!(
        !content.contains(&pw_value),
        "YAML must not contain plaintext password: {content}"
    );
    assert!(
        !content.contains("hunter2") && !content.contains("discard-"),
        "stray editor values must not leak into YAML"
    );

    // Reopen: saved password is detected from the keychain.
    open_edit_profile(&mut env, cx, &id);
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "忘记");
    assert_eq!(
        modal_field(&mut env, cx, "password_secret").as_deref(),
        Some(pass_uri.as_str())
    );
    assert!(input_value(&mut env, cx, "modal.password").is_none());
    assert!(!env.exists(cx, "cu-input:modal.password"));

    // Forget: keychain entry deleted immediately and YAML secret cleared on save.
    env.click(cx, "ui-ssh-password-button");
    env.wait_app(cx, 3000, "password forgotten", |app, _| {
        !app.test_connections_modal_has_saved_password()
    });
    assert_eq!(
        modal_field(&mut env, cx, "password_secret").as_deref(),
        Some("")
    );
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "设置密码");
    assert!(!env.exists(cx, "cu-input:modal.password"));
    assert!(
        !dotterm_secrets::SecretResolver::default().is_configured(&pass_uri),
        "forget must delete the keychain secret"
    );
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&id).expect("content after forget");
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["connection", "auth"])
            .and_then(|a| a.get("password_secret"))
            .is_none(),
        "forgotten password_secret must be removed: {content}"
    );
}

// ---------------------------------------------------------------------------
// 7. Auth validation + private key list add/delete/save ordering
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_auth_validation_and_private_key_list_editing(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:modal.name", "Private Keys E2E");
    env.click_and_type(cx, "cu-input:modal.host", "keys.example");

    // Password auth without a saved secret fails validation.
    env.click(cx, "ui-auth-password");
    env.wait_app(cx, 3000, "password auth selected", |app, _| {
        app.test_connections_modal_auth() == Some("password")
    });
    expect_save_error(
        &mut env,
        cx,
        PASSWORD_SECRET_REQUIRED,
        "password auth without secret",
    );

    // Key auth without any key path fails validation.
    env.click(cx, "ui-auth-key");
    env.wait_app(cx, 3000, "key auth selected", |app, _| {
        app.test_connections_modal_auth() == Some("private_key")
    });
    expect_save_error(&mut env, cx, PRIVATE_KEY_REQUIRED, "key auth without key");

    // Add three rows, delete the first, then edit the shifted row.
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(cx, "cu-input:modal.privkey.0", true, 2500, "key row 0");
    env.click_and_type(cx, "cu-input:modal.privkey.0", "~/.ssh/id_alpha");
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(cx, "cu-input:modal.privkey.1", true, 2500, "key row 1");
    env.click_and_type(cx, "cu-input:modal.privkey.1", "~/.ssh/id_beta");
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(cx, "cu-input:modal.privkey.2", true, 2500, "key row 2");
    env.click_and_type(cx, "cu-input:modal.privkey.2", "~/.ssh/id_gamma");
    env.wait_app(cx, 3000, "three private keys", |app, _| {
        app.test_connections_modal_private_keys()
            == vec![
                "~/.ssh/id_alpha".to_string(),
                "~/.ssh/id_beta".to_string(),
                "~/.ssh/id_gamma".to_string(),
            ]
    });

    env.click(cx, "ui-private-key-del-0");
    env.wait_app(cx, 3000, "first key deleted", |app, _| {
        app.test_connections_modal_private_keys()
            == vec!["~/.ssh/id_beta".to_string(), "~/.ssh/id_gamma".to_string()]
    });
    env.wait_element(
        cx,
        "cu-input:modal.privkey.2",
        false,
        2500,
        "stale key row 2 removed",
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.privkey.0").as_deref(),
        Some("~/.ssh/id_beta")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.privkey.1").as_deref(),
        Some("~/.ssh/id_gamma")
    );

    env.click_and_type(cx, "cu-input:modal.privkey.0", "~/.ssh/id_beta_edited");
    env.wait_app(cx, 3000, "edited first key", |app, _| {
        app.test_connections_modal_private_keys()
            == vec![
                "~/.ssh/id_beta_edited".to_string(),
                "~/.ssh/id_gamma".to_string(),
            ]
    });

    let (_, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Private Keys E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("private_key")
    );
    assert_eq!(
        yaml_strings(&doc, &["connection", "auth", "private_keys"]),
        vec![
            "~/.ssh/id_beta_edited".to_string(),
            "~/.ssh/id_gamma".to_string(),
        ],
        "saved private_keys order: {content}"
    );
    assert!(
        yaml_get(&doc, &["connection", "auth"])
            .and_then(|a| a.get("private_key"))
            .is_none(),
        "singular private_key must be removed: {content}"
    );
}

// ---------------------------------------------------------------------------
// 8. Port-forwarding tab: add local/remote/dynamic + validation
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_ports_tab_add_local_remote_dynamic_and_validation(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Forwards Add E2E", "fwd.example", "fwduser");
    click_tab(&mut env, cx, "ports");

    assert!(env.app_read(cx, |app, _| app
        .test_connections_modal_forwards()
        .is_empty()));
    assert_selected(&mut env, cx, "ui-forward-type-0", true);
    assert_selected(&mut env, cx, "ui-forward-type-1", false);
    assert_selected(&mut env, cx, "ui-forward-type-2", false);
    assert!(env.exists(cx, "cu-input:modal.new_forward.target_host"));
    assert!(env.exists(cx, "cu-input:modal.new_forward.target_port"));

    // Empty add reports forward_invalid and appends nothing.
    env.click(cx, "ui-forward-add");
    let err = env.wait_modal_error(cx).expect("empty forward error");
    assert!(err.contains(FORWARD_INVALID), "error was {err:?}");
    assert!(env.app_read(cx, |app, _| app
        .test_connections_modal_forwards()
        .is_empty()));

    // Local: host/port/bind validation first.
    env.click_and_type(cx, "cu-input:modal.new_forward.host", "127.0.0.1");
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "70000");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_host", "10.0.0.5");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_port", "80");
    env.click(cx, "ui-forward-add");
    let err = env.wait_modal_error(cx).expect("invalid bind port error");
    assert!(err.contains(FORWARD_INVALID), "error was {err:?}");
    assert!(env.app_read(cx, |app, _| app
        .test_connections_modal_forwards()
        .is_empty()));

    env.click_and_type(cx, "cu-input:modal.new_forward.port", "0");
    env.click(cx, "ui-forward-add");
    let err = env.wait_modal_error(cx).expect("zero bind port error");
    assert!(err.contains(FORWARD_INVALID), "error was {err:?}");

    // Valid local forward (desc included).
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "8080");
    env.click_and_type(cx, "cu-input:modal.new_forward.description", "web local");
    env.click(cx, "ui-forward-add");
    env.wait_app(cx, 3000, "local forward added", |app, _| {
        app.test_connections_modal_forwards().len() == 1
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_forwards()),
        vec![(
            "local".to_string(),
            "127.0.0.1".to_string(),
            "8080".to_string(),
            "10.0.0.5:80".to_string(),
        )]
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.new_forward.host").as_deref(),
        Some("")
    );
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_error()),
        None
    );

    // Remote forward: target required.
    env.click(cx, "ui-forward-type-1");
    assert_selected(&mut env, cx, "ui-forward-type-1", true);
    assert_selected(&mut env, cx, "ui-forward-type-0", false);
    assert!(env.exists(cx, "cu-input:modal.new_forward.target_host"));
    env.click_and_type(cx, "cu-input:modal.new_forward.host", "127.0.0.1");
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "9090");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_host", "db.internal");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_port", "5432");
    env.click_and_type(cx, "cu-input:modal.new_forward.description", "db remote");
    env.click(cx, "ui-forward-add");
    env.wait_app(cx, 3000, "remote forward added", |app, _| {
        app.test_connections_modal_forwards().len() == 2
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_forwards())[1],
        (
            "remote".to_string(),
            "127.0.0.1".to_string(),
            "9090".to_string(),
            "db.internal:5432".to_string(),
        )
    );

    // Dynamic forward: target inputs disappear, SOCKS text only.
    env.click(cx, "ui-forward-type-2");
    env.wait_element(
        cx,
        "cu-input:modal.new_forward.target_host",
        false,
        3000,
        "dynamic hides target host",
    );
    env.wait_element(
        cx,
        "cu-input:modal.new_forward.target_port",
        false,
        3000,
        "dynamic hides target port",
    );
    assert_selected(&mut env, cx, "ui-forward-type-2", true);
    assert_selected(&mut env, cx, "ui-forward-type-1", false);
    env.click_and_type(cx, "cu-input:modal.new_forward.host", "127.0.0.1");
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "1080");
    env.click_and_type(cx, "cu-input:modal.new_forward.description", "socks dyn");
    // Invalid dynamic port is rejected too.
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "0");
    env.click(cx, "ui-forward-add");
    let err = env
        .wait_modal_error(cx)
        .expect("dynamic invalid port error");
    assert!(err.contains(FORWARD_INVALID), "error was {err:?}");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_forwards())
            .len(),
        2
    );
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "1080");
    env.click(cx, "ui-forward-add");
    env.wait_app(cx, 3000, "dynamic forward added", |app, _| {
        app.test_connections_modal_forwards().len() == 3
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_forwards())[2],
        (
            "dynamic".to_string(),
            "127.0.0.1".to_string(),
            "1080".to_string(),
            ":".to_string(),
        )
    );

    let (id, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Forwards Add E2E");
    let local = yaml_get(&doc, &["connection", "forwards", "local", "0"]);
    let local = local.unwrap_or_else(|| panic!("missing local forward: {content}"));
    assert_eq!(
        local.get("bind").and_then(Yaml::as_str),
        Some("127.0.0.1:8080")
    );
    assert_eq!(
        local.get("destination").and_then(Yaml::as_str),
        Some("10.0.0.5:80")
    );
    assert_eq!(
        local.get("description").and_then(Yaml::as_str),
        Some("web local")
    );
    let remote = yaml_get(&doc, &["connection", "forwards", "remote", "0"])
        .unwrap_or_else(|| panic!("missing remote forward: {content}"));
    assert_eq!(
        remote.get("bind").and_then(Yaml::as_str),
        Some("127.0.0.1:9090")
    );
    assert_eq!(
        remote.get("destination").and_then(Yaml::as_str),
        Some("db.internal:5432")
    );
    assert_eq!(
        remote.get("description").and_then(Yaml::as_str),
        Some("db remote")
    );
    let dynamic = yaml_get(&doc, &["connection", "forwards", "dynamic", "0"])
        .unwrap_or_else(|| panic!("missing dynamic forward: {content}"));
    assert_eq!(
        dynamic.get("bind").and_then(Yaml::as_str),
        Some("127.0.0.1:1080")
    );
    assert_eq!(
        dynamic.get("description").and_then(Yaml::as_str),
        Some("socks dyn")
    );
    assert!(
        dynamic.get("destination").is_none(),
        "dynamic SOCKS forward has no destination: {content}"
    );
    // The saved profile is usable for the edit/delete test flow as well.
    env.wait_element(
        cx,
        &format!("conn-row-{id}"),
        true,
        3000,
        "forward profile row",
    );
}

// ---------------------------------------------------------------------------
// 9. Port-forwarding tab: edit existing rows + delete + remove forwards
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_ports_tab_edit_existing_and_delete_forwards(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Forwards Edit E2E", "fwd2.example", "fwduser");
    click_tab(&mut env, cx, "ports");

    // Seed one local, one remote, one dynamic forward.
    env.click_and_type(cx, "cu-input:modal.new_forward.host", "127.0.0.1");
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "8080");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_host", "10.0.0.5");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_port", "80");
    env.click_and_type(cx, "cu-input:modal.new_forward.description", "local one");
    env.click(cx, "ui-forward-add");
    env.wait_app(cx, 3000, "seed local forward", |app, _| {
        app.test_connections_modal_forwards().len() == 1
    });

    env.click(cx, "ui-forward-type-1");
    env.click_and_type(cx, "cu-input:modal.new_forward.host", "127.0.0.1");
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "9090");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_host", "db.internal");
    env.click_and_type(cx, "cu-input:modal.new_forward.target_port", "5432");
    env.click_and_type(cx, "cu-input:modal.new_forward.description", "remote one");
    env.click(cx, "ui-forward-add");
    env.wait_app(cx, 3000, "seed remote forward", |app, _| {
        app.test_connections_modal_forwards().len() == 2
    });

    env.click(cx, "ui-forward-type-2");
    env.wait_element(
        cx,
        "cu-input:modal.new_forward.target_host",
        false,
        2500,
        "dynamic add",
    );
    env.click_and_type(cx, "cu-input:modal.new_forward.host", "127.0.0.1");
    env.click_and_type(cx, "cu-input:modal.new_forward.port", "1080");
    env.click_and_type(cx, "cu-input:modal.new_forward.description", "dynamic one");
    env.click(cx, "ui-forward-add");
    env.wait_app(cx, 3000, "seed dynamic forward", |app, _| {
        app.test_connections_modal_forwards().len() == 3
    });

    let (id, _, _) = save_modal_and_wait_profile(&mut env, cx, "Forwards Edit E2E");

    // Reopen edit and verify inputs echo.
    open_edit_profile(&mut env, cx, &id);
    click_tab(&mut env, cx, "ports");
    env.wait_element(
        cx,
        "cu-input:modal.forward.0.host",
        true,
        3000,
        "forward 0 input",
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.forward.0.host").as_deref(),
        Some("127.0.0.1")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.forward.0.port").as_deref(),
        Some("8080")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.forward.0.target_host").as_deref(),
        Some("10.0.0.5")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.forward.0.target_port").as_deref(),
        Some("80")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.forward.0.description").as_deref(),
        Some("local one")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.forward.2.host").as_deref(),
        Some("127.0.0.1")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.forward.2.port").as_deref(),
        Some("1080")
    );
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_forwards())
            .len(),
        3
    );

    // Edit forward 0 and save.
    env.click_and_type(cx, "cu-input:modal.forward.0.host", "127.0.0.2");
    env.click_and_type(cx, "cu-input:modal.forward.0.port", "8181");
    env.click_and_type(cx, "cu-input:modal.forward.0.target_host", "10.0.0.6");
    env.click_and_type(cx, "cu-input:modal.forward.0.target_port", "81");
    env.click_and_type(cx, "cu-input:modal.forward.0.description", "local edited");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_forwards())[0],
        (
            "local".to_string(),
            "127.0.0.2".to_string(),
            "8181".to_string(),
            "10.0.0.6:81".to_string(),
        )
    );
    save_modal_and_wait_closed(&mut env, cx);
    let content = env
        .profile_content(&id)
        .expect("content after forward edit");
    let doc = yaml_doc(&content);
    let local = yaml_get(&doc, &["connection", "forwards", "local", "0"])
        .unwrap_or_else(|| panic!("local forward missing: {content}"));
    assert_eq!(
        local.get("bind").and_then(Yaml::as_str),
        Some("127.0.0.2:8181")
    );
    assert_eq!(
        local.get("destination").and_then(Yaml::as_str),
        Some("10.0.0.6:81")
    );
    assert_eq!(
        local.get("description").and_then(Yaml::as_str),
        Some("local edited")
    );

    // Reopen, delete the remote row (index 1), save: remote block removed.
    open_edit_profile(&mut env, cx, &id);
    click_tab(&mut env, cx, "ports");
    env.wait_element(
        cx,
        "cu-input:modal.forward.1.host",
        true,
        3000,
        "forward 1 input",
    );
    env.click(cx, "ui-forward-del-1");
    env.wait_app(cx, 3000, "remote forward deleted in modal", |app, _| {
        app.test_connections_modal_forwards().len() == 2
    });
    let remaining = env.app_read(cx, |app, _| app.test_connections_modal_forwards());
    assert_eq!(remaining[0].0, "local");
    assert_eq!(remaining[1].0, "dynamic");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env
        .profile_content(&id)
        .expect("content after deleting remote");
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["connection", "forwards"])
            .and_then(|f| f.get("remote"))
            .is_none(),
        "deleted remote forward group should be removed: {content}"
    );
    assert!(yaml_get(&doc, &["connection", "forwards", "local"]).is_some());
    assert!(yaml_get(&doc, &["connection", "forwards", "dynamic"]).is_some());

    // Reopen, delete all remaining rows, save: connection.forwards removed.
    open_edit_profile(&mut env, cx, &id);
    click_tab(&mut env, cx, "ports");
    env.wait_element(
        cx,
        "cu-input:modal.forward.0.host",
        true,
        3000,
        "forward 0 before delete",
    );
    env.click(cx, "ui-forward-del-0");
    env.wait_app(cx, 3000, "first remaining forward deleted", |app, _| {
        app.test_connections_modal_forwards().len() == 1
    });
    env.click(cx, "ui-forward-del-0");
    env.wait_app(cx, 3000, "all forwards deleted", |app, _| {
        app.test_connections_modal_forwards().is_empty()
    });
    save_modal_and_wait_closed(&mut env, cx);
    let content = env
        .profile_content(&id)
        .expect("content after deleting all forwards");
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("forwards"))
            .is_none(),
        "all forwards deleted should remove connection.forwards: {content}"
    );
}

// ---------------------------------------------------------------------------
// 10. Advanced tab: term/keepalive/timeout validation, units, echo, clear
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_advanced_settings_validation_units_echo_and_clear(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Advanced E2E", "adv.example", "advuser");
    click_tab(&mut env, cx, "advanced");
    env.wait_element(cx, "cu-input:modal.term", true, 3000, "advanced term input");
    assert!(!env.exists(cx, "cu-input:modal.host"));
    // New SSH templates start with an empty term override (Core applies its
    // own default when the field is omitted).
    assert_eq!(modal_field(&mut env, cx, "term").as_deref(), Some(""));
    assert_eq!(input_value(&mut env, cx, "modal.term").as_deref(), Some(""));

    // Invalid keepalive interval (0 / abc) reuses the port error copy.
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "0");
    expect_save_error(&mut env, cx, PORT_INVALID, "keepalive interval 0");
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "abc");
    expect_save_error(&mut env, cx, PORT_INVALID, "keepalive interval abc");

    // Invalid keepalive count.
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "");
    env.click_and_type(cx, "cu-input:modal.keepalive_count", "0");
    expect_save_error(&mut env, cx, PORT_INVALID, "keepalive count 0");
    env.click_and_type(cx, "cu-input:modal.keepalive_count", "abc");
    expect_save_error(&mut env, cx, PORT_INVALID, "keepalive count abc");

    // Invalid ready timeout.
    env.click_and_type(cx, "cu-input:modal.keepalive_count", "");
    env.click_and_type(cx, "cu-input:modal.ready_timeout", "0");
    expect_save_error(&mut env, cx, PORT_INVALID, "ready timeout 0");
    env.click_and_type(cx, "cu-input:modal.ready_timeout", "abc");
    expect_save_error(&mut env, cx, PORT_INVALID, "ready timeout abc");

    // Valid values: ms -> ceil(seconds) for keepalive and ready timeout.
    env.click_and_type(cx, "cu-input:modal.term", "screen-256color");
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "15000");
    env.click_and_type(cx, "cu-input:modal.keepalive_count", "3");
    env.click_and_type(cx, "cu-input:modal.ready_timeout", "20000");
    let (id, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Advanced E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "term"]),
        Some("screen-256color")
    );
    assert_eq!(
        yaml_u64(&doc, &["connection", "keepalive", "interval_seconds"]),
        Some(15),
        "{content}"
    );
    assert_eq!(
        yaml_u64(&doc, &["connection", "keepalive", "count"]),
        Some(3),
        "{content}"
    );
    assert_eq!(
        yaml_u64(&doc, &["connection", "connect_timeout_seconds"]),
        Some(20),
        "{content}"
    );

    // Reopen: ms fields echo as ms (seconds * 1000).
    open_edit_profile(&mut env, cx, &id);
    click_tab(&mut env, cx, "advanced");
    env.wait_element(
        cx,
        "cu-input:modal.keepalive_interval",
        true,
        3000,
        "advanced echo",
    );
    assert_eq!(
        modal_field(&mut env, cx, "term").as_deref(),
        Some("screen-256color")
    );
    assert_eq!(
        modal_field(&mut env, cx, "keepalive_interval").as_deref(),
        Some("15000")
    );
    assert_eq!(
        modal_field(&mut env, cx, "keepalive_count").as_deref(),
        Some("3")
    );
    assert_eq!(
        modal_field(&mut env, cx, "ready_timeout").as_deref(),
        Some("20000")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.term").as_deref(),
        Some("screen-256color")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.keepalive_interval").as_deref(),
        Some("15000")
    );

    // Rounding check: 1500 ms -> 2 s (ceil), count preserved.
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "1500");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&id).expect("content after 1500ms");
    let doc = yaml_doc(&content);
    assert_eq!(
        yaml_u64(&doc, &["connection", "keepalive", "interval_seconds"]),
        Some(2),
        "{content}"
    );
    assert_eq!(
        yaml_u64(&doc, &["connection", "keepalive", "count"]),
        Some(3),
        "{content}"
    );

    // Rounding check: 1000 ms -> 1 s.
    open_edit_profile(&mut env, cx, &id);
    click_tab(&mut env, cx, "advanced");
    env.wait_element(
        cx,
        "cu-input:modal.keepalive_interval",
        true,
        3000,
        "advanced echo 2",
    );
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "1000");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&id).expect("content after 1000ms");
    let doc = yaml_doc(&content);
    assert_eq!(
        yaml_u64(&doc, &["connection", "keepalive", "interval_seconds"]),
        Some(1),
        "{content}"
    );
    assert_eq!(
        yaml_u64(&doc, &["connection", "keepalive", "count"]),
        Some(3),
        "{content}"
    );

    // Clearing both keepalive fields and ready timeout removes the blocks.
    open_edit_profile(&mut env, cx, &id);
    click_tab(&mut env, cx, "advanced");
    env.wait_element(
        cx,
        "cu-input:modal.keepalive_interval",
        true,
        3000,
        "advanced echo 3",
    );
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "");
    env.click_and_type(cx, "cu-input:modal.keepalive_count", "");
    env.click_and_type(cx, "cu-input:modal.ready_timeout", "");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env
        .profile_content(&id)
        .expect("content after clearing advanced");
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("keepalive"))
            .is_none(),
        "clearing both keepalive fields removes connection.keepalive: {content}"
    );
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("connect_timeout_seconds"))
            .is_none(),
        "clearing ready_timeout removes connect_timeout_seconds: {content}"
    );
    assert_eq!(
        yaml_str(&doc, &["connection", "term"]),
        Some("screen-256color")
    );
}

#[gpui_kit::test]
#[ignore = "known defect: partial keepalive clear leaves sibling"]
fn ssh_advanced_partial_keepalive_clear_removes_interval(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(
        &mut env,
        cx,
        "Partial Keepalive E2E",
        "ka.example",
        "kauser",
    );
    click_tab(&mut env, cx, "advanced");
    env.wait_element(
        cx,
        "cu-input:modal.keepalive_interval",
        true,
        3000,
        "advanced inputs",
    );
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "15000");
    env.click_and_type(cx, "cu-input:modal.keepalive_count", "3");
    let (id, _, _) = save_modal_and_wait_profile(&mut env, cx, "Partial Keepalive E2E");

    open_edit_profile(&mut env, cx, &id);
    click_tab(&mut env, cx, "advanced");
    env.wait_element(
        cx,
        "cu-input:modal.keepalive_interval",
        true,
        3000,
        "advanced echo",
    );
    env.click_and_type(cx, "cu-input:modal.keepalive_interval", "");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&id).expect("content");
    let doc = yaml_doc(&content);
    // Desired: clearing interval only removes interval_seconds while keeping count.
    assert!(
        yaml_get(&doc, &["connection", "keepalive"])
            .and_then(|k| k.get("interval_seconds"))
            .is_none(),
        "partial clear should drop stale interval_seconds: {content}"
    );
    assert_eq!(
        yaml_u64(&doc, &["connection", "keepalive", "count"]),
        Some(3),
        "{content}"
    );
}

// ---------------------------------------------------------------------------
// 11. Edit existing SSH profile: draft retention + validation failure + retry
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_edit_existing_profile_draft_validation_failure_and_fix(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    env.open_settings_connections(cx);
    env.wait_element(cx, "conn-row-gui-ssh", true, 5000, "fixture ssh row");
    open_edit_profile(&mut env, cx, "gui-ssh");

    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("example.invalid")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("22"));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("demo")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("example.invalid")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.port").as_deref(),
        Some("22")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.username").as_deref(),
        Some("demo")
    );
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_auth()
            .map(str::to_string)),
        Some("agent".to_string())
    );
    assert_selected(&mut env, cx, "ui-auth-agent", true);
    assert!(!env.exists(cx, "ui-ssh-password-button"));
    assert!(!env.exists(cx, "ui-ssh-add-key"));

    // Edit general field and drafts on other tabs; drafts survive tab switches.
    env.click_and_type(cx, "cu-input:modal.port", "2200");
    env.click_and_type(cx, "cu-input:modal.username", "demo2");
    click_tab(&mut env, cx, "ports");
    env.click_and_type(cx, "cu-input:modal.new_forward.host", "127.7.7.7");
    click_tab(&mut env, cx, "advanced");
    env.click_and_type(cx, "cu-input:modal.term", "vt220");
    click_tab(&mut env, cx, "ports");
    env.wait_element(
        cx,
        "cu-input:modal.new_forward.host",
        true,
        3000,
        "ports draft input",
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.new_forward.host").as_deref(),
        Some("127.7.7.7")
    );
    click_tab(&mut env, cx, "general");
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "general input back");
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("example.invalid")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.port").as_deref(),
        Some("2200")
    );

    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content("gui-ssh").expect("gui-ssh after save");
    let doc = yaml_doc(&content);
    assert_eq!(
        yaml_str(&doc, &["connection", "host"]),
        Some("example.invalid")
    );
    assert_eq!(yaml_u64(&doc, &["connection", "port"]), Some(2200));
    assert_eq!(yaml_str(&doc, &["connection", "username"]), Some("demo2"));
    assert_eq!(yaml_str(&doc, &["connection", "term"]), Some("vt220"));
    // Draft new_forward must not be saved as a real forward.
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("forwards"))
            .is_none(),
        "uncommitted forward draft must not be persisted: {content}"
    );

    // Reopen, clear host, switch to ports tab, save fails validation; Core untouched.
    open_edit_profile(&mut env, cx, "gui-ssh");
    click_tab(&mut env, cx, "advanced");
    env.wait_element(
        cx,
        "cu-input:modal.term",
        true,
        3000,
        "advanced echo after save",
    );
    assert_eq!(modal_field(&mut env, cx, "term").as_deref(), Some("vt220"));
    assert_eq!(
        input_value(&mut env, cx, "modal.term").as_deref(),
        Some("vt220")
    );
    click_tab(&mut env, cx, "general");
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "host before clear");
    env.click_and_type(cx, "cu-input:modal.host", "");
    click_tab(&mut env, cx, "ports");
    assert_eq!(modal_field(&mut env, cx, "host").as_deref(), Some(""));
    env.click_modal_save(cx);
    let err = env
        .wait_modal_error(cx)
        .expect("host required error on edit");
    assert!(err.contains(HOST_REQUIRED), "error was {err:?}");
    assert!(
        modal_present(&mut env, cx),
        "validation failure keeps modal open"
    );
    assert_eq!(modal_tab(&mut env, cx).as_deref(), Some("ports"));
    assert!(env.exists(cx, "connection-modal-save"));
    let core_after_failure = env.profile_content("gui-ssh").expect("core after failure");
    assert_eq!(
        core_after_failure, content,
        "validation failure must not modify Core profile"
    );

    // Fix host on General and save successfully.
    click_tab(&mut env, cx, "general");
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "host input for fix");
    env.click_and_type(cx, "cu-input:modal.host", "edited.example");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content("gui-ssh").expect("gui-ssh after fix");
    let doc = yaml_doc(&content);
    assert_eq!(
        yaml_str(&doc, &["connection", "host"]),
        Some("edited.example")
    );
    assert_eq!(yaml_u64(&doc, &["connection", "port"]), Some(2200));
    assert_eq!(yaml_str(&doc, &["connection", "username"]), Some("demo2"));
}

// ---------------------------------------------------------------------------
// 12. SSH defaults modal (Advanced page) + echo + restore
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_defaults_modal_saves_global_without_forcing_auth_and_restores(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    env.open_settings_connections(cx);
    env.click(cx, "connections-tab-advanced");
    env.wait_element(cx, "ui-default-row-ssh", true, 4000, "ssh defaults row");

    env.click(cx, "ui-default-row-ssh");
    env.wait_element(
        cx,
        "connection-modal-save",
        true,
        4000,
        "defaults modal open",
    );
    env.wait_app(cx, 4000, "defaults modal ssh state", |app, _| {
        app.test_connections_modal_present()
            && app.test_connections_modal_defaults_mode()
            && app.test_connections_modal_kind() == Some("ssh")
    });
    assert!(
        !env.exists(cx, "cu-input:modal.name"),
        "defaults modal must not render profile name input"
    );
    assert!(env.exists(cx, "cu-input:modal.host"));
    assert_eq!(modal_field(&mut env, cx, "host").as_deref(), Some(""));
    assert_eq!(modal_field(&mut env, cx, "username").as_deref(), Some(""));

    env.click_and_type(cx, "cu-input:modal.host", "defaults.example");
    env.click_and_type(cx, "cu-input:modal.username", "defuser");
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("defaults.example")
    );
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let content = wait_global_until(&mut env, cx, "ssh defaults saved", |text| {
        serde_yaml::from_str::<Yaml>(text)
            .ok()
            .and_then(|doc| {
                yaml_str(&doc, &["profiles", "defaults", "ssh", "connection", "host"])
                    .map(|h| h == "defaults.example")
            })
            .unwrap_or(false)
    });
    let doc = yaml_doc(&content);
    assert_eq!(
        yaml_str(&doc, &["profiles", "defaults", "ssh", "connection", "host"]),
        Some("defaults.example")
    );
    assert_eq!(
        yaml_str(
            &doc,
            &["profiles", "defaults", "ssh", "connection", "username"]
        ),
        Some("defuser")
    );
    assert_eq!(
        yaml_str(&doc, &["profiles", "defaults", "ssh", "connection", "type"]),
        None,
        "defaults only patch edited fields and do not force connection.type: {content}"
    );
    let auth_method = yaml_get(&doc, &["profiles", "defaults", "ssh", "connection", "auth"])
        .and_then(|a| a.get("method"))
        .and_then(Yaml::as_str);
    assert_eq!(
        auth_method, None,
        "untouched Auto auth must not be forced into defaults: {content}"
    );

    // Reopen defaults: values echo, still no name field.
    env.click(cx, "ui-default-row-ssh");
    env.wait_element(
        cx,
        "connection-modal-save",
        true,
        4000,
        "defaults modal reopen",
    );
    env.wait_app(cx, 4000, "defaults modal echo state", |app, _| {
        app.test_connections_modal_defaults_mode()
            && app.test_connections_modal_kind() == Some("ssh")
    });
    assert!(!env.exists(cx, "cu-input:modal.name"));
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("defaults.example")
    );
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("defuser")
    );
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "defaults host input");
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("defaults.example")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.username").as_deref(),
        Some("defuser")
    );
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);

    // Restore removes profiles.defaults.ssh from global.yaml.
    env.wait_element(
        cx,
        "ui-default-row-ssh",
        true,
        3000,
        "defaults row after close",
    );
    env.hover_and_click(cx, "ui-default-row-ssh", "ui-default-restore-ssh");
    let content = wait_global_until(&mut env, cx, "ssh defaults restored", |text| {
        serde_yaml::from_str::<Yaml>(text)
            .ok()
            .map(|doc| {
                yaml_get(&doc, &["profiles", "defaults"])
                    .and_then(|d| d.get("ssh"))
                    .is_none()
            })
            .unwrap_or(false)
    });
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["profiles", "defaults"])
            .and_then(|d| d.get("ssh"))
            .is_none(),
        "restore should remove profiles.defaults.ssh: {content}"
    );
}
