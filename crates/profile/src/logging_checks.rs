//! L3 semantic checks for `global.logging` and `runtime.logging` (docs/08 §4).

use rabby_logging::{
    HighlightField, HighlightFindingKind, HighlightSeverity, MAX_HIGHLIGHT_RULES,
};
use rabby_protocol::Diagnostic;

use crate::{
    diagnostic::{diagnostic, SpanMap},
    model::Profile,
};

fn push(
    severity: &'static str,
    code: &'static str,
    msg: String,
    pointer: &str,
    spans: &SpanMap,
    file: &str,
    out: &mut Vec<Diagnostic>,
) {
    out.push(diagnostic(
        severity,
        code,
        msg,
        "l3-semantic",
        file,
        spans.range_for(pointer),
        pointer,
    ));
}

fn validate_rotation(
    rotation: &rabby_logging::RotationConfig,
    base_ptr: &str,
    spans: &SpanMap,
    file: &str,
    out: &mut Vec<Diagnostic>,
) {
    if let Some(0) = rotation.max_size_mb {
        push(
            "error",
            "profile.semantic.logging_rotation_size",
            "rotation.max_size_mb must be greater than 0".into(),
            &format!("{base_ptr}/max_size_mb"),
            spans,
            file,
            out,
        );
    }
    if let Some(0) = rotation.max_files {
        push(
            "error",
            "profile.semantic.logging_rotation_files",
            "rotation.max_files must be greater than 0".into(),
            &format!("{base_ptr}/max_files"),
            spans,
            file,
            out,
        );
    }
}

/// Validate logging configuration semantics. Does not touch the filesystem and
/// does not require directories to exist; only obviously invalid values are
/// reported. Risk-related settings produce `warning` diagnostics (never errors).
///
/// Runs partially on the raw JSON value (`p == None` when typed deserialization
/// failed) so enum mistakes still get an exact JSON Pointer diagnostic.
pub(crate) fn validate_logging(
    p: Option<&Profile>,
    value: &serde_json::Value,
    spans: &SpanMap,
    file: &str,
    out: &mut Vec<Diagnostic>,
) {
    check_enum(
        value,
        "/logging/timezone",
        &["logging", "timezone"],
        &["local", "utc"],
        spans,
        file,
        out,
    );
    check_enum(
        value,
        "/logging/level",
        &["logging", "level"],
        &["trace", "debug", "info", "warn", "error"],
        spans,
        file,
        out,
    );
    check_enum(
        value,
        "/logging/app/format",
        &["logging", "app", "format"],
        &["text", "jsonl"],
        spans,
        file,
        out,
    );
    check_enum(
        value,
        "/logging/sessions/format",
        &["logging", "sessions", "format"],
        &["raw", "text", "jsonl"],
        spans,
        file,
        out,
    );
    check_enum(
        value,
        "/logging/sessions/rotation/schedule",
        &["logging", "sessions", "rotation", "schedule"],
        &["hourly", "daily", "weekly", "none"],
        spans,
        file,
        out,
    );
    check_enum(
        value,
        "/runtime/logging/format",
        &["runtime", "logging", "format"],
        &["raw", "text", "jsonl"],
        spans,
        file,
        out,
    );
    check_enum(
        value,
        "/logging/sessions/scope",
        &["logging", "sessions", "scope"],
        &["output", "input", "both"],
        spans,
        file,
        out,
    );
    check_enum(
        value,
        "/runtime/logging/rotation/schedule",
        &["runtime", "logging", "rotation", "schedule"],
        &["hourly", "daily", "weekly", "none"],
        spans,
        file,
        out,
    );

    // Raw check so a bad `priority` still gets a precise pointer even when the
    // typed Profile fails to deserialize (and the schema error is reported at
    // the enclosing optional section).
    validate_highlights_priority(value, spans, file, out);

    // Default highlight group display name (when present) must not be blank,
    // contain control characters or exceed the length limit.
    if let Some(name) = value
        .get("logging")
        .and_then(|logging| logging.get("highlight_default_name"))
        .and_then(|name| name.as_str())
    {
        if let Err(msg) = rabby_logging::validate_highlight_default_name(name) {
            push(
                "error",
                "profile.semantic.logging_highlight_default_name",
                format!("logging.highlight_default_name: {msg}"),
                "/logging/highlight_default_name",
                spans,
                file,
                out,
            );
        }
    }

    // Template checks also run on the raw value so they are still reported
    // when another field in the same document fails typed deserialization.
    if let Some(template) = value
        .get("logging")
        .and_then(|logging| logging.get("sessions"))
        .and_then(|sessions| sessions.get("filename_template"))
        .and_then(|template| template.as_str())
    {
        if let Err(msg) = rabby_logging::validate_filename_template(template) {
            push(
                "error",
                "profile.semantic.logging_filename_template",
                format!("logging.sessions.filename_template: {msg}"),
                "/logging/sessions/filename_template",
                spans,
                file,
                out,
            );
        }
    }
    if let Some(template) = value
        .get("logging")
        .and_then(|logging| logging.get("sessions"))
        .and_then(|sessions| sessions.get("timestamp_template"))
        .and_then(|template| template.as_str())
    {
        if let Err(msg) = rabby_logging::validate_timestamp_template(template) {
            push(
                "error",
                "profile.semantic.logging_timestamp_template",
                format!("logging.sessions.timestamp_template: {msg}"),
                "/logging/sessions/timestamp_template",
                spans,
                file,
                out,
            );
        }
    }
    if let Some(template) = value
        .get("runtime")
        .and_then(|runtime| runtime.get("logging"))
        .and_then(|logging| logging.get("timestamp_template"))
        .and_then(|template| template.as_str())
    {
        if let Err(msg) = rabby_logging::validate_timestamp_template(template) {
            push(
                "error",
                "profile.semantic.logging_timestamp_template",
                format!("runtime.logging.timestamp_template: {msg}"),
                "/runtime/logging/timestamp_template",
                spans,
                file,
                out,
            );
        }
    }

    let Some(p) = p else {
        return;
    };
    if let Some(l) = &p.logging {
        validate_rotation(
            &l.sessions.rotation,
            "/logging/sessions/rotation",
            spans,
            file,
            out,
        );
        if let Some(dir) = l.app.dir.as_deref() {
            if let Err(msg) = rabby_logging::validate_log_dir(dir) {
                push(
                    "error",
                    "profile.semantic.logging_dir",
                    format!("logging.app.dir: {msg}"),
                    "/logging/app/dir",
                    spans,
                    file,
                    out,
                );
            }
        }
        if let Some(dir) = l.sessions.dir.as_deref() {
            if let Err(msg) = rabby_logging::validate_log_dir(dir) {
                push(
                    "error",
                    "profile.semantic.logging_dir",
                    format!("logging.sessions.dir: {msg}"),
                    "/logging/sessions/dir",
                    spans,
                    file,
                    out,
                );
            }
        }
        if l.terminal_input || l.sessions.scope.includes_input() {
            let pointer = if l.sessions.scope.includes_input() {
                "/logging/sessions/scope"
            } else {
                "/logging/terminal_input"
            };
            push(
                "warning",
                "profile.semantic.logging_terminal_input",
                "recording terminal input writes keystrokes to session logs, including \
                 passwords typed at interactive prompts (e.g. sudo or SSH)"
                    .into(),
                pointer,
                spans,
                file,
                out,
            );
        }
        if l.sessions.enabled {
            push(
                "warning",
                "profile.semantic.logging_sessions_enabled",
                "session logging is enabled; logs may contain sensitive terminal output".into(),
                "/logging/sessions/enabled",
                spans,
                file,
                out,
            );
        }
        validate_highlights(l, spans, file, out);
    }

    if let Some(rl) = p.runtime.as_ref().and_then(|r| r.logging.as_ref()) {
        if let Some(rotation) = &rl.rotation {
            validate_rotation(rotation, "/runtime/logging/rotation", spans, file, out);
        }
        if rl.input == Some(true) {
            push(
                "warning",
                "profile.semantic.logging_terminal_input",
                "runtime.logging.input=true records terminal keystrokes in session logs, including \
                 passwords typed at interactive prompts (e.g. sudo or SSH)"
                    .into(),
                "/runtime/logging/input",
                spans,
                file,
                out,
            );
        }
        if rl.output == Some(true) || rl.enabled == Some(true) {
            push(
                "warning",
                "profile.semantic.logging_sessions_enabled",
                "runtime.logging enables session logging; logs may contain sensitive terminal output"
                    .into(),
                "/runtime/logging/output",
                spans,
                file,
                out,
            );
        }
    }
}

/// Validate `logging.highlights[].priority` on the raw JSON value: the field
/// must be an integer (docs/08 §5.1). Reported per rule so the pointer and
/// message carry the rule id even if the typed Profile fails to deserialize.
fn validate_highlights_priority(
    value: &serde_json::Value,
    spans: &SpanMap,
    file: &str,
    out: &mut Vec<Diagnostic>,
) {
    let Some(items) = value
        .get("logging")
        .and_then(|logging| logging.get("highlights"))
        .and_then(|highlights| highlights.as_array())
    else {
        return;
    };
    for (index, item) in items.iter().enumerate() {
        let Some(priority) = item.get("priority") else {
            continue;
        };
        if priority.as_i64().is_some() {
            continue;
        }
        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let label = if id.is_empty() { "<empty id>" } else { id };
        push(
            "error",
            "profile.semantic.logging_highlight_priority",
            format!("highlight rule '{label}': priority must be an integer"),
            &format!("/logging/highlights/{index}/priority"),
            spans,
            file,
            out,
        );
    }
}

/// Validate `global.logging.highlights` (docs/08 §5.1).
///
/// Invalid rules produce diagnostics carrying the rule id and an exact pointer
/// (`/logging/highlights/<i>/<field>`); the rule is disabled for rendering but
/// all other rules remain usable. Disabled rules are still validated so
/// configuration mistakes surface in `profile.validate`.
fn validate_highlights(
    logging: &rabby_logging::LoggingConfig,
    spans: &SpanMap,
    file: &str,
    out: &mut Vec<Diagnostic>,
) {
    if logging.highlights.len() > MAX_HIGHLIGHT_RULES {
        push(
            "warning",
            "profile.semantic.logging_highlight_too_many",
            format!(
                "{} highlight rules configured (>{MAX_HIGHLIGHT_RULES}); rendering runs every \
                 enabled rule on visible lines, consider disabling unused rules",
                logging.highlights.len()
            ),
            "/logging/highlights",
            spans,
            file,
            out,
        );
    }
    for finding in rabby_logging::validate_highlight_rules(&logging.highlights) {
        let severity = match finding.severity {
            HighlightSeverity::Error => "error",
            HighlightSeverity::Warning => "warning",
        };
        let code = match finding.kind {
            HighlightFindingKind::EmptyId | HighlightFindingKind::DuplicateId => {
                "profile.semantic.logging_highlight_id"
            }
            HighlightFindingKind::EmptyPattern => "profile.semantic.logging_highlight_pattern",
            HighlightFindingKind::PatternTooLong => {
                "profile.semantic.logging_highlight_pattern_too_long"
            }
            HighlightFindingKind::UnsafeRegex => "profile.semantic.logging_highlight_unsafe",
            HighlightFindingKind::InvalidRegex => "profile.semantic.logging_highlight_regex",
            HighlightFindingKind::InvalidFg | HighlightFindingKind::InvalidBg => {
                "profile.semantic.logging_highlight_color"
            }
            HighlightFindingKind::InvalidScope | HighlightFindingKind::UnknownScope => {
                "profile.semantic.logging_highlight_scope"
            }
            HighlightFindingKind::InvalidAction
            | HighlightFindingKind::UnknownAction
            | HighlightFindingKind::UnsupportedAction => {
                "profile.semantic.logging_highlight_action"
            }
        };
        let suffix = match finding.field {
            Some(HighlightField::Id) => "/id",
            Some(HighlightField::Pattern) => "/pattern",
            Some(HighlightField::StyleFg) => "/style/fg",
            Some(HighlightField::StyleBg) => "/style/bg",
            Some(HighlightField::Scope) => "/scope",
            Some(HighlightField::Action) => "/action",
            Some(HighlightField::Rule) | None => "",
        };
        let pointer = format!("/logging/highlights/{}{suffix}", finding.rule_index);
        push(severity, code, finding.message, &pointer, spans, file, out);
    }

    // Validate rules inside each named highlight group with group-scoped pointers.
    for (group_id, group) in &logging.highlight_groups {
        let base = format!("/logging/highlight_groups/{group_id}/rules");
        if group.rules.len() > MAX_HIGHLIGHT_RULES {
            push(
                "warning",
                "profile.semantic.logging_highlight_too_many",
                format!(
                    "highlight group '{group_id}' has {} rules (>{MAX_HIGHLIGHT_RULES})",
                    group.rules.len()
                ),
                &base,
                spans,
                file,
                out,
            );
        }
        for finding in rabby_logging::validate_highlight_rules(&group.rules) {
            let severity = match finding.severity {
                HighlightSeverity::Error => "error",
                HighlightSeverity::Warning => "warning",
            };
            let code = match finding.kind {
                HighlightFindingKind::EmptyId | HighlightFindingKind::DuplicateId => {
                    "profile.semantic.logging_highlight_id"
                }
                HighlightFindingKind::EmptyPattern => "profile.semantic.logging_highlight_pattern",
                HighlightFindingKind::PatternTooLong => {
                    "profile.semantic.logging_highlight_pattern_too_long"
                }
                HighlightFindingKind::UnsafeRegex => {
                    "profile.semantic.logging_highlight_unsafe"
                }
                HighlightFindingKind::InvalidRegex => "profile.semantic.logging_highlight_regex",
                HighlightFindingKind::InvalidFg | HighlightFindingKind::InvalidBg => {
                    "profile.semantic.logging_highlight_color"
                }
                HighlightFindingKind::InvalidScope | HighlightFindingKind::UnknownScope => {
                    "profile.semantic.logging_highlight_scope"
                }
                HighlightFindingKind::InvalidAction
                | HighlightFindingKind::UnknownAction
                | HighlightFindingKind::UnsupportedAction => {
                    "profile.semantic.logging_highlight_action"
                }
            };
            let suffix = match finding.field {
                Some(HighlightField::Id) => "/id",
                Some(HighlightField::Pattern) => "/pattern",
                Some(HighlightField::StyleFg) => "/style/fg",
                Some(HighlightField::StyleBg) => "/style/bg",
                Some(HighlightField::Scope) => "/scope",
                Some(HighlightField::Action) => "/action",
                Some(HighlightField::Rule) | None => "",
            };
            let pointer = format!("{base}/{}{suffix}", finding.rule_index);
            push(severity, code, finding.message, &pointer, spans, file, out);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_enum(
    root: &serde_json::Value,
    pointer: &str,
    path: &[&str],
    allowed: &[&str],
    spans: &SpanMap,
    file: &str,
    out: &mut Vec<Diagnostic>,
) {
    let mut cur = root;
    for seg in path {
        let Some(next) = cur.get(*seg) else { return };
        cur = next;
    }
    let Some(raw) = cur.as_str() else { return };
    if !allowed.contains(&raw) {
        push(
            "error",
            "profile.semantic.logging_enum",
            format!(
                "invalid value '{raw}'; expected one of: {}",
                allowed.join(", ")
            ),
            pointer,
            spans,
            file,
            out,
        );
    }
}

#[cfg(test)]
mod tests;
