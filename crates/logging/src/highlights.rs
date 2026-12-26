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

use dotterm_theme::TokenKey;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Maximum pattern length in Unicode scalar values (docs/08 §5.1).
pub const MAX_HIGHLIGHT_PATTERN_LEN: usize = 512;

/// Rule count above which Profile validation emits a performance warning.
pub const MAX_HIGHLIGHT_RULES: usize = 50;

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
/// `regex` (default, backward compatible) uses the linear-time `regex` engine.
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
        } else if let Err(err) = compile_highlight_pattern_for(&rule.pattern, rule.match_mode) {
            findings.push(HighlightFinding {
                rule_index: index,
                rule_id: id.to_string(),
                severity: HighlightSeverity::Error,
                kind: HighlightFindingKind::InvalidRegex,
                field: Some(HighlightField::Pattern),
                message: format!("highlight rule '{label}': invalid regex: {err}"),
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
    compile_highlight_pattern_for(pattern, HighlightMatchMode::Regex)
}

/// Compile a rule pattern according to its [`HighlightMatchMode`].
pub fn compile_highlight_pattern_for(
    pattern: &str,
    mode: HighlightMatchMode,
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
        HighlightMatchMode::Regex => pattern.to_string(),
        HighlightMatchMode::Literal => regex::escape(pattern),
    };
    Regex::new(&source).map_err(|err| HighlightPatternError::Invalid(err.to_string()))
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HighlightPatternError {
    #[error("pattern must not be empty")]
    Empty,
    #[error("pattern length {len} exceeds maximum {max} characters")]
    TooLong { len: usize, max: usize },
    #[error("{0}")]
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
    fingerprint: u64,
    skipped: usize,
}

impl HighlightRuleSet {
    /// Compile all enabled, valid `highlight` rules that apply to `scope`.
    /// Rules with error findings (invalid regex/color/scope/action, duplicate
    /// id) or unimplemented actions are skipped without affecting the rest.
    pub fn compile(config: &[HighlightRule], scope: HighlightScopeKind) -> Self {
        let findings = validate_highlight_rules(config);
        let mut disabled: HashSet<usize> = HashSet::new();
        for finding in &findings {
            if finding.disables_rule() {
                disabled.insert(finding.rule_index);
            }
        }
        let mut compiled: Vec<CompiledHighlightRule> = Vec::new();
        let mut skipped = 0usize;
        for (order, rule) in config.iter().enumerate() {
            if !rule.enabled || disabled.contains(&order) || !rule.scope.applies_to(scope) {
                skipped += 1;
                continue;
            }
            match compile_highlight_pattern_for(&rule.pattern, rule.match_mode) {
                Ok(pattern) => compiled.push(CompiledHighlightRule {
                    id: rule.id.clone(),
                    name: rule.name.clone(),
                    priority: rule.priority,
                    order,
                    scope: rule.scope.clone(),
                    pattern,
                    style: rule.style.clone(),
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
        let fingerprint = config_fingerprint(config, scope);
        Self {
            scope,
            rules: compiled,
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

    /// Rules skipped during compilation (disabled, out-of-scope or invalid).
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// Resolve a line of text to highlight spans.
    ///
    /// Semantics (docs/08 §5.1): candidates are tried in rule precedence order
    /// (priority desc, then configuration order); earlier rules claim
    /// characters first and later rules only fill still-unclaimed characters.
    /// Zero-length matches are ignored. Adjacent characters claimed by the
    /// same rule merge into one span.
    pub fn match_line(&self, text: &str) -> Vec<TextHighlightSpan> {
        if self.rules.is_empty() || text.is_empty() {
            return Vec::new();
        }
        let mut char_starts: Vec<usize> = text.char_indices().map(|(idx, _)| idx).collect();
        char_starts.push(text.len());
        let char_count = char_starts.len() - 1;
        if char_count == 0 {
            return Vec::new();
        }
        let mut owner: Vec<Option<usize>> = vec![None; char_count];
        for (rule_index, rule) in self.rules.iter().enumerate() {
            for m in rule.pattern.find_iter(text) {
                if m.start() >= m.end() {
                    continue;
                }
                let Some(char_start) = byte_to_char(&char_starts, m.start()) else {
                    continue;
                };
                let Some(char_end) = byte_to_char(&char_starts, m.end()) else {
                    continue;
                };
                for slot in owner.iter_mut().take(char_end).skip(char_start) {
                    if slot.is_none() {
                        *slot = Some(rule_index);
                    }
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
}

fn byte_to_char(char_starts: &[usize], byte: usize) -> Option<usize> {
    char_starts.binary_search(&byte).ok()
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
mod tests {
    use super::*;

    fn rule(id: &str, pattern: &str, priority: i64) -> HighlightRule {
        HighlightRule {
            id: id.into(),
            name: None,
            enabled: true,
            match_mode: HighlightMatchMode::Regex,
            pattern: pattern.into(),
            scope: HighlightScope::TerminalOutput,
            style: HighlightStyle::default(),
            priority,
            action: HighlightAction::Highlight,
        }
    }

    #[test]
    fn color_parsing_accepts_hex_and_tokens() {
        assert_eq!(
            HighlightColor::parse("#FF6B6B").resolve(),
            Ok(ResolvedHighlightColor::Rgb(255, 107, 107))
        );
        assert_eq!(
            HighlightColor::parse("#f00").resolve(),
            Ok(ResolvedHighlightColor::Rgb(255, 0, 0))
        );
        assert_eq!(
            HighlightColor::parse("token:status.danger").resolve(),
            Ok(ResolvedHighlightColor::Token(TokenKey::StatusDanger))
        );
        assert!(matches!(
            HighlightColor::parse("token:error").resolve(),
            Err(HighlightColorError::UnknownToken(_))
        ));
        assert!(matches!(
            HighlightColor::parse("#GGGGGG").resolve(),
            Err(HighlightColorError::InvalidHex(_))
        ));
        assert!(matches!(
            HighlightColor::parse("red").resolve(),
            Err(HighlightColorError::InvalidFormat(_))
        ));
        let color = HighlightColor::parse("token:accent.primary");
        let json = serde_json::to_string(&color).unwrap();
        assert_eq!(json, "\"token:accent.primary\"");
        let back: HighlightColor = serde_json::from_str(&json).unwrap();
        assert_eq!(back, color);
    }

    #[test]
    fn rule_serde_uses_defaults_and_rejects_unknown_fields() {
        let cfg: HighlightRule = serde_json::from_str(
            r##"{"id":"errors","pattern":"ERROR","style":{"fg":"#FF6B6B"}}"##,
        )
        .unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.scope, HighlightScope::Both);
        assert_eq!(cfg.action, HighlightAction::Highlight);
        assert_eq!(cfg.priority, 0);
        assert_eq!(cfg.style.fg, Some(HighlightColor::Hex("#FF6B6B".into())));
        assert!(serde_json::from_str::<HighlightRule>(
            r#"{"id":"x","pattern":"x","bogus":1}"#
        )
        .is_err());
        assert!(serde_json::from_str::<HighlightStyle>(r##"{"fg":"#fff","bogus":true}"##).is_err());

        // Unknown scope/action survive typed parsing for per-rule diagnostics.
        let loose: HighlightRule = serde_json::from_str(
            r#"{"id":"x","pattern":"x","scope":"mars","action":"flash"}"#,
        )
        .unwrap();
        assert_eq!(loose.scope, HighlightScope::Unknown("mars".into()));
        assert_eq!(loose.action, HighlightAction::Unknown("flash".into()));
        let findings = validate_highlight_rules(&[loose]);
        assert!(findings
            .iter()
            .any(|f| f.kind == HighlightFindingKind::UnknownScope && f.severity == HighlightSeverity::Error));
        assert!(findings
            .iter()
            .any(|f| f.kind == HighlightFindingKind::UnknownAction && f.severity == HighlightSeverity::Error));
    }

    #[test]
    fn validation_reports_each_invalid_rule_without_affecting_others() {
        let mut too_long = rule("long", &"a".repeat(MAX_HIGHLIGHT_PATTERN_LEN + 1), 0);
        too_long.style.bold = Some(true);
        let mut bad_color = rule("color", "ERR", 0);
        bad_color.style.fg = Some(HighlightColor::parse("bogus"));
        let mut bad_bg = rule("bg", "ERR", 0);
        bad_bg.style.bg = Some(HighlightColor::parse("token:nope"));
        let mut alert = rule("alert", "ERR", 0);
        alert.action = HighlightAction::Alert;
        let rules = vec![
            rule("ok", "ERR", 10),
            rule("bad", "(", 0),
            too_long,
            bad_color,
            bad_bg,
            alert,
            rule("", "x", 0),
            rule("ok", "dup", 0),
        ];
        let findings = validate_highlight_rules(&rules);
        let kinds: Vec<HighlightFindingKind> = findings.iter().map(|f| f.kind).collect();
        assert!(kinds.contains(&HighlightFindingKind::InvalidRegex));
        assert!(kinds.contains(&HighlightFindingKind::PatternTooLong));
        assert!(kinds.contains(&HighlightFindingKind::InvalidFg));
        assert!(kinds.contains(&HighlightFindingKind::InvalidBg));
        assert!(kinds.contains(&HighlightFindingKind::EmptyId));
        assert!(kinds.contains(&HighlightFindingKind::DuplicateId));
        let alert_finding = findings
            .iter()
            .find(|f| f.kind == HighlightFindingKind::UnsupportedAction)
            .unwrap();
        assert_eq!(alert_finding.severity, HighlightSeverity::Warning);
        assert!(alert_finding.disables_rule());
        // Diagnostics carry the rule id (except empty id).
        let regex_finding = findings
            .iter()
            .find(|f| f.kind == HighlightFindingKind::InvalidRegex)
            .unwrap();
        assert!(regex_finding.message.contains("'bad'"));
        assert_eq!(regex_finding.field, Some(HighlightField::Pattern));

        // Only the valid `ok` rule survives compilation.
        let set = HighlightRuleSet::compile(&rules, HighlightScopeKind::TerminalOutput);
        assert_eq!(set.len(), 1);
        assert_eq!(set.rules()[0].id, "ok");
    }

    #[test]
    fn empty_pattern_is_reported() {
        let findings = validate_highlight_rules(&[rule("empty", "", 0)]);
        assert!(findings
            .iter()
            .any(|f| f.kind == HighlightFindingKind::EmptyPattern));
    }

    #[test]
    fn priority_order_and_first_match_wins_without_stacking() {
        let high = HighlightRule {
            style: HighlightStyle { bold: Some(true), ..Default::default() },
            ..rule("high", "bc", 100)
        };
        let low = HighlightRule {
            style: HighlightStyle { underline: Some(true), ..Default::default() },
            ..rule("low", "abcd", 10)
        };
        let set = HighlightRuleSet::compile(&[low, high], HighlightScopeKind::TerminalOutput);
        // sorted: high (bc) first then low (abcd)
        assert_eq!(set.rules()[0].id, "high");
        assert_eq!(set.rules()[1].id, "low");
        let spans = set.match_line("xabcdx");
        assert_eq!(
            spans,
            vec![
                TextHighlightSpan { start: 1, end: 2, rule: 1 },
                TextHighlightSpan { start: 2, end: 4, rule: 0 },
                TextHighlightSpan { start: 4, end: 5, rule: 1 },
            ]
        );
    }

    #[test]
    fn equal_priority_keeps_configuration_order() {
        let first = rule("first", "ab", 5);
        let second = rule("second", "bc", 5);
        let set = HighlightRuleSet::compile(&[first, second], HighlightScopeKind::TerminalOutput);
        assert_eq!(set.rules()[0].id, "first");
        let spans = set.match_line("abc");
        // first claims 'a','b'; second only fills 'c'.
        assert_eq!(
            spans,
            vec![
                TextHighlightSpan { start: 0, end: 2, rule: 0 },
                TextHighlightSpan { start: 2, end: 3, rule: 1 },
            ]
        );
    }

    #[test]
    fn scope_filtering_skips_out_of_scope_rules() {
        let mut term = rule("term", "ERR", 0);
        term.scope = HighlightScope::TerminalOutput;
        let mut both = rule("both", "ERR", 0);
        both.scope = HighlightScope::Both;
        let mut app = rule("app", "ERR", 0);
        app.scope = HighlightScope::AppLog;
        let rules = [term, both, app];
        let term_set = HighlightRuleSet::compile(&rules, HighlightScopeKind::TerminalOutput);
        assert_eq!(term_set.len(), 2);
        let app_set = HighlightRuleSet::compile(&rules, HighlightScopeKind::AppLog);
        assert_eq!(app_set.len(), 2);
        assert!(app_set.rules().iter().all(|r| r.scope.applies_to(HighlightScopeKind::AppLog)));
    }

    #[test]
    fn disabled_rules_are_skipped_and_zero_length_matches_ignored() {
        let mut off = rule("off", "ERR", 100);
        off.enabled = false;
        let zero = rule("zero", "^", 0);
        let set = HighlightRuleSet::compile(&[off, zero], HighlightScopeKind::TerminalOutput);
        assert_eq!(set.len(), 1);
        assert_eq!(set.match_line("ERR").len(), 0);
    }

    #[test]
    fn unicode_patterns_match_whole_characters() {
        let set = HighlightRuleSet::compile(
            &[rule("cjk", "错误|警告", 0)],
            HighlightScopeKind::TerminalOutput,
        );
        let spans = set.match_line("前缀错误后缀");
        assert_eq!(spans.len(), 1);
        assert_eq!(&"前缀错误后缀"[spans[0].start..spans[0].end], "错误");
    }

    #[test]
    fn cache_reuses_compiled_rules_and_invalidates_on_hot_update() {
        let rules = vec![rule("errors", "ERR", 10)];
        let mut cache = HighlightRuleCache::new();
        let first = cache.get(&rules, HighlightScopeKind::TerminalOutput);
        let second = cache.get(&rules, HighlightScopeKind::TerminalOutput);
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        assert!(cache.is_cached());

        // Different scope recompiles.
        let app = cache.get(&rules, HighlightScopeKind::AppLog);
        assert!(!std::sync::Arc::ptr_eq(&first, &app));
        assert_eq!(app.scope(), HighlightScopeKind::AppLog);

        // Hot update changes fingerprint -> recompiles new rules.
        let updated = vec![rule("errors", "ERR|WARN", 10)];
        let third = cache.get(&updated, HighlightScopeKind::TerminalOutput);
        assert!(!std::sync::Arc::ptr_eq(&first, &third));
        assert_eq!(third.len(), 1);

        cache.invalidate();
        assert!(!cache.is_cached());
    }
}
