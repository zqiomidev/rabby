//! L3 validation for the standalone `kind: triggers` Profile.

use std::collections::HashSet;

use rabby_protocol::Diagnostic;

use crate::model::{
    TriggerMatchStart, TriggerMatchType, MAX_TRIGGER_DELAY_MS, MAX_TRIGGER_ID_CHARS,
    MAX_TRIGGER_NAME_CHARS, MAX_TRIGGER_PATTERN_CHARS, MAX_TRIGGER_RULES,
    MAX_TRIGGER_SEND_CHARS, MAX_TRIGGER_SESSIONS,
};

/// Validate feature-kind section ownership (quick-commands vs triggers) and
/// trigger-specific rules. `enabled` is shared by both kinds.
pub(super) fn validate_kind_sections(
    profile: &crate::model::Profile,
    push: &impl Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    use crate::model::ProfileKind;
    let has_quick_sections = profile.default_group.is_some() || !profile.groups.is_empty();
    let quick_switch_violation = profile.enabled.is_some()
        && !matches!(profile.kind, ProfileKind::QuickCommands | ProfileKind::Triggers);
    if profile.kind != ProfileKind::QuickCommands
        && (has_quick_sections || quick_switch_violation)
    {
        let ptr = if profile.enabled.is_some() && profile.kind != ProfileKind::Triggers {
            "/enabled"
        } else if profile.default_group.is_some() {
            "/default_group"
        } else if !profile.groups.is_empty() {
            "/groups"
        } else {
            "/enabled"
        };
        push(
            "profile.semantic.quick_commands_kind",
            "the 'enabled', 'default_group' and 'groups' sections are only valid in a kind: quick-commands (or 'enabled' in kind: triggers) Profile".into(),
            ptr,
            out,
        );
    }
    if profile.kind != ProfileKind::Triggers
        && (!profile.sessions.is_empty() || !profile.rules.is_empty())
    {
        push(
            "profile.semantic.triggers_kind",
            "the 'sessions' and 'rules' sections are only valid in a kind: triggers Profile".into(),
            if !profile.sessions.is_empty() {
                "/sessions"
            } else {
                "/rules"
            },
            out,
        );
    }
    if profile.kind == ProfileKind::Triggers {
        validate_trigger_profile(profile, push, out);
    }
}

/// L3 validation for a `kind: triggers` Profile: per-profile session bindings
/// and ordered rule list (the master switch is validated in `validate.rs`).
pub(super) fn validate_trigger_profile(
    profile: &crate::model::Profile,
    push: &impl Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    if profile.sessions.len() > MAX_TRIGGER_SESSIONS {
        push(
            "profile.semantic.triggers_too_many_sessions",
            format!(
                "too many trigger session bindings (max {MAX_TRIGGER_SESSIONS})"
            ),
            "/sessions",
            out,
        );
    }
    let mut seen_sessions = HashSet::new();
    for (index, raw) in profile.sessions.iter().enumerate() {
        let ptr = format!("/sessions/{index}");
        let session = raw.trim();
        if session.is_empty()
            || session.chars().count() > crate::model::MAX_PROFILE_ID_LEN
            || session != raw
        {
            push(
                "profile.semantic.trigger_session",
                format!(
                    "trigger session binding must be a trimmed Profile id of 1..={} characters",
                    crate::model::MAX_PROFILE_ID_LEN
                ),
                &ptr,
                out,
            );
        } else if !seen_sessions.insert(session.to_string()) {
            push(
                "profile.semantic.duplicate_trigger_session",
                format!("duplicate trigger session binding '{session}'"),
                &ptr,
                out,
            );
        }
    }

    if profile.rules.len() > MAX_TRIGGER_RULES {
        push(
            "profile.semantic.triggers_too_many_rules",
            format!(
                "too many trigger rules (max {MAX_TRIGGER_RULES})"
            ),
            "/rules",
            out,
        );
    }
    let mut ids = HashSet::new();
    for (index, rule) in profile.rules.iter().enumerate() {
        let rptr = format!("/rules/{index}");
        let id = rule.id.trim();
        if id.is_empty() || id.chars().count() > MAX_TRIGGER_ID_CHARS {
            push(
                "profile.semantic.trigger_id",
                format!("trigger id must be 1..={MAX_TRIGGER_ID_CHARS} characters"),
                &format!("{rptr}/id"),
                out,
            );
        } else if !ids.insert(id.to_string()) {
            push(
                "profile.semantic.duplicate_trigger",
                format!("duplicate trigger id '{id}'"),
                &format!("{rptr}/id"),
                out,
            );
        }
        if rule.name.chars().count() > MAX_TRIGGER_NAME_CHARS {
            push(
                "profile.semantic.trigger_name",
                format!(
                    "trigger name too long (max {MAX_TRIGGER_NAME_CHARS} characters)"
                ),
                &format!("{rptr}/name"),
                out,
            );
        }
        let pattern_len = rule.pattern.chars().count();
        if pattern_len == 0 || pattern_len > MAX_TRIGGER_PATTERN_CHARS {
            push(
                "profile.semantic.trigger_pattern",
                format!(
                    "trigger pattern must be 1..={MAX_TRIGGER_PATTERN_CHARS} characters"
                ),
                &format!("{rptr}/pattern"),
                out,
            );
        } else {
            let spec = rabby_trigger::TriggerRuleSpec {
                id: rule.id.clone(),
                name: rule.name.clone(),
                pattern: rule.pattern.clone(),
                is_regex: rule.match_type == TriggerMatchType::Regex,
                line_start: rule.match_start == TriggerMatchStart::LineStart,
                case_sensitive: rule.case_sensitive,
                whole_line: rule.whole_line,
                once_per_session: rule.once_per_session,
                // Pattern compile only; delay is validated independently below.
                delay_ms: 0,
                send: rule.send.clone(),
            };
            if let Err(err) = rabby_trigger::validate_rule_spec(&spec) {
                let code = if err.code() == "invalid_regex" {
                    "profile.semantic.trigger_invalid_regex"
                } else {
                    "profile.semantic.trigger_pattern"
                };
                push(
                    code,
                    format!("invalid trigger rule: {err}"),
                    &format!("{rptr}/pattern"),
                    out,
                );
            }
        }
        if rule.delay_ms > MAX_TRIGGER_DELAY_MS {
            push(
                "profile.semantic.trigger_delay",
                format!("trigger delay_ms exceeds max {MAX_TRIGGER_DELAY_MS}"),
                &format!("{rptr}/delay_ms"),
                out,
            );
        }
        if rule.send.chars().count() > MAX_TRIGGER_SEND_CHARS {
            push(
                "profile.semantic.trigger_send",
                format!(
                    "trigger send content too long (max {MAX_TRIGGER_SEND_CHARS} characters)"
                ),
                &format!("{rptr}/send"),
                out,
            );
        }
    }
}
