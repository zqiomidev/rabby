//! `global.yaml` `plugins` section helpers for the CLI (docs/03 §5).
//!
//! Plugin enablement and grants live in the `global` Profile (Profile-first
//! principle), under:
//!
//! ```yaml
//! plugins:
//!   entries:
//!     com.example.notifier:
//!       enabled: true
//!       operations: [session.list, session.read]
//!       events: [session.state_changed]
//! ```

use dotterm_protocol::{
    is_known_plugin_event, is_known_plugin_operation, is_plugin_forbidden_permission,
    is_valid_plugin_id,
};
use dotterm_profile::{GlobalPluginEntry, GlobalPluginsConfig};

#[derive(Debug, Clone, Default)]
pub struct GlobalPluginEntryUpdate {
    pub id: String,
    /// `Some(true)` enable, `Some(false)` disable, `None` leave unchanged.
    pub enabled: Option<bool>,
    /// Replace granted operations when `Some`; `None` preserves existing.
    pub operations: Option<Vec<String>>,
    /// Replace granted events when `Some`; `None` preserves existing.
    pub events: Option<Vec<String>>,
}

/// Builtin plugins are enabled by default; only an explicit
/// `plugins.entries.<id>.enabled: false` disables them (grants are ignored for
/// builtin plugins, whose permissions are fixed by their embedded manifest).
pub fn is_builtin_enabled(config: Option<&GlobalPluginsConfig>, plugin_id: &str) -> bool {
    config
        .and_then(|cfg| cfg.entries.get(plugin_id))
        .map(|entry| entry.enabled)
        .unwrap_or(true)
}

/// Extract and strictly parse the `plugins` section from global YAML text.
pub fn parse_plugins_yaml(content: &str) -> Result<Option<GlobalPluginsConfig>, String> {
    let value: serde_json::Value =
        serde_yaml::from_str(content).map_err(|e| format!("invalid YAML: {e}"))?;
    dotterm_profile::parse_plugins_strict(&value).map_err(|e| format!("invalid plugins section: {e}"))
}

fn validate_grant_list(list: &[String], is_ops: bool) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for raw in list {
        let name = raw.trim();
        if name.is_empty() {
            return Err("permission names must not be empty".into());
        }
        if is_plugin_forbidden_permission(name) || dotterm_profile::is_secret_like(name) {
            return Err(format!(
                "permission '{name}' touches secret/keychain material and can never be granted to a plugin"
            ));
        }
        let known = if is_ops {
            is_known_plugin_operation(name)
        } else {
            is_known_plugin_event(name)
        };
        if !known {
            let supported = if is_ops {
                dotterm_protocol::PLUGIN_OPERATIONS.join(", ")
            } else {
                dotterm_protocol::PLUGIN_EVENTS.join(", ")
            };
            return Err(format!(
                "unknown plugin {} '{name}' (supported: {supported})",
                if is_ops { "operation" } else { "event" }
            ));
        }
        if !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

/// Patch the `plugins.entries.<id>` entry in a global Profile document.
///
/// Unknown top-level content is preserved (the document is re-serialized as
/// YAML; comments are not retained).
pub fn patch_global_plugins(
    content: &str,
    update: &GlobalPluginEntryUpdate,
) -> Result<String, String> {
    let id = update.id.trim();
    if !is_valid_plugin_id(id) {
        return Err(format!(
            "invalid plugin id '{id}': expected 1–128 lowercase [a-z0-9._-] starting with an alphanumeric"
        ));
    }
    let ops = match &update.operations {
        Some(list) => Some(validate_grant_list(list, true)?),
        None => None,
    };
    let events = match &update.events {
        Some(list) => Some(validate_grant_list(list, false)?),
        None => None,
    };

    let root_value: serde_yaml::Value =
        serde_yaml::from_str(content).map_err(|e| format!("invalid YAML: {e}"))?;
    let Some(root_map) = root_value.as_mapping().cloned() else {
        return Err("global Profile root must be a YAML mapping".into());
    };
    let kind = root_map
        .get(serde_yaml::Value::String("kind".into()))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !kind.is_empty() && kind != "global" {
        return Err(format!(
            "plugins can only be configured in a kind: global Profile (found kind: {kind})"
        ));
    }

    let plugins_key = serde_yaml::Value::String("plugins".into());
    let entries_key = serde_yaml::Value::String("entries".into());
    let id_key = serde_yaml::Value::String(id.into());

    let mut root_map = root_map;
    let mut plugins_map = match root_map.get(&plugins_key) {
        None => serde_yaml::Mapping::new(),
        Some(v) => v
            .as_mapping()
            .cloned()
            .ok_or_else(|| "plugins section must be a mapping with an entries map".to_string())?,
    };
    let mut entries_map = match plugins_map.get(&entries_key) {
        None => serde_yaml::Mapping::new(),
        Some(v) => v
            .as_mapping()
            .cloned()
            .ok_or_else(|| "plugins.entries must be a mapping".to_string())?,
    };
    let existing = entries_map.get(&id_key).and_then(|v| v.as_mapping()).cloned();
    let existing_enabled = existing
        .as_ref()
        .and_then(|m| m.get(serde_yaml::Value::String("enabled".into())))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let existing_ops = existing
        .as_ref()
        .and_then(|m| m.get(serde_yaml::Value::String("operations".into())))
        .and_then(|v| v.as_sequence())
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let existing_events = existing
        .as_ref()
        .and_then(|m| m.get(serde_yaml::Value::String("events".into())))
        .and_then(|v| v.as_sequence())
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let enabled = update.enabled.unwrap_or(existing_enabled);
    let final_ops = match ops {
        Some(list) => list,
        None => validate_grant_list(&existing_ops, true)?,
    };
    let final_events = match events {
        Some(list) => list,
        None => validate_grant_list(&existing_events, false)?,
    };

    let expected = GlobalPluginEntry {
        enabled,
        operations: final_ops,
        events: final_events,
    };
    let mut entry = serde_yaml::Mapping::new();
    entry.insert(
        serde_yaml::Value::String("enabled".into()),
        serde_yaml::Value::Bool(expected.enabled),
    );
    entry.insert(
        serde_yaml::Value::String("operations".into()),
        serde_yaml::Value::Sequence(
            expected
                .operations
                .iter()
                .cloned()
                .map(serde_yaml::Value::String)
                .collect(),
        ),
    );
    entry.insert(
        serde_yaml::Value::String("events".into()),
        serde_yaml::Value::Sequence(
            expected
                .events
                .iter()
                .cloned()
                .map(serde_yaml::Value::String)
                .collect(),
        ),
    );
    entries_map.insert(id_key, serde_yaml::Value::Mapping(entry));
    plugins_map.insert(entries_key, serde_yaml::Value::Mapping(entries_map));
    root_map.insert(plugins_key, serde_yaml::Value::Mapping(plugins_map));

    // Prefer the line-based patch so man-style comments in user global.yaml
    // survive `dotterm plugin enable/disable`. Fall back to re-serializing only
    // for uncommon flow-style documents that cannot be patched safely.
    if let Some(patched) = patch_plugins_text(content, id, &expected) {
        if let Ok(Some(cfg)) = parse_plugins_yaml(&patched) {
            if cfg.entries.get(id) == Some(&expected) {
                return Ok(patched);
            }
        }
    }

    serde_yaml::to_string(&serde_yaml::Value::Mapping(root_map))
        .map_err(|e| format!("failed to serialize updated global Profile: {e}"))
}

fn plugin_lines(content: &str) -> Vec<String> {
    content.lines().map(str::to_string).collect()
}

fn line_indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

fn is_comment_or_blank(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// Split a YAML line into code and trailing comment outside quotes.
fn split_comment(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if byte == b'\'' {
                in_single = false;
            }
            continue;
        }
        match byte {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if idx == 0 || bytes[idx - 1].is_ascii_whitespace() => {
                return (&line[..idx], &line[idx..]);
            }
            _ => {}
        }
    }
    (line, "")
}

fn key_and_rest(line: &str) -> Option<(String, &str)> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') || trimmed.is_empty() {
        return None;
    }
    let colon = trimmed.find(':')?;
    let key = trimmed[..colon]
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_string();
    Some((key, &trimmed[colon + 1..]))
}

fn has_inline_value(rest: &str) -> bool {
    let (code, _) = split_comment(rest);
    !code.trim().is_empty()
}

/// End index of a YAML block starting at `start` within `max_end`: stops at the
/// next non-comment line at indent <= the header's indent.
fn block_end_index(lines: &[String], start: usize, max_end: usize) -> usize {
    let base = line_indent(&lines[start]);
    for (idx, line) in lines.iter().enumerate().take(max_end).skip(start + 1) {
        if is_comment_or_blank(line) {
            continue;
        }
        if line_indent(line) <= base {
            return idx;
        }
    }
    max_end
}

fn find_child_key(
    lines: &[String],
    start: usize,
    end: usize,
    indent: usize,
    key: &str,
) -> Option<usize> {
    for (idx, line) in lines.iter().enumerate().take(end).skip(start + 1) {
        if is_comment_or_blank(line) || line_indent(line) != indent {
            continue;
        }
        if let Some((name, _)) = key_and_rest(line) {
            if name == key {
                return Some(idx);
            }
        }
    }
    None
}

fn first_child_indent(lines: &[String], start: usize, end: usize) -> Option<usize> {
    let base = line_indent(&lines[start]);
    for line in lines.iter().take(end).skip(start + 1) {
        if is_comment_or_blank(line) {
            continue;
        }
        let indent = line_indent(line);
        if indent > base {
            return Some(indent);
        }
    }
    None
}

/// Insert point for new child lines inside a block: immediately after the last
/// real child content line, before trailing blank/comment lines (so comments
/// belonging to the next sibling are not split).
fn content_insert_index(lines: &[String], start: usize, end: usize) -> usize {
    let base = line_indent(&lines[start]);
    let mut insert = start + 1;
    for (idx, line) in lines.iter().enumerate().take(end).skip(start + 1) {
        if is_comment_or_blank(line) {
            continue;
        }
        if line_indent(line) > base {
            insert = idx + 1;
        }
    }
    insert
}

fn desired_field_lines(field_indent: usize, key: &str, value: &str, comment: &str) -> String {
    let mut line = format!("{}{}: {}", " ".repeat(field_indent), key, value);
    let comment = comment.trim_end();
    if !comment.is_empty() {
        // Re-emit the original comment at the field's indentation.
        line.push(' ');
        line.push_str(comment);
    }
    line
}

fn entry_lines(entry_indent: usize, id: &str, entry: &GlobalPluginEntry) -> Vec<String> {
    let field_indent = entry_indent + 2;
    let ops = entry.operations.join(", ");
    let events = entry.events.join(", ");
    vec![
        format!("{}{}:", " ".repeat(entry_indent), id),
        format!(
            "{}enabled: {}",
            " ".repeat(field_indent),
            if entry.enabled { "true" } else { "false" }
        ),
        format!("{}operations: [{}]", " ".repeat(field_indent), ops),
        format!("{}events: [{}]", " ".repeat(field_indent), events),
    ]
}

/// Line-based patch of `plugins.entries.<id>` preserving comments, unrelated
/// sections and formatting. Returns `None` when the document uses flow style
/// or has a structure that cannot be patched safely (caller falls back).
fn patch_plugins_text(content: &str, id: &str, entry: &GlobalPluginEntry) -> Option<String> {
    let trailing_newline = content.ends_with('\n') || content.is_empty();
    let mut lines = plugin_lines(content);
    let plugins_start = lines
        .iter()
        .position(|line| line_indent(line) == 0 && key_and_rest(line).map(|(k, _)| k == "plugins").unwrap_or(false));
    let Some(plugins_start) = plugins_start else {
        // Append a new top-level `plugins:` block after existing content/comments.
        let mut insert_at = lines.len();
        while insert_at > 0 && lines[insert_at - 1].trim().is_empty() {
            insert_at -= 1;
        }
        let mut block: Vec<String> = Vec::new();
        if insert_at > 0 {
            block.push(String::new());
        }
        block.push("plugins:".into());
        block.push("  entries:".into());
        block.extend(entry_lines(4, id, entry));
        lines.splice(insert_at..insert_at, block);
        let mut out = lines.join("\n");
        if trailing_newline && !out.ends_with('\n') {
            out.push('\n');
        }
        return Some(out);
    };
    if has_inline_value(key_and_rest(&lines[plugins_start]).map(|(_, r)| r).unwrap_or("")) {
        return None;
    }
    let plugins_end = block_end_index(&lines, plugins_start, lines.len());
    let entries_indent = first_child_indent(&lines, plugins_start, plugins_end).unwrap_or(2);

    let Some(entries_start) = find_child_key(&lines, plugins_start, plugins_end, entries_indent, "entries") else {
        // Insert a new `entries:` block inside `plugins:`.
        let insert_at = content_insert_index(&lines, plugins_start, plugins_end);
        let entry_indent = entries_indent + 2;
        let mut block = vec![format!("{}entries:", " ".repeat(entries_indent))];
        block.extend(entry_lines(entry_indent, id, entry));
        lines.splice(insert_at..insert_at, block);
        let mut out = lines.join("\n");
        if trailing_newline && !out.ends_with('\n') {
            out.push('\n');
        }
        return Some(out);
    };
    if has_inline_value(key_and_rest(&lines[entries_start]).map(|(_, r)| r).unwrap_or("")) {
        return None;
    }
    let entries_end = block_end_index(&lines, entries_start, plugins_end);
    let entry_indent = first_child_indent(&lines, entries_start, entries_end).unwrap_or(entries_indent + 2);

    let existing_entry = (entries_start + 1..entries_end).find(|&idx| {
        if is_comment_or_blank(&lines[idx]) || line_indent(&lines[idx]) != entry_indent {
            return false;
        }
        key_and_rest(&lines[idx])
            .map(|(name, _)| name == id)
            .unwrap_or(false)
    });

    match existing_entry {
        None => {
            let insert_at = content_insert_index(&lines, entries_start, entries_end);
            lines.splice(insert_at..insert_at, entry_lines(entry_indent, id, entry));
        }
        Some(entry_start) => {
            let rest = key_and_rest(&lines[entry_start]).map(|(_, r)| r).unwrap_or("");
            if has_inline_value(rest) {
                return None;
            }
            let entry_end = block_end_index(&lines, entry_start, entries_end);
            let field_indent =
                first_child_indent(&lines, entry_start, entry_end).unwrap_or(entry_indent + 2);

            let values: [(&str, String); 3] = [
                ("enabled", if entry.enabled { "true".into() } else { "false".into() }),
                ("operations", format!("[{}]", entry.operations.join(", "))),
                ("events", format!("[{}]", entry.events.join(", "))),
            ];
            let mut edits: Vec<(usize, usize, Vec<String>)> = Vec::new();
            let mut missing: Vec<String> = Vec::new();
            for (key, value) in &values {
                let found = (entry_start + 1..entry_end).find(|&idx| {
                    if is_comment_or_blank(&lines[idx]) || line_indent(&lines[idx]) != field_indent {
                        return false;
                    }
                    key_and_rest(&lines[idx])
                        .map(|(name, _)| name == *key)
                        .unwrap_or(false)
                });
                match found {
                    Some(field_idx) => {
                        let (_, old_comment) = split_comment(&lines[field_idx]);
                        let rest = key_and_rest(&lines[field_idx]).map(|(_, r)| r).unwrap_or("");
                        // Remove block-style continuation lines for this field;
                        // preserve any comment lines found inside the block.
                        let mut end = field_idx + 1;
                        let mut preserved_comments: Vec<String> = Vec::new();
                        if !has_inline_value(rest) {
                            while end < entry_end {
                                let line = &lines[end];
                                if line.trim().is_empty() {
                                    end += 1;
                                    continue;
                                }
                                if line.trim_start().starts_with('#') {
                                    if line_indent(line) > field_indent {
                                        preserved_comments.push(line.clone());
                                        end += 1;
                                        continue;
                                    }
                                    break;
                                }
                                if line_indent(line) > field_indent {
                                    end += 1;
                                    continue;
                                }
                                break;
                            }
                            // Keep trailing blank lines outside the replaced span.
                            while end > field_idx + 1 && lines[end - 1].trim().is_empty() {
                                end -= 1;
                            }
                        }
                        let mut replacement = vec![desired_field_lines(
                            field_indent,
                            key,
                            value,
                            old_comment,
                        )];
                        replacement.extend(preserved_comments);
                        edits.push((field_idx, end, replacement));
                    }
                    None => missing.push(format!(
                        "{}{}: {}",
                        " ".repeat(field_indent),
                        key,
                        value
                    )),
                }
            }
            if !missing.is_empty() {
                let insert_at = content_insert_index(&lines, entry_start, entry_end);
                if let Some(edit) = edits
                    .iter_mut()
                    .find(|(from, to, _)| *from <= insert_at && insert_at <= *to)
                {
                    // Insertion point falls inside a replaced field's span:
                    // emit the missing fields right after the replacement.
                    edit.2.extend(missing);
                } else {
                    edits.push((insert_at, insert_at, missing));
                }
            }
            edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
            for (from, to, replacement) in edits {
                lines.splice(from..to, replacement);
            }
        }
    }

    let mut out = lines.join("\n");
    if trailing_newline && !out.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// Convenience wrapper for enable/disable commands.
pub fn set_plugin_enabled(
    content: &str,
    id: &str,
    enabled: bool,
    operations: Option<Vec<String>>,
    events: Option<Vec<String>>,
) -> Result<String, String> {
    patch_global_plugins(
        content,
        &GlobalPluginEntryUpdate {
            id: id.to_string(),
            enabled: Some(enabled),
            operations,
            events,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLOBAL: &str = r#"schema_version: 1
id: global
kind: global
app:
  theme: graphite-dark
"#;

    #[test]
    fn enable_writes_entry_and_preserves_other_sections() {
        let updated = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["session.list".into(), "session.read".into()]),
            Some(vec!["session.state_changed".into()]),
        )
        .unwrap();
        let cfg = parse_plugins_yaml(&updated).unwrap().unwrap();
        let entry = cfg.entries.get("com.example.notifier").unwrap();
        assert!(entry.enabled);
        assert_eq!(entry.operations, vec!["session.list", "session.read"]);
        assert_eq!(entry.events, vec!["session.state_changed"]);
        // Other sections survive the round-trip.
        let value: serde_json::Value = serde_yaml::from_str(&updated).unwrap();
        assert_eq!(value["app"]["theme"], "graphite-dark");
        assert_eq!(value["kind"], "global");
    }

    #[test]
    fn disable_preserves_existing_grants() {
        let enabled = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["session.list".into()]),
            None,
        )
        .unwrap();
        let disabled = set_plugin_enabled(&enabled, "com.example.notifier", false, None, None).unwrap();
        let cfg = parse_plugins_yaml(&disabled).unwrap().unwrap();
        let entry = cfg.entries.get("com.example.notifier").unwrap();
        assert!(!entry.enabled);
        assert_eq!(entry.operations, vec!["session.list"]);
    }

    #[test]
    fn forbidden_and_unknown_grants_are_rejected() {
        let err = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["secret.resolve".into()]),
            None,
        )
        .unwrap_err();
        assert!(err.contains("hard-forbidden") || err.contains("secret"), "{err}");
        let err = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            None,
            Some(vec!["keychain.read".into()]),
        )
        .unwrap_err();
        assert!(err.contains("secret"), "{err}");
        let err = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["bogus.op".into()]),
            None,
        )
        .unwrap_err();
        assert!(err.contains("unknown plugin operation"), "{err}");
        let err = set_plugin_enabled(GLOBAL, "Bad ID", true, None, None).unwrap_err();
        assert!(err.contains("invalid plugin id"), "{err}");
    }

    #[test]
    fn non_global_document_is_rejected() {
        let terminal = "schema_version: 1\nid: local\nkind: terminal\n";
        let err = set_plugin_enabled(terminal, "com.example.notifier", true, None, None).unwrap_err();
        assert!(err.contains("kind: global"), "{err}");
    }

    #[test]
    fn plugin_patch_preserves_comments_unrelated_sections_and_existing_entries() {
        let commented = r#"# ============================================================================
# man header comment
# ============================================================================
schema_version: 1
id: global
kind: global
# app section comment
app:
  theme: graphite-dark # keep theme comment
workspace:
  sidebar_width: 240
# plugins section comment
plugins:
  # entries intro comment
  entries:
    # other plugin comment
    com.example.other:
      enabled: true
      operations: [session.list]
      events: []

# trailing section comment
logging:
  level: info
"#;
        let enabled = set_plugin_enabled(
            commented,
            "com.example.notifier",
            true,
            Some(vec!["session.list".into(), "session.read".into()]),
            Some(vec!["session.opened".into()]),
        )
        .unwrap();
        for comment in [
            "# man header comment",
            "# app section comment",
            "# keep theme comment",
            "# plugins section comment",
            "# entries intro comment",
            "# other plugin comment",
            "# trailing section comment",
        ] {
            assert!(enabled.contains(comment), "lost comment {comment}:\n{enabled}");
        }
        let cfg = parse_plugins_yaml(&enabled).unwrap().unwrap();
        assert!(cfg.entries.contains_key("com.example.other"));
        assert_eq!(
            cfg.entries.get("com.example.other").unwrap().operations,
            vec!["session.list"]
        );
        let added = cfg.entries.get("com.example.notifier").unwrap();
        assert!(added.enabled);
        assert_eq!(added.operations, vec!["session.list", "session.read"]);
        assert_eq!(added.events, vec!["session.opened"]);

        // Disabling keeps every comment and the existing grants.
        let disabled = set_plugin_enabled(&enabled, "com.example.notifier", false, None, None).unwrap();
        for comment in [
            "# man header comment",
            "# plugins section comment",
            "# trailing section comment",
        ] {
            assert!(disabled.contains(comment), "lost comment {comment}:\n{disabled}");
        }
        let cfg = parse_plugins_yaml(&disabled).unwrap().unwrap();
        let entry = cfg.entries.get("com.example.notifier").unwrap();
        assert!(!entry.enabled);
        assert_eq!(entry.operations, vec!["session.list", "session.read"]);
        assert_eq!(entry.events, vec!["session.opened"]);

        // Block-style lists from hand-edited files are rewritten cleanly while
        // comments inside/around them survive.
        let block_style = r#"# header
schema_version: 1
id: global
kind: global
plugins:
  entries:
    com.example.notifier:
      # comment above enabled
      enabled: false # inline enabled comment
      operations:
        # keep list comment
        - session.list
      events: []
"#;
        let migrated = set_plugin_enabled(
            block_style,
            "com.example.notifier",
            true,
            Some(vec!["session.list".into(), "session.read".into()]),
            None,
        )
        .unwrap();
        assert!(migrated.contains("# header"));
        assert!(migrated.contains("# comment above enabled"));
        assert!(migrated.contains("# inline enabled comment"));
        assert!(migrated.contains("# keep list comment"), "{migrated}");
        assert!(!migrated.contains("- session.list"), "{migrated}");
        let cfg = parse_plugins_yaml(&migrated).unwrap().unwrap();
        let entry = cfg.entries.get("com.example.notifier").unwrap();
        assert!(entry.enabled);
        assert_eq!(entry.operations, vec!["session.list", "session.read"]);
    }
}
