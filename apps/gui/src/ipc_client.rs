//! Real GUI <-> Core IPC client (`docs/02` §5).
//!
//! Transport, framing and socket discovery come from the `ipc` crate; this
//! module owns the background worker thread, handshake validation, request id
//! correlation and event forwarding into the GPUI main thread.
//!
//! The GPUI main thread never blocks on IPC: requests are queued on a channel
//! consumed by a dedicated Tokio runtime thread, and responses/events are
//! delivered back through an async channel that the UI can await in `cx.spawn`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use crate::core_launch;
use rabby_ipc::data_plane::ShmReader;
use rabby_protocol::{
    ClientSource, Event, Message, Request, Response, Target, TerminalDelta, MAX_FRAME_BYTES,
    PROTOCOL_VERSION,
};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

/// Internal request id reserved for the worker-owned `system.hello` handshake.
const HANDSHAKE_ID: u64 = u64::MAX;
/// Internal request id for worker-owned data-plane detach requests.
const INTERNAL_DETACH_ID: u64 = u64::MAX - 1;

/// Connection state surfaced to the UI. Never pretend to be online while
/// disconnected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionStatus {
    Connecting,
    Online {
        protocol_version: u32,
        capabilities: Vec<String>,
    },
    Offline {
        reason: String,
    },
}

/// Event delivered from the IPC worker thread to the UI.
#[derive(Debug, Clone)]
pub enum ClientEvent {
    Connection(ConnectionStatus),
    Response {
        id: u64,
        body: Response,
    },
    Event(Event),
    /// A queued request could not be written because Core is offline.
    RequestError {
        id: u64,
        message: String,
    },
    /// The GUI auto-launch path is starting Core (status hint only).
    CoreLaunch(String),
}

enum ClientCommand {
    Send { message: Message },
    /// Force an immediate reconnect attempt (UI Retry / Core restart).
    Reconnect,
}

/// Handle used by the UI to talk to Core without blocking the render thread.
pub struct IpcClient {
    pub protocol_version: u32,
    pub client_name: String,
    pub socket_name: String,
    next_id: AtomicU64,
    cmd_tx: UnboundedSender<ClientCommand>,
    events_rx: Option<UnboundedReceiver<ClientEvent>>,
    last_seq: Mutex<HashMap<String, u64>>,
}

impl Default for IpcClient {
    fn default() -> Self {
        Self::new(None)
    }
}

impl std::fmt::Debug for IpcClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcClient")
            .field("socket_name", &self.socket_name)
            .field("protocol_version", &self.protocol_version)
            .finish()
    }
}

impl IpcClient {
    /// Create a client and start its background worker.
    ///
    /// `socket_name` overrides `RABBY_SOCKET` / discovery / the default socket
    /// via the shared `rabby_core_client::resolve_endpoint` logic (explicit ->
    /// discovery file -> default per-user socket). This constructor never
    /// launches Core (used by tests and non-GUI callers).
    pub fn new(socket_name: Option<&str>) -> Self {
        Self::new_with_options(socket_name, false)
    }

    /// Create a GUI client that auto-starts a detached Core when the socket is
    /// unreachable and keeps retrying until it becomes ready.
    pub fn with_auto_launch(socket_name: Option<&str>) -> Self {
        Self::new_with_options(socket_name, true)
    }

    fn new_with_options(socket_name: Option<&str>, auto_launch: bool) -> Self {
        let resolved = rabby_core_client::resolve_endpoint(socket_name).socket;
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, events_rx) = mpsc::unbounded_channel();
        let socket = resolved.clone();
        let _ = std::thread::Builder::new()
            .name("gui-ipc".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("build IPC tokio runtime");
                runtime.block_on(worker_main(socket, auto_launch, cmd_rx, event_tx));
            });
        Self {
            protocol_version: PROTOCOL_VERSION,
            client_name: "rabby-gui".into(),
            socket_name: resolved,
            next_id: AtomicU64::new(1),
            cmd_tx,
            events_rx: Some(events_rx),
            last_seq: Mutex::new(HashMap::new()),
        }
    }

    /// Take ownership of the event receiver exactly once (used by the UI task).
    pub fn take_event_receiver(&mut self) -> Option<UnboundedReceiver<ClientEvent>> {
        self.events_rx.take()
    }

    /// Ask the worker to drop the current connection (if any) and reconnect
    /// immediately, skipping the reconnect backoff.
    pub fn reconnect(&self) {
        let _ = self.cmd_tx.send(ClientCommand::Reconnect);
    }

    fn send_request(&self, body: Request) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let message = Message::Request { id, body };
        let _ = self.cmd_tx.send(ClientCommand::Send { message });
        id
    }

    pub fn hello(&self) -> u64 {
        self.send_request(Request::SystemHello {
            client_name: self.client_name.clone(),
            client_source: ClientSource::Gui,
            protocol_version: rabby_protocol::PROTOCOL_VERSION,
        })
    }

    pub fn system_status(&self) -> u64 {
        self.send_request(Request::SystemStatus)
    }

    /// Request graceful Core daemon shutdown (used by the GUI exit flow).
    pub fn system_shutdown(&self) -> u64 {
        self.send_request(Request::SystemShutdown)
    }

    pub fn profile_list(&self) -> u64 {
        self.send_request(Request::ProfileList)
    }

    pub fn profile_read(&self, id: &str) -> u64 {
        self.send_request(Request::ProfileRead { id: id.to_string() })
    }

    pub fn mcp_http_status(&self) -> u64 {
        self.send_request(Request::McpHttpStatus)
    }

    pub fn mcp_http_control(&self, action: &str) -> u64 {
        self.send_request(Request::McpHttpControl {
            action: action.to_string(),
        })
    }

    pub fn sync_status(&self) -> u64 {
        self.send_request(Request::SyncStatus)
    }

    pub fn sync_run(&self) -> u64 {
        self.send_request(Request::SyncRun)
    }

    pub fn sync_set_password(&self, password: &str) -> u64 {
        self.send_request(Request::SyncSetPassword {
            password: rabby_protocol::SecretInput::new(password),
        })
    }

    pub fn profile_validate(&self, id: &str) -> u64 {
        self.send_request(Request::ProfileValidate { id: id.to_string() })
    }

    pub fn profile_save(&self, id: &str, expected_revision: u64, content: &str) -> u64 {
        self.send_request(Request::ProfileSave {
            id: id.to_string(),
            expected_revision,
            content: content.to_string(),
        })
    }

    pub fn profile_create(&self, id: &str, content: &str) -> u64 {
        self.send_request(Request::ProfileCreate {
            id: id.to_string(),
            content: content.to_string(),
        })
    }

    pub fn profile_delete(&self, id: &str) -> u64 {
        self.send_request(Request::ProfileDelete { id: id.to_string() })
    }

    pub fn profile_watch(&self) -> u64 {
        self.send_request(Request::ProfileWatch)
    }

    pub fn session_open(&self, profile_id: &str) -> u64 {
        self.send_request(Request::SessionOpen {
            profile_id: profile_id.to_string(),
            background: false,
        })
    }

    pub fn session_open_directory(&self, directory: &str) -> u64 {
        self.send_request(Request::SessionOpenDirectory {
            directory: directory.to_string(),
        })
    }

    pub fn session_list(&self) -> u64 {
        self.send_request(Request::SessionList)
    }

    pub fn session_close(&self, session_id: &str) -> u64 {
        self.send_request(Request::SessionClose { session_id: session_id.to_string() })
    }

    pub fn session_focus(&self, session_id: &str) -> u64 {
        self.send_request(Request::SessionFocus {
            session_id: Some(session_id.to_string()),
        })
    }

    pub fn session_input(&self, session_id: &str, target: Target, data: &[u8]) -> u64 {
        self.send_request(Request::SessionInput {
            session_id: session_id.to_string(),
            target,
            data_base64: base64::engine::general_purpose::STANDARD.encode(data),
            source: ClientSource::Gui,
        })
    }

    pub fn session_resize(
        &self,
        session_id: &str,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> u64 {
        self.send_request(Request::SessionResize {
            session_id: session_id.to_string(),
            cols,
            rows,
            pixel_width,
            pixel_height,
        })
    }

    pub fn session_subscribe(&self, session_id: &str, last_seq: u64) -> u64 {
        self.send_request(Request::SessionSubscribe {
            session_id: session_id.to_string(),
            last_seq,
        })
    }

    pub fn session_snapshot(&self, session_id: &str) -> u64 {
        self.send_request(Request::SessionSnapshot { session_id: session_id.to_string() })
    }

    // ---- SFTP file panel (docs/15) ----
    pub fn sftp_open(&self, session_id: &str) -> u64 {
        self.send_request(Request::SftpOpen { session_id: session_id.to_string() })
    }

    pub fn sftp_close(&self, session_id: &str) -> u64 {
        self.send_request(Request::SftpClose { session_id: session_id.to_string() })
    }

    pub fn sftp_list(&self, session_id: &str, path: &str) -> u64 {
        self.send_request(Request::SftpList {
            session_id: session_id.to_string(),
            path: path.to_string(),
        })
    }

    pub fn sftp_mkdir(&self, session_id: &str, path: &str) -> u64 {
        self.send_request(Request::SftpMkdir {
            session_id: session_id.to_string(),
            path: path.to_string(),
        })
    }

    pub fn sftp_rename(&self, session_id: &str, from: &str, to: &str, overwrite: bool) -> u64 {
        self.send_request(Request::SftpRename {
            session_id: session_id.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            overwrite,
        })
    }

    pub fn sftp_delete(&self, session_id: &str, path: &str, recursive: bool) -> u64 {
        self.send_request(Request::SftpDelete {
            session_id: session_id.to_string(),
            path: path.to_string(),
            recursive,
        })
    }

    pub fn sftp_upload(
        &self,
        session_id: &str,
        local_paths: Vec<String>,
        remote_dir: &str,
        overwrite: bool,
    ) -> u64 {
        self.send_request(Request::SftpUpload {
            session_id: session_id.to_string(),
            local_paths,
            remote_dir: remote_dir.to_string(),
            overwrite,
        })
    }

    pub fn sftp_download(
        &self,
        session_id: &str,
        remote_paths: Vec<String>,
        local_dir: &str,
        overwrite: bool,
    ) -> u64 {
        self.send_request(Request::SftpDownload {
            session_id: session_id.to_string(),
            remote_paths,
            local_dir: local_dir.to_string(),
            overwrite,
        })
    }

    pub fn sftp_stage_download(&self, session_id: &str, remote_paths: Vec<String>) -> u64 {
        self.send_request(Request::SftpStageDownload {
            session_id: session_id.to_string(),
            remote_paths,
        })
    }

    pub fn sftp_cancel(&self, session_id: &str, transfer_id: &str) -> u64 {
        self.send_request(Request::SftpCancel {
            session_id: session_id.to_string(),
            transfer_id: transfer_id.to_string(),
        })
    }

    /// Fetch scrollback history above the viewport (docs/02 §6 restore).
    /// `max_lines == 0` requests the full retained history.
    pub fn session_history(&self, session_id: &str, max_lines: u32) -> u64 {
        self.send_request(Request::SessionHistory {
            session_id: session_id.to_string(),
            max_lines,
        })
    }

    pub fn session_reconnect(&self, session_id: &str) -> u64 {
        self.send_request(Request::SessionReconnect { session_id: session_id.to_string() })
    }

    /// Set (`Some`) or clear (`None`) the per-session display alias. Session
    /// addressing always keeps using the immutable session id.
    pub fn session_rename(&self, session_id: &str, alias: Option<&str>) -> u64 {
        self.send_request(Request::SessionRename {
            session_id: session_id.to_string(),
            alias: alias.map(str::to_string),
        })
    }

    pub fn session_stats(&self, session_id: &str) -> u64 {
        self.send_request(Request::SessionStats { session_id: session_id.to_string() })
    }

    pub fn session_logging(&self, session_id: &str, enabled: Option<bool>) -> u64 {
        self.send_request(Request::SessionLogging {
            session_id: session_id.to_string(),
            enabled,
        })
    }

    /// List discovered plugins with declarative toolbar/action contributions.
    pub fn plugin_list(&self) -> u64 {
        self.send_request(Request::PluginList)
    }

    /// Invoke a declared plugin action (dispatched by Core with bounded timeout).
    pub fn plugin_action(&self, plugin_id: &str, action_id: &str, session_id: Option<String>) -> u64 {
        self.plugin_action_with_args(plugin_id, action_id, session_id, BTreeMap::new())
    }

    /// Invoke a declared plugin action with string arguments (e.g. builtin
    /// logging/builtin action contracts). The connection's fixed `source=gui`
    /// is authoritative; no caller can forge a plugin source.
    pub fn plugin_action_with_args(
        &self,
        plugin_id: &str,
        action_id: &str,
        session_id: Option<String>,
        args: BTreeMap<String, String>,
    ) -> u64 {
        self.send_request(Request::PluginAction {
            plugin_id: plugin_id.to_string(),
            action_id: action_id.to_string(),
            session_id,
            args,
        })
    }

    /// Declare which sessions are currently visible/active so Core stops
    /// pushing deltas for background tabs (docs/02 §5.6 P0).
    pub fn session_set_visible(&self, session_ids: &[String]) -> u64 {
        self.send_request(Request::SessionSetVisible { session_ids: session_ids.to_vec() })
    }

    /// Opt in to the optional shared-memory data plane for one session.
    pub fn data_plane_attach(&self, session_id: &str) -> u64 {
        self.send_request(Request::DataPlaneAttach {
            session_id: session_id.to_string(),
        })
    }

    /// Detach from the shared-memory data plane (fallback to JSON deltas).
    pub fn data_plane_detach(&self, session_id: &str) -> u64 {
        self.send_request(Request::DataPlaneDetach {
            session_id: session_id.to_string(),
        })
    }

    pub fn command_run(
        &self,
        profile_id: &str,
        command_id: &str,
        args: BTreeMap<String, String>,
        target: Target,
    ) -> u64 {
        self.send_request(Request::CommandRun {
            profile_id: profile_id.to_string(),
            command_id: command_id.to_string(),
            args,
            target,
            source: ClientSource::Gui,
        })
    }

    /// Track the highest applied delta seq for a session (used when resubscribing).
    pub fn observe_delta(&self, session_id: &str, seq: u64) {
        let mut map = self.last_seq.lock().expect("last_seq mutex");
        let entry = map.entry(session_id.to_string()).or_insert(0);
        if seq > *entry {
            *entry = seq;
        }
    }

    pub fn last_seq(&self, session_id: &str) -> u64 {
        self.last_seq
            .lock()
            .expect("last_seq mutex")
            .get(session_id)
            .copied()
            .unwrap_or(0)
    }
}

async fn worker_main(
    socket: String,
    auto_launch: bool,
    mut cmd_rx: UnboundedReceiver<ClientCommand>,
    event_tx: UnboundedSender<ClientEvent>,
) {
    let mut throttle = core_launch::LaunchThrottle::default();
    let mut announced_launch = false;
    loop {
        let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Connecting));
        match connect_and_handshake(&socket, &event_tx).await {
            Ok(conn) => {
                announced_launch = false;
                if !serve_connected(conn, &mut cmd_rx, &event_tx).await {
                    return;
                }
            }
            Err(reason) => {
                // Auto-start Core (detached) when the GUI asked for it and the
                // launch is not throttled. Core's single-instance lock makes
                // repeated spawns harmless.
                let mut launch_hint: Option<String> = None;
                let mut spawned_now = false;
                if auto_launch {
                    let attempt = core_launch::ensure_core_running(&socket, &mut throttle);
                    spawned_now = matches!(attempt, core_launch::LaunchAttempt::Spawned(_));
                    if let Some(hint) = core_launch::attempt_hint(&attempt) {
                        launch_hint = Some(hint.to_string());
                        if !announced_launch {
                            announced_launch = true;
                            let _ = event_tx.send(ClientEvent::CoreLaunch(hint.to_string()));
                        }
                    }
                }
                let reason = match launch_hint {
                    Some(hint) => format!("{reason} · {hint}"),
                    None => reason,
                };
                let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Offline { reason }));
                // Back off before retrying; still drain queued requests so the
                // UI gets explicit offline errors instead of hanging.
                let mut immediate = false;
                let deadline = tokio::time::Instant::now()
                    + if spawned_now {
                        Duration::from_millis(400)
                    } else {
                        Duration::from_millis(1000)
                    };
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep_until(deadline) => break,
                        cmd = cmd_rx.recv() => match cmd {
                            Some(ClientCommand::Send { message }) => {
                                if let Message::Request { id, .. } = message {
                                    let _ = event_tx.send(ClientEvent::RequestError {
                                        id,
                                        message: "Core is offline".into(),
                                    });
                                }
                            }
                            Some(ClientCommand::Reconnect) => {
                                immediate = true;
                                break;
                            }
                            None => return,
                        }
                    }
                }
                if immediate {
                    // Allow an immediate new launch attempt on manual retry.
                    throttle = core_launch::LaunchThrottle::default();
                }
            }
        }
    }
}

async fn connect_and_handshake(
    socket: &str,
    event_tx: &UnboundedSender<ClientEvent>,
) -> Result<rabby_ipc::IpcConnection, String> {
    let mut conn = tokio::time::timeout(
        Duration::from_millis(1500),
        rabby_ipc::IpcConnection::connect(socket),
    )
    .await
    .map_err(|_| format!("connect to Core timed out ({socket})"))?
    .map_err(|e| e.to_string())?;

    let hello = Message::Request {
        id: HANDSHAKE_ID,
        body: Request::SystemHello {
            client_name: "rabby-gui".into(),
            client_source: ClientSource::Gui,
            protocol_version: rabby_protocol::PROTOCOL_VERSION,
        },
    };
    rabby_ipc::write_frame_async(&mut conn, &hello)
        .await
        .map_err(|e| e.to_string())?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let msg = tokio::time::timeout_at(deadline, rabby_ipc::read_frame_async(&mut conn))
            .await
            .map_err(|_| "Core handshake timed out".to_string())?
            .map_err(|e| e.to_string())?;
        match msg {
            Message::Response { id, body } if id == HANDSHAKE_ID => match body {
                Response::Hello { protocol_version, capabilities } => {
                    if protocol_version != PROTOCOL_VERSION {
                        return Err(format!(
                            "protocol version mismatch: core={protocol_version}, gui={PROTOCOL_VERSION}"
                        ));
                    }
                    let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Online {
                        protocol_version,
                        capabilities,
                    }));
                    return Ok(conn);
                }
                Response::Error { code, message, .. } => {
                    return Err(format!("handshake rejected ({code}): {message}"));
                }
                other => {
                    return Err(format!("unexpected handshake response: {other:?}"));
                }
            },
            Message::Event(event) => {
                let _ = event_tx.send(ClientEvent::Event(event));
            }
            _ => {}
        }
    }
}

/// Decode one complete length-prefixed frame from `buf`, if available.
/// Used with cancel-safe `AsyncReadExt::read` so a pending command can never
/// drop a partially-read frame and desynchronize the stream.
fn decode_buffered_frame(buf: &mut Vec<u8>) -> Option<Result<Message, rabby_ipc::IpcError>> {
    if buf.len() < 4 {
        return None;
    }
    let len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_FRAME_BYTES {
        return Some(Err(rabby_ipc::IpcError::FrameTooLarge {
            len: len as u32,
            max: MAX_FRAME_BYTES,
        }));
    }
    if buf.len() < 4 + len {
        return None;
    }
    let payload = buf[4..4 + len].to_vec();
    buf.drain(..4 + len);
    Some(rabby_ipc::decode_frame_payload(&payload))
}

/// Serve an established connection. Returns `false` when the UI side dropped
/// the command channel and the worker should exit.
async fn serve_connected(
    conn: rabby_ipc::IpcConnection,
    cmd_rx: &mut UnboundedReceiver<ClientCommand>,
    event_tx: &UnboundedSender<ClientEvent>,
) -> bool {
    let (mut reader, mut writer) = tokio::io::split(conn);
    let mut read_buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut shm_readers: HashMap<String, ShmReader> = HashMap::new();
    let mut shm_detaching: HashSet<String> = HashSet::new();

    async fn send_detach(
        writer: &mut tokio::io::WriteHalf<rabby_ipc::IpcConnection>,
        session_id: &str,
    ) {
        let msg = Message::Request {
            id: INTERNAL_DETACH_ID,
            body: Request::DataPlaneDetach {
                session_id: session_id.to_string(),
            },
        };
        let _ = rabby_ipc::write_frame_async(writer, &msg).await;
    }

    loop {
        tokio::select! {
            // `read` is cancel-safe: if a command wins the select, no bytes
            // are consumed; frames are only decoded after they arrive whole.
            read = reader.read(&mut chunk) => {
                match read {
                    Ok(0) => {
                        let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Offline {
                            reason: "Core connection lost: connection closed before a complete frame was received".into(),
                        }));
                        return true;
                    }
                    Ok(n) => {
                        read_buf.extend_from_slice(&chunk[..n]);
                        loop {
                            match decode_buffered_frame(&mut read_buf) {
                                None => break,
                                Some(Ok(Message::Response { id, body })) => {
                                    if id == INTERNAL_DETACH_ID {
                                        // Internal detach acknowledgement: not for the UI.
                                        continue;
                                    }
                                    if let Response::DataPlane(info) = &body {
                                        let opened = ShmReader::open(
                                            &info.segment_name,
                                            info.slot_count,
                                            info.slot_size,
                                        );
                                        match opened {
                                            Ok(shm) => {
                                                shm_readers.insert(info.session_id.clone(), shm);
                                                shm_detaching.remove(&info.session_id);
                                                let _ = event_tx.send(ClientEvent::Response { id, body });
                                            }
                                            Err(e) => {
                                                let session_id = info.session_id.clone();
                                                let _ = event_tx.send(ClientEvent::Response {
                                                    id,
                                                    body: Response::Error {
                                                        code: "data_plane_unavailable".into(),
                                                        message: format!("failed to open shared-memory segment: {e}"),
                                                    details: None,
                                                    },
                                                });
                                                if shm_detaching.insert(session_id.clone()) {
                                                    send_detach(&mut writer, &session_id).await;
                                                }
                                            }
                                        }
                                        continue;
                                    }
                                    let _ = event_tx.send(ClientEvent::Response { id, body });
                                }
                                Some(Ok(Message::Event(Event::TerminalDeltaShm { session_id, seq }))) => {
                                    let read = match shm_readers.get_mut(&session_id) {
                                        Some(reader) => reader.read(seq),
                                        None => Err(rabby_ipc::data_plane::ReadError::Gap),
                                    };
                                    match read {
                                        Ok(payload) => match serde_json::from_slice::<TerminalDelta>(&payload) {
                                            Ok(delta) => {
                                                let _ = event_tx.send(ClientEvent::Event(
                                                    Event::TerminalDelta(delta),
                                                ));
                                            }
                                            Err(_) => {
                                                shm_readers.remove(&session_id);
                                                let _ = event_tx.send(ClientEvent::Event(
                                                    Event::TerminalResync {
                                                        session_id: session_id.clone(),
                                                        latest_seq: seq,
                                                    },
                                                ));
                                                if shm_detaching.insert(session_id.clone()) {
                                                    send_detach(&mut writer, &session_id).await;
                                                }
                                            }
                                        },
                                        Err(_) => {
                                            shm_readers.remove(&session_id);
                                            let _ = event_tx.send(ClientEvent::Event(
                                                Event::TerminalResync {
                                                    session_id: session_id.clone(),
                                                    latest_seq: seq,
                                                },
                                            ));
                                            if shm_detaching.insert(session_id.clone()) {
                                                send_detach(&mut writer, &session_id).await;
                                            }
                                        }
                                    }
                                }
                                Some(Ok(Message::Event(event))) => {
                                    let _ = event_tx.send(ClientEvent::Event(event));
                                }
                                Some(Ok(Message::Request { .. })) => {}
                                Some(Err(e)) => {
                                    let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Offline {
                                        reason: format!("Core connection lost: {e}"),
                                    }));
                                    return true;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Offline {
                            reason: format!("Core connection lost: {e}"),
                        }));
                        return true;
                    }
                }
            }
            cmd = cmd_rx.recv() => match cmd {
                Some(ClientCommand::Send { message }) => {
                    let id = match &message {
                        Message::Request { id, .. } => Some(*id),
                        _ => None,
                    };
                    if let Err(e) = rabby_ipc::write_frame_async(&mut writer, &message).await {
                        let reason = format!("Core write failed: {e}");
                        if let Some(id) = id {
                            let _ = event_tx.send(ClientEvent::RequestError {
                                id,
                                message: reason.clone(),
                            });
                        }
                        let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Offline { reason }));
                        return true;
                    }
                }
                Some(ClientCommand::Reconnect) => {
                    let _ = event_tx.send(ClientEvent::Connection(ConnectionStatus::Offline {
                        reason: crate::i18n::t("notices.manual_reconnect"),
                    }));
                    return true;
                }
                None => return false,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::{
        ConnectionType, Event as CoreEvent, GlyphRun, LineDelta, ProfileSummary, SessionInfo,
        SessionState, TerminalDelta,
    };
    use std::sync::Arc;
    use tokio::sync::oneshot;

    fn unique_socket(prefix: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{prefix}-{}-{nanos}", std::process::id())
    }

    async fn next_event<F>(
        rx: &mut UnboundedReceiver<ClientEvent>,
        mut predicate: F,
        timeout_ms: u64,
    ) -> Option<ClientEvent>
    where
        F: FnMut(&ClientEvent) -> bool,
    {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match tokio::time::timeout(remaining, rx.recv()).await {
                Ok(Some(ev)) if predicate(&ev) => return Some(ev),
                Ok(Some(_)) => continue,
                Ok(None) => return None,
                Err(_) => return None,
            }
        }
    }

    async fn fake_core_server(
        listener: rabby_ipc::IpcListener,
        received_input: Arc<Mutex<Vec<u8>>>,
        done: oneshot::Sender<()>,
    ) {
        let mut conn = listener.accept().await.unwrap();
        loop {
            match conn.read_message().await {
                Ok(Message::Request { id, body }) => {
                    let mut push_event = false;
                    let response = match body {
                        Request::SystemHello { .. } => Response::Hello {
                            protocol_version: PROTOCOL_VERSION,
                            capabilities: vec!["profile.list".into(), "session.input".into()],
                        },
                        Request::ProfileList => Response::Profiles(vec![ProfileSummary {
                            id: "windows-pwsh".into(),
                            name: "Local Shell (Auto)".into(),
                            kind: "terminal".into(),
                            favorite: true,
                            diagnostic_error_count: 0,
                            diagnostic_warning_count: 1,
                            auto: false,
                        }]),
                        Request::SessionInput { data_base64, .. } => {
                            let bytes = base64::engine::general_purpose::STANDARD
                                .decode(data_base64.as_bytes())
                                .unwrap();
                            received_input.lock().unwrap().extend_from_slice(&bytes);
                            Response::Ok
                        }
                        Request::SystemStatus => Response::Status {
                            version: "0.1.0".into(),
                            uptime_seconds: 5,
                            session_count: 1,
                        },
                        Request::SessionList => {
                            push_event = true;
                            Response::Sessions(vec![SessionInfo {
                                id: "s-1".into(),
                                profile_id: "windows-pwsh".into(),
                                state: SessionState::Connected,
                                connection_type: ConnectionType::Local,
                                profile_revision: 1,
                                recording: false,
                                display_name: "Local Shell (Auto)".into(),
                                alias: None,
                            }])
                        }
                        _ => Response::Ok,
                    };
                    conn.write_message(&Message::Response { id, body: response })
                        .await
                        .unwrap();
                    if push_event {
                        let delta = TerminalDelta {
                            session_id: "s-1".into(),
                            seq: 1,
                            revision: 1,
                            lines: vec![LineDelta {
                                row: 0,
                                runs: vec![GlyphRun {
                                    column: 0,
                                    text: "ok".into(),
                                    style: 0,
                                }],
                            }],
                            cursor_row: 0,
                            cursor_column: 2,
                            modes: Default::default(),
                            styles: Default::default(),
                        };
                        conn.write_message(&Message::Event(CoreEvent::TerminalDelta(delta)))
                            .await
                            .unwrap();
                    }
                }
                _ => break,
            }
        }
        let _ = done.send(());
    }

    #[tokio::test]
    async fn client_handshake_correlates_responses_events_and_input() {
        let socket = unique_socket("rabby-gui-test");
        let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let (done_tx, _done_rx) = oneshot::channel();
        let server_received = Arc::clone(&received);
        let server = tokio::spawn(fake_core_server(listener, server_received, done_tx));

        let mut client = IpcClient::new(Some(&socket));
        let mut rx = client.take_event_receiver().unwrap();

        let online = next_event(
            &mut rx,
            |ev| matches!(ev, ClientEvent::Connection(ConnectionStatus::Online { .. })),
            5000,
        )
        .await
        .expect("online handshake event");
        match online {
            ClientEvent::Connection(ConnectionStatus::Online { protocol_version, capabilities }) => {
                assert_eq!(protocol_version, PROTOCOL_VERSION);
                assert!(capabilities.contains(&"session.input".to_string()));
            }
            other => panic!("unexpected: {other:?}"),
        }

        let profile_id = client.profile_list();
        let response = next_event(
            &mut rx,
            |ev| matches!(ev, ClientEvent::Response { id, .. } if *id == profile_id),
            3000,
        )
        .await
        .expect("profile.list response");
        match response {
            ClientEvent::Response { id, body: Response::Profiles(profiles) } => {
                assert_eq!(id, profile_id);
                assert_eq!(profiles.len(), 1);
                assert_eq!(profiles[0].id, "windows-pwsh");
            }
            other => panic!("unexpected: {other:?}"),
        }

        let input_id = client.session_input("s-1", Target::Active, b"echo hi\r");
        assert!(matches!(
            next_event(
                &mut rx,
                |ev| matches!(ev, ClientEvent::Response { id, .. } if *id == input_id),
                3000
            )
            .await,
            Some(ClientEvent::Response { body: Response::Ok, .. })
        ));
        assert_eq!(received.lock().unwrap().as_slice(), b"echo hi\r");

        let list_id = client.session_list();
        let sessions = next_event(
            &mut rx,
            |ev| matches!(ev, ClientEvent::Response { id, .. } if *id == list_id),
            3000,
        )
        .await
        .expect("session.list response");
        assert!(matches!(
            sessions,
            ClientEvent::Response { body: Response::Sessions(list), .. } if list.len() == 1
        ));
        let delta = next_event(
            &mut rx,
            |ev| matches!(ev, ClientEvent::Event(CoreEvent::TerminalDelta(d)) if d.seq == 1),
            3000,
        )
        .await
        .expect("terminal.delta event");
        assert!(matches!(delta, ClientEvent::Event(CoreEvent::TerminalDelta(_))));

        drop(client);
        server.abort();
    }

    #[tokio::test]
    async fn client_reports_offline_without_claiming_online() {
        let socket = unique_socket("rabby-gui-missing");
        let mut client = IpcClient::new(Some(&socket));
        let mut rx = client.take_event_receiver().unwrap();
        let offline = next_event(
            &mut rx,
            |ev| matches!(ev, ClientEvent::Connection(ConnectionStatus::Offline { .. })),
            4000,
        )
        .await
        .expect("offline event");
        assert!(matches!(offline, ClientEvent::Connection(ConnectionStatus::Offline { .. })));

        // Requests queued while offline get an explicit error, never hang.
        let id = client.profile_list();
        let error = next_event(
            &mut rx,
            |ev| matches!(ev, ClientEvent::RequestError { id: rid, .. } if *rid == id),
            4000,
        )
        .await
        .expect("offline request error");
        assert!(matches!(error, ClientEvent::RequestError { .. }));
    }

    #[test]
    fn buffered_frame_decoder_handles_split_frames_and_rejects_huge_length() {
        let msg = Message::Request { id: 7, body: Request::SystemStatus };
        let bytes = rabby_ipc::encode_message(&msg).unwrap();
        let mut buf = Vec::new();
        for (i, byte) in bytes.iter().copied().enumerate() {
            buf.push(byte);
            if i + 1 < bytes.len() {
                assert!(decode_buffered_frame(&mut buf).is_none(), "partial frame at {i}");
            } else {
                let decoded = decode_buffered_frame(&mut buf).unwrap().unwrap();
                assert!(matches!(decoded, Message::Request { id: 7, .. }));
                assert!(buf.is_empty());
            }
        }
        // Two frames concatenated decode in order without losing bytes.
        let mut two = bytes.clone();
        two.extend_from_slice(&bytes);
        assert!(matches!(decode_buffered_frame(&mut two).unwrap().unwrap(), Message::Request { id: 7, body: Request::SystemStatus }));
        assert!(matches!(decode_buffered_frame(&mut two).unwrap().unwrap(), Message::Request { id: 7, body: Request::SystemStatus }));
        assert!(two.is_empty());
        // Oversized prefix is reported without waiting for payload.
        let mut huge = ((MAX_FRAME_BYTES + 1) as u32).to_le_bytes().to_vec();
        assert!(matches!(
            decode_buffered_frame(&mut huge),
            Some(Err(rabby_ipc::IpcError::FrameTooLarge { .. }))
        ));
    }

    #[test]
    fn tracks_last_seq_per_session() {
        let client = IpcClient::new(Some("unused-in-this-test-socket"));
        assert_eq!(client.last_seq("s-1"), 0);
        client.observe_delta("s-1", 7);
        client.observe_delta("s-1", 3);
        assert_eq!(client.last_seq("s-1"), 7);
        assert_eq!(client.last_seq("s-2"), 0);
    }
}
