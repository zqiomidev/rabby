//! Single async request/response IPC connection (kept for direct callers and
//! tests; [`crate::AsyncClient`] multiplexes over a shared connection).

use std::time::Duration;

use rabby_ipc::IpcConnection;
use rabby_protocol::{Request, Response};

use crate::client_async::{DEFAULT_CALL_TIMEOUT, DEFAULT_CONNECT_TIMEOUT};
use crate::error::{ClientError, IPC_TIMEOUT};

/// One async request/response connection to Core.
pub struct AsyncConnection {
    conn: IpcConnection,
    next_id: u64,
    timeout: Duration,
}

impl AsyncConnection {
    pub async fn connect(socket: &str) -> Result<Self, ClientError> {
        Self::connect_with_timeouts(socket, DEFAULT_CONNECT_TIMEOUT, DEFAULT_CALL_TIMEOUT).await
    }

    pub async fn connect_with_timeout(socket: &str, timeout: Duration) -> Result<Self, ClientError> {
        Self::connect_with_timeouts(socket, DEFAULT_CONNECT_TIMEOUT, timeout).await
    }

    pub async fn connect_with_timeouts(
        socket: &str,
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
            next_id: 1,
            timeout: call_timeout,
        })
    }

    pub async fn call(&mut self, body: Request) -> Result<Response, ClientError> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let response = tokio::time::timeout(self.timeout, self.conn.request(id, body))
            .await
            .map_err(|_| {
                ClientError::with_extra(
                    IPC_TIMEOUT,
                    format!(
                        "Core request timed out after {} ms",
                        self.timeout.as_millis()
                    ),
                    serde_json::json!({"timeout_ms": self.timeout.as_millis() as u64}),
                )
            })?
            .map_err(ClientError::ipc_error)?;
        match response {
            Response::Error {
                code,
                message,
                details,
            } => Err(ClientError::from_core_details(code, message, details)),
            other => Ok(other),
        }
    }
}
