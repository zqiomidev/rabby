use super::super::*;

#[test]
fn registry_font_names_clean_suffixes_and_split_combined_entries() {
    assert_eq!(
        clean_font_value_name("Cascadia Code (TrueType)"),
        vec!["Cascadia Code"]
    );
    assert_eq!(
        clean_font_value_name("Bahnschrift (OpenType)"),
        vec!["Bahnschrift"]
    );
    assert_eq!(
        clean_font_value_name("Microsoft YaHei & Microsoft YaHei UI (TrueType)"),
        vec!["Microsoft YaHei", "Microsoft YaHei UI"]
    );
    assert_eq!(clean_font_value_name("@SimSun"), vec!["SimSun"]);
    assert_eq!(clean_font_value_name("DejaVu Sans Mono (All res)"), vec!["DejaVu Sans Mono"]);
    assert_eq!(clean_font_value_name("Font With (Internal) Name (TrueType)"), vec!["Font With (Internal) Name"]);
    assert_eq!(clean_font_value_name("Cascadia Code Regular (TrueType)"), vec!["Cascadia Code"]);
    assert_eq!(clean_font_value_name("Segoe UI Semibold (TrueType)"), vec!["Segoe UI"]);
    assert_eq!(clean_font_value_name("Segoe UI Bold Italic (TrueType)"), vec!["Segoe UI"]);
    assert_eq!(clean_font_value_name("Arial Black (TrueType)"), vec!["Arial Black"]);
    assert!(clean_font_value_name("   ").is_empty());
}

#[test]
fn registry_font_names_dedupe_case_insensitively_and_sort() {
    let parsed = parse_font_registry_names([
        "Segoe UI (TrueType)",
        "arial (TrueType)",
        "Arial (OpenType)",
        "JetBrains Mono (TrueType)",
        "Consolas & Consolas (TrueType)",
        "",
        "  ",
    ]);
    let lower: Vec<String> = parsed.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut sorted = lower.clone();
    sorted.sort();
    assert_eq!(lower, sorted);
    assert!(parsed.contains(&"arial".to_string()));
    assert!(parsed.contains(&"Segoe UI".to_string()));
    assert!(parsed.contains(&"JetBrains Mono".to_string()));
    assert!(parsed.contains(&"Consolas".to_string()));
    assert_eq!(parsed.iter().filter(|s| s.eq_ignore_ascii_case("arial")).count(), 1);
    assert_eq!(parsed.len(), 4);
}

#[test]
fn terminal_font_choices_keep_current_first_and_pin_curated_families() {
    let installed = vec![
        "Arial".to_string(),
        "Cascadia Code".to_string(),
        "JetBrains Mono".to_string(),
        "Segoe UI".to_string(),
        "Zed Mono".to_string(),
    ];
    let curated = &["JetBrains Mono", "Cascadia Code", "Consolas"];
    let choices = merge_font_family_choices("My Custom Mono", &installed, curated);
    assert_eq!(choices[0], "My Custom Mono");
    // Curated families that are installed are pinned in curated order before the rest.
    assert_eq!(choices[1], "JetBrains Mono");
    assert_eq!(choices[2], "Cascadia Code");
    // Remaining installed families follow alphabetically, then uninstalled curated presets.
    assert_eq!(
        choices[3..],
        [
            "Arial".to_string(),
            "Segoe UI".to_string(),
            "Zed Mono".to_string(),
            "Consolas".to_string()
        ]
    );
    // No duplicated current entry.
    assert_eq!(
        choices.iter().filter(|c| c.as_str() == "My Custom Mono").count(),
        1
    );
    // Current family equal to a preset is not duplicated.
    let choices = merge_font_family_choices("JetBrains Mono", &installed, curated);
    assert_eq!(choices[0], "JetBrains Mono");
    assert_eq!(choices.iter().filter(|c| c.as_str() == "JetBrains Mono").count(), 1);
}

#[test]
fn font_choices_fall_back_to_curated_list_when_enumeration_is_empty() {
    let curated = &["JetBrains Mono", "Consolas", "Menlo"];
    assert_eq!(
        merge_font_family_choices("", &[], curated),
        vec!["JetBrains Mono", "Consolas", "Menlo"]
    );
    assert_eq!(
        merge_font_family_choices("Fira Code", &[], curated),
        vec!["Fira Code", "JetBrains Mono", "Consolas", "Menlo"]
    );
}

#[test]
fn ui_font_choices_keep_system_default_first_and_current_value() {
    let installed = vec![
        "Inter".to_string(),
        "Segoe UI".to_string(),
        "Microsoft YaHei UI".to_string(),
        "Arial".to_string(),
    ];
    let curated = &["Inter", "Segoe UI", "Microsoft YaHei UI"];
    let choices = merge_ui_font_choices("", &installed, curated, "System default");
    assert_eq!(choices[0], ("System default".to_string(), String::new()));
    assert_eq!(choices[1].1, "Inter");
    assert_eq!(choices[2].1, "Segoe UI");
    assert_eq!(choices[3].1, "Microsoft YaHei UI");
    assert_eq!(choices.last().map(|(_, v)| v.as_str()), Some("Arial"));
    // The legacy macOS system marker is treated as the system default.
    let legacy = merge_ui_font_choices(".SystemUIFont", &installed, curated, "System default");
    assert_eq!(legacy[0].1, "");
    assert!(!legacy.iter().any(|(_, v)| v == ".SystemUIFont"));
    // A configured custom font stays selectable even if not installed.
    let custom = merge_ui_font_choices("Noto Sans", &installed, curated, "System default");
    assert_eq!(custom[1], ("Noto Sans".to_string(), "Noto Sans".to_string()));
    assert_eq!(custom[2].1, "Inter");
    // Empty enumeration falls back to the curated UI list.
    let fallback = merge_ui_font_choices("", &[], curated, "System default");
    assert_eq!(
        fallback.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(),
        vec!["", "Inter", "Segoe UI", "Microsoft YaHei UI"]
    );
}

#[test]
fn cached_system_fonts_are_clean_and_unique() {
    let fonts = installed_system_fonts();
    let mut seen = std::collections::HashSet::new();
    for font in fonts {
        assert!(!font.trim().is_empty());
        assert!(!font.starts_with('@'));
        assert!(!font.contains("(TrueType)"));
        assert!(seen.insert(font.to_ascii_lowercase()), "duplicate font {font}");
    }
}
