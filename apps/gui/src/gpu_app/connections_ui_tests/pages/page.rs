use super::support::*;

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
        env.scroll_element(cx, "connections-ui-dropdown", 0.0, -2000.0);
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

