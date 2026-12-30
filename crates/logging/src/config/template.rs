//! Session log filename/timestamp template validation and rendering.

use super::{
    group_dir_name, normalized_template, sanitize_prefix, DEFAULT_TIMESTAMP_TEMPLATE, MAX_FILENAME_TEMPLATE_LEN, MAX_HIGHLIGHT_DEFAULT_NAME_LEN,
    MAX_TIMESTAMP_TEMPLATE_LEN,
};
use crate::time::TimestampFormatter;
use chrono::{DateTime, Utc};

/// Variables accepted by [`filename_template`](SessionLogConfig::filename_template).
pub const FILENAME_TEMPLATE_VARIABLES: &[&str] = &[
    "profile", "session", "group", "date", "time", "timestamp",
];

/// Variables accepted by [`timestamp_template`](SessionLogConfig::timestamp_template).
pub const TIMESTAMP_TEMPLATE_VARIABLES: &[&str] = &[
    "rfc3339", "date", "time", "time_ms", "offset", "epoch", "epoch_ms",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum TemplatePart {
    Literal(String),
    Var(String),
}

fn parse_template_parts(
    template: &str,
    allowed: &[&str],
    kind: &str,
) -> Result<Vec<TemplatePart>, String> {
    let mut parts = Vec::new();
    let mut literal = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '{' => {
                if !literal.is_empty() {
                    parts.push(TemplatePart::Literal(std::mem::take(&mut literal)));
                }
                let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '}') else {
                    return Err(format!("unclosed '{{' in {kind} template"));
                };
                let end = i + 1 + rel_end;
                let name: String = chars[i + 1..end].iter().collect();
                if name.is_empty() {
                    return Err(format!("empty variable '{{}}' in {kind} template"));
                }
                if !allowed.contains(&name.as_str()) {
                    return Err(format!(
                        "unknown variable '{{{name}}}' in {kind} template (allowed: {})",
                        allowed
                            .iter()
                            .map(|v| format!("{{{v}}}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    ));
                }
                parts.push(TemplatePart::Var(name));
                i = end + 1;
            }
            '}' => return Err(format!("unmatched '}}' in {kind} template")),
            _ => {
                literal.push(ch);
                i += 1;
            }
        }
    }
    if !literal.is_empty() {
        parts.push(TemplatePart::Literal(literal));
    }
    Ok(parts)
}

/// Validate a session log filename template (docs/08 §2).
///
/// The template is the filename stem (without directory or `.log`); only
/// `[A-Za-z0-9._-]` literals and the variables in
/// [`FILENAME_TEMPLATE_VARIABLES`] are accepted. Path separators, `..`,
/// leading/trailing dots, control characters and unknown/malformed variables
/// are rejected so rendered names can never escape the log directory.
pub fn validate_filename_template(template: &str) -> Result<(), String> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err("filename template must not be empty".into());
    }
    if trimmed.chars().count() > MAX_FILENAME_TEMPLATE_LEN {
        return Err(format!(
            "filename template must be at most {MAX_FILENAME_TEMPLATE_LEN} characters"
        ));
    }
    let parts = parse_template_parts(trimmed, FILENAME_TEMPLATE_VARIABLES, "filename")?;
    for part in &parts {
        if let TemplatePart::Literal(text) = part {
            if let Some(ch) = text
                .chars()
                .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
            {
                return Err(format!(
                    "filename template contains invalid character '{ch}' (allowed: letters, digits, '-', '_', '.')"
                ));
            }
        }
    }
    if trimmed.starts_with('.') || trimmed.ends_with('.') || trimmed.contains("..") {
        return Err("filename template must not start/end with '.' or contain '..'".into());
    }
    Ok(())
}

/// Validate the optional default highlight group display name
/// (`logging.highlight_default_name`). An empty value means "use the
/// localized default label"; a non-empty value must not be blank/whitespace
/// only, must contain no control characters and must fit the length limit.
pub fn validate_highlight_default_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Ok(());
    }
    if name.trim().is_empty() {
        return Err("highlight default name must not be empty".into());
    }
    if name.chars().count() > MAX_HIGHLIGHT_DEFAULT_NAME_LEN {
        return Err(format!(
            "highlight default name must be at most {MAX_HIGHLIGHT_DEFAULT_NAME_LEN} characters"
        ));
    }
    if let Some(ch) = name.chars().find(|c| c.is_control()) {
        return Err(format!(
            "highlight default name contains control character U+{:04X}",
            ch as u32
        ));
    }
    Ok(())
}

/// Validate a content timestamp template (docs/08 §2). Empty templates are
/// rejected; missing config uses [`DEFAULT_TIMESTAMP_TEMPLATE`].
pub fn validate_timestamp_template(template: &str) -> Result<(), String> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err("timestamp template must not be empty".into());
    }
    if trimmed.chars().count() > MAX_TIMESTAMP_TEMPLATE_LEN {
        return Err(format!(
            "timestamp template must be at most {MAX_TIMESTAMP_TEMPLATE_LEN} characters"
        ));
    }
    if let Some(ch) = trimmed.chars().find(|c| c.is_control()) {
        return Err(format!(
            "timestamp template contains control character U+{:04X}",
            ch as u32
        ));
    }
    parse_template_parts(trimmed, TIMESTAMP_TEMPLATE_VARIABLES, "timestamp")?;
    Ok(())
}

/// Values substituted into a filename template at log open time.
#[derive(Debug, Clone, Copy)]
pub struct FilenameTemplateContext<'a> {
    pub profile_id: &'a str,
    pub session_id: &'a str,
    pub group: Option<&'a str>,
    /// `YYYY-MM-DD` in the configured log timezone.
    pub date: &'a str,
    /// `HH-MM-SS` in the configured log timezone (filesystem-safe).
    pub time: &'a str,
    /// `YYYY-MM-DDTHH-MM-SS` in the configured log timezone.
    pub timestamp: &'a str,
}

/// Render a validated filename template with sanitized variable values.
/// Returns an error for invalid templates or empty/unsafe results.
pub fn render_filename_template(
    template: &str,
    ctx: &FilenameTemplateContext<'_>,
) -> Result<String, String> {
    validate_filename_template(template)?;
    let parts = parse_template_parts(template.trim(), FILENAME_TEMPLATE_VARIABLES, "filename")?;
    let mut out = String::new();
    for part in parts {
        match part {
            TemplatePart::Literal(text) => out.push_str(&text),
            TemplatePart::Var(name) => {
                let value = match name.as_str() {
                    "profile" => sanitize_prefix(ctx.profile_id),
                    "session" => sanitize_prefix(ctx.session_id),
                    "group" => group_dir_name(ctx.group),
                    "date" => ctx.date.to_string(),
                    "time" => ctx.time.to_string(),
                    "timestamp" => ctx.timestamp.to_string(),
                    _ => unreachable!("validated template variables"),
                };
                out.push_str(&value);
            }
        }
    }
    if out.is_empty() || out == "." || out == ".." || out.starts_with('.') || out.ends_with('.') {
        return Err("filename template renders to an unsafe or empty file name".into());
    }
    Ok(out)
}

/// Render a content timestamp template using the configured timezone.
///
/// Empty templates fall back to [`DEFAULT_TIMESTAMP_TEMPLATE`] (RFC 3339 with
/// milliseconds). Invalid templates return an error instead of panicking.
pub fn render_timestamp_template(
    template: &str,
    formatter: &TimestampFormatter,
    dt: DateTime<Utc>,
) -> Result<String, String> {
    let template = normalized_template(template, DEFAULT_TIMESTAMP_TEMPLATE);
    validate_timestamp_template(&template)?;
    let parts = parse_template_parts(&template, TIMESTAMP_TEMPLATE_VARIABLES, "timestamp")?;
    let mut out = String::new();
    for part in parts {
        match part {
            TemplatePart::Literal(text) => out.push_str(&text),
            TemplatePart::Var(name) => {
                let value = match name.as_str() {
                    "rfc3339" => formatter.rfc3339(dt),
                    "date" => formatter.date(dt),
                    "time" => formatter.time(dt),
                    "time_ms" => formatter.time_ms(dt),
                    "offset" => formatter.offset(dt),
                    "epoch" => dt.timestamp().to_string(),
                    "epoch_ms" => dt.timestamp_millis().to_string(),
                    _ => unreachable!("validated timestamp template variables"),
                };
                out.push_str(&value);
            }
        }
    }
    Ok(out)
}
