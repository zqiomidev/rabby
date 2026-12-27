//! Headless gpui-kit integration tests for the Local, WSL, Serial and Telnet
//! connection-type edit dialogs: every control is exercised through real
//! pointer/keyboard events, then the saved YAML is verified through Core and
//! the reopened modal is checked for echo.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use serde_yaml::Value;

use super::harness::HeadlessConnectionsEnv;

/// Keep per-test isolated Core data roots alive for the whole test run.
///
/// The shared harness passes its temp profiles dir as an `Extra` profile dir,
/// but Core's `ProfileStore::new` also always mounts the default user data
/// dir and writes new profiles there (`%LOCALAPPDATA%\dotterm\profiles`). This
/// is a harness/Core isolation hook gap: without `DOTTERM_DATA_DIR`, parallel
/// worktrees and earlier tests pollute each other's profile lists. Each test
/// gets its own `DOTTERM_DATA_DIR` so Core writes into a private directory.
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

impl HeadlessConnectionsEnv {
    fn modal_field(&self, cx: &mut TestAppContext, key: &str) -> Option<String> {
        self.app_read(cx, |app, _| app.test_connections_modal_field(key))
    }

    fn input_value(&self, cx: &mut TestAppContext, key: &str) -> Option<String> {
        self.app_read(cx, |app, app_cx| {
            app.test_connections_input_value(key, app_cx)
        })
    }

    fn modal_kind(&self, cx: &mut TestAppContext) -> Option<&'static str> {
        self.app_read(cx, |app, _| app.test_connections_modal_kind())
    }

    fn modal_tab(&self, cx: &mut TestAppContext) -> Option<&'static str> {
        self.app_read(cx, |app, _| app.test_connections_modal_tab())
    }

    fn session_end(&self, cx: &mut TestAppContext) -> Option<&'static str> {
        self.app_read(cx, |app, _| app.test_connections_modal_session_end())
    }

    fn clear_terminal(&self, cx: &mut TestAppContext) -> Option<bool> {
        self.app_read(cx, |app, _| app.test_connections_modal_clear_terminal())
    }

    fn argv_mode(&self, cx: &mut TestAppContext) -> bool {
        self.app_read(cx, |app, _| app.test_connections_modal_local_argv_mode())
    }

    fn defaults_mode(&self, cx: &mut TestAppContext) -> bool {
        self.app_read(cx, |app, _| app.test_connections_modal_defaults_mode())
    }

    fn env_rows(&self, cx: &mut TestAppContext) -> Vec<(String, String)> {
        self.app_read(cx, |app, _| app.test_connections_modal_env())
    }

    fn wait_profile_content(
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

    fn wait_global_matches(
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

fn assert_field(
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

fn assert_input(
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

fn expect_modal_error(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, needle: &str) {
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

fn sorted_profile_ids(env: &HeadlessConnectionsEnv) -> Vec<String> {
    let mut ids = env.profile_ids();
    ids.sort();
    ids
}

fn yaml_doc(content: &str) -> Value {
    serde_yaml::from_str(content)
        .unwrap_or_else(|e| panic!("failed to parse profile YAML ({e}):\n{content}"))
}

fn yaml_at<'a>(doc: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut cur = doc;
    for key in path {
        cur = cur.get(*key)?;
    }
    Some(cur)
}

fn scalar_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

fn yaml_scalar(doc: &Value, path: &[&str]) -> Option<String> {
    scalar_to_string(yaml_at(doc, path)?)
}

fn yaml_list(doc: &Value, path: &[&str]) -> Option<Vec<String>> {
    yaml_at(doc, path)?
        .as_sequence()?
        .iter()
        .map(scalar_to_string)
        .collect()
}

fn yaml_map_pairs(doc: &Value, path: &[&str]) -> Option<Vec<(String, String)>> {
    let mapping = yaml_at(doc, path)?.as_mapping()?;
    let mut out: Vec<(String, String)> = mapping
        .iter()
        .filter_map(|(k, v)| Some((k.as_str()?.to_string(), scalar_to_string(v)?)))
        .collect();
    out.sort();
    Some(out)
}

fn open_session_end_menu(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext) {
    env.click(cx, "ui-select-SessionEnd");
    env.wait_element(
        cx,
        "ui-dropdown-row-0",
        true,
        2500,
        "session-end dropdown open",
    );
}

fn dropdown_labels(env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext, n: usize) -> Vec<String> {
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

// ---------------------------------------------------------------------------
// Serial
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn serial_create_validates_device_and_defaults_baud(cx: &mut TestAppContext) {
    let mut env = open_env(cx);

    env.open_new_template(cx, 2);
    assert_eq!(env.modal_kind(cx), Some("serial"));
    assert_eq!(env.modal_tab(cx), Some("general"));
    assert!(env.exists(cx, "cu-input:modal.device"));
    assert!(env.exists(cx, "cu-input:modal.baud"));
    assert!(env.exists(cx, "ui-modal-clear-terminal"));
    assert_eq!(env.clear_terminal(cx), Some(false));
    assert!(env.exists(cx, "connection-tab-advanced"));
    // The Serial template ships baud 115200; clearing it must fall back to 115200.
    assert_input(&env, cx, "modal.baud", "115200");

    env.click_and_type(cx, "cu-input:modal.name", "E2E Serial");

    // Empty device is rejected and leaves the modal open with no new profile.
    let before = sorted_profile_ids(&env);
    env.click_modal_save(cx);
    expect_modal_error(&mut env, cx, "请填写串口设备");
    assert_eq!(sorted_profile_ids(&env), before);

    env.click_and_type(cx, "cu-input:modal.device", "COM3");

    // Illegal baud rates are rejected (0, abc) without persisting anything.
    env.click_and_type(cx, "cu-input:modal.baud", "0");
    env.click_modal_save(cx);
    expect_modal_error(&mut env, cx, "波特率应为正整数");
    assert_eq!(sorted_profile_ids(&env), before);

    env.click_and_type(cx, "cu-input:modal.baud", "abc");
    env.click_modal_save(cx);
    expect_modal_error(&mut env, cx, "波特率应为正整数");
    assert_eq!(sorted_profile_ids(&env), before);

    // Leaving baud empty saves the default 115200.
    env.click_and_type(cx, "cu-input:modal.baud", "");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let id = env.wait_profile(cx, "serial profile E2E Serial", |content| {
        content.contains("name: E2E Serial")
    });
    assert!(env.profile_ids().contains(&id), "new profile id in list");
    let content = env.profile_content(&id).expect("serial profile content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "type"]).as_deref(), Some("serial"));
    assert_eq!(yaml_scalar(&doc, &["connection", "device"]).as_deref(), Some("COM3"));
    assert_eq!(yaml_scalar(&doc, &["connection", "baud_rate"]).as_deref(), Some("115200"));
    assert_eq!(yaml_scalar(&doc, &["connection", "parity"]).as_deref(), Some("none"));
    assert_eq!(yaml_scalar(&doc, &["connection", "flow_control"]).as_deref(), Some("none"));
    assert_eq!(yaml_scalar(&doc, &["connection", "slow_send"]).as_deref(), Some("false"));
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "serial row rendered");

    // Reopen: every general field echoes the saved values.
    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "cu-input:modal.device", true, 5000, "serial edit modal open");
    assert_eq!(env.modal_kind(cx), Some("serial"));
    assert_input(&env, cx, "modal.name", "E2E Serial");
    assert_input(&env, cx, "modal.device", "COM3");
    assert_input(&env, cx, "modal.baud", "115200");
    assert_field(&env, cx, "device", "COM3");
    assert_field(&env, cx, "baud", "115200");
    assert_field(&env, cx, "parity", "none");
    assert_field(&env, cx, "flow_control", "none");
    assert_field(&env, cx, "slow_send", "false");
    assert_eq!(env.clear_terminal(cx), Some(false));
    assert!(env.exists(cx, "ui-modal-clear-terminal"));

    // Editing baud to an explicit 9600 persists 9600.
    env.click_and_type(cx, "cu-input:modal.baud", "9600");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let content = env.wait_profile_content(cx, &id, "baud_rate 9600", |c| {
        yaml_scalar(&yaml_doc(c), &["connection", "baud_rate"]).as_deref() == Some("9600")
    });
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "device"]).as_deref(), Some("COM3"));
    assert!(env.profile_ids().contains(&id));
}

#[gpui_kit::test]
fn serial_advanced_controls_parity_flow_and_reopen(cx: &mut TestAppContext) {
    let mut env = open_env(cx);

    env.open_new_template(cx, 2);
    env.click_and_type(cx, "cu-input:modal.name", "E2E Serial Adv");
    env.click_and_type(cx, "cu-input:modal.device", "COM3");
    env.click_and_type(cx, "cu-input:modal.baud", "9600");

    // SessionEnd for connectable Serial has 4 entries; row 3 is 重连.
    open_session_end_menu(&mut env, cx);
    assert_eq!(
        dropdown_labels(&mut env, cx, 4),
        vec!["自动", "保留", "重新连接", "关闭"]
    );
    assert!(!env.exists(cx, "ui-dropdown-row-4"));
    env.click(cx, "ui-dropdown-row-2");
    env.wait_element(cx, "ui-dropdown-row-2", false, 2500, "session-end closed");
    assert_eq!(env.session_end(cx), Some("reconnect"));

    // Serial renders the clear-terminal toggle and starts disabled.
    assert_eq!(env.clear_terminal(cx), Some(false));
    env.click(cx, "ui-modal-clear-terminal");
    assert_eq!(env.clear_terminal(cx), Some(true));

    env.click(cx, "connection-tab-advanced");
    assert_eq!(env.modal_tab(cx), Some("advanced"));
    env.wait_element(cx, "cu-input:modal.data_bits", true, 2500, "serial advanced inputs");
    env.wait_element(cx, "cu-input:modal.stop_bits", true, 2500, "serial advanced inputs");

    // Initial frame values come from the template.
    assert_input(&env, cx, "modal.data_bits", "8");
    assert_input(&env, cx, "modal.stop_bits", "one");
    env.click_and_type(cx, "cu-input:modal.data_bits", "7");
    env.click_and_type(cx, "cu-input:modal.stop_bits", "two");
    assert_input(&env, cx, "modal.data_bits", "7");
    assert_input(&env, cx, "modal.stop_bits", "two");

    // Parity dropdown exposes none/even/odd plus Mark/Space on Windows.
    let parity_labels: Vec<&str> = if cfg!(windows) {
        vec!["无", "偶校验", "奇校验", "Mark", "Space"]
    } else {
        vec!["无", "偶校验", "奇校验"]
    };
    env.click(cx, "ui-select-Parity");
    env.wait_element(cx, "ui-dropdown-row-0", true, 2500, "parity dropdown open");
    assert_eq!(dropdown_labels(&mut env, cx, parity_labels.len()), parity_labels);
    if cfg!(windows) {
        assert!(env.exists(cx, "ui-dropdown-row-4"));
    } else {
        assert!(!env.exists(cx, "ui-dropdown-row-3"));
    }
    env.click(cx, "ui-dropdown-row-0");
    env.wait_element(cx, "ui-dropdown-row-0", false, 2500, "parity dropdown closed");
    assert_field(&env, cx, "parity", "none");

    env.select_dropdown(cx, "ui-select-Parity", 1);
    assert_field(&env, cx, "parity", "even");
    env.select_dropdown(cx, "ui-select-Parity", 2);
    assert_field(&env, cx, "parity", "odd");
    if cfg!(windows) {
        env.select_dropdown(cx, "ui-select-Parity", 3);
        assert_field(&env, cx, "parity", "mark");
        env.select_dropdown(cx, "ui-select-Parity", 4);
        assert_field(&env, cx, "parity", "space");
        env.select_dropdown(cx, "ui-select-Parity", 2);
        assert_field(&env, cx, "parity", "odd");
    }

    // Flow control toggles are mutually exclusive and fall back to none.
    assert_field(&env, cx, "flow_control", "none");
    assert_field(&env, cx, "slow_send", "false");

    env.click(cx, "ui-serial-rtscts");
    assert_field(&env, cx, "flow_control", "hardware");
    env.click(cx, "ui-serial-xon");
    assert_field(&env, cx, "flow_control", "software"); // RTS/CTS turned off
    env.click(cx, "ui-serial-xon");
    assert_field(&env, cx, "flow_control", "none"); // both off
    env.click(cx, "ui-serial-xon");
    assert_field(&env, cx, "flow_control", "software");
    env.click(cx, "ui-serial-rtscts");
    assert_field(&env, cx, "flow_control", "hardware"); // XON turned off

    env.click(cx, "ui-serial-slow-feed");
    assert_field(&env, cx, "slow_send", "true");

    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let id = env.wait_profile(cx, "serial advanced profile", |content| {
        content.contains("name: E2E Serial Adv")
    });
    assert!(env.profile_ids().contains(&id));
    let content = env.profile_content(&id).expect("serial advanced profile content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "type"]).as_deref(), Some("serial"));
    assert_eq!(yaml_scalar(&doc, &["connection", "device"]).as_deref(), Some("COM3"));
    assert_eq!(yaml_scalar(&doc, &["connection", "baud_rate"]).as_deref(), Some("9600"));
    assert_eq!(yaml_scalar(&doc, &["connection", "data_bits"]).as_deref(), Some("7"));
    assert_eq!(yaml_scalar(&doc, &["connection", "stop_bits"]).as_deref(), Some("two"));
    assert_eq!(yaml_scalar(&doc, &["connection", "parity"]).as_deref(), Some("odd"));
    assert_eq!(yaml_scalar(&doc, &["connection", "flow_control"]).as_deref(), Some("hardware"));
    assert_eq!(yaml_scalar(&doc, &["connection", "slow_send"]).as_deref(), Some("true"));
    assert_eq!(
        yaml_scalar(&doc, &["behavior_on_session_end"]).as_deref(),
        Some("reconnect")
    );
    assert_eq!(
        yaml_scalar(&doc, &["clear_service_messages_on_connect"]).as_deref(),
        Some("true")
    );
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "serial adv row");

    // Reopen and verify all advanced controls echo the saved values.
    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "cu-input:modal.device", true, 5000, "serial adv edit modal");
    assert_eq!(env.session_end(cx), Some("reconnect"));
    assert_eq!(env.clear_terminal(cx), Some(true));
    env.click(cx, "connection-tab-advanced");
    assert_eq!(env.modal_tab(cx), Some("advanced"));
    env.wait_element(cx, "cu-input:modal.data_bits", true, 2500, "serial adv edit fields");
    assert_input(&env, cx, "modal.data_bits", "7");
    assert_input(&env, cx, "modal.stop_bits", "two");
    assert_field(&env, cx, "parity", "odd");
    assert_field(&env, cx, "flow_control", "hardware");
    assert_field(&env, cx, "slow_send", "true");
}

#[gpui_kit::test]
fn serial_frame_fields_validate_and_normalize_stop_bits(cx: &mut TestAppContext) {
    let mut env = open_env(cx);

    env.open_new_template(cx, 2);
    env.click_and_type(cx, "cu-input:modal.name", "E2E Serial Frame");
    env.click_and_type(cx, "cu-input:modal.device", "COM9");
    env.click(cx, "connection-tab-advanced");
    assert_eq!(env.modal_tab(cx), Some("advanced"));
    env.wait_element(cx, "cu-input:modal.data_bits", true, 2500, "frame inputs");

    // Out-of-range data bits are rejected and keep the modal open.
    env.click_and_type(cx, "cu-input:modal.data_bits", "9");
    env.click_and_type(cx, "cu-input:modal.stop_bits", "one");
    env.click_modal_save(cx);
    let err = env.wait_modal_error(cx);
    assert!(
        err.as_deref().is_some_and(|m| !m.is_empty()),
        "data_bits=9 should produce a validation error"
    );
    assert!(env.exists(cx, "connection-modal-save"), "modal stays open on error");
    assert!(
        !env.profile_ids().iter().any(|id| id.contains("serial-frame")),
        "invalid frame must not create a profile"
    );

    // Invalid stop bits value is rejected as well.
    env.click_and_type(cx, "cu-input:modal.data_bits", "8");
    env.click_and_type(cx, "cu-input:modal.stop_bits", "3");
    env.click_modal_save(cx);
    let err = env.wait_modal_error(cx);
    assert!(
        err.as_deref().is_some_and(|m| !m.is_empty()),
        "stop_bits=3 should produce a validation error"
    );
    assert!(env.exists(cx, "connection-modal-save"));

    // Numeric shorthand "1" normalizes to the schema value "one".
    env.click_and_type(cx, "cu-input:modal.stop_bits", "1");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let id = env.wait_profile(cx, "serial frame profile", |content| {
        content.contains("name: E2E Serial Frame")
    });
    let content = env.profile_content(&id).expect("serial frame content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "data_bits"]).as_deref(), Some("8"));
    assert_eq!(yaml_scalar(&doc, &["connection", "stop_bits"]).as_deref(), Some("one"));
}

// ---------------------------------------------------------------------------
// Telnet / raw socket
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn telnet_template_validation_save_and_reopen(cx: &mut TestAppContext) {
    let mut env = open_env(cx);

    // SSH default clear-terminal is on; Telnet default must be off.
    env.open_new_template(cx, 0);
    assert_eq!(env.modal_kind(cx), Some("ssh"));
    assert_eq!(env.clear_terminal(cx), Some(true));
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);

    env.open_new_template(cx, 1);
    assert_eq!(env.modal_kind(cx), Some("telnet"));
    assert!(env.exists(cx, "cu-input:modal.host"));
    assert_input(&env, cx, "modal.host", "");
    assert_input(&env, cx, "modal.port", "23");
    assert_eq!(env.clear_terminal(cx), Some(false));
    assert!(env.exists(cx, "ui-modal-clear-terminal"));
    assert!(!env.exists(cx, "connection-tab-advanced"));
    assert_eq!(env.session_end(cx), Some("auto"));

    open_session_end_menu(&mut env, cx);
    assert_eq!(
        dropdown_labels(&mut env, cx, 4),
        vec!["自动", "保留", "重新连接", "关闭"]
    );
    assert!(!env.exists(cx, "ui-dropdown-row-4"));
    env.click(cx, "ui-dropdown-row-2");
    env.wait_element(cx, "ui-dropdown-row-2", false, 2500, "session-end closed");
    assert_eq!(env.session_end(cx), Some("reconnect"));
    env.click(cx, "ui-modal-clear-terminal");
    assert_eq!(env.clear_terminal(cx), Some(true));

    env.click_and_type(cx, "cu-input:modal.name", "E2E Telnet");
    let before = sorted_profile_ids(&env);

    // Empty host is rejected.
    env.click_modal_save(cx);
    expect_modal_error(&mut env, cx, "请填写主机名或 IP");
    assert_eq!(sorted_profile_ids(&env), before);

    env.click_and_type(cx, "cu-input:modal.host", "127.0.0.1");
    for bad_port in ["0", "abc", "70000"] {
        env.click_and_type(cx, "cu-input:modal.port", bad_port);
        env.click_modal_save(cx);
        expect_modal_error(&mut env, cx, "端口应为 1–65535");
        assert_eq!(sorted_profile_ids(&env), before);
    }

    env.click_and_type(cx, "cu-input:modal.port", "2323");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let id = env.wait_profile(cx, "telnet profile E2E Telnet", |content| {
        content.contains("name: E2E Telnet")
    });
    assert!(env.profile_ids().contains(&id));
    let content = env.profile_content(&id).expect("telnet content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "type"]).as_deref(), Some("telnet"));
    assert_eq!(yaml_scalar(&doc, &["connection", "host"]).as_deref(), Some("127.0.0.1"));
    assert_eq!(yaml_scalar(&doc, &["connection", "port"]).as_deref(), Some("2323"));
    assert_eq!(
        yaml_scalar(&doc, &["behavior_on_session_end"]).as_deref(),
        Some("reconnect")
    );
    assert_eq!(
        yaml_scalar(&doc, &["clear_service_messages_on_connect"]).as_deref(),
        Some("true")
    );
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "telnet row");

    // Reopen echoes host/port and left-column conditions.
    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "cu-input:modal.host", true, 5000, "telnet edit modal");
    assert_input(&env, cx, "modal.name", "E2E Telnet");
    assert_input(&env, cx, "modal.host", "127.0.0.1");
    assert_input(&env, cx, "modal.port", "2323");
    assert_eq!(env.session_end(cx), Some("reconnect"));
    assert_eq!(env.clear_terminal(cx), Some(true));

    // Clearing the port removes connection.port from YAML.
    env.click_and_type(cx, "cu-input:modal.port", "");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let content = env.wait_profile_content(cx, &id, "telnet port removed", |content| {
        yaml_at(&yaml_doc(content), &["connection", "port"]).is_none()
    });
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "host"]).as_deref(), Some("127.0.0.1"));
}

#[gpui_kit::test]
fn raw_socket_template_reuses_telnet_kind(cx: &mut TestAppContext) {
    let mut env = open_env(cx);

    env.open_new_template(cx, 3);
    // Raw socket template currently reuses the Telnet modal/connection kind.
    assert_eq!(env.modal_kind(cx), Some("telnet"));
    assert_input(&env, cx, "modal.host", "");
    assert_input(&env, cx, "modal.port", "1234");
    assert_eq!(env.clear_terminal(cx), Some(false));
    assert!(env.exists(cx, "ui-modal-clear-terminal"));
    assert!(!env.exists(cx, "connection-tab-advanced"));

    env.click_and_type(cx, "cu-input:modal.name", "E2E Raw Socket");
    env.click_and_type(cx, "cu-input:modal.host", "10.0.0.5");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let id = env.wait_profile(cx, "raw socket profile", |content| {
        content.contains("name: E2E Raw Socket")
    });
    assert!(env.profile_ids().contains(&id));
    let content = env.profile_content(&id).expect("raw socket content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "type"]).as_deref(), Some("telnet"));
    assert_eq!(yaml_scalar(&doc, &["connection", "host"]).as_deref(), Some("10.0.0.5"));
    assert_eq!(yaml_scalar(&doc, &["connection", "port"]).as_deref(), Some("1234"));
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "raw socket row");

    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "cu-input:modal.host", true, 5000, "raw socket edit modal");
    assert_input(&env, cx, "modal.host", "10.0.0.5");
    assert_input(&env, cx, "modal.port", "1234");
}

// ---------------------------------------------------------------------------
// Local
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn local_edit_existing_echo_and_session_end_options(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    env.wait_element(cx, "conn-row-gui-local", true, 5000, "fixture local row");

    env.click(cx, "conn-row-gui-local");
    env.wait_element(cx, "cu-input:modal.local_command", true, 5000, "local edit modal");
    assert_eq!(env.modal_kind(cx), Some("local"));
    assert_input(&env, cx, "modal.name", "A GUI Local");
    assert_input(&env, cx, "modal.local_command", "cmd.exe /Q");
    assert_input(&env, cx, "modal.cwd", "");
    assert_field(&env, cx, "local_command", "cmd.exe /Q");
    assert!(!env.argv_mode(cx));
    // Local is not connectable: no clear-terminal row, no Advanced tab.
    assert!(!env.exists(cx, "ui-modal-clear-terminal"));
    assert_eq!(env.clear_terminal(cx), Some(false));
    assert!(!env.exists(cx, "connection-tab-advanced"));

    // SessionEnd options are auto/keep/close only (no reconnect).
    open_session_end_menu(&mut env, cx);
    assert_eq!(dropdown_labels(&mut env, cx, 3), vec!["自动", "保留", "关闭"]);
    assert!(!env.exists(cx, "ui-dropdown-row-3"), "Local has no reconnect option");
    env.click(cx, "ui-dropdown-row-2");
    env.wait_element(cx, "ui-dropdown-row-2", false, 2500, "session-end closed");
    assert_eq!(env.session_end(cx), Some("close"));
    assert_ne!(env.session_end(cx), Some("reconnect"));

    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let content = env.wait_profile_content(cx, "gui-local", "session end close saved", |c| {
        yaml_scalar(&yaml_doc(c), &["behavior_on_session_end"]).as_deref() == Some("close")
    });
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "shell", "program"]).as_deref(), Some("cmd.exe"));
    assert_eq!(yaml_list(&doc, &["connection", "shell", "args"]), Some(vec!["/Q".to_string()]));
    assert!(env.profile_ids().contains(&"gui-local".to_string()));

    // Reopening echoes the saved session-end choice and command.
    env.click(cx, "conn-row-gui-local");
    env.wait_element(cx, "cu-input:modal.local_command", true, 5000, "local re-edit modal");
    assert_input(&env, cx, "modal.local_command", "cmd.exe /Q");
    assert_eq!(env.session_end(cx), Some("close"));
}

#[gpui_kit::test]
fn local_duplicate_argv_env_save_and_reopen(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    let shell_id = env
        .profile_ids()
        .into_iter()
        .find(|id| id == "auto-shell-powershell")
        .or_else(|| {
            env.profile_ids()
                .into_iter()
                .find(|id| id.starts_with("auto-shell-"))
        })
        .expect("environment should auto-detect a local shell profile");

    // Clone a preset-only local shell profile (program empty) so switching to
    // argv mode splits the typed command line properly.
    env.click_and_type(cx, "connections-filter-box", &shell_id);
    env.wait_app(cx, 2500, "local shell filter applied", |app, _| {
        app.test_connections_filter() == shell_id.as_str()
    });
    env.wait_element(cx, &format!("conn-row-{shell_id}"), true, 5000, "auto shell row");
    env.hover_and_click(
        cx,
        &format!("conn-row-{shell_id}"),
        &format!("conn-dup-{shell_id}"),
    );
    env.wait_element(cx, "cu-input:modal.local_command", true, 5000, "local clone modal");
    assert_eq!(env.modal_kind(cx), Some("local"));
    assert_input(&env, cx, "modal.local_command", "");
    assert!(!env.exists(cx, "ui-modal-clear-terminal"));
    env.click_and_type(cx, "cu-input:modal.name", "E2E Local Clone");

    // Command line with quoted Windows path -> argv mode splits tokens.
    let command = r#""C:\Program Files\Git\bin\bash.exe" -l"#;
    env.click_and_type(cx, "cu-input:modal.local_command", command);
    assert_input(&env, cx, "modal.local_command", command);
    assert_field(&env, cx, "local_command", command);

    env.click(cx, "ui-local-switch-argv");
    assert!(env.argv_mode(cx));
    env.wait_element(cx, "cu-input:modal.local_program", true, 2500, "argv program");
    env.wait_element(cx, "cu-input:modal.local_arg.0", true, 2500, "argv first arg");
    assert!(!env.exists(cx, "cu-input:modal.local_command"));
    assert_input(
        &env,
        cx,
        "modal.local_program",
        r#"C:\Program Files\Git\bin\bash.exe"#,
    );
    assert_input(&env, cx, "modal.local_arg.0", "-l");

    env.click_and_type(cx, "cu-input:modal.local_arg.0", "-lc");
    assert_input(&env, cx, "modal.local_arg.0", "-lc");
    env.click(cx, "ui-local-arg-add");
    env.wait_element(cx, "cu-input:modal.local_arg.1", true, 2500, "second arg input");
    env.click_and_type(cx, "cu-input:modal.local_arg.1", "echo hi");
    assert_input(&env, cx, "modal.local_arg.1", "echo hi");

    env.click(cx, "ui-local-arg-del-0");
    env.wait_element(cx, "ui-local-arg-1", false, 2500, "second arg row removed");
    env.wait_element(cx, "cu-input:modal.local_arg.1", false, 2500, "second arg input removed");
    assert_input(&env, cx, "modal.local_arg.0", "echo hi");

    // Switching back joins the program/args into one quoted command line.
    env.click(cx, "ui-local-switch-command");
    assert!(!env.argv_mode(cx));
    env.wait_element(cx, "cu-input:modal.local_command", true, 2500, "command input back");
    assert!(!env.exists(cx, "cu-input:modal.local_program"));
    assert_field(
        &env,
        cx,
        "local_command",
        r#""C:\Program Files\Git\bin\bash.exe" "echo hi""#,
    );
    assert_input(
        &env,
        cx,
        "modal.local_command",
        r#""C:\Program Files\Git\bin\bash.exe" "echo hi""#,
    );

    // Working directory.
    env.click_and_type(cx, "cu-input:modal.cwd", r"C:\work");
    assert_input(&env, cx, "modal.cwd", r"C:\work");

    // Environment rows: add, fill, add empty, delete empty, re-add empty row
    // that must be ignored on save.
    env.click(cx, "ui-env-add");
    env.wait_element(cx, "cu-input:modal.env.0.key", true, 2500, "env row 0");
    env.click_and_type(cx, "cu-input:modal.env.0.key", "FOO");
    env.click_and_type(cx, "cu-input:modal.env.0.value", "bar");
    assert_eq!(
        env.env_rows(cx),
        vec![("FOO".to_string(), "bar".to_string())]
    );
    env.click(cx, "ui-env-add");
    env.wait_element(cx, "cu-input:modal.env.1.key", true, 2500, "env row 1");
    env.click(cx, "ui-env-del-1");
    env.wait_element(cx, "cu-input:modal.env.1.key", false, 2500, "env row 1 removed");
    assert_eq!(
        env.env_rows(cx),
        vec![("FOO".to_string(), "bar".to_string())]
    );
    env.click(cx, "ui-env-add");
    env.wait_element(cx, "cu-input:modal.env.1.key", true, 2500, "env empty row re-added");
    assert_eq!(env.env_rows(cx).len(), 2);
    assert_eq!(env.env_rows(cx)[1], (String::new(), String::new()));

    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let id = env.wait_profile(cx, "local clone profile", |content| {
        content.contains("name: E2E Local Clone")
    });
    assert_ne!(id, "gui-local");
    assert!(env.profile_ids().contains(&id));
    let content = env.profile_content(&id).expect("local clone content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "type"]).as_deref(), Some("local"));
    assert_eq!(
        yaml_scalar(&doc, &["connection", "shell", "program"]).as_deref(),
        Some(r#"C:\Program Files\Git\bin\bash.exe"#)
    );
    assert_eq!(
        yaml_list(&doc, &["connection", "shell", "args"]),
        Some(vec!["echo hi".to_string()])
    );
    assert!(
        yaml_at(&doc, &["connection", "shell", "preset"]).is_none(),
        "preset must be removed when program/args are set"
    );
    assert_eq!(yaml_scalar(&doc, &["connection", "cwd"]).as_deref(), Some(r"C:\work"));
    assert_eq!(
        yaml_map_pairs(&doc, &["connection", "env"]),
        Some(vec![("FOO".to_string(), "bar".to_string())])
    );
    env.click_and_type(cx, "connections-filter-box", "");
    env.wait_app(cx, 2500, "local filter cleared", |app, _| {
        app.test_connections_filter().is_empty()
    });
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "local clone row");

    // Reopen and echo every Local field.
    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "cu-input:modal.local_command", true, 5000, "local clone edit modal");
    assert_input(&env, cx, "modal.name", "E2E Local Clone");
    assert_input(
        &env,
        cx,
        "modal.local_command",
        r#""C:\Program Files\Git\bin\bash.exe" "echo hi""#,
    );
    assert_input(&env, cx, "modal.cwd", r"C:\work");
    assert_eq!(
        env.env_rows(cx),
        vec![("FOO".to_string(), "bar".to_string())]
    );
    assert_input(&env, cx, "modal.env.0.key", "FOO");
    assert_input(&env, cx, "modal.env.0.value", "bar");
    assert!(!env.exists(cx, "cu-input:modal.env.1.key"));
    assert!(!env.exists(cx, "ui-modal-clear-terminal"));

    env.click(cx, "ui-local-switch-argv");
    assert!(env.argv_mode(cx));
    env.wait_element(cx, "cu-input:modal.local_program", true, 2500, "reopen argv program");
    assert_input(
        &env,
        cx,
        "modal.local_program",
        r#"C:\Program Files\Git\bin\bash.exe"#,
    );
    assert_input(&env, cx, "modal.local_arg.0", "echo hi");
}

#[gpui_kit::test]
fn local_duplicate_fixture_row_and_argv_roundtrip(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    env.wait_element(cx, "conn-row-gui-local", true, 5000, "fixture local row");

    // Clone the fixture Local profile (program cmd.exe is prefilled).
    env.hover_and_click(cx, "conn-row-gui-local", "conn-dup-gui-local");
    env.wait_element(cx, "cu-input:modal.local_command", true, 5000, "fixture clone modal");
    assert_eq!(env.modal_kind(cx), Some("local"));
    assert_input(&env, cx, "modal.local_command", "cmd.exe /Q");
    assert_input(&env, cx, "modal.name", "A GUI Local 副本");
    assert!(!env.exists(cx, "ui-modal-clear-terminal"));
    env.click_and_type(cx, "cu-input:modal.name", "E2E Local Fixture Clone");

    // Editing the command line then switching to argv must re-split from the
    // current command line instead of keeping the stale prefilled program.
    env.click_and_type(cx, "cu-input:modal.local_command", "pwsh -NoLogo");
    env.click(cx, "ui-local-switch-argv");
    assert!(env.argv_mode(cx));
    env.wait_element(cx, "cu-input:modal.local_program", true, 2500, "argv program");
    assert_input(&env, cx, "modal.local_program", "pwsh");
    assert_input(&env, cx, "modal.local_arg.0", "-NoLogo");

    env.click(cx, "ui-local-switch-command");
    assert!(!env.argv_mode(cx));
    env.wait_element(cx, "cu-input:modal.local_command", true, 2500, "command input back");
    assert_field(&env, cx, "local_command", "pwsh -NoLogo");
    assert_input(&env, cx, "modal.local_command", "pwsh -NoLogo");

    env.click_modal_save(cx);
    env.wait_modal_closed(cx);
    let id = env.wait_profile(cx, "fixture local clone", |content| {
        content.contains("name: E2E Local Fixture Clone")
    });
    assert_ne!(id, "gui-local");
    assert!(env.profile_ids().contains(&id));
    let content = env.profile_content(&id).expect("fixture clone content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "type"]).as_deref(), Some("local"));
    assert_eq!(
        yaml_scalar(&doc, &["connection", "shell", "program"]).as_deref(),
        Some("pwsh")
    );
    assert_eq!(
        yaml_list(&doc, &["connection", "shell", "args"]),
        Some(vec!["-NoLogo".to_string()])
    );
    assert!(yaml_at(&doc, &["connection", "shell", "preset"]).is_none());
}

// ---------------------------------------------------------------------------
// WSL
// ---------------------------------------------------------------------------

fn find_auto_wsl_profile(env: &HeadlessConnectionsEnv) -> String {
    env.profile_ids()
        .into_iter()
        .find(|id| id.starts_with("auto-wsl-"))
        .expect("environment should auto-detect a WSL distribution profile")
}

#[gpui_kit::test]
fn wsl_duplicate_modal_kind_shell_presets_and_cancel(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    let wsl_id = find_auto_wsl_profile(&env);
    assert_eq!(wsl_id, "auto-wsl-ubuntu-24-04");
    let before = sorted_profile_ids(&env);

    env.click_and_type(cx, "connections-filter-box", &wsl_id);
    env.wait_app(cx, 2500, "wsl filter applied", |app, _| {
        app.test_connections_filter() == wsl_id.as_str()
    });
    env.wait_element(cx, &format!("conn-row-{wsl_id}"), true, 5000, "auto wsl row");
    // Read-only auto-detected rows can still be cloned into a user Profile.
    env.hover_and_click(cx, &format!("conn-row-{wsl_id}"), &format!("conn-dup-{wsl_id}"));
    env.wait_element(cx, "cu-input:modal.wsl_distro", true, 5000, "wsl clone modal");
    assert_eq!(env.modal_kind(cx), Some("wsl"));
    assert!(!env.exists(cx, "ui-modal-clear-terminal"));
    assert_eq!(env.clear_terminal(cx), Some(false));
    assert!(!env.exists(cx, "connection-tab-advanced"));

    assert_input(&env, cx, "modal.wsl_distro", "Ubuntu-24.04");
    assert_input(&env, cx, "modal.wsl_user", "");
    assert_input(&env, cx, "modal.wsl_program", "");
    assert_field(&env, cx, "wsl_shell", "auto");
    assert!(
        env.input_value(cx, "modal.name")
            .is_some_and(|name| name.contains("WSL")),
        "clone prefills source name"
    );

    // WslShell dropdown exposes auto/bash/zsh/fish and maps each index.
    env.click(cx, "ui-select-WslShell");
    env.wait_element(cx, "ui-dropdown-row-0", true, 2500, "wsl shell dropdown");
    assert_eq!(
        dropdown_labels(&mut env, cx, 4),
        vec!["自动", "bash", "zsh", "fish"]
    );
    assert!(!env.exists(cx, "ui-dropdown-row-4"));
    env.click(cx, "ui-dropdown-row-0");
    env.wait_element(cx, "ui-dropdown-row-0", false, 2500, "wsl shell closed");
    assert_field(&env, cx, "wsl_shell", "auto");
    env.select_dropdown(cx, "ui-select-WslShell", 1);
    assert_field(&env, cx, "wsl_shell", "bash");
    env.select_dropdown(cx, "ui-select-WslShell", 2);
    assert_field(&env, cx, "wsl_shell", "zsh");
    env.select_dropdown(cx, "ui-select-WslShell", 3);
    assert_field(&env, cx, "wsl_shell", "fish");

    // WSL SessionEnd has no reconnect entry (3 items, third is close).
    open_session_end_menu(&mut env, cx);
    assert_eq!(dropdown_labels(&mut env, cx, 3), vec!["自动", "保留", "关闭"]);
    assert!(!env.exists(cx, "ui-dropdown-row-3"), "WSL has no reconnect option");
    env.click(cx, "ui-dropdown-row-2");
    env.wait_element(cx, "ui-dropdown-row-2", false, 2500, "session-end closed");
    assert_eq!(env.session_end(cx), Some("close"));
    assert_ne!(env.session_end(cx), Some("reconnect"));

    // Cancelling a clone creates nothing.
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);
    assert_eq!(sorted_profile_ids(&env), before);
}

#[gpui_kit::test]
fn wsl_full_fields_save_and_reopen(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    let wsl_id = find_auto_wsl_profile(&env);
    env.click_and_type(cx, "connections-filter-box", &wsl_id);
    env.wait_app(cx, 2500, "wsl filter applied", |app, _| {
        app.test_connections_filter() == wsl_id.as_str()
    });
    env.wait_element(cx, &format!("conn-row-{wsl_id}"), true, 5000, "auto wsl row");

    env.hover_and_click(cx, &format!("conn-row-{wsl_id}"), &format!("conn-dup-{wsl_id}"));
    env.wait_element(cx, "cu-input:modal.wsl_distro", true, 5000, "wsl clone modal");
    assert_eq!(env.modal_kind(cx), Some("wsl"));
    env.click_and_type(cx, "cu-input:modal.name", "E2E WSL Clone");
    env.click_and_type(cx, "cu-input:modal.wsl_distro", "Ubuntu-24.04");
    env.click_and_type(cx, "cu-input:modal.wsl_user", "dev");
    env.select_dropdown(cx, "ui-select-WslShell", 2);
    assert_field(&env, cx, "wsl_shell", "zsh");
    env.click_and_type(cx, "cu-input:modal.wsl_program", "/bin/bash");
    let args = r#"-l -c "echo hi""#;
    env.click_and_type(cx, "cu-input:modal.wsl_args", args);
    assert_input(&env, cx, "modal.wsl_args", args);
    env.click_and_type(cx, "cu-input:modal.cwd", "/home/dev/proj");

    // Environment rows add/delete, leaving an empty row ignored on save.
    env.click(cx, "ui-env-add");
    env.wait_element(cx, "cu-input:modal.env.0.key", true, 2500, "wsl env row 0");
    env.click_and_type(cx, "cu-input:modal.env.0.key", "EDITOR");
    env.click_and_type(cx, "cu-input:modal.env.0.value", "nvim");
    env.click(cx, "ui-env-add");
    env.wait_element(cx, "cu-input:modal.env.1.key", true, 2500, "wsl env row 1");
    env.click(cx, "ui-env-del-1");
    env.wait_element(cx, "cu-input:modal.env.1.key", false, 2500, "wsl env row 1 removed");
    assert_eq!(
        env.env_rows(cx),
        vec![("EDITOR".to_string(), "nvim".to_string())]
    );
    env.click(cx, "ui-env-add");
    env.wait_element(cx, "cu-input:modal.env.1.key", true, 2500, "wsl env empty row");
    assert_eq!(env.env_rows(cx).len(), 2);

    // WSL SessionEnd selects close (no reconnect entry).
    open_session_end_menu(&mut env, cx);
    assert!(!env.exists(cx, "ui-dropdown-row-3"));
    env.click(cx, "ui-dropdown-row-2");
    env.wait_element(cx, "ui-dropdown-row-2", false, 2500, "session-end closed");
    assert_eq!(env.session_end(cx), Some("close"));

    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let id = env.wait_profile(cx, "wsl clone profile", |content| {
        content.contains("name: E2E WSL Clone")
    });
    assert_ne!(id, wsl_id);
    assert!(env.profile_ids().contains(&id));
    let content = env.profile_content(&id).expect("wsl clone content");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_scalar(&doc, &["connection", "type"]).as_deref(), Some("wsl"));
    assert_eq!(yaml_scalar(&doc, &["connection", "distro"]).as_deref(), Some("Ubuntu-24.04"));
    assert_eq!(yaml_scalar(&doc, &["connection", "username"]).as_deref(), Some("dev"));
    assert_eq!(
        yaml_scalar(&doc, &["connection", "shell", "preset"]).as_deref(),
        Some("zsh")
    );
    assert_eq!(
        yaml_scalar(&doc, &["connection", "shell", "program"]).as_deref(),
        Some("/bin/bash")
    );
    assert_eq!(
        yaml_list(&doc, &["connection", "shell", "args"]),
        Some(vec!["-l".to_string(), "-c".to_string(), "echo hi".to_string()])
    );
    assert_eq!(
        yaml_scalar(&doc, &["connection", "cwd"]).as_deref(),
        Some("/home/dev/proj")
    );
    assert_eq!(
        yaml_map_pairs(&doc, &["connection", "env"]),
        Some(vec![("EDITOR".to_string(), "nvim".to_string())])
    );
    assert_eq!(
        yaml_scalar(&doc, &["behavior_on_session_end"]).as_deref(),
        Some("close")
    );
    assert!(
        yaml_at(&doc, &["clear_service_messages_on_connect"]).is_none(),
        "WSL is not connectable and must not write clear_service_messages_on_connect"
    );
    env.click_and_type(cx, "connections-filter-box", "");
    env.wait_app(cx, 2500, "wsl filter cleared", |app, _| {
        app.test_connections_filter().is_empty()
    });
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "wsl clone row");

    // Reopen and echo all WSL fields (quoted arguments round-trip intact).
    env.click(cx, &format!("conn-row-{id}"));
    env.wait_element(cx, "cu-input:modal.wsl_distro", true, 5000, "wsl edit modal");
    assert_input(&env, cx, "modal.name", "E2E WSL Clone");
    assert_input(&env, cx, "modal.wsl_distro", "Ubuntu-24.04");
    assert_input(&env, cx, "modal.wsl_user", "dev");
    assert_input(&env, cx, "modal.wsl_program", "/bin/bash");
    assert_input(&env, cx, "modal.wsl_args", r#"-l -c "echo hi""#);
    assert_input(&env, cx, "modal.cwd", "/home/dev/proj");
    assert_field(&env, cx, "wsl_shell", "zsh");
    assert_eq!(
        env.env_rows(cx),
        vec![("EDITOR".to_string(), "nvim".to_string())]
    );
    assert_input(&env, cx, "modal.env.0.key", "EDITOR");
    assert_input(&env, cx, "modal.env.0.value", "nvim");
    assert!(!env.exists(cx, "cu-input:modal.env.1.key"));
    assert!(!env.exists(cx, "ui-modal-clear-terminal"));
    assert_eq!(env.clear_terminal(cx), Some(false));
    assert_eq!(env.session_end(cx), Some("close"));
}

// ---------------------------------------------------------------------------
// Global defaults modal (writes global.yaml through Core)
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn serial_defaults_modal_writes_global_and_restores(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    let initial = env.global_content();
    assert!(
        initial.contains("# headless-e2e-comment"),
        "fixture global comment must be loaded"
    );

    env.click(cx, "connections-tab-advanced");
    env.wait_element(cx, "ui-default-row-serial", true, 5000, "advanced defaults rows");
    assert!(
        env.exists(cx, "ui-default-row-wsl"),
        "WSL should expose a global defaults row like the other types"
    );

    env.click(cx, "ui-default-row-serial");
    env.wait_element(cx, "cu-input:modal.device", true, 5000, "serial defaults modal");
    assert!(env.defaults_mode(cx));
    assert_eq!(env.modal_kind(cx), Some("serial"));
    assert!(!env.exists(cx, "cu-input:modal.name"));

    env.click_and_type(cx, "cu-input:modal.device", "COM7");
    env.click_and_type(cx, "cu-input:modal.baud", "57600");
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let global = env.wait_global_matches(cx, "serial defaults saved", |content| {
        let doc = yaml_doc(content);
        yaml_scalar(&doc, &["profiles", "defaults", "serial", "connection", "device"]).as_deref()
            == Some("COM7")
            && yaml_scalar(&doc, &["profiles", "defaults", "serial", "connection", "baud_rate"])
                .as_deref()
                == Some("57600")
    });
    assert!(
        global.contains("# headless-e2e-comment"),
        "global.yaml comments must be preserved:\n{global}"
    );
    let doc = yaml_doc(&global);
    assert_eq!(
        yaml_scalar(&doc, &["profiles", "defaults", "serial", "connection", "device"]).as_deref(),
        Some("COM7")
    );
    assert_eq!(
        yaml_scalar(&doc, &["profiles", "defaults", "serial", "connection", "baud_rate"]).as_deref(),
        Some("57600")
    );

    env.hover_and_click(cx, "ui-default-row-serial", "ui-default-restore-serial");
    let global = env.wait_global_matches(cx, "serial defaults restored", |content| {
        yaml_at(&yaml_doc(content), &["profiles", "defaults", "serial"]).is_none()
    });
    assert!(
        global.contains("# headless-e2e-comment"),
        "global.yaml comments must survive restore:\n{global}"
    );
}

#[gpui_kit::test]
fn wsl_defaults_modal_writes_global_and_restores(cx: &mut TestAppContext) {
    let mut env = open_env(cx);
    let initial = env.global_content();
    assert!(
        initial.contains("# headless-e2e-comment"),
        "fixture global comment must be loaded"
    );

    env.click(cx, "connections-tab-advanced");
    env.wait_element(cx, "ui-default-row-wsl", true, 5000, "WSL defaults row");
    env.click(cx, "ui-default-row-wsl");
    env.wait_element(cx, "cu-input:modal.wsl_distro", true, 5000, "WSL defaults modal");
    assert!(env.defaults_mode(cx));
    assert_eq!(env.modal_kind(cx), Some("wsl"));
    assert!(!env.exists(cx, "cu-input:modal.name"));
    env.click_and_type(cx, "cu-input:modal.wsl_distro", "Ubuntu-24.04");
    env.click_and_type(cx, "cu-input:modal.wsl_user", "dev");
    env.select_dropdown(cx, "ui-select-WslShell", 2);
    env.click_modal_save(cx);
    env.wait_modal_closed(cx);

    let global = env.wait_global_matches(cx, "WSL defaults saved", |content| {
        let doc = yaml_doc(content);
        yaml_scalar(&doc, &["profiles", "defaults", "wsl", "connection", "distro"]).as_deref()
            == Some("Ubuntu-24.04")
            && yaml_scalar(&doc, &["profiles", "defaults", "wsl", "connection", "username"])
                .as_deref()
                == Some("dev")
            && yaml_scalar(
                &doc,
                &["profiles", "defaults", "wsl", "connection", "shell", "preset"],
            )
            .as_deref()
                == Some("zsh")
    });
    assert!(
        global.contains("# headless-e2e-comment"),
        "global.yaml comments must be preserved:\n{global}"
    );

    // Reopen and verify echo.
    env.click(cx, "ui-default-row-wsl");
    env.wait_element(cx, "cu-input:modal.wsl_distro", true, 5000, "WSL defaults echo");
    assert_input(&env, cx, "modal.wsl_distro", "Ubuntu-24.04");
    assert_input(&env, cx, "modal.wsl_user", "dev");
    assert_field(&env, cx, "wsl_shell", "zsh");
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);

    env.hover_and_click(cx, "ui-default-row-wsl", "ui-default-restore-wsl");
    let global = env.wait_global_matches(cx, "WSL defaults restored", |content| {
        yaml_at(&yaml_doc(content), &["profiles", "defaults", "wsl"]).is_none()
    });
    assert!(
        global.contains("# headless-e2e-comment"),
        "global.yaml comments must survive restore:\n{global}"
    );
}
