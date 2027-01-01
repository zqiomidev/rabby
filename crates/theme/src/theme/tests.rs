use super::*;

#[test]
fn builtin_themes_resolve_and_match_docs() {
    let registry = ThemeRegistry::with_builtins();
    assert_eq!(registry.ids(), vec!["graphite-dark", "paper-light"]);

    let dark = registry.resolve("graphite-dark").unwrap();
    assert_eq!(dark.mode, ThemeMode::Dark);
    assert_eq!(dark.token(TokenKey::BgCanvas), "#16181C".parse().unwrap());
    assert_eq!(dark.token(TokenKey::BgCard), "#22262D".parse().unwrap());
    assert_eq!(dark.token(TokenKey::BgCard), dark.token(TokenKey::BgElevated));
    assert_eq!(dark.token(TokenKey::BgTerminal), "#131518".parse().unwrap());
    assert_eq!(dark.token(TokenKey::FocusRing), "#5B8FE6".parse().unwrap());
    assert_eq!(dark.token(TokenKey::TabSelectedIndicator), "#528F70".parse().unwrap());
    assert_eq!(dark.token(TokenKey::SyntaxSecret), "#D19A66".parse().unwrap());
    assert_eq!(dark.ansi.black, "#15161E".parse().unwrap());
    assert_eq!(dark.ansi.bright_white, "#C0CAF5".parse().unwrap());
    assert_eq!(dark.ansi.get(0), Some(dark.ansi.black));
    assert_eq!(dark.ansi.get(15), Some(dark.ansi.bright_white));
    assert_eq!(dark.ansi.get(16), None);

    let light = registry.resolve("paper-light").unwrap();
    assert_eq!(light.mode, ThemeMode::Light);
    assert_eq!(light.token(TokenKey::BgCanvas), "#F4F3EF".parse().unwrap());
    assert_eq!(light.token(TokenKey::BgCard), "#FFFFFF".parse().unwrap());
    assert_eq!(light.token(TokenKey::BgCard), light.token(TokenKey::BgElevated));
    assert_eq!(light.token(TokenKey::TextPrimary), "#20242A".parse().unwrap());
    assert_eq!(light.token(TokenKey::TabSelectedIndicator), "#2F7D4F".parse().unwrap());
    assert_eq!(light.ansi.red, "#C0344C".parse().unwrap());
    assert_eq!(light.ansi.bright_white, "#F4F3EF".parse().unwrap());
}

#[test]
fn builtin_themes_meet_wcag_body_contrast() {
    let registry = ThemeRegistry::with_builtins();
    for id in ["graphite-dark", "paper-light"] {
        let theme = registry.resolve(id).unwrap();
        let fg = theme.token(TokenKey::TextPrimary);
        for bg in [TokenKey::BgCanvas, TokenKey::BgSurface, TokenKey::BgTerminal] {
            let ratio = fg.contrast_ratio(theme.token(bg));
            assert!(ratio >= 4.5, "{id}: text.primary vs {} = {ratio:.2}", bg.as_str());
        }
        let secondary = theme.token(TokenKey::TextSecondary);
        for bg in [TokenKey::BgCanvas, TokenKey::BgSurface, TokenKey::BgTerminal] {
            let ratio = secondary.contrast_ratio(theme.token(bg));
            assert!(ratio >= 4.5, "{id}: text.secondary vs {} = {ratio:.2}", bg.as_str());
        }
        // Active tab is distinguished by color tokens only (bg.active surface +
        // text.primary vs bg.canvas + text.secondary); keep the surface
        // distinct and primary text readable across every built-in theme.
        let active_bg = theme.token(TokenKey::BgActive);
        let canvas = theme.token(TokenKey::BgCanvas);
        assert_ne!(active_bg, canvas, "{id}: bg.active equals bg.canvas");
        let active_text = theme.token(TokenKey::TextPrimary).contrast_ratio(active_bg);
        assert!(
            active_text >= 4.5,
            "{id}: active tab text/background contrast = {active_text:.2}"
        );
        // Non-text UI focus indicator needs >= 3:1 against adjacent surfaces.
        let ring = theme.token(TokenKey::FocusRing);
        for bg in [TokenKey::BgCanvas, TokenKey::BgSurface, TokenKey::BgTerminal] {
            let ratio = ring.contrast_ratio(theme.token(bg));
            assert!(ratio >= 3.0, "{id}: focus.ring vs {} = {ratio:.2}", bg.as_str());
        }
    }
}

#[test]
fn unknown_token_is_rejected() {
    let yaml = r##"
schema_version: 1
id: bad
kind: theme
name: Bad
mode: dark
tokens:
  bg.canvass: "#000000"
"##;
    let err = ThemeDef::from_yaml(yaml).unwrap_err();
    assert!(matches!(err, ThemeError::UnknownToken(name) if name == "bg.canvass"));
}

#[test]
fn unknown_ansi_color_is_rejected() {
    let yaml = r##"
schema_version: 1
id: bad
kind: theme
name: Bad
mode: dark
ansi:
  bright_purple: "#123456"
"##;
    let err = ThemeDef::from_yaml(yaml).unwrap_err();
    assert!(matches!(err, ThemeError::UnknownAnsiColor(name) if name == "bright_purple"));
}

#[test]
fn icon_palette_is_optional_and_merges_through_extends() {
    let mut registry = ThemeRegistry::with_builtins();
    // Built-in themes declare no `icons:` section; missing keys fall back to
    // the built-in palette in the GUI.
    assert!(registry.resolve("graphite-dark").unwrap().icons.is_empty());

    let base = r##"
schema_version: 1
id: icon-base
kind: theme
name: Icon Base
mode: dark
extends: graphite-dark
icons:
  shell.git_bash: "#AA1111"
  shell.ssh: "#22AA22"
  icon.foreground: "#FFFFFF"
"##;
    registry.register_yaml(base).unwrap();
    let child = r##"
schema_version: 1
id: icon-child
kind: theme
name: Icon Child
mode: dark
extends: icon-base
icons:
  shell.ssh: "#00AAFF"
  shell.cmd: "#123456"
"##;
    registry.register_yaml(child).unwrap();
    let resolved = registry.resolve("icon-child").unwrap();
    assert_eq!(resolved.icons[&IconKey::ShellGitBash], "#AA1111".parse().unwrap());
    assert_eq!(resolved.icons[&IconKey::ShellSsh], "#00AAFF".parse().unwrap());
    assert_eq!(resolved.icons[&IconKey::ShellCmd], "#123456".parse().unwrap());
    assert_eq!(resolved.icons[&IconKey::IconForeground], "#FFFFFF".parse().unwrap());
    assert_eq!(resolved.icons.len(), 4);
}

#[test]
fn unknown_icon_key_is_rejected() {
    let yaml = r##"
schema_version: 1
id: bad
kind: theme
name: Bad
mode: dark
icons:
  shell.unknown: "#123456"
"##;
    let err = ThemeDef::from_yaml(yaml).unwrap_err();
    assert!(matches!(err, ThemeError::UnknownIconKey(name) if name == "shell.unknown"));
}

#[test]
fn missing_required_tokens_fail_resolution() {
    let mut registry = ThemeRegistry::with_builtins();
    let yaml = r##"
schema_version: 1
id: partial
kind: theme
name: Partial
mode: dark
tokens:
  bg.canvas: "#000000"
"##;
    let id = registry.register_yaml(yaml).unwrap();
    let err = registry.resolve(&id).unwrap_err();
    assert!(matches!(err, ThemeError::MissingToken(TokenKey::BgSurface)), "unexpected: {err:?}");
}

#[test]
fn inheritance_deep_merges_tokens_and_ansi() {
    let mut registry = ThemeRegistry::with_builtins();
    let child = r##"
schema_version: 1
id: graphite-iced
kind: theme
name: Graphite Iced
mode: dark
extends: graphite-dark
tokens:
  accent.primary: "#88CCFF"
ansi:
  blue: "#88CCFF"
"##;
    registry.register_yaml(child).unwrap();
    let resolved = registry.resolve("graphite-iced").unwrap();
    assert_eq!(resolved.token(TokenKey::AccentPrimary), "#88CCFF".parse().unwrap());
    assert_eq!(resolved.token(TokenKey::BgCanvas), "#16181C".parse().unwrap());
    assert_eq!(resolved.ansi.blue, "#88CCFF".parse().unwrap());
    assert_eq!(resolved.ansi.red, "#F7768E".parse().unwrap());
    resolved.validate_required().unwrap();
}

#[test]
fn inheritance_cycle_and_missing_parent_are_detected() {
    let mut registry = ThemeRegistry::with_builtins();
    registry
        .register_yaml(
            r##"
schema_version: 1
id: a
kind: theme
name: A
mode: dark
extends: b
"##,
        )
        .unwrap();
    registry
        .register_yaml(
            r##"
schema_version: 1
id: b
kind: theme
name: B
mode: dark
extends: a
"##,
        )
        .unwrap();
    assert!(matches!(registry.resolve("a"), Err(ThemeError::InheritanceCycle(_))));
    assert!(matches!(registry.resolve("nope"), Err(ThemeError::MissingParent(_))));
}

#[test]
fn builtin_themes_carry_full_default_metrics_matching_docs_12() {
    let registry = ThemeRegistry::with_builtins();
    for id in ["graphite-dark", "paper-light"] {
        let theme = registry.resolve(id).unwrap();
        for key in MetricsKey::ALL {
            assert_eq!(theme.metric(key), key.default_value(), "{id}: {}", key.as_str());
            assert_eq!(theme.metrics.get(&key), Some(&key.default_value()), "{id}: {}", key.as_str());
        }
        assert_eq!(theme.metrics.len(), MetricsKey::ALL.len());
        // The docs/12 §2.1 baseline table.
        assert_eq!(theme.metric(MetricsKey::IconSizeNav), 24.0);
        assert_eq!(theme.metric(MetricsKey::IconSizeInline), 16.0);
        assert_eq!(theme.metric(MetricsKey::IconSizeNavItem), 20.0);
        assert_eq!(theme.metric(MetricsKey::NavItemHeight), 42.0);
        assert_eq!(theme.metric(MetricsKey::ControlHeight), 36.0);
        assert_eq!(theme.metric(MetricsKey::RowMinHeight), 54.0);
        assert_eq!(theme.metric(MetricsKey::ContentMaxWidth), 680.0);
        assert_eq!(theme.metric(MetricsKey::NavWidth), 200.0);
        assert_eq!(theme.metric(MetricsKey::CardPaddingX), 20.0);
        assert_eq!(theme.metric(MetricsKey::CardPaddingY), 8.0);
        assert_eq!(theme.metric(MetricsKey::CardGap), 20.0);
        assert_eq!(theme.metric(MetricsKey::RadiusSm), 6.0);
        assert_eq!(theme.metric(MetricsKey::RadiusMd), 8.0);
        assert_eq!(theme.metric(MetricsKey::RadiusLg), 12.0);
        assert_eq!(theme.metric(MetricsKey::SpaceSm), 8.0);
        assert_eq!(theme.metric(MetricsKey::SpaceMd), 16.0);
        assert_eq!(theme.metric(MetricsKey::SpaceLg), 24.0);
        assert_eq!(theme.metric(MetricsKey::SpaceXl), 32.0);
        assert_eq!(theme.metric(MetricsKey::TextBody), 14.0);
        assert_eq!(theme.metric(MetricsKey::TextDesc), 13.0);
        assert_eq!(theme.metric(MetricsKey::TextTitle), 24.0);
    }
    // Built-in YAML must spell out every default metric (not rely on fallback).
    for yaml in [GRAPHITE_DARK_YAML, PAPER_LIGHT_YAML] {
        let def = ThemeDef::from_yaml(yaml).unwrap();
        assert_eq!(def.metrics.len(), MetricsKey::ALL.len());
        for key in MetricsKey::ALL {
            assert_eq!(def.metrics.get(&key), Some(&key.default_value()), "{}", key.as_str());
        }
    }
}

#[test]
fn metrics_parse_merge_and_fall_back_to_defaults() {
    let mut registry = ThemeRegistry::with_builtins();
    // A theme Profile without `metrics:` inherits the full default set.
    let plain = r##"
schema_version: 1
id: plain-theme
kind: theme
name: Plain
mode: dark
extends: graphite-dark
tokens:
  accent.primary: "#112233"
"##;
    registry.register_yaml(plain).unwrap();
    let resolved_plain = registry.resolve("plain-theme").unwrap();
    assert_eq!(resolved_plain.metric(MetricsKey::ControlHeight), 36.0);
    assert_eq!(resolved_plain.metric(MetricsKey::RadiusLg), 12.0);
    assert_eq!(resolved_plain.metric(MetricsKey::IconSizeNav), 24.0);
    assert_eq!(resolved_plain.metric(MetricsKey::IconSizeInline), 16.0);
    assert_eq!(resolved_plain.metric(MetricsKey::IconSizeNavItem), 20.0);

    let parent = r##"
schema_version: 1
id: metric-parent
kind: theme
name: Metric Parent
mode: dark
extends: graphite-dark
metrics:
  control.height: 40
  radius.lg: 14
  space.md: 18
"##;
    registry.register_yaml(parent).unwrap();
    let child = r##"
schema_version: 1
id: metric-child
kind: theme
name: Metric Child
mode: dark
extends: metric-parent
metrics:
  radius.lg: 16
  card.gap: 28
"##;
    registry.register_yaml(child).unwrap();
    let resolved = registry.resolve("metric-child").unwrap();
    // Child overrides parent, parent overrides built-in/default.
    assert_eq!(resolved.metric(MetricsKey::RadiusLg), 16.0);
    assert_eq!(resolved.metric(MetricsKey::ControlHeight), 40.0);
    assert_eq!(resolved.metric(MetricsKey::SpaceMd), 18.0);
    assert_eq!(resolved.metric(MetricsKey::CardGap), 28.0);
    // Missing keys fall back to defaults.
    assert_eq!(resolved.metric(MetricsKey::RowMinHeight), 54.0);
    assert_eq!(resolved.metric(MetricsKey::TextBody), 14.0);
    // Decimal values are accepted.
    let decimal = r##"
schema_version: 1
id: metric-decimal
kind: theme
name: Metric Decimal
mode: dark
extends: graphite-dark
metrics:
  overlay.dim_alpha: 0.6
"##;
    registry.register_yaml(decimal).unwrap();
    assert_eq!(registry.resolve("metric-decimal").unwrap().metric(MetricsKey::OverlayDimAlpha), 0.6);
}

#[test]
fn metrics_unknown_key_and_invalid_values_are_rejected() {
    let unknown = r##"
schema_version: 1
id: bad-metric
kind: theme
name: Bad
mode: dark
metrics:
  control.hieght: 36
"##;
    assert!(matches!(
        ThemeDef::from_yaml(unknown),
        Err(ThemeError::UnknownMetric(name)) if name == "control.hieght"
    ));

    for (metric_key, value, expect_min) in [
        ("icon.size.nav", "-4", false),
        ("icon.size.nav", "0", false),
        ("icon.size.nav", "\"36\"", false),
        ("icon.size.nav", "true", false),
        ("icon.size.nav", ".nan", false),
        ("icon.size.nav", ".inf", false),
        ("icon.size.nav", "20", true),
        ("icon.size.inline", "12", true),
        ("icon.size.inline", "0", false),
        ("icon.size.nav_item", "12", true),
        ("icon.size.nav_item", "0", false),
    ] {
        let yaml = format!(
            "schema_version: 1\nid: bad-metric\nkind: theme\nname: Bad\nmode: dark\nmetrics:\n  {metric_key}: {value}\n"
        );
        let err = ThemeDef::from_yaml(&yaml).unwrap_err();
        if expect_min {
            assert!(
                matches!(err, ThemeError::MetricBelowMinimum { .. }),
                "{metric_key}={value}: {err:?}"
            );
        } else {
            assert!(
                matches!(err, ThemeError::InvalidMetricValue { .. }),
                "{metric_key}={value}: {err:?}"
            );
        }
    }

    let alpha = "schema_version: 1\nid: bad-alpha\nkind: theme\nname: Bad\nmode: dark\nmetrics:\n  overlay.dim_alpha: 1.5\n";
    assert!(matches!(ThemeDef::from_yaml(alpha), Err(ThemeError::MetricAboveMaximum { .. })));

    let non_mapping = "schema_version: 1\nid: bad-metrics\nkind: theme\nname: Bad\nmode: dark\nmetrics:\n  - 36\n";
    assert!(matches!(ThemeDef::from_yaml(non_mapping), Err(ThemeError::InvalidMetricValue { .. })));
}

#[test]
fn bg_card_inherits_and_overrides_like_other_tokens() {
    let mut registry = ThemeRegistry::with_builtins();
    let child = r##"
schema_version: 1
id: card-child
kind: theme
name: Card Child
mode: dark
extends: graphite-dark
tokens:
  bg.card: "#242424"
"##;
    registry.register_yaml(child).unwrap();
    let resolved = registry.resolve("card-child").unwrap();
    assert_eq!(resolved.token(TokenKey::BgCard), "#242424".parse().unwrap());
    // Other bg tokens are inherited from the parent.
    assert_eq!(resolved.token(TokenKey::BgElevated), "#22262D".parse().unwrap());
}

#[test]
fn resolved_theme_round_trips_current_format_and_requires_full_maps() {
    let registry = ThemeRegistry::with_builtins();
    let resolved = registry.resolve("graphite-dark").unwrap();
    let encoded = serde_yaml::to_string(&resolved).unwrap();
    assert!(encoded.contains("metrics:"), "current format serializes the full metrics map");
    assert!(encoded.contains("icons:"), "current format serializes the icons map even when empty");
    let back: ResolvedTheme = serde_yaml::from_str(&encoded).unwrap();
    assert_eq!(back, resolved);

    // Deserialization only accepts the current format: missing `metrics` or
    // `icons` is a hard error (no defaults/fallback).
    let mut value = serde_yaml::to_value(&resolved).unwrap();
    value.as_mapping_mut().unwrap().remove("metrics");
    assert!(serde_yaml::from_value::<ResolvedTheme>(value).is_err());

    let mut value = serde_yaml::to_value(&resolved).unwrap();
    value.as_mapping_mut().unwrap().remove("icons");
    assert!(serde_yaml::from_value::<ResolvedTheme>(value).is_err());

    // A partial metrics map deserializes structurally but fails validation.
    let mut value = serde_yaml::to_value(&resolved).unwrap();
    value
        .as_mapping_mut()
        .unwrap()
        .insert("metrics".into(), serde_yaml::Value::Mapping(Default::default()));
    let partial: ResolvedTheme = serde_yaml::from_value(value).unwrap();
    assert!(matches!(partial.validate_required(), Err(ThemeError::MissingMetric(_))));
}

#[test]
fn invalid_kind_version_and_color_are_rejected() {
    assert!(matches!(
        ThemeDef::from_yaml("kind: terminal\nschema_version: 1\nid: x\nname: X\nmode: dark\n"),
        Err(ThemeError::InvalidKind(_))
    ));
    assert!(matches!(
        ThemeDef::from_yaml("kind: theme\nschema_version: 2\nid: x\nname: X\nmode: dark\n"),
        Err(ThemeError::UnsupportedSchemaVersion(2))
    ));
    assert!(matches!(
        ThemeDef::from_yaml("kind: theme\nschema_version: 1\nid: x\nname: X\nmode: dark\ntokens:\n  bg.canvas: not-a-color\n"),
        Err(ThemeError::InvalidColor(_))
    ));
}
