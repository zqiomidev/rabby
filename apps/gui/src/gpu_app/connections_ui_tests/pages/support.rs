//! Page-level / overlay headless integration tests for
//! Settings -> Configs & connections (`connections_ui`).

use std::ops::{Deref, DerefMut};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub(super) use gpui_kit::TestAppContext;
pub(super) use serde_yaml::Value as Yaml;
use tempfile::TempDir;

pub(super) use super::super::harness::HeadlessConnectionsEnv;

/// Isolated data root per test: `dotterm-core` always searches the user data
/// directory in addition to `--profile-dir`, so point `DOTTERM_DATA_DIR` at a
/// fresh temp dir to keep the fixture deterministic (only fixture + auto
/// detected profiles) and avoid cross-run leakage from real user profiles.
pub(super) struct PageEnv {
    // Field order matters: the Core process must die before the temp dir goes.
    env: HeadlessConnectionsEnv,
    _data_dir: TempDir,
    _page_lock: MutexGuard<'static, ()>,
}

impl PageEnv {
    pub(super) fn new(cx: &mut TestAppContext) -> Self {
        let lock = page_env_lock();
        let data_dir = tempfile::tempdir().expect("isolated data dir");
        std::env::set_var("DOTTERM_DATA_DIR", data_dir.path());
        let env = HeadlessConnectionsEnv::new(cx);
        Self {
            env,
            _data_dir: data_dir,
            _page_lock: lock,
        }
    }
}

impl Deref for PageEnv {
    type Target = HeadlessConnectionsEnv;
    fn deref(&self) -> &Self::Target {
        &self.env
    }
}

impl DerefMut for PageEnv {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.env
    }
}

pub(super) fn page_env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub(super) fn parse_yaml(text: &str) -> Yaml {
    serde_yaml::from_str(text).unwrap_or(Yaml::Null)
}

pub(super) fn yaml_get<'a>(value: &'a Yaml, path: &[&str]) -> Option<&'a Yaml> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

pub(super) fn yaml_str<'a>(value: &'a Yaml, path: &[&str]) -> Option<&'a str> {
    yaml_get(value, path).and_then(Yaml::as_str)
}

pub(super) fn yaml_u64(value: &Yaml, path: &[&str]) -> Option<u64> {
    yaml_get(value, path).and_then(Yaml::as_u64)
}

pub(super) fn yaml_bool(value: &Yaml, path: &[&str]) -> Option<bool> {
    yaml_get(value, path).and_then(Yaml::as_bool)
}

/// Poll the real GUI/Core until `cond` holds, rendering frames and draining IPC.
pub(super) fn wait_poll<F>(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    timeout_ms: u64,
    what: &str,
    mut cond: F,
) where
    F: FnMut(&mut HeadlessConnectionsEnv, &mut TestAppContext) -> bool,
{
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        env.pump_ipc(cx);
        cx.run_until_parked();
        env.frame(cx);
        env.pump_ipc(cx);
        cx.run_until_parked();
        if cond(env, cx) {
            return;
        }
        if Instant::now() > deadline {
            panic!(
                "timed out waiting for {what}\nglobal.yaml:\n{}",
                env.global_content()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Pump frames for a fixed duration (used for negative assertions).
pub(super) fn settle(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(ms);
    loop {
        env.pump_ipc(cx);
        cx.run_until_parked();
        env.frame(cx);
        env.pump_ipc(cx);
        cx.run_until_parked();
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub(super) fn wait_global<F>(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    what: &str,
    mut pred: F,
) where
    F: FnMut(&Yaml) -> bool,
{
    wait_poll(env, cx, 8000, what, |env, _| {
        pred(&parse_yaml(&env.global_content()))
    });
}

pub(super) fn wait_profile_yaml<F>(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    what: &str,
    mut pred: F,
) -> String
where
    F: FnMut(&str, &Yaml) -> bool,
{
    let mut found: Option<String> = None;
    wait_poll(env, cx, 10000, what, |env, _| {
        found = None;
        for id in env.profile_ids() {
            if id == "global" || id.starts_with("auto-") {
                continue;
            }
            if let Some(content) = env.profile_content(&id) {
                let parsed = parse_yaml(&content);
                if pred(&id, &parsed) {
                    found = Some(id.clone());
                    return true;
                }
            }
        }
        false
    });
    found.expect("profile match")
}

pub(super) fn user_profile_count(env: &HeadlessConnectionsEnv) -> usize {
    env.profile_ids()
        .into_iter()
        .filter(|id| id != "global" && !id.starts_with("auto-"))
        .count()
}

pub(super) fn modal_kind(env: &HeadlessConnectionsEnv, cx: &TestAppContext) -> Option<String> {
    env.app_read(cx, |app, _| {
        app.test_connections_modal_kind().map(str::to_string)
    })
}

pub(super) fn modal_field(env: &HeadlessConnectionsEnv, cx: &TestAppContext, key: &str) -> Option<String> {
    env.app_read(cx, |app, _| app.test_connections_modal_field(key))
}

pub(super) fn modal_defaults_mode(env: &HeadlessConnectionsEnv, cx: &TestAppContext) -> bool {
    env.app_read(cx, |app, _| app.test_connections_modal_defaults_mode())
}

pub(super) fn modal_input(env: &HeadlessConnectionsEnv, cx: &TestAppContext, key: &str) -> Option<String> {
    env.app_read(cx, |app, app_cx| {
        app.test_connections_input_value(key, app_cx)
    })
}

pub(super) fn wait_modal(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.wait_app(cx, 8000, "connection modal open", |app, _| {
        app.test_connections_modal_present()
    });
    env.frame(cx);
}

pub(super) fn wait_modal_closed(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.wait_app(cx, 8000, "connection modal closed", |app, _| {
        !app.test_connections_modal_present()
    });
}

pub(super) fn wait_group_modal(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.wait_app(cx, 5000, "group modal open", |app, _| {
        app.test_connections_group_modal().is_some()
    });
}

pub(super) fn wait_dropdown_open(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, what: &str) {
    env.wait_app(cx, 3000, what, |app, _| {
        app.test_connections_dropdown().is_some()
    });
}

pub(super) fn wait_dropdown_closed(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, what: &str) {
    env.wait_app(cx, 3000, what, |app, _| {
        app.test_connections_dropdown().is_none()
    });
}

pub(super) fn dropdown_labels(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for idx in 0..=32 {
        let id = format!("ui-dropdown-row-{idx}");
        if let Some(snap) = env.try_find(cx, &id) {
            out.push((idx, snap.label().unwrap_or("").to_string()));
        }
    }
    out
}

pub(super) fn find_dropdown_row(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    label: &str,
) -> usize {
    let rows = dropdown_labels(env, cx);
    rows.iter()
        .find(|(_, text)| text == label)
        .map(|(idx, _)| *idx)
        .unwrap_or_else(|| panic!("dropdown row {label:?} not found; rows={rows:?}"))
}

pub(super) fn select_dropdown_label(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    trigger_id: &str,
    label: &str,
) {
    env.click(cx, trigger_id);
    wait_dropdown_open(env, cx, &format!("dropdown {trigger_id} open"));
    let idx = find_dropdown_row(env, cx, label);
    env.click(cx, &format!("ui-dropdown-row-{idx}"));
    wait_dropdown_closed(env, cx, &format!("dropdown {trigger_id} closed"));
}

pub(super) fn picker_labels(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> Vec<String> {
    let mut out = Vec::new();
    for idx in 0..=64 {
        let id = format!("connections-picker-row-{idx}");
        let Some(snap) = env.try_find(cx, &id) else {
            break;
        };
        out.push(snap.label().unwrap_or("").to_string());
    }
    out
}

pub(super) fn open_new_menu(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.click(cx, "connections-new");
    env.wait_element(cx, "connections-new-profile", true, 2500, "new menu open");
}

pub(super) fn open_picker(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    open_new_menu(env, cx);
    env.click(cx, "connections-new-profile");
    env.wait_app(cx, 3000, "picker open", |app, _| {
        app.test_connections_picker_open()
    });
    env.wait_element(
        cx,
        "cu-input:picker.search",
        true,
        2500,
        "picker search input",
    );
}

pub(super) fn create_group(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, name: &str) -> String {
    open_new_menu(env, cx);
    env.click(cx, "connections-new-group");
    wait_group_modal(env, cx);
    env.click_and_type(cx, "cu-input:group.name", name);
    env.click(cx, "group-modal-save");
    env.wait_app(cx, 5000, "group modal saved", |app, _| {
        app.test_connections_group_modal().is_none()
    });
    wait_group_id_by_name(env, cx, name)
}

pub(super) fn wait_group_id_by_name(
    env: &mut HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    name: &str,
) -> String {
    let mut found: Option<String> = None;
    wait_poll(env, cx, 8000, &format!("group named {name}"), |env, _| {
        found = None;
        let yaml = parse_yaml(&env.global_content());
        if let Some(groups) = yaml_get(&yaml, &["profiles", "groups"]).and_then(Yaml::as_mapping) {
            for (key, value) in groups {
                if let Some(id) = key.as_str() {
                    if value.get("name").and_then(Yaml::as_str) == Some(name) {
                        found = Some(id.to_string());
                        return true;
                    }
                }
            }
        }
        false
    });
    found.expect("group id")
}
