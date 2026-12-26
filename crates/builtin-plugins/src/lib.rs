//! Builtin Dotterm plugins statically compiled into target binaries.
//!
//! These plugins are official, embedded in the product and registered in the
//! Core / GUI / CLI target registries; they are never loaded as dynamic
//! libraries or from plugin directories. Third-party plugins remain external
//! processes managed by the Core Plugin Host.
//!
//! Builtin plugins are enabled by default; setting
//! `plugins.entries.<id>.enabled: false` in `global.yaml` disables them.
//! Their permissions are fixed to the narrow set declared in the embedded
//! manifest (secret/keychain capabilities remain hard-forbidden).

use std::sync::{Arc, OnceLock};

use dotterm_plugin::{
    BuiltinPluginSpec, CliPlugin, CorePlugin, PluginManifest, PluginTarget,
};
use dotterm_profile::GlobalPluginsConfig;
use dotterm_protocol::{PluginCommandBarContribution, PluginKind};

pub mod logging;

/// Builtin logging plugin id.
pub const LOGGING_PLUGIN_ID: &str = "com.dotterm.builtin.logging";
/// Builtin command-bar plugin id.
pub const COMMAND_BAR_PLUGIN_ID: &str = "com.dotterm.builtin.command-bar";
/// User quick-command data file inside the command-bar plugin data directory.
pub const COMMAND_BAR_DATA_FILE: &str = "quick_commands.json";
/// Command-bar action ids (declared in the embedded manifest).
pub const COMMAND_BAR_ACTION_SUBMIT: &str = "submit";
pub const COMMAND_BAR_ACTION_RUN_QUICK_COMMAND: &str = "run-quick-command";
pub const COMMAND_BAR_ACTION_TOGGLE: &str = "toggle";
pub const COMMAND_BAR_ACTION_SAVE_QUICK_COMMANDS: &str = "save-quick-commands";
/// Logging plugin action ids (declared in the embedded manifest).
pub const LOGGING_ACTION_TOGGLE_RECORDING: &str = "toggle-recording";
pub const LOGGING_ACTION_RECORDING_STATUS: &str = "recording-status";

const LOGGING_MANIFEST_YAML: &str = include_str!("../plugins/logging/plugin.yaml");
const COMMAND_BAR_MANIFEST_YAML: &str = include_str!("../plugins/command-bar/plugin.yaml");

fn embedded_specs() -> &'static [BuiltinPluginSpec] {
    static SPECS: OnceLock<Vec<BuiltinPluginSpec>> = OnceLock::new();
    SPECS.get_or_init(|| {
        vec![
            BuiltinPluginSpec::parse(COMMAND_BAR_MANIFEST_YAML)
                .expect("embedded command-bar builtin manifest must be valid"),
            BuiltinPluginSpec::parse(LOGGING_MANIFEST_YAML)
                .expect("embedded logging builtin manifest must be valid"),
        ]
    })
}

/// All builtin plugin specifications (embedded manifests + digests), sorted by
/// plugin id.
pub fn builtin_plugins() -> &'static [BuiltinPluginSpec] {
    embedded_specs()
}

/// Look up a builtin plugin by id.
pub fn spec_for(plugin_id: &str) -> Option<&'static BuiltinPluginSpec> {
    embedded_specs().iter().find(|s| s.id() == plugin_id)
}

/// Look up a builtin manifest by id.
pub fn manifest_for(plugin_id: &str) -> Option<&'static PluginManifest> {
    spec_for(plugin_id).map(|s| &s.manifest)
}

/// Builtin plugins registered for `target`.
pub fn manifests_for_target(target: PluginTarget) -> Vec<&'static PluginManifest> {
    embedded_specs()
        .iter()
        .filter(|s| s.manifest.targets.contains(&target))
        .map(|s| &s.manifest)
        .collect()
}

/// Builtin plugins are enabled by default; only an explicit
/// `plugins.entries.<id>.enabled: false` disables them.
pub fn builtin_plugin_enabled(config: Option<&GlobalPluginsConfig>, plugin_id: &str) -> bool {
    dotterm_plugin::is_builtin_enabled(config, plugin_id)
}

/// Core-target builtin plugin instances, registered by Core at startup.
pub fn builtin_core_plugins() -> Vec<Arc<dyn CorePlugin>> {
    vec![Arc::new(logging::LoggingPlugin::new())]
}

/// CLI-target builtin plugin instances, registered by the CLI at startup.
pub fn builtin_cli_plugins() -> Vec<Arc<dyn CliPlugin>> {
    vec![Arc::new(logging::LoggingCliPlugin::new())]
}

/// Default command-bar contribution (pure data) from the embedded manifest.
pub fn command_bar_contribution() -> Option<PluginCommandBarContribution> {
    manifest_for(COMMAND_BAR_PLUGIN_ID)
        .and_then(|m| m.wire_contributions().command_bar)
}

/// True when `plugin_id` is a known builtin plugin id.
pub fn is_builtin_id(plugin_id: &str) -> bool {
    spec_for(plugin_id).is_some()
}

/// True when a builtin spec targets `target`.
pub fn is_builtin_target(plugin_id: &str, target: PluginTarget) -> bool {
    spec_for(plugin_id)
        .map(|s| s.manifest.targets.contains(&target))
        .unwrap_or(false)
}

/// Kind of a builtin spec (always `builtin`; helper for callers/tests).
pub fn builtin_kind() -> PluginKind {
    PluginKind::Builtin
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_protocol::{PluginTarget, STATUS_BAR_KIND_TOGGLE};

    #[test]
    fn embedded_builtin_manifests_are_valid_and_registered() {
        let specs = builtin_plugins();
        assert_eq!(specs.len(), 2);
        let logging = spec_for(LOGGING_PLUGIN_ID).expect("logging spec");
        assert_eq!(logging.manifest.kind, PluginKind::Builtin);
        assert_eq!(
            logging.manifest.targets,
            vec![PluginTarget::Core, PluginTarget::Gui, PluginTarget::Cli]
        );
        assert!(logging.manifest.runtime.command.is_empty());
        assert_eq!(logging.manifest.permissions.operations, vec!["session.logging"]);
        assert!(!logging.digest.is_empty());

        let bar = spec_for(COMMAND_BAR_PLUGIN_ID).expect("command-bar spec");
        assert_eq!(bar.manifest.kind, PluginKind::Builtin);
        assert_eq!(bar.manifest.targets, vec![PluginTarget::Gui]);
        let cb = bar.manifest.wire_contributions().command_bar.expect("command_bar");
        assert_eq!(cb.id, "command-bar");
        assert!(cb.show_input);
        assert_eq!(cb.data_file.as_deref(), Some(COMMAND_BAR_DATA_FILE));
        assert_eq!(cb.quick_commands.len(), 2);
        assert_eq!(cb.quick_commands[0].id, "clear");

        // Status-bar slots/orders/kinds are declared for both GUI contributions.
        let logging_sb = &logging.manifest.wire_contributions().status_bar[0];
        assert_eq!(logging_sb.slot, "right");
        assert_eq!(logging_sb.order, 40);
        assert_eq!(logging_sb.kind.as_deref(), Some(STATUS_BAR_KIND_TOGGLE));
        assert_eq!(logging_sb.toggle.as_deref(), Some("recording"));
        assert_eq!(logging_sb.action.as_deref(), Some("toggle-recording"));

        let bar_sb = &bar.manifest.wire_contributions().status_bar[0];
        assert_eq!(bar_sb.slot, "right");
        assert_eq!(bar_sb.order, 30);
        assert_eq!(bar_sb.kind.as_deref(), Some(STATUS_BAR_KIND_TOGGLE));
        assert_eq!(bar_sb.toggle.as_deref(), Some("visible"));
        assert_eq!(bar_sb.action.as_deref(), Some("toggle"));

        for target in [PluginTarget::Core, PluginTarget::Gui, PluginTarget::Cli] {
            let ids: Vec<&str> = manifests_for_target(target)
                .into_iter()
                .map(|m| m.id.as_str())
                .collect();
            assert!(ids.contains(&LOGGING_PLUGIN_ID), "{target:?}: {ids:?}");
        }
        assert_eq!(
            manifests_for_target(PluginTarget::Gui)
                .into_iter()
                .filter(|m| m.id == COMMAND_BAR_PLUGIN_ID)
                .count(),
            1
        );
        assert!(manifests_for_target(PluginTarget::Cli)
            .iter()
            .all(|m| m.id != COMMAND_BAR_PLUGIN_ID));
    }

    #[test]
    fn builtin_enablement_defaults_on_and_can_be_disabled() {
        let mut cfg = GlobalPluginsConfig::default();
        assert!(builtin_plugin_enabled(None, LOGGING_PLUGIN_ID));
        assert!(builtin_plugin_enabled(Some(&cfg), LOGGING_PLUGIN_ID));
        cfg.entries.insert(
            LOGGING_PLUGIN_ID.to_string(),
            dotterm_profile::GlobalPluginEntry {
                enabled: false,
                operations: vec![],
                events: vec![],
            },
        );
        assert!(!builtin_plugin_enabled(Some(&cfg), LOGGING_PLUGIN_ID));
        // Other builtins keep their default.
        assert!(builtin_plugin_enabled(Some(&cfg), COMMAND_BAR_PLUGIN_ID));
    }

    #[test]
    fn builtin_targets_and_kind() {
        assert!(is_builtin_id(LOGGING_PLUGIN_ID));
        assert!(!is_builtin_id("com.example.hello"));
        assert!(is_builtin_target(LOGGING_PLUGIN_ID, PluginTarget::Core));
        assert!(is_builtin_target(COMMAND_BAR_PLUGIN_ID, PluginTarget::Gui));
        assert!(!is_builtin_target(COMMAND_BAR_PLUGIN_ID, PluginTarget::Core));
        assert_eq!(builtin_kind(), PluginKind::Builtin);
    }
}
