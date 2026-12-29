use super::support::*;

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
