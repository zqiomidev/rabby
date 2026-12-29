use super::support::*;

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

