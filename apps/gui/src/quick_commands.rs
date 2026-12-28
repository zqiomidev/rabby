//! Native GUI command-bar state + quick-command groups (v2).
//!
//! The bottom quick-command / input bar is a native GUI feature (no longer a
//! plugin). Its data lives in `<data-root>/state/quick_commands.json`.
//! Each named **command group** binds to one or more **non-builtin session**
//! (Profile) ids, plus a default group fallback; built-in sessions cannot be
//! bound and always use the default group.
//!
//! Only the v2 group document is read; missing or invalid content falls back
//! to the default command group (the built-in clear/help commands).
//!
//! Per-session dock visibility is kept in memory; command submission always
//! goes through the GUI Core client (`session.input`, `source=gui`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dotterm_protocol::PluginQuickCommandItem;
use serde::{Deserialize, Serialize};

pub const QUICK_COMMANDS_FILE: &str = "quick_commands.json";
pub const DEFAULT_PLACEHOLDER: &str = "输入命令，回车发送，Shift+Enter 换行";
pub const MAX_QUICK_COMMAND_ID_CHARS: usize = 128;
pub const MAX_QUICK_COMMAND_CHARS: usize = 8192;
pub const QUICK_COMMANDS_VERSION: u32 = 2;
pub const DEFAULT_GROUP_ID: &str = "default";
pub const MAX_GROUP_ID_CHARS: usize = 128;
pub const MAX_GROUP_NAME_CHARS: usize = 128;
pub const MAX_GROUPS: usize = 64;
pub const MAX_COMMANDS_PER_GROUP: usize = 100;
const DEFAULT_VISIBLE_KEY: &str = "__default__";

fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One named quick-command group bound to non-builtin session (Profile) ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickCommandGroup {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Bound non-builtin session (Profile) ids. Empty means the group is never
    /// selected automatically (the default group is used for fallbacks).
    #[serde(default)]
    pub sessions: Vec<String>,
    /// Bound profile group ids (`profiles.groups.<id>`); sessions in these
    /// groups use this command group unless overridden by `sessions`.
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub commands: Vec<PluginQuickCommandItem>,
}

impl Default for QuickCommandGroup {
    fn default() -> Self {
        Self {
            id: DEFAULT_GROUP_ID.to_string(),
            name: "默认".to_string(),
            sessions: Vec::new(),
            groups: Vec::new(),
            commands: Vec::new(),
        }
    }
}

impl QuickCommandGroup {
    /// Commands that are not sleeping, in configuration order. Sleeping
    /// commands stay persisted and visible in Settings but never render as
    /// bottom command bar chips.
    pub fn active_commands(&self) -> Vec<PluginQuickCommandItem> {
        self.commands
            .iter()
            .filter(|command| command.enabled)
            .cloned()
            .collect()
    }
}

/// Versioned quick-commands file (`quick_commands.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickCommandsFile {
    #[serde(default = "default_version")]
    pub version: u32,
    /// Feature master switch for quick commands / the bottom command dock
    /// (default `true`). When `false`, groups are preserved on disk but the
    /// dock and status-bar toggle are hidden.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_group_id")]
    pub default_group: String,
    #[serde(default)]
    pub groups: Vec<QuickCommandGroup>,
}

fn default_version() -> u32 {
    QUICK_COMMANDS_VERSION
}

fn default_enabled() -> bool {
    true
}

fn default_group_id() -> String {
    DEFAULT_GROUP_ID.to_string()
}

impl Default for QuickCommandsFile {
    fn default() -> Self {
        Self {
            version: QUICK_COMMANDS_VERSION,
            enabled: true,
            default_group: DEFAULT_GROUP_ID.to_string(),
            groups: vec![QuickCommandGroup::default()],
        }
    }
}

impl QuickCommandsFile {
    /// Parse a v2 group document.
    pub fn parse(text: &str) -> Result<Self, String> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("invalid quick commands JSON: {e}"))?;
        if !value
            .as_object()
            .is_some_and(|map| map.get("groups").is_some_and(|g| g.is_array()))
        {
            return Err("invalid quick commands JSON: expected v2 'groups' array".to_string());
        }
        let file: Self = serde_json::from_value(value)
            .map_err(|e| format!("invalid quick commands JSON: {e}"))?;
        file.sanitize()
    }

    /// Validate group ids / names / bindings and normalize whitespace.
    pub fn sanitize(self) -> Result<Self, String> {
        if self.groups.len() > MAX_GROUPS {
            return Err(format!("too many command groups (max {MAX_GROUPS})"));
        }
        let mut seen = HashSet::new();
        let mut groups = Vec::with_capacity(self.groups.len());
        for mut group in self.groups {
            let id = group.id.trim().to_string();
            if id.is_empty() || id.chars().count() > MAX_GROUP_ID_CHARS {
                return Err(format!(
                    "command group id must be 1..={MAX_GROUP_ID_CHARS} characters"
                ));
            }
            if !seen.insert(id.clone()) {
                return Err(format!("duplicate command group id '{id}'"));
            }
            group.id = id;
            group.name = group.name.trim().to_string();
            if group.name.chars().count() > MAX_GROUP_NAME_CHARS {
                return Err(format!(
                    "command group name too long (max {MAX_GROUP_NAME_CHARS})"
                ));
            }
            if group.name.is_empty() {
                group.name = group.id.clone();
            }
            group.sessions = group
                .sessions
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            group.groups = group
                .groups
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            group.commands = sanitize_quick_commands(&group.commands)?;
            groups.push(group);
        }
        if groups.is_empty() {
            groups.push(QuickCommandGroup::default());
        }
        let default_group = self.default_group.trim();
        let default_group = if groups.iter().any(|g| g.id == default_group) {
            default_group.to_string()
        } else {
            groups[0].id.clone()
        };
        Ok(Self {
            version: QUICK_COMMANDS_VERSION,
            enabled: self.enabled,
            default_group,
            groups,
        })
    }

    /// Commands for the default group (used by the quick-command add dialog
    /// and legacy callers). Sleeping commands are filtered out.
    pub fn default_commands(&self) -> Vec<PluginQuickCommandItem> {
        self.groups
            .iter()
            .find(|g| g.id == self.default_group)
            .or_else(|| self.groups.first())
            .map(QuickCommandGroup::active_commands)
            .unwrap_or_default()
    }

    /// Commands for the group bound to `profile_id`, or the default group.
    /// Sleeping commands are filtered out.
    pub fn resolve_commands(&self, profile_id: &str) -> Vec<PluginQuickCommandItem> {
        self.resolve_group(profile_id)
            .map(QuickCommandGroup::active_commands)
            .unwrap_or_default()
    }

    /// Resolve the group bound to `profile_id`, falling back to the default group.
    pub fn resolve_group(&self, profile_id: &str) -> Option<&QuickCommandGroup> {
        self.resolve_group_for(profile_id, None)
    }

    /// Resolve the command group for a session by Profile id + optional
    /// profile group id: explicit session binding wins, then group binding,
    /// then the default group.
    pub fn resolve_group_for(
        &self,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Option<&QuickCommandGroup> {
        if !profile_id.is_empty() {
            for group in &self.groups {
                if group.sessions.iter().any(|id| id == profile_id) {
                    return Some(group);
                }
            }
        }
        if let Some(group_id) = profile_group.map(str::trim).filter(|g| !g.is_empty()) {
            for group in &self.groups {
                if group.groups.iter().any(|id| id == group_id) {
                    return Some(group);
                }
            }
        }
        self.groups
            .iter()
            .find(|g| g.id == self.default_group)
            .or_else(|| self.groups.first())
    }

    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self)
            .map_err(|e| format!("serialize quick commands: {e}"))
    }
}

#[derive(Default)]
struct QuickCommandsState {
    visible: HashMap<String, bool>,
    quick_commands: Option<QuickCommandsFile>,
}

/// Native command-bar data store (quick-command groups + per-session visibility).
#[derive(Clone)]
pub struct QuickCommandsStore {
    /// Test/embedding override for the state directory.
    data_dir_override: Option<PathBuf>,
    state: Arc<Mutex<QuickCommandsState>>,
}

impl QuickCommandsStore {
    pub fn new() -> Self {
        Self {
            data_dir_override: None,
            state: Arc::new(Mutex::new(QuickCommandsState::default())),
        }
    }

    /// Construct with an explicit state directory (isolated tests).
    pub fn with_data_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir_override: Some(dir.into()),
            state: Arc::new(Mutex::new(QuickCommandsState::default())),
        }
    }

    pub fn placeholder(&self) -> &'static str {
        DEFAULT_PLACEHOLDER
    }

    pub fn show_input(&self) -> bool {
        true
    }

    pub fn data_file_path(&self) -> Option<PathBuf> {
        let dir = self
            .data_dir_override
            .clone()
            .unwrap_or_else(dotterm_paths::state_dir);
        Some(dir.join(QUICK_COMMANDS_FILE))
    }

    pub fn default_quick_commands() -> Vec<PluginQuickCommandItem> {
        vec![
            PluginQuickCommandItem {
                id: "clear".into(),
                name: Some("清屏".into()),
                command: "clear".into(),
                description: None,
                enabled: true,
            },
            PluginQuickCommandItem {
                id: "help".into(),
                name: Some("帮助".into()),
                command: "help".into(),
                description: None,
                enabled: true,
            },
        ]
    }

    fn default_quick_commands_file() -> QuickCommandsFile {
        let mut file = QuickCommandsFile::default();
        file.groups[0].commands = Self::default_quick_commands();
        file
    }

    /// Reset `<data-root>/state/quick_commands.json` to the built-in defaults.
    pub fn reset_to_defaults(&self) -> Result<(), String> {
        self.save_quick_commands_file(&Self::default_quick_commands_file())
    }

    /// Load quick-command groups from the native state path; missing or
    /// invalid content falls back to defaults containing the built-in
    /// clear/help commands.
    fn load_from_disk(&self) -> Option<QuickCommandsFile> {
        let path = self.data_file_path()?;
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(file) = QuickCommandsFile::parse(&text) {
                return Some(file);
            }
        }
        Some(Self::default_quick_commands_file())
    }

    /// Full v2 command-groups file (loaded lazily from disk).
    pub fn quick_commands_file(&self) -> QuickCommandsFile {
        let mut state = lock_or_recover(&self.state);
        if state.quick_commands.is_none() {
            state.quick_commands = Some(
                self.load_from_disk()
                    .unwrap_or_else(Self::default_quick_commands_file),
            );
        }
        state.quick_commands.clone().unwrap_or_default()
    }

    /// Default-group quick commands (legacy callers / quick-command add dialog).
    pub fn quick_commands(&self) -> Vec<PluginQuickCommandItem> {
        self.quick_commands_file().default_commands()
    }

    /// Resolve quick commands for a session's profile id.
    pub fn resolve_commands(&self, profile_id: &str) -> Vec<PluginQuickCommandItem> {
        self.quick_commands_file().resolve_commands(profile_id)
    }

    /// Resolve quick commands for a session by profile id + profile group id.
    pub fn resolve_commands_for(
        &self,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Vec<PluginQuickCommandItem> {
        self.quick_commands_file()
            .resolve_group_for(profile_id, profile_group)
            .map(QuickCommandGroup::active_commands)
            .unwrap_or_default()
    }

    /// Persist a full v2 command-groups file.
    pub fn save_quick_commands_file(&self, file: &QuickCommandsFile) -> Result<(), String> {
        let sanitized = file.clone().sanitize()?;
        let path = self
            .data_file_path()
            .ok_or_else(|| "cannot resolve state directory".to_string())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create state directory: {e}"))?;
        }
        let json = sanitized.to_json()?;
        fs::write(&path, json).map_err(|e| format!("write quick commands: {e}"))?;
        let mut state = lock_or_recover(&self.state);
        state.quick_commands = Some(sanitized);
        Ok(())
    }

    /// Persist a flat quick-command list (updates the default group, preserving
    /// other groups).
    pub fn save_quick_commands(
        &self,
        commands: &[PluginQuickCommandItem],
    ) -> Result<(), String> {
        let sanitized = sanitize_quick_commands(commands)?;
        let mut file = self.quick_commands_file();
        let default_id = file.default_group.clone();
        if let Some(group) = file.groups.iter_mut().find(|g| g.id == default_id) {
            group.commands = sanitized;
        } else {
            file.groups.push(QuickCommandGroup {
                id: default_id,
                name: "默认".to_string(),
                sessions: Vec::new(),
                groups: Vec::new(),
                commands: sanitized,
            });
        }
        self.save_quick_commands_file(&file)
    }

    /// Feature master switch (`quick_commands.json` `enabled`). Reads the
    /// cached flag without cloning the command groups.
    pub fn feature_enabled(&self) -> bool {
        let mut state = lock_or_recover(&self.state);
        if state.quick_commands.is_none() {
            state.quick_commands = Some(
                self.load_from_disk()
                    .unwrap_or_else(Self::default_quick_commands_file),
            );
        }
        state
            .quick_commands
            .as_ref()
            .map(|file| file.enabled)
            .unwrap_or(true)
    }

    /// Persist the feature master switch while preserving every command group
    /// and per-session visibility state.
    pub fn set_feature_enabled(&self, enabled: bool) -> Result<(), String> {
        let mut file = self.quick_commands_file();
        if file.enabled == enabled {
            return Ok(());
        }
        file.enabled = enabled;
        self.save_quick_commands_file(&file)
    }

    pub fn visible_for(&self, session_id: &str) -> bool {
        lock_or_recover(&self.state)
            .visible
            .get(session_id_key(session_id))
            .copied()
            .unwrap_or(false)
    }

    pub fn set_visible(&self, session_id: &str, visible: bool) {
        lock_or_recover(&self.state)
            .visible
            .insert(session_id_key(session_id).to_string(), visible);
    }

    pub fn toggle_visible(&self, session_id: &str) -> bool {
        let key = session_id_key(session_id).to_string();
        let mut state = lock_or_recover(&self.state);
        let next = !state.visible.get(&key).copied().unwrap_or(false);
        state.visible.insert(key, next);
        next
    }
}

impl Default for QuickCommandsStore {
    fn default() -> Self {
        Self::new()
    }
}

fn session_id_key(session_id: &str) -> &str {
    let trimmed = session_id.trim();
    if trimmed.is_empty() {
        DEFAULT_VISIBLE_KEY
    } else {
        trimmed
    }
}

pub fn sanitize_quick_commands(
    items: &[PluginQuickCommandItem],
) -> Result<Vec<PluginQuickCommandItem>, String> {
    if items.len() > MAX_COMMANDS_PER_GROUP {
        return Err(format!(
            "too many commands in a group (max {MAX_COMMANDS_PER_GROUP})"
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    let mut seen = HashSet::new();
    for item in items {
        let id = item.id.trim().to_string();
        if id.is_empty() || id.chars().count() > MAX_QUICK_COMMAND_ID_CHARS {
            return Err("quick command id must be 1..=128 characters".to_string());
        }
        if !seen.insert(id.clone()) {
            return Err(format!("duplicate quick command id '{id}'"));
        }
        let command = item.command.trim_end().to_string();
        if command.trim().is_empty() || command.chars().count() > MAX_QUICK_COMMAND_CHARS {
            return Err(format!("quick command '{id}' requires a non-empty command"));
        }
        let name = item
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(128).collect::<String>());
        let description = item
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(512).collect::<String>());
        out.push(PluginQuickCommandItem {
            id,
            name,
            command,
            description,
            enabled: item.enabled,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_save_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = QuickCommandsStore::with_data_dir(dir.path());
        assert_eq!(store.quick_commands().len(), 2);
        assert_eq!(store.quick_commands()[0].id, "clear");
        assert!(!store.visible_for("s-1"));
        assert!(store.toggle_visible("s-1"));
        assert!(store.visible_for("s-1"));
        store.set_visible("s-1", false);
        assert!(!store.visible_for("s-1"));
        let items = vec![PluginQuickCommandItem {
            id: "mycmd".into(),
            name: Some("My".into()),
            command: "echo hi".into(),
            description: None,
            enabled: true,
        }];
        store.save_quick_commands(&items).unwrap();
        let reloaded = QuickCommandsStore::with_data_dir(dir.path());
        assert_eq!(reloaded.quick_commands(), items);
        assert!(dir.path().join(QUICK_COMMANDS_FILE).is_file());
    }

    #[test]
    fn reset_to_defaults_restores_builtin_commands() {
        let dir = tempfile::tempdir().unwrap();
        let store = QuickCommandsStore::with_data_dir(dir.path());
        store
            .save_quick_commands(&[PluginQuickCommandItem {
                id: "custom".into(),
                name: Some("Custom".into()),
                command: "echo custom".into(),
                description: None,
                enabled: true,
            }])
            .unwrap();
        store.reset_to_defaults().unwrap();
        let reloaded = QuickCommandsStore::with_data_dir(dir.path());
        assert_eq!(reloaded.quick_commands(), QuickCommandsStore::default_quick_commands());
    }

    #[test]
    fn parse_rejects_v1_flat_format() {
        assert!(QuickCommandsFile::parse(
            r#"{"quick_commands":[{"id":"a","command":"echo a"}]}"#
        )
        .is_err());
        assert!(QuickCommandsFile::parse(r#"[{"id":"a","command":"echo a"}]"#).is_err());
        assert!(QuickCommandsFile::parse(
            r#"{"version":2,"groups":[{"id":"default","commands":[{"id":"a","command":""}]}]}"#
        )
        .is_err());
    }

    #[test]
    fn enabled_master_switch_defaults_true_and_round_trips() {
        // Documents without `enabled` default to true (feature on).
        let file = QuickCommandsFile::parse(
            r#"{"version":2,"default_group":"default","groups":[{"id":"default","commands":[{"id":"d","command":"echo d"}]}]}"#,
        )
        .unwrap();
        assert!(file.enabled);
        let json = file.to_json().unwrap();
        assert!(json.contains("\"enabled\": true"), "{json}");

        // Disabled document round-trips and keeps its groups.
        let file = QuickCommandsFile::parse(
            r#"{"version":2,"enabled":false,"default_group":"default","groups":[{"id":"default","commands":[{"id":"d","command":"echo d"}]},{"id":"ops","name":"Ops","commands":[{"id":"o","command":"echo o"}]}]}"#,
        )
        .unwrap();
        assert!(!file.enabled);
        assert_eq!(file.groups.len(), 2);
        let reloaded = QuickCommandsFile::parse(&file.to_json().unwrap()).unwrap();
        assert_eq!(reloaded, file);
    }

    #[test]
    fn store_feature_toggle_persists_and_preserves_groups() {
        let dir = tempfile::tempdir().unwrap();
        let store = QuickCommandsStore::with_data_dir(dir.path());
        assert!(store.feature_enabled());
        let mut file = store.quick_commands_file();
        file.groups.push(QuickCommandGroup {
            id: "ops".into(),
            name: "Ops".into(),
            commands: vec![PluginQuickCommandItem {
                id: "deploy".into(),
                name: Some("Deploy".into()),
                command: "make deploy".into(),
                description: None,
                enabled: true,
            }],
            ..Default::default()
        });
        store.save_quick_commands_file(&file).unwrap();
        store.set_feature_enabled(false).unwrap();
        assert!(!store.feature_enabled());
        let path = dir.path().join(QUICK_COMMANDS_FILE);
        let on_disk: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk["enabled"], serde_json::Value::Bool(false));
        assert_eq!(on_disk["groups"].as_array().unwrap().len(), 2);

        // A fresh store (restart) reads the persisted disabled flag and keeps groups.
        let reloaded = QuickCommandsStore::with_data_dir(dir.path());
        assert!(!reloaded.feature_enabled());
        assert!(reloaded
            .quick_commands_file()
            .groups
            .iter()
            .any(|g| g.id == "ops"));

        // Re-enabling restores availability with groups intact.
        reloaded.set_feature_enabled(true).unwrap();
        assert!(reloaded.feature_enabled());
        assert_eq!(reloaded.quick_commands_file().groups.len(), 2);
    }

    #[test]
    fn v2_groups_resolve_by_session_and_default_fallback() {
        let file = QuickCommandsFile::parse(
            r#"{
                "version": 2,
                "default_group": "default",
                "groups": [
                    {"id":"default","name":"默认","commands":[{"id":"d","command":"echo d"}]},
                    {"id":"prod","name":"生产","sessions":["prod-ssh","prod-db"],"commands":[{"id":"p","command":"echo p"}]},
                    {"id":"web","name":"Web","sessions":["web-app"],"commands":[{"id":"w","command":"echo w"}]}
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(file.resolve_commands("windows-pwsh")[0].id, "d");
        assert_eq!(file.resolve_commands("prod-ssh")[0].id, "p");
        assert_eq!(file.resolve_commands("prod-db")[0].id, "p");
        assert_eq!(file.resolve_commands("web-app")[0].id, "w");
        // Round-trip.
        let json = file.to_json().unwrap();
        assert_eq!(QuickCommandsFile::parse(&json).unwrap(), file);
    }

    #[test]
    fn sleeping_commands_persist_and_are_filtered_from_resolved_commands() {
        let file = QuickCommandsFile::parse(
            r#"{
                "version": 2,
                "default_group": "default",
                "groups": [
                    {"id":"default","name":"默认","commands":[
                        {"id":"clear","command":"clear"},
                        {"id":"sleepy","command":"echo sleepy","enabled":false}
                    ]},
                    {"id":"ops","name":"运维","sessions":["prod-ssh"],"commands":[
                        {"id":"all-sleep","command":"echo off","enabled":false}
                    ]}
                ]
            }"#,
        )
        .unwrap();
        let default_group = file.groups.iter().find(|g| g.id == "default").unwrap();
        // Missing `enabled` defaults to true; sleeping commands stay persisted.
        assert!(default_group.commands.iter().find(|c| c.id == "clear").unwrap().enabled);
        assert!(!default_group.commands.iter().find(|c| c.id == "sleepy").unwrap().enabled);
        assert_eq!(
            file.default_commands()
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            vec!["clear"]
        );
        assert_eq!(
            file.resolve_commands("windows-pwsh")
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            vec!["clear"]
        );
        // A bound group whose commands are all sleeping resolves to an empty
        // chip list without losing the group binding/selection.
        assert!(file.resolve_commands("prod-ssh").is_empty());
        assert_eq!(
            file.resolve_group_for("prod-ssh", None).map(|g| g.id.as_str()),
            Some("ops")
        );
        // Round-trip keeps the sleeping flag.
        let json = file.to_json().unwrap();
        assert!(json.contains("\"enabled\": false"), "{json}");
        let reparsed = QuickCommandsFile::parse(&json).unwrap();
        assert_eq!(reparsed, file);

        // Sanitizing keeps the sleeping flag intact.
        let sanitized = sanitize_quick_commands(&default_group.commands).unwrap();
        assert_eq!(
            sanitized
                .iter()
                .find(|c| c.id == "sleepy")
                .map(|c| c.enabled),
            Some(false)
        );
    }

    #[test]
    fn sanitize_rejects_duplicate_group_ids_and_invalid_commands() {
        let dup = QuickCommandsFile {
            version: 2,
            default_group: "default".into(),
            groups: vec![QuickCommandGroup::default(), QuickCommandGroup::default()],
            ..Default::default()
        };
        assert!(dup.sanitize().is_err());
        let bad = QuickCommandsFile {
            version: 2,
            default_group: "default".into(),
            groups: vec![QuickCommandGroup {
                commands: vec![PluginQuickCommandItem {
                    id: "x".into(),
                    name: None,
                    command: "   ".into(),
                    description: None,
                    enabled: true,
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(bad.sanitize().is_err());
    }

    #[test]
    fn v1_flat_file_is_not_upgraded_to_v2() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(QUICK_COMMANDS_FILE);
        let flat = r#"[{"id":"chip","name":"Chip","command":"echo CHIP"}]"#;
        fs::write(&path, flat).unwrap();
        let store = QuickCommandsStore::with_data_dir(dir.path());
        // Invalid v1 content falls back to defaults without upgrading the file.
        assert_eq!(store.quick_commands()[0].id, "clear");
        assert_eq!(fs::read_to_string(&path).unwrap(), flat);
    }

    #[test]
    fn legacy_plugin_file_is_not_read_or_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_dir = dir
            .path()
            .join("plugins")
            .join("com.dotterm.builtin.command-bar");
        fs::create_dir_all(&legacy_dir).unwrap();
        let legacy_file = legacy_dir.join(QUICK_COMMANDS_FILE);
        let flat = r#"[{"id":"chip","name":"Chip","command":"echo CHIP"}]"#;
        fs::write(&legacy_file, flat).unwrap();

        let prev = std::env::var_os(dotterm_paths::DATA_DIR_ENV);
        std::env::set_var(dotterm_paths::DATA_DIR_ENV, dir.path());
        let store = QuickCommandsStore::new();
        let commands = store.quick_commands();
        match prev {
            Some(value) => std::env::set_var(dotterm_paths::DATA_DIR_ENV, value),
            None => std::env::remove_var(dotterm_paths::DATA_DIR_ENV),
        }
        assert_eq!(commands[0].id, "clear");
        assert!(!dir.path().join("state").join(QUICK_COMMANDS_FILE).exists());
        assert_eq!(fs::read_to_string(&legacy_file).unwrap(), flat);
    }

    #[test]
    fn group_bindings_apply_with_session_override() {
        let file = QuickCommandsFile::parse(r#"{"version":2,"default_group":"default","groups":[{"id":"default","name":"默认","commands":[{"id":"d","command":"d"}]},{"id":"ops","name":"运维","groups":["prod"],"commands":[{"id":"o","command":"o"}]},{"id":"net","name":"网络","sessions":["prod-db"],"commands":[{"id":"n","command":"n"}]}]}"#).unwrap();
        assert_eq!(file.resolve_group_for("prod-web", Some("prod")).unwrap().id, "ops");
        assert_eq!(file.resolve_group_for("prod-db", Some("prod")).unwrap().id, "net");
        assert_eq!(file.resolve_group_for("plain", None).unwrap().id, "default");
    }

}
