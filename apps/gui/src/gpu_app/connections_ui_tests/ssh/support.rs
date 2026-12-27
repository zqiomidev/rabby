//! Headless gpui-kit tests for the SSH connection editor modal
//! (Settings -> Configs & connections -> new / edit SSH, defaults modal).
//!
//! Every test drives the real `GuiApp` widgets (clicks, typing, anchored
//! dropdowns, tabs, Esc) against an isolated real Core process and asserts the
//! persisted YAML plus the UI echo.

pub(super) use std::time::{Duration, Instant};

pub(super) use gpui_kit::TestAppContext;
pub(super) use serde_yaml::Value as Yaml;

pub(super) use super::super::harness::HeadlessConnectionsEnv;

/// The headless harness passes an extra `--profile-dir`, but Core still writes
/// user Profiles into the per-user data dir. Point `DOTTERM_DATA_DIR` at a
/// fresh directory for the duration of each test so tests neither read stale
/// user Profiles nor pollute the real user profile directory.
pub(super) struct DataDirGuard {
    _dir: tempfile::TempDir,
    prev: Option<std::ffi::OsString>,
}

impl DataDirGuard {
    pub(super) fn new() -> Self {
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

pub(super) const HOST_REQUIRED: &str = "请填写主机名或 IP";
pub(super) const PORT_INVALID: &str = "端口应为 1–65535";
pub(super) const PASSWORD_REQUIRED: &str = "请输入密码";
pub(super) const PASSWORD_SECRET_REQUIRED: &str = "密码认证需要填写 secret:// 引用";
pub(super) const PRIVATE_KEY_REQUIRED: &str = "私钥认证需要填写私钥文件路径";
pub(super) const FORWARD_INVALID: &str = "端口转发需要填写有效的端口和主机";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub(super) fn yaml_doc(content: &str) -> Yaml {
    serde_yaml::from_str(content).unwrap_or_else(|e| panic!("invalid YAML ({e}):\n{content}"))
}

pub(super) fn yaml_get<'a>(doc: &'a Yaml, path: &[&str]) -> Option<&'a Yaml> {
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

pub(super) fn yaml_str<'a>(doc: &'a Yaml, path: &[&str]) -> Option<&'a str> {
    yaml_get(doc, path).and_then(Yaml::as_str)
}

pub(super) fn yaml_u64(doc: &Yaml, path: &[&str]) -> Option<u64> {
    yaml_get(doc, path).and_then(Yaml::as_u64)
}

pub(super) fn yaml_strings(doc: &Yaml, path: &[&str]) -> Vec<String> {
    yaml_get(doc, path)
        .and_then(Yaml::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn profile_name(content: &str) -> Option<String> {
    serde_yaml::from_str::<Yaml>(content)
        .ok()?
        .get("name")?
        .as_str()
        .map(str::to_string)
}

pub(super) fn modal_present(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> bool {
    env.app_read(cx, |app, _| app.test_connections_modal_present())
}

pub(super) fn modal_error(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> Option<String> {
    env.app_read(cx, |app, _| app.test_connections_modal_error())
}

pub(super) fn modal_field(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    key: &str,
) -> Option<String> {
    env.app_read(cx, |app, _| app.test_connections_modal_field(key))
}

pub(super) fn modal_tab(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> Option<String> {
    env.app_read(cx, |app, _| {
        app.test_connections_modal_tab().map(str::to_string)
    })
}

pub(super) fn input_value(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    key: &str,
) -> Option<String> {
    env.app_read(cx, |app, app_cx| {
        app.test_connections_input_value(key, app_cx)
    })
}

pub(super) fn open_ssh_modal(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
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

pub(super) fn fill_ssh_identity(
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

pub(super) fn click_tab(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, tab: &str) {
    env.click(cx, &format!("connection-tab-{tab}"));
    env.wait_app(cx, 3000, &format!("modal tab {tab}"), |app, _| {
        app.test_connections_modal_tab() == Some(tab)
    });
}

pub(super) fn open_edit_profile(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, id: &str) {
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

pub(super) fn save_modal_and_wait_profile(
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

pub(super) fn save_modal_and_wait_closed(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
}

/// Save expecting a synchronous validation error: error text contains `needle`,
/// the modal stays open, and no request reaches Core.
pub(super) fn expect_save_error(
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

pub(super) fn assert_button_label(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    id: &str,
    label: &str,
) {
    let snap = env.find(cx, id);
    assert_eq!(snap.label(), Some(label), "{id} aria label");
}

pub(super) fn assert_selected(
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
pub(super) fn select_dropdown_label(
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

pub(super) fn wait_global_until<F>(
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

pub(super) fn unique_password(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("e2e-pass-{tag}-{nanos}")
}

pub(super) struct SecretCleanup {
    uri: String,
}

impl SecretCleanup {
    pub(super) fn new(uri: String) -> Self {
        let _ = dotterm_secrets::SecretResolver::default().delete(&uri);
        Self { uri }
    }
}

impl Drop for SecretCleanup {
    fn drop(&mut self) {
        let _ = dotterm_secrets::SecretResolver::default().delete(&self.uri);
    }
}
