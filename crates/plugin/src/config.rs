//! `global.yaml` `plugins` section helpers for the CLI (docs/04 §5).
//!
//! Plugin enablement and grants live in the `global` Profile (Profile-first
//! principle), under:
//!
//! ```yaml
//! plugins:
//!   entries:
//!     com.example.notifier:
//!       enabled: true
//!       operations: [session.list, session.read]
//!       events: [session.state_changed]
//! ```

use dotterm_protocol::{
    is_known_plugin_event, is_known_plugin_operation, is_plugin_forbidden_permission,
    is_valid_plugin_id,
};
use dotterm_profile::GlobalPluginsConfig;

#[derive(Debug, Clone, Default)]
pub struct GlobalPluginEntryUpdate {
    pub id: String,
    /// `Some(true)` enable, `Some(false)` disable, `None` leave unchanged.
    pub enabled: Option<bool>,
    /// Replace granted operations when `Some`; `None` preserves existing.
    pub operations: Option<Vec<String>>,
    /// Replace granted events when `Some`; `None` preserves existing.
    pub events: Option<Vec<String>>,
}

/// Extract and strictly parse the `plugins` section from global YAML text.
pub fn parse_plugins_yaml(content: &str) -> Result<Option<GlobalPluginsConfig>, String> {
    let value: serde_json::Value =
        serde_yaml::from_str(content).map_err(|e| format!("invalid YAML: {e}"))?;
    dotterm_profile::parse_plugins_strict(&value).map_err(|e| format!("invalid plugins section: {e}"))
}

fn validate_grant_list(list: &[String], is_ops: bool) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for raw in list {
        let name = raw.trim();
        if name.is_empty() {
            return Err("permission names must not be empty".into());
        }
        if is_plugin_forbidden_permission(name) || dotterm_profile::is_secret_like(name) {
            return Err(format!(
                "permission '{name}' touches secret/keychain material and can never be granted to a plugin"
            ));
        }
        let known = if is_ops {
            is_known_plugin_operation(name)
        } else {
            is_known_plugin_event(name)
        };
        if !known {
            let supported = if is_ops {
                dotterm_protocol::PLUGIN_OPERATIONS.join(", ")
            } else {
                dotterm_protocol::PLUGIN_EVENTS.join(", ")
            };
            return Err(format!(
                "unknown plugin {} '{name}' (supported: {supported})",
                if is_ops { "operation" } else { "event" }
            ));
        }
        if !out.iter().any(|x| x == name) {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

/// Patch the `plugins.entries.<id>` entry in a global Profile document.
///
/// Unknown top-level content is preserved (the document is re-serialized as
/// YAML; comments are not retained).
pub fn patch_global_plugins(
    content: &str,
    update: &GlobalPluginEntryUpdate,
) -> Result<String, String> {
    let id = update.id.trim();
    if !is_valid_plugin_id(id) {
        return Err(format!(
            "invalid plugin id '{id}': expected 1–128 lowercase [a-z0-9._-] starting with an alphanumeric"
        ));
    }
    let ops = match &update.operations {
        Some(list) => Some(validate_grant_list(list, true)?),
        None => None,
    };
    let events = match &update.events {
        Some(list) => Some(validate_grant_list(list, false)?),
        None => None,
    };

    let root_value: serde_yaml::Value =
        serde_yaml::from_str(content).map_err(|e| format!("invalid YAML: {e}"))?;
    let Some(root_map) = root_value.as_mapping().cloned() else {
        return Err("global Profile root must be a YAML mapping".into());
    };
    let kind = root_map
        .get(serde_yaml::Value::String("kind".into()))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !kind.is_empty() && kind != "global" {
        return Err(format!(
            "plugins can only be configured in a kind: global Profile (found kind: {kind})"
        ));
    }

    let plugins_key = serde_yaml::Value::String("plugins".into());
    let entries_key = serde_yaml::Value::String("entries".into());
    let id_key = serde_yaml::Value::String(id.into());

    let mut root_map = root_map;
    let mut plugins_map = match root_map.get(&plugins_key) {
        None => serde_yaml::Mapping::new(),
        Some(v) => v
            .as_mapping()
            .cloned()
            .ok_or_else(|| "plugins section must be a mapping with an entries map".to_string())?,
    };
    let mut entries_map = match plugins_map.get(&entries_key) {
        None => serde_yaml::Mapping::new(),
        Some(v) => v
            .as_mapping()
            .cloned()
            .ok_or_else(|| "plugins.entries must be a mapping".to_string())?,
    };
    let existing = entries_map.get(&id_key).and_then(|v| v.as_mapping()).cloned();
    let existing_enabled = existing
        .as_ref()
        .and_then(|m| m.get(serde_yaml::Value::String("enabled".into())))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let existing_ops = existing
        .as_ref()
        .and_then(|m| m.get(serde_yaml::Value::String("operations".into())))
        .and_then(|v| v.as_sequence())
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let existing_events = existing
        .as_ref()
        .and_then(|m| m.get(serde_yaml::Value::String("events".into())))
        .and_then(|v| v.as_sequence())
        .map(|seq| {
            seq.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let enabled = update.enabled.unwrap_or(existing_enabled);
    let final_ops = match ops {
        Some(list) => list,
        None => validate_grant_list(&existing_ops, true)?,
    };
    let final_events = match events {
        Some(list) => list,
        None => validate_grant_list(&existing_events, false)?,
    };

    let mut entry = serde_yaml::Mapping::new();
    entry.insert(
        serde_yaml::Value::String("enabled".into()),
        serde_yaml::Value::Bool(enabled),
    );
    entry.insert(
        serde_yaml::Value::String("operations".into()),
        serde_yaml::Value::Sequence(
            final_ops
                .into_iter()
                .map(serde_yaml::Value::String)
                .collect(),
        ),
    );
    entry.insert(
        serde_yaml::Value::String("events".into()),
        serde_yaml::Value::Sequence(
            final_events
                .into_iter()
                .map(serde_yaml::Value::String)
                .collect(),
        ),
    );
    entries_map.insert(id_key, serde_yaml::Value::Mapping(entry));
    plugins_map.insert(entries_key, serde_yaml::Value::Mapping(entries_map));
    root_map.insert(plugins_key, serde_yaml::Value::Mapping(plugins_map));

    serde_yaml::to_string(&serde_yaml::Value::Mapping(root_map))
        .map_err(|e| format!("failed to serialize updated global Profile: {e}"))
}

/// Convenience wrapper for enable/disable commands.
pub fn set_plugin_enabled(
    content: &str,
    id: &str,
    enabled: bool,
    operations: Option<Vec<String>>,
    events: Option<Vec<String>>,
) -> Result<String, String> {
    patch_global_plugins(
        content,
        &GlobalPluginEntryUpdate {
            id: id.to_string(),
            enabled: Some(enabled),
            operations,
            events,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GLOBAL: &str = r#"schema_version: 1
id: global
kind: global
app:
  theme: graphite-dark
"#;

    #[test]
    fn enable_writes_entry_and_preserves_other_sections() {
        let updated = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["session.list".into(), "session.read".into()]),
            Some(vec!["session.state_changed".into()]),
        )
        .unwrap();
        let cfg = parse_plugins_yaml(&updated).unwrap().unwrap();
        let entry = cfg.entries.get("com.example.notifier").unwrap();
        assert!(entry.enabled);
        assert_eq!(entry.operations, vec!["session.list", "session.read"]);
        assert_eq!(entry.events, vec!["session.state_changed"]);
        // Other sections survive the round-trip.
        let value: serde_json::Value = serde_yaml::from_str(&updated).unwrap();
        assert_eq!(value["app"]["theme"], "graphite-dark");
        assert_eq!(value["kind"], "global");
    }

    #[test]
    fn disable_preserves_existing_grants() {
        let enabled = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["session.list".into()]),
            None,
        )
        .unwrap();
        let disabled = set_plugin_enabled(&enabled, "com.example.notifier", false, None, None).unwrap();
        let cfg = parse_plugins_yaml(&disabled).unwrap().unwrap();
        let entry = cfg.entries.get("com.example.notifier").unwrap();
        assert!(!entry.enabled);
        assert_eq!(entry.operations, vec!["session.list"]);
    }

    #[test]
    fn forbidden_and_unknown_grants_are_rejected() {
        let err = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["secret.resolve".into()]),
            None,
        )
        .unwrap_err();
        assert!(err.contains("hard-forbidden") || err.contains("secret"), "{err}");
        let err = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            None,
            Some(vec!["keychain.read".into()]),
        )
        .unwrap_err();
        assert!(err.contains("secret"), "{err}");
        let err = set_plugin_enabled(
            GLOBAL,
            "com.example.notifier",
            true,
            Some(vec!["bogus.op".into()]),
            None,
        )
        .unwrap_err();
        assert!(err.contains("unknown plugin operation"), "{err}");
        let err = set_plugin_enabled(GLOBAL, "Bad ID", true, None, None).unwrap_err();
        assert!(err.contains("invalid plugin id"), "{err}");
    }

    #[test]
    fn non_global_document_is_rejected() {
        let terminal = "schema_version: 1\nid: local\nkind: terminal\n";
        let err = set_plugin_enabled(terminal, "com.example.notifier", true, None, None).unwrap_err();
        assert!(err.contains("kind: global"), "{err}");
    }
}
