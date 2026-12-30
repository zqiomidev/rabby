//! Shared, multiplexed async IPC connection backing [`crate::AsyncClient`].
//!
//! A single Tokio connection is reused across concurrent requests: each
//! request gets a unique id and a oneshot response slot, while a background
//! reader task dispatches response frames by id and ignores server events.
//! This removes per-tool-call socket connect/handshake overhead for the MCP
//! Server and SDK. Requests are never retried automatically (a write could
//! already have been processed by Core); after a connection/transport error
//! the dead connection is marked closed and the next request reconnects.

use std::{
    collections::HashMap,
    fmt,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use rabby_ipc::{read_frame_async, write_frame_async, IpcConnection};
use rabby_protocol::{Message, Request, Response};
use tokio::{
    io::{ReadHalf, WriteHalf},
    sync::{oneshot, Mutex as AsyncMutex},
};

use crate::error::{ClientError, IPC_TIMEOUT};

type PendingMap = HashMap<u64, oneshot::Sender<Result<Response, String>>>;

struct SharedConn {
    writer: AsyncMutex<WriteHalf<IpcConnection>>,
    pending: Mutex<PendingMap>,
    next_id: AtomicU64,
    alive: AtomicBool,
}

impl SharedConn {
    fn lock_pending(&self) -> std::sync::MutexGuard<'_, PendingMap> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Mark the connection dead and fail every waiting caller promptly.
    fn fail(&self, message: &str) {
        self.alive.store(false, Ordering::SeqCst);
        let waiters: Vec<_> = self.lock_pending().drain().collect();
        for (_, tx) in waiters {
            let _ = tx.send(Err(message.to_string()));
        }
    }

    async fn call(&self, body: Request, timeout: Duration) -> Result<Response, ClientError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.lock_pending().insert(id, tx);

        let result = tokio::time::timeout(timeout, async {
            {
                let mut writer = self.writer.lock().await;
                if let Err(error) =
                    write_frame_async(&mut *writer, &Message::Request { id, body }).await
                {
                    self.lock_pending().remove(&id);
                    drop(writer);
                    self.fail("Core connection closed");
                    return Err(ClientError::ipc_error(error));
                }
            }
            match rx.await {
                Ok(Ok(response)) => Ok(response),
                Ok(Err(message)) => Err(ClientError::ipc_error(message)),
                Err(_) => Err(ClientError::ipc_error("Core connection closed")),
            }
        })
        .await;

        match result {
            Ok(Ok(response)) => map_response(response),
            Ok(Err(error)) => Err(error),
            Err(_) => {
                self.lock_pending().remove(&id);
                Err(ClientError::with_extra(
                    IPC_TIMEOUT,
                    format!("Core request timed out after {} ms", timeout.as_millis()),
                    serde_json::json!({"timeout_ms": timeout.as_millis() as u64}),
                ))
            }
        }
    }

    async fn reader_loop(mut reader: ReadHalf<IpcConnection>, conn: Arc<SharedConn>) {
        loop {
            match read_frame_async(&mut reader).await {
                Ok(Message::Response { id, body }) => {
                    let waiter = conn.lock_pending().remove(&id);
                    if let Some(tx) = waiter {
                        let _ = tx.send(Ok(body));
                    }
                }
                Ok(Message::Event(_)) => continue,
                Ok(Message::Request { .. }) => {
                    conn.fail("unexpected request from server");
                    break;
                }
                Err(rabby_ipc::IpcError::UnexpectedEof) => {
                    conn.fail("Core connection closed");
                    break;
                }
                Err(error) => {
                    conn.fail(&format!("IPC error: {error}"));
                    break;
                }
            }
        }
    }
}

fn map_response(response: Response) -> Result<Response, ClientError> {
    match response {
        Response::Error {
            code,
            message,
            details,
        } => Err(ClientError::from_core_details(code, message, details)),
        other => Ok(other),
    }
}

/// Cloneable pool holding (at most) one multiplexed connection.
#[derive(Clone)]
pub(crate) struct SharedAsyncPool {
    socket: String,
    state: Arc<AsyncMutex<Option<Arc<SharedConn>>>>,
}

impl fmt::Debug for SharedAsyncPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedAsyncPool")
            .field("socket", &self.socket)
            .finish()
    }
}

impl SharedAsyncPool {
    pub(crate) fn new(socket: impl Into<String>) -> Self {
        Self {
            socket: socket.into(),
            state: Arc::new(AsyncMutex::new(None)),
        }
    }

    /// Return a request handle bound to the shared connection, connecting (or
    /// reconnecting) when none is alive.
    pub(crate) async fn connect(
        &self,
        connect_timeout: Duration,
        call_timeout: Duration,
    ) -> Result<SharedHandle, ClientError> {
        let mut guard = self.state.lock().await;
        if let Some(conn) = guard.as_ref() {
            if conn.alive.load(Ordering::SeqCst) {
                return Ok(SharedHandle {
                    conn: Arc::clone(conn),
                    timeout: call_timeout,
                });
            }
        }
        *guard = None;
        let stream = tokio::time::timeout(connect_timeout, IpcConnection::connect(&self.socket))
            .await
            .map_err(|_| {
                ClientError::core_unavailable(
                    &self.socket,
                    format!(
                        "connect timed out after {} ms",
                        connect_timeout.as_millis()
                    ),
                )
            })?
            .map_err(|e| ClientError::core_unavailable(&self.socket, e))?;
        let (reader, writer) = tokio::io::split(stream);
        let conn = Arc::new(SharedConn {
            writer: AsyncMutex::new(writer),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            alive: AtomicBool::new(true),
        });
        let reader_conn = Arc::clone(&conn);
        tokio::spawn(async move {
            SharedConn::reader_loop(reader, reader_conn).await;
        });
        *guard = Some(Arc::clone(&conn));
        Ok(SharedHandle {
            conn,
            timeout: call_timeout,
        })
    }
}

/// Cheap per-call handle over the shared connection.
pub(crate) struct SharedHandle {
    conn: Arc<SharedConn>,
    timeout: Duration,
}

impl SharedHandle {
    pub(crate) async fn call(&mut self, body: Request) -> Result<Response, ClientError> {
        self.conn.call(body, self.timeout).await
    }
}
