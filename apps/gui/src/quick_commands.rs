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
//! Per-profile command-bar preferences (expanded state, one-shot input state
//! and input height) live in the Profile `ui` section and are persisted through
//! the same Core `profile.save` queue; command submission always goes through
//! the GUI Core client (`session.input`, `source=gui`).

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, RwLock};

use rabby_profile::model::{QuickCommandNewline, QuickCommandsUiConfig};
use serde::{Deserialize, Serialize};

/// Singleton Profile id/kind holding all quick-command settings.
pub const QUICK_COMMANDS_PROFILE_ID: &str = "quick-commands";
pub const QUICK_COMMANDS_PROFILE_KIND: &str = "quick-commands";
pub const QUICK_COMMANDS_SCHEMA_VERSION: u32 = 1;
pub const MAX_QUICK_COMMAND_ID_CHARS: usize = 128;
pub const MAX_QUICK_COMMAND_CHARS: usize = 8192;
pub const DEFAULT_GROUP_ID: &str = "default";
pub const MAX_GROUP_ID_CHARS: usize = 128;
pub const MAX_GROUP_NAME_CHARS: usize = 128;
pub const MAX_GROUPS: usize = 64;
pub const MAX_COMMANDS_PER_GROUP: usize = 100;
/// One-shot input area height bounds (docs/12 §4). Default 140px, 96–480px.
pub const MIN_INPUT_HEIGHT: u32 = 96;
pub const DEFAULT_INPUT_HEIGHT: u32 = 140;
pub const MAX_INPUT_HEIGHT: u32 = 480;
const DEFAULT_PROFILE_KEY: &str = "__default__";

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
    /// Append the configured/detected newline when sending (default `true`).
    #[serde(default = "default_enabled", skip_serializing_if = "is_true_bool")]
    pub auto_newline: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_yaml::Value>,
}

fn is_true_bool(value: &bool) -> bool {
    *value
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
            name: crate::i18n::t("quick_commands.default_group"),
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
    /// (default `false`). When `false`, groups are preserved in the Profile but
    /// the dock and status-bar toggle are hidden.
    #[serde(default = "default_feature_enabled")]
    pub enabled: bool,
    /// Newline terminator mode used for auto-newline sends.
    #[serde(default, skip_serializing_if = "is_auto_newline")]
    pub newline: QuickCommandNewline,
    #[serde(default = "default_group_id")]
    pub default_group: String,
    /// Per-profile command-bar UI preferences.
    #[serde(default, skip_serializing_if = "ui_is_default")]
    pub ui: QuickCommandsUiConfig,
    #[serde(default)]
    pub groups: Vec<QuickCommandGroup>,
}

fn default_enabled() -> bool {
    true
}

fn default_feature_enabled() -> bool {
    false
}

fn default_group_id() -> String {
    DEFAULT_GROUP_ID.to_string()
}

fn is_auto_newline(mode: &QuickCommandNewline) -> bool {
    *mode == QuickCommandNewline::Auto
}

fn ui_is_default(ui: &QuickCommandsUiConfig) -> bool {
    ui == &QuickCommandsUiConfig::default()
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
    newline: Option<QuickCommandNewline>,
    #[serde(default)]
    default_group: Option<String>,
    #[serde(default)]
    ui: Option<QuickCommandsUiConfig>,
    groups: Vec<QuickCommandGroup>,
}

#[derive(Serialize)]
struct ProfileDoc<'a> {
    schema_version: u32,
    id: &'static str,
    kind: &'static str,
    name: String,
    enabled: bool,
    #[serde(skip_serializing_if = "is_auto_newline")]
    newline: &'a QuickCommandNewline,
    default_group: &'a str,
    #[serde(skip_serializing_if = "ui_is_default")]
    ui: &'a QuickCommandsUiConfig,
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
            enabled: false,
            newline: QuickCommandNewline::Auto,
            default_group: DEFAULT_GROUP_ID.to_string(),
            ui: QuickCommandsUiConfig::default(),
            groups: vec![QuickCommandGroup {
                id: DEFAULT_GROUP_ID.to_string(),
                name: crate::i18n::t("quick_commands.default_group"),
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
            enabled: doc.enabled.unwrap_or(false),
            newline: doc.newline.unwrap_or_default(),
            default_group: doc.default_group.unwrap_or_else(default_group_id),
            ui: doc.ui.unwrap_or_default(),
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
            newline: self.newline,
            default_group,
            ui: sanitize_ui(self.ui),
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
            name: crate::i18n::t("quick_commands.profile_name"),
            enabled: self.enabled,
            newline: &self.newline,
            default_group: &self.default_group,
            ui: &self.ui,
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

fn sanitize_ui(ui: QuickCommandsUiConfig) -> QuickCommandsUiConfig {
    fn clean_list(list: Vec<String>) -> Vec<String> {
        let mut out = Vec::with_capacity(list.len());
        for item in list {
            let id = item.trim();
            if !id.is_empty() && !out.iter().any(|existing| existing == id) {
                out.push(id.to_string());
            }
        }
        out
    }
    let mut input_heights = BTreeMap::new();
    for (profile_id, height) in ui.input_heights {
        let id = profile_id.trim();
        if !id.is_empty() {
            input_heights.insert(
                id.to_string(),
                height.clamp(MIN_INPUT_HEIGHT, MAX_INPUT_HEIGHT),
            );
        }
    }
    QuickCommandsUiConfig {
        expanded_profiles: clean_list(ui.expanded_profiles),
        send_input_expanded_profiles: clean_list(ui.send_input_expanded_profiles),
        input_heights,
    }
}

#[derive(Default)]
struct QuickCommandsState {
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

/// Native command-bar data store (parsed quick-commands Profile + per-profile
/// UI preferences). Persistence is performed by the GUI controller through
/// Core `profile.save` / `profile.create`.
#[derive(Clone)]
pub struct QuickCommandsStore {
    state: Arc<RwLock<QuickCommandsState>>,
}

impl QuickCommandsStore {
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(QuickCommandsState {
                profile: Arc::new(QuickCommandsProfile::default()),
                persisted: QuickCommandsProfile::default(),
                revision: None,
                loaded: false,
                edit_seq: 0,
            })),
        }
    }

    pub fn placeholder(&self) -> String {
        crate::i18n::t("quick_commands.placeholder")
    }

    pub fn default_quick_commands() -> Vec<QuickCommandItem> {
        vec![
            QuickCommandItem {
                id: "clear".into(),
                name: Some(crate::i18n::t("quick_commands.default_clear")),
                command: "clear".into(),
                description: None,
                enabled: true,
                auto_newline: true,
                extra: BTreeMap::new(),
            },
            QuickCommandItem {
                id: "help".into(),
                name: Some(crate::i18n::t("quick_commands.default_help")),
                command: "help".into(),
                description: None,
                enabled: true,
                auto_newline: true,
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

    /// Configured newline terminator mode (default `auto`).
    pub fn newline(&self) -> QuickCommandNewline {
        read_or_recover(&self.state).profile.newline
    }

    fn mutate_ui(&self, mutate: impl FnOnce(&mut QuickCommandsUiConfig)) {
        let mut state = write_or_recover(&self.state);
        let mut next = (*state.profile).clone();
        mutate(&mut next.ui);
        next.ui = sanitize_ui(std::mem::take(&mut next.ui));
        state.profile = Arc::new(next);
        state.edit_seq = state.edit_seq.saturating_add(1);
    }

    fn set_profile_in_list(&self, list: fn(&mut QuickCommandsUiConfig) -> &mut Vec<String>, profile_id: &str, visible: bool) {
        let key = profile_key(profile_id).to_string();
        self.mutate_ui(move |ui| {
            let list = list(ui);
            list.retain(|id| id != &key);
            if visible {
                list.push(key);
            }
        });
    }

    /// Whether the command bar is expanded for a terminal Profile.
    pub fn visible_for(&self, profile_id: &str) -> bool {
        let key = profile_key(profile_id);
        read_or_recover(&self.state)
            .profile
            .ui
            .expanded_profiles
            .iter()
            .any(|id| id == key)
    }

    pub fn set_visible(&self, profile_id: &str, visible: bool) {
        if self.visible_for(profile_id) == visible {
            return;
        }
        self.set_profile_in_list(|ui| &mut ui.expanded_profiles, profile_id, visible);
    }

    pub fn toggle_visible(&self, profile_id: &str) -> bool {
        let next = !self.visible_for(profile_id);
        self.set_visible(profile_id, next);
        next
    }

    /// Whether the one-shot "send command" input area is expanded.
    pub fn send_input_visible_for(&self, profile_id: &str) -> bool {
        let key = profile_key(profile_id);
        read_or_recover(&self.state)
            .profile
            .ui
            .send_input_expanded_profiles
            .iter()
            .any(|id| id == key)
    }

    pub fn set_send_input_visible(&self, profile_id: &str, visible: bool) {
        if self.send_input_visible_for(profile_id) == visible {
            return;
        }
        self.set_profile_in_list(
            |ui| &mut ui.send_input_expanded_profiles,
            profile_id,
            visible,
        );
    }

    pub fn toggle_send_input_visible(&self, profile_id: &str) -> bool {
        let next = !self.send_input_visible_for(profile_id);
        self.set_send_input_visible(profile_id, next);
        next
    }

    /// Remembered one-shot input height for a terminal Profile (default 140px).
    pub fn input_height_for(&self, profile_id: &str) -> u32 {
        self.input_height_for_or(profile_id, DEFAULT_INPUT_HEIGHT)
    }

    /// Remembered input height, falling back to the caller's default (e.g. the
    /// global `workspace.bottom_bar_height` preference) when the Profile has no
    /// per-profile height yet.
    pub fn input_height_for_or(&self, profile_id: &str, default_height: u32) -> u32 {
        let key = profile_key(profile_id);
        read_or_recover(&self.state)
            .profile
            .ui
            .input_heights
            .get(key)
            .copied()
            .unwrap_or(default_height)
            .clamp(MIN_INPUT_HEIGHT, MAX_INPUT_HEIGHT)
    }

    pub fn set_input_height(&self, profile_id: &str, height: u32) {
        let key = profile_key(profile_id).to_string();
        let height = height.clamp(MIN_INPUT_HEIGHT, MAX_INPUT_HEIGHT);
        if self.input_height_for(profile_id) == height
            && read_or_recover(&self.state)
                .profile
                .ui
                .input_heights
                .contains_key(&key)
        {
            return;
        }
        self.mutate_ui(move |ui| {
            ui.input_heights.insert(key, height);
        });
    }
}

impl Default for QuickCommandsStore {
    fn default() -> Self {
        Self::new()
    }
}

fn profile_key(profile_id: &str) -> &str {
    let trimmed = profile_id.trim();
    if trimmed.is_empty() {
        DEFAULT_PROFILE_KEY
    } else {
        trimmed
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
            auto_newline: item.auto_newline,
            extra: item.extra.clone(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
