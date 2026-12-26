//! Dotterm plugin model: `plugin.yaml` manifest parsing/validation, curated
//! permission allowlist, plugin directory discovery and the external-process
//! Plugin Host (docs/15 §6, §6.4).
//!
//! Layering: this crate does not depend on Core, GPUI or transport adapters.
//! Core owns the plugin registry/state and passes explicit directories; plugins
//! always run as isolated external processes.

pub mod config;
pub mod discover;
pub mod host;
pub mod manifest;
pub mod permissions;
pub mod target;

pub use config::{
    is_builtin_enabled, patch_global_plugins, parse_plugins_yaml, set_plugin_enabled,
    GlobalPluginEntryUpdate,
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
    PluginRuntimeSpec, PluginStatusBarDecl, PluginToolbarDecl, RuntimeKind, MANIFEST_FILE,
    MAX_MANIFEST_BYTES, MAX_PLACEHOLDER_CHARS, MAX_QUICK_COMMAND_CHARS, STATUS_BAR_KINDS,
    STATUS_BAR_SLOTS,
};
pub use permissions::{
    effective_events, effective_operations, is_event_granted, is_operation_granted, PermissionSet,
};
pub use target::{
    ensure_plugin_data_dir, plugin_data_dir, BuiltinPluginSpec, CliPlugin, CliPluginOutput,
    CliPluginRegistry, CoreExtensions, CorePlugin, CorePluginContext, GuiPlugin,
    GuiPluginContribution, GuiPluginRegistry, GuiStatusBarEntry, PluginActionItem,
    PluginActionOutcome, PluginActionRequest, PluginCliCommandItem, PluginKind,
    PluginQuickCommandItem, PluginTarget, PluginToolbarItem, SessionLogOpenRequest,
    SessionLogProvider, TargetError, STATUS_BAR_KIND_BUTTON, STATUS_BAR_KIND_STATUS,
    STATUS_BAR_KIND_TOGGLE,
};
