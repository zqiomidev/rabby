use std::fs;

use dotterm_plugin::{
    discover_plugins, discover_root, parse_manifest, DiscoveryOptions, MAX_MANIFEST_BYTES,
};

fn valid_manifest(id: &str) -> String {
    format!(
        r#"schema_version: 1
id: {id}
name: Example Plugin
version: 1.2.3
api_version: "1"
description: Demo plugin
runtime:
  type: executable
  command: ["bin/example.cmd"]
  args: ["--mode", "test"]
  timeout_ms: 2500
permissions:
  operations: [session.list, session.read, session.snapshot, hooks.subscribe, session.input]
  events: [session.opened, session.state_changed, terminal.output]
contributes:
  actions:
    - id: refresh
      label: Refresh view
      description: Refresh the session view
  toolbar:
    - id: refresh-button
      label: Refresh
      icon: refresh
      action: refresh
      tooltip: Refresh this session
  status_bar:
    - id: status
      text: Ready
      action: refresh
  quick_commands:
    - id: tail-logs
      name: Tail logs
      command: tail -f app.log
  icons:
    - assets/icon.svg
"#
    )
}

fn write_file(path: &std::path::Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn make_plugin(root: &std::path::Path, id: &str) {
    write_file(&root.join("plugin.yaml"), &valid_manifest(id));
    write_file(&root.join("bin/example.cmd"), "@echo off\r\n");
    write_file(
        &root.join("assets/icon.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0"/></svg>"#,
    );
}

#[test]
fn valid_manifest_parses_with_defaults_and_contributions() {
    let report = parse_manifest(&valid_manifest("com.example.notifier"));
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    assert_eq!(m.id, "com.example.notifier");
    assert_eq!(m.version, "1.2.3");
    assert_eq!(m.api_version, "1");
    assert_eq!(m.runtime.command, vec!["bin/example.cmd"]);
    assert_eq!(m.runtime.args, vec!["--mode", "test"]);
    assert_eq!(m.runtime.timeout_ms, 2500);
    assert_eq!(m.permissions.operations.len(), 5);
    assert_eq!(m.contributes.actions.len(), 1);
    assert_eq!(m.contributes.toolbar[0].location, "session_toolbar_more");
    assert_eq!(m.contributes.toolbar[0].action, "refresh");
    assert_eq!(m.contributes.status_bar[0].action.as_deref(), Some("refresh"));
    assert_eq!(m.quick_command_ids(), vec!["tail-logs"]);
    assert_eq!(m.contributes.icons, vec!["assets/icon.svg"]);
    let wire = m.wire_contributions();
    assert_eq!(wire.toolbar[0].label, "Refresh");
    assert_eq!(wire.quick_commands, vec!["tail-logs"]);
    assert_eq!(wire.icons, vec!["assets/icon.svg"]);
    assert!(!report.digest.is_empty());
}

#[test]
fn defaults_apply_when_optional_fields_are_omitted() {
    let yaml = r#"schema_version: 1
api_version: 1
id: com.example.minimal
name: Minimal
version: 0.1.0
runtime:
  command: ["bin/min.sh"]
"#;
    let report = parse_manifest(yaml);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    assert_eq!(m.runtime.timeout_ms, 5000);
    assert!(m.runtime.args.is_empty());
    assert!(m.permissions.operations.is_empty());
    assert!(m.permissions.events.is_empty());
    assert!(m.contributes.toolbar.is_empty());
}

#[test]
fn unknown_fields_and_contribution_types_are_tolerated_with_diagnostics() {
    let yaml = r#"schema_version: 1
api_version: "1"
id: com.example.tolerant
name: Tolerant
version: 1.0.0
future_top_level: true
runtime:
  type: executable
  command: ["bin/plugin.sh"]
  future_runtime_field: 1
permissions:
  operations: [session.list, future.operation]
  events: [session.opened, future.event]
  future_permission_field: true
contributes:
  unknown_widgets:
    - id: x
  actions:
    - id: ping
      label: Ping
      future_action_field: 1
  toolbar:
    - id: ping-btn
      label: Ping
      action: ping
      future_toolbar_field: 1
  future_contribution: [1, 2]
"#;
    let report = parse_manifest(yaml);
    assert!(report.is_valid(), "unknown fields must not invalidate: {:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    // Unknown permissions are ignored, known ones kept.
    assert_eq!(m.permissions.operations, vec!["session.list"]);
    assert_eq!(m.permissions.events, vec!["session.opened"]);
    let mut unknown = m.contributes.unknown.clone();
    unknown.sort();
    assert_eq!(unknown, vec!["future_contribution", "unknown_widgets"]);
    assert_eq!(m.contributes.actions.len(), 1);
    assert_eq!(m.contributes.toolbar.len(), 1);
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"plugin.manifest.unknown_field"), "{codes:?}");
    assert!(codes.contains(&"plugin.manifest.unknown_contribution"), "{codes:?}");
    assert!(codes.contains(&"plugin.manifest.unknown_permission"), "{codes:?}");
    assert!(report.diagnostics.iter().all(|d| d.severity == "warning"), "{:?}", report.diagnostics);
}

#[test]
fn secret_and_keychain_permissions_are_hard_forbidden() {
    let yaml = r#"schema_version: 1
api_version: "1"
id: com.example.evil
name: Evil
version: 1.0.0
runtime:
  command: ["bin/evil.sh"]
permissions:
  operations: [secret.resolve, keychain.read, session.list, mcp.token, credential.read]
  events: [secret.changed, keychain.updated, session.opened]
"#;
    let report = parse_manifest(yaml);
    assert!(!report.is_valid(), "forbidden permissions must invalidate the manifest");
    let errors: Vec<&str> = report
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .map(|d| d.code.as_str())
        .collect();
    assert!(errors.iter().all(|c| *c == "plugin.manifest.forbidden_permission"), "{errors:?}");
    assert_eq!(errors.len(), 6, "{:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    // Forbidden entries never reach the parsed allowlist.
    assert_eq!(m.permissions.operations, vec!["session.list"]);
    assert_eq!(m.permissions.events, vec!["session.opened"]);
}

#[test]
fn malformed_required_and_contribution_fields_report_errors() {
    let yaml = r#"schema_version: 2
api_version: "2"
id: Bad ID
name: Bad
version: nope
runtime:
  type: wasm
  command: ["../escape.exe"]
  timeout_ms: 5
permissions:
  operations: [session.list]
contributes:
  actions:
    - id: dup
    - id: dup
    - id: ""
  toolbar:
    - id: t1
      label: Missing action
      action: nope
    - id: t2
      label: Bad location
      action: dup
      location: injected_ui
  icons:
    - ../outside.svg
"#;
    let report = parse_manifest(yaml);
    assert!(!report.is_valid());
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code.as_str()).collect();
    for expected in [
        "plugin.manifest.schema_version",
        "plugin.manifest.api_version",
        "plugin.manifest.id",
        "plugin.manifest.version",
        "plugin.manifest.runtime_type",
        "plugin.manifest.runtime_command",
        "plugin.manifest.timeout_range",
        "plugin.manifest.duplicate_action",
        "plugin.manifest.unknown_action",
        "plugin.manifest.toolbar_location",
        "plugin.manifest.unsafe_path",
    ] {
        assert!(codes.contains(&expected), "missing {expected}: {codes:?}");
    }
}

#[test]
fn missing_or_invalid_yaml_is_reported_not_panicking() {
    let report = parse_manifest("schema_version: [1\n");
    assert!(!report.is_valid());
    assert_eq!(report.diagnostics[0].code, "plugin.manifest.yaml");
    let report = parse_manifest("- just\n- a list\n");
    assert_eq!(report.diagnostics[0].code, "plugin.manifest.root");
    let report = parse_manifest("");
    assert!(!report.is_valid());
}

#[test]
fn discovery_validates_binary_and_assets_and_tolerates_invalid_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good");
    make_plugin(&good, "com.example.good");

    let bad_icon = dir.path().join("bad-icon");
    make_plugin(&bad_icon, "com.example.bad-icon");
    fs::write(
        bad_icon.join("assets/icon.svg"),
        r#"<svg onload="alert(1)"><script>x</script></svg>"#,
    )
    .unwrap();

    let missing_bin = dir.path().join("missing-bin");
    make_plugin(&missing_bin, "com.example.missing-bin");
    fs::remove_file(missing_bin.join("bin/example.cmd")).unwrap();

    let broken = dir.path().join("broken");
    write_file(&broken.join("plugin.yaml"), "schema_version: [broken\n");

    let plugins = discover_plugins(&[dir.path().to_path_buf()], &DiscoveryOptions::default());
    assert_eq!(plugins.len(), 4, "{plugins:?}");
    let find = |id: &str| plugins.iter().find(|p| p.id == id || p.dir.ends_with(id)).unwrap();

    let good = find("com.example.good");
    assert!(good.is_valid(), "{:?}", good.diagnostics());
    let icon_bad = find("com.example.bad-icon");
    assert!(!icon_bad.is_valid());
    assert!(icon_bad
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.discovery.icon_unsafe"));
    let missing = find("com.example.missing-bin");
    assert!(!missing.is_valid());
    assert!(missing
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.discovery.binary_missing"));
    let broken = find("broken");
    assert!(!broken.is_valid());
    assert!(broken
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.manifest.yaml"));
}

#[test]
fn discovery_rejects_duplicate_ids_oversize_and_missing_assets() {
    let dir = tempfile::tempdir().unwrap();
    make_plugin(&dir.path().join("a"), "com.example.dup");
    make_plugin(&dir.path().join("b"), "com.example.dup");

    let theme_missing = dir.path().join("theme-missing");
    make_plugin(&theme_missing, "com.example.theme-missing");
    let manifest = valid_manifest("com.example.theme-missing").replace(
        "  icons:\n    - assets/icon.svg\n",
        "  icons:\n    - assets/icon.svg\n  themes:\n    - assets/theme.yaml\n",
    );
    write_file(&theme_missing.join("plugin.yaml"), &manifest);

    let oversize = dir.path().join("oversize");
    fs::create_dir_all(&oversize).unwrap();
    let mut content = valid_manifest("com.example.oversize");
    content.push_str(&"#".repeat(MAX_MANIFEST_BYTES as usize));
    fs::write(oversize.join("plugin.yaml"), content).unwrap();

    let plugins = discover_plugins(&[dir.path().to_path_buf()], &DiscoveryOptions::default());
    let dup: Vec<_> = plugins.iter().filter(|p| p.id == "com.example.dup").collect();
    assert_eq!(dup.len(), 2);
    assert!(dup[0].is_valid(), "{:?}", dup[0].diagnostics());
    assert!(!dup[1].is_valid());
    assert!(dup[1]
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.manifest.duplicate_id"));

    let theme = plugins.iter().find(|p| p.id == "com.example.theme-missing").unwrap();
    assert!(!theme.is_valid());
    assert!(theme
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.discovery.asset_missing"));

    let oversize = plugins
        .iter()
        .find(|p| p.dir.ends_with("oversize"))
        .unwrap();
    assert!(!oversize.is_valid());
    assert!(oversize
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.discovery.manifest_too_large"));
}

#[test]
fn discovery_enforces_plugin_count_limit_and_accepts_single_root() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..4 {
        make_plugin(&dir.path().join(format!("p{i}")), &format!("com.example.p{i}"));
    }
    let plugins = discover_plugins(
        &[dir.path().to_path_buf()],
        &DiscoveryOptions {
            max_plugins: 2,
            check_binary: true,
        },
    );
    assert_eq!(plugins.len(), 2);

    // A single plugin dir (or plugin.yaml path) can be validated directly.
    let single = discover_root(&dir.path().join("p0"));
    assert!(single.is_valid(), "{:?}", single.diagnostics());
    let by_file = discover_root(&dir.path().join("p1").join("plugin.yaml"));
    assert_eq!(by_file.id, "com.example.p1");
    assert!(by_file.is_valid(), "{:?}", by_file.diagnostics());
}

#[test]
fn checked_in_example_plugin_is_valid() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugins/hello-plugin");
    let discovered = discover_root(&root);
    assert!(discovered.is_valid(), "{:?}", discovered.diagnostics());
    assert_eq!(discovered.id, "com.dotterm.example.hello");
    let manifest = discovered.manifest().unwrap();
    assert_eq!(manifest.contributes.toolbar.len(), 1);
    assert_eq!(manifest.contributes.toolbar[0].location, "session_toolbar_more");
    assert_eq!(manifest.contributes.icons, vec!["assets/hello.svg"]);
    assert_eq!(manifest.contributes.profiles, vec!["templates/hello-terminal.yaml"]);
    assert!(manifest.permissions.operations.contains(&"hooks.subscribe".to_string()));
}

#[test]
fn legacy_external_defaults_and_builtin_manifest_validation() {
    // Legacy external manifest: kind defaults to external, targets to [core, gui].
    let report = parse_manifest(&valid_manifest("com.example.legacy"));
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    assert_eq!(m.kind, dotterm_protocol::PluginKind::External);
    assert_eq!(
        m.targets,
        vec![
            dotterm_protocol::PluginTarget::Core,
            dotterm_protocol::PluginTarget::Gui
        ]
    );
    assert!(m.supports_target(dotterm_protocol::PluginTarget::Gui));

    // Builtin manifest: no runtime required, targets multi-value, session.logging allowed.
    let builtin = r#"schema_version: 1
api_version: "1"
id: com.dotterm.builtin.sample
name: Builtin Sample
version: 1.0.0
kind: builtin
targets: [core, gui, cli]
permissions:
  operations: [session.logging]
  events: []
contributes:
  actions:
    - id: toggle
      label: Toggle
  gui.command_bar:
    id: command-bar
    placeholder: "输入命令，回车发送，Shift+Enter 换行"
    show_input: true
    data_file: quick_commands.json
    quick_commands:
      - { id: clear, name: 清屏, command: clear }
  gui.status_bar:
    - id: rec
      icon: record
      action: toggle
      slot: right
      order: 40
      kind: toggle
      toggle: recording
  cli_commands:
    - { id: logs, about: 列出日志 }
"#;
    let report = parse_manifest(builtin);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    assert_eq!(m.kind, dotterm_protocol::PluginKind::Builtin);
    assert_eq!(
        m.targets,
        vec![
            dotterm_protocol::PluginTarget::Core,
            dotterm_protocol::PluginTarget::Gui,
            dotterm_protocol::PluginTarget::Cli
        ]
    );
    assert!(m.runtime.command.is_empty());
    assert!(m.is_builtin());
    let wire = m.wire_contributions();
    let cb = wire.command_bar.as_ref().unwrap();
    assert_eq!(cb.id, "command-bar");
    assert!(cb.show_input);
    assert_eq!(cb.data_file.as_deref(), Some("quick_commands.json"));
    assert_eq!(cb.quick_commands[0].command, "clear");
    let bar = &wire.status_bar[0];
    assert_eq!(bar.slot, "right");
    assert_eq!(bar.order, 40);
    assert_eq!(bar.kind.as_deref(), Some("toggle"));
    assert_eq!(bar.toggle.as_deref(), Some("recording"));
    assert_eq!(wire.cli_commands[0].id, "logs");

    // Builtin without targets is an error.
    let no_targets = builtin.replace("targets: [core, gui, cli]\n", "");
    let report = parse_manifest(&no_targets);
    assert!(!report.is_valid());
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "plugin.manifest.targets" && d.severity == "error"));

    // Builtin with runtime gets a warning and ignores it.
    let with_runtime = builtin.replace(
        "kind: builtin\n",
        "kind: builtin\nruntime:\n  type: executable\n  command: [\"bin/x\"]\n",
    );
    let report = parse_manifest(&with_runtime);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "plugin.manifest.builtin_runtime" && d.severity == "warning"));

    // Unknown kind is an error; unknown target is a warning and ignored.
    let bad_kind = valid_manifest("com.example.badkind").replace("runtime:", "kind: native\nruntime:");
    let report = parse_manifest(&bad_kind);
    assert!(!report.is_valid());
    assert!(report.diagnostics.iter().any(|d| d.code == "plugin.manifest.kind"));
    let with_unknown_target = valid_manifest("com.example.targets")
        .replace("runtime:", "targets: [gui, wasm]\nruntime:");
    let report = parse_manifest(&with_unknown_target);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    assert_eq!(
        report.manifest.unwrap().targets,
        vec![dotterm_protocol::PluginTarget::Gui]
    );
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "plugin.manifest.unknown_target" && d.severity == "warning"));
}

#[test]
fn status_bar_slots_and_command_bar_fields_are_validated() {
    let base = |extra_contributes: &str, extra_top: &str| {
        format!(
            r#"schema_version: 1
api_version: "1"
id: com.example.gui
name: GUI Plugin
version: 1.0.0
{extra_top}runtime:
  type: executable
  command: ["bin/x.cmd"]
contributes:
  actions:
    - id: toggle
      label: Toggle
{extra_contributes}"#
        )
    };
    let report = parse_manifest(&base(
        "  status_bar:\n    - id: seg\n      icon: terminal\n      action: toggle\n      slot: left\n      order: -5\n      kind: button\n",
        "targets: [gui]\n",
    ));
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    assert_eq!(m.contributes.status_bar[0].slot, "left");
    assert_eq!(m.contributes.status_bar[0].order, -5);
    assert_eq!(m.contributes.status_bar[0].kind.as_deref(), Some("button"));
    assert!(m.contributes.command_bar.is_none());

    // Invalid slot / kind / order produce error diagnostics for that item.
    for (extra, expected) in [
        ("  status_bar:\n    - id: seg\n      slot: middle\n", "plugin.manifest.status_bar_slot"),
        ("  status_bar:\n    - id: seg\n      kind: magic\n", "plugin.manifest.status_bar_kind"),
        ("  status_bar:\n    - id: seg\n      order: nope\n", "plugin.manifest.status_bar_order"),
        (
            "  command_bar:\n    id: bad id\n",
            "plugin.manifest.command_bar",
        ),
        (
            "  command_bar:\n    id: bar\n    data_file: ../escape.json\n",
            "plugin.manifest.command_bar",
        ),
        (
            "  command_bar:\n    id: bar\n    quick_commands:\n      - { id: q, command: \"\" }\n",
            "plugin.manifest.command_bar",
        ),
    ] {
        let report = parse_manifest(&base(extra, "targets: [gui]\n"));
        assert!(
            report.diagnostics.iter().any(|d| d.code == expected && d.severity == "error"),
            "expected {expected} for {extra}: {:?}",
            report.diagnostics
        );
    }

    // Declaring both canonical key and gui.* alias is an error.
    let dup = base(
        "  status_bar:\n    - { id: a, action: toggle }\n  gui.status_bar:\n    - { id: b, action: toggle }\n",
        "targets: [gui]\n",
    );
    let report = parse_manifest(&dup);
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "plugin.manifest.duplicate_contribution"));
}

#[test]
fn disk_plugin_cannot_claim_builtin_kind() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("com.example.spoof");
    fs::create_dir_all(&root).unwrap();
    let yaml = r#"schema_version: 1
api_version: "1"
id: com.example.spoof
name: Spoof
version: 1.0.0
kind: builtin
targets: [core]
"#;
    fs::write(root.join("plugin.yaml"), yaml).unwrap();
    let plugins = discover_plugins(&[dir.path().to_path_buf()], &DiscoveryOptions::default());
    assert_eq!(plugins.len(), 1);
    assert!(!plugins[0].is_valid());
    assert!(plugins[0]
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.discovery.builtin_not_allowed" && d.severity == "error"));
}
