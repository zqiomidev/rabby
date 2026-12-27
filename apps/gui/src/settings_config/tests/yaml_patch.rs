use super::super::*;
use super::GLOBAL;
use serde_yaml::Value;

    #[test]
    fn patch_yaml_path_updates_existing_value_and_keeps_comments() {
        let patched = patch_app_locale(GLOBAL, Some("en-US"));
        assert!(patched.contains("# header doc"));
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("# theme comment"));
        assert!(patched.contains("  locale: en-US"));
        assert!(patched.contains("# logging comment"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["locale"].as_str(), Some("en-US"));

        // Inline comments survive value replacement.
        let patched = patch_app_theme(GLOBAL, "paper-light");
        assert!(patched.contains("theme: paper-light # theme comment"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["theme"].as_str(), Some("paper-light"));
    }

    #[test]
    fn patch_yaml_path_creates_missing_nested_blocks_and_lists() {
        let patched = patch_font_mono(GLOBAL, "JetBrains Mono");
        assert!(patched.contains("    mono: JetBrains Mono"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["mono"].as_str(), Some("JetBrains Mono"));
        assert_eq!(parsed["app"]["font"]["ui"].as_str(), Some("Inter"));

        let patched = patch_font_ligatures("id: global\nkind: global\n", false);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["ligatures"].as_bool(), Some(false));

        // Replaces an existing block sequence with an inline list.
        let patched = patch_font_cjk_fallback(GLOBAL, &["PingFang SC".into(), "Noto Sans CJK SC".into()]);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["cjk_fallback"][0].as_str(), Some("PingFang SC"));
        assert_eq!(parsed["app"]["font"]["cjk_fallback"][1].as_str(), Some("Noto Sans CJK SC"));
        assert!(!patched.contains("- Microsoft YaHei"));
        assert!(patched.contains("workspace:"));

        // Block sequences with comments/blanks between items are fully replaced.
        let commented = "app:\n  font:\n    cjk_fallback:\n      # item comment\n      - A\n\n      - B\n\nother:\n  x: 1\n";
        let patched = patch_font_cjk_fallback(commented, &["C".into()]);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["cjk_fallback"][0].as_str(), Some("C"));
        assert_eq!(parsed["other"]["x"].as_u64(), Some(1));
        assert!(!patched.contains("- A"));

        // Null expresses "reset to default" for optional keys.
        let patched = patch_app_locale(GLOBAL, None);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert!(parsed["app"]["locale"].is_null());
        assert_eq!(parsed["app"]["theme"].as_str(), Some("graphite-dark"));
    }

    #[test]
    fn patch_yaml_path_handles_flow_mapping_header_and_list_insert_inside_block() {
        let yaml = "app:\n  font: {} # inline\nother:\n  x: 1\n";
        let patched = patch_font_mono_size(yaml, 16.0);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["mono_size"].as_f64(), Some(16.0));
        assert_eq!(parsed["other"]["x"].as_u64(), Some(1));
        assert!(patched.contains("# inline"));
        assert!(patched.contains("other:\n  x: 1"));

        // Insertion stays before a following top-level section comment.
        let yaml = "terminal:\n  copy_on_select: false # c\n\n# next section\nworkspace:\n  restore_layout: true\n";
        let patched = patch_terminal_right_click(yaml, RightClickMode::Paste);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["terminal"]["right_click"].as_str(), Some("paste"));
        let comment_idx = patched.find("# next section").unwrap();
        let inserted_idx = patched.find("right_click").unwrap();
        assert!(inserted_idx < comment_idx, "{patched}");
        assert!(patched.contains("copy_on_select: false # c"));
    }


    #[test]
    fn strip_yaml_comments_hides_comments_but_keeps_values() {
        let source = "# header\nschema_version: 1\nid: global\nkind: global\n# section\napp:\n  locale: zh-CN # inline\n  color: '#FF6B6B'\n  note: \"a # b\"\n  tag: foo#bar\n  script: |\n    # shell comment kept\n    echo hi # shell inline kept\n\nworkspace:\n  restore_layout: true # trailing\n# tail\n";
        let stripped = strip_yaml_comments(source);
        assert!(!stripped.contains("header"), "{stripped}");
        assert!(!stripped.contains("section"), "{stripped}");
        assert!(!stripped.contains("# inline"), "{stripped}");
        assert!(!stripped.contains("# trailing"), "{stripped}");
        assert!(!stripped.contains("tail"), "{stripped}");
        assert!(stripped.contains("schema_version: 1"), "{stripped}");
        assert!(stripped.contains("locale: zh-CN"), "{stripped}");
        assert!(stripped.contains("color: '#FF6B6B'"), "{stripped}");
        assert!(stripped.contains("note: \"a # b\""), "{stripped}");
        assert!(stripped.contains("tag: foo#bar"), "{stripped}");
        assert!(stripped.contains("    # shell comment kept"), "{stripped}");
        assert!(stripped.contains("    echo hi # shell inline kept"), "{stripped}");
        assert!(stripped.contains("restore_layout: true"), "{stripped}");
        assert!(stripped.ends_with('\n'));
        assert!(config_text_is_valid(&stripped), "{stripped}");
    }

    #[test]
    fn list_text_and_config_validation_helpers() {
        assert_eq!(
            text_to_list(" a, b\nc，d ,, "),
            vec!["a".to_string(), "b".to_string(), "c".to_string(), "d".to_string()]
        );
        assert_eq!(list_to_text(&["a".into(), "b".into()]), "a, b");
        assert!(config_text_is_valid("id: global\nkind: global\n"));
        assert!(!config_text_is_valid("id: [unclosed\n"));
        assert!(!config_text_is_valid("- just\n- a list\n"));
        assert!(is_valid_secret_ref("secret://mcp/server/token"));
        assert!(!is_valid_secret_ref("secret://mcp/server"));
        assert!(!is_valid_secret_ref("plaintext"));
        assert!(parse_ip_cidr("10.0.0.0/8").is_some());
        assert!(parse_ip_cidr("::1/128").is_some());
        assert!(parse_ip_cidr("10.0.0.0/33").is_none());
        assert!(parse_ip_cidr("nope").is_none());
        assert!(is_valid_host_entry("localhost"));
        assert!(is_valid_host_entry("127.0.0.1:8787"));
        assert!(is_valid_host_entry("[::1]:8080"));
        assert!(!is_valid_host_entry("::1"));
        assert!(is_valid_origin_entry("http://localhost:3000"));
        assert!(is_valid_origin_entry("https://example.com/"));
        assert!(!is_valid_origin_entry("http://localhost:3000/path"));
        assert!(!is_valid_origin_entry("ftp://example.com"));
    }

