//! Core plugin / hook integration tests (docs/15 §6.4, §7).
//!
//! Uses isolated temp Profile/plugin directories and in-process CoreState
//! instances (no shared socket, no default state dir), so they are safe to run
//! in parallel with other worktrees.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use dotterm_plugin::PluginHostOptions;
use dotterm_protocol::{
    ClientSource, ConnectionType, Event, HookEvent, LineDelta, GlyphRun, Message, PluginKind,
    PluginRuntimeState, PluginTarget, Request, Response, SessionInfo, SessionState, Target,
    TerminalDelta,
};

use super::*;
use crate::outbox::ClientOutbox;
use crate::plugins::PluginManager;

fn test_script_rel() -> &'static str {
    if cfg!(windows) {
        "bin/example.ps1"
    } else {
        "bin/example.sh"
    }
}

fn test_script() -> &'static str {
    if cfg!(windows) {
        r#"$ErrorActionPreference = 'Stop'
$line = [Console]::In.ReadLine()
if ($null -eq $line) { exit 2 }
$msg = $line | ConvertFrom-Json
if ($msg.type -ne 'hello') { exit 3 }
[Console]::Out.WriteLine('{"type":"ready","plugin_id":"' + $env:DOTTERM_PLUGIN_ID + '"}')
[Console]::Out.Flush()
while (($line = [Console]::In.ReadLine()) -ne $null) {
  $m = $line | ConvertFrom-Json
  if ($m.type -eq 'action') {
    if ($m.action_id -eq 'echo') {
      [Console]::Out.WriteLine('{"type":"action_result","request_id":"' + $m.request_id + '","ok":true,"message":"echo:' + $m.session_id + '"}')
    } elseif ($m.action_id -eq 'data') {
      [Console]::Out.WriteLine('{"type":"action_result","request_id":"' + $m.request_id + '","ok":true,"data":{"visible":false,"count":2}}')
    } elseif ($m.action_id -eq 'crash') {
      exit 7
    } elseif ($m.action_id -eq 'sleep') {
      Start-Sleep -Seconds 30
    }
    [Console]::Out.Flush()
  }
}
"#
    } else {
        r#"#!/bin/sh
read line || exit 2
case "$line" in *'"type":"hello"'*) ;; *) exit 3;; esac
printf '{"type":"ready","plugin_id":"%s"}\n' "$DOTTERM_PLUGIN_ID"
while IFS= read -r line; do
  rid=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"action_id":"echo"'*) printf '{"type":"action_result","request_id":"%s","ok":true,"message":"echo-done"}\n' "$rid";;
    *'"action_id":"data"'*) printf '{"type":"action_result","request_id":"%s","ok":true,"data":{"visible":false,"count":2}}\n' "$rid";;
    *'"action_id":"crash"'*) exit 7;;
    *'"action_id":"sleep"'*) sleep 30;;
  esac
done
"#
    }
}

fn write_plugin(
    base: &Path,
    id: &str,
    timeout_ms: u64,
    ops: &[&str],
    events: &[&str],
    actions: &[&str],
) -> PathBuf {
    let root = base.join(id);
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::write(root.join(test_script_rel()), test_script()).unwrap();
    let mut actions_yaml = String::new();
    for a in actions {
        actions_yaml.push_str(&format!("    - id: {a}\n      label: {a}\n"));
    }
    let actions_section = if actions.is_empty() {
        "  actions: []\n".to_string()
    } else {
        format!("  actions:\n{actions_yaml}")
    };
    let toolbar_yaml = if actions.contains(&"echo") {
        "  toolbar:\n    - id: echo-button\n      label: Echo\n      icon: refresh\n      action: echo\n"
    } else {
        ""
    };
    let yaml = format!(
        "schema_version: 1\napi_version: \"1\"\nid: {id}\nname: Test {id}\nversion: 1.0.0\ndescription: test plugin\nruntime:\n  type: executable\n  command: [\"{}\"]\n  timeout_ms: {timeout_ms}\npermissions:\n  operations: [{}]\n  events: [{}]\ncontributes:\n{actions_section}{toolbar_yaml}",
        test_script_rel(),
        ops.join(", "),
        events.join(", "),
    );
    fs::write(root.join("plugin.yaml"), yaml).unwrap();
    root
}

fn global_with_plugins(entries: &[(&str, bool, &[&str], &[&str])]) -> String {
    let mut s = String::from("schema_version: 1\nid: global\nkind: global\nplugins:\n  entries:\n");
    for (id, enabled, ops, events) in entries {
        s.push_str(&format!(
            "    {id}:\n      enabled: {enabled}\n      operations: [{}]\n      events: [{}]\n",
            ops.join(", "),
            events.join(", ")
        ));
    }
    s
}

async fn core_with_plugins(
    profiles: &[(&str, &str)],
    plugin_dirs: Vec<PathBuf>,
    opts: PluginHostOptions,
    reload: bool,
) -> (tempfile::TempDir, Arc<CoreState>) {
    let dir = tempfile::tempdir().unwrap();
    for (name, content) in profiles {
        fs::write(dir.path().join(name), content).unwrap();
    }
    let store = Arc::new(ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        dotterm_profile_store::ProfileScope::Extra,
    )]));
    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel(256);
    let manager = PluginManager::new(plugin_dirs, opts, None);
    let state = Arc::new(CoreState::new(store, supervisor, events).with_plugins(manager));
    if reload {
        state.reload_plugins().await;
    }
    state.start_hook_forwarder();
    (dir, state)
}

fn fast_plugin_options() -> PluginHostOptions {
    PluginHostOptions {
        max_restarts: 2,
        restart_backoff_ms: 60,
        handshake_timeout_ms: 5_000,
        max_stdout_line_bytes: 64 * 1024,
    }
}

async fn hello_plugin_conn(
    state: &Arc<CoreState>,
    plugin_id: &str,
    outbox: Option<Arc<ClientOutbox>>,
) -> (ClientConnection, Arc<ClientOutbox>, Response) {
    let outbox = outbox.unwrap_or_else(|| Arc::new(ClientOutbox::new(32, Arc::clone(&state.metrics))));
    let mut conn = ClientConnection {
        conn_id: next_connection_id(),
        source: None,
        plugin: None,
        outbox: Some(Arc::clone(&outbox)),
    };
    let (tx, _rx) = mpsc::unbounded_channel();
    let hello = state
        .handle_client(
            0,
            Request::SystemHello {
                client_name: "plugin-test".into(),
                client_source: ClientSource::Plugin,
            },
            &tx,
            &mut conn,
        )
        .await;
    assert!(matches!(hello, Response::Hello { .. }));
    let digest = match state.handle(0, Request::PluginStatus { plugin_id: plugin_id.into() }, &tx).await {
        Response::PluginStatus(s) => s.manifest_digest,
        _ => String::new(),
    };
    let response = state
        .handle_client(
            1,
            Request::PluginHello {
                plugin_id: plugin_id.into(),
                manifest_digest: digest,
                sdk_version: "1.0.0".into(),
                api_version: "1".into(),
            },
            &tx,
            &mut conn,
        )
        .await;
    (conn, outbox, response)
}

async fn call_conn(
    state: &Arc<CoreState>,
    conn: &mut ClientConnection,
    req: Request,
) -> Response {
    let (tx, _rx) = mpsc::unbounded_channel();
    state.handle_client(0, req, &tx, conn).await
}

async fn call(state: &Arc<CoreState>, req: Request) -> Response {
    let (tx, _rx) = mpsc::unbounded_channel();
    state.handle(0, req, &tx).await
}

fn expect_error(response: Response) -> (String, String) {
    match response {
        Response::Error { code, message } => (code, message),
        other => panic!("expected error response, got {other:?}"),
    }
}

async fn wait_plugin_running(state: &Arc<CoreState>, plugin_id: &str) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while tokio::time::Instant::now() < deadline {
        if let Response::PluginStatus(s) =
            call(state, Request::PluginStatus { plugin_id: plugin_id.into() }).await
        {
            if s.state == PluginRuntimeState::Running {
                return true;
            }
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    false
}

async fn next_hook(outbox: &ClientOutbox, timeout: Duration) -> Option<HookEvent> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return None;
        }
        match tokio::time::timeout(deadline - now, outbox.recv()).await {
            Ok(Some(Message::Event(Event::HookEvent(h)))) => return Some(h),
            Ok(Some(_)) => continue,
            _ => return None,
        }
    }
}

async fn drain_hooks(outbox: &ClientOutbox, wait: Duration) -> Vec<HookEvent> {
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(20), outbox.recv()).await {
            Ok(Some(Message::Event(Event::HookEvent(h)))) => out.push(h),
            Ok(Some(_)) => continue,
            _ => {}
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    out
}

fn fake_session(id: &str, profile_id: &str) -> SessionInfo {
    SessionInfo {
        id: id.into(),
        profile_id: profile_id.into(),
        state: SessionState::Connected,
        connection_type: ConnectionType::Local,
        profile_revision: 1,
        recording: false,
    }
}

fn fake_delta(session_id: &str, seq: u64, text: &str) -> TerminalDelta {
    TerminalDelta {
        session_id: session_id.into(),
        seq,
        revision: 1,
        lines: vec![LineDelta {
            row: 0,
            runs: vec![GlyphRun { column: 0, text: text.into(), style: 0 }],
        }],
        cursor_row: 0,
        cursor_column: text.len() as u16,
        styles: Default::default(),
    }
}

// ---------------------------------------------------------------------------
// 1. Manifest/Hello/permissions/audit/secret hard-forbid
// ---------------------------------------------------------------------------

#[tokio::test]
async fn plugin_hello_enforces_grants_audit_and_secret_hard_forbid() {
    let plugin_dir = tempfile::tempdir().unwrap();
    write_plugin(
        plugin_dir.path(),
        "com.example.main",
        3_000,
        &["session.list", "session.read", "session.input", "hooks.subscribe"],
        &["session.opened"],
        &["echo"],
    );
    write_plugin(
        plugin_dir.path(),
        "com.example.limited",
        3_000,
        &["session.list", "session.read", "session.input"],
        &["session.opened"],
        &["echo"],
    );
    write_plugin(
        plugin_dir.path(),
        "com.example.disabled",
        3_000,
        &["session.list"],
        &[],
        &[],
    );
    // Manifest declaring a secret permission is invalid.
    let evil_root = plugin_dir.path().join("com.example.evil");
    fs::create_dir_all(evil_root.join("bin")).unwrap();
    fs::write(evil_root.join(test_script_rel()), test_script()).unwrap();
    fs::write(
        evil_root.join("plugin.yaml"),
        format!(
            "schema_version: 1\napi_version: \"1\"\nid: com.example.evil\nname: Evil\nversion: 1.0.0\nruntime:\n  command: [\"{}\"]\npermissions:\n  operations: [secret.resolve, keychain.read]\n",
            test_script_rel()
        ),
    )
    .unwrap();

    let global = global_with_plugins(&[
        (
            "com.example.main",
            true,
            &["session.list", "session.read", "session.input", "hooks.subscribe"],
            &["session.opened"],
        ),
        ("com.example.limited", true, &["session.list"], &[]),
        ("com.example.disabled", false, &["session.list"], &[]),
        ("com.example.evil", true, &["session.list"], &[]),
    ]);
    let local = "schema_version: 1\nid: local-dev\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\nsecrets:\n  ssh_password: secret://ssh/dev/password\n";
    let (_profiles, state) = core_with_plugins(
        &[("global.yaml", global.as_str()), ("local-dev.yaml", local)],
        vec![plugin_dir.path().to_path_buf()],
        fast_plugin_options(),
        false,
    )
    .await;

    // Non-plugin connection cannot call plugin.hello.
    let mut gui_conn = ClientConnection {
        conn_id: next_connection_id(),
        source: Some(ClientSource::Gui),
        plugin: None,
        outbox: Some(Arc::new(ClientOutbox::new(32, Arc::clone(&state.metrics)))),
    };
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut gui_conn,
            Request::PluginHello {
                plugin_id: "com.example.main".into(),
                manifest_digest: "x".into(),
                sdk_version: "1".into(),
                api_version: "1".into(),
            },
        )
        .await,
    );
    assert_eq!(code, "permission_denied");

    // Plugin source without plugin.hello is denied.
    {
        let mut conn = ClientConnection {
            conn_id: next_connection_id(),
            source: Some(ClientSource::Plugin),
            plugin: None,
            outbox: Some(Arc::new(ClientOutbox::new(32, Arc::clone(&state.metrics)))),
        };
        let (code, _) = expect_error(call_conn(&state, &mut conn, Request::SessionList).await);
        assert_eq!(code, "permission_denied");
    }

    // PluginList surfaces valid + invalid plugins, grants, contributions.
    let plugins = match call(&state, Request::PluginList).await {
        Response::PluginList { plugins } => plugins,
        other => panic!("unexpected: {other:?}"),
    };
    let main = plugins.iter().find(|p| p.id == "com.example.main").unwrap();
    assert!(main.valid && main.enabled);
    // Legacy external manifest without kind/targets stays compatible and
    // defaults to kind=external, targets=[core, gui].
    assert_eq!(main.kind, PluginKind::External);
    assert_eq!(main.targets, vec![PluginTarget::Core, PluginTarget::Gui]);
    assert_eq!(main.effective_operations.len(), 4);
    assert_eq!(main.contributions.toolbar[0].action, "echo");
    // Builtin plugins are listed with kind/targets/contributions even though
    // they are statically compiled (command-bar targets GUI only).
    let builtin_logging = plugins
        .iter()
        .find(|p| p.id == dotterm_builtin_plugins::LOGGING_PLUGIN_ID)
        .expect("builtin logging listed");
    assert_eq!(builtin_logging.kind, PluginKind::Builtin);
    assert_eq!(
        builtin_logging.targets,
        vec![PluginTarget::Core, PluginTarget::Gui, PluginTarget::Cli]
    );
    assert!(builtin_logging.enabled && builtin_logging.valid);
    assert_eq!(builtin_logging.state, PluginRuntimeState::Running);
    assert_eq!(builtin_logging.declared_operations, vec!["session.logging"]);
    assert_eq!(builtin_logging.effective_operations, vec!["session.logging"]);
    assert_eq!(builtin_logging.contributions.status_bar[0].slot, "right");
    let builtin_bar = plugins
        .iter()
        .find(|p| p.id == dotterm_builtin_plugins::COMMAND_BAR_PLUGIN_ID)
        .expect("builtin command-bar listed");
    assert_eq!(builtin_bar.kind, PluginKind::Builtin);
    assert_eq!(builtin_bar.targets, vec![PluginTarget::Gui]);
    assert!(builtin_bar.contributions.command_bar.is_some());
    let limited = plugins.iter().find(|p| p.id == "com.example.limited").unwrap();
    assert_eq!(limited.effective_operations, vec!["session.list"]);
    assert_eq!(limited.effective_events.len(), 0);
    let disabled = plugins.iter().find(|p| p.id == "com.example.disabled").unwrap();
    assert!(!disabled.enabled);
    assert_eq!(disabled.state, PluginRuntimeState::Disabled);
    assert!(disabled.contributions.toolbar.is_empty());
    let evil = plugins.iter().find(|p| p.id == "com.example.evil").unwrap();
    assert!(!evil.valid);
    assert_eq!(evil.state, PluginRuntimeState::Invalid);
    assert!(evil
        .diagnostics
        .iter()
        .any(|d| d.code == "plugin.manifest.forbidden_permission"));
    // Secret values/references from Profiles never appear in plugin status.
    let status_json = serde_json::to_string(&plugins).unwrap();
    assert!(!status_json.contains("SUPERSECRET"));
    assert!(!status_json.contains("secret://"));

    // Digest mismatch -> stable error.
    {
        let outbox = Arc::new(ClientOutbox::new(32, Arc::clone(&state.metrics)));
        let mut conn = ClientConnection {
            conn_id: next_connection_id(),
            source: Some(ClientSource::Plugin),
            plugin: None,
            outbox: Some(outbox),
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let _ = state
            .handle_client(
                0,
                Request::SystemHello { client_name: "p".into(), client_source: ClientSource::Plugin },
                &tx,
                &mut conn,
            )
            .await;
        let (code, _) = expect_error(
            call_conn(
                &state,
                &mut conn,
                Request::PluginHello {
                    plugin_id: "com.example.main".into(),
                    manifest_digest: "wrong".into(),
                    sdk_version: "1.0.0".into(),
                    api_version: "1".into(),
                },
            )
            .await,
        );
        assert_eq!(code, "plugin_digest_mismatch");
        // Wrong API major.
        let digest = main.manifest_digest.clone();
        let (code, _) = expect_error(
            call_conn(
                &state,
                &mut conn,
                Request::PluginHello {
                    plugin_id: "com.example.main".into(),
                    manifest_digest: digest,
                    sdk_version: "1.0.0".into(),
                    api_version: "2".into(),
                },
            )
            .await,
        );
        assert_eq!(code, "plugin_api_incompatible");
    }
    // Disabled plugin cannot hello.
    {
        let (_conn, _outbox, resp) = hello_plugin_conn(&state, "com.example.disabled", None).await;
        let (code, _) = expect_error(resp);
        assert_eq!(code, "plugin_disabled");
    }
    // Invalid manifest (secret permission) cannot hello.
    {
        let (_conn, _outbox, resp) = hello_plugin_conn(&state, "com.example.evil", None).await;
        let (code, _) = expect_error(resp);
        assert_eq!(code, "plugin_invalid");
    }
    // Unknown plugin.
    {
        let (_conn, _outbox, resp) = hello_plugin_conn(&state, "com.example.unknown", None).await;
        let (code, _) = expect_error(resp);
        assert_eq!(code, "plugin_not_found");
    }

    // Bound main plugin: granted session.list works; ungranted profile/plugin ops denied.
    let (mut main_conn, _main_outbox, resp) = hello_plugin_conn(&state, "com.example.main", None).await;
    match resp {
        Response::PluginHello { granted_operations, granted_events, .. } => {
            assert!(granted_operations.contains(&"session.read".to_string()));
            assert_eq!(granted_events, vec!["session.opened"]);
        }
        other => panic!("unexpected hello: {other:?}"),
    }
    assert!(matches!(
        call_conn(&state, &mut main_conn, Request::SessionList).await,
        Response::Sessions(_)
    ));
    for req in [
        Request::ProfileRead { id: "local-dev".into() },
        Request::ProfileSave { id: "local-dev".into(), expected_revision: 0, content: "x".into() },
        Request::PluginList,
        Request::PluginAction {
            plugin_id: "com.example.main".into(),
            action_id: "echo".into(),
            session_id: None,
            args: Default::default(),
        },
        Request::SessionOpen { profile_id: "local-dev".into(), background: true },
        Request::SystemMetrics,
    ] {
        let (code, _) = expect_error(call_conn(&state, &mut main_conn, req).await);
        assert_eq!(code, "permission_denied");
    }

    // Limited plugin declares session.read/session.input but is only granted session.list.
    let (mut limited_conn, _limited_outbox, _) = hello_plugin_conn(&state, "com.example.limited", None).await;
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut limited_conn,
            Request::SessionRead { session_id: "missing".into(), max_lines: None, max_bytes: None, filter: None },
        )
        .await,
    );
    assert_eq!(code, "permission_denied", "ungranted operation must be denied before session lookup");
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut limited_conn,
            Request::SessionInput {
                session_id: "missing".into(),
                target: Target::Session("missing".into()),
                data_base64: BASE64.encode(b"secret-input-value\r"),
                source: ClientSource::Cli,
            },
        )
        .await,
    );
    assert_eq!(code, "permission_denied");

    // Audit records plugin id + operation + outcome and never payloads.
    let status = match call(&state, Request::PluginStatus { plugin_id: "com.example.limited".into() }).await {
        Response::PluginStatus(s) => s,
        other => panic!("unexpected: {other:?}"),
    };
    assert!(status.audit.iter().any(|a| a.operation == "plugin.hello" && a.outcome == "ok"));
    assert!(status.audit.iter().any(|a| a.outcome == "permission_denied"));
    let audit_json = serde_json::to_string(&status.audit).unwrap();
    assert!(!audit_json.contains("secret-input-value"));
    assert!(!audit_json.contains("SUPERSECRET"));
}

// ---------------------------------------------------------------------------
// 2. Action dispatch / timeout / crash isolation / audit
// ---------------------------------------------------------------------------

#[tokio::test]
async fn plugin_actions_are_bounded_isolated_and_audited() {
    let plugin_dir = tempfile::tempdir().unwrap();
    write_plugin(
        plugin_dir.path(),
        "com.example.act",
        700,
        &["session.list"],
        &[],
        &["echo", "data", "crash", "sleep"],
    );
    let global = global_with_plugins(&[("com.example.act", true, &["session.list"], &[])]);
    let (_profiles, state) = core_with_plugins(
        &[("global.yaml", global.as_str())],
        vec![plugin_dir.path().to_path_buf()],
        fast_plugin_options(),
        true,
    )
    .await;
    assert!(wait_plugin_running(&state, "com.example.act").await, "plugin did not start");

    // Normal action.
    let resp = call(
        &state,
        Request::PluginAction {
            plugin_id: "com.example.act".into(),
            action_id: "echo".into(),
            session_id: Some("s-1".into()),
            args: Default::default(),
        },
    )
    .await;
    match resp {
        Response::PluginAction(r) => {
            assert!(r.ok, "action failed: {r:?}");
            assert!(r.message.unwrap().contains("s-1"));
            assert!(!r.request_id.is_empty());
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Additive structured action result data passes through.
    let data_resp = call(
        &state,
        Request::PluginAction {
            plugin_id: "com.example.act".into(),
            action_id: "data".into(),
            session_id: None,
            args: Default::default(),
        },
    )
    .await;
    match data_resp {
        Response::PluginAction(r) => {
            assert!(r.ok, "data action failed: {r:?}");
            assert_eq!(
                r.data,
                Some(serde_json::json!({"visible": false, "count": 2}))
            );
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Unknown action rejected before touching the process.
    let (code, _) = expect_error(
        call(
            &state,
            Request::PluginAction {
                plugin_id: "com.example.act".into(),
                action_id: "nope".into(),
                session_id: None,
                args: Default::default(),
            },
        )
        .await,
    );
    assert_eq!(code, "plugin_action_unknown");

    // Slow plugin times out with a bounded error and does NOT block Core requests.
    let slow = {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            let resp = call(
                &state,
                Request::PluginAction {
                    plugin_id: "com.example.act".into(),
                    action_id: "sleep".into(),
                    session_id: None,
                    args: Default::default(),
                },
            )
            .await;
            (resp, started.elapsed())
        })
    };
    tokio::time::sleep(Duration::from_millis(80)).await;
    let probe_started = std::time::Instant::now();
    let status = call(&state, Request::SystemStatus).await;
    assert!(matches!(status, Response::Status { .. }));
    assert!(
        probe_started.elapsed() < Duration::from_millis(400),
        "Core request blocked by slow plugin: {:?}",
        probe_started.elapsed()
    );
    let (slow_resp, elapsed) = slow.await.unwrap();
    let (code, _) = expect_error(slow_resp);
    assert_eq!(code, "plugin_timeout");
    assert!(elapsed < Duration::from_secs(5), "timeout not bounded: {elapsed:?}");
    assert!(wait_plugin_running(&state, "com.example.act").await, "plugin did not restart after timeout");

    // Crash action: error is isolated, process restarts, next action works.
    let (code, _) = expect_error(
        call(
            &state,
            Request::PluginAction {
                plugin_id: "com.example.act".into(),
                action_id: "crash".into(),
                session_id: None,
                args: Default::default(),
            },
        )
        .await,
    );
    assert!(matches!(code.as_str(), "plugin_crashed" | "plugin_action_failed"), "{code}");
    assert!(wait_plugin_running(&state, "com.example.act").await, "plugin did not restart after crash");
    let resp = call(
        &state,
        Request::PluginAction {
            plugin_id: "com.example.act".into(),
            action_id: "echo".into(),
            session_id: None,
            args: Default::default(),
        },
    )
    .await;
    assert!(matches!(resp, Response::PluginAction(r) if r.ok));

    // Disabled/unknown plugin actions fail cleanly.
    let (code, _) = expect_error(
        call(
            &state,
            Request::PluginAction {
                plugin_id: "com.example.missing".into(),
                action_id: "echo".into(),
                session_id: None,
                args: Default::default(),
            },
        )
        .await,
    );
    assert_eq!(code, "plugin_not_found");

    let status = match call(&state, Request::PluginStatus { plugin_id: "com.example.act".into() }).await {
        Response::PluginStatus(s) => s,
        other => panic!("unexpected: {other:?}"),
    };
    assert!(status.audit.iter().any(|a| a.operation == "plugin.action" && a.outcome == "ok"));
    assert!(status.audit.iter().any(|a| a.outcome == "plugin_timeout"));
    assert!(status.restart_count >= 1);
    state.plugins.stop_all().await;
}

// ---------------------------------------------------------------------------
// 3. Bounded session.read + session.input audit/origin
// ---------------------------------------------------------------------------

#[tokio::test]
async fn plugin_session_read_is_bounded_filtered_and_permission_checked() {
    let plugin_dir = tempfile::tempdir().unwrap();
    write_plugin(
        plugin_dir.path(),
        "com.example.reader",
        3_000,
        &["session.read", "session.input", "hooks.subscribe"],
        &["session.input"],
        &["echo"],
    );
    write_plugin(
        plugin_dir.path(),
        "com.example.noread",
        3_000,
        &["session.read"],
        &[],
        &[],
    );
    let global = global_with_plugins(&[
        (
            "com.example.reader",
            true,
            &["session.read", "session.input", "hooks.subscribe"],
            &["session.input"],
        ),
        ("com.example.noread", true, &["session.list"], &[]),
    ]);
    #[cfg(windows)]
    let local = "schema_version: 1\nid: local-read\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n    args: [\"/Q\"]\nsecrets:\n  ssh_password: secret://ssh/dev/password\n";
    #[cfg(not(windows))]
    let local = "schema_version: 1\nid: local-read\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: /bin/sh\nsecrets:\n  ssh_password: secret://ssh/dev/password\n";
    let (_profiles, state) = core_with_plugins(
        &[("global.yaml", global.as_str()), ("local-read.yaml", local)],
        vec![plugin_dir.path().to_path_buf()],
        fast_plugin_options(),
        false,
    )
    .await;

    let session = match call(
        &state,
        Request::SessionOpen { profile_id: "local-read".into(), background: true },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("open failed: {other:?}"),
    };

    let (mut reader, reader_outbox, resp) = hello_plugin_conn(&state, "com.example.reader", None).await;
    assert!(matches!(resp, Response::PluginHello { .. }));
    // Subscribe to session.input BEFORE invoking input (must require explicit event grant).
    let subscribed = call_conn(
        &state,
        &mut reader,
        Request::HooksSubscribe {
            events: vec!["session.input".into()],
            session_id: Some(session.id.clone()),
            profile_id: None,
        },
    )
    .await;
    assert!(matches!(subscribed, Response::HooksSubscribed { .. }), "{subscribed:?}");

    // Write a known line through plugin session.input (granted), which is
    // audited with source=plugin and excludes the plugin's own hook echo.
    let marker = "PLUGIN_READ_MARKER";
    let input = format!("echo {marker}\r");
    let resp = call_conn(
        &state,
        &mut reader,
        Request::SessionInput {
            session_id: session.id.clone(),
            target: Target::Session(session.id.clone()),
            data_base64: BASE64.encode(input.as_bytes()),
            // Forged source is ignored for bound plugin connections.
            source: ClientSource::Cli,
        },
    )
    .await;
    assert!(matches!(resp, Response::Ok), "{resp:?}");
    // Own-origin session.input hook is not echoed back to the same plugin.
    assert!(
        next_hook(&reader_outbox, Duration::from_millis(150)).await.is_none(),
        "plugin must not receive its own session.input hook (origin exclusion)"
    );
    // Wait until the marker appears in the session snapshot.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let mut ready = false;
    while tokio::time::Instant::now() < deadline {
        if let Ok(snap) = state.supervisor.snapshot(&session.id).await {
            let text: String = snap
                .lines
                .iter()
                .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            if text.contains(marker) {
                ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "session output never contained marker");

    // Bounded read works and returns tail text.
    let read = call_conn(
        &state,
        &mut reader,
        Request::SessionRead {
            session_id: session.id.clone(),
            max_lines: None,
            max_bytes: None,
            filter: None,
        },
    )
    .await;
    let result = match read {
        Response::SessionRead(r) => r,
        other => panic!("unexpected read: {other:?}"),
    };
    assert!(result.text.contains(marker), "{}", result.text);
    assert!(!result.text.contains("secret://"), "profile secret refs never appear in session.read");
    assert!(!result.text.contains("ssh_password"));
    assert!(!result.truncated);
    assert!(result.byte_len as usize == result.text.len());
    assert!(result.line_count as usize <= dotterm_protocol::SESSION_READ_DEFAULT_LINES as usize);
    assert!(!result.text.ends_with('\n'));

    // Filter + tail + byte limits.
    let filtered = match call_conn(
        &state,
        &mut reader,
        Request::SessionRead {
            session_id: session.id.clone(),
            max_lines: None,
            max_bytes: None,
            filter: Some(marker.into()),
        },
    )
    .await
    {
        Response::SessionRead(r) => r,
        other => panic!("unexpected: {other:?}"),
    };
    assert!(filtered.text.contains(marker));
    assert!(filtered.line_count <= 2);

    let no_match = match call_conn(
        &state,
        &mut reader,
        Request::SessionRead {
            session_id: session.id.clone(),
            max_lines: None,
            max_bytes: None,
            filter: Some("NO_SUCH_TEXT_ANYWHERE".into()),
        },
    )
    .await
    {
        Response::SessionRead(r) => r,
        other => panic!("unexpected: {other:?}"),
    };
    assert!(no_match.text.is_empty());
    assert_eq!(no_match.line_count, 0);
    assert!(!no_match.truncated);

    let tiny = match call_conn(
        &state,
        &mut reader,
        Request::SessionRead {
            session_id: session.id.clone(),
            max_lines: Some(1),
            max_bytes: Some(4),
            filter: None,
        },
    )
    .await
    {
        Response::SessionRead(r) => r,
        other => panic!("unexpected: {other:?}"),
    };
    assert!(tiny.truncated);
    assert!(tiny.byte_len <= 4);
    assert!(tiny.text.len() <= 4);

    // Hard caps reject over-limit requests rather than silently growing.
    for (lines, bytes, expect) in [
        (Some(0), None, "max_lines"),
        (Some(201), None, "max_lines"),
        (None, Some(0), "max_bytes"),
        (None, Some(65_537), "max_bytes"),
    ] {
        let (code, message) = expect_error(
            call_conn(
                &state,
                &mut reader,
                Request::SessionRead {
                    session_id: session.id.clone(),
                    max_lines: lines,
                    max_bytes: bytes,
                    filter: None,
                },
            )
            .await,
        );
        assert_eq!(code, "invalid_argument");
        assert!(message.contains(expect), "{message}");
    }

    // A plugin without the granted operation is denied before reading.
    let (mut noread, _noread_outbox, _) = hello_plugin_conn(&state, "com.example.noread", None).await;
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut noread,
            Request::SessionRead {
                session_id: session.id.clone(),
                max_lines: None,
                max_bytes: None,
                filter: None,
            },
        )
        .await,
    );
    assert_eq!(code, "permission_denied");

    // A second plugin subscribed to session.input receives the hook (without raw input).
    write_plugin(plugin_dir.path(), "com.example.observer", 3_000, &["hooks.subscribe"], &["session.input"], &[]);
    // Reload discovery + grants for the new plugin.
    let global2 = global_with_plugins(&[
        (
            "com.example.reader",
            true,
            &["session.read", "session.input", "hooks.subscribe"],
            &["session.input"],
        ),
        ("com.example.noread", true, &["session.list"], &[]),
        ("com.example.observer", true, &["hooks.subscribe"], &["session.input"]),
    ]);
    fs::write(_profiles.path().join("global.yaml"), global2).unwrap();
    state.store.reload().unwrap();
    state.reload_plugins().await;
    let (mut observer, observer_outbox, resp) = hello_plugin_conn(&state, "com.example.observer", None).await;
    assert!(matches!(resp, Response::PluginHello { .. }), "{resp:?}");
    let sub = call_conn(
        &state,
        &mut observer,
        Request::HooksSubscribe {
            events: vec!["session.input".into()],
            session_id: None,
            profile_id: None,
        },
    )
    .await;
    assert!(matches!(sub, Response::HooksSubscribed { .. }), "{sub:?}");
    let resp = call_conn(
        &state,
        &mut reader,
        Request::SessionInput {
            session_id: session.id.clone(),
            target: Target::Session(session.id.clone()),
            data_base64: BASE64.encode(b"echo OBSERVED\r"),
            source: ClientSource::Plugin,
        },
    )
    .await;
    assert!(matches!(resp, Response::Ok));
    let hook = next_hook(&observer_outbox, Duration::from_secs(3))
        .await
        .expect("observer session.input hook");
    assert_eq!(hook.name, "session.input");
    assert_eq!(hook.plugin_id.as_deref(), Some("com.example.reader"));
    assert_eq!(hook.session_id.as_deref(), Some(session.id.as_str()));
    let data = hook.data.to_string();
    assert!(data.contains("\"bytes\""), "{data}");
    assert!(!data.contains("OBSERVED"), "hook payload must not contain raw input: {data}");
    assert!(hook.version >= 1);
    assert!(hook.seq >= 1);

    // Reader audit shows session.input and session.read with source=plugin (no payloads).
    let status = match call(&state, Request::PluginStatus { plugin_id: "com.example.reader".into() }).await {
        Response::PluginStatus(s) => s,
        other => panic!("unexpected: {other:?}"),
    };
    assert!(status.audit.iter().any(|a| a.operation == "session.input" && a.outcome == "ok"));
    assert!(status.audit.iter().any(|a| a.operation == "session.read" && a.outcome == "ok"));
    let audit_json = serde_json::to_string(&status.audit).unwrap();
    assert!(!audit_json.contains("OBSERVED"));
    assert!(!audit_json.contains("PLUGIN_READ_MARKER"));

    state.supervisor.close_all().await;
}

#[tokio::test]
async fn external_plugin_session_logging_is_permission_gated_and_audited() {
    let plugin_dir = tempfile::tempdir().unwrap();
    write_plugin(
        plugin_dir.path(),
        "com.example.logger",
        3_000,
        &["session.logging", "session.list"],
        &[],
        &[],
    );
    write_plugin(
        plugin_dir.path(),
        "com.example.nolog",
        3_000,
        &["session.list"],
        &[],
        &[],
    );
    let logs = tempfile::tempdir().unwrap();
    let log_dir = logs.path().display().to_string().replace('\\', "/");
    let global = format!(
        "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    enabled: false\n    dir: '{log_dir}'\n    format: text\nplugins:\n  entries:\n    com.example.logger:\n      enabled: true\n      operations: [session.logging, session.list]\n      events: []\n    com.example.nolog:\n      enabled: true\n      operations: [session.list]\n      events: []\n"
    );
    #[cfg(windows)]
    let local = "schema_version: 1\nid: local-plugin-log\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n    args: [\"/Q\"]\n";
    #[cfg(not(windows))]
    let local = "schema_version: 1\nid: local-plugin-log\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: /bin/sh\n";
    let (_profiles, state) = core_with_plugins(
        &[("global.yaml", global.as_str()), ("local-plugin-log.yaml", local)],
        vec![plugin_dir.path().to_path_buf()],
        fast_plugin_options(),
        false,
    )
    .await;
    let session = match call(
        &state,
        Request::SessionOpen {
            profile_id: "local-plugin-log".into(),
            background: true,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("open failed: {other:?}"),
    };
    let (mut logger, _outbox, resp) = hello_plugin_conn(&state, "com.example.logger", None).await;
    match resp {
        Response::PluginHello { granted_operations, .. } => {
            assert!(granted_operations.contains(&"session.logging".to_string()));
        }
        other => panic!("unexpected hello: {other:?}"),
    }
    // Query -> toggle on -> toggle off through the plugin connection.
    match call_conn(
        &state,
        &mut logger,
        Request::SessionLogging {
            session_id: session.id.clone(),
            enabled: None,
        },
    )
    .await
    {
        Response::SessionLogging { recording: false, .. } => {}
        other => panic!("unexpected plugin logging query: {other:?}"),
    }
    match call_conn(
        &state,
        &mut logger,
        Request::SessionLogging {
            session_id: session.id.clone(),
            enabled: Some(true),
        },
    )
    .await
    {
        Response::SessionLogging { recording: true, .. } => {}
        other => panic!("unexpected plugin logging enable: {other:?}"),
    }
    assert!(state.supervisor.get_info(&session.id).unwrap().recording);
    match call_conn(
        &state,
        &mut logger,
        Request::SessionLogging {
            session_id: session.id.clone(),
            enabled: Some(false),
        },
    )
    .await
    {
        Response::SessionLogging { recording: false, .. } => {}
        other => panic!("unexpected plugin logging disable: {other:?}"),
    }
    // Plugin without the declared/granted operation is denied.
    let (mut nolog, _outbox2, resp) = hello_plugin_conn(&state, "com.example.nolog", None).await;
    assert!(matches!(resp, Response::PluginHello { .. }), "{resp:?}");
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut nolog,
            Request::SessionLogging {
                session_id: session.id.clone(),
                enabled: None,
            },
        )
        .await,
    );
    assert_eq!(code, "permission_denied");
    // Audit records the operation without payloads.
    let status = match call(
        &state,
        Request::PluginStatus {
            plugin_id: "com.example.logger".into(),
        },
    )
    .await
    {
        Response::PluginStatus(s) => s,
        other => panic!("unexpected: {other:?}"),
    };
    assert!(status
        .audit
        .iter()
        .any(|a| a.operation == "session.logging" && a.outcome == "ok"));
    state.supervisor.close_all().await;
}

// ---------------------------------------------------------------------------
// 4. Hooks: filters, seq, state/reconnected/closed, terminal.output coalescing,
//    overflow hook.dropped, origin exclusion, explicit high-frequency grant
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hooks_deliver_filtered_ordered_coalesced_and_bounded_with_origin_exclusion() {
    let plugin_dir = tempfile::tempdir().unwrap();
    let all_events = &[
        "session.opened",
        "session.closed",
        "session.state_changed",
        "session.reconnected",
        "session.focus_changed",
        "terminal.output",
        "profile.changed",
    ];
    write_plugin(
        plugin_dir.path(),
        "com.example.hooka",
        3_000,
        &["hooks.subscribe"],
        all_events,
        &[],
    );
    write_plugin(
        plugin_dir.path(),
        "com.example.hookb",
        3_000,
        &["hooks.subscribe"],
        all_events,
        &[],
    );
    write_plugin(
        plugin_dir.path(),
        "com.example.narrow",
        3_000,
        &["hooks.subscribe"],
        &["session.opened"],
        &[],
    );
    let global = global_with_plugins(&[
        ("com.example.hooka", true, &["hooks.subscribe"], all_events),
        ("com.example.hookb", true, &["hooks.subscribe"], all_events),
        ("com.example.narrow", true, &["hooks.subscribe"], &["session.opened"]),
    ]);
    let (_profiles, state) = core_with_plugins(
        &[("global.yaml", global.as_str())],
        vec![plugin_dir.path().to_path_buf()],
        fast_plugin_options(),
        false,
    )
    .await;

    let (mut a, a_outbox, resp) = hello_plugin_conn(&state, "com.example.hooka", None).await;
    assert!(matches!(resp, Response::PluginHello { .. }), "{resp:?}");
    let (mut b, b_outbox, resp) = hello_plugin_conn(&state, "com.example.hookb", None).await;
    assert!(matches!(resp, Response::PluginHello { .. }), "{resp:?}");

    // Narrow plugin cannot subscribe to terminal.output (not granted).
    let (mut narrow, _narrow_outbox, _) = hello_plugin_conn(&state, "com.example.narrow", None).await;
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut narrow,
            Request::HooksSubscribe {
                events: vec!["terminal.output".into()],
                session_id: None,
                profile_id: None,
            },
        )
        .await,
    );
    assert_eq!(code, "permission_denied");
    // High-frequency session.input also requires explicit event grant.
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut narrow,
            Request::HooksSubscribe {
                events: vec!["session.input".into()],
                session_id: None,
                profile_id: None,
            },
        )
        .await,
    );
    assert_eq!(code, "permission_denied");
    let (code, _) = expect_error(
        call_conn(
            &state,
            &mut narrow,
            Request::HooksSubscribe {
                events: vec!["made.up.event".into()],
                session_id: None,
                profile_id: None,
            },
        )
        .await,
    );
    assert_eq!(code, "permission_denied");

    // A subscribes with session/profile filter for a single session.
    let sub = call_conn(
        &state,
        &mut a,
        Request::HooksSubscribe {
            events: vec![
                "session.opened".into(),
                "session.closed".into(),
                "session.state_changed".into(),
                "session.reconnected".into(),
            ],
            session_id: Some("s-1".into()),
            profile_id: Some("p-1".into()),
        },
    )
    .await;
    assert!(matches!(sub, Response::HooksSubscribed { .. }), "{sub:?}");
    // B subscribes to everything granted.
    let sub = call_conn(
        &state,
        &mut b,
        Request::HooksSubscribe {
            events: vec![],
            session_id: None,
            profile_id: None,
        },
    )
    .await;
    match sub {
        Response::HooksSubscribed { events } => assert!(events.contains(&"terminal.output".to_string())),
        other => panic!("unexpected: {other:?}"),
    }

    // Emit session events through the Core event bus; mapper converts to hooks.
    let _ = state.events.send(Event::SessionCreated(fake_session("s-1", "p-1")));
    let _ = state.events.send(Event::SessionCreated(fake_session("s-2", "p-2")));
    let _ = state.events.send(Event::SessionStateChanged {
        session_id: "s-1".into(),
        state: SessionState::Reconnecting,
    });
    let _ = state.events.send(Event::SessionStateChanged {
        session_id: "s-1".into(),
        state: SessionState::Connected,
    });
    let _ = state.events.send(Event::SessionStateChanged {
        session_id: "s-1".into(),
        state: SessionState::Closed,
    });
    let mut a_hooks = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(250), a_outbox.recv()).await {
            Ok(Some(Message::Event(Event::HookEvent(h)))) => a_hooks.push(h),
            Ok(Some(_)) => continue,
            _ => {
                if a_hooks.iter().any(|h| h.name == "session.closed") {
                    break;
                }
            }
        }
        if a_hooks.iter().any(|h| h.name == "session.closed") {
            break;
        }
    }
    let all_a_names: Vec<&str> = a_hooks.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(all_a_names[0], "session.opened", "{all_a_names:?}");
    assert!(all_a_names.contains(&"session.state_changed"), "{all_a_names:?}");
    assert!(all_a_names.contains(&"session.reconnected"), "{all_a_names:?}");
    assert!(all_a_names.contains(&"session.closed"), "{all_a_names:?}");
    // Session/profile filter: every delivered event belongs to s-1/p-1, and s-2 never appears.
    assert!(a_hooks.iter().all(|h| h.session_id.as_deref() == Some("s-1")));
    assert!(a_hooks.iter().all(|h| h.profile_id.as_deref() == Some("p-1")));
    // Same-connection seq strictly increases (delivery order preserved).
    let seqs: Vec<u64> = a_hooks.iter().map(|h| h.seq).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "seq must increase: {seqs:?}");
    // B (unfiltered) saw s-2 too.
    let mut b_hooks = Vec::new();
    let b_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < b_deadline {
        match tokio::time::timeout(Duration::from_millis(250), b_outbox.recv()).await {
            Ok(Some(Message::Event(Event::HookEvent(h)))) => {
                let done = h.name == "session.closed";
                b_hooks.push(h);
                if done {
                    break;
                }
            }
            Ok(Some(_)) => continue,
            _ => {
                if b_hooks.iter().any(|h| h.name == "session.closed") {
                    break;
                }
            }
        }
    }
    assert!(
        b_hooks.iter().any(|h| h.name == "session.opened" && h.session_id.as_deref() == Some("s-2")),
        "{:?}",
        b_hooks.iter().map(|h| (h.name.clone(), h.session_id.clone())).collect::<Vec<_>>()
    );

    // Terminal output coalescing + origin exclusion: A's own operation on s-1
    // must not echo back to A, while B receives it with plugin_id = origin.
    // Use a fresh session id so the earlier closed state doesn't interfere.
    let _ = state.events.send(Event::SessionCreated(fake_session("s-out", "p-1")));
    // Drain both.
    let _ = drain_hooks(&a_outbox, Duration::from_millis(150)).await;
    let _ = drain_hooks(&b_outbox, Duration::from_millis(150)).await;
    // Re-subscribe both to terminal.output on s-out.
    for (conn, events) in [
        (&mut a, vec!["terminal.output".to_string()]),
        (&mut b, vec!["terminal.output".to_string()]),
    ] {
        let sub = call_conn(
            &state,
            conn,
            Request::HooksSubscribe {
                events,
                session_id: Some("s-out".into()),
                profile_id: None,
            },
        )
        .await;
        assert!(matches!(sub, Response::HooksSubscribed { .. }), "{sub:?}");
    }
    // Drain any queued session.opened from before resubscribe.
    let _ = drain_hooks(&a_outbox, Duration::from_millis(80)).await;
    let _ = drain_hooks(&b_outbox, Duration::from_millis(80)).await;
    state.hooks.note_plugin_operation("com.example.hooka", "s-out");
    for (seq, text) in [(1u64, "first-output"), (2, "second-output"), (3, "third-output")] {
        let _ = state.events.send(Event::TerminalDelta(fake_delta("s-out", seq, text)));
    }
    // Wait past the coalescing window so the batch is flushed by the ticker.
    tokio::time::sleep(Duration::from_millis(180)).await;
    let a_out = drain_hooks(&a_outbox, Duration::from_millis(120)).await;
    assert!(
        a_out.iter().all(|h| h.name != "terminal.output"),
        "origin plugin must not receive its own terminal.output: {a_out:?}"
    );
    let b_out = drain_hooks(&b_outbox, Duration::from_millis(120)).await;
    let output_hooks: Vec<&HookEvent> = b_out.iter().filter(|h| h.name == "terminal.output").collect();
    assert_eq!(output_hooks.len(), 1, "expected one coalesced batch: {b_out:?}");
    let batch = output_hooks[0];
    assert_eq!(batch.plugin_id.as_deref(), Some("com.example.hooka"));
    assert_eq!(batch.session_id.as_deref(), Some("s-out"));
    let text = batch.data["text"].as_str().unwrap();
    assert!(text.contains("first-output") && text.contains("second-output") && text.contains("third-output"), "{text}");
    assert_eq!(batch.data["chunks"], 3);

    // Overflow: a slow subscriber with a tiny hook queue drops events and gets hook.dropped.
    let small_outbox = Arc::new(
        ClientOutbox::new(32, Arc::clone(&state.metrics)).with_hook_capacity(2),
    );
    let (mut slow, slow_outbox, resp) = hello_plugin_conn(&state, "com.example.hookb", Some(small_outbox)).await;
    assert!(matches!(resp, Response::PluginHello { .. }), "{resp:?}");
    let sub = call_conn(
        &state,
        &mut slow,
        Request::HooksSubscribe {
            events: vec!["session.opened".into()],
            session_id: None,
            profile_id: None,
        },
    )
    .await;
    assert!(matches!(sub, Response::HooksSubscribed { .. }), "{sub:?}");
    let started = std::time::Instant::now();
    for i in 0..50 {
        let _ = state.events.send(Event::SessionCreated(fake_session(
            &format!("overflow-{i}"),
            "p-1",
        )));
    }
    // Publishing to a full subscriber must be non-blocking.
    assert!(started.elapsed() < Duration::from_secs(2));
    tokio::time::sleep(Duration::from_millis(250)).await;
    let mut slow_msgs = Vec::new();
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(30), slow_outbox.recv()).await {
        if let Message::Event(Event::HookEvent(h)) = msg {
            slow_msgs.push(h);
        }
    }
    let opened = slow_msgs.iter().filter(|h| h.name == "session.opened").count();
    let dropped_notices: Vec<&HookEvent> = slow_msgs.iter().filter(|h| h.name == "hook.dropped").collect();
    assert_eq!(opened, 2, "bounded hook queue must cap delivered events: {:?}", slow_msgs.iter().map(|h| h.name.clone()).collect::<Vec<_>>());
    assert!(!dropped_notices.is_empty(), "overflow must emit hook.dropped");
    assert!(dropped_notices.iter().any(|h| h.data["dropped_count"].as_u64().unwrap_or(0) >= 1));
    assert_eq!(dropped_notices[0].data["name"], "session.opened");

    // Unsubscribe stops delivery.
    let unsub = call_conn(&state, &mut slow, Request::HooksUnsubscribe).await;
    assert!(matches!(unsub, Response::Ok));
    let _ = state.events.send(Event::SessionCreated(fake_session("after-unsub", "p-1")));
    tokio::time::sleep(Duration::from_millis(120)).await;
    let after = drain_hooks(&slow_outbox, Duration::from_millis(100)).await;
    assert!(after.iter().all(|h| h.session_id.as_deref() != Some("after-unsub")));

    let metrics = state.metrics.snapshot();
    assert!(metrics.hook_events_delivered > 0);
    assert!(metrics.hook_events_dropped > 0);
    assert!(metrics.hook_subscriptions >= 1);
}

// ---------------------------------------------------------------------------
// 5. Profile save emits profile.saved hook; focus emits session.focus_changed
// ---------------------------------------------------------------------------

#[tokio::test]
async fn profile_save_and_focus_emit_observable_hooks() {
    let plugin_dir = tempfile::tempdir().unwrap();
    write_plugin(
        plugin_dir.path(),
        "com.example.obs",
        3_000,
        &["hooks.subscribe"],
        &["profile.saved", "session.focus_changed", "profile.changed"],
        &[],
    );
    let global = global_with_plugins(&[(
        "com.example.obs",
        true,
        &["hooks.subscribe"],
        &["profile.saved", "session.focus_changed", "profile.changed"],
    )]);
    #[cfg(windows)]
    let sample_program = "cmd.exe";
    #[cfg(not(windows))]
    let sample_program = "/bin/sh";
    let sample = format!(
        "schema_version: 1\nid: sample\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {sample_program}\n"
    );
    let (_profiles, state) = core_with_plugins(
        &[("global.yaml", global.as_str()), ("sample.yaml", sample.as_str())],
        vec![plugin_dir.path().to_path_buf()],
        fast_plugin_options(),
        false,
    )
    .await;
    let (mut conn, outbox, resp) = hello_plugin_conn(&state, "com.example.obs", None).await;
    assert!(matches!(resp, Response::PluginHello { .. }), "{resp:?}");
    let sub = call_conn(
        &state,
        &mut conn,
        Request::HooksSubscribe {
            events: vec!["profile.saved".into(), "session.focus_changed".into()],
            session_id: None,
            profile_id: None,
        },
    )
    .await;
    assert!(matches!(sub, Response::HooksSubscribed { .. }), "{sub:?}");

    let doc = match call(&state, Request::ProfileRead { id: "sample".into() }).await {
        Response::Profile(doc) => doc,
        other => panic!("unexpected: {other:?}"),
    };
    let updated = format!("{}\n# saved\n", doc.content);
    let resp = call(
        &state,
        Request::ProfileSave {
            id: "sample".into(),
            expected_revision: doc.revision,
            content: updated,
        },
    )
    .await;
    assert!(matches!(resp, Response::Saved { .. }), "{resp:?}");
    let hook = next_hook(&outbox, Duration::from_secs(3)).await.expect("profile.saved hook");
    assert_eq!(hook.name, "profile.saved");
    assert_eq!(hook.profile_id.as_deref(), Some("sample"));
    assert!(hook.data["revision"].as_u64().unwrap_or(0) >= 1);

    // Open a session (focus change) with a local shell.
    let opened = call(
        &state,
        Request::SessionOpen { profile_id: "sample".into(), background: false },
    )
    .await;
    assert!(matches!(opened, Response::Session(_)), "{opened:?}");
    let hook = next_hook(&outbox, Duration::from_secs(3)).await.expect("focus hook");
    assert_eq!(hook.name, "session.focus_changed");
    assert_eq!(hook.data["focused"], true);
    state.supervisor.close_all().await;
}
