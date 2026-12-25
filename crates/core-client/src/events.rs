//! Long-lived async IPC connection for event subscriptions.
//!
//! Unlike [`crate::AsyncClient`] (which opens one request connection per
//! operation so concurrent calls cannot interleave frames), this type reads
//! asynchronous events interleaved with request/response frames on a single
//! connection. Unknown future event names are preserved as
//! [`AsyncEventItem::Unknown`] instead of closing the connection.

use std::collections::VecDeque;
use std::time::Duration;

use dotterm_ipc::{read_frame_lenient_async, write_frame_async, IpcConnection, LenientFrame};
use dotterm_protocol::{
    ClientSource, DataPlaneInfo, Message, Request, Response, SessionReadResult, TerminalSnapshot,
    TerminalSnapshotSlice, CAP_SDK_HANDSHAKE, PROTOCOL_VERSION,
};
use serde_json::Value;

use crate::client_async::{DEFAULT_CALL_TIMEOUT, DEFAULT_CONNECT_TIMEOUT};
use crate::dto::{
    source_name, HelloInfo, HooksSubscribedResult, PluginHelloResult, SessionInputResult,
    SessionListResult,
};
use crate::error::{unexpected_response, ClientError, IPC_TIMEOUT};
use crate::input::encode_base64;
use crate::params::{
    HooksSubscribeParams, PluginHelloParams, SessionInputParams, SessionReadParams,
};
use crate::target::target_to_string;

fn check_protocol_version(info: HelloInfo) -> Result<HelloInfo, ClientError> {
    if info.protocol_version != PROTOCOL_VERSION {
        return Err(ClientError::new(
            "unsupported_protocol_version",
            format!(
                "Core speaks protocol version {}, this client supports {}",
                info.protocol_version, PROTOCOL_VERSION
            ),
        ));
    }
    Ok(info)
}

/// One item delivered on an [`AsyncEventConnection`].
#[derive(Debug, Clone)]
pub enum AsyncEventItem {
    /// A known protocol event.
    Event(dotterm_protocol::Event),
    /// A future/unknown event name; `raw` is the event's `data` payload.
    Unknown { name: String, raw: Value },
}

/// Async event-capable connection with a fixed audit `source`.
pub struct AsyncEventConnection {
    conn: IpcConnection,
    socket: String,
    source: ClientSource,
    client_name: String,
    next_id: u64,
    call_timeout: Duration,
    pending: VecDeque<AsyncEventItem>,
}

impl AsyncEventConnection {
    pub async fn connect(socket: &str, source: ClientSource) -> Result<Self, ClientError> {
        Self::connect_with_timeouts(
            socket,
            source,
            DEFAULT_CONNECT_TIMEOUT,
            DEFAULT_CALL_TIMEOUT,
        )
        .await
    }

    pub async fn connect_with_timeouts(
        socket: &str,
        source: ClientSource,
        connect_timeout: Duration,
        call_timeout: Duration,
    ) -> Result<Self, ClientError> {
        let conn = tokio::time::timeout(connect_timeout, IpcConnection::connect(socket))
            .await
            .map_err(|_| {
                ClientError::core_unavailable(
                    socket,
                    format!("connect timed out after {} ms", connect_timeout.as_millis()),
                )
            })?
            .map_err(|e| ClientError::core_unavailable(socket, e))?;
        Ok(Self {
            conn,
            socket: socket.to_string(),
            source,
            client_name: source_name(source).to_string(),
            next_id: 1,
            call_timeout,
            pending: VecDeque::new(),
        })
    }

    pub fn with_client_name(mut self, name: impl Into<String>) -> Self {
        self.client_name = name.into();
        self
    }

    pub fn socket(&self) -> &str {
        &self.socket
    }

    pub fn source(&self) -> ClientSource {
        self.source
    }

    /// Send one request and await its matching response. Events received in
    /// the meantime are queued for [`Self::next_event`].
    pub async fn call(&mut self, body: Request) -> Result<Response, ClientError> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let timeout = self.call_timeout;
        let response = tokio::time::timeout(timeout, async {
            write_frame_async(&mut self.conn, &Message::Request { id, body })
                .await
                .map_err(ClientError::ipc_error)?;
            loop {
                match read_frame_lenient_async(&mut self.conn).await {
                    Ok(LenientFrame::Known(Message::Response { id: rid, body })) if rid == id => {
                        return Ok(body);
                    }
                    Ok(LenientFrame::Known(Message::Response { id: rid, .. })) => {
                        return Err(ClientError::ipc_error(format!(
                            "mismatched response id: expected {id}, got {rid}"
                        )));
                    }
                    Ok(LenientFrame::Known(Message::Event(event))) => {
                        self.pending.push_back(AsyncEventItem::Event(event));
                    }
                    Ok(LenientFrame::UnknownEvent { name, raw }) => {
                        self.pending.push_back(AsyncEventItem::Unknown { name, raw });
                    }
                    Ok(LenientFrame::Known(Message::Request { .. })) => {
                        return Err(ClientError::ipc_error("unexpected request from server"));
                    }
                    Err(e) if e_is_eof(&e) => {
                        return Err(ClientError::ipc_error("Core connection closed"));
                    }
                    Err(e) => return Err(ClientError::ipc_error(e)),
                }
            }
        })
        .await
        .map_err(|_| {
            ClientError::with_extra(
                IPC_TIMEOUT,
                format!("Core request timed out after {} ms", timeout.as_millis()),
                serde_json::json!({"timeout_ms": timeout.as_millis() as u64}),
            )
        })??;
        match response {
            Response::Error { code, message } => Err(ClientError::from_core(code, message)),
            other => Ok(other),
        }
    }

    /// Capability-gated handshake for an event connection.
    ///
    /// Plugin connections are an exception to the `system.negotiate` step:
    /// Core requires `plugin.hello` immediately after `system.hello` for
    /// `client_source: "plugin"` connections, so no other request may be sent
    /// before binding. Use [`Self::handshake_hello_only`] followed by
    /// [`Self::plugin_hello`] in that case.
    pub async fn handshake(&mut self, client_version: &str) -> Result<HelloInfo, ClientError> {
        let mut info = self.send_hello().await?;
        if info.capabilities.iter().any(|c| c == CAP_SDK_HANDSHAKE) {
            let negotiated = self
                .call(Request::SystemNegotiate {
                    client_name: self.client_name.clone(),
                    client_source: self.source,
                    client_version: client_version.to_string(),
                    protocol_version: PROTOCOL_VERSION,
                    capabilities: Vec::new(),
                })
                .await?;
            info = match negotiated {
                Response::Hello {
                    protocol_version,
                    capabilities,
                } => HelloInfo {
                    protocol_version,
                    capabilities,
                },
                other => return Err(unexpected_response("negotiate", &other)),
            };
        }
        check_protocol_version(info)
    }

    /// Send only `system.hello` (no `system.negotiate`).
    ///
    /// Required for plugin connections, where Core rejects any request other
    /// than `plugin.hello` between `system.hello` and binding. Callers that
    /// are not binding a plugin identity should prefer [`Self::handshake`].
    pub async fn handshake_hello_only(&mut self) -> Result<HelloInfo, ClientError> {
        let info = self.send_hello().await?;
        check_protocol_version(info)
    }

    async fn send_hello(&mut self) -> Result<HelloInfo, ClientError> {
        let hello = self
            .call(Request::SystemHello {
                client_name: self.client_name.clone(),
                client_source: self.source,
            })
            .await?;
        match hello {
            Response::Hello {
                protocol_version,
                capabilities,
            } => Ok(HelloInfo {
                protocol_version,
                capabilities,
            }),
            other => Err(unexpected_response("hello", &other)),
        }
    }

    /// Declare visible sessions for delta push filtering.
    pub async fn session_set_visible(&mut self, session_ids: &[String]) -> Result<(), ClientError> {
        match self
            .call(Request::SessionSetVisible {
                session_ids: session_ids.to_vec(),
            })
            .await?
        {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Request Profile change/diagnostic events on this connection
    /// (`profile.watch`). Core broadcasts events to connected clients; callers
    /// then read them via [`Self::next_event`].
    pub async fn profile_watch(&mut self) -> Result<(), ClientError> {
        match self.call(Request::ProfileWatch).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Bind this connection to a plugin identity (`plugin.hello`). The
    /// connection must already have sent `system.hello` with
    /// [`ClientSource::Plugin`].
    pub async fn plugin_hello(
        &mut self,
        params: PluginHelloParams,
    ) -> Result<PluginHelloResult, ClientError> {
        params.validate()?;
        match self
            .call(Request::PluginHello {
                plugin_id: params.plugin_id,
                manifest_digest: params.manifest_digest,
                sdk_version: params.sdk_version,
                api_version: params.api_version,
            })
            .await?
        {
            Response::PluginHello {
                plugin_id,
                manifest_digest,
                api_version,
                granted_operations,
                granted_events,
            } => Ok(PluginHelloResult {
                plugin_id,
                manifest_digest,
                api_version,
                granted_operations,
                granted_events,
            }),
            other => Err(unexpected_response("pluginHello", &other)),
        }
    }

    /// List sessions on this connection (`session.list`, plugin-allowed).
    pub async fn session_list(&mut self) -> Result<SessionListResult, ClientError> {
        match self.call(Request::SessionList).await? {
            Response::Sessions(sessions) => Ok(SessionListResult {
                sessions,
                // Plugins cannot query focus (`session.focus` is denied).
                focused_session_id: None,
            }),
            other => Err(unexpected_response("sessions", &other)),
        }
    }

    /// Fetch a raw terminal snapshot on this connection.
    pub async fn terminal_snapshot(&mut self, session_id: &str) -> Result<TerminalSnapshot, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self
            .call(Request::SessionSnapshot {
                session_id: session_id.to_string(),
            })
            .await?
        {
            Response::Snapshot(snapshot) => Ok(snapshot),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    /// Fetch one paginated visible-grid snapshot slice on this connection.
    pub async fn session_snapshot_slice(
        &mut self,
        session_id: &str,
        start_row: u16,
        max_rows: u16,
    ) -> Result<TerminalSnapshotSlice, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self
            .call(Request::SessionSnapshotSlice {
                session_id: session_id.to_string(),
                start_row,
                max_rows,
            })
            .await?
        {
            Response::SnapshotSlice(slice) => Ok(slice),
            other => Err(unexpected_response("snapshotSlice", &other)),
        }
    }

    /// Bounded read-only terminal tail read on this connection (`session.read`).
    pub async fn session_read(
        &mut self,
        params: SessionReadParams,
    ) -> Result<SessionReadResult, ClientError> {
        let resolved = params.resolve()?;
        match self
            .call(Request::SessionRead {
                session_id: resolved.session_id,
                max_lines: Some(resolved.max_lines),
                max_bytes: Some(resolved.max_bytes),
                filter: resolved.filter,
            })
            .await?
        {
            Response::SessionRead(result) => Ok(result),
            other => Err(unexpected_response("sessionRead", &other)),
        }
    }

    /// Write input on this connection (`session.input`, plugin-allowed). The
    /// audit source is the connection source; `ClientSource::Plugin`
    /// connections are forced to `plugin` by Core.
    pub async fn session_input(
        &mut self,
        params: SessionInputParams,
    ) -> Result<SessionInputResult, ClientError> {
        let prepared = params.prepare()?;
        match self
            .call(Request::SessionInput {
                session_id: prepared.session_id.clone(),
                target: prepared.target.clone(),
                data_base64: encode_base64(&prepared.bytes),
                source: self.source,
            })
            .await?
        {
            Response::Ok => Ok(SessionInputResult {
                sent: true,
                session_id: prepared.session_id,
                target: target_to_string(&prepared.target),
                bytes: prepared.bytes.len(),
                source: source_name(self.source).to_string(),
            }),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Subscribe this (plugin-bound) connection to observe-only Hook events
    /// (`hooks.subscribe`).
    pub async fn hooks_subscribe(
        &mut self,
        params: HooksSubscribeParams,
    ) -> Result<HooksSubscribedResult, ClientError> {
        params.validate()?;
        match self
            .call(Request::HooksSubscribe {
                events: params.events,
                session_id: params.session_id,
                profile_id: params.profile_id,
            })
            .await?
        {
            Response::HooksSubscribed { events } => Ok(HooksSubscribedResult { events }),
            other => Err(unexpected_response("hooksSubscribed", &other)),
        }
    }

    /// Remove this connection's Hook subscription (`hooks.unsubscribe`).
    pub async fn hooks_unsubscribe(&mut self) -> Result<(), ClientError> {
        match self.call(Request::HooksUnsubscribe).await? {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Opt into the shared-memory data plane for `session_id` on this
    /// connection (`dataPlane.attach`).
    pub async fn data_plane_attach(&mut self, session_id: &str) -> Result<DataPlaneInfo, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self
            .call(Request::DataPlaneAttach {
                session_id: session_id.to_string(),
            })
            .await?
        {
            Response::DataPlane(info) => Ok(info),
            other => Err(unexpected_response("dataPlane", &other)),
        }
    }

    /// Detach from the shared-memory data plane (`dataPlane.detach`; JSON
    /// deltas resume automatically).
    pub async fn data_plane_detach(&mut self, session_id: &str) -> Result<(), ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self
            .call(Request::DataPlaneDetach {
                session_id: session_id.to_string(),
            })
            .await?
        {
            Response::Ok => Ok(()),
            other => Err(unexpected_response("ok", &other)),
        }
    }

    /// Send `session.subscribe`; returns the initial snapshot (if any).
    /// Replayed deltas arrive as queued events before the response.
    pub async fn session_subscribe(
        &mut self,
        session_id: &str,
        last_seq: u64,
    ) -> Result<Option<TerminalSnapshot>, ClientError> {
        crate::params::require_non_empty("session_id", session_id)?;
        match self
            .call(Request::SessionSubscribe {
                session_id: session_id.to_string(),
                last_seq,
            })
            .await?
        {
            Response::Snapshot(snapshot) => Ok(Some(snapshot)),
            Response::Ok => Ok(None),
            other => Err(unexpected_response("snapshot", &other)),
        }
    }

    /// Wait for the next event (queued during a call or freshly read). Never
    /// blocks Core and preserves unknown event names.
    pub async fn next_event(&mut self) -> Result<AsyncEventItem, ClientError> {
        if let Some(item) = self.pending.pop_front() {
            return Ok(item);
        }
        loop {
            match read_frame_lenient_async(&mut self.conn).await {
                Ok(LenientFrame::Known(Message::Event(event))) => {
                    return Ok(AsyncEventItem::Event(event));
                }
                Ok(LenientFrame::UnknownEvent { name, raw }) => {
                    return Ok(AsyncEventItem::Unknown { name, raw });
                }
                Ok(LenientFrame::Known(Message::Response { .. })) => continue,
                Ok(LenientFrame::Known(Message::Request { .. })) => {
                    return Err(ClientError::ipc_error("unexpected request from server"));
                }
                Err(dotterm_ipc::IpcError::UnexpectedEof) => {
                    return Err(ClientError::ipc_error("Core connection closed"));
                }
                Err(e) => return Err(ClientError::ipc_error(e)),
            }
        }
    }
}

fn e_is_eof(error: &dotterm_ipc::IpcError) -> bool {
    matches!(
        error,
        dotterm_ipc::IpcError::UnexpectedEof | dotterm_ipc::IpcError::Io(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_socket(prefix: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{prefix}-{}-{nanos}", std::process::id())
    }

    #[tokio::test]
    async fn event_connection_queues_interleaved_and_unknown_events() {
        let socket = unique_socket("dotterm-cc-events");
        let listener = dotterm_ipc::IpcListener::bind(&socket).await.unwrap();
        let server = tokio::spawn(async move {
            let mut conn = listener.accept().await.unwrap();
            let Message::Request { id, body } = conn.read_message().await.unwrap() else {
                panic!("expected request");
            };
            assert!(matches!(body, Request::SystemHello { .. }));
            conn.write_message(&Message::Event(dotterm_protocol::Event::CoreShutdown))
                .await
                .unwrap();
            conn.write_message(&Message::Response {
                id,
                body: Response::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    capabilities: vec!["sdk.source".into()],
                },
            })
            .await
            .unwrap();
            // Send raw unknown event frame, then EOF.
            let frame = dotterm_ipc::build_frame(
                br#"{"kind":"event","event":"futureEvent","data":{"k":1}}"#,
            );
            use tokio::io::AsyncWriteExt;
            conn.write_all(&frame).await.unwrap();
            conn.flush().await.unwrap();
        });

        let mut conn = AsyncEventConnection::connect(&socket, ClientSource::Sdk)
            .await
            .unwrap();
        let hello = conn.handshake("1.0.0").await.unwrap();
        assert_eq!(hello.protocol_version, PROTOCOL_VERSION);
        assert!(!hello.capabilities.iter().any(|c| c == CAP_SDK_HANDSHAKE));
        // The event interleaved before the response was queued, not lost.
        match conn.next_event().await.unwrap() {
            AsyncEventItem::Event(dotterm_protocol::Event::CoreShutdown) => {}
            other => panic!("unexpected: {other:?}"),
        }
        match conn.next_event().await.unwrap() {
            AsyncEventItem::Unknown { name, raw } => {
                assert_eq!(name, "futureEvent");
                assert_eq!(raw["k"], 1);
            }
            other => panic!("unexpected: {other:?}"),
        }
        let err = conn.next_event().await.unwrap_err();
        assert_eq!(err.code, "ipc_error");
        server.await.unwrap();
    }
}
