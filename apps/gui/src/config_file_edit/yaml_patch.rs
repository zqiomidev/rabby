//! Comment-preserving YAML field patching and top-level id replacement for
//! Profile documents (`profile.save` keeps comments intact).



use serde_yaml::{Mapping, Value};

// ---------------------------------------------------------------------------
// Comment-preserving YAML patching
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum PatchValue {
    /// YAML scalar string (quoted when needed).
    Scalar(String),
    /// Already-validated unsigned integer scalar (never quoted).
    Number(String),
    /// YAML boolean scalar (`true` / `false`).
    Bool(bool),
    /// YAML flow sequence of strings (`[a, "b c"]`).
    List(Vec<String>),
    /// Block mapping (`KEY: value` lines).
    Map(Vec<(String, String)>),
    /// Arbitrary YAML value rendered as an indented block (lists of maps etc.).
    Yaml(serde_yaml::Value),
    /// Remove the key (and its value block) when present.
    Remove,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldPatch {
    pub path: String,
    pub value: PatchValue,
}

impl FieldPatch {
    pub fn at(path: impl Into<String>, value: PatchValue) -> Self {
        Self { path: path.into(), value }
    }

    pub fn scalar(path: impl Into<String>, value: impl Into<String>) -> Self {
        Self { path: path.into(), value: PatchValue::Scalar(value.into()) }
    }

    pub fn number(path: impl Into<String>, value: impl Into<String>) -> Self {
        Self { path: path.into(), value: PatchValue::Number(value.into()) }
    }

    pub fn bool(path: impl Into<String>, value: bool) -> Self {
        Self { path: path.into(), value: PatchValue::Bool(value) }
    }

    pub fn list(path: impl Into<String>, items: Vec<String>) -> Self {
        Self { path: path.into(), value: PatchValue::List(items) }
    }

    pub fn map(path: impl Into<String>, entries: Vec<(String, String)>) -> Self {
        Self { path: path.into(), value: PatchValue::Map(entries) }
    }

    pub fn yaml(path: impl Into<String>, value: serde_yaml::Value) -> Self {
        Self { path: path.into(), value: PatchValue::Yaml(value) }
    }

    pub fn remove(path: impl Into<String>) -> Self {
        Self { path: path.into(), value: PatchValue::Remove }
    }
}

/// Patch fields in a Profile YAML document while preserving comments and
/// untouched lines. Falls back to a comment-less re-serialization only when
/// the document is flow-style / structurally unpatchable.
pub fn patch_yaml_fields(content: &str, patches: &[FieldPatch]) -> String {
    // Never touch malformed or non-mapping documents: Core keeps its previous
    // valid state for unparseable files, and rebuilding from garbage would
    // destroy user content.
    match serde_yaml::from_str::<Value>(content) {
        Ok(Value::Mapping(_)) => {}
        _ => return content.to_string(),
    }
    let mut doc = DocLines::parse(content);
    if try_patch_lines(&mut doc, patches) {
        return doc.render();
    }
    rebuild_with_patches(content, patches)
}

/// Replace the top-level `id:` while preserving all comments. Returns `None`
/// when the document has no top-level `id` mapping entry.
pub fn replace_top_level_id(content: &str, new_id: &str) -> Option<String> {
    let mut doc = DocLines::parse(content);
    let (idx, _, _) = find_child_key(&doc.lines, 0, doc.lines.len(), 0, "id")?;
    let (_, key, rest) = key_of_line(&doc.lines[idx])?;
    let (_, comment) = split_value_comment(&rest);
    let rendered = yaml_scalar_kind(new_id, false);
    doc.lines[idx] = render_key_line(0, &key, Some(&rendered), &comment);
    Some(doc.render())
}

struct DocLines {
    lines: Vec<String>,
    crlf: bool,
    trailing_newline: bool,
}

impl DocLines {
    fn parse(content: &str) -> Self {
        let crlf = content.contains("\r\n");
        let trailing_newline = content.ends_with('\n');
        let mut lines: Vec<String> = content
            .split('\n')
            .map(|line| line.trim_end_matches('\r').to_string())
            .collect();
        if trailing_newline {
            lines.pop();
        }
        if content.is_empty() {
            lines.clear();
        }
        Self { lines, crlf, trailing_newline }
    }

    fn render(&self) -> String {
        let sep = if self.crlf { "\r\n" } else { "\n" };
        let mut out = self.lines.join(sep);
        if self.trailing_newline && !out.is_empty() {
            out.push_str(sep);
        } else if !self.trailing_newline {
            // keep the original absence of a trailing newline
        }
        out
    }
}

fn line_indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

fn is_ignorable(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// Parse a block mapping key line into `(indent, key, rest_after_colon)`,
/// ignoring comments, sequence entries and flow collections.
fn key_of_line(line: &str) -> Option<(usize, String, String)> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("- ") || trimmed == "-" {
        return None;
    }
    let indent = line_indent(line);
    let colon = find_mapping_colon(trimmed)?;
    let key_raw = trimmed[..colon].trim();
    if key_raw.is_empty() {
        return None;
    }
    let key = strip_quotes(key_raw);
    let rest = trimmed[colon + 1..].trim_start().to_string();
    Some((indent, key, rest))
}

fn find_mapping_colon(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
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
            b':' => {
                let next = bytes.get(idx + 1).copied();
                if next.is_none() || next.is_some_and(|b| b == b' ' || b == b'\t' || b == b'\r') {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_quotes(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 {
        let bytes = raw.as_bytes();
        if (bytes[0] == b'"' && bytes[raw.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[raw.len() - 1] == b'\'')
        {
            let inner = &raw[1..raw.len() - 1];
            if bytes[0] == b'"' {
                return serde_json::from_str::<String>(raw).unwrap_or_else(|_| inner.to_string());
            }
            return inner.replace("''", "'");
        }
    }
    raw.to_string()
}

/// Split `rest` (text after `key:`) into the value part and trailing comment.
/// The comment preserves its original leading whitespace (or starts with `#`
/// when the value was empty).
fn split_value_comment(rest: &str) -> (String, String) {
    let bytes = rest.as_bytes();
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
                let value = rest[..idx].trim_end().to_string();
                let comment = rest[value.len()..].trim_end().to_string();
                return (value, comment);
            }
            _ => {}
        }
    }
    (rest.trim_end().to_string(), String::new())
}

fn render_key_line(indent: usize, key: &str, rendered: Option<&str>, comment: &str) -> String {
    let mut line = format!("{}{}:", " ".repeat(indent), key);
    if let Some(value) = rendered {
        if !value.is_empty() {
            line.push(' ');
            line.push_str(value);
        }
    }
    if !comment.is_empty() {
        if comment.starts_with('#') {
            line.push(' ');
        }
        line.push_str(comment);
    }
    line
}

/// Locate a mapping key at `indent` within `[start, end)`. Returns
/// `(key_line_idx, child_start, child_end)` where child_* covers the lines
/// nested below the key until the next sibling at `<= indent`.
fn find_child_key(
    lines: &[String],
    start: usize,
    end: usize,
    indent: usize,
    key: &str,
) -> Option<(usize, usize, usize)> {
    let end = end.min(lines.len());
    for idx in start..end {
        if is_ignorable(&lines[idx]) {
            continue;
        }
        let ind = line_indent(&lines[idx]);
        if ind < indent {
            break;
        }
        if ind == indent {
            if let Some((_, found, _)) = key_of_line(&lines[idx]) {
                if found == key {
                    let mut child_end = end;
                    for (j, line) in lines.iter().enumerate().skip(idx + 1).take(end.saturating_sub(idx + 1)) {
                        if is_ignorable(line) {
                            continue;
                        }
                        if line_indent(line) <= indent {
                            child_end = j;
                            break;
                        }
                    }
                    return Some((idx, idx + 1, child_end));
                }
            }
        }
    }
    None
}

fn mapping_child_indent(
    lines: &[String],
    key_idx: usize,
    child_start: usize,
    child_end: usize,
    parent_indent: usize,
) -> usize {
    for line in lines.iter().take(child_end).skip(child_start) {
        if is_ignorable(line) {
            continue;
        }
        let ind = line_indent(line);
        if ind > parent_indent {
            return ind;
        }
    }
    let _ = key_idx;
    parent_indent + 2
}

fn last_content_index(lines: &[String], start: usize, end: usize) -> Option<usize> {
    let end = end.min(lines.len());
    (start..end).rev().find(|idx| !is_ignorable(&lines[*idx]))
}

fn root_insert_index(lines: &[String]) -> usize {
    match last_content_index(lines, 0, lines.len()) {
        Some(idx) => idx + 1,
        None => 0,
    }
}

/// Insert a new mapping key at the end of the mapping covered by
/// `(start, end)` at `indent`, returning the inserted line index.
fn insert_mapping_key(lines: &mut Vec<String>, start: usize, end: usize, indent: usize, key: &str) -> usize {
    let end = end.min(lines.len());
    let insert_at = match last_content_index(lines, start, end) {
        Some(idx) => idx + 1,
        None => start.min(lines.len()),
    };
    lines.insert(insert_at, format!("{}{}:", " ".repeat(indent), key));
    insert_at
}

/// Try to apply all patches line-by-line. Returns `false` when the document
/// uses unsupported flow style or malformed structure (caller falls back).
fn try_patch_lines(doc: &mut DocLines, patches: &[FieldPatch]) -> bool {
    // Whole-document flow mapping is not patchable line-by-line.
    if let Some(first) = doc.lines.iter().find(|l| !is_ignorable(l)) {
        if first.trim_start().starts_with('{') {
            return false;
        }
    }
    for patch in patches {
        if !apply_field_patch(&mut doc.lines, patch) {
            return false;
        }
    }
    true
}

fn apply_field_patch(lines: &mut Vec<String>, patch: &FieldPatch) -> bool {
    let segments: Vec<&str> = patch.path.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return false;
    }
    // Walk / create parent mappings. `range` is the child range of the current
    // mapping; `key_indent` is the indentation of keys inside it.
    let mut range_start = 0usize;
    let mut range_end = lines.len();
    let mut key_indent = 0usize;
    let mut root_created = false;
    for seg in &segments[..segments.len() - 1] {
        if let Some((key_idx, child_start, child_end, _indent, rest)) =
            find_child_key_full(lines, range_start, range_end, key_indent, seg)
        {
            let (value, _) = split_value_comment(&rest);
            if !value.is_empty() {
                // `parent: {...}` / `parent: scalar` — cannot append children.
                return false;
            }
            let child_indent = mapping_child_indent(lines, key_idx, child_start, child_end, key_indent);
            range_start = child_start;
            range_end = child_end;
            key_indent = child_indent;
        } else {
            let insert_at = if root_created || (range_start == 0 && range_end == lines.len() && key_indent == 0) {
                let idx = root_insert_index(lines);
                lines.insert(idx, format!("{}{}:", " ".repeat(key_indent), seg));
                root_created = true;
                idx
            } else {
                insert_mapping_key(lines, range_start, range_end, key_indent, seg)
            };
            // Newly created mapping is empty: subsequent children live at +2.
            range_start = insert_at + 1;
            range_end = insert_at + 1;
            key_indent += 2;
        }
    }

    let leaf = segments[segments.len() - 1];
    let found = find_child_key_full(lines, range_start, range_end, key_indent, leaf);
    let remove = match &patch.value {
        PatchValue::Remove => true,
        PatchValue::List(items) => items.is_empty(),
        PatchValue::Map(entries) => entries.is_empty(),
        _ => false,
    };

    match found {
        Some((idx, child_start, child_end, indent, rest)) => {
            let (_, comment) = split_value_comment(&rest);
            if remove {
                remove_key_block(lines, idx, child_start, child_end, indent);
                return true;
            }
            // Remove old non-comment child lines (block value) before writing.
            remove_non_ignorable_children(lines, idx, indent);
            // Indices after child_start may have shifted; recompute idx/comment intact.
            for removed in 0.. {
                // no-op placeholder to keep structure clear
                let _ = removed;
                break;
            }
            write_value_at(lines, idx, indent, leaf, &patch.value, &comment, true);
            true
        }
        None => {
            if remove {
                return true;
            }
            let insert_at = match last_content_index(lines, range_start, range_end) {
                Some(idx) => idx + 1,
                None => range_start.min(lines.len()),
            };
            let placeholder = render_key_line(key_indent, leaf, None, "");
            lines.insert(insert_at, placeholder);
            write_value_at(lines, insert_at, key_indent, leaf, &patch.value, "", false);
            true
        }
    }
}

fn find_child_key_full(
    lines: &[String],
    start: usize,
    end: usize,
    indent: usize,
    key: &str,
) -> Option<(usize, usize, usize, usize, String)> {
    let (idx, child_start, child_end) = find_child_key(lines, start, end, indent, key)?;
    let (ind, _, rest) = key_of_line(&lines[idx])?;
    Some((idx, child_start, child_end, ind, rest))
}

/// Remove a key line and all non-comment nested value lines beneath it.
fn remove_key_block(lines: &mut Vec<String>, key_idx: usize, child_start: usize, child_end: usize, key_indent: usize) {
    let end = child_end.min(lines.len());
    let mut remove_indices: Vec<usize> = vec![key_idx];
    for idx in child_start..end {
        if is_ignorable(&lines[idx]) {
            continue;
        }
        if line_indent(&lines[idx]) > key_indent {
            remove_indices.push(idx);
        }
    }
    remove_indices.sort_unstable();
    remove_indices.dedup();
    for idx in remove_indices.into_iter().rev() {
        if idx < lines.len() {
            lines.remove(idx);
        }
    }
}

/// Remove non-comment lines nested under `key_idx` (its block value).
fn remove_non_ignorable_children(lines: &mut Vec<String>, key_idx: usize, key_indent: usize) {
    let mut end = lines.len();
    for (j, line) in lines.iter().enumerate().skip(key_idx + 1) {
        if is_ignorable(line) {
            continue;
        }
        if line_indent(line) <= key_indent {
            end = j;
            break;
        }
    }
    let mut remove_indices: Vec<usize> = Vec::new();
    for idx in (key_idx + 1)..end {
        if !is_ignorable(&lines[idx]) && line_indent(&lines[idx]) > key_indent {
            remove_indices.push(idx);
        }
    }
    for idx in remove_indices.into_iter().rev() {
        lines.remove(idx);
    }
}

fn write_value_at(
    lines: &mut Vec<String>,
    key_idx: usize,
    key_indent: usize,
    key: &str,
    value: &PatchValue,
    comment: &str,
    _replacing: bool,
) {
    match value {
        PatchValue::Scalar(raw) => {
            let rendered = yaml_scalar(raw);
            lines[key_idx] = render_key_line(key_indent, key, Some(&rendered), comment);
        }
        PatchValue::Number(raw) => {
            let rendered = raw.trim();
            lines[key_idx] = render_key_line(key_indent, key, Some(rendered), comment);
        }
        PatchValue::Bool(value) => {
            lines[key_idx] = render_key_line(
                key_indent,
                key,
                Some(if *value { "true" } else { "false" }),
                comment,
            );
        }
        PatchValue::Yaml(value) => {
            lines[key_idx] = render_key_line(key_indent, key, None, comment);
            let rendered = serde_yaml::to_string(value).unwrap_or_default();
            let child_indent = key_indent + 2;
            let new_lines: Vec<String> = rendered
                .trim_end_matches('\n')
                .lines()
                .map(|line| format!("{}{}", " ".repeat(child_indent), line))
                .collect();
            lines.splice(key_idx + 1..key_idx + 1, new_lines);
        }
        PatchValue::List(items) => {
            let rendered = if items.is_empty() {
                "[]".to_string()
            } else {
                let inner: Vec<String> = items.iter().map(|item| yaml_scalar(item)).collect();
                format!("[{}]", inner.join(", "))
            };
            lines[key_idx] = render_key_line(key_indent, key, Some(&rendered), comment);
        }
        PatchValue::Map(entries) => {
            if entries.is_empty() {
                lines[key_idx] = render_key_line(key_indent, key, Some("{}"), comment);
                return;
            }
            lines[key_idx] = render_key_line(key_indent, key, None, comment);
            let child_indent = key_indent + 2;
            let new_lines: Vec<String> = entries
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}{}: {}",
                        " ".repeat(child_indent),
                        yaml_key(k),
                        yaml_scalar(v)
                    )
                })
                .collect();
            lines.splice(key_idx + 1..key_idx + 1, new_lines);
        }
        PatchValue::Remove => {
            // Handled before write_value_at.
        }
    }
}

fn yaml_key(key: &str) -> String {
    let safe = !key.is_empty()
        && key.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '(' | ')')
        })
        && !key.chars().next().is_some_and(|c| c.is_ascii_digit());
    if safe {
        key.to_string()
    } else {
        serde_json::to_string(key).unwrap_or_else(|_| key.to_string())
    }
}

pub(super) fn yaml_scalar(raw: &str) -> String {
    yaml_scalar_kind(raw, false)
}

/// Render a string as a YAML scalar. `numeric` values (ports, baud rates)
/// must be emitted unquoted; all strings that look like numbers/booleans/null
/// are quoted so they deserialize as `String`.
pub(super) fn yaml_scalar_kind(raw: &str, numeric: bool) -> String {
    if numeric {
        return raw.trim().to_string();
    }
    if is_safe_plain_scalar(raw) {
        return raw.to_string();
    }
    serde_json::to_string(raw).unwrap_or_else(|_| format!("\"{}\"", raw.replace('"', "\\\"")))
}

fn is_safe_plain_scalar(raw: &str) -> bool {
    if raw.is_empty() || raw.trim() != raw {
        return false;
    }
    if raw.contains('\n') || raw.contains('\r') || raw.contains('\t') {
        return false;
    }
    if raw.contains(": ") || raw.contains(":\t") || raw.contains(" #") || raw.contains('#') {
        return false;
    }
    // A colon is fine inside URLs / secret:// refs unless it ends the scalar or
    // starts it (`:port` / `::1` would be ambiguous in some YAML contexts).
    if raw.ends_with(':') || raw == ":" {
        return false;
    }
    if raw.starts_with('-') || raw.starts_with('?') || raw.starts_with(':') || raw.starts_with('&')
        || raw.starts_with('*') || raw.starts_with('!') || raw.starts_with('|') || raw.starts_with('>')
        || raw.starts_with('\'') || raw.starts_with('"') || raw.starts_with('%')
        || raw.starts_with('@') || raw.starts_with('`') || raw.starts_with('[') || raw.starts_with(']')
        || raw.starts_with('{') || raw.starts_with('}') || raw.starts_with(',') || raw.starts_with(' ')
    {
        return false;
    }
    // Reserved YAML words and numeric-looking strings must be quoted so they
    // never deserialize as bool/null/number when a String field is expected.
    let lower = raw.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off" | "y" | "n" | ".inf" | "-.inf" | ".nan"
    ) {
        return false;
    }
    if raw.parse::<i64>().is_ok() || raw.parse::<f64>().is_ok() {
        return false;
    }
    if raw.chars().any(|c| {
        c.is_control() || matches!(c, '[' | ']' | '{' | '}' | ',' | '"' | '\'' | '\\')
    }) {
        return false;
    }
    true
}

fn rebuild_with_patches(content: &str, patches: &[FieldPatch]) -> String {
    let Ok(mut root) = serde_yaml::from_str::<Value>(content) else {
        return content.to_string();
    };
    if !root.is_mapping() {
        return content.to_string();
    }
    for patch in patches {
        let segments: Vec<&str> = patch.path.split('.').filter(|s| !s.is_empty()).collect();
        if segments.is_empty() {
            continue;
        }
        let mut cur = &mut root;
        let mut failed = false;
        for seg in &segments[..segments.len() - 1] {
            let Value::Mapping(map) = cur else {
                failed = true;
                break;
            };
            let entry = map
                .entry(Value::String((*seg).to_string()))
                .or_insert_with(|| Value::Mapping(Mapping::new()));
            if !entry.is_mapping() {
                *entry = Value::Mapping(Mapping::new());
            }
            cur = entry;
        }
        if failed {
            continue;
        }
        let Value::Mapping(map) = cur else {
            continue;
        };
        let leaf_key = Value::String(segments[segments.len() - 1].to_string());
        match &patch.value {
            PatchValue::Remove => {
                map.remove(&leaf_key);
            }
            PatchValue::Scalar(s) => {
                map.insert(leaf_key, Value::String(s.clone()));
            }
            PatchValue::Number(n) => {
                if let Ok(v) = n.trim().parse::<u64>() {
                    map.insert(leaf_key, Value::Number(v.into()));
                } else {
                    map.insert(leaf_key, Value::String(n.clone()));
                }
            }
            PatchValue::Bool(value) => {
                map.insert(leaf_key, Value::Bool(*value));
            }
            PatchValue::Yaml(value) => {
                map.insert(leaf_key, value.clone());
            }
            PatchValue::List(items) => {
                map.insert(
                    leaf_key,
                    Value::Sequence(items.iter().map(|s| Value::String(s.clone())).collect()),
                );
            }
            PatchValue::Map(entries) => {
                let mut m = Mapping::new();
                for (k, v) in entries {
                    m.insert(Value::String(k.clone()), Value::String(v.clone()));
                }
                map.insert(leaf_key, Value::Mapping(m));
            }
        }
    }
    serde_yaml::to_string(&root).unwrap_or_else(|_| content.to_string())
}

