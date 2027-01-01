//! rabby Core daemon: single instance, IPC server, Profile Registry,
//! Session Supervisor and unified Agent input routing.

mod highlights;
mod hooks; mod mcp_http; mod session_logs;
mod metrics;
mod outbox;
mod plugins;
mod profile_import;
mod rpc;
mod sync;
mod sftp;
mod triggers;
mod wasm_plugins;
#[cfg(test)]
mod perf_tests;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, RwLock,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use clap::Parser;
use rabby_ipc::data_plane::{
    DataPlaneError, PublishOutcome, ShmWriter, DEFAULT_SLOT_COUNT, DEFAULT_SLOT_SIZE,
    SHM_VERSION,
};
use rabby_ipc::discovery::{
    acquire_daemon_lock, read_discovery, remove_discovery, remove_discovery_if_pid,
    write_discovery, DaemonEndpoint,
};
use rabby_ipc::{read_frame_async_stats, resolve_socket_name, write_frame_async_stats, IpcListener};
use rabby_protocol::{DataPlaneInfo, Event, Message, Request, Response};
use rabby_session::{RuntimeStateStore, SessionSupervisor};
use tokio::sync::broadcast;
use tracing::{info, warn};
use crate::outbox::{ClientOutbox, DEFAULT_DELTA_QUEUE_CAPACITY};
use crate::rpc::CoreState;

/// Initialize the Core debug log (rolling file + stderr) from `global.logging`.
/// Falls back to stderr-only when the log file cannot be opened so a bad log
/// path never prevents Core from starting.
fn init_core_logging(
    global_logging: &rabby_logging::LoggingConfig,
    filter: String,
) -> Option<rabby_logging::LoggingGuard> {
    let options = rabby_logging::AppLoggingOptions {
        filter: filter.clone(),
        stderr: true,
        app_name: rabby_brand::SLUG.into(),
        ..Default::default()
    };
    match rabby_logging::init_app_logging(global_logging, options) {
        Ok(guard) => Some(guard),
        Err(e) => {
            eprintln!("warning: failed to initialize logging ({e}); falling back to stderr only");
            let mut fallback = global_logging.clone();
            fallback.app.enabled = false;
            rabby_logging::init_app_logging(
                &fallback,
                rabby_logging::AppLoggingOptions {
                    filter,
                    stderr: true,
                    app_name: rabby_brand::SLUG.into(),
                    ..Default::default()
                },
            )
            .ok()
        }
    }
}

#[derive(Debug, Parser)]
#[command(name = rabby_brand::DAEMON_BIN, about = "Core daemon (single instance)")]
struct Args {
    /// Override IPC socket / named pipe name (default: RABBY_SOCKET or per-user name).
    /// At most one daemon may run per user; a second daemon is rejected unless
    /// the test-only isolation switch is set.
    #[arg(long)]
    socket: Option<String>,
    /// Additional Profile directory to search (repeatable)
    #[arg(long = "profile-dir", value_name = "DIR")]
    profile_dirs: Vec<PathBuf>,
    /// Additional plugin directory to search (repeatable; also RABBY_PLUGIN_DIRS)
    #[arg(long = "plugin-dir", value_name = "DIR")]
    plugin_dirs: Vec<PathBuf>,
    /// Runtime-state directory (default: RABBY_STATE_DIR or <data-root>/state)
    #[arg(long = "state-dir", value_name = "DIR")]
    state_dir: Option<PathBuf>,
    /// On startup, re-open sessions recorded in the runtime-state file whose
    /// Profile enables `runtime.restore` (requires a state directory)
    #[arg(long = "restore-sessions")]
    restore_sessions: bool,
    /// Tracing filter, e.g. debug or rabby=debug
    #[arg(long, default_value = "info")]
    log_level: String,
    /// Optional data plane for terminal deltas: json (default) keeps all
    /// terminal payloads on JSON IPC; shm enables the shared-memory ring
    /// (clients opt in via session.dataplane.shm; fallback is JSON).
    #[arg(long, value_enum, default_value_t = DataPlaneArg::Json)]
    data_plane: DataPlaneArg,
    /// Temporarily suppress auto-starting the embedded MCP Streamable HTTP
    /// listener even when `global.mcp_server.http.auto_start: true` (also
    /// RABBY_NO_MCP_AUTOSTART=1). HTTP is served only by this embedded listener;
    /// unaffected.
    #[arg(long = "no-mcp-autostart")]
    no_mcp_autostart: bool,
    /// Internal: run the MCP Server stdio adapter in this process (launched by
    /// `rabby mcp --json`; does not start the Core daemon/socket or acquire
    /// the daemon lock).
    #[arg(long = "mcp-stdio", hide = true)]
    mcp_stdio: bool,
    /// Internal: optional startup Profile for `--mcp-stdio`.
    #[arg(long = "mcp-profile", value_name = "PROFILE_ID", hide = true)]
    mcp_profile: Option<String>,
    /// Internal: close sessions opened by `--mcp-stdio` on exit.
    #[arg(long = "mcp-close-on-exit", hide = true)]
    mcp_close_on_exit: bool,
    /// Internal: background/non-focusing mode for `--mcp-stdio`.
    #[arg(long = "mcp-background", hide = true)]
    mcp_background: bool,
}

fn env_truthy(name: &str) -> bool {
    std::env::var(name)
        .map(|value| {
            let value = value.trim().to_ascii_lowercase();
            matches!(value.as_str(), "1" | "true" | "yes" | "on")
        })
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum DataPlaneArg {
    Json,
    Shm,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    if args.mcp_stdio {
        // Hidden internal stdio MCP adapter: shares the client endpoint
        // resolution (explicit -> discovery -> default) and never acquires the
        // daemon lock or starts Core.
        let logging = rabby_logging::init_process_logging(rabby_logging::ProcessLoggingOptions::new(rabby_logging::PROCESS_LOG_MCP));
        let socket = rabby_core_client::resolve_endpoint(args.socket.as_deref()).socket;
        let options = rabby_mcp_server::ServerOptions {
            socket,
            transport: rabby_mcp_server::TransportKind::Stdio,
            bind: None,
            profile: args.mcp_profile,
            close_on_exit: args.mcp_close_on_exit,
            background: args.mcp_background,
        };
        return match rabby_mcp_server::run_stdio(options).await {
            Ok(()) => Ok(()),
            Err(error) => {
                let text = serde_json::to_string(&error.to_value()).unwrap_or_else(|_| {
                    format!(
                        "{{\"code\":\"{}\",\"message\":\"{}\"}}",
                        error.code, error.message
                    )
                });
                eprintln!("{text}");
                logging.exit(1);
            }
        };
    }
    let socket_name = resolve_socket_name(args.socket.as_deref());
    // Per-user unique daemon: one exclusive lock for the whole user/data root
    // (not keyed by socket name), plus a discovery file published after bind.
    let _daemon_lock = acquire_daemon_lock(Some(&socket_name))?;
    // The lock is exclusive, so any existing discovery file belongs to a dead
    // previous daemon (crash/force-kill). Clear it before publishing fresh state.
    if let Some(stale) = read_discovery(Some(&socket_name)) {
        info!(
            stale_pid = stale.pid,
            stale_socket = %stale.socket,
            "removing stale daemon discovery file"
        );
    }
    remove_discovery(Some(&socket_name));

    // Resolve the shared data layout (docs/09 §4) and create the standard
    // subdirectories before Profile discovery.
    let ensured_layout = rabby_paths::ensure_data_dirs();

    // Profile store must exist before logging init so `global.logging` can
    // configure the app (debug) log (docs/08 §4.1). Defaults apply when the
    // global Profile has no logging section.
    let store = Arc::new(rabby_profile_store::ProfileStore::new(args.profile_dirs));
    let global_logging = store
        .resolve("global")
        .ok()
        .and_then(|resolved| resolved.profile.logging)
        .unwrap_or_default();
    let filter = std::env::var("RUST_LOG")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| args.log_level.clone());
    let _logging_guard = init_core_logging(&global_logging, filter);
    match &ensured_layout {
        Ok(layout) => info!(
            data_root = %layout.root.display(),
            kind = ?layout.kind,
            "data layout resolved"
        ),
        Err(e) => warn!(error = %e, "failed to create data directories"),
    }

    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel::<Event>(1024);
    let state_dir = args
        .state_dir
        .clone()
        .or_else(|| {
            std::env::var_os(rabby_brand::ENV_STATE_DIR)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(rabby_paths::state_dir);
    let runtime_state = Some({
        info!(state_dir = %state_dir.display(), "runtime state persistence enabled");
        Arc::new(RuntimeStateStore::new(state_dir.clone()))
    });
    let sync_manager = Arc::new(crate::sync::SyncManager::new(
        rabby_paths::profiles_dir(),
        state_dir.clone(),
    ));
    let data_plane_shm = matches!(args.data_plane, DataPlaneArg::Shm)
        || std::env::var(rabby_brand::ENV_DATA_PLANE)
            .map(|v| v.eq_ignore_ascii_case("shm") || v == "1")
            .unwrap_or(false);
    if data_plane_shm {
        info!("shared-memory data plane enabled (--data-plane shm; JSON IPC remains control plane and fallback)");
    }
    // Plugin host: discovery runs now; enabled plugins start after the Profile
    // store is ready (before accepting IPC clients).
    let plugin_dirs = rabby_plugin::default_plugin_dirs(&args.plugin_dirs);
    let plugin_manager = crate::plugins::PluginManager::new(
        plugin_dirs,
        rabby_plugin::PluginHostOptions::default(),
        Some(socket_name.clone()),
    );
    let state = Arc::new(match runtime_state {
        Some(rs) => CoreState::new(Arc::clone(&store), Arc::clone(&supervisor), events.clone())
            .with_runtime_state(rs)
            .with_data_plane_shm(data_plane_shm)
            .with_plugins(Arc::clone(&plugin_manager))
            .with_sync(Arc::clone(&sync_manager))
            .with_mcp_http(Arc::new(crate::mcp_http::McpHttpManager::new(
                Some(socket_name.clone()),
                args.no_mcp_autostart || env_truthy(rabby_brand::ENV_NO_MCP_AUTOSTART),
            ))),
        None => CoreState::new(Arc::clone(&store), Arc::clone(&supervisor), events.clone())
            .with_data_plane_shm(data_plane_shm)
            .with_plugins(Arc::clone(&plugin_manager))
            .with_sync(Arc::clone(&sync_manager))
            .with_mcp_http(Arc::new(crate::mcp_http::McpHttpManager::new(
                Some(socket_name.clone()),
                args.no_mcp_autostart || env_truthy(rabby_brand::ENV_NO_MCP_AUTOSTART),
            ))),
    });
    state.reload_plugins().await;
    state.start_hook_forwarder();

    let (watch_tx, watch_rx) = std::sync::mpsc::channel();
    let _watcher = Arc::clone(&store)
        .watch(watch_tx)
        .context("failed to start Profile file watcher")?;
    state.start_event_forwarders(watch_rx);
    // Change-triggered configuration sync (no-op unless sync.enabled and
    // sync.auto_sync are configured in global.yaml).
    state.schedule_auto_sync();

    if args.restore_sessions {
        let summary = state.restore_from_state_store().await;
        info!(
            restored = summary.restored,
            skipped = summary.skipped,
            failed = summary.failed,
            "runtime.restore pass complete"
        );
    }

    let listener = IpcListener::bind(&socket_name).await?;
    let endpoint = DaemonEndpoint::new(
        listener.name(),
        std::process::id(),
        rabby_protocol::PROTOCOL_VERSION,
    );
    if let Err(e) = write_discovery(&endpoint, Some(&socket_name)) {
        warn!(error = %e, "failed to publish daemon discovery file; clients fall back to the default socket");
    } else {
        info!(
            socket = %endpoint.socket,
            pid = endpoint.pid,
            "daemon discovery published"
        );
    }
    info!(socket = %listener.name(), "Core daemon listening");
    // Start the optional embedded Streamable HTTP MCP listener without blocking
    // IPC startup (missing token / port in use are reported in Core status).
    {
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            state.reload_mcp_http().await;
        });
    }

    let mut shutdown = Box::pin(shutdown_signal());
    let rpc_shutdown = state.wait_for_shutdown();
    tokio::pin!(rpc_shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => {
                info!("Core shutdown signal received");
                let closed = state.shutdown(Duration::from_millis(150)).await;
                drop(listener);
                info!(sessions_closed = closed, "Core stopped gracefully");
                break;
            }
            _ = &mut rpc_shutdown => {
                info!("Core shutdown requested via system.shutdown RPC");
                let closed = state.shutdown(Duration::from_millis(150)).await;
                drop(listener);
                info!(sessions_closed = closed, "Core stopped gracefully");
                break;
            }
            accepted = listener.accept() => match accepted {
                Ok(conn) => {
                    let state = Arc::clone(&state);
                    tokio::spawn(async move {
                        serve_client(conn, state).await;
                    });
                }
                Err(e) => {
                    warn!(error = %e, "IPC accept failed");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
        }
    }
    // Graceful shutdown: remove our discovery file (a newer daemon's file is
    // left untouched if ownership changed).
    remove_discovery_if_pid(Some(&socket_name), std::process::id());
    info!(socket = %socket_name, "daemon discovery cleaned up");
    Ok(())
}

/// Resolve on Ctrl+C / Ctrl+Break / console close / SIGTERM.
async fn shutdown_signal() {
    #[cfg(windows)]
    {
        let ctrl_c = tokio::signal::windows::ctrl_c();
        let ctrl_break = tokio::signal::windows::ctrl_break();
        let ctrl_close = tokio::signal::windows::ctrl_close();
        let ctrl_shutdown = tokio::signal::windows::ctrl_shutdown();
        match (ctrl_c, ctrl_break, ctrl_close, ctrl_shutdown) {
            (Ok(mut a), Ok(mut b), Ok(mut c), Ok(mut d)) => {
                tokio::select! {
                    _ = a.recv() => {}
                    _ = b.recv() => {}
                    _ = c.recv() => {}
                    _ = d.recv() => {}
                }
            }
            _ => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
async fn serve_client(conn: rabby_ipc::IpcConnection, state: Arc<CoreState>) {
    let (mut read_half, mut write_half) = tokio::io::split(conn);
    // Per-client control channel for request handler sidecar messages (e.g.
    // session.subscribe delta replay); the read loop drains it in request order
    // into the outbox before queueing the response.
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
    // Clients must declare their visible session set before receiving deltas;
    // initially empty so no deltas are pushed until `session.setVisible`.
    let visibility: Arc<RwLock<Arc<HashSet<String>>>> = Arc::new(RwLock::new(Arc::new(HashSet::new())));
    let outbox = Arc::new(ClientOutbox::new(
        DEFAULT_DELTA_QUEUE_CAPACITY,
        Arc::clone(&state.metrics),
    ));
    // Optional shared-memory data-plane writers attached by this client,
    // keyed by session id (one segment per client+session; owner-only DACL).
    let shm_writers: Arc<Mutex<HashMap<String, ShmWriter>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let shm_active = Arc::new(AtomicUsize::new(0));
    state.metrics.client_connected();
    let mut conn_ctx = crate::rpc::ClientConnection {
        conn_id: crate::rpc::next_connection_id(),
        source: None,
        plugin: None,
        outbox: Some(Arc::clone(&outbox)),
    };

    // Event pump: filters by visibility and feeds the bounded per-client queue.
    // It never awaits socket writes, so a slow client cannot stall the actor or
    // the global event broadcast.
    let pump = {
        let outbox = Arc::clone(&outbox);
        let visibility = Arc::clone(&visibility);
        let state = Arc::clone(&state);
        let shm_writers = Arc::clone(&shm_writers);
        let shm_active = Arc::clone(&shm_active);
        let mut events = state.events.subscribe();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::TerminalDelta(delta)) if state.data_plane_shm => {
                        let visible = visibility.read().expect("visibility lock").clone();
                        if !visible.contains(&delta.session_id) {
                            continue;
                        }
                        let mut sent_via_shm = false;
                        if shm_active.load(Ordering::Relaxed) > 0 {
                            let payload = serde_json::to_vec(&delta).ok();
                            let mut map = shm_writers.lock().expect("shm writers lock");
                            if let Some(writer) = map.get_mut(&delta.session_id) {
                                let outcome = payload
                                    .as_deref()
                                    .map(|bytes| writer.publish(delta.seq, bytes))
                                    .unwrap_or(PublishOutcome::TooLarge);
                                match outcome {
                                    PublishOutcome::Published => {
                                        state.metrics.record_shm_sent(
                                            payload.as_ref().map(|b| b.len()).unwrap_or(0),
                                        );
                                        let session_id = delta.session_id.clone();
                                        let seq = delta.seq;
                                        drop(map);
                                        outbox.push_control(Message::Event(
                                            Event::TerminalDeltaShm { session_id, seq },
                                        ));
                                        sent_via_shm = true;
                                    }
                                    PublishOutcome::Full | PublishOutcome::TooLarge => {
                                        map.remove(&delta.session_id);
                                        shm_active.fetch_sub(1, Ordering::Relaxed);
                                        drop(map);
                                        state.metrics.record_shm_fallback(outcome == PublishOutcome::TooLarge);
                                        // Degrade this session to JSON IPC + snapshot
                                        // recovery; subsequent deltas go through JSON.
                                        outbox.push_control(Message::Event(Event::TerminalResync {
                                            session_id: delta.session_id.clone(),
                                            latest_seq: delta.seq,
                                        }));
                                        sent_via_shm = true;
                                    }
                                }
                            }
                        }
                        if !sent_via_shm {
                            outbox.push_event(Event::TerminalDelta(delta), &visible);
                        }
                    }
                    Ok(event) => {
                        let visible = visibility.read().expect("visibility lock").clone();
                        outbox.push_event(event, &visible);
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(skipped, "client event channel lagged");
                        state.metrics.record_dropped(skipped, 0);
                        let visible = visibility.read().expect("visibility lock").clone();
                        for info in state.supervisor.list() {
                            if visible.contains(&info.id) {
                                outbox.mark_resync(&info.id, 0);
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            outbox.close();
        })
    };

    let writer = {
        let outbox = Arc::clone(&outbox);
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            while let Some(msg) = outbox.recv().await {
                match write_frame_async_stats(&mut write_half, &msg).await {
                    Ok(stats) => state.metrics.record_sent(stats, &msg),
                    Err(_) => break,
                }
            }
        })
    };
    let sftp_serial = Arc::new(tokio::sync::Mutex::new(()));
    loop {
        match read_frame_async_stats(&mut read_half).await {
            Ok((Message::Request { id, body }, stats)) => {
                state.metrics.record_received(stats);
                match body {
                    Request::SessionSetVisible { session_ids } => {
                        let set: HashSet<String> = session_ids.into_iter().collect();
                        *visibility.write().expect("visibility lock") = Arc::new(set);
                        outbox.push_control(Message::Response { id, body: Response::Ok });
                        continue;
                    }
                    Request::DataPlaneAttach { session_id } => {
                        let response = attach_data_plane(
                            &state,
                            &session_id,
                            &shm_writers,
                            &shm_active,
                            &outbox,
                            id,
                        );
                        if let Some(response) = response {
                            outbox.push_control(Message::Response { id, body: response });
                        }
                        continue;
                    }
                    Request::DataPlaneDetach { session_id } => {
                        let removed = shm_writers
                            .lock()
                            .expect("shm writers lock")
                            .remove(&session_id)
                            .is_some();
                        if removed {
                            shm_active.fetch_sub(1, Ordering::Relaxed);
                        }
                        outbox.push_control(Message::Response { id, body: Response::Ok });
                        continue;
                    }
                    other if crate::rpc::is_sftp_request(&other) => crate::rpc::spawn_sftp_request(&state, &outbox, &conn_ctx, &sftp_serial, id, other),
                    other => {
                        let response = state
                            .handle_client(id, other, &out_tx, &mut conn_ctx)
                            .await;
                        while let Ok(sidecar) = out_rx.try_recv() {
                            outbox.push_control(sidecar);
                        }
                        outbox.push_control(Message::Response { id, body: response });
                    }
                }
            }
            Ok((Message::Response { .. }, stats)) | Ok((Message::Event(_), stats)) => {
                state.metrics.record_received(stats);
            }
            Err(rabby_ipc::IpcError::UnexpectedEof) | Err(rabby_ipc::IpcError::Io(_)) => break,
            Err(e) => {
                warn!(error = %e, "IPC read error");
                break;
            }
        }
    }
    drop(out_tx);
    outbox.close();
    state.hooks.unsubscribe(conn_ctx.conn_id);
    pump.abort();
    let _ = writer.await;
    state.metrics.client_disconnected();
    info!("client disconnected");
}

static SHM_SEGMENT_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_shm_segment_name() -> String {
    let n = SHM_SEGMENT_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("Local\\rabby-shm-{}-{}-{}", std::process::id(), nanos, n)
}

/// Handle data_plane.attach: create the segment, enqueue the response first
/// (so the client opens the mapping before any shm notification), then register
/// the writer for the event pump. Returns None when the success response was
/// already queued; otherwise the error response to send.
fn attach_data_plane(
    state: &Arc<CoreState>,
    session_id: &str,
    shm_writers: &Arc<Mutex<HashMap<String, ShmWriter>>>,
    shm_active: &Arc<AtomicUsize>,
    outbox: &ClientOutbox,
    request_id: u64,
) -> Option<Response> {
    if !state.data_plane_shm {
        return Some(Response::Error {
            code: "data_plane_unavailable".into(),
            message: "shared-memory data plane is disabled on Core (restart with --data-plane shm)".into(),
        details: None,
        });
    }
    if state.supervisor.get_info(session_id).is_none() {
        return Some(Response::Error {
            code: "not_found".into(),
            message: format!("session '{session_id}' does not exist"),
        details: None,
        });
    }
    let segment_name = next_shm_segment_name();
    let writer = match ShmWriter::create(
        &segment_name,
        std::process::id(),
        DEFAULT_SLOT_COUNT,
        DEFAULT_SLOT_SIZE,
    ) {
        Ok(writer) => writer,
        Err(e) => {
            warn!(error = %e, "failed to create shared-memory data-plane segment");
            return Some(Response::Error {
                code: "data_plane_unavailable".into(),
                message: format!("failed to allocate shared-memory segment: {}", data_plane_error_text(&e)),
            details: None,
            });
        }
    };
    let info = DataPlaneInfo {
        session_id: session_id.to_string(),
        segment_name,
        slot_count: DEFAULT_SLOT_COUNT,
        slot_size: DEFAULT_SLOT_SIZE,
        version: SHM_VERSION,
    };
    outbox.push_control(Message::Response {
        id: request_id,
        body: Response::DataPlane(info),
    });
    let mut map = shm_writers.lock().expect("shm writers lock");
    let existed = map.insert(session_id.to_string(), writer).is_some();
    if !existed {
        shm_active.fetch_add(1, Ordering::Relaxed);
    }
    None
}

fn data_plane_error_text(error: &DataPlaneError) -> String {
    match error {
        DataPlaneError::Unsupported => "unsupported platform".into(),
        DataPlaneError::Io(e) => e.to_string(),
        DataPlaneError::Invalid(msg) => msg.clone(),
    }
}
#[cfg(test)]
mod ipc_integration_tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
    use rabby_ipc::IpcConnection;
    use rabby_protocol::{ClientSource, Event, Request, Response, Target};
    use std::time::Instant;

    struct TestClient {
        conn: IpcConnection,
        events: Vec<Event>,
        next_id: u64,
    }

    impl TestClient {
        async fn connect(socket: &str) -> Self {
            Self {
                conn: IpcConnection::connect(socket).await.expect("IPC connect"),
                events: Vec::new(),
                next_id: 1,
            }
        }

        async fn call(&mut self, body: Request) -> Response {
            let id = self.next_id;
            self.next_id += 1;
            self.conn
                .write_message(&Message::Request { id, body })
                .await
                .expect("write request");
            loop {
                let msg = tokio::time::timeout(Duration::from_secs(10), self.conn.read_message())
                    .await
                    .expect("timed out waiting for response")
                    .expect("read response");
                match msg {
                    Message::Response { id: rid, body } if rid == id => return body,
                    Message::Event(ev) => self.events.push(ev),
                    other => panic!("unexpected server message: {other:?}"),
                }
            }
        }

        async fn wait_event(
            &mut self,
            timeout: Duration,
            mut pred: impl FnMut(&Event) -> bool,
        ) -> Event {
            let deadline = Instant::now() + timeout;
            if let Some(pos) = self.events.iter().position(|e| pred(e)) {
                return self.events[pos].clone();
            }
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                assert!(
                    !remaining.is_zero(),
                    "timed out waiting for event; collected {} events",
                    self.events.len()
                );
                match tokio::time::timeout(remaining, self.conn.read_message()).await {
                    Ok(Ok(Message::Event(ev))) => {
                        let matched = pred(&ev);
                        self.events.push(ev.clone());
                        if matched {
                            return ev;
                        }
                    }
                    Ok(Ok(other)) => panic!("unexpected message while waiting for event: {other:?}"),
                    Ok(Err(e)) => panic!("IPC read failed while waiting for event: {e}"),
                    Err(_) => panic!("timed out waiting for event"),
                }
            }
        }
    }

    fn delta_text(delta: &rabby_protocol::TerminalDelta) -> String {
        delta
            .lines
            .iter()
            .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn snapshot_text(snap: &rabby_protocol::TerminalSnapshot) -> String {
        snap.lines
            .iter()
            .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn delta_seqs(events: &[Event], session_id: &str, after_seq: u64) -> Vec<u64> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::TerminalDelta(d) if d.session_id == session_id && d.seq > after_seq => {
                    Some(d.seq)
                }
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn p0_visibility_filter_snapshot_resync_slices_and_metrics() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let dir = tempfile::tempdir().unwrap();
        let yaml = format!(
            "schema_version: 1\nid: local-p0\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
        );
        std::fs::write(dir.path().join("local-p0.yaml"), yaml).unwrap();
        let store = Arc::new(rabby_profile_store::ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel::<Event>(1024);
        let state = Arc::new(CoreState::new(store, supervisor, events));
        let socket = format!(
            "pt-core-p0-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let listener = IpcListener::bind(&socket).await.unwrap();
        let serve_state = Arc::clone(&state);
        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(conn) => {
                        let st = Arc::clone(&serve_state);
                        tokio::spawn(async move {
                            serve_client(conn, st).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        let mut visible = TestClient::connect(&socket).await;
        let mut other = TestClient::connect(&socket).await;
        for c in [&mut visible, &mut other] {
            assert!(matches!(
                c.call(Request::SystemHello {
                    client_name: "p0-test".into(),
                    client_source: ClientSource::Gui,
                    protocol_version: rabby_protocol::PROTOCOL_VERSION,
                })
                .await,
                Response::Hello { .. }
            ));
        }

        let sid1 = match visible.call(Request::SessionOpen { profile_id: "local-p0".into(), background: false }).await {
            Response::Session(info) => info.id,
            other => panic!("unexpected open1: {other:?}"),
        };
        let sid2 = match visible.call(Request::SessionOpen { profile_id: "local-p0".into(), background: false }).await {
            Response::Session(info) => info.id,
            other => panic!("unexpected open2: {other:?}"),
        };
        assert_ne!(sid1, sid2);
        for c in [&mut visible, &mut other] {
            for sid in [&sid1, &sid2] {
                let resp = c
                    .call(Request::SessionSubscribe { session_id: sid.clone(), last_seq: 0 })
                    .await;
                assert!(matches!(resp, Response::Snapshot(_)), "unexpected subscribe: {resp:?}");
            }
        }
        // Each client declares its own visible session set before receiving deltas.
        assert!(matches!(
            visible
                .call(Request::SessionSetVisible { session_ids: vec![sid1.clone()] })
                .await,
            Response::Ok
        ));
        assert!(matches!(
            other
                .call(Request::SessionSetVisible { session_ids: vec![sid2.clone()] })
                .await,
            Response::Ok
        ));
        visible.events.clear();
        other.events.clear();

        // Output in sid1 reaches only the visible client.
        let marker1 = "P0_VISIBLE_MARK";
        assert!(matches!(
            other
                .call(Request::SessionInput {
                    session_id: sid1.clone(),
                    target: Target::Session(sid1.clone()),
                    data_base64: BASE64.encode(format!("echo {marker1}\r")),
                    source: ClientSource::Cli,
                })
                .await,
            Response::Ok
        ));
        let _ = visible
            .wait_event(Duration::from_secs(8), |e| {
                matches!(e, Event::TerminalDelta(d) if d.session_id == sid1 && delta_text(d).contains(marker1))
            })
            .await;

        // Output in sid2 reaches only the other client.
        let marker2 = "P0_HIDDEN_MARK";
        assert!(matches!(
            visible
                .call(Request::SessionInput {
                    session_id: sid2.clone(),
                    target: Target::Session(sid2.clone()),
                    data_base64: BASE64.encode(format!("echo {marker2}\r")),
                    source: ClientSource::Cli,
                })
                .await,
            Response::Ok
        ));
        let _ = other
            .wait_event(Duration::from_secs(8), |e| {
                matches!(e, Event::TerminalDelta(d) if d.session_id == sid2 && delta_text(d).contains(marker2))
            })
            .await;
        // Give the pump time to filter, then pull any buffered frames via a request.
        tokio::time::sleep(Duration::from_millis(150)).await;
        let metrics_resp = visible.call(Request::SystemMetrics).await;
        let metrics = match metrics_resp {
            Response::Metrics(m) => m,
            other => panic!("unexpected metrics: {other:?}"),
        };
        assert!(
            !visible.events.iter().any(|e| matches!(e, Event::TerminalDelta(d) if d.session_id == sid2)),
            "hidden session delta must not be pushed: {:?}",
            visible.events
        );
        assert!(metrics.frames_sent > 0 && metrics.bytes_sent > 0);
        assert!(metrics.frames_received > 0 && metrics.bytes_received > 0);
        assert!(metrics.deltas_sent > 0, "visible deltas should be counted: {metrics:?}");
        assert!(metrics.connected_clients >= 2);
        assert!(metrics.serialize_nanos_total > 0 || metrics.deserialize_nanos_total > 0);

        // Switching visibility back to the hidden session + snapshot resyncs it.
        assert!(matches!(
            visible
                .call(Request::SessionSetVisible { session_ids: vec![sid2.clone()] })
                .await,
            Response::Ok
        ));
        let snap = match visible.call(Request::SessionSnapshot { session_id: sid2.clone() }).await {
            Response::Snapshot(s) => s,
            other => panic!("unexpected snapshot: {other:?}"),
        };
        assert!(snapshot_text(&snap).contains(marker2), "snapshot after switch must include output");

        // Paginated snapshot slices: all pages share one seq and reassemble rows.
        let mut start = 0u16;
        let mut seq = None;
        let mut rows = Vec::new();
        let mut pages = 0;
        loop {
            let slice = match visible
                .call(Request::SessionSnapshotSlice {
                    session_id: sid1.clone(),
                    start_row: start,
                    max_rows: 4,
                })
                .await
            {
                Response::SnapshotSlice(s) => s,
                other => panic!("unexpected slice: {other:?}"),
            };
            pages += 1;
            assert!(slice.lines.len() <= 4);
            assert_eq!(slice.start_row, start);
            if let Some(expected) = seq {
                assert_eq!(slice.seq, expected, "slices must share seq");
            } else {
                seq = Some(slice.seq);
                assert_eq!(slice.total_rows, snap.rows.max(slice.total_rows));
            }
            for line in &slice.lines {
                rows.push(line.row);
            }
            if slice.done {
                break;
            }
            start = slice.start_row + slice.lines.len() as u16;
            assert!(pages < 100, "pagination did not terminate");
        }
        assert!(pages > 1, "expected multiple slices for a full viewport");
        let total = *seq.as_ref().unwrap();
        assert!(total > 0);
        let mut sorted = rows.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted, rows, "each row appears exactly once across slices");
        assert_eq!(rows.len() as u16, {
            let last = visible
                .call(Request::SessionSnapshotSlice {
                    session_id: sid1.clone(),
                    start_row: 0,
                    max_rows: 1,
                })
                .await;
            match last {
                Response::SnapshotSlice(s) => s.total_rows,
                other => panic!("unexpected slice: {other:?}"),
            }
        });

        let metrics = match visible.call(Request::SystemMetrics).await {
            Response::Metrics(m) => m,
            other => panic!("unexpected metrics: {other:?}"),
        };
        assert!(metrics.snapshot_slices >= pages as u64, "slice counter: {metrics:?}");

        let _ = visible.call(Request::SessionClose { session_id: sid1 }).await;
        let _ = visible.call(Request::SessionClose { session_id: sid2 }).await;
        accept_task.abort();
    }

    #[tokio::test]
    async fn two_ipc_clients_attach_same_session_see_each_others_input_and_monotonic_deltas() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let dir = tempfile::tempdir().unwrap();
        let yaml = format!(
            "schema_version: 1\nid: local-two\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
        );
        std::fs::write(dir.path().join("local-two.yaml"), yaml).unwrap();
        let store = Arc::new(rabby_profile_store::ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel::<Event>(1024);
        let state = Arc::new(CoreState::new(store, supervisor, events));
        let socket = format!(
            "pt-core-two-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let listener = IpcListener::bind(&socket).await.unwrap();
        let serve_state = Arc::clone(&state);
        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(conn) => {
                        let st = Arc::clone(&serve_state);
                        tokio::spawn(async move {
                            serve_client(conn, st).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        // Client A (GUI) and client B (CLI) connect over real IPC.
        let mut a = TestClient::connect(&socket).await;
        let mut b = TestClient::connect(&socket).await;
        let hello_a = a
            .call(Request::SystemHello {
                client_name: "gui-test".into(),
                client_source: ClientSource::Gui,
                protocol_version: rabby_protocol::PROTOCOL_VERSION,
            })
            .await;
        assert!(matches!(hello_a, Response::Hello { .. }));
        let hello_b = b
            .call(Request::SystemHello {
                client_name: "cli-test".into(),
                client_source: ClientSource::Cli,
                protocol_version: rabby_protocol::PROTOCOL_VERSION,
            })
            .await;
        assert!(matches!(hello_b, Response::Hello { .. }));

        // A opens the session; both attach via session.subscribe (last_seq=0 => snapshot).
        let info = match a
            .call(Request::SessionOpen {
                profile_id: "local-two".into(),
                background: false,
            })
            .await
        {
            Response::Session(info) => info,
            other => panic!("unexpected session.open response: {other:?}"),
        };
        let sid = info.id.clone();
        let snap_a = match a
            .call(Request::SessionSubscribe {
                session_id: sid.clone(),
                last_seq: 0,
            })
            .await
        {
            Response::Snapshot(s) => s,
            other => panic!("unexpected subscribe response for A: {other:?}"),
        };
        let snap_b = match b
            .call(Request::SessionSubscribe {
                session_id: sid.clone(),
                last_seq: 0,
            })
            .await
        {
            Response::Snapshot(s) => s,
            other => panic!("unexpected subscribe response for B: {other:?}"),
        };
        assert_eq!(snap_a.session_id, sid);
        assert_eq!(snap_b.session_id, sid);

        // Both clients declare their visible session set before receiving deltas.
        assert!(matches!(
            a.call(Request::SessionSetVisible { session_ids: vec![sid.clone()] }).await,
            Response::Ok
        ));
        assert!(matches!(
            b.call(Request::SessionSetVisible { session_ids: vec![sid.clone()] }).await,
            Response::Ok
        ));

        // Start observing only deltas generated after both snapshots.
        a.events.clear();
        b.events.clear();

        // Client A (GUI) sends input; both A and B must observe the same delta seq.
        let marker_a = "TWO_CLIENT_MARK_A";
        let resp = a
            .call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode(format!("echo {marker_a}\r")),
                source: ClientSource::Gui,
            })
            .await;
        assert!(matches!(resp, Response::Ok), "unexpected input response: {resp:?}");
        let ev_a = a
            .wait_event(Duration::from_secs(8), |e| {
                matches!(e, Event::TerminalDelta(d) if d.session_id == sid && delta_text(d).contains(marker_a))
            })
            .await;
        let ev_b = b
            .wait_event(Duration::from_secs(8), |e| {
                matches!(e, Event::TerminalDelta(d) if d.session_id == sid && delta_text(d).contains(marker_a))
            })
            .await;
        let seq_a = match &ev_a {
            Event::TerminalDelta(d) => d.seq,
            _ => unreachable!(),
        };
        let seq_b = match &ev_b {
            Event::TerminalDelta(d) => d.seq,
            _ => unreachable!(),
        };
        assert_eq!(seq_a, seq_b, "both clients must see the same delta seq for A's input");

        // Client B (CLI) sends input; A must see it too.
        let marker_b = "TWO_CLIENT_MARK_B";
        let resp = b
            .call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode(format!("echo {marker_b}\r")),
                source: ClientSource::Cli,
            })
            .await;
        assert!(matches!(resp, Response::Ok), "unexpected input response: {resp:?}");
        let ev_a2 = a
            .wait_event(Duration::from_secs(8), |e| {
                matches!(e, Event::TerminalDelta(d) if d.session_id == sid && delta_text(d).contains(marker_b))
            })
            .await;
        let ev_b2 = b
            .wait_event(Duration::from_secs(8), |e| {
                matches!(e, Event::TerminalDelta(d) if d.session_id == sid && delta_text(d).contains(marker_b))
            })
            .await;
        let seq_a2 = match (&ev_a2, &ev_b2) {
            (Event::TerminalDelta(x), Event::TerminalDelta(y)) => {
                assert_eq!(x.seq, y.seq);
                x.seq
            }
            _ => unreachable!(),
        };
        assert!(seq_a2 > seq_a, "seq must increase across inputs");

        // Per-client delta stream after each snapshot is strictly monotonic (no dup/reuse).
        for (name, client, snap_seq) in [("A", &a, snap_a.seq), ("B", &b, snap_b.seq)] {
            let mut seqs = delta_seqs(&client.events, &sid, snap_seq);
            seqs.sort_unstable();
            seqs.dedup();
            for pair in seqs.windows(2) {
                assert!(
                    pair[1] > pair[0],
                    "{name}: delta seq must be strictly monotonic: {seqs:?}"
                );
            }
        }

        // Final snapshots from both clients agree with the delta stream.
        let final_a = match a.call(Request::SessionSnapshot { session_id: sid.clone() }).await {
            Response::Snapshot(s) => s,
            other => panic!("unexpected snapshot A: {other:?}"),
        };
        let final_b = match b.call(Request::SessionSnapshot { session_id: sid.clone() }).await {
            Response::Snapshot(s) => s,
            other => panic!("unexpected snapshot B: {other:?}"),
        };
        for (name, snap) in [("A", &final_a), ("B", &final_b)] {
            let text = snapshot_text(snap);
            assert!(text.contains(marker_a), "{name} snapshot missing A marker: {text}");
            assert!(text.contains(marker_b), "{name} snapshot missing B marker: {text}");
            assert!(
                snap.seq >= seq_a2.max(seq_a),
                "{name} snapshot seq {} must be >= last observed delta {}",
                snap.seq,
                seq_a2.max(seq_a)
            );
        }
        assert!(
            final_a.seq <= final_b.seq,
            "snapshots respect request order ({} <= {})",
            final_a.seq,
            final_b.seq
        );

        let resp = a.call(Request::SessionClose { session_id: sid.clone() }).await;
        assert!(matches!(resp, Response::Ok));
        assert_eq!(state.supervisor.session_count(), 0);
        accept_task.abort();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn shared_memory_data_plane_transports_deltas_and_falls_back_after_detach() {
        use rabby_ipc::data_plane::ShmReader;
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let dir = tempfile::tempdir().unwrap();
        let yaml = format!(
            "schema_version: 1\nid: local-shm\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
        );
        std::fs::write(dir.path().join("local-shm.yaml"), yaml).unwrap();
        let store = Arc::new(rabby_profile_store::ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel::<Event>(1024);
        let state = Arc::new(
            CoreState::new(store, supervisor, events).with_data_plane_shm(true),
        );
        let socket = format!(
            "pt-core-shm-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let listener = IpcListener::bind(&socket).await.unwrap();
        let serve_state = Arc::clone(&state);
        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(conn) => {
                        let st = Arc::clone(&serve_state);
                        tokio::spawn(async move {
                            serve_client(conn, st).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        let mut client = TestClient::connect(&socket).await;
        let hello = client
            .call(Request::SystemHello {
                client_name: "shm-test".into(),
                client_source: ClientSource::Gui,
                protocol_version: rabby_protocol::PROTOCOL_VERSION,
            })
            .await;
        match hello {
            Response::Hello { capabilities, .. } => {
                assert!(
                    capabilities.iter().any(|c| c == crate::rpc::DATA_PLANE_CAPABILITY),
                    "data plane capability must be advertised when enabled: {capabilities:?}"
                );
            }
            other => panic!("unexpected hello: {other:?}"),
        }
        let sid = match client
            .call(Request::SessionOpen { profile_id: "local-shm".into(), background: false })
            .await
        {
            Response::Session(info) => info.id,
            other => panic!("unexpected open: {other:?}"),
        };
        assert!(matches!(
            client.call(Request::SessionSubscribe { session_id: sid.clone(), last_seq: 0 }).await,
            Response::Snapshot(_)
        ));
        assert!(matches!(
            client.call(Request::SessionSetVisible { session_ids: vec![sid.clone()] }).await,
            Response::Ok
        ));

        let info = match client.call(Request::DataPlaneAttach { session_id: sid.clone() }).await {
            Response::DataPlane(info) => info,
            other => panic!("unexpected attach: {other:?}"),
        };
        assert_eq!(info.session_id, sid);
        assert_eq!(info.version, rabby_ipc::data_plane::SHM_VERSION);
        let mut reader = ShmReader::open(&info.segment_name, info.slot_count, info.slot_size)
            .expect("open shared-memory segment");

        let marker1 = "SHM_DELTA_MARK_1";
        assert!(matches!(
            client
                .call(Request::SessionInput {
                    session_id: sid.clone(),
                    target: Target::Session(sid.clone()),
                    data_base64: BASE64.encode(format!("echo {marker1}\r")),
                    source: ClientSource::Gui,
                })
                .await,
            Response::Ok
        ));
        let deadline = Duration::from_secs(8);
        let mut saw_shm = false;
        let mut parsed_text = String::new();
        let mut seq = 0;
        while !saw_shm {
            let next_seq = seq;
            let ev = client
                .wait_event(deadline, |e| {
                    matches!(e, Event::TerminalDeltaShm { seq: s, .. } if *s > next_seq)
                })
                .await;
            if let Event::TerminalDeltaShm { session_id, seq: s } = ev {
                assert_eq!(session_id, sid);
                let payload = reader.read(s).expect("read shm payload for notified seq");
                let delta: rabby_protocol::TerminalDelta = serde_json::from_slice(&payload).unwrap();
                assert_eq!(delta.seq, s);
                seq = s;
                let text: String = delta
                    .lines
                    .iter()
                    .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.contains(marker1) {
                    parsed_text = text;
                    saw_shm = true;
                }
            }
        }
        assert!(parsed_text.contains(marker1));
        assert!(!client.events.iter().any(|e| matches!(
            e,
            Event::TerminalDelta(d) if d.seq == seq && d.lines.iter().any(|l| l.runs.iter().any(|r| r.text.contains(marker1)))
        )), "delta delivered through shm must not also be replayed as a JSON delta");
        let metrics = match client.call(Request::SystemMetrics).await {
            Response::Metrics(m) => m,
            other => panic!("unexpected metrics: {other:?}"),
        };
        assert!(metrics.shm_frames_sent > 0, "shm notify counted: {metrics:?}");
        assert!(metrics.shm_bytes_sent > 0, "shm payload bytes counted: {metrics:?}");
        assert_eq!(metrics.shm_fallbacks, 0);

        // Detach -> subsequent deltas fall back to normal JSON IPC deltas.
        assert!(matches!(client.call(Request::DataPlaneDetach { session_id: sid.clone() }).await, Response::Ok));
        client.events.clear();
        let marker2 = "SHM_JSON_FALLBACK_2";
        assert!(matches!(
            client
                .call(Request::SessionInput {
                    session_id: sid.clone(),
                    target: Target::Session(sid.clone()),
                    data_base64: BASE64.encode(format!("echo {marker2}\r")),
                    source: ClientSource::Gui,
                })
                .await,
            Response::Ok
        ));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "JSON fallback delta missing; events: {:?}", client.events);
            let ev = client
                .wait_event(Duration::from_millis(500).min(remaining.max(Duration::from_millis(10))), |e| {
                    matches!(e, Event::TerminalDelta(d) if d.session_id == sid && delta_text(d).contains(marker2))
                })
                .await;
            if matches!(ev, Event::TerminalDelta(_)) {
                break;
            }
        }
        let _ = client.call(Request::SessionClose { session_id: sid }).await;
        drop(reader);
        accept_task.abort();
    }

    #[tokio::test]
    async fn data_plane_attach_is_rejected_when_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(rabby_profile_store::ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel::<Event>(16);
        let state = Arc::new(CoreState::new(store, supervisor, events));
        let (out_tx, _out_rx) = tokio::sync::mpsc::unbounded_channel();
        let hello = state
            .handle(
                0,
                Request::SystemHello {
                    client_name: "noshm".into(),
                    client_source: ClientSource::Cli,
                    protocol_version: rabby_protocol::PROTOCOL_VERSION,
                },
                &out_tx,
            )
            .await;
        match hello {
            Response::Hello { capabilities, .. } => {
                assert!(!capabilities
                    .iter()
                    .any(|c| c == crate::rpc::DATA_PLANE_CAPABILITY));
            }
            other => panic!("unexpected hello: {other:?}"),
        }
        let resp = state
            .handle(
                0,
                Request::DataPlaneAttach {
                    session_id: "s-missing".into(),
                },
                &out_tx,
            )
            .await;
        match resp {
            Response::Error { code, .. } => assert_eq!(code, "data_plane_unavailable"),
            other => panic!("attach must be rejected when disabled: {other:?}"),
        }
    }

    #[tokio::test]
    async fn client_disconnect_does_not_shutdown_but_system_shutdown_rpc_does() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(rabby_profile_store::ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            rabby_profile_store::ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(SessionSupervisor::new());
        let (events, _) = broadcast::channel::<Event>(16);
        let state = Arc::new(CoreState::new(store, supervisor, events));
        let socket = format!(
            "pt-core-shutdown-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let listener = IpcListener::bind(&socket).await.unwrap();
        let serve_state = Arc::clone(&state);
        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(conn) => {
                        let st = Arc::clone(&serve_state);
                        tokio::spawn(async move {
                            serve_client(conn, st).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        // Normal client: hello, status, then abrupt disconnect must NOT request
        // daemon shutdown.
        {
            let mut client = TestClient::connect(&socket).await;
            assert!(matches!(
                client
                    .call(Request::SystemHello {
                        client_name: "shutdown-test".into(),
                        client_source: ClientSource::Gui,
                        protocol_version: rabby_protocol::PROTOCOL_VERSION,
                    })
                    .await,
                Response::Hello { capabilities, .. }
                    if capabilities.iter().any(|c| c == "system.shutdown")
            ));
            assert!(matches!(client.call(Request::SystemStatus).await, Response::Status { .. }));
            drop(client);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!state.shutdown_requested(), "ordinary IPC disconnect must not stop Core");

        // Explicit `system.shutdown` RPC asks the main loop to stop gracefully.
        let mut client = TestClient::connect(&socket).await;
        assert!(matches!(
            client
                .call(Request::SystemHello {
                    client_name: "shutdown-test".into(),
                    client_source: ClientSource::Gui,
                    protocol_version: rabby_protocol::PROTOCOL_VERSION,
                })
                .await,
            Response::Hello { .. }
        ));
        assert!(matches!(client.call(Request::SystemShutdown).await, Response::Ok));
        assert!(state.shutdown_requested());
        tokio::time::timeout(Duration::from_secs(1), state.wait_for_shutdown())
            .await
            .expect("system.shutdown wakes the main loop");
        accept_task.abort();
    }
}
