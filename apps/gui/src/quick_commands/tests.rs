//! Unit tests for quick commands model/store.

    use super::*;

    fn sample_profile() -> QuickCommandsProfile {
        QuickCommandsProfile {
            enabled: true,
            newline: QuickCommandNewline::Auto,
            default_group: "default".to_string(),
            ui: QuickCommandsUiConfig::default(),
            groups: vec![
                QuickCommandGroup {
                    id: "default".into(),
                    name: "默认".into(),
                    sessions: Vec::new(),
                    groups: Vec::new(),
                    commands: QuickCommandsStore::default_quick_commands(),
                },
                QuickCommandGroup {
                    id: "ops".into(),
                    name: "运维".into(),
                    sessions: vec!["prod-ssh".into()],
                    groups: vec!["prod".into()],
                    commands: vec![QuickCommandItem {
                        id: "deploy".into(),
                        name: Some("Deploy".into()),
                        command: "make deploy".into(),
                        description: Some("部署".into()),
                        enabled: true,
                        auto_newline: true,
                        extra: BTreeMap::new(),
                    }],
                },
            ],
        }
    }

    #[test]
    fn default_profile_contains_builtin_commands() {
        let store = QuickCommandsStore::new();
        let commands = store.quick_commands();
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].id, "clear");
        assert_eq!(commands[1].id, "help");
        assert!(!store.feature_enabled());
        assert!(!store.visible_for("s-1"));
        assert!(store.toggle_visible("s-1"));
        assert!(store.visible_for("s-1"));
        store.set_visible("s-1", false);
        assert!(!store.visible_for("s-1"));
    }

    #[test]
    fn profile_yaml_roundtrip_preserves_groups_commands_and_sleeping() {
        let mut profile = sample_profile();
        profile.groups[0].commands[1].enabled = false;
        let yaml = profile.to_yaml().unwrap();
        assert!(yaml.contains("kind: quick-commands"), "{yaml}");
        assert!(yaml.contains("schema_version: 1"), "{yaml}");
        assert!(yaml.contains("kind: quick-commands"), "{yaml}");
        let reparsed = QuickCommandsProfile::parse(&yaml).unwrap();
        assert_eq!(reparsed, profile);
        assert!(!reparsed.groups[0].commands[1].enabled);
        // Sleeping commands stay persisted but are filtered from active chips.
        assert_eq!(
            reparsed.default_commands()
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            vec!["clear"]
        );
    }

    #[test]
    fn profile_yaml_roundtrip_preserves_optional_quick_command_fields() {
        let yaml = r#"schema_version: 1
id: quick-commands
kind: quick-commands
enabled: true
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: deploy
        name: Deploy
        command: ./deploy.sh ${env}
        description: 部署
        parameters:
          - name: env
            description: 目标环境
            required: true
            choices: [staging, prod]
        confirm: true
        target: all-splits
        shortcut: Ctrl+Shift+D
"#;
        let profile = QuickCommandsProfile::parse(yaml).unwrap();
        let out = profile.to_yaml().unwrap();
        let value: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        let command = &value["groups"][0]["commands"][0];
        assert_eq!(command["parameters"][0]["name"].as_str(), Some("env"));
        assert_eq!(command["parameters"][0]["required"].as_bool(), Some(true));
        assert_eq!(command["confirm"].as_bool(), Some(true));
        assert_eq!(command["target"].as_str(), Some("all-splits"));
        assert_eq!(command["shortcut"].as_str(), Some("Ctrl+Shift+D"));
        // Equality is part of roundtrip (extra fields included).
        let reparsed = QuickCommandsProfile::parse(&out).unwrap();
        assert_eq!(reparsed, profile);
        assert!(
            reparsed.groups[0].commands[0].extra.contains_key("parameters"),
            "{:?}",
            reparsed.groups[0].commands[0].extra
        );
    }

    #[test]
    fn parse_rejects_non_profile_documents() {
        // Legacy flat/JSON quick-command documents are not accepted.
        assert!(QuickCommandsProfile::parse(
            r#"{"quick_commands":[{"id":"a","command":"echo a"}]}"#
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(r#"[{"id":"a","command":"echo a"}]"#).is_err());
        assert!(QuickCommandsProfile::parse(
            r#"{"version":2,"groups":[{"id":"default","commands":[{"id":"a","command":"echo a"}]}]}"#
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(
            "schema_version: 1\nid: other\nkind: quick-commands\ngroups: []\n"
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(
            "schema_version: 1\nid: quick-commands\nkind: terminal\nquick_commands: []\n"
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(
            "schema_version: 1\nid: quick-commands\nkind: quick-commands\n"
        )
        .is_err());
    }

    #[test]
    fn store_loads_revisions_and_tracks_local_edits() {
        let store = QuickCommandsStore::new();
        assert!(!store.is_loaded());
        let profile = sample_profile();
        let yaml = profile.to_yaml().unwrap();
        assert!(store.load_from_profile(&yaml, 3).unwrap());
        assert!(store.is_loaded());
        assert_eq!(store.revision(), Some(3));
        assert!(!store.load_from_profile(&yaml, 3).unwrap());
        let seq = store.edit_seq();
        let mut next = store.profile();
        next.enabled = false;
        store.apply_local(next).unwrap();
        assert!(store.edit_seq() > seq);
        assert!(!store.feature_enabled());
        // Local edits do not change the revision until Core confirms a save.
        assert_eq!(store.revision(), Some(3));
        let sent_seq = store.edit_seq();
        store.set_revision(4, sent_seq);
        assert_eq!(store.revision(), Some(4));
    }

    #[test]
    fn reset_local_to_defaults_restores_builtin_commands() {
        let store = QuickCommandsStore::new();
        let mut profile = sample_profile();
        profile.groups[0].commands = vec![QuickCommandItem {
            id: "custom".into(),
            name: Some("Custom".into()),
            command: "echo custom".into(),
            description: None,
            enabled: true,
            auto_newline: true,
            extra: BTreeMap::new(),
        }];
        store.apply_local(profile).unwrap();
        let reset = store.reset_local_to_defaults();
        assert_eq!(reset, QuickCommandsProfile::with_default_commands());
        assert_eq!(
            store.quick_commands(),
            QuickCommandsStore::default_quick_commands()
        );
    }

    #[test]
    fn disabled_master_switch_roundtrips_and_preserves_groups() {
        let profile = QuickCommandsProfile::parse(
            r#"schema_version: 1
id: quick-commands
kind: quick-commands
enabled: false
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: d
        command: echo d
  - id: ops
    name: Ops
    commands:
      - id: o
        command: echo o
"#,
        )
        .unwrap();
        assert!(!profile.enabled);
        assert_eq!(profile.groups.len(), 2);
        let yaml = profile.to_yaml().unwrap();
        assert!(yaml.contains("enabled: false"), "{yaml}");
        let reloaded = QuickCommandsProfile::parse(&yaml).unwrap();
        assert_eq!(reloaded, profile);
    }

    #[test]
    fn groups_resolve_by_session_group_and_default_fallback() {
        let profile = QuickCommandsProfile::parse(
            r#"schema_version: 1
id: quick-commands
kind: quick-commands
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: d
        command: echo d
  - id: prod
    name: 生产
    sessions: [prod-ssh, prod-db]
    commands:
      - id: p
        command: echo p
  - id: web
    name: Web
    groups: [webfront]
    commands:
      - id: w
        command: echo w
  - id: net
    name: 网络
    sessions: [prod-db]
    commands:
      - id: n
        command: echo n
"#,
        )
        .unwrap();
        assert_eq!(profile.resolve_commands("windows-pwsh")[0].id, "d");
        assert_eq!(profile.resolve_commands("prod-ssh")[0].id, "p");
        assert_eq!(profile.resolve_commands("prod-db")[0].id, "p");
        assert_eq!(profile.resolve_group_for("prod-web", Some("webfront")).unwrap().id, "web");
        // Explicit session binding wins over a profile-group binding.
        assert_eq!(profile.resolve_group_for("prod-db", Some("webfront")).unwrap().id, "prod");
        assert_eq!(profile.resolve_group_for("plain", Some("webfront")).unwrap().id, "web");
        assert_eq!(profile.resolve_group_for("plain", None).unwrap().id, "default");
        let yaml = profile.to_yaml().unwrap();
        assert_eq!(QuickCommandsProfile::parse(&yaml).unwrap(), profile);
    }

    #[test]
    fn sleeping_commands_persist_and_are_filtered_from_resolved_commands() {
        let profile = QuickCommandsProfile::parse(
            r#"schema_version: 1
id: quick-commands
kind: quick-commands
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: clear
        command: clear
      - id: sleepy
        command: echo sleepy
        enabled: false
  - id: ops
    name: 运维
    sessions: [prod-ssh]
    commands:
      - id: all-sleep
        command: echo off
        enabled: false
"#,
        )
        .unwrap();
        let default_group = profile.groups.iter().find(|g| g.id == "default").unwrap();
        assert!(default_group.commands.iter().find(|c| c.id == "clear").unwrap().enabled);
        assert!(!default_group.commands.iter().find(|c| c.id == "sleepy").unwrap().enabled);
        assert_eq!(
            profile
                .default_commands()
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            vec!["clear"]
        );
        assert!(profile.resolve_commands("prod-ssh").is_empty());
        assert_eq!(
            profile.resolve_group_for("prod-ssh", None).map(|g| g.id.as_str()),
            Some("ops")
        );
        let yaml = profile.to_yaml().unwrap();
        assert!(yaml.contains("enabled: false"), "{yaml}");
        assert_eq!(QuickCommandsProfile::parse(&yaml).unwrap(), profile);
    }

    #[test]
    fn sanitize_rejects_duplicate_group_ids_and_invalid_commands() {
        let dup = QuickCommandsProfile {
            enabled: true,
            newline: QuickCommandNewline::Auto,
            default_group: "default".into(),
            ui: QuickCommandsUiConfig::default(),
            groups: vec![QuickCommandGroup::default(), QuickCommandGroup::default()],
        };
        assert!(dup.sanitize().is_err());
        let bad = QuickCommandsProfile {
            enabled: true,
            newline: QuickCommandNewline::Auto,
            default_group: "default".into(),
            ui: QuickCommandsUiConfig::default(),
            groups: vec![QuickCommandGroup {
                commands: vec![QuickCommandItem {
                    id: "x".into(),
                    name: None,
                    command: "   ".into(),
                    description: None,
                    enabled: true,
                    auto_newline: true,
                    extra: BTreeMap::new(),
                }],
                ..Default::default()
            }],
        };
        assert!(bad.sanitize().is_err());
        let sanitized = sanitize_quick_commands(&[QuickCommandItem {
            id: "x".into(),
            name: Some("X".into()),
            command: "echo x".into(),
            description: Some("desc".into()),
            enabled: false,
            auto_newline: false,
            extra: BTreeMap::new(),
        }])
        .unwrap();
        assert!(!sanitized[0].enabled);
        assert_eq!(sanitized[0].description.as_deref(), Some("desc"));
    }

    #[test]
    fn newline_auto_newline_and_ui_preferences_roundtrip() {
        let yaml = r#"schema_version: 1
id: quick-commands
kind: quick-commands
enabled: true
newline: crlf
default_group: default
ui:
  expanded_profiles: [gui-local, gui-local, " "]
  send_input_expanded_profiles: [prod-ssh]
  input_heights:
    gui-local: 200
    tiny: 10
    huge: 900
groups:
  - id: default
    name: 默认
    commands:
      - id: plain
        name: Plain
        command: echo hi
      - id: no-enter
        name: No enter
        command: echo partial
        auto_newline: false
"#;
        let profile = QuickCommandsProfile::parse(yaml).unwrap();
        assert_eq!(profile.newline, QuickCommandNewline::Crlf);
        assert!(profile.groups[0].commands[0].auto_newline);
        assert!(!profile.groups[0].commands[1].auto_newline);
        assert_eq!(
            profile.ui.expanded_profiles,
            vec!["gui-local".to_string()]
        );
        assert_eq!(
            profile.ui.send_input_expanded_profiles,
            vec!["prod-ssh".to_string()]
        );
        assert_eq!(profile.ui.input_heights["gui-local"], 200);
        assert_eq!(profile.ui.input_heights["tiny"], MIN_INPUT_HEIGHT);
        assert_eq!(profile.ui.input_heights["huge"], MAX_INPUT_HEIGHT);
        let out = profile.to_yaml().unwrap();
        assert!(out.contains("newline: crlf"), "{out}");
        assert!(out.contains("auto_newline: false"), "{out}");
        assert!(out.contains("expanded_profiles:"), "{out}");
        assert!(out.contains("input_heights:"), "{out}");
        assert_eq!(QuickCommandsProfile::parse(&out).unwrap(), profile);
    }

    #[test]
    fn store_tracks_per_profile_ui_preferences_and_heights() {
        let store = QuickCommandsStore::new();
        assert_eq!(store.input_height_for("gui-local"), DEFAULT_INPUT_HEIGHT);
        assert!(!store.visible_for("gui-local"));
        assert!(!store.send_input_visible_for("gui-local"));
        assert!(store.toggle_visible("gui-local"));
        assert!(store.visible_for("gui-local"));
        assert!(!store.visible_for("prod-ssh"));
        assert!(store.toggle_send_input_visible("gui-local"));
        assert!(store.send_input_visible_for("gui-local"));
        store.set_input_height("gui-local", 10);
        assert_eq!(store.input_height_for("gui-local"), MIN_INPUT_HEIGHT);
        store.set_input_height("gui-local", 900);
        assert_eq!(store.input_height_for("gui-local"), MAX_INPUT_HEIGHT);
        store.set_input_height("gui-local", 220);
        assert_eq!(store.input_height_for("gui-local"), 220);
        assert_eq!(store.input_height_for("prod-ssh"), DEFAULT_INPUT_HEIGHT);
        assert_eq!(store.newline(), QuickCommandNewline::Auto);
        let yaml = store.profile_yaml().unwrap();
        assert!(yaml.contains("expanded_profiles:"), "{yaml}");
        assert!(yaml.contains("send_input_expanded_profiles:"), "{yaml}");
        assert!(yaml.contains("gui-local: 220"), "{yaml}");
    }
