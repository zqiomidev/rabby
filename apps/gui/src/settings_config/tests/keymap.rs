use super::super::*;
use super::GLOBAL;
use crate::keymap::{parse_key_combo, ModifierState};
use serde_yaml::Value;

    #[test]
    fn keymap_bindings_patch_preserves_comments_and_preset() {
        let bindings = vec![
            ("profile.open".to_string(), "Ctrl+Shift+O".to_string()),
            ("terminal.copy".to_string(), "Alt+C".to_string()),
            ("terminal.paste".to_string(), "Ctrl+Shift+V".to_string()),
        ];
        let patched = patch_keymap_bindings(GLOBAL, &bindings);
        assert!(patched.contains("# header doc"));
        assert!(patched.contains("# logging comment"));
        assert!(patched.contains("  preset: default"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        let arr = parsed["keymap"]["bindings"].as_sequence().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[2]["action"].as_str(), Some("terminal.paste"));
        assert_eq!(arr[2]["keys"].as_str(), Some("Ctrl+Shift+V"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        // Round-trip stable.
        assert_eq!(patch_keymap_bindings(&patched, &bindings), patched);

        // Removal: remaining entry list shrinks.
        let fewer = vec![("profile.open".to_string(), "Ctrl+Shift+O".to_string())];
        let patched = patch_keymap_bindings(&patched, &fewer);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["bindings"].as_sequence().unwrap().len(), 1);

        // Empty list keeps keymap and clears bindings.
        let patched = patch_keymap_bindings(&patched, &[]);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert!(parsed["keymap"]["bindings"].as_sequence().unwrap().is_empty());
        assert_eq!(parsed["keymap"]["preset"].as_str(), Some("default"));
    }

    #[test]
    fn keymap_bindings_patch_handles_missing_or_flow_style() {
        let base = "id: global\nkind: global\n";
        let bindings = vec![("profile.open".to_string(), "Ctrl+Shift+P".to_string())];
        let patched = patch_keymap_bindings(base, &bindings);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["bindings"][0]["action"].as_str(), Some("profile.open"));
        // Empty bindings on a file without keymap stays untouched.
        assert_eq!(patch_keymap_bindings(base, &[]), base);

        let no_bindings = "keymap:\n  preset: default\nlogging:\n  level: info\n";
        let patched = patch_keymap_bindings(no_bindings, &bindings);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["preset"].as_str(), Some("default"));
        assert_eq!(parsed["keymap"]["bindings"][0]["keys"].as_str(), Some("Ctrl+Shift+P"));
        assert!(patched.contains("logging:\n  level: info"));

        let flow = "keymap:\n  preset: default\n  bindings: [{action: profile.open, keys: Ctrl+P}]\n";
        let patched = patch_keymap_bindings(flow, &bindings);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        let arr = parsed["keymap"]["bindings"].as_sequence().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["keys"].as_str(), Some("Ctrl+Shift+P"));
    }

    #[test]
    fn keymap_disabled_bindings_patch_preserves_comments_and_bindings() {
        let disabled = vec![
            ("surface.switch_1".to_string(), "Alt+1".to_string()),
            ("surface.close".to_string(), "Ctrl+W".to_string()),
        ];
        let patched = patch_keymap_disabled_bindings(GLOBAL, &disabled);
        assert!(patched.contains("# header doc"));
        assert!(patched.contains("# logging comment"));
        assert!(patched.contains("  preset: default"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["bindings"].as_sequence().unwrap().len(), 2);
        let arr = parsed["keymap"]["disabled_bindings"].as_sequence().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["action"].as_str(), Some("surface.switch_1"));
        assert_eq!(arr[0]["keys"].as_str(), Some("Alt+1"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        // Round-trip stable and removable.
        assert_eq!(patch_keymap_disabled_bindings(&patched, &disabled), patched);
        let cleared = patch_keymap_disabled_bindings(&patched, &[]);
        let parsed: Value = serde_yaml::from_str(&cleared).unwrap();
        assert!(parsed["keymap"]["disabled_bindings"].as_sequence().unwrap().is_empty());
        assert_eq!(parsed["keymap"]["bindings"].as_sequence().unwrap().len(), 2);

        // Insertion into a keymap without disabled_bindings and without keymap.
        let no_disabled = "keymap:\n  preset: default\n  bindings:\n    - action: profile.open\n      keys: Ctrl+Shift+P\n";
        let patched = patch_keymap_disabled_bindings(no_disabled, &disabled);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["disabled_bindings"].as_sequence().unwrap().len(), 2);
        let base = "id: global\nkind: global\n";
        let patched = patch_keymap_disabled_bindings(base, &disabled);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["disabled_bindings"][0]["keys"].as_str(), Some("Alt+1"));
    }

    #[test]
    fn hotkey_formatting_and_duplicate_detection() {
        let ctrl_shift = ModifierState { ctrl: true, alt: false, shift: true, platform: false };
        assert_eq!(
            format_hotkey_combo("p", Some("P"), ctrl_shift).as_deref(),
            Some("Ctrl+Shift+P")
        );
        assert_eq!(
            format_hotkey_combo("f11", None, ModifierState::default()).as_deref(),
            Some("F11")
        );
        assert_eq!(
            format_hotkey_combo("arrowup", None, ModifierState { alt: true, ..Default::default() }).as_deref(),
            Some("Alt+Up")
        );
        assert_eq!(
            format_hotkey_combo("=", Some("="), ModifierState { ctrl: true, ..Default::default() }).as_deref(),
            Some("Ctrl+=")
        );
        // Bare modifiers and unknown keys are ignored.
        assert!(format_hotkey_combo("control", None, ModifierState { ctrl: true, ..Default::default() }).is_none());
        assert!(format_hotkey_combo("shift", None, ctrl_shift).is_none());
        assert!(format_hotkey_combo("madeupkey", None, ModifierState::default()).is_none());

        let bindings = vec![("terminal.copy".to_string(), "Ctrl+Shift+C".to_string())];
        assert!(combo_in_use(&bindings, "shift+ctrl+c"));
        assert!(!combo_in_use(&bindings, "Alt+C"));
        // Conflicts include built-in defaults so a capture never silently
        // shadows a default shown on the Hotkeys page.
        assert!(combo_conflicts(&bindings, &[], "Ctrl+Shift+C"));
        assert!(combo_conflicts(&bindings, &[], "Ctrl+Shift+P"));
        assert!(combo_conflicts(&bindings, &[], "F11"));
        assert!(!combo_conflicts(&bindings, &[], "Ctrl+Alt+Shift+K"));
        // Disabled defaults are hidden, so their combos can be re-captured
        // without conflict; unrelated enabled defaults still conflict.
        let disabled = vec![("surface.close".to_string(), "Ctrl+W".to_string())];
        assert!(!combo_conflicts(&[], &disabled, "Ctrl+W"));
        assert!(binding_disabled(&disabled, "surface.close", "ctrl+w"));
        assert!(!binding_disabled(&disabled, "surface.switch_1", "Ctrl+W"));
        assert!(combo_conflicts(&[], &disabled, "Ctrl+Shift+P"));
        // Re-capturing a disabled default for its own action restores the
        // default instead of adding a custom binding; other actions do not.
        assert!(capture_restores_disabled_default(&disabled, "surface.close", "ctrl+w"));
        assert!(!capture_restores_disabled_default(&disabled, "surface.switch_1", "Ctrl+W"));
        assert!(!capture_restores_disabled_default(&[], "surface.close", "Ctrl+W"));
        let mut restored = disabled.clone();
        assert!(remove_disabled_binding(&mut restored, "surface.close", "ctrl+w"));
        assert!(restored.is_empty());
        assert!(!remove_disabled_binding(&mut restored, "surface.close", "Ctrl+W"));
        assert_eq!(bindings_for_action(&bindings, "terminal.copy"), vec!["Ctrl+Shift+C"]);
        let mut bindings = bindings;
        assert!(remove_binding(&mut bindings, "terminal.copy", "Ctrl+Shift+C"));
        assert!(!remove_binding(&mut bindings, "terminal.copy", "Ctrl+Shift+C"));
        assert!(bindings.is_empty());
    }

    #[test]
    fn hotkey_action_table_matches_gui_supported_actions() {
        for spec in HOTKEY_ACTIONS {
            // Every listed action must round-trip through the GUI keymap and be
            // declared in the Core-validated canonical action list.
            if let Some(first) = spec.default_keys.first() {
                assert!(parse_key_combo(first).is_some(), "{}", spec.action);
            }
            assert!(!spec.action.is_empty());
            assert!(
                rabby_profile::KEYMAP_ACTIONS.contains(&spec.action),
                "action not accepted by Core: {}",
                spec.action
            );
        }
        assert!(HOTKEY_ACTIONS.iter().any(|s| s.action == "profile.open"));
        assert!(HOTKEY_ACTIONS
            .iter()
            .any(|s| s.action == "view.toggle_fullscreen" && s.default_keys == ["F11"]));
        assert!(HOTKEY_ACTIONS.iter().any(|s| s.action == "terminal.copy"));
        assert!(!HOTKEY_ACTIONS.iter().any(|s| s.action == "editor.format"));
        assert!(!rabby_profile::KEYMAP_ACTIONS.contains(&"editor.format"));
        for removed in [
            "profile.new",
            "profile.edit",
            "profile.save",
            "profile.save_connect",
            "profile.validate",
            "view.toggle_sidebar",
        ] {
            assert!(!HOTKEY_ACTIONS.iter().any(|s| s.action == removed));
            assert!(!rabby_profile::KEYMAP_ACTIONS.contains(&removed));
        }
    }

