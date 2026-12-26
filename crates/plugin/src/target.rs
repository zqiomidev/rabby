//! Multi-target plugin API (Core / GUI / CLI).
//!
//! Builtin plugins are statically compiled into a target binary and registered
//! in that target's in-process registry; no dynamic library loading and no
//! third-party code is ever loaded into Core/GUI/CLI. External plugins keep
//! running as isolated processes through [`crate::host`].
//!
//! * [`CorePlugin`] — registered by Core at startup; may contribute extension
//!   points through [`CoreExtensions`] (currently session-log sinks) and handle
//!   builtin actions through [`CorePluginContext`].
//! * [`GuiPlugin`] — UI-independent contract implemented by the GUI target
//!   (no GPUI/adapters dependency); contributions are pure data, actions are
//!   routed in-process to [`GuiPlugin::handle_action`].
//! * [`CliPlugin`] — registered by the CLI at startup; exposes subcommand
//!   handlers declared through `contributes.cli_commands`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use dotterm_logging::{ResolvedSessionLog, SessionLogTarget};
use dotterm_protocol::{
    PluginCommandBarContribution, PluginStatusBarItem, STATUS_BAR_SLOT_LEFT,
    STATUS_BAR_SLOT_RIGHT,
};

use crate::manifest::{parse_manifest, PluginManifest};

pub use dotterm_protocol::{
    PluginActionItem, PluginCliCommandItem, PluginKind, PluginQuickCommandItem, PluginTarget,
    PluginToolbarItem, STATUS_BAR_KIND_BUTTON, STATUS_BAR_KIND_STATUS, STATUS_BAR_KIND_TOGGLE,
};

// ---------------------------------------------------------------------------
// Errors / action payloads
// ---------------------------------------------------------------------------

/// Stable structured error returned by builtin target handlers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetError {
    pub code: String,
    pub message: String,
}

impl TargetError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new("invalid_argument", message)
    }

    pub fn plugin_disabled(plugin_id: &str) -> Self {
        Self::new(
            "plugin_disabled",
            format!(
                "plugin '{plugin_id}' is disabled (enable it in global.yaml plugins.entries)"
            ),
        )
    }

    pub fn action_unknown(plugin_id: &str, action_id: &str) -> Self {
        Self::new(
            "plugin_action_unknown",
            format!("plugin '{plugin_id}' does not declare action '{action_id}'"),
        )
    }
}

impl fmt::Display for TargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for TargetError {}

/// In-process action request routed to a builtin Core/GUI plugin handler.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginActionRequest {
    /// Target session (when the action operates on one).
    pub session_id: Option<String>,
    /// String arguments (same shape as external `plugin.action` args), e.g.
    /// `text`, `id`, `command`.
    pub args: BTreeMap<String, String>,
    /// Optional structured payload for GUI-local actions (never sent over IPC).
    pub payload: Option<serde_json::Value>,
}

impl PluginActionRequest {
    pub fn arg(&self, key: &str) -> Option<&str> {
        self.args.get(key).map(String::as_str)
    }
}

/// Structured result of a builtin plugin action.
///
/// `data` carries small client-consumed state, e.g. `{"recording": true}` for
/// the logging plugin or `{"visible": false}` for the command-bar plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginActionOutcome {
    pub ok: bool,
    pub message: Option<String>,
    pub data: Option<serde_json::Value>,
}

impl PluginActionOutcome {
    pub fn ok(data: Option<serde_json::Value>) -> Self {
        Self {
            ok: true,
            message: None,
            data,
        }
    }

    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(message.into()),
            data: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Builtin manifest specification
// ---------------------------------------------------------------------------

/// Parsed builtin plugin manifest embedded in a target binary.
#[derive(Debug, Clone)]
pub struct BuiltinPluginSpec {
    pub manifest: PluginManifest,
    /// Deterministic SHA-256 digest of the embedded `plugin.yaml` content.
    pub digest: String,
}

impl BuiltinPluginSpec {
    /// Parse an embedded builtin manifest (`kind: builtin`, targets required).
    pub fn parse(plugin_yaml: &str) -> Result<Self, String> {
        let report = parse_manifest(plugin_yaml);
        let Some(manifest) = report.manifest.clone() else {
            let message = report
                .diagnostics
                .iter()
                .find(|d| d.severity == "error")
                .map(|d| format!("{}: {}", d.code, d.message))
                .unwrap_or_else(|| "invalid builtin plugin manifest".to_string());
            return Err(message);
        };
        if manifest.kind != PluginKind::Builtin {
            return Err(format!(
                "builtin plugin manifest '{}' must declare kind: builtin",
                manifest.id
            ));
        }
        if manifest.targets.is_empty() {
            return Err(format!(
                "builtin plugin manifest '{}' must declare at least one target",
                manifest.id
            ));
        }
        if let Some(diag) = report.diagnostics.iter().find(|d| d.severity == "error") {
            return Err(format!("{}: {}", diag.code, diag.message));
        }
        Ok(Self {
            manifest,
            digest: report.digest,
        })
    }

    pub fn id(&self) -> &str {
        &self.manifest.id
    }
}

// ---------------------------------------------------------------------------
// Core target plugin API
// ---------------------------------------------------------------------------

/// Request to open one session log sink through a registered log provider.
#[derive(Debug, Clone)]
pub struct SessionLogOpenRequest {
    pub session_id: String,
    pub profile_id: String,
    pub config: ResolvedSessionLog,
}

/// Session log sink extension point (implemented by the builtin logging Core
/// plugin; Core keeps output buffering, config resolution and lifecycle).
pub trait SessionLogProvider: Send + Sync {
    fn plugin_id(&self) -> &str;
    fn open_session_log(
        &self,
        request: &SessionLogOpenRequest,
    ) -> Result<Box<dyn SessionLogTarget>, TargetError>;
}

/// Extensible registry of Core extension points populated by [`CorePlugin`]s.
#[derive(Default, Clone)]
pub struct CoreExtensions {
    log_sinks: Vec<Arc<dyn SessionLogProvider>>,
}

impl CoreExtensions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_log_sink(&mut self, provider: Arc<dyn SessionLogProvider>) {
        let id = provider.plugin_id().to_string();
        self.log_sinks.retain(|p| p.plugin_id() != id);
        self.log_sinks.push(provider);
    }

    pub fn log_sink(&self, plugin_id: &str) -> Option<Arc<dyn SessionLogProvider>> {
        self.log_sinks
            .iter()
            .find(|p| p.plugin_id() == plugin_id)
            .cloned()
    }

    pub fn log_sink_providers(&self) -> &[Arc<dyn SessionLogProvider>] {
        &self.log_sinks
    }
}

/// Core services available to builtin Core plugin action handlers.
#[async_trait]
pub trait CorePluginContext: Send + Sync {
    /// Whether `session_id` is currently recording.
    async fn session_recording(&self, session_id: &str) -> Result<bool, TargetError>;
    /// Toggle live session recording for `session_id`; returns the new state.
    async fn toggle_session_recording(&self, session_id: &str) -> Result<bool, TargetError>;
}

/// Builtin Core target plugin registered at Core startup.
#[async_trait]
pub trait CorePlugin: Send + Sync {
    fn manifest(&self) -> &PluginManifest;

    /// Register extension points (e.g. session-log sink provider).
    fn register(&self, _extensions: &mut CoreExtensions) -> Result<(), TargetError> {
        Ok(())
    }

    /// Handle a declared builtin action (`plugin.action`). Core validates
    /// enablement and that the action is declared before calling this.
    async fn handle_action(
        &self,
        action_id: &str,
        _request: &PluginActionRequest,
        _ctx: &dyn CorePluginContext,
    ) -> Result<PluginActionOutcome, TargetError> {
        Err(TargetError::action_unknown(
            self.manifest().id.as_str(),
            action_id,
        ))
    }
}

// ---------------------------------------------------------------------------
// GUI target plugin API (UI-independent; no GPUI / adapters dependency)
// ---------------------------------------------------------------------------

/// Private plugin data directory helper (`<data-root>/plugins/<id>`).
pub fn plugin_data_dir(plugin_id: &str) -> Result<PathBuf, TargetError> {
    dotterm_paths::plugin_data_dir(plugin_id).ok_or_else(|| {
        TargetError::invalid_argument(format!(
            "invalid plugin id '{plugin_id}' for data directory"
        ))
    })
}

/// Create (if needed) and return the plugin's private data directory.
pub fn ensure_plugin_data_dir(plugin_id: &str) -> Result<PathBuf, TargetError> {
    dotterm_paths::ensure_plugin_data_dir(plugin_id)
        .map_err(|e| TargetError::new("io_error", format!("failed to create plugin data dir: {e}")))?
        .ok_or_else(|| {
            TargetError::invalid_argument(format!(
                "invalid plugin id '{plugin_id}' for data directory"
            ))
        })
}

/// Builtin GUI target plugin contract implemented by `apps/gui`.
///
/// The GUI registers implementations in [`GuiPluginRegistry`], renders the
/// pure-data contributions from [`GuiPlugin::manifest`] and routes user
/// actions (submit, quick command, visibility/recording toggle, data edits)
/// in-process to [`GuiPlugin::handle_action`].
pub trait GuiPlugin: Send + Sync {
    fn manifest(&self) -> &PluginManifest;

    /// Handle a declared action. Results may carry `data` such as
    /// `{"visible": bool}` or `{"recording": bool}`.
    fn handle_action(
        &self,
        action_id: &str,
        request: &PluginActionRequest,
    ) -> Result<PluginActionOutcome, TargetError>;

    /// Private data directory (`<data-root>/plugins/<id>`), created on demand.
    fn data_dir(&self) -> Result<PathBuf, TargetError> {
        ensure_plugin_data_dir(self.manifest().id.as_str())
    }
}

/// Enabled GUI plugin contributions (pure wire data for rendering).
#[derive(Debug, Clone)]
pub struct GuiPluginContribution {
    pub plugin_id: String,
    pub kind: PluginKind,
    pub targets: Vec<PluginTarget>,
    /// Projected `contributes` data (`toolbar`/`actions`/`status_bar`/
    /// `command_bar`/...). Empty when the plugin is disabled.
    pub contributions: dotterm_protocol::PluginContributions,
}

/// One flattened status-bar entry with its owning plugin id, sorted for render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuiStatusBarEntry {
    pub plugin_id: String,
    pub item: PluginStatusBarItem,
}

/// In-process registry of builtin GUI plugins.
///
/// Enablement defaults to `true`; call [`GuiPluginRegistry::set_enabled`] with
/// the effective config (or sync from Core `plugin.list`) to disable a plugin
/// (`global.yaml plugins.entries.<id>.enabled: false`).
#[derive(Default)]
pub struct GuiPluginRegistry {
    plugins: Vec<Arc<dyn GuiPlugin>>,
    disabled: BTreeSet<String>,
}

impl GuiPluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a builtin GUI plugin. Duplicate ids are rejected.
    pub fn register(&mut self, plugin: Arc<dyn GuiPlugin>) -> Result<(), TargetError> {
        let id = plugin.manifest().id.as_str();
        if self.plugins.iter().any(|p| p.manifest().id == id) {
            return Err(TargetError::new(
                "invalid_argument",
                format!("GUI plugin '{id}' is already registered"),
            ));
        }
        self.plugins.push(plugin);
        self.plugins.sort_by(|a, b| a.manifest().id.cmp(&b.manifest().id));
        Ok(())
    }

    pub fn set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        if enabled {
            self.disabled.remove(plugin_id);
        } else {
            self.disabled.insert(plugin_id.to_string());
        }
    }

    pub fn is_enabled(&self, plugin_id: &str) -> bool {
        !self.disabled.contains(plugin_id)
    }

    pub fn plugin(&self, plugin_id: &str) -> Option<Arc<dyn GuiPlugin>> {
        self.plugins
            .iter()
            .find(|p| p.manifest().id == plugin_id)
            .cloned()
    }

    pub fn plugin_ids(&self) -> Vec<String> {
        self.plugins
            .iter()
            .map(|p| p.manifest().id.clone())
            .collect()
    }

    /// Contributions of all enabled registered GUI plugins (sorted by id).
    pub fn contributions(&self) -> Vec<GuiPluginContribution> {
        self.plugins
            .iter()
            .filter(|p| self.is_enabled(p.manifest().id.as_str()))
            .map(|p| {
                let manifest = p.manifest();
                GuiPluginContribution {
                    plugin_id: manifest.id.clone(),
                    kind: manifest.kind,
                    targets: manifest.targets.clone(),
                    contributions: manifest.wire_contributions(),
                }
            })
            .collect()
    }

    /// First enabled command-bar contribution (plugins sorted by id).
    pub fn command_bar(&self) -> Option<(String, PluginCommandBarContribution)> {
        self.plugins
            .iter()
            .filter(|p| self.is_enabled(p.manifest().id.as_str()))
            .find_map(|p| {
                let manifest = p.manifest();
                manifest
                    .wire_contributions()
                    .command_bar
                    .map(|cb| (manifest.id.clone(), cb))
            })
    }

    /// Flattened status-bar entries from enabled plugins, sorted by slot
    /// (`left` before `right`), `order` ascending, plugin id, then item id.
    pub fn status_bar(&self) -> Vec<GuiStatusBarEntry> {
        let mut entries: Vec<GuiStatusBarEntry> = Vec::new();
        for manifest in self.enabled_manifests() {
            for item in manifest.wire_contributions().status_bar {
                entries.push(GuiStatusBarEntry {
                    plugin_id: manifest.id.clone(),
                    item,
                });
            }
        }
        entries.sort_by(|a, b| {
            let slot_rank = |slot: &str| {
                if slot == STATUS_BAR_SLOT_LEFT {
                    0u8
                } else if slot == STATUS_BAR_SLOT_RIGHT {
                    1u8
                } else {
                    2u8
                }
            };
            slot_rank(&a.item.slot)
                .cmp(&slot_rank(&b.item.slot))
                .then(a.item.order.cmp(&b.item.order))
                .then(a.plugin_id.cmp(&b.plugin_id))
                .then(a.item.id.cmp(&b.item.id))
        });
        entries
    }

    fn enabled_manifests(&self) -> Vec<&PluginManifest> {
        self.plugins
            .iter()
            .filter(|p| self.is_enabled(p.manifest().id.as_str()))
            .map(|p| p.manifest())
            .collect()
    }

    /// Route an action in-process to the registered GUI plugin handler.
    ///
    /// Enforces enablement, declared actions and `ok == false` responses;
    /// failures return a stable [`TargetError`] code.
    pub fn dispatch_action(
        &self,
        plugin_id: &str,
        action_id: &str,
        request: &PluginActionRequest,
    ) -> Result<PluginActionOutcome, TargetError> {
        let Some(plugin) = self.plugin(plugin_id) else {
            return Err(TargetError::new(
                "plugin_not_found",
                format!("GUI plugin '{plugin_id}' is not registered"),
            ));
        };
        if !self.is_enabled(plugin_id) {
            return Err(TargetError::plugin_disabled(plugin_id));
        }
        let manifest = plugin.manifest();
        if manifest.action(action_id).is_none() {
            return Err(TargetError::action_unknown(plugin_id, action_id));
        }
        if !manifest.targets.contains(&PluginTarget::Gui) {
            return Err(TargetError::new(
                "plugin_target_unavailable",
                format!("plugin '{plugin_id}' does not target the GUI"),
            ));
        }
        let outcome = plugin.handle_action(action_id, request)?;
        if !outcome.ok {
            return Err(TargetError::new(
                "plugin_action_failed",
                outcome
                    .message
                    .unwrap_or_else(|| format!("action '{action_id}' failed")),
            ));
        }
        Ok(outcome)
    }
}

// ---------------------------------------------------------------------------
// CLI target plugin API
// ---------------------------------------------------------------------------

/// Structured JSON output returned by a builtin CLI plugin command.
#[derive(Debug, Clone, PartialEq)]
pub struct CliPluginOutput {
    pub result: String,
    pub data: serde_json::Value,
}

impl CliPluginOutput {
    pub fn new(result: impl Into<String>, data: serde_json::Value) -> Self {
        Self {
            result: result.into(),
            data,
        }
    }
}

/// Builtin CLI target plugin contract registered by `apps/cli` at startup.
pub trait CliPlugin: Send + Sync {
    fn manifest(&self) -> &PluginManifest;

    /// Whether this plugin provides `command` (must be declared in
    /// `contributes.cli_commands`).
    fn supports_command(&self, command: &str) -> bool;

    /// Execute a CLI command with raw argument tokens.
    fn run(&self, command: &str, args: &[String]) -> Result<CliPluginOutput, TargetError>;
}

/// In-process registry of builtin CLI plugins.
#[derive(Default)]
pub struct CliPluginRegistry {
    plugins: Vec<Arc<dyn CliPlugin>>,
    disabled: BTreeSet<String>,
}

impl CliPluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, plugin: Arc<dyn CliPlugin>) -> Result<(), TargetError> {
        let id = plugin.manifest().id.as_str();
        if self.plugins.iter().any(|p| p.manifest().id == id) {
            return Err(TargetError::new(
                "invalid_argument",
                format!("CLI plugin '{id}' is already registered"),
            ));
        }
        self.plugins.push(plugin);
        self.plugins.sort_by(|a, b| a.manifest().id.cmp(&b.manifest().id));
        Ok(())
    }

    pub fn set_enabled(&mut self, plugin_id: &str, enabled: bool) {
        if enabled {
            self.disabled.remove(plugin_id);
        } else {
            self.disabled.insert(plugin_id.to_string());
        }
    }

    pub fn is_enabled(&self, plugin_id: &str) -> bool {
        !self.disabled.contains(plugin_id)
    }

    /// Manifest of any registered plugin declaring `command`, regardless of
    /// enablement (used to distinguish disabled vs unknown commands).
    pub fn manifest_for_command(&self, command: &str) -> Option<&PluginManifest> {
        self.plugins
            .iter()
            .find(|p| p.supports_command(command))
            .map(|p| p.manifest())
    }

    /// Resolve an enabled plugin handling `command`.
    pub fn plugin_for_command(&self, command: &str) -> Option<Arc<dyn CliPlugin>> {
        self.plugins
            .iter()
            .find(|p| self.is_enabled(p.manifest().id.as_str()) && p.supports_command(command))
            .cloned()
    }

    /// Command names declared by enabled plugins.
    pub fn command_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        for plugin in &self.plugins {
            if !self.is_enabled(plugin.manifest().id.as_str()) {
                continue;
            }
            for command in &plugin.manifest().contributes.cli_commands {
                if !out.contains(&command.id) {
                    out.push(command.id.clone());
                }
            }
        }
        out
    }
}
