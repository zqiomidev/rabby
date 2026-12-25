//! End-to-end tests for the dotterm MCP Server.
//!
//! These tests exercise the real protocol path: an rmcp MCP client (or raw
//! JSON-RPC / HTTP) talks to `mcp-server` (stdio or Streamable HTTP), which
//! bridges every call to a real Core daemon over IPC through the shared
//! operation layer.
//!
//! Core setup:
//! - By default the test spawns `target/debug/dotterm-core(.exe)` itself in a temp
//!   directory with an isolated `--profile-dir` and unique `--socket`.
//! - When `PT_E2E_SOCKET` is set (used by `scripts/e2e/run-mcp-server-e2e.sh`),
//!   the test uses that already-running Core and expects the `local-mcp`
//!   Profile fixture (with quick command `greet`) plus a writable `global`
//!   Profile to be present.
//! - If no Core binary is available and no external Core is configured, the
//!   Core-dependent tests are skipped unless `PT_E2E_REQUIRE_CORE=1`.

use std::{
    env, fs,
    net::TcpListener as StdTcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

use anyhow::{anyhow, bail, Context, Result};
use dotterm_ipc::BlockingConnection;
use dotterm_mcp_server::{build_http_router, ServerContext, TransportMode};
use dotterm_protocol::{ClientSource, Request, Response};
use rmcp::{
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
    transport::{
        streamable_http_client::StreamableHttpClientTransportConfig, ConfigureCommandExt,
        StreamableHttpClientTransport, TokioChildProcess,
    },
    RoleClient, ServiceExt,
};
use dotterm_secrets::{SecretResolver, SecretValue};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::io::AsyncBufReadExt;

const PROFILE_ID: &str = "local-mcp";
const MCP_BIN: &str = env!("CARGO_BIN_EXE_dotterm-mcp-server");

/// Default writable `global` Profile used by tests (no `mcp_server` section:
/// allow-all tools, stdio only).
const DEFAULT_GLOBAL_PROFILE: &str = "schema_version: 1\nid: global\nkind: global\nname: Global\n";

// ---------------------------------------------------------------------------
// Core fixture
// ---------------------------------------------------------------------------

struct CoreGuard {
    socket: String,
    profile_id: String,
    child: Option<Child>,
    _tmp: Option<TempDir>,
}

impl Drop for CoreGuard {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("apps/mcp-server lives two levels below the workspace root")
        .to_path_buf()
}

fn exe_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn configured_target_dir() -> Option<PathBuf> {
    if let Ok(dir) = env::var("CARGO_TARGET_DIR") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    let config = workspace_root().join(".cargo").join("config.toml");
    let text = fs::read_to_string(config).ok()?;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("target-dir") {
            let rest = rest.trim_start().strip_prefix('=')?.trim();
            let value = rest.trim_matches('"').trim_matches('\'');
            if !value.is_empty() {
                let path = PathBuf::from(value);
                return Some(if path.is_absolute() {
                    path
                } else {
                    workspace_root().join(path)
                });
            }
        }
    }
    None
}

/// Locate a binary built by this worktree. The shared target directory can be
/// overwritten by other parallel worktrees, so the shared target path is only
/// used when `CARGO_TARGET_DIR` / `BIN_DIR` is explicitly set for this run;
/// the e2e script passes `PT_CORE_BIN` / `PT_CLI_BIN` from its own build.
fn locate_binary(name: &str) -> Option<PathBuf> {
    let exe = exe_name(name);
    let mut candidates = Vec::new();
    if let Ok(dir) = env::var("BIN_DIR") {
        if !dir.trim().is_empty() {
            candidates.push(PathBuf::from(dir).join(&exe));
        }
    }
    candidates.push(workspace_root().join("target").join("debug").join(&exe));
    if env::var("CARGO_TARGET_DIR").is_ok() {
        if let Some(target) = configured_target_dir() {
            candidates.push(target.join("debug").join(&exe));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn locate_core_binary() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("PT_CORE_BIN") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    locate_binary("dotterm-core")
}

fn locate_cli_binary() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("PT_CLI_BIN") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    locate_binary("dotterm")
}

fn unique_socket(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pt-e2e-{tag}-{}-{nanos}", std::process::id())
}

/// Write the local-PTY Profile fixture used by all e2e tests.
pub fn write_local_profile(profiles_dir: &Path, cwd: &str) -> Result<()> {
    let shell = if cfg!(windows) {
        "  shell:\n    program: cmd.exe\n    args: [\"/Q\"]"
    } else {
        "  shell:\n    program: /bin/sh"
    };
    let yaml = format!(
        "schema_version: 1\nid: {PROFILE_ID}\nkind: terminal\nname: MCP E2E Local Shell\nconnection:\n  type: local\n{shell}\n  cwd: '{cwd}'\nterminal:\n  scrollback_lines: 5000\nquick_commands:\n  - id: greet\n    command: echo ${{name}}_OK\n    parameters:\n      - name: name\n        required: true\n"
    );
    fs::write(profiles_dir.join(format!("{PROFILE_ID}.yaml")), yaml)
        .context("failed to write local-mcp profile fixture")?;
    Ok(())
}

fn core_ready(socket: &str) -> bool {
    let Ok(mut conn) = BlockingConnection::connect(socket) else {
        return false;
    };
    matches!(
        conn.call(Request::SystemHello {
            client_name: "mcp-e2e-probe".into(),
            client_source: ClientSource::Cli,
        }),
        Ok(Response::Hello { .. })
    )
}

async fn setup_core() -> Result<Option<CoreGuard>> {
    if let Ok(socket) = env::var("PT_E2E_SOCKET") {
        if !socket.is_empty() {
            let profile_id =
                env::var("PT_E2E_PROFILE_ID").unwrap_or_else(|_| PROFILE_ID.to_string());
            return Ok(Some(CoreGuard {
                socket,
                profile_id,
                child: None,
                _tmp: None,
            }));
        }
    }

    let Some(core_bin) = locate_core_binary() else {
        if env::var("PT_E2E_REQUIRE_CORE").as_deref() == Ok("1") {
            bail!(
                "Core binary not found (looked for PT_CORE_BIN and {})",
                workspace_root().join("target/debug/dotterm-core").display()
            );
        }
        eprintln!("skipping Core-dependent MCP e2e test: target/debug/dotterm-core binary not found (run `cargo build -p dotterm-core`)");
        return Ok(None);
    };

    let tmp = tempfile::tempdir()?;
    let profiles = tmp.path().join("profiles");
    let home = tmp.path().join("home");
    let cwd = tmp.path().join("work");
    fs::create_dir_all(&profiles)?;
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&cwd)?;
    let cwd_text = cwd.display().to_string().replace('\\', "/");
    write_local_profile(&profiles, &cwd_text)?;
    // Writable global Profile (Extra scope overrides the builtin read-only one).
    fs::write(profiles.join("global.yaml"), DEFAULT_GLOBAL_PROFILE)?;

    let socket = unique_socket("core");
    let log_out = fs::File::create(tmp.path().join("core.out"))?;
    let log_err = fs::File::create(tmp.path().join("core.err"))?;
    let child = Command::new(&core_bin)
        .arg("--socket")
        .arg(&socket)
        .arg("--profile-dir")
        .arg(&profiles)
        .arg("--log-level")
        .arg("info")
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err))
        .spawn()
        .with_context(|| format!("failed to spawn Core at {}", core_bin.display()))?;

    let guard = CoreGuard {
        socket,
        profile_id: PROFILE_ID.to_string(),
        child: Some(child),
        _tmp: Some(tmp),
    };

    let mut ready = false;
    for _ in 0..150 {
        if core_ready(&guard.socket) {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if !ready {
        let logs = guard
            ._tmp
            .as_ref()
            .and_then(|tmp| fs::read_to_string(tmp.path().join("core.err")).ok())
            .unwrap_or_default();
        bail!("Core did not become ready on socket {}:\n{logs}", guard.socket);
    }
    Ok(Some(guard))
}

// ---------------------------------------------------------------------------
// Direct Core helpers (profile mutation for permission / auth tests)
// ---------------------------------------------------------------------------

fn core_request(socket: &str, request: Request) -> Result<Response> {
    let mut conn = BlockingConnection::connect(socket)
        .with_context(|| format!("failed to connect to Core at {socket}"))?;
    conn.call(request).context("Core RPC failed")
}

/// Save new content for the writable `global` Profile through Core.
fn write_global_profile(socket: &str, content: &str) -> Result<()> {
    for _ in 0..5 {
        let response = core_request(
            socket,
            Request::ProfileRead {
                id: "global".into(),
            },
        )?;
        let revision = match response {
            Response::Profile(doc) => doc.revision,
            other => bail!("unexpected profile read response: {other:?}"),
        };
        match core_request(
            socket,
            Request::ProfileSave {
                id: "global".into(),
                expected_revision: revision,
                content: content.to_string(),
            },
        )? {
            Response::Saved { .. } => return Ok(()),
            Response::Error { code, .. } if code == "revision_conflict" => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            other => bail!("unexpected profile save response: {other:?}"),
        }
    }
    bail!("could not save global Profile after retries")
}

/// Restores the default global Profile when dropped.
struct GlobalProfileGuard {
    socket: String,
}

impl GlobalProfileGuard {
    fn set(socket: &str, content: &str) -> Result<Self> {
        write_global_profile(socket, content)?;
        Ok(Self {
            socket: socket.to_string(),
        })
    }
}

impl Drop for GlobalProfileGuard {
    fn drop(&mut self) {
        let _ = write_global_profile(&self.socket, DEFAULT_GLOBAL_PROFILE);
    }
}

fn core_session_ids(socket: &str) -> Result<Vec<String>> {
    match core_request(socket, Request::SessionList)? {
        Response::Sessions(sessions) => Ok(sessions.into_iter().map(|s| s.id).collect()),
        other => bail!("unexpected session list response: {other:?}"),
    }
}

async fn wait_until_session_gone(socket: &str, session_id: &str) -> bool {
    for _ in 0..100 {
        if let Ok(ids) = core_session_ids(socket) {
            if !ids.iter().any(|id| id == session_id) {
                return true;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

// ---------------------------------------------------------------------------
// MCP client helpers
// ---------------------------------------------------------------------------

async fn connect_stdio(socket: &str) -> Result<RunningService<RoleClient, ()>> {
    connect_stdio_with(socket, &[], &[]).await
}

async fn connect_stdio_with(
    socket: &str,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Result<RunningService<RoleClient, ()>> {
    let mut command = tokio::process::Command::new(MCP_BIN);
    command.arg("--socket").arg(socket);
    for arg in args {
        command.arg(arg);
    }
    command.env("RUST_LOG", "warn");
    for (key, value) in envs {
        command.env(key, value);
    }
    let transport = TokioChildProcess::new(command)
        .context("failed to spawn mcp-server stdio child")?;
    let client = tokio::time::timeout(Duration::from_secs(20), ().serve(transport))
        .await
        .context("timed out waiting for MCP initialize handshake")?
        .context("MCP initialize handshake failed")?;
    Ok(client)
}

async fn call_tool(
    client: &RunningService<RoleClient, ()>,
    name: &str,
    args: Value,
) -> Result<CallToolResult> {
    let mut params = CallToolRequestParams::new(name.to_string());
    if !args.is_null() {
        let object = args
            .as_object()
            .ok_or_else(|| anyhow!("test arguments for '{name}' must be a JSON object"))?;
        params = params.with_arguments(object.clone());
    }
    client
        .call_tool(params)
        .await
        .map_err(|e| anyhow!("tools/call '{name}' failed at protocol level: {e}"))
}

fn result_json(result: &CallToolResult) -> Value {
    if let Some(value) = &result.structured_content {
        return value.clone();
    }
    let text = result
        .content
        .iter()
        .find_map(|block| block.as_text().map(|t| t.text.clone()))
        .unwrap_or_default();
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

fn result_text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|block| block.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

async fn call_ok(
    client: &RunningService<RoleClient, ()>,
    name: &str,
    args: Value,
) -> Result<Value> {
    let result = call_tool(client, name, args).await?;
    if result.is_error == Some(true) {
        bail!(
            "tool '{name}' unexpectedly returned isError=true: {}",
            result_text(&result)
        );
    }
    Ok(result_json(&result))
}

fn assert_tool_error(result: &CallToolResult, expected_code: &str) {
    assert_eq!(
        result.is_error,
        Some(true),
        "expected isError=true, got {result:?}"
    );
    let value = result_json(result);
    assert_eq!(
        value["code"], expected_code,
        "unexpected structured error payload: {value}"
    );
    assert!(
        value["message"].is_string(),
        "structured error must carry a message: {value}"
    );
    let text = result_text(result);
    assert!(
        text.contains(expected_code),
        "error text content must mention code '{expected_code}': {text}"
    );
}

async fn expect_tool_error(
    client: &RunningService<RoleClient, ()>,
    name: &str,
    args: Value,
    expected_code: &str,
) -> Result<Value> {
    let result = call_tool(client, name, args).await?;
    assert_tool_error(&result, expected_code);
    Ok(result_json(&result))
}

fn tool_names(tools: &[rmcp::model::Tool]) -> Vec<String> {
    tools.iter().map(|t| t.name.to_string()).collect()
}

const REQUIRED_TOOLS: &[&str] = &[
    "terminal_status",
    "profile_list",
    "profile_show",
    "profile_validate",
    "profile_save",
    "session_open",
    "session_list",
    "session_focus",
    "session_reconnect",
    "session_logging",
    "session_close",
    "session_input",
    "session_resize",
    "session_snapshot",
    "session_wait",
    "command_run",
];

// ---------------------------------------------------------------------------
// Raw stdio JSON-RPC helpers
// ---------------------------------------------------------------------------

async fn raw_send(stdin: &mut tokio::process::ChildStdin, value: Value) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    stdin
        .write_all(format!("{value}\n").as_bytes())
        .await
        .context("failed to write JSON-RPC line")?;
    stdin.flush().await.context("failed to flush stdin")?;
    Ok(())
}

type RawLines = tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>;

async fn raw_read_response(lines: &mut RawLines, expected_id: u64) -> Result<Value> {
    loop {
        let line = tokio::time::timeout(Duration::from_secs(20), lines.next_line())
            .await
            .context("timed out reading MCP response from stdout")?
            .context("stdout closed before response")?
            .ok_or_else(|| anyhow!("stdout EOF before response id {expected_id}"))?;
        let value: Value = serde_json::from_str(&line).with_context(|| {
            format!("stdout line is not JSON-RPC (stdout polluted?): {line:?}")
        })?;
        if value.get("id").and_then(Value::as_u64) == Some(expected_id) {
            return Ok(value);
        }
        // Skip notifications / unrelated frames.
    }
}

async fn raw_initialize(stdin: &mut tokio::process::ChildStdin, lines: &mut RawLines) -> Result<()> {
    raw_send(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "raw-e2e-client", "version": "0.1.0"},
            }
        }),
    )
    .await?;
    let init = raw_read_response(lines, 1).await?;
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    assert_eq!(init["result"]["serverInfo"]["name"], "dotterm-mcp");
    raw_send(
        stdin,
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await?;
    Ok(())
}

/// Extract the JSON payload of a raw `tools/call` response.
fn raw_tool_payload(response: &Value) -> Value {
    let result = &response["result"];
    if let Some(structured) = result.get("structuredContent") {
        if !structured.is_null() {
            return structured.clone();
        }
    }
    let text = result["content"][0]["text"].as_str().unwrap_or("{}");
    serde_json::from_str(text).unwrap_or(Value::String(text.to_string()))
}

// ---------------------------------------------------------------------------
// stdio e2e: full terminal flow
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stdio_e2e_terminal_flow() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let socket = core.socket.clone();
    let profile_id = core.profile_id.clone();
    let client = connect_stdio(&socket).await?;

    // -- tools/list ---------------------------------------------------------
    let tools = client.list_all_tools().await?;
    let names = tool_names(&tools);
    for required in REQUIRED_TOOLS {
        assert!(
            names.iter().any(|name| name == required),
            "tools/list missing '{required}': {names:?}"
        );
    }
    assert_eq!(names.len(), 16, "only the 16 catalog tools: {names:?}");
    for name in &names {
        let lower = name.to_ascii_lowercase();
        assert!(
            !lower.contains("secret") && !lower.contains("keychain"),
            "secret-related tool must not be exposed: {name}"
        );
    }
    let wait_tool = tools.iter().find(|t| t.name == "session_wait").unwrap();
    assert!(wait_tool.input_schema.get("properties").unwrap().get("text").is_some());
    // session_id is optional (default session from --profile); text is required.
    assert_eq!(
        wait_tool.input_schema.get("required").unwrap(),
        &json!(["text"])
    );

    // -- terminal_status ----------------------------------------------------
    let status = call_ok(&client, "terminal_status", json!({})).await?;
    assert!(!status["version"].as_str().unwrap_or_default().is_empty());
    assert!(status["uptime_seconds"].is_number());
    assert!(status["session_count"].is_number());
    assert_eq!(status["protocol_version"], 1);
    let capabilities = status["capabilities"].as_array().unwrap();
    for capability in ["session.input", "command.run", "terminal.snapshot"] {
        assert!(
            capabilities.iter().any(|c| c == capability),
            "capabilities missing {capability}: {capabilities:?}"
        );
    }

    // -- profile_list / profile_show / profile_validate ---------------------
    let profiles = call_ok(&client, "profile_list", json!({})).await?;
    let listed = profiles["profiles"].as_array().unwrap();
    assert!(
        listed.iter().any(|p| p["id"] == profile_id),
        "profile_list missing {profile_id}: {profiles}"
    );

    let shown = call_ok(&client, "profile_show", json!({"id": profile_id})).await?;
    assert_eq!(shown["profile"]["id"], profile_id);
    assert_eq!(shown["profile"]["format"], "yaml");
    assert!(
        shown["profile"]["revision"].as_u64().unwrap_or(0) >= 1,
        "profile_show missing positive revision: {shown}"
    );
    assert!(shown["profile"]["content"]
        .as_str()
        .unwrap()
        .contains("quick_commands"));

    let validated = call_ok(&client, "profile_validate", json!({"id": profile_id})).await?;
    assert_eq!(validated["diagnostics"], json!([]));

    // profile_save optimistic lock conflict (stale revision must not overwrite).
    let conflict = call_tool(
        &client,
        "profile_save",
        json!({
            "id": profile_id,
            "expected_revision": 99,
            "content": shown["profile"]["content"],
        }),
    )
    .await?;
    assert_tool_error(&conflict, "revision_conflict");

    // -- session_open / session_list / session_resize -----------------------
    let opened = call_ok(&client, "session_open", json!({"profile_id": profile_id})).await?;
    let sid = opened["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("session_open did not return session_id: {opened}"))?
        .to_string();
    assert_eq!(opened["connection_type"], "local");
    assert_eq!(opened["state"], "Connected");

    let sessions = call_ok(&client, "session_list", json!({})).await?;
    let sessions = sessions["sessions"].as_array().unwrap();
    assert!(
        sessions.iter().any(|s| s["id"] == sid.as_str()),
        "session_list missing {sid}: {sessions:?}"
    );

    let resized = call_ok(
        &client,
        "session_resize",
        json!({"session_id": sid, "cols": 100, "rows": 30, "pixel_width": 800, "pixel_height": 600}),
    )
    .await?;
    assert_eq!(resized["resized"], true);
    assert_eq!(resized["cols"], 100);
    assert_eq!(resized["rows"], 30);

    // Give the shell a moment to start before typing commands.
    tokio::time::sleep(Duration::from_millis(400)).await;

    // -- session_input + session_wait with a marker that is NOT in the input
    //    (avoids false positives from local terminal echo).
    let marker = "MCP_OK_9f3a";
    if cfg!(windows) {
        let sent = call_ok(&client, "session_input", json!({"session_id": sid, "data": "set M=MCP"})).await?;
        assert_eq!(sent["sent"], true);
        assert_eq!(sent["source"], "mcp");
        assert_eq!(sent["target"], format!("session:{sid}"));
        tokio::time::sleep(Duration::from_millis(200)).await;
        call_ok(&client, "session_input", json!({"session_id": sid, "data": "echo %M%_OK_9f3a"})).await?;
    } else {
        call_ok(
            &client,
            "session_input",
            json!({"session_id": sid, "data": "M=MCP; echo \"${M}_OK_9f3a\""}),
        )
        .await?;
    }

    let waited = call_ok(
        &client,
        "session_wait",
        json!({"session_id": sid, "text": marker, "timeout_ms": 15000, "interval_ms": 100}),
    )
    .await?;
    assert_eq!(waited["matched"], true);
    assert_eq!(waited["session_id"], sid.as_str());
    assert_eq!(waited["text"], marker);
    assert!(waited["seq"].as_u64().unwrap_or(0) > 0);

    // -- session_snapshot (text + metadata) ---------------------------------
    let snapshot_result = call_tool(&client, "session_snapshot", json!({"session_id": sid})).await?;
    assert_eq!(snapshot_result.is_error, Some(false));
    let snapshot = result_json(&snapshot_result);
    let text = snapshot["text"].as_str().unwrap_or_default();
    assert!(text.contains(marker), "snapshot text missing marker: {text:?}");
    assert_eq!(snapshot["session_id"], sid.as_str());
    assert_eq!(snapshot["cols"], 100);
    assert_eq!(snapshot["rows"], 30);
    assert!(snapshot["seq"].as_u64().unwrap_or(0) > 0);
    assert!(snapshot["revision"].as_u64().is_some());
    assert!(snapshot["cursor"]["row"].is_number());
    assert!(snapshot["cursor"]["column"].is_number());
    assert!(snapshot.get("lines").is_none(), "default format must omit raw lines");
    assert!(snapshot_result.content.len() >= 2);
    assert!(snapshot_result.content[1]
        .as_text()
        .map(|t| t.text.contains(marker))
        .unwrap_or(false));
    let non_empty_lines = text.lines().filter(|l| !l.trim().is_empty()).count();
    assert!(
        non_empty_lines >= 2,
        "expected prompt/echo lines in snapshot, got: {text:?}"
    );

    // -- session_snapshot format=json (raw lines) ---------------------------
    let detail_result =
        call_tool(&client, "session_snapshot", json!({"session_id": sid, "format": "json"})).await?;
    assert_eq!(detail_result.is_error, Some(false));
    let detail = result_json(&detail_result);
    let lines = detail["lines"].as_array().expect("format=json must include lines");
    assert!(!lines.is_empty());
    assert!(detail["styles"].is_object());

    // -- session_wait timeout -> structured wait_timeout error --------------
    let timeout = expect_tool_error(
        &client,
        "session_wait",
        json!({"session_id": sid, "text": "MCP_NEVER_APPEARS_ZZZ", "timeout_ms": 400, "interval_ms": 50}),
        "wait_timeout",
    )
    .await?;
    assert_eq!(timeout["session_id"], sid.as_str());
    assert_eq!(timeout["text"], "MCP_NEVER_APPEARS_ZZZ");
    assert_eq!(timeout["timeout_ms"], 400);

    // -- command_run: Profile quick command expansion + delivery ------------
    let (run_args, cmd_marker) = if cfg!(windows) {
        (json!({"name": "%M%CMD"}), "MCPCMD")
    } else {
        (json!({"name": "MCPCMD"}), "MCPCMD_OK")
    };
    let ran = call_ok(
        &client,
        "command_run",
        json!({
            "profile_id": profile_id,
            "command_id": "greet",
            "args": run_args,
            "session_id": sid,
        }),
    )
    .await?;
    assert_eq!(ran["sent"], true);
    assert_eq!(ran["source"], "mcp");
    assert_eq!(ran["target"], format!("session:{sid}"));
    assert_eq!(ran["command_id"], "greet");

    let waited_cmd = call_ok(
        &client,
        "session_wait",
        json!({"session_id": sid, "text": cmd_marker, "timeout_ms": 15000, "interval_ms": 100}),
    )
    .await?;
    assert_eq!(waited_cmd["matched"], true);

    // Missing required quick-command parameter -> Core error mapped with code.
    let missing_param = expect_tool_error(
        &client,
        "command_run",
        json!({"profile_id": profile_id, "command_id": "greet", "session_id": sid}),
        "missing_parameter",
    )
    .await?;
    assert_eq!(missing_param["code"], "missing_parameter");

    // -- error paths --------------------------------------------------------
    let unknown_session = expect_tool_error(
        &client,
        "session_snapshot",
        json!({"session_id": "s-does-not-exist"}),
        "not_found",
    )
    .await?;
    assert_eq!(unknown_session["code"], "not_found");

    expect_tool_error(&client, "session_input", json!({}), "invalid_argument").await?;
    expect_tool_error(
        &client,
        "session_input",
        json!({"session_id": sid, "data": "x", "unexpected_field": 1}),
        "invalid_argument",
    )
    .await?;
    expect_tool_error(
        &client,
        "session_input",
        json!({"session_id": sid, "data": "x", "base64": "eA=="}),
        "invalid_argument",
    )
    .await?;
    expect_tool_error(
        &client,
        "session_input",
        json!({"session_id": sid, "base64": "!!!not-base64!!!"}),
        "invalid_base64",
    )
    .await?;
    expect_tool_error(
        &client,
        "session_input",
        json!({"session_id": sid, "data": "x", "target": "bogus"}),
        "invalid_argument",
    )
    .await?;
    expect_tool_error(
        &client,
        "session_resize",
        json!({"session_id": sid, "cols": 0, "rows": 24}),
        "invalid_argument",
    )
    .await?;

    // Unknown tool name -> protocol-level error from the MCP router.
    let unknown_tool = client
        .call_tool(CallToolRequestParams::new("no_such_tool"))
        .await;
    assert!(
        unknown_tool.is_err(),
        "unknown tool must fail, got {unknown_tool:?}"
    );

    // -- session_reconnect / session_logging --------------------------------
    // Reconnect while already connected is an accepted no-op keeping the id.
    let reconnected = call_ok(&client, "session_reconnect", json!({"session_id": sid})).await?;
    assert_eq!(reconnected["accepted"], true);
    assert_eq!(reconnected["session"]["id"], sid.as_str());
    assert_eq!(reconnected["session"]["state"], "Connected");
    expect_tool_error(
        &client,
        "session_reconnect",
        json!({"session_id": "s-does-not-exist"}),
        "not_found",
    )
    .await?;

    let logging0 = call_ok(&client, "session_logging", json!({"session_id": sid})).await?;
    assert_eq!(logging0["recording"], false);
    let logging_on =
        call_ok(&client, "session_logging", json!({"session_id": sid, "enabled": true})).await?;
    assert_eq!(logging_on["recording"], true);
    assert_eq!(logging_on["session_id"], sid.as_str());
    let logging_on_q = call_ok(&client, "session_logging", json!({"session_id": sid})).await?;
    assert_eq!(logging_on_q["recording"], true);
    let logging_off =
        call_ok(&client, "session_logging", json!({"session_id": sid, "enabled": false})).await?;
    assert_eq!(logging_off["recording"], false);
    expect_tool_error(
        &client,
        "session_logging",
        json!({"session_id": "s-does-not-exist", "enabled": true}),
        "not_found",
    )
    .await?;

    // -- session_close ------------------------------------------------------
    let closed = call_ok(&client, "session_close", json!({"session_id": sid})).await?;
    assert_eq!(closed["closed"], true);
    assert_eq!(closed["session_id"], sid.as_str());
    let sessions = call_ok(&client, "session_list", json!({})).await?;
    assert!(
        !sessions["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == sid.as_str()),
        "closed session still listed: {sessions}"
    );

    let _ = client.cancel().await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Focus / open / close / edit / input-output full chain
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stdio_e2e_focus_sessions_edit_profile_and_io_chain() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let socket = core.socket.clone();
    let profile_id = core.profile_id.clone();
    let client = connect_stdio(&socket).await?;

    // -- edit flow: show -> save (copy from a fresh session with its current
    //    revision) -> validate -> show reflects the edit -> restore ----------
    let shown = call_ok(&client, "profile_show", json!({"id": profile_id})).await?;
    let original_content = shown["profile"]["content"]
        .as_str()
        .ok_or_else(|| anyhow!("profile_show missing content: {shown}"))?
        .to_string();
    let revision = shown["profile"]["revision"]
        .as_u64()
        .ok_or_else(|| anyhow!("profile_show missing revision: {shown}"))?;
    let edited_content = format!(
        "{}\n# mcp edit marker\n",
        original_content.trim_end_matches('\n')
    );
    let saved = call_ok(
        &client,
        "profile_save",
        json!({
            "id": profile_id,
            "expected_revision": revision,
            "content": edited_content,
        }),
    )
    .await?;
    assert_eq!(saved["saved"], true);
    let after_save_revision = saved["revision"]
        .as_u64()
        .ok_or_else(|| anyhow!("profile_save missing revision: {saved}"))?;
    assert_eq!(after_save_revision, revision + 1);

    let edited = call_ok(&client, "profile_show", json!({"id": profile_id})).await?;
    assert_eq!(edited["profile"]["revision"], after_save_revision);
    assert!(edited["profile"]["content"]
        .as_str()
        .unwrap_or_default()
        .contains("# mcp edit marker"));
    let validated = call_ok(&client, "profile_validate", json!({"id": profile_id})).await?;
    assert_eq!(
        validated["diagnostics"],
        json!([]),
        "edited profile must stay valid: {validated}"
    );

    // -- open A: newly opened session becomes the focus ---------------------
    let opened_a = call_ok(&client, "session_open", json!({"profile_id": profile_id})).await?;
    let sid_a = opened_a["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("session_open A missing session_id: {opened_a}"))?
        .to_string();
    let focus = call_ok(&client, "session_focus", json!({})).await?;
    assert_eq!(focus["focused"], true);
    assert_eq!(focus["session_id"], sid_a.as_str());

    // -- open B: focus moves to B; list reports focus ------------------------
    let opened_b = call_ok(&client, "session_open", json!({"profile_id": profile_id})).await?;
    let sid_b = opened_b["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("session_open B missing session_id: {opened_b}"))?
        .to_string();
    assert_ne!(sid_a, sid_b);
    let listed = call_ok(&client, "session_list", json!({})).await?;
    assert_eq!(listed["focused_session_id"], sid_b.as_str());
    let sessions = listed["sessions"].as_array().unwrap();
    assert!(sessions.iter().any(|s| s["id"] == sid_a.as_str()));
    assert!(sessions.iter().any(|s| s["id"] == sid_b.as_str()));

    // Give both shells a moment to start.
    tokio::time::sleep(Duration::from_millis(400)).await;

    // -- focus switch to A; omitted session_id + target=active hit A ---------
    let focused = call_ok(&client, "session_focus", json!({"session_id": sid_a})).await?;
    assert_eq!(focused["focused"], true);
    assert_eq!(focused["session_id"], sid_a.as_str());
    assert_eq!(focused["session"]["id"], sid_a.as_str());
    let focus_query = call_ok(&client, "session_focus", json!({})).await?;
    assert_eq!(focus_query["session_id"], sid_a.as_str());

    let marker_a = "MCP_FOCUS_A_71c2";
    let marker_b = "MCP_FOCUS_B_71c2";
    if cfg!(windows) {
        call_ok(&client, "session_input", json!({"data": format!("echo {marker_a}_%OS%")})).await?;
    } else {
        call_ok(&client, "session_input", json!({"data": format!("echo {marker_a}")})).await?;
    }
    let waited = call_ok(
        &client,
        "session_wait",
        json!({"text": marker_a, "timeout_ms": 15000, "interval_ms": 100}),
    )
    .await?;
    assert_eq!(waited["session_id"], sid_a.as_str());
    let snap_a = call_ok(&client, "session_snapshot", json!({})).await?;
    let snap_b = call_ok(&client, "session_snapshot", json!({"session_id": sid_b})).await?;
    let text_a = snap_a["text"].as_str().unwrap_or_default();
    let text_b = snap_b["text"].as_str().unwrap_or_default();
    assert!(text_a.contains(marker_a), "focused session A missing marker: {text_a:?}");
    assert!(
        !text_b.contains(marker_a) && !text_b.contains(marker_b),
        "input leaked into non-focused session B: {text_b:?}"
    );

    // -- command_run without session_id routes to the focused session A -----
    let cmd_marker = "MCP_FOCUS_CMD_71c2";
    let (run_args, wait_text) = if cfg!(windows) {
        (json!({"name": format!("{cmd_marker}%OS%")}), cmd_marker.to_string())
    } else {
        (json!({"name": cmd_marker}), cmd_marker.to_string())
    };
    let ran = call_ok(
        &client,
        "command_run",
        json!({"profile_id": profile_id, "command_id": "greet", "args": run_args}),
    )
    .await?;
    assert_eq!(ran["sent"], true);
    assert_eq!(ran["target"], format!("session:{sid_a}"));
    call_ok(
        &client,
        "session_wait",
        json!({"text": wait_text, "timeout_ms": 15000, "interval_ms": 100}),
    )
    .await?;

    // -- focus B, close without session_id -> closes B; focus falls back A --
    call_ok(&client, "session_focus", json!({"session_id": sid_b})).await?;
    let closed_b = call_ok(&client, "session_close", json!({})).await?;
    assert_eq!(closed_b["closed"], true);
    assert_eq!(closed_b["session_id"], sid_b.as_str());
    let focus_after_close = call_ok(&client, "session_focus", json!({})).await?;
    assert_eq!(focus_after_close["focused"], true);
    assert_eq!(focus_after_close["session_id"], sid_a.as_str());

    // -- close the last session: focus clears, omitted id fails clearly ------
    let closed_a = call_ok(&client, "session_close", json!({})).await?;
    assert_eq!(closed_a["session_id"], sid_a.as_str());
    let empty_focus = call_ok(&client, "session_focus", json!({})).await?;
    assert_eq!(empty_focus["focused"], false);
    assert!(empty_focus["session_id"].is_null());
    expect_tool_error(&client, "session_snapshot", json!({}), "invalid_argument").await?;
    expect_tool_error(
        &client,
        "session_focus",
        json!({"session_id": "s-does-not-exist"}),
        "not_found",
    )
    .await?;

    // Restore the profile content so shared-Core test suites stay isolated.
    let restored = call_ok(
        &client,
        "profile_save",
        json!({
            "id": profile_id,
            "expected_revision": after_save_revision,
            "content": original_content,
        }),
    )
    .await?;
    assert_eq!(restored["saved"], true);

    let _ = client.cancel().await;
    Ok(())
}


#[tokio::test]
async fn stdio_e2e_background_mode_never_changes_focus_or_default_session() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let socket = core.socket.clone();
    let profile_id = core.profile_id.clone();
    let client = connect_stdio(&socket).await?;

    // Normal open A -> server default + Core focus are A.
    let opened_a = call_ok(&client, "session_open", json!({"profile_id": profile_id})).await?;
    let sid_a = opened_a["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("session_open A missing session_id: {opened_a}"))?
        .to_string();
    let focus_a = call_ok(&client, "session_focus", json!({})).await?;
    assert_eq!(focus_a["session_id"], sid_a.as_str());

    // Background open B must not move Core focus or this server's default.
    let opened_b = call_ok(
        &client,
        "session_open",
        json!({"profile_id": profile_id, "background": true}),
    )
    .await?;
    let sid_b = opened_b["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("background session_open missing session_id: {opened_b}"))?
        .to_string();
    assert_ne!(sid_a, sid_b);
    let focus_after_bg_open = call_ok(&client, "session_focus", json!({})).await?;
    assert_eq!(
        focus_after_bg_open["session_id"], sid_a.as_str(),
        "background session_open must keep Core focus"
    );
    let listed = call_ok(&client, "session_list", json!({})).await?;
    assert_eq!(listed["focused_session_id"], sid_a.as_str());

    // Omitted session_id still targets the existing default A (not B).
    let marker_a = "MCP_BG_DEFAULT_A_52d9";
    call_ok(
        &client,
        "session_input",
        json!({"data": format!("echo {marker_a}"), "background": true}),
    )
    .await?;
    let waited_a = call_ok(
        &client,
        "session_wait",
        json!({"text": marker_a, "timeout_ms": 15000, "interval_ms": 100, "background": true}),
    )
    .await?;
    assert_eq!(waited_a["session_id"], sid_a.as_str());

    // Background input, snapshot, wait and command_run with explicit B.
    let marker_b = "MCP_BG_SESSION_B_52d9";
    call_ok(
        &client,
        "session_input",
        json!({"session_id": sid_b, "data": format!("echo {marker_b}"), "background": true}),
    )
    .await?;
    let waited_b = call_ok(
        &client,
        "session_wait",
        json!({"session_id": sid_b, "text": marker_b, "timeout_ms": 15000, "interval_ms": 100, "background": true}),
    )
    .await?;
    assert_eq!(waited_b["session_id"], sid_b.as_str());
    let snap_b = call_ok(
        &client,
        "session_snapshot",
        json!({"session_id": sid_b, "background": true}),
    )
    .await?;
    assert!(snap_b["text"].as_str().unwrap_or_default().contains(marker_b));

    let cmd_marker = "MCP_BG_CMD_B_52d9";
    call_ok(
        &client,
        "command_run",
        json!({
            "profile_id": profile_id,
            "command_id": "greet",
            "args": {"name": cmd_marker},
            "session_id": sid_b,
            "background": true
        }),
    )
    .await?;
    call_ok(
        &client,
        "session_wait",
        json!({"session_id": sid_b, "text": cmd_marker, "timeout_ms": 15000, "interval_ms": 100}),
    )
    .await?;

    // Focus stays A after all background operations; explicit session_focus B
    // still honors the explicit user call.
    let focus_after_ops = call_ok(&client, "session_focus", json!({})).await?;
    assert_eq!(focus_after_ops["session_id"], sid_a.as_str());
    let explicit = call_ok(&client, "session_focus", json!({"session_id": sid_b})).await?;
    assert_eq!(explicit["session_id"], sid_b.as_str());

    let _ = call_ok(&client, "session_close", json!({"session_id": sid_b})).await?;
    let _ = call_ok(&client, "session_close", json!({"session_id": sid_a})).await?;
    let _ = client.cancel().await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Raw JSON-RPC interop over stdio
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stdio_raw_jsonrpc_initialize_list_and_call() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let mut child = tokio::process::Command::new(MCP_BIN)
        .arg("--socket")
        .arg(&core.socket)
        .env("RUST_LOG", "info")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("failed to spawn mcp-server for raw JSON-RPC test")?;
    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let mut lines = tokio::io::BufReader::new(stdout).lines();

    raw_initialize(&mut stdin, &mut lines).await?;

    // tools/list
    raw_send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    )
    .await?;
    let listed = raw_read_response(&mut lines, 2).await?;
    assert!(listed.get("error").is_none(), "tools/list failed: {listed}");
    let tools = listed["result"]["tools"]
        .as_array()
        .ok_or_else(|| anyhow!("tools/list result missing tools array: {listed}"))?;
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for required in REQUIRED_TOOLS {
        assert!(names.contains(required), "raw tools/list missing {required}: {names:?}");
    }

    // tools/call terminal_status
    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "terminal_status", "arguments": {}}
        }),
    )
    .await?;
    let called = raw_read_response(&mut lines, 3).await?;
    assert!(called.get("error").is_none(), "tools/call failed: {called}");
    let call_result = &called["result"];
    assert_ne!(call_result["isError"], json!(true), "unexpected tool error: {called}");
    let text = call_result["content"][0]["text"]
        .as_str()
        .ok_or_else(|| anyhow!("missing text content: {called}"))?;
    let payload: Value = serde_json::from_str(text).context("terminal_status text is not JSON")?;
    assert!(payload["version"].is_string());
    assert_eq!(payload["protocol_version"], 1);

    // tools/call error path: unknown session -> structured isError result.
    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {"name": "session_snapshot", "arguments": {"session_id": "missing-raw-e2e"}}
        }),
    )
    .await?;
    let failed_call = raw_read_response(&mut lines, 4).await?;
    assert!(failed_call.get("error").is_none(), "tool errors must be results: {failed_call}");
    assert_eq!(failed_call["result"]["isError"], true, "expected isError result: {failed_call}");
    let err_text = failed_call["result"]["content"][0]["text"]
        .as_str()
        .ok_or_else(|| anyhow!("missing error text content: {failed_call}"))?;
    let err_payload: Value = serde_json::from_str(err_text).context("error text is not JSON")?;
    assert_eq!(err_payload["code"], "not_found");

    // tools/call cancellation: session_wait stops promptly on
    // notifications/cancelled and returns structured code 'cancelled'.
    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {"name": "session_open", "arguments": {"profile_id": core.profile_id}}
        }),
    )
    .await?;
    let opened = raw_read_response(&mut lines, 5).await?;
    assert_eq!(opened["result"]["isError"], json!(false), "session_open failed: {opened}");
    let opened_payload = raw_tool_payload(&opened);
    let wait_sid = opened_payload["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("session_open missing session_id: {opened_payload}"))?
        .to_string();

    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "session_wait",
                "arguments": {
                    "session_id": wait_sid,
                    "text": "CANCEL_NEVER_APPEARS_MARKER",
                    "timeout_ms": 60000,
                    "interval_ms": 50
                }
            }
        }),
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let cancel_started = tokio::time::Instant::now();
    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": {"requestId": 6, "reason": "e2e cancel test"}
        }),
    )
    .await?;
    // MCP cancels the request and drops the wire response; confirm nothing for
    // id 6 arrives promptly while the server stays responsive.
    let cancel_deadline = tokio::time::Instant::now() + Duration::from_millis(600);
    let mut cancelled_response: Option<Value> = None;
    loop {
        match tokio::time::timeout_at(cancel_deadline, lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                let value: Value = serde_json::from_str(&line)
                    .with_context(|| format!("stdout line is not JSON-RPC: {line:?}"))?;
                if value.get("id").and_then(Value::as_u64) == Some(6) {
                    cancelled_response = Some(value);
                }
            }
            _ => break,
        }
    }
    assert!(
        cancelled_response.is_none(),
        "cancelled request must not deliver a response body: {cancelled_response:?}"
    );
    assert!(
        cancel_started.elapsed() < Duration::from_secs(2),
        "cancellation took {:?}",
        cancel_started.elapsed()
    );

    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {"name": "session_close", "arguments": {"session_id": wait_sid}}
        }),
    )
    .await?;
    let closed = raw_read_response(&mut lines, 7).await?;
    assert_eq!(closed["result"]["isError"], json!(false), "session_close failed: {closed}");

    drop(stdin);
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    let _ = child.kill().await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Core unavailable: structured error and no Core spawn
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stdio_e2e_core_unavailable_is_structured_error_and_never_spawns_core() -> Result<()> {
    let socket = unique_socket("missing");
    let missing_core = workspace_root()
        .join("target")
        .join("debug")
        .join("definitely-not-a-core-binary");
    assert!(!missing_core.exists());
    let client = connect_stdio_with(
        &socket,
        &[],
        &[("DOTTERM_CORE", missing_core.to_str().unwrap())],
    )
    .await?;
    let result = call_tool(&client, "terminal_status", json!({})).await?;
    assert_tool_error(&result, "core_unavailable");
    let value = result_json(&result);
    assert!(
        value["message"].as_str().unwrap_or_default().contains(&socket),
        "core_unavailable message should mention the socket: {value}"
    );
    // If the server had tried to launch Core via DOTTERM_CORE it would
    // fail with core_not_found; core_unavailable proves no spawn was attempted.
    assert_eq!(value["code"], "core_unavailable");
    assert!(!socket.is_empty());
    let _ = client.cancel().await;
    Ok(())
}

#[tokio::test]
async fn mcp_server_profile_flag_with_missing_core_exits_with_core_unavailable() -> Result<()> {
    let socket = unique_socket("missing-profile");
    let missing_core = workspace_root()
        .join("target")
        .join("debug")
        .join("definitely-not-a-core-binary");
    let output = tokio::process::Command::new(MCP_BIN)
        .arg("--socket")
        .arg(&socket)
        .arg("--profile")
        .arg(PROFILE_ID)
        .env("DOTTERM_CORE", &missing_core)
        .env("RUST_LOG", "warn")
        .stdin(Stdio::null())
        .output()
        .await
        .context("failed to run mcp-server --profile")?;
    assert!(!output.status.success(), "--profile without Core must exit non-zero");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("core_unavailable"), "stderr should be structured core_unavailable: {stderr}");
    // `core_unavailable` rather than `core_not_found` proves no Core launch was attempted.
    assert!(!stderr.contains("core_not_found"), "stderr must not report a missing Core binary: {stderr}");
    Ok(())
}

// ---------------------------------------------------------------------------
// `--profile` default session + `--close-on-exit`
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stdio_profile_flag_opens_default_session_and_tools_omit_session_id() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let profile_id = core.profile_id.clone();
    let client = connect_stdio_with(
        &core.socket,
        &["--profile", &profile_id],
        &[],
    )
    .await?;

    // session_snapshot without session_id uses the default session.
    let snapshot = call_tool(&client, "session_snapshot", json!({})).await?;
    assert_eq!(snapshot.is_error, Some(false), "snapshot failed: {}", result_text(&snapshot));
    let snapshot = result_json(&snapshot);
    let sid = snapshot["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("snapshot missing session_id: {snapshot}"))?
        .to_string();
    assert!(!sid.is_empty());

    // resize without session_id.
    let resized = call_ok(&client, "session_resize", json!({"cols": 90, "rows": 25})).await?;
    assert_eq!(resized["resized"], true);
    assert_eq!(resized["session_id"], sid.as_str());

    // input + wait without session_id.
    call_ok(&client, "session_input", json!({"data": "echo MCP_DEFAULT_OK"})).await?;
    let waited = call_ok(
        &client,
        "session_wait",
        json!({"text": "MCP_DEFAULT_OK", "timeout_ms": 15000, "interval_ms": 100}),
    )
    .await?;
    assert_eq!(waited["matched"], true);
    assert_eq!(waited["session_id"], sid.as_str());

    // command_run without session_id routes to the default session.
    let ran = call_ok(
        &client,
        "command_run",
        json!({
            "profile_id": profile_id,
            "command_id": "greet",
            "args": {"name": "DEFCMD"}
        }),
    )
    .await?;
    assert_eq!(ran["sent"], true);
    assert_eq!(ran["target"], format!("session:{sid}"));
    call_ok(
        &client,
        "session_wait",
        json!({"text": "DEFCMD", "timeout_ms": 15000, "interval_ms": 100}),
    )
    .await?;

    // close without session_id closes the default session.
    let closed = call_ok(&client, "session_close", json!({})).await?;
    assert_eq!(closed["closed"], true);
    assert_eq!(closed["session_id"], sid.as_str());

    let _ = client.cancel().await;
    Ok(())
}

#[tokio::test]
async fn stdio_without_profile_requires_session_id() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let client = connect_stdio(&core.socket).await?;
    expect_tool_error(&client, "session_snapshot", json!({}), "invalid_argument").await?;
    expect_tool_error(&client, "session_resize", json!({"cols": 80, "rows": 24}), "invalid_argument").await?;
    expect_tool_error(&client, "session_wait", json!({"text": "x"}), "invalid_argument").await?;
    expect_tool_error(&client, "session_input", json!({"data": "x"}), "invalid_argument").await?;
    expect_tool_error(&client, "session_close", json!({}), "invalid_argument").await?;
    let _ = client.cancel().await;
    Ok(())
}

/// Drive a raw stdio child: initialize, open the default profile session,
/// capture its id, then close stdin so the server exits gracefully.
async fn raw_profile_session_and_exit(
    socket: &str,
    extra_args: &[&str],
) -> Result<String> {
    let mut command = tokio::process::Command::new(MCP_BIN);
    command
        .arg("--socket")
        .arg(socket)
        .arg("--profile")
        .arg(PROFILE_ID);
    for arg in extra_args {
        command.arg(arg);
    }
    let mut child = command
        .env("RUST_LOG", "warn")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("failed to spawn mcp-server")?;
    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    raw_initialize(&mut stdin, &mut lines).await?;
    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "session_snapshot", "arguments": {}}
        }),
    )
    .await?;
    let response = raw_read_response(&mut lines, 2).await?;
    assert_ne!(response["result"]["isError"], json!(true), "snapshot failed: {response}");
    let payload = raw_tool_payload(&response);
    let sid = payload["session_id"]
        .as_str()
        .ok_or_else(|| anyhow!("snapshot payload missing session_id: {payload}"))?
        .to_string();
    // Close stdin -> stdio MCP service ends -> runner runs close-on-exit hooks.
    drop(stdin);
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .context("timed out waiting for mcp-server exit after stdin EOF")??;
    assert!(status.success(), "mcp-server should exit cleanly after stdin EOF: {status}");
    Ok(sid)
}

#[tokio::test]
async fn stdio_exit_keeps_sessions_by_default_and_close_on_exit_closes_them() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    // Default: session survives MCP server exit.
    let sid = raw_profile_session_and_exit(&core.socket, &[]).await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ids = core_session_ids(&core.socket)?;
    assert!(ids.iter().any(|id| id == &sid), "session {sid} must survive server exit: {ids:?}");
    // Clean up the kept session through Core.
    let _ = core_request(&core.socket, Request::SessionClose { session_id: sid.clone() })?;

    // --close-on-exit: session is closed when the server exits.
    let sid2 = raw_profile_session_and_exit(&core.socket, &["--close-on-exit"]).await?;
    assert_ne!(sid, sid2);
    assert!(
        wait_until_session_gone(&core.socket, &sid2).await,
        "session {sid2} should be closed on server exit with --close-on-exit"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Permissions (global.mcp_server.permissions) + hard-forbidden secret access
// ---------------------------------------------------------------------------

#[tokio::test]
async fn permissions_default_allow_deny_overrides_allow() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let _guard = GlobalProfileGuard::set(
        &core.socket,
        r#"schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  permissions:
    default: allow
    tools:
      allow: []
      deny: [session.list, session_close]
"#,
    )?;
    let client = connect_stdio(&core.socket).await?;
    // deny wins over allow and over default allow (tool name + canonical name).
    expect_tool_error(&client, "session_list", json!({}), "mcp_tool_not_allowed").await?;
    expect_tool_error(&client, "session_close", json!({"session_id": "s-x"}), "mcp_tool_not_allowed").await?;
    // Unlisted tools follow default allow.
    let profiles = call_ok(&client, "profile_list", json!({})).await?;
    assert!(profiles["profiles"].is_array());
    let _ = client.cancel().await;
    Ok(())
}

#[tokio::test]
async fn permissions_allow_whitelist_restricts_tools_and_accepts_canonical_names() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let _guard = GlobalProfileGuard::set(
        &core.socket,
        r#"schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  permissions:
    default: allow
    tools:
      allow: [terminal_status, session.list]
"#,
    )?;
    let client = connect_stdio(&core.socket).await?;
    // Whitelist active: listed tool + canonical name allowed.
    call_ok(&client, "terminal_status", json!({})).await?;
    call_ok(&client, "session_list", json!({})).await?;
    // Tools outside the whitelist are denied even with default allow.
    expect_tool_error(&client, "profile_list", json!({}), "mcp_tool_not_allowed").await?;
    expect_tool_error(
        &client,
        "command_run",
        json!({"profile_id": PROFILE_ID, "command_id": "greet"}),
        "mcp_tool_not_allowed",
    )
    .await?;
    let _ = client.cancel().await;
    Ok(())
}

#[tokio::test]
async fn permissions_default_deny_and_hard_forbidden_secret_access() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let _guard = GlobalProfileGuard::set(
        &core.socket,
        r#"schema_version: 1
id: global
kind: global
mcp_server:
  enabled: true
  permissions:
    default: deny
    tools:
      allow: [terminal_status, secret_get, secret_read, keychain_read, not_a_tool]
"#,
    )?;
    let client = connect_stdio(&core.socket).await?;
    // Explicitly allowed tool works.
    call_ok(&client, "terminal_status", json!({})).await?;
    // default deny blocks everything else.
    expect_tool_error(&client, "profile_list", json!({}), "mcp_tool_not_allowed").await?;
    expect_tool_error(&client, "session_list", json!({}), "mcp_tool_not_allowed").await?;

    // Secret tools do not exist and cannot be allowed by any configuration.
    for forbidden in ["secret_get", "secret_read", "keychain_read", "secret.resolve"] {
        let result = client
            .call_tool(CallToolRequestParams::new(forbidden))
            .await;
        assert!(
            result.is_err(),
            "forbidden secret tool '{forbidden}' must not be callable: {result:?}"
        );
    }
    // No tool listed contains secret/keychain names.
    let tools = client.list_all_tools().await?;
    for name in tool_names(&tools) {
        let lower = name.to_ascii_lowercase();
        assert!(!lower.contains("secret") && !lower.contains("keychain"), "leaked tool: {name}");
    }
    let _ = client.cancel().await;

    // Validate global Profile directly through Core.
    let response = core_request(
        &core.socket,
        Request::ProfileValidate {
            id: "global".into(),
        },
    )?;
    let codes: Vec<String> = match response {
        Response::Diagnostics(diags) => diags.into_iter().map(|d| d.code).collect(),
        other => bail!("unexpected validate response: {other:?}"),
    };
    for expected in [
        "profile.semantic.mcp_forbidden_tool",
        "profile.semantic.mcp_unknown_tool",
    ] {
        assert!(
            codes.iter().any(|c| c == expected),
            "global diagnostics missing {expected}: {codes:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn mcp_server_disabled_and_transport_gating() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let client = connect_stdio(&core.socket).await?;
    {
        let _guard = GlobalProfileGuard::set(
            &core.socket,
            "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n",
        )?;
        expect_tool_error(&client, "terminal_status", json!({}), "mcp_server_disabled").await?;
    }
    {
        let _guard = GlobalProfileGuard::set(
            &core.socket,
            "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [streamable-http]\n  http:\n    auth:\n      token_secret: secret://mcp/e2e/token\n",
        )?;
        expect_tool_error(&client, "terminal_status", json!({}), "mcp_transport_disabled").await?;
    }
    // Default config restored: tools work again.
    call_ok(&client, "terminal_status", json!({})).await?;
    let _ = client.cancel().await;
    Ok(())
}

#[tokio::test]
async fn profile_show_returns_only_secret_references() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let _guard = GlobalProfileGuard::set(
        &core.socket,
        "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  http:\n    auth:\n      token_secret: secret://mcp/e2e/token\n",
    )?;
    let client = connect_stdio(&core.socket).await?;
    let shown = call_ok(&client, "profile_show", json!({"id": "global"})).await?;
    let content = shown["profile"]["content"].as_str().unwrap();
    assert!(content.contains("secret://mcp/e2e/token"));
    // No secret request/read tool can be reached through profile tools either.
    expect_tool_error(
        &client,
        "profile_show",
        json!({"id": "global", "resolve_secrets": true}),
        "invalid_argument",
    )
    .await?;
    let _ = client.cancel().await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Streamable HTTP: auth middleware + real Core
// ---------------------------------------------------------------------------

async fn raw_http_first_bytes(
    addr: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<String> {
    raw_http_with_host(addr, addr, headers, body).await
}

async fn raw_http_with_host(
    addr: &str,
    host: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .with_context(|| format!("cannot connect to {addr}"))?;
    let mut request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (key, value) in headers {
        request.push_str(&format!("{key}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    // The server may reject an oversized body before consuming it; ignore a
    // broken-pipe write error and still read the response.
    let _ = stream.write_all(request.as_bytes()).await;
    let mut buf = vec![0u8; 8192];
    let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
        .await
        .context("timed out reading HTTP response")?
        .context("HTTP read failed")?;
    Ok(String::from_utf8_lossy(&buf[..n]).to_string())
}

fn status_code(response: &str) -> u16 {
    response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

const INITIALIZE_BODY: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"http-raw-e2e","version":"0.1.0"}}}"#;

#[tokio::test]
async fn http_router_requires_bearer_and_serves_mcp_authenticated() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let _guard = GlobalProfileGuard::set(
        &core.socket,
        "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [stdio, streamable-http]\n  http:\n    auth:\n      token_secret: secret://mcp/e2e/in-process\n",
    )?;
    let token_text = "in-process-secret-token-4f9a";
    let ctx = std::sync::Arc::new(ServerContext::new(core.socket.clone(), TransportMode::Http));
    let router = build_http_router(ctx, SecretValue::from_plain(token_text));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let addr_text = addr.to_string();
    let server = tokio::spawn(async move {
        let app = router.into_make_service_with_connect_info::<std::net::SocketAddr>();
        let _ = axum::serve(listener, app).await;
    });

    // Missing Authorization -> 401.
    let response = raw_http_first_bytes(&addr_text, &[], INITIALIZE_BODY).await?;
    assert_eq!(status_code(&response), 401, "missing token must be 401: {response}");
    assert!(response.contains("unauthorized"));
    assert!(!response.contains(token_text));
    // Wrong token -> 401.
    let response = raw_http_first_bytes(
        &addr_text,
        &[("Authorization", "Bearer wrong-token")],
        INITIALIZE_BODY,
    )
    .await?;
    assert_eq!(status_code(&response), 401, "wrong token must be 401: {response}");
    assert!(!response.contains("wrong-token"));
    assert!(!response.contains(token_text));

    // Correct token -> real rmcp Streamable HTTP handshake + tool call.
    let uri = format!("http://{addr_text}/mcp");
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(uri).auth_header(token_text),
    );
    let client = tokio::time::timeout(Duration::from_secs(20), ().serve(transport))
        .await
        .context("timed out waiting for authenticated Streamable HTTP handshake")?
        .context("authenticated Streamable HTTP handshake failed")?;
    let tools = client.list_all_tools().await?;
    let names = tool_names(&tools);
    for required in REQUIRED_TOOLS {
        assert!(names.iter().any(|n| n == required), "HTTP tools/list missing {required}: {names:?}");
    }
    let status = call_ok(&client, "terminal_status", json!({})).await?;
    assert!(status["version"].is_string());
    let sessions = call_ok(&client, "session_list", json!({})).await?;
    assert!(sessions["sessions"].is_array());
    // Token must not appear in tool results.
    assert!(!sessions.to_string().contains(token_text));
    let _ = client.cancel().await;
    server.abort();
    Ok(())
}

fn free_loopback_port() -> Result<u16> {
    let listener = StdTcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

struct HttpServerGuard {
    child: tokio::process::Child,
}

impl Drop for HttpServerGuard {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

async fn wait_http_ready(child: &mut tokio::process::Child, addr: &str, stderr_path: &Path) -> Result<()> {
    for _ in 0..100 {
        if let Ok(Some(status)) = child.try_wait() {
            let logs = fs::read_to_string(stderr_path).unwrap_or_default();
            bail!("mcp-server http exited early ({status}): {logs}");
        }
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let logs = fs::read_to_string(stderr_path).unwrap_or_default();
    bail!("mcp-server Streamable HTTP did not start on {addr}: {logs}");
}

#[tokio::test]
async fn http_binary_enforces_bearer_token_with_keychain_secret() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let secret_uri = format!("secret://mcp/e2e-{}/token", std::process::id());
    let token_text = format!("e2e-http-token-{}-9f3a", std::process::id());
    let resolver = SecretResolver::default();
    if resolver.set(&secret_uri, &token_text).is_err() {
        eprintln!("skipping keychain-backed HTTP auth test: OS keychain backend unavailable");
        return Ok(());
    }
    let _cleanup = SecretCleanup {
        resolver: resolver.clone(),
        uri: secret_uri.clone(),
    };
    let _guard = GlobalProfileGuard::set(
        &core.socket,
        &format!(
            "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [stdio, streamable-http]\n  http:\n    bind: 127.0.0.1:{}\n    auth:\n      token_secret: {secret_uri}\n",
            free_loopback_port()?
        ),
    )?;
    let port = free_loopback_port()?;
    let addr = format!("127.0.0.1:{port}");
    let log_path = env::temp_dir().join(format!("pt-mcp-http-e2e-{}.log", std::process::id()));
    let log_file = fs::File::create(&log_path)?;
    let log_err = log_file.try_clone()?;
    let child = tokio::process::Command::new(MCP_BIN)
        .arg("--socket")
        .arg(&core.socket)
        .arg("--transport")
        .arg("http")
        .arg("--bind")
        .arg(&addr)
        .env("RUST_LOG", "rmcp=debug,dotterm_mcp_server=debug")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_err))
        .spawn()
        .context("failed to spawn mcp-server http child")?;
    let mut guard = HttpServerGuard { child };
    wait_http_ready(&mut guard.child, &addr, &log_path).await?;

    // 401 without / with wrong token, no token leak in body or logs.
    let missing = raw_http_first_bytes(&addr, &[], INITIALIZE_BODY).await?;
    assert_eq!(status_code(&missing), 401, "missing token: {missing}");
    let wrong = raw_http_first_bytes(
        &addr,
        &[("Authorization", "Bearer not-the-token")],
        INITIALIZE_BODY,
    )
    .await?;
    assert_eq!(status_code(&wrong), 401, "wrong token: {wrong}");
    assert!(!wrong.contains(&token_text));
    assert!(!wrong.contains("not-the-token"));

    // Valid token -> full MCP handshake and tool call.
    let uri = format!("http://{addr}/mcp");
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(uri).auth_header(token_text.clone()),
    );
    let client = tokio::time::timeout(Duration::from_secs(20), ().serve(transport))
        .await
        .context("timed out waiting for HTTP MCP handshake")?
        .context("HTTP MCP handshake failed")?;
    let tools = client.list_all_tools().await?;
    let names = tool_names(&tools);
    for required in REQUIRED_TOOLS {
        assert!(names.iter().any(|n| n == required), "HTTP tools/list missing {required}: {names:?}");
    }
    let status = call_ok(&client, "terminal_status", json!({})).await?;
    assert!(status["version"].is_string());
    let sessions = call_ok(&client, "session_list", json!({})).await?;
    assert!(!sessions.to_string().contains(&token_text));
    // profile_show of global returns the secret:// reference only, never the resolved token.
    let shown = call_ok(&client, "profile_show", json!({"id": "global"})).await?;
    let content = shown["profile"]["content"].as_str().unwrap_or_default();
    assert!(content.contains(&secret_uri));
    assert!(!content.contains(&token_text));
    let _ = client.cancel().await;
    drop(guard);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let logs = fs::read_to_string(&log_path).unwrap_or_default();
    assert!(!logs.contains(&token_text), "token must never appear in logs");
    let _ = fs::remove_file(&log_path);
    Ok(())
}

struct SecretCleanup {
    resolver: SecretResolver,
    uri: String,
}

impl Drop for SecretCleanup {
    fn drop(&mut self) {
        let _ = self.resolver.delete(&self.uri);
    }
}

#[tokio::test]
async fn http_binary_refuses_start_without_token_or_when_disabled() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    // Missing token on an HTTP-enabled config -> refuse to start.
    {
        let _guard = GlobalProfileGuard::set(
            &core.socket,
            "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [streamable-http]\n  http:\n    bind: 127.0.0.1:8787\n",
        )?;
        let output = tokio::process::Command::new(MCP_BIN)
            .arg("--socket")
            .arg(&core.socket)
            .args(["--transport", "http", "--bind", "127.0.0.1:0"])
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .output()
            .await
            .context("failed to run mcp-server http without token")?;
        assert!(!output.status.success(), "HTTP without token must refuse to start");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("mcp_http_token_required"),
            "stderr should report mcp_http_token_required: {stderr}"
        );
    }
    // Disabled MCP server -> refuse to start.
    {
        let _guard = GlobalProfileGuard::set(
            &core.socket,
            "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n",
        )?;
        let output = tokio::process::Command::new(MCP_BIN)
            .arg("--socket")
            .arg(&core.socket)
            .args(["--transport", "http"])
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .output()
            .await
            .context("failed to run mcp-server http disabled")?;
        assert!(!output.status.success(), "disabled MCP server must refuse to start");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("mcp_server_disabled"), "stderr: {stderr}");
    }
    // HTTP transport not listed in transports -> refuse to start.
    {
        let _guard = GlobalProfileGuard::set(
            &core.socket,
            "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [stdio]\n",
        )?;
        let output = tokio::process::Command::new(MCP_BIN)
            .arg("--socket")
            .arg(&core.socket)
            .args(["--transport", "http"])
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .output()
            .await
            .context("failed to run mcp-server http transport-disabled")?;
        assert!(!output.status.success(), "HTTP transport not enabled must refuse to start");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("mcp_transport_disabled"), "stderr: {stderr}");
    }
    Ok(())
}

#[tokio::test]
async fn http_startup_without_core_reports_core_unavailable() -> Result<()> {
    let socket = unique_socket("http-missing-core");
    let missing_core = workspace_root()
        .join("target")
        .join("debug")
        .join("definitely-not-a-core-binary");
    let output = tokio::process::Command::new(MCP_BIN)
        .arg("--socket")
        .arg(&socket)
        .args(["--transport", "http", "--bind", "127.0.0.1:0"])
        .env("DOTTERM_CORE", &missing_core)
        .env("RUST_LOG", "warn")
        .stdin(Stdio::null())
        .output()
        .await
        .context("failed to run mcp-server http without core")?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("core_unavailable"), "stderr: {stderr}");
    assert!(!stderr.contains("core_not_found"), "must not attempt to launch Core: {stderr}");
    Ok(())
}

#[tokio::test]
async fn help_lists_transports_and_options() -> Result<()> {
    let output = tokio::process::Command::new(MCP_BIN)
        .arg("--help")
        .stdin(Stdio::null())
        .output()
        .await
        .context("failed to run mcp-server --help")?;
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    for needle in [
        "--socket",
        "--transport",
        "--bind",
        "--profile",
        "--close-on-exit",
        "stdio",
        "http",
        "token",
    ] {
        assert!(stdout.contains(needle), "--help missing {needle}: {stdout}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `cli mcp`: reuses the MCP Server library, never starts Core
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cli_mcp_profile_does_not_start_core_and_reports_core_unavailable() -> Result<()> {
    let Some(cli_bin) = locate_cli_binary() else {
        eprintln!("skipping `cli mcp` e2e test: target/debug/dotterm binary not found (run `cargo build -p dotterm-cli`)");
        return Ok(());
    };
    let socket = unique_socket("cli-mcp-missing-core");
    let missing_core = workspace_root()
        .join("target")
        .join("debug")
        .join("definitely-not-a-core-binary");
    let output = tokio::process::Command::new(&cli_bin)
        .arg("--socket")
        .arg(&socket)
        .arg("mcp")
        .arg("--profile")
        .arg(PROFILE_ID)
        .env("DOTTERM_CORE", &missing_core)
        .stdin(Stdio::null())
        .output()
        .await
        .context("failed to run cli mcp --profile")?;
    assert!(!output.status.success(), "cli mcp --profile without Core must exit non-zero");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("core_unavailable"), "stderr: {stderr}");
    assert!(!stderr.contains("core_not_found"), "cli mcp must not attempt to launch Core: {stderr}");
    assert!(output.stdout.is_empty(), "stdout must stay clean for MCP frames: {:?}", String::from_utf8_lossy(&output.stdout));
    Ok(())
}

#[tokio::test]
async fn cli_mcp_runs_stdio_mcp_without_core_and_tools_report_core_unavailable() -> Result<()> {
    let Some(cli_bin) = locate_cli_binary() else {
        eprintln!("skipping `cli mcp` e2e test: target/debug/dotterm binary not found");
        return Ok(());
    };
    let socket = unique_socket("cli-mcp-stdio");
    let missing_core = workspace_root()
        .join("target")
        .join("debug")
        .join("definitely-not-a-core-binary");
    let mut child = tokio::process::Command::new(&cli_bin)
        .arg("--socket")
        .arg(&socket)
        .arg("mcp")
        .env("DOTTERM_CORE", &missing_core)
        .env("RUST_LOG", "warn")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("failed to spawn cli mcp")?;
    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    raw_initialize(&mut stdin, &mut lines).await?;
    raw_send(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    )
    .await?;
    let listed = raw_read_response(&mut lines, 2).await?;
    let tools = listed["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for required in REQUIRED_TOOLS {
        assert!(names.contains(required), "cli mcp tools/list missing {required}: {names:?}");
    }
    raw_send(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "terminal_status", "arguments": {}}
        }),
    )
    .await?;
    let called = raw_read_response(&mut lines, 3).await?;
    assert_eq!(called["result"]["isError"], true, "expected core_unavailable tool error: {called}");
    let payload = raw_tool_payload(&called);
    assert_eq!(payload["code"], "core_unavailable");
    // No Core process was spawned for the socket (connect still fails).
    assert!(!core_ready(&socket));
    drop(stdin);
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    let _ = child.kill().await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Core-embedded Streamable HTTP (auto_start + access/limits + hot reload)
// ---------------------------------------------------------------------------

fn mcp_http_status(socket: &str) -> Result<dotterm_protocol::McpServerStatus> {
    match core_request(socket, Request::McpHttpStatus)? {
        Response::McpStatus { servers } => servers
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("mcp.httpStatus returned no entry")),
        other => bail!("unexpected mcp.httpStatus response: {other:?}"),
    }
}

async fn wait_mcp_http_state(
    socket: &str,
    expected: dotterm_protocol::McpState,
    timeout: Duration,
) -> Result<dotterm_protocol::McpServerStatus> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let status = mcp_http_status(socket)?;
        if status.state == expected {
            return Ok(status);
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out waiting for embedded MCP HTTP state {expected:?}; last={status:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_tcp_open(addr: &str, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_tcp_closed(addr: &str, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if tokio::net::TcpStream::connect(addr).await.is_err() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_raw_status(
    addr: &str,
    headers: &[(&str, &str)],
    expected: u16,
    timeout: Duration,
) -> Result<String> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut last = String::new();
    loop {
        if let Ok(response) = raw_http_first_bytes(addr, headers, INITIALIZE_BODY).await {
            if status_code(&response) == expected {
                return Ok(response);
            }
            last = response;
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out waiting for HTTP {expected} on {addr}; last response: {last}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn embedded_global_yaml(port: u16, token_uri: &str, extra_http: &str) -> String {
    format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nmcp_server:\n  enabled: true\n  transports: [stdio, streamable-http]\n  http:\n    auto_start: true\n    bind: 127.0.0.1:{port}\n    auth:\n      token_secret: {token_uri}\n{extra_http}"
    )
}

async fn connect_http_client(addr: &str, token: &str) -> Result<RunningService<RoleClient, ()>> {
    let uri = format!("http://{addr}/mcp");
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(uri).auth_header(token.to_string()),
    );
    tokio::time::timeout(Duration::from_secs(20), ().serve(transport))
        .await
        .context("timed out waiting for embedded HTTP MCP handshake")?
        .context("embedded HTTP MCP handshake failed")
}

#[tokio::test]
async fn embedded_core_http_autostart_auth_host_origin_limits_and_tool_source() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let resolver = SecretResolver::default();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let secret_uri = format!("secret://mcp/embedded-{}-{nanos}/token", std::process::id());
    let token = format!("embedded-token-{}-{nanos}", std::process::id());
    if resolver.set(&secret_uri, &token).is_err() {
        eprintln!("skipping embedded Core HTTP test: OS keychain backend unavailable");
        return Ok(());
    }
    let _cleanup = SecretCleanup {
        resolver: resolver.clone(),
        uri: secret_uri.clone(),
    };
    let port = free_loopback_port()?;
    let addr = format!("127.0.0.1:{port}");
    let allowed_origin = format!("http://127.0.0.1:{port}");
    let extra = format!(
        "    access:\n      allowed_origins: [\"{allowed_origin}\"]\n    limits:\n      max_body_bytes: 1024\n"
    );
    let _guard = GlobalProfileGuard::set(&core.socket, &embedded_global_yaml(port, &secret_uri, &extra))?;
    let status = wait_mcp_http_state(&core.socket, dotterm_protocol::McpState::Connected, Duration::from_secs(15)).await?;
    assert!(status.enabled);
    assert_eq!(status.auto_start, Some(true));
    assert!(status.connected);
    assert_eq!(status.bind.as_deref(), Some(addr.as_str()));
    assert!(!serde_json::to_string(&status)?.contains(&token));
    assert!(wait_tcp_open(&addr, Duration::from_secs(5)).await, "embedded HTTP listener not reachable");

    // Missing / wrong token -> generic 401, no token leak.
    let missing = raw_http_first_bytes(&addr, &[], INITIALIZE_BODY).await?;
    assert_eq!(status_code(&missing), 401, "missing token: {missing}");
    let wrong = raw_http_first_bytes(
        &addr,
        &[("Authorization", "Bearer wrong-token")],
        INITIALIZE_BODY,
    )
    .await?;
    assert_eq!(status_code(&wrong), 401, "wrong token: {wrong}");
    assert!(!wrong.contains("wrong-token"));
    assert!(!wrong.contains(&token));

    // Host header mismatch (DNS rebinding) -> 403 without policy details.
    let bad_host = raw_http_with_host(
        &addr,
        "evil.example:8787",
        &[("Authorization", &format!("Bearer {token}"))],
        INITIALIZE_BODY,
    )
    .await?;
    assert_eq!(status_code(&bad_host), 403, "bad Host: {bad_host}");
    assert!(!bad_host.contains("allowed_hosts"));
    assert!(!bad_host.contains(&token));

    // Origin: disallowed -> 403; allowed -> passes access and reaches auth (401).
    let bad_origin = raw_http_first_bytes(
        &addr,
        &[
            ("Authorization", &format!("Bearer {token}")),
            ("Origin", "http://evil.example"),
        ],
        INITIALIZE_BODY,
    )
    .await?;
    assert_eq!(status_code(&bad_origin), 403, "bad Origin: {bad_origin}");
    let allowed_origin_resp = raw_http_first_bytes(
        &addr,
        &[("Origin", &allowed_origin)],
        INITIALIZE_BODY,
    )
    .await?;
    assert_eq!(
        status_code(&allowed_origin_resp),
        401,
        "allowed Origin must reach bearer auth: {allowed_origin_resp}"
    );

    // Body over configured limit -> 413.
    let oversized = format!("{{\"jsonrpc\":\"2.0\",\"pad\":\"{}\"}}", "x".repeat(2048));
    let too_large = raw_http_first_bytes(
        &addr,
        &[("Authorization", &format!("Bearer {token}"))],
        &oversized,
    )
    .await?;
    assert_eq!(status_code(&too_large), 413, "oversized body: {too_large}");

    // Real MCP client: 16 tools, session I/O with source=mcp, no token leak.
    let client = connect_http_client(&addr, &token).await?;
    let tools = client.list_all_tools().await?;
    let names = tool_names(&tools);
    for required in REQUIRED_TOOLS {
        assert!(
            names.iter().any(|n| n == required),
            "embedded tools/list missing {required}: {names:?}"
        );
    }
    let status_json = call_ok(&client, "terminal_status", json!({})).await?;
    assert!(status_json["version"].is_string());
    let opened = call_ok(&client, "session_open", json!({"profile_id": PROFILE_ID})).await?;
    let session_id = opened["session_id"].as_str().unwrap().to_string();
    let input = call_ok(
        &client,
        "session_input",
        json!({"session_id": session_id, "data": "echo EMBED_MCP_OK"}),
    )
    .await?;
    assert_eq!(input["source"], "mcp", "input must be audited with source=mcp: {input}");
    let waited = call_ok(
        &client,
        "session_wait",
        json!({"session_id": session_id, "text": "EMBED_MCP_OK", "timeout_ms": 10000}),
    )
    .await?;
    assert_eq!(waited["matched"], true);
    let _ = call_ok(&client, "session_close", json!({"session_id": session_id})).await?;
    let shown = call_ok(&client, "profile_show", json!({"id": "global"})).await?;
    let content = shown["profile"]["content"].as_str().unwrap_or_default();
    assert!(content.contains(&secret_uri));
    assert!(!content.contains(&token));
    assert!(!shown.to_string().contains(&token));
    let _ = client.cancel().await;

    // CLI core status exposes read-only MCP HTTP state without the token.
    if let Some(cli_bin) = locate_cli_binary() {
        let output = tokio::process::Command::new(&cli_bin)
            .arg("--socket")
            .arg(&core.socket)
            .arg("core")
            .arg("status")
            .output()
            .await
            .context("failed to run cli core status")?;
        assert!(output.status.success(), "cli core status failed");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("\"mcp_http\""), "core status missing mcp_http: {stdout}");
        assert!(stdout.contains("\"connected\": true"), "core status not connected: {stdout}");
        assert!(stdout.contains(&port.to_string()));
        assert!(!stdout.contains(&token), "token leaked in core status");
    }

    // Dropping the guard restores the default global profile -> hot stop and
    // port release without restarting Core.
    drop(_guard);
    let stopped = wait_mcp_http_state(&core.socket, dotterm_protocol::McpState::Stopped, Duration::from_secs(15)).await?;
    assert!(!stopped.connected);
    assert!(wait_tcp_closed(&addr, Duration::from_secs(5)).await, "port not released after hot disable");
    std::net::TcpListener::bind(&addr).context("released embedded HTTP port must be bindable")?;
    Ok(())
}

#[tokio::test]
async fn embedded_core_http_access_controls_trusted_proxy_hot_rebind_and_permissions() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let resolver = SecretResolver::default();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let secret_uri = format!("secret://mcp/embedded-access-{}-{nanos}/token", std::process::id());
    let token = format!("embedded-access-token-{}-{nanos}", std::process::id());
    if resolver.set(&secret_uri, &token).is_err() {
        eprintln!("skipping embedded Core HTTP access test: OS keychain backend unavailable");
        return Ok(());
    }
    let _cleanup = SecretCleanup {
        resolver: resolver.clone(),
        uri: secret_uri.clone(),
    };
    let port1 = free_loopback_port()?;
    let port2 = free_loopback_port()?;
    while port2 == port1 {
        return Err(anyhow!("free ports collided; retry"));
    }
    let addr1 = format!("127.0.0.1:{port1}");
    let addr2 = format!("127.0.0.1:{port2}");
    let auth = format!("Bearer {token}");

    // 1) Default access: loopback allowed; untrusted XFF headers are ignored.
    let _guard = GlobalProfileGuard::set(&core.socket, &embedded_global_yaml(port1, &secret_uri, ""))?;
    wait_mcp_http_state(&core.socket, dotterm_protocol::McpState::Connected, Duration::from_secs(15)).await?;
    let spoofed = raw_http_first_bytes(
        &addr1,
        &[("X-Forwarded-For", "203.0.113.9")],
        INITIALIZE_BODY,
    )
    .await?;
    assert_eq!(status_code(&spoofed), 401, "untrusted XFF must be ignored: {spoofed}");

    // 2) Configure trusted proxy -> spoofed/untrusted client now hits loopback allow -> 403.
    write_global_profile(
        &core.socket,
        &embedded_global_yaml(
            port1,
            &secret_uri,
            "    access:\n      trusted_proxies: [127.0.0.1/32]\n",
        ),
    )?;
    let via_proxy = wait_raw_status(
        &addr1,
        &[
            ("Authorization", &auth),
            ("X-Forwarded-For", "203.0.113.9"),
        ],
        403,
        Duration::from_secs(10),
    )
    .await?;
    assert!(!via_proxy.contains("203.0.113.9"), "403 must not expose policy details");
    // Direct peer still allowed (401 without token, not 403).
    let direct = wait_raw_status(&addr1, &[], 401, Duration::from_secs(10)).await?;
    assert!(direct.contains("unauthorized"));

    // 3) Deny loopback explicitly -> 403 (deny wins).
    write_global_profile(
        &core.socket,
        &embedded_global_yaml(
            port1,
            &secret_uri,
            "    access:\n      deny: [127.0.0.1/32]\n",
        ),
    )?;
    wait_raw_status(
        &addr1,
        &[("Authorization", &auth)],
        403,
        Duration::from_secs(10),
    )
    .await?;

    // 4) Hot rebind to a new port, restoring default loopback access.
    write_global_profile(
        &core.socket,
        &embedded_global_yaml(port2, &secret_uri, ""),
    )?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let status = mcp_http_status(&core.socket)?;
        if status.state == dotterm_protocol::McpState::Connected
            && status.bind.as_deref() == Some(addr2.as_str())
        {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out waiting for rebind to {addr2}: {status:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(wait_tcp_open(&addr2, Duration::from_secs(5)).await);
    assert!(wait_tcp_closed(&addr1, Duration::from_secs(5)).await, "old port must be released");
    let rebound = wait_raw_status(&addr2, &[], 401, Duration::from_secs(5)).await?;
    assert_eq!(status_code(&rebound), 401);

    // 5) Permission deny hot-reloads per call (no listener restart needed).
    write_global_profile(
        &core.socket,
        &embedded_global_yaml(
            port2,
            &secret_uri,
            "  permissions:\n    default: allow\n    tools:\n      deny: [session_input]\n",
        ),
    )?;
    let client = connect_http_client(&addr2, &token).await?;
    expect_tool_error(&client, "session_input", json!({"data": "x"}), "mcp_tool_not_allowed").await?;
    // Allowed tool still works with the same listener.
    let status_json = call_ok(&client, "terminal_status", json!({})).await?;
    assert!(status_json["version"].is_string());
    let _ = client.cancel().await;
    assert_eq!(mcp_http_status(&core.socket)?.state, dotterm_protocol::McpState::Connected);
    Ok(())
}

#[tokio::test]
async fn embedded_core_http_token_unavailable_and_invalid_config_stay_failed_without_crash() -> Result<()> {
    let Some(core) = setup_core().await? else {
        return Ok(());
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let missing_uri = format!("secret://mcp/missing-{}-{nanos}/token", std::process::id());
    let port = free_loopback_port()?;
    let addr = format!("127.0.0.1:{port}");
    let _guard = GlobalProfileGuard::set(&core.socket, &embedded_global_yaml(port, &missing_uri, ""))?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let status = mcp_http_status(&core.socket)?;
        if status.state == dotterm_protocol::McpState::Failed {
            let error = status.error.clone().unwrap_or_default();
            assert!(
                error.contains("mcp_http_token_unavailable"),
                "expected token unavailable error: {error}"
            );
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out waiting for token-unavailable status: {status:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!wait_tcp_open(&addr, Duration::from_millis(300)).await, "listener must not start without token");
    // Core stays healthy: RPC still answers and sessions remain available.
    assert!(core_ready(&core.socket));
    let sessions = call_ok_blocking(&core.socket, Request::SessionList)?;
    assert!(matches!(sessions, Response::Sessions(_)));

    // Invalid auto_start combination (transport not enabled) -> Failed, no crash.
    write_global_profile(
        &core.socket,
        "schema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: true\n  transports: [stdio]\n  http:\n    auto_start: true\n    bind: 127.0.0.1:8787\n    auth:\n      token_secret: secret://mcp/unit/token\n",
    )?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let status = mcp_http_status(&core.socket)?;
        if status.state == dotterm_protocol::McpState::Failed
            && status.error.as_deref().unwrap_or_default().contains("mcp_transport_disabled")
        {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out waiting for invalid-config failure: {status:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(core_ready(&core.socket));
    Ok(())
}

fn call_ok_blocking(socket: &str, request: Request) -> Result<Response> {
    core_request(socket, request)
}

struct CoreChildGuard {
    child: tokio::process::Child,
    socket: String,
    _tmp: TempDir,
}

impl CoreChildGuard {
    async fn wait_ready(&mut self, timeout: Duration, log_path: &Path) -> Result<()> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                let logs = fs::read_to_string(log_path).unwrap_or_default();
                bail!("dedicated Core exited early ({status}): {logs}");
            }
            if core_ready(&self.socket) {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                let logs = fs::read_to_string(log_path).unwrap_or_default();
                bail!("dedicated Core did not become ready: {logs}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for CoreChildGuard {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

async fn spawn_dedicated_core(
    global_yaml: &str,
    extra_args: &[&str],
    extra_env: &[(&str, &str)],
) -> Result<(CoreChildGuard, std::path::PathBuf)> {
    let Some(core_bin) = locate_core_binary() else {
        bail!("core binary not found");
    };
    let tmp = tempfile::tempdir()?;
    let profiles = tmp.path().join("profiles");
    let home = tmp.path().join("home");
    let data = tmp.path().join("data");
    fs::create_dir_all(&profiles)?;
    fs::create_dir_all(&home)?;
    fs::create_dir_all(&data)?;
    fs::write(profiles.join("global.yaml"), global_yaml)?;
    let socket = unique_socket("embedded-dedicated");
    let log_path = tmp.path().join("core.log");
    let log_out = fs::File::create(&log_path)?;
    let log_err = log_out.try_clone()?;
    let mut cmd = tokio::process::Command::new(&core_bin);
    cmd.arg("--socket")
        .arg(&socket)
        .arg("--profile-dir")
        .arg(&profiles)
        .arg("--log-level")
        .arg("info")
        .args(extra_args)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("DOTTERM_DATA_DIR", &data)
        .env("DOTTERM_STATE_DIR", tmp.path().join("state"))
        .env("RUST_LOG", "info")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err));
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let child = cmd.spawn().context("failed to spawn dedicated Core")?;
    let mut guard = CoreChildGuard {
        child,
        socket,
        _tmp: tmp,
    };
    guard.wait_ready(Duration::from_secs(15), &log_path).await?;
    Ok((guard, log_path))
}

#[tokio::test]
async fn embedded_core_startup_autostart_exit_releases_port_and_override_suppresses() -> Result<()> {
    if locate_core_binary().is_none() {
        eprintln!("skipping embedded Core startup test: core binary not found (set PT_CORE_BIN or run the e2e script)");
        return Ok(());
    }
    let resolver = SecretResolver::default();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let secret_uri = format!("secret://mcp/embedded-start-{}-{nanos}/token", std::process::id());
    let token = format!("embedded-start-token-{}-{nanos}", std::process::id());
    if resolver.set(&secret_uri, &token).is_err() {
        eprintln!("skipping embedded Core startup test: OS keychain backend unavailable");
        return Ok(());
    }
    let _cleanup = SecretCleanup {
        resolver: resolver.clone(),
        uri: secret_uri.clone(),
    };
    let port = free_loopback_port()?;
    let addr = format!("127.0.0.1:{port}");
    let global = embedded_global_yaml(port, &secret_uri, "");
    let (mut guard, log_path) = spawn_dedicated_core(&global, &[], &[]).await?;
    wait_mcp_http_state(&guard.socket, dotterm_protocol::McpState::Connected, Duration::from_secs(15)).await?;
    assert!(wait_tcp_open(&addr, Duration::from_secs(5)).await);
    let response = raw_http_first_bytes(&addr, &[], INITIALIZE_BODY).await?;
    assert_eq!(status_code(&response), 401, "embedded startup auth: {response}");

    // Graceful-ish termination via process kill: port must be released.
    let _ = guard.child.kill().await;
    let _ = guard.child.wait().await;
    assert!(wait_tcp_closed(&addr, Duration::from_secs(5)).await, "Core exit must release MCP HTTP port");
    std::net::TcpListener::bind(&addr).context("port must be bindable after Core exit")?;
    let logs = fs::read_to_string(&log_path).unwrap_or_default();
    assert!(!logs.contains(&token), "token must never appear in Core logs");

    // Override flag suppresses auto-start (listener never binds).
    let port_off = free_loopback_port()?;
    let addr_off = format!("127.0.0.1:{port_off}");
    let global_off = embedded_global_yaml(port_off, &secret_uri, "");
    let (mut off_guard, _) = spawn_dedicated_core(&global_off, &["--no-mcp-autostart"], &[]).await?;
    let status = mcp_http_status(&off_guard.socket)?;
    assert_eq!(status.state, dotterm_protocol::McpState::Disabled);
    assert!(!status.connected);
    assert!(!wait_tcp_open(&addr_off, Duration::from_millis(300)).await, "--no-mcp-autostart must not bind");
    assert!(core_ready(&off_guard.socket));
    let _ = off_guard.child.kill().await;
    let _ = off_guard.child.wait().await;

    // Env override behaves the same.
    let port_env = free_loopback_port()?;
    let addr_env = format!("127.0.0.1:{port_env}");
    let global_env = embedded_global_yaml(port_env, &secret_uri, "");
    let (mut env_guard, _) = spawn_dedicated_core(
        &global_env,
        &[],
        &[("DOTTERM_NO_MCP_AUTOSTART", "1")],
    )
    .await?;
    let status = mcp_http_status(&env_guard.socket)?;
    assert_eq!(status.state, dotterm_protocol::McpState::Disabled);
    assert!(!wait_tcp_open(&addr_env, Duration::from_millis(300)).await, "env override must not bind");
    let _ = env_guard.child.kill().await;
    let _ = env_guard.child.wait().await;
    Ok(())
}

// silence unused-import warning for ConfigureCommandExt if not used on some cfg
#[allow(dead_code)]
fn _keep_configure_import() {
    let _ = |cmd: tokio::process::Command| cmd.configure(|_| {});
}
