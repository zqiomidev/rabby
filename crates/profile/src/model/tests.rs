use super::*;

fn parse_method(raw: &str) -> AuthMethod {
    serde_json::from_value(serde_json::Value::String(raw.to_string())).unwrap()
}

#[test]
fn auth_method_accepts_only_canonical_names() {
    // Canonical names from docs/03 §6.3.
    assert_eq!(parse_method("auto"), AuthMethod::Auto);
    assert_eq!(parse_method("agent"), AuthMethod::Agent);
    assert_eq!(parse_method("private_key"), AuthMethod::PrivateKey);
    assert_eq!(parse_method("password"), AuthMethod::Password);
    assert_eq!(parse_method("keyboard-interactive"), AuthMethod::KeyboardInteractive);
    // Legacy aliases are rejected.
    for legacy in ["privatekey", "keyboardinteractive", "keyboard_interactive", "private-key", "nope"] {
        assert!(serde_json::from_value::<AuthMethod>(serde_json::Value::String(legacy.into())).is_err());
    }
}

#[test]
fn auth_method_serializes_canonical_names() {
    let cases = [
        (AuthMethod::Auto, "auto"),
        (AuthMethod::Agent, "agent"),
        (AuthMethod::PrivateKey, "private_key"),
        (AuthMethod::Password, "password"),
        (AuthMethod::KeyboardInteractive, "keyboard-interactive"),
    ];
    for (method, canonical) in cases {
        assert_eq!(serde_json::to_value(method).unwrap(), serde_json::Value::String(canonical.into()));
    }
    // Round-trip through the typed auth config keeps canonical output.
    let auth: SshAuthConfig =
        serde_json::from_value(serde_json::json!({"method": "private_key", "private_keys": ["~/.ssh/id_ed25519"]}))
            .unwrap();
    assert_eq!(auth.method, AuthMethod::PrivateKey);
    assert_eq!(auth.private_keys, vec!["~/.ssh/id_ed25519"]);
    let out = serde_json::to_value(&auth).unwrap();
    assert_eq!(out["method"], "private_key");
    // Old single-value `private_key` field is rejected.
    assert!(serde_json::from_value::<SshAuthConfig>(
        serde_json::json!({"method": "private_key", "private_key": "~/.ssh/id_ed25519"})
    )
    .is_err());
}

#[test]
fn known_hosts_policy_defaults_to_accept_new() {
    assert_eq!(KnownHostsPolicy::default(), KnownHostsPolicy::AcceptNew);
    let default_cfg: KnownHostsConfig = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(default_cfg.policy, KnownHostsPolicy::AcceptNew);
    assert!(default_cfg.path.is_none());

    let with_path: KnownHostsConfig =
        serde_json::from_value(serde_json::json!({"path": "~/.ssh/known_hosts"})).unwrap();
    assert_eq!(with_path.policy, KnownHostsPolicy::AcceptNew);

    let explicit: KnownHostsConfig =
        serde_json::from_value(serde_json::json!({"policy": "strict"})).unwrap();
    assert_eq!(explicit.policy, KnownHostsPolicy::Strict);

    // `insecure` is not a valid policy (docs/03 §6.3).
    assert!(serde_json::from_value::<KnownHostsPolicy>(serde_json::Value::String("insecure".into())).is_err());
}

#[test]
fn settings_ui_additive_fields_parse_with_defaults() {
    // `terminal` defaults match docs/03 §6.4.
    let default_terminal: TerminalConfig = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(default_terminal.right_click, TerminalRightClick::Menu);
    assert!(!default_terminal.paste_on_middle_click);
    assert!(default_terminal.scroll_on_input);
    assert!(default_terminal.scroll_on_output);

    let terminal: TerminalConfig = serde_json::from_value(serde_json::json!({
        "copy_on_select": true,
        "right_click": "clipboard",
        "paste_on_middle_click": true,
        "scroll_on_input": false,
        "scroll_on_output": false
    }))
    .unwrap();
    assert!(terminal.copy_on_select);
    assert_eq!(terminal.right_click, TerminalRightClick::Clipboard);
    assert!(terminal.paste_on_middle_click);
    assert!(!terminal.scroll_on_input);
    assert!(!terminal.scroll_on_output);
    assert!(serde_json::from_value::<TerminalRightClick>(serde_json::json!("nope")).is_err());

    // `app.theme_mode` / `app.theme_light` are optional and typed.
    let app: AppConfig = serde_json::from_value(serde_json::json!({
        "theme": "graphite-dark",
        "theme_light": "paper-light",
        "theme_mode": "auto",
        "close_behavior": "tray",
        "auto_update": true
    }))
    .unwrap();
    assert_eq!(app.theme_mode, Some(ThemeModePreference::Auto));
    assert_eq!(app.theme_light.as_deref(), Some("paper-light"));
    assert_eq!(app.close_behavior, Some(CloseBehaviorPreference::Tray));
    assert!(app.auto_update);
    assert_eq!(
        serde_json::from_value::<CloseBehaviorPreference>(serde_json::json!("exit")).unwrap(),
        CloseBehaviorPreference::Exit
    );
    assert!(serde_json::from_value::<CloseBehaviorPreference>(serde_json::json!("minimize")).is_err());
    let minimal: AppConfig = serde_json::from_value(serde_json::json!({"theme": "graphite-dark"})).unwrap();
    // Absent theme_mode resolves to `auto` in the GUI (no legacy behaviour).
    assert!(minimal.theme_mode.is_none());
    assert!(minimal.theme_light.is_none());
    assert!(minimal.close_behavior.is_none());
    assert!(minimal.exit_daemon_on_gui_close, "defaults to shutting down Core on GUI exit");
    assert!(!minimal.reduce_motion);
    let daemon_off: AppConfig = serde_json::from_value(serde_json::json!({
        "exit_daemon_on_gui_close": false
    }))
    .unwrap();
    assert!(!daemon_off.exit_daemon_on_gui_close);
    assert!(!minimal.auto_update);
}

#[test]
fn scrollback_lines_optional_override_and_effective_resolution() {
    let default_terminal: TerminalConfig =
        serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(default_terminal.scrollback_lines, None);
    let explicit: TerminalConfig =
        serde_json::from_value(serde_json::json!({"scrollback_lines": 25000})).unwrap();
    assert_eq!(explicit.scrollback_lines, Some(25000));
    assert_eq!(effective_scrollback_lines(None, None), 10_000);
    assert_eq!(effective_scrollback_lines(Some(20_000), None), 20_000);
    assert_eq!(effective_scrollback_lines(Some(20_000), Some(5_000)), 5_000);
    // Out-of-range global falls back to the default; an invalid explicit
    // Profile override falls back to the valid global value.
    assert_eq!(effective_scrollback_lines(Some(500), None), 10_000);
    assert_eq!(effective_scrollback_lines(Some(200_000), None), 10_000);
    assert_eq!(effective_scrollback_lines(Some(20_000), Some(50)), 20_000);
    assert_eq!(effective_scrollback_lines(Some(20_000), Some(500_000)), 20_000);
    assert_eq!(effective_scrollback_lines(Some(1_000), Some(100_000)), 100_000);
}

#[test]
fn binding_group_maps_builtin_and_ssh_imports() {
    assert!(is_virtual_profile_group(VIRTUAL_PROFILE_GROUP_BUILTIN));
    assert!(is_virtual_profile_group(VIRTUAL_PROFILE_GROUP_SSHCONFIG));
    assert!(!is_virtual_profile_group("prod"));
    assert_eq!(
        profile_binding_group_from_path("windows-pwsh", Some("builtin://windows-pwsh.yaml")),
        Some(VIRTUAL_PROFILE_GROUP_BUILTIN)
    );
    assert_eq!(
        profile_binding_group_from_path("auto-shell-powershell", Some("auto://auto-shell-powershell")),
        Some(VIRTUAL_PROFILE_GROUP_BUILTIN)
    );
    assert_eq!(
        profile_binding_group_from_path("auto-ssh-dev", Some("auto://auto-ssh-dev")),
        Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)
    );
    // User Profiles with real files stay ungrouped (explicit `group` wins).
    assert_eq!(
        profile_binding_group_from_path("dev", Some("/data/profiles/dev.yaml")),
        None
    );
    // Fallback by id when no path is available.
    assert_eq!(
        profile_binding_group_from_path("git-bash", None),
        Some(VIRTUAL_PROFILE_GROUP_BUILTIN)
    );
    assert_eq!(
        profile_binding_group_from_path("auto-ssh-prod", None),
        Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)
    );
    assert_eq!(profile_binding_group_from_path("my-profile", None), None);
}

#[test]
fn schema_treats_known_hosts_policy_as_optional() {
    let schema = json_schema();
    let defs = schema["$defs"].as_object().expect("$defs");
    let known_hosts = defs
        .iter()
        .find(|(k, _)| k.as_str() == "KnownHostsConfig")
        .map(|(_, v)| v)
        .expect("KnownHostsConfig definition");
    let required = known_hosts.get("required").and_then(|r| r.as_array());
    assert!(
        required.map(|r| !r.iter().any(|x| x == "policy")).unwrap_or(true),
        "policy must not be required in the generated schema: {known_hosts}"
    );
}

#[test]
fn theme_profile_parses_icons_and_metrics() {
    let value = serde_json::json!({
        "schema_version": 1,
        "id": "my-theme",
        "kind": "theme",
        "name": "My Theme",
        "mode": "dark",
        "tokens": { "bg.card": "#1F1F1F", "accent.primary": "#3794FF" },
        "ansi": { "black": "#000000" },
        "icons": { "shell.ssh": "#2F855A", "icon.foreground": "#FFFFFF" },
        "metrics": {
            "icon.size.nav": 24,
            "icon.size.inline": 16,
            "radius.lg": 12,
            "overlay.dim_alpha": 0.48
        }
    });
    let profile: Profile = serde_json::from_value(value).unwrap();
    assert_eq!(profile.kind, ProfileKind::Theme);
    assert_eq!(profile.mode, Some(ThemeSchemeMode::Dark));
    assert_eq!(profile.tokens["bg.card"], "#1F1F1F");
    assert_eq!(profile.ansi["black"], "#000000");
    assert_eq!(profile.icons["shell.ssh"], "#2F855A");
    assert_eq!(profile.icons["icon.foreground"], "#FFFFFF");
    assert_eq!(profile.metrics["icon.size.nav"], 24.0);
    assert_eq!(profile.metrics["icon.size.inline"], 16.0);
    assert_eq!(profile.metrics["radius.lg"], 12.0);
    assert!((profile.metrics["overlay.dim_alpha"] - 0.48).abs() < 1e-9);
}

#[test]
fn theme_profile_without_icons_or_metrics_still_parses() {
    let value = serde_json::json!({
        "schema_version": 1,
        "id": "minimal-theme",
        "kind": "theme",
        "name": "Minimal Theme",
        "tokens": { "bg.canvas": "#0D0D0D" },
        "ansi": { "black": "#000000" }
    });
    let profile: Profile = serde_json::from_value(value).unwrap();
    assert_eq!(profile.kind, ProfileKind::Theme);
    assert_eq!(profile.tokens["bg.canvas"], "#0D0D0D");
    assert!(profile.icons.is_empty());
    assert!(profile.metrics.is_empty());
}

#[test]
fn schema_includes_theme_icons_and_metrics() {
    let schema = json_schema();
    let props = schema["properties"].as_object().expect("properties");
    assert_eq!(props["icons"]["type"], "object");
    assert_eq!(props["icons"]["additionalProperties"]["type"], "string");
    assert_eq!(props["metrics"]["type"], "object");
    assert_eq!(props["metrics"]["additionalProperties"]["type"], "number");
    let required = schema["required"].as_array().expect("required");
    assert!(!required.iter().any(|x| x == "icons" || x == "metrics"));
}

#[test]
fn workspace_config_accepts_gui_persisted_bottom_bar_visible_sessions() {
    let workspace: crate::WorkspaceConfig = serde_json::from_value(serde_json::json!({
        "restore_layout": true,
        "restore_sessions": true,
        "bottom_bar_height": 152,
        "bottom_bar_hidden": false,
        "default_profile": "gui-local",
        "open_profiles": ["gui-local", "gui-second"],
        "bottom_bar_visible_sessions": ["s-abc-1", "s-abc-2"]
    }))
    .unwrap();
    assert_eq!(
        workspace.bottom_bar_visible_sessions,
        vec!["s-abc-1".to_string(), "s-abc-2".to_string()]
    );

    // The field is part of the global Profile schema and optional on load.
    let profile: Profile = serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "id": "global",
        "kind": "global",
        "workspace": {
            "default_profile": "gui-local",
            "bottom_bar_visible_sessions": ["s-abc-1"]
        }
    }))
    .unwrap();
    assert_eq!(
        profile
            .workspace
            .as_ref()
            .unwrap()
            .bottom_bar_visible_sessions,
        vec!["s-abc-1".to_string()]
    );
    let minimal: crate::WorkspaceConfig = serde_json::from_value(serde_json::json!({})).unwrap();
    assert!(minimal.bottom_bar_visible_sessions.is_empty());
    assert_eq!(minimal.sftp_sidebar_side, None);
}

#[test]
fn workspace_config_parses_sftp_sidebar_side() {
    let left: crate::WorkspaceConfig = serde_json::from_value(serde_json::json!({
        "sftp_sidebar_side": "left"
    }))
    .unwrap();
    assert_eq!(left.sftp_sidebar_side, Some(crate::SftpSidebarSide::Left));
    let right: crate::WorkspaceConfig = serde_json::from_value(serde_json::json!({
        "sftp_sidebar_side": "right"
    }))
    .unwrap();
    assert_eq!(right.sftp_sidebar_side, Some(crate::SftpSidebarSide::Right));
    let invalid = serde_json::from_value::<crate::WorkspaceConfig>(serde_json::json!({
        "sftp_sidebar_side": "top"
    }));
    assert!(invalid.is_err(), "unknown dock side must be rejected");
    assert_eq!(crate::SftpSidebarSide::default(), crate::SftpSidebarSide::Right);
}
