//! Typed log-highlight rule model, validation and compiled matching (docs/08 §5).
//!
//! Highlighting is a display-layer overlay: this module only turns rule
//! configuration into compiled linear-time (`regex`) matchers and maps a line
//! of text to highlight spans. It never mutates the terminal model, session
//! deltas or IPC payloads.
//!
//! The model lives here (rather than in `crates/profile`) so that the Profile
//! schema (`global.logging.highlights`) and the runtime renderer share one
//! definition and one set of validation semantics.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use rabby_theme::TokenKey;
use regex::{Regex, RegexSet};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Maximum pattern length in Unicode scalar values (docs/08 §5.1).
pub const MAX_HIGHLIGHT_PATTERN_LEN: usize = 512;

/// Rule count above which Profile validation emits a performance warning.
pub const MAX_HIGHLIGHT_RULES: usize = 50;

/// Text segments longer than this are not scanned with user regex rules (the
/// terminal highlighter passes the bytes through unchanged), preventing
/// pathological backtracking/scan cost on huge log lines. Pure literal rule
/// sets still scan long segments with a sliding window.
pub const MAX_HIGHLIGHT_SEGMENT_CHARS: usize = 2048;

/// Overlap context (characters) kept between sliding windows for pure literal
/// rules scanning long text segments (2048 core + 512 context).
pub const HIGHLIGHT_LITERAL_CONTEXT_CHARS: usize = 512;

mod defaults;
mod unsafe_regex;

pub use defaults::default_highlight_rules;
pub use unsafe_regex::unsafe_regex_reason;
use unsafe_regex::unsafe_regex_reason as detect_unsafe_regex;

fn default_true() -> bool {
    true
}

// ---------------------------------------------------------------------------
// Scope / action / color
// ---------------------------------------------------------------------------

/// Which display surface a rule applies to (`terminal_output` | `app_log` | `both`).
///
/// Unknown values are preserved (instead of failing typed deserialization) so
/// Profile validation can report a precise per-rule diagnostic and other rules
/// keep working; the renderer treats them as invalid and skips the rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HighlightScope {
    TerminalOutput,
    AppLog,
    Both,
    Unknown(String),
}

/// Concrete surface used when compiling a rule set for a display path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightScopeKind {
    TerminalOutput,
    AppLog,
}

impl Default for HighlightScope {
    fn default() -> Self {
        Self::Both
    }
}

impl HighlightScope {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "terminal_output" => Self::TerminalOutput,
            "app_log" => Self::AppLog,
            "both" => Self::Both,
            other => Self::Unknown(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::TerminalOutput => "terminal_output",
            Self::AppLog => "app_log",
            Self::Both => "both",
            Self::Unknown(raw) => raw.as_str(),
        }
    }

    pub fn is_valid(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }

    /// Whether a rule with this scope applies on `kind`. Unknown scopes never match.
    pub fn applies_to(&self, kind: HighlightScopeKind) -> bool {
        match self {
            Self::TerminalOutput => kind == HighlightScopeKind::TerminalOutput,
            Self::AppLog => kind == HighlightScopeKind::AppLog,
            Self::Both => true,
            Self::Unknown(_) => false,
        }
    }

    pub fn raw_value(&self) -> Option<&str> {
        match self {
            Self::Unknown(raw) => Some(raw.as_str()),
            _ => None,
        }
    }
}

impl Serialize for HighlightScope {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HighlightScope {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse(&raw))
    }
}

/// Schema-only mirror listing the supported scopes for editor completion/schema.
#[derive(JsonSchema)]
#[allow(dead_code)]
#[serde(rename_all = "snake_case")]
enum HighlightScopeSchema {
    TerminalOutput,
    AppLog,
    Both,
}

/// Rule action. Only `highlight` is implemented; `alert`/`badge` are reserved
/// and currently ignored (with a warning diagnostic). Unknown values are kept
/// for validation so one bad rule does not break the rest of the Profile.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HighlightAction {
    Highlight,
    Alert,
    Badge,
    Unknown(String),
}

impl Default for HighlightAction {
    fn default() -> Self {
        Self::Highlight
    }
}

impl HighlightAction {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "highlight" => Self::Highlight,
            "alert" => Self::Alert,
            "badge" => Self::Badge,
            other => Self::Unknown(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Highlight => "highlight",
            Self::Alert => "alert",
            Self::Badge => "badge",
            Self::Unknown(raw) => raw.as_str(),
        }
    }

    pub fn is_valid(&self) -> bool {
        !matches!(self, Self::Unknown(_))
    }

    pub fn is_implemented(&self) -> bool {
        matches!(self, Self::Highlight)
    }

    pub fn raw_value(&self) -> Option<&str> {
        match self {
            Self::Unknown(raw) => Some(raw.as_str()),
            _ => None,
        }
    }
}

impl Serialize for HighlightAction {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HighlightAction {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse(&raw))
    }
}

#[derive(JsonSchema)]
#[allow(dead_code)]
#[serde(rename_all = "snake_case")]
enum HighlightActionSchema {
    Highlight,
    Alert,
    Badge,
}

/// Highlight color: `#RGB` / `#RRGGBB` hex or `token:<theme-token>`.
///
/// Invalid raw strings are preserved in [`HighlightColor::Invalid`] so
/// validation can point at the exact rule/field instead of rejecting the whole
/// Profile document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HighlightColor {
    Hex(String),
    Token(String),
    Invalid(String),
}

impl HighlightColor {
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.starts_with("token:") {
            Self::Token(trimmed.to_string())
        } else if trimmed.starts_with('#') {
            Self::Hex(trimmed.to_string())
        } else {
            Self::Invalid(trimmed.to_string())
        }
    }

    pub fn as_raw(&self) -> &str {
        match self {
            Self::Hex(raw) | Self::Token(raw) | Self::Invalid(raw) => raw.as_str(),
        }
    }

    /// Resolve to a concrete RGB color or a theme token key.
    pub fn resolve(&self) -> Result<ResolvedHighlightColor, HighlightColorError> {
        match self {
            Self::Hex(raw) => parse_hex_color(raw).map(|(r, g, b)| ResolvedHighlightColor::Rgb(r, g, b)),
            Self::Token(raw) => {
                let name = raw.strip_prefix("token:").unwrap_or("");
                TokenKey::from_name(name)
                    .map(ResolvedHighlightColor::Token)
                    .ok_or_else(|| HighlightColorError::UnknownToken(name.to_string()))
            }
            Self::Invalid(raw) => Err(HighlightColorError::InvalidFormat(raw.clone())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResolvedHighlightColor {
    Rgb(u8, u8, u8),
    Token(TokenKey),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HighlightColorError {
    #[error("invalid hex color `{0}` (expected #RGB or #RRGGBB)")]
    InvalidHex(String),
    #[error("unknown theme token `{0}` (see docs/07-theme-design.md)")]
    UnknownToken(String),
    #[error("invalid color `{0}` (expected #RGB, #RRGGBB or token:<name>)")]
    InvalidFormat(String),
}

fn parse_hex_color(raw: &str) -> Result<(u8, u8, u8), HighlightColorError> {
    let hex = raw
        .strip_prefix('#')
        .ok_or_else(|| HighlightColorError::InvalidFormat(raw.to_string()))?;
    let parse = |part: &str| {
        u8::from_str_radix(part, 16)
            .map_err(|_| HighlightColorError::InvalidHex(raw.to_string()))
    };
    match hex.len() {
        3 => {
            let r = parse(&hex[0..1])?.saturating_mul(17);
            let g = parse(&hex[1..2])?.saturating_mul(17);
            let b = parse(&hex[2..3])?.saturating_mul(17);
            Ok((r, g, b))
        }
        6 => {
            let r = parse(&hex[0..2])?;
            let g = parse(&hex[2..4])?;
            let b = parse(&hex[4..6])?;
            Ok((r, g, b))
        }
        _ => Err(HighlightColorError::InvalidHex(raw.to_string())),
    }
}

impl Serialize for HighlightColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_raw())
    }
}

impl<'de> Deserialize<'de> for HighlightColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::parse(&raw))
    }
}

// ---------------------------------------------------------------------------
// Style / rule model
// ---------------------------------------------------------------------------

/// Style overlay for a highlight. `None` preserves whatever ANSI/theme style
/// the cell already had; `Some(bool)` explicitly forces (`true`) or clears
/// (`false`) that attribute.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HighlightStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub fg: Option<HighlightColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub bg: Option<HighlightColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invert: Option<bool>,
}

impl HighlightStyle {
    /// True when the rule specifies nothing at all (a no-op rule).
    pub fn is_noop(&self) -> bool {
        self.fg.is_none()
            && self.bg.is_none()
            && self.bold.is_none()
            && self.italic.is_none()
            && self.underline.is_none()
            && self.strikethrough.is_none()
            && self.invert.is_none()
    }
}

/// How a rule's `pattern` is interpreted.
///
/// `regex` (default) uses the linear-time `regex` engine.
/// `literal` performs a plain substring match (implemented by escaping the
/// pattern before compiling), so characters like `.`, `[`, `(`, `*` match
/// themselves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HighlightMatchMode {
    #[default]
    Regex,
    Literal,
}

impl HighlightMatchMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Regex => "regex",
            Self::Literal => "literal",
        }
    }
}

/// One `logging.highlights` entry (docs/08 §5.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HighlightRule {
    /// Stable rule id (also shown in Profile diagnostics).
    pub id: String,
    /// Optional human-readable name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Pattern interpretation: `regex` (default) or `literal` (plain substring).
    #[serde(default)]
    pub match_mode: HighlightMatchMode,
    /// Case-sensitive matching (default `false`, matching the GUI default).
    #[serde(default)]
    pub case_sensitive: bool,
    /// Match whole words only (literal mode: `\b...\b`; ignored for regex).
    #[serde(default)]
    pub whole_word: bool,
    /// Rust `regex` pattern (linear-time engine, no backtracking) when
    /// `match_mode: regex`, or a literal substring when `match_mode: literal`.
    pub pattern: String,
    #[serde(default)]
    #[schemars(with = "HighlightScopeSchema")]
    pub scope: HighlightScope,
    #[serde(default)]
    pub style: HighlightStyle,
    /// Higher wins; equal priorities keep configuration order.
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    #[schemars(with = "HighlightActionSchema")]
    pub action: HighlightAction,
}

// ---------------------------------------------------------------------------
// Validation findings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightFindingKind {
    EmptyId,
    DuplicateId,
    EmptyPattern,
    PatternTooLong,
    UnsafeRegex,
    InvalidRegex,
    InvalidFg,
    InvalidBg,
    InvalidScope,
    UnknownScope,
    InvalidAction,
    UnknownAction,
    UnsupportedAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightField {
    Id,
    Pattern,
    StyleFg,
    StyleBg,
    Scope,
    Action,
    /// The rule object itself (`/logging/highlights/<index>`).
    Rule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightFinding {
    pub rule_index: usize,
    /// Rule id as configured (possibly empty or duplicated).
    pub rule_id: String,
    pub severity: HighlightSeverity,
    pub kind: HighlightFindingKind,
    pub field: Option<HighlightField>,
    pub message: String,
}

impl HighlightFinding {
    /// Whether this finding disables the rule for rendering/compilation.
    pub fn disables_rule(&self) -> bool {
        self.severity == HighlightSeverity::Error
            || matches!(self.kind, HighlightFindingKind::UnsupportedAction)
    }
}

/// Validate a full rule list. Returns per-rule findings (rule order preserved)
/// plus duplicate-id checks. Rule-count performance hints are emitted by the
/// Profile validator because they attach to the `highlights` array pointer.
pub fn validate_highlight_rules(rules: &[HighlightRule]) -> Vec<HighlightFinding> {
    let mut findings = Vec::new();
    let mut seen_ids: HashSet<&str> = HashSet::new();
    for (index, rule) in rules.iter().enumerate() {
        let id = rule.id.as_str();
        let label = if id.is_empty() { "<empty id>".to_string() } else { id.to_string() };

        if id.trim().is_empty() {
            findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind: HighlightFindingKind::EmptyId,
                field: Some(HighlightField::Id),
                message: format!("highlight rule #{index}: id must not be empty"),
            });
        } else if !seen_ids.insert(id) {
            findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind: HighlightFindingKind::DuplicateId,
                field: Some(HighlightField::Id),
                message: format!("highlight rule '{id}': duplicate id; later rule is disabled"),
            });
        }

        let pattern_len = rule.pattern.chars().count();
        if rule.pattern.is_empty() {
            findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind: HighlightFindingKind::EmptyPattern,
                field: Some(HighlightField::Pattern),
                message: format!("highlight rule '{label}': pattern must not be empty"),
            });
        } else if pattern_len > MAX_HIGHLIGHT_PATTERN_LEN {
            findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind: HighlightFindingKind::PatternTooLong,
                field: Some(HighlightField::Pattern),
                message: format!(
                    "highlight rule '{label}': pattern length {pattern_len} exceeds maximum \
                     {MAX_HIGHLIGHT_PATTERN_LEN} characters"
                ),
            });
        } else if let Err(err) = compile_highlight_rule_pattern(rule) {
            let kind = match err {
                HighlightPatternError::Unsafe(_) => HighlightFindingKind::UnsafeRegex,
                _ => HighlightFindingKind::InvalidRegex,
            };
            findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind,
                field: Some(HighlightField::Pattern),
                message: format!("highlight rule '{label}': {err}"),
            });
        }

        if let Some(fg) = &rule.style.fg {
            if let Err(err) = fg.resolve() {
                findings.push(HighlightFinding {
                    rule_index: index,
                    rule_id: id.to_string(),
                    severity: HighlightSeverity::Error,
                    kind: HighlightFindingKind::InvalidFg,
                    field: Some(HighlightField::StyleFg),
                    message: format!("highlight rule '{label}': style.fg: {err}"),
                });
            }
        }
        if let Some(bg) = &rule.style.bg {
            if let Err(err) = bg.resolve() {
                findings.push(HighlightFinding {
                    rule_index: index,
                    rule_id: id.to_string(),
                    severity: HighlightSeverity::Error,
                    kind: HighlightFindingKind::InvalidBg,
                    field: Some(HighlightField::StyleBg),
                    message: format!("highlight rule '{label}': style.bg: {err}"),
                });
            }
        }

        match &rule.scope {
            HighlightScope::Unknown(raw) => findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind: HighlightFindingKind::UnknownScope,
                field: Some(HighlightField::Scope),
                message: format!(
                    "highlight rule '{label}': invalid scope '{raw}'; expected one of: \
                     terminal_output, app_log, both"
                ),
            }),
            _ => {}
        }

        match &rule.action {
            HighlightAction::Unknown(raw) => findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind: HighlightFindingKind::UnknownAction,
                field: Some(HighlightField::Action),
                message: format!(
                    "highlight rule '{label}': invalid action '{raw}'; expected one of: \
                     highlight, alert, badge"
                ),
            }),
            action if !action.is_implemented() => findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Warning,
                kind: HighlightFindingKind::UnsupportedAction,
                field: Some(HighlightField::Action),
                message: format!(
                    "highlight rule '{label}': action '{}' is not implemented yet; rule is ignored",
                    action.as_str()
                ),
            }),
            _ => {}
        }
    }
    findings
}

/// Compile a highlight pattern with the linear-time `regex` engine.
pub fn compile_highlight_pattern(pattern: &str) -> Result<Regex, HighlightPatternError> {
    compile_highlight_pattern_for_options(pattern, HighlightMatchMode::Regex, true, false)
}

/// Compile a rule pattern according to its [`HighlightMatchMode`] (legacy
/// case-sensitive helper; rule compilation uses [`compile_highlight_rule_pattern`]).
pub fn compile_highlight_pattern_for(
    pattern: &str,
    mode: HighlightMatchMode,
) -> Result<Regex, HighlightPatternError> {
    compile_highlight_pattern_for_options(pattern, mode, true, false)
}

/// Compile a rule's pattern honoring all rule options (case sensitivity,
/// literal escaping, whole-word literal boundaries and unsafe-regex rejection).
pub fn compile_highlight_rule_pattern(rule: &HighlightRule) -> Result<Regex, HighlightPatternError> {
    compile_highlight_pattern_for_options(
        &rule.pattern,
        rule.match_mode,
        rule.case_sensitive,
        rule.whole_word,
    )
}

pub fn compile_highlight_pattern_for_options(
    pattern: &str,
    mode: HighlightMatchMode,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Regex, HighlightPatternError> {
    if pattern.is_empty() {
        return Err(HighlightPatternError::Empty);
    }
    let len = pattern.chars().count();
    if len > MAX_HIGHLIGHT_PATTERN_LEN {
        return Err(HighlightPatternError::TooLong {
            len,
            max: MAX_HIGHLIGHT_PATTERN_LEN,
        });
    }
    let source = match mode {
        HighlightMatchMode::Regex => {
            if let Some(reason) = detect_unsafe_regex(pattern) {
                return Err(HighlightPatternError::Unsafe(reason.to_string()));
            }
            if case_sensitive {
                pattern.to_string()
            } else {
                format!("(?i:{pattern})")
            }
        }
        HighlightMatchMode::Literal => {
            let escaped = regex::escape(pattern);
            let core = if case_sensitive {
                escaped
            } else {
                format!("(?i:{escaped})")
            };
            if whole_word {
                format!(r"\b(?:{core})\b")
            } else {
                core
            }
        }
    };
    Regex::new(&source).map_err(|err| HighlightPatternError::Invalid(err.to_string()))
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HighlightPatternError {
    #[error("pattern must not be empty")]
    Empty,
    #[error("pattern length {len} exceeds maximum {max} characters")]
    TooLong { len: usize, max: usize },
    #[error("unsafe regex: {0}")]
    Unsafe(String),
    #[error("invalid regex: {0}")]
    Invalid(String),
}

// ---------------------------------------------------------------------------
// Compiled rules and matching
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CompiledHighlightRule {
    pub id: String,
    pub name: Option<String>,
    pub priority: i64,
    /// Original configuration index (tie-breaker for equal priorities).
    pub order: usize,
    pub scope: HighlightScope,
    pub pattern: Regex,
    pub style: HighlightStyle,
    pub match_mode: HighlightMatchMode,
    pub case_sensitive: bool,
    pub whole_word: bool,
}

/// Byte-range highlight span within one line of text. `rule` indexes into
/// [`HighlightRuleSet::rules`] (already sorted by precedence).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextHighlightSpan {
    pub start: usize,
    pub end: usize,
    pub rule: usize,
}

/// Precompiled rules for one display scope. Compilation is versioned by a
/// stable fingerprint so callers ([`HighlightRuleCache`]) can reuse the
/// compiled matchers until the configuration changes.
#[derive(Debug, Clone)]
pub struct HighlightRuleSet {
    scope: HighlightScopeKind,
    rules: Vec<CompiledHighlightRule>,
    /// Combined prefilter over every compiled pattern (single scan per text
    /// segment; segments that cannot match any rule skip per-rule scans).
    any_match: Option<RegexSet>,
    has_regex: bool,
    fingerprint: u64,
    skipped: usize,
}

impl HighlightRuleSet {
    /// Compile all enabled, valid `highlight` rules that apply to `scope`.
    /// Rules with error findings (invalid regex/color/scope/action, duplicate
    /// id, unsafe regex) or unimplemented actions are skipped without affecting
    /// the rest. Each pattern is compiled at most once.
    pub fn compile(config: &[HighlightRule], scope: HighlightScopeKind) -> Self {
        let mut seen_ids: HashSet<String> = HashSet::new();
        let mut compiled: Vec<CompiledHighlightRule> = Vec::new();
        let mut skipped = 0usize;
        for (order, rule) in config.iter().enumerate() {
            let id_ok = !rule.id.trim().is_empty() && seen_ids.insert(rule.id.clone());
            if !id_ok
                || !rule.enabled
                || !rule.scope.is_valid()
                || !rule.scope.applies_to(scope)
                || !rule.action.is_valid()
                || !rule.action.is_implemented()
            {
                skipped += 1;
                continue;
            }
            let colors_ok = rule.style.fg.as_ref().map(|c| c.resolve().is_ok()).unwrap_or(true)
                && rule.style.bg.as_ref().map(|c| c.resolve().is_ok()).unwrap_or(true);
            if !colors_ok {
                skipped += 1;
                continue;
            }
            match compile_highlight_rule_pattern(rule) {
                Ok(pattern) => compiled.push(CompiledHighlightRule {
                    id: rule.id.clone(),
                    name: rule.name.clone(),
                    priority: rule.priority,
                    order,
                    scope: rule.scope.clone(),
                    pattern,
                    style: rule.style.clone(),
                    match_mode: rule.match_mode,
                    case_sensitive: rule.case_sensitive,
                    whole_word: rule.whole_word,
                }),
                Err(_) => skipped += 1,
            }
        }
        // Higher priority first; equal priority keeps configuration order.
        compiled.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.order.cmp(&b.order))
        });
        let any_match = if compiled.is_empty() {
            None
        } else {
            let patterns: Vec<&str> = compiled.iter().map(|r| r.pattern.as_str()).collect();
            RegexSet::new(patterns).ok()
        };
        let has_regex = compiled.iter().any(|r| r.match_mode == HighlightMatchMode::Regex);
        let fingerprint = config_fingerprint(config, scope);
        Self {
            scope,
            rules: compiled,
            any_match,
            has_regex,
            fingerprint,
            skipped,
        }
    }

    /// Compute the configuration fingerprint without compiling.
    pub fn fingerprint_for(config: &[HighlightRule], scope: HighlightScopeKind) -> u64 {
        config_fingerprint(config, scope)
    }

    pub fn scope(&self) -> HighlightScopeKind {
        self.scope
    }

    pub fn rules(&self) -> &[CompiledHighlightRule] {
        &self.rules
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Whether any compiled rule uses regex mode (long text segments are then
    /// passed through untouched; only pure-literal sets scan long segments).
    pub fn has_regex_rules(&self) -> bool {
        self.has_regex
    }

    /// Whether every compiled rule is literal mode.
    pub fn all_literal_rules(&self) -> bool {
        !self.rules.is_empty() && !self.has_regex
    }

    /// Rules skipped during compilation (disabled, out-of-scope or invalid).
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// Resolve a line/segment of text to highlight spans.
    ///
    /// Semantics: candidates are tried in rule precedence order (priority desc,
    /// then configuration order); earlier rules claim characters first and
    /// later rules only fill still-unclaimed characters. Zero-length matches
    /// are ignored. Adjacent characters claimed by the same rule merge into one
    /// span. Segments longer than [`MAX_HIGHLIGHT_SEGMENT_CHARS`] are skipped
    /// for regex rule sets and scanned with a sliding window for pure-literal
    /// rule sets.
    pub fn match_line(&self, text: &str) -> Vec<TextHighlightSpan> {
        self.match_text(text)
    }

    /// Match a text segment with the anyMatch prefilter and long-segment
    /// safety rules (issue #32 feature 3 §8).
    pub fn match_text(&self, text: &str) -> Vec<TextHighlightSpan> {
        if self.rules.is_empty() || text.is_empty() {
            return Vec::new();
        }
        if let Some(prefilter) = &self.any_match {
            if !prefilter.is_match(text) {
                return Vec::new();
            }
        }
        let mut char_starts: Vec<usize> = text.char_indices().map(|(idx, _)| idx).collect();
        char_starts.push(text.len());
        let char_count = char_starts.len() - 1;
        if char_count == 0 {
            return Vec::new();
        }
        let mut candidates: Vec<(usize, usize, usize)> = Vec::new();
        if char_count > MAX_HIGHLIGHT_SEGMENT_CHARS {
            if self.has_regex {
                return Vec::new();
            }
            let mut core_start = 0usize;
            while core_start < char_count {
                let core_end = (core_start + MAX_HIGHLIGHT_SEGMENT_CHARS).min(char_count);
                let window_end = (core_end + HIGHLIGHT_LITERAL_CONTEXT_CHARS).min(char_count);
                self.collect_window_candidates(
                    text,
                    &char_starts,
                    core_start,
                    core_end,
                    window_end,
                    &mut candidates,
                );
                core_start = core_end;
            }
        } else {
            self.collect_window_candidates(
                text,
                &char_starts,
                0,
                char_count,
                char_count,
                &mut candidates,
            );
        }
        resolve_candidates(char_count, &char_starts, candidates)
    }

    fn collect_window_candidates(
        &self,
        text: &str,
        char_starts: &[usize],
        core_start: usize,
        core_end: usize,
        window_end: usize,
        out: &mut Vec<(usize, usize, usize)>,
    ) {
        let slice_start = char_starts[core_start];
        let slice_end = char_starts[window_end];
        let slice = &text[slice_start..slice_end];
        let mut local_chars: Vec<usize> = slice.char_indices().map(|(idx, _)| idx).collect();
        local_chars.push(slice.len());
        let char_count = char_starts.len() - 1;
        for (rule_index, rule) in self.rules.iter().enumerate() {
            for m in rule.pattern.find_iter(slice) {
                if m.start() >= m.end() {
                    continue;
                }
                let Some(local_start) = local_chars.binary_search(&m.start()).ok() else {
                    continue;
                };
                let Some(local_end) = local_chars.binary_search(&m.end()).ok() else {
                    continue;
                };
                let start = core_start + local_start;
                let end = core_start + local_end;
                // Matches starting in the overlap context belong to the next
                // window (where they are found as core matches).
                if start >= core_end && core_end < char_count {
                    continue;
                }
                if end > window_end {
                    continue;
                }
                if start < end {
                    out.push((rule_index, start, end));
                }
            }
        }
    }
}

fn resolve_candidates(
    char_count: usize,
    char_starts: &[usize],
    mut candidates: Vec<(usize, usize, usize)>,
) -> Vec<TextHighlightSpan> {
    if candidates.is_empty() {
        return Vec::new();
    }
    candidates.sort_by_key(|&(rule, start, end)| (rule, start, end));
    let mut owner: Vec<Option<usize>> = vec![None; char_count];
    for (rule, start, end) in candidates {
        let start = start.min(char_count);
        let end = end.min(char_count);
        for slot in owner.iter_mut().take(end).skip(start) {
            if slot.is_none() {
                *slot = Some(rule);
            }
        }
    }
    let mut spans = Vec::new();
    let mut c = 0usize;
    while c < char_count {
        let Some(rule_index) = owner[c] else {
            c += 1;
            continue;
        };
        let start_char = c;
        while c < char_count && owner[c] == Some(rule_index) {
            c += 1;
        }
        spans.push(TextHighlightSpan {
            start: char_starts[start_char],
            end: char_starts[c],
            rule: rule_index,
        });
    }
    spans
}

fn config_fingerprint(config: &[HighlightRule], scope: HighlightScopeKind) -> u64 {
    // Deterministic hash over the full rule configuration + scope; used only
    // to detect configuration changes for cache reuse (not security sensitive).
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    scope.hash(&mut hasher);
    config.hash(&mut hasher);
    hasher.finish()
}

/// Cached compiled rule sets keyed by configuration fingerprint + scope.
///
/// Multiple highlight groups can be active across different sessions at once,
/// so the cache keeps a bounded number of compiled rule sets (evicting the
/// oldest on overflow) and drops everything on [`Self::invalidate`] when the
/// global Profile changes.
#[derive(Debug, Clone, Default)]
pub struct HighlightRuleCache {
    cached: std::collections::HashMap<
        (u64, HighlightScopeKind),
        (u64, std::sync::Arc<HighlightRuleSet>),
    >,
    tick: u64,
}

impl HighlightRuleCache {
    const MAX_ENTRIES: usize = 32;

    pub fn new() -> Self {
        Self::default()
    }

    /// Return the compiled rule set, recompiling only when the configuration
    /// fingerprint or scope is not cached.
    pub fn get(
        &mut self,
        config: &[HighlightRule],
        scope: HighlightScopeKind,
    ) -> std::sync::Arc<HighlightRuleSet> {
        let fingerprint = HighlightRuleSet::fingerprint_for(config, scope);
        let key = (fingerprint, scope);
        if let Some((age, rules)) = self.cached.get_mut(&key) {
            self.tick = self.tick.wrapping_add(1);
            *age = self.tick;
            return rules.clone();
        }
        let compiled = std::sync::Arc::new(HighlightRuleSet::compile(config, scope));
        self.tick = self.tick.wrapping_add(1);
        self.cached.insert(key, (self.tick, compiled.clone()));
        if self.cached.len() > Self::MAX_ENTRIES {
            if let Some(oldest) = self
                .cached
                .iter()
                .min_by_key(|(_, (tick, _))| *tick)
                .map(|(k, _)| *k)
            {
                self.cached.remove(&oldest);
            }
        }
        compiled
    }

    /// Drop all cached compiled rules (next [`Self::get`] recompiles).
    pub fn invalidate(&mut self) {
        self.cached.clear();
    }

    pub fn is_cached(&self) -> bool {
        !self.cached.is_empty()
    }
}

#[cfg(test)]
mod tests;
