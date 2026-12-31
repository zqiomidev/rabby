use super::*;

    fn rule(id: &str, pattern: &str, priority: i64) -> HighlightRule {
        HighlightRule {
            id: id.into(),
            name: None,
            enabled: true,
            match_mode: HighlightMatchMode::Regex,
            case_sensitive: true,
            whole_word: false,
            pattern: pattern.into(),
            scope: HighlightScope::TerminalOutput,
            style: HighlightStyle::default(),
            priority,
            action: HighlightAction::Highlight,
        }
    }

    #[test]
    fn color_parsing_accepts_hex_and_tokens() {
        assert_eq!(
            HighlightColor::parse("#FF6B6B").resolve(),
            Ok(ResolvedHighlightColor::Rgb(255, 107, 107))
        );
        assert_eq!(
            HighlightColor::parse("#f00").resolve(),
            Ok(ResolvedHighlightColor::Rgb(255, 0, 0))
        );
        assert_eq!(
            HighlightColor::parse("token:status.danger").resolve(),
            Ok(ResolvedHighlightColor::Token(TokenKey::StatusDanger))
        );
        assert!(matches!(
            HighlightColor::parse("token:error").resolve(),
            Err(HighlightColorError::UnknownToken(_))
        ));
        assert!(matches!(
            HighlightColor::parse("#GGGGGG").resolve(),
            Err(HighlightColorError::InvalidHex(_))
        ));
        assert!(matches!(
            HighlightColor::parse("red").resolve(),
            Err(HighlightColorError::InvalidFormat(_))
        ));
        let color = HighlightColor::parse("token:accent.primary");
        let json = serde_json::to_string(&color).unwrap();
        assert_eq!(json, "\"token:accent.primary\"");
        let back: HighlightColor = serde_json::from_str(&json).unwrap();
        assert_eq!(back, color);
    }

    #[test]
    fn rule_serde_uses_defaults_and_rejects_unknown_fields() {
        let cfg: HighlightRule = serde_json::from_str(
            r##"{"id":"errors","pattern":"ERROR","style":{"fg":"#FF6B6B"}}"##,
        )
        .unwrap();
        assert!(cfg.enabled);
        assert!(!cfg.case_sensitive);
        assert!(!cfg.whole_word);
        assert_eq!(cfg.scope, HighlightScope::Both);
        assert_eq!(cfg.action, HighlightAction::Highlight);
        assert_eq!(cfg.priority, 0);
        assert_eq!(cfg.style.fg, Some(HighlightColor::Hex("#FF6B6B".into())));
        assert!(serde_json::from_str::<HighlightRule>(
            r#"{"id":"x","pattern":"x","bogus":1}"#
        )
        .is_err());
        assert!(serde_json::from_str::<HighlightStyle>(r##"{"fg":"#fff","bogus":true}"##).is_err());

        // Unknown scope/action survive typed parsing for per-rule diagnostics.
        let loose: HighlightRule = serde_json::from_str(
            r#"{"id":"x","pattern":"x","scope":"mars","action":"flash"}"#,
        )
        .unwrap();
        assert_eq!(loose.scope, HighlightScope::Unknown("mars".into()));
        assert_eq!(loose.action, HighlightAction::Unknown("flash".into()));
        let findings = validate_highlight_rules(&[loose]);
        assert!(findings
            .iter()
            .any(|f| f.kind == HighlightFindingKind::UnknownScope && f.severity == HighlightSeverity::Error));
        assert!(findings
            .iter()
            .any(|f| f.kind == HighlightFindingKind::UnknownAction && f.severity == HighlightSeverity::Error));
    }

    #[test]
    fn validation_reports_each_invalid_rule_without_affecting_others() {
        let mut too_long = rule("long", &"a".repeat(MAX_HIGHLIGHT_PATTERN_LEN + 1), 0);
        too_long.style.bold = Some(true);
        let mut bad_color = rule("color", "ERR", 0);
        bad_color.style.fg = Some(HighlightColor::parse("bogus"));
        let mut bad_bg = rule("bg", "ERR", 0);
        bad_bg.style.bg = Some(HighlightColor::parse("token:nope"));
        let mut alert = rule("alert", "ERR", 0);
        alert.action = HighlightAction::Alert;
        let rules = vec![
            rule("ok", "ERR", 10),
            rule("bad", "(", 0),
            too_long,
            bad_color,
            bad_bg,
            alert,
            rule("", "x", 0),
            rule("ok", "dup", 0),
        ];
        let findings = validate_highlight_rules(&rules);
        let kinds: Vec<HighlightFindingKind> = findings.iter().map(|f| f.kind).collect();
        assert!(kinds.contains(&HighlightFindingKind::InvalidRegex));
        assert!(kinds.contains(&HighlightFindingKind::PatternTooLong));
        assert!(kinds.contains(&HighlightFindingKind::InvalidFg));
        assert!(kinds.contains(&HighlightFindingKind::InvalidBg));
        assert!(kinds.contains(&HighlightFindingKind::EmptyId));
        assert!(kinds.contains(&HighlightFindingKind::DuplicateId));
        let alert_finding = findings
            .iter()
            .find(|f| f.kind == HighlightFindingKind::UnsupportedAction)
            .unwrap();
        assert_eq!(alert_finding.severity, HighlightSeverity::Warning);
        assert!(alert_finding.disables_rule());
        // Diagnostics carry the rule id (except empty id).
        let regex_finding = findings
            .iter()
            .find(|f| f.kind == HighlightFindingKind::InvalidRegex)
            .unwrap();
        assert!(regex_finding.message.contains("'bad'"));
        assert_eq!(regex_finding.field, Some(HighlightField::Pattern));

        // Only the valid `ok` rule survives compilation.
        let set = HighlightRuleSet::compile(&rules, HighlightScopeKind::TerminalOutput);
        assert_eq!(set.len(), 1);
        assert_eq!(set.rules()[0].id, "ok");
    }

    #[test]
    fn empty_pattern_is_reported() {
        let findings = validate_highlight_rules(&[rule("empty", "", 0)]);
        assert!(findings
            .iter()
            .any(|f| f.kind == HighlightFindingKind::EmptyPattern));
    }

    #[test]
    fn priority_order_and_first_match_wins_without_stacking() {
        let high = HighlightRule {
            style: HighlightStyle { bold: Some(true), ..Default::default() },
            ..rule("high", "bc", 100)
        };
        let low = HighlightRule {
            style: HighlightStyle { underline: Some(true), ..Default::default() },
            ..rule("low", "abcd", 10)
        };
        let set = HighlightRuleSet::compile(&[low, high], HighlightScopeKind::TerminalOutput);
        // sorted: high (bc) first then low (abcd)
        assert_eq!(set.rules()[0].id, "high");
        assert_eq!(set.rules()[1].id, "low");
        let spans = set.match_line("xabcdx");
        assert_eq!(
            spans,
            vec![
                TextHighlightSpan { start: 1, end: 2, rule: 1 },
                TextHighlightSpan { start: 2, end: 4, rule: 0 },
                TextHighlightSpan { start: 4, end: 5, rule: 1 },
            ]
        );
    }

    #[test]
    fn equal_priority_keeps_configuration_order() {
        let first = rule("first", "ab", 5);
        let second = rule("second", "bc", 5);
        let set = HighlightRuleSet::compile(&[first, second], HighlightScopeKind::TerminalOutput);
        assert_eq!(set.rules()[0].id, "first");
        let spans = set.match_line("abc");
        // first claims 'a','b'; second only fills 'c'.
        assert_eq!(
            spans,
            vec![
                TextHighlightSpan { start: 0, end: 2, rule: 0 },
                TextHighlightSpan { start: 2, end: 3, rule: 1 },
            ]
        );
    }

    #[test]
    fn scope_filtering_skips_out_of_scope_rules() {
        let mut term = rule("term", "ERR", 0);
        term.scope = HighlightScope::TerminalOutput;
        let mut both = rule("both", "ERR", 0);
        both.scope = HighlightScope::Both;
        let mut app = rule("app", "ERR", 0);
        app.scope = HighlightScope::AppLog;
        let rules = [term, both, app];
        let term_set = HighlightRuleSet::compile(&rules, HighlightScopeKind::TerminalOutput);
        assert_eq!(term_set.len(), 2);
        let app_set = HighlightRuleSet::compile(&rules, HighlightScopeKind::AppLog);
        assert_eq!(app_set.len(), 2);
        assert!(app_set.rules().iter().all(|r| r.scope.applies_to(HighlightScopeKind::AppLog)));
    }

    #[test]
    fn disabled_rules_are_skipped_and_zero_length_matches_ignored() {
        let mut off = rule("off", "ERR", 100);
        off.enabled = false;
        let zero = rule("zero", "^", 0);
        let set = HighlightRuleSet::compile(&[off, zero], HighlightScopeKind::TerminalOutput);
        assert_eq!(set.len(), 1);
        assert_eq!(set.match_line("ERR").len(), 0);
    }

    #[test]
    fn unicode_patterns_match_whole_characters() {
        let set = HighlightRuleSet::compile(
            &[rule("cjk", "错误|警告", 0)],
            HighlightScopeKind::TerminalOutput,
        );
        let spans = set.match_line("前缀错误后缀");
        assert_eq!(spans.len(), 1);
        assert_eq!(&"前缀错误后缀"[spans[0].start..spans[0].end], "错误");
    }

    #[test]
    fn cache_reuses_compiled_rules_and_invalidates_on_hot_update() {
        let rules = vec![rule("errors", "ERR", 10)];
        let mut cache = HighlightRuleCache::new();
        let first = cache.get(&rules, HighlightScopeKind::TerminalOutput);
        let second = cache.get(&rules, HighlightScopeKind::TerminalOutput);
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        assert!(cache.is_cached());

        // Different scope recompiles.
        let app = cache.get(&rules, HighlightScopeKind::AppLog);
        assert!(!std::sync::Arc::ptr_eq(&first, &app));
        assert_eq!(app.scope(), HighlightScopeKind::AppLog);

        // Hot update changes fingerprint -> recompiles new rules.
        let updated = vec![rule("errors", "ERR|WARN", 10)];
        let third = cache.get(&updated, HighlightScopeKind::TerminalOutput);
        assert!(!std::sync::Arc::ptr_eq(&first, &third));
        assert_eq!(third.len(), 1);

        cache.invalidate();
        assert!(!cache.is_cached());
    }

    #[test]
    fn builtin_default_rules_cover_issue_32_set_and_precedence() {
        let rules = default_highlight_rules();
        assert_eq!(rules.len(), 8);
        let ids: Vec<&str> = rules.iter().map(|r| r.id.as_str()).collect();
        for expected in ["ipv4", "version", "error", "warn", "info", "debug", "timestamp", "hex"] {
            assert!(ids.contains(&expected), "missing {expected}");
        }
        let set = HighlightRuleSet::compile(&rules, HighlightScopeKind::TerminalOutput);
        assert_eq!(set.len(), 8);
        let spans = set.match_line("192.168.1.1");
        assert_eq!(spans.len(), 1);
        assert_eq!(set.rules()[spans[0].rule].id, "ipv4");
        // ERROR/WARN/INFO/DEBUG are case-insensitive by default.
        let spans = set.match_line("error warn info debug");
        let matched: Vec<&str> = spans.iter().map(|s| set.rules()[s.rule].id.as_str()).collect();
        assert_eq!(matched, vec!["error", "warn", "info", "debug"]);
        assert!(!set.match_line("0x1a2B").is_empty());
        assert!(!set.match_line("2026-12-31 12:34:56").is_empty());
    }

    #[test]
    fn unsafe_regex_shapes_are_rejected_with_hint() {
        for unsafe_pattern in ["(a+)+", r"(w+)*", "(?:a+){2,}", "(a|aa)+", "(a?)+"] {
            assert!(
                unsafe_regex_reason(unsafe_pattern).is_some(),
                "expected unsafe: {unsafe_pattern}"
            );
            let err = compile_highlight_pattern_for_options(
                unsafe_pattern,
                HighlightMatchMode::Regex,
                false,
                false,
            )
            .unwrap_err();
            assert!(matches!(err, HighlightPatternError::Unsafe(_)));
        }
        for safe in [
            r"d+",
            r"(?:25[0-5]|2[0-4]d).(?:1dd)",
            "(?:24[0-9]|25[0-5]){3}",
            "(a+)?",
        ] {
            assert!(unsafe_regex_reason(safe).is_none(), "false positive: {safe}");
            assert!(compile_highlight_pattern_for_options(
                safe,
                HighlightMatchMode::Regex,
                false,
                false
            )
            .is_ok());
        }
        let mut bad = rule("bad", "(a+)+", 0);
        bad.match_mode = HighlightMatchMode::Regex;
        let findings = validate_highlight_rules(&[bad]);
        assert!(findings.iter().any(|f| f.kind == HighlightFindingKind::UnsafeRegex));
    }

    #[test]
    fn rule_case_sensitivity_and_literal_whole_word_options() {
        let mut insensitive = rule("ci", "error", 0);
        insensitive.match_mode = HighlightMatchMode::Literal;
        insensitive.case_sensitive = false;
        let set = HighlightRuleSet::compile(&[insensitive], HighlightScopeKind::TerminalOutput);
        assert_eq!(set.match_line("ERRor").len(), 1);

        let mut sensitive = rule("cs", "error", 0);
        sensitive.match_mode = HighlightMatchMode::Literal;
        sensitive.case_sensitive = true;
        let set = HighlightRuleSet::compile(&[sensitive], HighlightScopeKind::TerminalOutput);
        assert!(set.match_line("ERRor").is_empty());
        assert_eq!(set.match_line("error").len(), 1);

        let mut word = rule("word", "cat", 0);
        word.match_mode = HighlightMatchMode::Literal;
        word.whole_word = true;
        let set = HighlightRuleSet::compile(&[word], HighlightScopeKind::TerminalOutput);
        assert_eq!(set.match_line("a cat!").len(), 1);
        assert!(set.match_line("concatenate").is_empty());

        let mut literal = rule("lit", "a.b[0]", 0);
        literal.match_mode = HighlightMatchMode::Literal;
        let set = HighlightRuleSet::compile(&[literal], HighlightScopeKind::TerminalOutput);
        assert_eq!(set.match_line("x a.b[0] y").len(), 1);
        assert!(set.match_line("x axb0 y").is_empty());
    }

    #[test]
    fn long_segments_skip_regex_and_window_literal_rules() {
        let mut text = "a".repeat(2100);
        text.push_str("ERROR");
        let mut re = rule("re", "ERROR", 0);
        re.match_mode = HighlightMatchMode::Regex;
        let set = HighlightRuleSet::compile(&[re], HighlightScopeKind::TerminalOutput);
        assert!(set.match_line(&text).is_empty());

        let mut lit = rule("lit", "ERROR", 0);
        lit.match_mode = HighlightMatchMode::Literal;
        let set = HighlightRuleSet::compile(&[lit], HighlightScopeKind::TerminalOutput);
        let spans = set.match_line(&text);
        assert_eq!(spans.len(), 1);
        assert_eq!(&text[spans[0].start..spans[0].end], "ERROR");
    }
