//! Human-friendly text renderers for the default CLI output mode.
//!
//! Every renderer consumes the same JSON `Value` printed in `--json` mode, so
//! the structured contract and the human view can never drift apart. Text
//! output is intentionally simple, aligned plain text suitable for terminals
//! and human inspection; scripts and Agents should pass `--json`.
//! Secret values never appear in these structures or renderers.

use serde_json::Value;

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn u64_of(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn bool_of(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn data_of(value: &Value) -> &Value {
    value.get("data").unwrap_or(value)
}

fn on_off(flag: bool) -> &'static str {
    if flag {
        "yes"
    } else {
        "no"
    }
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn human_uptime(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    let secs = seconds % 60;
    if days > 0 {
        format!("{days}d {hours}h {minutes}m {secs}s")
    } else if hours > 0 {
        format!("{hours}h {minutes}m {secs}s")
    } else if minutes > 0 {
        format!("{minutes}m {secs}s")
    } else {
        format!("{secs}s")
    }
}

fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (idx, cell) in row.iter().enumerate() {
            if let Some(width) = widths.get_mut(idx) {
                *width = (*width).max(cell.chars().count());
            }
        }
    }
    let mut out = String::new();
    let mut push_row = |cells: &[String], headers_mode: bool| {
        let mut line = String::new();
        for (idx, width) in widths.iter().enumerate() {
            let cell = cells.get(idx).map(String::as_str).unwrap_or("");
            if idx + 1 == widths.len() {
                line.push_str(if headers_mode { cell } else { cell });
            } else {
                line.push_str(cell);
                let pad = width.saturating_sub(cell.chars().count()) + 2;
                line.extend(std::iter::repeat(' ').take(pad));
            }
        }
        line = line.trim_end().to_string();
        out.push_str(&line);
        out.push('\n');
    };
    let header_row: Vec<String> = headers.iter().map(|h| (*h).to_string()).collect();
    push_row(&header_row, true);
    for row in rows {
        push_row(row, false);
    }
    out.trim_end().to_string()
}

pub fn render_daemon_status(v: &Value) -> String {
    let mut lines = vec![format!(
        "Rabby daemon {} (protocol {})",
        str_of(v, "version"),
        u64_of(v, "protocol_version")
    )];
    lines.push(format!(
        "  uptime: {}",
        human_uptime(u64_of(v, "uptime_seconds"))
    ));
    lines.push(format!("  sessions: {}", u64_of(v, "session_count")));
    let caps = v
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    if !caps.is_empty() {
        lines.push(format!("  capabilities: {caps}"));
    }
    if let Some(mcp) = v.get("mcp_http") {
        lines.push(format!("  mcp_http: {}", render_mcp_brief(mcp)));
        let connections = mcp
            .get("connections")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for conn in connections {
            lines.push(format!(
                "    client {} requests={} connected={}s idle={}s",
                str_of(&conn, "remote_addr"),
                u64_of(&conn, "requests"),
                u64_of(&conn, "duration_seconds"),
                u64_of(&conn, "idle_seconds")
            ));
        }
    }
    lines.join("\n")
}

fn render_mcp_brief(mcp: &Value) -> String {
    let bind = mcp.get("bind").and_then(Value::as_str).unwrap_or("-");
    let mut text = format!(
        "{} (enabled={}, connected={}, auto_start={}, bind={})",
        str_of(mcp, "state"),
        on_off(bool_of(mcp, "enabled")),
        on_off(bool_of(mcp, "connected")),
        on_off(bool_of(mcp, "auto_start")),
        bind
    );
    if let Some(error) = mcp.get("error").and_then(Value::as_str).filter(|e| !e.is_empty()) {
        text.push_str(&format!(" error: {error}"));
    }
    text
}

pub fn render_metrics(v: &Value) -> String {
    let data = data_of(v);
    let Some(map) = data.as_object() else {
        return "No metrics.".to_string();
    };
    let mut lines = Vec::new();
    for (key, value) in map {
        let rendered = match value {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        if key.contains("bytes") {
            if let Some(bytes) = value.as_u64() {
                lines.push(format!("{key}: {} ({})", rendered, human_bytes(bytes)));
                continue;
            }
        }
        lines.push(format!("{key}: {rendered}"));
    }
    lines.join("\n")
}

pub fn render_mcp_http(v: &Value) -> String {
    let action = v.get("action").and_then(Value::as_str);
    let data = data_of(v);
    let mut lines = Vec::new();
    match action {
        Some(action) => lines.push(format!("Embedded MCP HTTP {action}: {}", render_mcp_brief(data))),
        None => lines.push(format!("Embedded MCP HTTP: {}", render_mcp_brief(data))),
    }
    let connections = data
        .get("connections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if connections.is_empty() {
        lines.push("  connections: none".to_string());
    } else {
        lines.push(format!("  connections: {}", connections.len()));
        for conn in connections {
            lines.push(format!(
                "    {} requests={} connected={}s idle={}s user-agent={}",
                str_of(&conn, "remote_addr"),
                u64_of(&conn, "requests"),
                u64_of(&conn, "duration_seconds"),
                u64_of(&conn, "idle_seconds"),
                {
                    let ua = str_of(&conn, "user_agent");
                    if ua.is_empty() { "-" } else { ua }
                }
            ));
        }
    }
    lines.join("\n")
}

pub fn render_profiles(v: &Value) -> String {
    let profiles = v
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if profiles.is_empty() {
        return "No profiles found.".to_string();
    }
    let rows: Vec<Vec<String>> = profiles
        .iter()
        .map(|p| {
            let kind = str_of(p, "kind");
            let kind = if bool_of(p, "auto") {
                format!("{kind} (auto)")
            } else {
                kind.to_string()
            };
            let errors = u64_of(p, "diagnostic_error_count");
            let warnings = u64_of(p, "diagnostic_warning_count");
            let diag = if errors == 0 && warnings == 0 {
                "-".to_string()
            } else {
                format!("{errors} errors, {warnings} warnings")
            };
            vec![str_of(p, "id").to_string(), kind, str_of(p, "name").to_string(), diag]
        })
        .collect();
    table(&["ID", "KIND", "NAME", "DIAGNOSTICS"], &rows)
}

pub fn render_diagnostics(v: &Value) -> String {
    let diagnostics = v
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if diagnostics.is_empty() {
        return "No diagnostics.".to_string();
    }
    render_diagnostic_lines(&diagnostics)
}

pub fn render_diagnostic_lines(diagnostics: &[Value]) -> String {
    diagnostics
        .iter()
        .map(|d| {
            let file = str_of(d, "file");
            let location = if file.is_empty() {
                String::new()
            } else {
                format!(
                    " ({}:{}:{})",
                    file,
                    u64_of(d, "start_line"),
                    u64_of(d, "start_column")
                )
            };
            format!(
                "{}: {}: {}{}",
                str_of(d, "severity"),
                str_of(d, "code"),
                str_of(d, "message"),
                location
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn render_profile_document(v: &Value) -> String {
    let doc = data_of(v);
    let mut lines = vec![
        format!("id: {}", str_of(doc, "id")),
        format!("path: {}", str_of(doc, "path")),
        format!("format: {}", str_of(doc, "format")),
        format!("revision: {}", u64_of(doc, "revision")),
        String::new(),
    ];
    lines.push(str_of(doc, "content").to_string());
    lines.join("\n")
}

pub fn render_profile_created(v: &Value) -> String {
    let data = data_of(v);
    format!(
        "Created profile '{}' (revision {}).",
        str_of(data, "id"),
        u64_of(data, "revision")
    )
}

pub fn render_profile_deleted(v: &Value) -> String {
    format!("Deleted profile '{}'.", str_of(data_of(v), "id"))
}

pub fn render_profile_saved(id: &str, v: &Value) -> String {
    format!(
        "Saved profile '{}' (revision {}).",
        id,
        u64_of(data_of(v), "revision")
    )
}

pub fn render_profile_import(v: &Value) -> String {
    let mut lines = vec![format!(
        "Imported profile '{}' -> {} ({})",
        str_of(v, "id"),
        str_of(v, "path"),
        str_of(v, "format")
    )];
    let diagnostics = v
        .get("diagnostics")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if diagnostics.is_empty() {
        lines.push("Diagnostics: none".to_string());
    } else {
        lines.push(render_diagnostic_lines(&diagnostics));
    }
    lines.join("\n")
}

pub fn render_session_open(v: &Value) -> String {
    let s = data_of(v);
    let display_name = str_of(s, "display_name");
    let name_part = if display_name.is_empty() {
        String::new()
    } else {
        format!(" '{display_name}'")
    };
    format!(
        "Opened session {}{} (profile {}, state {}, connection {})",
        str_of(s, "session_id"),
        name_part,
        str_of(s, "profile_id"),
        str_of(s, "state"),
        str_of(s, "connection_type")
    )
}

pub fn render_sessions(v: &Value) -> String {
    let sessions = v
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if sessions.is_empty() {
        return "No active sessions.".to_string();
    }
    let focused = v
        .get("focused_session_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let rows: Vec<Vec<String>> = sessions
        .iter()
        .map(|s| {
            let id = str_of(s, "id");
            let marker = if id == focused {
                format!("* {id}")
            } else {
                id.to_string()
            };
            vec![
                marker,
                str_of(s, "display_name").to_string(),
                str_of(s, "profile_id").to_string(),
                str_of(s, "state").to_string(),
                str_of(s, "connection_type").to_string(),
                if bool_of(s, "recording") { "on" } else { "off" }.to_string(),
            ]
        })
        .collect();
    let mut out = table(
        &["SESSION", "NAME", "PROFILE", "STATE", "CONNECTION", "RECORDING"],
        &rows,
    );
    if !focused.is_empty() {
        out.push_str(&format!("\nfocused session: {focused}"));
    }
    out
}

pub fn render_session_close(v: &Value) -> String {
    format!("Closed session {}.", str_of(data_of(v), "session_id"))
}

pub fn render_session_focus(v: &Value) -> String {
    let data = data_of(v);
    if !bool_of(data, "focused") {
        return "No focused session.".to_string();
    }
    let session_id = str_of(data, "session_id");
    match data.get("session") {
        Some(session) if session.is_object() => {
            let display_name = str_of(session, "display_name");
            let name_part = if display_name.is_empty() {
                String::new()
            } else {
                format!(" '{display_name}'")
            };
            format!(
                "Focused session: {session_id}{name_part} (profile {}, state {})",
                str_of(session, "profile_id"),
                str_of(session, "state")
            )
        }
        _ => format!("Focused session: {session_id}"),
    }
}

pub fn render_session_reconnect(v: &Value) -> String {
    let data = data_of(v);
    let session = data.get("session").unwrap_or(&Value::Null);
    let display_name = str_of(session, "display_name");
    let name_part = if display_name.is_empty() {
        String::new()
    } else {
        format!(" '{display_name}'")
    };
    format!(
        "Reconnect accepted for session {}{} (state {})",
        str_of(session, "id"),
        name_part,
        str_of(session, "state")
    )
}

pub fn render_session_logging(v: &Value) -> String {
    let data = data_of(v);
    format!(
        "Session {}: recording {}",
        str_of(data, "session_id"),
        if bool_of(data, "recording") { "on" } else { "off" }
    )
}

pub fn render_session_stats(v: &Value) -> String {
    let data = data_of(v);
    let mut lines = vec![format!("Session {} stats:", str_of(data, "session_id"))];
    if let Some(stats) = data.get("stats").and_then(Value::as_object) {
        for (key, value) in stats {
            if let Some(bytes) = value.as_u64() {
                if key.contains("bytes") {
                    lines.push(format!("  {key}: {} ({})", bytes, human_bytes(bytes)));
                    continue;
                }
            }
            lines.push(format!("  {key}: {value}"));
        }
    }
    lines.join("\n")
}

pub fn render_session_input(v: &Value) -> String {
    let data = data_of(v);
    format!(
        "Sent {} bytes to session {} (target {})",
        u64_of(data, "bytes"),
        str_of(data, "session_id"),
        str_of(data, "target")
    )
}

pub fn render_session_resize(v: &Value) -> String {
    let data = data_of(v);
    format!(
        "Resized session {} to {}x{}",
        str_of(data, "session_id"),
        u64_of(data, "cols"),
        u64_of(data, "rows")
    )
}

pub fn render_wait(v: &Value) -> String {
    format!(
        "Matched '{}' in session {} (seq {}, revision {})",
        str_of(v, "text"),
        str_of(v, "session_id"),
        u64_of(v, "seq"),
        u64_of(v, "revision")
    )
}

pub fn render_command_run(v: &Value) -> String {
    let data = data_of(v);
    format!(
        "Sent quick command '{}' from profile '{}' to {}",
        str_of(data, "command_id"),
        str_of(data, "profile_id"),
        str_of(data, "target")
    )
}

pub fn render_plugin_validate(v: &Value) -> String {
    let data = data_of(v);
    let valid = bool_of(data, "valid");
    let mut lines = vec![format!(
        "Plugin {} {} {} ({}): {}",
        str_of(data, "id"),
        str_of(data, "name"),
        str_of(data, "version"),
        str_of(data, "kind"),
        if valid { "valid" } else { "invalid" }
    )];
    lines.push(format!(
        "  errors: {}, warnings: {}, digest: {}",
        u64_of(data, "error_count"),
        u64_of(data, "warning_count"),
        str_of(data, "digest")
    ));
    let diagnostics = data
        .get("diagnostics")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !diagnostics.is_empty() {
        lines.push(render_diagnostic_lines(&diagnostics));
    }
    lines.join("\n")
}

pub fn render_plugin_toggle(v: &Value) -> String {
    let data = data_of(v);
    let mut lines = vec![format!(
        "Plugin {}: {}",
        str_of(data, "id"),
        if bool_of(data, "enabled") { "enabled" } else { "disabled" }
    )];
    let list = |key: &str| {
        data.get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let ops = list("operations");
    if !ops.is_empty() {
        lines.push(format!("  operations: {ops}"));
    }
    let events = list("events");
    if !events.is_empty() {
        lines.push(format!("  events: {events}"));
    }
    lines.join("\n")
}

fn plugin_row(p: &Value) -> Vec<String> {
    vec![
        str_of(p, "id").to_string(),
        str_of(p, "kind").to_string(),
        str_of(p, "state").to_string(),
        if bool_of(p, "enabled") { "yes" } else { "no" }.to_string(),
        str_of(p, "version").to_string(),
    ]
}

pub fn render_plugin_list(v: &Value) -> String {
    let plugins = v
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if plugins.is_empty() {
        return "No plugins found.".to_string();
    }
    let rows: Vec<Vec<String>> = plugins.iter().map(plugin_row).collect();
    table(&["ID", "KIND", "STATE", "ENABLED", "VERSION"], &rows)
}

pub fn render_plugin_status(v: &Value) -> String {
    let p = data_of(v);
    let mut lines = vec![
        format!("Plugin {} {}", str_of(p, "id"), str_of(p, "version")),
        format!("  name: {}", str_of(p, "name")),
        format!("  kind: {}", str_of(p, "kind")),
        format!("  state: {}", str_of(p, "state")),
        format!("  enabled: {}", on_off(bool_of(p, "enabled"))),
        format!("  valid: {}", on_off(bool_of(p, "valid"))),
    ];
    if let Some(desc) = p.get("description").and_then(Value::as_str).filter(|d| !d.is_empty()) {
        lines.push(format!("  description: {desc}"));
    }
    let list = |key: &str| {
        p.get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    for (key, label) in [
        ("granted_operations", "granted operations"),
        ("effective_operations", "effective operations"),
        ("granted_events", "granted events"),
    ] {
        let text = list(key);
        if !text.is_empty() {
            lines.push(format!("  {label}: {text}"));
        }
    }
    let diagnostics = p
        .get("diagnostics")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !diagnostics.is_empty() {
        lines.push(render_diagnostic_lines(&diagnostics));
    }
    lines.join("\n")
}

pub fn render_plugin_action(v: &Value) -> String {
    let data = data_of(v);
    let mut lines = vec![format!(
        "Plugin action {}/{}: {} ({} ms)",
        str_of(data, "plugin_id"),
        str_of(data, "action_id"),
        if bool_of(data, "ok") { "ok" } else { "failed" },
        u64_of(data, "elapsed_ms")
    )];
    let message = str_of(data, "message").trim();
    if !message.is_empty() {
        lines.push(format!("  message: {message}"));
    }
    if let Some(payload) = data.get("data").filter(|d| !d.is_null()) {
        lines.push(format!(
            "  data: {}",
            serde_json::to_string(payload).unwrap_or_default()
        ));
    }
    lines.join("\n")
}

pub fn render_logs(v: &Value) -> String {
    let data = data_of(v);
    let dir = str_of(data, "dir");
    if !bool_of(data, "exists") {
        return format!("No session logs directory at {dir}.");
    }
    let files = data
        .get("files")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut lines = vec![format!("Session logs in {dir}:")];
    if files.is_empty() {
        lines.push("  (no log files)".to_string());
    } else {
        let rows: Vec<Vec<String>> = files
            .iter()
            .map(|f| {
                let modified = f
                    .get("modified_ms")
                    .and_then(Value::as_u64)
                    .map(|ms| format!("{ms} ms"))
                    .unwrap_or_else(|| "-".to_string());
                vec![
                    str_of(f, "name").to_string(),
                    human_bytes(u64_of(f, "bytes")),
                    modified,
                ]
            })
            .collect();
        lines.push(table(&["NAME", "SIZE", "MODIFIED"], &rows));
    }
    if bool_of(data, "truncated") {
        lines.push("(truncated; increase --limit to see more)".to_string());
    }
    lines.join("\n")
}

pub fn render_logs_read(v: &Value) -> String {
    let data = data_of(v);
    let file = str_of(data, "file");
    let text = str_of(data, "text");
    let mut out = format!("Log {file} ({} lines):", u64_of(data, "line_count"));
    if bool_of(data, "truncated") {
        out.push_str(&format!(
            " [showing last {} of {} lines]",
            u64_of(data, "line_count"),
            u64_of(data, "total_lines")
        ));
    }
    out.push('\n');
    out.push_str(text);
    out
}

pub fn render_logs_search(v: &Value) -> String {
    let data = data_of(v);
    let matches = data
        .get("matches")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let query = str_of(data, "query");
    let mut lines = vec![format!(
        "{} match(es) for {query:?} in {} ({} file(s) scanned):",
        matches.len(),
        str_of(data, "dir"),
        u64_of(data, "scanned_files")
    )];
    for m in &matches {
        for before in m.get("before").and_then(Value::as_array).into_iter().flatten() {
            lines.push(format!("  {:>5} | {}", u64_of(before, "line"), str_of(before, "text")));
        }
        lines.push(format!("  {:>5} | {}  [{}]", u64_of(m, "line"), str_of(m, "text"), str_of(m, "file")));
        for after in m.get("after").and_then(Value::as_array).into_iter().flatten() {
            lines.push(format!("  {:>5} | {}", u64_of(after, "line"), str_of(after, "text")));
        }
    }
    if bool_of(data, "truncated") {
        if let Some(next) = data.get("next_offset").and_then(Value::as_u64) {
            lines.push(format!("(truncated; continue with --offset {next})"));
        } else {
            lines.push("(truncated; narrow the query or file filter)".to_string());
        }
    }
    lines.join("\n")
}

pub fn render_secret_set(v: &Value) -> String {
    format!(
        "Stored secret {} (configured: {}).",
        str_of(v, "uri"),
        on_off(bool_of(v, "configured"))
    )
}

pub fn render_secret_deleted(v: &Value) -> String {
    format!("Deleted secret {}.", str_of(v, "uri"))
}

pub fn render_secret_status(v: &Value) -> String {
    format!(
        "Secret {}: {}",
        str_of(v, "uri"),
        if bool_of(v, "configured") {
            "configured"
        } else {
            "not configured"
        }
    )
}

pub fn render_gui_launched(v: &Value) -> String {
    format!("Launched Rabby GUI ({})", str_of(v, "path"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn daemon_status_renders_human_fields_without_json_braces() {
        let value = json!({
            "result": "coreStatus",
            "protocol_version": 2,
            "capabilities": ["profile.list", "session.input"],
            "version": "0.1.0",
            "uptime_seconds": 3661,
            "session_count": 2,
            "mcp_http": {
                "id": "embedded",
                "transport": "streamable-http",
                "enabled": false,
                "auto_start": false,
                "state": "stopped",
                "connected": false,
                "bind": "127.0.0.1:8787",
                "error": null,
                "connections": []
            }
        });
        let text = render_daemon_status(&value);
        assert!(text.contains("Rabby daemon 0.1.0"));
        assert!(text.contains("protocol 2"));
        assert!(text.contains("uptime: 1h 1m 1s"));
        assert!(text.contains("sessions: 2"));
        assert!(text.contains("profile.list, session.input"));
        assert!(text.contains("mcp_http: stopped"));
        assert!(!text.starts_with('{'), "default text must not be JSON: {text}");
        assert!(!text.contains("\"protocol_version\""));
    }

    #[test]
    fn profiles_and_sessions_render_aligned_tables() {
        let profiles = json!({
            "result": "profiles",
            "data": [
                {"id": "local-e2e", "name": "E2E Local", "kind": "terminal", "favorite": false,
                 "diagnostic_error_count": 0, "diagnostic_warning_count": 1, "auto": false},
                {"id": "auto-shell", "name": "Shell", "kind": "terminal", "favorite": false,
                 "diagnostic_error_count": 0, "diagnostic_warning_count": 0, "auto": true}
            ]
        });
        let text = render_profiles(&profiles);
        assert!(text.starts_with("ID"));
        assert!(text.contains("local-e2e"));
        assert!(text.contains("0 errors, 1 warnings"));
        assert!(text.contains("terminal (auto)"));

        let sessions = json!({
            "result": "sessions",
            "data": [
                {"id": "s-1", "profile_id": "local-e2e", "state": "Connected",
                 "connection_type": "local", "profile_revision": 1, "recording": false,
                 "display_name": "E2E Local A"},
                {"id": "s-2", "profile_id": "local-e2e", "state": "Disconnected",
                 "connection_type": "local", "profile_revision": 1, "recording": true,
                 "display_name": "E2E Local B"}
            ],
            "focused_session_id": "s-2"
        });
        let text = render_sessions(&sessions);
        assert!(text.contains("NAME"));
        assert!(text.contains("E2E Local A"));
        assert!(text.contains("E2E Local B"));
        assert!(text.contains("* s-2"));
        assert!(text.contains("Disconnected"));
        assert!(text.contains("focused session: s-2"));
        assert!(render_sessions(&json!({"data": [], "focused_session_id": null}))
            .contains("No active sessions"));
    }

    #[test]
    fn diagnostics_and_plugin_rendering_include_counts() {
        let diag = json!({"result": "diagnostics", "data": [
            {"severity": "error", "code": "profile.syntax", "message": "bad yaml",
             "source": "file", "file": "a.yaml", "start_line": 3, "start_column": 2,
             "end_line": 3, "end_column": 4, "pointer": ""}
        ]});
        let text = render_diagnostics(&diag);
        assert!(text.contains("error: profile.syntax: bad yaml (a.yaml:3:2)"));
        assert_eq!(render_diagnostics(&json!({"data": []})), "No diagnostics.");

        let plugin = json!({"result": "pluginValidate", "data": {
            "id": "com.rabby.example.hello", "name": "Hello", "version": "1.0.0",
            "kind": "external", "valid": true, "digest": "abc", "error_count": 0,
            "warning_count": 0, "diagnostics": [], "contributions": []
        }});
        let text = render_plugin_validate(&plugin);
        assert!(text.contains("com.rabby.example.hello Hello 1.0.0 (external): valid"));
    }

    #[test]
    fn errors_and_secrets_never_render_values() {
        let set = json!({"result": "secretSet", "uri": "secret://a/b/c", "configured": true});
        let text = render_secret_set(&set);
        assert!(text.contains("Stored secret secret://a/b/c"));
        let status = json!({"result": "secretStatus", "uri": "secret://a/b/c", "configured": false});
        assert!(render_secret_status(&status).contains("not configured"));
        let m = render_metrics(&json!({"data": {"frames_sent": 3, "bytes_sent": 2048}}));
        assert!(m.contains("bytes_sent: 2048 (2.0 KiB)"), "got: {m:?}");
        assert!(!m.starts_with('{'));
    }

    #[test]
    fn import_and_logs_render_readably() {
        let imported = json!({
            "result": "profileImported",
            "id": "imported-e2e",
            "path": "/tmp/imported-e2e.yaml",
            "format": "yaml",
            "diagnostics": []
        });
        let text = render_profile_import(&imported);
        assert!(text.contains("Imported profile 'imported-e2e' -> /tmp/imported-e2e.yaml (yaml)"));
        assert!(text.contains("Diagnostics: none"));

        let logs = json!({
            "result": "logs",
            "data": {"dir": "/tmp/logs", "exists": true, "truncated": false,
                     "files": [{"name": "a.log", "bytes": 1536, "modified_ms": 5}]}
        });
        let text = render_logs(&logs);
        assert!(text.contains("NAME"));
        assert!(text.contains("a.log"));
        assert!(text.contains("1.5 KiB"));
        assert!(render_logs(&json!({"data": {"dir": "/x", "exists": false}}))
            .contains("No session logs directory"));
    }
}

pub fn render_daemon_shutdown(_v: &Value) -> String {
    "Daemon shutdown requested.".to_string()
}

pub fn render_ok(_v: &Value) -> String {
    "OK".to_string()
}

pub fn render_sftp_listed(v: &Value) -> String {
    let data = data_of(v);
    let session_id = str_of(data, "session_id");
    let path = str_of(data, "path");
    let mut lines = vec![format!("SFTP session {session_id}: {path}")];
    if let Some(files) = data.get("files").and_then(Value::as_array) {
        if files.is_empty() {
            lines.push("  (empty)".to_string());
        }
        for file in files {
            let name = str_of(file, "name");
            let mode = str_of(file, "mode_string");
            let size = u64_of(file, "size");
            lines.push(format!("  {mode:<12} {size:>12}  {name}"));
        }
    }
    lines.join("
")
}

fn render_sftp_transfer_line(transfer: &Value) -> String {
    let id = str_of(transfer, "transfer_id");
    let direction = str_of(transfer, "direction");
    let state = str_of(transfer, "state");
    let transferred = u64_of(transfer, "transferred");
    let total = u64_of(transfer, "total");
    let source = str_of(transfer, "source");
    let target = str_of(transfer, "target");
    let mut line = format!(
        "Transfer {id} ({direction}) {state}: {source} -> {target} [{transferred}/{total}]"
    );
    if let Some(err) = transfer.get("error_message").and_then(Value::as_str) {
        if !err.is_empty() {
            line.push_str(&format!(" error: {err}"));
        }
    }
    line
}

pub fn render_sftp_transfer(v: &Value) -> String {
    let data = data_of(v);
    let transfer = data.get("transfer").unwrap_or(data);
    render_sftp_transfer_line(transfer)
}

pub fn render_sftp_transfers(v: &Value) -> String {
    let data = data_of(v);
    let transfers = data
        .get("transfers")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if transfers.is_empty() {
        return "No active transfers.".to_string();
    }
    transfers
        .iter()
        .map(render_sftp_transfer_line)
        .collect::<Vec<_>>()
        .join("
")
}
