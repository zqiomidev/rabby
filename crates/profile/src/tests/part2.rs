use super::*;

    #[test]
    fn mcp_http_access_limits_defaults_and_validation() {
        let defaults = McpServerSettings::default();
        assert!(!defaults.auto_start());
        assert!(!defaults.allow_non_loopback());
        assert_eq!(defaults.max_body_bytes(), DEFAULT_MCP_HTTP_MAX_BODY_BYTES);
        assert_eq!(
            defaults.max_concurrent_requests(),
            DEFAULT_MCP_HTTP_MAX_CONCURRENT_REQUESTS
        );
        assert_eq!(defaults.request_timeout_ms(), DEFAULT_MCP_HTTP_REQUEST_TIMEOUT_MS);
        assert_eq!(defaults.rate_limit_per_minute(), 0);
        assert_eq!(
            defaults.effective_allow_rules(),
            vec!["127.0.0.1/32".to_string(), "::1/128".to_string()]
        );

        let yaml = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  transports: [streamable-http]
  http:
    auto_start: true
    bind: 127.0.0.1:8787
    auth:
      token_secret: secret://mcp/server/token
    access:
      allow: [127.0.0.1/32, 10.0.0.0/8, "fd00::/8"]
      deny: ["192.168.1.5"]
      allowed_hosts: [127.0.0.1, localhost:8787, "[::1]:8787"]
      allowed_origins: ["http://localhost:3000"]
      trusted_proxies: [127.0.0.1/32]
    limits:
      max_body_bytes: 4096
      max_concurrent_requests: 4
      request_timeout_ms: 5000
      rate_limit_per_minute: 60
"#;
        let report = validate_text(yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let settings = mcp_server_from_value(report.value.as_ref().unwrap()).unwrap();
        assert!(settings.auto_start());
        assert_eq!(settings.effective_allow_rules().len(), 3);
        assert_eq!(settings.max_body_bytes(), 4096);
        assert_eq!(settings.max_concurrent_requests(), 4);
        assert_eq!(settings.request_timeout_ms(), 5000);
        assert_eq!(settings.rate_limit_per_minute(), 60);
        let access = settings.access();
        assert_eq!(access.allowed_hosts.len(), 3);
        assert_eq!(access.trusted_proxies, vec!["127.0.0.1/32"]);

        // auto_start combinations require enabled + streamable-http + token.
        let bad_auto = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: false
  transports: [stdio]
  http:
    auto_start: true
"#;
        let report = validate_text(bad_auto, Format::Yaml, "global.yaml", &ctx());
        for code in [
            "profile.semantic.mcp_autostart_requires_enabled",
            "profile.semantic.mcp_autostart_requires_http_transport",
            "profile.semantic.mcp_autostart_requires_token",
        ] {
            assert!(
                report.diagnostics.iter().any(|d| d.code == code && d.severity == "error"),
                "missing {code}: {:?}",
                report.diagnostics
            );
        }

        // Invalid CIDR, host, origin and limit values are hard errors with pointers.
        let bad_values = r#"
schema_version: 1
id: global
kind: global
mcp_server:
  http:
    access:
      allow: ["127.0.0.1/64", "not-an-ip"]
      allowed_hosts: ["bad host", "[::1"]
      allowed_origins: ["ftp://evil", "http://ok/path"]
      trusted_proxies: ["10.0.0.0/99"]
    limits:
      max_body_bytes: 10
      max_concurrent_requests: 0
      request_timeout_ms: 500
      rate_limit_per_minute: 70000
"#;
        let report = validate_text(bad_values, Format::Yaml, "global.yaml", &ctx());
        let access_errors: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.mcp_access_rule_invalid")
            .collect();
        assert_eq!(access_errors.len(), 7, "{access_errors:?}");
        assert!(access_errors
            .iter()
            .any(|d| d.pointer == "/mcp_server/http/access/allow/0"));
        let allow_diag = access_errors
            .iter()
            .find(|d| d.pointer == "/mcp_server/http/access/allow/0")
            .unwrap();
        assert!(allow_diag.start_line >= 1 && allow_diag.start_column >= 1, "{allow_diag:?}");
        assert!(access_errors
            .iter()
            .any(|d| d.pointer == "/mcp_server/http/access/allowed_origins/1"));
        let limit_errors: Vec<&Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.mcp_limit_invalid")
            .collect();
        assert_eq!(limit_errors.len(), 4, "{limit_errors:?}");
        for ptr in [
            "/mcp_server/http/limits/max_body_bytes",
            "/mcp_server/http/limits/max_concurrent_requests",
            "/mcp_server/http/limits/request_timeout_ms",
            "/mcp_server/http/limits/rate_limit_per_minute",
        ] {
            assert!(limit_errors.iter().any(|d| d.pointer == ptr), "missing {ptr}");
        }
    }


    #[test]
    fn mcp_ip_cidr_host_and_origin_helpers() {
        use std::net::IpAddr;
        let v4 = parse_ip_cidr("192.168.1.10/24").unwrap();
        assert!(v4.matches("192.168.1.1".parse::<IpAddr>().unwrap()));
        assert!(!v4.matches("192.168.2.1".parse::<IpAddr>().unwrap()));
        let bare = parse_ip_cidr("127.0.0.1").unwrap();
        assert_eq!(bare.prefix, 32);
        assert!(bare.matches("127.0.0.1".parse::<IpAddr>().unwrap()));
        assert!(bare.matches("::ffff:127.0.0.1".parse::<IpAddr>().unwrap()));
        assert!(!bare.matches("::1".parse::<IpAddr>().unwrap()));
        assert!(parse_ip_cidr("::1/128").unwrap().matches("::1".parse::<IpAddr>().unwrap()));
        assert!(parse_ip_cidr("0.0.0.0/0").unwrap().matches("8.8.8.8".parse::<IpAddr>().unwrap()));
        assert!(parse_ip_cidr("::/0").unwrap().matches("2001:db8::1".parse::<IpAddr>().unwrap()));
        assert!(parse_ip_cidr("").is_err());
        assert!(parse_ip_cidr("10.0.0.0/33").is_err());
        assert!(parse_ip_cidr("::/129").is_err());
        assert!(parse_ip_cidr("10.0.0.0/8/1").is_err());

        let local = parse_mcp_host_pattern("LocalHost:8787").unwrap();
        assert_eq!(local.host, "localhost");
        assert_eq!(local.port, Some(8787));
        let any_port = parse_mcp_host_pattern("127.0.0.1").unwrap();
        assert!(any_port.matches(&parse_mcp_host_pattern("127.0.0.1:9999").unwrap()));
        assert!(!any_port.matches(&parse_mcp_host_pattern("evil.example:8787").unwrap()));
        assert!(!local.matches(&parse_mcp_host_pattern("localhost:9999").unwrap()));
        let v6 = parse_mcp_host_pattern("[::1]:8787").unwrap();
        assert_eq!(v6.host, "::1");
        assert!(v6.matches(&parse_mcp_host_pattern("[::1]:8787").unwrap()));
        assert!(parse_mcp_host_pattern("::1").is_err());
        assert!(parse_mcp_host_pattern("evil.com/path").is_err());

        assert_eq!(
            normalize_mcp_origin("HTTP://LocalHost:3000/").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(normalize_mcp_origin("https://example.com").unwrap(), "https://example.com");
        assert!(normalize_mcp_origin("null").is_err());
        assert!(normalize_mcp_origin("ftp://example.com").is_err());
        assert!(normalize_mcp_origin("http://example.com/a").is_err());
        assert!(normalize_mcp_origin("example.com").is_err());
    }


    #[test]
    fn extends_replaces_connection_as_whole_and_tracks_sources() {
        let base_file = "base.yaml";
        let base = r#"
schema_version: 1
id: base
kind: terminal
connection:
  type: ssh
  host: base.example.com
  username: base-user
  auth:
    method: agent
"#;
        let child_file = "child.yaml";
        let child = r#"
schema_version: 1
id: child
kind: terminal
extends: [base]
connection:
  type: ssh
  host: child.example.com
"#;
        let nodes = HashMap::from([
            ("base".to_string(), node(base_file, base)),
            ("child".to_string(), node(child_file, child)),
        ]);
        let resolved = resolve("child", &nodes).unwrap();
        match resolved.profile.connection.as_ref().unwrap() {
            ConnectionConfig::Ssh { host, username, auth, .. } => {
                assert_eq!(host, "child.example.com");
                // `connection` is replaced as a whole: base username/auth do not leak in.
                assert!(username.is_none());
                assert!(auth.is_none());
            }
            other => panic!("unexpected connection: {other:?}"),
        }
        assert_eq!(resolved.sources.get("/connection/host").map(String::as_str), Some(child_file));
        assert_eq!(resolved.sources.get("/connection").map(String::as_str), Some(child_file));
        assert!(!resolved.sources.contains_key("/connection/username"));
        assert_eq!(resolved.origin_of("/connection/host"), Some(child_file));
        assert_eq!(resolved.origin_of("/schema_version"), Some(child_file));
    }


    #[test]
    fn extends_multilevel_yaml_sources_follow_by_id_merges() {
        let base_file = "base.yaml";
        let base = r#"
schema_version: 1
id: base
kind: terminal
name: Base
terminal:
  cwd: /base
  scrollback_lines: 1000
quick_commands:
  - id: logs
    command: tail -f base.log
  - id: status
    command: status-base
"#;
        let mid_file = "mid.yaml";
        let mid = r#"
schema_version: 1
id: mid
kind: terminal
extends: [base]
name: Mid
terminal:
  cwd: /mid
quick_commands:
  - id: logs
    command: tail -f mid.log
  - id: deploy
    command: ./deploy.sh
"#;
        let child_file = "child.yaml";
        let child = r#"
schema_version: 1
id: child
kind: terminal
extends: [mid]
name: Child
terminal:
  cwd: /child
quick_commands:
  - id: status
    command: status-child
"#;
        let nodes = HashMap::from([
            ("base".to_string(), node(base_file, base)),
            ("mid".to_string(), node(mid_file, mid)),
            ("child".to_string(), node(child_file, child)),
        ]);
        let resolved = resolve("child", &nodes).unwrap();
        let p = &resolved.profile;
        assert_eq!(p.display_name(), "Child");
        let term = p.terminal.as_ref().unwrap();
        assert_eq!(term.cwd.as_deref(), Some("/child"));
        assert_eq!(term.scrollback_lines, Some(1000));
        // By-id merged quick_commands: base order preserved, new appended.
        let qc_ids: Vec<&str> = p.quick_commands.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(qc_ids, vec!["logs", "status", "deploy"]);
        let cmd = |id: &str| {
            p.quick_commands.iter().find(|q| q.id == id).unwrap().command.clone()
        };
        assert_eq!(cmd("logs"), "tail -f mid.log");
        assert_eq!(cmd("status"), "status-child");
        assert_eq!(cmd("deploy"), "./deploy.sh");

        assert_eq!(resolved.sources.get("/terminal/cwd").map(String::as_str), Some(child_file));
        assert_eq!(
            resolved.sources.get("/terminal/scrollback_lines").map(String::as_str),
            Some(base_file)
        );
        assert_eq!(resolved.sources.get("/name").map(String::as_str), Some(child_file));
        // origins inside by-id merged arrays point at the winning contributor
        assert_eq!(
            resolved.sources.get("/quick_commands/0/command").map(String::as_str),
            Some(mid_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/1/command").map(String::as_str),
            Some(child_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/2/command").map(String::as_str),
            Some(mid_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/2/id").map(String::as_str),
            Some(mid_file)
        );
    }


    #[test]
    fn validate_resolved_attributes_inherited_diagnostics_to_source_file_and_range() {
        // Base YAML has a semantically invalid port (0) on line 8.
        let base_file = "base.yaml";
        let base = r#"schema_version: 1
id: base
kind: terminal

connection:
  type: ssh
  host: example.com
  port: 0
"#;
        let child_file = "child.yaml";
        let child = r#"schema_version: 1
id: child
kind: terminal
extends: [base]
name: Child
"#;
        let base_parsed = parse(base, Format::Yaml, base_file).unwrap();
        let child_parsed = parse(child, Format::Yaml, child_file).unwrap();
        let nodes = HashMap::from([
            (
                "base".to_string(),
                ProfileNode {
                    id: "base".into(),
                    file: base_file.into(),
                    value: base_parsed.value.clone(),
                },
            ),
            (
                "child".to_string(),
                ProfileNode {
                    id: "child".into(),
                    file: child_file.into(),
                    value: child_parsed.value.clone(),
                },
            ),
        ]);
        let resolved = resolve("child", &nodes).unwrap();
        let spans = BTreeMap::from([
            (base_file.to_string(), base_parsed.spans.clone()),
            (child_file.to_string(), child_parsed.spans.clone()),
        ]);
        let diagnostics = validate_resolved(&resolved, &spans, &ctx());
        let port = diagnostics
            .iter()
            .find(|d| d.pointer == "/connection/port")
            .expect("inherited port diagnostic");
        assert_eq!(port.code, "profile.semantic.port_range");
        assert_eq!(port.file, base_file, "diagnostic attributed to defining file");
        assert_eq!(port.start_line, 8, "line inside base.yaml");
        assert!(port.start_column >= 8);
        // The child's own /name field is from child.yaml.
        assert_eq!(resolved.origin_of("/name"), Some(child_file));
    }


    #[test]
    fn extends_connection_replace_sources_and_mcp_server_deep_merge() {
        let base = r#"
schema_version: 1
id: base
kind: global
mcp_server:
  enabled: true
  transports: [stdio]
  permissions:
    default: deny
    tools:
      deny: [profile_save]
"#;
        let child = r#"
schema_version: 1
id: child
kind: global
extends: [base]
mcp_server:
  permissions:
    tools:
      allow: [session_list]
"#;
        let nodes = HashMap::from([
            ("base".to_string(), node("base.yaml", base)),
            ("child".to_string(), node("child.yaml", child)),
        ]);
        let resolved = resolve("child", &nodes).unwrap();
        let settings = mcp_server_from_value(&resolved.value).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.permissions().default, McpPermissionDefault::Deny);
        assert_eq!(settings.permissions().tools.allow, vec!["session_list"]);
        assert_eq!(settings.permissions().tools.deny, vec!["profile_save"]);
        assert_eq!(resolved.sources.get("/mcp_server/enabled").map(String::as_str), Some("base.yaml"));
        assert_eq!(
            resolved.sources.get("/mcp_server/permissions/tools/allow/0").map(String::as_str),
            Some("child.yaml")
        );
        assert_eq!(
            resolved.sources.get("/mcp_server/permissions/tools/deny/0").map(String::as_str),
            Some("base.yaml")
        );
    }


    #[test]
    fn mcp_profile_is_rejected() {
        let yaml = r#"schema_version: 1
id: mcp-work
kind: mcp
name: Work MCP
mcp:
  enabled: true
  servers:
    - id: filesystem
      transport: stdio
      command: npx
      args: ["-y", "@modelcontextprotocol/server-filesystem", "."]
"#;
        let report = validate_text(yaml, Format::Yaml, "mcp-work.yaml", &ctx());
        assert!(report.has_errors());
    }


    #[test]
    fn icon_icon_color_and_appearance_ranges_validate() {
        let valid = r##"
schema_version: 1
id: custom-icon
kind: terminal
name: Custom Icon
icon: ubuntu
icon_color: "#E95420"
appearance:
  opacity: 0.85
  padding: 16
"##;
        let report = validate_text(valid, Format::Yaml, "icon.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        assert!(!report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.icon_unknown"));
        let p = report.profile.unwrap();
        assert_eq!(p.icon.as_deref(), Some("ubuntu"));
        assert_eq!(p.icon_color.as_deref(), Some("#E95420"));
        assert_eq!(p.appearance.as_ref().unwrap().padding, Some(16));

        // Unknown semantic icons are warnings (old Profiles fall back safely).
        let unknown_icon = r#"
schema_version: 1
id: legacy-icon
kind: terminal
icon: server-rack
"#;
        let report = validate_text(unknown_icon, Format::Yaml, "icon.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.icon_unknown" && d.severity == "warning"));

        // Malformed icon_color / out-of-range padding are errors.
        let invalid = r#"
schema_version: 1
id: bad-icon
kind: terminal
icon_color: "orange"
appearance:
  padding: 200
"#;
        let report = validate_text(invalid, Format::Yaml, "icon.yaml", &ctx());
        let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"profile.semantic.icon_color_format"), "{codes:?}");
        assert!(codes.contains(&"profile.semantic.padding_range"), "{codes:?}");
    }


    #[test]
    fn keymap_bindings_validate_actions_keys_and_duplicates() {
        let valid = r#"
schema_version: 1
id: global
kind: global
keymap:
  preset: default
  bindings:
    - action: profile.open
      keys: Ctrl+Shift+P
    - action: session.new_local
      keys: Ctrl+Shift+T
    - action: terminal.copy
      keys: "Ctrl+Shift+C"
  disabled_bindings:
    - action: surface.switch_1
      keys: Alt+1
"#;
        let report = validate_text(valid, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let p = report.profile.unwrap();
        let keymap = p.keymap.expect("keymap parsed");
        assert_eq!(keymap.preset.as_deref(), Some("default"));
        assert_eq!(keymap.bindings.len(), 3);
        assert_eq!(keymap.disabled_bindings.len(), 1);
        assert_eq!(keymap.disabled_bindings[0].action, "surface.switch_1");
        assert_eq!(keymap.disabled_bindings[0].keys, "Alt+1");

        let invalid = r#"
schema_version: 1
id: global
kind: global
keymap:
  preset: vim
  bindings:
    - action: profile.open
      keys: Ctrl+Shift+P
    - action: made.up_action
      keys: Ctrl+K
    - action: profile.new
      keys: Ctrl+Shift+P
    - action: view.toggle_sidebar
      keys: Ctrl+
    - action: surface.close
      keys: Ctrl+Alt+Ctrl+W
  disabled_bindings:
    - action: surface.switch_1
      keys: Alt+1
    - action: made.up_disabled
      keys: Alt+2
    - action: surface.close
      keys: Ctrl+
    - action: surface.switch_1
      keys: alt+1
"#;
        let report = validate_text(invalid, Format::Yaml, "global.yaml", &ctx());
        let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"profile.semantic.keymap_unknown_preset"), "{codes:?}");
        assert!(codes.contains(&"profile.semantic.keymap_unknown_action"), "{codes:?}");
        assert!(codes.contains(&"profile.semantic.keymap_duplicate_keys"), "{codes:?}");
        assert_eq!(
            codes.iter().filter(|c| **c == "profile.semantic.keymap_invalid_keys").count(),
            3,
            "{codes:?}"
        );
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.keymap_unknown_action"
                && d.pointer == "/keymap/bindings/1/action"));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.keymap_unknown_action"
                && d.pointer == "/keymap/disabled_bindings/1/action"));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.keymap_invalid_keys"
                && d.pointer == "/keymap/disabled_bindings/2/keys"));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.keymap_duplicate_keys"
                && d.pointer == "/keymap/disabled_bindings/3/keys"));

        assert_eq!(normalize_key_combo("shift+ctrl+P").as_deref(), Some("ctrl+shift+p"));
        assert_eq!(normalize_key_combo("F11").as_deref(), Some("f11"));
        assert_eq!(normalize_key_combo("Ctrl+Alt+Option+X"), None);
        assert_eq!(normalize_key_combo(""), None);
        assert_eq!(normalize_key_combo("Ctrl"), None);
    }


    #[test]
    fn global_plugins_section_validates_and_is_part_of_schema() {
        let text = r#"
schema_version: 1
id: global
kind: global
plugins:
  wasm:
    timeout_ms: 2500
    max_memory_bytes: 33554432
    max_fuel: 250000000
  entries:
    com.example.notifier:
      enabled: true
      operations: [session.list, session.read, hooks.subscribe]
      events: [session.state_changed, terminal.output]
"#;
        let report = validate_text(text, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let value: serde_json::Value = serde_yaml::from_str(text).unwrap();
        let cfg = crate::parse_plugins_strict(&value).unwrap().unwrap();
        assert_eq!(cfg.wasm.timeout_ms, Some(2500));
        assert_eq!(cfg.wasm.max_memory_bytes, Some(33_554_432));
        assert_eq!(cfg.wasm.max_fuel, Some(250_000_000));
        let entry = cfg.entries.get("com.example.notifier").unwrap();
        assert!(entry.enabled);
        assert_eq!(entry.operations.len(), 3);
        assert_eq!(entry.events.len(), 2);

        let schema = json_schema();
        assert!(schema["properties"].get("plugins").is_some(), "plugins missing from schema");
        assert!(
            schema["$defs"].get("GlobalPluginsConfig").is_some(),
            "GlobalPluginsConfig definition missing"
        );
        assert!(
            schema["$defs"].get("GlobalWasmConfig").is_some(),
            "GlobalWasmConfig definition missing"
        );

        let out_of_range = r#"
schema_version: 1
id: global
kind: global
plugins:
  wasm:
    timeout_ms: 5
    max_memory_bytes: 1
    max_fuel: 1
"#;
        let report = validate_text(out_of_range, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        let limit_errors = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.plugin_wasm_limit")
            .count();
        assert_eq!(limit_errors, 3, "{:?}", report.diagnostics);
    }


    #[test]
    fn global_app_font_weights_validate_range() {
        let valid = "schema_version: 1\nid: global\nkind: global\napp:\n  font:\n    font_weight: 500\n    font_weight_bold: 800\n";
        let report = validate_text(valid, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let invalid = "schema_version: 1\nid: global\nkind: global\napp:\n  font:\n    font_weight: 50\n    font_weight_bold: 1200\n";
        let report = validate_text(invalid, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        let count = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.font_weight_range")
            .count();
        assert_eq!(count, 2, "{:?}", report.diagnostics);
    }


    #[test]
    fn global_plugins_section_rejects_forbidden_and_flags_unknown_permissions() {
        let forbidden = r#"
schema_version: 1
id: global
kind: global
plugins:
  entries:
    com.example.notifier:
      enabled: true
      operations: [session.list, secret.resolve, keychain.read]
      events: [session.opened, keychain.updated]
"#;
        let report = validate_text(forbidden, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        let forbidden_count = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.plugin_forbidden_permission")
            .count();
        assert_eq!(forbidden_count, 3, "{:?}", report.diagnostics);

        let unknown = r#"
schema_version: 1
id: global
kind: global
plugins:
  entries:
    com.example.notifier:
      enabled: true
      operations: [session.list, made.up]
      events: [session.opened, made.up.event]
"#;
        let report = validate_text(unknown, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let warnings = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.plugin_unknown_permission")
            .count();
        assert_eq!(warnings, 2, "{:?}", report.diagnostics);
    }


    #[test]
    fn global_plugins_section_rejects_bad_ids_kind_and_unknown_fields() {
        let bad_id = r#"
schema_version: 1
id: global
kind: global
plugins:
  entries:
    "Bad ID":
      enabled: true
      operations: [session.list]
"#;
        let report = validate_text(bad_id, Format::Yaml, "global.yaml", &ctx());
        assert!(report.diagnostics.iter().any(|d| d.code == "profile.semantic.plugin_id_invalid"));

        let non_global = r#"
schema_version: 1
id: local
kind: terminal
plugins:
  entries: {}
"#;
        let report = validate_text(non_global, Format::Yaml, "local.yaml", &ctx());
        assert!(report.diagnostics.iter().any(|d| d.code == "profile.semantic.plugins_kind"));

        let unknown_field = r#"
schema_version: 1
id: global
kind: global
plugins:
  entries:
    com.example.notifier:
      enabled: true
      operations: [session.list]
      unexpected_field: 1
"#;
        let report = validate_text(unknown_field, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors(), "{:?}", report.diagnostics);
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.message.contains("unexpected_field")),
            "{:?}",
            report.diagnostics
        );
    }


    #[test]
    fn profile_id_and_group_reference_validation() {
        let terminal = |extra: &str| {
            format!(
                "schema_version: 1\nid: test-profile\nkind: terminal\n{extra}connection:\n  type: local\n  shell:\n    preset: auto\n"
            )
        };
        // Canonical id rule (no dots; must start alphanumeric).
        for bad_id in ["bad.id", "-bad", "has space"] {
            let text = format!(
                "schema_version: 1\nid: {bad_id}\nkind: terminal\nconnection:\n  type: local\n  shell:\n    preset: auto\n"
            );
            let report = validate_text(&text, Format::Yaml, "bad.yaml", &ctx());
            assert!(
                report.diagnostics.iter().any(|d| d.code == "profile.semantic.id_invalid"
                    || d.code == "profile.semantic.empty_id"),
                "expected id diagnostic for {bad_id:?}: {:?}",
                report.diagnostics
            );
        }
        let ok = "schema_version: 1\nid: valid_id-1\nkind: terminal\nconnection:\n  type: local\n  shell:\n    preset: auto\n";
        assert!(!validate_text(ok, Format::Yaml, "ok.yaml", &ctx()).has_errors());

        let known: std::collections::BTreeSet<String> =
            ["work".to_string()].into_iter().collect();
        let with_groups = SemanticContext {
            known_groups: Some(&known),
            ..Default::default()
        };
        let existing = terminal("group: work\n");
        assert!(!validate_text(&existing, Format::Yaml, "g.yaml", &with_groups).has_errors());
        let unknown = terminal("group: missing\n");
        let report = validate_text(&unknown, Format::Yaml, "g.yaml", &with_groups);
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.code == "profile.semantic.group_unknown"),
            "{:?}",
            report.diagnostics
        );
        for virtual_group in ["__builtin__", "__sshconfig__"] {
            let text = terminal(&format!("group: {virtual_group}\n"));
            let report = validate_text(&text, Format::Yaml, "g.yaml", &with_groups);
            assert!(
                report
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "profile.semantic.group_virtual"),
                "{:?}",
                report.diagnostics
            );
        }

        // Group id / name / virtual id / parent existence validation.
        let global = "schema_version: 1
id: global
kind: global
profiles:
  groups:
    __builtin__:
      name: Virtual
    bad.id:
      name: Bad Id
    nameless:
      name: '   '
    child:
      name: Child
      parent: missing-parent
";
        let report = validate_text(global, Format::Yaml, "global.yaml", &ctx());
        for code in [
            "profile.semantic.group_virtual",
            "profile.semantic.group_id_invalid",
            "profile.semantic.group_name_invalid",
            "profile.semantic.group_parent_unknown",
        ] {
            assert!(
                report.diagnostics.iter().any(|d| d.code == code),
                "missing {code}: {:?}",
                report.diagnostics
            );
        }
    }


    #[test]
    fn global_profiles_groups_reject_parent_cycles_and_bad_colors() {
        let cyclic = "schema_version: 1
id: global
kind: global
profiles:
  groups:
    a:
      name: A
      parent: b
    b:
      name: B
      parent: a
";
        let report = validate_text(cyclic, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors(), "{:?}", report.diagnostics);
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.code == "profile.semantic.group_cycle"),
            "{:?}",
            report.diagnostics
        );
        let bad_color = "schema_version: 1
id: global
kind: global
profiles:
  groups:
    work:
      name: Work
      color: red
";
        let report = validate_text(bad_color, Format::Yaml, "global.yaml", &ctx());
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.code == "profile.semantic.group_color_format"),
            "{:?}",
            report.diagnostics
        );
    }


    #[test]
    fn theme_profile_icons_and_metrics_validate_and_keep_values() {
        let text = r##"
schema_version: 1
id: custom-theme
kind: theme
name: Custom Theme
mode: dark
tokens:
  bg.card: "#1F1F1F"
ansi:
  black: "#000000"
icons:
  shell.ssh: "#2F855A"
  icon.foreground: "#FFFFFF"
metrics:
  icon.size.nav: 24
  icon.size.inline: 16
  radius.lg: 12
  overlay.dim_alpha: 0.48
"##;
        let report = validate_text(text, Format::Yaml, "custom-theme.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let profile = report.profile.expect("profile");
        assert_eq!(profile.kind, ProfileKind::Theme);
        assert_eq!(profile.mode, Some(crate::model::ThemeSchemeMode::Dark));
        assert_eq!(profile.icons.get("shell.ssh").map(String::as_str), Some("#2F855A"));
        assert_eq!(profile.icons.get("icon.foreground").map(String::as_str), Some("#FFFFFF"));
        assert_eq!(profile.metrics.get("icon.size.nav"), Some(&24.0));
        assert_eq!(profile.metrics.get("icon.size.inline"), Some(&16.0));
        assert_eq!(profile.metrics.get("radius.lg"), Some(&12.0));
        assert!((profile.metrics["overlay.dim_alpha"] - 0.48).abs() < 1e-9);

        // `metrics:` values must be numeric in the JSON Schema.
        let bad = "schema_version: 1\nid: bad-theme\nkind: theme\nname: Bad\nmetrics:\n  icon.size.nav: \"24\"\n";
        let report = validate_text(bad, Format::Yaml, "bad-theme.yaml", &ctx());
        assert!(report.has_errors(), "string metric value must be rejected");

        // Old themes without icons/metrics keep validating.
        let legacy = "schema_version: 1\nid: legacy-theme\nkind: theme\nname: Legacy\ntokens:\n  bg.canvas: \"#0D0D0D\"\nansi:\n  black: \"#000000\"\n";
        let report = validate_text(legacy, Format::Yaml, "legacy-theme.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let profile = report.profile.expect("profile");
        assert!(profile.icons.is_empty());
        assert!(profile.metrics.is_empty());
    }


    #[test]
    fn mcp_session_access_defaults_and_group_overrides() {
        let defaults = McpServerSettings::default();
        assert!(!defaults.allows_session_group(Some("prod")));
        assert!(!defaults.allows_session_group(None));
        let text = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  session_access:\n    groups:\n      prod: false\n      dev: true\n    profiles:\n      prod-ssh: true\n      dev-ssh: false\n    allow_temporary: true\n";
        let report = validate_text(text, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let settings = mcp_server_from_value(report.value.as_ref().unwrap()).unwrap();
        assert!(!settings.allows_session_group(Some("prod")));
        assert!(settings.allows_session_group(Some("dev")));
        assert!(!settings.allows_session_group(Some("other")));
        assert!(settings.allows_session_group(None));
        assert!(settings.allows_session("prod-ssh", Some("prod")));
        assert!(!settings.allows_session("dev-ssh", Some("dev")));
        assert!(!settings.allows_session("prod-other", Some("prod")));
        assert!(!settings.allows_session("other", Some("other")));
        assert!(settings.allows_session("ungrouped", None));
        // Built-in / SSH-import virtual groups are denied by default even when
        // temporary sessions are allowed; manual group/profile opt-in works.
        assert!(!settings.allows_session("windows-pwsh", Some(VIRTUAL_PROFILE_GROUP_BUILTIN)));
        assert!(!settings.allows_session("auto-ssh-dev", Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)));
        let text = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  session_access:\n    groups:\n      __builtin__: true\n    profiles:\n      auto-ssh-dev: true\n    allow_temporary: false\n";
        let report = validate_text(text, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let settings = mcp_server_from_value(report.value.as_ref().unwrap()).unwrap();
        assert!(settings.allows_session("windows-pwsh", Some(VIRTUAL_PROFILE_GROUP_BUILTIN)));
        assert!(settings.allows_session("auto-ssh-dev", Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)));
        assert!(!settings.allows_session(
            "auto-ssh-other",
            Some(VIRTUAL_PROFILE_GROUP_SSHCONFIG)
        ));
        assert!(!settings.allows_session("ungrouped", None));
    }
