//! Curated plugin permission model (docs/10 §6.4, §8).
//!
//! Default deny: a plugin only receives operations/events that are both
//! declared in its manifest **and** explicitly granted in `global.yaml`
//! (`plugins.entries.<id>`). Secret/keychain capabilities are filtered out
//! unconditionally, even if a manifest or configuration attempts to list them.

use std::collections::BTreeSet;

use dotterm_protocol::{
    is_known_plugin_event, is_known_plugin_operation, is_plugin_forbidden_permission,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PermissionSet {
    pub operations: Vec<String>,
    pub events: Vec<String>,
}

impl PermissionSet {
    /// Effective permissions = manifest-declared ∩ user-granted, filtered to the
    /// curated allowlist and stripped of hard-forbidden secret capabilities.
    pub fn resolve(
        declared_operations: &[String],
        declared_events: &[String],
        granted_operations: &[String],
        granted_events: &[String],
    ) -> Self {
        Self {
            operations: effective_operations(declared_operations, granted_operations),
            events: effective_events(declared_events, granted_events),
        }
    }

    pub fn may_call(&self, operation: &str) -> bool {
        self.operations.iter().any(|op| op == operation)
    }

    pub fn may_subscribe(&self, event: &str) -> bool {
        self.events.iter().any(|ev| ev == event)
    }
}

fn allowed_capability(name: &str, is_operation: bool) -> bool {
    let name = name.trim();
    if name.is_empty() || is_plugin_forbidden_permission(name) {
        return false;
    }
    if is_operation {
        is_known_plugin_operation(name)
    } else {
        is_known_plugin_event(name)
    }
}

pub fn effective_operations(declared: &[String], granted: &[String]) -> Vec<String> {
    intersect(declared, granted, true)
}

pub fn effective_events(declared: &[String], granted: &[String]) -> Vec<String> {
    intersect(declared, granted, false)
}

fn intersect(declared: &[String], granted: &[String], is_operation: bool) -> Vec<String> {
    let declared_set: BTreeSet<&str> = declared
        .iter()
        .map(|s| s.trim())
        .filter(|s| allowed_capability(s, is_operation))
        .collect();
    let granted_set: BTreeSet<&str> = granted
        .iter()
        .map(|s| s.trim())
        .filter(|s| allowed_capability(s, is_operation))
        .collect();
    declared_set
        .intersection(&granted_set)
        .map(|s| (*s).to_string())
        .collect()
}

pub fn is_operation_granted(declared: &[String], granted: &[String], operation: &str) -> bool {
    let operation = operation.trim();
    allowed_capability(operation, true)
        && declared.iter().any(|s| s.trim() == operation)
        && granted.iter().any(|s| s.trim() == operation)
}

pub fn is_event_granted(declared: &[String], granted: &[String], event: &str) -> bool {
    let event = event.trim();
    allowed_capability(event, false)
        && declared.iter().any(|s| s.trim() == event)
        && granted.iter().any(|s| s.trim() == event)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn default_deny_and_intersection() {
        let declared = v(&["session.list", "session.read", "session.input", "bogus.op"]);
        let granted = v(&["session.list", "session.input", "profile.save"]);
        assert_eq!(
            effective_operations(&declared, &granted),
            v(&["session.input", "session.list"])
        );
        // Missing grant => denied.
        assert!(!is_operation_granted(&declared, &v(&[]), "session.list"));
        assert!(is_operation_granted(&declared, &granted, "session.list"));
        assert!(!is_operation_granted(&declared, &granted, "session.read"));
        // Unknown operation never becomes effective even if both sides list it.
        assert!(!is_operation_granted(&declared, &granted, "bogus.op"));
    }

    #[test]
    fn secret_capabilities_are_hard_forbidden_even_if_declared_and_granted() {
        let declared = v(&[
            "secret.resolve",
            "keychain.read",
            "session.read",
            "secret://ssh/dev/password",
        ]);
        let granted = v(&[
            "secret.resolve",
            "keychain.read",
            "session.read",
            "mcp.token",
        ]);
        assert_eq!(effective_operations(&declared, &granted), v(&["session.read"]));
        assert!(!is_operation_granted(&declared, &granted, "secret.resolve"));
        assert!(!is_operation_granted(&declared, &granted, "keychain.read"));
        for event in ["secret.changed", "keychain.updated", "profile.secret"] {
            assert!(!is_event_granted(&[event.into()], &[event.into()], event));
        }
    }

    #[test]
    fn events_are_default_deny_including_high_frequency_ones() {
        let declared = v(&["session.opened", "terminal.output", "session.input"]);
        let granted = v(&["session.opened"]);
        let set = PermissionSet::resolve(&[], &declared, &[], &granted);
        assert_eq!(set.events, v(&["session.opened"]));
        assert!(set.may_subscribe("session.opened"));
        assert!(!set.may_subscribe("terminal.output"));
        // Explicit grant enables the high-frequency event.
        let set = PermissionSet::resolve(&[], &declared, &[], &declared);
        assert!(set.may_subscribe("terminal.output"));
        // Unknown events are ignored.
        let unknown = v(&["terminal.output", "made.up"]);
        let set = PermissionSet::resolve(&[], &unknown, &[], &unknown);
        assert_eq!(set.events, v(&["terminal.output"]));
    }
}
