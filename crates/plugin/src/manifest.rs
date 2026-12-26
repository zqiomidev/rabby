//! `plugin.yaml` (schema_version 1) parsing, validation and diagnostics.
//!
//! Rules (docs/10 §3.1, §6.1, §6.4):
//! - `schema_version` and `api_version` are required; new fields are optional
//!   with defaults.
//! - Unknown top-level fields, unknown contribution types and unknown
//!   permission names produce **warning diagnostics** and never fail the whole
//!   plugin; known-but-malformed contributions produce error diagnostics for
//!   that item.
//! - Secret / keychain / credential permissions are hard-forbidden errors and
//!   are never present in the parsed manifest.

use std::collections::BTreeMap;

use dotterm_protocol::{
    is_known_plugin_event, is_known_plugin_operation, is_plugin_forbidden_permission,
    is_valid_contribution_id, is_valid_plugin_id, PluginDiagnostic, PluginKind, PluginTarget,
    PLUGIN_API_MAJOR, PLUGIN_SCHEMA_VERSION,
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const MANIFEST_FILE: &str = "plugin.yaml";
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
pub const DEFAULT_RUNTIME_TIMEOUT_MS: u64 = dotterm_profile::DEFAULT_WASM_TIMEOUT_MS;
pub const MIN_RUNTIME_TIMEOUT_MS: u64 = dotterm_profile::MIN_WASM_TIMEOUT_MS;
pub const MAX_RUNTIME_TIMEOUT_MS: u64 = dotterm_profile::MAX_WASM_TIMEOUT_MS;
pub const DEFAULT_TOOLBAR_LOCATION: &str = "session_toolbar_more";
pub const TOOLBAR_LOCATIONS: &[&str] = &["session_toolbar_more", "top_bar_menu", "command_palette"];
pub const MAX_CONTRIBUTION_ITEMS: usize = 64;
pub const MAX_ASSET_PATH_LEN: usize = 240;
pub const MAX_PLACEHOLDER_CHARS: usize = 200;
pub const MAX_QUICK_COMMAND_CHARS: usize = 2048;
/// Maximum size of a single `.wasm` plugin module (8 MiB).
pub const MAX_WASM_BYTES: u64 = 8 * 1024 * 1024;
pub const DEFAULT_WASM_FILE: &str = "plugin.wasm";
pub const DEFAULT_WASM_MAX_MEMORY_BYTES: u64 =
    dotterm_profile::DEFAULT_WASM_MAX_MEMORY_BYTES;
pub const MIN_WASM_MAX_MEMORY_BYTES: u64 = dotterm_profile::MIN_WASM_MAX_MEMORY_BYTES;
pub const MAX_WASM_MAX_MEMORY_BYTES: u64 = dotterm_profile::MAX_WASM_MAX_MEMORY_BYTES;
pub const DEFAULT_WASM_MAX_FUEL: u64 = dotterm_profile::DEFAULT_WASM_MAX_FUEL;
pub const MIN_WASM_MAX_FUEL: u64 = dotterm_profile::MIN_WASM_MAX_FUEL;
pub const MAX_WASM_MAX_FUEL: u64 = dotterm_profile::MAX_WASM_MAX_FUEL;
pub const STATUS_BAR_SLOTS: &[&str] = &[
    dotterm_protocol::STATUS_BAR_SLOT_LEFT,
    dotterm_protocol::STATUS_BAR_SLOT_RIGHT,
];
pub const STATUS_BAR_KINDS: &[&str] = &[
    dotterm_protocol::STATUS_BAR_KIND_STATUS,
    dotterm_protocol::STATUS_BAR_KIND_TOGGLE,
    dotterm_protocol::STATUS_BAR_KIND_BUTTON,
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RuntimeKind {
    #[default]
    Executable,
    Wasm,
}

/// Sandbox limits for an in-Core WASM plugin (docs/10 §6.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmRuntimeSpec {
    /// Relative path to the `.wasm` module inside the plugin directory.
    pub file: String,
    /// Execution timeout in ms (also bounds Wasmtime fuel).
    pub timeout_ms: u64,
    /// Hard cap on linear memory bytes.
    pub max_memory_bytes: u64,
    /// Hard cap on Wasmtime fuel per action invocation.
    pub max_fuel: u64,
    /// True when the manifest explicitly declared the corresponding limit.
    /// Omitted limits fall back to `global.plugins.wasm` defaults first and
    /// then to the built-in constants above.
    pub timeout_ms_explicit: bool,
    pub max_memory_bytes_explicit: bool,
    pub max_fuel_explicit: bool,
    /// Optional lowercase hex SHA-256 digest of the `.wasm` bytes.
    pub sha256: Option<String>,
}

impl Default for WasmRuntimeSpec {
    fn default() -> Self {
        Self {
            file: DEFAULT_WASM_FILE.to_string(),
            timeout_ms: DEFAULT_RUNTIME_TIMEOUT_MS,
            max_memory_bytes: DEFAULT_WASM_MAX_MEMORY_BYTES,
            max_fuel: DEFAULT_WASM_MAX_FUEL,
            timeout_ms_explicit: false,
            max_memory_bytes_explicit: false,
            max_fuel_explicit: false,
            sha256: None,
        }
    }
}

impl WasmRuntimeSpec {
    /// Fill limits omitted from the manifest with `global.plugins.wasm`
    /// defaults. Explicit manifest values always win; out-of-range global
    /// values (e.g. hand-edited without validation) are ignored in favour of
    /// the built-in defaults.
    pub fn resolved_with(&self, defaults: &dotterm_profile::GlobalWasmConfig) -> Self {
        let mut out = self.clone();
        if !self.timeout_ms_explicit {
            if let Some(v) = defaults
                .timeout_ms
                .filter(|v| (MIN_RUNTIME_TIMEOUT_MS..=MAX_RUNTIME_TIMEOUT_MS).contains(v))
            {
                out.timeout_ms = v;
            }
        }
        if !self.max_memory_bytes_explicit {
            if let Some(v) = defaults
                .max_memory_bytes
                .filter(|v| (MIN_WASM_MAX_MEMORY_BYTES..=MAX_WASM_MAX_MEMORY_BYTES).contains(v))
            {
                out.max_memory_bytes = v;
            }
        }
        if !self.max_fuel_explicit {
            if let Some(v) = defaults
                .max_fuel
                .filter(|v| (MIN_WASM_MAX_FUEL..=MAX_WASM_MAX_FUEL).contains(v))
            {
                out.max_fuel = v;
            }
        }
        out
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginRuntimeSpec {
    pub kind: RuntimeKind,
    /// Executable / script path relative to the plugin directory followed by
    /// optional fixed arguments (`command[0]` is the plugin entry, the rest are
    /// prepended to `args` when spawning).
    pub command: Vec<String>,
    pub args: Vec<String>,
    pub timeout_ms: u64,
    /// WASM module + sandbox limits (`kind: wasm` only).
    pub wasm: WasmRuntimeSpec,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginPermissions {
    /// Curated declared operations (`PLUGIN_OPERATIONS`).
    pub operations: Vec<String>,
    /// Curated declared events (`PLUGIN_EVENTS`).
    pub events: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginActionDecl {
    pub id: String,
    pub label: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginToolbarDecl {
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub location: String,
    pub action: String,
    pub tooltip: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginStatusBarDecl {
    pub id: String,
    pub text: Option<String>,
    pub icon: Option<String>,
    pub action: Option<String>,
    /// `left` or `right` (default `right`).
    pub slot: String,
    /// Ascending order inside the slot (default `0`).
    pub order: i32,
    /// Optional semantic kind: `status`, `toggle` or `button`.
    pub kind: Option<String>,
    /// Action-result `data` key carrying the toggled bool (`kind: toggle`).
    pub toggle: Option<String>,
}

/// Command-bar contribution declared by a plugin (pure data for GUI).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCommandBarDecl {
    pub id: String,
    pub placeholder: Option<String>,
    pub show_input: bool,
    pub quick_commands: Vec<PluginQuickCommandDecl>,
    /// Optional user-data file name inside the plugin data directory.
    pub data_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginQuickCommandDecl {
    pub id: String,
    pub name: Option<String>,
    pub command: String,
    pub description: Option<String>,
}

/// CLI command metadata declared by a builtin CLI-target plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCliCommandDecl {
    pub id: String,
    pub about: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PluginContributions {
    pub toolbar: Vec<PluginToolbarDecl>,
    pub actions: Vec<PluginActionDecl>,
    pub status_bar: Vec<PluginStatusBarDecl>,
    /// Raw declarative quick-command definitions (each has a validated `id`).
    pub quick_commands: Vec<Value>,
    /// Relative Profile template paths (validated existence on discovery).
    pub profiles: Vec<String>,
    pub themes: Vec<String>,
    pub icons: Vec<String>,
    /// Optional command-bar contribution (`contributes.command_bar` /
    /// `gui.command_bar`).
    pub command_bar: Option<PluginCommandBarDecl>,
    /// CLI command metadata (`contributes.cli_commands`).
    pub cli_commands: Vec<PluginCliCommandDecl>,
    /// Unknown contribution type names (ignored with a warning diagnostic).
    pub unknown: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluginManifest {
    pub schema_version: u32,
    pub api_version: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    /// `external` (isolated process, default) or `wasm` (in-Core Wasmtime).
    pub kind: PluginKind,
    /// Target registries hosting this plugin. WASM plugins are Core-only;
    /// legacy external manifests without `targets` default to `[core, gui]`.
    pub targets: Vec<PluginTarget>,
    /// Process command (`external`) or module + sandbox limits (`wasm`).
    pub runtime: PluginRuntimeSpec,
    pub permissions: PluginPermissions,
    pub contributes: PluginContributions,
}

impl PluginContributions {
    pub fn quick_command_ids(&self) -> Vec<String> {
        self.quick_commands
            .iter()
            .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
            .collect()
    }
}

impl PluginManifest {
    pub fn action(&self, action_id: &str) -> Option<&PluginActionDecl> {
        self.contributes.actions.iter().find(|a| a.id == action_id)
    }

    pub fn quick_command_ids(&self) -> Vec<String> {
        self.contributes.quick_command_ids()
    }

    pub fn is_wasm(&self) -> bool {
        self.kind == PluginKind::Wasm
    }

    pub fn supports_target(&self, target: PluginTarget) -> bool {
        self.targets.contains(&target)
    }

    /// Protocol contributions projection for `plugin.list` / `plugin.status`.
    pub fn wire_contributions(&self) -> dotterm_protocol::PluginContributions {
        dotterm_protocol::PluginContributions {
            toolbar: self
                .contributes
                .toolbar
                .iter()
                .map(|t| dotterm_protocol::PluginToolbarItem {
                    id: t.id.clone(),
                    label: t.label.clone(),
                    icon: t.icon.clone(),
                    location: t.location.clone(),
                    action: t.action.clone(),
                    tooltip: t.tooltip.clone(),
                })
                .collect(),
            actions: self
                .contributes
                .actions
                .iter()
                .map(|a| dotterm_protocol::PluginActionItem {
                    id: a.id.clone(),
                    label: a.label.clone(),
                    description: a.description.clone(),
                })
                .collect(),
            status_bar: self
                .contributes
                .status_bar
                .iter()
                .map(|s| dotterm_protocol::PluginStatusBarItem {
                    id: s.id.clone(),
                    text: s.text.clone(),
                    icon: s.icon.clone(),
                    action: s.action.clone(),
                    slot: s.slot.clone(),
                    order: s.order,
                    kind: s.kind.clone(),
                    toggle: s.toggle.clone(),
                })
                .collect(),
            quick_commands: self.quick_command_ids(),
            profiles: self.contributes.profiles.clone(),
            themes: self.contributes.themes.clone(),
            icons: self.contributes.icons.clone(),
            command_bar: self
                .contributes
                .command_bar
                .as_ref()
                .map(|c| dotterm_protocol::PluginCommandBarContribution {
                    id: c.id.clone(),
                    placeholder: c.placeholder.clone(),
                    show_input: c.show_input,
                    quick_commands: c
                        .quick_commands
                        .iter()
                        .map(|q| dotterm_protocol::PluginQuickCommandItem {
                            id: q.id.clone(),
                            name: q.name.clone(),
                            command: q.command.clone(),
                            description: q.description.clone(),
                        })
                        .collect(),
                    data_file: c.data_file.clone(),
                }),
            cli_commands: self
                .contributes
                .cli_commands
                .iter()
                .map(|c| dotterm_protocol::PluginCliCommandItem {
                    id: c.id.clone(),
                    about: c.about.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ManifestReport {
    pub manifest: Option<PluginManifest>,
    pub diagnostics: Vec<PluginDiagnostic>,
    /// SHA-256 hex digest of the manifest content (bound by `plugin.hello`).
    pub digest: String,
}

impl ManifestReport {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == "error")
    }

    pub fn error_count(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.severity == "error").count()
    }

    pub fn warning_count(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.severity == "warning").count()
    }

    pub fn is_valid(&self) -> bool {
        self.manifest.is_some() && !self.has_errors()
    }

    /// Id parsed from the manifest (even if the manifest has other errors).
    pub fn id(&self) -> Option<&str> {
        self.manifest.as_ref().map(|m| m.id.as_str())
    }
}

/// Deterministic manifest digest (SHA-256 hex over the raw UTF-8 content).
pub fn manifest_digest(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Parse and validate a `plugin.yaml` document.
pub fn parse_manifest(content: &str) -> ManifestReport {
    let digest = manifest_digest(content);
    let mut diags: Vec<PluginDiagnostic> = Vec::new();
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let value: Value = match serde_yaml::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            diags.push(err_diag(
                "plugin.manifest.yaml",
                format!("invalid YAML: {e}"),
                "",
            ));
            return ManifestReport {
                manifest: None,
                diagnostics: diags,
                digest,
            };
        }
    };
    let Some(obj) = value.as_object() else {
        diags.push(err_diag(
            "plugin.manifest.root",
            "manifest root must be a YAML mapping",
            "",
        ));
        return ManifestReport {
            manifest: None,
            diagnostics: diags,
            digest,
        };
    };

    for key in obj.keys() {
        if !TOP_LEVEL_KEYS.contains(&key.as_str()) {
            diags.push(warn_diag(
                "plugin.manifest.unknown_field",
                format!("unknown top-level field '{key}' ignored"),
                &format!("/{key}"),
            ));
        }
    }

    // schema_version (required, must be 1).
    let schema_version = match obj.get("schema_version") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v) if v == PLUGIN_SCHEMA_VERSION as u64 => v as u32,
            Some(v) => {
                diags.push(err_diag(
                    "plugin.manifest.schema_version",
                    format!(
                        "unsupported schema_version {v}; this Core supports schema_version {PLUGIN_SCHEMA_VERSION}"
                    ),
                    "/schema_version",
                ));
                v as u32
            }
            None => {
                diags.push(err_diag(
                    "plugin.manifest.schema_version",
                    "schema_version must be a positive integer",
                    "/schema_version",
                ));
                0
            }
        },
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.schema_version",
                "schema_version must be an integer",
                "/schema_version",
            ));
            0
        }
        None => {
            diags.push(err_diag(
                "plugin.manifest.schema_version",
                "schema_version is required (expected 1)",
                "/schema_version",
            ));
            0
        }
    };

    // api_version (required; string or number; major must match).
    let api_version = match obj.get("api_version") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.api_version",
                "api_version must be a string such as \"1\"",
                "/api_version",
            ));
            String::new()
        }
        None => {
            diags.push(err_diag(
                "plugin.manifest.api_version",
                "api_version is required (expected \"1\")",
                "/api_version",
            ));
            String::new()
        }
    };
    if !api_version.is_empty() {
        let major = api_version.split('.').next().unwrap_or("");
        if major != PLUGIN_API_MAJOR {
            diags.push(err_diag(
                "plugin.manifest.api_version",
                format!(
                    "unsupported api_version '{api_version}'; this Core supports API major {PLUGIN_API_MAJOR}"
                ),
                "/api_version",
            ));
        }
    }

    // id / name / version.
    let id = required_string(obj, "id", &mut diags).unwrap_or_default();
    if !id.is_empty() && !is_valid_plugin_id(&id) {
        diags.push(err_diag(
            "plugin.manifest.id",
            format!(
                "invalid plugin id '{id}': expected 1–128 lowercase [a-z0-9._-] starting with an alphanumeric (e.g. com.example.notifier)"
            ),
            "/id",
        ));
    }
    let name = required_string(obj, "name", &mut diags).unwrap_or_default();
    let version = required_string(obj, "version", &mut diags).unwrap_or_default();
    if !version.is_empty() && !is_valid_version(&version) {
        diags.push(err_diag(
            "plugin.manifest.version",
            format!("invalid version '{version}': expected MAJOR.MINOR.PATCH (e.g. 1.2.0)"),
            "/version",
        ));
    }
    let description = match obj.get("description") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Some(_) => {
            diags.push(warn_diag(
                "plugin.manifest.unknown_field",
                "description must be a string; ignored",
                "/description",
            ));
            None
        }
    };

    // kind (optional; default external) and targets (optional for external;
    // wasm plugins are Core-only).
    let kind = parse_kind(obj.get("kind"), &mut diags);
    let targets = parse_targets(obj.get("targets"), kind, &mut diags);

    // runtime: executable process for external, wasm module + limits for wasm.
    let runtime = parse_runtime(obj.get("runtime"), kind, &mut diags);

    // permissions (optional, default deny).
    let permissions = parse_permissions(obj.get("permissions"), &mut diags);

    // contributes (optional; unknown types are ignored with warnings).
    let mut contributes = parse_contributes(obj.get("contributes"), &mut diags);
    if kind == PluginKind::Wasm {
        diagnose_wasm_ui_contributions(&mut contributes, &mut diags);
    }

    let manifest = PluginManifest {
        schema_version,
        api_version,
        id,
        name,
        version,
        description,
        kind,
        targets,
        runtime,
        permissions,
        contributes,
    };

    if diags.iter().any(|d| d.severity == "error") && manifest.id.is_empty() {
        return ManifestReport {
            manifest: None,
            diagnostics: diags,
            digest,
        };
    }
    ManifestReport {
        manifest: Some(manifest),
        diagnostics: diags,
        digest,
    }
}

const TOP_LEVEL_KEYS: &[&str] = &[
    "schema_version",
    "api_version",
    "id",
    "name",
    "version",
    "description",
    "kind",
    "targets",
    "runtime",
    "permissions",
    "contributes",
];

fn parse_kind(raw: Option<&Value>, diags: &mut Vec<PluginDiagnostic>) -> PluginKind {
    match raw {
        None | Some(Value::Null) => PluginKind::External,
        Some(Value::String(s)) => match s.trim() {
            dotterm_protocol::PLUGIN_KIND_WASM => PluginKind::Wasm,
            dotterm_protocol::PLUGIN_KIND_EXTERNAL => PluginKind::External,
            dotterm_protocol::PLUGIN_KIND_BUILTIN_DEPRECATED => {
                diags.push(err_diag(
                    "plugin.manifest.kind",
                    "kind 'builtin' is no longer supported; logging and command-bar are native features",
                    "/kind",
                ));
                PluginKind::External
            }
            other => {
                diags.push(err_diag(
                    "plugin.manifest.kind",
                    format!("unsupported plugin kind '{other}' (expected 'external' or 'wasm')"),
                    "/kind",
                ));
                PluginKind::External
            }
        },
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.kind",
                "kind must be the string 'external' or 'wasm'",
                "/kind",
            ));
            PluginKind::External
        }
    }
}

fn parse_targets(
    raw: Option<&Value>,
    kind: PluginKind,
    diags: &mut Vec<PluginDiagnostic>,
) -> Vec<PluginTarget> {
    match raw {
        None | Some(Value::Null) => {
            if kind == PluginKind::Wasm {
                vec![PluginTarget::Core]
            } else {
                // Legacy external manifests without targets keep working as
                // Core-hosted declarative contributions for GUI clients.
                vec![PluginTarget::Core, PluginTarget::Gui]
            }
        }
        Some(Value::Array(items)) => {
            let mut out: Vec<PluginTarget> = Vec::new();
            for (i, item) in items.iter().enumerate() {
                let path = format!("/targets/{i}");
                match item {
                    Value::String(s) => match PluginTarget::parse(s) {
                        Some(target) => {
                            if !out.contains(&target) {
                                out.push(target);
                            }
                        }
                        None => diags.push(warn_diag(
                            "plugin.manifest.unknown_target",
                            format!(
                                "unknown plugin target '{}' ignored (supported: core, gui, cli)",
                                s.trim()
                            ),
                            &path,
                        )),
                    },
                    _ => diags.push(err_diag(
                        "plugin.manifest.targets",
                        "targets entries must be strings (core, gui, cli)",
                        &path,
                    )),
                }
            }
            if kind == PluginKind::Wasm {
                // WASM plugins execute inside Core only.
                if out.len() > 1 || !out.contains(&PluginTarget::Core) {
                    diags.push(warn_diag(
                        "plugin.manifest.wasm_target",
                        "WASM plugins run in Core only; non-core targets are ignored",
                        "/targets",
                    ));
                }
                vec![PluginTarget::Core]
            } else if out.is_empty() {
                diags.push(err_diag(
                    "plugin.manifest.targets",
                    "targets must list at least one known target (core, gui, cli)",
                    "/targets",
                ));
                out
            } else {
                out
            }
        }
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.targets",
                "targets must be a list such as [core, gui]",
                "/targets",
            ));
            if kind == PluginKind::Wasm {
                vec![PluginTarget::Core]
            } else {
                vec![PluginTarget::Core, PluginTarget::Gui]
            }
        }
    }
}

/// WASM plugins provide backend actions only in this phase. Any UI
/// contribution is diagnosed and dropped so it cannot affect backend action
/// execution (docs/10 §6.5).
fn diagnose_wasm_ui_contributions(
    contributes: &mut PluginContributions,
    diags: &mut Vec<PluginDiagnostic>,
) {
    let mut ignored: Vec<&'static str> = Vec::new();
    if !contributes.toolbar.is_empty() {
        ignored.push("toolbar");
        contributes.toolbar.clear();
    }
    if !contributes.status_bar.is_empty() {
        ignored.push("status_bar");
        contributes.status_bar.clear();
    }
    if contributes.command_bar.is_some() {
        ignored.push("command_bar");
        contributes.command_bar = None;
    }
    if !contributes.quick_commands.is_empty() {
        ignored.push("quick_commands");
        contributes.quick_commands.clear();
    }
    if !contributes.cli_commands.is_empty() {
        ignored.push("cli_commands");
        contributes.cli_commands.clear();
    }
    if !contributes.profiles.is_empty() {
        ignored.push("profiles");
        contributes.profiles.clear();
    }
    if !contributes.themes.is_empty() {
        ignored.push("themes");
        contributes.themes.clear();
    }
    if !contributes.icons.is_empty() {
        ignored.push("icons");
        contributes.icons.clear();
    }
    if !ignored.is_empty() {
        diags.push(warn_diag(
            "plugin.manifest.wasm_ui_contribution",
            format!(
                "WASM plugins do not support UI contributions; ignored: {}. Backend actions remain available.",
                ignored.join(", ")
            ),
            "/contributes",
        ));
    }
}

const RUNTIME_KEYS: &[&str] = &[
    "type",
    "command",
    "args",
    "timeout_ms",
    "wasm",
    "file",
    "max_memory_bytes",
    "max_fuel",
    "sha256",
];

fn parse_runtime(
    raw: Option<&Value>,
    kind: PluginKind,
    diags: &mut Vec<PluginDiagnostic>,
) -> PluginRuntimeSpec {
    if kind == PluginKind::Wasm {
        return parse_wasm_runtime(raw, diags);
    }
    let Some(Value::Object(obj)) = raw else {
        diags.push(err_diag(
            "plugin.manifest.runtime",
            "runtime section is required (type: executable, command: [bin/plugin])",
            "/runtime",
        ));
        return PluginRuntimeSpec::default();
    };
    for key in obj.keys() {
        if !RUNTIME_KEYS.contains(&key.as_str()) {
            diags.push(warn_diag(
                "plugin.manifest.unknown_field",
                format!("unknown runtime field '{key}' ignored"),
                &format!("/runtime/{key}"),
            ));
        }
    }
    match obj.get("type") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s == "executable" => {}
        Some(Value::String(other)) => diags.push(err_diag(
            "plugin.manifest.runtime_type",
            format!("unsupported runtime.type '{other}'; external plugins support only 'executable'"),
            "/runtime/type",
        )),
        Some(_) => diags.push(err_diag(
            "plugin.manifest.runtime_type",
            "runtime.type must be the string 'executable'",
            "/runtime/type",
        )),
    }

    let mut command: Vec<String> = Vec::new();
    match obj.get("command") {
        Some(Value::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                match item {
                    Value::String(s) if !s.trim().is_empty() => command.push(s.trim().to_string()),
                    _ => diags.push(err_diag(
                        "plugin.manifest.runtime_command",
                        "runtime.command entries must be non-empty strings",
                        &format!("/runtime/command/{i}"),
                    )),
                }
            }
            if command.is_empty() {
                diags.push(err_diag(
                    "plugin.manifest.runtime_command",
                    "runtime.command must contain the plugin entry path",
                    "/runtime/command",
                ));
            } else if !is_safe_relative_path(&command[0]) {
                diags.push(err_diag(
                    "plugin.manifest.runtime_command",
                    format!(
                        "runtime.command[0] '{}' must be a relative path inside the plugin directory (no absolute path, drive prefix or '..')",
                        command[0]
                    ),
                    "/runtime/command/0",
                ));
            }
        }
        None => diags.push(err_diag(
            "plugin.manifest.runtime_command",
            "runtime.command is required (e.g. [\"bin/plugin.exe\"])",
            "/runtime/command",
        )),
        Some(_) => diags.push(err_diag(
            "plugin.manifest.runtime_command",
            "runtime.command must be a list of strings",
            "/runtime/command",
        )),
    }
    let args = string_list_or_diag(obj.get("args"), "args", "/runtime/args", diags);
    let timeout_ms = match obj.get("timeout_ms") {
        None | Some(Value::Null) => DEFAULT_RUNTIME_TIMEOUT_MS,
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v) if (MIN_RUNTIME_TIMEOUT_MS..=MAX_RUNTIME_TIMEOUT_MS).contains(&v) => v,
            Some(v) => {
                diags.push(err_diag(
                    "plugin.manifest.timeout_range",
                    format!(
                        "runtime.timeout_ms {v} is outside {MIN_RUNTIME_TIMEOUT_MS}..={MAX_RUNTIME_TIMEOUT_MS}"
                    ),
                    "/runtime/timeout_ms",
                ));
                DEFAULT_RUNTIME_TIMEOUT_MS
            }
            None => {
                diags.push(err_diag(
                    "plugin.manifest.timeout_range",
                    "runtime.timeout_ms must be a positive integer",
                    "/runtime/timeout_ms",
                ));
                DEFAULT_RUNTIME_TIMEOUT_MS
            }
        },
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.timeout_range",
                "runtime.timeout_ms must be an integer number of milliseconds",
                "/runtime/timeout_ms",
            ));
            DEFAULT_RUNTIME_TIMEOUT_MS
        }
    };
    PluginRuntimeSpec {
        kind: RuntimeKind::Executable,
        command,
        args,
        timeout_ms,
        wasm: WasmRuntimeSpec::default(),
    }
}

fn parse_wasm_runtime(raw: Option<&Value>, diags: &mut Vec<PluginDiagnostic>) -> PluginRuntimeSpec {
    let mut spec = WasmRuntimeSpec::default();
    let Some(Value::Object(obj)) = raw else {
        diags.push(warn_diag(
            "plugin.manifest.wasm_runtime",
            "WASM plugin runtime section is optional; using default module 'plugin.wasm' and sandbox limits",
            "/runtime",
        ));
        return PluginRuntimeSpec {
            kind: RuntimeKind::Wasm,
            wasm: spec,
            ..Default::default()
        };
    };
    for key in obj.keys() {
        if !RUNTIME_KEYS.contains(&key.as_str()) {
            diags.push(warn_diag(
                "plugin.manifest.unknown_field",
                format!("unknown runtime field '{key}' ignored"),
                &format!("/runtime/{key}"),
            ));
        }
    }
    match obj.get("type") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if s == "wasm" => {}
        Some(Value::String(other)) => diags.push(err_diag(
            "plugin.manifest.runtime_type",
            format!("unsupported runtime.type '{other}'; WASM plugins expect 'wasm'"),
            "/runtime/type",
        )),
        Some(_) => diags.push(err_diag(
            "plugin.manifest.runtime_type",
            "runtime.type must be the string 'wasm'",
            "/runtime/type",
        )),
    }
    if let Some(value) = required_string(obj, "file", diags) {
        if !is_safe_relative_path(&value) || !value.ends_with(".wasm") {
            diags.push(err_diag(
                "plugin.manifest.wasm_file",
                format!(
                    "runtime.file '{value}' must be a relative '.wasm' path inside the plugin directory"
                ),
                "/runtime/file",
            ));
        } else {
            spec.file = value;
        }
    }
    let timeout_ms = parse_u64_in_range(
        obj.get("timeout_ms"),
        MIN_RUNTIME_TIMEOUT_MS,
        MAX_RUNTIME_TIMEOUT_MS,
        DEFAULT_RUNTIME_TIMEOUT_MS,
        "plugin.manifest.timeout_range",
        "/runtime/timeout_ms",
        diags,
    );
    spec.timeout_ms = timeout_ms;
    spec.timeout_ms_explicit =
        obj.get("timeout_ms").is_some_and(|value| !value.is_null());
    spec.max_memory_bytes = parse_u64_in_range(
        obj.get("max_memory_bytes"),
        MIN_WASM_MAX_MEMORY_BYTES,
        MAX_WASM_MAX_MEMORY_BYTES,
        DEFAULT_WASM_MAX_MEMORY_BYTES,
        "plugin.manifest.wasm_limit",
        "/runtime/max_memory_bytes",
        diags,
    );
    spec.max_memory_bytes_explicit =
        obj.get("max_memory_bytes").is_some_and(|value| !value.is_null());
    spec.max_fuel = parse_u64_in_range(
        obj.get("max_fuel"),
        MIN_WASM_MAX_FUEL,
        MAX_WASM_MAX_FUEL,
        DEFAULT_WASM_MAX_FUEL,
        "plugin.manifest.wasm_limit",
        "/runtime/max_fuel",
        diags,
    );
    spec.max_fuel_explicit = obj.get("max_fuel").is_some_and(|value| !value.is_null());
    if let Some(value) = obj.get("sha256") {
        match value {
            Value::String(s) => {
                let lower = s.trim().to_ascii_lowercase();
                if lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
                    diags.push(err_diag(
                        "plugin.manifest.wasm_sha256",
                        "runtime.sha256 must be a 64-character hex SHA-256 digest",
                        "/runtime/sha256",
                    ));
                } else {
                    spec.sha256 = Some(lower);
                }
            }
            _ => diags.push(err_diag(
                "plugin.manifest.wasm_sha256",
                "runtime.sha256 must be a string",
                "/runtime/sha256",
            )),
        }
    }
    PluginRuntimeSpec {
        kind: RuntimeKind::Wasm,
        timeout_ms,
        wasm: spec,
        ..Default::default()
    }
}

fn parse_u64_in_range(
    raw: Option<&Value>,
    min: u64,
    max: u64,
    default: u64,
    code: &str,
    path: &str,
    diags: &mut Vec<PluginDiagnostic>,
) -> u64 {
    match raw {
        None | Some(Value::Null) => default,
        Some(Value::Number(n)) => match n.as_u64() {
            Some(v) if (min..=max).contains(&v) => v,
            Some(v) => {
                diags.push(err_diag(
                    code,
                    format!("value {v} is outside {min}..={max}"),
                    path,
                ));
                default
            }
            None => {
                diags.push(err_diag(code, "value must be a positive integer", path));
                default
            }
        },
        Some(_) => {
            diags.push(err_diag(code, "value must be an integer", path));
            default
        }
    }
}

fn parse_permissions(raw: Option<&Value>, diags: &mut Vec<PluginDiagnostic>) -> PluginPermissions {
    let Some(raw) = raw else {
        return PluginPermissions::default();
    };
    let Some(obj) = raw.as_object() else {
        diags.push(err_diag(
            "plugin.manifest.permissions",
            "permissions must be a mapping with optional operations/events lists",
            "/permissions",
        ));
        return PluginPermissions::default();
    };
    for key in obj.keys() {
        if !matches!(key.as_str(), "operations" | "events") {
            diags.push(warn_diag(
                "plugin.manifest.unknown_field",
                format!("unknown permissions field '{key}' ignored"),
                &format!("/permissions/{key}"),
            ));
        }
    }
    let mut out = PluginPermissions::default();
    parse_permission_list(obj.get("operations"), "operations", true, &mut out.operations, diags);
    parse_permission_list(obj.get("events"), "events", false, &mut out.events, diags);
    out
}

fn parse_permission_list(
    value: Option<&Value>,
    field: &str,
    is_ops: bool,
    target: &mut Vec<String>,
    diags: &mut Vec<PluginDiagnostic>,
) {
    let Some(value) = value else {
        return;
    };
    let Some(items) = value.as_array() else {
        diags.push(err_diag(
            "plugin.manifest.permissions",
            format!("permissions.{field} must be a list of strings"),
            &format!("/permissions/{field}"),
        ));
        return;
    };
    for (i, item) in items.iter().enumerate() {
        let path = format!("/permissions/{field}/{i}");
        let Some(name) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            diags.push(warn_diag(
                "plugin.manifest.unknown_permission",
                format!("empty {field} entry ignored"),
                &path,
            ));
            continue;
        };
        if is_plugin_forbidden_permission(name) || dotterm_profile::is_secret_like(name) {
            diags.push(err_diag(
                "plugin.manifest.forbidden_permission",
                format!(
                    "permission '{name}' touches secret/keychain material and is hard-forbidden for plugins"
                ),
                &path,
            ));
            continue;
        }
        let known = if is_ops {
            is_known_plugin_operation(name)
        } else {
            is_known_plugin_event(name)
        };
        if !known {
            diags.push(warn_diag(
                "plugin.manifest.unknown_permission",
                if is_ops {
                    format!(
                        "unknown plugin operation '{name}' ignored (supported: {})",
                        dotterm_protocol::PLUGIN_OPERATIONS.join(", ")
                    )
                } else {
                    format!(
                        "unknown plugin event '{name}' ignored (supported: {})",
                        dotterm_protocol::PLUGIN_EVENTS.join(", ")
                    )
                },
                &path,
            ));
            continue;
        }
        if !target.iter().any(|existing| existing == name) {
            target.push(name.to_string());
        }
    }
}

fn parse_contributes(raw: Option<&Value>, diags: &mut Vec<PluginDiagnostic>) -> PluginContributions {
    let mut out = PluginContributions::default();
    let Some(raw) = raw else {
        return out;
    };
    if raw.is_null() {
        return out;
    }
    let Some(obj) = raw.as_object() else {
        diags.push(err_diag(
            "plugin.manifest.contributes",
            "contributes must be a mapping",
            "/contributes",
        ));
        return out;
    };
    for key in obj.keys() {
        if !CONTRIBUTION_KEYS.contains(&key.as_str()) {
            out.unknown.push(key.clone());
            diags.push(warn_diag(
                "plugin.manifest.unknown_contribution",
                format!("unknown contribution type '{key}' ignored"),
                &format!("/contributes/{key}"),
            ));
        }
    }

    // actions first so toolbar/status_bar can validate references.
    if let Some(value) = obj.get("actions") {
        if let Some(items) = value.as_array() {
            for (i, item) in items.iter().enumerate() {
                let path = format!("/contributes/actions/{i}");
                let Some(a) = item.as_object() else {
                    diags.push(err_diag(
                        "plugin.manifest.action",
                        "action entry must be a mapping with an id",
                        &path,
                    ));
                    continue;
                };
                if out.actions.len() >= MAX_CONTRIBUTION_ITEMS {
                    diags.push(warn_diag(
                        "plugin.manifest.too_many",
                        format!("more than {MAX_CONTRIBUTION_ITEMS} actions; extra entries ignored"),
                        &path,
                    ));
                    continue;
                }
                for k in a.keys() {
                    if !matches!(k.as_str(), "id" | "label" | "description") {
                        diags.push(warn_diag(
                            "plugin.manifest.unknown_field",
                            format!("unknown action field '{k}' ignored"),
                            &format!("{path}/{k}"),
                        ));
                    }
                }
                let Some(id) = a.get("id").and_then(Value::as_str).map(str::trim) else {
                    diags.push(err_diag(
                        "plugin.manifest.action",
                        "action.id is required",
                        &format!("{path}/id"),
                    ));
                    continue;
                };
                if !is_valid_contribution_id(id) {
                    diags.push(err_diag(
                        "plugin.manifest.action",
                        format!("invalid action id '{id}': expected 1–64 of [A-Za-z0-9._-]"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                if out.actions.iter().any(|x| x.id == id) {
                    diags.push(err_diag(
                        "plugin.manifest.duplicate_action",
                        format!("duplicate action id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                let label = optional_string(a.get("label"), "label", &path, diags);
                let description = optional_string(a.get("description"), "description", &path, diags);
                out.actions.push(PluginActionDecl {
                    id: id.to_string(),
                    label,
                    description,
                });
            }
        } else {
            diags.push(err_diag(
                "plugin.manifest.action",
                "contributes.actions must be a list",
                "/contributes/actions",
            ));
        }
    }

    if let Some(value) = obj.get("toolbar") {
        if let Some(items) = value.as_array() {
            for (i, item) in items.iter().enumerate() {
                let path = format!("/contributes/toolbar/{i}");
                let Some(t) = item.as_object() else {
                    diags.push(err_diag(
                        "plugin.manifest.toolbar",
                        "toolbar entry must be a mapping",
                        &path,
                    ));
                    continue;
                };
                if out.toolbar.len() >= MAX_CONTRIBUTION_ITEMS {
                    diags.push(warn_diag(
                        "plugin.manifest.too_many",
                        format!("more than {MAX_CONTRIBUTION_ITEMS} toolbar items; extra entries ignored"),
                        &path,
                    ));
                    continue;
                }
                for k in t.keys() {
                    if !matches!(
                        k.as_str(),
                        "id" | "label" | "icon" | "location" | "action" | "tooltip"
                    ) {
                        diags.push(warn_diag(
                            "plugin.manifest.unknown_field",
                            format!("unknown toolbar field '{k}' ignored"),
                            &format!("{path}/{k}"),
                        ));
                    }
                }
                let id = req_str_field(t, "id", &path, "plugin.manifest.toolbar", diags);
                let label = req_str_field(t, "label", &path, "plugin.manifest.toolbar", diags);
                let action = req_str_field(t, "action", &path, "plugin.manifest.toolbar", diags);
                let (Some(id), Some(label), Some(action)) = (id, label, action) else {
                    continue;
                };
                if !is_valid_contribution_id(&id) {
                    diags.push(err_diag(
                        "plugin.manifest.toolbar",
                        format!("invalid toolbar id '{id}': expected 1–64 of [A-Za-z0-9._-]"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                if !is_valid_contribution_id(&action) {
                    diags.push(err_diag(
                        "plugin.manifest.toolbar",
                        format!("invalid toolbar action id '{action}'"),
                        &format!("{path}/action"),
                    ));
                    continue;
                }
                if out.toolbar.iter().any(|x| x.id == id) {
                    diags.push(err_diag(
                        "plugin.manifest.duplicate_toolbar",
                        format!("duplicate toolbar id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                if !out.actions.iter().any(|a| a.id == action) {
                    diags.push(err_diag(
                        "plugin.manifest.unknown_action",
                        format!("toolbar item '{id}' references undeclared action '{action}'"),
                        &format!("{path}/action"),
                    ));
                    continue;
                }
                let location = match t.get("location") {
                    None | Some(Value::Null) => DEFAULT_TOOLBAR_LOCATION.to_string(),
                    Some(Value::String(s)) if TOOLBAR_LOCATIONS.contains(&s.as_str()) => s.clone(),
                    Some(Value::String(s)) => {
                        diags.push(err_diag(
                            "plugin.manifest.toolbar_location",
                            format!(
                                "unsupported toolbar location '{s}' (supported: {})",
                                TOOLBAR_LOCATIONS.join(", ")
                            ),
                            &format!("{path}/location"),
                        ));
                        continue;
                    }
                    Some(_) => {
                        diags.push(err_diag(
                            "plugin.manifest.toolbar_location",
                            "toolbar location must be a string",
                            &format!("{path}/location"),
                        ));
                        continue;
                    }
                };
                let icon = optional_string(t.get("icon"), "icon", &path, diags);
                let tooltip = optional_string(t.get("tooltip"), "tooltip", &path, diags);
                out.toolbar.push(PluginToolbarDecl {
                    id,
                    label,
                    icon,
                    location,
                    action,
                    tooltip,
                });
            }
        } else {
            diags.push(err_diag(
                "plugin.manifest.toolbar",
                "contributes.toolbar must be a list",
                "/contributes/toolbar",
            ));
        }
    }

    if let Some(value) = effective_contribution(obj, "status_bar", "gui.status_bar", diags) {
        if let Some(items) = value.as_array() {
            for (i, item) in items.iter().enumerate() {
                let path = format!("/contributes/status_bar/{i}");
                let Some(s) = item.as_object() else {
                    diags.push(err_diag(
                        "plugin.manifest.status_bar",
                        "status_bar entry must be a mapping",
                        &path,
                    ));
                    continue;
                };
                if out.status_bar.len() >= MAX_CONTRIBUTION_ITEMS {
                    diags.push(warn_diag(
                        "plugin.manifest.too_many",
                        format!("more than {MAX_CONTRIBUTION_ITEMS} status_bar items; extra entries ignored"),
                        &path,
                    ));
                    continue;
                }
                for k in s.keys() {
                    if !matches!(
                        k.as_str(),
                        "id" | "text" | "icon" | "action" | "slot" | "order" | "kind" | "toggle"
                    ) {
                        diags.push(warn_diag(
                            "plugin.manifest.unknown_field",
                            format!("unknown status_bar field '{k}' ignored"),
                            &format!("{path}/{k}"),
                        ));
                    }
                }
                let Some(id) = s.get("id").and_then(Value::as_str).map(str::trim) else {
                    diags.push(err_diag(
                        "plugin.manifest.status_bar",
                        "status_bar.id is required",
                        &format!("{path}/id"),
                    ));
                    continue;
                };
                if !is_valid_contribution_id(id) {
                    diags.push(err_diag(
                        "plugin.manifest.status_bar",
                        format!("invalid status_bar id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                if out.status_bar.iter().any(|x| x.id == id) {
                    diags.push(err_diag(
                        "plugin.manifest.duplicate_status_bar",
                        format!("duplicate status_bar id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                let slot = match s.get("slot") {
                    None | Some(Value::Null) => dotterm_protocol::STATUS_BAR_SLOT_RIGHT.to_string(),
                    Some(Value::String(v)) if STATUS_BAR_SLOTS.contains(&v.as_str()) => v.clone(),
                    Some(Value::String(v)) => {
                        diags.push(err_diag(
                            "plugin.manifest.status_bar_slot",
                            format!(
                                "unsupported status_bar slot '{v}' (supported: {})",
                                STATUS_BAR_SLOTS.join(", ")
                            ),
                            &format!("{path}/slot"),
                        ));
                        continue;
                    }
                    Some(_) => {
                        diags.push(err_diag(
                            "plugin.manifest.status_bar_slot",
                            "status_bar slot must be a string (left or right)",
                            &format!("{path}/slot"),
                        ));
                        continue;
                    }
                };
                let order = match s.get("order") {
                    None | Some(Value::Null) => 0,
                    Some(Value::Number(n)) => match n.as_i64() {
                        Some(v) if i32::MIN as i64 <= v && v <= i32::MAX as i64 => v as i32,
                        _ => {
                            diags.push(err_diag(
                                "plugin.manifest.status_bar_order",
                                "status_bar order must be a 32-bit integer",
                                &format!("{path}/order"),
                            ));
                            continue;
                        }
                    },
                    Some(_) => {
                        diags.push(err_diag(
                            "plugin.manifest.status_bar_order",
                            "status_bar order must be an integer",
                            &format!("{path}/order"),
                        ));
                        continue;
                    }
                };
                let kind = match s.get("kind") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(v)) if STATUS_BAR_KINDS.contains(&v.as_str()) => {
                        Some(v.clone())
                    }
                    Some(Value::String(v)) => {
                        diags.push(err_diag(
                            "plugin.manifest.status_bar_kind",
                            format!(
                                "unsupported status_bar kind '{v}' (supported: {})",
                                STATUS_BAR_KINDS.join(", ")
                            ),
                            &format!("{path}/kind"),
                        ));
                        continue;
                    }
                    Some(_) => {
                        diags.push(err_diag(
                            "plugin.manifest.status_bar_kind",
                            "status_bar kind must be a string (status, toggle or button)",
                            &format!("{path}/kind"),
                        ));
                        continue;
                    }
                };
                let toggle = optional_string(s.get("toggle"), "toggle", &path, diags);
                if let Some(key) = &toggle {
                    if !is_valid_contribution_id(key) {
                        diags.push(err_diag(
                            "plugin.manifest.status_bar_toggle",
                            format!("invalid status_bar toggle data key '{key}'"),
                            &format!("{path}/toggle"),
                        ));
                        continue;
                    }
                }
                let text = optional_string(s.get("text"), "text", &path, diags);
                let icon = optional_string(s.get("icon"), "icon", &path, diags);
                let action = optional_string(s.get("action"), "action", &path, diags);
                if let Some(action) = &action {
                    if !out.actions.iter().any(|a| &a.id == action) {
                        diags.push(err_diag(
                            "plugin.manifest.unknown_action",
                            format!("status_bar item '{id}' references undeclared action '{action}'"),
                            &format!("{path}/action"),
                        ));
                        continue;
                    }
                }
                out.status_bar.push(PluginStatusBarDecl {
                    id: id.to_string(),
                    text,
                    icon,
                    action,
                    slot,
                    order,
                    kind,
                    toggle,
                });
            }
        } else {
            diags.push(err_diag(
                "plugin.manifest.status_bar",
                "contributes.status_bar must be a list",
                "/contributes/status_bar",
            ));
        }
    }

    if let Some(value) = effective_contribution(obj, "command_bar", "gui.command_bar", diags) {
        if let Some(decl) = parse_command_bar(value, &out.actions, diags) {
            out.command_bar = Some(decl);
        }
    }

    if let Some(value) = obj.get("cli_commands") {
        if let Some(items) = value.as_array() {
            for (i, item) in items.iter().enumerate() {
                let path = format!("/contributes/cli_commands/{i}");
                let Some(map) = item.as_object() else {
                    diags.push(err_diag(
                        "plugin.manifest.cli_command",
                        "cli_commands entries must be mappings with an id",
                        &path,
                    ));
                    continue;
                };
                if out.cli_commands.len() >= MAX_CONTRIBUTION_ITEMS {
                    diags.push(warn_diag(
                        "plugin.manifest.too_many",
                        format!("more than {MAX_CONTRIBUTION_ITEMS} cli_commands; extra entries ignored"),
                        &path,
                    ));
                    continue;
                }
                for k in map.keys() {
                    if !matches!(k.as_str(), "id" | "about") {
                        diags.push(warn_diag(
                            "plugin.manifest.unknown_field",
                            format!("unknown cli_commands field '{k}' ignored"),
                            &format!("{path}/{k}"),
                        ));
                    }
                }
                let Some(id) = map.get("id").and_then(Value::as_str).map(str::trim) else {
                    diags.push(err_diag(
                        "plugin.manifest.cli_command",
                        "cli_commands entry id is required",
                        &format!("{path}/id"),
                    ));
                    continue;
                };
                if !is_valid_contribution_id(id) {
                    diags.push(err_diag(
                        "plugin.manifest.cli_command",
                        format!("invalid cli command id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                if out.cli_commands.iter().any(|x| x.id == id) {
                    diags.push(err_diag(
                        "plugin.manifest.duplicate_cli_command",
                        format!("duplicate cli command id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                let about = optional_string(map.get("about"), "about", &path, diags);
                out.cli_commands.push(PluginCliCommandDecl {
                    id: id.to_string(),
                    about,
                });
            }
        } else {
            diags.push(err_diag(
                "plugin.manifest.cli_command",
                "contributes.cli_commands must be a list",
                "/contributes/cli_commands",
            ));
        }
    }

    if let Some(value) = obj.get("quick_commands") {
        if let Some(items) = value.as_array() {
            for (i, item) in items.iter().enumerate() {
                let path = format!("/contributes/quick_commands/{i}");
                if out.quick_commands.len() >= MAX_CONTRIBUTION_ITEMS {
                    diags.push(warn_diag(
                        "plugin.manifest.too_many",
                        format!("more than {MAX_CONTRIBUTION_ITEMS} quick_commands; extra entries ignored"),
                        &path,
                    ));
                    continue;
                }
                let Some(map) = item.as_object() else {
                    diags.push(err_diag(
                        "plugin.manifest.quick_command",
                        "quick_commands entries must be mappings with an id",
                        &path,
                    ));
                    continue;
                };
                let Some(id) = map.get("id").and_then(Value::as_str).map(str::trim) else {
                    diags.push(err_diag(
                        "plugin.manifest.quick_command",
                        "quick_commands entry id is required",
                        &format!("{path}/id"),
                    ));
                    continue;
                };
                if !is_valid_contribution_id(id) {
                    diags.push(err_diag(
                        "plugin.manifest.quick_command",
                        format!("invalid quick command id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                if out
                    .quick_command_ids()
                    .iter()
                    .any(|existing| existing == id)
                {
                    diags.push(err_diag(
                        "plugin.manifest.duplicate_quick_command",
                        format!("duplicate quick command id '{id}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                out.quick_commands.push(item.clone());
            }
        } else {
            diags.push(err_diag(
                "plugin.manifest.quick_command",
                "contributes.quick_commands must be a list",
                "/contributes/quick_commands",
            ));
        }
    }

    parse_asset_list(obj.get("profiles"), "profiles", false, &mut out.profiles, diags);
    parse_asset_list(obj.get("themes"), "themes", false, &mut out.themes, diags);
    parse_asset_list(obj.get("icons"), "icons", true, &mut out.icons, diags);
    out
}

/// Resolve a contribution key with an optional target-qualified alias
/// (`gui.status_bar` / `gui.command_bar`). Declaring both is an error
/// diagnostic and the canonical key wins.
fn effective_contribution<'a>(
    obj: &'a Map<String, Value>,
    canonical: &str,
    alias: &str,
    diags: &mut Vec<PluginDiagnostic>,
) -> Option<&'a Value> {
    match (obj.get(canonical), obj.get(alias)) {
        (Some(v), Some(_)) => {
            diags.push(err_diag(
                "plugin.manifest.duplicate_contribution",
                format!(
                    "contributes.{canonical} and contributes.{alias} are aliases; declare only one"
                ),
                &format!("/contributes/{alias}"),
            ));
            Some(v)
        }
        (Some(v), None) => Some(v),
        (None, Some(v)) => Some(v),
        (None, None) => None,
    }
}

fn parse_command_bar(
    raw: &Value,
    actions: &[PluginActionDecl],
    diags: &mut Vec<PluginDiagnostic>,
) -> Option<PluginCommandBarDecl> {
    let Some(c) = raw.as_object() else {
        diags.push(err_diag(
            "plugin.manifest.command_bar",
            "contributes.command_bar must be a mapping",
            "/contributes/command_bar",
        ));
        return None;
    };
    for k in c.keys() {
        if !matches!(
            k.as_str(),
            "id" | "placeholder" | "show_input" | "quick_commands" | "data_file"
        ) {
            diags.push(warn_diag(
                "plugin.manifest.unknown_field",
                format!("unknown command_bar field '{k}' ignored"),
                &format!("/contributes/command_bar/{k}"),
            ));
        }
    }
    let id = match c.get("id") {
        Some(Value::String(s)) if is_valid_contribution_id(s.trim()) => s.trim().to_string(),
        Some(Value::String(s)) => {
            diags.push(err_diag(
                "plugin.manifest.command_bar",
                format!("invalid command_bar id '{s}': expected 1–64 of [A-Za-z0-9._-]"),
                "/contributes/command_bar/id",
            ));
            return None;
        }
        _ => {
            diags.push(err_diag(
                "plugin.manifest.command_bar",
                "command_bar.id is required (1–64 of [A-Za-z0-9._-])",
                "/contributes/command_bar/id",
            ));
            return None;
        }
    };
    let placeholder = optional_string(
        c.get("placeholder"),
        "placeholder",
        "/contributes/command_bar",
        diags,
    );
    if let Some(p) = &placeholder {
        if p.chars().count() > MAX_PLACEHOLDER_CHARS {
            diags.push(err_diag(
                "plugin.manifest.command_bar",
                format!("command_bar.placeholder exceeds {MAX_PLACEHOLDER_CHARS} characters"),
                "/contributes/command_bar/placeholder",
            ));
            return None;
        }
    }
    let show_input = match c.get("show_input") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.command_bar",
                "command_bar.show_input must be a boolean",
                "/contributes/command_bar/show_input",
            ));
            return None;
        }
    };
    let data_file = match c.get("data_file") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || !is_safe_relative_path(trimmed) || trimmed.contains('/') {
                diags.push(err_diag(
                    "plugin.manifest.command_bar",
                    "command_bar.data_file must be a plain relative file name inside the plugin data directory",
                    "/contributes/command_bar/data_file",
                ));
                return None;
            }
            Some(trimmed.to_string())
        }
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.command_bar",
                "command_bar.data_file must be a string",
                "/contributes/command_bar/data_file",
            ));
            return None;
        }
    };
    let mut quick_commands: Vec<PluginQuickCommandDecl> = Vec::new();
    match c.get("quick_commands") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                let path = format!("/contributes/command_bar/quick_commands/{i}");
                if quick_commands.len() >= MAX_CONTRIBUTION_ITEMS {
                    diags.push(warn_diag(
                        "plugin.manifest.too_many",
                        format!("more than {MAX_CONTRIBUTION_ITEMS} command_bar.quick_commands; extra entries ignored"),
                        &path,
                    ));
                    continue;
                }
                let Some(map) = item.as_object() else {
                    diags.push(err_diag(
                        "plugin.manifest.command_bar",
                        "command_bar.quick_commands entries must be mappings",
                        &path,
                    ));
                    continue;
                };
                for k in map.keys() {
                    if !matches!(k.as_str(), "id" | "name" | "command" | "description" | "action") {
                        diags.push(warn_diag(
                            "plugin.manifest.unknown_field",
                            format!("unknown quick command field '{k}' ignored"),
                            &format!("{path}/{k}"),
                        ));
                    }
                }
                let Some(qid) = map.get("id").and_then(Value::as_str).map(str::trim) else {
                    diags.push(err_diag(
                        "plugin.manifest.command_bar",
                        "command_bar quick command id is required",
                        &format!("{path}/id"),
                    ));
                    continue;
                };
                if !is_valid_contribution_id(qid) {
                    diags.push(err_diag(
                        "plugin.manifest.command_bar",
                        format!("invalid quick command id '{qid}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                if quick_commands.iter().any(|q| q.id == qid) {
                    diags.push(err_diag(
                        "plugin.manifest.duplicate_quick_command",
                        format!("duplicate quick command id '{qid}'"),
                        &format!("{path}/id"),
                    ));
                    continue;
                }
                let command = match map.get("command").and_then(Value::as_str) {
                    Some(s) if !s.trim().is_empty() => s.to_string(),
                    _ => {
                        diags.push(err_diag(
                            "plugin.manifest.command_bar",
                            "command_bar quick command must have a non-empty command string",
                            &format!("{path}/command"),
                        ));
                        continue;
                    }
                };
                if command.chars().count() > MAX_QUICK_COMMAND_CHARS {
                    diags.push(err_diag(
                        "plugin.manifest.command_bar",
                        format!("quick command exceeds {MAX_QUICK_COMMAND_CHARS} characters"),
                        &format!("{path}/command"),
                    ));
                    continue;
                }
                if let Some(action) = map.get("action").and_then(Value::as_str).map(str::trim) {
                    if !actions.iter().any(|a| a.id == action) {
                        diags.push(err_diag(
                            "plugin.manifest.unknown_action",
                            format!("quick command '{qid}' references undeclared action '{action}'"),
                            &format!("{path}/action"),
                        ));
                        continue;
                    }
                }
                let name = optional_string(map.get("name"), "name", &path, diags);
                let description = optional_string(map.get("description"), "description", &path, diags);
                quick_commands.push(PluginQuickCommandDecl {
                    id: qid.to_string(),
                    name,
                    command,
                    description,
                });
            }
        }
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.command_bar",
                "command_bar.quick_commands must be a list",
                "/contributes/command_bar/quick_commands",
            ));
            return None;
        }
    }
    Some(PluginCommandBarDecl {
        id,
        placeholder,
        show_input,
        quick_commands,
        data_file,
    })
}

fn parse_asset_list(
    raw: Option<&Value>,
    field: &str,
    require_svg: bool,
    target: &mut Vec<String>,
    diags: &mut Vec<PluginDiagnostic>,
) {
    let Some(value) = raw else {
        return;
    };
    let Some(items) = value.as_array() else {
        diags.push(err_diag(
            "plugin.manifest.asset",
            format!("contributes.{field} must be a list"),
            &format!("/contributes/{field}"),
        ));
        return;
    };
    for (i, item) in items.iter().enumerate() {
        let path = format!("/contributes/{field}/{i}");
        let raw_path = if require_svg {
            item.as_str().map(|s| s.trim().to_string())
        } else {
            match item {
                Value::String(s) => Some(s.trim().to_string()),
                Value::Object(map) => map
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string()),
                _ => None,
            }
        };
        let Some(p) = raw_path else {
            diags.push(err_diag(
                "plugin.manifest.asset",
                if require_svg {
                    format!("{field} entries must be relative SVG path strings")
                } else {
                    format!("{field} entries must be relative path strings or {{path: ...}}")
                },
                &path,
            ));
            continue;
        };
        if require_svg && !p.to_ascii_lowercase().ends_with(".svg") {
            diags.push(err_diag(
                "plugin.manifest.icon",
                format!("icon asset '{p}' must be an .svg file"),
                &path,
            ));
            continue;
        }
        if !is_safe_relative_path(&p) || p.len() > MAX_ASSET_PATH_LEN {
            diags.push(err_diag(
                "plugin.manifest.unsafe_path",
                format!("asset path '{p}' must be a bounded relative path inside the plugin directory"),
                &path,
            ));
            continue;
        }
        if target.len() >= MAX_CONTRIBUTION_ITEMS {
            diags.push(warn_diag(
                "plugin.manifest.too_many",
                format!("more than {MAX_CONTRIBUTION_ITEMS} {field} entries; extra ignored"),
                &path,
            ));
            continue;
        }
        if !target.iter().any(|x| x == &p) {
            target.push(p);
        }
    }
}

const CONTRIBUTION_KEYS: &[&str] = &[
    "toolbar",
    "actions",
    "status_bar",
    "gui.status_bar",
    "command_bar",
    "gui.command_bar",
    "quick_commands",
    "profiles",
    "themes",
    "icons",
    "cli_commands",
];

fn required_string(obj: &Map<String, Value>, key: &str, diags: &mut Vec<PluginDiagnostic>) -> Option<String> {
    match obj.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::String(_)) => {
            diags.push(err_diag(
                "plugin.manifest.required",
                format!("{key} must not be empty"),
                &format!("/{key}"),
            ));
            None
        }
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.type",
                format!("{key} must be a string"),
                &format!("/{key}"),
            ));
            None
        }
        None => {
            diags.push(err_diag(
                "plugin.manifest.required",
                format!("{key} is required"),
                &format!("/{key}"),
            ));
            None
        }
    }
}

fn req_str_field(
    obj: &Map<String, Value>,
    key: &str,
    base: &str,
    code: &str,
    diags: &mut Vec<PluginDiagnostic>,
) -> Option<String> {
    match obj.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::String(_)) => {
            diags.push(err_diag(code, format!("{key} must not be empty"), &format!("{base}/{key}")));
            None
        }
        Some(_) => {
            diags.push(err_diag(code, format!("{key} must be a string"), &format!("{base}/{key}")));
            None
        }
        None => {
            diags.push(err_diag(code, format!("{key} is required"), &format!("{base}/{key}")));
            None
        }
    }
}

fn optional_string(
    raw: Option<&Value>,
    field: &str,
    base: &str,
    diags: &mut Vec<PluginDiagnostic>,
) -> Option<String> {
    match raw {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Some(_) => {
            diags.push(warn_diag(
                "plugin.manifest.unknown_field",
                format!("{field} must be a string; ignored"),
                &format!("{base}/{field}"),
            ));
            None
        }
    }
}

fn string_list_or_diag(
    raw: Option<&Value>,
    field: &str,
    path: &str,
    diags: &mut Vec<PluginDiagnostic>,
) -> Vec<String> {
    match raw {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for (i, item) in items.iter().enumerate() {
                match item {
                    Value::String(s) => out.push(s.clone()),
                    _ => diags.push(err_diag(
                        "plugin.manifest.runtime_command",
                        format!("runtime.{field} entries must be strings"),
                        &format!("{path}/{i}"),
                    )),
                }
            }
            out
        }
        Some(_) => {
            diags.push(err_diag(
                "plugin.manifest.runtime_command",
                format!("runtime.{field} must be a list of strings"),
                path,
            ));
            Vec::new()
        }
    }
}

fn is_valid_version(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        && raw.len() <= 32
}

/// Lexically safe relative path inside a plugin directory: non-empty, no
/// absolute/drive prefix, no `.`/`..`/root components, forward slashes only
/// after normalisation, bounded length.
pub fn is_safe_relative_path(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > MAX_ASSET_PATH_LEN || raw.contains('\0') {
        return false;
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return false;
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') {
        return false;
    }
    // Reject Windows drive prefixes (`C:`), UNC and alternate data streams.
    if normalized.contains(':') {
        return false;
    }
    let mut depth = 0usize;
    for part in normalized.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        depth += 1;
        if depth > 12 {
            return false;
        }
    }
    true
}

fn err_diag(code: &str, message: impl Into<String>, path: &str) -> PluginDiagnostic {
    PluginDiagnostic {
        severity: "error".into(),
        code: code.into(),
        message: message.into(),
        path: path.into(),
    }
}

fn warn_diag(code: &str, message: impl Into<String>, path: &str) -> PluginDiagnostic {
    PluginDiagnostic {
        severity: "warning".into(),
        code: code.into(),
        message: message.into(),
        path: path.into(),
    }
}

/// Convert a raw YAML mapping to `BTreeMap<String, String>` for action args-ish
/// helpers (used by tests and config tools).
pub fn string_map(value: &Value) -> BTreeMap<String, String> {
    value
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}
