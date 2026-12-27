//! Headless gpui-kit integration tests for the Local, WSL, Serial and Telnet
//! connection-type edit dialogs: every control is exercised through real
//! pointer/keyboard events, then the saved YAML is verified through Core and
//! the reopened modal is checked for echo.

pub(super) use std::sync::{Mutex, OnceLock};
pub(super) use std::time::{Duration, Instant};

pub(super) use gpui_kit::TestAppContext;
pub(super) use serde_yaml::Value;

pub(super) use super::super::harness::HeadlessConnectionsEnv;

/// Keep per-test isolated Core data roots alive for the whole test run.
///
/// The shared harness passes its temp profiles dir as an `Extra` profile dir,
/// but Core's `ProfileStore::new` also always mounts the default user data
/// dir and writes new profiles there (`%LOCALAPPDATA%\dotterm\profiles`). This
/// is a harness/Core isolation hook gap: without `DOTTERM_DATA_DIR`, parallel
/// worktrees and earlier tests pollute each other's profile lists. Each test
/// gets its own `DOTTERM_DATA_DIR` so Core writes into a private directory.
pub(super) fn isolated_data_dirs() -> &'static Mutex<Vec<tempfile::TempDir>> {
    static DIRS: OnceLock<Mutex<Vec<tempfile::TempDir>>> = OnceLock::new();
    DIRS.get_or_init(|| Mutex::new(Vec::new()))
}

pub(super) fn open_env(cx: &mut TestAppContext) -> HeadlessConnectionsEnv {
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

impl HeadlessConnectionsEnv {
    pub(super) fn modal_field(&self, cx: &mut TestAppContext, key: &str) -> Option<String> {
        self.app_read(cx, |app, _| app.test_connections_modal_field(key))
    }

    pub(super) fn input_value(&self, cx: &mut TestAppContext, key: &str) -> Option<String> {
        self.app_read(cx, |app, app_cx| {
            app.test_connections_input_value(key, app_cx)
        })
    }

    pub(super) fn modal_kind(&self, cx: &mut TestAppContext) -> Option<&'static str> {
        self.app_read(cx, |app, _| app.test_connections_modal_kind())
    }

    pub(super) fn modal_tab(&self, cx: &mut TestAppContext) -> Option<&'static str> {
        self.app_read(cx, |app, _| app.test_connections_modal_tab())
    }

    pub(super) fn session_end(&self, cx: &mut TestAppContext) -> Option<&'static str> {
        self.app_read(cx, |app, _| app.test_connections_modal_session_end())
    }

    pub(super) fn clear_terminal(&self, cx: &mut TestAppContext) -> Option<bool> {
        self.app_read(cx, |app, _| app.test_connections_modal_clear_terminal())
    }

    pub(super) fn argv_mode(&self, cx: &mut TestAppContext) -> bool {
        self.app_read(cx, |app, _| app.test_connections_modal_local_argv_mode())
    }

    pub(super) fn defaults_mode(&self, cx: &mut TestAppContext) -> bool {
        self.app_read(cx, |app, _| app.test_connections_modal_defaults_mode())
    }

    pub(super) fn env_rows(&self, cx: &mut TestAppContext) -> Vec<(String, String)> {
        self.app_read(cx, |app, _| app.test_connections_modal_env())
    }

    pub(super) fn wait_profile_content(
        &mut self,
        cx: &mut TestAppContext,
        id: &str,
        what: &str,
        mut pred: impl FnMut(&str) -> bool,
    ) -> String {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            cx.run_until_parked();
            self.pump_ipc(cx);
            if let Some(content) = self.profile_content(id) {
                if pred(&content) {
                    return content;
                }
            }
            if Instant::now() > deadline {
                panic!("timed out waiting for profile {id}: {what}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub(super) fn wait_global_matches(
        &mut self,
        cx: &mut TestAppContext,
        what: &str,
        mut pred: impl FnMut(&str) -> bool,
    ) -> String {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            cx.run_until_parked();
            self.pump_ipc(cx);
            let content = self.global_content();
            if pred(&content) {
                return content;
            }
            if Instant::now() > deadline {
                panic!("timed out waiting for global.yaml: {what}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

pub(super) fn assert_field(
    env: &HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    key: &str,
    expected: &str,
) {
    assert_eq!(
        env.modal_field(cx, key).as_deref(),
        Some(expected),
        "modal field `{key}`"
    );
}

pub(super) fn assert_input(
    env: &HeadlessConnectionsEnv,
    cx: &mut TestAppContext,
    key: &str,
    expected: &str,
) {
    assert_eq!(
        env.input_value(cx, key).as_deref(),
        Some(expected),
        "input `{key}`"
    );
}

pub(super) fn expect_modal_error(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, needle: &str) {
    let err = env
        .wait_modal_error(cx)
        .unwrap_or_else(|| panic!("expected modal error containing {needle:?}"));
    assert!(
        err.contains(needle),
        "unexpected modal error {err:?}; wanted substring {needle:?}"
    );
    assert!(
        env.exists(cx, "connection-modal-save"),
        "connection modal must stay open after a validation error"
    );
}

pub(super) fn sorted_profile_ids(env: &HeadlessConnectionsEnv) -> Vec<String> {
    let mut ids = env.profile_ids();
    ids.sort();
    ids
}

pub(super) fn yaml_doc(content: &str) -> Value {
    serde_yaml::from_str(content)
        .unwrap_or_else(|e| panic!("failed to parse profile YAML ({e}):\n{content}"))
}

pub(super) fn yaml_at<'a>(doc: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = doc;
    for key in path {
        cur = cur.get(*key)?;
    }
    Some(cur)
}

pub(super) fn scalar_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

pub(super) fn yaml_scalar(doc: &Value, path: &[&str]) -> Option<String> {
    scalar_to_string(yaml_at(doc, path)?)
}

pub(super) fn yaml_list(doc: &Value, path: &[&str]) -> Option<Vec<String>> {
    yaml_at(doc, path)?
        .as_sequence()?
        .iter()
        .map(scalar_to_string)
        .collect()
}

pub(super) fn yaml_map_pairs(doc: &Value, path: &[&str]) -> Option<Vec<(String, String)>> {
    let mapping = yaml_at(doc, path)?.as_mapping()?;
    let mut out: Vec<(String, String)> = mapping
        .iter()
        .filter_map(|(k, v)| Some((k.as_str()?.to_string(), scalar_to_string(v)?)))
        .collect();
    out.sort();
    Some(out)
}

pub(super) fn open_session_end_menu(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.click(cx, "ui-select-SessionEnd");
    env.wait_element(
        cx,
        "ui-dropdown-row-0",
        true,
        2500,
        "session-end dropdown open",
    );
}

pub(super) fn dropdown_labels(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, n: usize) -> Vec<String> {
    (0..n)
        .map(|idx| {
            let id = format!("ui-dropdown-row-{idx}");
            let snap = env.find(cx, &id);
            snap.label()
                .unwrap_or_else(|| panic!("dropdown row {idx} missing accessible label"))
                .to_string()
        })
        .collect()
}
