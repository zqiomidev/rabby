//! Pure parsing, validation and comment-preserving patching for the
//! Tabby-style settings UI (`docs/03-profile-spec.md` §5).
//!
//! Everything here is GPUI-free so it can be unit-tested with
//! `--no-default-features`. The GUI only reads parsed values and patches
//! individual fields/lines; comments and unrelated sections of `global.yaml`
//! are never regenerated from scratch.

use serde_yaml::Value;

use crate::keymap::{parse_key_combo, ModifierState};

/// Editable form for `global.logging` (docs/08 §4). Strings keep raw user
/// input so invalid numbers can show inline errors before saving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingForm {
    pub level: String,
    pub timezone: String,
    pub terminal_input: bool,
    pub environment: bool,
    pub app_enabled: bool,
    pub sessions_enabled: bool,
    pub sessions_format: String,
    pub sessions_timestamps: bool,
    pub sessions_dir: String,
    pub sessions_schedule: String,
    pub sessions_max_size_mb: String,
    pub sessions_max_files: String,
    pub sessions_max_age_days: String,
    pub sessions_compress: bool,
    pub highlights_enabled: bool,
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
            environment: false,
            app_enabled: true,
            sessions_enabled: false,
            sessions_format: "raw".into(),
            sessions_timestamps: true,
            sessions_dir: String::new(),
            sessions_schedule: "daily".into(),
            sessions_max_size_mb: "50".into(),
            sessions_max_files: "20".into(),
            sessions_max_age_days: "30".into(),
            sessions_compress: false,
            highlights_enabled: true,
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
        environment: yaml_bool(logging, "environment", false),
        highlights_enabled: yaml_bool(logging, "highlights_enabled", true),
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
        form.sessions_enabled = yaml_bool(sessions, "enabled", false);
        form.sessions_format = yaml_str(sessions, "format").to_string();
        form.sessions_timestamps = yaml_bool(sessions, "timestamps", true);
        form.sessions_dir = yaml_str(sessions, "dir").to_string();
        form.sessions_group_defaults = yaml_bool_map(sessions.get("group_defaults"));
        form.sessions_profile_defaults = yaml_bool_map(sessions.get("profile_defaults"));
    }
    if form.sessions_format.is_empty() {
        form.sessions_format = "raw".into();
    }
    if let Some(rot) = sess_rot {
        form.sessions_schedule = yaml_str(rot, "schedule").to_string();
        form.sessions_max_size_mb = yaml_num(rot, "max_size_mb", 50);
        form.sessions_max_files = yaml_num(rot, "max_files", 20);
        form.sessions_max_age_days = yaml_num(rot, "max_age_days", 30);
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
    if !form.sessions_dir.trim().is_empty()
        && dotterm_logging::validate_log_dir(form.sessions_dir.trim()).is_err()
    {
        errs.push(("dir", "invalid directory".into()));
    }
    errs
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
        PatchValue::Bool(form.terminal_input),
    );
    p(
        &mut out,
        &["logging", "environment"],
        PatchValue::Bool(form.environment),
    );
    p(
        &mut out,
        &["logging", "highlights_enabled"],
        PatchValue::Bool(form.highlights_enabled),
    );
    p(
        &mut out,
        &["logging", "app", "enabled"],
        PatchValue::Bool(form.app_enabled),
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

/// Serialize a string -> bool override map as a YAML block (empty object when empty).
pub fn render_bool_map_yaml(map: &std::collections::BTreeMap<String, bool>) -> String {
    if map.is_empty() {
        "{}".to_string()
    } else {
        serde_yaml::to_string(map).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Serialize `logging.highlights` (default group rules) as a YAML block.
pub fn render_highlight_rules_yaml(rules: &[dotterm_logging::HighlightRule]) -> String {
    serde_yaml::to_string(rules).unwrap_or_else(|_| "[]".to_string())
}

/// Serialize `logging.highlight_groups` as a YAML block.
pub fn render_highlight_groups_yaml(
    groups: &std::collections::BTreeMap<String, dotterm_logging::HighlightGroupConfig>,
) -> String {
    if groups.is_empty() {
        return "{}".to_string();
    }
    serde_yaml::to_string(groups).unwrap_or_else(|_| "{}".to_string())
}

pub const DEFAULT_MCP_BIND: &str = "127.0.0.1:8787";
pub const DEFAULT_MCP_HTTP_ALLOW: &[&str] = &["127.0.0.1/32", "::1/128"];

/// Split an `IP:PORT` bind string into editable host and port fields.
pub fn split_mcp_bind(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, tail)) = rest.split_once("]:") {
            return (format!("[{host}]"), tail.to_string());
        }
    }
    if let Some((host, port)) = raw.rsplit_once(':') {
        if !host.contains(':') {
            return (host.to_string(), port.to_string());
        }
    }
    (raw.to_string(), String::new())
}

/// Combine edited host/port fields into the `mcp_server.http.bind` value.
pub fn join_mcp_bind(ip: &str, port: &str) -> String {
    let ip = ip.trim();
    let port = port.trim();
    if ip.is_empty() && port.is_empty() {
        return String::new();
    }
    if ip.contains(':') && !ip.starts_with('[') {
        format!("[{ip}]:{port}")
    } else if port.is_empty() {
        ip.to_string()
    } else {
        format!("{ip}:{port}")
    }
}

/// Mask an MCP token showing only the first/last 4 characters.
pub fn masked_mcp_token(token: &str) -> String {
    let trimmed = token.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().rev().take(4).collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}••••••••{tail}")
}

/// Build the copy-ready Streamable HTTP MCP client JSON configuration
/// (`mcpServers` format).
pub fn mcp_install_config_json(bind: &str, token: &str) -> String {
    let url = format!("http://{}/mcp", bind.trim());
    let value = serde_json::json!({
        "mcpServers": {
            "dotterm": {
                "type": "http",
                "url": url,
                "headers": {
                    "Authorization": format!("Bearer {}", token.trim()),
                }
            }
        }
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// Build the copy-ready stdio MCP client JSON configuration (`mcpServers`
/// format). The external MCP host launches `dotterm mcp` as a child process;
/// no token, bind address or listener is involved.
pub fn mcp_stdio_config_json() -> String {
    let value = serde_json::json!({
        "mcpServers": {
            "dotterm": {
                "command": "dotterm",
                "args": ["mcp"]
            }
        }
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// Tool permission groups, covering all 16 canonical MCP operations
/// (`crates/profile/src/operations.rs`). Each group is toggled as a single
/// switch in the GUI instead of per-tool allow/deny lists.
///
/// Order is stable and used as the group index in [`McpForm::tool_groups`].
pub const MCP_TOOL_GROUPS: &[McpToolGroup] = &[
    McpToolGroup {
        id: "session",
        label_key: "settings.mcp.groups.session",
        desc_key: "settings.mcp.groups.session_desc",
        tools: &[
            "terminal_status",
            "session_open",
            "session_list",
            "session_focus",
            "session_reconnect",
            "session_close",
            "session_resize",
            "session_snapshot",
            "session_wait",
            "session_logging",
        ],
    },
    McpToolGroup {
        id: "input",
        label_key: "settings.mcp.groups.input",
        desc_key: "settings.mcp.groups.input_desc",
        tools: &["session_input", "command_run"],
    },
    McpToolGroup {
        id: "config_read",
        label_key: "settings.mcp.groups.config_read",
        desc_key: "settings.mcp.groups.config_read_desc",
        tools: &["profile_list", "profile_show", "profile_validate"],
    },
    McpToolGroup {
        id: "config_write",
        label_key: "settings.mcp.groups.config_write",
        desc_key: "settings.mcp.groups.config_write_desc",
        tools: &["profile_save"],
    },
];

/// One tool-permission group (switch in the GUI, expanded to tool names in
/// `mcp_server.permissions.tools.allow` / `deny`).
#[derive(Debug, Clone, Copy)]
pub struct McpToolGroup {
    pub id: &'static str,
    pub label_key: &'static str,
    pub desc_key: &'static str,
    pub tools: &'static [&'static str],
}

/// Derive per-group switch states from a parsed `McpSettingsData` permissions
/// policy. A group is "on" when every tool in the group is allowed by the
/// effective policy; this mirrors `PermissionPolicy::check` precedence
/// (deny > non-empty allow whitelist > default).
pub fn mcp_group_states(data: &McpSettingsData) -> Vec<bool> {
    let allow = &data.permissions.tools_allow;
    let deny = &data.permissions.tools_deny;
    let allow_active = allow.iter().any(|e| !e.trim().is_empty());
    MCP_TOOL_GROUPS
        .iter()
        .map(|group| {
            group.tools.iter().all(|tool| {
                let matches = |list: &[String]| {
                    list.iter().any(|entry| {
                        dotterm_profile::find_operation(entry)
                            .is_some_and(|op| op.tool == *tool)
                    })
                };
                if matches(deny) {
                    return false;
                }
                if allow_active {
                    matches(allow)
                } else {
                    !data.permissions.default_deny
                }
            })
        })
        .collect()
}

pub const DEFAULT_MCP_MAX_BODY_BYTES: u64 = 2 * 1024 * 1024;
pub const MIN_MCP_MAX_BODY_BYTES: u64 = 1024;
pub const MAX_MCP_MAX_BODY_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_MCP_MAX_CONCURRENT_REQUESTS: u32 = 32;
pub const MIN_MCP_MAX_CONCURRENT_REQUESTS: u32 = 1;
pub const MAX_MCP_MAX_CONCURRENT_REQUESTS: u32 = 1024;
pub const DEFAULT_MCP_REQUEST_TIMEOUT_MS: u64 = 120_000;
pub const MIN_MCP_REQUEST_TIMEOUT_MS: u64 = 1_000;
pub const MAX_MCP_REQUEST_TIMEOUT_MS: u64 = 600_000;
pub const DEFAULT_MCP_RATE_LIMIT_PER_MINUTE: u32 = 0;
pub const MAX_MCP_RATE_LIMIT_PER_MINUTE: u32 = 60_000;

/// `app.theme_mode` selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeModePref {
    /// Key absent: keep using `app.theme` directly (legacy behaviour).
    #[default]
    Unset,
    Auto,
    Dark,
    Light,
}

impl ThemeModePref {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> Option<&'static str> {
        match self {
            Self::Unset => None,
            Self::Auto => Some("auto"),
            Self::Dark => Some("dark"),
            Self::Light => Some("light"),
        }
    }
}

/// `app.density`: UI spacing preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiDensity {
    #[default]
    Compact,
    Cozy,
    Comfortable,
}

impl UiDensity {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "compact" => Some(Self::Compact),
            "cozy" => Some(Self::Cozy),
            "comfortable" => Some(Self::Comfortable),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Cozy => "cozy",
            Self::Comfortable => "comfortable",
        }
    }

    /// Default terminal inner padding (logical px) when a Profile does not set
    /// `appearance.padding`. `compact` keeps the historical 12px default.
    pub fn terminal_padding(self) -> f32 {
        match self {
            Self::Compact => 12.0,
            Self::Cozy => 16.0,
            Self::Comfortable => 20.0,
        }
    }

    /// Vertical spacing used by the settings pages.
    pub fn settings_gap(self) -> f32 {
        match self {
            Self::Compact => 12.0,
            Self::Cozy => 16.0,
            Self::Comfortable => 20.0,
        }
    }

    /// Height of a settings navigation item.
    pub fn nav_item_height(self) -> f32 {
        match self {
            Self::Compact => 34.0,
            Self::Cozy => 38.0,
            Self::Comfortable => 42.0,
        }
    }
}

/// `terminal.right_click` behaviour on the GUI terminal surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightClickMode {
    Off,
    #[default]
    Menu,
    Paste,
    Clipboard,
}

impl RightClickMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "menu" => Some(Self::Menu),
            "paste" => Some(Self::Paste),
            "clipboard" => Some(Self::Clipboard),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Menu => "menu",
            Self::Paste => "paste",
            Self::Clipboard => "clipboard",
        }
    }
}

/// Terminal cursor shape preference (`terminal.cursor_shape`); mirrors the
/// Profile schema values `block | beam | underline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShapePref {
    #[default]
    Block,
    Beam,
    Underline,
}

impl CursorShapePref {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "block" => Some(Self::Block),
            "beam" | "bar" => Some(Self::Beam),
            "underline" => Some(Self::Underline),
            _ => None,
        }
    }

    pub fn as_yaml(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Beam => "beam",
            Self::Underline => "underline",
        }
    }
}

/// GUI-consumed terminal defaults from the global `terminal` section.
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalUiSettings {
    pub copy_on_select: bool,
    pub right_click: RightClickMode,
    pub paste_on_middle_click: bool,
    pub scroll_on_input: bool,
    pub scroll_on_output: bool,
    pub cursor_shape: CursorShapePref,
    pub cursor_blink: bool,
}

impl Default for TerminalUiSettings {
    fn default() -> Self {
        Self {
            copy_on_select: false,
            right_click: RightClickMode::Menu,
            paste_on_middle_click: false,
            scroll_on_input: true,
            scroll_on_output: true,
            cursor_shape: CursorShapePref::Block,
            cursor_blink: true,
        }
    }
}

/// Default sandbox limits for in-Core WASM plugins (`plugins.wasm`).
pub const DEFAULT_WASM_TIMEOUT_MS: u64 = 5_000;
pub const MIN_WASM_TIMEOUT_MS: u64 = 100;
pub const MAX_WASM_TIMEOUT_MS: u64 = 60_000;
pub const DEFAULT_WASM_MAX_MEMORY_MIB: u64 = 16;
pub const MIN_WASM_MAX_MEMORY_MIB: u64 = 1;
pub const MAX_WASM_MAX_MEMORY_MIB: u64 = 64;
pub const DEFAULT_WASM_MAX_MEMORY_BYTES: u64 =
    DEFAULT_WASM_MAX_MEMORY_MIB * 1024 * 1024;
pub const MIN_WASM_MAX_MEMORY_BYTES: u64 = MIN_WASM_MAX_MEMORY_MIB * 1024 * 1024;
pub const MAX_WASM_MAX_MEMORY_BYTES: u64 = MAX_WASM_MAX_MEMORY_MIB * 1024 * 1024;
pub const DEFAULT_WASM_MAX_FUEL: u64 = 500_000_000;
pub const MIN_WASM_MAX_FUEL: u64 = 1_000;
pub const MAX_WASM_MAX_FUEL: u64 = 10_000_000_000;

/// Effective WASM default limits shown on the Plugins page (built-in defaults
/// when `plugins.wasm.*` is omitted or invalid).
#[derive(Debug, Clone, PartialEq)]
pub struct WasmDefaults {
    pub timeout_ms: u64,
    pub max_memory_bytes: u64,
    pub max_fuel: u64,
}

impl Default for WasmDefaults {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_WASM_TIMEOUT_MS,
            max_memory_bytes: DEFAULT_WASM_MAX_MEMORY_BYTES,
            max_fuel: DEFAULT_WASM_MAX_FUEL,
        }
    }
}

pub fn parse_wasm_memory_mib(raw: &str) -> Option<u64> {
    let mib: f64 = raw.trim().parse().ok()?;
    if !mib.is_finite() {
        return None;
    }
    let bytes = (mib * 1024.0 * 1024.0).round();
    if bytes < MIN_WASM_MAX_MEMORY_BYTES as f64 || bytes > MAX_WASM_MAX_MEMORY_BYTES as f64 {
        return None;
    }
    Some(bytes as u64)
}

pub fn format_wasm_memory_mib(bytes: u64) -> String {
    let mib = bytes as f64 / (1024.0 * 1024.0);
    if (mib - mib.round()).abs() < 1e-9 {
        format!("{mib:.0}")
    } else {
        let text = format!("{mib:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Default overall UI zoom (`app.ui_scale`, 115%). Missing/invalid values
/// fall back to this default.
pub const DEFAULT_UI_SCALE: f32 = 1.15;

/// Extra global settings not covered by `workspace_config::GuiSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraSettings {
    pub theme_light: Option<String>,
    pub theme_mode: ThemeModePref,
    pub reduce_motion: bool,
    pub density: UiDensity,
    /// `app.ui_scale` zoom factor (1.0 standard, up to 1.5; default 1.15).
    pub ui_scale: f32,
    pub terminal: TerminalUiSettings,
    pub wasm_defaults: WasmDefaults,
}

impl Default for ExtraSettings {
    fn default() -> Self {
        Self {
            theme_light: None,
            theme_mode: ThemeModePref::Unset,
            reduce_motion: false,
            density: UiDensity::Compact,
            ui_scale: DEFAULT_UI_SCALE,
            terminal: TerminalUiSettings::default(),
            wasm_defaults: WasmDefaults::default(),
        }
    }
}

/// Parse `plugins.wasm` defaults from a `global.yaml` document. Missing or
/// out-of-range values keep the built-in defaults.
pub fn parse_wasm_defaults(yaml: &str) -> WasmDefaults {
    let mut out = WasmDefaults::default();
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return out;
    };
    let Some(wasm) = value.get("plugins").and_then(|plugins| plugins.get("wasm")) else {
        return out;
    };
    if let Some(v) = wasm.get("timeout_ms").and_then(Value::as_u64) {
        if (MIN_WASM_TIMEOUT_MS..=MAX_WASM_TIMEOUT_MS).contains(&v) {
            out.timeout_ms = v;
        }
    }
    if let Some(v) = wasm.get("max_memory_bytes").and_then(Value::as_u64) {
        if (MIN_WASM_MAX_MEMORY_BYTES..=MAX_WASM_MAX_MEMORY_BYTES).contains(&v) {
            out.max_memory_bytes = v;
        }
    }
    if let Some(v) = wasm.get("max_fuel").and_then(Value::as_u64) {
        if (MIN_WASM_MAX_FUEL..=MAX_WASM_MAX_FUEL).contains(&v) {
            out.max_fuel = v;
        }
    }
    out
}

/// Parse the additive app/terminal fields from a `global.yaml` document.
pub fn parse_extra_settings(yaml: &str) -> ExtraSettings {
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return ExtraSettings::default();
    };
    let mut extra = ExtraSettings::default();
    if let Some(app) = value.get("app") {
        extra.theme_light = app
            .get("theme_light")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        extra.theme_mode = app
            .get("theme_mode")
            .and_then(Value::as_str)
            .and_then(ThemeModePref::parse)
            .unwrap_or_default();
        extra.reduce_motion = app
            .get("reduce_motion")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.density = app
            .get("density")
            .and_then(Value::as_str)
            .and_then(UiDensity::parse)
            .unwrap_or_default();
        extra.ui_scale = app
            .get("ui_scale")
            .and_then(Value::as_f64)
            .filter(|scale| (1.0..=1.5).contains(scale))
            .map(|scale| scale as f32)
            .unwrap_or(DEFAULT_UI_SCALE);
    }
    if let Some(terminal) = value.get("terminal") {
        extra.terminal.copy_on_select = terminal
            .get("copy_on_select")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.terminal.right_click = terminal
            .get("right_click")
            .and_then(Value::as_str)
            .and_then(RightClickMode::parse)
            .unwrap_or_default();
        extra.terminal.paste_on_middle_click = terminal
            .get("paste_on_middle_click")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        extra.terminal.scroll_on_input = terminal
            .get("scroll_on_input")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.scroll_on_output = terminal
            .get("scroll_on_output")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        extra.terminal.cursor_shape = terminal
            .get("cursor_shape")
            .and_then(Value::as_str)
            .and_then(CursorShapePref::parse)
            .unwrap_or_default();
        extra.terminal.cursor_blink = terminal
            .get("cursor_blink")
            .and_then(Value::as_bool)
            .unwrap_or(true);
    }
    extra.wasm_defaults = parse_wasm_defaults(yaml);
    extra
}

// ---------------------------------------------------------------------------
// MCP Server settings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Default)]
pub struct McpAccessData {
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    pub trusted_proxies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpLimitsData {
    pub max_body_bytes: u64,
    pub max_concurrent_requests: u32,
    pub request_timeout_ms: u64,
    pub rate_limit_per_minute: u32,
}

impl Default for McpLimitsData {
    fn default() -> Self {
        Self {
            max_body_bytes: DEFAULT_MCP_MAX_BODY_BYTES,
            max_concurrent_requests: DEFAULT_MCP_MAX_CONCURRENT_REQUESTS,
            request_timeout_ms: DEFAULT_MCP_REQUEST_TIMEOUT_MS,
            rate_limit_per_minute: DEFAULT_MCP_RATE_LIMIT_PER_MINUTE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct McpPermissionsData {
    /// `permissions.default: deny` when true; default is `allow`.
    pub default_deny: bool,
    pub tools_allow: Vec<String>,
    pub tools_deny: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpSettingsData {
    pub enabled: bool,
    pub stdio: bool,
    pub streamable_http: bool,
    pub auto_start: bool,
    pub bind: String,
    pub allow_non_loopback: bool,
    /// `secret://...` reference only; never a plaintext token.
    pub token_secret: Option<String>,
    pub access: McpAccessData,
    pub limits: McpLimitsData,
    pub permissions: McpPermissionsData,
    /// Per-profile-group session permission overrides (`mcp_server.session_access.groups`).
    pub session_groups: std::collections::BTreeMap<String, bool>,
    /// Per-profile session permission overrides (`mcp_server.session_access.profiles`).
    pub session_profiles: std::collections::BTreeMap<String, bool>,
    /// Whether MCP tools may control ungrouped/temporary sessions.
    pub allow_temporary_sessions: bool,
}

impl Default for McpSettingsData {
    fn default() -> Self {
        Self {
            enabled: true,
            stdio: true,
            streamable_http: false,
            auto_start: false,
            bind: DEFAULT_MCP_BIND.to_string(),
            allow_non_loopback: false,
            token_secret: None,
            access: McpAccessData::default(),
            limits: McpLimitsData::default(),
            permissions: McpPermissionsData::default(),
            session_groups: std::collections::BTreeMap::new(),
            session_profiles: std::collections::BTreeMap::new(),
            allow_temporary_sessions: false,
        }
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Parse `mcp_server` from a `global.yaml` document, applying schema defaults
/// for missing fields.
pub fn parse_mcp_settings(yaml: &str) -> McpSettingsData {
    let mut data = McpSettingsData::default();
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return data;
    };
    let Some(mcp) = value.get("mcp_server").filter(|v| v.is_mapping()) else {
        return data;
    };
    if let Some(enabled) = mcp.get("enabled").and_then(Value::as_bool) {
        data.enabled = enabled;
    }
    if let Some(transports) = mcp.get("transports").and_then(Value::as_sequence) {
        if !transports.is_empty() {
            let names: Vec<&str> = transports.iter().filter_map(Value::as_str).collect();
            data.stdio = names.iter().any(|n| *n == "stdio");
            data.streamable_http = names
                .iter()
                .any(|n| *n == "streamable-http" || *n == "streamable_http");
        }
    }
    if let Some(http) = mcp.get("http") {
        if let Some(auto) = http.get("auto_start").and_then(Value::as_bool) {
            data.auto_start = auto;
        }
        if let Some(allow) = http.get("allow_non_loopback").and_then(Value::as_bool) {
            data.allow_non_loopback = allow;
        }
        if let Some(bind) = http
            .get("bind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            data.bind = bind.to_string();
        }
        if let Some(token) = http
            .get("auth")
            .and_then(|a| a.get("token_secret"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            data.token_secret = Some(token.to_string());
        }
        if let Some(access) = http.get("access") {
            data.access.allow = string_list(access.get("allow"));
            data.access.deny = string_list(access.get("deny"));
            data.access.allowed_hosts = string_list(access.get("allowed_hosts"));
            data.access.allowed_origins = string_list(access.get("allowed_origins"));
            data.access.trusted_proxies = string_list(access.get("trusted_proxies"));
        }
        if let Some(limits) = http.get("limits") {
            if let Some(v) = limits.get("max_body_bytes").and_then(Value::as_u64) {
                data.limits.max_body_bytes = v;
            }
            if let Some(v) = limits
                .get("max_concurrent_requests")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
            {
                data.limits.max_concurrent_requests = v;
            }
            if let Some(v) = limits.get("request_timeout_ms").and_then(Value::as_u64) {
                data.limits.request_timeout_ms = v;
            }
            if let Some(v) = limits
                .get("rate_limit_per_minute")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
            {
                data.limits.rate_limit_per_minute = v;
            }
        }
    }
    if let Some(permissions) = mcp.get("permissions") {
        data.permissions.default_deny = permissions
            .get("default")
            .and_then(Value::as_str)
            .is_some_and(|d| d.eq_ignore_ascii_case("deny"));
        if let Some(tools) = permissions.get("tools") {
            data.permissions.tools_allow = string_list(tools.get("allow"));
            data.permissions.tools_deny = string_list(tools.get("deny"));
        }
    }
    if let Some(access) = mcp.get("session_access") {
        data.allow_temporary_sessions = access
            .get("allow_temporary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(groups) = access.get("groups").and_then(Value::as_mapping) {
            for (key, value) in groups {
                if let (Some(id), Some(allowed)) = (key.as_str(), value.as_bool()) {
                    let id = id.trim();
                    if !id.is_empty() {
                        data.session_groups.insert(id.to_string(), allowed);
                    }
                }
            }
        }
        if let Some(profiles) = access.get("profiles").and_then(Value::as_mapping) {
            for (key, value) in profiles {
                if let (Some(id), Some(allowed)) = (key.as_str(), value.as_bool()) {
                    let id = id.trim();
                    if !id.is_empty() {
                        data.session_profiles.insert(id.to_string(), allowed);
                    }
                }
            }
        }
    }
    data
}

/// Editable text buffers for the MCP form (avoids re-patching while typing).
#[derive(Debug, Clone, PartialEq)]
pub struct McpForm {
    pub enabled: bool,
    pub stdio: bool,
    pub streamable_http: bool,
    pub auto_start: bool,
    pub bind: String,
    pub allow_non_loopback: bool,
    pub token_secret: String,
    pub access_allow: String,
    pub access_deny: String,
    pub allowed_hosts: String,
    pub allowed_origins: String,
    pub trusted_proxies: String,
    pub max_body_bytes: String,
    pub max_concurrent_requests: String,
    pub request_timeout_ms: String,
    pub rate_limit_per_minute: String,
    /// One switch per entry in `MCP_TOOL_GROUPS`.
    pub tool_groups: Vec<bool>,
    /// Per-profile-group session permission overrides; missing = allowed.
    pub session_groups: std::collections::BTreeMap<String, bool>,
    /// Per-profile session permission overrides; missing = follow group.
    pub session_profiles: std::collections::BTreeMap<String, bool>,
    /// Whether ungrouped/temporary sessions are allowed (default false).
    pub allow_temporary_sessions: bool,
}

impl Default for McpForm {
    fn default() -> Self {
        Self::from_data(&McpSettingsData::default())
    }
}

impl McpForm {
    pub fn from_data(data: &McpSettingsData) -> Self {
        Self {
            enabled: data.enabled,
            stdio: data.stdio,
            streamable_http: data.streamable_http,
            auto_start: data.auto_start,
            bind: data.bind.clone(),
            allow_non_loopback: data.allow_non_loopback,
            token_secret: data.token_secret.clone().unwrap_or_default(),
            access_allow: list_to_text(&data.access.allow),
            access_deny: list_to_text(&data.access.deny),
            allowed_hosts: list_to_text(&data.access.allowed_hosts),
            allowed_origins: list_to_text(&data.access.allowed_origins),
            trusted_proxies: list_to_text(&data.access.trusted_proxies),
            max_body_bytes: data.limits.max_body_bytes.to_string(),
            max_concurrent_requests: data.limits.max_concurrent_requests.to_string(),
            request_timeout_ms: data.limits.request_timeout_ms.to_string(),
            rate_limit_per_minute: data.limits.rate_limit_per_minute.to_string(),
            tool_groups: mcp_group_states(data),
            session_groups: data.session_groups.clone(),
            session_profiles: data.session_profiles.clone(),
            allow_temporary_sessions: data.allow_temporary_sessions,
        }
    }
}

/// One validation problem (field path + stable code + offending/range detail).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpIssue {
    pub field: &'static str,
    pub code: &'static str,
    pub detail: String,
}

fn issue(field: &'static str, code: &'static str, detail: impl Into<String>) -> McpIssue {
    McpIssue { field, code, detail: detail.into() }
}

fn parse_number<T: std::str::FromStr>(raw: &str, default: T, field: &'static str, issues: &mut Vec<McpIssue>) -> T {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default;
    }
    match trimmed.parse::<T>() {
        Ok(v) => v,
        Err(_) => {
            issues.push(issue(field, "invalid_number", trimmed.to_string()));
            default
        }
    }
}

/// Convert form buffers into settings data plus local validation issues.
fn mcp_data_from_form(form: &McpForm) -> (McpSettingsData, Vec<McpIssue>) {
    let mut issues = Vec::new();
    let max_body_bytes = parse_number(
        &form.max_body_bytes,
        DEFAULT_MCP_MAX_BODY_BYTES,
        "limits.max_body_bytes",
        &mut issues,
    );
    let max_concurrent_requests = parse_number(
        &form.max_concurrent_requests,
        DEFAULT_MCP_MAX_CONCURRENT_REQUESTS,
        "limits.max_concurrent_requests",
        &mut issues,
    );
    let request_timeout_ms = parse_number(
        &form.request_timeout_ms,
        DEFAULT_MCP_REQUEST_TIMEOUT_MS,
        "limits.request_timeout_ms",
        &mut issues,
    );
    let rate_limit_per_minute = parse_number(
        &form.rate_limit_per_minute,
        DEFAULT_MCP_RATE_LIMIT_PER_MINUTE,
        "limits.rate_limit_per_minute",
        &mut issues,
    );
    let token = form.token_secret.trim();
    // Group switches replace the per-tool allow/deny text boxes. Default allow,
    // and deny exactly the tools belonging to disabled groups.
    let disabled_tools = mcp_disabled_tools(&form.tool_groups);
    let data = McpSettingsData {
        enabled: form.enabled,
        stdio: form.stdio,
        streamable_http: form.streamable_http,
        auto_start: form.auto_start,
        bind: form.bind.trim().to_string(),
        allow_non_loopback: form.allow_non_loopback,
        token_secret: if token.is_empty() { None } else { Some(token.to_string()) },
        access: McpAccessData {
            allow: text_to_list(&form.access_allow),
            deny: text_to_list(&form.access_deny),
            allowed_hosts: text_to_list(&form.allowed_hosts),
            allowed_origins: text_to_list(&form.allowed_origins),
            trusted_proxies: text_to_list(&form.trusted_proxies),
        },
        limits: McpLimitsData {
            max_body_bytes,
            max_concurrent_requests,
            request_timeout_ms,
            rate_limit_per_minute,
        },
        permissions: McpPermissionsData {
            default_deny: false,
            tools_allow: Vec::new(),
            tools_deny: disabled_tools,
        },
        session_groups: form.session_groups.clone(),
        session_profiles: form.session_profiles.clone(),
        allow_temporary_sessions: form.allow_temporary_sessions,
    };
    issues.extend(validate_mcp_data(&data));
    (data, issues)
}

/// Convert form buffers into validated settings data.
pub fn parse_mcp_form(form: &McpForm) -> Result<McpSettingsData, Vec<McpIssue>> {
    let (data, issues) = mcp_data_from_form(form);
    if issues.is_empty() {
        Ok(data)
    } else {
        Err(issues)
    }
}

/// Tools belonging to disabled groups (written to `permissions.tools.deny`).
fn mcp_disabled_tools(tool_groups: &[bool]) -> Vec<String> {
    MCP_TOOL_GROUPS
        .iter()
        .zip(tool_groups.iter())
        .filter(|(_, on)| !**on)
        .flat_map(|(group, _)| group.tools.iter().map(|s| (*s).to_string()))
        .collect()
}

/// Validation candidate for the "启用 MCP 服务" switch. Enabling turns on
/// `enabled`, keeps both `stdio` and `streamable-http` transports, enables
/// `http.auto_start` and reuses the form token when it is valid (or swaps in
/// `fresh_token` so enabling can never fail token validation). Disabling only
/// clears `enabled` and `auto_start`, leaving transports and token untouched.
pub fn mcp_service_toggle_candidate(
    yaml: &str,
    form: &McpForm,
    enabled: bool,
    fresh_token: &str,
) -> (
    McpForm,
    Option<String>,
    Result<McpSettingsData, Vec<McpIssue>>,
) {
    let mut candidate = McpForm::from_data(&parse_mcp_settings(yaml));
    let mut generated = None;
    if enabled {
        candidate.enabled = true;
        candidate.stdio = true;
        candidate.streamable_http = true;
        candidate.auto_start = true;
        let current = form.token_secret.trim();
        if dotterm_profile::is_valid_mcp_token(current) {
            candidate.token_secret = current.to_string();
        } else {
            let token = fresh_token.trim().to_string();
            candidate.token_secret = token.clone();
            generated = Some(token);
        }
    } else {
        candidate.enabled = false;
        candidate.auto_start = false;
    }
    let parsed = parse_mcp_form(&candidate);
    (candidate, generated, parsed)
}

/// Validation candidate for an immediate single-field edit (access list /
/// limit / tool groups / session binding): persisted document plus exactly
/// one overridden form field. Returns parsed data even when unrelated
/// persisted fields have issues so callers can filter by the edited field.
pub fn mcp_field_candidate(
    yaml: &str,
    apply: impl FnOnce(&mut McpForm),
) -> (McpSettingsData, Vec<McpIssue>) {
    let mut candidate = McpForm::from_data(&parse_mcp_settings(yaml));
    apply(&mut candidate);
    mcp_data_from_form(&candidate)
}

/// Validate MCP settings locally (mirrors `crates/profile` / docs/03 §12.1).
pub fn validate_mcp_data(data: &McpSettingsData) -> Vec<McpIssue> {
    let mut issues = Vec::new();
    if !data.stdio && !data.streamable_http {
        issues.push(issue("transports", "transport_required", String::new()));
    }
    let bind_addr = parse_bind_addr(&data.bind);
    if bind_addr.is_none() {
        issues.push(issue("bind", "invalid_bind", data.bind.clone()));
    }
    if let Some(token) = data.token_secret.as_deref() {
        if !dotterm_profile::is_valid_mcp_token(token) {
            // Never echo the offending value: it may be a pasted plaintext
            // token and must not leak into UI errors/logs.
            issues.push(issue("token_secret", "invalid_secret_ref", String::new()));
        }
    }
    let token_valid = data
        .token_secret
        .as_deref()
        .is_some_and(dotterm_profile::is_valid_mcp_token);
    if data.streamable_http && !token_valid {
        issues.push(issue("token_secret", "http_token_required", String::new()));
    }
    if data.auto_start {
        if !data.enabled {
            issues.push(issue("auto_start", "auto_start_requires_enabled", String::new()));
        }
        if !data.streamable_http {
            issues.push(issue(
                "auto_start",
                "auto_start_requires_transport",
                String::new(),
            ));
        }
        if !token_valid {
            issues.push(issue("auto_start", "auto_start_requires_token", String::new()));
        }
    }
    if let Some(addr) = bind_addr {
        if !addr.ip().is_loopback() && (!data.allow_non_loopback || !token_valid) {
            issues.push(issue("bind", "non_loopback", data.bind.clone()));
        }
    }
    for (field, entries) in [
        ("access.allow", &data.access.allow),
        ("access.deny", &data.access.deny),
        ("access.trusted_proxies", &data.access.trusted_proxies),
    ] {
        for entry in entries {
            if parse_ip_cidr(entry).is_none() {
                issues.push(issue(field, "invalid_access_rule", entry.clone()));
            }
        }
    }
    for entry in &data.access.allowed_hosts {
        if !is_valid_host_entry(entry) {
            issues.push(issue("access.allowed_hosts", "invalid_access_rule", entry.clone()));
        }
    }
    for entry in &data.access.allowed_origins {
        if !is_valid_origin_entry(entry) {
            issues.push(issue("access.allowed_origins", "invalid_access_rule", entry.clone()));
        }
    }
    if !(MIN_MCP_MAX_BODY_BYTES..=MAX_MCP_MAX_BODY_BYTES).contains(&data.limits.max_body_bytes) {
        issues.push(issue("limits.max_body_bytes", "out_of_range", "1024–16777216"));
    }
    if !(MIN_MCP_MAX_CONCURRENT_REQUESTS..=MAX_MCP_MAX_CONCURRENT_REQUESTS)
        .contains(&data.limits.max_concurrent_requests)
    {
        issues.push(issue("limits.max_concurrent_requests", "out_of_range", "1–1024"));
    }
    if !(MIN_MCP_REQUEST_TIMEOUT_MS..=MAX_MCP_REQUEST_TIMEOUT_MS).contains(&data.limits.request_timeout_ms) {
        issues.push(issue("limits.request_timeout_ms", "out_of_range", "1000–600000"));
    }
    if data.limits.rate_limit_per_minute > MAX_MCP_RATE_LIMIT_PER_MINUTE {
        issues.push(issue("limits.rate_limit_per_minute", "out_of_range", "0–60000"));
    }
    issues
}

fn parse_bind_addr(raw: &str) -> Option<std::net::SocketAddr> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let addr: std::net::SocketAddr = raw.parse().ok()?;
    (addr.port() != 0).then_some(addr)
}

/// Which MCP settings tab owns a local validation issue (`McpIssue.field`).
/// Tab ids match `McpTab::id()` in `gpu_app/settings.rs` and the locale keys.
pub fn mcp_tab_for_issue_field(field: &str) -> &'static str {
    match field {
        "enabled" | "bind" | "allow_non_loopback" | "token_secret" => "basic",
        "access.allow"
        | "access.deny"
        | "access.allowed_hosts"
        | "access.allowed_origins"
        | "access.trusted_proxies"
        | "limits.max_body_bytes"
        | "limits.max_concurrent_requests"
        | "limits.request_timeout_ms"
        | "limits.rate_limit_per_minute"
        | "permissions.default"
        | "permissions.tools_allow"
        | "permissions.tools_deny"
        | "permissions" => "access",
        "session_access" | "session_access.groups" | "session_access.profiles"
        | "session_access.allow_temporary" => "sessions",
        _ => "basic",
    }
}

/// Map a Core Profile diagnostic JSON pointer under `/mcp_server` to the
/// canonical form field key used for inline errors and tab switching.
pub fn mcp_issue_field_for_pointer(pointer: &str) -> Option<&'static str> {
    let p = pointer;
    let matches_path = |path: &str| p == path || p.starts_with(&format!("{path}/"));
    if matches_path("/mcp_server/enabled") {
        return Some("enabled");
    }
    if matches_path("/mcp_server/transports") {
        return Some("transports");
    }
    if matches_path("/mcp_server/http/auto_start") {
        return Some("auto_start");
    }
    if matches_path("/mcp_server/http/bind") || matches_path("/mcp_server/http/allow_non_loopback") {
        return Some("bind");
    }
    if matches_path("/mcp_server/http/auth/token_secret") {
        return Some("token_secret");
    }
    for (path, field) in [
        ("/mcp_server/http/access/allow", "access.allow"),
        ("/mcp_server/http/access/deny", "access.deny"),
        ("/mcp_server/http/access/allowed_hosts", "access.allowed_hosts"),
        ("/mcp_server/http/access/allowed_origins", "access.allowed_origins"),
        ("/mcp_server/http/access/trusted_proxies", "access.trusted_proxies"),
        ("/mcp_server/http/limits/max_body_bytes", "limits.max_body_bytes"),
        (
            "/mcp_server/http/limits/max_concurrent_requests",
            "limits.max_concurrent_requests",
        ),
        ("/mcp_server/http/limits/request_timeout_ms", "limits.request_timeout_ms"),
        (
            "/mcp_server/http/limits/rate_limit_per_minute",
            "limits.rate_limit_per_minute",
        ),
        ("/mcp_server/permissions/default", "permissions.default"),
        ("/mcp_server/permissions/tools/allow", "permissions.tools_allow"),
        ("/mcp_server/permissions/tools/deny", "permissions.tools_deny"),
        ("/mcp_server/session_access/groups", "session_access.groups"),
        ("/mcp_server/session_access/profiles", "session_access.profiles"),
        ("/mcp_server/session_access/allow_temporary", "session_access.allow_temporary"),
    ] {
        if matches_path(path) {
            return Some(field);
        }
    }
    None
}

pub fn is_valid_secret_ref(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("secret://") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 128
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

/// Parse an IP or CIDR rule (`10.0.0.0/8`, `::1/128`, bare IP).
pub fn parse_ip_cidr(raw: &str) -> Option<(std::net::IpAddr, u8)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some((ip_raw, prefix_raw)) = raw.split_once('/') {
        let ip: std::net::IpAddr = ip_raw.trim().parse().ok()?;
        let prefix: u8 = prefix_raw.trim().parse().ok()?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        (prefix <= max).then_some((ip, prefix))
    } else {
        let ip: std::net::IpAddr = raw.parse().ok()?;
        let prefix = if ip.is_ipv4() { 32 } else { 128 };
        Some((ip, prefix))
    }
}

pub fn is_valid_host_entry(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty()
        || raw
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '@' | '?' | '#'))
    {
        return false;
    }
    let (host, port) = if let Some(rest) = raw.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return false;
        };
        let host = &rest[..end];
        if host.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        let after = &rest[end + 1..];
        if after.is_empty() {
            (host, None)
        } else if let Some(p) = after.strip_prefix(':') {
            (host, Some(p))
        } else {
            return false;
        }
    } else if raw.matches(':').count() > 1 {
        return false;
    } else if let Some((host, p)) = raw.rsplit_once(':') {
        (host, Some(p))
    } else {
        (raw, None)
    };
    if let Some(port) = port {
        if port.is_empty()
            || !port.chars().all(|c| c.is_ascii_digit())
            || port.parse::<u16>().ok().filter(|p| *p != 0).is_none()
        {
            return false;
        }
    }
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

pub fn is_valid_origin_entry(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("null") {
        return false;
    }
    let without_slash = raw.strip_suffix('/').unwrap_or(raw);
    let Some((scheme, rest)) = without_slash.split_once("://") else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return false;
    }
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return false;
    }
    is_valid_host_entry(rest)
}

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

fn split_lines(yaml: &str) -> (Vec<String>, bool) {
    let trailing = yaml.is_empty() || yaml.ends_with('\n');
    (yaml.lines().map(str::to_string).collect(), trailing)
}

fn join_lines(lines: Vec<String>, trailing: bool) -> String {
    let mut out = lines.join("\n");
    if trailing || !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

fn is_blank_or_comment(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// Split a YAML line into code and trailing `#` comment outside quotes.
fn split_inline_comment(line: &str) -> (&str, &str) {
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

fn key_match(line: &str, key: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix(key) else {
        return false;
    };
    rest.trim_start().starts_with(':')
}

fn find_key_line(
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
fn block_range(lines: &[String], key_line: usize) -> (usize, usize) {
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

// ---------------------------------------------------------------------------
// Typed patch wrappers
// ---------------------------------------------------------------------------

pub fn patch_app_locale(yaml: &str, locale: Option<&str>) -> String {
    patch_yaml_path(
        yaml,
        &["app", "locale"],
        match locale.map(str::trim).filter(|s| !s.is_empty()) {
            Some(value) => PatchValue::Str(value.to_string()),
            None => PatchValue::Null,
        },
    )
}

pub fn patch_app_theme(yaml: &str, theme: &str) -> String {
    patch_yaml_path(yaml, &["app", "theme"], PatchValue::Str(theme.to_string()))
}

pub fn patch_app_theme_light(yaml: &str, theme: &str) -> String {
    patch_yaml_path(
        yaml,
        &["app", "theme_light"],
        PatchValue::Str(theme.to_string()),
    )
}

pub fn patch_app_theme_mode(yaml: &str, mode: ThemeModePref) -> String {
    patch_yaml_path(
        yaml,
        &["app", "theme_mode"],
        match mode.as_yaml() {
            Some(value) => PatchValue::Str(value.to_string()),
            None => PatchValue::Null,
        },
    )
}

pub fn patch_app_reduce_motion(yaml: &str, reduce: bool) -> String {
    patch_yaml_path(yaml, &["app", "reduce_motion"], PatchValue::Bool(reduce))
}

pub fn patch_app_density(yaml: &str, density: UiDensity) -> String {
    patch_yaml_path(
        yaml,
        &["app", "density"],
        PatchValue::Str(density.as_yaml().to_string()),
    )
}

pub fn patch_app_ui_scale(yaml: &str, scale: f32) -> String {
    patch_yaml_path(yaml, &["app", "ui_scale"], PatchValue::Float(scale))
}

pub fn patch_font_mono(yaml: &str, family: &str) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "mono"],
        PatchValue::Str(family.trim().to_string()),
    )
}

pub fn patch_font_mono_size(yaml: &str, size: f32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "mono_size"],
        PatchValue::Float(size),
    )
}

pub fn patch_font_ligatures(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "ligatures"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_font_weight(yaml: &str, weight: u32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "font_weight"],
        PatchValue::Int(i64::from(weight)),
    )
}

pub fn patch_font_weight_bold(yaml: &str, weight: u32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "font_weight_bold"],
        PatchValue::Int(i64::from(weight)),
    )
}

pub fn patch_font_line_height(yaml: &str, line_height: f32) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "line_height"],
        PatchValue::Float(line_height),
    )
}

pub fn patch_font_cjk_fallback(yaml: &str, fallbacks: &[String]) -> String {
    patch_yaml_path(
        yaml,
        &["app", "font", "cjk_fallback"],
        PatchValue::List(fallbacks.to_vec()),
    )
}

pub fn patch_font_ui(yaml: &str, family: &str) -> String {
    let trimmed = family.trim();
    patch_yaml_path(
        yaml,
        &["app", "font", "ui"],
        if trimmed.is_empty() {
            PatchValue::Null
        } else {
            PatchValue::Str(trimmed.to_string())
        },
    )
}

pub fn patch_font_ui_size(yaml: &str, size: f32) -> String {
    patch_yaml_path(yaml, &["app", "font", "ui_size"], PatchValue::Float(size))
}

pub fn patch_workspace_restore_layout(yaml: &str, restore: bool) -> String {
    patch_yaml_path(
        yaml,
        &["workspace", "restore_layout"],
        PatchValue::Bool(restore),
    )
}

pub fn patch_terminal_copy_on_select(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "copy_on_select"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_right_click(yaml: &str, mode: RightClickMode) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "right_click"],
        PatchValue::Str(mode.as_yaml().to_string()),
    )
}

pub fn patch_terminal_cursor_shape(yaml: &str, shape: CursorShapePref) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "cursor_shape"],
        PatchValue::Str(shape.as_yaml().to_string()),
    )
}

pub fn patch_terminal_cursor_blink(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "cursor_blink"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_paste_on_middle_click(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "paste_on_middle_click"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_scroll_on_input(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "scroll_on_input"],
        PatchValue::Bool(enabled),
    )
}

pub fn patch_terminal_scroll_on_output(yaml: &str, enabled: bool) -> String {
    patch_yaml_path(
        yaml,
        &["terminal", "scroll_on_output"],
        PatchValue::Bool(enabled),
    )
}

/// Patch one global default WASM sandbox limit (`plugins.wasm.*`) while
/// preserving comments and all other plugin entries.
pub fn patch_wasm_default_timeout_ms(yaml: &str, timeout_ms: u64) -> String {
    patch_yaml_path(
        yaml,
        &["plugins", "wasm", "timeout_ms"],
        PatchValue::Int(timeout_ms as i64),
    )
}

pub fn patch_wasm_default_max_memory_bytes(yaml: &str, max_memory_bytes: u64) -> String {
    patch_yaml_path(
        yaml,
        &["plugins", "wasm", "max_memory_bytes"],
        PatchValue::Int(max_memory_bytes as i64),
    )
}

pub fn patch_wasm_default_max_fuel(yaml: &str, max_fuel: u64) -> String {
    patch_yaml_path(
        yaml,
        &["plugins", "wasm", "max_fuel"],
        PatchValue::Int(max_fuel as i64),
    )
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

/// Replace `keymap.bindings` with `bindings` while preserving comments and
/// other keys (`keymap.preset`, other sections).
pub fn patch_keymap_bindings(yaml: &str, bindings: &[(String, String)]) -> String {
    patch_keymap_binding_field(yaml, "bindings", bindings)
}

/// Replace `keymap.disabled_bindings` (disabled built-in defaults) while
/// preserving comments and all other keys.
pub fn patch_keymap_disabled_bindings(
    yaml: &str,
    disabled_bindings: &[(String, String)],
) -> String {
    patch_keymap_binding_field(yaml, "disabled_bindings", disabled_bindings)
}

fn patch_keymap_binding_field(
    yaml: &str,
    field: &str,
    bindings: &[(String, String)],
) -> String {
    let (mut lines, trailing) = split_lines(yaml);
    let keymap_idx = find_key_line(&lines, 0, lines.len(), Some(0), "keymap");
    let render_items = |item_indent: usize| -> Vec<String> {
        let pad = " ".repeat(item_indent);
        let mut out = Vec::with_capacity(bindings.len() * 2);
        for (action, keys) in bindings {
            out.push(format!("{pad}- action: {}", yaml_scalar(action)));
            out.push(format!("{pad}  keys: {}", yaml_scalar(keys)));
        }
        out
    };
    let Some(keymap_idx) = keymap_idx else {
        if bindings.is_empty() {
            return yaml.to_string();
        }
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("keymap:".to_string());
        lines.push(format!("  {field}:"));
        lines.extend(render_items(4));
        return join_lines(lines, trailing);
    };

    let keymap_indent = indent_of(&lines[keymap_idx]);
    let keymap_end = block_range(&lines, keymap_idx).1;
    let child_indent = lines
        .iter()
        .take(keymap_end)
        .skip(keymap_idx + 1)
        .filter(|line| !is_blank_or_comment(line))
        .map(|line| indent_of(line))
        .filter(|ind| *ind > keymap_indent)
        .min()
        .unwrap_or(keymap_indent + 2);
    if let Some(bindings_idx) =
        find_key_line(&lines, keymap_idx + 1, keymap_end, Some(child_indent), field)
    {
        let bindings_indent = indent_of(&lines[bindings_idx]);
        let comment = split_inline_comment(&lines[bindings_idx]).1.trim_end().to_string();
        let (code, _) = split_inline_comment(&lines[bindings_idx]);
        let after_colon = code.split_once(':').map(|(_, v)| v.trim()).unwrap_or("").to_string();
        let mut remove_end = bindings_idx + 1;
        if after_colon.is_empty() {
            let mut last_item = None;
            for (idx, line) in lines.iter().enumerate().skip(bindings_idx + 1).take(keymap_end.saturating_sub(bindings_idx + 1)) {
                if is_blank_or_comment(line) {
                    continue;
                }
                let ind = indent_of(line);
                let trimmed = line.trim_start();
                if ind > bindings_indent || (ind == bindings_indent && (trimmed == "-" || trimmed.starts_with("- "))) {
                    last_item = Some(idx);
                } else {
                    break;
                }
            }
            if let Some(last) = last_item {
                remove_end = last + 1;
            }
        }
        let pad = " ".repeat(bindings_indent);
        let mut replacement = Vec::new();
        if bindings.is_empty() {
            let mut line = format!("{pad}{field}: []");
            if !comment.is_empty() {
                line.push(' ');
                line.push_str(&comment);
            }
            replacement.push(line);
        } else {
            let mut line = format!("{pad}{field}:");
            if !comment.is_empty() {
                line.push(' ');
                line.push_str(&comment);
            }
            replacement.push(line);
            replacement.extend(render_items(bindings_indent + 2));
        }
        lines.splice(bindings_idx..remove_end, replacement);
        return join_lines(lines, trailing);
    }

    // `keymap:` exists but `field:` is missing.
    let pad = " ".repeat(child_indent);
    let mut inserted = Vec::new();
    if bindings.is_empty() {
        inserted.push(format!("{pad}{field}: []"));
    } else {
        inserted.push(format!("{pad}{field}:"));
        inserted.extend(render_items(child_indent + 2));
    }
    let mut insert_at = keymap_idx + 1;
    for (idx, line) in lines.iter().enumerate().take(keymap_end).skip(keymap_idx + 1) {
        if is_blank_or_comment(line) {
            continue;
        }
        if indent_of(line) > keymap_indent {
            insert_at = idx + 1;
        }
    }
    lines.splice(insert_at..insert_at, inserted);
    join_lines(lines, trailing)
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

// ---------------------------------------------------------------------------
// Hotkey action table and key capture helpers
// ---------------------------------------------------------------------------

pub struct HotkeyActionSpec {
    pub action: &'static str,
    pub label_key: &'static str,
    pub tab_index: Option<usize>,
    pub default_keys: &'static [&'static str],
}

/// Actions supported by `keymap.rs` (`Shortcut`), in the order shown by the
/// settings UI. Keep in sync with `dotterm_profile::KEYMAP_ACTIONS`.
pub const HOTKEY_ACTIONS: &[HotkeyActionSpec] = &[
    HotkeyActionSpec {
        action: "profile.open",
        label_key: "settings.hotkeys.action.profile_open",
        tab_index: None,
        default_keys: &["Ctrl+Shift+P"],
    },
    HotkeyActionSpec {
        action: "session.new_local",
        label_key: "settings.hotkeys.action.session_new_local",
        tab_index: None,
        default_keys: &["Ctrl+Shift+T"],
    },
    HotkeyActionSpec {
        action: "surface.close",
        label_key: "settings.hotkeys.action.surface_close",
        tab_index: None,
        default_keys: &["Ctrl+W"],
    },
    HotkeyActionSpec {
        action: "surface.switch_1",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(1),
        default_keys: &["Alt+1", "Ctrl+1"],
    },
    HotkeyActionSpec {
        action: "surface.switch_2",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(2),
        default_keys: &["Alt+2", "Ctrl+2"],
    },
    HotkeyActionSpec {
        action: "surface.switch_3",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(3),
        default_keys: &["Alt+3", "Ctrl+3"],
    },
    HotkeyActionSpec {
        action: "surface.switch_4",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(4),
        default_keys: &["Alt+4", "Ctrl+4"],
    },
    HotkeyActionSpec {
        action: "surface.switch_5",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(5),
        default_keys: &["Alt+5", "Ctrl+5"],
    },
    HotkeyActionSpec {
        action: "surface.switch_6",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(6),
        default_keys: &["Alt+6", "Ctrl+6"],
    },
    HotkeyActionSpec {
        action: "surface.switch_7",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(7),
        default_keys: &["Alt+7", "Ctrl+7"],
    },
    HotkeyActionSpec {
        action: "surface.switch_8",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(8),
        default_keys: &["Alt+8", "Ctrl+8"],
    },
    HotkeyActionSpec {
        action: "surface.switch_9",
        label_key: "settings.hotkeys.action.switch_tab",
        tab_index: Some(9),
        default_keys: &["Alt+9", "Ctrl+9"],
    },
    HotkeyActionSpec {
        action: "command.focus",
        label_key: "settings.hotkeys.action.command_focus",
        tab_index: None,
        default_keys: &["Ctrl+L"],
    },
    HotkeyActionSpec {
        action: "command.send_all",
        label_key: "settings.hotkeys.action.command_send_all",
        tab_index: None,
        default_keys: &["Ctrl+Shift+Enter"],
    },
    HotkeyActionSpec {
        action: "view.toggle_focus_mode",
        label_key: "settings.hotkeys.action.toggle_focus_mode",
        tab_index: None,
        default_keys: &["F11"],
    },
    HotkeyActionSpec {
        action: "terminal.search",
        label_key: "settings.hotkeys.action.terminal_search",
        tab_index: None,
        default_keys: &["Ctrl+F"],
    },
    HotkeyActionSpec {
        action: "terminal.copy",
        label_key: "settings.hotkeys.action.terminal_copy",
        tab_index: None,
        default_keys: &["Ctrl+Shift+C"],
    },
    HotkeyActionSpec {
        action: "terminal.paste",
        label_key: "settings.hotkeys.action.terminal_paste",
        tab_index: None,
        default_keys: &["Ctrl+Shift+V"],
    },
    HotkeyActionSpec {
        action: "session.retry",
        label_key: "settings.hotkeys.action.session_retry",
        tab_index: None,
        default_keys: &["Ctrl+R"],
    },
    HotkeyActionSpec {
        action: "ui.cancel",
        label_key: "settings.hotkeys.action.cancel",
        tab_index: None,
        default_keys: &["Esc"],
    },
    HotkeyActionSpec {
        action: "picker.next",
        label_key: "settings.hotkeys.action.picker_next",
        tab_index: None,
        default_keys: &["Down"],
    },
    HotkeyActionSpec {
        action: "picker.previous",
        label_key: "settings.hotkeys.action.picker_previous",
        tab_index: None,
        default_keys: &["Up"],
    },
    HotkeyActionSpec {
        action: "picker.confirm",
        label_key: "settings.hotkeys.action.picker_confirm",
        tab_index: None,
        default_keys: &["Enter"],
    },
    HotkeyActionSpec {
        action: "command.history_prev",
        label_key: "settings.hotkeys.action.history_prev",
        tab_index: None,
        default_keys: &["Up"],
    },
    HotkeyActionSpec {
        action: "command.history_next",
        label_key: "settings.hotkeys.action.history_next",
        tab_index: None,
        default_keys: &["Down"],
    },
    HotkeyActionSpec {
        action: "quick_command.save",
        label_key: "settings.hotkeys.action.quick_command_save",
        tab_index: None,
        default_keys: &["Ctrl+Shift+S"],
    },
];

pub fn hotkey_action_label(spec: &HotkeyActionSpec) -> String {
    match spec.tab_index {
        Some(index) => crate::i18n::t_args(spec.label_key, &[("index", index.to_string())]),
        None => crate::i18n::t(spec.label_key),
    }
}

/// Keys configured for `action` in `keymap.bindings`.
pub fn bindings_for_action<'a>(bindings: &'a [(String, String)], action: &str) -> Vec<&'a str> {
    bindings
        .iter()
        .filter(|(a, _)| a == action)
        .map(|(_, keys)| keys.as_str())
        .collect()
}

/// True when `combo` is already bound (to any action) in `bindings`.
pub fn combo_in_use(bindings: &[(String, String)], combo: &str) -> bool {
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    bindings.iter().any(|(_, keys)| {
        parse_key_combo(keys)
            .map(|existing| existing == target)
            .unwrap_or(false)
    })
}

/// True when `action` + `keys` appears in `disabled_bindings` (combos are
/// compared normalized so `alt+1` matches `Alt+1`).
pub fn binding_disabled(
    disabled_bindings: &[(String, String)],
    action: &str,
    keys: &str,
) -> bool {
    let Some(target) = parse_key_combo(keys) else {
        return false;
    };
    disabled_bindings.iter().any(|(a, k)| {
        a == action
            && parse_key_combo(k)
                .map(|existing| existing == target)
                .unwrap_or(false)
    })
}

/// True when `combo` would shadow another binding: either a custom
/// `keymap.bindings` entry or a built-in default shown on the Hotkeys page
/// (disabled defaults are hidden, so their combos can be captured/restored).
/// The GUI refuses capture with a visible conflict message so the page's
/// configured/default chips always match what the resolver actually does.
pub fn combo_conflicts(
    bindings: &[(String, String)],
    disabled_bindings: &[(String, String)],
    combo: &str,
) -> bool {
    if combo_in_use(bindings, combo) {
        return true;
    }
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    HOTKEY_ACTIONS.iter().any(|spec| {
        spec.default_keys.iter().any(|keys| {
            parse_key_combo(keys)
                .map(|default| default == target)
                .unwrap_or(false)
                && !binding_disabled(disabled_bindings, spec.action, keys)
        })
    })
}

/// True when capturing `combo` for `action` re-enables a built-in default that
/// was previously disabled (`keymap.disabled_bindings`). The handler removes
/// the disabled entry instead of adding a duplicate custom binding.
pub fn capture_restores_disabled_default(
    disabled_bindings: &[(String, String)],
    action: &str,
    combo: &str,
) -> bool {
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    HOTKEY_ACTIONS.iter().any(|spec| {
        spec.action == action
            && spec.default_keys.iter().any(|default| {
                parse_key_combo(default) == Some(target.clone())
                    && binding_disabled(disabled_bindings, spec.action, default)
            })
    })
}

/// Remove all disabled entries matching `action` + `combo` (normalized).
pub fn remove_disabled_binding(
    disabled_bindings: &mut Vec<(String, String)>,
    action: &str,
    combo: &str,
) -> bool {
    let Some(target) = parse_key_combo(combo) else {
        return false;
    };
    let before = disabled_bindings.len();
    disabled_bindings
        .retain(|(a, keys)| !(a == action && parse_key_combo(keys) == Some(target.clone())));
    disabled_bindings.len() != before
}

/// Remove one binding entry (first exact match of action + keys).
pub fn remove_binding(bindings: &mut Vec<(String, String)>, action: &str, keys: &str) -> bool {
    if let Some(idx) = bindings
        .iter()
        .position(|(a, k)| a == action && k == keys)
    {
        bindings.remove(idx);
        true
    } else {
        false
    }
}

/// Format a captured keystroke as a `keymap.bindings[].keys` string.
/// Bare modifier keys and unnamed keys return `None`.
pub fn format_hotkey_combo(
    key: &str,
    key_char: Option<&str>,
    mods: ModifierState,
) -> Option<String> {
    let lower = key.trim().to_ascii_lowercase();
    if lower.is_empty()
        || matches!(
            lower.as_str(),
            "control"
                | "ctrl"
                | "shift"
                | "alt"
                | "option"
                | "opt"
                | "platform"
                | "super"
                | "meta"
                | "cmd"
                | "command"
                | "win"
                | "fn"
        )
    {
        return None;
    }
    let token = match lower.as_str() {
        "enter" | "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" | "del" => "Delete".to_string(),
        "insert" | "ins" => "Insert".to_string(),
        "escape" | "esc" => "Escape".to_string(),
        "up" | "arrowup" => "Up".to_string(),
        "down" | "arrowdown" => "Down".to_string(),
        "left" | "arrowleft" => "Left".to_string(),
        "right" | "arrowright" => "Right".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        "space" | "spacebar" => "Space".to_string(),
        other if other.starts_with('f') => {
            let rest = &other[1..];
            let n: u8 = rest.parse().ok()?;
            if (1..=20).contains(&n) {
                format!("F{n}")
            } else {
                return None;
            }
        }
        _ => {
            let single = |text: &str| {
                let mut chars = text.chars();
                let ch = chars.next()?;
                chars.next().is_none().then_some(ch)
            };
            let ch = single(key).or_else(|| key_char.and_then(single))?;
            if ch == ' ' {
                "Space".to_string()
            } else if ch.is_ascii_alphabetic() {
                ch.to_ascii_uppercase().to_string()
            } else {
                ch.to_string()
            }
        }
    };
    let mut parts: Vec<&str> = Vec::new();
    if mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if mods.platform {
        parts.push("Super");
    }
    parts.push(&token);
    let combo = parts.join("+");
    parse_key_combo(&combo).map(|_| combo)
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

#[cfg(test)]
mod tests {
    use super::*;

    const GLOBAL: &str = r#"# header doc
schema_version: 1
id: global
kind: global
# keep this comment
app:
  locale: zh-CN
  theme: graphite-dark # theme comment
  font:
    ui: Inter
    mono: Cascadia Code
    cjk_fallback:
      - Microsoft YaHei
    ui_size: 14
    mono_size: 15
    line_height: 1.4
    ligatures: true
workspace:
  restore_layout: true
keymap:
  preset: default
  bindings:
    - action: profile.open
      keys: Ctrl+Shift+O
    - action: terminal.copy
      keys: Alt+C
# logging comment
logging:
  level: info
"#;

    #[test]
    fn parses_extra_settings_with_defaults() {
        let extra = parse_extra_settings(GLOBAL);
        assert_eq!(extra.theme_light, None);
        assert_eq!(extra.theme_mode, ThemeModePref::Unset);
        assert!(!extra.reduce_motion);
        assert_eq!(extra.density, UiDensity::Compact);
        // UI zoom defaults to 115% for missing/invalid values.
        assert!((extra.ui_scale - 1.15).abs() < 1e-6);
        assert!((ExtraSettings::default().ui_scale - 1.15).abs() < 1e-6);
        assert_eq!(extra.terminal, TerminalUiSettings::default());
        assert!(!extra.terminal.copy_on_select);
        assert_eq!(extra.terminal.right_click, RightClickMode::Menu);
        assert!(extra.terminal.scroll_on_input);
        assert!(extra.terminal.scroll_on_output);

        let rich = r#"
app:
  theme: graphite-dark
  theme_light: paper-light
  theme_mode: auto
  reduce_motion: true
  density: comfortable
terminal:
  copy_on_select: true
  right_click: clipboard
  paste_on_middle_click: true
  scroll_on_input: false
  scroll_on_output: false
"#;
        let extra = parse_extra_settings(rich);
        assert_eq!(extra.theme_light.as_deref(), Some("paper-light"));
        assert_eq!(extra.theme_mode, ThemeModePref::Auto);
        assert!(extra.reduce_motion);
        assert_eq!(extra.density, UiDensity::Comfortable);
        assert_eq!(extra.ui_scale, 1.15);
        assert!(extra.terminal.copy_on_select);
        assert_eq!(extra.terminal.right_click, RightClickMode::Clipboard);
        assert!(extra.terminal.paste_on_middle_click);
        assert!(!extra.terminal.scroll_on_input);
        assert!(!extra.terminal.scroll_on_output);

        assert_eq!(parse_extra_settings(": not yaml : ["), ExtraSettings::default());
        // Explicit valid ui_scale is honored.
        let scaled = parse_extra_settings("app:\n  ui_scale: 1.25\n");
        assert!((scaled.ui_scale - 1.25).abs() < 1e-6);
        // Unknown/invalid values fall back to defaults (including ui_scale 115%).
        let invalid = "app:\n  density: huge\n  theme_mode: sideways\n  ui_scale: 9.0\n";
        let extra = parse_extra_settings(invalid);
        assert_eq!(extra.theme_mode, ThemeModePref::Unset);
        assert_eq!(extra.density, UiDensity::Compact);
        assert!((extra.ui_scale - 1.15).abs() < 1e-6);
    }

    #[test]
    fn patch_yaml_path_updates_existing_value_and_keeps_comments() {
        let patched = patch_app_locale(GLOBAL, Some("en-US"));
        assert!(patched.contains("# header doc"));
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("# theme comment"));
        assert!(patched.contains("  locale: en-US"));
        assert!(patched.contains("# logging comment"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["locale"].as_str(), Some("en-US"));

        // Inline comments survive value replacement.
        let patched = patch_app_theme(GLOBAL, "paper-light");
        assert!(patched.contains("theme: paper-light # theme comment"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["theme"].as_str(), Some("paper-light"));
    }

    #[test]
    fn patch_yaml_path_creates_missing_nested_blocks_and_lists() {
        let patched = patch_font_mono(GLOBAL, "JetBrains Mono");
        assert!(patched.contains("    mono: JetBrains Mono"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["mono"].as_str(), Some("JetBrains Mono"));
        assert_eq!(parsed["app"]["font"]["ui"].as_str(), Some("Inter"));

        let patched = patch_font_ligatures("id: global\nkind: global\n", false);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["ligatures"].as_bool(), Some(false));

        // Replaces an existing block sequence with an inline list.
        let patched = patch_font_cjk_fallback(GLOBAL, &["PingFang SC".into(), "Noto Sans CJK SC".into()]);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["cjk_fallback"][0].as_str(), Some("PingFang SC"));
        assert_eq!(parsed["app"]["font"]["cjk_fallback"][1].as_str(), Some("Noto Sans CJK SC"));
        assert!(!patched.contains("- Microsoft YaHei"));
        assert!(patched.contains("workspace:"));

        // Block sequences with comments/blanks between items are fully replaced.
        let commented = "app:\n  font:\n    cjk_fallback:\n      # item comment\n      - A\n\n      - B\n\nother:\n  x: 1\n";
        let patched = patch_font_cjk_fallback(commented, &["C".into()]);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["cjk_fallback"][0].as_str(), Some("C"));
        assert_eq!(parsed["other"]["x"].as_u64(), Some(1));
        assert!(!patched.contains("- A"));

        // Null expresses "reset to default" for optional keys.
        let patched = patch_app_locale(GLOBAL, None);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert!(parsed["app"]["locale"].is_null());
        assert_eq!(parsed["app"]["theme"].as_str(), Some("graphite-dark"));
    }

    #[test]
    fn patch_yaml_path_handles_flow_mapping_header_and_list_insert_inside_block() {
        let yaml = "app:\n  font: {} # inline\nother:\n  x: 1\n";
        let patched = patch_font_mono_size(yaml, 16.0);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["mono_size"].as_f64(), Some(16.0));
        assert_eq!(parsed["other"]["x"].as_u64(), Some(1));
        assert!(patched.contains("# inline"));
        assert!(patched.contains("other:\n  x: 1"));

        // Insertion stays before a following top-level section comment.
        let yaml = "terminal:\n  copy_on_select: false # c\n\n# next section\nworkspace:\n  restore_layout: true\n";
        let patched = patch_terminal_right_click(yaml, RightClickMode::Paste);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["terminal"]["right_click"].as_str(), Some("paste"));
        let comment_idx = patched.find("# next section").unwrap();
        let inserted_idx = patched.find("right_click").unwrap();
        assert!(inserted_idx < comment_idx, "{patched}");
        assert!(patched.contains("copy_on_select: false # c"));
    }

    #[test]
    fn typed_patches_round_trip_extra_settings() {
        let mut yaml = GLOBAL.to_string();
        yaml = patch_app_theme_light(&yaml, "paper-light");
        yaml = patch_app_theme_mode(&yaml, ThemeModePref::Auto);
        yaml = patch_app_reduce_motion(&yaml, true);
        yaml = patch_app_density(&yaml, UiDensity::Cozy);
        yaml = patch_font_mono(&yaml, "Consolas");
        yaml = patch_font_mono_size(&yaml, 16.0);
        yaml = patch_font_line_height(&yaml, 1.25);
        yaml = patch_font_ligatures(&yaml, false);
        yaml = patch_font_cjk_fallback(&yaml, &["Microsoft YaHei".into()]);
        yaml = patch_font_ui(&yaml, "Segoe UI");
        yaml = patch_font_ui_size(&yaml, 15.0);
        yaml = patch_workspace_restore_layout(&yaml, false);
        yaml = patch_terminal_copy_on_select(&yaml, true);
        yaml = patch_terminal_right_click(&yaml, RightClickMode::Clipboard);
        yaml = patch_terminal_paste_on_middle_click(&yaml, true);
        yaml = patch_terminal_scroll_on_input(&yaml, false);
        yaml = patch_terminal_scroll_on_output(&yaml, false);
        let parsed: Value = serde_yaml::from_str(&yaml).unwrap();
        assert_eq!(parsed["app"]["theme_light"].as_str(), Some("paper-light"));
        assert_eq!(parsed["app"]["theme_mode"].as_str(), Some("auto"));
        assert_eq!(parsed["app"]["reduce_motion"].as_bool(), Some(true));
        assert_eq!(parsed["app"]["density"].as_str(), Some("cozy"));
        assert_eq!(parsed["app"]["font"]["mono"].as_str(), Some("Consolas"));
        assert_eq!(parsed["app"]["font"]["mono_size"].as_f64(), Some(16.0));
        assert_eq!(parsed["app"]["font"]["line_height"].as_f64(), Some(1.25));
        assert_eq!(parsed["app"]["font"]["ligatures"].as_bool(), Some(false));
        assert_eq!(parsed["app"]["font"]["ui"].as_str(), Some("Segoe UI"));
        assert_eq!(parsed["app"]["font"]["ui_size"].as_f64(), Some(15.0));
        assert_eq!(parsed["workspace"]["restore_layout"].as_bool(), Some(false));
        assert_eq!(parsed["terminal"]["copy_on_select"].as_bool(), Some(true));
        assert_eq!(parsed["terminal"]["right_click"].as_str(), Some("clipboard"));
        assert_eq!(parsed["terminal"]["paste_on_middle_click"].as_bool(), Some(true));
        assert_eq!(parsed["terminal"]["scroll_on_input"].as_bool(), Some(false));
        assert_eq!(parsed["terminal"]["scroll_on_output"].as_bool(), Some(false));
        assert_eq!(parse_extra_settings(&yaml).theme_mode, ThemeModePref::Auto);
        assert!(yaml.contains("# header doc"));
        assert!(yaml.contains("# logging comment"));
        // Other sections remain untouched.
        assert_eq!(parsed["keymap"]["bindings"][0]["action"].as_str(), Some("profile.open"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
    }

    #[test]
    fn keymap_bindings_patch_preserves_comments_and_preset() {
        let bindings = vec![
            ("profile.open".to_string(), "Ctrl+Shift+O".to_string()),
            ("terminal.copy".to_string(), "Alt+C".to_string()),
            ("terminal.paste".to_string(), "Ctrl+Shift+V".to_string()),
        ];
        let patched = patch_keymap_bindings(GLOBAL, &bindings);
        assert!(patched.contains("# header doc"));
        assert!(patched.contains("# logging comment"));
        assert!(patched.contains("  preset: default"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        let arr = parsed["keymap"]["bindings"].as_sequence().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[2]["action"].as_str(), Some("terminal.paste"));
        assert_eq!(arr[2]["keys"].as_str(), Some("Ctrl+Shift+V"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        // Round-trip stable.
        assert_eq!(patch_keymap_bindings(&patched, &bindings), patched);

        // Removal: remaining entry list shrinks.
        let fewer = vec![("profile.open".to_string(), "Ctrl+Shift+O".to_string())];
        let patched = patch_keymap_bindings(&patched, &fewer);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["bindings"].as_sequence().unwrap().len(), 1);

        // Empty list keeps keymap and clears bindings.
        let patched = patch_keymap_bindings(&patched, &[]);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert!(parsed["keymap"]["bindings"].as_sequence().unwrap().is_empty());
        assert_eq!(parsed["keymap"]["preset"].as_str(), Some("default"));
    }

    #[test]
    fn keymap_bindings_patch_handles_missing_or_flow_style() {
        let base = "id: global\nkind: global\n";
        let bindings = vec![("profile.open".to_string(), "Ctrl+Shift+P".to_string())];
        let patched = patch_keymap_bindings(base, &bindings);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["bindings"][0]["action"].as_str(), Some("profile.open"));
        // Empty bindings on a file without keymap stays untouched.
        assert_eq!(patch_keymap_bindings(base, &[]), base);

        let no_bindings = "keymap:\n  preset: default\nlogging:\n  level: info\n";
        let patched = patch_keymap_bindings(no_bindings, &bindings);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["preset"].as_str(), Some("default"));
        assert_eq!(parsed["keymap"]["bindings"][0]["keys"].as_str(), Some("Ctrl+Shift+P"));
        assert!(patched.contains("logging:\n  level: info"));

        let flow = "keymap:\n  preset: default\n  bindings: [{action: profile.open, keys: Ctrl+P}]\n";
        let patched = patch_keymap_bindings(flow, &bindings);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        let arr = parsed["keymap"]["bindings"].as_sequence().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["keys"].as_str(), Some("Ctrl+Shift+P"));
    }

    #[test]
    fn keymap_disabled_bindings_patch_preserves_comments_and_bindings() {
        let disabled = vec![
            ("surface.switch_1".to_string(), "Alt+1".to_string()),
            ("surface.close".to_string(), "Ctrl+W".to_string()),
        ];
        let patched = patch_keymap_disabled_bindings(GLOBAL, &disabled);
        assert!(patched.contains("# header doc"));
        assert!(patched.contains("# logging comment"));
        assert!(patched.contains("  preset: default"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["bindings"].as_sequence().unwrap().len(), 2);
        let arr = parsed["keymap"]["disabled_bindings"].as_sequence().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["action"].as_str(), Some("surface.switch_1"));
        assert_eq!(arr[0]["keys"].as_str(), Some("Alt+1"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        // Round-trip stable and removable.
        assert_eq!(patch_keymap_disabled_bindings(&patched, &disabled), patched);
        let cleared = patch_keymap_disabled_bindings(&patched, &[]);
        let parsed: Value = serde_yaml::from_str(&cleared).unwrap();
        assert!(parsed["keymap"]["disabled_bindings"].as_sequence().unwrap().is_empty());
        assert_eq!(parsed["keymap"]["bindings"].as_sequence().unwrap().len(), 2);

        // Insertion into a keymap without disabled_bindings and without keymap.
        let no_disabled = "keymap:\n  preset: default\n  bindings:\n    - action: profile.open\n      keys: Ctrl+Shift+P\n";
        let patched = patch_keymap_disabled_bindings(no_disabled, &disabled);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["disabled_bindings"].as_sequence().unwrap().len(), 2);
        let base = "id: global\nkind: global\n";
        let patched = patch_keymap_disabled_bindings(base, &disabled);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["keymap"]["disabled_bindings"][0]["keys"].as_str(), Some("Alt+1"));
    }

    #[test]
    fn hotkey_formatting_and_duplicate_detection() {
        let ctrl_shift = ModifierState { ctrl: true, alt: false, shift: true, platform: false };
        assert_eq!(
            format_hotkey_combo("p", Some("P"), ctrl_shift).as_deref(),
            Some("Ctrl+Shift+P")
        );
        assert_eq!(
            format_hotkey_combo("f11", None, ModifierState::default()).as_deref(),
            Some("F11")
        );
        assert_eq!(
            format_hotkey_combo("arrowup", None, ModifierState { alt: true, ..Default::default() }).as_deref(),
            Some("Alt+Up")
        );
        assert_eq!(
            format_hotkey_combo("=", Some("="), ModifierState { ctrl: true, ..Default::default() }).as_deref(),
            Some("Ctrl+=")
        );
        // Bare modifiers and unknown keys are ignored.
        assert!(format_hotkey_combo("control", None, ModifierState { ctrl: true, ..Default::default() }).is_none());
        assert!(format_hotkey_combo("shift", None, ctrl_shift).is_none());
        assert!(format_hotkey_combo("madeupkey", None, ModifierState::default()).is_none());

        let bindings = vec![("terminal.copy".to_string(), "Ctrl+Shift+C".to_string())];
        assert!(combo_in_use(&bindings, "shift+ctrl+c"));
        assert!(!combo_in_use(&bindings, "Alt+C"));
        // Conflicts include built-in defaults so a capture never silently
        // shadows a default shown on the Hotkeys page.
        assert!(combo_conflicts(&bindings, &[], "Ctrl+Shift+C"));
        assert!(combo_conflicts(&bindings, &[], "Ctrl+Shift+P"));
        assert!(combo_conflicts(&bindings, &[], "F11"));
        assert!(!combo_conflicts(&bindings, &[], "Ctrl+Alt+Shift+K"));
        // Disabled defaults are hidden, so their combos can be re-captured
        // without conflict; unrelated enabled defaults still conflict.
        let disabled = vec![("surface.close".to_string(), "Ctrl+W".to_string())];
        assert!(!combo_conflicts(&[], &disabled, "Ctrl+W"));
        assert!(binding_disabled(&disabled, "surface.close", "ctrl+w"));
        assert!(!binding_disabled(&disabled, "surface.switch_1", "Ctrl+W"));
        assert!(combo_conflicts(&[], &disabled, "Ctrl+Shift+P"));
        // Re-capturing a disabled default for its own action restores the
        // default instead of adding a custom binding; other actions do not.
        assert!(capture_restores_disabled_default(&disabled, "surface.close", "ctrl+w"));
        assert!(!capture_restores_disabled_default(&disabled, "surface.switch_1", "Ctrl+W"));
        assert!(!capture_restores_disabled_default(&[], "surface.close", "Ctrl+W"));
        let mut restored = disabled.clone();
        assert!(remove_disabled_binding(&mut restored, "surface.close", "ctrl+w"));
        assert!(restored.is_empty());
        assert!(!remove_disabled_binding(&mut restored, "surface.close", "Ctrl+W"));
        assert_eq!(bindings_for_action(&bindings, "terminal.copy"), vec!["Ctrl+Shift+C"]);
        let mut bindings = bindings;
        assert!(remove_binding(&mut bindings, "terminal.copy", "Ctrl+Shift+C"));
        assert!(!remove_binding(&mut bindings, "terminal.copy", "Ctrl+Shift+C"));
        assert!(bindings.is_empty());
    }

    #[test]
    fn hotkey_action_table_matches_gui_supported_actions() {
        for spec in HOTKEY_ACTIONS {
            // Every listed action must round-trip through the GUI keymap and be
            // declared in the Core-validated canonical action list.
            assert!(parse_key_combo(spec.default_keys[0]).is_some(), "{}", spec.action);
            assert!(!spec.action.is_empty());
            assert!(
                dotterm_profile::KEYMAP_ACTIONS.contains(&spec.action),
                "action not accepted by Core: {}",
                spec.action
            );
        }
        assert!(HOTKEY_ACTIONS.iter().any(|s| s.action == "profile.open"));
        assert!(HOTKEY_ACTIONS.iter().any(|s| s.action == "terminal.copy"));
        assert!(!HOTKEY_ACTIONS.iter().any(|s| s.action == "editor.format"));
        assert!(!dotterm_profile::KEYMAP_ACTIONS.contains(&"editor.format"));
    }

    #[test]
    fn parses_mcp_settings_with_defaults_and_values() {
        let defaults = parse_mcp_settings(GLOBAL);
        assert_eq!(defaults, McpSettingsData::default());
        assert!(defaults.enabled);
        assert!(defaults.stdio);
        assert!(!defaults.streamable_http);
        assert_eq!(defaults.bind, DEFAULT_MCP_BIND);
        assert!(defaults.access.allow.is_empty());
        assert_eq!(defaults.limits.max_body_bytes, DEFAULT_MCP_MAX_BODY_BYTES);

        let yaml = r#"
mcp_server:
  enabled: true
  transports: [stdio, streamable-http]
  http:
    auto_start: true
    bind: 127.0.0.1:8788
    allow_non_loopback: false
    auth:
      token_secret: secret://mcp/server/token
    access:
      allow: [127.0.0.1/32]
      deny: [192.168.1.50/32]
      allowed_hosts: [127.0.0.1, localhost]
      allowed_origins: ["http://localhost:3000"]
      trusted_proxies: [10.0.0.1]
    limits:
      max_body_bytes: 4096
      max_concurrent_requests: 8
      request_timeout_ms: 5000
      rate_limit_per_minute: 60
  permissions:
    default: deny
    tools:
      allow: [session_open]
      deny: [profile_save]
"#;
        let data = parse_mcp_settings(yaml);
        assert!(data.enabled);
        assert!(data.stdio && data.streamable_http);
        assert!(data.auto_start);
        assert_eq!(data.bind, "127.0.0.1:8788");
        assert_eq!(data.token_secret.as_deref(), Some("secret://mcp/server/token"));
        assert_eq!(data.access.allow, vec!["127.0.0.1/32"]);
        assert_eq!(data.access.deny, vec!["192.168.1.50/32"]);
        assert_eq!(data.access.allowed_hosts, vec!["127.0.0.1", "localhost"]);
        assert_eq!(data.access.allowed_origins, vec!["http://localhost:3000"]);
        assert_eq!(data.access.trusted_proxies, vec!["10.0.0.1"]);
        assert_eq!(data.limits.max_body_bytes, 4096);
        assert_eq!(data.limits.max_concurrent_requests, 8);
        assert_eq!(data.limits.request_timeout_ms, 5000);
        assert_eq!(data.limits.rate_limit_per_minute, 60);
        assert!(data.permissions.default_deny);
        assert_eq!(data.permissions.tools_allow, vec!["session_open"]);
        assert_eq!(data.permissions.tools_deny, vec!["profile_save"]);

        // Missing transports defaults to stdio only.
        let data = parse_mcp_settings("mcp_server:\n  enabled: false\n");
        assert!(!data.enabled);
        assert!(data.stdio && !data.streamable_http);
    }

    #[test]
    fn mcp_bind_split_mask_and_json_helpers() {
        assert_eq!(
            split_mcp_bind("127.0.0.1:8787"),
            ("127.0.0.1".to_string(), "8787".to_string())
        );
        assert_eq!(
            join_mcp_bind("127.0.0.1", "8787"),
            "127.0.0.1:8787"
        );
        assert_eq!(
            split_mcp_bind("[::1]:9000"),
            ("[::1]".to_string(), "9000".to_string())
        );
        assert_eq!(masked_mcp_token("abcdefghijklmnopqrstuvwxyz"), "abcd••••••••wxyz");
        assert_eq!(masked_mcp_token("short"), "••••••••");
        let json = mcp_install_config_json("127.0.0.1:8787", "token123");
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["mcpServers"]["dotterm"]["type"].as_str(), Some("http"));
        assert_eq!(
            value["mcpServers"]["dotterm"]["url"].as_str(),
            Some("http://127.0.0.1:8787/mcp")
        );
        assert_eq!(
            value["mcpServers"]["dotterm"]["headers"]["Authorization"].as_str(),
            Some("Bearer token123")
        );
        // stdio preset launches the CLI child process and needs no token/url.
        let stdio = mcp_stdio_config_json();
        let value: serde_json::Value = serde_json::from_str(&stdio).unwrap();
        assert_eq!(
            value["mcpServers"]["dotterm"]["command"].as_str(),
            Some("dotterm")
        );
        assert_eq!(
            value["mcpServers"]["dotterm"]["args"],
            serde_json::json!(["mcp"])
        );
        assert!(value["mcpServers"]["dotterm"].get("url").is_none());
        assert!(value["mcpServers"]["dotterm"].get("headers").is_none());
    }

    #[test]
    fn mcp_form_round_trips_and_validates() {
        let data = parse_mcp_settings(
            "mcp_server:\n  transports: [streamable-http]\n  http:\n    auth:\n      token_secret: secret://mcp/server/token\n",
        );
        let form = McpForm::from_data(&data);
        let parsed = parse_mcp_form(&form).expect("valid form");
        assert_eq!(parsed, data);
        assert_eq!(form.tool_groups.len(), MCP_TOOL_GROUPS.len());
        assert!(form.tool_groups.iter().all(|on| *on));

        // Missing token for HTTP transport.
        let mut bad = McpForm::default();
        bad.stdio = false;
        bad.streamable_http = true;
        let issues = parse_mcp_form(&bad).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "http_token_required"), "{issues:?}");

        // Weak plaintext token is still rejected; generated high-entropy token works.
        let mut weak = McpForm::default();
        weak.streamable_http = true;
        weak.token_secret = "hunter2".into();
        let issues = parse_mcp_form(&weak).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "invalid_secret_ref"), "{issues:?}");
        assert!(
            issues.iter().all(|i| !i.detail.contains("hunter2")),
            "plaintext token must never be echoed in validation errors: {issues:?}"
        );
        let mut generated = McpForm::default();
        generated.streamable_http = true;
        generated.token_secret =
            "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2".into();
        assert!(parse_mcp_form(&generated).is_ok());

        // No transport selected.
        let mut none = McpForm::default();
        none.stdio = false;
        let issues = parse_mcp_form(&none).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "transport_required"), "{issues:?}");

        // Limits range + invalid bind + invalid access lists.
        let mut invalid = McpForm::default();
        invalid.bind = "not-an-addr".into();
        invalid.max_body_bytes = "10".into();
        invalid.max_concurrent_requests = "0".into();
        invalid.request_timeout_ms = "500".into();
        invalid.rate_limit_per_minute = "60001".into();
        invalid.access_allow = "999.1.1.1/99".into();
        invalid.allowed_hosts = "http://bad host".into();
        invalid.allowed_origins = "ftp://example.com".into();
        let issues = parse_mcp_form(&invalid).unwrap_err();
        for code in [
            "invalid_bind",
            "out_of_range",
            "invalid_access_rule",
        ] {
            assert!(issues.iter().any(|i| i.code == code), "missing {code}: {issues:?}");
        }
        // Non-numeric limits surface a clear invalid_number issue.
        let mut non_number = McpForm::default();
        non_number.max_body_bytes = "two".into();
        let issues = parse_mcp_form(&non_number).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "invalid_number"), "{issues:?}");

        // auto_start requires enabled + streamable-http + valid token.
        let mut auto = McpForm::default();
        auto.auto_start = true;
        let issues = parse_mcp_form(&auto).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "auto_start_requires_transport"), "{issues:?}");
        assert!(issues.iter().any(|i| i.code == "auto_start_requires_token"), "{issues:?}");

        // Non-loopback bind requires explicit opt-in and token.
        let mut public = McpForm::default();
        public.bind = "0.0.0.0:8787".into();
        let issues = parse_mcp_form(&public).unwrap_err();
        assert!(issues.iter().any(|i| i.code == "non_loopback"), "{issues:?}");
        public.allow_non_loopback = true;
        public.streamable_http = true;
        public.token_secret = "secret://mcp/server/token".into();
        assert!(parse_mcp_form(&public).is_ok());

        // Tool groups: disabling a group denies exactly that group's tools.
        let mut grouped = McpForm::default();
        grouped.tool_groups[1] = false; // input / command group
        let parsed = parse_mcp_form(&grouped).expect("valid form");
        assert!(!parsed.permissions.default_deny);
        assert!(parsed.permissions.tools_allow.is_empty());
        assert_eq!(parsed.permissions.tools_deny, vec!["session_input", "command_run"]);
        let round_trip = McpForm::from_data(&parsed);
        assert_eq!(round_trip.tool_groups, grouped.tool_groups);
        assert_eq!(MCP_TOOL_GROUPS.len(), 4);
        let all_tools: Vec<&str> = MCP_TOOL_GROUPS
            .iter()
            .flat_map(|g| g.tools.iter().copied())
            .collect();
        assert_eq!(all_tools.len(), 16);
    }

    #[test]
    fn patch_mcp_settings_preserves_comments_and_round_trips() {
        let base = r#"# global doc
schema_version: 1
id: global
kind: global
app:
  theme: graphite-dark # keep theme
# mcp comment
mcp_server:
  enabled: false # keep enabled comment
  transports: [stdio]
  http:
    bind: 127.0.0.1:8787
# trailing comment
logging:
  level: info
"#;
        let data = McpSettingsData {
            enabled: true,
            stdio: true,
            streamable_http: true,
            auto_start: false,
            bind: "127.0.0.1:8788".into(),
            allow_non_loopback: false,
            token_secret: Some("secret://mcp/server/token".into()),
            access: McpAccessData {
                allow: vec!["127.0.0.1/32".into(), "10.0.0.0/8".into()],
                deny: vec!["192.168.1.5/32".into()],
                allowed_hosts: vec!["localhost".into()],
                allowed_origins: vec!["http://localhost:3000".into()],
                trusted_proxies: vec![],
            },
            limits: McpLimitsData {
                max_body_bytes: 4096,
                max_concurrent_requests: 8,
                request_timeout_ms: 5000,
                rate_limit_per_minute: 60,
            },
            permissions: McpPermissionsData {
                default_deny: true,
                tools_allow: vec!["session_open".into()],
                tools_deny: vec!["profile_save".into()],
            },
            session_groups: std::collections::BTreeMap::from([("prod".to_string(), false)]),
            session_profiles: std::collections::BTreeMap::from([("prod-ssh".to_string(), true)]),
            allow_temporary_sessions: true,
        };
        let patched = patch_mcp_settings(base, &data);
        for comment in [
            "# global doc",
            "# keep theme",
            "# mcp comment",
            "# keep enabled comment",
            "# trailing comment",
        ] {
            assert!(patched.contains(comment), "missing {comment}:\n{patched}");
        }
        assert!(patched.contains("enabled: true # keep enabled comment"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["mcp_server"]["transports"][0].as_str(), Some("stdio"));
        assert_eq!(parsed["mcp_server"]["transports"][1].as_str(), Some("streamable-http"));
        assert_eq!(parsed["mcp_server"]["http"]["bind"].as_str(), Some("127.0.0.1:8788"));
        assert_eq!(
            parsed["mcp_server"]["http"]["auth"]["token_secret"].as_str(),
            Some("secret://mcp/server/token")
        );
        assert_eq!(parsed["mcp_server"]["http"]["access"]["allow"][1].as_str(), Some("10.0.0.0/8"));
        assert_eq!(parsed["mcp_server"]["http"]["limits"]["max_body_bytes"].as_u64(), Some(4096));
        assert_eq!(parsed["mcp_server"]["permissions"]["default"].as_str(), Some("deny"));
        assert_eq!(parsed["mcp_server"]["permissions"]["tools"]["allow"][0].as_str(), Some("session_open"));
        // Unrelated sections untouched.
        assert_eq!(parsed["app"]["theme"].as_str(), Some("graphite-dark"));
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        assert!(patched.contains("theme: graphite-dark # keep theme"));
        // Parsed back into the same data.
        assert_eq!(parse_mcp_settings(&patched), data);

        // Clearing token_secret writes null (never a plaintext value).
        let mut cleared = data.clone();
        cleared.token_secret = None;
        cleared.streamable_http = false;
        cleared.auto_start = false;
        let patched = patch_mcp_settings(&patched, &cleared);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert!(parsed["mcp_server"]["http"]["auth"]["token_secret"].is_null());
        assert_eq!(parse_mcp_settings(&patched).token_secret, None);
    }

    #[test]
    fn patch_mcp_settings_creates_section_when_absent() {
        let base = "schema_version: 1\nid: global\nkind: global\n# mcp example\n# mcp_server:\n#   enabled: true\n";
        let data = McpSettingsData::default();
        let patched = patch_mcp_settings(base, &data);
        assert!(patched.contains("# mcp example"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["mcp_server"]["enabled"].as_bool(), Some(true));
        assert_eq!(parsed["mcp_server"]["transports"][0].as_str(), Some("stdio"));
        assert_eq!(parsed["mcp_server"]["http"]["bind"].as_str(), Some(DEFAULT_MCP_BIND));
        assert_eq!(parse_mcp_settings(&patched), data);
    }

    #[test]
    fn mcp_partial_patches_keep_comments_and_other_fields() {
        let base = r#"# global doc
schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true # keep enabled
  transports: [stdio]
  http:
    auto_start: false
    bind: 127.0.0.1:8787 # keep bind
    allow_non_loopback: false
    auth:
      token_secret: null
    access:
      allow: []
      deny: []
      allowed_hosts: []
      allowed_origins: []
      trusted_proxies: []
    limits:
      max_body_bytes: 2097152
      max_concurrent_requests: 32
      request_timeout_ms: 120000
      rate_limit_per_minute: 0
  permissions:
    default: allow
    tools:
      allow: []
      deny: []
  session_access:
    groups: {}
    profiles: {}
    allow_temporary: false
logging:
  level: info
"#;
        // Immediate single-field patches preserve comments + unrelated fields.
        let out = patch_mcp_enabled(base, false);
        assert!(out.contains("# keep enabled"));
        assert!(!parse_mcp_settings(&out).enabled);
        let out = patch_mcp_transports(&out, true, true);
        assert!(out.contains("# keep bind"));
        let d = parse_mcp_settings(&out);
        assert!(d.stdio && d.streamable_http);
        let out = patch_mcp_auto_start(&out, true);
        assert!(parse_mcp_settings(&out).auto_start);
        let out = patch_mcp_access_list(
            &out,
            "access.allow",
            &["127.0.0.1/32".into(), "10.0.0.0/8".into()],
        );
        assert_eq!(
            parse_mcp_settings(&out).access.allow,
            vec!["127.0.0.1/32", "10.0.0.0/8"]
        );
        let out = patch_mcp_limit(&out, "limits.max_body_bytes", 4096);
        assert_eq!(parse_mcp_settings(&out).limits.max_body_bytes, 4096);
        let out = patch_mcp_tool_groups(&out, &[true, false, true, true]);
        assert_eq!(
            parse_mcp_settings(&out).permissions.tools_deny,
            vec!["session_input", "command_run"]
        );
        let out = patch_mcp_allow_temporary_sessions(&out, true);
        assert!(parse_mcp_settings(&out).allow_temporary_sessions);
        let mut groups = std::collections::BTreeMap::new();
        groups.insert("g1".to_string(), false);
        let out = patch_mcp_session_groups(&out, &groups);
        assert_eq!(parse_mcp_settings(&out).session_groups.get("g1"), Some(&false));
        let mut profiles = std::collections::BTreeMap::new();
        profiles.insert("p1".to_string(), true);
        let out = patch_mcp_session_profiles(&out, &profiles);
        assert_eq!(parse_mcp_settings(&out).session_profiles.get("p1"), Some(&true));
        // Single-field listen/auth patches keep comments and sibling fields.
        let out = patch_mcp_bind(&out, "0.0.0.0:9000");
        assert!(out.contains("# keep bind"));
        assert_eq!(parse_mcp_settings(&out).bind, "0.0.0.0:9000");
        let out = patch_mcp_allow_non_loopback(&out, true);
        assert!(parse_mcp_settings(&out).allow_non_loopback);
        let out = patch_mcp_token_secret(&out, Some("secret://mcp/server/token"));
        let d = parse_mcp_settings(&out);
        assert_eq!(d.token_secret.as_deref(), Some("secret://mcp/server/token"));
        let parsed: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["logging"]["level"].as_str(), Some("info"));
        assert!(out.contains("# global doc"));
        // Service toggle linkage patches enabled/transports/auto_start/token.
        let enabled = patch_mcp_service_toggle(&out, true, Some("secret://mcp/enabled/token"));
        let d = parse_mcp_settings(&enabled);
        assert!(d.enabled && d.stdio && d.streamable_http && d.auto_start);
        assert_eq!(d.token_secret.as_deref(), Some("secret://mcp/enabled/token"));
        assert!(enabled.contains("# keep enabled"));
        let disabled = patch_mcp_service_toggle(&enabled, false, None);
        let d = parse_mcp_settings(&disabled);
        assert!(!d.enabled && !d.auto_start);
        assert!(d.stdio && d.streamable_http, "transports stay configured when disabling");
        assert_eq!(d.token_secret.as_deref(), Some("secret://mcp/enabled/token"));
        // Unknown field names leave the document unchanged.
        assert_eq!(patch_mcp_access_list(&out, "access.unknown", &[]), out);
        assert_eq!(patch_mcp_limit(&out, "limits.unknown", 1), out);
    }

    #[test]
    fn mcp_immediate_listen_auth_validation_rejects_invalid_without_echo() {
        let base = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [stdio, streamable-http]\n  http:\n    auto_start: true\n    bind: 127.0.0.1:8787\n    auth:\n      token_secret: secret://mcp/server/token\n";
        let (_data, issues) = mcp_field_candidate(base, |f| f.bind = "not-an-addr".into());
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "bind" && issue.code == "invalid_bind"),
            "{issues:?}"
        );
        let (_data, issues) = mcp_field_candidate(base, |f| {
            f.bind = "0.0.0.0:8787".into();
            f.allow_non_loopback = false;
        });
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "bind" && issue.code == "non_loopback"),
            "{issues:?}"
        );
        // Weak plaintext tokens are rejected and never echoed in the detail.
        let (_data, issues) = mcp_field_candidate(base, |f| f.token_secret = "hunter2".into());
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "token_secret" && issue.code == "invalid_secret_ref"),
            "{issues:?}"
        );
        assert!(
            issues.iter().all(|issue| !issue.detail.contains("hunter2")),
            "token validation must never echo plaintext: {issues:?}"
        );
    }

    #[test]
    fn mcp_service_toggle_candidate_linkage_and_single_field_validation() {
        let base = "schema_version: 1\nid: global\nkind: global\n# keep\ntransports: [stdio]\nmcp_server:\n  enabled: false\n  transports: [stdio]\n  http:\n    auto_start: false\n    bind: 127.0.0.1:8787\n";
        let token = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
        let mut form = McpForm::from_data(&parse_mcp_settings(base));
        // Enabling with a missing/invalid token generates and persists one.
        form.token_secret = String::new();
        let (candidate, generated, parsed) =
            mcp_service_toggle_candidate(base, &form, true, token);
        let data = parsed.expect("enable candidate valid");
        assert_eq!(generated.as_deref(), Some(token));
        assert_eq!(candidate.token_secret, token);
        assert!(data.enabled && data.stdio && data.streamable_http && data.auto_start);
        assert!(candidate.stdio, "stdio transport is preserved when enabling");
        // An existing valid token is reused without regeneration.
        form.token_secret = token.to_string();
        let (_, generated, parsed) = mcp_service_toggle_candidate(base, &form, true, "other");
        assert!(generated.is_none());
        assert!(parsed.is_ok());
        // A weak pasted token is replaced by the fresh token (never echoed).
        form.token_secret = "hunter2".into();
        let (_, generated, parsed) = mcp_service_toggle_candidate(base, &form, true, token);
        assert_eq!(generated.as_deref(), Some(token));
        assert!(parsed.is_ok());
        assert!(parsed.unwrap().token_secret.as_deref() == Some(token));
        // Disabling only clears enabled/auto_start and validates cleanly.
        let (candidate, generated, parsed) =
            mcp_service_toggle_candidate(base, &form, false, token);
        assert!(generated.is_none());
        let data = parsed.expect("disable candidate valid");
        assert!(!data.enabled && !data.auto_start);
        assert!(!candidate.enabled && !candidate.auto_start);
        assert!(candidate.stdio);
        let patched = patch_mcp_service_toggle(base, true, generated.as_deref().or(Some(token)));
        let patched = patch_mcp_service_toggle(&patched, false, None);
        assert!(patched.contains("# keep"));
        let d = parse_mcp_settings(&patched);
        assert!(!d.enabled && !d.auto_start && d.stdio && d.streamable_http);
        // Enabling with an invalid persisted non-loopback bind fails validation
        // locally (callers keep the old document untouched).
        let bad_bind = "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n  transports: [stdio]\n  http:\n    bind: 0.0.0.0:8787\n";
        let (_, _, parsed) =
            mcp_service_toggle_candidate(bad_bind, &McpForm::default(), true, token);
        let issues = parsed.unwrap_err();
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "bind" && issue.code == "non_loopback"),
            "{issues:?}"
        );

        // Single-field bind candidate rejects non-loopback without opt-in/token,
        // ignoring unrelated invalid access drafts.
        let mut draft = form.clone();
        draft.access_allow = "bad-rule".into();
        draft.bind = "0.0.0.0:8787".into();
        draft.allow_non_loopback = false;
        let (data, issues) = mcp_field_candidate(base, |f| f.bind = draft.bind.clone());
        assert!(issues.iter().any(|i| i.code == "non_loopback"), "{issues:?}");
        assert!(!issues.iter().any(|i| i.field == "access.allow"), "{issues:?}");
        assert_eq!(data.bind, "0.0.0.0:8787");
        let (data, issues) = mcp_field_candidate(base, |f| {
            f.bind = "0.0.0.0:8787".into();
            f.allow_non_loopback = true;
            f.token_secret = token.into();
        });
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(data.bind, "0.0.0.0:8787");
        // Single-field candidate reports the edited field's issue while still
        // returning parsed data for the valid fields.
        let (data, issues) = mcp_field_candidate(base, |f| {
            f.max_concurrent_requests = "0".into();
            f.access_allow = "127.0.0.1/32".into();
        });
        assert!(issues
            .iter()
            .any(|i| i.field == "limits.max_concurrent_requests"));
        assert_eq!(data.limits.max_concurrent_requests, 0);
        assert_eq!(data.access.allow, vec!["127.0.0.1/32"]);
    }

    #[test]
    fn mcp_issue_tab_and_pointer_mapping_covers_every_field() {
        for (field, tab) in [
            ("enabled", "basic"),
            ("transports", "basic"),
            ("auto_start", "basic"),
            ("bind", "basic"),
            ("allow_non_loopback", "basic"),
            ("token_secret", "basic"),
            ("access.allow", "access"),
            ("access.deny", "access"),
            ("access.allowed_hosts", "access"),
            ("access.allowed_origins", "access"),
            ("access.trusted_proxies", "access"),
            ("limits.max_body_bytes", "access"),
            ("limits.max_concurrent_requests", "access"),
            ("limits.request_timeout_ms", "access"),
            ("limits.rate_limit_per_minute", "access"),
            ("permissions.default", "access"),
            ("permissions.tools_allow", "access"),
            ("permissions.tools_deny", "access"),
            ("session_access.groups", "sessions"),
            ("session_access.profiles", "sessions"),
            ("session_access.allow_temporary", "sessions"),
        ] {
            assert_eq!(mcp_tab_for_issue_field(field), tab, "tab for {field}");
        }
        assert_eq!(mcp_tab_for_issue_field("unknown"), "basic");

        for (pointer, field) in [
            ("/mcp_server/enabled", "enabled"),
            ("/mcp_server/transports", "transports"),
            ("/mcp_server/transports/0", "transports"),
            ("/mcp_server/http/auto_start", "auto_start"),
            ("/mcp_server/http/bind", "bind"),
            ("/mcp_server/http/allow_non_loopback", "bind"),
            ("/mcp_server/http/auth/token_secret", "token_secret"),
            ("/mcp_server/http/access/allow/0", "access.allow"),
            ("/mcp_server/http/access/deny/0", "access.deny"),
            ("/mcp_server/http/access/allowed_hosts/0", "access.allowed_hosts"),
            ("/mcp_server/http/access/allowed_origins/1", "access.allowed_origins"),
            ("/mcp_server/http/access/trusted_proxies/2", "access.trusted_proxies"),
            ("/mcp_server/http/limits/max_body_bytes", "limits.max_body_bytes"),
            (
                "/mcp_server/http/limits/max_concurrent_requests",
                "limits.max_concurrent_requests",
            ),
            (
                "/mcp_server/http/limits/request_timeout_ms",
                "limits.request_timeout_ms",
            ),
            (
                "/mcp_server/http/limits/rate_limit_per_minute",
                "limits.rate_limit_per_minute",
            ),
            ("/mcp_server/permissions/default", "permissions.default"),
            ("/mcp_server/permissions/tools/allow/0", "permissions.tools_allow"),
            ("/mcp_server/permissions/tools/deny/0", "permissions.tools_deny"),
            ("/mcp_server/session_access/groups", "session_access.groups"),
            ("/mcp_server/session_access/profiles", "session_access.profiles"),
            ("/mcp_server/session_access/allow_temporary", "session_access.allow_temporary"),
        ] {
            assert_eq!(mcp_issue_field_for_pointer(pointer), Some(field), "field for {pointer}");
        }
        assert_eq!(mcp_issue_field_for_pointer("/app/locale"), None);
        assert_eq!(mcp_issue_field_for_pointer("/mcp_server/unknown"), None);
    }

    #[test]
    fn patch_plugin_enabled_preserves_comments_and_other_entries() {
        let base = "schema_version: 1\nid: global\nkind: global\n# keep global comment\nplugins:\n  entries:\n    com.example.wasm:\n      # keep wasm comment\n      enabled: true # keep inline\n      operations: []\n    com.example.ext:\n      enabled: true\n      operations: []\n";
        let disabled = patch_plugin_enabled(base, "com.example.wasm", false);
        assert!(disabled.contains("# keep global comment"), "{disabled}");
        assert!(disabled.contains("# keep wasm comment"), "{disabled}");
        assert!(disabled.contains("enabled: false # keep inline"), "{disabled}");
        let parsed: Value = serde_yaml::from_str(&disabled).unwrap();
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.wasm"]["enabled"].as_bool(),
            Some(false)
        );
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.ext"]["enabled"].as_bool(),
            Some(true)
        );

        // Missing section/entry is created without touching other content.
        let created = patch_plugin_enabled(
            "schema_version: 1\nid: global\n# trailing\n",
            "com.example.wasm2",
            false,
        );
        assert!(created.contains("# trailing"), "{created}");
        let parsed: Value = serde_yaml::from_str(&created).unwrap();
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.wasm2"]["enabled"].as_bool(),
            Some(false)
        );
    }

    #[test]
    fn wasm_defaults_parse_patch_and_memory_conversion() {
        assert_eq!(parse_wasm_defaults(": not yaml : ["), WasmDefaults::default());
        assert_eq!(parse_wasm_defaults(""), WasmDefaults::default());

        let parsed = parse_wasm_defaults(
            "plugins:\n  wasm:\n    timeout_ms: 2500\n    max_memory_bytes: 33554432\n    max_fuel: 12345678\n",
        );
        assert_eq!(parsed.timeout_ms, 2500);
        assert_eq!(parsed.max_memory_bytes, 32 * 1024 * 1024);
        assert_eq!(parsed.max_fuel, 12_345_678);

        // Out-of-range or malformed values keep built-in defaults.
        let invalid = parse_wasm_defaults(
            "plugins:\n  wasm:\n    timeout_ms: 5\n    max_memory_bytes: 1\n    max_fuel: nope\n",
        );
        assert_eq!(invalid, WasmDefaults::default());

        assert_eq!(parse_wasm_memory_mib("16"), Some(16 * 1024 * 1024));
        assert_eq!(parse_wasm_memory_mib("1.5"), Some(1572864));
        assert_eq!(parse_wasm_memory_mib(" 64 "), Some(64 * 1024 * 1024));
        assert_eq!(parse_wasm_memory_mib("0"), None);
        assert_eq!(parse_wasm_memory_mib("65"), None);
        assert_eq!(parse_wasm_memory_mib("abc"), None);
        assert_eq!(format_wasm_memory_mib(16 * 1024 * 1024), "16");
        assert_eq!(format_wasm_memory_mib(1572864), "1.5");

        let base = "schema_version: 1\nid: global\nkind: global\n# keep global comment\nplugins:\n  # keep plugins comment\n  entries:\n    com.example.wasm:\n      # keep entry comment\n      enabled: true\n";
        let patched = patch_wasm_default_max_memory_bytes(base, 32 * 1024 * 1024);
        let patched = patch_wasm_default_max_fuel(&patched, 250_000_000);
        let patched = patch_wasm_default_timeout_ms(&patched, 2500);
        assert!(patched.contains("# keep global comment"), "{patched}");
        assert!(patched.contains("# keep plugins comment"), "{patched}");
        assert!(patched.contains("# keep entry comment"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(
            parsed["plugins"]["wasm"]["max_memory_bytes"].as_u64(),
            Some(32 * 1024 * 1024)
        );
        assert_eq!(parsed["plugins"]["wasm"]["max_fuel"].as_u64(), Some(250_000_000));
        assert_eq!(parsed["plugins"]["wasm"]["timeout_ms"].as_u64(), Some(2500));
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.wasm"]["enabled"].as_bool(),
            Some(true)
        );
        let resolved = parse_wasm_defaults(&patched);
        assert_eq!(resolved.timeout_ms, 2500);
        assert_eq!(resolved.max_memory_bytes, 32 * 1024 * 1024);
        assert_eq!(resolved.max_fuel, 250_000_000);

        // Missing plugins section is created at the end without losing comments.
        let created = patch_wasm_default_timeout_ms(
            "schema_version: 1\nid: global\n# trailing\n",
            1200,
        );
        assert!(created.contains("# trailing"), "{created}");
        let parsed: Value = serde_yaml::from_str(&created).unwrap();
        assert_eq!(parsed["plugins"]["wasm"]["timeout_ms"].as_u64(), Some(1200));
    }

    #[test]
    fn font_weights_and_terminal_cursor_settings_parse_and_patch() {
        let yaml = "app:\n  font:\n    font_weight: 500\n    font_weight_bold: 800\nterminal:\n  cursor_shape: beam\n  cursor_blink: false\n";
        let extra = parse_extra_settings(yaml);
        assert_eq!(extra.terminal.cursor_shape, CursorShapePref::Beam);
        assert!(!extra.terminal.cursor_blink);
        let settings = crate::workspace_config::parse_global_settings(yaml);
        assert_eq!(settings.font_weight, 500);
        assert_eq!(settings.font_weight_bold, 800);
        let defaults = crate::workspace_config::parse_global_settings("app:\n  font: {}\n");
        assert_eq!(defaults.font_weight, 400);
        assert_eq!(defaults.font_weight_bold, 700);
        let out_of_range = crate::workspace_config::parse_global_settings(
            "app:\n  font:\n    font_weight: 1200\n    font_weight_bold: 0\n",
        );
        assert_eq!(out_of_range.font_weight, 400);
        assert_eq!(out_of_range.font_weight_bold, 700);
        assert_eq!(CursorShapePref::parse("bar"), Some(CursorShapePref::Beam));
        assert_eq!(CursorShapePref::parse("underline"), Some(CursorShapePref::Underline));
        assert_eq!(CursorShapePref::parse("nope"), None);

        let base = "schema_version: 1\nid: global\n# keep comment\n";
        let patched = patch_font_weight(base, 600);
        let patched = patch_font_weight_bold(&patched, 800);
        let patched = patch_terminal_cursor_shape(&patched, CursorShapePref::Underline);
        let patched = patch_terminal_cursor_blink(&patched, false);
        assert!(patched.contains("# keep comment"));
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["app"]["font"]["font_weight"].as_u64(), Some(600));
        assert_eq!(parsed["app"]["font"]["font_weight_bold"].as_u64(), Some(800));
        assert_eq!(parsed["terminal"]["cursor_shape"].as_str(), Some("underline"));
        assert_eq!(parsed["terminal"]["cursor_blink"].as_bool(), Some(false));
        let extra = parse_extra_settings(&patched);
        assert_eq!(extra.terminal.cursor_shape, CursorShapePref::Underline);
        assert!(!extra.terminal.cursor_blink);
    }

    #[test]
    fn strip_yaml_comments_hides_comments_but_keeps_values() {
        let source = "# header\nschema_version: 1\nid: global\nkind: global\n# section\napp:\n  locale: zh-CN # inline\n  color: '#FF6B6B'\n  note: \"a # b\"\n  tag: foo#bar\n  script: |\n    # shell comment kept\n    echo hi # shell inline kept\n\nworkspace:\n  restore_layout: true # trailing\n# tail\n";
        let stripped = strip_yaml_comments(source);
        assert!(!stripped.contains("header"), "{stripped}");
        assert!(!stripped.contains("section"), "{stripped}");
        assert!(!stripped.contains("# inline"), "{stripped}");
        assert!(!stripped.contains("# trailing"), "{stripped}");
        assert!(!stripped.contains("tail"), "{stripped}");
        assert!(stripped.contains("schema_version: 1"), "{stripped}");
        assert!(stripped.contains("locale: zh-CN"), "{stripped}");
        assert!(stripped.contains("color: '#FF6B6B'"), "{stripped}");
        assert!(stripped.contains("note: \"a # b\""), "{stripped}");
        assert!(stripped.contains("tag: foo#bar"), "{stripped}");
        assert!(stripped.contains("    # shell comment kept"), "{stripped}");
        assert!(stripped.contains("    echo hi # shell inline kept"), "{stripped}");
        assert!(stripped.contains("restore_layout: true"), "{stripped}");
        assert!(stripped.ends_with('\n'));
        assert!(config_text_is_valid(&stripped), "{stripped}");
    }

    #[test]
    fn list_text_and_config_validation_helpers() {
        assert_eq!(
            text_to_list(" a, b\nc，d ,, "),
            vec!["a".to_string(), "b".to_string(), "c".to_string(), "d".to_string()]
        );
        assert_eq!(list_to_text(&["a".into(), "b".into()]), "a, b");
        assert!(config_text_is_valid("id: global\nkind: global\n"));
        assert!(!config_text_is_valid("id: [unclosed\n"));
        assert!(!config_text_is_valid("- just\n- a list\n"));
        assert!(is_valid_secret_ref("secret://mcp/server/token"));
        assert!(!is_valid_secret_ref("secret://mcp/server"));
        assert!(!is_valid_secret_ref("plaintext"));
        assert!(parse_ip_cidr("10.0.0.0/8").is_some());
        assert!(parse_ip_cidr("::1/128").is_some());
        assert!(parse_ip_cidr("10.0.0.0/33").is_none());
        assert!(parse_ip_cidr("nope").is_none());
        assert!(is_valid_host_entry("localhost"));
        assert!(is_valid_host_entry("127.0.0.1:8787"));
        assert!(is_valid_host_entry("[::1]:8080"));
        assert!(!is_valid_host_entry("::1"));
        assert!(is_valid_origin_entry("http://localhost:3000"));
        assert!(is_valid_origin_entry("https://example.com/"));
        assert!(!is_valid_origin_entry("http://localhost:3000/path"));
        assert!(!is_valid_origin_entry("ftp://example.com"));
    }

    #[test]
    fn logging_form_parse_patch_preserves_comments_and_groups() {
        let base = "# keep global comment\nlogging:\n  # keep level comment\n  level: debug\n  highlights_enabled: true\n  highlights:\n    - id: errors\n      pattern: '(?i)error'\n      match_mode: regex\n  app:\n    # keep app comment\n    rotation:\n      max_size_mb: 20\n";
        let mut form = parse_logging_form(base);
        assert_eq!(form.level, "debug");
        assert!(form.highlights_enabled);
        assert!(form.app_enabled);
        form.level = "warn".into();
        form.sessions_enabled = true;
        form.sessions_max_size_mb = "64".into();
        let patched = patch_logging_form(base, &form);
        assert!(patched.contains("# keep global comment"), "{patched}");
        assert!(patched.contains("# keep app comment"), "{patched}");
        assert!(patched.contains("level: warn"), "{patched}");
        assert!(patched.contains("max_size_mb: 64"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(parsed["logging"]["level"].as_str(), Some("warn"));
        assert_eq!(parsed["logging"]["sessions"]["enabled"].as_bool(), Some(true));
        assert_eq!(
            parsed["logging"]["sessions"]["rotation"]["max_size_mb"].as_u64(),
            Some(64)
        );
        assert_eq!(parsed["logging"]["highlights"][0]["id"].as_str(), Some("errors"));
        assert!(validate_logging_form(&form).is_empty());
        form.sessions_max_size_mb = "0".into();
        assert!(!validate_logging_form(&form).is_empty());
    }

    #[test]
    fn patch_yaml_block_replaces_nested_section() {
        let base = "logging:\n  # keep\n  highlights:\n    - id: old\n      pattern: OLD\n  timezone: utc\n";
        let groups = std::collections::BTreeMap::from([(
            "prod".to_string(),
            dotterm_logging::HighlightGroupConfig {
                name: "Prod".into(),
                enabled: true,
                sessions: vec!["prod-ssh".into()],
                groups: vec!["prod-group".into()],
                rules: vec![dotterm_logging::HighlightRule {
                    id: "err".into(),
                    name: None,
                    enabled: true,
                    match_mode: dotterm_logging::HighlightMatchMode::Literal,
                    pattern: "ERROR".into(),
                    scope: dotterm_logging::HighlightScope::Both,
                    style: dotterm_logging::HighlightStyle::default(),
                    priority: 0,
                    action: dotterm_logging::HighlightAction::Highlight,
                }],
            },
        )]);
        let out = patch_yaml_path(
            base,
            &["logging", "highlight_groups"],
            PatchValue::Yaml(render_highlight_groups_yaml(&groups)),
        );
        assert!(out.contains("# keep"), "{out}");
        assert!(out.contains("timezone: utc"), "{out}");
        let parsed: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(
            parsed["logging"]["highlight_groups"]["prod"]["rules"][0]["match_mode"].as_str(),
            Some("literal")
        );
        let out2 = patch_yaml_path(
            &out,
            &["logging", "highlight_groups"],
            PatchValue::Yaml("{}".into()),
        );
        let parsed2: Value = serde_yaml::from_str(&out2).unwrap();
        assert!(parsed2["logging"]["highlight_groups"].as_mapping().unwrap().is_empty());
    }

    #[test]
    fn logging_form_round_trips_session_group_and_profile_defaults() {
        let base = "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: false\n    group_defaults:\n      prod: true\n      dev: false\n    profile_defaults:\n      prod-db: false\n";
        let mut form = parse_logging_form(base);
        assert_eq!(form.sessions_group_defaults.get("prod"), Some(&true));
        assert_eq!(form.sessions_profile_defaults.get("prod-db"), Some(&false));
        form.sessions_group_defaults.insert("dev".into(), true);
        form.sessions_profile_defaults.remove("prod-db");
        let patched = patch_logging_form(base, &form);
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(
            parsed["logging"]["sessions"]["group_defaults"]["prod"].as_bool(),
            Some(true)
        );
        assert_eq!(
            parsed["logging"]["sessions"]["group_defaults"]["dev"].as_bool(),
            Some(true)
        );
        assert!(parsed["logging"]["sessions"]["profile_defaults"]
            .as_mapping()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn unique_id_from_name_slugs_and_deduplicates() {
        let existing = std::collections::HashSet::from([
            "view-logs".to_string(),
            "view-logs-2".to_string(),
        ]);
        assert_eq!(
            unique_id_from_name("View Logs", "cmd", |id| existing.contains(id)),
            "view-logs-3"
        );
        assert_eq!(
            unique_id_from_name("  Deploy_Prod! ", "cmd", |id| existing.contains(id)),
            "deploy-prod"
        );
        // Non-ASCII names fall back to the prefix and still deduplicate.
        assert_eq!(
            unique_id_from_name("查看日志", "hl-group", |_| false),
            "hl-group"
        );
        assert_eq!(
            unique_id_from_name("查看日志", "hl-group", |id| id == "hl-group"),
            "hl-group-2"
        );
    }

}
