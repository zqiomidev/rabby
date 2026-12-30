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
mod tests {
    use crate::{
        diagnostic::Format,
        inherit::{resolve, ProfileNode},
        parse::parse,
        validate::{validate_text, SemanticContext},
        Profile,
    };
    use std::collections::HashMap;

    fn ctx<'a>() -> SemanticContext<'a> {
        SemanticContext::default()
    }

    fn parse_profile(text: &str, format: Format) -> Profile {
        validate_text(text, format, "test", &ctx())
            .profile
            .expect("typed profile")
    }

    const GLOBAL_YAML: &str = r##"
schema_version: 1
id: global
kind: global
logging:
  level: debug
  terminal_input: false
  timezone: utc
  app:
    enabled: true
    dir: ~/.local/state/rabby/logs
    format: jsonl
  sessions:
    enabled: false
    dir: logs/sessions
    format: text
    timestamps: false
    rotation:
      schedule: weekly
      max_size_mb: 2
      max_files: 8
      max_age_days: 0
      compress: false
  highlights:
    - id: errors
      pattern: '(?i)\b(ERROR|FATAL)\b'
      scope: terminal_output
      style: { fg: "#FF6B6B", bold: true }
      priority: 100
"##;

    #[test]
    fn full_global_logging_section_validates_without_errors() {
        let report = validate_text(GLOBAL_YAML, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        // terminal_input=false & sessions.enabled=false => no risk warnings.
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let p = report.profile.unwrap();
        let l = p.logging.expect("logging section");
        assert_eq!(l.level, Some(rabby_logging::LogLevel::Debug));
        assert_eq!(l.timezone, rabby_logging::Timezone::Utc);
        assert_eq!(l.app.format, rabby_logging::AppLogFormat::Jsonl);
        assert_eq!(l.sessions.format, rabby_logging::SessionLogFormat::Text);
        assert_eq!(l.sessions.timestamps, false);
        assert_eq!(l.sessions.rotation.schedule, Some(rabby_logging::RotationSchedule::Weekly));
        assert_eq!(l.highlights.len(), 1);
        assert_eq!(l.highlights[0].id, "errors");
        assert_eq!(l.highlights[0].priority, 100);
    }

    #[test]
    fn terminal_runtime_logging_override_parses_and_validates() {
        let yaml = r#"
schema_version: 1
id: dev-shell
kind: terminal
connection:
  type: local
  shell:
    preset: auto
runtime:
  logging:
    input: false
    output: true
    format: text
    rotation:
      schedule: daily
      max_size_mb: 50
"#;
        let report = validate_text(yaml, Format::Yaml, "dev-shell.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let p = report.profile.unwrap();
        let rl = p.runtime.unwrap().logging.unwrap();
        assert_eq!(rl.input, Some(false));
        assert_eq!(rl.output, Some(true));
        assert_eq!(rl.format, Some(rabby_logging::SessionLogFormat::Text));
        let rot = rl.rotation.unwrap();
        assert_eq!(rot.schedule, Some(rabby_logging::RotationSchedule::Daily));
        assert_eq!(rot.max_size_mb, Some(50));
        assert_eq!(rot.max_files, None);
        // output=true triggers the sensitivity warning, but is not an error.
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.logging_sessions_enabled" && d.severity == "warning"));
    }

    #[test]
    fn global_and_terminal_logging_override_merge() {
        let global = parse_profile(GLOBAL_YAML, Format::Yaml);
        let g_logging = global.logging.unwrap();
        let term = parse_profile(
            r#"
schema_version: 1
id: dev-shell
kind: terminal
runtime:
  logging:
    output: true
    format: raw
    rotation:
      max_size_mb: 1
"#,
            Format::Yaml,
        );
        let rl = term.runtime.unwrap().logging.unwrap();
        let resolved = g_logging.resolve_session_log(Some(&rl));
        assert!(resolved.enabled, "runtime.logging.output=true enables session logging");
        assert!(resolved.output);
        assert!(!resolved.input);
        assert_eq!(resolved.format, rabby_logging::SessionLogFormat::Raw);
        // Overridden field + inherited fields from global sessions rotation.
        assert_eq!(resolved.rotation.max_size_mb, 1);
        assert_eq!(resolved.rotation.schedule, rabby_logging::RotationSchedule::Weekly);
        assert_eq!(resolved.rotation.max_files, 8);
        assert_eq!(resolved.rotation.max_age_days, 0);
        assert!(!resolved.rotation.compress);
        assert_eq!(resolved.timezone, rabby_logging::Timezone::Utc);
        assert_eq!(resolved.timestamps, false);
        assert_eq!(resolved.dir.as_deref(), Some("logs/sessions"));
    }

    #[test]
    fn invalid_rotation_values_report_clear_diagnostics_with_pointer() {
        // `logging.app.rotation` no longer exists and is rejected by schema.
        let yaml_app = r#"schema_version: 1
id: global
kind: global
logging:
  app:
    rotation:
      max_size_mb: 0
"#;
        let report = validate_text(yaml_app, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.deserialize"
                && d.message.contains("unknown field `rotation`")));
        assert!(!report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.logging_rotation_size"));

        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  sessions:
    rotation:
      max_files: 0
"#;
        let report = validate_text(yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        let files = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.logging_rotation_files")
            .expect("max_files diagnostic");
        assert_eq!(files.pointer, "/logging/sessions/rotation/max_files");
        assert_eq!(files.start_line, 7);

        let yaml_term = r#"schema_version: 1
id: term
kind: terminal
runtime:
  logging:
    rotation:
      max_size_mb: 0
"#;
        let report = validate_text(yaml_term, Format::Yaml, "term.yaml", &ctx());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.logging_rotation_size"
                && d.pointer == "/runtime/logging/rotation/max_size_mb"));
    }

    #[test]
    fn invalid_dirs_and_enums_are_reported_but_missing_dirs_are_not() {
        // Obviously invalid path characters are rejected.
        let bad = r#"schema_version: 1
id: global
kind: global
logging:
  app:
    dir: "bad|path"
  sessions:
    dir: ""
"#;
        let report = validate_text(bad, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        let dirs: Vec<&rabby_protocol::Diagnostic> = report
            .diagnostics
            .iter()
            .filter(|d| d.code == "profile.semantic.logging_dir")
            .collect();
        assert_eq!(dirs.len(), 2, "{:?}", report.diagnostics);
        assert!(dirs.iter().any(|d| d.pointer == "/logging/app/dir"));
        assert!(dirs.iter().any(|d| d.pointer == "/logging/sessions/dir"));

        // Non-existent but syntactically valid paths are accepted.
        let valid_missing = r#"schema_version: 1
id: global
kind: global
logging:
  app:
    dir: /definitely/not/created/yet/logs
  sessions:
    dir: ~/also/missing/session-logs
"#;
        let report = validate_text(valid_missing, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);

        // Enum values are caught by L2 schema.
        let bad_enum = r#"schema_version: 1
id: global
kind: global
logging:
  timezone: gmt
  app:
    format: xml
  sessions:
    rotation:
      schedule: never
"#;
        let report = validate_text(bad_enum, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.pointer == "/logging/app/format"
                && d.code == "profile.semantic.logging_enum"
                && d.start_line == 7));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.pointer == "/logging/sessions/rotation/schedule"
                && d.code == "profile.semantic.logging_enum"
                && d.start_line == 10));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.pointer == "/logging/timezone"
                && d.code == "profile.semantic.logging_enum"
                && d.start_line == 5));
    }

    #[test]
    fn risk_settings_emit_warnings_not_errors() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  terminal_input: true
  sessions:
    enabled: true
"#;
        let report = validate_text(yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.logging_terminal_input"
                && d.severity == "warning"
                && d.pointer == "/logging/terminal_input"));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.logging_sessions_enabled"
                && d.severity == "warning"));

        let yaml_term = r#"schema_version: 1
id: term
kind: terminal
runtime:
  logging:
    input: true
"#;
        let report = validate_text(yaml_term, Format::Yaml, "term.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.code == "profile.semantic.logging_terminal_input"
                && d.pointer == "/runtime/logging/input"));
    }

    #[test]
    fn extends_deep_merges_logging_sections() {
        let base_yaml = r#"schema_version: 1
id: base-global
kind: global
logging:
  level: warn
  timezone: utc
  app:
    format: jsonl
    enabled: true
  sessions:
    format: jsonl
"#;
        let child_yaml = r#"schema_version: 1
id: global
kind: global
extends:
  - base-global
logging:
  app:
    format: text
  sessions:
    enabled: true
    rotation:
      max_files: 3
"#;
        let nodes = HashMap::from([
            (
                "base-global".to_string(),
                ProfileNode {
                    id: "base-global".into(),
                    file: "base.yaml".into(),
                    value: parse(base_yaml, Format::Yaml, "base.yaml").unwrap().value,
                },
            ),
            (
                "global".to_string(),
                ProfileNode {
                    id: "global".into(),
                    file: "global.yaml".into(),
                    value: parse(child_yaml, Format::Yaml, "global.yaml").unwrap().value,
                },
            ),
        ]);
        let resolved = resolve("global", &nodes).expect("resolve extends");
        let merged = resolved.profile.logging.expect("merged logging");
        // Scalar overrides from base/child.
        assert_eq!(merged.level, Some(rabby_logging::LogLevel::Warn));
        assert_eq!(merged.timezone, rabby_logging::Timezone::Utc);
        // Deep-merged app section: child overrides format, base enabled survives.
        assert_eq!(merged.app.format, rabby_logging::AppLogFormat::Text);
        assert!(merged.app.enabled);
        // Sessions: child fields overlay base format; rotation defaults apply at resolve.
        assert!(merged.sessions.enabled);
        assert_eq!(merged.sessions.format, rabby_logging::SessionLogFormat::Jsonl);
        let rot = merged.sessions.resolved_rotation();
        assert_eq!(rot.max_files, 3);
        assert_eq!(rot.max_size_mb, 50);
    }

    #[test]
    fn invalid_highlight_rules_report_precise_diagnostics_and_are_disabled() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: good
      pattern: 'ERR'
    - id: badre
      pattern: '('
    - id: badcolor
      pattern: 'WARN'
      style:
        fg: "nope"
    - id: toobig
      pattern: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
    - id: future
      pattern: 'ALERT'
      action: alert
"#;
        let report = validate_text(yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        // Typed Profile still parses every rule; only the invalid ones are disabled.
        let p = report.profile.expect("typed profile");
        let logging = p.logging.expect("logging");
        assert_eq!(logging.highlights.len(), 5);
        assert_eq!(logging.highlights[0].id, "good");

        let regex = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.logging_highlight_regex")
            .expect("invalid regex diagnostic");
        assert_eq!(regex.severity, "error");
        assert_eq!(regex.pointer, "/logging/highlights/1/pattern");
        assert_eq!(regex.start_line, 9);
        assert!(regex.message.contains("'badre'"), "{}", regex.message);

        let color = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.logging_highlight_color")
            .expect("color diagnostic");
        assert_eq!(color.severity, "error");
        assert_eq!(color.pointer, "/logging/highlights/2/style/fg");
        assert_eq!(color.start_line, 13);
        assert!(color.message.contains("'badcolor'"), "{}", color.message);

        let too_long = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.logging_highlight_pattern_too_long")
            .expect("pattern length diagnostic");
        assert_eq!(too_long.pointer, "/logging/highlights/3/pattern");
        assert_eq!(too_long.start_line, 15);

        let action = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.logging_highlight_action")
            .expect("unsupported action diagnostic");
        assert_eq!(action.severity, "warning");
        assert_eq!(action.pointer, "/logging/highlights/4/action");
        assert_eq!(action.start_line, 18);

        // Only the valid `good` rule compiles for terminal output.
        let set = rabby_logging::HighlightRuleSet::compile(
            &logging.highlights,
            rabby_logging::HighlightScopeKind::TerminalOutput,
        );
        assert_eq!(set.len(), 1);
        assert_eq!(set.rules()[0].id, "good");
    }

    #[test]
    fn invalid_highlight_scope_action_and_ids_are_reported() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: scope-bad
      pattern: 'x'
      scope: mars
    - id: action-bad
      pattern: 'y'
      action: flash
    - id: scope-bad
      pattern: 'z'
"#;
        let report = validate_text(yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report.profile.is_some(), "permissive rule parsing keeps the document usable");
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_highlight_scope"
                && d.pointer == "/logging/highlights/0/scope"
                && d.start_line == 8
                && d.message.contains("'scope-bad'")
        }));
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_highlight_action"
                && d.pointer == "/logging/highlights/1/action"
                && d.start_line == 11
                && d.message.contains("'action-bad'")
        }));
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_highlight_id"
                && d.pointer == "/logging/highlights/2/id"
                && d.start_line == 12
        }));
    }

    #[test]
    fn too_many_highlight_rules_emit_performance_warning_only() {
        let mut yaml = String::from("schema_version: 1\nid: global\nkind: global\nlogging:\n  highlights:\n");
        for i in 0..=rabby_logging::MAX_HIGHLIGHT_RULES {
            yaml.push_str(&format!("    - id: r{i}\n      pattern: 'r{i}'\n"));
        }
        let report = validate_text(&yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        let warning = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.logging_highlight_too_many")
            .expect("too many rules warning");
        assert_eq!(warning.severity, "warning");
        assert_eq!(warning.pointer, "/logging/highlights");
        assert!(warning.message.contains("51"), "{}", warning.message);
    }

    #[test]
    fn extends_inherits_and_replaces_highlight_lists() {
        let base_yaml = r#"schema_version: 1
id: base-global
kind: global
logging:
  highlights:
    - id: base-rule
      pattern: 'BASE'
      priority: 1
"#;
        let child_yaml = r#"schema_version: 1
id: global
kind: global
extends:
  - base-global
logging:
  level: info
"#;
        let nodes = HashMap::from([
            (
                "base-global".to_string(),
                ProfileNode {
                    id: "base-global".into(),
                    file: "base.yaml".into(),
                    value: parse(base_yaml, Format::Yaml, "base.yaml").unwrap().value,
                },
            ),
            (
                "global".to_string(),
                ProfileNode {
                    id: "global".into(),
                    file: "global.yaml".into(),
                    value: parse(child_yaml, Format::Yaml, "global.yaml").unwrap().value,
                },
            ),
        ]);
        let resolved = resolve("global", &nodes).expect("resolve extends");
        let inherited = resolved.profile.logging.expect("inherited logging");
        assert_eq!(inherited.highlights.len(), 1);
        assert_eq!(inherited.highlights[0].id, "base-rule");

        // A child `highlights` list replaces the inherited list wholesale
        // (consistent with `extends` list semantics), and inherits the rest.
        let replace_yaml = r#"schema_version: 1
id: global
kind: global
extends:
  - base-global
logging:
  highlights:
    - id: child-rule
      pattern: 'CHILD'
"#;
        let nodes = HashMap::from([
            (
                "base-global".to_string(),
                ProfileNode {
                    id: "base-global".into(),
                    file: "base.yaml".into(),
                    value: parse(base_yaml, Format::Yaml, "base.yaml").unwrap().value,
                },
            ),
            (
                "global".to_string(),
                ProfileNode {
                    id: "global".into(),
                    file: "global.yaml".into(),
                    value: parse(replace_yaml, Format::Yaml, "global.yaml").unwrap().value,
                },
            ),
        ]);
        let resolved = resolve("global", &nodes).expect("resolve extends");
        let merged = resolved.profile.logging.expect("merged logging");
        assert_eq!(merged.highlights.len(), 1);
        assert_eq!(merged.highlights[0].id, "child-rule");
    }

    #[test]
    fn highlight_schema_validates_priority_types_and_rejects_unknown_fields() {
        // Non-integer priority is rejected by the L2 schema (typed as i64).
        let bad_priority = r#"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: errors
      pattern: 'ERR'
      priority: high
"#;
        let report = validate_text(bad_priority, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        let priority_diag = report
            .diagnostics
            .iter()
            .find(|d| d.code == "profile.semantic.logging_highlight_priority")
            .expect("precise priority diagnostic");
        assert_eq!(priority_diag.severity, "error");
        assert_eq!(priority_diag.pointer, "/logging/highlights/0/priority");
        assert_eq!(priority_diag.start_line, 8);
        assert!(priority_diag.message.contains("'errors'"), "{}", priority_diag.message);
        assert!(report.profile.is_none(), "schema-invalid document is not typed");

        // Typos inside a highlight rule (and inside style) are surfaced as
        // errors (L2 schema + typed deserialize) rather than silently ignored.
        let bad_field = r#"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: errors
      pattern: 'ERR'
      priorty: 10
"#;
        let report = validate_text(bad_field, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report.profile.is_none());
        assert!(
            report.diagnostics.iter().any(|d| d.message.contains("priorty")),
            "{:?}",
            report.diagnostics
        );

        let bad_style = r##"schema_version: 1
id: global
kind: global
logging:
  highlights:
    - id: errors
      pattern: 'ERR'
      style: { fg: "#fff", bogus: true }
"##;
        let report = validate_text(bad_style, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report.profile.is_none());
        assert!(
            report.diagnostics.iter().any(|d| d.message.contains("bogus")),
            "{:?}",
            report.diagnostics
        );

        // `highlights` is global-only; `runtime.logging` has no such field.
        let runtime_highlights = r#"schema_version: 1
id: term
kind: terminal
runtime:
  logging:
    highlights: []
"#;
        let report = validate_text(runtime_highlights, Format::Yaml, "term.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report.profile.is_none());
        assert!(
            report.diagnostics.iter().any(|d| d.message.contains("highlights")),
            "{:?}",
            report.diagnostics
        );

        // The generated schema exposes the typed rule model.
        let schema = crate::json_schema();
        let defs = schema["$defs"].as_object().expect("$defs");
        let rule = defs.get("HighlightRule").expect("HighlightRule definition");
        assert_eq!(rule["additionalProperties"], serde_json::Value::Bool(false));
        let props = rule["properties"].as_object().expect("rule properties");
        for field in [
            "id", "name", "enabled", "pattern", "scope", "style", "priority", "action",
        ] {
            assert!(props.contains_key(field), "HighlightRule schema missing {field}");
        }
        assert_eq!(rule["required"], serde_json::json!(["id", "pattern"]));
    }

    #[test]
    fn session_log_templates_scope_and_rotation_fields_validate() {
        let yaml = r#"schema_version: 1
id: global
kind: global
logging:
  sessions:
    format: text
    timestamps: true
    timestamp_template: "{date} {time} {offset}"
    filename_template: "{profile}-{session}-{date}"
    scope: input
    skip_empty_lines: true
    group_dirs: true
    rotation:
      schedule: daily
      max_size_mb: 10
      max_files: 5
      max_age_days: 7
      max_duration_hours: 24
      max_lines: 10000
      compress: true
"#;
        let report = validate_text(yaml, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        // scope=input implies the terminal input sensitivity warning.
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_terminal_input"
                && d.severity == "warning"
                && d.pointer == "/logging/sessions/scope"
        }));
        let p = report.profile.unwrap();
        let l = p.logging.unwrap();
        assert_eq!(l.sessions.scope, rabby_logging::SessionLogScope::Input);
        assert_eq!(l.sessions.rotation.max_duration_hours, Some(24));
        assert_eq!(l.sessions.rotation.max_lines, Some(10_000));
        let resolved = l.resolve_session_log(None);
        assert!(resolved.input && !resolved.output);
        assert_eq!(resolved.rotation.max_duration_hours, 24);
        assert_eq!(resolved.rotation.max_lines, 10_000);

        let bad = r#"schema_version: 1
id: global
kind: global
logging:
  sessions:
    timestamp_template: "{nope}"
    filename_template: "../{profile}-{session}"
    scope: everything
"#;
        let report = validate_text(bad, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors(), "{:?}", report.diagnostics);
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_filename_template"
                && d.pointer == "/logging/sessions/filename_template"
        }));
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_timestamp_template"
                && d.pointer == "/logging/sessions/timestamp_template"
        }));
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_enum" && d.pointer == "/logging/sessions/scope"
        }));

        // Runtime logging timestamp template overrides also validate.
        let bad_runtime = r#"schema_version: 1
id: term
kind: terminal
runtime:
  logging:
    timestamp_template: "{bogus}"
"#;
        let report = validate_text(bad_runtime, Format::Yaml, "term.yaml", &ctx());
        assert!(report.has_errors(), "{:?}", report.diagnostics);
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_timestamp_template"
                && d.pointer == "/runtime/logging/timestamp_template"
        }));
    }

    #[test]
    fn highlight_default_name_validates_blank_control_and_length() {
        let ok = r#"schema_version: 1
id: global
kind: global
logging:
  highlight_default_name: "常用规则"
"#;
        let report = validate_text(ok, Format::Yaml, "global.yaml", &ctx());
        assert!(!report.has_errors(), "{:?}", report.diagnostics);
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);

        let blank = r#"schema_version: 1
id: global
kind: global
logging:
  highlight_default_name: "   "
"#;
        let report = validate_text(blank, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors());
        assert!(report.diagnostics.iter().any(|d| {
            d.code == "profile.semantic.logging_highlight_default_name"
                && d.pointer == "/logging/highlight_default_name"
        }));

        let control = r#"schema_version: 1
id: global
kind: global
logging:
  highlight_default_name: "bad\u0001name"
"#;
        let report = validate_text(control, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors(), "{:?}", report.diagnostics);

        let too_long = format!(
            "schema_version: 1
id: global
kind: global
logging:
  highlight_default_name: \"{}\"
",
            "x".repeat(rabby_logging::MAX_HIGHLIGHT_DEFAULT_NAME_LEN + 1)
        );
        let report = validate_text(&too_long, Format::Yaml, "global.yaml", &ctx());
        assert!(report.has_errors(), "{:?}", report.diagnostics);
    }
}
