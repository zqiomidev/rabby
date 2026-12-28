use super::super::*;
use dotterm_theme::{Color, MetricsKey, ThemeRegistry, TokenKey};
use std::collections::HashSet;
use std::path::Path;

fn registry() -> ThemeRegistry {
    ThemeRegistry::with_builtins()
}

#[test]
fn dotterm_theme_yaml_extends_builtin_and_infers_missing_mode() {
    let yaml = r##"
schema_version: 1
id: ocean-breeze
kind: theme
name: Ocean Breeze
extends: graphite-dark
tokens:
  bg.canvas: "#0A1018"
  accent.primary: "#4FC3F7"
ansi:
  blue: "#4FC3F7"
icons:
  shell.ssh: "#2F855A"
metrics:
  radius.lg: 14
  overlay.dim_alpha: 0.5
"##;
    let prepared =
        parse_theme_import(yaml, "ocean-breeze", ThemeImportFormat::Yaml, &registry()).unwrap();
    assert_eq!(prepared.id, "ocean-breeze");
    assert_eq!(prepared.name, "Ocean Breeze");
    assert_eq!(prepared.mode, dotterm_theme::ThemeMode::Dark);
    assert_eq!(
        prepared.resolved.token(TokenKey::BgCanvas),
        Color::rgb(0x0A, 0x10, 0x18)
    );
    // Inherited tokens still resolve from the parent.
    assert_eq!(
        prepared.resolved.token(TokenKey::BgSurface),
        registry().resolve("graphite-dark").unwrap().token(TokenKey::BgSurface)
    );
    assert_eq!(prepared.resolved.metric(MetricsKey::RadiusLg), 14.0);
    let out = prepared.yaml();
    assert!(out.contains("mode: dark"));
    assert!(out.contains("extends: graphite-dark"));
    // Canonical output parses back and resolves cleanly.
    let def = dotterm_theme::ThemeDef::from_yaml(&out).unwrap();
    assert_eq!(def.id, "ocean-breeze");
    let mut temp = registry();
    temp.register(def).unwrap();
    temp.resolve("ocean-breeze").unwrap();
}

#[test]
fn dotterm_theme_yaml_accepts_single_parent_list_and_explicit_light_mode() {
    let yaml = r##"
schema_version: 1
id: paper-muted
kind: theme
name: Paper Muted
mode: light
extends: [paper-light]
tokens:
  bg.canvas: "#F7F5F0"
"##;
    let prepared = parse_theme_import(yaml, "paper-muted", ThemeImportFormat::Yaml, &registry()).unwrap();
    assert_eq!(prepared.mode, dotterm_theme::ThemeMode::Light);
    // Missing mode inherits the parent theme mode.
    let child = r##"
schema_version: 1
id: paper-child
kind: theme
name: Paper Child
extends: paper-light
tokens:
  accent.primary: "#112233"
"##;
    let prepared = parse_theme_import(child, "paper-child", ThemeImportFormat::Yaml, &registry()).unwrap();
    assert_eq!(prepared.mode, dotterm_theme::ThemeMode::Light);
}

#[test]
fn dotterm_theme_yaml_rejects_unknown_top_level_fields_and_missing_required_fields() {
    let reg = registry();
    for (yaml, expect_unknown) in [
        (
            "schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\nextends: graphite-dark\nextra: 1\n",
            "extra",
        ),
        (
            "schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\nextends: graphite-dark\nscheme: foo\n",
            "scheme",
        ),
    ] {
        let err = parse_theme_import(yaml, "x", ThemeImportFormat::Yaml, &reg).unwrap_err();
        assert_eq!(err, ThemeImportError::UnknownField(expect_unknown.to_string()));
    }
    assert_eq!(
        parse_theme_import("kind: theme\nid: x\nname: X\nmode: dark\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::MissingField("schema_version".into())
    );
    assert_eq!(
        parse_theme_import("schema_version: 1\nkind: theme\nname: X\nmode: dark\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::MissingField("id".into())
    );
    assert!(matches!(
        parse_theme_import("schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::MissingToken(_)
    ));
}

#[test]
fn dotterm_theme_yaml_validation_rejects_invalid_values() {
    let reg = registry();
    let base = |extra: &str| {
        format!(
            "schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\nextends: graphite-dark\n{extra}"
        )
    };
    assert_eq!(
        parse_theme_import(&base("tokens:\n  bg.canvass: \"#000000\"\n"), "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::UnknownToken("bg.canvass".into())
    );
    assert_eq!(
        parse_theme_import(&base("ansi:\n  bright_purple: \"#123456\"\n"), "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::UnknownAnsi("bright_purple".into())
    );
    assert_eq!(
        parse_theme_import(&base("icons:\n  shell.unknown: \"#123456\"\n"), "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::UnknownIcon("shell.unknown".into())
    );
    assert_eq!(
        parse_theme_import(&base("metrics:\n  control.hieght: 36\n"), "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::UnknownMetric("control.hieght".into())
    );
    assert_eq!(
        parse_theme_import(&base("metrics:\n  icon.size.nav: 20\n"), "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidMetric("icon.size.nav: 20 < 24".into())
    );
    assert_eq!(
        parse_theme_import(&base("tokens:\n  bg.canvas: not-a-color\n"), "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidColor("not-a-color".into())
    );
    assert_eq!(
        parse_theme_import("schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\nextends: [graphite-dark, paper-light]\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidTheme("extends must be a single parent theme id".into())
    );
    assert_eq!(
        parse_theme_import("schema_version: 2\nid: x\nkind: theme\nname: X\nmode: dark\nextends: graphite-dark\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::UnsupportedSchemaVersion(2)
    );
    assert_eq!(
        parse_theme_import("schema_version: 1\nid: bad id\nkind: theme\nname: X\nmode: dark\nextends: graphite-dark\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidId("bad id".into())
    );
    assert_eq!(
        parse_theme_import("schema_version: 1\nid: x\nkind: theme\nname: X\nmode: neon\nextends: graphite-dark\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidMode("neon".into())
    );
    // Standalone theme missing required tokens/ANSI colors.
    let missing_ansi = "schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\ntokens: {}\n";
    let err = parse_theme_import(missing_ansi, "x", ThemeImportFormat::Yaml, &reg).unwrap_err();
    assert!(matches!(err, ThemeImportError::MissingToken(_) | ThemeImportError::MissingAnsi(_)), "{err:?}");
    // Unknown parent / cycle.
    assert_eq!(
        parse_theme_import("schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\nextends: nope\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::MissingParent("nope".into())
    );
    assert_eq!(
        parse_theme_import("schema_version: 1\nid: x\nkind: theme\nname: X\nmode: dark\nextends: x\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InheritanceCycle("x".into())
    );
    // Non-theme kind and missing kind.
    assert_eq!(
        parse_theme_import("schema_version: 1\nid: x\nkind: terminal\nname: X\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidKind("terminal".into())
    );
    assert_eq!(
        parse_theme_import("schema_version: 1\nid: x\nname: X\ntokens: {}\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::MissingKind
    );
}

#[test]
fn windows_terminal_json_scheme_converts_to_valid_dotterm_theme() {
    let json = r##"{
      "name": "Campbell",
      "background": "#0C0C0C",
      "foreground": "#CCCCCC",
      "cursorColor": "#FFFFFF",
      "selectionBackground": "#FFFFFF",
      "black": "#0C0C0C",
      "red": "#C50F1F",
      "green": "#13A10E",
      "yellow": "#C19C00",
      "blue": "#0037DA",
      "magenta": "#881798",
      "cyan": "#3A96DD",
      "white": "#CCCCCC",
      "brightBlack": "#767676",
      "brightRed": "#E74856",
      "brightGreen": "#16C60C",
      "brightYellow": "#F9F1A5",
      "brightBlue": "#3B78FF",
      "brightMagenta": "#B4009E",
      "brightCyan": "#61D6D6",
      "brightWhite": "#F2F2F2"
    }"##;
    let prepared =
        parse_theme_import(json, "campbell", ThemeImportFormat::Json, &registry()).unwrap();
    assert_eq!(prepared.id, "campbell");
    assert_eq!(prepared.name, "Campbell");
    assert_eq!(prepared.mode, dotterm_theme::ThemeMode::Dark);
    assert_eq!(
        prepared.resolved.token(TokenKey::BgTerminal),
        Color::rgb(0x0C, 0x0C, 0x0C)
    );
    assert_eq!(
        prepared.resolved.token(TokenKey::TextPrimary),
        Color::rgb(0xCC, 0xCC, 0xCC)
    );
    assert_eq!(
        prepared.resolved.token(TokenKey::AccentPrimary),
        Color::rgb(0xFF, 0xFF, 0xFF)
    );
    assert_eq!(
        prepared.resolved.token(TokenKey::BgSelection),
        Color::rgb(0xFF, 0xFF, 0xFF)
    );
    assert_eq!(prepared.resolved.ansi.red, Color::rgb(0xC5, 0x0F, 0x1F));
    assert_eq!(prepared.resolved.ansi.bright_white, Color::rgb(0xF2, 0xF2, 0xF2));
    assert_eq!(
        prepared.resolved.token(TokenKey::StatusDanger),
        Color::rgb(0xC5, 0x0F, 0x1F)
    );
    // Standalone output contains complete tokens + ANSI maps.
    let out = prepared.yaml();
    let def = dotterm_theme::ThemeDef::from_yaml(&out).unwrap();
    assert_eq!(def.tokens.len(), TokenKey::ALL.len());
    assert_eq!(def.ansi.len(), 16);
}

#[test]
fn tabby_yaml_colors_mapping_converts_and_light_mode_is_detected() {
    let yaml = r##"
name: Paper Tabby
foreground: "#303030"
background: "#F5F5F5"
cursor: "#2266CC"
selection: "#BBDDFF"
colors:
  black: "#202020"
  red: "#C0344C"
  green: "#2F7D4F"
  yellow: "#9A6700"
  blue: "#2F66C7"
  magenta: "#7651B5"
  cyan: "#0969A8"
  white: "#59616D"
  brightBlack: "#89919C"
  brightRed: "#E05A6F"
  brightGreen: "#3A9A63"
  brightYellow: "#C58A1B"
  brightBlue: "#4D82DC"
  brightMagenta: "#946FCB"
  brightCyan: "#2A8AB8"
  brightWhite: "#FFFFFF"
"##;
    let prepared = parse_theme_import(yaml, "paper-tabby.yaml", ThemeImportFormat::Yaml, &registry()).unwrap();
    assert_eq!(prepared.id, "paper-tabby");
    assert_eq!(prepared.name, "Paper Tabby");
    assert_eq!(prepared.mode, dotterm_theme::ThemeMode::Light);
    assert_eq!(
        prepared.resolved.token(TokenKey::BgCanvas),
        Color::rgb(0xF5, 0xF5, 0xF5)
    );
    assert_eq!(
        prepared.resolved.token(TokenKey::TextPrimary),
        Color::rgb(0x30, 0x30, 0x30)
    );
    assert_eq!(
        prepared.resolved.token(TokenKey::AccentPrimary),
        Color::rgb(0x22, 0x66, 0xCC)
    );
    assert_eq!(
        prepared.resolved.token(TokenKey::BgSelection),
        Color::rgb(0xBB, 0xDD, 0xFF)
    );
    assert_eq!(prepared.resolved.ansi.blue, Color::rgb(0x2F, 0x66, 0xC7));
    // Derived surfaces are distinct from the canvas but stay near the background.
    assert_ne!(
        prepared.resolved.token(TokenKey::BgSurface),
        prepared.resolved.token(TokenKey::BgCanvas)
    );
}

#[test]
fn color_scheme_uses_file_stem_as_name_and_handles_single_scheme_list() {
    let json = r##"{
      "schemes": [{
        "name": "Wrapped Night",
        "background": "#101418",
        "foreground": "#D8DEE9",
        "blue": "#5E81AC"
      }]
    }"##;
    let prepared = parse_theme_import(json, "wrapped.theme.json", ThemeImportFormat::Json, &registry()).unwrap();
    assert_eq!(prepared.name, "Wrapped Night");
    assert_eq!(prepared.id, "wrapped-night");
    assert_eq!(prepared.resolved.ansi.blue, Color::rgb(0x5E, 0x81, 0xAC));
    // Shared fields are optional when ANSI colors are present; missing names fall back to stem.
    let yaml = "background: \"#111111\"\nforeground: \"#EEEEEE\"\n";
    let prepared = parse_theme_import(yaml, "my_custom_theme", ThemeImportFormat::Yaml, &registry()).unwrap();
    assert_eq!(prepared.name, "my custom theme");
    assert_eq!(prepared.id, "my-custom-theme");

    // More than one scheme is rejected instead of guessing.
    let multiple = r##"{"schemes":[{"name":"A","background":"#000000"},{"name":"B","background":"#ffffff"}]}"##;
    assert!(matches!(
        parse_theme_import(multiple, "x", ThemeImportFormat::Json, &registry()).unwrap_err(),
        ThemeImportError::UnsupportedFormat(_)
    ));
}

#[test]
fn color_scheme_conversion_reports_unknown_format_and_invalid_colors() {
    let reg = registry();
    assert!(matches!(
        parse_theme_import("foo: bar\nbaz: 1\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::UnsupportedFormat(_)
    ));
    assert_eq!(
        parse_theme_import("background: not-a-color\n", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidColor("background: not-a-color".into())
    );
    assert!(matches!(
        parse_theme_import("just a string", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::UnsupportedFormat(_)
    ));
    assert!(matches!(
        parse_theme_import("{ not json", "x", ThemeImportFormat::Json, &reg).unwrap_err(),
        ThemeImportError::InvalidJson(_)
    ));
    assert!(matches!(
        parse_theme_import("key: [unclosed", "x", ThemeImportFormat::Yaml, &reg).unwrap_err(),
        ThemeImportError::InvalidYaml(_)
    ));
}

#[test]
fn file_import_enforces_extensions_size_utf8_and_regular_files() {
    let reg = registry();
    let dir = tempfile::tempdir().unwrap();

    let path = dir.path().join("ok.yaml");
    std::fs::write(&path, "\u{feff}background: \"#101010\"\nforeground: \"#EEEEEE\"\n").unwrap();
    let prepared = read_theme_import(&path, &reg).unwrap();
    assert_eq!(prepared.id, "ok");

    let bad_ext = dir.path().join("theme.txt");
    std::fs::write(&bad_ext, "background: \"#101010\"\n").unwrap();
    assert_eq!(
        read_theme_import(&bad_ext, &reg).unwrap_err(),
        ThemeImportError::UnsupportedExtension("txt".into())
    );

    let utf8 = dir.path().join("bad-utf8.yaml");
    std::fs::write(&utf8, [0xff, 0xfe, 0xfd]).unwrap();
    assert_eq!(read_theme_import(&utf8, &reg).unwrap_err(), ThemeImportError::InvalidUtf8);

    assert_eq!(
        read_theme_import(dir.path(), &reg).unwrap_err(),
        ThemeImportError::NotRegularFile
    );

    let large = dir.path().join("large.yaml");
    let mut bytes = vec![b'#'; (MAX_THEME_IMPORT_BYTES as usize) + 1];
    bytes[0] = b'a';
    std::fs::write(&large, bytes).unwrap();
    assert!(matches!(
        read_theme_import(&large, &reg).unwrap_err(),
        ThemeImportError::TooLarge { .. }
    ));

    assert!(matches!(
        read_theme_import(&dir.path().join("missing.yaml"), &reg).unwrap_err(),
        ThemeImportError::Io(_)
    ));
}

#[test]
fn theme_ids_slugs_and_conflict_renames_produce_unique_suffixes() {
    assert_eq!(theme_slug("Ocean Breeze!"), "ocean-breeze");
    assert_eq!(theme_slug("  --My__Theme-- "), "my-theme");
    assert_eq!(generate_theme_id("护眼主题", "eye-care"), "eye-care");
    assert_eq!(generate_theme_id("护眼主题", ""), "theme");
    assert_eq!(generate_theme_id("123 Theme", ""), "123-theme");
    assert!(is_valid_theme_id("my-theme-2"));
    assert!(!is_valid_theme_id("-bad"));
    assert!(!is_valid_theme_id("has space"));

    let existing_ids: HashSet<String> = ["ocean-breeze".to_string(), "ocean-breeze-2".to_string()]
        .into_iter()
        .collect();
    assert_eq!(unique_theme_id("ocean-breeze", &existing_ids), "ocean-breeze-3");
    assert_eq!(unique_theme_id("fresh", &existing_ids), "fresh");

    let existing_names: Vec<String> = ["Ocean Breeze".to_string(), "Ocean Breeze 2".to_string()]
        .into_iter()
        .collect();
    assert_eq!(unique_theme_name("Ocean Breeze", &existing_names), "Ocean Breeze 3");
    assert_eq!(unique_theme_name("Fresh", &existing_names), "Fresh");

    let (id, name) = unique_theme_identity(
        "ocean-breeze",
        "Ocean Breeze",
        &existing_ids,
        &existing_names,
    );
    assert_eq!(id, "ocean-breeze-3");
    assert_eq!(name, "Ocean Breeze 3");

    // Renaming a prepared theme re-validates and updates both identity fields.
    let yaml = "schema_version: 1\nid: ocean-breeze\nkind: theme\nname: Ocean Breeze\nextends: graphite-dark\ntokens:\n  accent.primary: \"#112233\"\n";
    let prepared = parse_theme_import(yaml, "ocean-breeze", ThemeImportFormat::Yaml, &registry()).unwrap();
    let renamed = prepared
        .with_identity(id.clone(), name.clone(), &registry())
        .unwrap();
    assert_eq!(renamed.id, id);
    assert_eq!(renamed.name, name);
    assert!(renamed.yaml().contains("id: ocean-breeze-3"));
    assert!(renamed.yaml().contains("name: Ocean Breeze 3"));
    let roundtrip = dotterm_theme::ThemeDef::from_yaml(&renamed.yaml()).unwrap();
    assert_eq!(roundtrip.id, "ocean-breeze-3");
}

#[test]
fn prepared_theme_yaml_roundtrips_for_import_and_conversion() {
    let yaml = r##"
schema_version: 1
id: full-theme
kind: theme
name: Full Theme
mode: dark
tokens:
  accent.primary: "#3794FF"
ansi:
  black: "#15161E"
"##;
    // Partial standalone theme without parent must fail on missing tokens.
    assert!(matches!(
        parse_theme_import(yaml, "full-theme", ThemeImportFormat::Yaml, &registry()).unwrap_err(),
        ThemeImportError::MissingToken(_)
    ));
    let with_parent = format!("{yaml}extends: graphite-dark\n");
    let prepared =
        parse_theme_import(&with_parent, "full-theme", ThemeImportFormat::Yaml, &registry()).unwrap();
    let parsed = parse_theme_import(
        &prepared.yaml(),
        "full-theme",
        ThemeImportFormat::Yaml,
        &registry(),
    )
    .unwrap();
    assert_eq!(parsed.id, prepared.id);
    assert_eq!(parsed.mode, prepared.mode);
}

#[test]
fn extension_parsing_from_path_accepts_yaml_yml_json_only() {
    assert_eq!(
        ThemeImportFormat::from_path(Path::new("a.yaml")).unwrap(),
        ThemeImportFormat::Yaml
    );
    assert_eq!(
        ThemeImportFormat::from_path(Path::new("a.YML")).unwrap(),
        ThemeImportFormat::Yaml
    );
    assert_eq!(
        ThemeImportFormat::from_path(Path::new("a.json")).unwrap(),
        ThemeImportFormat::Json
    );
    assert!(ThemeImportFormat::from_path(Path::new("a.toml")).is_err());
    assert!(ThemeImportFormat::from_path(Path::new("noext")).is_err());
}
