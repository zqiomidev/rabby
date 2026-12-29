use super::support::*;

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

