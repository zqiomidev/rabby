//! External-process Plugin Host (docs/10 §6.2, §8.4).
//!
//! Each plugin runs in its own OS process; Core never loads plugin code.
//! Lifecycle:
//! 1. Spawn the executable / script path inside the plugin directory (relative
//!    path validated by discovery; `.ps1`/`.cmd`/`.bat`/`.sh` wrappers are
//!    launched through their interpreter on Windows/POSIX).
//! 2. Send a `hello` JSON line on stdin and wait for a bounded handshake
//!    (`{"type":"ready","plugin_id":"..."}`).
//! 3. Dispatch `action` JSON lines on stdin (one in flight per plugin) and
//!    match `action_result` lines on stdout with a bounded timeout
//!    (`runtime.timeout_ms`). Malformed / oversized / unsolicited output is
//!    ignored or treated as a protocol failure, never propagated as a crash.
//! 4. On exit/timeout restart with bounded backoff up to `max_restarts`
//!    consecutive failures; after that the plugin stays `Failed` until an
//!    explicit restart. Shutdown kills the process tree handle and replies.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rabby_protocol::PluginRuntimeState;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot};

use crate::manifest::PluginManifest;

pub const DEFAULT_MAX_RESTARTS: u32 = 3;
pub const DEFAULT_RESTART_BACKOFF_MS: u64 = 250;
pub const MAX_RESTART_BACKOFF_MS: u64 = 5_000;
pub const DEFAULT_HANDSHAKE_TIMEOUT_MS: u64 = 5_000;
pub const MAX_STDOUT_LINE_BYTES: usize = 64 * 1024;
pub const MAX_ACTION_MESSAGE_BYTES: usize = 4_096;
pub const MAX_ERROR_MESSAGE_BYTES: usize = 512;
/// Upper bound for additive `action_result.data` JSON payloads.
pub const MAX_ACTION_DATA_BYTES: usize = 64 * 1024;
pub const HOST_PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct PluginHostOptions {
    /// Maximum consecutive restarts after crashes / handshake / action timeout.
    pub max_restarts: u32,
    /// Base restart backoff (doubled per consecutive failure, capped).
    pub restart_backoff_ms: u64,
    /// Maximum time for the initial `hello` → `ready` handshake.
    pub handshake_timeout_ms: u64,
    /// Maximum stdout line length accepted from the plugin process.
    pub max_stdout_line_bytes: usize,
}

impl Default for PluginHostOptions {
    fn default() -> Self {
        Self {
            max_restarts: DEFAULT_MAX_RESTARTS,
            restart_backoff_ms: DEFAULT_RESTART_BACKOFF_MS,
            handshake_timeout_ms: DEFAULT_HANDSHAKE_TIMEOUT_MS,
            max_stdout_line_bytes: MAX_STDOUT_LINE_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginProcessStatus {
    pub state: PluginRuntimeState,
    pub last_error: Option<String>,
    pub restart_count: u32,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionOutcome {
    pub request_id: String,
    pub ok: bool,
    pub message: Option<String>,
    pub elapsed_ms: u64,
    /// Optional structured result data (additive `action_result.data`).
    pub data: Option<Value>,
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum HostError {
    #[error("plugin process is not running")]
    NotRunning,
    #[error("plugin process is busy handling another action")]
    Busy,
    #[error("plugin action timed out after {0} ms")]
    Timeout(u64),
    #[error("plugin action failed: {0}")]
    ActionFailed(String),
    #[error("plugin process exited before responding: {0}")]
    Crashed(String),
    #[error("plugin protocol error: {0}")]
    Protocol(String),
    #[error("plugin host stopped")]
    Stopped,
}

impl HostError {
    /// Stable protocol/CLI error code (docs/10 §8; additive).
    pub fn code(&self) -> &'static str {
        match self {
            HostError::NotRunning => "plugin_not_running",
            HostError::Busy => "plugin_busy",
            HostError::Timeout(_) => "plugin_timeout",
            HostError::ActionFailed(_) => "plugin_action_failed",
            HostError::Crashed(_) => "plugin_crashed",
            HostError::Protocol(_) => "plugin_protocol_error",
            HostError::Stopped => "plugin_not_running",
        }
    }
}

enum ProcessCommand {
    Invoke {
        action_id: String,
        session_id: Option<String>,
        args: BTreeMap<String, String>,
        reply: oneshot::Sender<Result<ActionOutcome, HostError>>,
    },
    Restart {
        reply: oneshot::Sender<Result<(), HostError>>,
    },
    Shutdown {
        reply: Option<oneshot::Sender<()>>,
    },
}

#[derive(Debug)]
struct SharedState {
    state: PluginRuntimeState,
    last_error: Option<String>,
    restart_count: u32,
    pid: Option<u32>,
}

/// Cloneable handle to one supervised plugin process.
#[derive(Clone)]
pub struct PluginProcess {
    manifest: Arc<PluginManifest>,
    request_tx: mpsc::UnboundedSender<ProcessCommand>,
    shared: Arc<Mutex<SharedState>>,
}

impl std::fmt::Debug for PluginProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginProcess")
            .field("plugin_id", &self.manifest.id)
            .field("status", &self.status())
            .finish()
    }
}

impl PluginProcess {
    /// Spawn and supervise a plugin process. Returns immediately; the process
    /// starts in `Starting` state and transitions to `Running` after handshake.
    pub fn start(
        manifest: Arc<PluginManifest>,
        dir: PathBuf,
        manifest_digest: String,
        socket: Option<String>,
        options: PluginHostOptions,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Mutex::new(SharedState {
            state: PluginRuntimeState::Starting,
            last_error: None,
            restart_count: 0,
            pid: None,
        }));
        let task_shared = Arc::clone(&shared);
        let task_manifest = Arc::clone(&manifest);
        tokio::spawn(async move {
            supervise(
                task_manifest,
                dir,
                manifest_digest,
                socket,
                options,
                rx,
                task_shared,
            )
            .await;
        });
        Self {
            manifest,
            request_tx: tx,
            shared,
        }
    }

    pub fn plugin_id(&self) -> &str {
        &self.manifest.id
    }

    pub fn status(&self) -> PluginProcessStatus {
        let guard = self.shared.lock().expect("plugin state lock");
        PluginProcessStatus {
            state: guard.state,
            last_error: guard.last_error.clone(),
            restart_count: guard.restart_count,
            pid: guard.pid,
        }
    }

    pub fn is_running(&self) -> bool {
        self.status().state == PluginRuntimeState::Running
    }

    /// Invoke a declared action; waits up to `runtime.timeout_ms`.
    pub async fn invoke_action(
        &self,
        action_id: &str,
        session_id: Option<String>,
        args: BTreeMap<String, String>,
    ) -> Result<ActionOutcome, HostError> {
        if self.manifest.action(action_id).is_none() {
            return Err(HostError::Protocol(format!(
                "action '{action_id}' is not declared in the manifest"
            )));
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.request_tx
            .send(ProcessCommand::Invoke {
                action_id: action_id.to_string(),
                session_id,
                args,
                reply: reply_tx,
            })
            .map_err(|_| HostError::Stopped)?;
        match reply_rx.await {
            Ok(result) => result,
            Err(_) => Err(HostError::Stopped),
        }
    }

    /// Stop the process; resolves once the supervisor has terminated the child.
    pub async fn stop(&self) {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self
            .request_tx
            .send(ProcessCommand::Shutdown {
                reply: Some(reply_tx),
            })
            .is_ok()
        {
            let _ = tokio::time::timeout(Duration::from_secs(3), reply_rx).await;
        }
    }

    /// Request a manually-triggered restart.
    pub async fn restart(&self) -> Result<(), HostError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.request_tx
            .send(ProcessCommand::Restart { reply: reply_tx })
            .map_err(|_| HostError::Stopped)?;
        reply_rx.await.map_err(|_| HostError::Stopped)?
    }
}

fn set_state(shared: &Arc<Mutex<SharedState>>, state: PluginRuntimeState, error: Option<String>) {
    if let Ok(mut guard) = shared.lock() {
        guard.state = state;
        if let Some(err) = error {
            guard.last_error = Some(truncate_text(&err, MAX_ERROR_MESSAGE_BYTES));
        }
    }
}

fn set_pid(shared: &Arc<Mutex<SharedState>>, pid: Option<u32>, restart_count: Option<u32>) {
    if let Ok(mut guard) = shared.lock() {
        guard.pid = pid;
        if let Some(count) = restart_count {
            guard.restart_count = count;
        }
    }
}

fn truncate_text(text: &str, max: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    if cleaned.len() <= max {
        return cleaned;
    }
    let mut out = String::new();
    for ch in cleaned.chars() {
        if out.len() + ch.len_utf8() > max.saturating_sub(1) {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

async fn supervise(
    manifest: Arc<PluginManifest>,
    dir: PathBuf,
    manifest_digest: String,
    socket: Option<String>,
    opts: PluginHostOptions,
    mut cmd_rx: mpsc::UnboundedReceiver<ProcessCommand>,
    shared: Arc<Mutex<SharedState>>,
) {
    let mut consecutive_failures: u32 = 0;
    let mut total_restarts: u32 = 0;
    let mut next_request_id: u64 = 1;
    let timeout_ms = manifest.runtime.timeout_ms;
    let timeout = Duration::from_millis(timeout_ms);

    loop {
        // Spawn attempt.
        let mut command = match build_command(&manifest, &dir) {
            Ok(c) => c,
            Err(e) => {
                set_state(&shared, PluginRuntimeState::Failed, Some(e.clone()));
                tracing::warn!(plugin = %manifest.id, error = %e, "plugin spawn configuration invalid");
                if !dormant_wait(&mut cmd_rx, &shared, &manifest.id).await {
                    return;
                }
                consecutive_failures = 0;
                total_restarts = 0;
                continue;
            }
        };
        command.current_dir(&dir);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command.env(rabby_brand::ENV_PLUGIN_ID, &manifest.id);
        command.env(rabby_brand::ENV_PLUGIN_DIR, &dir);
        command.env(rabby_brand::ENV_PLUGIN_API_VERSION, &manifest.api_version);
        if let Some(socket) = &socket {
            command.env(rabby_brand::ENV_SOCKET, socket);
        } else {
            command.env_remove(rabby_brand::ENV_SOCKET);
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        set_state(&shared, PluginRuntimeState::Starting, None);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                let msg = format!("failed to start plugin process: {e}");
                tracing::warn!(plugin = %manifest.id, error = %e, "plugin spawn failed");
                consecutive_failures += 1;
                if !backoff_or_dormant(
                    &mut cmd_rx,
                    &shared,
                    &manifest.id,
                    &opts,
                    consecutive_failures,
                    &mut total_restarts,
                    msg,
                )
                .await
                {
                    return;
                }
                continue;
            }
        };
        set_pid(&shared, child.id(), Some(total_restarts));
        let pid = child.id().unwrap_or(0);
        let Some(mut stdin) = child.stdin.take() else {
            set_state(&shared, PluginRuntimeState::Failed, Some("plugin stdin unavailable".into()));
            let _ = terminate_child(&mut child).await;
            if !backoff_or_dormant(
                &mut cmd_rx,
                &shared,
                &manifest.id,
                &opts,
                {
                    consecutive_failures += 1;
                    consecutive_failures
                },
                &mut total_restarts,
                "plugin stdin unavailable".into(),
            )
            .await
            {
                return;
            }
            continue;
        };
        let Some(stdout) = child.stdout.take() else {
            set_state(&shared, PluginRuntimeState::Failed, Some("plugin stdout unavailable".into()));
            let _ = terminate_child(&mut child).await;
            if !backoff_or_dormant(
                &mut cmd_rx,
                &shared,
                &manifest.id,
                &opts,
                {
                    consecutive_failures += 1;
                    consecutive_failures
                },
                &mut total_restarts,
                "plugin stdout unavailable".into(),
            )
            .await
            {
                return;
            }
            continue;
        };
        let mut reader = BoundedLineReader::new(BufReader::new(stdout), opts.max_stdout_line_bytes);

        // Handshake: send hello and await ready (while staying responsive to
        // Stop/Restart so Core shutdown never waits for a hung plugin).
        enum HandshakeAbort {
            None,
            Shutdown(Option<oneshot::Sender<()>>),
            Restart(oneshot::Sender<Result<(), HostError>>),
        }
        let hello = json!({
            "type": "hello",
            "plugin_id": manifest.id,
            "manifest_digest": manifest_digest,
            "api_version": manifest.api_version,
            "protocol_version": HOST_PROTOCOL_VERSION,
            "socket": socket,
        });
        let handshake = tokio::time::timeout(
            Duration::from_millis(opts.handshake_timeout_ms.max(100)),
            async {
                if let Err(e) = write_json_line(&mut stdin, &hello).await {
                    return (
                        Err(HostError::Crashed(format!("hello write failed: {e}"))),
                        HandshakeAbort::None,
                    );
                }
                loop {
                    tokio::select! {
                        line = reader.next_line() => match line {
                            Ok(Some(line)) => {
                                let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                                    continue; // tolerate stray output before ready
                                };
                                match value.get("type").and_then(Value::as_str) {
                                    Some("ready") => {
                                        if let Some(id) = value.get("plugin_id").and_then(Value::as_str) {
                                            if id != manifest.id {
                                                return (
                                                    Err(HostError::Protocol(format!(
                                                        "plugin identified as '{id}' but expected '{}'",
                                                        manifest.id
                                                    ))),
                                                    HandshakeAbort::None,
                                                );
                                            }
                                        }
                                        return (Ok(()), HandshakeAbort::None);
                                    }
                                    Some("error") => {
                                        let msg = value
                                            .get("message")
                                            .and_then(Value::as_str)
                                            .unwrap_or("plugin reported an error during handshake");
                                        return (
                                            Err(HostError::ActionFailed(truncate_text(
                                                msg,
                                                MAX_ERROR_MESSAGE_BYTES,
                                            ))),
                                            HandshakeAbort::None,
                                        );
                                    }
                                    _ => continue,
                                }
                            }
                            Ok(None) => {
                                return (
                                    Err(HostError::Crashed(
                                        "plugin exited before completing handshake".into(),
                                    )),
                                    HandshakeAbort::None,
                                )
                            }
                            Err(LineError::TooLong(n)) => {
                                return (
                                    Err(HostError::Protocol(format!(
                                        "plugin handshake line exceeded {} bytes ({n})",
                                        opts.max_stdout_line_bytes
                                    ))),
                                    HandshakeAbort::None,
                                )
                            }
                            Err(LineError::Io(e)) => {
                                return (
                                    Err(HostError::Crashed(format!("stdout read failed: {e}"))),
                                    HandshakeAbort::None,
                                )
                            }
                        },
                        cmd = cmd_rx.recv() => match cmd {
                            None => {
                                return (Err(HostError::Stopped), HandshakeAbort::Shutdown(None));
                            }
                            Some(ProcessCommand::Shutdown { reply }) => {
                                return (
                                    Err(HostError::Stopped),
                                    HandshakeAbort::Shutdown(reply),
                                );
                            }
                            Some(ProcessCommand::Restart { reply }) => {
                                return (
                                    Err(HostError::Stopped),
                                    HandshakeAbort::Restart(reply),
                                );
                            }
                            Some(ProcessCommand::Invoke { reply, .. }) => {
                                let _ = reply.send(Err(HostError::NotRunning));
                            }
                        }
                    }
                }
            },
        )
        .await;
        let (handshake_result, abort) = match handshake {
            Ok(inner) => inner,
            Err(_) => (
                Err(HostError::Timeout(opts.handshake_timeout_ms)),
                HandshakeAbort::None,
            ),
        };
        match abort {
            HandshakeAbort::Shutdown(reply) => {
                let _ = terminate_child(&mut child).await;
                set_state(&shared, PluginRuntimeState::Stopped, None);
                set_pid(&shared, None, None);
                if let Some(reply) = reply {
                    let _ = reply.send(());
                }
                return;
            }
            HandshakeAbort::Restart(reply) => {
                let _ = terminate_child(&mut child).await;
                set_state(&shared, PluginRuntimeState::Starting, None);
                let _ = reply.send(Ok(()));
                consecutive_failures = 0;
                total_restarts = total_restarts.saturating_add(1);
                set_pid(&shared, None, Some(total_restarts));
                continue;
            }
            HandshakeAbort::None => {}
        }
        if let Err(e) = handshake_result {
            tracing::warn!(plugin = %manifest.id, code = e.code(), error = %e, "plugin handshake failed");
            let _ = terminate_child(&mut child).await;
            consecutive_failures += 1;
            if !backoff_or_dormant(
                &mut cmd_rx,
                &shared,
                &manifest.id,
                &opts,
                consecutive_failures,
                &mut total_restarts,
                format!("handshake failed: {e}"),
            )
            .await
            {
                return;
            }
            continue;
        }

        set_state(&shared, PluginRuntimeState::Running, None);
        tracing::info!(plugin = %manifest.id, pid, "plugin process running");

        // Running loop: serialized actions, bounded line/timeout handling.
        struct Pending {
            request_id: String,
            reply: oneshot::Sender<Result<ActionOutcome, HostError>>,
            started: Instant,
            deadline: tokio::time::Instant,
        }
        let mut pending: Option<Pending> = None;
        let mut stop_requested: Option<Option<oneshot::Sender<()>>> = None;
        let mut restart_requested: Option<oneshot::Sender<Result<(), HostError>>> = None;
        let mut failure: Option<HostError> = None;

        loop {
            let deadline = pending
                .as_ref()
                .map(|p| p.deadline)
                .unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_secs(3600));
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    match cmd {
                        None => {
                            stop_requested = Some(None);
                            break;
                        }
                        Some(ProcessCommand::Shutdown { reply }) => {
                            stop_requested = Some(reply);
                            break;
                        }
                        Some(ProcessCommand::Restart { reply }) => {
                            restart_requested = Some(reply);
                            break;
                        }
                        Some(ProcessCommand::Invoke { action_id, session_id, args, reply }) => {
                            if pending.is_some() {
                                let _ = reply.send(Err(HostError::Busy));
                                continue;
                            }
                            let request_id = format!("act_{}_{}", manifest.id, next_request_id);
                            next_request_id = next_request_id.wrapping_add(1);
                            let payload = json!({
                                "type": "action",
                                "request_id": request_id,
                                "plugin_id": manifest.id,
                                "action_id": action_id,
                                "session_id": session_id,
                                "args": args,
                            });
                            let write_result = tokio::time::timeout(
                                Duration::from_secs(1),
                                write_json_line(&mut stdin, &payload),
                            ).await;
                            match write_result {
                                Ok(Ok(())) => {
                                    pending = Some(Pending {
                                        request_id,
                                        reply,
                                        started: Instant::now(),
                                        deadline: tokio::time::Instant::now() + timeout,
                                    });
                                }
                                Ok(Err(e)) => {
                                    let _ = reply.send(Err(HostError::Crashed(format!("write failed: {e}"))));
                                }
                                Err(_) => {
                                    let _ = reply.send(Err(HostError::Timeout(timeout_ms)));
                                }
                            }
                        }
                    }
                }
                line = reader.next_line() => {
                    match line {
                        Ok(Some(line)) => {
                            let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                                tracing::debug!(plugin = %manifest.id, "ignoring malformed plugin stdout line");
                                continue;
                            };
                            match value.get("type").and_then(Value::as_str) {
                                Some("action_result") => {
                                    let response_id = value.get("request_id").and_then(Value::as_str);
                                    if let Some(p) = pending.as_ref() {
                                        if response_id == Some(p.request_id.as_str()) {
                                            let p = pending.take().expect("checked");
                                            let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
                                            let message = value
                                                .get("message")
                                                .and_then(Value::as_str)
                                                .map(|m| truncate_text(m, MAX_ACTION_MESSAGE_BYTES));
                                            // Additive optional structured result data.
                                            let data = match value.get("data") {
                                                Some(v) if !v.is_null() => {
                                                    match serde_json::to_vec(v) {
                                                        Ok(bytes)
                                                            if bytes.len() <= MAX_ACTION_DATA_BYTES =>
                                                        {
                                                            Some(v.clone())
                                                        }
                                                        Ok(bytes) => {
                                                            tracing::warn!(
                                                                plugin = %manifest.id,
                                                                bytes = bytes.len(),
                                                                "ignoring oversized plugin action_result.data"
                                                            );
                                                            None
                                                        }
                                                        Err(_) => None,
                                                    }
                                                }
                                                _ => None,
                                            };
                                            let _ = p.reply.send(Ok(ActionOutcome {
                                                request_id: p.request_id,
                                                ok,
                                                message,
                                                elapsed_ms: p.started.elapsed().as_millis() as u64,
                                                data,
                                            }));
                                            // A healthy action resets the consecutive failure budget.
                                            consecutive_failures = 0;
                                        }
                                    }
                                }
                                Some("error") => {
                                    if let Some(p) = pending.take() {
                                        let msg = value
                                            .get("message")
                                            .and_then(Value::as_str)
                                            .unwrap_or("plugin reported an error")
                                            .to_string();
                                        let _ = p.reply.send(Err(HostError::ActionFailed(
                                            truncate_text(&msg, MAX_ERROR_MESSAGE_BYTES),
                                        )));
                                    } else {
                                        tracing::warn!(plugin = %manifest.id, "plugin reported error with no pending action");
                                    }
                                }
                                _ => {
                                    tracing::debug!(plugin = %manifest.id, "ignoring plugin stdout message");
                                }
                            }
                        }
                        Ok(None) => {
                            failure = Some(HostError::Crashed("plugin process exited".into()));
                            break;
                        }
                        Err(LineError::TooLong(n)) => {
                            failure = Some(HostError::Protocol(format!(
                                "plugin stdout line exceeded {} bytes ({n})",
                                opts.max_stdout_line_bytes
                            )));
                            break;
                        }
                        Err(LineError::Io(e)) => {
                            failure = Some(HostError::Crashed(format!("stdout read failed: {e}")));
                            break;
                        }
                    }
                }
                _ = tokio::time::sleep_until(deadline), if pending.is_some() => {
                    // Leave `pending` in place: cleanup below marks the process
                    // Restarting before replying with the timeout error, so
                    // callers never see a stale `Running` state.
                    failure = Some(HostError::Timeout(timeout_ms));
                    break;
                }
            }
        }

        // Clean up any failed action reply. Mark the process as restarting
        // *before* replying so callers never observe a stale `Running` state
        // for a process that has just crashed/timed out.
        if let Some(p) = pending.take() {
            let err = failure
                .clone()
                .unwrap_or_else(|| HostError::Crashed("plugin stopped while handling action".into()));
            if failure.is_some() {
                set_state(&shared, PluginRuntimeState::Restarting, Some(err.to_string()));
            }
            let _ = p.reply.send(Err(err));
        }

        if let Some(reply) = restart_requested.take() {
            let _ = terminate_child(&mut child).await;
            set_state(&shared, PluginRuntimeState::Starting, None);
            let _ = reply.send(Ok(()));
            consecutive_failures = 0;
            total_restarts += 1;
            set_pid(&shared, None, Some(total_restarts));
            continue;
        }

        let _ = terminate_child(&mut child).await;
        drop(stdin);

        if stop_requested.is_some() {
            set_state(&shared, PluginRuntimeState::Stopped, None);
            set_pid(&shared, None, None);
            if let Some(reply) = stop_requested.flatten() {
                let _ = reply.send(());
            }
            tracing::info!(plugin = %manifest.id, "plugin process stopped");
            return;
        }

        let err = failure.unwrap_or_else(|| HostError::Crashed("plugin process stopped".into()));
        tracing::warn!(plugin = %manifest.id, code = err.code(), error = %err, "plugin process ended");
        consecutive_failures += 1;
        if !backoff_or_dormant(
            &mut cmd_rx,
            &shared,
            &manifest.id,
            &opts,
            consecutive_failures,
            &mut total_restarts,
            format!("{err}"),
        )
        .await
        {
            return;
        }
    }
}

/// Restart with bounded exponential backoff, or wait in `Failed` until an
/// explicit Restart / Shutdown command arrives. Returns `true` when a restart
/// should be attempted.
async fn backoff_or_dormant(
    cmd_rx: &mut mpsc::UnboundedReceiver<ProcessCommand>,
    shared: &Arc<Mutex<SharedState>>,
    plugin_id: &str,
    opts: &PluginHostOptions,
    consecutive_failures: u32,
    total_restarts: &mut u32,
    error: String,
) -> bool {
    if consecutive_failures > opts.max_restarts.max(0) {
        set_state(shared, PluginRuntimeState::Failed, Some(error));
        set_pid(shared, None, None);
        return dormant_wait(cmd_rx, shared, plugin_id).await;
    }
    *total_restarts = total_restarts.saturating_add(1);
    set_state(shared, PluginRuntimeState::Restarting, Some(error));
    set_pid(shared, None, Some(*total_restarts));
    let exponent = consecutive_failures.saturating_sub(1).min(6);
    let backoff = opts
        .restart_backoff_ms
        .saturating_mul(1u64 << exponent)
        .min(MAX_RESTART_BACKOFF_MS);
    let sleep = tokio::time::sleep(Duration::from_millis(backoff.max(1)));
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return true,
            cmd = cmd_rx.recv() => match cmd {
                None => return false,
                Some(ProcessCommand::Shutdown { reply }) => {
                    set_state(shared, PluginRuntimeState::Stopped, None);
                    if let Some(reply) = reply {
                        let _ = reply.send(());
                    }
                    return false;
                }
                Some(ProcessCommand::Restart { reply }) => {
                    set_state(shared, PluginRuntimeState::Starting, None);
                    let _ = reply.send(Ok(()));
                    return true;
                }
                Some(ProcessCommand::Invoke { reply, .. }) => {
                    let _ = reply.send(Err(HostError::NotRunning));
                }
            }
        }
    }
}

/// Wait in Failed state for explicit control commands (no automatic restart).
async fn dormant_wait(
    cmd_rx: &mut mpsc::UnboundedReceiver<ProcessCommand>,
    shared: &Arc<Mutex<SharedState>>,
    _plugin_id: &str,
) -> bool {
    loop {
        match cmd_rx.recv().await {
            None => return false,
            Some(ProcessCommand::Shutdown { reply }) => {
                set_state(shared, PluginRuntimeState::Stopped, None);
                if let Some(reply) = reply {
                    let _ = reply.send(());
                }
                return false;
            }
            Some(ProcessCommand::Restart { reply }) => {
                set_state(shared, PluginRuntimeState::Starting, None);
                let _ = reply.send(Ok(()));
                return true;
            }
            Some(ProcessCommand::Invoke { reply, .. }) => {
                let _ = reply.send(Err(HostError::NotRunning));
            }
        }
    }
}

fn build_command(manifest: &PluginManifest, dir: &PathBuf) -> Result<Command, String> {
    let entry = manifest
        .runtime
        .command
        .first()
        .ok_or_else(|| "runtime.command is empty".to_string())?;
    let script = dir.join(entry.replace('\\', "/"));
    let ext = script
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mut cmd = match ext.as_str() {
        "ps1" => {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]);
            c.arg(&script);
            c
        }
        "cmd" | "bat" => {
            let mut c = Command::new("cmd.exe");
            c.args(["/D", "/Q", "/C"]);
            c.arg(&script);
            c
        }
        "sh" => {
            let mut c = Command::new("sh");
            c.arg(&script);
            c
        }
        _ => Command::new(&script),
    };
    for extra in manifest.runtime.command.iter().skip(1) {
        cmd.arg(extra);
    }
    for arg in &manifest.runtime.args {
        cmd.arg(arg);
    }
    Ok(cmd)
}

async fn write_json_line(stdin: &mut ChildStdin, value: &Value) -> Result<(), std::io::Error> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| std::io::Error::other(e.to_string()))?;
    bytes.push(b'\n');
    stdin.write_all(&bytes).await?;
    stdin.flush().await
}

async fn terminate_child(child: &mut Child) {
    let _ = child.start_kill();
    if tokio::time::timeout(Duration::from_millis(1_000), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
}

#[derive(Debug)]
pub enum LineError {
    Io(std::io::Error),
    TooLong(usize),
}

/// Bounded line reader that never buffers more than `max + 1` bytes for a
/// single line, so a malicious plugin cannot exhaust Core's memory.
pub struct BoundedLineReader<R> {
    reader: R,
    buf: Vec<u8>,
    max: usize,
}

impl<R: AsyncBufRead + Unpin> BoundedLineReader<R> {
    pub fn new(reader: R, max_line_bytes: usize) -> Self {
        Self {
            reader,
            buf: Vec::new(),
            max: max_line_bytes.max(1),
        }
    }

    pub async fn next_line(&mut self) -> Result<Option<Vec<u8>>, LineError> {
        loop {
            if let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(Some(line));
            }
            if self.buf.len() > self.max {
                return Err(LineError::TooLong(self.buf.len()));
            }
            let Self { reader, buf, max } = self;
            let available = reader.fill_buf().await.map_err(LineError::Io)?;
            if available.is_empty() {
                if buf.is_empty() {
                    return Ok(None);
                }
                let line = std::mem::take(buf);
                return Ok(Some(line));
            }
            let room = (*max + 1).saturating_sub(buf.len()).max(1);
            let take = available.len().min(room);
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            if buf.len() > *max {
                return Err(LineError::TooLong(buf.len()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader as TokioBufReader;

    #[tokio::test]
    async fn bounded_line_reader_rejects_oversized_lines() {
        let data = vec![b'A'; 128];
        let mut reader = BoundedLineReader::new(TokioBufReader::new(&data[..]), 32);
        assert!(matches!(reader.next_line().await, Err(LineError::TooLong(_))));
        let ok = b"hello\r\nworld\n";
        let mut reader = BoundedLineReader::new(TokioBufReader::new(&ok[..]), 32);
        assert_eq!(reader.next_line().await.unwrap().unwrap(), b"hello");
        assert_eq!(reader.next_line().await.unwrap().unwrap(), b"world");
        assert!(reader.next_line().await.unwrap().is_none());
    }

    #[test]
    fn host_error_codes_are_stable() {
        assert_eq!(HostError::NotRunning.code(), "plugin_not_running");
        assert_eq!(HostError::Busy.code(), "plugin_busy");
        assert_eq!(HostError::Timeout(5).code(), "plugin_timeout");
        assert_eq!(HostError::ActionFailed("x".into()).code(), "plugin_action_failed");
        assert_eq!(HostError::Crashed("x".into()).code(), "plugin_crashed");
        assert_eq!(HostError::Protocol("x".into()).code(), "plugin_protocol_error");
        assert_eq!(HostError::Stopped.code(), "plugin_not_running");
    }
}
