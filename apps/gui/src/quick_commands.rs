//! Native GUI command-bar state (docs/12, docs/10 §6.6).
//!
//! The bottom quick-command / input bar is a native GUI feature (no longer a
//! plugin). Its data lives in `<data-root>/state/quick_commands.json`. On first
//! load, if a legacy command-bar plugin data file exists at
//! `<data-root>/plugins/com.dotterm.builtin.command-bar/quick_commands.json`,
//! it is read-only migrated (copied to the new path without deleting the old
//! file) so users never lose their quick commands.
//!
//! Per-session dock visibility is kept in memory; command submission always
//! goes through the GUI Core client (`session.input`, `source=gui`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dotterm_protocol::PluginQuickCommandItem;

pub const QUICK_COMMANDS_FILE: &str = "quick_commands.json";
pub const LEGACY_COMMAND_BAR_PLUGIN_ID: &str = "com.dotterm.builtin.command-bar";
pub const DEFAULT_PLACEHOLDER: &str = "输入命令，回车发送，Shift+Enter 换行";
pub const MAX_QUICK_COMMAND_ID_CHARS: usize = 128;
pub const MAX_QUICK_COMMAND_CHARS: usize = 4096;
const DEFAULT_VISIBLE_KEY: &str = "__default__";

fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Default)]
struct QuickCommandsState {
    visible: HashMap<String, bool>,
    quick_commands: Option<Vec<PluginQuickCommandItem>>,
}

/// Native command-bar data store (quick commands + per-session visibility).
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
        let dir = self.data_dir_override.clone().unwrap_or_else(dotterm_paths::state_dir);
        Some(dir.join(QUICK_COMMANDS_FILE))
    }

    fn legacy_data_file_path(&self) -> Option<PathBuf> {
        if self.data_dir_override.is_some() {
            return None;
        }
        dotterm_paths::plugins_dir()
            .join(LEGACY_COMMAND_BAR_PLUGIN_ID)
            .join(QUICK_COMMANDS_FILE)
            .into()
    }

    pub fn default_quick_commands() -> Vec<PluginQuickCommandItem> {
        vec![
            PluginQuickCommandItem {
                id: "clear".into(),
                name: Some("清屏".into()),
                command: "clear".into(),
                description: None,
            },
            PluginQuickCommandItem {
                id: "help".into(),
                name: Some("帮助".into()),
                command: "help".into(),
                description: None,
            },
        ]
    }

    /// Load quick commands from the native state path; on first load migrate a
    /// legacy plugin data file read-only if present. Falls back to defaults.
    fn load_from_disk(&self) -> Option<Vec<PluginQuickCommandItem>> {
        let path = self.data_file_path()?;
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(items) = parse_quick_commands_json(&text) {
                return Some(items);
            }
        }
        if let Some(legacy) = self.legacy_data_file_path() {
            if let Ok(text) = fs::read_to_string(&legacy) {
                if let Ok(items) = parse_quick_commands_json(&text) {
                    if let Some(parent) = path.parent() {
                        if fs::create_dir_all(parent).is_ok() {
                            let _ = fs::write(&path, &text);
                        }
                    }
                    return Some(items);
                }
            }
        }
        None
    }

    pub fn quick_commands(&self) -> Vec<PluginQuickCommandItem> {
        let mut state = lock_or_recover(&self.state);
        if state.quick_commands.is_none() {
            state.quick_commands = Some(
                self.load_from_disk()
                    .unwrap_or_else(Self::default_quick_commands),
            );
        }
        state.quick_commands.clone().unwrap_or_default()
    }

    pub fn save_quick_commands(
        &self,
        commands: &[PluginQuickCommandItem],
    ) -> Result<(), String> {
        let sanitized = sanitize_quick_commands(commands)?;
        let path = self
            .data_file_path()
            .ok_or_else(|| "cannot resolve state directory".to_string())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create state directory: {e}"))?;
        }
        let json = serde_json::to_string_pretty(&sanitized)
            .map_err(|e| format!("serialize quick commands: {e}"))?;
        fs::write(&path, json).map_err(|e| format!("write quick commands: {e}"))?;
        let mut state = lock_or_recover(&self.state);
        state.quick_commands = Some(sanitized);
        Ok(())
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

pub fn parse_quick_commands_json(text: &str) -> Result<Vec<PluginQuickCommandItem>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("invalid quick commands JSON: {e}"))?;
    let items_value = match &value {
        serde_json::Value::Array(_) => value,
        serde_json::Value::Object(map) => map
            .get("quick_commands")
            .or_else(|| map.get("commands"))
            .cloned()
            .ok_or_else(|| "quick commands JSON object requires 'quick_commands'".to_string())?,
        _ => {
            return Err("quick commands JSON must be an array or object".to_string());
        }
    };
    let items: Vec<PluginQuickCommandItem> = serde_json::from_value(items_value)
        .map_err(|e| format!("invalid quick commands: {e}"))?;
    sanitize_quick_commands(&items)
}

pub fn sanitize_quick_commands(
    items: &[PluginQuickCommandItem],
) -> Result<Vec<PluginQuickCommandItem>, String> {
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
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        out.push(PluginQuickCommandItem {
            id,
            name,
            command,
            description: item.description.clone(),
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
        }];
        store.save_quick_commands(&items).unwrap();
        let reloaded = QuickCommandsStore::with_data_dir(dir.path());
        assert_eq!(reloaded.quick_commands(), items);
        assert!(dir.path().join(QUICK_COMMANDS_FILE).is_file());
    }

    #[test]
    fn parse_accepts_array_and_object_and_rejects_invalid() {
        let items = parse_quick_commands_json(
            r#"{"quick_commands":[{"id":"a","command":"echo a"}]}"#,
        )
        .unwrap();
        assert_eq!(items[0].id, "a");
        assert!(parse_quick_commands_json(r#"[{"id":"a","command":""}]"#).is_err());
        assert!(parse_quick_commands_json(r#"[{"id":"a","command":"x"},{"id":"a","command":"y"}]"#).is_err());
    }
}
