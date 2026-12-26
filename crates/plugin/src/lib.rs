//! Dotterm plugin model: `plugin.yaml` manifest parsing/validation, curated
//! permission allowlist, plugin directory discovery and the external-process
//! Plugin Host (docs/10 §6).
//!
//! Layering: this crate does not depend on Core, GPUI or transport adapters.
//! External plugins run as isolated processes; `kind: wasm` plugins are single
//! `.wasm` modules executed inside Core's embedded Wasmtime runtime (see
//! `apps/core/src/wasm_plugins.rs`). Logging and command-bar are native
//! Core/GUI features, not plugins.

pub mod config;
pub mod discover;
pub mod host;
pub mod manifest;
pub mod permissions;

pub use config::{
    is_legacy_builtin_id, patch_global_plugins, parse_plugins_yaml, set_plugin_enabled,
    GlobalPluginEntryUpdate, LEGACY_BUILTIN_IDS,
};
pub use discover::{
    default_plugin_dirs, discover_plugins, discover_root, system_plugin_dir, user_plugin_dir,
    DiscoveredPlugin, DiscoveryOptions,
};
pub use host::{
    ActionOutcome, HostError, PluginHostOptions, PluginProcess, PluginProcessStatus,
};
pub use manifest::{
    parse_manifest, ManifestReport, PluginActionDecl, PluginCliCommandDecl, PluginCommandBarDecl,
    PluginContributions, PluginManifest, PluginPermissions, PluginQuickCommandDecl,
    PluginRuntimeSpec, PluginStatusBarDecl, PluginToolbarDecl, RuntimeKind, WasmRuntimeSpec,
    MANIFEST_FILE, MAX_MANIFEST_BYTES, MAX_PLACEHOLDER_CHARS, MAX_QUICK_COMMAND_CHARS,
    MAX_WASM_BYTES, STATUS_BAR_KINDS, STATUS_BAR_SLOTS,
};
pub use permissions::{
    effective_events, effective_operations, is_event_granted, is_operation_granted, PermissionSet,
};
