//! Native GUI command-bar state + quick-command groups.
//!
//! Quick commands are stored in a Core-managed `kind: quick-commands` Profile
//! (`id: quick-commands`, YAML). Core is the single source of truth: the GUI
//! reads the Profile through `profile.read` and persists every mutation through
//! `profile.save` / `profile.create`. This module only holds the parsed
//! in-memory model plus per-session dock visibility; it never touches the
//! filesystem.
//!
//! Each named **command group** binds to one or more **non-builtin session**
//! (Profile) ids and/or profile group ids, plus a default group fallback;
//! built-in sessions cannot be bound and always use the default group.
//!
//! Per-session dock visibility is kept in memory; command submission always
//! goes through the GUI Core client (`session.input`, `source=gui`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

/// Singleton Profile id/kind holding all quick-command settings.
pub const QUICK_COMMANDS_PROFILE_ID: &str = "quick-commands";
pub const QUICK_COMMANDS_PROFILE_KIND: &str = "quick-commands";
pub const QUICK_COMMANDS_PROFILE_NAME: &str = "快速命令";
pub const QUICK_COMMANDS_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_PLACEHOLDER: &str = "输入命令，回车发送，Shift+Enter 换行";
pub const MAX_QUICK_COMMAND_ID_CHARS: usize = 128;
pub const MAX_QUICK_COMMAND_CHARS: usize = 8192;
pub const DEFAULT_GROUP_ID: &str = "default";
pub const MAX_GROUP_ID_CHARS: usize = 128;
pub const MAX_GROUP_NAME_CHARS: usize = 128;
pub const MAX_GROUPS: usize = 64;
pub const MAX_COMMANDS_PER_GROUP: usize = 100;
const DEFAULT_VISIBLE_KEY: &str = "__default__";

fn read_or_recover<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_or_recover<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One quick command inside a `kind: quick-commands` Profile.
///
/// The GUI edits `id` / `name` / `command` / `description` / `enabled`; optional
/// `QuickCommand` fields it does not edit (`parameters`, `confirm`, `target`,
/// `shortcut` and any future fields) are preserved verbatim in `extra` so a
/// GUI save never drops hand-authored Profile data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickCommandItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_yaml::Value>,
}

/// One named quick-command group bound to non-builtin session (Profile) ids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    pub commands: Vec<QuickCommandItem>,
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
    pub fn active_commands(&self) -> Vec<QuickCommandItem> {
        self.commands
            .iter()
            .filter(|command| command.enabled)
            .cloned()
            .collect()
    }
}

/// Parsed quick-commands Profile document (`kind: quick-commands`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickCommandsProfile {
    /// Feature master switch for quick commands / the bottom command dock
    /// (default `true`). When `false`, groups are preserved in the Profile but
    /// the dock and status-bar toggle are hidden.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default = "default_group_id")]
    pub default_group: String,
    #[serde(default)]
    pub groups: Vec<QuickCommandGroup>,
}

fn default_enabled() -> bool {
    true
}

fn default_group_id() -> String {
    DEFAULT_GROUP_ID.to_string()
}

impl Default for QuickCommandsProfile {
    fn default() -> Self {
        Self::with_default_commands()
    }
}

#[derive(Deserialize)]
struct ProfileYaml {
    id: String,
    kind: String,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    default_group: Option<String>,
    groups: Vec<QuickCommandGroup>,
}

#[derive(Serialize)]
struct ProfileDoc<'a> {
    schema_version: u32,
    id: &'static str,
    kind: &'static str,
    name: &'static str,
    enabled: bool,
    default_group: &'a str,
    groups: Vec<GroupDoc<'a>>,
}

#[derive(Serialize)]
struct GroupDoc<'a> {
    id: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sessions: &'a Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    groups: &'a Vec<String>,
    commands: &'a [QuickCommandItem],
}

impl QuickCommandsProfile {
    pub fn with_default_commands() -> Self {
        Self {
            enabled: true,
            default_group: DEFAULT_GROUP_ID.to_string(),
            groups: vec![QuickCommandGroup {
                id: DEFAULT_GROUP_ID.to_string(),
                name: "默认".to_string(),
                sessions: Vec::new(),
                groups: Vec::new(),
                commands: QuickCommandsStore::default_quick_commands(),
            }],
        }
    }

    /// Parse a `kind: quick-commands` Profile YAML document returned by Core.
    pub fn parse(text: &str) -> Result<Self, String> {
        let doc: ProfileYaml = serde_yaml::from_str(text)
            .map_err(|e| format!("invalid quick commands Profile: {e}"))?;
        if doc.kind != QUICK_COMMANDS_PROFILE_KIND {
            return Err(format!(
                "invalid quick commands Profile: expected kind '{QUICK_COMMANDS_PROFILE_KIND}', got '{}'",
                doc.kind
            ));
        }
        if doc.id != QUICK_COMMANDS_PROFILE_ID {
            return Err(format!(
                "invalid quick commands Profile: expected id '{QUICK_COMMANDS_PROFILE_ID}', got '{}'",
                doc.id
            ));
        }
        Self {
            enabled: doc.enabled.unwrap_or(true),
            default_group: doc.default_group.unwrap_or_else(default_group_id),
            groups: doc.groups,
        }
        .sanitize()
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
            enabled: self.enabled,
            default_group,
            groups,
        })
    }

    /// Commands for the default group (used by the quick-command add dialog
    /// and legacy callers). Sleeping commands are filtered out.
    pub fn default_commands(&self) -> Vec<QuickCommandItem> {
        self.groups
            .iter()
            .find(|g| g.id == self.default_group)
            .or_else(|| self.groups.first())
            .map(QuickCommandGroup::active_commands)
            .unwrap_or_default()
    }

    /// Commands for the group bound to `profile_id`, or the default group.
    /// Sleeping commands are filtered out.
    pub fn resolve_commands(&self, profile_id: &str) -> Vec<QuickCommandItem> {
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

    /// Serialize to a complete `kind: quick-commands` Profile YAML document.
    pub fn to_yaml(&self) -> Result<String, String> {
        let doc = ProfileDoc {
            schema_version: QUICK_COMMANDS_SCHEMA_VERSION,
            id: QUICK_COMMANDS_PROFILE_ID,
            kind: QUICK_COMMANDS_PROFILE_KIND,
            name: QUICK_COMMANDS_PROFILE_NAME,
            enabled: self.enabled,
            default_group: &self.default_group,
            groups: self
                .groups
                .iter()
                .map(|group| GroupDoc {
                    id: &group.id,
                    name: &group.name,
                    sessions: &group.sessions,
                    groups: &group.groups,
                    commands: &group.commands,
                })
                .collect(),
        };
        serde_yaml::to_string(&doc).map_err(|e| format!("serialize quick commands Profile: {e}"))
    }
}

#[derive(Default)]
struct QuickCommandsState {
    visible: HashMap<String, bool>,
    /// Immutable snapshot replaced only on mutations; render paths clone the
    /// `Arc` instead of deep-cloning the whole Profile every frame (PERF-10).
    profile: Arc<QuickCommandsProfile>,
    /// Last Profile state confirmed by Core (`profile.read` or a successful
    /// save); used to roll back optimistic local edits on save failure.
    persisted: QuickCommandsProfile,
    /// Last Core revision seen for the quick-commands Profile (`None` until
    /// the first `profile.read` completes).
    revision: Option<u64>,
    loaded: bool,
    /// Incremented on every local mutation so an in-flight save can detect
    /// newer edits and persist them after the current response.
    edit_seq: u64,
}

/// Native command-bar data store (parsed quick-commands Profile + per-session
/// visibility). Persistence is performed by the GUI controller through Core
/// `profile.save` / `profile.create`.
#[derive(Clone)]
pub struct QuickCommandsStore {
    state: Arc<RwLock<QuickCommandsState>>,
}

impl QuickCommandsStore {
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(QuickCommandsState {
                visible: HashMap::new(),
                profile: Arc::new(QuickCommandsProfile::default()),
                persisted: QuickCommandsProfile::default(),
                revision: None,
                loaded: false,
                edit_seq: 0,
            })),
        }
    }

    pub fn placeholder(&self) -> &'static str {
        DEFAULT_PLACEHOLDER
    }

    pub fn show_input(&self) -> bool {
        true
    }

    pub fn default_quick_commands() -> Vec<QuickCommandItem> {
        vec![
            QuickCommandItem {
                id: "clear".into(),
                name: Some("清屏".into()),
                command: "clear".into(),
                description: None,
                enabled: true,
                extra: BTreeMap::new(),
            },
            QuickCommandItem {
                id: "help".into(),
                name: Some("帮助".into()),
                command: "help".into(),
                description: None,
                enabled: true,
                extra: BTreeMap::new(),
            },
        ]
    }

    /// Replace the in-memory Profile from a Core `profile.read` document.
    /// Returns `true` when the loaded document differs from the cached one.
    pub fn load_from_profile(&self, yaml: &str, revision: u64) -> Result<bool, String> {
        let parsed = QuickCommandsProfile::parse(yaml)?;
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

    /// Replace the in-memory Profile with a locally mutated copy. Does not
    /// write files; the controller persists the serialized Profile via Core.
    pub fn apply_local(
        &self,
        profile: QuickCommandsProfile,
    ) -> Result<QuickCommandsProfile, String> {
        let sanitized = profile.sanitize()?;
        let mut state = write_or_recover(&self.state);
        state.profile = Arc::new(sanitized.clone());
        state.edit_seq = state.edit_seq.saturating_add(1);
        Ok(sanitized)
    }

    /// Reset the in-memory Profile to built-in defaults (clear/help).
    pub fn reset_local_to_defaults(&self) -> QuickCommandsProfile {
        let default = QuickCommandsProfile::default();
        let mut state = write_or_recover(&self.state);
        state.profile = Arc::new(default.clone());
        state.edit_seq = state.edit_seq.saturating_add(1);
        default
    }

    /// Cheap immutable snapshot for render paths (no deep Profile clone).
    pub fn profile_arc(&self) -> Arc<QuickCommandsProfile> {
        Arc::clone(&read_or_recover(&self.state).profile)
    }

    /// Current parsed quick-commands Profile.
    pub fn profile(&self) -> QuickCommandsProfile {
        (*self.profile_arc()).clone()
    }

    /// Serialize the current Profile for a Core `profile.save`/`create` call.
    pub fn profile_yaml(&self) -> Result<String, String> {
        read_or_recover(&self.state).profile.to_yaml()
    }

    pub fn revision(&self) -> Option<u64> {
        read_or_recover(&self.state).revision
    }

    /// Update the last known Core revision after a successful save/create.
    /// When `sent_seq` matches the latest local edit the current Profile is
    /// recorded as the Core-confirmed state.
    pub fn set_revision(&self, revision: u64, sent_seq: u64) {
        let mut state = write_or_recover(&self.state);
        state.revision = Some(revision);
        if state.edit_seq == sent_seq {
            state.persisted = (*state.profile).clone();
        }
    }

    /// Roll back optimistic local edits to the last Core-confirmed Profile
    /// (used when a save fails and no Core reload is available).
    pub fn revert_to_persisted(&self) -> QuickCommandsProfile {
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

    /// Default-group quick commands (legacy callers / quick-command add dialog).
    pub fn quick_commands(&self) -> Vec<QuickCommandItem> {
        self.profile().default_commands()
    }

    /// Resolve quick commands for a session's profile id.
    pub fn resolve_commands(&self, profile_id: &str) -> Vec<QuickCommandItem> {
        self.profile().resolve_commands(profile_id)
    }

    /// Resolve quick commands for a session by profile id + profile group id.
    pub fn resolve_commands_for(
        &self,
        profile_id: &str,
        profile_group: Option<&str>,
    ) -> Vec<QuickCommandItem> {
        self.profile()
            .resolve_group_for(profile_id, profile_group)
            .map(QuickCommandGroup::active_commands)
            .unwrap_or_default()
    }

    /// Feature master switch (`enabled` in the quick-commands Profile).
    pub fn feature_enabled(&self) -> bool {
        read_or_recover(&self.state).profile.enabled
    }

    pub fn visible_for(&self, session_id: &str) -> bool {
        read_or_recover(&self.state)
            .visible
            .get(session_id_key(session_id))
            .copied()
            .unwrap_or(false)
    }

    pub fn set_visible(&self, session_id: &str, visible: bool) {
        write_or_recover(&self.state)
            .visible
            .insert(session_id_key(session_id).to_string(), visible);
    }

    pub fn toggle_visible(&self, session_id: &str) -> bool {
        let key = session_id_key(session_id).to_string();
        let mut state = write_or_recover(&self.state);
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

/// Trigger settings edited by the Settings -> Quick commands dialog.
///
/// Stored inside `QuickCommandItem.extra` as `raw` and `triggers[0]` so the GUI
/// preserves any additional hand-authored triggers and never drops unknown
/// `QuickCommand` fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandTriggerEdit {
    pub pattern: String,
    pub regex: bool,
    pub raw: bool,
}

impl CommandTriggerEdit {
    /// Read the first trigger's pattern/mode plus `raw` from `extra`.
    pub fn from_extra(extra: &BTreeMap<String, serde_yaml::Value>) -> Self {
        let raw = extra.get("raw").and_then(|v| v.as_bool()).unwrap_or(false);
        let (mut pattern, mut regex) = (String::new(), true);
        if let Some(triggers) = extra.get("triggers").and_then(|v| v.as_sequence()) {
            if let Some(first) = triggers.first().and_then(|v| v.as_mapping()) {
                pattern = first
                    .get(serde_yaml::Value::String("pattern".into()))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let mode = first
                    .get(serde_yaml::Value::String("match_mode".into()))
                    .and_then(|v| v.as_str())
                    .unwrap_or("regex");
                regex = mode != "literal";
            }
        }
        Self {
            pattern,
            regex,
            raw,
        }
    }

    /// Write `raw` and `triggers` back into `extra`, removing them when empty.
    pub fn apply_to_extra(&self, extra: &mut BTreeMap<String, serde_yaml::Value>) {
        if self.raw {
            extra.insert("raw".into(), serde_yaml::Value::Bool(true));
        } else {
            extra.remove("raw");
        }
        if self.pattern.trim().is_empty() {
            extra.remove("triggers");
            return;
        }
        let mut trigger = serde_yaml::Mapping::new();
        trigger.insert(
            serde_yaml::Value::String("id".into()),
            serde_yaml::Value::String("auto".into()),
        );
        trigger.insert(
            serde_yaml::Value::String("pattern".into()),
            serde_yaml::Value::String(self.pattern.clone()),
        );
        trigger.insert(
            serde_yaml::Value::String("match_mode".into()),
            serde_yaml::Value::String(if self.regex { "regex" } else { "literal" }.into()),
        );
        extra.insert(
            "triggers".into(),
            serde_yaml::Value::Sequence(vec![serde_yaml::Value::Mapping(trigger)]),
        );
    }
}

pub fn sanitize_quick_commands(
    items: &[QuickCommandItem],
) -> Result<Vec<QuickCommandItem>, String> {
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
        out.push(QuickCommandItem {
            id,
            name,
            command,
            description,
            enabled: item.enabled,
            extra: item.extra.clone(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> QuickCommandsProfile {
        QuickCommandsProfile {
            enabled: true,
            default_group: "default".to_string(),
            groups: vec![
                QuickCommandGroup {
                    id: "default".into(),
                    name: "默认".into(),
                    sessions: Vec::new(),
                    groups: Vec::new(),
                    commands: QuickCommandsStore::default_quick_commands(),
                },
                QuickCommandGroup {
                    id: "ops".into(),
                    name: "运维".into(),
                    sessions: vec!["prod-ssh".into()],
                    groups: vec!["prod".into()],
                    commands: vec![QuickCommandItem {
                        id: "deploy".into(),
                        name: Some("Deploy".into()),
                        command: "make deploy".into(),
                        description: Some("部署".into()),
                        enabled: true,
                        extra: BTreeMap::new(),
                    }],
                },
            ],
        }
    }

    #[test]
    fn default_profile_contains_builtin_commands() {
        let store = QuickCommandsStore::new();
        let commands = store.quick_commands();
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].id, "clear");
        assert_eq!(commands[1].id, "help");
        assert!(store.feature_enabled());
        assert!(!store.visible_for("s-1"));
        assert!(store.toggle_visible("s-1"));
        assert!(store.visible_for("s-1"));
        store.set_visible("s-1", false);
        assert!(!store.visible_for("s-1"));
    }

    #[test]
    fn profile_yaml_roundtrip_preserves_groups_commands_and_sleeping() {
        let mut profile = sample_profile();
        profile.groups[0].commands[1].enabled = false;
        let yaml = profile.to_yaml().unwrap();
        assert!(yaml.contains("kind: quick-commands"), "{yaml}");
        assert!(yaml.contains("schema_version: 1"), "{yaml}");
        assert!(yaml.contains("kind: quick-commands"), "{yaml}");
        let reparsed = QuickCommandsProfile::parse(&yaml).unwrap();
        assert_eq!(reparsed, profile);
        assert!(!reparsed.groups[0].commands[1].enabled);
        // Sleeping commands stay persisted but are filtered from active chips.
        assert_eq!(
            reparsed.default_commands()
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            vec!["clear"]
        );
    }

    #[test]
    fn profile_yaml_roundtrip_preserves_optional_quick_command_fields() {
        let yaml = r#"schema_version: 1
id: quick-commands
kind: quick-commands
enabled: true
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: deploy
        name: Deploy
        command: ./deploy.sh ${env}
        description: 部署
        parameters:
          - name: env
            description: 目标环境
            required: true
            choices: [staging, prod]
        confirm: true
        target: all-splits
        shortcut: Ctrl+Shift+D
"#;
        let profile = QuickCommandsProfile::parse(yaml).unwrap();
        let out = profile.to_yaml().unwrap();
        let value: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        let command = &value["groups"][0]["commands"][0];
        assert_eq!(command["parameters"][0]["name"].as_str(), Some("env"));
        assert_eq!(command["parameters"][0]["required"].as_bool(), Some(true));
        assert_eq!(command["confirm"].as_bool(), Some(true));
        assert_eq!(command["target"].as_str(), Some("all-splits"));
        assert_eq!(command["shortcut"].as_str(), Some("Ctrl+Shift+D"));
        // Equality is part of roundtrip (extra fields included).
        let reparsed = QuickCommandsProfile::parse(&out).unwrap();
        assert_eq!(reparsed, profile);
        assert!(
            reparsed.groups[0].commands[0].extra.contains_key("parameters"),
            "{:?}",
            reparsed.groups[0].commands[0].extra
        );
    }

    #[test]
    fn parse_rejects_non_profile_documents() {
        // Legacy flat/JSON quick-command documents are not accepted.
        assert!(QuickCommandsProfile::parse(
            r#"{"quick_commands":[{"id":"a","command":"echo a"}]}"#
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(r#"[{"id":"a","command":"echo a"}]"#).is_err());
        assert!(QuickCommandsProfile::parse(
            r#"{"version":2,"groups":[{"id":"default","commands":[{"id":"a","command":"echo a"}]}]}"#
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(
            "schema_version: 1\nid: other\nkind: quick-commands\ngroups: []\n"
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(
            "schema_version: 1\nid: quick-commands\nkind: terminal\nquick_commands: []\n"
        )
        .is_err());
        assert!(QuickCommandsProfile::parse(
            "schema_version: 1\nid: quick-commands\nkind: quick-commands\n"
        )
        .is_err());
    }

    #[test]
    fn store_loads_revisions_and_tracks_local_edits() {
        let store = QuickCommandsStore::new();
        assert!(!store.is_loaded());
        let profile = sample_profile();
        let yaml = profile.to_yaml().unwrap();
        assert!(store.load_from_profile(&yaml, 3).unwrap());
        assert!(store.is_loaded());
        assert_eq!(store.revision(), Some(3));
        assert!(!store.load_from_profile(&yaml, 3).unwrap());
        let seq = store.edit_seq();
        let mut next = store.profile();
        next.enabled = false;
        store.apply_local(next).unwrap();
        assert!(store.edit_seq() > seq);
        assert!(!store.feature_enabled());
        // Local edits do not change the revision until Core confirms a save.
        assert_eq!(store.revision(), Some(3));
        let sent_seq = store.edit_seq();
        store.set_revision(4, sent_seq);
        assert_eq!(store.revision(), Some(4));
    }

    #[test]
    fn reset_local_to_defaults_restores_builtin_commands() {
        let store = QuickCommandsStore::new();
        let mut profile = sample_profile();
        profile.groups[0].commands = vec![QuickCommandItem {
            id: "custom".into(),
            name: Some("Custom".into()),
            command: "echo custom".into(),
            description: None,
            enabled: true,
            extra: BTreeMap::new(),
        }];
        store.apply_local(profile).unwrap();
        let reset = store.reset_local_to_defaults();
        assert_eq!(reset, QuickCommandsProfile::with_default_commands());
        assert_eq!(
            store.quick_commands(),
            QuickCommandsStore::default_quick_commands()
        );
    }

    #[test]
    fn disabled_master_switch_roundtrips_and_preserves_groups() {
        let profile = QuickCommandsProfile::parse(
            r#"schema_version: 1
id: quick-commands
kind: quick-commands
enabled: false
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: d
        command: echo d
  - id: ops
    name: Ops
    commands:
      - id: o
        command: echo o
"#,
        )
        .unwrap();
        assert!(!profile.enabled);
        assert_eq!(profile.groups.len(), 2);
        let yaml = profile.to_yaml().unwrap();
        assert!(yaml.contains("enabled: false"), "{yaml}");
        let reloaded = QuickCommandsProfile::parse(&yaml).unwrap();
        assert_eq!(reloaded, profile);
    }

    #[test]
    fn groups_resolve_by_session_group_and_default_fallback() {
        let profile = QuickCommandsProfile::parse(
            r#"schema_version: 1
id: quick-commands
kind: quick-commands
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: d
        command: echo d
  - id: prod
    name: 生产
    sessions: [prod-ssh, prod-db]
    commands:
      - id: p
        command: echo p
  - id: web
    name: Web
    groups: [webfront]
    commands:
      - id: w
        command: echo w
  - id: net
    name: 网络
    sessions: [prod-db]
    commands:
      - id: n
        command: echo n
"#,
        )
        .unwrap();
        assert_eq!(profile.resolve_commands("windows-pwsh")[0].id, "d");
        assert_eq!(profile.resolve_commands("prod-ssh")[0].id, "p");
        assert_eq!(profile.resolve_commands("prod-db")[0].id, "p");
        assert_eq!(profile.resolve_group_for("prod-web", Some("webfront")).unwrap().id, "web");
        // Explicit session binding wins over a profile-group binding.
        assert_eq!(profile.resolve_group_for("prod-db", Some("webfront")).unwrap().id, "prod");
        assert_eq!(profile.resolve_group_for("plain", Some("webfront")).unwrap().id, "web");
        assert_eq!(profile.resolve_group_for("plain", None).unwrap().id, "default");
        let yaml = profile.to_yaml().unwrap();
        assert_eq!(QuickCommandsProfile::parse(&yaml).unwrap(), profile);
    }

    #[test]
    fn sleeping_commands_persist_and_are_filtered_from_resolved_commands() {
        let profile = QuickCommandsProfile::parse(
            r#"schema_version: 1
id: quick-commands
kind: quick-commands
default_group: default
groups:
  - id: default
    name: 默认
    commands:
      - id: clear
        command: clear
      - id: sleepy
        command: echo sleepy
        enabled: false
  - id: ops
    name: 运维
    sessions: [prod-ssh]
    commands:
      - id: all-sleep
        command: echo off
        enabled: false
"#,
        )
        .unwrap();
        let default_group = profile.groups.iter().find(|g| g.id == "default").unwrap();
        assert!(default_group.commands.iter().find(|c| c.id == "clear").unwrap().enabled);
        assert!(!default_group.commands.iter().find(|c| c.id == "sleepy").unwrap().enabled);
        assert_eq!(
            profile
                .default_commands()
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            vec!["clear"]
        );
        assert!(profile.resolve_commands("prod-ssh").is_empty());
        assert_eq!(
            profile.resolve_group_for("prod-ssh", None).map(|g| g.id.as_str()),
            Some("ops")
        );
        let yaml = profile.to_yaml().unwrap();
        assert!(yaml.contains("enabled: false"), "{yaml}");
        assert_eq!(QuickCommandsProfile::parse(&yaml).unwrap(), profile);
    }

    #[test]
    fn sanitize_rejects_duplicate_group_ids_and_invalid_commands() {
        let dup = QuickCommandsProfile {
            enabled: true,
            default_group: "default".into(),
            groups: vec![QuickCommandGroup::default(), QuickCommandGroup::default()],
        };
        assert!(dup.sanitize().is_err());
        let bad = QuickCommandsProfile {
            enabled: true,
            default_group: "default".into(),
            groups: vec![QuickCommandGroup {
                commands: vec![QuickCommandItem {
                    id: "x".into(),
                    name: None,
                    command: "   ".into(),
                    description: None,
                    enabled: true,
                    extra: BTreeMap::new(),
                }],
                ..Default::default()
            }],
        };
        assert!(bad.sanitize().is_err());
        let sanitized = sanitize_quick_commands(&[QuickCommandItem {
            id: "x".into(),
            name: Some("X".into()),
            command: "echo x".into(),
            description: Some("desc".into()),
            enabled: false,
            extra: BTreeMap::new(),
        }])
        .unwrap();
        assert!(!sanitized[0].enabled);
        assert_eq!(sanitized[0].description.as_deref(), Some("desc"));
    }

    #[test]
    fn command_trigger_edit_roundtrip_in_extra() {
        let mut extra = BTreeMap::new();
        CommandTriggerEdit {
            pattern: "panic:".into(),
            regex: true,
            raw: false,
        }
        .apply_to_extra(&mut extra);
        let read = CommandTriggerEdit::from_extra(&extra);
        assert_eq!(read.pattern, "panic:");
        assert!(read.regex);
        assert!(!read.raw);

        CommandTriggerEdit {
            pattern: "Hit any key to stop autoboot".into(),
            regex: false,
            raw: true,
        }
        .apply_to_extra(&mut extra);
        let read = CommandTriggerEdit::from_extra(&extra);
        assert_eq!(read.pattern, "Hit any key to stop autoboot");
        assert!(!read.regex);
        assert!(read.raw);

        CommandTriggerEdit::default().apply_to_extra(&mut extra);
        assert!(!extra.contains_key("triggers"));
        assert!(!extra.contains_key("raw"));
    }
}
