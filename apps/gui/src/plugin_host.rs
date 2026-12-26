//! GUI-target builtin plugin host (multi-target plugin system, docs/15).
//!
//! The GUI does not load dynamic libraries or third-party UI code: builtin
//! GUI-target plugins are statically compiled in and registered in
//! [`GuiPluginRegistry`]. Their declarative contributions (command bar,
//! status-bar segments) are pure data from the embedded manifests; actions are
//! routed in-process through [`GuiPlugin::handle_action`].
//!
//! - `command-bar`: owns the bottom dock data (placeholder, quick commands
//!   persisted in `<data-root>/plugins/com.dotterm.builtin.command-bar/
//!   quick_commands.json`, per-session visibility). Commands are still sent to
//!   Core by the GUI client (`source = gui`), never by a plugin process.
//! - `logging`: only declares the GUI status-bar segment; recording toggles
//!   execute in Core through `plugin.action` / `session.logging` with the GUI
//!   connection's fixed `source = gui`.
//!
//! Enablement is synced from Core `plugin.list` (`PluginStatus.enabled`, the
//! source of truth) and optimistically from `global.yaml` for immediate hot
//! reload. Builtin plugins stay enabled by default while Core is offline.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use dotterm_builtin_plugins::{
    manifest_for, COMMAND_BAR_ACTION_RUN_QUICK_COMMAND, COMMAND_BAR_ACTION_SAVE_QUICK_COMMANDS,
    COMMAND_BAR_ACTION_SUBMIT, COMMAND_BAR_ACTION_TOGGLE, COMMAND_BAR_DATA_FILE,
    COMMAND_BAR_PLUGIN_ID, LOGGING_PLUGIN_ID,
};
use dotterm_plugin::{
    GuiPlugin, GuiPluginRegistry, GuiStatusBarEntry, PluginActionOutcome, PluginActionRequest,
    PluginManifest, TargetError,
};
use dotterm_protocol::{
    PluginCommandBarContribution, PluginContributions, PluginQuickCommandItem,
    PluginRuntimeState, PluginStatus,
};

/// Session key used when a command-bar action has no session id.
const DEFAULT_VISIBLE_KEY: &str = "__default__";
const MAX_QUICK_COMMAND_ID_CHARS: usize = 128;
const MAX_QUICK_COMMAND_CHARS: usize = 4096;

fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Builtin command-bar GUI plugin: command input contract, quick-command data
/// (plugin private data directory) and per-session visibility state.
pub struct CommandBarPlugin {
    manifest: &'static PluginManifest,
    /// Test/embedding override for the private plugin data directory.
    data_dir_override: Option<PathBuf>,
    state: Mutex<CommandBarState>,
}

#[derive(Default)]
struct CommandBarState {
    visible: HashMap<String, bool>,
    /// `None` until loaded from `quick_commands.json` (or manifest defaults).
    quick_commands: Option<Vec<PluginQuickCommandItem>>,
}

impl CommandBarPlugin {
    pub fn new() -> Self {
        let manifest = manifest_for(COMMAND_BAR_PLUGIN_ID)
            .expect("embedded command-bar builtin manifest");
        Self {
            manifest,
            data_dir_override: None,
            state: Mutex::new(CommandBarState::default()),
        }
    }

    /// Construct with an explicit private data directory (isolated tests).
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        let mut plugin = Self::new();
        plugin.data_dir_override = Some(data_dir.into());
        plugin
    }

    fn contribution(&self) -> Option<PluginCommandBarContribution> {
        self.manifest.wire_contributions().command_bar
    }

    fn data_file_name(&self) -> String {
        self.contribution()
            .and_then(|cb| cb.data_file)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| COMMAND_BAR_DATA_FILE.to_string())
    }

    fn data_file_path(&self) -> Result<PathBuf, TargetError> {
        Ok(self.data_dir()?.join(self.data_file_name()))
    }

    fn default_quick_commands(&self) -> Vec<PluginQuickCommandItem> {
        self.contribution()
            .map(|cb| cb.quick_commands)
            .unwrap_or_default()
    }

    fn load_quick_commands_from_disk(&self) -> Option<Vec<PluginQuickCommandItem>> {
        let path = self.data_file_path().ok()?;
        let text = fs::read_to_string(path).ok()?;
        parse_quick_commands_json(&text).ok()
    }

    /// Current quick commands (`quick_commands.json` when present, otherwise
    /// the embedded manifest defaults). Loaded lazily; never touches disk
    /// until quick commands are actually needed.
    pub fn quick_commands(&self) -> Vec<PluginQuickCommandItem> {
        let mut state = lock_or_recover(&self.state);
        if state.quick_commands.is_none() {
            let loaded = self
                .load_quick_commands_from_disk()
                .unwrap_or_else(|| self.default_quick_commands());
            state.quick_commands = Some(loaded);
        }
        state.quick_commands.clone().unwrap_or_default()
    }

    /// Persist a quick-command list to the plugin data directory through the
    /// `save-quick-commands` action contract.
    pub fn persist_quick_commands(
        &self,
        commands: &[PluginQuickCommandItem],
    ) -> Result<(), TargetError> {
        let sanitized = sanitize_quick_commands(commands)?;
        let path = self.data_file_path()?;
        let json = serde_json::to_string_pretty(&sanitized)
            .map_err(|e| TargetError::new("io_error", format!("serialize quick commands: {e}")))?;
        fs::write(&path, json)
            .map_err(|e| TargetError::new("io_error", format!("write quick commands: {e}")))?;
        let mut state = lock_or_recover(&self.state);
        state.quick_commands = Some(sanitized);
        Ok(())
    }

    /// Current visibility recorded for `session_id` (default hidden).
    pub fn visible_for(&self, session_id: &str) -> bool {
        lock_or_recover(&self.state)
            .visible
            .get(session_id_key(session_id))
            .copied()
            .unwrap_or(false)
    }

    /// Overwrite visibility for `session_id` (used when syncing UI state).
    pub fn set_visible(&self, session_id: &str, visible: bool) {
        lock_or_recover(&self.state)
            .visible
            .insert(session_id_key(session_id).to_string(), visible);
    }
}

impl Default for CommandBarPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GuiPlugin for CommandBarPlugin {
    fn manifest(&self) -> &PluginManifest {
        self.manifest
    }

    fn handle_action(
        &self,
        action_id: &str,
        request: &PluginActionRequest,
    ) -> Result<PluginActionOutcome, TargetError> {
        match action_id {
            COMMAND_BAR_ACTION_SUBMIT => {
                let text = request.arg("text").unwrap_or("").to_string();
                if text.trim().is_empty() {
                    return Err(TargetError::invalid_argument(
                        "command-bar submit requires non-empty text",
                    ));
                }
                Ok(PluginActionOutcome::ok(Some(serde_json::json!({
                    "text": text,
                }))))
            }
            COMMAND_BAR_ACTION_RUN_QUICK_COMMAND => {
                let id = request
                    .arg("id")
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                let command = request
                    .arg("command")
                    .map(str::to_string)
                    .filter(|cmd| !cmd.trim().is_empty())
                    .or_else(|| {
                        id.and_then(|id| {
                            self.quick_commands()
                                .into_iter()
                                .find(|item| item.id == id)
                                .map(|item| item.command)
                        })
                    })
                    .ok_or_else(|| {
                        TargetError::new(
                            "not_found",
                            format!(
                                "quick command '{}' not found",
                                id.unwrap_or("<missing>")
                            ),
                        )
                    })?;
                Ok(PluginActionOutcome::ok(Some(serde_json::json!({
                    "id": id,
                    "command": command,
                }))))
            }
            COMMAND_BAR_ACTION_TOGGLE => {
                let key = session_id_key(request.session_id.as_deref().unwrap_or("")).to_string();
                let next = {
                    let mut state = lock_or_recover(&self.state);
                    let current = state.visible.get(&key).copied().unwrap_or(false);
                    let next = !current;
                    state.visible.insert(key, next);
                    next
                };
                Ok(PluginActionOutcome::ok(Some(serde_json::json!({
                    "visible": next,
                }))))
            }
            COMMAND_BAR_ACTION_SAVE_QUICK_COMMANDS => {
                let commands = extract_quick_commands(request)?;
                self.persist_quick_commands(&commands)?;
                Ok(PluginActionOutcome::ok(Some(serde_json::json!({
                    "saved": true,
                }))))
            }
            other => Err(TargetError::action_unknown(&self.manifest.id, other)),
        }
    }

    fn data_dir(&self) -> Result<PathBuf, TargetError> {
        if let Some(dir) = &self.data_dir_override {
            fs::create_dir_all(dir).map_err(|e| {
                TargetError::new("io_error", format!("failed to create plugin data dir: {e}"))
            })?;
            return Ok(dir.clone());
        }
        dotterm_plugin::ensure_plugin_data_dir(self.manifest.id.as_str())
    }
}

/// Builtin logging GUI plugin declaration. Its status-bar segment comes from
/// the embedded manifest; recording actions are executed by Core so the GUI
/// never writes log files directly.
pub struct LoggingGuiPlugin {
    manifest: &'static PluginManifest,
}

impl LoggingGuiPlugin {
    pub fn new() -> Self {
        Self {
            manifest: manifest_for(LOGGING_PLUGIN_ID)
                .expect("embedded logging builtin manifest"),
        }
    }
}

impl Default for LoggingGuiPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GuiPlugin for LoggingGuiPlugin {
    fn manifest(&self) -> &PluginManifest {
        self.manifest
    }

    fn handle_action(
        &self,
        action_id: &str,
        _request: &PluginActionRequest,
    ) -> Result<PluginActionOutcome, TargetError> {
        Err(TargetError::new(
            "plugin_target_unavailable",
            format!(
                "logging action '{action_id}' is executed by Core via plugin.action/session.logging"
            ),
        ))
    }
}

/// GUI-side host for builtin GUI-target plugins and their registry.
pub struct GuiPluginHost {
    registry: GuiPluginRegistry,
    command_bar: Arc<CommandBarPlugin>,
}

impl GuiPluginHost {
    pub fn new() -> Self {
        Self::with_command_bar(Arc::new(CommandBarPlugin::new()))
    }

    /// Construct with a specific command-bar plugin instance (tests can supply
    /// an isolated data directory).
    pub fn with_command_bar(command_bar: Arc<CommandBarPlugin>) -> Self {
        let mut registry = GuiPluginRegistry::new();
        registry
            .register(Arc::new(LoggingGuiPlugin::new()))
            .expect("register builtin logging GUI declaration");
        registry
            .register(command_bar.clone())
            .expect("register builtin command-bar GUI plugin");
        Self {
            registry,
            command_bar,
        }
    }

    pub fn registry(&self) -> &GuiPluginRegistry {
        &self.registry
    }

    pub fn command_bar_plugin(&self) -> &Arc<CommandBarPlugin> {
        &self.command_bar
    }

    pub fn command_bar_enabled(&self) -> bool {
        self.registry.is_enabled(COMMAND_BAR_PLUGIN_ID)
    }

    pub fn logging_enabled(&self) -> bool {
        self.registry.is_enabled(LOGGING_PLUGIN_ID)
    }

    pub fn status_bar(&self) -> Vec<GuiStatusBarEntry> {
        self.registry.status_bar()
    }

    pub fn command_bar_contribution(&self) -> Option<(String, PluginCommandBarContribution)> {
        self.registry.command_bar()
    }

    pub fn command_bar_placeholder(&self) -> Option<String> {
        self.command_bar_contribution()
            .and_then(|(_, cb)| cb.placeholder)
            .filter(|text| !text.trim().is_empty())
    }

    pub fn command_bar_show_input(&self) -> Option<bool> {
        self.command_bar_contribution().map(|(_, cb)| cb.show_input)
    }

    /// Quick commands owned by the command-bar plugin. Returns `None` when the
    /// plugin is disabled (the dock must be hidden instead).
    pub fn quick_commands(&self) -> Option<Vec<PluginQuickCommandItem>> {
        if self.registry.command_bar().is_none() {
            return None;
        }
        Some(self.command_bar.quick_commands())
    }

    /// Persist quick commands through the `save-quick-commands` plugin action
    /// (enforces enablement/declaration and writes the plugin data file).
    pub fn save_quick_commands(
        &self,
        commands: &[PluginQuickCommandItem],
    ) -> Result<(), TargetError> {
        let payload = serde_json::json!({ "quick_commands": commands });
        let request = PluginActionRequest {
            session_id: None,
            args: BTreeMap::new(),
            payload: Some(payload),
        };
        self.registry
            .dispatch_action(
                COMMAND_BAR_PLUGIN_ID,
                COMMAND_BAR_ACTION_SAVE_QUICK_COMMANDS,
                &request,
            )
            .map(|_| ())
    }

    /// Route an in-process command-bar action (enforces enabled/declared).
    pub fn dispatch_command_bar(
        &self,
        action_id: &str,
        request: &PluginActionRequest,
    ) -> Result<PluginActionOutcome, TargetError> {
        self.registry
            .dispatch_action(COMMAND_BAR_PLUGIN_ID, action_id, request)
    }

    /// Toggle the per-session command-bar visibility through the plugin
    /// `toggle` action; returns the resulting visibility.
    pub fn toggle_command_bar(
        &self,
        session_id: &str,
    ) -> Result<bool, TargetError> {
        let request = PluginActionRequest {
            session_id: Some(session_id.to_string()),
            ..Default::default()
        };
        let outcome = self
            .registry
            .dispatch_action(COMMAND_BAR_PLUGIN_ID, COMMAND_BAR_ACTION_TOGGLE, &request)?;
        Ok(outcome
            .data
            .as_ref()
            .and_then(|data| data.get("visible"))
            .and_then(|value| value.as_bool())
            .unwrap_or_else(|| self.command_bar.visible_for(session_id)))
    }

    pub fn set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        self.registry.set_enabled(plugin_id, enabled);
    }

    /// Sync builtin enablement from Core `plugin.list` (authoritative). An
    /// empty list (Core offline/old Core) keeps the current/default state.
    pub fn sync_from_plugin_statuses(&mut self, statuses: &[PluginStatus]) {
        if statuses.is_empty() {
            return;
        }
        for id in [LOGGING_PLUGIN_ID, COMMAND_BAR_PLUGIN_ID] {
            if let Some(status) = statuses.iter().find(|plugin| plugin.id == id) {
                self.registry.set_enabled(id, status.enabled);
            }
        }
    }

    /// Apply `plugins.entries.<id>.enabled` from `global.yaml` immediately
    /// (hot reload / optimistic UI); Core `plugin.list` remains authoritative.
    /// Invalid YAML leaves the current state untouched.
    pub fn sync_from_global_yaml(&mut self, content: &str) {
        let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(content) else {
            return;
        };
        if !value.is_mapping() {
            return;
        }
        for id in [LOGGING_PLUGIN_ID, COMMAND_BAR_PLUGIN_ID] {
            let enabled = value
                .get("plugins")
                .and_then(|plugins| plugins.get("entries"))
                .and_then(|entries| entries.get(id))
                .and_then(|entry| entry.get("enabled"))
                .and_then(|enabled| enabled.as_bool())
                .unwrap_or(true);
            self.registry.set_enabled(id, enabled);
        }
    }

    /// Local status snapshots for registered builtin GUI plugins (used as a
    /// fallback/merge source when Core has not answered `plugin.list` yet).
    pub fn local_plugin_statuses(&self) -> Vec<PluginStatus> {
        let mut out = Vec::new();
        for id in self.registry.plugin_ids() {
            let Some(plugin) = self.registry.plugin(&id) else {
                continue;
            };
            let manifest = plugin.manifest();
            let enabled = self.registry.is_enabled(&id);
            let contributions = if enabled {
                manifest.wire_contributions()
            } else {
                PluginContributions::default()
            };
            out.push(PluginStatus {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                version: manifest.version.clone(),
                description: manifest.description.clone(),
                manifest_digest: String::new(),
                kind: manifest.kind,
                targets: manifest.targets.clone(),
                enabled,
                valid: true,
                state: if enabled {
                    PluginRuntimeState::Running
                } else {
                    PluginRuntimeState::Disabled
                },
                declared_operations: manifest.permissions.operations.clone(),
                declared_events: manifest.permissions.events.clone(),
                granted_operations: manifest.permissions.operations.clone(),
                granted_events: manifest.permissions.events.clone(),
                effective_operations: manifest.permissions.operations.clone(),
                effective_events: manifest.permissions.events.clone(),
                diagnostics: Vec::new(),
                contributions,
                last_error: None,
                restart_count: 0,
                audit: Vec::new(),
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Rows for the Settings → Plugins page: Core `plugin.list` entries plus
    /// any registered builtin GUI plugins not yet reported by Core.
    pub fn plugin_page_rows(&self, core_plugins: &[PluginStatus]) -> Vec<PluginStatus> {
        let mut rows = core_plugins.to_vec();
        for local in self.local_plugin_statuses() {
            if !rows.iter().any(|row| row.id == local.id) {
                rows.push(local);
            }
        }
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        rows
    }
}

impl Default for GuiPluginHost {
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

fn parse_quick_commands_json(text: &str) -> Result<Vec<PluginQuickCommandItem>, TargetError> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| TargetError::invalid_argument(format!("invalid quick commands JSON: {e}")))?;
    let items_value = match &value {
        serde_json::Value::Array(_) => value,
        serde_json::Value::Object(map) => map
            .get("quick_commands")
            .or_else(|| map.get("commands"))
            .cloned()
            .ok_or_else(|| {
                TargetError::invalid_argument(
                    "quick commands JSON object requires 'quick_commands'",
                )
            })?,
        _ => {
            return Err(TargetError::invalid_argument(
                "quick commands JSON must be an array or object",
            ))
        }
    };
    let items: Vec<PluginQuickCommandItem> = serde_json::from_value(items_value)
        .map_err(|e| TargetError::invalid_argument(format!("invalid quick commands: {e}")))?;
    sanitize_quick_commands(&items)
}

fn sanitize_quick_commands(
    items: &[PluginQuickCommandItem],
) -> Result<Vec<PluginQuickCommandItem>, TargetError> {
    let mut out = Vec::with_capacity(items.len());
    let mut seen = HashSet::new();
    for item in items {
        let id = item.id.trim().to_string();
        if id.is_empty() || id.chars().count() > MAX_QUICK_COMMAND_ID_CHARS {
            return Err(TargetError::invalid_argument(
                "quick command id must be 1..=128 characters",
            ));
        }
        if !seen.insert(id.clone()) {
            return Err(TargetError::invalid_argument(format!(
                "duplicate quick command id '{id}'"
            )));
        }
        let command = item.command.trim_end().to_string();
        if command.trim().is_empty() || command.chars().count() > MAX_QUICK_COMMAND_CHARS {
            return Err(TargetError::invalid_argument(format!(
                "quick command '{id}' requires a non-empty command"
            )));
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

fn extract_quick_commands(
    request: &PluginActionRequest,
) -> Result<Vec<PluginQuickCommandItem>, TargetError> {
    if let Some(payload) = &request.payload {
        let items_value = match payload {
            serde_json::Value::Array(_) => payload.clone(),
            serde_json::Value::Object(map) => map
                .get("quick_commands")
                .or_else(|| map.get("commands"))
                .cloned()
                .ok_or_else(|| {
                    TargetError::invalid_argument(
                        "save-quick-commands payload requires 'quick_commands'",
                    )
                })?,
            _ => {
                return Err(TargetError::invalid_argument(
                    "save-quick-commands payload must be an array or object",
                ))
            }
        };
        let items: Vec<PluginQuickCommandItem> = serde_json::from_value(items_value)
            .map_err(|e| TargetError::invalid_argument(format!("invalid quick commands: {e}")))?;
        return sanitize_quick_commands(&items);
    }
    if let Some(raw) = request
        .arg("quick_commands")
        .or_else(|| request.arg("commands"))
    {
        let items = parse_quick_commands_json(raw)?;
        return Ok(items);
    }
    Err(TargetError::invalid_argument(
        "save-quick-commands requires quick_commands payload",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_protocol::{
        PluginKind, PluginTarget, STATUS_BAR_KIND_TOGGLE, STATUS_BAR_SLOT_RIGHT,
    };

    fn test_host() -> (GuiPluginHost, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin = Arc::new(CommandBarPlugin::with_data_dir(dir.path().join("command-bar")));
        (GuiPluginHost::with_command_bar(plugin), dir)
    }

    #[test]
    fn builtin_gui_plugins_register_contributions_in_status_bar_order() {
        let host = GuiPluginHost::new();
        assert!(host.command_bar_enabled());
        assert!(host.logging_enabled());

        let (plugin_id, cb) = host.command_bar_contribution().expect("command bar contribution");
        assert_eq!(plugin_id, COMMAND_BAR_PLUGIN_ID);
        assert_eq!(cb.id, "command-bar");
        assert!(cb.show_input);
        assert_eq!(cb.data_file.as_deref(), Some(COMMAND_BAR_DATA_FILE));
        assert_eq!(cb.quick_commands.len(), 2);
        assert_eq!(cb.quick_commands[0].id, "clear");
        assert!(host.command_bar_placeholder().is_some());

        let entries = host.status_bar();
        let ids: Vec<&str> = entries.iter().map(|e| e.item.id.as_str()).collect();
        assert_eq!(ids, vec!["command-bar-toggle", "logging-recording"]);
        for entry in &entries {
            assert_eq!(entry.item.slot, STATUS_BAR_SLOT_RIGHT);
            assert_eq!(entry.item.kind.as_deref(), Some(STATUS_BAR_KIND_TOGGLE));
        }
        assert_eq!(entries[0].plugin_id, COMMAND_BAR_PLUGIN_ID);
        assert_eq!(entries[0].item.order, 30);
        assert_eq!(entries[0].item.action.as_deref(), Some(COMMAND_BAR_ACTION_TOGGLE));
        assert_eq!(entries[0].item.toggle.as_deref(), Some("visible"));
        assert_eq!(entries[1].plugin_id, LOGGING_PLUGIN_ID);
        assert_eq!(entries[1].item.order, 40);
        assert_eq!(entries[1].item.action.as_deref(), Some("toggle-recording"));
        assert_eq!(entries[1].item.toggle.as_deref(), Some("recording"));
    }

    #[test]
    fn command_bar_actions_submit_run_toggle_and_persist_quick_commands() {
        let (host, _dir) = test_host();

        let mut args = BTreeMap::new();
        args.insert("text".into(), "echo hi".into());
        let submitted = host
            .dispatch_command_bar(
                COMMAND_BAR_ACTION_SUBMIT,
                &PluginActionRequest {
                    session_id: Some("s-1".into()),
                    args,
                    payload: None,
                },
            )
            .unwrap();
        assert_eq!(submitted.data, Some(serde_json::json!({"text": "echo hi"})));

        let mut args = BTreeMap::new();
        args.insert("id".into(), "clear".into());
        let quick = host
            .dispatch_command_bar(
                COMMAND_BAR_ACTION_RUN_QUICK_COMMAND,
                &PluginActionRequest {
                    session_id: Some("s-1".into()),
                    args,
                    payload: None,
                },
            )
            .unwrap();
        assert_eq!(quick.data.unwrap()["command"], "clear");

        // Explicit command arg still works when the id is unknown.
        let mut args = BTreeMap::new();
        args.insert("id".into(), "custom".into());
        args.insert("command".into(), "echo custom".into());
        let quick = host
            .dispatch_command_bar(
                COMMAND_BAR_ACTION_RUN_QUICK_COMMAND,
                &PluginActionRequest {
                    session_id: None,
                    args,
                    payload: None,
                },
            )
            .unwrap();
        assert_eq!(quick.data.unwrap()["command"], "echo custom");

        // Per-session visibility toggles are independent.
        assert!(host.toggle_command_bar("s-1").unwrap());
        assert!(host.toggle_command_bar("s-2").unwrap());
        assert!(!host.toggle_command_bar("s-2").unwrap());
        assert!(host.command_bar_plugin().visible_for("s-1"));
        assert!(!host.command_bar_plugin().visible_for("s-2"));

        // Save quick commands writes quick_commands.json and reloads on next use.
        let saved = host
            .dispatch_command_bar(
                COMMAND_BAR_ACTION_SAVE_QUICK_COMMANDS,
                &PluginActionRequest {
                    session_id: None,
                    args: BTreeMap::new(),
                    payload: Some(serde_json::json!({
                        "quick_commands": [
                            { "id": "ipcheck", "name": "IP", "command": "ipconfig" }
                        ]
                    })),
                },
            )
            .unwrap();
        assert_eq!(saved.data, Some(serde_json::json!({"saved": true})));
        let path = host
            .command_bar_plugin()
            .data_dir()
            .unwrap()
            .join(COMMAND_BAR_DATA_FILE);
        assert!(path.exists(), "quick_commands.json should be written");
        assert_eq!(host.quick_commands().unwrap()[0].id, "ipcheck");

        // Fresh plugin instance reading the same data directory sees user data.
        let reloaded = CommandBarPlugin::with_data_dir(path.parent().unwrap());
        assert_eq!(reloaded.quick_commands()[0].command, "ipconfig");
    }

    #[test]
    fn disablement_hides_contributions_and_rejects_actions() {
        let (mut host, _dir) = test_host();
        host.set_enabled(COMMAND_BAR_PLUGIN_ID, false);
        assert!(!host.command_bar_enabled());
        assert!(host.command_bar_contribution().is_none());
        assert!(host.quick_commands().is_none());
        let ids: Vec<String> = host
            .status_bar()
            .into_iter()
            .map(|e| e.item.id)
            .collect();
        assert_eq!(ids, vec!["logging-recording"]);
        let err = host
            .dispatch_command_bar(COMMAND_BAR_ACTION_TOGGLE, &PluginActionRequest::default())
            .unwrap_err();
        assert_eq!(err.code, "plugin_disabled");
        let err = host.save_quick_commands(&[]).unwrap_err();
        assert_eq!(err.code, "plugin_disabled");

        host.set_enabled(COMMAND_BAR_PLUGIN_ID, true);
        host.set_enabled(LOGGING_PLUGIN_ID, false);
        let ids: Vec<String> = host
            .status_bar()
            .into_iter()
            .map(|e| e.item.id)
            .collect();
        assert_eq!(ids, vec!["command-bar-toggle"]);
        assert!(host.logging_enabled() == false);
    }

    #[test]
    fn enablement_sync_prefers_core_statuses_and_falls_back_to_yaml() {
        let mut host = GuiPluginHost::new();
        // Empty Core list (offline) keeps defaults enabled.
        host.sync_from_plugin_statuses(&[]);
        assert!(host.command_bar_enabled());
        assert!(host.logging_enabled());

        let mut status = host.local_plugin_statuses();
        assert_eq!(status.len(), 2);
        for row in &mut status {
            if row.id == LOGGING_PLUGIN_ID {
                row.enabled = false;
                row.state = PluginRuntimeState::Disabled;
            }
        }
        host.sync_from_plugin_statuses(&status);
        assert!(!host.logging_enabled());
        assert!(host.command_bar_enabled());

        // Global YAML hot-sync toggles without Core round trip; comments and
        // unrelated sections are ignored.
        let yaml = "schema_version: 1\nid: global\nplugins:\n  entries:\n    com.dotterm.builtin.logging:\n      enabled: false\n    com.dotterm.builtin.command-bar:\n      enabled: false\n";
        host.sync_from_global_yaml(yaml);
        assert!(!host.command_bar_enabled());
        assert!(!host.logging_enabled());
        // Invalid YAML leaves state as-is.
        host.sync_from_global_yaml("plugins: [unclosed");
        assert!(!host.command_bar_enabled());
        host.sync_from_global_yaml("schema_version: 1\nid: global\n");
        assert!(host.command_bar_enabled());
        assert!(host.logging_enabled());
    }

    #[test]
    fn plugin_page_rows_merge_core_and_local_builtins() {
        let host = GuiPluginHost::new();
        let rows = host.plugin_page_rows(&[]);
        let ids: Vec<&str> = rows.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["com.dotterm.builtin.command-bar", "com.dotterm.builtin.logging"]);
        assert!(rows.iter().all(|p| p.kind == PluginKind::Builtin));
        assert!(rows.iter().any(|p| p.targets.contains(&PluginTarget::Gui)));

        let external = PluginStatus {
            id: "com.example.ext".into(),
            name: "Ext".into(),
            version: "1.0.0".into(),
            description: None,
            manifest_digest: String::new(),
            kind: PluginKind::External,
            targets: vec![PluginTarget::Core],
            enabled: false,
            valid: true,
            state: PluginRuntimeState::Stopped,
            declared_operations: Vec::new(),
            declared_events: Vec::new(),
            granted_operations: Vec::new(),
            granted_events: Vec::new(),
            effective_operations: Vec::new(),
            effective_events: Vec::new(),
            diagnostics: Vec::new(),
            contributions: PluginContributions::default(),
            last_error: None,
            restart_count: 0,
            audit: Vec::new(),
        };
        let rows = host.plugin_page_rows(&[external.clone()]);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().any(|p| p.id == "com.example.ext"));
    }
}
