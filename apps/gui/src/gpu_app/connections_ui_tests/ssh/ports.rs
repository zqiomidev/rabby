use super::support::*;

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

