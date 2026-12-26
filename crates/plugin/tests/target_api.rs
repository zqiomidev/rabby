use std::collections::BTreeMap;
use std::sync::Arc;

use dotterm_plugin::{
    parse_manifest, BuiltinPluginSpec, CliPlugin, CliPluginOutput, CliPluginRegistry,
    CoreExtensions, CorePlugin, GuiPlugin, GuiPluginRegistry,
    PluginActionOutcome, PluginActionRequest, PluginManifest, PluginTarget, SessionLogOpenRequest,
    SessionLogProvider, TargetError,
};

fn builtin_yaml(id: &str, targets: &str, body: &str) -> String {
    format!(
        "schema_version: 1\napi_version: \"1\"\nid: {id}\nname: Test\nversion: 1.0.0\nkind: builtin\ntargets: [{targets}]\n{body}"
    )
}

fn manifest(id: &str, targets: &str, body: &str) -> PluginManifest {
    let yaml = builtin_yaml(id, targets, body);
    let report = parse_manifest(&yaml);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    report.manifest.unwrap()
}

struct DummyGui {
    manifest: PluginManifest,
}

impl GuiPlugin for DummyGui {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn handle_action(
        &self,
        action_id: &str,
        request: &PluginActionRequest,
    ) -> Result<PluginActionOutcome, TargetError> {
        match action_id {
            "toggle" => Ok(PluginActionOutcome::ok(Some(serde_json::json!({
                "visible": !request.args.get("current").map(|v| v == "true").unwrap_or(false)
            })))),
            "fail" => Ok(PluginActionOutcome::failed("nope")),
            _ => Ok(PluginActionOutcome::ok(None)),
        }
    }
}

#[test]
fn gui_registry_sorts_status_bar_routes_actions_and_returns_data() {
    let bar = manifest(
        "com.example.bar",
        "gui",
        r#"contributes:
  actions:
    - id: toggle
      label: Toggle
    - id: fail
      label: Fail
  gui.command_bar:
    id: command-bar
    placeholder: 输入命令
    show_input: true
    data_file: quick.json
    quick_commands:
      - { id: clear, name: 清屏, command: clear }
  gui.status_bar:
    - id: bar-toggle
      icon: terminal
      action: toggle
      slot: right
      order: 30
      kind: toggle
      toggle: visible
"#,
    );
    let other = manifest(
        "com.example.other",
        "gui",
        r#"contributes:
  actions:
    - id: left
      label: Left
  status_bar:
    - id: left-seg
      icon: terminal
      action: left
      slot: left
      order: 10
      kind: button
    - id: right-late
      icon: terminal
      action: left
      slot: right
      order: 90
"#,
    );
    let mut registry = GuiPluginRegistry::new();
    registry
        .register(Arc::new(DummyGui { manifest: bar }))
        .unwrap();
    registry
        .register(Arc::new(DummyGui { manifest: other }))
        .unwrap();
    // Duplicate registration rejected.
    let dup = manifest("com.example.bar", "gui", "");
    assert!(registry.register(Arc::new(DummyGui { manifest: dup })).is_err());

    // Contributions are enabled-only and sorted deterministically by id.
    let contributions = registry.contributions();
    assert_eq!(contributions.len(), 2);
    assert_eq!(contributions[0].plugin_id, "com.example.bar");
    assert_eq!(contributions[1].plugin_id, "com.example.other");
    assert_eq!(contributions[0].kind, dotterm_protocol::PluginKind::Builtin);

    let cb = registry.command_bar().expect("command bar");
    assert_eq!(cb.0, "com.example.bar");
    assert_eq!(cb.1.id, "command-bar");
    assert!(cb.1.show_input);
    assert_eq!(cb.1.data_file.as_deref(), Some("quick.json"));
    assert_eq!(cb.1.quick_commands[0].command, "clear");

    let entries = registry.status_bar();
    let ids: Vec<&str> = entries.iter().map(|e| e.item.id.as_str()).collect();
    // left slot first; within right slot ascending order.
    assert_eq!(ids, vec!["left-seg", "bar-toggle", "right-late"]);
    assert_eq!(entries[1].plugin_id, "com.example.bar");
    assert_eq!(entries[1].item.slot, "right");
    assert_eq!(entries[1].item.order, 30);
    assert_eq!(entries[1].item.kind.as_deref(), Some("toggle"));
    assert_eq!(entries[1].item.toggle.as_deref(), Some("visible"));

    // In-process action routing with structured result data.
    let mut args = BTreeMap::new();
    args.insert("current".to_string(), "false".to_string());
    let outcome = registry
        .dispatch_action(
            "com.example.bar",
            "toggle",
            &PluginActionRequest {
                session_id: None,
                args,
                payload: None,
            },
        )
        .unwrap();
    assert!(outcome.ok);
    assert_eq!(outcome.data, Some(serde_json::json!({"visible": true})));

    let failed = registry
        .dispatch_action(
            "com.example.bar",
            "fail",
            &PluginActionRequest::default(),
        )
        .unwrap_err();
    assert_eq!(failed.code, "plugin_action_failed");
    let unknown = registry
        .dispatch_action(
            "com.example.bar",
            "missing",
            &PluginActionRequest::default(),
        )
        .unwrap_err();
    assert_eq!(unknown.code, "plugin_action_unknown");
    let missing = registry
        .dispatch_action(
            "com.example.none",
            "toggle",
            &PluginActionRequest::default(),
        )
        .unwrap_err();
    assert_eq!(missing.code, "plugin_not_found");
    // Target must include gui.
    let core_only = manifest("com.example.core", "core", "");
    registry
        .register(Arc::new(DummyGui { manifest: core_only }))
        .unwrap();
    let wrong_target = registry
        .dispatch_action(
            "com.example.core",
            "anything",
            &PluginActionRequest::default(),
        )
        .unwrap_err();
    assert_eq!(wrong_target.code, "plugin_action_unknown");

    // Disabling hides contributions and rejects actions.
    registry.set_enabled("com.example.bar", false);
    assert!(!registry.is_enabled("com.example.bar"));
    assert!(registry.command_bar().is_none());
    let entries = registry.status_bar();
    let ids: Vec<&str> = entries.iter().map(|e| e.item.id.as_str()).collect();
    assert_eq!(ids, vec!["left-seg", "right-late"]);
    let disabled = registry
        .dispatch_action(
            "com.example.bar",
            "toggle",
            &PluginActionRequest::default(),
        )
        .unwrap_err();
    assert_eq!(disabled.code, "plugin_disabled");
}

struct DummyCli {
    manifest: PluginManifest,
}

impl CliPlugin for DummyCli {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn supports_command(&self, command: &str) -> bool {
        command == "sample"
    }

    fn run(&self, command: &str, args: &[String]) -> Result<CliPluginOutput, TargetError> {
        if command != "sample" {
            return Err(TargetError::invalid_argument("unknown command"));
        }
        Ok(CliPluginOutput::new(
            "sample",
            serde_json::json!({"args": args}),
        ))
    }
}

#[test]
fn cli_registry_registers_resolves_and_honors_enablement() {
    let m = manifest(
        "com.example.cli",
        "cli",
        "contributes:\n  cli_commands:\n    - { id: sample, about: Sample command }\n",
    );
    let mut registry = CliPluginRegistry::new();
    registry
        .register(Arc::new(DummyCli { manifest: m }))
        .unwrap();
    assert_eq!(registry.command_names(), vec!["sample"]);
    let plugin = registry.plugin_for_command("sample").unwrap();
    assert_eq!(plugin.manifest().id, "com.example.cli");
    let out = plugin.run("sample", &["--x".to_string()]).unwrap();
    assert_eq!(out.result, "sample");
    assert_eq!(out.data["args"][0], "--x");
    assert!(registry.plugin_for_command("missing").is_none());
    assert!(registry.manifest_for_command("missing").is_none());

    registry.set_enabled("com.example.cli", false);
    assert!(registry.plugin_for_command("sample").is_none());
    // Disabled plugins remain discoverable for a stable plugin_disabled error.
    assert_eq!(
        registry.manifest_for_command("sample").unwrap().id,
        "com.example.cli"
    );
    assert!(registry.command_names().is_empty());
}

struct DummyCore;

impl CorePlugin for DummyCore {
    fn manifest(&self) -> &PluginManifest {
        unimplemented!("not needed for registration test")
    }

    fn register(&self, extensions: &mut CoreExtensions) -> Result<(), TargetError> {
        extensions.register_log_sink(Arc::new(DummyProvider));
        Ok(())
    }
}

struct DummyProvider;

impl SessionLogProvider for DummyProvider {
    fn plugin_id(&self) -> &str {
        "com.example.core"
    }

    fn open_session_log(
        &self,
        _request: &SessionLogOpenRequest,
    ) -> Result<Box<dyn dotterm_logging::SessionLogTarget>, TargetError> {
        Err(TargetError::new("session_log_error", "dummy"))
    }
}

#[test]
fn core_extensions_register_and_lookup_log_sink_provider() {
    let mut ext = CoreExtensions::new();
    DummyCore.register(&mut ext).unwrap();
    assert!(ext.log_sink("com.example.core").is_some());
    assert!(ext.log_sink("missing").is_none());
    assert_eq!(ext.log_sink_providers().len(), 1);
    // Re-registering replaces the previous provider for the same id.
    DummyCore.register(&mut ext).unwrap();
    assert_eq!(ext.log_sink_providers().len(), 1);
    let provider = ext.log_sink("com.example.core").unwrap();
    let err = provider
        .open_session_log(&SessionLogOpenRequest {
            session_id: "s-1".into(),
            profile_id: "p".into(),
            config: dotterm_logging::ResolvedSessionLog {
                enabled: true,
                input: false,
                output: true,
                format: dotterm_logging::SessionLogFormat::Raw,
                timestamps: true,
                dir: None,
                timezone: dotterm_logging::Timezone::Local,
                rotation: dotterm_logging::ResolvedRotation {
                    schedule: dotterm_logging::RotationSchedule::None,
                    max_size_mb: 1,
                    max_files: 1,
                    max_age_days: 0,
                    compress: false,
                },
            },
        })
        .err()
        .unwrap();
    assert_eq!(err.code, "session_log_error");
}

#[test]
fn builtin_spec_parse_enforces_builtin_kind_targets_and_data_dir() {
    let spec = BuiltinPluginSpec::parse(&builtin_yaml(
        "com.example.builtin",
        "core, cli",
        "contributes:\n  cli_commands:\n    - id: x\n",
    ))
    .unwrap();
    assert_eq!(spec.id(), "com.example.builtin");
    assert!(spec.manifest.is_builtin());
    assert_eq!(
        spec.manifest.targets,
        vec![PluginTarget::Core, PluginTarget::Cli]
    );
    assert!(!spec.digest.is_empty());

    // External manifest cannot be parsed as a builtin spec.
    let external = "schema_version: 1\napi_version: \"1\"\nid: com.example.ext\nname: Ext\nversion: 1.0.0\nruntime:\n  type: executable\n  command: [\"bin/x\"]\n";
    assert!(BuiltinPluginSpec::parse(external).is_err());
    // Builtin without targets fails.
    let no_targets = builtin_yaml("com.example.notarget", "", "");
    assert!(BuiltinPluginSpec::parse(&no_targets).is_err());

    // Plugin data dir helper rejects unsafe ids.
    let err = dotterm_plugin::plugin_data_dir("../escape").unwrap_err();
    assert_eq!(err.code, "invalid_argument");
    let ok = dotterm_plugin::plugin_data_dir("com.dotterm.builtin.command-bar").unwrap();
    assert!(ok.ends_with("com.dotterm.builtin.command-bar"));
}
