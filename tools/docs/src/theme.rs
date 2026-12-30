//! Verify `docs/07-theme-design.md` against the `rabby-theme` crate.
//!
//! - Built-in Graphite Dark / Paper Light YAML snippets are generated from
//!   `rabby_theme::GRAPHITE_DARK_YAML` / `PAPER_LIGHT_YAML` inside marker
//!   regions (`--write` refreshes them).
//! - Token / icon / metrics tables must match `TokenKey`, `IconKey` and
//!   `MetricsKey` (key sets, default values); extra or missing rows fail.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use rabby_theme::{
    AnsiColor, IconKey, MetricsKey, ThemeDef, ThemeRegistry, TokenKey, GRAPHITE_DARK_YAML,
    PAPER_LIGHT_YAML,
};

pub(crate) const DOC_FILE: &str = "07-theme-design.md";
const GRAPHITE_START: &str = "<!-- THEME_GRAPHITE_DARK_YAML:START -->";
const GRAPHITE_END: &str = "<!-- THEME_GRAPHITE_DARK_YAML:END -->";
const PAPER_START: &str = "<!-- THEME_PAPER_LIGHT_YAML:START -->";
const PAPER_END: &str = "<!-- THEME_PAPER_LIGHT_YAML:END -->";

/// Regenerate the built-in theme YAML regions in docs/07.
pub(crate) fn regenerate(content: &str) -> Result<String, String> {
    let content = crate::replace_region(
        content,
        GRAPHITE_START,
        GRAPHITE_END,
        &render_yaml_block(GRAPHITE_DARK_YAML),
    )
    .map_err(|e| format!("{DOC_FILE}: {e}"))?;
    crate::replace_region(
        &content,
        PAPER_START,
        PAPER_END,
        &render_yaml_block(PAPER_LIGHT_YAML),
    )
    .map_err(|e| format!("{DOC_FILE}: {e}"))
}

/// Validate tables, defaults and built-in themes (and region freshness when
/// `check_regions` is set).
pub(crate) fn validate(docs_dir: &Path, check_regions: bool, errors: &mut Vec<String>) {
    let path = docs_dir.join(DOC_FILE);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) => {
            errors.push(format!("{DOC_FILE}: cannot read file: {err}"));
            return;
        }
    };

    if check_regions {
        match regenerate(&content) {
            Ok(expected) if expected != content => errors.push(format!(
                "{DOC_FILE}: stale built-in theme YAML block (run `cargo run -p rabby-docs -- --write`)"
            )),
            Ok(_) => {}
            Err(err) => errors.push(err),
        }
    }

    check_builtin_themes(errors);
    check_token_tables(&content, errors);
    check_icon_table(&content, errors);
    check_metrics_table(&content, errors);
}

fn check_builtin_themes(errors: &mut Vec<String>) {
    let registry = ThemeRegistry::with_builtins();
    for (label, yaml) in [
        ("graphite-dark", GRAPHITE_DARK_YAML),
        ("paper-light", PAPER_LIGHT_YAML),
    ] {
        let def = match ThemeDef::from_yaml(yaml) {
            Ok(def) => def,
            Err(err) => {
                errors.push(format!("crates/theme built-in `{label}`: invalid YAML: {err}"));
                continue;
            }
        };
        for key in TokenKey::ALL {
            if !def.tokens.contains_key(&key) {
                errors.push(format!(
                    "crates/theme built-in `{label}`: missing token `{key}`"
                ));
            }
        }
        if def.tokens.len() != TokenKey::ALL.len() {
            errors.push(format!(
                "crates/theme built-in `{label}`: has {} tokens, expected {}",
                def.tokens.len(),
                TokenKey::ALL.len()
            ));
        }
        for key in AnsiColor::ALL {
            if !def.ansi.contains_key(&key) {
                errors.push(format!(
                    "crates/theme built-in `{label}`: missing ANSI color `{key:?}`"
                ));
            }
        }
        if def.ansi.len() != AnsiColor::ALL.len() {
            errors.push(format!(
                "crates/theme built-in `{label}`: has {} ANSI colors, expected {}",
                def.ansi.len(),
                AnsiColor::ALL.len()
            ));
        }
        for key in MetricsKey::ALL {
            if !def.metrics.contains_key(&key) {
                errors.push(format!(
                    "crates/theme built-in `{label}`: missing metrics token `{key}`"
                ));
            }
        }
        if def.metrics.len() != MetricsKey::ALL.len() {
            errors.push(format!(
                "crates/theme built-in `{label}`: has {} metrics, expected {}",
                def.metrics.len(),
                MetricsKey::ALL.len()
            ));
        }
        if !def.icons.is_empty() {
            errors.push(format!(
                "crates/theme built-in `{label}`: icons palette should stay empty (fallback via IconKey::default_color)"
            ));
        }
        match registry.resolve(label) {
            Ok(resolved) => {
                if let Err(err) = resolved.validate_required() {
                    errors.push(format!("crates/theme built-in `{label}`: {err}"));
                }
            }
            Err(err) => errors.push(format!("crates/theme built-in `{label}`: {err}")),
        }
    }
}

fn check_token_tables(content: &str, errors: &mut Vec<String>) {
    let expected: BTreeMap<&str, TokenKey> = TokenKey::ALL
        .iter()
        .map(|key| (key.as_str(), *key))
        .collect();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut in_tokens = false;
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("### 2.1") {
            in_tokens = true;
            continue;
        }
        if trimmed.starts_with("### 2.6") {
            in_tokens = false;
        }
        if !in_tokens {
            continue;
        }
        let Some(cells) = parse_table_cells(line) else {
            continue;
        };
        let Some(key) = cells.first().and_then(|cell| strip_backticks(cell)) else {
            continue;
        };
        if !expected.contains_key(key.as_str()) {
            errors.push(format!(
                "{DOC_FILE}:{}: unknown token `{key}` in token table",
                idx + 1
            ));
            continue;
        }
        *seen.entry(key).or_default() += 1;
    }
    for key in expected.keys() {
        match seen.get(*key).copied().unwrap_or(0) {
            0 => errors.push(format!("{DOC_FILE}: token table is missing `{key}`")),
            1 => {}
            n => errors.push(format!(
                "{DOC_FILE}: token `{key}` appears {n} times in token tables"
            )),
        }
    }
}

fn check_icon_table(content: &str, errors: &mut Vec<String>) {
    let expected: BTreeMap<&str, IconKey> = IconKey::ALL
        .iter()
        .map(|key| (key.as_str(), *key))
        .collect();
    let mut seen: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut in_icons = false;
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("### 2.6") {
            in_icons = true;
            continue;
        }
        if trimmed.starts_with("### 2.7") {
            in_icons = false;
        }
        if !in_icons {
            continue;
        }
        let Some(cells) = parse_table_cells(line) else {
            continue;
        };
        if cells.len() < 2 {
            continue;
        }
        let Some(key) = strip_backticks(&cells[0]) else {
            continue;
        };
        let Some(color) = strip_backticks(&cells[1]) else {
            continue;
        };
        if !expected.contains_key(key.as_str()) {
            errors.push(format!(
                "{DOC_FILE}:{}: unknown icon key `{key}` in icon palette table",
                idx + 1
            ));
            continue;
        }
        if let Some((_, prev_idx)) = seen.insert(key, (color, idx + 1)) {
            errors.push(format!(
                "{DOC_FILE}:{}: duplicate icon key row (first at line {prev_idx})",
                idx + 1
            ));
        }
    }
    for (key, icon) in &expected {
        let expected_hex = icon.default_color().to_hex().to_ascii_uppercase();
        match seen.get(*key) {
            None => errors.push(format!("{DOC_FILE}: icon table is missing `{key}`")),
            Some((color, line_no)) => {
                if color.to_ascii_uppercase() != expected_hex {
                    errors.push(format!(
                        "{DOC_FILE}:{line_no}: icon `{key}` default is `{color}` but IconKey::default_color() is `{expected_hex}`"
                    ));
                }
            }
        }
    }
}

fn check_metrics_table(content: &str, errors: &mut Vec<String>) {
    let expected: BTreeMap<&str, MetricsKey> = MetricsKey::ALL
        .iter()
        .map(|key| (key.as_str(), *key))
        .collect();
    let mut seen: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for (idx, line) in content.lines().enumerate() {
        let Some(cells) = parse_table_cells(line) else {
            continue;
        };
        if cells.len() < 2 {
            continue;
        }
        let Some(first) = strip_backticks(&cells[0]) else {
            continue;
        };
        let Some(key) = first.strip_prefix("metrics.") else {
            continue;
        };
        let Some(value) = strip_backticks(&cells[1]) else {
            continue;
        };
        if !expected.contains_key(key) {
            errors.push(format!(
                "{DOC_FILE}:{}: unknown metrics token `metrics.{key}`",
                idx + 1
            ));
            continue;
        }
        if let Some((_, prev_idx)) = seen.insert(key.to_string(), (value, idx + 1)) {
            errors.push(format!(
                "{DOC_FILE}:{}: duplicate metrics row for `metrics.{key}` (first at line {prev_idx})",
                idx + 1
            ));
        }
    }
    for (key, metric) in &expected {
        let expected_value = metric.default_value();
        match seen.get(*key) {
            None => errors.push(format!(
                "{DOC_FILE}: metrics table is missing `metrics.{key}` (default {expected_value})"
            )),
            Some((raw, line_no)) => match raw.parse::<f32>() {
                Ok(value) if (value - expected_value).abs() <= 1e-6 => {}
                Ok(value) => errors.push(format!(
                    "{DOC_FILE}:{line_no}: `metrics.{key}` documents `{value}`, code default is `{expected_value}`"
                )),
                Err(_) => errors.push(format!(
                    "{DOC_FILE}:{line_no}: `metrics.{key}` has non-numeric default `{raw}`"
                )),
            },
        }
    }
}

fn render_yaml_block(yaml: &str) -> String {
    let mut out = String::from("  ```yaml");
    for line in yaml.trim().lines() {
        out.push('\n');
        if !line.trim().is_empty() {
            out.push_str("  ");
            out.push_str(line.trim_end());
        }
    }
    out.push_str("\n  ```");
    out
}

fn parse_table_cells(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('|') || !trimmed.ends_with('|') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if chars.peek() == Some(&'|') {
                current.push('|');
                chars.next();
            } else {
                current.push(ch);
            }
        } else if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    cells.push(current.trim().to_string());
    Some(cells)
}

fn strip_backticks(cell: &str) -> Option<String> {
    let trimmed = cell.trim();
    let inner = trimmed.strip_prefix('`')?.strip_suffix('`')?;
    if inner.is_empty() {
        return None;
    }
    Some(inner.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_block_is_indented_for_docs() {
        let rendered = render_yaml_block("\nid: demo\n\nmetrics:\n  a: 1\n");
        assert_eq!(
            rendered,
            "  ```yaml\n  id: demo\n\n  metrics:\n    a: 1\n  ```"
        );
    }
}
