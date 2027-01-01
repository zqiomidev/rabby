//! Core-side trigger compiler and hot-reload.
//!
//! Triggers live in their own Core-managed `kind: triggers` Profile
//! (`id: triggers`, YAML) — independent from quick commands. The Profile holds
//! the feature master switch, the per-terminal-Profile enable list and the
//! ordered rule list. This module compiles the enabled rules for a session's
//! Profile into [`TriggerRuleSpec`] values and injects them into that session's
//! Terminal Actor on open and whenever the triggers Profile (or a synced
//! config) changes.
//!
//! Every layer must be enabled for a session to receive rules:
//! master switch (`enabled`), the terminal Profile id listed in `sessions`, and
//! the individual rule's `enabled` flag. Disabling any layer yields an empty
//! rule set, which also cancels pending delayed sends in the actor.

use std::sync::Arc;

use rabby_profile::model::{
    Profile, ProfileKind, TriggerMatchStart, TriggerMatchType,
};
use rabby_profile_store::ProfileStore;
use rabby_session::TriggerRuleSpec;

use crate::rpc::CoreState;

/// Singleton Profile id holding trigger settings and rules.
pub const TRIGGERS_PROFILE_ID: &str = "triggers";

/// Compile the trigger rules that apply to a session opened from
/// `profile_id`.
///
/// Returns an empty vector when there is no `kind: triggers` Profile, the
/// feature master switch is off, `profile_id` is not enabled for triggers, or
/// no enabled rules remain.
pub fn compile_triggers(store: &ProfileStore, profile_id: &str) -> Vec<TriggerRuleSpec> {
    let Ok(resolved) = store.resolve(TRIGGERS_PROFILE_ID) else {
        return Vec::new();
    };
    let profile: &Profile = &resolved.profile;
    if profile.kind != ProfileKind::Triggers {
        return Vec::new();
    }
    compile_profile_triggers(profile, profile_id)
}

/// Store-free compilation core (also exercised directly by unit tests).
fn compile_profile_triggers(profile: &Profile, profile_id: &str) -> Vec<TriggerRuleSpec> {
    // The master switch must be explicitly enabled; absent defaults to off.
    if profile.enabled != Some(true) {
        return Vec::new();
    }
    let session_id = profile_id.trim();
    if session_id.is_empty()
        || !profile
            .sessions
            .iter()
            .any(|bound| bound.trim() == session_id)
    {
        return Vec::new();
    }
    profile
        .rules
        .iter()
        .filter(|rule| rule.enabled)
        .map(|rule| TriggerRuleSpec {
            id: rule.id.clone(),
            name: rule.name.clone(),
            pattern: rule.pattern.clone(),
            is_regex: rule.match_type == TriggerMatchType::Regex,
            line_start: rule.match_start == TriggerMatchStart::LineStart,
            case_sensitive: rule.case_sensitive,
            whole_line: rule.whole_line,
            once_per_session: rule.once_per_session,
            delay_ms: rule.delay_ms,
            send: rule.send.clone(),
        })
        .collect()
}

impl CoreState {
    /// Effective binding group for a terminal Profile: an explicit user
    /// `group` wins; built-in / auto-detected Profiles fall back to the
    /// reserved virtual binding groups (docs/03 §5, docs/08 §6).
    pub(crate) fn effective_profile_binding_group(
        &self,
        profile: &rabby_profile::Profile,
    ) -> Option<String> {
        if let Some(group) = profile
            .group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
        {
            return Some(group.to_string());
        }
        let path = self
            .store
            .entry(&profile.id)
            .map(|entry| entry.path.to_string_lossy().into_owned());
        rabby_profile::profile_binding_group_from_path(&profile.id, path.as_deref())
            .map(str::to_string)
    }

    /// Reload triggers for all sessions when the triggers Profile changes.
    pub(super) fn reload_triggers_on_profile(self: &Arc<Self>, profile_id: &str) {
        if profile_id == TRIGGERS_PROFILE_ID {
            let st = Arc::clone(self);
            tokio::spawn(async move {
                st.reload_all_session_triggers().await;
            });
        }
    }

    /// Synchronously enqueue compiled triggers on session open.
    pub fn inject_session_triggers(self: &Arc<Self>, session_id: &str) {
        let Some(info) = self.supervisor.get_info(session_id) else {
            return;
        };
        let rules = compile_triggers(&self.store, &info.profile_id);
        if let Some(actor) = self.supervisor.actor(session_id) {
            actor.update_triggers_now(rules);
        }
    }

    /// Inject compiled triggers into one session's Terminal Actor (hot reload).
    pub async fn reload_session_triggers(self: &Arc<Self>, session_id: &str) {
        let Some(info) = self.supervisor.get_info(session_id) else {
            return;
        };
        let rules = compile_triggers(&self.store, &info.profile_id);
        if let Some(actor) = self.supervisor.actor(session_id) {
            if let Err(e) = actor.update_triggers(rules).await {
                tracing::warn!(session = %session_id, error = %e, "update session triggers failed");
            }
        }
    }

    /// Hot-reload triggers for all active sessions (called when the `triggers`
    /// Profile changes or config sync downloads new files).
    pub async fn reload_all_session_triggers(self: &Arc<Self>) {
        let ids: Vec<String> = self
            .supervisor
            .list()
            .into_iter()
            .map(|info| info.id)
            .collect();
        for id in ids {
            self.reload_session_triggers(&id).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::model::{TriggerRule, TriggerMatchStart, TriggerMatchType};

    fn triggers_profile(yaml: &str) -> Profile {
        serde_yaml::from_str(yaml).unwrap()
    }

    const BASE: &str = "schema_version: 1\nid: triggers\nkind: triggers\nenabled: true\nsessions: [serial-board]\nrules:\n";

    #[test]
    fn compiles_enabled_rules_only_for_bound_profile() {
        let yaml = format!(
            "{BASE}  - id: password\n    name: Password 提示\n    enabled: true\n    match_type: text\n    pattern: \"Password:\"\n    send: \"secret\\\\r\"\n  - id: filename\n    name: filename\n    enabled: true\n    match_type: regex\n    pattern: \"file=(?P<file>\\\\S+)\"\n    match_start: anywhere\n    case_sensitive: true\n    whole_line: true\n    once_per_session: true\n    delay_ms: 250\n    send: \"cat ${{file}}\\\\r\"\n  - id: disabled\n    enabled: false\n    pattern: x\n    send: y\n"
        );
        let profile = triggers_profile(&yaml);
        let rules = compile_profile_triggers(&profile, "serial-board");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].pattern, "Password:");
        assert!(!rules[0].is_regex);
        assert!(rules[0].line_start);
        assert_eq!(rules[0].send, "secret\\r");
        let second = &rules[1];
        assert_eq!(second.name, "filename");
        assert!(second.is_regex);
        assert!(!second.line_start);
        assert!(second.case_sensitive);
        assert!(second.whole_line);
        assert!(second.once_per_session);
        assert_eq!(second.delay_ms, 250);
        assert_eq!(second.send, "cat ${file}\\r");

        assert!(compile_profile_triggers(&profile, "local-shell").is_empty());
        assert!(compile_profile_triggers(&profile, "").is_empty());
    }

    #[test]
    fn master_switch_off_or_unbound_profile_yields_no_rules() {
        let yaml = format!(
            "{BASE}  - id: panic\n    pattern: panic\n    send: dmesg\\r\n"
        );
        let mut profile = triggers_profile(&yaml);
        profile.enabled = Some(false);
        assert!(compile_profile_triggers(&profile, "serial-board").is_empty());
        profile.enabled = Some(true);
        profile.sessions.clear();
        assert!(compile_profile_triggers(&profile, "serial-board").is_empty());
    }

    #[test]
    fn rule_fields_map_to_runtime_spec() {
        let rule = TriggerRule {
            id: "r".into(),
            name: "Rule".into(),
            enabled: true,
            match_type: TriggerMatchType::Regex,
            pattern: "x".into(),
            match_start: TriggerMatchStart::Anywhere,
            case_sensitive: false,
            whole_line: false,
            once_per_session: true,
            delay_ms: 100,
            send: "y\\s10z".into(),
        };
        let mut profile: Profile = triggers_profile(
            "schema_version: 1\nid: triggers\nkind: triggers\nenabled: true\nsessions: [p]\nrules: []\n",
        );
        profile.rules.push(rule);
        let specs = compile_profile_triggers(&profile, "p");
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].id, "r");
        assert_eq!(specs[0].name, "Rule");
        assert!(specs[0].is_regex);
        assert!(!specs[0].line_start);
        assert!(specs[0].once_per_session);
        assert_eq!(specs[0].delay_ms, 100);
    }
}
