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
    ClientSource, Message, Request, Response, TerminalSnapshot, CAP_SDK_HANDSHAKE,
    PROTOCOL_VERSION,
};
use serde_json::Value;

use crate::client_async::{DEFAULT_CALL_TIMEOUT, DEFAULT_CONNECT_TIMEOUT};
use crate::dto::{source_name, HelloInfo};
use crate::error::{unexpected_response, ClientError, IPC_TIMEOUT};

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
    pub async fn handshake(&mut self, client_version: &str) -> Result<HelloInfo, ClientError> {
        let hello = self
            .call(Request::SystemHello {
                client_name: self.client_name.clone(),
                client_source: self.source,
            })
            .await?;
        let mut info = match hello {
            Response::Hello {
                protocol_version,
                capabilities,
            } => HelloInfo {
                protocol_version,
                capabilities,
            },
            other => return Err(unexpected_response("hello", &other)),
        };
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
                other => return Err(unexpected_response("hello", &other)),
            };
        }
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
