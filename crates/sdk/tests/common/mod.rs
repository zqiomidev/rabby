//! Reusable fake Core (real local IPC socket) for SDK integration tests.

#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use dotterm_ipc::{build_frame, IpcConnection, IpcListener};
use dotterm_protocol::Message;
use dotterm_protocol::{
    ClientSource, ConnectionType, CoreMetrics, Diagnostic, Event as ProtoEvent, GlyphRun, LineDelta,
    PluginActionResult, PluginContributions, PluginRuntimeState, PluginStatus, ProfileDocument,
    ProfileSummary, Request, Response, SessionInfo, SessionReadResult, SessionState, SessionStats,
    StyleTableUpdate, Target, TerminalHistory, TerminalSnapshot, TerminalSnapshotSlice,
    PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::task::JoinHandle;

pub fn new_capabilities() -> Vec<String> {
    [
        "sdk.handshake",
        "sdk.source",
        "profile.list",
        "profile.read",
        "profile.validate",
        "profile.save",
        "profile.watch",
        "session.input",
        "session.focus",
        "session.background",
        "session.reconnect",
        "session.stats",
        "session.logging",
        "session.subscribe",
        "session.visible",
        "session.snapshot.slice",
        "session.history",
        "command.run",
        "system.metrics",
        "plugins.manifest-v1",
        "plugins.actions",
        "plugins.targets",
        "plugins.builtin",
        "plugins.command-bar",
        "plugins.action-data",
        "session.read",
        "hooks.subscribe",
        "hooks.observe-only",
        "hooks.high-frequency",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

pub fn legacy_capabilities() -> Vec<String> {
    new_capabilities()
        .into_iter()
        .filter(|cap| cap != "sdk.handshake" && cap != "session.background")
        .collect()
}

pub fn unique_socket(prefix: &str) -> String {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(
        "{prefix}-{}-{nanos}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

#[derive(Clone)]
pub struct FakeConfig {
    pub capabilities: Vec<String>,
    pub protocol_version: u32,
    /// Raw JSON event frames written right after the `systemHello` response.
    pub events_after_hello: Vec<Value>,
    /// Raw JSON event frames written before the `sessionSubscribe` response.
    pub events_before_subscribe_response: Vec<Value>,
    /// Raw JSON event frames written right after the `sessionSubscribe` response.
    pub events_after_subscribe_response: Vec<Value>,
    /// Text rendered into fake snapshots (line 0).
    pub snapshot_text: String,
    /// Error `(code, message)` returned for the next `profile_list_failures`
    /// requests (defaults to `core_unavailable` when `None`).
    pub profile_list_error: Option<(String, String)>,
    pub profile_list_failures: Arc<AtomicUsize>,
    pub profile_save_failures: Arc<AtomicUsize>,
    /// Raw JSON event frames written after the `profileWatch` response.
    pub profile_watch_events: Vec<Value>,
    /// Raw JSON event frames written after a plugin `plugin.hello` response.
    pub hook_events_after_plugin_hello: Vec<Value>,
    /// Raw JSON event frames written after a `hooks.subscribe` response.
    pub hook_events_after_subscribe: Vec<Value>,
    /// Optional error returned by `plugin.hello`.
    pub plugin_hello_error: Option<(String, String)>,
    /// When set, `dataPlane.attach` succeeds with this info (the test owns the
    /// real shared-memory segment); otherwise it returns `data_plane_unavailable`.
    pub data_plane_info: Option<dotterm_protocol::DataPlaneInfo>,
    /// Raw JSON event frames written after the `dataPlane.attach` response.
    pub events_after_data_plane_attach: Vec<Value>,
}

impl Default for FakeConfig {
    fn default() -> Self {
        Self {
            capabilities: new_capabilities(),
            protocol_version: PROTOCOL_VERSION,
            events_after_hello: Vec::new(),
            events_before_subscribe_response: Vec::new(),
            events_after_subscribe_response: Vec::new(),
            snapshot_text: "READY".to_string(),
            profile_list_error: None,
            profile_list_failures: Arc::new(AtomicUsize::new(0)),
            profile_save_failures: Arc::new(AtomicUsize::new(0)),
            profile_watch_events: Vec::new(),
            hook_events_after_plugin_hello: Vec::new(),
            hook_events_after_subscribe: Vec::new(),
            plugin_hello_error: None,
            data_plane_info: None,
            events_after_data_plane_attach: Vec::new(),
        }
    }
}

struct FakeState {
    config: FakeConfig,
    requests: Arc<Mutex<Vec<Request>>>,
    sessions: Mutex<Vec<SessionInfo>>,
    recording: Mutex<std::collections::HashSet<String>>,
    next_session: AtomicUsize,
}

pub struct FakeCore {
    pub socket: String,
    pub requests: Arc<Mutex<Vec<Request>>>,
    pub config: FakeConfig,
    task: JoinHandle<()>,
}

impl FakeCore {
    pub fn request_log(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    pub fn shutdown(self) {
        self.task.abort();
    }
}

pub async fn spawn_fake_core(config: FakeConfig) -> FakeCore {
    let socket = unique_socket("dotterm-sdk-test");
    let listener = IpcListener::bind(&socket).await.unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let state = Arc::new(FakeState {
        config: config.clone(),
        requests: Arc::clone(&requests),
        sessions: Mutex::new(Vec::new()),
        recording: Mutex::new(std::collections::HashSet::new()),
        next_session: AtomicUsize::new(1),
    });
    let task = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok(conn) => {
                    let state = Arc::clone(&state);
                    tokio::spawn(async move {
                        handle_connection(conn, state).await;
                    });
                }
                Err(_) => break,
            }
        }
    });
    FakeCore {
        socket,
        requests,
        config,
        task,
    }
}

async fn write_raw_event(conn: &mut IpcConnection, value: &Value) {
    let payload = serde_json::to_vec(value).unwrap();
    let frame = build_frame(&payload);
    let _ = conn.write_all(&frame).await;
    let _ = conn.flush().await;
}

async fn write_message(conn: &mut IpcConnection, msg: &Message) {
    let _ = conn.write_message(msg).await;
}

async fn send_events(conn: &mut IpcConnection, events: &[Value]) {
    for event in events {
        write_raw_event(conn, event).await;
    }
}

async fn handle_connection(mut conn: IpcConnection, state: Arc<FakeState>) {
    let mut hello_events_sent = false;
    let mut conn_source: Option<ClientSource> = None;
    let mut plugin_bound = false;
    loop {
        let request = match conn.read_message().await {
            Ok(Message::Request { id, body }) => (id, body),
            Ok(_) => continue,
            Err(_) => break,
        };
        let (id, body) = request;
        state.requests.lock().unwrap().push(body.clone());

        let mut after_response: Vec<Value> = Vec::new();
        // Mirror Core: a plugin connection must bind via plugin.hello before
        // any other request (including system.negotiate).
        if conn_source == Some(ClientSource::Plugin)
            && !plugin_bound
            && !matches!(
                body,
                Request::SystemHello { .. } | Request::PluginHello { .. }
            )
        {
            let response = Response::Error {
                code: "permission_denied".into(),
                message: "plugin connection must complete plugin.hello before calling other operations"
                    .into(),
            };
            write_message(&mut conn, &Message::Response { id, body: response }).await;
            continue;
        }
        let response = match body {
            Request::SystemHello {
                client_source, ..
            } => {
                conn_source = Some(client_source);
                if !hello_events_sent {
                    hello_events_sent = true;
                    after_response = state.config.events_after_hello.clone();
                }
                Response::Hello {
                    protocol_version: state.config.protocol_version,
                    capabilities: state.config.capabilities.clone(),
                }
            }
            Request::SystemNegotiate {
                protocol_version, ..
            } => {
                if protocol_version != state.config.protocol_version {
                    Response::Error {
                        code: "unsupported_protocol_version".into(),
                        message: format!(
                            "Core supports protocol version {}, client requested {protocol_version}",
                            state.config.protocol_version
                        ),
                    }
                } else {
                    Response::Hello {
                        protocol_version: state.config.protocol_version,
                        capabilities: state.config.capabilities.clone(),
                    }
                }
            }
            Request::SystemStatus => Response::Status {
                version: "0.1.0-fake".into(),
                uptime_seconds: 7,
                session_count: state.sessions.lock().unwrap().len(),
            },
            Request::SystemMetrics => Response::Metrics(CoreMetrics::default()),
            Request::ProfileList => {
                if take_failure(&state.config.profile_list_failures) {
                    let (code, message) = state
                        .config
                        .profile_list_error
                        .clone()
                        .unwrap_or_else(|| {
                            ("core_unavailable".into(), "transient profile list failure".into())
                        });
                    Response::Error { code, message }
                } else {
                    Response::Profiles(vec![ProfileSummary {
                        id: "demo".into(),
                        name: "Demo Profile".into(),
                        kind: "terminal".into(),
                        favorite: true,
                        diagnostic_error_count: 0,
                        diagnostic_warning_count: 1,
                        auto: false,
                    }])
                }
            }
            Request::ProfileRead { id } => Response::Profile(ProfileDocument {
                id: id.clone(),
                path: format!("profiles/{id}.yaml"),
                format: "yaml".into(),
                content: format!(
                    "schema_version: 1\nid: {id}\nkind: terminal\nname: Demo\npassword: secret://demo/password\n"
                ),
                revision: 3,
                icon_svg: None,
            }),
            Request::ProfileValidate { .. } => Response::Diagnostics(vec![Diagnostic {
                severity: "warning".into(),
                code: "demo_warning".into(),
                message: "demo diagnostic".into(),
                source: "schema".into(),
                file: "profiles/demo.yaml".into(),
                start_line: 1,
                start_column: 1,
                end_line: 2,
                end_column: 1,
                pointer: "/name".into(),
            }]),
            Request::ProfileSave {
                expected_revision,
                ..
            } => {
                if take_failure(&state.config.profile_save_failures) {
                    Response::Error {
                        code: "core_unavailable".into(),
                        message: "transient profile save failure".into(),
                    }
                } else {
                    Response::Saved {
                        revision: expected_revision + 1,
                    }
                }
            }
            Request::ProfileWatch => {
                after_response = state.config.profile_watch_events.clone();
                Response::Ok
            }
            Request::SessionOpen {
                profile_id,
                background: _,
            } => {
                let n = state.next_session.fetch_add(1, Ordering::Relaxed);
                let info = SessionInfo {
                    id: format!("s-{n}"),
                    profile_id: profile_id.clone(),
                    state: SessionState::Connected,
                    connection_type: ConnectionType::Local,
                    profile_revision: 1,
                    recording: false,
                };
                state.sessions.lock().unwrap().push(info.clone());
                Response::Session(info)
            }
            Request::SessionList => Response::Sessions(state.sessions.lock().unwrap().clone()),
            Request::SessionFocus { session_id } => {
                let sessions = state.sessions.lock().unwrap();
                match session_id {
                    Some(id) => match sessions.iter().find(|s| s.id == id) {
                        Some(info) => Response::SessionFocus {
                            focused: true,
                            session_id: Some(id.clone()),
                            session: Some(info.clone()),
                        },
                        None => Response::Error {
                            code: "not_found".into(),
                            message: format!("session '{id}' does not exist"),
                        },
                    },
                    None => Response::SessionFocus {
                        focused: sessions.first().is_some(),
                        session_id: sessions.first().map(|s| s.id.clone()),
                        session: sessions.first().cloned(),
                    },
                }
            }
            Request::SessionClose { session_id } => {
                let mut sessions = state.sessions.lock().unwrap();
                let before = sessions.len();
                sessions.retain(|s| s.id != session_id);
                if sessions.len() == before {
                    Response::Error {
                        code: "not_found".into(),
                        message: format!("session '{session_id}' does not exist"),
                    }
                } else {
                    Response::Ok
                }
            }
            Request::SessionReconnect { session_id } => {
                let sessions = state.sessions.lock().unwrap();
                match sessions.iter().find(|s| s.id == session_id) {
                    Some(info) => Response::SessionReconnect {
                        accepted: true,
                        session: info.clone(),
                    },
                    None => Response::Error {
                        code: "not_found".into(),
                        message: format!("session '{session_id}' does not exist"),
                    },
                }
            }
            Request::SessionInput { .. }
            | Request::SessionResize { .. }
            | Request::SessionSetVisible { .. }
            | Request::CommandRun { .. } => Response::Ok,
            Request::SessionLogging { session_id, enabled } => {
                let mut recording = state.recording.lock().unwrap();
                let value = match enabled {
                    Some(flag) => {
                        if flag {
                            recording.insert(session_id.clone());
                        } else {
                            recording.remove(&session_id);
                        }
                        flag
                    }
                    None => recording.contains(&session_id),
                };
                Response::SessionLogging {
                    session_id,
                    recording: value,
                }
            }
            Request::SessionStats { session_id } => Response::SessionStats {
                session_id,
                stats: SessionStats {
                    input_bytes: 11,
                    output_bytes: 22,
                    control_events: 3,
                    oob_events: 4,
                    oob_bytes: 5,
                },
            },
            Request::SessionHistory {
                session_id,
                max_lines,
            } => Response::History(TerminalHistory {
                session_id,
                seq: 9,
                revision: 2,
                cols: 80,
                lines: vec![LineDelta {
                    row: 0,
                    runs: vec![GlyphRun {
                        column: 0,
                        text: format!("HISTORY(max_lines={max_lines})"),
                        style: 0,
                    }],
                }],
                styles: StyleTableUpdate::default(),
                total_lines: 1,
                truncated: false,
            }),
            Request::SessionSnapshotSlice {
                session_id,
                start_row,
                max_rows,
            } => {
                let _ = max_rows;
                let snapshot = snapshot_for(&session_id, &state.config.snapshot_text);
                Response::SnapshotSlice(TerminalSnapshotSlice {
                    session_id,
                    seq: snapshot.seq,
                    revision: snapshot.revision,
                    cols: snapshot.cols,
                    rows: snapshot.rows,
                    start_row,
                    total_rows: snapshot.rows,
                    lines: snapshot.lines,
                    cursor_row: snapshot.cursor_row,
                    cursor_column: snapshot.cursor_column,
                    styles: snapshot.styles,
                    done: true,
                })
            }
            Request::SessionRead {
                session_id,
                max_lines,
                max_bytes,
                filter,
            } => {
                let _ = (max_lines, max_bytes);
                let text = match filter.as_deref() {
                    Some(filter) if !state.config.snapshot_text.contains(filter) => String::new(),
                    _ => state.config.snapshot_text.clone(),
                };
                let line_count = if text.is_empty() {
                    0
                } else {
                    text.split('\n').count() as u32
                };
                Response::SessionRead(SessionReadResult {
                    session_id,
                    seq: 9,
                    byte_len: text.len() as u32,
                    line_count,
                    text,
                    truncated: false,
                })
            }
            Request::PluginList => Response::PluginList {
                plugins: vec![sample_plugin_status("com.example.demo")],
            },
            Request::PluginStatus { plugin_id } => {
                if plugin_id == "missing" {
                    Response::Error {
                        code: "plugin_not_found".into(),
                        message: format!("plugin '{plugin_id}' is not installed or discovered"),
                    }
                } else {
                    Response::PluginStatus(sample_plugin_status(&plugin_id))
                }
            }
            Request::PluginAction {
                plugin_id,
                action_id,
                ..
            } => {
                if action_id == "missing" {
                    Response::Error {
                        code: "plugin_action_unknown".into(),
                        message: format!("plugin '{plugin_id}' does not declare action '{action_id}'"),
                    }
                } else {
                    Response::PluginAction(PluginActionResult {
                        plugin_id,
                        action_id,
                        request_id: "act-1".into(),
                        ok: true,
                        message: Some("done".into()),
                        elapsed_ms: 7,
                        data: None,
                    })
                }
            }
            Request::PluginHello {
                plugin_id,
                manifest_digest,
                api_version,
                ..
            } => {
                if conn_source != Some(ClientSource::Plugin) {
                    Response::Error {
                        code: "permission_denied".into(),
                        message: "plugin.hello requires client_source=plugin".into(),
                    }
                } else if let Some((code, message)) = state.config.plugin_hello_error.clone() {
                    Response::Error { code, message }
                } else {
                    plugin_bound = true;
                    after_response = state.config.hook_events_after_plugin_hello.clone();
                    Response::PluginHello {
                        plugin_id,
                        manifest_digest,
                        api_version,
                        granted_operations: vec![
                            "session.list".into(),
                            "session.snapshot".into(),
                            "session.read".into(),
                            "session.input".into(),
                            "session.logging".into(),
                            "hooks.subscribe".into(),
                        ],
                        granted_events: vec![
                            "session.opened".into(),
                            "session.closed".into(),
                            "session.state_changed".into(),
                            "hook.dropped".into(),
                        ],
                    }
                }
            }
            Request::HooksSubscribe { events, .. } => {
                if conn_source != Some(ClientSource::Plugin) || !plugin_bound {
                    Response::Error {
                        code: "permission_denied".into(),
                        message: "hooks.subscribe requires a plugin connection bound with plugin.hello".into(),
                    }
                } else {
                    after_response = state.config.hook_events_after_subscribe.clone();
                    let granted = if events.is_empty() {
                        vec![
                            "session.opened".into(),
                            "session.closed".into(),
                            "session.state_changed".into(),
                            "hook.dropped".into(),
                        ]
                    } else {
                        events
                    };
                    Response::HooksSubscribed { events: granted }
                }
            }
            Request::HooksUnsubscribe => Response::Ok,
            Request::SessionSnapshot { session_id } => Response::Snapshot(snapshot_for(
                &session_id,
                &state.config.snapshot_text,
            )),
            Request::SessionSubscribe { session_id, .. } => {
                send_events(
                    &mut conn,
                    &state.config.events_before_subscribe_response,
                )
                .await;
                after_response = state.config.events_after_subscribe_response.clone();
                Response::Snapshot(snapshot_for(&session_id, &state.config.snapshot_text))
            }
            Request::DataPlaneAttach { .. } => {
                if let Some(info) = state.config.data_plane_info.clone() {
                    after_response = state.config.events_after_data_plane_attach.clone();
                    Response::DataPlane(info)
                } else {
                    Response::Error {
                        code: "data_plane_unavailable".into(),
                        message: "shared-memory data plane is disabled on fake Core".into(),
                    }
                }
            }
            Request::DataPlaneDetach { .. } => Response::Ok,
            _ => Response::Error {
                code: "unsupported_capability".into(),
                message: "fake core does not implement this request".into(),
            },
        };
        write_message(&mut conn, &Message::Response { id, body: response }).await;
        if !after_response.is_empty() {
            send_events(&mut conn, &after_response).await;
        }
    }
}

fn take_failure(counter: &AtomicUsize) -> bool {
    let mut current = counter.load(Ordering::Relaxed);
    loop {
        if current == 0 {
            return false;
        }
        match counter.compare_exchange(
            current,
            current - 1,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
}

fn sample_plugin_status(plugin_id: &str) -> PluginStatus {
    PluginStatus {
        id: plugin_id.to_string(),
        name: "Demo Plugin".into(),
        version: "1.2.3".into(),
        description: Some("fake plugin".into()),
        manifest_digest: "digest-abc".into(),
        kind: dotterm_protocol::PluginKind::External,
        targets: vec![dotterm_protocol::PluginTarget::Core, dotterm_protocol::PluginTarget::Gui],
        enabled: true,
        valid: true,
        state: PluginRuntimeState::Running,
        declared_operations: vec!["session.list".into(), "session.read".into()],
        declared_events: vec!["session.opened".into()],
        granted_operations: vec!["session.list".into(), "session.read".into()],
        granted_events: vec!["session.opened".into()],
        effective_operations: vec!["session.list".into(), "session.read".into()],
        effective_events: vec!["session.opened".into()],
        diagnostics: vec![],
        contributions: PluginContributions {
            toolbar: vec![dotterm_protocol::PluginToolbarItem {
                id: "demo-btn".into(),
                label: "Demo".into(),
                icon: Some("terminal".into()),
                location: "session_toolbar_more".into(),
                action: "greet".into(),
                tooltip: Some("Demo action".into()),
            }],
            ..Default::default()
        },
        last_error: None,
        restart_count: 0,
        audit: vec![dotterm_protocol::PluginAuditEntry {
            at_ms: 1,
            plugin_id: plugin_id.to_string(),
            operation: "session.list".into(),
            outcome: "ok".into(),
            detail: None,
        }],
    }
}

fn snapshot_for(session_id: &str, text: &str) -> TerminalSnapshot {
    TerminalSnapshot {
        session_id: session_id.to_string(),
        seq: 9,
        revision: 2,
        cols: 80,
        rows: 1,
        lines: vec![LineDelta {
            row: 0,
            runs: vec![GlyphRun {
                column: 0,
                text: text.to_string(),
                style: 0,
            }],
        }],
        cursor_row: 0,
        cursor_column: text.len().min(u16::MAX as usize) as u16,
        styles: StyleTableUpdate::default(),
    }
}

// Helpers for building raw event JSON fixtures.
pub fn raw_event(name: &str, data: Value) -> Value {
    json!({"kind": "event", "event": name, "data": data})
}

pub fn known_event(event: ProtoEvent) -> Value {
    serde_json::to_value(Message::Event(event)).unwrap()
}

pub fn sample_target_session(session_id: &str) -> Target {
    Target::Session(session_id.to_string())
}

pub fn source_sdk() -> ClientSource {
    ClientSource::Sdk
}
