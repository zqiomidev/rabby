//! GUI source guards (docs/12 §1, §9).
//!
//! These rules were previously only asserted by `apps/gui` source tests that
//! never ran in CI; they now fail `rabby-guard --check` in pre-commit/PR CI.

use std::collections::BTreeMap;
use std::path::Path;

use regex::Regex;

use crate::{collect_files, read_utf8, rel_path};

const MAX_RAW_HEX: &[(&str, usize)] = &[
    // Built-in highlight rule default colors (rule data, not UI styling).
    ("highlight_defaults.rs", 10),
    // Default `color` values stored into new profiles / groups (config data).
    ("gpu_app/connections/editor_inputs.rs", 2),
    ("gpu_app/connections/group.rs", 2),
    ("gpu_app/connections/model.rs", 1),
];

const MAX_RAW_RGB: &[(&str, usize)] = &[
    // Terminal glyph shaping sample color required by the text system call.
    ("terminal_element.rs", 1),
    // Imported theme ANSI fallback during color-scheme conversion.
    ("settings_config/theme_import.rs", 1),
];

const LEGACY_REMOVED: &[&str] = &[
    "gpu_app/settings_widgets.rs",
    "gpu_app/settings.rs",
    "gpu_app/settings_view.rs",
    "gpu_app/config_panels.rs",
    "gpu_app/connections.rs",
    "gpu_app/connections_ui.rs",
    "gpu_app/quick_connect.rs",
    "settings_config.rs",
    "config_file_edit.rs",
];

const REQUIRED_MODULE_ENTRIES: &[&str] = &[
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
];

pub(crate) fn check(root: &Path, errors: &mut Vec<String>, _warnings: &mut Vec<String>) {
    let src_root = root.join("apps").join("gui").join("src");
    let mut files = Vec::new();
    collect_files(&src_root, "rs", &mut files);
    files.sort();

    let hex_re = Regex::new(r"#[0-9A-Fa-f]{6}\b").expect("valid raw hex regex");
    let rgb_re = Regex::new(r"\brgba?\(\s*(?:0x[0-9A-Fa-f]+|[0-9]+)").expect("valid raw rgb regex");
    let px_re = Regex::new(r"(?:^|[^A-Za-z0-9_])px\(\s*([0-9]+(?:\.[0-9]+)?)\s*\)")
        .expect("valid raw px regex");

    let hex_allow: BTreeMap<&str, usize> = MAX_RAW_HEX.iter().copied().collect();
    let rgb_allow: BTreeMap<&str, usize> = MAX_RAW_RGB.iter().copied().collect();

    for path in &files {
        let rel = rel_path(&src_root, path);
        if is_test_path(&rel) {
            continue;
        }
        let source = match read_utf8(path) {
            Ok(source) => source,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        let prod = source.split_once("#[cfg(test)]").map_or(source.as_str(), |(head, _)| head);

        let mut hex_hits = Vec::new();
        let mut rgb_hits = Vec::new();
        for (idx, line) in prod.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            let line_no = idx + 1;
            if line.contains(".italic(") {
                errors.push(format!(
                    "apps/gui/src/{rel}:{line_no}: italic text is not allowed in UI sources"
                ));
            }
            for m in hex_re.find_iter(line) {
                hex_hits.push((line_no, m.as_str().to_string()));
            }
            for m in rgb_re.find_iter(line) {
                rgb_hits.push((line_no, m.as_str().to_string()));
            }
            if rel.starts_with("gpu_app/") {
                for caps in px_re.captures_iter(line) {
                    let raw = &caps[1];
                    let value: f32 = raw.parse().unwrap_or(0.0);
                    if value != 0.0 {
                        errors.push(format!(
                            "apps/gui/src/{rel}:{line_no}: raw size `px({raw})` is not allowed in UI layout (use Palette::metric_rem / text_metric)"
                        ));
                    }
                }
            }
        }

        check_count(
            &format!("apps/gui/src/{rel}"),
            "raw hex color literal",
            &hex_hits,
            hex_allow.get(rel.as_str()).copied().unwrap_or(0),
            errors,
        );
        check_count(
            &format!("apps/gui/src/{rel}"),
            "raw rgb()/rgba() color literal",
            &rgb_hits,
            rgb_allow.get(rel.as_str()).copied().unwrap_or(0),
            errors,
        );
    }

    for removed in LEGACY_REMOVED {
        let path = src_root.join(removed);
        if path.exists() {
            errors.push(format!(
                "apps/gui/src/{removed}: legacy single-file module must stay removed"
            ));
        }
    }
    for entry in REQUIRED_MODULE_ENTRIES {
        let path = src_root.join(entry);
        if !path.is_file() {
            errors.push(format!(
                "apps/gui/src/{entry}: directory module entry is missing"
            ));
        }
    }

    let source_tests = src_root.join("source_tests");
    let mut test_files = Vec::new();
    collect_files(&source_tests, "rs", &mut test_files);
    for path in &test_files {
        let rel = rel_path(&src_root, path);
        let source = match read_utf8(path) {
            Ok(source) => source,
            Err(err) => {
                errors.push(err);
                continue;
            }
        };
        if source.contains("include_str!") {
            errors.push(format!(
                "apps/gui/src/{rel}: source assertions must use runtime source helpers, not include_str!"
            ));
        }
    }
}

fn check_count(
    label: &str,
    kind: &str,
    hits: &[(usize, String)],
    allowed: usize,
    errors: &mut Vec<String>,
) {
    if hits.len() <= allowed {
        return;
    }
    for (line_no, text) in hits.iter().skip(allowed) {
        errors.push(format!(
            "{label}:{line_no}: {kind} `{}` is not allowed (allowed baseline: {allowed} per file; found {})",
            text,
            hits.len()
        ));
    }
}

pub(crate) fn is_test_path(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let file = parts.last().copied().unwrap_or(rel);
    parts.iter().any(|part| *part == "tests" || part.ends_with("_tests"))
        || file == "tests.rs"
        || file.ends_with("_tests.rs")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_paths_are_recognized() {
        assert!(is_test_path("gpu_app/connections_ui_tests/pages/modal.rs"));
        assert!(is_test_path("settings_config/tests/appearance.rs"));
        assert!(is_test_path("config_file_edit/tests.rs"));
        assert!(is_test_path("gpu_app/source_tests/widgets.rs"));
        assert!(!is_test_path("gpu_app/topbar.rs"));
        assert!(!is_test_path("source_tests_note.rs"));
    }
}
