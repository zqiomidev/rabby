//! Native GUI trigger settings state + helpers.
//!
//! Triggers are stored in a Core-managed `kind: triggers` Profile
//! (`id: triggers`, YAML), independent from quick commands. Core is the single
//! source of truth: the GUI reads the Profile through `profile.read` and
//! persists every mutation through `profile.save` / `profile.create`. This
//! module holds the parsed in-memory model, pure editor helpers (name
//! derivation, previews, presets, validation, test matching) and the store; it
//! never touches the filesystem.

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use rabby_profile::model::{
    TriggerMatchStart, TriggerMatchType, TriggerRule, MAX_TRIGGER_ID_CHARS,
    MAX_TRIGGER_NAME_CHARS, MAX_TRIGGER_PATTERN_CHARS, MAX_TRIGGER_RULES,
    MAX_TRIGGER_SESSIONS,
};
use rabby_trigger::{
    CompiledPattern, SendTemplate, TestMatch, TriggerCompileError, TriggerRuleSpec,
};
use serde::{Deserialize, Serialize};

/// Singleton Profile id/kind holding all trigger settings.
pub const TRIGGERS_PROFILE_ID: &str = "triggers";
pub const TRIGGERS_PROFILE_KIND: &str = "triggers";
pub const TRIGGERS_SCHEMA_VERSION: u32 = 1;

/// Control-key insert buttons offered by the trigger rule editor. Each token is
/// inserted literally into the send template at the cursor.
pub const CONTROL_KEY_BUTTONS: &[(&str, &str)] = &[
    ("ctrl_c", "\\cC"),
    ("ctrl_d", "\\cD"),
    ("ctrl_z", "\\cZ"),
    ("ctrl_backslash", "\\c\\"),
    ("ctrl_bracket", "\\c]"),
    ("esc", "\\x1b"),
    ("tab", "\\t"),
    ("enter", "\\r"),
    ("del", "\\x7f"),
];

fn read_or_recover<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_or_recover<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Parsed triggers Profile document (`kind: triggers`).
#[derive(Debug, Clone, PartialEq)]
pub struct TriggersProfile {
    /// Feature master switch (default `true`).
    pub enabled: bool,
    /// Terminal Profile ids where triggers are enabled (default all off).
    pub sessions: Vec<String>,
    /// Ordered rules (list order is checked top-down).
    pub rules: Vec<TriggerRule>,
}

impl Default for TriggersProfile {
    fn default() -> Self {
        Self::with_default_rules()
    }
}

#[derive(Deserialize)]
struct ProfileYaml {
    id: String,
    kind: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    sessions: Vec<String>,
    #[serde(default)]
    rules: Vec<TriggerRule>,
}

#[derive(Serialize)]
struct ProfileDoc<'a> {
    schema_version: u32,
    id: &'static str,
    kind: &'static str,
    name: &'a str,
    enabled: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sessions: &'a Vec<String>,
    rules: &'a [TriggerRule],
}

impl TriggersProfile {
    /// Fallback examples used when creating the user override (identical intent
    /// to the built-in `triggers.yaml`: disabled, editable templates, no real
    /// passwords).
    pub fn with_default_rules() -> Self {
        let password_name = crate::i18n::t("settings.triggers.example.password_name");
        let filename_name = crate::i18n::t("settings.triggers.example.filename_name");
        Self {
            enabled: true,
            sessions: Vec::new(),
            rules: vec![
                TriggerRule {
                    id: "password-prompt".into(),
                    name: password_name,
                    enabled: false,
                    match_type: TriggerMatchType::Text,
                    pattern: "Password:".into(),
                    match_start: TriggerMatchStart::LineStart,
                    case_sensitive: false,
                    whole_line: false,
                    once_per_session: false,
                    delay_ms: 0,
                    send: "example-password\\r".into(),
                },
                TriggerRule {
                    id: "filename-cat".into(),
                    name: filename_name,
                    enabled: false,
                    match_type: TriggerMatchType::Regex,
                    pattern: "(?:\u{6587}\u{4ef6}\u{540d}|filename)\\s*[:\u{ff1a}]?\\s*(?P<file>\\S+)".into(),
                    match_start: TriggerMatchStart::LineStart,
                    case_sensitive: false,
                    whole_line: false,
                    once_per_session: false,
                    delay_ms: 0,
                    send: "cat ${file}\\r".into(),
                },
            ],
        }
    }

    /// Parse a `kind: triggers` Profile YAML document returned by Core.
    pub fn parse(text: &str) -> Result<Self, String> {
        let doc: ProfileYaml = serde_yaml::from_str(text)
            .map_err(|e| format!("invalid triggers Profile: {e}"))?;
        if doc.kind != TRIGGERS_PROFILE_KIND {
            return Err(format!(
                "invalid triggers Profile: expected kind '{TRIGGERS_PROFILE_KIND}', got '{}'",
                doc.kind
            ));
        }
        if doc.id != TRIGGERS_PROFILE_ID {
            return Err(format!(
                "invalid triggers Profile: expected id '{TRIGGERS_PROFILE_ID}', got '{}'",
                doc.id
            ));
        }
        Self {
            enabled: doc.enabled.unwrap_or(true),
            sessions: doc.sessions,
            rules: doc.rules,
        }
        .sanitize()
    }

    /// Normalize whitespace/ids/names and enforce structural limits.
    pub fn sanitize(self) -> Result<Self, String> {
        if self.rules.len() > MAX_TRIGGER_RULES {
            return Err(format!("too many trigger rules (max {MAX_TRIGGER_RULES})"));
        }
        if self.sessions.len() > MAX_TRIGGER_SESSIONS {
            return Err(format!(
                "too many trigger session bindings (max {MAX_TRIGGER_SESSIONS})"
            ));
        }
        let mut seen_sessions = HashSet::new();
        let mut sessions = Vec::with_capacity(self.sessions.len());
        for raw in self.sessions {
            let id = raw.trim().to_string();
            if id.is_empty() {
                continue;
            }
            if seen_sessions.insert(id.clone()) {
                sessions.push(id);
            }
        }
        let mut seen_ids = HashSet::new();
        let mut rules = Vec::with_capacity(self.rules.len());
        for (index, mut rule) in self.rules.into_iter().enumerate() {
            rule.id = rule.id.trim().to_string();
            if rule.id.is_empty() || rule.id.chars().count() > MAX_TRIGGER_ID_CHARS {
                return Err(format!(
                    "trigger id must be 1..={MAX_TRIGGER_ID_CHARS} characters"
                ));
            }
            if !seen_ids.insert(rule.id.clone()) {
                return Err(format!("duplicate trigger id '{}'", rule.id));
            }
            rule.name = rule.name.trim().to_string();
            if rule.name.is_empty() {
                rule.name = derive_rule_name(&rule.pattern);
                if rule.name.is_empty() {
                    rule.name = format!("trigger-{}", index + 1);
                }
            }
            if rule.name.chars().count() > MAX_TRIGGER_NAME_CHARS {
                rule.name = rule.name.chars().take(MAX_TRIGGER_NAME_CHARS).collect();
            }
            // Invalid patterns / lengths / delays are kept so the editor can
            // display the diagnostic and skip them at runtime; saving from the
            // editor validates before persisting.
            rules.push(rule);
        }
        Ok(Self {
            enabled: self.enabled,
            sessions,
            rules,
        })
    }

    /// Serialize to a complete `kind: triggers` Profile YAML document.
    pub fn to_yaml(&self) -> Result<String, String> {
        let name = crate::i18n::t("settings.nav.triggers");
        let doc = ProfileDoc {
            schema_version: TRIGGERS_SCHEMA_VERSION,
            id: TRIGGERS_PROFILE_ID,
            kind: TRIGGERS_PROFILE_KIND,
            name: &name,
            enabled: self.enabled,
            sessions: &self.sessions,
            rules: &self.rules,
        };
        serde_yaml::to_string(&doc).map_err(|e| format!("serialize triggers Profile: {e}"))
    }

    pub fn session_enabled(&self, profile_id: &str) -> bool {
        let id = profile_id.trim();
        !id.is_empty() && self.sessions.iter().any(|session| session == id)
    }

    pub fn set_session_enabled(&mut self, profile_id: &str, enabled: bool) {
        let id = profile_id.trim();
        if id.is_empty() {
            return;
        }
        self.sessions.retain(|session| session != id);
        if enabled {
            self.sessions.push(id.to_string());
        }
    }
}

#[derive(Default)]
struct TriggersState {
    profile: Arc<TriggersProfile>,
    persisted: TriggersProfile,
    revision: Option<u64>,
    loaded: bool,
    edit_seq: u64,
}

/// GUI trigger data store (parsed triggers Profile). Persistence is performed
/// by the controller through Core `profile.save` / `profile.create`.
#[derive(Clone)]
pub struct TriggersStore {
    state: Arc<RwLock<TriggersState>>,
}

impl TriggersStore {
    pub fn new() -> Self {
        let default = TriggersProfile::default();
        Self {
            state: Arc::new(RwLock::new(TriggersState {
                profile: Arc::new(default.clone()),
                persisted: default,
                revision: None,
                loaded: false,
                edit_seq: 0,
            })),
        }
    }

    /// Replace the in-memory Profile from a Core `profile.read` document.
    /// Returns `true` when the loaded document differs from the cached one.
    pub fn load_from_profile(&self, yaml: &str, revision: u64) -> Result<bool, String> {
        let parsed = TriggersProfile::parse(yaml)?;
        let mut state = write_or_recover(&self.state);
        let changed = !state.loaded
            || state.revision != Some(revision)
            || *state.profile != parsed;
        state.profile = Arc::new(parsed.clone());
        state.persisted = parsed;
        state.revision = Some(revision);
        state.loaded = true;
        Ok(changed)
    }

    /// Replace the in-memory Profile with a locally mutated copy.
    pub fn apply_local(&self, profile: TriggersProfile) -> Result<TriggersProfile, String> {
        let sanitized = profile.sanitize()?;
        let mut state = write_or_recover(&self.state);
        state.profile = Arc::new(sanitized.clone());
        state.edit_seq = state.edit_seq.saturating_add(1);
        Ok(sanitized)
    }

    pub fn profile_arc(&self) -> Arc<TriggersProfile> {
        Arc::clone(&read_or_recover(&self.state).profile)
    }

    pub fn profile(&self) -> TriggersProfile {
        (*self.profile_arc()).clone()
    }

    pub fn profile_yaml(&self) -> Result<String, String> {
        read_or_recover(&self.state).profile.to_yaml()
    }

    pub fn revision(&self) -> Option<u64> {
        read_or_recover(&self.state).revision
    }

    pub fn set_revision(&self, revision: u64, sent_seq: u64) {
        let mut state = write_or_recover(&self.state);
        state.revision = Some(revision);
        if state.edit_seq == sent_seq {
            state.persisted = (*state.profile).clone();
        }
    }

    pub fn revert_to_persisted(&self) -> TriggersProfile {
        let mut state = write_or_recover(&self.state);
        state.profile = Arc::new(state.persisted.clone());
        state.edit_seq = state.edit_seq.saturating_add(1);
        (*state.profile).clone()
    }

    pub fn is_loaded(&self) -> bool {
        read_or_recover(&self.state).loaded
    }

    pub fn edit_seq(&self) -> u64 {
        read_or_recover(&self.state).edit_seq
    }

    pub fn feature_enabled(&self) -> bool {
        read_or_recover(&self.state).profile.enabled
    }

    pub fn session_enabled(&self, profile_id: &str) -> bool {
        read_or_recover(&self.state)
            .profile
            .session_enabled(profile_id)
    }
}

impl Default for TriggersStore {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Pure editor helpers (shared by the settings page, dialog and tests)
// ---------------------------------------------------------------------------

/// Derive a display name from the first non-empty pattern line (truncated).
pub fn derive_rule_name(pattern: &str) -> String {
    let line = pattern
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let mut name: String = line.chars().take(32).collect();
    if line.chars().count() > 32 {
        name.push('…');
    }
    name.trim().to_string()
}

/// Rule display name: explicit name when set, otherwise derived from pattern.
pub fn rule_display_name(rule: &TriggerRule) -> String {
    let name = rule.name.trim();
    if !name.is_empty() {
        return name.to_string();
    }
    let derived = derive_rule_name(&rule.pattern);
    if derived.is_empty() {
        rule.id.clone()
    } else {
        derived
    }
}

/// Match-content list preview: multi-line patterns show only the first line
/// followed by `↵`.
pub fn match_preview(pattern: &str) -> String {
    let mut lines = pattern.split('\n');
    let first = lines.next().unwrap_or("");
    if lines.next().is_some() {
        format!("{first}↵")
    } else {
        first.to_string()
    }
}

/// Send-content list preview (single line, truncated to a bounded length).
pub fn send_preview(send: &str, max_chars: usize) -> String {
    let mut single = String::new();
    let mut chars = send.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                single.push('↵');
            }
            '\n' => single.push('↵'),
            other => single.push(other),
        }
    }
    let mut chars = single.chars();
    let preview: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

/// Convert a Profile rule into the shared runtime/test spec.
pub fn rule_spec(rule: &TriggerRule) -> TriggerRuleSpec {
    TriggerRuleSpec {
        id: rule.id.clone(),
        name: rule_display_name(rule),
        pattern: rule.pattern.clone(),
        is_regex: rule.match_type == TriggerMatchType::Regex,
        line_start: rule.match_start == TriggerMatchStart::LineStart,
        case_sensitive: rule.case_sensitive,
        whole_line: rule.whole_line,
        once_per_session: rule.once_per_session,
        delay_ms: rule.delay_ms,
        send: rule.send.clone(),
    }
}

/// Validate a rule with the exact same compile path used by the runtime.
pub fn validate_rule(rule: &TriggerRule) -> Result<(), TriggerCompileError> {
    rabby_trigger::validate_rule_spec(&rule_spec(rule))
}

/// Test matching uses the same compile + scanner as the session runtime.
pub fn test_match_rule(
    rule: &TriggerRule,
    input: &str,
) -> Result<Option<TestMatch>, TriggerCompileError> {
    rabby_trigger::test_match(&rule_spec(rule), input)
}

/// Capture-group metadata for the rule editor's available-variable list.
pub fn pattern_info_rule(
    rule: &TriggerRule,
) -> Result<rabby_trigger::PatternInfo, TriggerCompileError> {
    let compiled = CompiledPattern::compile(
        &rule.pattern,
        rule.match_type == TriggerMatchType::Regex,
        rule.match_start == TriggerMatchStart::LineStart,
        rule.case_sensitive,
    )?;
    Ok(compiled.info().clone())
}

/// Variables referenced in `send` that the pattern does not declare; displayed
/// in red by the editor. Unknown variables expand to an empty string at runtime.
pub fn undeclared_variables(rule: &TriggerRule) -> Vec<String> {
    let Ok(info) = pattern_info_rule(rule) else {
        return Vec::new();
    };
    let template = SendTemplate::parse(&rule.send);
    template
        .variable_refs()
        .into_iter()
        .filter(|name| {
            if name == "0" {
                return false;
            }
            if let Ok(index) = name.parse::<usize>() {
                return index < 1 || index > info.group_count;
            }
            !info.named_groups.iter().any(|group| group == name)
        })
        .collect()
}

/// Apply a preset: only replaces pattern + match type (keeps name/send).
pub fn apply_preset(rule: &mut TriggerRule, preset_id: &str) -> bool {
    let Some(preset) = rabby_trigger::preset(preset_id) else {
        return false;
    };
    rule.pattern = preset.pattern.to_string();
    rule.match_type = TriggerMatchType::Regex;
    true
}

/// Move a rule one position up/down. Returns true when the order changed.
pub fn move_rule(rules: &mut [TriggerRule], index: usize, up: bool) -> bool {
    if index >= rules.len() {
        return false;
    }
    let target = if up {
        if index == 0 {
            return false;
        }
        index - 1
    } else {
        if index + 1 >= rules.len() {
            return false;
        }
        index + 1
    };
    rules.swap(index, target);
    true
}

/// Check that pattern length is within the model limit (editor validation).
pub fn pattern_length_ok(pattern: &str) -> bool {
    let len = pattern.chars().count();
    len > 0 && len <= MAX_TRIGGER_PATTERN_CHARS
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::model::TriggerRule;

    fn sample_profile() -> TriggersProfile {
        TriggersProfile {
            enabled: true,
            sessions: vec!["serial-board".into()],
            rules: vec![TriggerRule {
                id: "password".into(),
                name: "".into(),
                enabled: true,
                match_type: TriggerMatchType::Text,
                pattern: "Password:".into(),
                match_start: TriggerMatchStart::LineStart,
                case_sensitive: false,
                whole_line: false,
                once_per_session: false,
                delay_ms: 0,
                send: "secret\\r".into(),
            }],
        }
    }

    #[test]
    fn default_profile_has_disabled_editable_examples() {
        let profile = TriggersProfile::default();
        assert!(profile.enabled);
        assert!(profile.sessions.is_empty());
        assert_eq!(profile.rules.len(), 2);
        assert!(profile.rules.iter().all(|rule| !rule.enabled));
        assert!(profile.rules.iter().all(|rule| !rule.send.contains("real")));
        assert_eq!(profile.rules[0].id, "password-prompt");
        assert_eq!(profile.rules[1].id, "filename-cat");
    }

    #[test]
    fn profile_yaml_roundtrip_preserves_rules_and_bindings() {
        let profile = sample_profile().sanitize().unwrap();
        let yaml = profile.to_yaml().unwrap();
        assert!(yaml.contains("kind: triggers"), "{yaml}");
        assert!(yaml.contains("schema_version: 1"), "{yaml}");
        assert!(yaml.contains("sessions:"), "{yaml}");
        let reparsed = TriggersProfile::parse(&yaml).unwrap();
        assert_eq!(reparsed.enabled, profile.enabled);
        assert_eq!(reparsed.sessions, profile.sessions);
        assert_eq!(reparsed.rules.len(), 1);
        assert_eq!(reparsed.rules[0].name, "Password:");
        assert_eq!(reparsed.rules[0].send, "secret\\r");
        assert!(reparsed.session_enabled("serial-board"));
        assert!(!reparsed.session_enabled("other"));
    }

    #[test]
    fn parse_rejects_non_trigger_documents() {
        assert!(TriggersProfile::parse(
            "schema_version: 1\nid: quick-commands\nkind: quick-commands\ngroups: []\n"
        )
        .is_err());
        assert!(TriggersProfile::parse(
            "schema_version: 1\nid: triggers\nkind: terminal\n"
        )
        .is_err());
    }

    #[test]
    fn sanitize_derives_names_and_normalizes_sessions() {
        let profile = TriggersProfile {
            enabled: true,
            sessions: vec![
                " serial-board ".into(),
                "".into(),
                "serial-board".into(),
                "windows-pwsh".into(),
            ],
            rules: vec![
                TriggerRule {
                    id: " multi ".into(),
                    name: "  ".into(),
                    pattern: "first line\nsecond line".into(),
                    ..sample_profile().rules[0].clone()
                },
                TriggerRule {
                    id: "no-name".into(),
                    name: "".into(),
                    pattern: "".into(),
                    ..sample_profile().rules[0].clone()
                },
            ],
        };
        let sanitized = profile.sanitize().unwrap();
        assert_eq!(sanitized.sessions, vec!["serial-board", "windows-pwsh"]);
        assert_eq!(sanitized.rules[0].id, "multi");
        assert_eq!(sanitized.rules[0].name, "first line");
        assert!(!sanitized.rules[1].name.is_empty());
    }

    #[test]
    fn sanitize_rejects_duplicate_rule_ids_and_too_many_rules() {
        let mut profile = sample_profile();
        profile
            .rules
            .push(profile.rules[0].clone());
        assert!(profile.sanitize().is_err());
        let mut many = sample_profile();
        many.rules.clear();
        for index in 0..=MAX_TRIGGER_RULES {
            let mut rule = sample_profile().rules[0].clone();
            rule.id = format!("r{index}");
            many.rules.push(rule);
        }
        assert!(many.sanitize().is_err());
    }

    #[test]
    fn previews_show_first_line_marker_and_truncate_send() {
        assert_eq!(match_preview("login:\nPassword:"), "login:↵");
        assert_eq!(match_preview("Password:"), "Password:");
        assert_eq!(send_preview("a\r\nb", 10), "a↵b");
        assert_eq!(send_preview("abcdefghij", 5), "abcde…");
    }

    #[test]
    fn presets_only_replace_pattern_and_match_type() {
        let mut rule = sample_profile().rules[0].clone();
        rule.name = "Keep me".into();
        rule.match_start = TriggerMatchStart::Anywhere;
        assert!(apply_preset(&mut rule, "ip_port"));
        assert_eq!(rule.name, "Keep me");
        assert_eq!(rule.send, "secret\\r");
        assert_eq!(rule.match_start, TriggerMatchStart::Anywhere);
        assert_eq!(rule.match_type, TriggerMatchType::Regex);
        assert_eq!(rule.pattern, rabby_trigger::preset("ip_port").unwrap().pattern);
        assert!(!apply_preset(&mut rule, "missing"));
    }

    #[test]
    fn undeclared_variables_are_reported() {
        let mut rule = sample_profile().rules[0].clone();
        rule.match_type = TriggerMatchType::Regex;
        rule.pattern = r"(?P<file>\S+)\s+(\d+)".into();
        rule.send = "cat ${file} ${1} ${0} ${2} ${3} ${typo}\\r".into();
        assert_eq!(undeclared_variables(&rule), vec!["3", "typo"]);
        rule.send = "cat ${file} ${1} ${2} ${0}\\r".into();
        assert!(undeclared_variables(&rule).is_empty());
    }

    #[test]
    fn test_match_uses_shared_scanner_and_whole_line_newline() {
        let mut rule = sample_profile().rules[0].clone();
        rule.whole_line = true;
        let hit = test_match_rule(&rule, "Password:").unwrap().unwrap();
        assert_eq!(hit.matched, "Password:");
        assert_eq!(hit.captures[0].variable, "0");
        assert_eq!(hit.captures[0].value, "Password:");

        rule.pattern = "[unclosed".into();
        rule.match_type = TriggerMatchType::Regex;
        assert_eq!(
            validate_rule(&rule).unwrap_err().code(),
            "invalid_regex"
        );
    }

    #[test]
    fn pattern_capture_info_lists_named_groups() {
        let mut rule = sample_profile().rules[0].clone();
        rule.match_type = TriggerMatchType::Regex;
        rule.pattern = r"(?P<ip>\S+):(?P<port>\d+)".into();
        let info = pattern_info_rule(&rule).unwrap();
        assert_eq!(info.group_count, 2);
        assert_eq!(info.named_groups, vec!["ip", "port"]);
    }

    #[test]
    fn control_key_buttons_cover_required_keys() {
        let tokens: Vec<&str> = CONTROL_KEY_BUTTONS.iter().map(|(_, token)| *token).collect();
        assert_eq!(
            tokens,
            vec![
                "\\cC", "\\cD", "\\cZ", "\\c\\", "\\c]", "\\x1b", "\\t", "\\r", "\\x7f"
            ]
        );
        assert_eq!(CONTROL_KEY_BUTTONS.len(), 9);
    }

    #[test]
    fn move_rule_reorders_without_underflow() {
        let mut items = vec![
            sample_profile().rules[0].clone(),
            TriggerRule {
                id: "second".into(),
                ..sample_profile().rules[0].clone()
            },
            TriggerRule {
                id: "third".into(),
                ..sample_profile().rules[0].clone()
            },
        ];
        assert!(!move_rule(&mut items, 0, true));
        assert!(!move_rule(&mut items, 2, false));
        assert!(move_rule(&mut items, 2, true));
        assert_eq!(
            items.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["password", "third", "second"]
        );
        assert!(move_rule(&mut items, 0, false));
        assert_eq!(
            items.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["third", "password", "second"]
        );
    }

    #[test]
    fn store_loads_revisions_and_tracks_edits() {
        let store = TriggersStore::new();
        assert!(!store.is_loaded());
        let yaml = sample_profile().sanitize().unwrap().to_yaml().unwrap();
        assert!(store.load_from_profile(&yaml, 4).unwrap());
        assert!(store.is_loaded());
        assert_eq!(store.revision(), Some(4));
        assert!(!store.load_from_profile(&yaml, 4).unwrap());
        let seq = store.edit_seq();
        let mut profile = store.profile();
        profile.enabled = false;
        store.apply_local(profile).unwrap();
        assert!(store.edit_seq() > seq);
        assert!(!store.feature_enabled());
        assert!(store.session_enabled("serial-board"));
        store.set_revision(5, store.edit_seq());
        assert_eq!(store.revision(), Some(5));
        store.apply_local(sample_profile()).unwrap();
        let reverted = store.revert_to_persisted();
        assert!(!reverted.enabled);
    }

    #[test]
    fn session_binding_toggle_is_idempotent() {
        let mut profile = TriggersProfile::default();
        assert!(!profile.session_enabled("win"));
        profile.set_session_enabled("win", true);
        assert!(profile.session_enabled("win"));
        profile.set_session_enabled("win", true);
        assert_eq!(profile.sessions, vec!["win"]);
        profile.set_session_enabled("win", false);
        assert!(!profile.session_enabled("win"));
        assert!(profile.sessions.is_empty());
    }
}
