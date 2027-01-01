//! Headless unit tests for the GUI IPC client.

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
    rx: &mut Receiver<ClientEvent>,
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
                        history_len: 0,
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
fn buffered_cursor_decodes_coalesced_partial_and_large_frames() {
    let small = rabby_ipc::encode_message(&Message::Request {
        id: 7,
        body: Request::SystemStatus,
    })
    .unwrap();
    // 256 KiB delta payload stays within MAX_FRAME_BYTES (8 MiB).
    let large = rabby_ipc::encode_message(&Message::Event(CoreEvent::TerminalDelta(
        TerminalDelta {
            history_len: 0,
            session_id: "s-large".into(),
            seq: 999,
            revision: 1,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun {
                    column: 0,
                    text: "x".repeat(256 * 1024),
                    style: 0,
                }],
            }],
            cursor_row: 0,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        },
    )))
    .unwrap();

    let mut buf = Vec::new();
    buf.extend_from_slice(&small);
    buf.extend_from_slice(&large[..large.len() - 3]);
    let mut cursor = 0;
    assert!(matches!(
        decode_buffered_frame_at(&buf, &mut cursor).unwrap().unwrap(),
        Message::Request { id: 7, body: Request::SystemStatus }
    ));
    assert!(decode_buffered_frame_at(&buf, &mut cursor).is_none(), "partial large frame");
    consume_buffered_prefix(&mut buf, cursor);
    assert_eq!(buf.len(), large.len() - 3, "only the consumed small frame is removed");

    buf.extend_from_slice(&large[large.len() - 3..]);
    buf.extend_from_slice(&small);
    let mut cursor = 0;
    assert!(matches!(
        decode_buffered_frame_at(&buf, &mut cursor).unwrap().unwrap(),
        Message::Event(CoreEvent::TerminalDelta(d)) if d.session_id == "s-large" && d.seq == 999
    ));
    assert!(matches!(
        decode_buffered_frame_at(&buf, &mut cursor).unwrap().unwrap(),
        Message::Request { id: 7, body: Request::SystemStatus }
    ));
    assert!(decode_buffered_frame_at(&buf, &mut cursor).is_none());
    consume_buffered_prefix(&mut buf, cursor);
    assert!(buf.is_empty());
}

#[test]
fn bounded_event_emitter_coalesces_dropped_deltas_into_resync() {
    let (tx, mut rx) = mpsc::channel(2);
    let mut emitter = EventEmitter::new(tx);
    // Fill both slots with non-delta control events.
    emitter.emit(ClientEvent::Connection(ConnectionStatus::Connecting));
    emitter.emit(ClientEvent::Connection(ConnectionStatus::Connecting));
    // Two deltas overflow: both are dropped and coalesced into one resync.
    for seq in 1..=2 {
        emitter.emit(ClientEvent::Event(CoreEvent::TerminalDelta(TerminalDelta {
            history_len: 0,
            session_id: "s1".into(),
            seq,
            revision: 1,
            lines: vec![],
            cursor_row: 0,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        })));
    }
    assert!(emitter.resync_pending.contains("s1"));
    assert!(matches!(
        rx.try_recv().unwrap(),
        ClientEvent::Connection(ConnectionStatus::Connecting)
    ));
    assert!(matches!(
        rx.try_recv().unwrap(),
        ClientEvent::Connection(ConnectionStatus::Connecting)
    ));
    // Once the UI drains, the coalesced resync is emitted exactly once
    // alongside the next event.
    emitter.emit(ClientEvent::Connection(ConnectionStatus::Connecting));
    assert!(emitter.resync_pending.is_empty());
    assert!(matches!(
        rx.try_recv().unwrap(),
        ClientEvent::Connection(ConnectionStatus::Connecting)
    ));
    assert!(matches!(
        rx.try_recv().unwrap(),
        ClientEvent::Event(CoreEvent::TerminalResync { session_id, .. }) if session_id == "s1"
    ));
    assert!(rx.try_recv().is_err());
}

#[test]
fn pending_resync_flushes_when_queue_drains_without_new_event() {
    let (tx, mut rx) = mpsc::channel(1);
    let mut emitter = EventEmitter::new(tx);
    emitter.emit(ClientEvent::Connection(ConnectionStatus::Connecting));
    emitter.emit(ClientEvent::Event(CoreEvent::TerminalDelta(TerminalDelta {
        history_len: 0,
        session_id: "s1".into(),
        seq: 1,
        revision: 1,
        lines: vec![],
        cursor_row: 0,
        cursor_column: 0,
        modes: Default::default(),
        styles: Default::default(),
    })));
    assert!(emitter.resync_pending.contains("s1"));
    assert!(matches!(
        rx.try_recv().unwrap(),
        ClientEvent::Connection(ConnectionStatus::Connecting)
    ));
    // The UI drained the queue; the worker retries the pending resync even
    // without another event from Core.
    emitter.flush_pending_resync();
    assert!(emitter.resync_pending.is_empty());
    assert!(matches!(
        rx.try_recv().unwrap(),
        ClientEvent::Event(CoreEvent::TerminalResync { session_id, .. }) if session_id == "s1"
    ));
    assert!(rx.try_recv().is_err());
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
