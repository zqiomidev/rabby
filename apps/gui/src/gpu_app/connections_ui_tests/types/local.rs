use super::support::*;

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

