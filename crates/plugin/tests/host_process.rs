use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dotterm_plugin::{parse_manifest, HostError, PluginHostOptions, PluginProcess};
use dotterm_protocol::PluginRuntimeState as State;

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[cfg(windows)]
fn script_name() -> &'static str {
    "bin/example.ps1"
}

#[cfg(not(windows))]
fn script_name() -> &'static str {
    "bin/example.sh"
}

#[cfg(windows)]
const SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$line = [Console]::In.ReadLine()
if ($null -eq $line) { exit 2 }
$msg = $line | ConvertFrom-Json
if ($msg.type -ne 'hello') { exit 3 }
[Console]::Out.WriteLine('{"type":"ready","plugin_id":"' + $msg.plugin_id + '"}')
[Console]::Out.Flush()
while (($line = [Console]::In.ReadLine()) -ne $null) {
  $m = $line | ConvertFrom-Json
  if ($m.type -eq 'action') {
    $aid = $m.action_id
    if ($aid -eq 'echo') {
      [Console]::Out.WriteLine('{"type":"action_result","request_id":"' + $m.request_id + '","ok":true,"message":"echo:' + $m.action_id + ':' + $m.session_id + '"}')
    } elseif ($aid -eq 'garbage') {
      [Console]::Out.WriteLine('this is not json')
      [Console]::Out.WriteLine('{"type":"action_result","request_id":"' + $m.request_id + '","ok":false,"message":"plugin says no"}')
    } elseif ($aid -eq 'crash') {
      exit 7
    } elseif ($aid -eq 'sleep') {
      Start-Sleep -Seconds 30
    } elseif ($aid -eq 'huge') {
      $big = 'A' * 200000
      [Console]::Out.WriteLine($big)
      [Console]::Out.Flush()
      Start-Sleep -Seconds 30
    }
    [Console]::Out.Flush()
  }
}
"#;

#[cfg(not(windows))]
const SCRIPT: &str = r#"#!/bin/sh
read line || exit 2
case "$line" in *'"type":"hello"'*) ;; *) exit 3;; esac
printf '{"type":"ready","plugin_id":"%s"}\n' "$(printf '%s' "$line" | sed -n 's/.*"plugin_id":"\([^"]*\)".*/\1/p')"
while IFS= read -r line; do
  rid=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"action_id":"echo"'*) printf '{"type":"action_result","request_id":"%s","ok":true,"message":"echo:echo:s1"}\n' "$rid";;
    *'"action_id":"garbage"'*) printf 'not json\n'; printf '{"type":"action_result","request_id":"%s","ok":false,"message":"plugin says no"}\n' "$rid";;
    *'"action_id":"crash"'*) exit 7;;
    *'"action_id":"sleep"'*) sleep 30;;
    *'"action_id":"huge"'*) head -c 200000 /dev/zero | tr '\0' 'A'; printf '\n'; sleep 30;;
  esac
done
"#;

struct Fixture {
    _dir: tempfile::TempDir,
    process: PluginProcess,
}

fn manifest_yaml(timeout_ms: u64, script: &str) -> String {
    format!(
        r#"schema_version: 1
api_version: "1"
id: com.example.host
name: Host Test
version: 1.0.0
kind: external
targets: [core]
runtime:
  type: executable
  command: ["{script}"]
  timeout_ms: {timeout_ms}
permissions:
  operations: [session.list]
contributes:
  actions:
    - id: echo
      label: Echo
    - id: garbage
      label: Garbage
    - id: crash
      label: Crash
    - id: sleep
      label: Sleep
    - id: huge
      label: Huge
"#
    )
}

fn start_fixture(
    timeout_ms: u64,
    script_content: Option<&str>,
    options: PluginHostOptions,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let script_rel = script_name();
    let yaml = manifest_yaml(timeout_ms, script_rel);
    write_file(&dir.path().join("plugin.yaml"), &yaml);
    write_file(&dir.path().join(script_rel), script_content.unwrap_or(SCRIPT));
    let report = parse_manifest(&yaml);
    assert!(report.is_valid(), "{:?}", report.diagnostics);
    let manifest = Arc::new(report.manifest.unwrap());
    let process = PluginProcess::start(
        manifest,
        dir.path().to_path_buf(),
        report.digest,
        None,
        options,
    );
    Fixture { _dir: dir, process }
}

fn fast_options() -> PluginHostOptions {
    PluginHostOptions {
        max_restarts: 2,
        restart_backoff_ms: 80,
        handshake_timeout_ms: 8_000,
        max_stdout_line_bytes: 64 * 1024,
    }
}

async fn wait_for_state(process: &PluginProcess, state: State, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if process.status().state == state {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

#[tokio::test]
async fn starts_handshakes_dispatches_actions_and_stops() {
    let fx = start_fixture(3_000, None, fast_options());
    assert!(
        wait_for_state(&fx.process, State::Running, Duration::from_secs(12)).await,
        "status: {:?}",
        fx.process.status()
    );

    let outcome = fx
        .process
        .invoke_action("echo", Some("s1".into()), BTreeMap::new())
        .await
        .expect("echo action");
    assert!(outcome.ok);
    assert!(outcome.message.unwrap().starts_with("echo:echo:"));

    // Malformed stdout line is ignored; the matching action_result is delivered.
    let outcome = fx
        .process
        .invoke_action("garbage", None, BTreeMap::new())
        .await
        .expect("garbage action");
    assert!(!outcome.ok);
    assert_eq!(outcome.message.as_deref(), Some("plugin says no"));

    // Undeclared action is rejected before touching the process.
    let err = fx
        .process
        .invoke_action("not-declared", None, BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "plugin_protocol_error");

    fx.process.stop().await;
    assert_eq!(fx.process.status().state, State::Stopped);
    let err = fx
        .process
        .invoke_action("echo", None, BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "plugin_not_running");
}

#[tokio::test]
async fn slow_action_times_out_kills_and_restarts_without_blocking() {
    let fx = start_fixture(700, None, fast_options());
    assert!(
        wait_for_state(&fx.process, State::Running, Duration::from_secs(12)).await,
        "status: {:?}",
        fx.process.status()
    );
    let started = Instant::now();
    let err = fx
        .process
        .invoke_action("sleep", None, BTreeMap::new())
        .await
        .unwrap_err();
    assert!(matches!(err, HostError::Timeout(_)), "unexpected: {err:?}");
    assert_eq!(err.code(), "plugin_timeout");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "timeout should be bounded, took {:?}",
        started.elapsed()
    );
    // The hung process is killed and restarted with bounded backoff.
    assert!(
        wait_for_state(&fx.process, State::Running, Duration::from_secs(12)).await,
        "status: {:?}",
        fx.process.status()
    );
    let outcome = fx
        .process
        .invoke_action("echo", Some("s2".into()), BTreeMap::new())
        .await
        .expect("echo after restart");
    assert!(outcome.ok);
    fx.process.stop().await;
}

#[tokio::test]
async fn crash_is_isolated_and_restart_count_is_bounded() {
    let fx = start_fixture(3_000, None, fast_options());
    assert!(
        wait_for_state(&fx.process, State::Running, Duration::from_secs(12)).await,
        "status: {:?}",
        fx.process.status()
    );
    let err = fx
        .process
        .invoke_action("crash", None, BTreeMap::new())
        .await
        .unwrap_err();
    assert!(
        matches!(err, HostError::Crashed(_) | HostError::ActionFailed(_)),
        "unexpected: {err:?}"
    );
    assert!(
        wait_for_state(&fx.process, State::Running, Duration::from_secs(12)).await,
        "status: {:?}",
        fx.process.status()
    );
    assert!(fx.process.status().restart_count >= 1);
    let outcome = fx
        .process
        .invoke_action("echo", None, BTreeMap::new())
        .await
        .expect("echo after crash restart");
    assert!(outcome.ok);
    fx.process.stop().await;
}

#[tokio::test]
async fn oversized_plugin_output_is_treated_as_protocol_error() {
    let mut options = fast_options();
    options.max_stdout_line_bytes = 1024;
    let fx = start_fixture(3_000, None, options);
    assert!(
        wait_for_state(&fx.process, State::Running, Duration::from_secs(12)).await,
        "status: {:?}",
        fx.process.status()
    );
    let err = fx
        .process
        .invoke_action("huge", None, BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "plugin_protocol_error", "unexpected: {err:?}");
    fx.process.stop().await;
}

#[tokio::test]
async fn repeated_handshake_failures_reach_failed_state_and_do_not_retry_forever() {
    // A script that exits immediately without ever sending `ready`.
    let script = if cfg!(windows) {
        "exit 9\r\n"
    } else {
        "exit 9\n"
    };
    let mut options = fast_options();
    options.max_restarts = 2;
    options.restart_backoff_ms = 30;
    options.handshake_timeout_ms = 800;
    let fx = start_fixture(500, Some(script), options);
    assert!(
        wait_for_state(&fx.process, State::Failed, Duration::from_secs(12)).await,
        "status: {:?}",
        fx.process.status()
    );
    let status = fx.process.status();
    assert!(status.last_error.is_some());
    let err = fx
        .process
        .invoke_action("echo", None, BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(err.code(), "plugin_not_running");
    fx.process.stop().await;
    // Stopping a Failed plugin transitions to Stopped without hanging.
    assert_eq!(fx.process.status().state, State::Stopped);
}

#[tokio::test]
async fn runtime_state_helpers_compile_for_external_callers() {
    // Guard against accidental renames of the protocol enum used by Core.
    let _: fn(&PluginProcess) -> dotterm_plugin::PluginProcessStatus = |p| p.status();
}

#[tokio::test]
async fn stop_is_prompt_while_plugin_is_stuck_in_handshake() {
    // Script reads hello but never replies `ready`, and sleeps forever.
    let script = if cfg!(windows) {
        "Start-Sleep -Seconds 30\r\n"
    } else {
        "sleep 30\n"
    };
    let mut options = fast_options();
    options.handshake_timeout_ms = 15_000;
    let fx = start_fixture(500, Some(script), options);
    assert_eq!(fx.process.status().state, State::Starting);
    let started = Instant::now();
    fx.process.stop().await;
    assert_eq!(fx.process.status().state, State::Stopped);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "stop must not wait for handshake timeout: {:?}",
        started.elapsed()
    );
}
