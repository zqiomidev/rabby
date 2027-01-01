//! Logging form parsing/validation/patching (`global.logging`).

use serde_yaml::Value;

use super::highlights::render_bool_map_yaml;
use super::yaml_patch::{patch_yaml_path, PatchValue};

/// Editable form for `global.logging` (docs/08 §4). Strings keep raw user
/// input so invalid numbers can show inline errors before saving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingForm {
    pub level: String,
    pub timezone: String,
    pub terminal_input: bool,
    pub app_enabled: bool,
    /// Feature master switch (`logging.sessions.feature_enabled`, default false).
    pub sessions_feature_enabled: bool,
    pub sessions_enabled: bool,
    pub sessions_format: String,
    pub sessions_timestamps: bool,
    pub sessions_timestamp_template: String,
    pub sessions_scope: String,
    pub sessions_skip_empty_lines: bool,
    /// Strip ANSI/control sequences in text/jsonl logs (`logging.sessions.strip_ansi`).
    pub sessions_strip_ansi: bool,
    pub sessions_filename_template: String,
    pub sessions_group_dirs: bool,
    pub sessions_dir: String,
    pub sessions_schedule: String,
    pub sessions_max_size_mb: String,
    pub sessions_max_files: String,
    pub sessions_max_age_days: String,
    pub sessions_max_duration_hours: String,
    pub sessions_max_lines: String,
    pub sessions_compress: bool,
    pub highlights_enabled: bool,
    /// Default highlight group (`logging.highlight_default_group`): empty or
    /// `"default"` means the implicit default group `logging.highlights`.
    pub highlight_default_group: String,
    /// Optional display name of the default highlight group
    /// (`logging.highlight_default_name`); empty falls back to the localized label.
    pub highlight_default_name: String,
    /// Explicit per-profile-group recording defaults (missing = inherit).
    pub sessions_group_defaults: std::collections::BTreeMap<String, bool>,
    /// Explicit per-profile recording defaults (missing = inherit group/global).
    pub sessions_profile_defaults: std::collections::BTreeMap<String, bool>,
}

impl Default for LoggingForm {
    fn default() -> Self {
        Self {
            level: "info".into(),
            timezone: "local".into(),
            terminal_input: false,
            app_enabled: true,
            sessions_feature_enabled: false,
            sessions_enabled: false,
            sessions_format: "text".into(),
            sessions_timestamps: true,
            sessions_timestamp_template: rabby_logging::DEFAULT_TIMESTAMP_TEMPLATE.into(),
            sessions_scope: "output".into(),
            sessions_skip_empty_lines: false,
            sessions_strip_ansi: true,
            sessions_filename_template: rabby_logging::DEFAULT_FILENAME_TEMPLATE.into(),
            sessions_group_dirs: false,
            sessions_dir: String::new(),
            sessions_schedule: "daily".into(),
            sessions_max_size_mb: "50".into(),
            sessions_max_files: "20".into(),
            sessions_max_age_days: "30".into(),
            sessions_max_duration_hours: "0".into(),
            sessions_max_lines: "0".into(),
            sessions_compress: false,
            highlights_enabled: false,
            highlight_default_group: String::new(),
            highlight_default_name: String::new(),
            sessions_group_defaults: std::collections::BTreeMap::new(),
            sessions_profile_defaults: std::collections::BTreeMap::new(),
        }
    }
}

/// Derive a stable, unique, user-invisible id from a display name.
///
/// Users only enter names; ids stay internal. ASCII letters/digits are kept
/// (lowercased), separators collapse to `-`; empty/non-ASCII names fall back to
/// `fallback_prefix`. A numeric suffix is appended until `exists` is false.
pub fn unique_id_from_name(
    name: &str,
    fallback_prefix: &str,
    exists: impl Fn(&str) -> bool,
) -> String {
    let mut base = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            base.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !base.is_empty() && !last_dash {
            base.push('-');
            last_dash = true;
        }
    }
    while base.ends_with('-') {
        base.pop();
    }
    if base.is_empty() {
        base = fallback_prefix.to_string();
    }
    if base.chars().count() > 96 {
        base = base.chars().take(96).collect();
    }
    if !exists(&base) {
        return base;
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !exists(&candidate) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

fn yaml_str<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn yaml_bool(value: &Value, key: &str, default: bool) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn yaml_num(value: &Value, key: &str, default: u64) -> String {
    value
        .get(key)
        .and_then(|v| v.as_u64().or_else(|| v.as_i64().and_then(|n| u64::try_from(n).ok())))
        .map(|n| n.to_string())
        .unwrap_or_else(|| default.to_string())
}

/// Parse a YAML mapping of string -> bool, skipping non-bool entries.
pub fn yaml_bool_map(value: Option<&Value>) -> std::collections::BTreeMap<String, bool> {
    let mut out = std::collections::BTreeMap::new();
    let Some(map) = value.and_then(Value::as_mapping) else {
        return out;
    };
    for (key, val) in map {
        if let (Some(id), Some(flag)) = (key.as_str(), val.as_bool()) {
            let id = id.trim();
            if !id.is_empty() {
                out.insert(id.to_string(), flag);
            }
        }
    }
    out
}

/// Parse `global.logging` into an editable [`LoggingForm`] with defaults.
pub fn parse_logging_form(yaml: &str) -> LoggingForm {
    let Ok(doc) = serde_yaml::from_str::<Value>(yaml) else {
        return LoggingForm::default();
    };
    let Some(logging) = doc.get("logging") else {
        return LoggingForm::default();
    };
    let app = logging.get("app");
    let sessions = logging.get("sessions");
    let sess_rot = sessions.and_then(|s| s.get("rotation"));
    let mut form = LoggingForm {
        level: yaml_str(logging, "level").to_string(),
        timezone: yaml_str(logging, "timezone").to_string(),
        terminal_input: yaml_bool(logging, "terminal_input", false),
        highlights_enabled: yaml_bool(logging, "highlights_enabled", false),
        highlight_default_group: yaml_str(logging, "highlight_default_group").to_string(),
        highlight_default_name: yaml_str(logging, "highlight_default_name").to_string(),
        ..Default::default()
    };
    if form.level.is_empty() {
        form.level = "info".into();
    }
    if form.timezone.is_empty() {
        form.timezone = "local".into();
    }
    if let Some(app) = app {
        form.app_enabled = yaml_bool(app, "enabled", true);
    }
    if let Some(sessions) = sessions {
        form.sessions_feature_enabled = yaml_bool(sessions, "feature_enabled", false);
        form.sessions_enabled = yaml_bool(sessions, "enabled", false);
        form.sessions_format = yaml_str(sessions, "format").to_string();
        form.sessions_timestamps = yaml_bool(sessions, "timestamps", true);
        form.sessions_timestamp_template = yaml_str(sessions, "timestamp_template").to_string();
        form.sessions_scope = yaml_str(sessions, "scope").to_string();
        form.sessions_skip_empty_lines = yaml_bool(sessions, "skip_empty_lines", false);
        form.sessions_strip_ansi = yaml_bool(sessions, "strip_ansi", true);
        form.sessions_filename_template = yaml_str(sessions, "filename_template").to_string();
        form.sessions_group_dirs = yaml_bool(sessions, "group_dirs", false);
        form.sessions_dir = yaml_str(sessions, "dir").to_string();
        form.sessions_group_defaults = yaml_bool_map(sessions.get("group_defaults"));
        form.sessions_profile_defaults = yaml_bool_map(sessions.get("profile_defaults"));
    }
    if form.sessions_format.is_empty() {
        form.sessions_format = "text".into();
    }
    if form.sessions_timestamp_template.is_empty() {
        form.sessions_timestamp_template = rabby_logging::DEFAULT_TIMESTAMP_TEMPLATE.into();
    }
    if form.sessions_scope.is_empty() {
        form.sessions_scope = if form.terminal_input {
            "both".into()
        } else {
            "output".into()
        };
    }
    if form.sessions_filename_template.is_empty() {
        form.sessions_filename_template = rabby_logging::DEFAULT_FILENAME_TEMPLATE.into();
    }
    if let Some(rot) = sess_rot {
        form.sessions_schedule = yaml_str(rot, "schedule").to_string();
        form.sessions_max_size_mb = yaml_num(rot, "max_size_mb", 50);
        form.sessions_max_files = yaml_num(rot, "max_files", 20);
        form.sessions_max_age_days = yaml_num(rot, "max_age_days", 30);
        form.sessions_max_duration_hours = yaml_num(rot, "max_duration_hours", 0);
        form.sessions_max_lines = yaml_num(rot, "max_lines", 0);
        form.sessions_compress = yaml_bool(rot, "compress", false);
    }
    if form.sessions_schedule.is_empty() {
        form.sessions_schedule = "daily".into();
    }
    form
}

/// Validation errors for a [`LoggingForm`], keyed by field name.
pub fn validate_logging_form(form: &LoggingForm) -> Vec<(&'static str, String)> {
    let mut errs = Vec::new();
    let check_num = |field: &'static str, raw: &str, min: u64, max: u64, errs: &mut Vec<_>| {
        match raw.trim().parse::<u64>() {
            Ok(v) if (min..=max).contains(&v) => {}
            _ => errs.push((field, format!("{min}–{max}"))),
        }
    };
    check_num(
        "sessions_max_size_mb",
        &form.sessions_max_size_mb,
        1,
        4096,
        &mut errs,
    );
    check_num("sessions_max_files", &form.sessions_max_files, 1, 10000, &mut errs);
    check_num(
        "sessions_max_age_days",
        &form.sessions_max_age_days,
        0,
        3650,
        &mut errs,
    );
    check_num(
        "sessions_max_duration_hours",
        &form.sessions_max_duration_hours,
        0,
        8760,
        &mut errs,
    );
    check_num(
        "sessions_max_lines",
        &form.sessions_max_lines,
        0,
        100_000_000,
        &mut errs,
    );
    if !form.sessions_dir.trim().is_empty()
        && rabby_logging::validate_log_dir(form.sessions_dir.trim()).is_err()
    {
        errs.push(("dir", "invalid directory".into()));
    }
    if !matches!(form.sessions_scope.as_str(), "output" | "input" | "both") {
        errs.push((
            "sessions_scope",
            "scope must be output, input or both".into(),
        ));
    }
    if let Err(msg) =
        rabby_logging::validate_filename_template(&form.sessions_filename_template)
    {
        errs.push(("sessions_filename_template", msg));
    }
    if let Err(msg) =
        rabby_logging::validate_timestamp_template(&form.sessions_timestamp_template)
    {
        errs.push(("sessions_timestamp_template", msg));
    }
    if let Err(msg) = rabby_logging::validate_highlight_default_name(&form.highlight_default_name) {
        errs.push(("highlight_default_name", msg));
    }
    errs
}

/// Default recording toggle for a binding group before any explicit user
/// choice. Built-in / `~/.ssh/config` virtual groups stay off by default even
/// when global default recording is enabled; user groups keep inheriting
/// `logging.sessions.enabled`.
pub fn logging_binding_group_default(form: &LoggingForm, group_id: &str) -> bool {
    if rabby_profile::is_virtual_profile_group(group_id) {
        false
    } else {
        form.sessions_enabled
    }
}

/// Resolved recording toggle for a bound Profile: explicit profile default
/// wins, then explicit group default, then the group fallback.
pub fn logging_binding_profile_default(
    form: &LoggingForm,
    group_id: Option<&str>,
    profile_id: &str,
) -> bool {
    let inherited = match group_id.map(str::trim).filter(|group| !group.is_empty()) {
        Some(group) => form
            .sessions_group_defaults
            .get(group)
            .copied()
            .unwrap_or_else(|| logging_binding_group_default(form, group)),
        None => form.sessions_enabled,
    };
    form.sessions_profile_defaults
        .get(profile_id)
        .copied()
        .unwrap_or(inherited)
}

fn patch_optional_dir(yaml: String, path: &[&str], dir: &str) -> String {
    let dir = dir.trim();
    if dir.is_empty() {
        // `dir: null` deserializes as `None` -> platform default applies.
        patch_yaml_path(&yaml, path, PatchValue::Null)
    } else {
        patch_yaml_path(&yaml, path, PatchValue::Str(dir.to_string()))
    }
}

/// Resolve the effective session-log directory for the open-folder action:
/// configured `logging.sessions.dir` (relative paths anchored under the data
/// root, `~`/`$VAR` expanded) or the default `<log-root>/sessions`.
pub fn logging_dir_target(raw: &str) -> std::path::PathBuf {
    let raw = raw.trim();
    if raw.is_empty() {
        rabby_logging::default_log_root().join("sessions")
    } else {
        rabby_logging::resolve_dir_path(raw)
    }
}

/// Write a [`LoggingForm`] back to `global.yaml` preserving comments.
pub fn patch_logging_form(yaml: &str, form: &LoggingForm) -> String {
    let mut out = yaml.to_string();
    let p = |out: &mut String, path: &[&str], value: PatchValue| {
        *out = patch_yaml_path(out, path, value);
    };
    p(&mut out, &["logging", "level"], PatchValue::Str(form.level.clone()));
    p(
        &mut out,
        &["logging", "timezone"],
        PatchValue::Str(form.timezone.clone()),
    );
    p(
        &mut out,
        &["logging", "terminal_input"],
        PatchValue::Bool(matches!(form.sessions_scope.as_str(), "input" | "both")),
    );
    p(
        &mut out,
        &["logging", "highlights_enabled"],
        PatchValue::Bool(form.highlights_enabled),
    );
    let default_group = form.highlight_default_group.trim();
    if !default_group.is_empty() {
        p(
            &mut out,
            &["logging", "highlight_default_group"],
            PatchValue::Str(default_group.to_string()),
        );
    }
    let default_name = form.highlight_default_name.trim();
    if !default_name.is_empty() {
        p(
            &mut out,
            &["logging", "highlight_default_name"],
            PatchValue::Str(default_name.to_string()),
        );
    }
    p(
        &mut out,
        &["logging", "app", "enabled"],
        PatchValue::Bool(form.app_enabled),
    );
    p(
        &mut out,
        &["logging", "sessions", "feature_enabled"],
        PatchValue::Bool(form.sessions_feature_enabled),
    );
    p(
        &mut out,
        &["logging", "sessions", "enabled"],
        PatchValue::Bool(form.sessions_enabled),
    );
    p(
        &mut out,
        &["logging", "sessions", "format"],
        PatchValue::Str(form.sessions_format.clone()),
    );
    p(
        &mut out,
        &["logging", "sessions", "timestamps"],
        PatchValue::Bool(form.sessions_timestamps),
    );
    p(
        &mut out,
        &["logging", "sessions", "timestamp_template"],
        PatchValue::Str(form.sessions_timestamp_template.trim().to_string()),
    );
    p(
        &mut out,
        &["logging", "sessions", "scope"],
        PatchValue::Str(form.sessions_scope.clone()),
    );
    p(
        &mut out,
        &["logging", "sessions", "skip_empty_lines"],
        PatchValue::Bool(form.sessions_skip_empty_lines),
    );
    p(
        &mut out,
        &["logging", "sessions", "strip_ansi"],
        PatchValue::Bool(form.sessions_strip_ansi),
    );
    p(
        &mut out,
        &["logging", "sessions", "filename_template"],
        PatchValue::Str(form.sessions_filename_template.trim().to_string()),
    );
    p(
        &mut out,
        &["logging", "sessions", "group_dirs"],
        PatchValue::Bool(form.sessions_group_dirs),
    );
    out = patch_optional_dir(out, &["logging", "sessions", "dir"], &form.sessions_dir);
    p(
        &mut out,
        &["logging", "sessions", "rotation", "schedule"],
        PatchValue::Str(form.sessions_schedule.clone()),
    );
    p(
        &mut out,
        &["logging", "sessions", "rotation", "max_size_mb"],
        PatchValue::Int(form.sessions_max_size_mb.trim().parse().unwrap_or(50)),
    );
    p(
        &mut out,
        &["logging", "sessions", "rotation", "max_files"],
        PatchValue::Int(form.sessions_max_files.trim().parse().unwrap_or(20)),
    );
    p(
        &mut out,
        &["logging", "sessions", "rotation", "max_age_days"],
        PatchValue::Int(form.sessions_max_age_days.trim().parse().unwrap_or(30)),
    );
    p(
        &mut out,
        &["logging", "sessions", "rotation", "max_duration_hours"],
        PatchValue::Int(
            form.sessions_max_duration_hours
                .trim()
                .parse()
                .unwrap_or(0),
        ),
    );
    p(
        &mut out,
        &["logging", "sessions", "rotation", "max_lines"],
        PatchValue::Int(form.sessions_max_lines.trim().parse().unwrap_or(0)),
    );
    p(
        &mut out,
        &["logging", "sessions", "rotation", "compress"],
        PatchValue::Bool(form.sessions_compress),
    );
    let group_defaults_yaml = render_bool_map_yaml(&form.sessions_group_defaults);
    p(
        &mut out,
        &["logging", "sessions", "group_defaults"],
        PatchValue::Yaml(group_defaults_yaml),
    );
    let profile_defaults_yaml = render_bool_map_yaml(&form.sessions_profile_defaults);
    p(
        &mut out,
        &["logging", "sessions", "profile_defaults"],
        PatchValue::Yaml(profile_defaults_yaml),
    );
    out
}
