use super::super::*;
use serde_yaml::Value;

    #[test]
    fn logging_form_parse_patch_preserves_comments_and_groups() {
        let base = "# keep global comment\nlogging:\n  # keep level comment\n  level: debug\n  highlights_enabled: true\n  highlights:\n    - id: errors\n      pattern: '(?i)error'\n      match_mode: regex\n  app:\n    # keep app comment\n    enabled: true\n";
        let mut form = parse_logging_form(base);
        assert_eq!(form.level, "debug");
        assert!(form.highlights_enabled);
        assert!(form.app_enabled);
        form.level = "warn".into();
        form.sessions_enabled = true;
        form.sessions_max_size_mb = "64".into();
        let patched = patch_logging_form(base, &form);
        assert!(patched.contains("# keep global comment"), "{patched}");
        assert!(patched.contains("# keep app comment"), "{patched}");
        assert!(patched.contains("level: warn"), "{patched}");
        assert!(patched.contains("max_size_mb: 64"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["logging"]["level"].as_str(), Some("warn"));
        assert_eq!(parsed["logging"]["sessions"]["enabled"].as_bool(), Some(true));
        assert_eq!(
            parsed["logging"]["sessions"]["rotation"]["max_size_mb"].as_u64(),
            Some(64)
        );
        assert_eq!(parsed["logging"]["highlights"][0]["id"].as_str(), Some("errors"));
        assert!(validate_logging_form(&form).is_empty());
        form.sessions_max_size_mb = "0".into();
        assert!(!validate_logging_form(&form).is_empty());
    }

    #[test]
    fn logging_form_round_trips_highlight_default_group_without_losing_comments() {
        let base = "# keep global comment\nlogging:\n  # keep logging comment\n  highlights_enabled: true\n  highlight_default_group: prod\n  highlights: []\n";
        let mut form = parse_logging_form(base);
        assert_eq!(form.highlight_default_group, "prod");
        form.highlight_default_group = "ops".into();
        let patched = patch_logging_form(base, &form);
        assert!(patched.contains("# keep global comment"), "{patched}");
        assert!(patched.contains("# keep logging comment"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["logging"]["highlight_default_group"].as_str(), Some("ops"));
        let reparsed = parse_logging_form(&patched);
        assert_eq!(reparsed.highlight_default_group, "ops");
    }

    #[test]
    fn logging_dir_target_uses_configured_or_default_sessions_dir() {
        let default_target = logging_dir_target("");
        assert!(default_target.ends_with("sessions"), "{default_target:?}");
        assert_eq!(
            logging_dir_target("   "),
            default_target,
            "blank config falls back to default sessions dir"
        );
        let tmp = tempfile::tempdir().unwrap();
        let abs = tmp.path().join("custom-logs");
        assert_eq!(
            logging_dir_target(&abs.to_string_lossy()),
            abs,
            "absolute configured dir is used as-is"
        );
        let relative = logging_dir_target("logs/custom");
        assert!(relative.is_absolute(), "{relative:?}");
        assert!(relative.ends_with("logs/custom"), "{relative:?}");
    }

    #[test]
    fn logging_form_round_trips_highlight_default_name_and_strip_ansi_and_rejects_environment() {
        let base = "# keep global comment\nlogging:\n  highlight_default_name: 常用规则\n  sessions:\n    # keep sessions comment\n    format: text\n    strip_ansi: false\n";
        let mut form = parse_logging_form(base);
        assert_eq!(form.highlight_default_name, "常用规则");
        assert!(!form.sessions_strip_ansi);
        assert!(validate_logging_form(&form).is_empty());
        form.highlight_default_name = "Ops".into();
        form.sessions_strip_ansi = true;
        let patched = patch_logging_form(base, &form);
        assert!(patched.contains("# keep global comment"), "{patched}");
        assert!(patched.contains("# keep sessions comment"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["logging"]["highlight_default_name"].as_str(), Some("Ops"));
        assert_eq!(parsed["logging"]["sessions"]["strip_ansi"].as_bool(), Some(true));
        assert!(parsed["logging"].get("environment").is_none());
        let reparsed = parse_logging_form(&patched);
        assert_eq!(reparsed.highlight_default_name, "Ops");
        assert!(reparsed.sessions_strip_ansi);

        form.highlight_default_name = "   ".into();
        assert!(!validate_logging_form(&form).is_empty());
        form.highlight_default_name = "x".repeat(rabby_logging::MAX_HIGHLIGHT_DEFAULT_NAME_LEN + 1);
        assert!(!validate_logging_form(&form).is_empty());
    }

    #[test]
    fn patch_yaml_block_replaces_nested_section() {
        let base = "logging:\n  # keep\n  highlights:\n    - id: old\n      pattern: OLD\n  timezone: utc\n";
        let groups = std::collections::BTreeMap::from([(
            "prod".to_string(),
            rabby_logging::HighlightGroupConfig {
                name: "Prod".into(),
                enabled: true,
                sessions: vec!["prod-ssh".into()],
                groups: vec!["prod-group".into()],
                rules: vec![rabby_logging::HighlightRule {
                    id: "err".into(),
                    name: None,
                    enabled: true,
                    match_mode: rabby_logging::HighlightMatchMode::Literal,
                    case_sensitive: false,
                    whole_word: false,
                    pattern: "ERROR".into(),
                    scope: rabby_logging::HighlightScope::Both,
                    style: rabby_logging::HighlightStyle::default(),
                    priority: 0,
                    action: rabby_logging::HighlightAction::Highlight,
                }],
            },
        )]);
        let out = patch_yaml_path(
            base,
            &["logging", "highlight_groups"],
            PatchValue::Yaml(render_highlight_groups_yaml(&groups)),
        );
        assert!(out.contains("# keep"), "{out}");
        assert!(out.contains("timezone: utc"), "{out}");
        let parsed: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(
            parsed["logging"]["highlight_groups"]["prod"]["rules"][0]["match_mode"].as_str(),
            Some("literal")
        );
        let out2 = patch_yaml_path(
            &out,
            &["logging", "highlight_groups"],
            PatchValue::Yaml("{}".into()),
        );
        let parsed2: Value = serde_yaml::from_str(&out2).unwrap();
        assert!(parsed2["logging"]["highlight_groups"].as_mapping().unwrap().is_empty());
    }

    #[test]
    fn logging_form_feature_master_switch_defaults_true_and_preserves_comments() {
        // Missing `feature_enabled` defaults to true (existing documents).
        let base = "# keep global comment\nlogging:\n  sessions:\n    # keep sessions comment\n    enabled: true\n    format: text\n";
        let form = parse_logging_form(base);
        assert!(form.sessions_feature_enabled);
        assert!(form.sessions_enabled);

        let mut form = form;
        form.sessions_feature_enabled = false;
        let patched = patch_logging_form(base, &form);
        assert!(patched.contains("# keep global comment"), "{patched}");
        assert!(patched.contains("# keep sessions comment"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(
            parsed["logging"]["sessions"]["feature_enabled"].as_bool(),
            Some(false)
        );
        // Disabling the feature switch keeps the existing session sub-config.
        assert_eq!(parsed["logging"]["sessions"]["enabled"].as_bool(), Some(true));
        assert_eq!(parsed["logging"]["sessions"]["format"].as_str(), Some("text"));

        // Re-parse reflects the persisted switch; re-enabling restores true.
        let reparsed = parse_logging_form(&patched);
        assert!(!reparsed.sessions_feature_enabled);
        let mut reparsed = reparsed;
        reparsed.sessions_feature_enabled = true;
        let repatched = patch_logging_form(&patched, &reparsed);
        let parsed: Value = serde_yaml::from_str(&repatched).unwrap();
        assert_eq!(
            parsed["logging"]["sessions"]["feature_enabled"].as_bool(),
            Some(true)
        );
        assert_eq!(parsed["logging"]["sessions"]["enabled"].as_bool(), Some(true));
    }

    #[test]
    fn logging_form_round_trips_session_group_and_profile_defaults() {
        let base = "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: false\n    group_defaults:\n      prod: true\n      dev: false\n    profile_defaults:\n      prod-db: false\n";
        let mut form = parse_logging_form(base);
        assert_eq!(form.sessions_group_defaults.get("prod"), Some(&true));
        assert_eq!(form.sessions_profile_defaults.get("prod-db"), Some(&false));
        form.sessions_group_defaults.insert("dev".into(), true);
        form.sessions_profile_defaults.remove("prod-db");
        let patched = patch_logging_form(base, &form);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(
            parsed["logging"]["sessions"]["group_defaults"]["prod"].as_bool(),
            Some(true)
        );
        assert_eq!(
            parsed["logging"]["sessions"]["group_defaults"]["dev"].as_bool(),
            Some(true)
        );
        assert!(parsed["logging"]["sessions"]["profile_defaults"]
            .as_mapping()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn logging_binding_defaults_keep_builtin_and_ssh_groups_closed() {
        let mut form = LoggingForm::default();
        form.sessions_enabled = true;
        // User groups keep inheriting logging.sessions.enabled.
        assert!(logging_binding_group_default(&form, "prod"));
        assert!(logging_binding_profile_default(&form, Some("prod"), "prod-ssh"));
        // Built-in / SSH-import virtual groups stay off until manually toggled.
        for group in [
            rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN,
            rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG,
        ] {
            assert!(!logging_binding_group_default(&form, group));
            assert!(!logging_binding_profile_default(&form, Some(group), "profile-x"));
            form.sessions_group_defaults.insert(group.to_string(), true);
            assert!(logging_binding_profile_default(&form, Some(group), "profile-x"));
        }
        // Explicit per-profile toggle overrides group/global defaults.
        form.sessions_profile_defaults
            .insert("auto-ssh-dev".to_string(), true);
        assert!(logging_binding_profile_default(
            &form,
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG),
            "auto-ssh-dev"
        ));
        form.sessions_group_defaults
            .insert(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG.to_string(), false);
        form.sessions_profile_defaults
            .insert("auto-ssh-dev".to_string(), false);
        assert!(!logging_binding_profile_default(
            &form,
            Some(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG),
            "auto-ssh-dev"
        ));
        // Building/patching forms never writes a default binding on its own.
        let base = "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: true\n";
        let parsed = parse_logging_form(base);
        assert!(parsed.sessions_group_defaults.is_empty());
        assert!(parsed.sessions_profile_defaults.is_empty());
        let patched = patch_logging_form(base, &parsed);
        let value: Value = serde_yaml::from_str(&patched).unwrap();
        assert!(value["logging"]["sessions"]["group_defaults"].as_mapping().unwrap().is_empty());
        assert!(value["logging"]["sessions"]["profile_defaults"].as_mapping().unwrap().is_empty());
    }

    #[test]
    fn unique_id_from_name_slugs_and_deduplicates() {
        let existing = std::collections::HashSet::from([
            "view-logs".to_string(),
            "view-logs-2".to_string(),
        ]);
        assert_eq!(
            unique_id_from_name("View Logs", "cmd", |id| existing.contains(id)),
            "view-logs-3"
        );
        assert_eq!(
            unique_id_from_name("  Deploy_Prod! ", "cmd", |id| existing.contains(id)),
            "deploy-prod"
        );
        // Non-ASCII names fall back to the prefix and still deduplicate.
        assert_eq!(
            unique_id_from_name("查看日志", "hl-group", |_| false),
            "hl-group"
        );
        assert_eq!(
            unique_id_from_name("查看日志", "hl-group", |id| id == "hl-group"),
            "hl-group-2"
        );
    }

    #[test]
    fn logging_form_round_trips_templates_scope_and_rotation_limits() {
        let base = "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: false\n    filename_template: \"{profile}-{session}\"\n    timestamp_template: \"{rfc3339}\"\n    scope: output\n    skip_empty_lines: false\n    group_dirs: false\n    rotation:\n      max_duration_hours: 0\n      max_lines: 0\n";
        let mut form = parse_logging_form(base);
        assert_eq!(form.sessions_filename_template, "{profile}-{session}");
        assert_eq!(form.sessions_timestamp_template, "{rfc3339}");
        assert_eq!(form.sessions_scope, "output");
        assert_eq!(form.sessions_max_duration_hours, "0");
        assert_eq!(form.sessions_max_lines, "0");
        assert!(validate_logging_form(&form).is_empty());

        form.sessions_filename_template = "log-{group}-{session}-{date}".into();
        form.sessions_timestamp_template = "{date} {time} {offset}".into();
        form.sessions_scope = "both".into();
        form.sessions_skip_empty_lines = true;
        form.sessions_group_dirs = true;
        form.sessions_max_duration_hours = "12".into();
        form.sessions_max_lines = "500".into();
        let patched = patch_logging_form(base, &form);
        assert!(validate_logging_form(&form).is_empty());
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(
            parsed["logging"]["sessions"]["filename_template"].as_str(),
            Some("log-{group}-{session}-{date}")
        );
        assert_eq!(
            parsed["logging"]["sessions"]["timestamp_template"].as_str(),
            Some("{date} {time} {offset}")
        );
        assert_eq!(parsed["logging"]["sessions"]["scope"].as_str(), Some("both"));
        assert_eq!(
            parsed["logging"]["sessions"]["skip_empty_lines"].as_bool(),
            Some(true)
        );
        assert_eq!(
            parsed["logging"]["sessions"]["group_dirs"].as_bool(),
            Some(true)
        );
        assert_eq!(
            parsed["logging"]["sessions"]["rotation"]["max_duration_hours"].as_u64(),
            Some(12)
        );
        assert_eq!(
            parsed["logging"]["sessions"]["rotation"]["max_lines"].as_u64(),
            Some(500)
        );
        // Scope both mirrors `logging.terminal_input: true`.
        assert_eq!(
            parsed["logging"]["terminal_input"].as_bool(),
            Some(true)
        );

        let reparsed = parse_logging_form(&patched);
        assert_eq!(reparsed.sessions_scope, "both");
        assert_eq!(reparsed.sessions_max_duration_hours, "12");
        assert_eq!(reparsed.sessions_max_lines, "500");

        // Invalid templates/scopes/numbers produce field errors.
        let mut bad = reparsed.clone();
        bad.sessions_filename_template = "{unknown}".into();
        bad.sessions_timestamp_template = "{nope}".into();
        bad.sessions_scope = "everything".into();
        bad.sessions_max_lines = "nope".into();
        let errs = validate_logging_form(&bad);
        for field in [
            "sessions_filename_template",
            "sessions_timestamp_template",
            "sessions_scope",
            "sessions_max_lines",
        ] {
            assert!(
                errs.iter().any(|(f, _)| *f == field),
                "missing error for {field}: {errs:?}"
            );
        }
    }

