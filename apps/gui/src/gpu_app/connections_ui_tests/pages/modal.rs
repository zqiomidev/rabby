use super::support::*;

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
