use super::support::*;

// ---------------------------------------------------------------------------
// 1. New SSH modal defaults and tab switching with preserved drafts
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_new_modal_defaults_and_tabs_preserve_draft(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);

    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_kind()
            .map(str::to_string)),
        Some("ssh".to_string())
    );
    assert_eq!(modal_tab(&mut env, cx).as_deref(), Some("general"));
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_defaults_mode()));
    assert_eq!(modal_field(&mut env, cx, "host").as_deref(), Some(""));
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("22"));
    assert_eq!(modal_field(&mut env, cx, "username").as_deref(), Some("root"));

    assert_selected(&mut env, cx, "connection-tab-general", true);
    assert_selected(&mut env, cx, "connection-tab-ports", false);
    assert_selected(&mut env, cx, "connection-tab-advanced", false);
    assert!(!env.exists(cx, "cu-input:modal.term"));
    assert!(!env.exists(cx, "cu-input:modal.new_forward.host"));

    env.click_and_type(cx, "cu-input:modal.host", "draft.example");
    env.click_and_type(cx, "cu-input:modal.port", "2200");
    env.click_and_type(cx, "cu-input:modal.username", "draftuser");
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("2200"));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("draftuser")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("draft.example")
    );

    click_tab(&mut env, cx, "ports");
    assert_selected(&mut env, cx, "connection-tab-ports", true);
    assert!(env.exists(cx, "cu-input:modal.new_forward.host"));
    assert!(!env.exists(cx, "cu-input:modal.term"));
    assert!(
        !env.exists(cx, "cu-input:modal.host"),
        "general input must not render on ports tab"
    );
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("2200"));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("draftuser")
    );

    click_tab(&mut env, cx, "advanced");
    assert_selected(&mut env, cx, "connection-tab-advanced", true);
    assert!(env.exists(cx, "cu-input:modal.term"));
    assert!(env.exists(cx, "cu-input:modal.keepalive_interval"));
    assert!(!env.exists(cx, "cu-input:modal.host"));
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("draftuser")
    );

    click_tab(&mut env, cx, "general");
    env.wait_element(cx, "cu-input:modal.host", true, 3000, "general input back");
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("draft.example")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.port").as_deref(),
        Some("2200")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.username").as_deref(),
        Some("draftuser")
    );
    assert!(modal_present(&mut env, cx));
}

// ---------------------------------------------------------------------------
// 2. General fields: validation, empty port, persistence, edit echo
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_general_fields_validation_persist_and_echo(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);

    // Empty host fails validation and creates nothing.
    expect_save_error(&mut env, cx, HOST_REQUIRED, "empty host");

    env.click_and_type(cx, "cu-input:modal.name", "General E2E");
    env.click_and_type(cx, "cu-input:modal.host", "10.1.2.3");
    env.click_and_type(cx, "cu-input:modal.username", "ops");

    for bad in ["abc", "0", "70000"] {
        env.click_and_type(cx, "cu-input:modal.port", bad);
        expect_save_error(&mut env, cx, PORT_INVALID, &format!("invalid port {bad}"));
    }

    // Empty port is allowed and removes `connection.port` from YAML.
    env.click_and_type(cx, "cu-input:modal.port", "");
    let (id, doc, _content) = save_modal_and_wait_profile(&mut env, cx, "General E2E");
    assert_eq!(yaml_str(&doc, &["connection", "host"]), Some("10.1.2.3"));
    assert_eq!(yaml_str(&doc, &["connection", "username"]), Some("ops"));
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("port"))
            .is_none(),
        "empty port should remove connection.port: {doc:?}"
    );

    // Reopen edit: prefilled values (empty port).
    open_edit_profile(&mut env, cx, &id);
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("10.1.2.3")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some(""));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("ops")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.host").as_deref(),
        Some("10.1.2.3")
    );
    assert_eq!(input_value(&mut env, cx, "modal.port").as_deref(), Some(""));
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);

    // Edit port to a valid value and save; Core YAML updates.
    open_edit_profile(&mut env, cx, &id);
    env.click_and_type(cx, "cu-input:modal.port", "2222");
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&id).expect("content after edit");
    let doc = yaml_doc(&content);
    assert_eq!(yaml_u64(&doc, &["connection", "port"]), Some(2222));
    assert_eq!(yaml_str(&doc, &["connection", "username"]), Some("ops"));
    assert_eq!(yaml_str(&doc, &["connection", "host"]), Some("10.1.2.3"));

    // Reopen again: prefilled values include the new port.
    open_edit_profile(&mut env, cx, &id);
    assert_eq!(
        modal_field(&mut env, cx, "host").as_deref(),
        Some("10.1.2.3")
    );
    assert_eq!(modal_field(&mut env, cx, "port").as_deref(), Some("2222"));
    assert_eq!(
        modal_field(&mut env, cx, "username").as_deref(),
        Some("ops")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.port").as_deref(),
        Some("2222")
    );
    env.click(cx, "connection-modal-cancel");
    env.wait_modal_closed(cx);
}

// ---------------------------------------------------------------------------
// 3. Connection mode + jump host
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_connection_mode_jump_host_select_persist_and_clear(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);

    // Create a jump-host SSH profile through the UI first.
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Jump Host E2E", "jump.example", "jumpuser");
    env.click_and_type(cx, "cu-input:modal.port", "2222");
    let (jump_id, jump_doc, _) = save_modal_and_wait_profile(&mut env, cx, "Jump Host E2E");
    assert_eq!(
        yaml_str(&jump_doc, &["connection", "host"]),
        Some("jump.example")
    );
    // Wait for the GUI metadata lookup used by the JumpHost dropdown.
    let jump_id_for_wait = jump_id.clone();
    env.wait_app(cx, 8000, "jump profile metadata", move |app, _| {
        app.profile_meta
            .get(&jump_id_for_wait)
            .and_then(|m| m.connection_type.as_deref())
            == Some("ssh")
    });

    // Create target SSH profile in JumpHost mode.
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(
        &mut env,
        cx,
        "Target Via Jump",
        "target.example",
        "targetuser",
    );

    env.select_dropdown(cx, "ui-select-ConnectionMode", 2);
    env.wait_element(cx, "ui-select-JumpHost", true, 3000, "jump host select");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_connection_mode()
            .map(str::to_string)),
        Some("jump_host".to_string())
    );
    assert_eq!(
        env.find(cx, "ui-select-JumpHost").label(),
        Some("选择"),
        "jump host trigger starts unselected"
    );

    // Saving without choosing a jump host reports host_required and writes nothing.
    expect_save_error(&mut env, cx, HOST_REQUIRED, "jump host missing");

    select_dropdown_label(&mut env, cx, "ui-select-JumpHost", "Jump Host E2E");
    env.wait_app(cx, 3000, "jump host selected", |app, _| {
        app.test_connections_modal_field("jump_host_id").as_deref() == Some(jump_id.as_str())
    });
    assert_eq!(
        modal_field(&mut env, cx, "jump_host_id").as_deref(),
        Some(jump_id.as_str())
    );
    assert_eq!(
        env.find(cx, "ui-select-JumpHost").label(),
        Some("Jump Host E2E")
    );

    let (target_id, target_doc, _) = save_modal_and_wait_profile(&mut env, cx, "Target Via Jump");
    let jump_hosts = yaml_get(&target_doc, &["connection", "jump_hosts"])
        .and_then(Yaml::as_sequence)
        .cloned()
        .unwrap_or_default();
    assert_eq!(jump_hosts.len(), 1, "{target_doc:?}");
    assert_eq!(
        jump_hosts[0].get("id").and_then(Yaml::as_str),
        Some(jump_id.as_str())
    );

    // Reopen edit: mode + selected jump host are echoed.
    open_edit_profile(&mut env, cx, &target_id);
    env.wait_element(cx, "ui-select-JumpHost", true, 3000, "jump select in edit");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_connection_mode()
            .map(str::to_string)),
        Some("jump_host".to_string())
    );
    assert_eq!(
        modal_field(&mut env, cx, "jump_host_id").as_deref(),
        Some(jump_id.as_str())
    );
    assert_eq!(
        env.find(cx, "ui-select-JumpHost").label(),
        Some("Jump Host E2E")
    );

    // Switch back to direct and save: connection.jump_hosts is removed.
    env.select_dropdown(cx, "ui-select-ConnectionMode", 0);
    env.wait_element(cx, "ui-select-JumpHost", false, 3000, "jump select hidden");
    assert_eq!(
        env.app_read(cx, |app, _| app
            .test_connections_modal_connection_mode()
            .map(str::to_string)),
        Some("direct".to_string())
    );
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&target_id).expect("target content");
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["connection"])
            .and_then(|c| c.get("jump_hosts"))
            .is_none(),
        "direct mode must remove jump_hosts: {content}"
    );
    assert_eq!(
        yaml_str(&doc, &["connection", "host"]),
        Some("target.example")
    );
}

// ---------------------------------------------------------------------------
// 4. Auth method buttons: visibility + accessibility selection
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_auth_buttons_visibility_and_selection(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);

    let auth = |env: &mut HeadlessConnectionsEnv, cx: &mut TestAppContext| {
        env.app_read(cx, |app, _| {
            app.test_connections_modal_auth().map(str::to_string)
        })
    };

    assert_eq!(auth(&mut env, cx).as_deref(), Some("auto"));
    assert_selected(&mut env, cx, "ui-auth-auto", true);
    assert_selected(&mut env, cx, "ui-auth-password", false);
    assert_selected(&mut env, cx, "ui-auth-key", false);
    assert_selected(&mut env, cx, "ui-auth-agent", false);
    assert_selected(&mut env, cx, "ui-auth-interactive", false);
    assert!(env.exists(cx, "ui-ssh-password-button"));
    assert!(env.exists(cx, "ui-ssh-add-key"));
    assert!(!env.exists(cx, "ui-ssh-password-save"));

    env.click(cx, "ui-auth-password");
    env.wait_app(cx, 3000, "auth password", |app, _| {
        app.test_connections_modal_auth() == Some("password")
    });
    assert_selected(&mut env, cx, "ui-auth-password", true);
    assert_selected(&mut env, cx, "ui-auth-auto", false);
    assert!(env.exists(cx, "ui-ssh-password-button"));
    assert!(!env.exists(cx, "ui-ssh-add-key"));

    // Opening the password editor then switching auth closes and drops it.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(cx, "cu-input:modal.password", true, 2500, "password editor");
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));

    env.click(cx, "ui-auth-key");
    env.wait_app(cx, 3000, "auth key", |app, _| {
        app.test_connections_modal_auth() == Some("private_key")
    });
    assert_selected(&mut env, cx, "ui-auth-key", true);
    assert_selected(&mut env, cx, "ui-auth-password", false);
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(!env.exists(cx, "cu-input:modal.password"));
    assert!(!env.exists(cx, "ui-ssh-password-button"));
    assert!(env.exists(cx, "ui-ssh-add-key"));

    env.click(cx, "ui-auth-agent");
    env.wait_app(cx, 3000, "auth agent", |app, _| {
        app.test_connections_modal_auth() == Some("agent")
    });
    assert_selected(&mut env, cx, "ui-auth-agent", true);
    assert_selected(&mut env, cx, "ui-auth-key", false);
    assert!(!env.exists(cx, "ui-ssh-password-button"));
    assert!(!env.exists(cx, "ui-ssh-add-key"));

    env.click(cx, "ui-auth-interactive");
    env.wait_app(cx, 3000, "auth interactive", |app, _| {
        app.test_connections_modal_auth() == Some("keyboard-interactive")
    });
    assert_selected(&mut env, cx, "ui-auth-interactive", true);
    assert_selected(&mut env, cx, "ui-auth-agent", false);
    assert!(!env.exists(cx, "ui-ssh-password-button"));
    assert!(!env.exists(cx, "ui-ssh-add-key"));
}

// ---------------------------------------------------------------------------
// 5. Auth method persistence for all 5 choices
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_auth_methods_save_all_five_variants(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);

    // 1) auto
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Auto E2E", "auto.example", "uauto");
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Auto E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("auto")
    );

    // 2) password (set a keychain secret first; cleanup guard deletes it)
    let pw_uri = "secret://ssh/ssh-auth-password/password".to_string();
    let _pw_cleanup = SecretCleanup::new(pw_uri.clone());
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Password", "pw.example", "upass");
    env.click(cx, "ui-auth-password");
    env.wait_app(cx, 3000, "auth password selected", |app, _| {
        app.test_connections_modal_auth() == Some("password")
    });
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(cx, "cu-input:modal.password", true, 2500, "password editor");
    let pw_value = unique_password("auth");
    env.click_and_type(cx, "cu-input:modal.password", &pw_value);
    env.click(cx, "ui-ssh-password-save");
    env.wait_app(cx, 3000, "saved password set", |app, _| {
        app.test_connections_modal_has_saved_password()
    });
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    let (pw_id, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Auth Password");
    assert_eq!(pw_id, "ssh-auth-password");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("password")
    );
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "password_secret"]),
        Some(pw_uri.as_str())
    );
    assert!(
        !content.contains(&pw_value),
        "plaintext password must never be written to YAML: {content}"
    );
    assert!(
        dotterm_secrets::SecretResolver::default().is_configured(&pw_uri),
        "password secret should exist in keychain"
    );

    // 3) private_key (needs a private key path)
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Key E2E", "key.example", "ukey");
    env.click(cx, "ui-auth-key");
    env.wait_app(cx, 3000, "auth key selected", |app, _| {
        app.test_connections_modal_auth() == Some("private_key")
    });
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(
        cx,
        "cu-input:modal.privkey.0",
        true,
        2500,
        "private key input",
    );
    env.click_and_type(cx, "cu-input:modal.privkey.0", "~/.ssh/id_ed25519_auth");
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Key E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("private_key")
    );
    assert_eq!(
        yaml_strings(&doc, &["connection", "auth", "private_keys"]),
        vec!["~/.ssh/id_ed25519_auth".to_string()]
    );
    assert!(
        yaml_get(&doc, &["connection", "auth"])
            .and_then(|a| a.get("private_key"))
            .is_none(),
        "legacy singular private_key must be removed: {doc:?}"
    );

    // 4) agent
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Agent E2E", "agent.example", "uagent");
    env.click(cx, "ui-auth-agent");
    env.wait_app(cx, 3000, "auth agent selected", |app, _| {
        app.test_connections_modal_auth() == Some("agent")
    });
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Agent E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("agent")
    );

    // 5) keyboard-interactive
    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(&mut env, cx, "Auth Interactive E2E", "int.example", "uint");
    env.click(cx, "ui-auth-interactive");
    env.wait_app(cx, 3000, "auth interactive selected", |app, _| {
        app.test_connections_modal_auth() == Some("keyboard-interactive")
    });
    let (_, doc, _) = save_modal_and_wait_profile(&mut env, cx, "Auth Interactive E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("keyboard-interactive")
    );
}

// ---------------------------------------------------------------------------
// 6. Password editor + OS keychain lifecycle
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_password_editor_validation_keychain_and_forget(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    let pass_id = "ssh-password-keychain-e2e";
    let pass_uri = format!("secret://ssh/{pass_id}/password");
    let _cleanup = SecretCleanup::new(pass_uri.clone());

    open_ssh_modal(&mut env, cx);
    fill_ssh_identity(
        &mut env,
        cx,
        "Password Keychain E2E",
        "pw-host.example",
        "pwuser",
    );
    env.click_and_type(cx, "cu-input:modal.port", "22");
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "设置密码");

    // Cancel clears and closes the editor without storing anything.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        true,
        2500,
        "password editor open",
    );
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(env.exists(cx, "ui-ssh-password-save"));
    assert!(env.exists(cx, "ui-ssh-password-cancel"));
    env.click_and_type(cx, "cu-input:modal.password", "discard-me");
    env.click(cx, "ui-ssh-password-cancel");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        false,
        2500,
        "password editor cancelled",
    );
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    assert_eq!(modal_error(&mut env, cx), None);
    assert!(input_value(&mut env, cx, "modal.password").is_none());
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "设置密码");

    // Esc closes only the password editor; modal stays open.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        true,
        2500,
        "password editor reopen",
    );
    env.click_and_type(cx, "cu-input:modal.password", "discard-esc");
    env.press(cx, "escape");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        false,
        2500,
        "esc closed password editor",
    );
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(
        modal_present(&mut env, cx),
        "Esc on password editor must keep modal"
    );
    assert!(env.exists(cx, "connection-modal-save"));
    assert_eq!(modal_error(&mut env, cx), None);
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));

    // Empty password save reports password_required, editor stays open.
    env.click(cx, "ui-ssh-password-button");
    env.wait_element(
        cx,
        "cu-input:modal.password",
        true,
        2500,
        "password editor for empty save",
    );
    env.click(cx, "ui-ssh-password-save");
    let err = env.wait_modal_error(cx).expect("empty password error");
    assert!(err.contains(PASSWORD_REQUIRED), "error was {err:?}");
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert!(env.exists(cx, "cu-input:modal.password"));
    assert!(modal_present(&mut env, cx));
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    assert!(!dotterm_secrets::SecretResolver::default().is_configured(&pass_uri));

    // Enter the real password and confirm: stored in keychain, UI switches to forget.
    let pw_value = unique_password("keychain");
    env.click_and_type(cx, "cu-input:modal.password", &pw_value);
    env.click(cx, "ui-ssh-password-save");
    env.wait_app(cx, 4000, "password saved into keychain", |app, _| {
        app.test_connections_modal_has_saved_password()
    });
    env.wait_element(
        cx,
        "cu-input:modal.password",
        false,
        2500,
        "password editor closed after save",
    );
    assert!(!env.app_read(cx, |app, _| app.test_connections_modal_password_editor()));
    assert_eq!(modal_error(&mut env, cx), None);
    assert!(input_value(&mut env, cx, "modal.password").is_none());
    assert_eq!(
        modal_field(&mut env, cx, "password_secret").as_deref(),
        Some(pass_uri.as_str())
    );
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "忘记");
    assert!(
        dotterm_secrets::SecretResolver::default().is_configured(&pass_uri),
        "confirmed password must exist in OS keychain"
    );

    // Save profile: YAML references secret://, never plaintext.
    let (id, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Password Keychain E2E");
    assert_eq!(id, pass_id);
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "password_secret"]),
        Some(pass_uri.as_str())
    );
    assert!(
        !content.contains(&pw_value),
        "YAML must not contain plaintext password: {content}"
    );
    assert!(
        !content.contains("hunter2") && !content.contains("discard-"),
        "stray editor values must not leak into YAML"
    );

    // Reopen: saved password is detected from the keychain.
    open_edit_profile(&mut env, cx, &id);
    assert!(env.app_read(cx, |app, _| app.test_connections_modal_has_saved_password()));
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "忘记");
    assert_eq!(
        modal_field(&mut env, cx, "password_secret").as_deref(),
        Some(pass_uri.as_str())
    );
    assert!(input_value(&mut env, cx, "modal.password").is_none());
    assert!(!env.exists(cx, "cu-input:modal.password"));

    // Forget: keychain entry deleted immediately and YAML secret cleared on save.
    env.click(cx, "ui-ssh-password-button");
    env.wait_app(cx, 3000, "password forgotten", |app, _| {
        !app.test_connections_modal_has_saved_password()
    });
    assert_eq!(
        modal_field(&mut env, cx, "password_secret").as_deref(),
        Some("")
    );
    assert_button_label(&mut env, cx, "ui-ssh-password-button", "设置密码");
    assert!(!env.exists(cx, "cu-input:modal.password"));
    assert!(
        !dotterm_secrets::SecretResolver::default().is_configured(&pass_uri),
        "forget must delete the keychain secret"
    );
    save_modal_and_wait_closed(&mut env, cx);
    let content = env.profile_content(&id).expect("content after forget");
    let doc = yaml_doc(&content);
    assert!(
        yaml_get(&doc, &["connection", "auth"])
            .and_then(|a| a.get("password_secret"))
            .is_none(),
        "forgotten password_secret must be removed: {content}"
    );
}

// ---------------------------------------------------------------------------
// 7. Auth validation + private key list add/delete/save ordering
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn ssh_auth_validation_and_private_key_list_editing(cx: &mut TestAppContext) {
    let _data = DataDirGuard::new();
    let mut env = HeadlessConnectionsEnv::new(cx);
    open_ssh_modal(&mut env, cx);
    env.click_and_type(cx, "cu-input:modal.name", "Private Keys E2E");
    env.click_and_type(cx, "cu-input:modal.host", "keys.example");

    // Password auth without a saved secret fails validation.
    env.click(cx, "ui-auth-password");
    env.wait_app(cx, 3000, "password auth selected", |app, _| {
        app.test_connections_modal_auth() == Some("password")
    });
    expect_save_error(
        &mut env,
        cx,
        PASSWORD_SECRET_REQUIRED,
        "password auth without secret",
    );

    // Key auth without any key path fails validation.
    env.click(cx, "ui-auth-key");
    env.wait_app(cx, 3000, "key auth selected", |app, _| {
        app.test_connections_modal_auth() == Some("private_key")
    });
    expect_save_error(&mut env, cx, PRIVATE_KEY_REQUIRED, "key auth without key");

    // Add three rows, delete the first, then edit the shifted row.
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(cx, "cu-input:modal.privkey.0", true, 2500, "key row 0");
    env.click_and_type(cx, "cu-input:modal.privkey.0", "~/.ssh/id_alpha");
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(cx, "cu-input:modal.privkey.1", true, 2500, "key row 1");
    env.click_and_type(cx, "cu-input:modal.privkey.1", "~/.ssh/id_beta");
    env.click(cx, "ui-ssh-add-key");
    env.wait_element(cx, "cu-input:modal.privkey.2", true, 2500, "key row 2");
    env.click_and_type(cx, "cu-input:modal.privkey.2", "~/.ssh/id_gamma");
    env.wait_app(cx, 3000, "three private keys", |app, _| {
        app.test_connections_modal_private_keys()
            == vec![
                "~/.ssh/id_alpha".to_string(),
                "~/.ssh/id_beta".to_string(),
                "~/.ssh/id_gamma".to_string(),
            ]
    });

    env.click(cx, "ui-private-key-del-0");
    env.wait_app(cx, 3000, "first key deleted", |app, _| {
        app.test_connections_modal_private_keys()
            == vec!["~/.ssh/id_beta".to_string(), "~/.ssh/id_gamma".to_string()]
    });
    env.wait_element(
        cx,
        "cu-input:modal.privkey.2",
        false,
        2500,
        "stale key row 2 removed",
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.privkey.0").as_deref(),
        Some("~/.ssh/id_beta")
    );
    assert_eq!(
        input_value(&mut env, cx, "modal.privkey.1").as_deref(),
        Some("~/.ssh/id_gamma")
    );

    env.click_and_type(cx, "cu-input:modal.privkey.0", "~/.ssh/id_beta_edited");
    env.wait_app(cx, 3000, "edited first key", |app, _| {
        app.test_connections_modal_private_keys()
            == vec![
                "~/.ssh/id_beta_edited".to_string(),
                "~/.ssh/id_gamma".to_string(),
            ]
    });

    let (_, doc, content) = save_modal_and_wait_profile(&mut env, cx, "Private Keys E2E");
    assert_eq!(
        yaml_str(&doc, &["connection", "auth", "method"]),
        Some("private_key")
    );
    assert_eq!(
        yaml_strings(&doc, &["connection", "auth", "private_keys"]),
        vec![
            "~/.ssh/id_beta_edited".to_string(),
            "~/.ssh/id_gamma".to_string(),
        ],
        "saved private_keys order: {content}"
    );
    assert!(
        yaml_get(&doc, &["connection", "auth"])
            .and_then(|a| a.get("private_key"))
            .is_none(),
        "singular private_key must be removed: {content}"
    );
}

