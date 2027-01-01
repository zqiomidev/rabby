use super::*;

    #[test]
    fn valid_yaml_profile_passes_all_layers() {
        let text = r#"
schema_version: 1
id: windows-pwsh
kind: terminal
name: PowerShell 7
connection:
  type: local
  shell:
    preset: pwsh
    args: ["-NoLogo"]
  cwd: C:\Work
  env:
    POWERSHELL_TELEMETRY_OPTOUT: "1"
terminal:
  scrollback_lines: 10000
  encoding: utf-8
quick_commands:
  - id: logs
    name: 查看日志
    command: kubectl logs -f deployment/app
secrets:
  ssh_password: secret://ssh/dev-server/password
"#;
        let report = validate_text(text, Format::Yaml, "windows-pwsh.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let p = report.profile.unwrap();
        assert_eq!(p.id, "windows-pwsh");
        assert_eq!(p.kind, ProfileKind::Terminal);
        assert!(p.connection.is_some());
    }


    #[test]
    fn unknown_field_reports_schema_error() {
        let text = "schema_version: 1\nid: broken\nkind: terminal\nunknown_field: 42\n";
        let report = validate_text(text, Format::Yaml, "broken.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.schema.unknown_field" && d.start_line == 4));
    }


    #[test]
    fn bad_port_reports_exact_line_and_column() {
        let text = r#"# line 1
schema_version: 1
id: dev-server
kind: terminal
description: SSH 到主要开发环境
extends:
  - base-ssh
tags:
  - work
  - linux
favorite: true
icon: server
metadata:
  owner: infra
connection:
  type: ssh
  host: example.com
  port: 70000
  username: deploy
  auth:
    method: agent
    private_keys:
      - ~/.ssh/id_ed25519
terminal:
  cwd: ~/projects/app
  env:
    EDITOR: nvim
"#;
        let report = validate_text(text, Format::Yaml, "dev-server.yaml", &ctx());
        assert!(report.has_errors());
        let port_diag = report
            .diagnostics
            .iter()
            .find(|d| d.pointer == "/connection/port")
            .expect("port diagnostic");
        assert_eq!(port_diag.start_line, 18);
        assert_eq!(port_diag.start_column, 9);
        assert_eq!(port_diag.end_column, 14);
        assert_eq!(port_diag.source, "l2-schema");
    }


    #[test]
    fn syntax_error_reports_l1_line() {
        let text = "schema_version: 1\nid: bad\nkind: [terminal\n";
        let report = validate_text(text, Format::Yaml, "bad.yaml", &ctx());
        assert!(report.has_errors());
        assert_eq!(report.diagnostics[0].source, "l1-syntax");
        assert!(report.diagnostics[0].start_line >= 3);
    }


    #[test]
    fn cyclic_extends_is_detected() {
        let a = r#"schema_version: 1
id: a
kind: terminal
extends: [b]
"#;
        let b = r#"schema_version: 1
id: b
kind: terminal
extends: [a]
"#;
        let nodes = HashMap::from([
            (
                "a".into(),
                ProfileNode {
                    id: "a".into(),
                    file: "a.yaml".into(),
                    value: parse(a, Format::Yaml, "a.yaml").unwrap().value,
                },
            ),
            (
                "b".into(),
                ProfileNode {
                    id: "b".into(),
                    file: "b.yaml".into(),
                    value: parse(b, Format::Yaml, "b.yaml").unwrap().value,
                },
            ),
        ]);
        assert!(!detect_cycles(&nodes).is_empty());
        match resolve("a", &nodes) {
            Err(InheritError::Cycle(chain)) => {
                assert!(chain.contains(&"a".to_string()));
                assert!(chain.contains(&"b".to_string()));
            }
            other => panic!("expected cycle error, got {other:?}"),
        }
    }


    #[test]
    fn inherits_deep_merges_and_replaces_lists() {
        let base = r#"
schema_version: 1
id: base
kind: terminal
terminal:
  cwd: /home/base
  env:
    A: "1"
    B: "2"
  scrollback_lines: 1000
quick_commands:
  - id: logs
    command: tail -f base.log
  - id: status
    command: status-base
"#;
        let child = r#"
schema_version: 1
id: child
kind: terminal
extends: [base]
terminal:
  env:
    B: "20"
    C: "30"
quick_commands:
  - id: logs
    command: tail -f child.log
  - id: deploy
    command: ./deploy.sh
"#;
        let nodes = HashMap::from([
            (
                "base".into(),
                ProfileNode {
                    id: "base".into(),
                    file: "base.yaml".into(),
                    value: parse(base, Format::Yaml, "base.yaml").unwrap().value,
                },
            ),
            (
                "child".into(),
                ProfileNode {
                    id: "child".into(),
                    file: "child.yaml".into(),
                    value: parse(child, Format::Yaml, "child.yaml").unwrap().value,
                },
            ),
        ]);
        let resolved = resolve("child", &nodes).unwrap();
        let p = resolved.profile;
        let term = p.terminal.unwrap();
        assert_eq!(term.cwd.as_deref(), Some("/home/base"));
        assert_eq!(term.scrollback_lines, Some(1000));
        assert_eq!(term.env.get("A").map(String::as_str), Some("1"));
        assert_eq!(term.env.get("B").map(String::as_str), Some("20"));
        assert_eq!(term.env.get("C").map(String::as_str), Some("30"));
        assert_eq!(p.quick_commands.len(), 3);
        let logs = p.quick_commands.iter().find(|q| q.id == "logs").unwrap();
        assert_eq!(logs.command, "tail -f child.log");
        assert!(p.quick_commands.iter().any(|q| q.id == "status"));
        assert!(p.quick_commands.iter().any(|q| q.id == "deploy"));
        assert_eq!(resolved.sources.get("/terminal/env/B").map(String::as_str), Some("child.yaml"));
        assert_eq!(resolved.sources.get("/terminal/cwd").map(String::as_str), Some("base.yaml"));
    }


    #[test]
    fn dev_server_yaml_validates_and_extension_detection_is_yaml_only() {
        let yaml = r#"
schema_version: 1
id: dev-server
kind: terminal
name: 开发服务器
connection:
  type: ssh
  host: example.com
  port: 22
  username: deploy
  auth:
    method: agent
    private_keys:
      - ~/.ssh/id_ed25519
terminal:
  cwd: ~/projects/app
  scrollback_lines: 10000
  encoding: utf-8
appearance:
  theme: graphite-dark
  font_size: 13
quick_commands:
  - id: logs
    name: 查看日志
    command: kubectl logs -f deployment/app
"#;
        let report = validate_text(yaml, Format::Yaml, "dev.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let p = report.profile.expect("profile");
        assert_eq!(p.id, "dev-server");
        assert_eq!(p.quick_commands.len(), 1);
        // `.yaml` / `.yml` are the only recognised Profile extensions.
        assert_eq!(Format::from_extension("yaml"), Some(Format::Yaml));
        assert_eq!(Format::from_extension("YML"), Some(Format::Yaml));
        assert_eq!(Format::from_extension("toml"), None);
        assert_eq!(Format::from_extension("json"), None);
        assert_eq!(format_from_path(Path::new("dev.yaml")), Format::Yaml);
        assert_eq!(format_from_path(Path::new("dev.yml")), Format::Yaml);
        assert_eq!(Format::Yaml.as_str(), "yaml");
    }


    #[test]
    fn secret_reference_format() {
        assert!(is_valid_secret_ref("secret://ssh/dev-server/password"));
        assert!(is_valid_secret_ref("secret://mcp/github_api.token/access-key_1"));
        assert!(!is_valid_secret_ref("secret://ssh/dev-server"));
        assert!(!is_valid_secret_ref("secret://ssh//password"));
        assert!(!is_valid_secret_ref("secret://ssh/dev server/password"));
        assert!(!is_valid_secret_ref("plain-password"));

        // MCP bearer token: secret:// ref or high-entropy base64 token.
        assert!(is_valid_mcp_token("secret://mcp/server/token"));
        let generated = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
        assert_eq!(generated.len(), 64);
        assert_eq!(generated.len(), 64);
        assert!(is_valid_mcp_token(generated));
        assert!(!is_valid_mcp_token("hunter2"));
        assert!(!is_valid_mcp_token("plaintext-token"));
        // Weak / arbitrary strings and non-base64 characters are rejected.
        assert!(!is_valid_mcp_token("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        assert!(!is_valid_mcp_token("this token has spaces and is long enough to be invalid"));
    }


    #[test]
    fn invalid_secret_in_profile_is_l3_error() {
        let text = "schema_version: 1\nid: s\nkind: terminal\nsecrets:\n  token: secret://bad/format\n";
        let report = validate_text(text, Format::Yaml, "s.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.secret_format"));
    }


    #[test]
    fn quick_command_undeclared_parameter_is_l3_error() {
        let text = r#"
schema_version: 1
id: s
kind: terminal
quick_commands:
  - id: deploy
    command: ./deploy.sh ${environment}
"#;
        let report = validate_text(text, Format::Yaml, "s.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.undeclared_parameter"));
    }


    #[test]
    fn quick_commands_profile_validates_groups_bindings_and_sleeping_commands() {
        let valid = r#"
schema_version: 1
id: quick-commands
kind: quick-commands
name: 快速命令
enabled: false
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: clear
        name: 清屏
        command: clear
        description: 清空终端
        enabled: true
      - id: sleepy
        command: echo sleepy
        enabled: false
  - id: prod
    name: 生产
    sessions: [prod-ssh]
    groups: [webfront]
    commands:
      - id: deploy
        command: ./deploy.sh
"#;
        let report = validate_text(valid, Format::Yaml, "quick-commands.yaml", &ctx());
        assert!(
            !report.diagnostics.iter().any(|d| d.severity == "error"),
            "{:?}",
            report.diagnostics
        );
        let parsed: crate::Profile = serde_yaml::from_str(valid).unwrap();
        assert_eq!(parsed.kind, ProfileKind::QuickCommands);
        assert_eq!(parsed.enabled, Some(false));
        assert_eq!(parsed.default_group.as_deref(), Some("default"));
        assert_eq!(parsed.groups.len(), 2);
        assert_eq!(parsed.groups[1].sessions, vec!["prod-ssh".to_string()]);
        assert!(!parsed.groups[0].commands[1].enabled);

        let terminal_with_groups = r#"
schema_version: 1
id: t
kind: terminal
groups:
  - id: default
    commands: []
"#;
        let report = validate_text(terminal_with_groups, Format::Yaml, "t.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.quick_commands_kind"));

        let missing_groups = "schema_version: 1\nid: quick-commands\nkind: quick-commands\n";
        let report = validate_text(missing_groups, Format::Yaml, "quick-commands.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.quick_commands_groups_required"));

        let bad_groups = r#"
schema_version: 1
id: quick-commands
kind: quick-commands
default_group: missing
groups:
  - id: default
    name: 默认
    commands:
      - id: dup
        command: clear
      - id: dup
        command: help
"#;
        let report = validate_text(bad_groups, Format::Yaml, "quick-commands.yaml", &ctx());
        for code in [
            "profile.semantic.duplicate_quick_command",
            "profile.semantic.quick_command_default_group",
        ] {
            assert!(
                report.diagnostics.iter().any(|d| d.code == code),
                "missing {code}: {:?}",
                report.diagnostics
            );
        }
    }

    #[test]
    fn quick_commands_profile_accepts_newline_ui_and_auto_newline() {
        let valid = r#"
schema_version: 1
id: quick-commands
kind: quick-commands
enabled: true
newline: crlf
default_group: default
ui:
  expanded_profiles: [gui-local]
  send_input_expanded_profiles: [prod-ssh]
  input_heights:
    gui-local: 220
groups:
  - id: default
    name: 默认
    commands:
      - id: one
        command: echo one
        auto_newline: false
"#;
        let report = validate_text(valid, Format::Yaml, "quick-commands.yaml", &ctx());
        assert!(
            !report.diagnostics.iter().any(|d| d.severity == "error"),
            "{:?}",
            report.diagnostics
        );
        let parsed: crate::Profile = serde_yaml::from_str(valid).unwrap();
        assert_eq!(
            parsed.newline,
            Some(crate::model::QuickCommandNewline::Crlf)
        );
        assert_eq!(
            parsed.ui.as_ref().unwrap().expanded_profiles,
            vec!["gui-local".to_string()]
        );
        assert_eq!(parsed.ui.as_ref().unwrap().input_heights["gui-local"], 220);
        assert!(!parsed.groups[0].commands[0].auto_newline);

        let bad_height = valid.replace("gui-local: 220", "gui-local: 900");
        let report = validate_text(&bad_height, Format::Yaml, "quick-commands.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.quick_command_ui_height"));

        let terminal_with_newline = "schema_version: 1\nid: t\nkind: terminal\nnewline: lf\n";
        let report = validate_text(terminal_with_newline, Format::Yaml, "t.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.quick_commands_kind"));
    }


    #[test]
    fn variable_expansion_rules() {
        let map: BTreeMap<String, String> = BTreeMap::from([
            ("HOME".into(), "/home/tester".into()),
            ("USER".into(), "tester".into()),
            ("MY_VAR".into(), "value-42".into()),
        ]);
        let env = move |name: &str| map.get(name).cloned();
        assert_eq!(
            expand_variables("${HOME}/work/${USER}/${env:MY_VAR}", &env).unwrap(),
            "/home/tester/work/tester/value-42"
        );
        assert_eq!(
            expand_variables("Bearer ${secret://mcp/docs/token}", &env).unwrap(),
            "Bearer ${secret://mcp/docs/token}"
        );
        assert!(matches!(
            expand_variables("${env:MISSING}", &env),
            Err(VariableError::Undefined(_))
        ));
        assert!(matches!(
            expand_variables("${UNKNOWN}", &env),
            Err(VariableError::Undefined(_))
        ));
        assert_eq!(template_parameters("make build && ./deploy.sh ${environment}"), vec!["environment"]);
    }


    #[test]
    fn generated_schema_contains_required_fields_and_draft() {
        let schema = json_schema();
        assert_eq!(schema["$schema"], "https://json-schema.org/draft/2020-12/schema");
        assert_eq!(schema["required"][0], "schema_version");
        assert_eq!(schema["properties"]["schema_version"]["type"], "integer");
    }


    #[test]
    fn ssh_auth_method_accepts_only_canonical_yaml_names() {
        for (raw, expected) in [
            ("auto", AuthMethod::Auto),
            ("agent", AuthMethod::Agent),
            ("private_key", AuthMethod::PrivateKey),
            ("password", AuthMethod::Password),
            ("keyboard-interactive", AuthMethod::KeyboardInteractive),
        ] {
            let extra = match expected {
                AuthMethod::PrivateKey => "    private_keys:\n      - ~/.ssh/id_ed25519\n",
                AuthMethod::Password => "    password_secret: secret://ssh/dev/password\n",
                _ => "",
            };
            let text = format!(
                "schema_version: 1\nid: ssh-auth\nkind: terminal\nconnection:\n  type: ssh\n  host: example.com\n  auth:\n    method: {raw}\n{extra}"
            );
            let report = validate_text(&text, Format::Yaml, "ssh-auth.yaml", &ctx());
            assert!(!report.has_errors(), "method {raw}: {:?}", report.diagnostics);
            let profile = report.profile.expect("profile");
            match profile.connection.unwrap() {
                ConnectionConfig::Ssh { auth: Some(auth), .. } => {
                    assert_eq!(auth.method, expected, "method {raw}");
                    let json = serde_json::to_value(auth.method).unwrap();
                    let canonical = match expected {
                        AuthMethod::Auto => "auto",
                        AuthMethod::Agent => "agent",
                        AuthMethod::PrivateKey => "private_key",
                        AuthMethod::Password => "password",
                        AuthMethod::KeyboardInteractive => "keyboard-interactive",
                    };
                    assert_eq!(json, serde_json::Value::String(canonical.into()));
                }
                other => panic!("expected ssh connection, got {other:?}"),
            }
        }
        // Legacy aliases and single-value private_key are rejected.
        for legacy in [
            "method: privatekey\n    private_keys:\n      - ~/.ssh/id_ed25519",
            "method: keyboardinteractive",
            "method: keyboard_interactive",
            "method: private-key\n    private_keys:\n      - ~/.ssh/id_ed25519",
            "method: private_key\n    private_key: ~/.ssh/id_ed25519",
        ] {
            let text = format!(
                "schema_version: 1\nid: ssh-auth-legacy\nkind: terminal\nconnection:\n  type: ssh\n  host: example.com\n  auth:\n    {legacy}\n"
            );
            let report = validate_text(&text, Format::Yaml, "ssh-auth-legacy.yaml", &ctx());
            assert!(report.has_errors(), "legacy auth accepted: {legacy}");
        }
    }


    #[test]
    fn ssh_auth_method_roundtrips_through_yaml() {
        let yaml = r#"
schema_version: 1
id: ssh-yaml
kind: terminal
connection:
  type: ssh
  host: example.com
  auth:
    method: private_key
    private_keys:
      - ~/.ssh/id_ed25519
"#;
        let report = validate_text(yaml, Format::Yaml, "ssh-yaml.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let p = report.profile.unwrap();
        match p.connection.unwrap() {
            ConnectionConfig::Ssh { auth: Some(auth), .. } => {
                assert_eq!(auth.method, AuthMethod::PrivateKey);
                assert_eq!(auth.private_keys, vec!["~/.ssh/id_ed25519"]);
            }
            other => panic!("unexpected connection: {other:?}"),
        }
    }


    #[test]
    fn known_hosts_policy_is_optional_and_defaults_to_accept_new() {
        let text = "schema_version: 1\nid: ssh-kh\nkind: terminal\nconnection:\n  type: ssh\n  host: example.com\n  known_hosts:\n    path: ~/.ssh/known_hosts\n";
        let report = validate_text(text, Format::Yaml, "ssh-kh.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        match report.profile.unwrap().connection.unwrap() {
            ConnectionConfig::Ssh { known_hosts: Some(kh), .. } => {
                assert_eq!(kh.policy, KnownHostsPolicy::AcceptNew);
                assert_eq!(kh.path.as_deref(), Some("~/.ssh/known_hosts"));
            }
            other => panic!("unexpected connection: {other:?}"),
        }

        // `insecure` remains rejected by schema validation.
        let insecure = "schema_version: 1\nid: ssh-kh-bad\nkind: terminal\nconnection:\n  type: ssh\n  host: example.com\n  known_hosts:\n    policy: insecure\n";
        let report = validate_text(insecure, Format::Yaml, "ssh-kh-bad.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.pointer.starts_with("/connection")));
    }


    #[test]
    fn ssh_extended_fields_parse_and_validate() {
        let text = r#"
schema_version: 1
id: dev-server
kind: terminal
connection:
  type: ssh
  host: example.com
  port: 22
  username: deploy
  auth:
    method: private_key
    private_keys:
      - ~/.ssh/id_ed25519
    passphrase_secret: secret://ssh/dev-server/passphrase
  known_hosts:
    policy: ask
    path: ~/.ssh/known_hosts
  jump_hosts:
    - id: bastion
  keepalive:
    interval_seconds: 20
    count: 4
  forwards:
    local:
      - bind: 127.0.0.1:8080
        destination: 127.0.0.1:3000
      - bind: "[::1]:8443"
        destination: internal.example:443
    remote:
      - bind: 127.0.0.1:9000
        destination: 127.0.0.1:3000
    dynamic:
      - bind: 127.0.0.1:1080
"#;
        let report = validate_text(text, Format::Yaml, "dev-server.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let profile = report.profile.expect("profile");
        match profile.connection.unwrap() {
            ConnectionConfig::Ssh {
                auth: Some(auth),
                known_hosts: Some(kh),
                jump_hosts,
                keepalive,
                forwards,
                ..
            } => {
                assert_eq!(auth.passphrase_secret.as_deref(), Some("secret://ssh/dev-server/passphrase"));
                assert_eq!(kh.policy, KnownHostsPolicy::Ask);
                assert_eq!(jump_hosts, vec![JumpHostConfig { id: "bastion".into() }]);
                assert_eq!(
                    keepalive,
                    Some(KeepaliveConfig { interval_seconds: 20, count: 4 })
                );
                let forwards = forwards.expect("forwards");
                assert_eq!(forwards.local.len(), 2);
                assert_eq!(forwards.local[0].bind, "127.0.0.1:8080");
                assert_eq!(forwards.local[0].destination, "127.0.0.1:3000");
                assert_eq!(forwards.remote.len(), 1);
                assert_eq!(forwards.dynamic.len(), 1);
            }
            other => panic!("unexpected connection: {other:?}"),
        }

        // Defaults when only ids are given.
        let defaults = "schema_version: 1\nid: ssh-defaults\nkind: terminal\nconnection:\n  type: ssh\n  host: example.com\n  jump_hosts:\n    - id: bastion\n  keepalive: {}\n  forwards: {}\n";
        let report = validate_text(defaults, Format::Yaml, "ssh-defaults.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        match report.profile.unwrap().connection.unwrap() {
            ConnectionConfig::Ssh { keepalive, forwards, .. } => {
                assert_eq!(keepalive, Some(KeepaliveConfig::default()));
                assert_eq!(keepalive.unwrap().interval_seconds, 30);
                assert_eq!(forwards, Some(SshForwardsConfig::default()));
            }
            other => panic!("unexpected connection: {other:?}"),
        }

        // Profiles without the optional fields keep parsing.
        let minimal = "schema_version: 1\nid: ssh-minimal\nkind: terminal\nconnection:\n  type: ssh\n  host: example.com\n  username: dev\n  auth:\n    method: private_key\n    private_keys:\n      - ~/.ssh/id_ed25519\n  known_hosts:\n    policy: strict\n";
        let report = validate_text(minimal, Format::Yaml, "ssh-minimal.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        match report.profile.unwrap().connection.unwrap() {
            ConnectionConfig::Ssh { jump_hosts, keepalive, forwards, .. } => {
                assert!(jump_hosts.is_empty());
                assert!(keepalive.is_none());
                assert!(forwards.is_none());
            }
            other => panic!("unexpected connection: {other:?}"),
        }
    }


    #[test]
    fn ssh_extended_field_errors_are_reported() {
        let bad = r#"
schema_version: 1
id: ssh-bad
kind: terminal
connection:
  type: ssh
  host: example.com
  auth:
    method: password
    password_secret: secret://ssh/bad/password
    passphrase_secret: plaintext-passphrase
  jump_hosts:
    - id: "bad id"
  keepalive:
    interval_seconds: 0
    count: 0
  forwards:
    local:
      - bind: 127.0.0.1
        destination: 127.0.0.1:70000
    remote:
      - bind: "[::1:9000"
        destination: ""
    dynamic:
      - bind: "  "
"#;
        let report = validate_text(bad, Format::Yaml, "ssh-bad.yaml", &ctx());
        let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();
        for expected in [
            "profile.semantic.secret_format",
            "profile.semantic.passphrase_secret_unused",
            "profile.semantic.jump_host_invalid",
            "profile.semantic.keepalive_interval",
            "profile.semantic.keepalive_count",
            "profile.semantic.forward_bind_invalid",
            "profile.semantic.forward_destination_invalid",
        ] {
            assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
        }
        // Plaintext passphrase must never be echoed back in diagnostics.
        assert!(report
            .diagnostics
            .iter()
            .all(|d| !d.message.contains("plaintext-passphrase")));
    }


    #[test]
    fn schema_error_maps_to_source_line_and_column() {
        let yaml = r#"schema_version: 1
id: dev-server
kind: terminal

connection:
  type: ssh
  host: example.com
  port: 70000
"#;
        let report = validate_text(yaml, Format::Yaml, "dev-server.yaml", &ctx());
        assert!(report.has_errors());
        let port_diag = report
            .diagnostics
            .iter()
            .find(|d| d.pointer == "/connection/port")
            .expect("port diagnostic");
        assert_eq!(port_diag.start_line, 8);
        assert_eq!(port_diag.start_column, 9, "value column of port: 70000");
        assert_eq!(port_diag.end_line, 8);
        assert_eq!(port_diag.end_column, 14);
    }


    #[test]
    fn mcp_server_global_section_parses_yaml() {
        let yaml = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  transports: [stdio, streamable-http]
  http:
    bind: 127.0.0.1:8787
    auth:
      token_secret: secret://mcp/server/token
  permissions:
    default: allow
    tools:
      allow: [terminal_status, session.list]
      deny: [profile_save]
"#;
        let report = validate_text(yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let p = report.profile.expect("profile");
        assert_eq!(p.id, "global");
        let settings = mcp_server_from_value(report.value.as_ref().unwrap()).expect("mcp_server");
        assert!(settings.enabled);
        assert!(settings.stdio_enabled());
        assert!(settings.http_enabled());
        assert_eq!(settings.bind(), "127.0.0.1:8787");
        assert_eq!(settings.token_secret(), Some("secret://mcp/server/token"));
        let perms = settings.permissions();
        assert_eq!(perms.default, McpPermissionDefault::Allow);
        assert_eq!(perms.tools.allow, vec!["terminal_status", "session.list"]);
        assert_eq!(perms.tools.deny, vec!["profile_save"]);

        // A second YAML document keeps deny-default / deny-list coverage.
        let deny_yaml = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  transports: [stdio, streamable-http]
  http:
    auth:
      token_secret: secret://mcp/server/token
  permissions:
    default: deny
    tools:
      allow: [terminal_status]
      deny: [session_input]
"#;
        let report = validate_text(deny_yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let settings = mcp_server_from_value(report.value.as_ref().unwrap()).unwrap();
        assert_eq!(settings.transports.len(), 2);
        assert_eq!(settings.permissions().default, McpPermissionDefault::Deny);
        assert_eq!(settings.permissions().tools.deny, vec!["session_input"]);
    }


    #[test]
    fn mcp_server_defaults_and_bind_validation() {
        let settings = McpServerSettings::default();
        assert!(!settings.enabled);
        assert!(settings.stdio_enabled());
        assert!(!settings.http_enabled());
        assert_eq!(settings.bind(), DEFAULT_MCP_HTTP_BIND);
        assert_eq!(settings.token_secret(), None);
        assert_eq!(settings.permissions().default, McpPermissionDefault::Allow);

        assert!(parse_mcp_bind_addr("127.0.0.1:8787").is_ok());
        assert!(parse_mcp_bind_addr("[::1]:8787").is_ok());
        assert!(parse_mcp_bind_addr("not-an-addr").is_err());
        assert!(parse_mcp_bind_addr("127.0.0.1").is_err());
        assert!(parse_mcp_bind_addr("127.0.0.1:0").is_err());
        assert!(parse_mcp_bind_addr("").is_err());

        // YAML with only `mcp_server: { permissions: ... }` uses stdio default.
        let text = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  permissions:\n    default: deny\n";
        let report = validate_text(text, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let settings = mcp_server_from_value(report.value.as_ref().unwrap()).unwrap();
        assert!(!settings.enabled);
        assert!(settings.stdio_enabled());
        assert!(!settings.http_enabled());
        assert_eq!(settings.bind(), DEFAULT_MCP_HTTP_BIND);
    }


    #[test]
    fn mcp_server_schema_exposes_new_fields_and_rejects_typos() {
        let schema = json_schema();
        let props = schema["properties"].as_object().unwrap();
        assert!(props.contains_key("mcp_server"), "schema missing mcp_server");
        let defs = schema["$defs"].as_object().unwrap();
        for def in [
            "McpServerSettings",
            "McpHttpConfig",
            "McpHttpAuthConfig",
            "McpServerPermissions",
            "McpServerToolPermissions",
            "McpPermissionDefault",
            "McpTransport",
        ] {
            assert!(defs.contains_key(def), "schema missing $defs.{def}");
        }
        let transports = &defs["McpTransport"]["enum"];
        assert!(transports.as_array().unwrap().contains(&serde_json::json!("stdio")));
        assert!(transports
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("streamable-http")));
        let defaults = &defs["McpPermissionDefault"]["enum"];
        assert!(defaults.as_array().unwrap().contains(&serde_json::json!("allow")));
        assert!(defaults.as_array().unwrap().contains(&serde_json::json!("deny")));

        // Typos inside mcp_server are rejected by the schema.
        let bad = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  unknown: 1\n";
        let report = validate_text(bad, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| (d.code == "profile.schema.unknown_field" || d.code == "profile.schema.invalid_value") && d.pointer.starts_with("/mcp_server")));

        // Legacy `kind: mcp` / `mcp.servers` are rejected.
        let legacy = "schema_version: 1\nid: legacy-mcp\nkind: mcp\nmcp:\n  enabled: true\n  servers: []\n";
        let report = validate_text(legacy, Format::Yaml, "legacy.yaml", &ctx());
        assert!(report.has_errors());
    }


    #[test]
    fn mcp_server_token_bind_and_permission_diagnostics() {
        let with_http_no_token = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  transports: [streamable-http]
  http:
    bind: 127.0.0.1:8787
"#;
        let report = validate_text(with_http_no_token, Format::Yaml, "global.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_http_token_required"));

        let bad_token = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  transports: [stdio]
  http:
    auth:
      token_secret: plaintext-token
"#;
        let report = validate_text(bad_token, Format::Yaml, "global.yaml", &ctx());
        let diag = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.mcp_token_secret")
            .expect("token_secret diagnostic");
        assert_eq!(diag.pointer, "/mcp_server/http/auth/token_secret");
        assert!(!diag.message.contains("plaintext-token"));

        let bad_bind = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  http:
    bind: not-an-address
"#;
        let report = validate_text(bad_bind, Format::Yaml, "global.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_bind_invalid"));

        let non_loopback_no_token = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  http:
    bind: 0.0.0.0:8787
"#;
        let report = validate_text(non_loopback_no_token, Format::Yaml, "global.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_bind_non_loopback" && d.severity == "error"));

        let non_loopback_with_token = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  http:
    bind: 0.0.0.0:8787
    allow_non_loopback: true
    auth:
      token_secret: secret://mcp/server/token
"#;
        let report = validate_text(non_loopback_with_token, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "non-loopback with token + opt-in is a warning: {:?}", report.diagnostics);
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_bind_non_loopback" && d.severity == "warning"));

        // Non-loopback with token but without explicit allow_non_loopback is rejected.
        let non_loopback_no_optin = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  http:
    bind: 0.0.0.0:8787
    auth:
      token_secret: secret://mcp/server/token
"#;
        let report = validate_text(non_loopback_no_optin, Format::Yaml, "global.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_bind_non_loopback" && d.severity == "error"));

        let perms = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  permissions:
    default: allow
    tools:
      allow: [terminal_status, session.list, session_input, not_a_tool, secret_get]
      deny: [profile_save, secret.resolve]
"#;
        let report = validate_text(perms, Format::Yaml, "global.yaml", &ctx());
        assert!(
            !report.has_errors(),
            "unknown/secret tool names are warnings, not hard errors: {:?}",
            report.diagnostics
        );
        let unknown: Vec<&str> = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.mcp_unknown_tool")
            .map(|d| d.message.as_str())
            .collect();
        assert_eq!(unknown.len(), 1, "only not_a_tool is unknown: {unknown:?}");
        assert!(unknown[0].contains("not_a_tool"));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_forbidden_tool" && d.message.contains("secret_get")));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_forbidden_tool" && d.message.contains("secret.resolve")));
        // allow `session.list` vs deny `profile_save` do not conflict; add explicit conflict case.
        let conflict = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  permissions:
    tools:
      allow: [session.list]
      deny: [session_list]
"#;
        let report = validate_text(conflict, Format::Yaml, "global.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.mcp_permission_conflict"));
    }

    #[test]
    fn triggers_profile_validates_bindings_and_rules() {
        let valid = r#"
schema_version: 1
id: triggers
kind: triggers
name: 触发器
enabled: true
sessions: [serial-board, local-bash]
rules:
  - id: password
    name: Password 提示
    enabled: true
    match_type: text
    pattern: "Password:"
    match_start: line-start
    send: "example-password\\r"
  - id: filename
    enabled: true
    match_type: regex
    pattern: "(?P<file>\\S+)"
    match_start: anywhere
    case_sensitive: true
    whole_line: true
    once_per_session: true
    delay_ms: 500
    send: "cat ${file}\\r"
"#;
        let report = validate_text(valid, Format::Yaml, "triggers.yaml", &ctx());
        assert!(
            !report.diagnostics.iter().any(|d| d.severity == "error"),
            "{:?}",
            report.diagnostics
        );
        let parsed: crate::Profile = serde_yaml::from_str(valid).unwrap();
        assert_eq!(parsed.kind, ProfileKind::Triggers);
        assert_eq!(parsed.enabled, Some(true));
        assert_eq!(parsed.sessions, vec!["serial-board", "local-bash"]);
        assert_eq!(parsed.rules.len(), 2);
        assert_eq!(parsed.rules[1].delay_ms, 500);
        assert!(parsed.rules[1].whole_line);

        let bad = r#"
schema_version: 1
id: triggers
kind: triggers
sessions: [dup, dup]
rules:
  - id: dup
    name: x
    match_type: regex
    pattern: "[unclosed"
    delay_ms: 70000
    send: x
  - id: dup
    pattern: ""
    send: x
"#;
        let report = validate_text(bad, Format::Yaml, "triggers.yaml", &ctx());
        for code in [
            "profile.semantic.duplicate_trigger_session",
            "profile.semantic.duplicate_trigger",
            "profile.semantic.trigger_invalid_regex",
            "profile.semantic.trigger_delay",
            "profile.semantic.trigger_pattern",
        ] {
            assert!(
                report.diagnostics.iter().any(|d| d.code == code),
                "missing {code}: {:?}",
                report.diagnostics
            );
        }

        let terminal_with_rules = r#"
schema_version: 1
id: t
kind: terminal
sessions: [a]
rules:
  - id: r
    pattern: x
"#;
        let report = validate_text(terminal_with_rules, Format::Yaml, "t.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.triggers_kind"));

        let triggers_with_groups = r#"
schema_version: 1
id: triggers
kind: triggers
default_group: default
groups:
  - id: default
    commands: []
"#;
        let report = validate_text(triggers_with_groups, Format::Yaml, "triggers.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.quick_commands_kind"));

        // Removed legacy quick-command trigger fields are rejected.
        let legacy = r#"
schema_version: 1
id: t
kind: terminal
quick_commands:
  - id: uboot
    command: x
    triggers:
      - id: stop
        pattern: stop
"#;
        let report = validate_text(legacy, Format::Yaml, "t.yaml", &ctx());
        assert!(report.has_errors(), "{:?}", report.diagnostics);
    }
