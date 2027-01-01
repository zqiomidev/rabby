use super::super::*;
use super::GLOBAL;
use serde_yaml::Value;

    #[test]
    fn parses_extra_settings_with_defaults() {
        let extra = parse_extra_settings(GLOBAL);
        assert_eq!(extra.theme_light, None);
        assert_eq!(extra.theme_mode, ThemeModePref::Auto);
        assert!(!extra.reduce_motion);
        assert!(!extra.show_fps);
        assert!(!ExtraSettings::default().show_fps);
        assert!(!extra.show_tab_icons);
        assert!(!ExtraSettings::default().show_tab_icons);
        assert_eq!(extra.density, UiDensity::Compact);
        assert_eq!(extra.close_behavior, CloseBehavior::Exit);
        assert_eq!(ExtraSettings::default().close_behavior, CloseBehavior::Exit);
        assert!(extra.exit_daemon_on_gui_close);
        assert!(ExtraSettings::default().exit_daemon_on_gui_close);
        // UI zoom defaults to 100% for missing/invalid values.
        assert!((extra.ui_scale - 1.0).abs() < 1e-6);
        assert!((ExtraSettings::default().ui_scale - 1.0).abs() < 1e-6);
        assert_eq!(extra.terminal, TerminalUiSettings::default());
        assert!(!extra.terminal.copy_on_select);
        assert_eq!(extra.terminal.right_click, RightClickMode::Menu);
        assert!(extra.terminal.scroll_on_input);
        assert!(extra.terminal.scroll_on_output);
        assert!(extra.terminal.warn_on_multiline_paste);
        assert!(extra.terminal.trim_whitespace_on_paste);
        assert!(extra.terminal.bracketed_paste);

        let rich = r#"
app:
  theme: graphite-dark
  theme_light: paper-light
  theme_mode: auto
  reduce_motion: true
  show_fps: true
  show_tab_icons: true
  density: comfortable
  close_behavior: exit
  exit_daemon_on_gui_close: false
terminal:
  copy_on_select: true
  right_click: clipboard
  paste_on_middle_click: true
  warn_on_multiline_paste: false
  trim_whitespace_on_paste: false
  bracketed_paste: false
  scroll_on_input: false
  scroll_on_output: false
"#;
        let extra = parse_extra_settings(rich);
        assert_eq!(extra.theme_light.as_deref(), Some("paper-light"));
        assert_eq!(extra.theme_mode, ThemeModePref::Auto);
        assert!(extra.reduce_motion);
        assert!(extra.show_fps);
        assert!(extra.show_tab_icons);
        assert_eq!(extra.density, UiDensity::Comfortable);
        assert_eq!(extra.close_behavior, CloseBehavior::Exit);
        assert!(!extra.exit_daemon_on_gui_close);
        assert_eq!(extra.ui_scale, 1.0);
        assert!(extra.terminal.copy_on_select);
        assert_eq!(extra.terminal.right_click, RightClickMode::Clipboard);
        assert!(extra.terminal.paste_on_middle_click);
        assert!(!extra.terminal.warn_on_multiline_paste);
        assert!(!extra.terminal.trim_whitespace_on_paste);
        assert!(!extra.terminal.bracketed_paste);
        assert!(!extra.terminal.scroll_on_input);
        assert!(!extra.terminal.scroll_on_output);

        assert_eq!(parse_extra_settings(": not yaml : ["), ExtraSettings::default());
        // Explicit valid ui_scale is honored.
        let scaled = parse_extra_settings("app:\n  ui_scale: 1.25\n");
        assert!((scaled.ui_scale - 1.25).abs() < 1e-6);
        // Unknown/invalid values fall back to defaults (including ui_scale 100%).
        let invalid = "app:\n  density: huge\n  theme_mode: sideways\n  ui_scale: 9.0\n  close_behavior: minimize\n";
        let extra = parse_extra_settings(invalid);
        assert_eq!(extra.theme_mode, ThemeModePref::Auto);
        assert_eq!(extra.density, UiDensity::Compact);
        assert_eq!(extra.close_behavior, CloseBehavior::Exit);
        assert!((extra.ui_scale - 1.0).abs() < 1e-6);
        assert_eq!(CloseBehavior::parse("Tray"), Some(CloseBehavior::Tray));
        assert_eq!(CloseBehavior::parse("exit"), Some(CloseBehavior::Exit));
        assert_eq!(CloseBehavior::parse("minimize"), None);
        assert_eq!(CloseBehavior::Tray.as_yaml(), "tray");
        assert_eq!(CloseBehavior::Exit.as_yaml(), "exit");
    }


    #[test]
    fn typed_patches_round_trip_extra_settings() {
        let mut yaml = GLOBAL.to_string();
        yaml = patch_app_theme_light(&yaml, "paper-light");
        yaml = patch_app_theme_mode(&yaml, ThemeModePref::Auto);
        yaml = patch_app_reduce_motion(&yaml, true);
        yaml = patch_app_show_fps(&yaml, true);
        yaml = patch_app_show_tab_icons(&yaml, true);
        yaml = patch_app_density(&yaml, UiDensity::Cozy);
        yaml = patch_app_close_behavior(&yaml, CloseBehavior::Exit);
        yaml = patch_app_exit_daemon_on_gui_close(&yaml, false);
        yaml = patch_font_mono(&yaml, "Consolas");
        yaml = patch_font_mono_size(&yaml, 16.0);
        yaml = patch_font_line_height(&yaml, 1.25);
        yaml = patch_font_ligatures(&yaml, false);
        yaml = patch_font_ui(&yaml, "Segoe UI");
        yaml = patch_font_ui_size(&yaml, 15.0);
        yaml = patch_workspace_restore_layout(&yaml, false);
        yaml = patch_terminal_copy_on_select(&yaml, true);
        yaml = patch_terminal_right_click(&yaml, RightClickMode::Clipboard);
        yaml = patch_terminal_paste_on_middle_click(&yaml, true);
        yaml = patch_terminal_warn_on_multiline_paste(&yaml, false);
        yaml = patch_terminal_trim_whitespace_on_paste(&yaml, false);
        yaml = patch_terminal_bracketed_paste(&yaml, false);
        yaml = patch_terminal_scroll_on_input(&yaml, false);
        yaml = patch_terminal_scroll_on_output(&yaml, false);
        let parsed: Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed["app"]["theme_light"].as_str(), Some("paper-light"));
        assert_eq!(parsed["app"]["theme_mode"].as_str(), Some("auto"));
        assert_eq!(parsed["app"]["reduce_motion"].as_bool(), Some(true));
        assert_eq!(parsed["app"]["show_fps"].as_bool(), Some(true));
        assert_eq!(parsed["app"]["show_tab_icons"].as_bool(), Some(true));
        assert!(parse_extra_settings(&yaml).show_fps);
        assert!(parse_extra_settings(&yaml).show_tab_icons);
        assert_eq!(parsed["app"]["density"].as_str(), Some("cozy"));
        assert_eq!(parsed["app"]["close_behavior"].as_str(), Some("exit"));
        assert_eq!(parsed["app"]["exit_daemon_on_gui_close"].as_bool(), Some(false));
        assert_eq!(parsed["app"]["font"]["mono"].as_str(), Some("Consolas"));
        assert_eq!(parsed["app"]["font"]["mono_size"].as_f64(), Some(16.0));
        assert_eq!(parsed["app"]["font"]["line_height"].as_f64(), Some(1.25));
        assert_eq!(parsed["app"]["font"]["ligatures"].as_bool(), Some(false));
        assert_eq!(parsed["app"]["font"]["ui"].as_str(), Some("Segoe UI"));
        assert_eq!(parsed["app"]["font"]["ui_size"].as_f64(), Some(15.0));
        assert_eq!(parsed["workspace"]["restore_layout"].as_bool(), Some(false));
        assert_eq!(parsed["terminal"]["copy_on_select"].as_bool(), Some(true));
        assert_eq!(parsed["terminal"]["right_click"].as_str(), Some("clipboard"));
        assert_eq!(parsed["terminal"]["paste_on_middle_click"].as_bool(), Some(true));
        assert_eq!(parsed["terminal"]["warn_on_multiline_paste"].as_bool(), Some(false));
        assert_eq!(parsed["terminal"]["trim_whitespace_on_paste"].as_bool(), Some(false));
        assert_eq!(parsed["terminal"]["bracketed_paste"].as_bool(), Some(false));
        assert_eq!(parsed["terminal"]["scroll_on_input"].as_bool(), Some(false));
        assert_eq!(parsed["terminal"]["scroll_on_output"].as_bool(), Some(false));
        assert_eq!(parse_extra_settings(&yaml).theme_mode, ThemeModePref::Auto);
        assert_eq!(parse_extra_settings(&yaml).close_behavior, CloseBehavior::Exit);
        assert!(!parse_extra_settings(&yaml).exit_daemon_on_gui_close);
        assert!(yaml.contains("# header doc"));
        assert!(yaml.contains("# logging comment"));
        // Other sections remain untouched.
        assert_eq!(parsed["keymap"]["bindings"][0]["action"].as_str(), Some("profile.open"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
    }


    #[test]
    fn font_weights_and_terminal_cursor_settings_parse_and_patch() {
        let yaml = "app:\n  font:\n    font_weight: 500\n    font_weight_bold: 800\nterminal:\n  cursor_shape: beam\n  cursor_blink: false\n";
        let extra = parse_extra_settings(yaml);
        assert_eq!(extra.terminal.cursor_shape, CursorShapePref::Beam);
        assert!(!extra.terminal.cursor_blink);
        let settings = crate::workspace_config::parse_global_settings(yaml);
        assert_eq!(settings.font_weight, 500);
        assert_eq!(settings.font_weight_bold, 800);
        let defaults = crate::workspace_config::parse_global_settings("app:\n  font: {}\n");
        assert_eq!(defaults.font_weight, 400);
        assert_eq!(defaults.font_weight_bold, 700);
        let out_of_range = crate::workspace_config::parse_global_settings(
            "app:\n  font:\n    font_weight: 1200\n    font_weight_bold: 0\n",
        );
        assert_eq!(out_of_range.font_weight, 400);
        assert_eq!(out_of_range.font_weight_bold, 700);
        assert_eq!(CursorShapePref::parse("bar"), Some(CursorShapePref::Beam));
        assert_eq!(CursorShapePref::parse("underline"), Some(CursorShapePref::Underline));
        assert_eq!(CursorShapePref::parse("nope"), None);

        let base = "schema_version: 1\nid: global\n# keep comment\n";
        let patched = patch_font_weight(base, 600);
        let patched = patch_font_weight_bold(&patched, 800);
        let patched = patch_terminal_cursor_shape(&patched, CursorShapePref::Underline);
        let patched = patch_terminal_cursor_blink(&patched, false);
        assert!(patched.contains("# keep comment"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["font_weight"].as_u64(), Some(600));
        assert_eq!(parsed["app"]["font"]["font_weight_bold"].as_u64(), Some(800));
        assert_eq!(parsed["terminal"]["cursor_shape"].as_str(), Some("underline"));
        assert_eq!(parsed["terminal"]["cursor_blink"].as_bool(), Some(false));
        let extra = parse_extra_settings(&patched);
        assert_eq!(extra.terminal.cursor_shape, CursorShapePref::Underline);
        assert!(!extra.terminal.cursor_blink);
    }

    #[test]
    fn terminal_scrollback_lines_parse_validate_and_patch_preserves_comments() {
        assert_eq!(parse_scrollback_lines("1000"), Some(1_000));
        assert_eq!(parse_scrollback_lines(" 10000 "), Some(10_000));
        assert_eq!(parse_scrollback_lines("100000"), Some(100_000));
        assert_eq!(parse_scrollback_lines("999"), None);
        assert_eq!(parse_scrollback_lines("100001"), None);
        assert_eq!(parse_scrollback_lines("1000.5"), None);
        assert_eq!(parse_scrollback_lines("abc"), None);
        assert_eq!(parse_scrollback_lines(""), None);

        // Missing/out-of-range YAML values fall back to the 10000 default.
        let default_extra = parse_extra_settings("terminal:\n  scroll_on_input: true\n");
        assert_eq!(default_extra.terminal.scrollback_lines, 10_000);
        let invalid_extra = parse_extra_settings("terminal:\n  scrollback_lines: 500\n");
        assert_eq!(invalid_extra.terminal.scrollback_lines, 10_000);
        let huge_extra = parse_extra_settings("terminal:\n  scrollback_lines: 200000\n");
        assert_eq!(huge_extra.terminal.scrollback_lines, 10_000);
        let explicit = parse_extra_settings("terminal:\n  scrollback_lines: 25000\n");
        assert_eq!(explicit.terminal.scrollback_lines, 25_000);

        // Patch writes the integer while preserving comments and unrelated
        // sections; parsing the result restores the value (reload/restart).
        let patched = patch_terminal_scrollback_lines(GLOBAL, 4_000);
        assert!(patched.contains("# header doc"));
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("# logging comment"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["terminal"]["scrollback_lines"].as_u64(), Some(4_000));
        assert_eq!(parse_extra_settings(&patched).terminal.scrollback_lines, 4_000);

        // An existing inline comment on the same line survives replacement.
        let existing = "schema_version: 1\nid: global\nkind: global\nterminal:\n  scrollback_lines: 10000 # cache\n";
        let patched = patch_terminal_scrollback_lines(existing, 20_000);
        assert!(patched.contains("scrollback_lines: 20000 # cache"), "{patched}");
        assert_eq!(parse_extra_settings(&patched).terminal.scrollback_lines, 20_000);
    }

