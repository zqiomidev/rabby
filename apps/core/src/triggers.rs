//! Core-side trigger compiler and hot-reload (triggers / automation).
//!
//! Automatic triggers are declared on quick commands inside the Core-managed
//! `kind: quick-commands` Profile (same storage / binding / sync as the command
//! bar). This module compiles the triggers belonging to a session's bound
//! command group into [`TriggerRuleSpec`] values and injects them into that
//! session's Terminal Actor on open and on Profile change.
//!
//! Guardrails:
//! - Declarative actions only: `raw` commands are unescaped into bytes without
//!   `${}` expansion or a trailing CR; text commands are sent verbatim + CR and
//!   are skipped when they declare parameters (an automatic trigger cannot
//!   supply arguments).
//! - Session binding follows the quick-command rule
//!   `sessions > groups > default_group`, so whatever the user bound in the
//!   command bar also governs its triggers.
//! - Virtual built-in / auto-detected groups inherit the existing safe default:
//!   triggers attached to the default group only apply to a virtual-group
//!   session when that group is explicitly bound.

use std::sync::Arc;

use rabby_profile::model::{
    Profile, ProfileKind, QuickCommand, TriggerEvent, MAX_QUICK_COMMAND_CHARS,
};
use rabby_profile_store::ProfileStore;
use rabby_session::TriggerRuleSpec;

use crate::rpc::CoreState;

/// Singleton Profile id holding quick commands and their triggers.
pub const QUICK_COMMANDS_PROFILE_ID: &str = "quick-commands";

/// Compile the continuous triggers that apply to a session bound to
/// `profile_id` / `profile_group`.
///
/// Returns an empty vector when there is no `kind: quick-commands` Profile, the
/// feature master switch is off, or the resolved group has no triggers.
pub fn compile_triggers(
    store: &ProfileStore,
    profile_id: &str,
    profile_group: Option<&str>,
) -> Vec<TriggerRuleSpec> {
    let Ok(resolved) = store.resolve(QUICK_COMMANDS_PROFILE_ID) else {
        return Vec::new();
    };
    let profile: &Profile = &resolved.profile;
    if profile.kind != ProfileKind::QuickCommands {
        return Vec::new();
    }
    compile_group_triggers(profile, profile_id, profile_group)
}

/// Store-free compilation core (also exercised directly by unit tests).
fn compile_group_triggers(
    profile: &Profile,
    profile_id: &str,
    profile_group: Option<&str>,
) -> Vec<TriggerRuleSpec> {
    if profile.enabled == Some(false) {
        return Vec::new();
    }
    let Some(group) = resolve_group(profile, profile_id, profile_group) else {
        return Vec::new();
    };
    let mut rules = Vec::new();
    for cmd in &group.commands {
        if !cmd.enabled {
            continue;
        }
        let Some(action) = command_action(cmd) else {
            continue;
        };
        for trigger in &cmd.triggers {
            if !trigger.enabled || trigger.event != TriggerEvent::Output {
                continue;
            }
            rules.push(TriggerRuleSpec {
                id: trigger.id.clone(),
                command_id: cmd.id.clone(),
                pattern: trigger.pattern.clone(),
                match_mode: trigger.match_mode,
                case_sensitive: trigger.case_sensitive,
                strip_ansi: trigger.strip_ansi,
                line_buffered: trigger.line_buffered,
                scope: trigger.scope,
                cooldown_ms: trigger.cooldown_ms,
                max_fires: trigger.max_fires,
                window_ms: trigger.window_ms,
                action: action.clone(),
            });
        }
    }
    rules
}

/// Resolve the command group for a session, matching the GUI quick-command
/// binding precedence: explicit `sessions`, then `groups`, then `default_group`.
fn resolve_group<'a>(
    profile: &'a Profile,
    profile_id: &str,
    profile_group: Option<&str>,
) -> Option<&'a rabby_profile::model::QuickCommandGroupConfig> {
    if !profile_id.is_empty() {
        for group in &profile.groups {
            if group.sessions.iter().any(|id| id == profile_id) {
                return Some(group);
            }
        }
    }
    if let Some(gid) = profile_group.map(str::trim).filter(|g| !g.is_empty()) {
        for group in &profile.groups {
            if group.groups.iter().any(|id| id == gid) {
                return Some(group);
            }
        }
    }
    profile
        .default_group
        .as_deref()
        .and_then(|default| profile.groups.iter().find(|g| g.id == default))
        .or_else(|| profile.groups.first())
}

/// Build the bytes a trigger writes back for its owning quick command.
fn command_action(cmd: &QuickCommand) -> Option<Vec<u8>> {
    if cmd.command.is_empty() || cmd.command.chars().count() > MAX_QUICK_COMMAND_CHARS {
        return None;
    }
    if cmd.raw {
        return Some(rabby_session::unescape_tabby(&cmd.command).into_bytes());
    }
    // A parameterized command cannot be auto-executed with meaningful args.
    if !cmd.parameters.is_empty() || cmd.command.contains("${") {
        return None;
    }
    let mut bytes = cmd.command.as_bytes().to_vec();
    bytes.push(b'\r');
    Some(bytes)
}

impl CoreState {
    /// Effective binding group for the Profile backing a session (reuses the
    /// virtual-group resolution already used by logging / MCP).
    fn trigger_binding_group_for_profile(&self, profile_id: &str) -> Option<String> {
        let profile = self.store.resolve(profile_id).ok().map(|r| r.profile)?;
        self.effective_profile_binding_group(&profile)
    }

    /// Effective binding group for a terminal Profile: an explicit user
    /// `group` wins; built-in / auto-detected Profiles fall back to the
    /// reserved virtual binding groups (docs/03 §5, docs/08 §6).
    pub(crate) fn effective_profile_binding_group(&self, profile: &rabby_profile::Profile) -> Option<String> {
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

    /// Reload triggers for all sessions when the quick-commands Profile changes.
    pub(super) fn reload_triggers_on_profile(self: &Arc<Self>, profile_id: &str) {
        if profile_id == QUICK_COMMANDS_PROFILE_ID {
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
        let group = self.trigger_binding_group_for_profile(&info.profile_id);
        let rules = compile_triggers(&self.store, &info.profile_id, group.as_deref());
        if let Some(actor) = self.supervisor.actor(session_id) {
            actor.update_triggers_now(rules);
        }
    }

    /// Inject compiled triggers into one session's Terminal Actor (hot reload).
    pub async fn reload_session_triggers(self: &Arc<Self>, session_id: &str) {
        let Some(info) = self.supervisor.get_info(session_id) else {
            return;
        };
        let group = self.trigger_binding_group_for_profile(&info.profile_id);
        let rules = compile_triggers(&self.store, &info.profile_id, group.as_deref());
        if let Some(actor) = self.supervisor.actor(session_id) {
            if let Err(e) = actor.update_triggers(rules).await {
                tracing::warn!(session = %session_id, error = %e, "update session triggers failed");
            }
        }
    }

    /// Hot-reload triggers for all active sessions (called when the
    /// `quick-commands` Profile changes or config sync downloads a new one).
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
    use rabby_profile::model::{QuickCommand, QuickCommandTrigger, TriggerMatchMode};

    fn qc_profile(yaml: &str) -> Profile {
        serde_yaml::from_str(yaml).unwrap()
    }

    const BASE: &str = "schema_version: 1\nid: quick-commands\nkind: quick-commands\nenabled: true\ndefault_group: default\ngroups:\n  - id: default\n    name: Default\n    commands:\n";

    #[test]
    fn compiles_raw_and_text_triggers_with_binding_precedence() {
        let yaml = format!(
            "{BASE}      - id: uboot\n        command: \"\\\\x15\"\n        raw: true\n        triggers:\n          - id: stop-autoboot\n            pattern: \"Hit any key to stop autoboot\"\n            match_mode: literal\n      - id: dmesg\n        command: dmesg\n        triggers:\n          - id: panic\n            pattern: \"panic:\"\n            scope: once-per-window\n            cooldown_ms: 5000\n            window_ms: 60000\n            max_fires: 3\n"
        );
        let profile = qc_profile(&yaml);
        let rules = compile_group_triggers(&profile, "serial-board", None);
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].action, b"\x15");
        assert_eq!(rules[0].match_mode, TriggerMatchMode::Literal);
        assert_eq!(rules[1].action, b"dmesg\r");
        assert_eq!(rules[1].max_fires, 3);
        assert_eq!(rules[1].cooldown_ms, 5000);
    }

    #[test]
    fn master_switch_off_yields_no_rules() {
        let yaml = format!(
            "{BASE}      - id: dmesg\n        command: dmesg\n        triggers:\n          - id: panic\n            pattern: panic\n"
        );
        let mut profile = qc_profile(&yaml);
        profile.enabled = Some(false);
        assert!(compile_group_triggers(&profile, "x", None).is_empty());
    }

    #[test]
    fn parameterized_command_is_skipped() {
        let yaml = format!(
            "{BASE}      - id: param\n        command: \"echo ${{msg}}\"\n        parameters:\n          - name: msg\n        triggers:\n          - id: t\n            pattern: go\n"
        );
        let profile = qc_profile(&yaml);
        assert!(compile_group_triggers(&profile, "x", None).is_empty());
    }

    #[test]
    fn explicit_session_binding_wins_over_default() {
        let yaml = format!(
            "{BASE}      - id: dmesg\n        command: dmesg\n        triggers:\n          - id: panic\n            pattern: panic\n  - id: serial-only\n    name: Serial\n    sessions: [serial-board]\n    commands:\n      - id: uboot\n        command: \"\\\\x15\"\n        raw: true\n        triggers:\n          - id: stop\n            pattern: autoboot\n"
        );
        let profile = qc_profile(&yaml);
        let rules = compile_group_triggers(&profile, "serial-board", None);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].id, "stop");
        let other = compile_group_triggers(&profile, "local-shell", None);
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].id, "panic");
    }

    #[test]
    fn command_action_raw_and_text() {
        let base = QuickCommand {
            id: "x".into(),
            name: None,
            command: "dmesg".into(),
            description: None,
            enabled: true,
            parameters: vec![],
            confirm: false,
            target: None,
            shortcut: None,
            raw: false,
            triggers: vec![],
        };
        assert_eq!(command_action(&base), Some(b"dmesg\r".to_vec()));
        let mut raw = base.clone();
        raw.command = "\\x15".into();
        raw.raw = true;
        assert_eq!(command_action(&raw), Some(b"\x15".to_vec()));
        let mut disabled = base;
        disabled.triggers = vec![QuickCommandTrigger {
            id: "t".into(),
            enabled: false,
            event: TriggerEvent::Output,
            match_mode: TriggerMatchMode::Regex,
            pattern: "x".into(),
            strip_ansi: true,
            line_buffered: true,
            case_sensitive: false,
            scope: Default::default(),
            cooldown_ms: 0,
            max_fires: 0,
            window_ms: 0,
        }];
        assert_eq!(command_action(&disabled), Some(b"dmesg\r".to_vec()));
    }
}
