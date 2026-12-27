use super::support::*;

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

