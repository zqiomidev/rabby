    use super::*;

    const GLOBAL: &str = r#"schema_version: 1
id: global
kind: global
# keep this comment
app:
  locale: zh-CN
  theme: graphite-dark
  font:
    ui: Inter
    mono: Cascadia Code
    cjk_fallback:
      - Microsoft YaHei
    ui_size: 14
    mono_size: 15
    line_height: 1.4
    ligatures: true
workspace:
  restore_layout: true
  bottom_bar_height: 96
keymap:
  preset: default
  bindings:
    - action: profile.open
      keys: Ctrl+Shift+O
    - action: terminal.copy
      keys: Alt+C
  disabled_bindings:
    - action: surface.switch_1
      keys: Alt+1
"#;

    #[test]
    fn parses_global_settings_with_defaults() {
        let s = parse_global_settings(GLOBAL);
        assert_eq!(s.theme.as_deref(), Some("graphite-dark"));
        assert_eq!(s.ui_font, "Inter");
        assert_eq!(s.mono_font, "Cascadia Code");
        assert_eq!(s.cjk_fallback, vec!["Microsoft YaHei".to_string()]);
        assert_eq!(s.ui_size, 14.0);
        assert_eq!(s.mono_size, 15.0);
        assert!((s.line_height - 1.4).abs() < 1e-6);
        assert!(s.ligatures);
        assert_eq!(s.layout.bottom_bar_height, 96);
        assert!(!s.layout.bottom_bar_hidden);
        assert!(s.restore_layout);
        assert!(!s.auto_update);
        assert!(parse_global_settings("app:\n  auto_update: true\n").auto_update);
        assert!(!parse_global_settings("app:\n  auto_update: false\n").auto_update);
        assert_eq!(
            s.keymap_bindings,
            vec![
                ("profile.open".to_string(), "Ctrl+Shift+O".to_string()),
                ("terminal.copy".to_string(), "Alt+C".to_string()),
            ]
        );
        assert_eq!(
            s.keymap_disabled_bindings,
            vec![("surface.switch_1".to_string(), "Alt+1".to_string())]
        );

        let fallbacks = s.terminal_font_fallbacks();
        assert!(fallbacks.contains(&"Microsoft YaHei".to_string()));
        assert!(!fallbacks.contains(&"Cascadia Code".to_string()));

        let empty = parse_global_settings(": not yaml : [");
        assert_eq!(empty, GuiSettings::default());
        assert_eq!(empty.mono_font, DEFAULT_MONO_FONT);

        // `restore_layout: false` drops saved geometry but keeps other settings.
        let no_restore = "app:\n  theme: paper-light\n  font:\n    mono: Consolas\nworkspace:\n  restore_layout: false\n  bottom_bar_height: 200\n  bottom_bar_hidden: true\n  default_profile: gui-local\n  open_profiles: [gui-local, gui-second]\n";
        let parsed = parse_global_settings(no_restore);
        assert!(!parsed.restore_layout);
        assert_eq!(parsed.theme.as_deref(), Some("paper-light"));
        assert_eq!(parsed.mono_font, "Consolas");
        assert_eq!(parsed.layout.default_profile.as_deref(), Some("gui-local"));
        assert_eq!(
            parsed.layout.open_profiles,
            vec!["gui-local".to_string(), "gui-second".to_string()]
        );
        assert_eq!(parsed.layout.bottom_bar_height, 140);
        assert!(!parsed.layout.bottom_bar_hidden);
        // Ligatures are opt-out via app.font.ligatures.
        let no_liga = parse_global_settings("app:\n  font:\n    ligatures: false\n");
        assert!(!no_liga.ligatures);
    }

    #[test]
    fn workspace_bottom_bar_visible_sessions_roundtrip_and_preserve_comments() {
        let yaml = "schema_version: 1\nid: global\nkind: global\n# keep heading\nworkspace:\n  restore_layout: false\n  bottom_bar_height: 200\n  bottom_bar_hidden: true\n  bottom_bar_visible_sessions: [\"s-old-1\"] # keep inline\n";
        let parsed = parse_global_settings(yaml);
        assert!(!parsed.restore_layout);
        assert_eq!(parsed.layout.bottom_bar_height, 140);
        // Per-session dock state is not geometry and survives restore_layout=false.
        assert_eq!(parsed.bottom_bar_visible_sessions, vec!["s-old-1".to_string()]);

        let patched = patch_workspace_bottom_bar_visible_sessions(
            GLOBAL,
            &["s-abc-1".to_string(), "s-abc-2".to_string()],
        );
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("bottom_bar_visible_sessions: [\"s-abc-1\", \"s-abc-2\"]"));
        let reparsed = parse_global_settings(&patched);
        assert_eq!(
            reparsed.bottom_bar_visible_sessions,
            vec!["s-abc-1".to_string(), "s-abc-2".to_string()]
        );
        assert!(reparsed.restore_sessions);
        assert_eq!(reparsed.layout.bottom_bar_height, 96);

        // Empty list clears the state without touching other workspace keys.
        let cleared = patch_workspace_bottom_bar_visible_sessions(&patched, &[]);
        assert!(cleared.contains("bottom_bar_visible_sessions: []"));
        assert!(parse_global_settings(&cleared)
            .bottom_bar_visible_sessions
            .is_empty());
        // Round-trip is stable and keeps comments.
        let again = patch_workspace_bottom_bar_visible_sessions(&cleared, &[]);
        assert_eq!(again, cleared);
        assert!(again.contains("# keep this comment"));
    }

    #[test]
    fn parses_workspace_restore_sessions_default_true() {
        assert!(parse_global_settings(GLOBAL).restore_sessions);
        assert!(parse_global_settings("workspace:\n  restore_layout: true\n").restore_sessions);
        assert!(!parse_global_settings(
            "workspace:\n  restore_layout: true\n  restore_sessions: false\n"
        )
        .restore_sessions);
        assert!(parse_global_settings("workspace:\n  restore_sessions: true\n").restore_sessions);
    }

    #[test]
    fn parses_and_patches_workspace_sftp_sidebar_side() {
        assert_eq!(
            parse_global_settings(GLOBAL).sftp_sidebar_side,
            rabby_profile::SftpSidebarSide::Right
        );
        let left = parse_global_settings(
            "workspace:\n  restore_layout: true\n  sftp_sidebar_side: left\n",
        );
        assert_eq!(left.sftp_sidebar_side, rabby_profile::SftpSidebarSide::Left);
        // restore_layout=false only resets geometry, not the dock side preference.
        let no_restore = parse_global_settings(
            "workspace:\n  restore_layout: false\n  sftp_sidebar_side: left\n",
        );
        assert_eq!(no_restore.sftp_sidebar_side, rabby_profile::SftpSidebarSide::Left);
        assert_eq!(
            parse_global_settings("workspace:\n  sftp_sidebar_side: bogus\n").sftp_sidebar_side,
            rabby_profile::SftpSidebarSide::Right
        );

        let patched = patch_workspace_sftp_sidebar_side(GLOBAL, rabby_profile::SftpSidebarSide::Left);
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("  sftp_sidebar_side: left"));
        assert_eq!(
            parse_global_settings(&patched).sftp_sidebar_side,
            rabby_profile::SftpSidebarSide::Left
        );
        let back = patch_workspace_sftp_sidebar_side(&patched, rabby_profile::SftpSidebarSide::Right);
        assert!(back.contains("  sftp_sidebar_side: right"));
        assert_eq!(
            parse_global_settings(&back).sftp_sidebar_side,
            rabby_profile::SftpSidebarSide::Right
        );
        // Round-trip keeps comments and unrelated workspace keys.
        assert!(!patch_workspace_sftp_sidebar_side(GLOBAL, rabby_profile::SftpSidebarSide::Left)
            .contains("restore_sessions"));
        assert!(patched.contains("bottom_bar_height: 96"));
    }

    #[test]
    fn patch_workspace_restore_sessions_preserves_comments_and_roundtrips() {
        let patched = patch_workspace_restore_sessions(GLOBAL, false);
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("  restore_sessions: false"));
        assert!(patched.contains("  restore_layout: true"));
        assert!(!parse_global_settings(&patched).restore_sessions);
        assert_eq!(patch_workspace_restore_sessions(&patched, false), patched);
        let restored = patch_workspace_restore_sessions(&patched, true);
        assert!(parse_global_settings(&restored).restore_sessions);
        // Missing workspace block is created and stays valid YAML.
        let created = patch_workspace_restore_sessions("id: global\napp:\n  theme: paper-light\n", false);
        assert!(created.contains("workspace:\n  restore_sessions: false"));
        assert!(!parse_global_settings(&created).restore_sessions);
    }

    #[test]
    fn default_global_template_is_comment_free_valid_and_resets_all_global_defaults() {
        let template = default_global_template();
        assert!(
            !template.lines().any(|line| line.trim_start().starts_with('#')),
            "default template must not contain YAML comment lines:\n{template}"
        );
        let report = rabby_profile::validate_text(
            &template,
            rabby_profile::Format::Yaml,
            "global.yaml",
            &rabby_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let parsed = parse_global_settings(&template);
        let mut expected = GuiSettings::default();
        expected.theme = Some("graphite-dark".to_string());
        expected.locale = Some("zh-CN".to_string());
        assert_eq!(parsed, expected);
        // Patching the reset template back to non-default values works too.
        let patched = patch_workspace_restore_sessions(&template, false);
        assert!(!parse_global_settings(&patched).restore_sessions);
    }

    #[test]
    fn parses_app_locale_for_runtime_i18n() {
        let parsed = parse_global_settings("app:\n  locale: en-US\n");
        assert_eq!(parsed.locale.as_deref(), Some("en-US"));
        let defaulted = parse_global_settings("app:\n  theme: graphite-dark\n");
        assert_eq!(defaulted.locale, None);
        assert_eq!(crate::i18n::resolve_locale(parsed.locale.as_deref()), "en-US");
        assert_eq!(
            crate::i18n::normalize_locale(parsed.locale.as_deref().unwrap()),
            Some("en-US")
        );
    }

    #[test]
    fn parses_appearance_from_yaml_only() {
        let yaml = "appearance:\n  theme: paper-light\n  font_family: Consolas\n  font_size: 15\n  line_height: 1.3\n  opacity: 0.8\n  padding: 20\n";
        let a = parse_appearance(yaml);
        assert_eq!(a.theme.as_deref(), Some("paper-light"));
        assert_eq!(a.font_family.as_deref(), Some("Consolas"));
        assert_eq!(a.font_size, Some(15.0));
        assert_eq!(a.line_height, Some(1.3));
        assert_eq!(a.opacity, Some(0.8));
        assert_eq!(a.padding, Some(20.0));
        assert_eq!(effective_terminal_opacity(Some(&a)), 0.8);
        assert_eq!(effective_terminal_padding(Some(&a)), 20.0);
        // Out-of-range values clamp; missing values fall back to defaults.
        let low = Appearance { opacity: Some(0.1), padding: Some(999.0), ..Default::default() };
        assert_eq!(effective_terminal_opacity(Some(&low)), 0.5);
        assert_eq!(effective_terminal_padding(Some(&low)), 64.0);
        assert_eq!(effective_terminal_opacity(None), 1.0);
        assert_eq!(effective_terminal_padding(None), layout::TERMINAL_PADDING as f32);

        // TOML is no longer supported on the GUI side: it parses as unknown.
        let toml_text = "id = \"dev\"\n[appearance]\ntheme = \"paper-light\"\nfont_size = 14\n";
        assert_eq!(parse_appearance(toml_text), Appearance::default());

        let settings = GuiSettings { mono_size: 13.0, line_height: 1.25, ..Default::default() };
        let (family, size, lh) = effective_terminal_font(&settings, Some(&a));
        assert_eq!(family, "Consolas");
        assert_eq!(size, 15.0);
        assert_eq!(lh, 1.3);

        let (family, size, lh) = effective_terminal_font(&settings, None);
        assert_eq!(family, DEFAULT_MONO_FONT);
        assert_eq!(size, 13.0);
        assert_eq!(lh, 1.25);
    }

    #[test]
    fn patch_workspace_updates_existing_keys_and_preserves_rest() {
        let layout = WorkspaceLayout {
            bottom_bar_height: 180,
            bottom_bar_hidden: true,
            default_profile: Some("gui-local".into()),
            open_profiles: vec!["gui-local".into(), "gui-second".into()],
        };
        let patched = patch_global_workspace(GLOBAL, &layout);
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("  bottom_bar_height: 180"));
        assert!(patched.contains("  bottom_bar_hidden: true"));
        assert!(patched.contains("  default_profile: gui-local"));
        assert!(patched.contains("  open_profiles: [\"gui-local\", \"gui-second\"]"));
        assert!(!patched.contains("bottom_bar_height: 96"));
        assert!(patched.contains("  restore_layout: true"));
        assert!(patched.contains("theme: graphite-dark"));

        let parsed = parse_global_settings(&patched);
        assert_eq!(parsed.layout, layout);
        // Round-trip is stable.
        assert_eq!(patch_global_workspace(&patched, &layout), patched);

        // Hidden flag can be cleared again and missing field defaults to false.
        let visible = WorkspaceLayout { bottom_bar_hidden: false, ..layout };
        let patched = patch_global_workspace(&patched, &visible);
        assert!(patched.contains("  bottom_bar_hidden: false"));
        assert!(!parse_global_settings(&patched).layout.bottom_bar_hidden);
    }

    #[test]
    fn patch_workspace_inserts_missing_block_or_keys() {
        let layout = WorkspaceLayout {
            bottom_bar_height: 10,
            bottom_bar_hidden: true,
            default_profile: None,
            open_profiles: Vec::new(),
        };
        let patched = patch_global_workspace("id: global\napp:\n  theme: paper-light\n", &layout);
        assert!(patched.contains("workspace:"));
        assert!(patched.contains("  bottom_bar_height: 96"));
        assert!(patched.contains("  bottom_bar_hidden: true"));
        assert!(!patched.contains("default_profile"));
        assert!(patched.starts_with("id: global\napp:\n  theme: paper-light"));

        // Existing block missing the bottom keys gets them inserted.
        let existing = "workspace:\n  restore_layout: true\nother:\n  x: 1\n";
        let layout = WorkspaceLayout::default();
        let patched = patch_global_workspace(existing, &layout);
        let parsed = parse_global_settings(&patched);
        assert_eq!(parsed.layout.bottom_bar_height, 140);
        assert!(!parsed.layout.bottom_bar_hidden);
        assert!(patched.contains("bottom_bar_hidden: false"));
        assert!(patched.contains("other:\n  x: 1"));
    }

    #[test]
    fn patch_theme_replaces_app_theme_only() {
        let patched = patch_global_theme(GLOBAL, "paper-light");
        assert!(patched.contains("  theme: paper-light"));
        assert!(patched.contains("  locale: zh-CN"));
        assert!(patched.contains("workspace:"));
        assert_eq!(parse_global_settings(&patched).theme.as_deref(), Some("paper-light"));

        let created = patch_global_theme("id: global\napp:\n  locale: zh-CN\n", "paper-light");
        assert!(created.contains("  theme: paper-light"));
        let template = global_template_with_theme("graphite-dark");
        assert_eq!(parse_global_settings(&template).theme.as_deref(), Some("graphite-dark"));
    }

    #[test]
    fn patch_workspace_preserves_comments_and_inserts_before_next_section_comment() {
        let yaml = r#"# header doc
schema_version: 1
id: global
kind: global
app:
  theme: graphite-dark # keep trailing theme comment
workspace:
  bottom_bar_height: 96 # keep height comment
  restore_layout: true # keep layout comment

# keymap section comment must stay right above keymap
keymap:
  preset: default

# logging comment
logging:
  level: info
"#;
        let layout = WorkspaceLayout {
            bottom_bar_height: 140,
            bottom_bar_hidden: true,
            default_profile: Some("gui-local".into()),
            open_profiles: vec!["gui-local".into()],
        };
        let patched = patch_global_workspace(yaml, &layout);
        // Every original comment (header, trailing and section header) survives.
        for comment in [
            "# header doc",
            "# keep trailing theme comment",
            "# keep height comment",
            "# keep layout comment",
            "# keymap section comment must stay right above keymap",
            "# logging comment",
        ] {
            assert!(patched.contains(comment), "missing comment {comment}:\n{patched}");
        }
        // Inline comments stay on the patched keys.
        assert!(patched.contains("  bottom_bar_height: 140 # keep height comment"), "{patched}");
        // Inserted keys stay inside `workspace:` before the blank line/comment
        // that precedes `keymap:` (not after the section comment).
        let keymap_comment_idx = patched.find("# keymap section comment").unwrap();
        let default_profile_idx = patched.find("default_profile: gui-local").unwrap();
        let open_profiles_idx = patched.find("open_profiles: [\"gui-local\"]").unwrap();
        let keymap_idx = patched.find("keymap:").unwrap();
        assert!(default_profile_idx < keymap_comment_idx, "{patched}");
        assert!(open_profiles_idx < keymap_comment_idx, "{patched}");
        assert!(keymap_comment_idx < keymap_idx, "{patched}");
        // Output is still valid YAML and parses back to the requested layout.
        let parsed = parse_global_settings(&patched);
        assert_eq!(parsed.layout.bottom_bar_height, 140);
        assert!(parsed.layout.bottom_bar_hidden);
        assert_eq!(parsed.layout.default_profile.as_deref(), Some("gui-local"));
        assert_eq!(parsed.layout.open_profiles, vec!["gui-local".to_string()]);
        assert_eq!(parsed.theme.as_deref(), Some("graphite-dark"));

        // Theme patch keeps the trailing comment on the replaced line.
        let theme_patched = patch_global_theme(&patched, "paper-light");
        assert!(theme_patched.contains("  theme: paper-light # keep trailing theme comment"), "{theme_patched}");
        assert!(theme_patched.contains("# header doc"));
        assert!(theme_patched.contains("# logging comment"));
    }

    #[test]
    fn theme_and_global_templates_are_comment_free_and_valid() {
        let template = global_template_with_theme("graphite-dark");
        assert!(
            !template.lines().any(|line| line.trim_start().starts_with('#')),
            "global template must not contain YAML comment lines:\n{template}"
        );
        assert!(template.contains("theme: graphite-dark"));
        let parsed = parse_global_settings(&template);
        assert_eq!(parsed.theme.as_deref(), Some("graphite-dark"));
        let report = rabby_profile::validate_text(
            &template,
            rabby_profile::Format::Yaml,
            "global.yaml",
            &rabby_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        // Patching the template updates workspace/theme fields and stays valid.
        let layout = WorkspaceLayout {
            bottom_bar_height: 160,
            bottom_bar_hidden: true,
            default_profile: Some("gui-local".into()),
            open_profiles: vec!["gui-local".into()],
        };
        let patched = patch_global_workspace(&template, &layout);
        let patched = patch_global_theme(&patched, "paper-light");
        assert!(!patched.lines().any(|line| line.trim_start().starts_with('#')));
        let reparsed = parse_global_settings(&patched);
        assert_eq!(reparsed.theme.as_deref(), Some("paper-light"));
        assert_eq!(reparsed.layout, layout);
    }
    #[test]
    fn parses_highlight_rules_from_logging_and_skips_malformed_entries() {
        let yaml = r##"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: errors
      pattern: '(?i)\bERROR\b'
      scope: terminal_output
      style: { fg: "#FF6B6B", bold: true }
      priority: 100
    - id: warnings
      pattern: 'WARN'
      scope: app_log
    - pattern: 'missing-id'
    - id: bad-yaml-type
      pattern: 42
"##;
        let settings = parse_global_settings(yaml);
        assert_eq!(settings.highlights.len(), 2);
        assert_eq!(settings.highlights[0].id, "errors");
        assert_eq!(settings.highlights[0].priority, 100);
        assert_eq!(
            settings.highlights[1].scope,
            rabby_logging::HighlightScope::AppLog
        );
        // Standalone helper returns the same rules for hot reload.
        assert_eq!(parse_global_highlights(yaml), settings.highlights);
        assert!(parse_global_highlights(": not yaml : [").is_empty());
        let defaults = parse_global_settings(GLOBAL);
        assert!(defaults.highlights.iter().any(|rule| rule.id == "error"));
        assert!(defaults.highlights.iter().any(|rule| rule.id == "timestamp"));
        // An explicit empty list is respected (user cleared the default group).
        let cleared = "logging:\n  highlights: []\n";
        assert!(parse_global_settings(cleared).highlights.is_empty());
        assert!(parse_global_highlights(cleared).is_empty());
    }

    #[test]
    fn parses_session_logging_feature_master_switch_default_false() {
        assert!(!parse_global_settings(GLOBAL).session_logging_enabled);
        assert!(!parse_global_settings(GLOBAL).highlights_enabled);
        assert!(!parse_global_settings("logging:\n  sessions:\n    enabled: true\n")
            .session_logging_enabled);
        assert!(!parse_global_settings("logging:\n  sessions: {}\n").session_logging_enabled);
        assert!(parse_global_settings(
            "logging:\n  sessions:\n    feature_enabled: true\n    enabled: true\n"
        )
        .session_logging_enabled);
        // Highlights switch is independent.
        let settings = parse_global_settings(
            "logging:\n  highlights_enabled: true\n  sessions:\n    feature_enabled: false\n",
        );
        assert!(settings.highlights_enabled);
        assert!(!settings.session_logging_enabled);
    }

    #[test]
    fn highlight_group_bindings_and_disabled_overrides_resolve() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  highlights_enabled: true
  highlights:
    - id: default
      pattern: DEFAULT
  highlight_groups:
    prod:
      name: Prod
      groups: [prod-group]
      rules:
        - id: prod
          pattern: PROD
  highlight_disabled_groups: [quiet-group]
  highlight_disabled_sessions: [web-app]
"#;
        let settings = parse_global_settings(yaml);
        assert!(settings
            .resolve_highlight_rules_for("web-app", Some("prod-group"))
            .is_empty());
        assert_eq!(
            settings.resolve_highlight_rules_for("plain", Some("prod-group"))[0].id,
            "prod"
        );
        assert!(settings
            .resolve_highlight_rules_for("plain", Some("quiet-group"))
            .is_empty());
        assert_eq!(
            settings.resolve_highlight_rules_for("plain", None)[0].id,
            "default"
        );
    }

    #[test]
    fn highlight_default_group_parses_and_resolves_named_fallback() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  highlights_enabled: true
  highlights:
    - id: default
      pattern: DEFAULT
  highlight_groups:
    prod:
      name: Prod
      rules:
        - id: prod
          pattern: PROD
    ops:
      name: Ops
      rules:
        - id: ops
          pattern: OPS
  highlight_default_group: prod
"#;
        let settings = parse_global_settings(yaml);
        assert_eq!(settings.highlight_default_group, "prod");
        assert_eq!(settings.named_default_highlight_group(), Some("prod"));
        let named = parse_global_settings(
            "logging:\n  highlight_default_name: \"常用规则\"\n  highlights: []\n",
        );
        assert_eq!(named.highlight_default_name, "常用规则");
        let unnamed = parse_global_settings("logging:\n  highlights: []\n");
        assert!(unnamed.highlight_default_name.is_empty());
        // Unbound sessions use the named default group's rules.
        assert_eq!(settings.resolve_highlight_rules("plain")[0].id, "prod");
        // Unknown or sentinel values normalize to the implicit default group.
        let missing = parse_global_settings(
            "logging:\n  highlight_groups:\n    prod:\n      name: Prod\n      rules: []\n  highlight_default_group: missing\n",
        );
        assert_eq!(
            missing.highlight_default_group,
            rabby_logging::DEFAULT_HIGHLIGHT_GROUP
        );
        assert!(missing.named_default_highlight_group().is_none());
        let sentinel = parse_global_settings("logging:\n  highlight_default_group: default\n");
        assert_eq!(
            sentinel.highlight_default_group,
            rabby_logging::DEFAULT_HIGHLIGHT_GROUP
        );
        assert!(sentinel
            .resolve_highlight_rules("plain")
            .iter()
            .any(|rule| rule.id == "timestamp"));
    }

    #[test]
    fn terminal_highlight_bindings_default_off_and_parse_profile_switches() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  highlights_enabled: true
  highlights:
    - id: default-rule
      pattern: DEFAULT
  highlight_groups:
    prod:
      name: Prod
      rules:
        - id: prod
          pattern: PROD
  highlight_enabled_profiles: [web-app]
  highlight_bindings:
    web-app: prod
"#;
        let settings = parse_global_settings(yaml);
        assert_eq!(settings.highlight_enabled_profiles, vec!["web-app"]);
        assert_eq!(
            settings.highlight_bindings.get("web-app").map(String::as_str),
            Some("prod")
        );
        // Default all off: profiles not explicitly enabled get no rules.
        assert!(settings
            .resolve_terminal_highlight_rules_for("other", None)
            .is_empty());
        assert_eq!(
            settings.resolve_terminal_highlight_rules_for("web-app", None)[0].id,
            "prod"
        );
        // Enabled profile without explicit binding follows the global default scheme.
        let mut settings = settings;
        settings.highlight_enabled_profiles.push("plain".into());
        assert_eq!(
            settings.resolve_terminal_highlight_rules_for("plain", None)[0].id,
            "default-rule"
        );
        // Master switch off disables all terminal highlighting.
        settings.highlights_enabled = false;
        assert!(settings
            .resolve_terminal_highlight_rules_for("web-app", None)
            .is_empty());
    }
