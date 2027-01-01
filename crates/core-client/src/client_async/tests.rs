use super::*;
use crate::error::IPC_TIMEOUT;
use rabby_protocol::Request;

fn unique_socket(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{prefix}-{}-{nanos}", std::process::id())
}

#[tokio::test]
async fn session_open_directory_uses_protocol_request() {
    use rabby_protocol::{ConnectionType, Message, SessionInfo, SessionState};

    let socket = unique_socket("rabby-cc-async-open-dir");
    let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
    let server = tokio::spawn(async move {
        let mut conn = listener.accept().await.unwrap();
        let Message::Request { id, body } = conn.read_message().await.unwrap() else {
            panic!("expected request");
        };
        assert!(matches!(
            body,
            Request::SessionOpenDirectory { directory } if directory == "/tmp/work"
        ));
        conn.write_message(&Message::Response {
            id,
            body: Response::Session(SessionInfo {
                id: "s-async-dir".into(),
                profile_id: "windows-pwsh".into(),
                state: SessionState::Connected,
                connection_type: ConnectionType::Local,
                profile_revision: 2,
                recording: false,
                display_name: "Local Shell".into(),
                alias: None,
            }),
        })
        .await
        .unwrap();
    });
    let client = AsyncClient::new(socket, ClientSource::Mcp);
    let err = client.session_open_directory(" ").await.unwrap_err();
    assert_eq!(err.code, "invalid_argument");
    let result = client.session_open_directory("/tmp/work").await.unwrap();
    assert_eq!(result.session_id, "s-async-dir");
    assert_eq!(result.profile_id, "windows-pwsh");
    server.await.unwrap();
}

#[tokio::test]
async fn hung_core_request_times_out_with_structured_ipc_timeout() {
    let socket = unique_socket("rabby-core-client-timeout");
    let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
    // Accept and hold the connection open without replying.
    let server = tokio::spawn(async move {
        let _conn = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });

    let mut conn = AsyncConnection::connect_with_timeout(&socket, Duration::from_millis(80))
        .await
        .unwrap();
    let started = Instant::now();
    let err = conn.call(Request::SystemMetrics).await.unwrap_err();
    assert_eq!(err.code, IPC_TIMEOUT);
    assert!(started.elapsed() < Duration::from_secs(2), "timeout must be prompt");
    let value = err.to_value();
    assert_eq!(value["code"], IPC_TIMEOUT);
    assert_eq!(value["timeout_ms"], 80);
    assert!(err.message.contains("timed out"));
    server.abort();

    assert!(
        DEFAULT_CALL_TIMEOUT >= Duration::from_secs(10),
        "default timeout must allow slow SSH opens while still bounding hangs"
    );
    let client = AsyncClient::new("unused", ClientSource::Mcp);
    assert_eq!(client.call_timeout(), DEFAULT_CALL_TIMEOUT);
    let custom = client.with_call_timeout(Duration::from_millis(250));
    assert_eq!(custom.call_timeout(), Duration::from_millis(250));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn async_client_reuses_one_connection_and_multiplexes_out_of_order_responses() {
    use rabby_protocol::Message;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let socket = unique_socket("rabby-cc-shared");
    let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
    let accepts = Arc::new(AtomicUsize::new(0));
    let server_accepts = Arc::clone(&accepts);
    let server = tokio::spawn(async move {
        while let Ok(mut conn) = listener.accept().await {
            server_accepts.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut queued: Vec<(u64, Request)> = Vec::new();
                while let Ok(Message::Request { id, body }) = conn.read_message().await {
                    queued.push((id, body));
                    if queued.len() == 2 {
                        // Reply out of order to prove id-based multiplexing.
                        for (id, body) in queued.drain(..).rev() {
                            let response = match body {
                                Request::SystemMetrics => {
                                    Response::Metrics(CoreMetrics::default())
                                }
                                _ => Response::Error {
                                    code: "unexpected".into(),
                                    message: "unexpected request".into(),
                                    details: None,
                                },
                            };
                            if conn
                                .write_message(&Message::Response { id, body: response })
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                }
            });
        }
    });
    let client = AsyncClient::new(socket, ClientSource::Mcp);
    let (a, b) = tokio::join!(client.system_metrics(), client.system_metrics());
    assert!(a.is_ok(), "{a:?}");
    assert!(b.is_ok(), "{b:?}");
    assert_eq!(accepts.load(Ordering::SeqCst), 1, "shared connection must be reused");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn async_client_reconnects_after_transport_close() {
    use rabby_protocol::Message;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let socket = unique_socket("rabby-cc-reconnect");
    let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
    let accepts = Arc::new(AtomicUsize::new(0));
    let server_accepts = Arc::clone(&accepts);
    let server = tokio::spawn(async move {
        while let Ok(mut conn) = listener.accept().await {
            server_accepts.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                if let Ok(Message::Request { id, body }) = conn.read_message().await {
                    let response = match body {
                        Request::SystemMetrics => Response::Metrics(CoreMetrics::default()),
                        _ => Response::Error {
                            code: "unexpected".into(),
                            message: "unexpected request".into(),
                            details: None,
                        },
                    };
                    let _ = conn
                        .write_message(&Message::Response { id, body: response })
                        .await;
                }
                // Drop the connection after one reply to simulate Core restart.
            });
        }
    });
    let client = AsyncClient::new(socket, ClientSource::Mcp);
    assert!(client.system_metrics().await.is_ok());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(client.system_metrics().await.is_ok());
    assert_eq!(accepts.load(Ordering::SeqCst), 2, "client must reconnect once");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_wait_wakes_on_terminal_delta_without_interval_polling() {
    use rabby_protocol::{
        Event, GlyphRun, LineDelta, Message, TerminalDelta, TerminalSnapshot,
    };
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };

    fn wait_snapshot(session_id: &str, text: &str) -> TerminalSnapshot {
        TerminalSnapshot {
            session_id: session_id.into(),
            seq: 2,
            revision: 1,
            cols: 80,
            rows: 24,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun {
                    column: 0,
                    text: text.into(),
                    style: 0,
                }],
            }],
            cursor_row: 0,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        }
    }

    let socket = unique_socket("rabby-cc-wait-event");
    let listener = rabby_ipc::IpcListener::bind(&socket).await.unwrap();
    let ready = Arc::new(AtomicBool::new(false));
    let snapshots = Arc::new(AtomicUsize::new(0));
    let server = {
        let ready = Arc::clone(&ready);
        let snapshots = Arc::clone(&snapshots);
        tokio::spawn(async move {
            while let Ok(mut conn) = listener.accept().await {
                let ready = Arc::clone(&ready);
                let snapshots = Arc::clone(&snapshots);
                tokio::spawn(async move {
                    while let Ok(Message::Request { id, body }) = conn.read_message().await {
                        match body {
                            Request::SessionSnapshot { session_id } => {
                                snapshots.fetch_add(1, Ordering::SeqCst);
                                let text = if ready.load(Ordering::SeqCst) { "READY" } else { "WAIT" };
                                let _ = conn
                                    .write_message(&Message::Response {
                                        id,
                                        body: Response::Snapshot(wait_snapshot(&session_id, text)),
                                    })
                                    .await;
                            }
                            Request::SessionHistory { .. } => {
                                let _ = conn
                                    .write_message(&Message::Response {
                                        id,
                                        body: Response::History(rabby_protocol::TerminalHistory {
                                            session_id: "s-wait".into(),
                                            seq: 1,
                                            revision: 1,
                                            cols: 80,
                                            lines: vec![],
                                            styles: Default::default(),
                                            total_lines: 0,
                                            truncated: false,
                                        }),
                                    })
                                    .await;
                            }
                            Request::SessionSetVisible { .. } => {
                                let _ = conn
                                    .write_message(&Message::Response { id, body: Response::Ok })
                                    .await;
                                // Keep the post-visibility snapshot stale, then wake
                                // the waiter with a terminal delta event.
                                tokio::time::sleep(Duration::from_millis(80)).await;
                                ready.store(true, Ordering::SeqCst);
                                let _ = conn
                                    .write_message(&Message::Event(Event::TerminalDelta(
                                        TerminalDelta {
                                            history_len: 0,
                                            session_id: "s-wait".into(),
                                            seq: 3,
                                            revision: 1,
                                            lines: vec![],
                                            cursor_row: 0,
                                            cursor_column: 0,
                                            modes: Default::default(),
                                            styles: Default::default(),
                                        },
                                    )))
                                    .await;
                            }
                            _ => {
                                let _ = conn
                                    .write_message(&Message::Response {
                                        id,
                                        body: Response::Error {
                                            code: "unexpected".into(),
                                            message: "unexpected request".into(),
                                            details: None,
                                        },
                                    })
                                    .await;
                            }
                        }
                    }
                });
            }
        })
    };
    let client = AsyncClient::new(socket, ClientSource::Mcp);
    let started = Instant::now();
    let matched = tokio::time::timeout(
        Duration::from_secs(2),
        client.session_wait(SessionWaitParams {
            session_id: "s-wait".into(),
            text: "READY".into(),
            timeout_ms: Some(1500),
            interval_ms: Some(10_000),
            context_lines: None,
        }),
    )
    .await
    .expect("session_wait should wake on the delta event")
    .unwrap();
    assert!(matched.matched);
    assert_eq!(matched.text, "READY");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "event wait took {:?}",
        started.elapsed()
    );
    assert!(
        snapshots.load(Ordering::SeqCst) <= 3,
        "too many snapshot polls: {}",
        snapshots.load(Ordering::SeqCst)
    );
    server.abort();
}
