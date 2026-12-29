use super::support::*;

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
