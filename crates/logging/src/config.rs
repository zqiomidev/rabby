//! Logging configuration model shared by Profile (`global.logging`,
//! `runtime.logging`) and the runtime log writers (docs/08 §4).
//!
//! All types are plain serde + JsonSchema so `crates/profile` can re-export
//! them directly in `Profile` without duplicating definitions. Rotation fields
//! are optional so that `extends` / terminal-profile overrides can set only the
//! fields they want to change; context defaults (app vs. session) are applied
//! by [`resolve_with_defaults`](RotationConfig::resolve_with_defaults).

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::time::TimestampFormatter;

use std::collections::BTreeMap;

use crate::highlights::HighlightRule;

/// Default bounded queue capacity between callers and the background writer.
pub const DEFAULT_QUEUE_CAPACITY: usize = 8192;

/// Default session log filename stem template (docs/08 §2, §4).
/// Rotation appends `.<timestamp>[.<seq>]` and the `.log` extension.
pub const DEFAULT_FILENAME_TEMPLATE: &str = "{profile}-{session}";

/// Default content timestamp template (RFC 3339 with milliseconds).
pub const DEFAULT_TIMESTAMP_TEMPLATE: &str = "{rfc3339}";

/// Maximum accepted filename template length in characters.
pub const MAX_FILENAME_TEMPLATE_LEN: usize = 200;

/// Maximum accepted timestamp template length in characters.
pub const MAX_TIMESTAMP_TEMPLATE_LEN: usize = 128;

/// Maximum accepted highlight default group display name length in characters.
pub const MAX_HIGHLIGHT_DEFAULT_NAME_LEN: usize = 64;

/// Fallback group directory name for sessions without a profile group.
pub const UNGROUPED_LOG_DIR: &str = "ungrouped";

/// Environment override for the app log directory (used by Core tests and
/// deployments). When set it takes precedence over `global.logging.app.dir`.
pub const LOG_DIR_ENV: &str = rabby_brand::ENV_LOG_DIR;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Default for LogLevel {
    fn default() -> Self {
        Self::Info
    }
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    pub fn as_uppercase(self) -> &'static str {
        match self {
            Self::Trace => "TRACE",
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Timezone {
    Local,
    Utc,
}

impl Default for Timezone {
    fn default() -> Self {
        Self::Local
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AppLogFormat {
    Text,
    Jsonl,
}

impl Default for AppLogFormat {
    fn default() -> Self {
        Self::Text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SessionLogFormat {
    Raw,
    Text,
    Jsonl,
}

impl Default for SessionLogFormat {
    fn default() -> Self {
        Self::Raw
    }
}

/// Which streams a session log records (docs/08 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SessionLogScope {
    Output,
    Input,
    Both,
}

impl Default for SessionLogScope {
    fn default() -> Self {
        Self::Output
    }
}

impl SessionLogScope {
    pub fn includes_output(self) -> bool {
        matches!(self, Self::Output | Self::Both)
    }

    pub fn includes_input(self) -> bool {
        matches!(self, Self::Input | Self::Both)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Output => "output",
            Self::Input => "input",
            Self::Both => "both",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RotationSchedule {
    Hourly,
    Daily,
    Weekly,
    None,
}

impl Default for RotationSchedule {
    fn default() -> Self {
        Self::Daily
    }
}

/// Partial rotation configuration as written in a Profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RotationConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<RotationSchedule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_files: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compress: Option<bool>,
    /// Maximum lifetime of the active file in hours (`0` = unlimited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_duration_hours: Option<u32>,
    /// Maximum number of newline-terminated lines per active file (`0` = unlimited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u64>,
}

/// Rotation configuration with all defaults applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedRotation {
    pub schedule: RotationSchedule,
    /// Maximum size of the active file in MiB before rotating (`> 0`).
    pub max_size_mb: u64,
    /// Number of archives to keep (`0` = unlimited).
    pub max_files: u32,
    /// Delete archives older than this many days (`0` = no age-based cleanup).
    pub max_age_days: u32,
    pub compress: bool,
    /// Rotate the active file after this many hours (`0` = unlimited).
    pub max_duration_hours: u32,
    /// Rotate the active file after this many lines (`0` = unlimited).
    pub max_lines: u64,
}

impl ResolvedRotation {
    /// Fixed app-log rotation: size-rotate at 1 MiB and keep at most 5 files,
    /// deleting the oldest archive; no time/age cleanup or compression.
    pub const fn app_default() -> Self {
        Self {
            schedule: RotationSchedule::None,
            max_size_mb: 1,
            max_files: 5,
            max_age_days: 0,
            compress: false,
            max_duration_hours: 0,
            max_lines: 0,
        }
    }

    /// Defaults for `global.logging.sessions.rotation` (docs/08 §4.1).
    pub const fn session_default() -> Self {
        Self {
            schedule: RotationSchedule::Daily,
            max_size_mb: 50,
            max_files: 20,
            max_age_days: 30,
            compress: false,
            max_duration_hours: 0,
            max_lines: 0,
        }
    }

    /// Size threshold in bytes (saturating).
    pub fn max_size_bytes(&self) -> u64 {
        self.max_size_mb.saturating_mul(1024 * 1024)
    }

    /// Overlay a partial profile override on top of these resolved values.
    pub fn overlay(&self, over: &RotationConfig) -> Self {
        over.resolve_with_defaults(*self)
    }
}

impl Default for ResolvedRotation {
    fn default() -> Self {
        Self::app_default()
    }
}

impl RotationConfig {
    /// Fill unset fields from `defaults`.
    pub fn resolve_with_defaults(&self, defaults: ResolvedRotation) -> ResolvedRotation {
        ResolvedRotation {
            schedule: self.schedule.unwrap_or(defaults.schedule),
            max_size_mb: self.max_size_mb.unwrap_or(defaults.max_size_mb),
            max_files: self.max_files.unwrap_or(defaults.max_files),
            max_age_days: self.max_age_days.unwrap_or(defaults.max_age_days),
            compress: self.compress.unwrap_or(defaults.compress),
            max_duration_hours: self
                .max_duration_hours
                .unwrap_or(defaults.max_duration_hours),
            max_lines: self.max_lines.unwrap_or(defaults.max_lines),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_filename_template() -> String {
    DEFAULT_FILENAME_TEMPLATE.to_string()
}

fn default_timestamp_template() -> String {
    DEFAULT_TIMESTAMP_TEMPLATE.to_string()
}

/// Sentinel/group value meaning the implicit default highlight group
/// (`logging.highlights`).
pub const DEFAULT_HIGHLIGHT_GROUP: &str = "default";

/// Debug / application log (`global.logging.app`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppLogConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// `None` uses the platform default log directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(default)]
    pub format: AppLogFormat,
}

impl Default for AppLogConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            dir: None,
            format: AppLogFormat::Text,
        }
    }
}

impl AppLogConfig {
    /// App logs always use the fixed 5 × 1 MiB size-rotation policy.
    pub fn resolved_rotation(&self) -> ResolvedRotation {
        ResolvedRotation::app_default()
    }
}

/// Session / terminal log (`global.logging.sessions`). Disabled by default.
///
/// Security note: session logs may contain sensitive program output; when
/// `enabled` is true the Profile/UI should warn the user. Keystroke logging is
/// controlled separately by `terminal_input` (default `false`) and can capture
/// passwords typed interactively (e.g. `sudo` or SSH prompts).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionLogConfig {
    /// Feature master switch for native session logging (default `true`).
    /// When `false`, no session starts recording automatically (including
    /// `runtime.logging` / default-on flags) and Core rejects explicit
    /// `session.logging` enable requests; user sub-config is preserved.
    #[serde(default = "default_true")]
    pub feature_enabled: bool,
    /// Persistent "record new sessions by default" flag (default `false`).
    #[serde(default)]
    pub enabled: bool,
    /// `None` uses `<platform log dir>/sessions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(default)]
    pub format: SessionLogFormat,
    #[serde(default = "default_true")]
    pub timestamps: bool,
    /// Timestamp template for text/jsonl content timestamps (docs/08 §2).
    #[serde(default = "default_timestamp_template")]
    pub timestamp_template: String,
    /// Log file stem template (docs/08 §2, §3). Rotation appends the
    /// archive timestamp/sequence and `.log` extension.
    #[serde(default = "default_filename_template")]
    pub filename_template: String,
    /// Which streams to record (default `output`).
    #[serde(default)]
    pub scope: SessionLogScope,
    /// Skip empty / whitespace-only lines in text and jsonl formats.
    #[serde(default)]
    pub skip_empty_lines: bool,
    /// Strip ANSI/control escape sequences in text/jsonl formats (default
    /// `true`). `raw` format ignores this and writes exact bytes.
    #[serde(default = "default_true")]
    pub strip_ansi: bool,
    /// Store logs in per-profile-group subdirectories under `dir` (default off).
    #[serde(default)]
    pub group_dirs: bool,
    #[serde(default)]
    pub rotation: RotationConfig,
    /// Per-profile-group recording defaults (`profiles.groups.<id>`), used
    /// when a session's Profile has no explicit `runtime.logging.enabled`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_defaults: BTreeMap<String, bool>,
    /// Per-profile (non-builtin session id) recording defaults. Overrides
    /// `group_defaults`; `runtime.logging` still wins.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profile_defaults: BTreeMap<String, bool>,
}

impl Default for SessionLogConfig {
    fn default() -> Self {
        Self {
            feature_enabled: true,
            enabled: false,
            dir: None,
            format: SessionLogFormat::Raw,
            timestamps: true,
            timestamp_template: default_timestamp_template(),
            filename_template: default_filename_template(),
            scope: SessionLogScope::Output,
            skip_empty_lines: false,
            strip_ansi: true,
            group_dirs: false,
            rotation: RotationConfig::default(),
            group_defaults: BTreeMap::new(),
            profile_defaults: BTreeMap::new(),
        }
    }
}

impl SessionLogConfig {
    pub fn resolved_rotation(&self) -> ResolvedRotation {
        self.rotation.resolve_with_defaults(ResolvedRotation::session_default())
    }
}

/// Terminal Profile override (`runtime.logging`, docs/08 §4.2). Every field is
/// optional so unset fields fall back to `global.logging` / `global.logging.sessions`.
///
/// `output: true` (or `input: true`) also enables session logging for that
/// Profile even when `global.logging.sessions.enabled` is false, matching
/// "也可由 terminal.runtime.logging 开启" (docs/08 §4.1).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerminalLoggingConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<SessionLogFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<RotationConfig>,
}

/// One named highlight group (`global.logging.highlight_groups.<id>`).
///
/// A group binds to one or more **non-builtin session** (Profile) ids. At
/// runtime a session picks the group whose `sessions` contains its profile id;
/// when no group matches, the top-level `logging.highlights` acts as the
/// default group (also used by built-in sessions, which cannot be bound). A
/// group with `enabled: false` explicitly turns highlighting off for its bound
/// sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HighlightGroupConfig {
    /// Human-readable group name.
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Bound non-builtin session (Profile) ids.
    #[serde(default)]
    pub sessions: Vec<String>,
    /// Bound profile group ids (`profiles.groups.<id>`); sessions in these
    /// groups inherit this highlight group unless overridden by `sessions`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    /// Highlight rules owned by this group.
    #[serde(default)]
    pub rules: Vec<HighlightRule>,
}

impl Default for HighlightGroupConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            sessions: Vec::new(),
            groups: Vec::new(),
            rules: Vec::new(),
        }
    }
}

/// Global logging section (`global.logging`, docs/08 §4.1).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoggingConfig {
    /// Debug log level; `None` resolves to `info`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<LogLevel>,
    /// Record terminal input into session logs (default `false`; sensitive).
    #[serde(default)]
    pub terminal_input: bool,
    #[serde(default)]
    pub timezone: Timezone,
    #[serde(default)]
    pub app: AppLogConfig,
    #[serde(default)]
    pub sessions: SessionLogConfig,
    /// Master switch for terminal highlighting (default `true`).
    #[serde(default = "default_true")]
    pub highlights_enabled: bool,
    /// Log / terminal highlight rules for the default group (docs/08 §5).
    /// Strongly typed; validation findings are emitted by `crates/profile` and
    /// the renderer compiles the valid rules (`crate::highlights`).
    #[serde(default)]
    pub highlights: Vec<HighlightRule>,
    /// Named highlight groups bound to config groups / profiles.
    #[serde(default)]
    pub highlight_groups: BTreeMap<String, HighlightGroupConfig>,
    /// Default highlight group for sessions without an explicit session /
    /// profile-group binding: empty / `"default"` uses the implicit default
    /// group `logging.highlights`; a named group id uses
    /// `logging.highlight_groups.<id>` instead (falling back to
    /// `logging.highlights` when the named group does not exist).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub highlight_default_group: String,
    /// Display name of the implicit default highlight group (empty falls back
    /// to the localized "默认组"/"Default group" label in the GUI).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub highlight_default_name: String,
    /// Profile group ids whose sessions explicitly disable highlighting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlight_disabled_groups: Vec<String>,
    /// Profile ids whose sessions explicitly disable highlighting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlight_disabled_sessions: Vec<String>,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: None,
            terminal_input: false,
            timezone: Timezone::Local,
            app: AppLogConfig::default(),
            sessions: SessionLogConfig::default(),
            highlights_enabled: true,
            highlights: Vec::new(),
            highlight_groups: BTreeMap::new(),
            highlight_default_group: String::new(),
            highlight_default_name: String::new(),
            highlight_disabled_groups: Vec::new(),
            highlight_disabled_sessions: Vec::new(),
        }
    }
}

impl LoggingConfig {
    /// Effective debug log level (defaults to `info`).
    pub fn level(&self) -> LogLevel {
        self.level.unwrap_or_default()
    }

    /// Resolve the highlight rules for one session.
    ///
    /// `profile_id` is the session's profile id. A highlight group binds to
    /// non-builtin session ids; if `profile_id` matches a group's `sessions`,
    /// that group wins (and a disabled group explicitly turns highlighting off
    /// for that session). Otherwise the default `logging.highlights` applies —
    /// built-in sessions always use the default group since they cannot be
    /// bound.
    pub fn resolve_highlight_rules(&self, profile_id: &str) -> Vec<HighlightRule> {
        self.resolve_highlight_rules_for(profile_id, None)
    }

    /// Resolve highlight rules with both the session Profile id and its
    /// optional profile group id. Explicit session bindings/overrides win over
    /// group bindings, which win over the default rules.
    pub fn resolve_highlight_rules_for(
        &self,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Vec<HighlightRule> {
        if !self.highlights_enabled {
            return Vec::new();
        }
        if !profile_id.is_empty() {
            if self.highlight_disabled_sessions.iter().any(|id| id == profile_id) {
                return Vec::new();
            }
            // `highlight_groups` is a BTreeMap: deterministic id order on ties.
            for group in self.highlight_groups.values() {
                if group.sessions.iter().any(|id| id == profile_id) {
                    return if group.enabled {
                        group.rules.clone()
                    } else {
                        Vec::new()
                    };
                }
            }
        }
        if let Some(group_id) = profile_group.map(str::trim).filter(|g| !g.is_empty()) {
            if self.highlight_disabled_groups.iter().any(|id| id == group_id) {
                return Vec::new();
            }
            for group in self.highlight_groups.values() {
                if group.groups.iter().any(|id| id == group_id) {
                    return if group.enabled {
                        group.rules.clone()
                    } else {
                        Vec::new()
                    };
                }
            }
        }
        self.resolve_default_highlight_rules()
    }

    /// Rules for the configurable default highlight group: a named group id
    /// in `highlight_default_group` (when it exists) wins, otherwise the
    /// implicit default group `logging.highlights`. A named default group with
    /// `enabled: false` turns highlighting off for fallback sessions.
    pub fn resolve_default_highlight_rules(&self) -> Vec<HighlightRule> {
        let target = self.highlight_default_group.trim();
        if !target.is_empty() && target != DEFAULT_HIGHLIGHT_GROUP {
            if let Some(group) = self.highlight_groups.get(target) {
                return if group.enabled {
                    group.rules.clone()
                } else {
                    Vec::new()
                };
            }
        }
        self.highlights.clone()
    }

    /// Resolve the app log settings with platform defaults and path expansion.
    pub fn resolve_app_log(&self) -> ResolvedAppLog {
        ResolvedAppLog {
            enabled: self.app.enabled,
            level: self.level(),
            timezone: self.timezone,
            dir: resolve_app_dir(self),
            format: self.app.format,
            rotation: self.app.resolved_rotation(),
        }
    }

    /// Resolve the effective session log settings by layering a terminal
    /// Profile's `runtime.logging` over `global.logging` (docs/08 §4.2).
    pub fn resolve_session_log(
        &self,
        terminal_override: Option<&TerminalLoggingConfig>,
    ) -> ResolvedSessionLog {
        self.resolve_session_log_for(terminal_override, "", None)
    }

    /// Resolve session logging for a specific session Profile: base global
    /// default, then profile-group default, then per-profile default, then the
    /// Profile's explicit `runtime.logging` override.
    pub fn resolve_session_log_for(
        &self,
        terminal_override: Option<&TerminalLoggingConfig>,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> ResolvedSessionLog {
        let base = &self.sessions;
        let mut enabled = base.enabled;
        if let Some(group) = profile_group.map(str::trim).filter(|g| !g.is_empty()) {
            if let Some(value) = base.group_defaults.get(group) {
                enabled = *value;
            }
        }
        if !profile_id.is_empty() {
            if let Some(value) = base.profile_defaults.get(profile_id) {
                enabled = *value;
            }
        }
        let filename_template =
            normalized_template(&base.filename_template, DEFAULT_FILENAME_TEMPLATE);
        let timestamp_template =
            normalized_template(&base.timestamp_template, DEFAULT_TIMESTAMP_TEMPLATE);
        let mut resolved = ResolvedSessionLog {
            enabled,
            input: base.scope.includes_input() || self.terminal_input,
            output: base.scope.includes_output(),
            format: base.format,
            timestamps: base.timestamps,
            timestamp_template,
            filename_template,
            skip_empty_lines: base.skip_empty_lines,
            strip_ansi: base.strip_ansi,
            group_dirs: base.group_dirs,
            profile_group: profile_group
                .map(str::trim)
                .filter(|group| !group.is_empty())
                .map(str::to_string),
            dir: base.dir.clone(),
            timezone: self.timezone,
            rotation: base.resolved_rotation(),
        };
        if let Some(over) = terminal_override {
            if let Some(rotation) = &over.rotation {
                resolved.rotation = resolved.rotation.overlay(rotation);
            }
            if let Some(enabled) = over.enabled {
                resolved.enabled = enabled;
            } else if over.output == Some(true) || over.input == Some(true) {
                resolved.enabled = true;
            }
            if let Some(input) = over.input {
                resolved.input = input;
            }
            if let Some(output) = over.output {
                resolved.output = output;
            }
            if let Some(format) = over.format {
                resolved.format = format;
            }
            if let Some(timestamps) = over.timestamps {
                resolved.timestamps = timestamps;
            }
            if let Some(template) = &over.timestamp_template {
                resolved.timestamp_template =
                    normalized_template(template, DEFAULT_TIMESTAMP_TEMPLATE);
            }
        }
        // Feature master switch: when off, never auto-record regardless of
        // default flags, bindings or `runtime.logging` overrides.
        if !base.feature_enabled {
            resolved.enabled = false;
        }
        resolved
    }
}

/// App log configuration after defaults + path resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAppLog {
    pub enabled: bool,
    pub level: LogLevel,
    pub timezone: Timezone,
    pub dir: PathBuf,
    pub format: AppLogFormat,
    pub rotation: ResolvedRotation,
}

/// Session log configuration after merging `global.logging` and
/// `runtime.logging`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSessionLog {
    pub enabled: bool,
    pub input: bool,
    pub output: bool,
    pub format: SessionLogFormat,
    pub timestamps: bool,
    pub timestamp_template: String,
    pub filename_template: String,
    pub skip_empty_lines: bool,
    pub strip_ansi: bool,
    pub group_dirs: bool,
    /// Profile group id (user group or virtual `__builtin__`/`__sshconfig__`)
    /// used for `{group}` and per-group subdirectories.
    pub profile_group: Option<String>,
    pub dir: Option<String>,
    pub timezone: Timezone,
    pub rotation: ResolvedRotation,
}

// ---------------------------------------------------------------------------
// Platform paths, `~` / variable expansion
// ---------------------------------------------------------------------------

/// User home directory (`HOME` on Unix, `USERPROFILE` on Windows).
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// Default log directory: `<data-root>/logs` (docs/08 §3, docs/09 §4).
///
/// The shared [`rabby_paths`] resolver chooses the data root: explicit
/// `RABBY_DATA_DIR`, opt-in portable `<install-root>/data` (`.portable`
/// marker or `RABBY_PORTABLE=1`), or the per-user data directory (Windows
/// `%APPDATA%\rabby`, macOS `~/Library/Application Support/rabby`, Linux
/// `$XDG_DATA_HOME/rabby`).
pub fn default_log_root() -> PathBuf {
    rabby_paths::logs_dir()
}

/// Base data directory used to anchor relative log directories
/// (`<data-root>`; e.g. `<install-root>/data` for portable installs or
/// `%APPDATA%\rabby` for installed builds).
pub fn default_base_dir() -> PathBuf {
    rabby_paths::data_root()
}

fn is_var_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_var_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn expand_env_vars(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '$' && i + 1 < chars.len() {
            if chars[i + 1] == '{' {
                if let Some(rel_end) = chars[i + 2..].iter().position(|&x| x == '}') {
                    let end = i + 2 + rel_end;
                    let name: String = chars[i + 2..end].iter().collect();
                    let original: String = chars[i..=end].iter().collect();
                    push_var(&mut out, &name, &original);
                    i = end + 1;
                    continue;
                }
            } else if is_var_start(chars[i + 1]) {
                let mut j = i + 1;
                while j < chars.len() && is_var_char(chars[j]) {
                    j += 1;
                }
                let name: String = chars[i + 1..j].iter().collect();
                let original: String = chars[i..j].iter().collect();
                push_var(&mut out, &name, &original);
                i = j;
                continue;
            }
        } else if c == '%' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&x| x == '%') {
                let end = i + 1 + rel_end;
                if end > i + 1 {
                    let name: String = chars[i + 1..end].iter().collect();
                    if name.chars().all(is_var_char) {
                        let original: String = chars[i..=end].iter().collect();
                        push_var(&mut out, &name, &original);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn push_var(out: &mut String, name: &str, original: &str) {
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => out.push_str(&value),
        _ => out.push_str(original),
    }
}

/// Expand `~`, `$VAR`, `${VAR}` and `%VAR%` in a path string. Undefined
/// variables are left literal (so a misconfigured Profile fails loudly at the
/// filesystem instead of silently writing somewhere unexpected).
pub fn expand_path(raw: &str) -> PathBuf {
    let expanded = expand_env_vars(raw);
    if expanded == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    }
    if let Some(rest) = expanded.strip_prefix("~/").or_else(|| expanded.strip_prefix("~\\")) {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(expanded)
}

/// Expand a Profile directory string and anchor relative paths under
/// [`default_base_dir`] (so `logs/sessions` resolves to `<base>/logs/sessions`).
pub fn resolve_dir_path(raw: &str) -> PathBuf {
    let expanded = expand_path(raw);
    if expanded.is_absolute() {
        expanded
    } else {
        default_base_dir().join(expanded)
    }
}

fn env_override_dir() -> Option<PathBuf> {
    std::env::var_os(LOG_DIR_ENV)
        .filter(|v| !v.is_empty())
        .map(|v| {
            let s = PathBuf::from(v);
            let raw = s.to_string_lossy().into_owned();
            expand_path(&raw)
        })
}

/// Resolve the app log directory: `RABBY_LOG_DIR` override, then
/// `logging.app.dir`, then the platform default.
pub fn resolve_app_dir(cfg: &LoggingConfig) -> PathBuf {
    if let Some(dir) = env_override_dir() {
        return dir;
    }
    if let Some(dir) = cfg.app.dir.as_deref() {
        if !dir.trim().is_empty() {
            return resolve_dir_path(dir);
        }
    }
    default_log_root()
}

impl SessionLogConfig {
    /// Resolve the session log directory: `sessions.dir` (relative paths under
    /// the base data dir), else `<log root>/sessions` (with
    /// `RABBY_LOG_DIR` respected for the root).
    pub fn resolve_dir(&self) -> PathBuf {
        if let Some(dir) = self.dir.as_deref() {
            if !dir.trim().is_empty() {
                return resolve_dir_path(dir);
            }
        }
        if let Some(root) = env_override_dir() {
            return root.join("sessions");
        }
        default_log_root().join("sessions")
    }
}

impl ResolvedSessionLog {
    /// Resolve the effective session log directory from this merged config.
    pub fn resolve_dir(&self) -> PathBuf {
        let cfg = SessionLogConfig {
            feature_enabled: true,
            enabled: self.enabled,
            dir: self.dir.clone(),
            format: self.format,
            timestamps: self.timestamps,
            timestamp_template: self.timestamp_template.clone(),
            filename_template: self.filename_template.clone(),
            scope: SessionLogScope::default(),
            skip_empty_lines: self.skip_empty_lines,
            strip_ansi: self.strip_ansi,
            group_dirs: self.group_dirs,
            rotation: RotationConfig::default(),
            group_defaults: BTreeMap::new(),
            profile_defaults: BTreeMap::new(),
        };
        let base = cfg.resolve_dir();
        if self.group_dirs {
            base.join(group_dir_name(self.profile_group.as_deref()))
        } else {
            base
        }
    }
}

/// Basic path validation shared by Profile L3 checks (does not touch the
/// filesystem and does not require the directory to exist).
pub fn validate_log_dir(raw: &str) -> Result<(), String> {
    if raw.trim().is_empty() {
        return Err("log directory must not be empty".into());
    }
    if raw.chars().any(|c| c.is_control()) {
        return Err("log directory must not contain control characters".into());
    }
    if let Some(ch) = raw.chars().find(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*')) {
        return Err(format!("log directory contains invalid character '{ch}'"));
    }
    Ok(())
}

/// Sanitize a string for use as a log file prefix component: keeps ASCII
/// alphanumerics, `-` and `_`, replacing everything else with `_`.
pub fn sanitize_prefix(raw: &str) -> String {
    let out: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    if out.is_empty() {
        "app".to_string()
    } else {
        out
    }
}

/// Build a filesystem-safe log file prefix from a Profile id and session id.
pub fn safe_file_prefix(profile_id: &str, session_id: &str) -> String {
    format!("{}-{}", sanitize_prefix(profile_id), sanitize_prefix(session_id))
}

fn normalized_template(raw: &str, default: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        default.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Sanitize a profile group id for use as a log subdirectory / `{group}`
/// variable. User group ids become filesystem-safe components; the reserved
/// virtual groups map to stable readable names; missing/empty groups fall
/// back to [`UNGROUPED_LOG_DIR`].
pub fn group_dir_name(group: Option<&str>) -> String {
    match group.map(str::trim).filter(|group| !group.is_empty()) {
        None => UNGROUPED_LOG_DIR.to_string(),
        Some(g) if g == "__builtin__" => "builtin".to_string(),
        Some(g) if g == "__sshconfig__" => "sshconfig".to_string(),
        Some(g) => {
            let sanitized: String = g
                .chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .take(64)
                .collect();
            if sanitized.is_empty() || !sanitized.chars().any(|c| c.is_alphanumeric()) {
                "group".to_string()
            } else {
                sanitized
            }
        }
    }
}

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
