//! Comment-preserving YAML patching engine, typed patch wrappers and YAML
//! text helpers (`docs/03-profile-spec.md` §5).

use serde_yaml::Value;

use super::mcp::{mcp_disabled_tools, McpSettingsData};

// ---------------------------------------------------------------------------
// Comment-preserving YAML patching
// ---------------------------------------------------------------------------

/// Rendered value for a YAML key.
#[derive(Debug, Clone, PartialEq)]
pub enum PatchValue {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f32),
    Null,
    List(Vec<String>),
    /// Pre-rendered YAML block (lines without leading parent indent), written
    /// under the key as a nested block while preserving surrounding comments.
    Yaml(String),
}

/// Quote a scalar when YAML would otherwise reinterpret or break it.
pub fn yaml_scalar(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let needs_quote = raw.is_empty()
        || raw.trim() != raw
        || raw.contains([
            ':', '#', '\n', '"', '\'', '[', ']', '{', '}', ',', '&', '*', '!', '|', '>', '%', '@', '`',
        ])
        || raw.starts_with('-')
        || raw.starts_with('?')
        || matches!(lower.as_str(), "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off")
        || raw.parse::<f64>().is_ok();
    if needs_quote {
        format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        raw.to_string()
    }
}

fn render_scalar(value: &PatchValue) -> String {
    match value {
        PatchValue::Str(s) => yaml_scalar(s),
        PatchValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        PatchValue::Int(i) => i.to_string(),
        PatchValue::Float(f) => format_float(*f),
        PatchValue::Null => "null".to_string(),
        PatchValue::List(items) => render_list(items),
        PatchValue::Yaml(text) => text.clone(),
    }
}

fn render_list(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|item| yaml_scalar(item))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub fn format_float(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    if (value.fract()).abs() < 1e-6 {
        format!("{value:.0}")
    } else {
        let text = format!("{value}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub(super) fn split_lines(yaml: &str) -> (Vec<String>, bool) {
    let trailing = yaml.is_empty() || yaml.ends_with('\n');
    (yaml.lines().map(str::to_string).collect(), trailing)
}

pub(super) fn join_lines(lines: Vec<String>, trailing: bool) -> String {
    let mut out = lines.join("\n");
    if trailing || !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

pub(super) fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

pub(super) fn is_blank_or_comment(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// Split a YAML line into code and trailing `#` comment outside quotes.
pub(super) fn split_inline_comment(line: &str) -> (&str, &str) {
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

pub(super) fn key_match(line: &str, key: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix(key) else {
        return false;
    };
    rest.trim_start().starts_with(':')
}

pub(super) fn find_key_line(
    lines: &[String],
    start: usize,
    end: usize,
    indent: Option<usize>,
    key: &str,
) -> Option<usize> {
    let end = end.min(lines.len());
    for (idx, line) in lines.iter().enumerate().take(end).skip(start) {
        if is_blank_or_comment(line) {
            continue;
        }
        let ind = indent_of(line);
        if let Some(want) = indent {
            if ind != want {
                continue;
            }
        }
        if key_match(line, key) {
            return Some(idx);
        }
    }
    None
}

/// Block span `(start_after_header, end)` for a mapping/sequence header line.
pub(super) fn block_range(lines: &[String], key_line: usize) -> (usize, usize) {
    let base_indent = indent_of(&lines[key_line]);
    let mut end = lines.len();
    for (idx, line) in lines.iter().enumerate().skip(key_line + 1) {
        if is_blank_or_comment(line) {
            continue;
        }
        if indent_of(line) <= base_indent {
            end = idx;
            break;
        }
    }
    (key_line + 1, end)
}

/// Convert `key: something` into `key:` so nested lines can be appended while
/// keeping an inline comment.
fn ensure_block_header(lines: &mut [String], idx: usize) {
    let (code, comment) = split_inline_comment(&lines[idx]);
    let trimmed_code = code.trim_start();
    let Some(colon) = trimmed_code.find(':') else {
        return;
    };
    let key_part = trimmed_code[..colon].trim_end();
    let value_part = trimmed_code[colon + 1..].trim();
    if value_part.is_empty() {
        return;
    }
    let indent = " ".repeat(indent_of(&lines[idx]));
    let mut line = format!("{indent}{key_part}:");
    let comment = comment.trim_end();
    if !comment.is_empty() {
        line.push(' ');
        line.push_str(comment);
    }
    lines[idx] = line;
}

fn render_path_lines(path: &[&str], value: &PatchValue, indent: usize) -> Vec<String> {
    let pad = " ".repeat(indent);
    if path.len() == 1 {
        if let PatchValue::Yaml(text) = value {
            let trimmed = text.trim();
            if trimmed == "{}" {
                return vec![format!("{pad}{}: {{}}", path[0])];
            }
            let mut out = vec![format!("{pad}{}:", path[0])];
            let child_pad = " ".repeat(indent + 2);
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                out.push(format!("{child_pad}{line}"));
            }
            return out;
        }
        return vec![format!("{pad}{}: {}", path[0], render_scalar(value))];
    }
    let mut out = vec![format!("{pad}{}:", path[0])];
    out.extend(render_path_lines(&path[1..], value, indent + 2));
    out
}

fn replace_leaf(lines: &mut Vec<String>, idx: usize, key_indent: usize, key: &str, value: &PatchValue) {
    let comment = split_inline_comment(&lines[idx]).1.trim_end().to_string();
    let pad = " ".repeat(key_indent);
    let mut replacement = match value {
        PatchValue::Yaml(text) => {
            let mut out = vec![format!("{pad}{key}:")];
            let child_pad = " ".repeat(key_indent + 2);
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                out.push(format!("{child_pad}{line}"));
            }
            out
        }
        other => {
            let mut line = format!("{pad}{key}: {}", render_scalar(other));
            if !comment.is_empty() {
                line.push(' ');
                line.push_str(&comment);
            }
            vec![line]
        }
    };
    if matches!(value, PatchValue::Yaml(_)) && !comment.is_empty() {
        // Keep the inline comment attached to the block header.
        if let Some(first) = replacement.first_mut() {
            first.push(' ');
            first.push_str(&comment);
        }
    }
    let remove_end = if matches!(value, PatchValue::List(_) | PatchValue::Yaml(_)) {
        // Existing block sequence under `key:` (if any) is replaced by an
        // inline list so the rest of the document stays untouched. Comments /
        // blank lines between sequence items belong to the sequence and are
        // consumed with it (but trailing blanks/comments before the next key
        // are preserved).
        let (code, _) = split_inline_comment(&lines[idx]);
        let after_colon = code.split_once(':').map(|(_, v)| v.trim()).unwrap_or("");
        if after_colon.is_empty() {
            let mut last_item = None;
            for (scan, line) in lines.iter().enumerate().skip(idx + 1) {
                if is_blank_or_comment(line) {
                    continue;
                }
                let ind = indent_of(line);
                let trimmed = line.trim_start();
                if ind > key_indent || (ind == key_indent && (trimmed == "-" || trimmed.starts_with("- "))) {
                    last_item = Some(scan);
                } else {
                    break;
                }
            }
            last_item.map_or(idx + 1, |last| last + 1)
        } else {
            idx + 1
        }
    } else {
        idx + 1
    };
    lines.splice(idx..remove_end, replacement);
}

fn patch_recursive(
    lines: &mut Vec<String>,
    search_start: usize,
    search_end: usize,
    parent_indent: isize,
    path: &[&str],
    value: &PatchValue,
) {
    if path.is_empty() {
        return;
    }
    let end = search_end.min(lines.len());
    let search_start = search_start.min(end);
    let mut child_indent: Option<usize> = None;
    for line in lines.iter().take(end).skip(search_start) {
        if is_blank_or_comment(line) {
            continue;
        }
        let ind = indent_of(line);
        if ind as isize > parent_indent {
            child_indent = Some(match child_indent {
                Some(existing) => existing.min(ind),
                None => ind,
            });
        }
    }
    let child_indent = child_indent.unwrap_or(if parent_indent < 0 {
        0
    } else {
        parent_indent as usize + 2
    });
    let key = path[0];
    if let Some(idx) = find_key_line(lines, search_start, end, Some(child_indent), key) {
        if path.len() == 1 {
            replace_leaf(lines, idx, child_indent, key, value);
        } else {
            ensure_block_header(lines, idx);
            let (inner_start, inner_end) = block_range(lines, idx);
            patch_recursive(lines, inner_start, inner_end, child_indent as isize, &path[1..], value);
        }
        return;
    }
    let rendered = render_path_lines(path, value, child_indent);
    if parent_indent < 0 {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.extend(rendered);
        return;
    }
    let mut insert_at = search_start;
    for (idx, line) in lines.iter().enumerate().take(end).skip(search_start) {
        if is_blank_or_comment(line) {
            continue;
        }
        if indent_of(line) as isize > parent_indent {
            insert_at = idx + 1;
        }
    }
    lines.splice(insert_at..insert_at, rendered);
}

/// Patch `path` (top-level key followed by nested mapping keys) in `yaml`,
/// preserving all comments and other sections. Missing parent blocks are
/// created at the end of their parent block.
pub fn patch_yaml_path(yaml: &str, path: &[&str], value: PatchValue) -> String {
    if path.is_empty() {
        return yaml.to_string();
    }
    let (mut lines, trailing) = split_lines(yaml);
    let end = lines.len();
    patch_recursive(&mut lines, 0, end, -1, path, &value);
    join_lines(lines, trailing)
}

/// Toggle one plugin's `plugins.entries.<id>.enabled` flag in `global.yaml`
/// (comment-preserving; other entries/permissions are untouched).
pub fn patch_plugin_enabled(yaml: &str, plugin_id: &str, enabled: bool) -> String {
    let plugin_id = plugin_id.trim();
    if plugin_id.is_empty() {
        return yaml.to_string();
    }
    patch_yaml_path(
        yaml,
        &["plugins", "entries", plugin_id, "enabled"],
        PatchValue::Bool(enabled),
    )
}


/// Patch the complete `mcp_server` section while preserving comments and all
/// other sections. Optional/unset token references are written as `null`.
pub fn patch_mcp_settings(yaml: &str, data: &McpSettingsData) -> String {
    let mut out = yaml.to_string();
    out = patch_yaml_path(&out, &["mcp_server", "enabled"], PatchValue::Bool(data.enabled));
    let mut transports = Vec::new();
    if data.stdio {
        transports.push("stdio".to_string());
    }
    if data.streamable_http {
        transports.push("streamable-http".to_string());
    }
    out = patch_yaml_path(
        &out,
        &["mcp_server", "transports"],
        PatchValue::List(transports),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "auto_start"],
        PatchValue::Bool(data.auto_start),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "bind"],
        PatchValue::Str(data.bind.trim().to_string()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "allow_non_loopback"],
        PatchValue::Bool(data.allow_non_loopback),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "auth", "token_secret"],
        match data.token_secret.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(value) => PatchValue::Str(value.to_string()),
            None => PatchValue::Null,
        },
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "access", "allow"],
        PatchValue::List(data.access.allow.clone()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "access", "deny"],
        PatchValue::List(data.access.deny.clone()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "access", "allowed_hosts"],
        PatchValue::List(data.access.allowed_hosts.clone()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "access", "allowed_origins"],
        PatchValue::List(data.access.allowed_origins.clone()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "access", "trusted_proxies"],
        PatchValue::List(data.access.trusted_proxies.clone()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "limits", "max_body_bytes"],
        PatchValue::Int(data.limits.max_body_bytes as i64),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "limits", "max_concurrent_requests"],
        PatchValue::Int(i64::from(data.limits.max_concurrent_requests)),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "limits", "request_timeout_ms"],
        PatchValue::Int(data.limits.request_timeout_ms as i64),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "http", "limits", "rate_limit_per_minute"],
        PatchValue::Int(i64::from(data.limits.rate_limit_per_minute)),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "permissions", "default"],
        PatchValue::Str(
            if data.permissions.default_deny { "deny" } else { "allow" }.to_string(),
        ),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "permissions", "tools", "allow"],
        PatchValue::List(data.permissions.tools_allow.clone()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "permissions", "tools", "deny"],
        PatchValue::List(data.permissions.tools_deny.clone()),
    );
    let groups_yaml = if data.session_groups.is_empty() {
        "{}".to_string()
    } else {
        serde_yaml::to_string(&data.session_groups).unwrap_or_else(|_| "{}".to_string())
    };
    out = patch_yaml_path(
        &out,
        &["mcp_server", "session_access", "groups"],
        PatchValue::Yaml(groups_yaml),
    );
    let profiles_yaml = if data.session_profiles.is_empty() {
        "{}".to_string()
    } else {
        serde_yaml::to_string(&data.session_profiles).unwrap_or_else(|_| "{}".to_string())
    };
    out = patch_yaml_path(
        &out,
        &["mcp_server", "session_access", "profiles"],
        PatchValue::Yaml(profiles_yaml),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "session_access", "allow_temporary"],
        PatchValue::Bool(data.allow_temporary_sessions),
    );
    out
}

/// Patch only `mcp_server.enabled`.
pub fn patch_mcp_enabled(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(yaml, &["mcp_server", "enabled"], PatchValue::Bool(enabled))
}

/// Patch only `mcp_server.transports`.
pub fn patch_mcp_transports(yaml: &str, stdio: bool, streamable_http: bool) -> String {
    let mut transports = Vec::new();
    if stdio {
        transports.push("stdio".to_string());
    }
    if streamable_http {
        transports.push("streamable-http".to_string());
    }
    patch_yaml_path(
        yaml,
        &["mcp_server", "transports"],
        PatchValue::List(transports),
    )
}

/// Patch only `mcp_server.http.auto_start`.
pub fn patch_mcp_auto_start(yaml: &str, auto_start: bool) -> String {
    patch_yaml_path(
        yaml,
        &["mcp_server", "http", "auto_start"],
        PatchValue::Bool(auto_start),
    )
}

/// Patch only `mcp_server.http.auth.token_secret` (`None` writes `null`).
pub fn patch_mcp_token_secret(yaml: &str, token_secret: Option<&str>) -> String {
    patch_yaml_path(
        yaml,
        &["mcp_server", "http", "auth", "token_secret"],
        match token_secret.map(str::trim).filter(|s| !s.is_empty()) {
            Some(value) => PatchValue::Str(value.to_string()),
            None => PatchValue::Null,
        },
    )
}

/// Patch only `mcp_server.http.bind`.
pub fn patch_mcp_bind(yaml: &str, bind: &str) -> String {
    patch_yaml_path(
        yaml,
        &["mcp_server", "http", "bind"],
        PatchValue::Str(bind.trim().to_string()),
    )
}

/// Patch only `mcp_server.http.allow_non_loopback`.
pub fn patch_mcp_allow_non_loopback(yaml: &str, allow: bool) -> String {
    patch_yaml_path(
        yaml,
        &["mcp_server", "http", "allow_non_loopback"],
        PatchValue::Bool(allow),
    )
}

/// Patch the global document for the "启用 MCP 服务" switch linkage: enabling
/// writes `enabled: true`, `transports: [stdio, streamable-http]`,
/// `auto_start: true` and the supplied token; disabling writes
/// `enabled: false` and `auto_start: false` while keeping transports and token.
pub fn patch_mcp_service_toggle(
    yaml: &str,
    enabled: bool,
    token_secret: Option<&str>,
) -> String {
    if enabled {
        let out = patch_mcp_enabled(yaml, true);
        let out = patch_mcp_transports(&out, true, true);
        let out = patch_mcp_auto_start(&out, true);
        patch_mcp_token_secret(&out, token_secret)
    } else {
        let out = patch_mcp_enabled(yaml, false);
        patch_mcp_auto_start(&out, false)
    }
}

/// Patch one `mcp_server.http.access.*` list (`access.allow`, `access.deny`,
/// `access.allowed_hosts`, `access.allowed_origins`, `access.trusted_proxies`).
pub fn patch_mcp_access_list(yaml: &str, field: &str, items: &[String]) -> String {
    let key = match field {
        "access.allow" => "allow",
        "access.deny" => "deny",
        "access.allowed_hosts" => "allowed_hosts",
        "access.allowed_origins" => "allowed_origins",
        "access.trusted_proxies" => "trusted_proxies",
        _ => return yaml.to_string(),
    };
    patch_yaml_path(
        yaml,
        &["mcp_server", "http", "access", key],
        PatchValue::List(items.to_vec()),
    )
}

/// Patch one `mcp_server.http.limits.*` numeric value.
pub fn patch_mcp_limit(yaml: &str, field: &str, value: i64) -> String {
    let key = match field {
        "limits.max_body_bytes" => "max_body_bytes",
        "limits.max_concurrent_requests" => "max_concurrent_requests",
        "limits.request_timeout_ms" => "request_timeout_ms",
        "limits.rate_limit_per_minute" => "rate_limit_per_minute",
        _ => return yaml.to_string(),
    };
    patch_yaml_path(
        yaml,
        &["mcp_server", "http", "limits", key],
        PatchValue::Int(value),
    )
}

/// Patch tool-group switches into `permissions.tools.deny` (default allow).
pub fn patch_mcp_tool_groups(yaml: &str, tool_groups: &[bool]) -> String {
    let mut out = patch_yaml_path(
        yaml,
        &["mcp_server", "permissions", "default"],
        PatchValue::Str("allow".to_string()),
    );
    out = patch_yaml_path(
        &out,
        &["mcp_server", "permissions", "tools", "allow"],
        PatchValue::List(Vec::new()),
    );
    patch_yaml_path(
        &out,
        &["mcp_server", "permissions", "tools", "deny"],
        PatchValue::List(mcp_disabled_tools(tool_groups)),
    )
}

fn bool_map_yaml(map: &std::collections::BTreeMap<String, bool>) -> String {
    if map.is_empty() {
        "{}".to_string()
    } else {
        serde_yaml::to_string(map).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Patch `mcp_server.session_access.groups`.
pub fn patch_mcp_session_groups(
    yaml: &str,
    groups: &std::collections::BTreeMap<String, bool>,
) -> String {
    patch_yaml_path(
        yaml,
        &["mcp_server", "session_access", "groups"],
        PatchValue::Yaml(bool_map_yaml(groups)),
    )
}

/// Patch `mcp_server.session_access.profiles`.
pub fn patch_mcp_session_profiles(
    yaml: &str,
    profiles: &std::collections::BTreeMap<String, bool>,
) -> String {
    patch_yaml_path(
        yaml,
        &["mcp_server", "session_access", "profiles"],
        PatchValue::Yaml(bool_map_yaml(profiles)),
    )
}

/// Patch `mcp_server.session_access.allow_temporary`.
pub fn patch_mcp_allow_temporary_sessions(yaml: &str, allow: bool) -> String {
    patch_yaml_path(
        yaml,
        &["mcp_server", "session_access", "allow_temporary"],
        PatchValue::Bool(allow),
    )
}

/// Split comma/newline separated list text into trimmed non-empty entries.
pub fn text_to_list(text: &str) -> Vec<String> {
    text.split(|c| matches!(c, ',' | '\n' | '，'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn list_to_text(items: &[String]) -> String {
    items.join(", ")
}

/// Minimal YAML syntax check for the raw config-file editor: must be a mapping.
pub fn config_text_is_valid(text: &str) -> bool {
    serde_yaml::from_str::<Value>(text)
        .map(|value| value.is_mapping())
        .unwrap_or(false)
}

/// Remove YAML comments for display in the raw config editor. Drops comment
/// lines and trailing comments while preserving `#` inside quoted scalars,
/// block scalars and plain values without preceding whitespace.
pub fn strip_yaml_comments(source: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut block_parent: Option<usize> = None;
    let mut pending_blank = false;
    for raw in source.lines() {
        let line = raw.trim_end_matches('\r');
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if let Some(parent) = block_parent {
            if line.trim().is_empty() {
                pending_blank = true;
                continue;
            }
            if indent > parent {
                if pending_blank && !out.is_empty() {
                    out.push(String::new());
                }
                pending_blank = false;
                out.push(line.trim_end().to_string());
                continue;
            }
            block_parent = None;
        }
        if line.trim().is_empty() {
            pending_blank = true;
            continue;
        }
        let code = strip_yaml_line_comment(line).trim_end();
        if code.trim().is_empty() {
            // Comment-only line: hide it without inserting a blank separator.
            continue;
        }
        if pending_blank && !out.is_empty() {
            out.push(String::new());
        }
        pending_blank = false;
        out.push(code.to_string());
        if yaml_line_opens_block_scalar(code) {
            block_parent = Some(indent);
        }
    }
    while out.last().is_some_and(|line| line.is_empty()) {
        out.pop();
    }
    if out.is_empty() {
        return String::new();
    }
    let mut result = out.join("\n");
    if source.ends_with('\n') {
        result.push('\n');
    }
    result
}

fn strip_yaml_line_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut iter = line.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                if matches!(iter.peek(), Some((_, '\''))) {
                    iter.next();
                } else {
                    in_single = false;
                }
            }
            continue;
        }
        match ch {
            '"' | '\'' if can_start_yaml_quote(line, idx) => {
                if ch == '"' {
                    in_double = true;
                } else {
                    in_single = true;
                }
            }
            '#' => {
                let at_start_or_space = idx == 0
                    || line[..idx]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c == ' ' || c == '\t');
                if at_start_or_space {
                    return &line[..idx];
                }
            }
            _ => {}
        }
    }
    line
}

fn can_start_yaml_quote(line: &str, idx: usize) -> bool {
    idx == 0
        || line[..idx]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_whitespace() || matches!(c, ':' | '[' | '{' | ',' | '-'))
}

fn yaml_line_opens_block_scalar(code: &str) -> bool {
    let trimmed = code.trim_end();
    let mut chars = trimmed.chars().rev().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() || matches!(c, '+' | '-') {
            chars.next();
        } else {
            break;
        }
    }
    if !matches!(chars.peek(), Some('|') | Some('>')) {
        return false;
    }
    chars.next();
    matches!(chars.next(), None | Some(' ') | Some('\t') | Some(':'))
}
