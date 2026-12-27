use std::fs;

use dotterm_plugin::{
    discover_plugins, discover_root, parse_manifest, DiscoveryOptions, MAX_MANIFEST_BYTES,
};
use sha2::Digest;

fn valid_manifest(id: &str) -> String {
    format!(
        r#"schema_version: 1
id: {id}
name: Example Plugin
version: 1.2.3
api_version: "1"
kind: external
targets: [core, gui]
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
api_version: "1"
id: com.example.minimal
name: Minimal
version: 0.1.0
kind: external
targets: [core]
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
kind: external
targets: [core]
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
kind: external
targets: [core]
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
  type: bogus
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
fn wasm_manifest_limits_fall_back_to_global_defaults_when_omitted() {
    let minimal = r#"schema_version: 1
api_version: "1"
id: com.example.wasm.defaults
name: WASM Defaults
version: 1.0.0
kind: wasm
targets: [core]
runtime:
  type: wasm
  file: plugin.wasm
contributes:
  actions:
    - id: greet
"#;
    let report = parse_manifest(minimal);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let spec = report.manifest.unwrap().runtime.wasm;
    assert!(!spec.timeout_ms_explicit);
    assert!(!spec.max_memory_bytes_explicit);
    assert!(!spec.max_fuel_explicit);
    assert_eq!(spec.timeout_ms, dotterm_profile::DEFAULT_WASM_TIMEOUT_MS);
    assert_eq!(spec.max_memory_bytes, dotterm_profile::DEFAULT_WASM_MAX_MEMORY_BYTES);
    assert_eq!(spec.max_fuel, dotterm_profile::DEFAULT_WASM_MAX_FUEL);

    let defaults = dotterm_profile::GlobalWasmConfig {
        timeout_ms: Some(2500),
        max_memory_bytes: Some(32 * 1024 * 1024),
        max_fuel: Some(123_456_789),
    };
    let resolved = spec.resolved_with(&defaults);
    assert_eq!(resolved.timeout_ms, 2500);
    assert_eq!(resolved.max_memory_bytes, 32 * 1024 * 1024);
    assert_eq!(resolved.max_fuel, 123_456_789);

    // Explicit per-plugin values always win over global defaults.
    let partial = minimal.replace(
        "  file: plugin.wasm",
        "  file: plugin.wasm\n  max_fuel: 100000000",
    );
    let report = parse_manifest(&partial);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let spec = report.manifest.unwrap().runtime.wasm;
    assert!(spec.max_fuel_explicit);
    assert!(!spec.max_memory_bytes_explicit);
    let resolved = spec.resolved_with(&defaults);
    assert_eq!(resolved.timeout_ms, 2500);
    assert_eq!(resolved.max_memory_bytes, 32 * 1024 * 1024);
    assert_eq!(resolved.max_fuel, 100_000_000);

    // Invalid/out-of-range global defaults are ignored (built-in defaults stay).
    let bad = dotterm_profile::GlobalWasmConfig {
        timeout_ms: Some(1),
        max_memory_bytes: Some(1),
        max_fuel: Some(1),
    };
    let resolved = spec.resolved_with(&bad);
    assert_eq!(resolved.timeout_ms, dotterm_profile::DEFAULT_WASM_TIMEOUT_MS);
    assert_eq!(resolved.max_memory_bytes, dotterm_profile::DEFAULT_WASM_MAX_MEMORY_BYTES);
    assert_eq!(resolved.max_fuel, 100_000_000);
}

#[test]
fn external_and_wasm_manifest_validation() {
    // External manifest with explicit kind and targets.
    let report = parse_manifest(&valid_manifest("com.example.external"));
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

    // WASM manifest: Core-only, custom module + sandbox limits, backend actions.
    let wasm_yaml = r#"schema_version: 1
api_version: "1"
id: com.example.wasm
name: WASM Sample
version: 1.0.0
kind: wasm
targets: [core]
runtime:
  type: wasm
  file: plugin.wasm
  timeout_ms: 2000
  max_memory_bytes: 8388608
  max_fuel: 100000000
  sha256: 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
permissions:
  operations: []
  events: []
contributes:
  actions:
    - id: greet
      label: Greet
"#;
    let report = parse_manifest(wasm_yaml);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let m = report.manifest.unwrap();
    assert_eq!(m.kind, dotterm_protocol::PluginKind::Wasm);
    assert!(m.is_wasm());
    assert_eq!(m.targets, vec![dotterm_protocol::PluginTarget::Core]);
    assert_eq!(m.runtime.kind, dotterm_plugin::RuntimeKind::Wasm);
    assert_eq!(m.runtime.wasm.file, "plugin.wasm");
    assert_eq!(m.runtime.wasm.timeout_ms, 2000);
    assert_eq!(m.runtime.wasm.max_memory_bytes, 8 * 1024 * 1024);
    assert_eq!(m.runtime.wasm.max_fuel, 100_000_000);
    assert!(m.runtime.wasm.timeout_ms_explicit);
    assert!(m.runtime.wasm.max_memory_bytes_explicit);
    assert!(m.runtime.wasm.max_fuel_explicit);
    assert!(m.runtime.wasm.sha256.is_some());
    assert_eq!(m.contributes.actions[0].id, "greet");

    // WASM UI contributions are diagnosed and dropped; backend actions remain.
    let with_ui = format!(
        "{wasm_yaml}  toolbar:\n    - {{ id: btn, label: Btn, action: greet }}\n  status_bar:\n    - {{ id: st, action: greet }}\n"
    );
    let report = parse_manifest(&with_ui);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    assert!(report.diagnostics.iter().any(|d| {
        d.code == "plugin.manifest.wasm_ui_contribution" && d.severity == "warning"
    }));
    let m = report.manifest.unwrap();
    assert_eq!(m.contributes.actions.len(), 1);
    assert!(m.contributes.toolbar.is_empty());
    assert!(m.contributes.status_bar.is_empty());

    // WASM unsafe module path / out-of-range limits / bad digest are errors.
    for (needle, replacement, code) in [
        ("file: plugin.wasm", "file: ../escape.wasm", "plugin.manifest.wasm_file"),
        ("timeout_ms: 2000", "timeout_ms: 5", "plugin.manifest.timeout_range"),
        ("max_memory_bytes: 8388608", "max_memory_bytes: 1", "plugin.manifest.wasm_limit"),
        ("max_fuel: 100000000", "max_fuel: 1", "plugin.manifest.wasm_limit"),
        (
            "sha256: 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "sha256: bad",
            "plugin.manifest.wasm_sha256",
        ),
    ] {
        let report = parse_manifest(&wasm_yaml.replace(needle, replacement));
        assert!(!report.is_valid());
        assert!(
            report.diagnostics.iter().any(|d| d.code == code && d.severity == "error"),
            "expected {code} for {replacement}: {:?}",
            report.diagnostics
        );
    }

    // Missing kind/targets, kind: builtin, and unknown kinds are all errors;
    // unknown target is a warning and ignored.
    let no_kind = valid_manifest("com.example.nokind").replace("kind: external\n", "");
    let report = parse_manifest(&no_kind);
    assert!(!report.is_valid());
    assert!(report.diagnostics.iter().any(|d| d.code == "plugin.manifest.kind"));
    let no_targets = valid_manifest("com.example.notargets").replace("targets: [core, gui]\n", "");
    let report = parse_manifest(&no_targets);
    assert!(!report.is_valid());
    assert!(report.diagnostics.iter().any(|d| d.code == "plugin.manifest.targets"));
    let numeric_api = valid_manifest("com.example.numapi").replace("api_version: \"1\"", "api_version: 1");
    let report = parse_manifest(&numeric_api);
    assert!(!report.is_valid());
    assert!(report.diagnostics.iter().any(|d| d.code == "plugin.manifest.api_version"));
    let builtin = valid_manifest("com.example.builtin")
        .replace("kind: external", "kind: builtin");
    let report = parse_manifest(&builtin);
    assert!(!report.is_valid());
    assert!(report.diagnostics.iter().any(|d| d.code == "plugin.manifest.kind"));
    let bad_kind = valid_manifest("com.example.badkind").replace("kind: external", "kind: native");
    let report = parse_manifest(&bad_kind);
    assert!(!report.is_valid());
    assert!(report.diagnostics.iter().any(|d| d.code == "plugin.manifest.kind"));
    let with_unknown_target = valid_manifest("com.example.targets")
        .replace("targets: [core, gui]", "targets: [gui, bogus]");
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
kind: external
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

    // gui.* alias keys are rejected as unknown contribution types.
    let alias = base(
        "  status_bar:\n    - { id: a, action: toggle }\n  gui.status_bar:\n    - { id: b, action: toggle }\n",
        "targets: [gui]\n",
    );
    let report = parse_manifest(&alias);
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == "plugin.manifest.unknown_contribution"));
}

#[test]
fn disk_plugin_cannot_claim_builtin_kind_and_wasm_validates_module() {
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
        .any(|d| d.code == "plugin.manifest.kind" && d.severity == "error"));

    // WASM plugin missing module is invalid with an explicit diagnostic.
    let wasm_root = dir.path().join("com.example.nowasm");
    fs::create_dir_all(&wasm_root).unwrap();
    fs::write(
        wasm_root.join("plugin.yaml"),
        r#"schema_version: 1
api_version: "1"
id: com.example.nowasm
name: NoWasm
version: 1.0.0
kind: wasm
targets: [core]
runtime:
  type: wasm
  file: plugin.wasm
contributes:
  actions:
    - id: greet
"#,
    )
    .unwrap();
    let plugins = discover_plugins(&[dir.path().to_path_buf()], &DiscoveryOptions::default());
    let p = plugins.iter().find(|p| p.id == "com.example.nowasm").unwrap();
    assert!(!p.is_valid());
    assert!(p
        .diagnostics()
        .iter()
        .any(|d| d.code == "plugin.discovery.wasm_missing" && d.severity == "error"));

    // Valid WASM magic + matching digest passes discovery.
    let bytes = b"\0asm\x01\0\0\0extra";
    fs::write(wasm_root.join("plugin.wasm"), bytes).unwrap();
    let digest = format!("{:x}", sha2::Sha256::digest(bytes));
    let yaml = fs::read_to_string(wasm_root.join("plugin.yaml")).unwrap();
    fs::write(
        wasm_root.join("plugin.yaml"),
        yaml.replace("  file: plugin.wasm", &format!("  file: plugin.wasm\n  sha256: {digest}")),
    )
    .unwrap();
    let plugins = discover_plugins(&[dir.path().to_path_buf()], &DiscoveryOptions::default());
    let p = plugins.iter().find(|p| p.id == "com.example.nowasm").unwrap();
    assert!(p.is_valid(), "{:?}", p.diagnostics());
}
