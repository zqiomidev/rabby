//! Page-level / overlay headless integration tests for
//! Settings -> Configs & connections (`connections_ui`).

use std::ops::{Deref, DerefMut};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use serde_yaml::Value as Yaml;
use tempfile::TempDir;

use super::harness::HeadlessConnectionsEnv;

/// Isolated data root per test: `dotterm-core` always searches the user data
/// directory in addition to `--profile-dir`, so point `DOTTERM_DATA_DIR` at a
/// fresh temp dir to keep the fixture deterministic (only fixture + auto
/// detected profiles) and avoid cross-run leakage from real user profiles.
struct PageEnv {
    // Field order matters: the Core process must die before the temp dir goes.
    env: HeadlessConnectionsEnv,
    _data_dir: TempDir,
    _page_lock: MutexGuard<'static, ()>,
}

impl PageEnv {
    fn new(cx: &mut TestAppContext) -> Self {
        let lock = page_env_lock();
        let data_dir = tempfile::tempdir().expect("isolated data dir");
        // Skip legacy `~/.config/dotterm` migration so only fixture/core
        // builtins and auto-detected profiles are present.
        std::fs::write(data_dir.path().join(".legacy-migration-v1"), b"1\n")
            .expect("write legacy migration marker");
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

fn page_env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn parse_yaml(text: &str) -> Yaml {
    serde_yaml::from_str(text).unwrap_or(Yaml::Null)
}

fn yaml_get<'a>(value: &'a Yaml, path: &[&str]) -> Option<&'a Yaml> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

fn yaml_str<'a>(value: &'a Yaml, path: &[&str]) -> Option<&'a str> {
    yaml_get(value, path).and_then(Yaml::as_str)
}

fn yaml_u64(value: &Yaml, path: &[&str]) -> Option<u64> {
    yaml_get(value, path).and_then(Yaml::as_u64)
}

fn yaml_bool(value: &Yaml, path: &[&str]) -> Option<bool> {
    yaml_get(value, path).and_then(Yaml::as_bool)
}

/// Poll the real GUI/Core until `cond` holds, rendering frames and draining IPC.
fn wait_poll<F>(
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
fn settle(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, ms: u64) {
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

fn wait_global<F>(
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

fn wait_profile_yaml<F>(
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

fn user_profile_count(env: &HeadlessConnectionsEnv) -> usize {
    env.profile_ids()
        .into_iter()
        .filter(|id| id != "global" && !id.starts_with("auto-"))
        .count()
}

fn modal_kind(env: &HeadlessConnectionsEnv, cx: &TestAppContext) -> Option<String> {
    env.app_read(cx, |app, _| {
        app.test_connections_modal_kind().map(str::to_string)
    })
}

fn modal_field(env: &HeadlessConnectionsEnv, cx: &TestAppContext, key: &str) -> Option<String> {
    env.app_read(cx, |app, _| app.test_connections_modal_field(key))
}

fn modal_defaults_mode(env: &HeadlessConnectionsEnv, cx: &TestAppContext) -> bool {
    env.app_read(cx, |app, _| app.test_connections_modal_defaults_mode())
}

fn modal_input(env: &HeadlessConnectionsEnv, cx: &TestAppContext, key: &str) -> Option<String> {
    env.app_read(cx, |app, app_cx| {
        app.test_connections_input_value(key, app_cx)
    })
}

fn wait_modal(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.wait_app(cx, 8000, "connection modal open", |app, _| {
        app.test_connections_modal_present()
    });
    env.frame(cx);
}

fn wait_modal_closed(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.wait_app(cx, 8000, "connection modal closed", |app, _| {
        !app.test_connections_modal_present()
    });
}

fn wait_group_modal(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.wait_app(cx, 5000, "group modal open", |app, _| {
        app.test_connections_group_modal().is_some()
    });
}

fn wait_dropdown_open(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, what: &str) {
    env.wait_app(cx, 3000, what, |app, _| {
        app.test_connections_dropdown().is_some()
    });
}

fn wait_dropdown_closed(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, what: &str) {
    env.wait_app(cx, 3000, what, |app, _| {
        app.test_connections_dropdown().is_none()
    });
}

fn dropdown_labels(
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

fn find_dropdown_row(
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

fn select_dropdown_label(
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

fn picker_labels(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) -> Vec<String> {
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

fn open_new_menu(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.click(cx, "connections-new");
    env.wait_element(cx, "connections-new-profile", true, 2500, "new menu open");
}

fn open_picker(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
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

fn create_group(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, name: &str) -> String {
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

fn wait_group_id_by_name(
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

// ---------------------------------------------------------------------------
// 1. Page shell, tabs and filter
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn configs_page_tabs_and_filter(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    // Defaults: Configs tab active with filter box and profile rows.
    assert_eq!(
        env.find(cx, "connections-tab-configs").selected(),
        Some(true)
    );
    assert_eq!(
        env.find(cx, "connections-tab-advanced").selected(),
        Some(false)
    );
    assert!(env.exists(cx, "connections-filter-box"));
    env.wait_element(cx, "conn-row-gui-local", true, 5000, "gui-local row");
    env.wait_element(cx, "conn-row-gui-ssh", true, 5000, "gui-ssh row");

    // Switch to Advanced: content swaps away from configs.
    env.click(cx, "connections-tab-advanced");
    env.wait_element(
        cx,
        "cu-input:advanced.show_recent",
        true,
        4000,
        "advanced input",
    );
    assert_eq!(
        env.find(cx, "connections-tab-advanced").selected(),
        Some(true)
    );
    assert_eq!(
        env.find(cx, "connections-tab-configs").selected(),
        Some(false)
    );
    assert!(!env.exists(cx, "connections-filter-box"));
    assert!(!env.exists(cx, "conn-row-gui-local"));

    // Switch back to Configs.
    env.click(cx, "connections-tab-configs");
    env.wait_element(cx, "connections-filter-box", true, 4000, "filter box back");
    assert!(!env.exists(cx, "cu-input:advanced.show_recent"));
    assert_eq!(
        env.find(cx, "connections-tab-configs").selected(),
        Some(true)
    );
    env.wait_element(cx, "conn-row-gui-local", true, 4000, "rows back");

    // Filter narrows to gui-local.
    env.click_and_type(cx, "connections-filter-box", "gui-local");
    let filter = env.app_read(cx, |app, _| app.test_connections_filter().to_string());
    assert_eq!(filter, "gui-local");
    env.wait_element(cx, "conn-row-gui-local", true, 4000, "filtered gui-local");
    assert!(!env.exists(cx, "conn-row-gui-ssh"));
    assert!(!env.exists(cx, "conn-row-builtin-template:telnet"));

    // Filter state survives a tab round-trip.
    env.click(cx, "connections-tab-advanced");
    env.wait_element(
        cx,
        "cu-input:advanced.show_recent",
        true,
        4000,
        "advanced again",
    );
    env.click(cx, "connections-tab-configs");
    env.wait_element(cx, "connections-filter-box", true, 4000, "configs again");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_filter().to_string()),
        "gui-local"
    );
    assert!(env.exists(cx, "conn-row-gui-local"));
    assert!(!env.exists(cx, "conn-row-gui-ssh"));

    // Clearing restores the full list.
    env.click_and_type(cx, "connections-filter-box", "");
    env.wait_element(cx, "conn-row-gui-ssh", true, 4000, "restored gui-ssh");
    env.wait_element(
        cx,
        "conn-row-builtin-template:telnet",
        true,
        4000,
        "restored builtin row",
    );
    assert!(env.exists(cx, "conn-row-gui-local"));

    // No match shows empty state and hides groups.
    env.click_and_type(cx, "connections-filter-box", "zzz-no-such-config");
    env.wait_element(cx, "conn-row-gui-local", false, 4000, "no-match rows gone");
    assert!(!env.exists(cx, "conn-row-gui-ssh"));
    assert!(!env.exists(cx, "conn-ui-group-ungrouped"));
    assert!(!env.exists(cx, "conn-ui-group-builtin"));

    // Type keyword filter: telnet keeps the built-in Telnet template row.
    env.click_and_type(cx, "connections-filter-box", "telnet");
    env.wait_element(
        cx,
        "conn-row-builtin-template:telnet",
        true,
        4000,
        "telnet template filtered in",
    );
    assert!(!env.exists(cx, "conn-row-gui-local"));
    assert!(!env.exists(cx, "conn-row-gui-ssh"));

    // Serial keyword hides non-serial rows (empty state when no serial exists).
    env.click_and_type(cx, "connections-filter-box", "serial");
    env.wait_element(
        cx,
        "conn-row-builtin-template:telnet",
        false,
        4000,
        "serial hides telnet",
    );
    assert!(!env.exists(cx, "conn-row-gui-local"));

    // Clear back to the full list.
    env.click_and_type(cx, "connections-filter-box", "");
    env.wait_element(cx, "conn-row-gui-local", true, 4000, "filter cleared");
    env.wait_element(
        cx,
        "conn-row-builtin-template:telnet",
        true,
        4000,
        "telnet template back",
    );
}

// ---------------------------------------------------------------------------
// 2. Default profile dropdown
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn default_profile_dropdown_persists_to_workspace(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    env.wait_element(
        cx,
        "connections-default-profile",
        true,
        4000,
        "default trigger",
    );
    wait_poll(&mut env, cx, 4000, "default label gui-local", |env, cx| {
        env.find(cx, "connections-default-profile").label() == Some("A GUI Local")
    });

    env.click(cx, "connections-default-profile");
    wait_dropdown_open(&mut env, cx, "default profile dropdown");
    let rows = dropdown_labels(&mut env, cx);
    assert!(
        rows.iter().any(|(_, label)| label == "A GUI Local"),
        "custom profile A GUI Local missing: {rows:?}"
    );
    assert!(
        rows.iter().any(|(_, label)| label == "B GUI SSH"),
        "custom profile B GUI SSH missing: {rows:?}"
    );
    let idx = find_dropdown_row(&mut env, cx, "B GUI SSH");
    env.click(cx, &format!("ui-dropdown-row-{idx}"));
    wait_dropdown_closed(&mut env, cx, "default profile dropdown closed");

    wait_global(&mut env, cx, "workspace.default_profile = gui-ssh", |y| {
        yaml_str(y, &["workspace", "default_profile"]) == Some("gui-ssh")
    });
    let content = env.global_content();
    assert!(
        content.contains("# headless-e2e-comment"),
        "YAML comment must be preserved:\n{content}"
    );
    wait_poll(&mut env, cx, 4000, "default label B GUI SSH", |env, cx| {
        env.find(cx, "connections-default-profile").label() == Some("B GUI SSH")
    });

    // Select the original default back.
    select_dropdown_label(&mut env, cx, "connections-default-profile", "A GUI Local");
    wait_global(&mut env, cx, "workspace.default_profile = gui-local", |y| {
        yaml_str(y, &["workspace", "default_profile"]) == Some("gui-local")
    });
    assert!(env.global_content().contains("# headless-e2e-comment"));
    wait_poll(
        &mut env,
        cx,
        4000,
        "default label A GUI Local",
        |env, cx| env.find(cx, "connections-default-profile").label() == Some("A GUI Local"),
    );

    // Builtin entries: option layout puts the first builtin at
    // custom_count + 2 (indices 0 / custom_count+1 are section headers).
    let (custom, builtin) = env.app_read(cx, |app, _| {
        app.test_connections_default_profile_option_ids()
    });
    assert!(!builtin.is_empty(), "environment should expose builtin profiles");
    env.click(cx, "connections-default-profile");
    wait_dropdown_open(&mut env, cx, "default profile dropdown builtin");
    let first_builtin_idx = custom.len() + 2;
    env.click(cx, &format!("ui-dropdown-row-{first_builtin_idx}"));
    wait_dropdown_closed(&mut env, cx, "default profile dropdown builtin closed");
    wait_global(&mut env, cx, "workspace.default_profile = first builtin", |y| {
        yaml_str(y, &["workspace", "default_profile"]) == Some(builtin[0].as_str())
    });
    // The following builtin entry must map to the second builtin (guards
    // against off-by-one in both directions for visible rows).
    if builtin.len() > 1 {
        env.click(cx, "connections-default-profile");
        wait_dropdown_open(&mut env, cx, "default profile dropdown second builtin");
        let second_builtin_idx = custom.len() + 3;
        env.click(cx, &format!("ui-dropdown-row-{second_builtin_idx}"));
        wait_dropdown_closed(&mut env, cx, "default profile dropdown second builtin closed");
        wait_global(&mut env, cx, "workspace.default_profile = second builtin", |y| {
            yaml_str(y, &["workspace", "default_profile"]) == Some(builtin[1].as_str())
        });
    }
    select_dropdown_label(&mut env, cx, "connections-default-profile", "A GUI Local");
    wait_global(&mut env, cx, "workspace.default_profile restored", |y| {
        yaml_str(y, &["workspace", "default_profile"]) == Some("gui-local")
    });
}

// ---------------------------------------------------------------------------
// 3. Group headers and profile row edit/cancel
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn profile_groups_collapse_and_edit_modal_cancel(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    // Fixed groups render headers; only user groups are editable.
    env.wait_element(
        cx,
        "conn-ui-group-ungrouped",
        true,
        5000,
        "ungrouped header",
    );
    assert!(env.exists(cx, "conn-ui-group-builtin"));
    assert!(!env.exists(cx, "conn-edit-group-ungrouped"));
    assert!(!env.exists(cx, "conn-del-group-ungrouped"));
    assert!(!env.exists(cx, "conn-edit-group-builtin"));
    assert!(!env.exists(cx, "conn-del-group-builtin"));
    env.wait_element(cx, "conn-row-gui-local", true, 5000, "gui-local row");
    assert!(env.exists(cx, "conn-row-gui-ssh"));

    // Collapse hides children; expand restores them.
    env.click(cx, "conn-ui-group-ungrouped");
    env.wait_element(cx, "conn-row-gui-local", false, 3000, "collapsed hides row");
    assert!(!env.exists(cx, "conn-row-gui-ssh"));
    assert!(env.exists(cx, "conn-ui-group-ungrouped"));
    env.click(cx, "conn-ui-group-ungrouped");
    env.wait_element(cx, "conn-row-gui-local", true, 3000, "expanded shows row");
    assert!(env.exists(cx, "conn-row-gui-ssh"));

    let before = env.profile_content("gui-local").expect("gui-local content");

    // Click row opens the edit modal prefilled from YAML.
    env.click(cx, "conn-row-gui-local");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("local"));
    assert_eq!(
        modal_field(&env, cx, "name").as_deref(),
        Some("A GUI Local")
    );
    assert!(env.exists(cx, "cu-input:modal.name"));
    let cmd = modal_field(&env, cx, "local_command").unwrap_or_default();
    assert!(cmd.contains("cmd.exe"), "prefilled local command: {cmd:?}");
    wait_poll(
        &mut env,
        cx,
        3000,
        "modal.name input prefilled",
        |env, cx| modal_input(env, cx, "modal.name") == Some("A GUI Local".to_string()),
    );

    // Edit then cancel: data unchanged.
    env.click_and_type(cx, "cu-input:modal.name", "Renamed Local");
    assert_eq!(
        modal_field(&env, cx, "name").as_deref(),
        Some("Renamed Local")
    );
    env.click(cx, "connection-modal-cancel");
    wait_modal_closed(&mut env, cx);
    assert_eq!(env.profile_content("gui-local").unwrap(), before);

    // Reopen and close with Esc: data unchanged.
    env.click(cx, "conn-row-gui-local");
    wait_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:modal.name", "Esc Discard");
    env.press(cx, "escape");
    wait_modal_closed(&mut env, cx);
    assert_eq!(env.profile_content("gui-local").unwrap(), before);
}

// ---------------------------------------------------------------------------
// 4. Row hover actions: duplicate, blacklist, delete
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn profile_row_actions_duplicate_blacklist_delete(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let original_local = env.profile_content("gui-local").expect("gui-local content");
    let original_ssh = env.profile_content("gui-ssh").expect("gui-ssh content");

    // Duplicate opens a clone modal with a copy name; saving creates a new profile.
    env.wait_element(cx, "conn-row-gui-local", true, 5000, "gui-local row");
    env.hover_and_click(cx, "conn-row-gui-local", "conn-dup-gui-local");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("local"));
    let copy_name = modal_field(&env, cx, "name").expect("duplicate name");
    assert_ne!(copy_name, "A GUI Local");
    assert!(
        copy_name.starts_with("A GUI Local"),
        "copy name should derive from source: {copy_name:?}"
    );
    assert!(
        modal_field(&env, cx, "local_command")
            .unwrap_or_default()
            .contains("cmd.exe"),
        "duplicate modal should prefill copied local command"
    );
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let new_id = wait_profile_yaml(&mut env, cx, "duplicated local profile", |id, y| {
        id != "gui-local" && yaml_str(y, &["name"]) == Some(copy_name.as_str())
    });
    assert_ne!(new_id, "gui-local");
    assert_ne!(new_id, "gui-ssh");
    env.wait_element(cx, &format!("conn-row-{new_id}"), true, 5000, "dup row");
    assert_eq!(env.profile_content("gui-local").unwrap(), original_local);
    assert_eq!(env.profile_content("gui-ssh").unwrap(), original_ssh);
    assert!(env.profile_ids().contains(&new_id));

    // Eye toggles blacklist membership on and off.
    env.hover_and_click(cx, "conn-row-gui-local", "conn-eye-gui-local");
    wait_global(&mut env, cx, "blacklist contains gui-local", |y| {
        yaml_get(y, &["profiles", "blacklist"])
            .and_then(Yaml::as_sequence)
            .is_some_and(|seq| seq.iter().any(|v| v.as_str() == Some("gui-local")))
    });
    assert!(env.exists(cx, "conn-row-gui-local"));
    env.hover_and_click(cx, "conn-row-gui-local", "conn-eye-gui-local");
    wait_global(&mut env, cx, "blacklist removes gui-local", |y| {
        !yaml_get(y, &["profiles", "blacklist"])
            .and_then(Yaml::as_sequence)
            .is_some_and(|seq| seq.iter().any(|v| v.as_str() == Some("gui-local")))
    });

    // Hide once more so delete should also clean up the blacklist entry.
    env.hover_and_click(cx, "conn-row-gui-local", "conn-eye-gui-local");
    wait_global(&mut env, cx, "blacklist contains gui-local again", |y| {
        yaml_get(y, &["profiles", "blacklist"])
            .and_then(Yaml::as_sequence)
            .is_some_and(|seq| seq.iter().any(|v| v.as_str() == Some("gui-local")))
    });

    // Delete dialog cancel keeps the profile.
    env.hover_and_click(cx, "conn-row-gui-local", "conn-del-gui-local");
    env.wait_app(cx, 3000, "delete dialog", |app, _| {
        app.test_connections_delete_profile().is_some()
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_delete_profile()),
        Some(("gui-local".to_string(), "A GUI Local".to_string()))
    );
    assert!(env.exists(cx, "connection-delete-cancel"));
    assert!(env.exists(cx, "connection-delete-confirm"));
    env.click(cx, "connection-delete-cancel");
    env.wait_app(cx, 3000, "delete dialog cancelled", |app, _| {
        app.test_connections_delete_profile().is_none()
    });
    assert!(env.profile_ids().contains(&"gui-local".to_string()));

    // Esc cancels the delete dialog.
    env.hover_and_click(cx, "conn-row-gui-local", "conn-del-gui-local");
    env.wait_app(cx, 3000, "delete dialog", |app, _| {
        app.test_connections_delete_profile().is_some()
    });
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "delete dialog closed by Esc", |app, _| {
        app.test_connections_delete_profile().is_none()
    });
    assert!(env.profile_ids().contains(&"gui-local".to_string()));

    // Backdrop click cancels the delete dialog.
    env.hover_and_click(cx, "conn-row-gui-local", "conn-del-gui-local");
    env.wait_app(cx, 3000, "delete dialog", |app, _| {
        app.test_connections_delete_profile().is_some()
    });
    env.click_point(cx, 50.0, 50.0);
    env.wait_app(cx, 3000, "delete dialog closed by backdrop", |app, _| {
        app.test_connections_delete_profile().is_none()
    });
    assert!(env.profile_ids().contains(&"gui-local".to_string()));

    // Confirm deletes a user-scope profile and cleans up its blacklist entry.
    // (The fixture gui-local lives in the harness `--profile-dir` Extra scope,
    // which Core treats as read-only for deletion; the duplicated profile is
    // created in the user scope and is deletable.)
    env.hover_and_click(
        cx,
        &format!("conn-row-{new_id}"),
        &format!("conn-eye-{new_id}"),
    );
    wait_global(&mut env, cx, "blacklist contains duplicated profile", |y| {
        yaml_get(y, &["profiles", "blacklist"])
            .and_then(Yaml::as_sequence)
            .is_some_and(|seq| seq.iter().any(|v| v.as_str() == Some(new_id.as_str())))
    });
    env.hover_and_click(
        cx,
        &format!("conn-row-{new_id}"),
        &format!("conn-del-{new_id}"),
    );
    env.wait_app(cx, 3000, "delete dialog for duplicate", |app, _| {
        app.test_connections_delete_profile()
            .is_some_and(|(id, _)| id == new_id)
    });
    env.click(cx, "connection-delete-confirm");
    wait_poll(
        &mut env,
        cx,
        8000,
        "duplicated profile removed from Core",
        |env, _| !env.profile_ids().contains(&new_id),
    );
    wait_poll(
        &mut env,
        cx,
        8000,
        "duplicated profile row removed",
        |env, cx| !env.exists(cx, &format!("conn-row-{new_id}")),
    );
    wait_global(&mut env, cx, "blacklist entry cleaned after delete", |y| {
        !yaml_get(y, &["profiles", "blacklist"])
            .and_then(Yaml::as_sequence)
            .is_some_and(|seq| seq.iter().any(|v| v.as_str() == Some(new_id.as_str())))
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_delete_profile()),
        None
    );
    assert!(env.profile_ids().contains(&"gui-local".to_string()));
    assert!(env.profile_ids().contains(&"gui-ssh".to_string()));
    assert_eq!(env.profile_content("gui-local").unwrap(), original_local);
    assert_eq!(env.profile_content("gui-ssh").unwrap(), original_ssh);
}

// ---------------------------------------------------------------------------
// 5. Read-only rows and built-in Telnet template
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn readonly_and_builtin_telnet_template_rows(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let tpl = "builtin-template:telnet";
    let tpl_row = format!("conn-row-{tpl}");
    env.wait_element(cx, &tpl_row, true, 5000, "builtin telnet row");
    let ids_before = env.profile_ids();
    let local_before = env.profile_content("gui-local").unwrap();

    // Template row is read-only: no delete button.
    assert!(!env.exists(cx, &format!("conn-del-{tpl}")));

    // Clicking the template row opens a new Telnet modal with host empty, port 23.
    env.click(cx, &tpl_row);
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("telnet"));
    assert_eq!(modal_field(&env, cx, "host").as_deref(), Some(""));
    assert_eq!(modal_field(&env, cx, "port").as_deref(), Some("23"));
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_clear_terminal()),
        Some(false)
    );
    env.click(cx, "connection-modal-cancel");
    wait_modal_closed(&mut env, cx);
    assert_eq!(env.profile_ids(), ids_before);
    assert_eq!(env.profile_content("gui-local").unwrap(), local_before);

    // Play on the template row also opens the Telnet template modal.
    env.hover_and_click(cx, &tpl_row, &format!("conn-play-{tpl}"));
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("telnet"));
    assert_eq!(modal_field(&env, cx, "host").as_deref(), Some(""));
    assert_eq!(modal_field(&env, cx, "port").as_deref(), Some("23"));
    env.press(cx, "escape");
    wait_modal_closed(&mut env, cx);
    assert_eq!(env.profile_ids(), ids_before);

    // Auto (read-only) row: no delete button and clicking it does nothing.
    let auto_id = env
        .profile_ids()
        .into_iter()
        .find(|id| id.starts_with("auto-"));
    if let Some(auto_id) = auto_id {
        env.click_and_type(cx, "connections-filter-box", &auto_id.to_ascii_lowercase());
        let auto_row = format!("conn-row-{auto_id}");
        env.wait_element(cx, &auto_row, true, 4000, "auto row filtered");
        assert!(
            !env.exists(cx, &format!("conn-del-{auto_id}")),
            "read-only auto row {auto_id} must not expose a delete button"
        );
        env.click(cx, &auto_row);
        settle(&mut env, cx, 250);
        assert!(
            !env.app_read(cx, |app, _| app.test_connections_modal_present()),
            "clicking read-only row must not open a modal"
        );
        assert_eq!(
            env.app_read(cx, |app, _| app.test_connections_delete_profile()),
            None
        );
        env.click_and_type(cx, "connections-filter-box", "");
    } else {
        // Environment has no auto profile; the builtin template row covers the
        // read-only contract (no delete control).
        assert!(!env.exists(cx, &format!("conn-del-{tpl}")));
    }
}

// ---------------------------------------------------------------------------
// 6. New menu and picker interactions (keyboard, search, backdrop)
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn new_menu_picker_keyboard_and_search(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    // New menu opens with both entries; Esc closes.
    env.click(cx, "connections-new");
    env.wait_element(cx, "connections-new-profile", true, 2500, "new menu");
    assert!(env.app_read(cx, |app, _| app.test_connections_new_menu_open()));
    assert!(env.exists(cx, "connections-new-group"));
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "new menu closed by Esc", |app, _| {
        !app.test_connections_new_menu_open()
    });
    assert!(!env.exists(cx, "connections-new-profile"));
    assert!(!env.exists(cx, "connections-new-group"));

    // Outside click closes the menu.
    env.click(cx, "connections-new");
    env.wait_element(cx, "connections-new-profile", true, 2500, "new menu 2");
    env.click_point(cx, 50.0, 50.0);
    env.wait_app(cx, 3000, "new menu closed by outside click", |app, _| {
        !app.test_connections_new_menu_open()
    });
    assert!(!env.exists(cx, "connections-new-group"));

    // New group opens the empty group modal without defaults rows.
    env.click(cx, "connections-new");
    env.wait_element(cx, "connections-new-group", true, 2500, "new menu 3");
    env.click(cx, "connections-new-group");
    wait_group_modal(&mut env, cx);
    let (name, parent, icon, color, is_new) = env
        .app_read(cx, |app, _| app.test_connections_group_modal())
        .expect("group modal state");
    assert_eq!(name, "");
    assert_eq!(parent, "");
    assert_eq!(icon, "far fa-folder");
    assert_eq!(color, "#000000");
    assert!(is_new);
    for kind in ["local", "ssh", "serial", "telnet", "wsl"] {
        assert!(
            !env.exists(cx, &format!("ui-group-default-{kind}")),
            "new group modal must not render defaults row {kind}"
        );
    }
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "group modal closed by Esc", |app, _| {
        app.test_connections_group_modal().is_none()
    });

    // Picker: keyboard Up/Down/Enter selects templates.
    open_picker(&mut env, cx);
    assert!(env.app_read(cx, |app, _| app.test_connections_picker_open()));
    assert!(env.exists(cx, "cu-input:picker.search"));
    assert_eq!(
        env.find(cx, "connections-picker-row-0").selected(),
        Some(true)
    );
    env.press(cx, "down");
    assert_eq!(
        env.find(cx, "connections-picker-row-1").selected(),
        Some(true)
    );
    env.press(cx, "up");
    assert_eq!(
        env.find(cx, "connections-picker-row-0").selected(),
        Some(true)
    );
    env.press(cx, "down");
    env.press(cx, "enter");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("telnet"));
    assert!(!env.app_read(cx, |app, _| app.test_connections_picker_open()));
    env.click(cx, "connection-modal-cancel");
    wait_modal_closed(&mut env, cx);

    // Picker search filters entries and restores when cleared.
    open_picker(&mut env, cx);
    assert!(picker_labels(&mut env, cx).len() >= 3);
    env.click_and_type(cx, "cu-input:picker.search", "ssh");
    wait_poll(&mut env, cx, 3000, "picker query ssh", |env, cx| {
        env.app_read(cx, |app, _| app.test_connections_picker_query().to_string()) == "ssh"
    });
    let labels = picker_labels(&mut env, cx);
    assert!(
        !labels.is_empty(),
        "ssh filter should match at least the SSH template"
    );
    assert!(
        labels[0].to_ascii_lowercase().contains("ssh"),
        "first filtered row should be SSH template: {labels:?}"
    );
    assert!(
        labels.iter().all(|label| {
            let lower = label.to_ascii_lowercase();
            !lower.contains("telnet")
                && !lower.contains("serial")
                && !label.contains("串口")
                && !label.contains("原始")
        }),
        "non-ssh templates should be filtered out: {labels:?}"
    );

    // No match: picker stays open with no rows.
    env.click_and_type(cx, "cu-input:picker.search", "zzz-no-match-picker");
    wait_poll(&mut env, cx, 3000, "picker query no-match", |env, cx| {
        env.app_read(cx, |app, _| app.test_connections_picker_query().to_string())
            == "zzz-no-match-picker"
    });
    assert!(picker_labels(&mut env, cx).is_empty());
    assert!(env.app_read(cx, |app, _| app.test_connections_picker_open()));

    // Clearing restores all rows.
    env.click_and_type(cx, "cu-input:picker.search", "");
    wait_poll(&mut env, cx, 3000, "picker query cleared", |env, cx| {
        env.app_read(cx, |app, _| app.test_connections_picker_query().to_string())
            .is_empty()
    });
    assert!(picker_labels(&mut env, cx).len() >= 4);

    // Esc closes the picker and clears the query.
    env.click_and_type(cx, "cu-input:picker.search", "ssh");
    wait_poll(&mut env, cx, 3000, "picker query ssh again", |env, cx| {
        env.app_read(cx, |app, _| app.test_connections_picker_query().to_string()) == "ssh"
    });
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "picker closed by Esc", |app, _| {
        !app.test_connections_picker_open()
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_picker_query().to_string()),
        ""
    );
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_present()));

    // Backdrop click closes the picker (known behavior: query is kept until Esc
    // or choosing New again clears it).
    open_picker(&mut env, cx);
    env.click_and_type(cx, "cu-input:picker.search", "ssh");
    wait_poll(
        &mut env,
        cx,
        3000,
        "picker query ssh for backdrop",
        |env, cx| {
            env.app_read(cx, |app, _| app.test_connections_picker_query().to_string()) == "ssh"
        },
    );
    env.click_point(cx, 50.0, 50.0);
    env.wait_app(cx, 3000, "picker closed by backdrop", |app, _| {
        !app.test_connections_picker_open()
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_picker_query().to_string()),
        "ssh"
    );

    // Choosing New again opens with an empty query.
    env.click(cx, "connections-new");
    env.wait_element(
        cx,
        "connections-new-profile",
        true,
        2500,
        "new menu after picker",
    );
    env.click(cx, "connections-new-profile");
    env.wait_app(cx, 3000, "picker reopened", |app, _| {
        app.test_connections_picker_open()
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_picker_query().to_string()),
        ""
    );
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "picker closed", |app, _| {
        !app.test_connections_picker_open()
    });
}

// ---------------------------------------------------------------------------
// 7. Picker templates and duplicating an existing profile
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn picker_templates_and_picker_duplicate(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let ids_before = env.profile_ids();

    // Template rows 0..3: SSH, Telnet, Serial, Raw (Telnet).
    for (idx, expected_kind) in [(0usize, "ssh"), (1, "telnet"), (2, "serial"), (3, "telnet")] {
        env.open_new_template(cx, idx);
        assert_eq!(
            modal_kind(&env, cx).as_deref(),
            Some(expected_kind),
            "template {idx}"
        );
        match idx {
            0 => {
                assert_eq!(modal_field(&env, cx, "host").as_deref(), Some(""));
                assert_eq!(modal_field(&env, cx, "port").as_deref(), Some("22"));
                assert_eq!(modal_field(&env, cx, "username").as_deref(), Some("root"));
                assert_eq!(
                    env.app_read(cx, |app, _| app.test_connections_modal_auth()),
                    Some("auto")
                );
                assert_eq!(
                    env.app_read(cx, |app, _| app.test_connections_modal_clear_terminal()),
                    Some(true)
                );
            }
            1 => {
                assert_eq!(modal_field(&env, cx, "host").as_deref(), Some(""));
                assert_eq!(modal_field(&env, cx, "port").as_deref(), Some("23"));
                assert_eq!(
                    env.app_read(cx, |app, _| app.test_connections_modal_clear_terminal()),
                    Some(false)
                );
            }
            2 => {
                assert_eq!(modal_field(&env, cx, "device").as_deref(), Some(""));
                assert_eq!(modal_field(&env, cx, "baud").as_deref(), Some("115200"));
                assert_eq!(
                    env.app_read(cx, |app, _| app.test_connections_modal_clear_terminal()),
                    Some(false)
                );
            }
            _ => {
                assert_eq!(modal_field(&env, cx, "host").as_deref(), Some(""));
                assert_eq!(modal_field(&env, cx, "port").as_deref(), Some("1234"));
            }
        }
        env.press(cx, "escape");
        wait_modal_closed(&mut env, cx);
    }
    assert_eq!(env.profile_ids(), ids_before);

    // Duplicate an existing user profile from the picker's existing section.
    let original_local = env.profile_content("gui-local").unwrap();
    open_picker(&mut env, cx);
    env.click_and_type(cx, "cu-input:picker.search", "A GUI Local");
    wait_poll(
        &mut env,
        cx,
        3000,
        "picker filtered to gui-local",
        |env, cx| {
            env.app_read(cx, |app, _| app.test_connections_picker_query().to_string())
                == "A GUI Local"
                && picker_labels(env, cx).first().map(String::as_str) == Some("A GUI Local")
        },
    );
    env.click(cx, "connections-picker-row-0");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("local"));
    assert!(!env.app_read(cx, |app, _| app.test_connections_picker_open()));
    let dup_name = modal_field(&env, cx, "name").expect("duplicate name");
    assert!(
        dup_name.starts_with("A GUI Local") && dup_name != "A GUI Local",
        "unexpected duplicate name: {dup_name:?}"
    );
    assert!(modal_field(&env, cx, "local_command")
        .unwrap_or_default()
        .contains("cmd.exe"));
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let new_id = wait_profile_yaml(&mut env, cx, "duplicate created from picker", |id, y| {
        id != "gui-local" && yaml_str(y, &["name"]) == Some(dup_name.as_str())
    });
    assert_ne!(new_id, "gui-local");
    assert_eq!(env.profile_content("gui-local").unwrap(), original_local);
    assert!(env.profile_ids().contains(&new_id));
}

// ---------------------------------------------------------------------------
// 8. Group create/edit, parent dropdown and validation
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn group_create_edit_parent_and_validation(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    // Create parent group from the New menu.
    let work_id = create_group(&mut env, cx, "Work");
    env.wait_element(
        cx,
        &format!("conn-ui-group-{work_id}"),
        true,
        5000,
        "work group header",
    );
    let yaml = parse_yaml(&env.global_content());
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", work_id.as_str(), "name"]),
        Some("Work")
    );

    // Create child group with parent = Work via the parent dropdown.
    open_new_menu(&mut env, cx);
    env.click(cx, "connections-new-group");
    wait_group_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:group.name", "Child");
    select_dropdown_label(&mut env, cx, "ui-select-ParentGroup", "Work");
    let (_, parent, _, _, is_new) = env
        .app_read(cx, |app, _| app.test_connections_group_modal())
        .expect("group modal");
    assert_eq!(parent, work_id);
    assert!(is_new);
    env.click(cx, "group-modal-save");
    env.wait_app(cx, 5000, "child group saved", |app, _| {
        app.test_connections_group_modal().is_none()
    });
    let child_id = wait_group_id_by_name(&mut env, cx, "Child");
    assert_ne!(child_id, work_id);
    let yaml = parse_yaml(&env.global_content());
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", child_id.as_str(), "parent"]),
        Some(work_id.as_str())
    );
    env.wait_element(
        cx,
        &format!("conn-ui-group-{child_id}"),
        true,
        5000,
        "child group header",
    );

    // Edit the parent group: its child must not be offered as a parent (cycle).
    env.hover_and_click(
        cx,
        &format!("conn-ui-group-{work_id}"),
        &format!("conn-edit-group-{work_id}"),
    );
    wait_group_modal(&mut env, cx);
    let (name, parent, icon, color, is_new) = env
        .app_read(cx, |app, _| app.test_connections_group_modal())
        .expect("edit group modal");
    assert_eq!(name, "Work");
    assert_eq!(parent, "");
    assert_eq!(icon, "far fa-folder");
    assert_eq!(color, "#000000");
    assert!(!is_new);
    for kind in ["local", "ssh", "serial", "telnet", "wsl"] {
        assert!(
            env.exists(cx, &format!("ui-group-default-{kind}")),
            "existing group modal should show defaults row {kind}"
        );
    }
    env.click(cx, "ui-select-ParentGroup");
    wait_dropdown_open(&mut env, cx, "parent group dropdown");
    let rows = dropdown_labels(&mut env, cx);
    assert_eq!(
        rows.len(),
        1,
        "editing a parent must only offer ungrouped, got {rows:?}"
    );
    assert!(
        !rows
            .iter()
            .any(|(_, label)| label == "Child" || label == "Work"),
        "cycle-forming candidates must be filtered: {rows:?}"
    );
    assert!(!env.exists(cx, "ui-dropdown-row-1"));
    env.press(cx, "escape");
    wait_dropdown_closed(&mut env, cx, "parent group dropdown closed");
    assert!(
        env.app_read(cx, |app, _| app.test_connections_group_modal())
            .is_some(),
        "Esc closes dropdown only, group modal stays"
    );

    // Rename parent and save; parent key stays absent, child keeps parent.
    env.click_and_type(cx, "cu-input:group.name", "Work Renamed");
    env.click(cx, "group-modal-save");
    env.wait_app(cx, 5000, "renamed group saved", |app, _| {
        app.test_connections_group_modal().is_none()
    });
    wait_global(&mut env, cx, "group renamed", |y| {
        yaml_str(y, &["profiles", "groups", work_id.as_str(), "name"]) == Some("Work Renamed")
    });
    let yaml = parse_yaml(&env.global_content());
    assert_eq!(
        yaml_get(&yaml, &["profiles", "groups", work_id.as_str(), "parent"]),
        None
    );
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", work_id.as_str(), "icon"]),
        Some("far fa-folder")
    );
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", work_id.as_str(), "color"]),
        Some("#000000")
    );
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", child_id.as_str(), "parent"]),
        Some(work_id.as_str())
    );
    wait_poll(&mut env, cx, 4000, "header label updated", |env, cx| {
        env.find(cx, &format!("conn-ui-group-{work_id}")).label() == Some("Work Renamed")
    });

    // Empty group name is rejected: modal remains and no group is written.
    let groups_before = yaml_get(&parse_yaml(&env.global_content()), &["profiles", "groups"])
        .and_then(Yaml::as_mapping)
        .map(|m| m.len())
        .unwrap_or(0);
    open_new_menu(&mut env, cx);
    env.click(cx, "connections-new-group");
    wait_group_modal(&mut env, cx);
    env.click(cx, "group-modal-save");
    settle(&mut env, cx, 300);
    assert!(
        env.app_read(cx, |app, _| app.test_connections_group_modal())
            .is_some(),
        "empty group name must keep the group modal open"
    );
    let groups_after = yaml_get(&parse_yaml(&env.global_content()), &["profiles", "groups"])
        .and_then(Yaml::as_mapping)
        .map(|m| m.len())
        .unwrap_or(0);
    assert_eq!(groups_after, groups_before);
    env.click(cx, "group-modal-cancel");
    env.wait_app(cx, 3000, "group modal cancelled", |app, _| {
        app.test_connections_group_modal().is_none()
    });
}

// ---------------------------------------------------------------------------
// 9. Group defaults modal and restore
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn group_defaults_modal_save_and_restore(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let gid = create_group(&mut env, cx, "Alpha");
    env.wait_element(
        cx,
        &format!("conn-ui-group-{gid}"),
        true,
        5000,
        "alpha header",
    );

    env.hover_and_click(
        cx,
        &format!("conn-ui-group-{gid}"),
        &format!("conn-edit-group-{gid}"),
    );
    wait_group_modal(&mut env, cx);
    for kind in ["local", "ssh", "serial", "telnet", "wsl"] {
        assert!(
            env.exists(cx, &format!("ui-group-default-{kind}")),
            "group modal should expose defaults row {kind}"
        );
    }

    // Clicking a defaults row opens the defaults-modal variant over the group modal.
    env.click(cx, "ui-group-default-telnet");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("telnet"));
    assert!(modal_defaults_mode(&env, cx));
    assert!(!env.exists(cx, "cu-input:modal.name"));
    assert!(env.app_read(cx, |app, _| app.test_connections_group_modal().is_some()));

    env.click_and_type(cx, "cu-input:modal.host", "console.example");
    env.click_and_type(cx, "cu-input:modal.port", "2323");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    assert!(
        env.app_read(cx, |app, _| app.test_connections_group_modal().is_some()),
        "group modal stays open after group defaults save"
    );
    wait_global(&mut env, cx, "group telnet default host saved", |y| {
        yaml_str(
            y,
            &[
                "profiles",
                "groups",
                gid.as_str(),
                "defaults",
                "telnet",
                "connection",
                "host",
            ],
        ) == Some("console.example")
    });
    let yaml = parse_yaml(&env.global_content());
    assert_eq!(
        yaml_u64(
            &yaml,
            &[
                "profiles",
                "groups",
                gid.as_str(),
                "defaults",
                "telnet",
                "connection",
                "port",
            ],
        ),
        Some(2323)
    );

    // Esc inside a second defaults modal closes only the modal.
    env.click(cx, "ui-group-default-ssh");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("ssh"));
    assert!(modal_defaults_mode(&env, cx));
    env.press(cx, "escape");
    wait_modal_closed(&mut env, cx);
    assert!(
        env.app_read(cx, |app, _| app.test_connections_group_modal().is_some()),
        "Esc in defaults modal must not close the group modal"
    );

    // Restore button (hover container conn-grp-def-telnet) removes saved defaults.
    env.hover(cx, "ui-group-default-telnet");
    env.click(cx, "ui-group-default-restore-telnet");
    wait_global(&mut env, cx, "group telnet defaults removed", |y| {
        yaml_get(
            y,
            &["profiles", "groups", gid.as_str(), "defaults", "telnet"],
        )
        .is_none()
    });

    // Esc closes the group modal (focus the name field first so the keystroke
    // is routed through the app root after the defaults modal input unmounted).
    env.click(cx, "cu-input:group.name");
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "group modal closed", |app, _| {
        app.test_connections_group_modal().is_none()
    });
}

// ---------------------------------------------------------------------------
// 10. Group deletion (empty and non-empty)
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn group_delete_empty_and_nonempty(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let gid = create_group(&mut env, cx, "Empty");
    let header = format!("conn-ui-group-{gid}");
    let del_btn = format!("conn-del-group-{gid}");
    env.wait_element(cx, &header, true, 5000, "empty group header");

    // Empty group: keep button, no move button.
    env.hover_and_click(cx, &header, &del_btn);
    env.wait_app(cx, 3000, "group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_delete_group()),
        Some((gid.clone(), "Empty".to_string(), false))
    );
    assert!(env.exists(cx, "group-delete-keep"));
    assert!(env.exists(cx, "group-delete-confirm"));
    assert!(!env.exists(cx, "group-delete-move"));
    env.click(cx, "group-delete-keep");
    env.wait_app(cx, 3000, "group delete cancelled", |app, _| {
        app.test_connections_delete_group().is_none()
    });
    assert!(env.exists(cx, &header));
    assert!(yaml_get(
        &parse_yaml(&env.global_content()),
        &["profiles", "groups", gid.as_str()]
    )
    .is_some());

    // Esc cancels without deleting.
    env.hover_and_click(cx, &header, &del_btn);
    env.wait_app(cx, 3000, "group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "group delete closed by Esc", |app, _| {
        app.test_connections_delete_group().is_none()
    });
    assert!(env.exists(cx, &header));

    // Backdrop click cancels without deleting.
    env.hover_and_click(cx, &header, &del_btn);
    env.wait_app(cx, 3000, "group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    env.click_point(cx, 50.0, 50.0);
    env.wait_app(cx, 3000, "group delete closed by backdrop", |app, _| {
        app.test_connections_delete_group().is_none()
    });
    assert!(env.exists(cx, &header));

    // Confirm deletes the empty group.
    env.hover_and_click(cx, &header, &del_btn);
    env.wait_app(cx, 3000, "group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    env.click(cx, "group-delete-confirm");
    wait_poll(&mut env, cx, 8000, "empty group removed", |env, _| {
        yaml_get(
            &parse_yaml(&env.global_content()),
            &["profiles", "groups", gid.as_str()],
        )
        .is_none()
    });
    wait_poll(
        &mut env,
        cx,
        5000,
        "empty group header removed",
        |env, cx| !env.exists(cx, &header),
    );

    // Non-empty group: put gui-local into it, then delete by moving to ungrouped.
    let busy = create_group(&mut env, cx, "Busy");
    env.wait_element(
        cx,
        &format!("conn-ui-group-{busy}"),
        true,
        5000,
        "busy header",
    );
    env.click(cx, "conn-row-gui-local");
    wait_modal(&mut env, cx);
    select_dropdown_label(&mut env, cx, "ui-select-ProfileGroup", "Busy");
    assert_eq!(
        modal_field(&env, cx, "group").as_deref(),
        Some(busy.as_str())
    );
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    wait_profile_yaml(&mut env, cx, "gui-local grouped under Busy", |id, y| {
        id == "gui-local" && yaml_str(y, &["group"]) == Some(busy.as_str())
    });

    let busy_header = format!("conn-ui-group-{busy}");
    let busy_del = format!("conn-del-group-{busy}");
    env.hover_and_click(cx, &busy_header, &busy_del);
    env.wait_app(cx, 3000, "group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    let (id, name, has_profiles) = env
        .app_read(cx, |app, _| app.test_connections_delete_group())
        .expect("delete group state");
    assert_eq!(id, busy);
    assert_eq!(name, "Busy");
    assert!(has_profiles);
    assert!(env.exists(cx, "group-delete-move"));
    assert!(env.exists(cx, "group-delete-confirm"));
    assert!(
        env.exists(cx, "group-delete-keep"),
        "non-empty group confirmation must offer an explicit keep/cancel button"
    );
    env.click(cx, "group-delete-keep");
    env.wait_app(cx, 3000, "nonempty delete kept", |app, _| {
        app.test_connections_delete_group().is_none()
    });
    let still = parse_yaml(&env.profile_content("gui-local").unwrap());
    assert_eq!(yaml_str(&still, &["group"]), Some(busy.as_str()));
    assert!(yaml_get(
        &parse_yaml(&env.global_content()),
        &["profiles", "groups", busy.as_str()]
    )
    .is_some());

    // Backdrop cancels without changing the profile.
    env.hover_and_click(cx, &busy_header, &busy_del);
    env.wait_app(cx, 3000, "group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    env.click_point(cx, 50.0, 50.0);
    env.wait_app(
        cx,
        3000,
        "nonempty delete cancelled by backdrop",
        |app, _| app.test_connections_delete_group().is_none(),
    );
    let still = parse_yaml(&env.profile_content("gui-local").unwrap());
    assert_eq!(yaml_str(&still, &["group"]), Some(busy.as_str()));

    // Move to ungrouped: group definition removed, profile keeps existing without group.
    env.hover_and_click(cx, &busy_header, &busy_del);
    env.wait_app(cx, 3000, "group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    env.click(cx, "group-delete-move");
    wait_poll(&mut env, cx, 8000, "busy group removed", |env, _| {
        yaml_get(
            &parse_yaml(&env.global_content()),
            &["profiles", "groups", busy.as_str()],
        )
        .is_none()
    });
    wait_profile_yaml(
        &mut env,
        cx,
        "gui-local ungrouped after group move",
        |id, y| id == "gui-local" && yaml_str(y, &["group"]).is_none(),
    );
    assert!(env.profile_ids().contains(&"gui-local".to_string()));
    env.wait_element(cx, "conn-row-gui-local", true, 5000, "gui-local row back");
}

// ---------------------------------------------------------------------------
// 11. Advanced settings tab and global defaults
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn advanced_settings_fields_and_global_defaults(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    env.click(cx, "connections-tab-advanced");
    env.wait_element(
        cx,
        "cu-input:advanced.show_recent",
        true,
        4000,
        "show_recent input",
    );

    // show_recent: initial 3, valid 5 persisted, non-numeric shows inline error
    // and is not persisted, 7 persisted and clears the error.
    env.click_and_type(cx, "cu-input:advanced.show_recent", "5");
    wait_global(&mut env, cx, "show_recent = 5", |y| {
        yaml_u64(y, &["profiles", "show_recent"]) == Some(5)
    });
    assert!(env.app_read(cx, |app, _| app
        .test_connections_advanced_recent_error()
        .is_none()));
    env.click_and_type(cx, "cu-input:advanced.show_recent", "abc");
    settle(&mut env, cx, 400);
    assert_eq!(
        yaml_u64(
            &parse_yaml(&env.global_content()),
            &["profiles", "show_recent"]
        ),
        Some(5),
        "non-numeric show_recent must not be persisted"
    );
    assert!(
        env.app_read(cx, |app, _| app
            .test_connections_advanced_recent_error())
            .is_some(),
        "non-numeric show_recent must surface an inline validation error"
    );
    env.click_and_type(cx, "cu-input:advanced.show_recent", "7");
    wait_global(&mut env, cx, "show_recent = 7", |y| {
        yaml_u64(y, &["profiles", "show_recent"]) == Some(7)
    });
    assert!(
        env.app_read(cx, |app, _| app
            .test_connections_advanced_recent_error())
            .is_none(),
        "valid show_recent clears the validation error"
    );

    // show_builtin toggle persists false then true.
    env.click(cx, "ui-advanced-builtin");
    wait_global(&mut env, cx, "show_builtin = false", |y| {
        yaml_bool(y, &["profiles", "show_builtin"]) == Some(false)
    });
    env.click(cx, "ui-advanced-builtin");
    wait_global(&mut env, cx, "show_builtin = true", |y| {
        yaml_bool(y, &["profiles", "show_builtin"]) == Some(true)
    });

    // Terminal identification dropdown (Windows only control).
    if env.exists(cx, "ui-select-TerminalId") {
        let initial = env
            .find(cx, "ui-select-TerminalId")
            .label()
            .map(str::to_string)
            .expect("terminal id label");
        env.click(cx, "ui-select-TerminalId");
        wait_dropdown_open(&mut env, cx, "terminal id dropdown");
        let rows = dropdown_labels(&mut env, cx);
        assert_eq!(rows.len(), 2, "terminal id options: {rows:?}");
        env.click(cx, "ui-dropdown-row-1");
        wait_dropdown_closed(&mut env, cx, "terminal id dropdown closed");
        wait_global(&mut env, cx, "terminal_identification = cygwin", |y| {
            yaml_str(y, &["profiles", "terminal_identification"]) == Some("cygwin")
        });
        wait_poll(
            &mut env,
            cx,
            3000,
            "terminal id label changed",
            |env, cx| env.find(cx, "ui-select-TerminalId").label() != Some(initial.as_str()),
        );
        env.click(cx, "ui-select-TerminalId");
        wait_dropdown_open(&mut env, cx, "terminal id dropdown 2");
        env.click(cx, "ui-dropdown-row-0");
        wait_dropdown_closed(&mut env, cx, "terminal id dropdown closed 2");
        wait_global(&mut env, cx, "terminal_identification = wt", |y| {
            yaml_str(y, &["profiles", "terminal_identification"]) == Some("wt")
        });
        wait_poll(
            &mut env,
            cx,
            3000,
            "terminal id label restored",
            |env, cx| env.find(cx, "ui-select-TerminalId").label() == Some(initial.as_str()),
        );
    }

    // Quick connect default dropdown -> telnet.
    let quick_before = env
        .find(cx, "ui-select-QuickConnect")
        .label()
        .map(str::to_string)
        .expect("quick connect label");
    env.click(cx, "ui-select-QuickConnect");
    wait_dropdown_open(&mut env, cx, "quick connect dropdown");
    let rows = dropdown_labels(&mut env, cx);
    assert_eq!(rows.len(), 3, "quick connect options: {rows:?}");
    env.click(cx, "ui-dropdown-row-1");
    wait_dropdown_closed(&mut env, cx, "quick connect dropdown closed");
    wait_global(&mut env, cx, "default_quick_connect = telnet", |y| {
        yaml_str(y, &["profiles", "default_quick_connect"]) == Some("telnet")
    });
    wait_poll(
        &mut env,
        cx,
        3000,
        "quick connect label changed",
        |env, cx| env.find(cx, "ui-select-QuickConnect").label() != Some(quick_before.as_str()),
    );

    // Global SSH defaults: open defaults modal, save host, restore removes key.
    env.click(cx, "ui-default-row-ssh");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("ssh"));
    assert!(modal_defaults_mode(&env, cx));
    assert!(!env.exists(cx, "cu-input:modal.name"));
    env.click_and_type(cx, "cu-input:modal.host", "bastion.example");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    wait_global(&mut env, cx, "global ssh default host saved", |y| {
        yaml_str(y, &["profiles", "defaults", "ssh", "connection", "host"])
            == Some("bastion.example")
    });
    env.hover_and_click(cx, "ui-default-row-ssh", "ui-default-restore-ssh");
    wait_global(&mut env, cx, "global ssh defaults removed", |y| {
        yaml_get(y, &["profiles", "defaults", "ssh"]).is_none()
    });

    // Local defaults row opens local defaults modal; Esc closes it.
    env.click(cx, "ui-default-row-local");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("local"));
    assert!(modal_defaults_mode(&env, cx));
    env.press(cx, "escape");
    wait_modal_closed(&mut env, cx);
}

// ---------------------------------------------------------------------------
// 12. Modal base fields, save/reopen echo, clear removes keys
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn modal_base_fields_echo_and_clear(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let ops = create_group(&mut env, cx, "Ops");
    env.open_new_template(cx, 0);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("ssh"));

    env.click_and_type(cx, "cu-input:modal.name", "Base Fields SSH");
    env.click_and_type(cx, "cu-input:modal.host", "base.example");

    // Group dropdown selects the user group.
    select_dropdown_label(&mut env, cx, "ui-select-ProfileGroup", "Ops");
    assert_eq!(
        modal_field(&env, cx, "group").as_deref(),
        Some(ops.as_str())
    );

    // Icon / color inputs.
    env.click_and_type(cx, "cu-input:modal.icon", "server");
    env.click_and_type(cx, "cu-input:modal.color", "#A1B2C3");
    assert_eq!(modal_field(&env, cx, "icon").as_deref(), Some("server"));
    assert_eq!(modal_field(&env, cx, "color").as_deref(), Some("#A1B2C3"));

    // disable_dynamic_title toggle.
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_disable_dynamic_title()),
        Some(false)
    );
    env.click(cx, "ui-modal-disable-dynamic");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_disable_dynamic_title()),
        Some(true)
    );

    // SessionEnd dropdown for SSH offers Auto/Keep/Reconnect/Close; choose reconnect.
    env.click(cx, "ui-select-SessionEnd");
    wait_dropdown_open(&mut env, cx, "session end dropdown");
    let rows = dropdown_labels(&mut env, cx);
    assert_eq!(rows.len(), 4, "SSH session-end options: {rows:?}");
    env.click(cx, "ui-dropdown-row-2");
    wait_dropdown_closed(&mut env, cx, "session end dropdown closed");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_session_end()),
        Some("reconnect")
    );

    // Clear-terminal toggle exists for SSH, defaults to on, toggles off.
    assert!(env.exists(cx, "ui-modal-clear-terminal"));
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_clear_terminal()),
        Some(true)
    );
    env.click(cx, "ui-modal-clear-terminal");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_clear_terminal()),
        Some(false)
    );

    // Save and verify persistence.
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let id = wait_profile_yaml(&mut env, cx, "base fields profile", |id, y| {
        id != "gui-local" && yaml_str(y, &["name"]) == Some("Base Fields SSH")
    });
    let saved_content = env.profile_content(&id).unwrap();
    let yaml = parse_yaml(&saved_content);
    assert_eq!(yaml_str(&yaml, &["name"]), Some("Base Fields SSH"));
    assert_eq!(yaml_str(&yaml, &["group"]), Some(ops.as_str()));
    assert_eq!(yaml_str(&yaml, &["icon"]), Some("server"));
    assert_eq!(yaml_str(&yaml, &["color"]), Some("#A1B2C3"));
    assert_eq!(yaml_bool(&yaml, &["disable_dynamic_title"]), Some(true));
    assert_eq!(
        yaml_str(&yaml, &["behavior_on_session_end"]),
        Some("reconnect")
    );
    assert_eq!(
        yaml_bool(&yaml, &["clear_service_messages_on_connect"]),
        Some(false)
    );
    assert_eq!(
        yaml_str(&yaml, &["connection", "host"]),
        Some("base.example")
    );
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "saved row");

    // Reopen from the row: timing/inputs echo the saved YAML.
    env.click(cx, &format!("conn-row-{id}"));
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("ssh"));
    assert_eq!(
        modal_field(&env, cx, "name").as_deref(),
        Some("Base Fields SSH")
    );
    assert_eq!(
        modal_field(&env, cx, "group").as_deref(),
        Some(ops.as_str())
    );
    assert_eq!(modal_field(&env, cx, "icon").as_deref(), Some("server"));
    assert_eq!(modal_field(&env, cx, "color").as_deref(), Some("#A1B2C3"));
    assert_eq!(
        modal_field(&env, cx, "host").as_deref(),
        Some("base.example")
    );
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_disable_dynamic_title()),
        Some(true)
    );
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_session_end()),
        Some("reconnect")
    );
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_clear_terminal()),
        Some(false)
    );
    wait_poll(&mut env, cx, 3000, "modal input echo", |env, cx| {
        modal_input(env, cx, "modal.name") == Some("Base Fields SSH".to_string())
            && modal_input(env, cx, "modal.icon") == Some("server".to_string())
            && modal_input(env, cx, "modal.color") == Some("#A1B2C3".to_string())
            && modal_input(env, cx, "modal.host") == Some("base.example".to_string())
    });

    // Edit + cancel leaves the profile untouched.
    env.click_and_type(cx, "cu-input:modal.name", "Should Not Save");
    assert_eq!(
        modal_field(&env, cx, "name").as_deref(),
        Some("Should Not Save")
    );
    env.click(cx, "connection-modal-cancel");
    wait_modal_closed(&mut env, cx);
    assert_eq!(env.profile_content(&id).unwrap(), saved_content);

    // Edit + backdrop click leaves the profile untouched.
    env.click(cx, &format!("conn-row-{id}"));
    wait_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:modal.name", "Backdrop Discard");
    env.click_point(cx, 50.0, 50.0);
    wait_modal_closed(&mut env, cx);
    assert_eq!(env.profile_content(&id).unwrap(), saved_content);

    // Clearing icon and color removes those keys from YAML.
    env.click(cx, &format!("conn-row-{id}"));
    wait_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:modal.icon", "");
    env.click_and_type(cx, "cu-input:modal.color", "");
    assert_eq!(modal_field(&env, cx, "icon").as_deref(), Some(""));
    assert_eq!(modal_field(&env, cx, "color").as_deref(), Some(""));
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    wait_profile_yaml(&mut env, cx, "icon and color removed", |id2, y| {
        id2 == id && yaml_get(y, &["icon"]).is_none() && yaml_get(y, &["color"]).is_none()
    });
    let yaml = parse_yaml(&env.profile_content(&id).unwrap());
    assert!(
        yaml_get(&yaml, &["icon"]).is_none(),
        "icon still present: {yaml:?}"
    );
    assert!(
        yaml_get(&yaml, &["color"]).is_none(),
        "color still present: {yaml:?}"
    );
}

// ---------------------------------------------------------------------------
// 13. Modal validation errors (icon / color)
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn modal_validation_errors_reject_bad_icon_and_color(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let baseline = user_profile_count(&env);
    let ids_before = env.profile_ids();

    env.open_new_template(cx, 0);
    env.click_and_type(cx, "cu-input:modal.name", "Validation SSH");
    env.click_and_type(cx, "cu-input:modal.host", "v.example");

    // Invalid icon is rejected; modal stays open and nothing is written.
    env.click_and_type(cx, "cu-input:modal.icon", "bogus-icon");
    env.click_modal_save(cx);
    let err = env.wait_modal_error(cx).expect("icon validation error");
    assert!(!err.trim().is_empty(), "icon error must carry a message");
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_present()));
    assert_eq!(
        env.profile_ids(),
        ids_before,
        "no profile created on icon error"
    );

    // Invalid color is rejected as well.
    env.click_and_type(cx, "cu-input:modal.icon", "terminal");
    env.click_and_type(cx, "cu-input:modal.color", "red");
    env.click_modal_save(cx);
    let err = env.wait_modal_error(cx).expect("color validation error");
    assert!(!err.trim().is_empty(), "color error must carry a message");
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_present()));
    assert_eq!(
        env.profile_ids(),
        ids_before,
        "no profile created on color error"
    );

    // Fixing the color saves successfully.
    env.click_and_type(cx, "cu-input:modal.color", "#112233");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let id = wait_profile_yaml(&mut env, cx, "validated profile", |id, y| {
        id != "gui-local" && yaml_str(y, &["name"]) == Some("Validation SSH")
    });
    assert_eq!(user_profile_count(&env), baseline + 1);
    let yaml = parse_yaml(&env.profile_content(&id).unwrap());
    assert_eq!(yaml_str(&yaml, &["icon"]), Some("terminal"));
    assert_eq!(yaml_str(&yaml, &["color"]), Some("#112233"));
}

// ---------------------------------------------------------------------------
// 14. Local profile modal: no clear-terminal, reduced SessionEnd options
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn local_profile_modal_session_end_and_clear_terminal_visibility(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    env.click(cx, "conn-row-gui-local");
    wait_modal(&mut env, cx);
    assert_eq!(modal_kind(&env, cx).as_deref(), Some("local"));
    assert!(
        !env.exists(cx, "ui-modal-clear-terminal"),
        "Local profile must not render the clear-terminal toggle"
    );

    // Local is not connectable: SessionEnd offers Auto/Keep/Close (no Reconnect).
    env.click(cx, "ui-select-SessionEnd");
    wait_dropdown_open(&mut env, cx, "local session end dropdown");
    let rows = dropdown_labels(&mut env, cx);
    assert_eq!(
        rows.len(),
        3,
        "Local profile session-end options (no reconnect): {rows:?}"
    );
    assert!(env.exists(cx, "ui-dropdown-row-0"));
    assert!(env.exists(cx, "ui-dropdown-row-1"));
    assert!(env.exists(cx, "ui-dropdown-row-2"));
    assert!(!env.exists(cx, "ui-dropdown-row-3"));
    env.click(cx, "ui-dropdown-row-2");
    wait_dropdown_closed(&mut env, cx, "local session end dropdown closed");
    assert_eq!(
        env.app_read(cx, |app, _| app.test_connections_modal_session_end()),
        Some("close")
    );

    env.click(cx, "ui-modal-disable-dynamic");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_disable_dynamic_title()),
        Some(true)
    );
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    wait_profile_yaml(&mut env, cx, "local saved session end", |id, y| {
        id == "gui-local" && yaml_str(y, &["behavior_on_session_end"]) == Some("close")
    });
    let yaml = parse_yaml(&env.profile_content("gui-local").unwrap());
    assert_eq!(yaml_bool(&yaml, &["disable_dynamic_title"]), Some(true));
    assert!(
        yaml_get(&yaml, &["clear_service_messages_on_connect"]).is_none(),
        "Local profile must not persist clear_service_messages_on_connect: {yaml:?}"
    );

    // SSH / Serial / Telnet templates do render the clear-terminal toggle.
    for idx in [0usize, 1, 2] {
        env.open_new_template(cx, idx);
        assert!(
            env.exists(cx, "ui-modal-clear-terminal"),
            "template {idx} should render the clear-terminal toggle"
        );
        env.press(cx, "escape");
        wait_modal_closed(&mut env, cx);
    }
}

// ---------------------------------------------------------------------------
// Added regression coverage: group validation, nested group delete, picker
// show_builtin filtering.
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn group_icon_and_color_validation(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let group_count = |env: &HeadlessConnectionsEnv| -> usize {
        yaml_get(&parse_yaml(&env.global_content()), &["profiles", "groups"])
            .and_then(Yaml::as_mapping)
            .map(|m| m.len())
            .unwrap_or(0)
    };
    let before = group_count(&env);

    open_new_menu(&mut env, cx);
    env.click(cx, "connections-new-group");
    wait_group_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:group.name", "Validated");
    env.click_and_type(cx, "cu-input:group.icon", "not-an-icon");
    env.click_and_type(cx, "cu-input:group.color", "#123456");
    env.click(cx, "group-modal-save");
    settle(&mut env, cx, 300);
    assert!(
        env.app_read(cx, |app, _| app.test_connections_group_modal())
            .is_some(),
        "invalid group icon must keep the modal open"
    );
    assert_eq!(group_count(&env), before, "invalid icon must not write a group");

    env.click_and_type(cx, "cu-input:group.icon", "ssh");
    env.click_and_type(cx, "cu-input:group.color", "#zzzzzz");
    env.click(cx, "group-modal-save");
    settle(&mut env, cx, 300);
    assert!(
        env.app_read(cx, |app, _| app.test_connections_group_modal())
            .is_some(),
        "invalid group color must keep the modal open"
    );
    assert_eq!(group_count(&env), before, "invalid color must not write a group");

    env.click_and_type(cx, "cu-input:group.color", "#A1B2C3");
    env.click(cx, "group-modal-save");
    env.wait_app(cx, 5000, "valid group saved", |app, _| {
        app.test_connections_group_modal().is_none()
    });
    let gid = wait_group_id_by_name(&mut env, cx, "Validated");
    let yaml = parse_yaml(&env.global_content());
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", gid.as_str(), "name"]),
        Some("Validated")
    );
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", gid.as_str(), "icon"]),
        Some("ssh")
    );
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", gid.as_str(), "color"]),
        Some("#A1B2C3")
    );

    // Editing an existing group also rejects junk but accepts the legacy
    // default folder icon.
    env.hover_and_click(
        cx,
        &format!("conn-ui-group-{gid}"),
        &format!("conn-edit-group-{gid}"),
    );
    wait_group_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:group.icon", "bad icon");
    env.click(cx, "group-modal-save");
    settle(&mut env, cx, 300);
    assert!(
        env.app_read(cx, |app, _| app.test_connections_group_modal())
            .is_some(),
        "invalid edited icon must keep the modal open"
    );
    let unchanged = parse_yaml(&env.global_content());
    assert_eq!(
        yaml_str(&unchanged, &["profiles", "groups", gid.as_str(), "icon"]),
        Some("ssh"),
        "invalid edited icon must not overwrite the stored icon"
    );
    env.click_and_type(cx, "cu-input:group.icon", "far fa-folder");
    env.click(cx, "group-modal-save");
    env.wait_app(cx, 5000, "edited group saved", |app, _| {
        app.test_connections_group_modal().is_none()
    });
    let yaml = parse_yaml(&env.global_content());
    assert_eq!(
        yaml_str(&yaml, &["profiles", "groups", gid.as_str(), "icon"]),
        Some("far fa-folder")
    );
}

#[gpui_kit::test]
fn group_delete_removes_nested_descendants(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let outer = create_group(&mut env, cx, "Outer");
    open_new_menu(&mut env, cx);
    env.click(cx, "connections-new-group");
    wait_group_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:group.name", "Inner");
    select_dropdown_label(&mut env, cx, "ui-select-ParentGroup", "Outer");
    env.click(cx, "group-modal-save");
    env.wait_app(cx, 5000, "nested group saved", |app, _| {
        app.test_connections_group_modal().is_none()
    });
    let inner = wait_group_id_by_name(&mut env, cx, "Inner");
    assert_eq!(
        yaml_str(
            &parse_yaml(&env.global_content()),
            &["profiles", "groups", inner.as_str(), "parent"]
        ),
        Some(outer.as_str())
    );

    env.wait_element(cx, &format!("conn-ui-group-{outer}"), true, 5000, "outer header");
    env.hover_and_click(
        cx,
        &format!("conn-ui-group-{outer}"),
        &format!("conn-del-group-{outer}"),
    );
    env.wait_app(cx, 3000, "nested group delete dialog", |app, _| {
        app.test_connections_delete_group().is_some()
    });
    let (id, _name, has_profiles) = env
        .app_read(cx, |app, _| app.test_connections_delete_group())
        .expect("delete group state");
    assert_eq!(id, outer);
    assert!(!has_profiles);
    assert!(env.exists(cx, "group-delete-keep"));
    assert!(env.exists(cx, "group-delete-confirm"));
    env.click(cx, "group-delete-confirm");
    wait_poll(&mut env, cx, 8000, "outer and inner groups removed", |env, _| {
        let yaml = parse_yaml(&env.global_content());
        yaml_get(&yaml, &["profiles", "groups", outer.as_str()]).is_none()
            && yaml_get(&yaml, &["profiles", "groups", inner.as_str()]).is_none()
    });
    wait_poll(&mut env, cx, 5000, "nested headers removed", |env, cx| {
        !env.exists(cx, &format!("conn-ui-group-{outer}"))
            && !env.exists(cx, &format!("conn-ui-group-{inner}"))
    });
}

#[gpui_kit::test]
fn picker_respects_show_builtin_toggle(cx: &mut TestAppContext) {
    let mut env = PageEnv::new(cx);
    env.open_settings_connections(cx);

    let (custom_ids, builtin_ids) = env.app_read(cx, |app, _| {
        app.test_connections_default_profile_option_ids()
    });
    assert!(!builtin_ids.is_empty(), "environment should expose builtin profiles");
    assert!(custom_ids.contains(&"gui-local".to_string()));

    // Default (show_builtin = true): picker duplicate list contains custom and
    // builtin/auto profiles.
    open_picker(&mut env, cx);
    let ids_before = env.app_read(cx, |app, _| app.test_connections_picker_profile_ids());
    assert!(ids_before.contains(&"gui-local".to_string()));
    assert!(
        builtin_ids.iter().any(|id| ids_before.contains(id)),
        "picker should list builtin profiles by default: {ids_before:?}"
    );
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "picker closed after default check", |app, _| {
        !app.test_connections_picker_open()
    });

    // Disable "show builtin" in Advanced settings.
    env.click(cx, "connections-tab-advanced");
    env.wait_element(cx, "ui-advanced-builtin", true, 4000, "advanced builtin toggle");
    env.click(cx, "ui-advanced-builtin");
    wait_global(&mut env, cx, "show_builtin = false", |y| {
        yaml_bool(y, &["profiles", "show_builtin"]) == Some(false)
    });
    env.click(cx, "connections-tab-configs");
    env.wait_element(cx, "connections-new", true, 4000, "configs tab after toggle");
    open_picker(&mut env, cx);
    let ids_without_builtin =
        env.app_read(cx, |app, _| app.test_connections_picker_profile_ids());
    assert!(ids_without_builtin.contains(&"gui-local".to_string()));
    assert!(
        ids_without_builtin
            .iter()
            .all(|id| custom_ids.contains(id)),
        "picker must only list custom profiles when show_builtin=false: {ids_without_builtin:?}"
    );
    assert!(
        !ids_without_builtin
            .iter()
            .any(|id| builtin_ids.contains(id)),
        "builtin profiles must be hidden in picker when show_builtin=false"
    );
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "picker closed after hidden check", |app, _| {
        !app.test_connections_picker_open()
    });

    // Re-enable and confirm builtin entries return.
    env.click(cx, "connections-tab-advanced");
    env.wait_element(cx, "ui-advanced-builtin", true, 4000, "advanced builtin toggle 2");
    env.click(cx, "ui-advanced-builtin");
    wait_global(&mut env, cx, "show_builtin = true", |y| {
        yaml_bool(y, &["profiles", "show_builtin"]) == Some(true)
    });
    env.click(cx, "connections-tab-configs");
    env.wait_element(cx, "connections-new", true, 4000, "configs tab after re-enable");
    open_picker(&mut env, cx);
    let ids_again = env.app_read(cx, |app, _| app.test_connections_picker_profile_ids());
    assert!(
        builtin_ids.iter().any(|id| ids_again.contains(id)),
        "builtin profiles should return after show_builtin=true: {ids_again:?}"
    );
    env.press(cx, "escape");
    env.wait_app(cx, 3000, "picker closed after re-enable check", |app, _| {
        !app.test_connections_picker_open()
    });
}
