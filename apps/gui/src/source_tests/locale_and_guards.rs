//! Source assertion tests: locale_and_guards.

use super::*;

#[test]
fn all_static_locale_keys_exist_in_both_locales() {
    fn flatten_keys(
        value: &serde_yaml::Value,
        prefix: &str,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        if let serde_yaml::Value::Mapping(map) = value {
            for (k, v) in map {
                let Some(key) = k.as_str() else { continue };
                let full = if prefix.is_empty() {
                    key.to_string()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_keys(v, &full, out);
            }
        } else {
            out.insert(prefix.to_string());
        }
    }
    fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    fn check_source(
        source: &str,
        zh: &std::collections::BTreeSet<String>,
        en: &std::collections::BTreeSet<String>,
        missing: &mut Vec<String>,
    ) {
        let bytes = source.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b't' {
                i += 1;
                continue;
            }
            if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
                i += 1;
                continue;
            }
            let rest = &source[i..];
            let open = if rest.starts_with("t_args(") {
                7
            } else if rest.starts_with("t(") {
                2
            } else {
                i += 1;
                continue;
            };
            let mut j = i + open;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                let start = j + 1;
                if let Some(len) = source[start..].find('"') {
                    let key = &source[start..start + len];
                    if !key.is_empty()
                        && key
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                        && (!zh.contains(key) || !en.contains(key))
                    {
                        missing.push(key.to_string());
                    }
                }
            }
            i += 1;
        }
    }
    let zh: std::collections::BTreeSet<String> = {
        let value: serde_yaml::Value =
            serde_yaml::from_str(file("locales/zh-CN.yaml")).expect("zh yaml");
        let mut keys = std::collections::BTreeSet::new();
        flatten_keys(&value, "", &mut keys);
        keys
    };
    let en: std::collections::BTreeSet<String> = {
        let value: serde_yaml::Value =
            serde_yaml::from_str(file("locales/en-US.yaml")).expect("en yaml");
        let mut keys = std::collections::BTreeSet::new();
        flatten_keys(&value, "", &mut keys);
        keys
    };
    let mut files = Vec::new();
    collect_rs_files(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut missing = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).expect("read rust source");
        let before = missing.len();
        check_source(&source, &zh, &en, &mut missing);
        for key in &mut missing[before..] {
            *key = format!("{key} ({})", file.display());
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "static locale keys missing from locales: {missing:#?}"
    );
}

#[test]
fn gui_source_files_stay_within_1200_lines() {
    const MAX_LINES: usize = 1200;
    let mut oversized = Vec::new();
    for path in source_files() {
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        let lines = text.lines().count();
        if lines > MAX_LINES {
            oversized.push(format!("{}: {lines} lines", path.display()));
        }
    }
    assert!(
        oversized.is_empty(),
        "GUI source files exceed {MAX_LINES} lines:\n{}",
        oversized.join("\n")
    );
}

#[test]
fn legacy_module_files_are_removed_and_directory_entries_exist() {
    let src = manifest_dir().join("src");
    for removed in [
        "gpu_app/settings_widgets.rs",
        "gpu_app/settings.rs",
        "gpu_app/settings_view.rs",
        "gpu_app/config_panels.rs",
        "gpu_app/connections.rs",
        "gpu_app/connections_ui.rs",
        "gpu_app/quick_connect.rs",
        "settings_config.rs",
        "config_file_edit.rs",
    ] {
        let path = src.join(removed);
        assert!(
            !path.exists(),
            "legacy single-file module still exists: {}",
            path.display()
        );
    }
    for entry in [
        "gpu_app/widgets/mod.rs",
        "gpu_app/connections/mod.rs",
        "gpu_app/settings/mod.rs",
        "gpu_app/settings_view/mod.rs",
        "gpu_app/config_panels/mod.rs",
        "gpu_app/quick_connect/mod.rs",
        "settings_config/mod.rs",
        "config_file_edit/mod.rs",
        "gpu_app/controller/mod.rs",
        "gpu_app/chrome/mod.rs",
    ] {
        let path = src.join(entry);
        assert!(
            path.is_file(),
            "directory module entry missing: {}",
            path.display()
        );
    }
}

#[test]
fn source_tests_do_not_use_legacy_include_str_paths() {
    let needle = concat!("include_", "str!");
    let tests_dir = manifest_dir().join("src").join("source_tests");
    for path in source_files() {
        if !path.starts_with(&tests_dir) {
            continue;
        }
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        assert!(
            !text.contains(needle),
            "source assertions must use runtime source helpers, not {needle}: {}",
            path.display()
        );
    }
}
