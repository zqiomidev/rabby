//! L3 trigger validation for quick commands.

use std::collections::HashSet;

use rabby_protocol::Diagnostic;

/// L3 validation for automatic triggers attached to a quick command.
pub(super) fn validate_quick_command_triggers(
    qc: &crate::model::QuickCommand,
    ptr: &str,
    push: &impl Fn(&'static str, String, &str, &mut Vec<Diagnostic>),
    out: &mut Vec<Diagnostic>,
) {
    use crate::model::{
        TriggerMatchMode, TriggerScope, MAX_TRIGGER_COOLDOWN_MS, MAX_TRIGGER_PATTERN_CHARS,
        MAX_TRIGGER_WINDOW_MS, MAX_TRIGGERS_PER_COMMAND,
    };
    let triggers_ptr = format!("{ptr}/triggers");
    if qc.triggers.len() > MAX_TRIGGERS_PER_COMMAND {
        push(
            "profile.semantic.too_many_triggers",
            format!(
                "too many triggers on quick command '{}' (max {})",
                qc.id, MAX_TRIGGERS_PER_COMMAND
            ),
            &triggers_ptr,
            out,
        );
    }
    let mut ids = HashSet::new();
    for (ti, trigger) in qc.triggers.iter().enumerate() {
        let tptr = format!("{triggers_ptr}/{ti}");
        let id = trigger.id.trim();
        if id.is_empty() || id.chars().count() > crate::model::MAX_QUICK_COMMAND_ID_CHARS {
            push(
                "profile.semantic.trigger_id",
                format!(
                    "trigger id must be 1..={} characters",
                    crate::model::MAX_QUICK_COMMAND_ID_CHARS
                ),
                &format!("{tptr}/id"),
                out,
            );
        } else if !ids.insert(id.to_string()) {
            push(
                "profile.semantic.duplicate_trigger",
                format!("duplicate trigger id '{id}'"),
                &format!("{tptr}/id"),
                out,
            );
        }
        if trigger.pattern.is_empty()
            || trigger.pattern.chars().count() > MAX_TRIGGER_PATTERN_CHARS
        {
            push(
                "profile.semantic.trigger_pattern",
                format!(
                    "trigger pattern must be 1..={MAX_TRIGGER_PATTERN_CHARS} characters"
                ),
                &format!("{tptr}/pattern"),
                out,
            );
        }
        if trigger.match_mode == TriggerMatchMode::Regex {
            let expr = if trigger.case_sensitive {
                trigger.pattern.clone()
            } else {
                format!("(?i){}", trigger.pattern)
            };
            if let Err(e) = regex::Regex::new(&expr) {
                push(
                    "profile.semantic.trigger_invalid_regex",
                    format!("invalid trigger regex '{}': {e}", trigger.pattern),
                    &format!("{tptr}/pattern"),
                    out,
                );
            }
        }
        if trigger.cooldown_ms > MAX_TRIGGER_COOLDOWN_MS {
            push(
                "profile.semantic.trigger_cooldown",
                format!("trigger cooldown_ms exceeds max {MAX_TRIGGER_COOLDOWN_MS}"),
                &format!("{tptr}/cooldown_ms"),
                out,
            );
        }
        if trigger.window_ms > MAX_TRIGGER_WINDOW_MS {
            push(
                "profile.semantic.trigger_window",
                format!("trigger window_ms exceeds max {MAX_TRIGGER_WINDOW_MS}"),
                &format!("{tptr}/window_ms"),
                out,
            );
        }
        if trigger.scope == TriggerScope::OncePerWindow && trigger.window_ms == 0 {
            push(
                "profile.semantic.trigger_window_required",
                "once-per-window trigger requires a positive window_ms".into(),
                &format!("{tptr}/window_ms"),
                out,
            );
        }
    }
}
