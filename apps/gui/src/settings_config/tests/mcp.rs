use super::super::*;
use super::GLOBAL;
use serde_yaml::Value;

    #[test]
    fn parses_mcp_settings_with_defaults_and_values() {
        let defaults = parse_mcp_settings(GLOBAL);
        assert_eq!(defaults, McpSettingsData::default());
        assert!(!defaults.enabled);
        assert!(defaults.stdio);
        assert!(!defaults.streamable_http);
        assert_eq!(defaults.bind, DEFAULT_MCP_BIND);
        assert!(defaults.access.allow.is_empty());
        assert_eq!(defaults.limits.max_body_bytes, DEFAULT_MCP_MAX_BODY_BYTES);

        let yaml = r#"
mcp_server:
  enabled: true
  transports: [stdio, streamable-http]
  http:
    auto_start: true
    bind: 127.0.0.1:8788
    allow_non_loopback: false
    auth:
      token_secret: secret://mcp/server/token
    access:
      allow: [127.0.0.1/32]
      deny: [192.168.1.50/32]
      allowed_hosts: [127.0.0.1, localhost]
      allowed_origins: ["http://localhost:3000"]
      trusted_proxies: [10.0.0.1]
    limits:
      max_body_bytes: 4096
      max_concurrent_requests: 8
      request_timeout_ms: 5000
      rate_limit_per_minute: 60
  permissions:
    default: deny
    tools:
      allow: [session_open]
      deny: [profile_save]
"#;
        let data = parse_mcp_settings(yaml);
        assert!(data.enabled);
        assert!(data.stdio && data.streamable_http);
        assert!(data.auto_start);
        assert_eq!(data.bind, "127.0.0.1:8788");
        assert_eq!(data.token_secret.as_deref(), Some("secret://mcp/server/token"));
        assert_eq!(data.access.allow, vec!["127.0.0.1/32"]);
        assert_eq!(data.access.deny, vec!["192.168.1.50/32"]);
        assert_eq!(data.access.allowed_hosts, vec!["127.0.0.1", "localhost"]);
        assert_eq!(data.access.allowed_origins, vec!["http://localhost:3000"]);
        assert_eq!(data.access.trusted_proxies, vec!["10.0.0.1"]);
        assert_eq!(data.limits.max_body_bytes, 4096);
        assert_eq!(data.limits.max_concurrent_requests, 8);
        assert_eq!(data.limits.request_timeout_ms, 5000);
        assert_eq!(data.limits.rate_limit_per_minute, 60);
        assert!(data.permissions.default_deny);
        assert_eq!(data.permissions.tools_allow, vec!["session_open"]);
        assert_eq!(data.permissions.tools_deny, vec!["profile_save"]);

        // Missing transports defaults to stdio only.
        let data = parse_mcp_settings("mcp_server:\n  enabled: false\n");
        assert!(!data.enabled);
        assert!(data.stdio && !data.streamable_http);
    }

    #[test]
    fn mcp_bind_split_mask_and_json_helpers() {
        assert_eq!(
            split_mcp_bind("127.0.0.1:8787"),
            ("127.0.0.1".to_string(), "8787".to_string())
        );
        assert_eq!(
            join_mcp_bind("127.0.0.1", "8787"),
            "127.0.0.1:8787"
        );
        assert_eq!(
            split_mcp_bind("[::1]:9000"),
            ("[::1]".to_string(), "9000".to_string())
        );
        assert_eq!(masked_mcp_token("abcdefghijklmnopqrstuvwxyz"), "abcd••••••••wxyz");
        assert_eq!(masked_mcp_token("short"), "••••••••");
        let json = mcp_install_config_json("127.0.0.1:8787", "token123");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["mcpServers"]["rabby"]["type"].as_str(), Some("http"));
        assert_eq!(
            value["mcpServers"]["rabby"]["url"].as_str(),
            Some("http://127.0.0.1:8787/mcp")
        );
        assert_eq!(
            value["mcpServers"]["rabby"]["headers"]["Authorization"].as_str(),
            Some("Bearer token123")
        );
        // stdio preset launches the CLI child process in explicit --json mode
        // and needs no token/url.
        let stdio = mcp_stdio_config_json();
        let value: serde_json::Value = serde_json::from_str(&stdio).unwrap();
        assert_eq!(
            value["mcpServers"]["rabby"]["command"].as_str(),
            Some("rabby")
        );
        assert_eq!(
            value["mcpServers"]["rabby"]["args"],
            serde_json::json!(["mcp", "--json"])
        );
        assert!(value["mcpServers"]["rabby"].get("url").is_none());
        assert!(value["mcpServers"]["rabby"].get("headers").is_none());
    }

    #[test]
    fn mcp_form_round_trips_and_validates() {
        let data = parse_mcp_settings(
            "mcp_server:\n  transports: [streamable-http]\n  http:\n    auth:\n      token_secret: secret://mcp/server/token\n",
        );
        let form = McpForm::from_data(&data);
        let parsed = parse_mcp_form(&form).expect("valid form");
        assert_eq!(parsed, data);
        assert_eq!(form.tool_groups.len(), MCP_TOOL_GROUPS.len());
        assert!(form.tool_groups.iter().all(|on| *on));

        // Missing token for HTTP transport.
        let mut bad = McpForm::default();
        bad.stdio = false;
        bad.streamable_http = true;
        let issues = parse_mcp_form(&bad).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "http_token_required"), "{issues:?}");

        // Weak plaintext token is still rejected; generated high-entropy token works.
        let mut weak = McpForm::default();
        weak.streamable_http = true;
        weak.token_secret = "hunter2".into();
        let issues = parse_mcp_form(&weak).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "invalid_secret_ref"), "{issues:?}");
        assert!(
            issues.iter().all(|i| !i.detail.contains("hunter2")),
            "plaintext token must never be echoed in validation errors: {issues:?}"
        );
        let mut generated = McpForm::default();
        generated.streamable_http = true;
        generated.token_secret =
            "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2".into();
        assert!(parse_mcp_form(&generated).is_ok());

        // No transport selected.
        let mut none = McpForm::default();
        none.stdio = false;
        let issues = parse_mcp_form(&none).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "transport_required"), "{issues:?}");

        // Limits range + invalid bind + invalid access lists.
        let mut invalid = McpForm::default();
        invalid.bind = "not-an-addr".into();
        invalid.max_body_bytes = "10".into();
        invalid.max_concurrent_requests = "0".into();
        invalid.request_timeout_ms = "500".into();
        invalid.rate_limit_per_minute = "60001".into();
        invalid.access_allow = "999.1.1.1/99".into();
        invalid.allowed_hosts = "http://bad host".into();
        invalid.allowed_origins = "ftp://example.com".into();
        let issues = parse_mcp_form(&invalid).unwrap_err();
        for code in [
            "invalid_bind",
            "out_of_range",
            "invalid_access_rule",
        ] {
            assert!(issues.iter().any(|i| i.code == code), "missing {code}: {issues:?}");
        }
        // Non-numeric limits surface a clear invalid_number issue.
        let mut non_number = McpForm::default();
        non_number.max_body_bytes = "two".into();
        let issues = parse_mcp_form(&non_number).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "invalid_number"), "{issues:?}");

        // auto_start requires enabled + streamable-http + valid token.
        let mut auto = McpForm::default();
        auto.auto_start = true;
        let issues = parse_mcp_form(&auto).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "auto_start_requires_transport"), "{issues:?}");
        assert!(issues.iter().any(|i| i.code == "auto_start_requires_token"), "{issues:?}");

        // Non-loopback bind requires explicit opt-in and token.
        let mut public = McpForm::default();
        public.bind = "0.0.0.0:8787".into();
        let issues = parse_mcp_form(&public).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "non_loopback"), "{issues:?}");
        public.allow_non_loopback = true;
        public.streamable_http = true;
        public.token_secret = "secret://mcp/server/token".into();
        assert!(parse_mcp_form(&public).is_ok());

        // Tool groups: disabling a group denies exactly that group's tools.
        let mut grouped = McpForm::default();
        grouped.tool_groups[1] = false; // input / command group
        let parsed = parse_mcp_form(&grouped).expect("valid form");
        assert!(!parsed.permissions.default_deny);
        assert!(parsed.permissions.tools_allow.is_empty());
        assert_eq!(parsed.permissions.tools_deny, vec!["session_input", "command_run"]);
        let round_trip = McpForm::from_data(&parsed);
        assert_eq!(round_trip.tool_groups, grouped.tool_groups);
        assert_eq!(MCP_TOOL_GROUPS.len(), 4);
        let all_tools: Vec<&str> = MCP_TOOL_GROUPS
            .iter()
            .flat_map(|g| g.tools.iter().copied())
            .collect();
        assert_eq!(all_tools.len(), 16);
    }

    #[test]
    fn patch_mcp_settings_preserves_comments_and_round_trips() {
        let base = r#"# global doc
schema_version: 1
id: global
kind: global
app:
  theme: graphite-dark # keep theme
# mcp comment
mcp_server:
  enabled: false # keep enabled comment
  transports: [stdio]
  http:
    bind: 127.0.0.1:8787
# trailing comment
logging:
  level: info
"#;
        let data = McpSettingsData {
            enabled: true,
            stdio: true,
            streamable_http: true,
            auto_start: false,
            bind: "127.0.0.1:8788".into(),
            allow_non_loopback: false,
            token_secret: Some("secret://mcp/server/token".into()),
            access: McpAccessData {
                allow: vec!["127.0.0.1/32".into(), "10.0.0.0/8".into()],
                deny: vec!["192.168.1.5/32".into()],
                allowed_hosts: vec!["localhost".into()],
                allowed_origins: vec!["http://localhost:3000".into()],
                trusted_proxies: vec![],
            },
            limits: McpLimitsData {
                max_body_bytes: 4096,
                max_concurrent_requests: 8,
                request_timeout_ms: 5000,
                rate_limit_per_minute: 60,
            },
            permissions: McpPermissionsData {
                default_deny: true,
                tools_allow: vec!["session_open".into()],
                tools_deny: vec!["profile_save".into()],
            },
            session_groups: std::collections::BTreeMap::from([("prod".to_string(), false)]),
            session_profiles: std::collections::BTreeMap::from([("prod-ssh".to_string(), true)]),
            allow_temporary_sessions: true,
        };
        let patched = patch_mcp_settings(base, &data);
        for comment in [
            "# global doc",
            "# keep theme",
            "# mcp comment",
            "# keep enabled comment",
            "# trailing comment",
        ] {
            assert!(patched.contains(comment), "missing {comment}:\n{patched}");
        }
        assert!(patched.contains("enabled: true # keep enabled comment"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["mcp_server"]["transports"][0].as_str(), Some("stdio"));
        assert_eq!(parsed["mcp_server"]["transports"][1].as_str(), Some("streamable-http"));
        assert_eq!(parsed["mcp_server"]["http"]["bind"].as_str(), Some("127.0.0.1:8788"));
        assert_eq!(
            parsed["mcp_server"]["http"]["auth"]["token_secret"].as_str(),
            Some("secret://mcp/server/token")
        );
        assert_eq!(parsed["mcp_server"]["http"]["access"]["allow"][1].as_str(), Some("10.0.0.0/8"));
        assert_eq!(parsed["mcp_server"]["http"]["limits"]["max_body_bytes"].as_u64(), Some(4096));
        assert_eq!(parsed["mcp_server"]["permissions"]["default"].as_str(), Some("deny"));
        assert_eq!(parsed["mcp_server"]["permissions"]["tools"]["allow"][0].as_str(), Some("session_open"));
        // Unrelated sections untouched.
        assert_eq!(parsed["app"]["theme"].as_str(), Some("graphite-dark"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        assert!(patched.contains("theme: graphite-dark # keep theme"));
        // Parsed back into the same data.
        assert_eq!(parse_mcp_settings(&patched), data);

        // Clearing token_secret writes null (never a plaintext value).
        let mut cleared = data.clone();
        cleared.token_secret = None;
        cleared.streamable_http = false;
        cleared.auto_start = false;
        let patched = patch_mcp_settings(&patched, &cleared);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert!(parsed["mcp_server"]["http"]["auth"]["token_secret"].is_null());
        assert_eq!(parse_mcp_settings(&patched).token_secret, None);
    }

    #[test]
    fn patch_mcp_settings_creates_section_when_absent() {
        let base = "schema_version: 1\nid: global\nkind: global\n# mcp example\n# mcp_server:\n#   enabled: true\n";
        let data = McpSettingsData::default();
        let patched = patch_mcp_settings(base, &data);
        assert!(patched.contains("# mcp example"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["mcp_server"]["enabled"].as_bool(), Some(true));
        assert_eq!(parsed["mcp_server"]["transports"][0].as_str(), Some("stdio"));
        assert_eq!(parsed["mcp_server"]["http"]["bind"].as_str(), Some(DEFAULT_MCP_BIND));
        assert_eq!(parse_mcp_settings(&patched), data);
    }

    #[test]
    fn mcp_partial_patches_keep_comments_and_other_fields() {
        let base = r#"# global doc
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true # keep enabled
  transports: [stdio]
  http:
    auto_start: false
    bind: 127.0.0.1:8787 # keep bind
    allow_non_loopback: false
    auth:
      token_secret: null
    access:
      allow: []
      deny: []
      allowed_hosts: []
      allowed_origins: []
      trusted_proxies: []
    limits:
      max_body_bytes: 2097152
      max_concurrent_requests: 32
      request_timeout_ms: 120000
      rate_limit_per_minute: 0
  permissions:
    default: allow
    tools:
      allow: []
      deny: []
  session_access:
    groups: {}
    profiles: {}
    allow_temporary: false
logging:
  level: info
"#;
        // Immediate single-field patches preserve comments + unrelated fields.
        let out = patch_mcp_enabled(base, false);
        assert!(out.contains("# keep enabled"));
        assert!(!parse_mcp_settings(&out).enabled);
        let out = patch_mcp_transports(&out, true, true);
        assert!(out.contains("# keep bind"));
        let d = parse_mcp_settings(&out);
        assert!(d.stdio && d.streamable_http);
        let out = patch_mcp_auto_start(&out, true);
        assert!(parse_mcp_settings(&out).auto_start);
        let out = patch_mcp_access_list(
            &out,
            "access.allow",
            &["127.0.0.1/32".into(), "10.0.0.0/8".into()],
        );
        assert_eq!(
            parse_mcp_settings(&out).access.allow,
            vec!["127.0.0.1/32", "10.0.0.0/8"]
        );
        let out = patch_mcp_limit(&out, "limits.max_body_bytes", 4096);
        assert_eq!(parse_mcp_settings(&out).limits.max_body_bytes, 4096);
        let out = patch_mcp_tool_groups(&out, &[true, false, true, true]);
        assert_eq!(
            parse_mcp_settings(&out).permissions.tools_deny,
            vec!["session_input", "command_run"]
        );
        let out = patch_mcp_allow_temporary_sessions(&out, true);
        assert!(parse_mcp_settings(&out).allow_temporary_sessions);
        let mut groups = std::collections::BTreeMap::new();
        groups.insert("g1".to_string(), false);
        let out = patch_mcp_session_groups(&out, &groups);
        assert_eq!(parse_mcp_settings(&out).session_groups.get("g1"), Some(&false));
        let mut profiles = std::collections::BTreeMap::new();
        profiles.insert("p1".to_string(), true);
        let out = patch_mcp_session_profiles(&out, &profiles);
        assert_eq!(parse_mcp_settings(&out).session_profiles.get("p1"), Some(&true));
        // Single-field listen/auth patches keep comments and sibling fields.
        let out = patch_mcp_bind(&out, "0.0.0.0:9000");
        assert!(out.contains("# keep bind"));
        assert_eq!(parse_mcp_settings(&out).bind, "0.0.0.0:9000");
        let out = patch_mcp_allow_non_loopback(&out, true);
        assert!(parse_mcp_settings(&out).allow_non_loopback);
        let out = patch_mcp_token_secret(&out, Some("secret://mcp/server/token"));
        let d = parse_mcp_settings(&out);
        assert_eq!(d.token_secret.as_deref(), Some("secret://mcp/server/token"));
        let parsed: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        assert!(out.contains("# global doc"));
        // Service toggle linkage patches enabled/transports/auto_start/token.
        let enabled = patch_mcp_service_toggle(&out, true, Some("secret://mcp/enabled/token"));
        let d = parse_mcp_settings(&enabled);
        assert!(d.enabled && d.stdio && d.streamable_http && d.auto_start);
        assert_eq!(d.token_secret.as_deref(), Some("secret://mcp/enabled/token"));
        assert!(enabled.contains("# keep enabled"));
        let disabled = patch_mcp_service_toggle(&enabled, false, None);
        let d = parse_mcp_settings(&disabled);
        assert!(!d.enabled && !d.auto_start);
        assert!(d.stdio && d.streamable_http, "transports stay configured when disabling");
        assert_eq!(d.token_secret.as_deref(), Some("secret://mcp/enabled/token"));
        // Unknown field names leave the document unchanged.
        assert_eq!(patch_mcp_access_list(&out, "access.unknown", &[]), out);
        assert_eq!(patch_mcp_limit(&out, "limits.unknown", 1), out);
    }

    #[test]
    fn mcp_immediate_listen_auth_validation_rejects_invalid_without_echo() {
        let base = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [stdio, streamable-http]\n  http:\n    auto_start: true\n    bind: 127.0.0.1:8787\n    auth:\n      token_secret: secret://mcp/server/token\n";
        let (_data, issues) = mcp_field_candidate(base, |f| f.bind = "not-an-addr".into());
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "bind" && issue.code == "invalid_bind"),
            "{issues:?}"
        );
        let (_data, issues) = mcp_field_candidate(base, |f| {
            f.bind = "0.0.0.0:8787".into();
            f.allow_non_loopback = false;
        });
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "bind" && issue.code == "non_loopback"),
            "{issues:?}"
        );
        // Weak plaintext tokens are rejected and never echoed in the detail.
        let (_data, issues) = mcp_field_candidate(base, |f| f.token_secret = "hunter2".into());
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "token_secret" && issue.code == "invalid_secret_ref"),
            "{issues:?}"
        );
        assert!(
            issues.iter().all(|issue| !issue.detail.contains("hunter2")),
            "token validation must never echo plaintext: {issues:?}"
        );
    }

    #[test]
    fn mcp_service_toggle_candidate_linkage_and_single_field_validation() {
        let base = "schema_version: 1\nid: global\nkind: global\n# keep\ntransports: [stdio]\nmcp_server:\n  enabled: false\n  transports: [stdio]\n  http:\n    auto_start: false\n    bind: 127.0.0.1:8787\n";
        let token = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
        let mut form = McpForm::from_data(&parse_mcp_settings(base));
        // Enabling with a missing/invalid token generates and persists one.
        form.token_secret = String::new();
        let (candidate, generated, parsed) =
            mcp_service_toggle_candidate(base, &form, true, token);
        let data = parsed.expect("enable candidate valid");
        assert_eq!(generated.as_deref(), Some(token));
        assert_eq!(candidate.token_secret, token);
        assert!(data.enabled && data.stdio && data.streamable_http && data.auto_start);
        assert!(candidate.stdio, "stdio transport is preserved when enabling");
        // An existing valid token is reused without regeneration.
        form.token_secret = token.to_string();
        let (_, generated, parsed) = mcp_service_toggle_candidate(base, &form, true, "other");
        assert!(generated.is_none());
        assert!(parsed.is_ok());
        // A weak pasted token is replaced by the fresh token (never echoed).
        form.token_secret = "hunter2".into();
        let (_, generated, parsed) = mcp_service_toggle_candidate(base, &form, true, token);
        assert_eq!(generated.as_deref(), Some(token));
        assert!(parsed.is_ok());
        assert!(parsed.unwrap().token_secret.as_deref() == Some(token));
        // Disabling only clears enabled/auto_start and validates cleanly.
        let (candidate, generated, parsed) =
            mcp_service_toggle_candidate(base, &form, false, token);
        assert!(generated.is_none());
        let data = parsed.expect("disable candidate valid");
        assert!(!data.enabled && !data.auto_start);
        assert!(!candidate.enabled && !candidate.auto_start);
        assert!(candidate.stdio);
        let patched = patch_mcp_service_toggle(base, true, generated.as_deref().or(Some(token)));
        let patched = patch_mcp_service_toggle(&patched, false, None);
        assert!(patched.contains("# keep"));
        let d = parse_mcp_settings(&patched);
        assert!(!d.enabled && !d.auto_start && d.stdio && d.streamable_http);
        // Enabling with an invalid persisted non-loopback bind fails validation
        // locally (callers keep the old document untouched).
        let bad_bind = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n  transports: [stdio]\n  http:\n    bind: 0.0.0.0:8787\n";
        let (_, _, parsed) =
            mcp_service_toggle_candidate(bad_bind, &McpForm::default(), true, token);
        let issues = parsed.unwrap_err();
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "bind" && issue.code == "non_loopback"),
            "{issues:?}"
        );

        // Single-field bind candidate rejects non-loopback without opt-in/token,
        // ignoring unrelated invalid access drafts.
        let mut draft = form.clone();
        draft.access_allow = "bad-rule".into();
        draft.bind = "0.0.0.0:8787".into();
        draft.allow_non_loopback = false;
        let (data, issues) = mcp_field_candidate(base, |f| f.bind = draft.bind.clone());
        assert!(issues.iter().any(|i| i.code == "non_loopback"), "{issues:?}");
        assert!(!issues.iter().any(|i| i.field == "access.allow"), "{issues:?}");
        assert_eq!(data.bind, "0.0.0.0:8787");
        let (data, issues) = mcp_field_candidate(base, |f| {
            f.bind = "0.0.0.0:8787".into();
            f.allow_non_loopback = true;
            f.token_secret = token.into();
        });
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(data.bind, "0.0.0.0:8787");
        // Single-field candidate reports the edited field's issue while still
        // returning parsed data for the valid fields.
        let (data, issues) = mcp_field_candidate(base, |f| {
            f.max_concurrent_requests = "0".into();
            f.access_allow = "127.0.0.1/32".into();
        });
        assert!(issues
            .iter()
            .any(|i| i.field == "limits.max_concurrent_requests"));
        assert_eq!(data.limits.max_concurrent_requests, 0);
        assert_eq!(data.access.allow, vec!["127.0.0.1/32"]);
    }

    #[test]
    fn mcp_issue_tab_and_pointer_mapping_covers_every_field() {
        for (field, tab) in [
            ("enabled", "basic"),
            ("transports", "basic"),
            ("auto_start", "basic"),
            ("bind", "basic"),
            ("allow_non_loopback", "basic"),
            ("token_secret", "basic"),
            ("access.allow", "access"),
            ("access.deny", "access"),
            ("access.allowed_hosts", "access"),
            ("access.allowed_origins", "access"),
            ("access.trusted_proxies", "access"),
            ("limits.max_body_bytes", "access"),
            ("limits.max_concurrent_requests", "access"),
            ("limits.request_timeout_ms", "access"),
            ("limits.rate_limit_per_minute", "access"),
            ("permissions.default", "access"),
            ("permissions.tools_allow", "access"),
            ("permissions.tools_deny", "access"),
            ("session_access.groups", "sessions"),
            ("session_access.profiles", "sessions"),
            ("session_access.allow_temporary", "sessions"),
        ] {
            assert_eq!(mcp_tab_for_issue_field(field), tab, "tab for {field}");
        }
        assert_eq!(mcp_tab_for_issue_field("unknown"), "basic");

        for (pointer, field) in [
            ("/mcp_server/enabled", "enabled"),
            ("/mcp_server/transports", "transports"),
            ("/mcp_server/transports/0", "transports"),
            ("/mcp_server/http/auto_start", "auto_start"),
            ("/mcp_server/http/bind", "bind"),
            ("/mcp_server/http/allow_non_loopback", "bind"),
            ("/mcp_server/http/auth/token_secret", "token_secret"),
            ("/mcp_server/http/access/allow/0", "access.allow"),
            ("/mcp_server/http/access/deny/0", "access.deny"),
            ("/mcp_server/http/access/allowed_hosts/0", "access.allowed_hosts"),
            ("/mcp_server/http/access/allowed_origins/1", "access.allowed_origins"),
            ("/mcp_server/http/access/trusted_proxies/2", "access.trusted_proxies"),
            ("/mcp_server/http/limits/max_body_bytes", "limits.max_body_bytes"),
            (
                "/mcp_server/http/limits/max_concurrent_requests",
                "limits.max_concurrent_requests",
            ),
            (
                "/mcp_server/http/limits/request_timeout_ms",
                "limits.request_timeout_ms",
            ),
            (
                "/mcp_server/http/limits/rate_limit_per_minute",
                "limits.rate_limit_per_minute",
            ),
            ("/mcp_server/permissions/default", "permissions.default"),
            ("/mcp_server/permissions/tools/allow/0", "permissions.tools_allow"),
            ("/mcp_server/permissions/tools/deny/0", "permissions.tools_deny"),
            ("/mcp_server/session_access/groups", "session_access.groups"),
            ("/mcp_server/session_access/profiles", "session_access.profiles"),
            ("/mcp_server/session_access/allow_temporary", "session_access.allow_temporary"),
        ] {
            assert_eq!(mcp_issue_field_for_pointer(pointer), Some(field), "field for {pointer}");
        }
        assert_eq!(mcp_issue_field_for_pointer("/app/locale"), None);
        assert_eq!(mcp_issue_field_for_pointer("/mcp_server/unknown"), None);
    }

    #[test]
    fn mcp_binding_defaults_close_builtin_and_ssh_virtual_groups() {
        let mut form = McpForm::default();
        // User groups keep the existing default-allowed behaviour.
        assert!(mcp_binding_group_allowed(&form, "prod"));
        assert!(mcp_binding_profile_allowed(&form, Some("prod"), "prod-ssh"));
        // Built-in / SSH-import virtual groups default closed.
        for group in [
            rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN,
            rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG,
        ] {
            assert!(!mcp_binding_group_default(group));
            assert!(!mcp_binding_group_allowed(&form, group));
            assert!(!mcp_binding_profile_allowed(&form, Some(group), "profile-x"));
        }
        // Global allow_temporary_sessions does not auto-allow virtual groups.
        form.allow_temporary_sessions = true;
        assert!(!mcp_binding_profile_allowed(
            &form,
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN),
            "windows-pwsh"
        ));
        // Ungrouped user profiles still follow allow_temporary_sessions.
        assert!(mcp_binding_profile_allowed(&form, None, "user-ungrouped"));
        // Manual opt-in via profile or group override works and patches
        // preserve comments/unrelated sections.
        form.session_profiles
            .insert("windows-pwsh".to_string(), true);
        assert!(mcp_binding_profile_allowed(
            &form,
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN),
            "windows-pwsh"
        ));
        form.session_groups
            .insert(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG.to_string(), true);
        assert!(mcp_binding_profile_allowed(
            &form,
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG),
            "auto-ssh-dev"
        ));
        assert!(!mcp_binding_profile_allowed(
            &form,
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN),
            "git-bash"
        ));
        form.session_groups
            .insert(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN.to_string(), true);
        assert!(mcp_binding_profile_allowed(
            &form,
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN),
            "git-bash"
        ));
        let base = "# keep\nschema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n";
        let patched = patch_mcp_session_groups(base, &form.session_groups);
        let patched = patch_mcp_session_profiles(&patched, &form.session_profiles);
        assert!(patched.contains("# keep"));
        let parsed = parse_mcp_settings(&patched);
        assert_eq!(
            parsed
                .session_groups
                .get(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG),
            Some(&true)
        );
        assert_eq!(parsed.session_profiles.get("windows-pwsh"), Some(&true));
        // Merely rendering/opening the form never writes default entries.
        let untouched = McpForm::default();
        assert!(untouched.session_groups.is_empty());
        assert!(untouched.session_profiles.is_empty());
    }

