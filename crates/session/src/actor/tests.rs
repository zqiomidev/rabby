use super::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn delta_text(delta: &TerminalDelta) -> String {
    delta
        .lines
        .iter()
        .map(rabby_terminal_model::line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

async fn recv_until(
    rx: &mut broadcast::Receiver<Arc<TerminalDelta>>,
    needle: &str,
) -> Vec<Arc<TerminalDelta>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut seen = Vec::new();
    loop {
        let delta = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out waiting for terminal delta")
            .expect("delta channel closed");
        let matched = delta_text(&delta).contains(needle);
        seen.push(delta);
        if matched {
            return seen;
        }
    }
}

fn snapshot_text(snap: &TerminalSnapshot) -> String {
    snap.lines
        .iter()
        .map(rabby_terminal_model::line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

async fn wait_for_state(
    states: &Arc<Mutex<Vec<SessionState>>>,
    want: SessionState,
    timeout: Duration,
) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if states.lock().unwrap().contains(&want) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for state {want:?}; seen {:?}",
            states.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn pending_factory() -> ReconnectFactory {
    Arc::new(|| {
        Box::pin(std::future::pending::<io::Result<Box<dyn TerminalIo>>>())
            as IoConnectFuture
    })
}

fn policy(max_retries: u32, initial_ms: u64, max_ms: u64) -> ReconnectPolicy {
    ReconnectPolicy {
        enabled: true,
        max_retries,
        initial_backoff_ms: initial_ms,
        max_backoff_ms: max_ms,
    }
}

#[tokio::test]
async fn seq_is_monotonic_and_snapshot_delta_seam_is_atomic() {
    let handle = spawn_actor_with_options(
        "s-1".into(),
        7,
        Box::new(MockIo::delayed(
            vec![
                b"first\r\n".to_vec(),
                b"second\r\n".to_vec(),
                b"third\r\n".to_vec(),
            ],
            30,
        )),
        40,
        10,
        16,
        5,
    );
    let mut rx = handle.subscribe();
    let seen = recv_until(&mut rx, "third").await;
    assert!(!seen.is_empty());
    for (i, d) in seen.iter().enumerate() {
        assert_eq!(d.seq, (i + 1) as u64);
        assert_eq!(d.session_id, "s-1");
        assert_eq!(d.revision, 7);
    }
    // Flush any damage accumulated after the observed delta, then snapshot.
    handle.flush().await.unwrap();
    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap.session_id, "s-1");
    assert_eq!(snap.revision, 7);
    assert!(snap.seq > seen.last().unwrap().seq);
    assert!(delta_text_from_snapshot(&snap).contains("third"));
    // Next delta after snapshot must have seq = snapshot.seq + 1.
    handle.resize(snap.cols, snap.rows, 0, 0).await.unwrap();
    handle.resize(snap.cols + 1, snap.rows, 0, 0).await.unwrap();
    // Ignore deltas emitted before the snapshot; the first delta after it
    // must continue the seq with snap.seq + 1.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let next = loop {
        let delta = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .unwrap()
            .unwrap();
        if delta.seq > snap.seq {
            break delta;
        }
    };
    assert_eq!(next.seq, snap.seq + 1);
}

fn delta_text_from_snapshot(snap: &TerminalSnapshot) -> String {
    snap.lines
        .iter()
        .map(rabby_terminal_model::line_text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn bounded_ring_replay_and_resize() {
    let chunks = (0..5)
        .map(|i| format!("line-{i}\r\n").into_bytes())
        .collect();
    let handle = spawn_actor_with_options(
        "s-2".into(),
        1,
        Box::new(MockIo::delayed(chunks, 30)),
        20,
        5,
        3,
        5,
    );
    let mut rx = handle.subscribe();
    let seen = recv_until(&mut rx, "line-4").await;
    let last_seq = seen.last().unwrap().seq;
    let (replayed, needs_snapshot) = handle.deltas_since(0).await.unwrap();
    assert!(needs_snapshot, "oldest seq is beyond replay window");
    assert_eq!(replayed.len(), 3);
    assert_eq!(replayed[0].seq, last_seq - 2);
    assert_eq!(replayed[2].seq, last_seq);
    handle.resize(80, 24, 800, 480).await.unwrap();
    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap.cols, 80);
    assert_eq!(snap.rows, 24);
    handle.close().await.unwrap();
}

#[tokio::test]
async fn shared_delta_ring_replay_matches_broadcast_sequence() {
    let handle = spawn_actor_with_options(
        "s-shared".into(),
        1,
        Box::new(MockIo::new(vec![b"alpha\r\nbeta\r\ngamma\r\n".to_vec()])),
        10,
        8,
        8,
        5,
    );
    let mut rx = handle.subscribe();
    let seen = recv_until(&mut rx, "gamma").await;
    assert!(!seen.is_empty());
    let (replayed, needs_snapshot) = handle.deltas_since(0).await.unwrap();
    assert!(!needs_snapshot);
    assert_eq!(replayed.len(), seen.len());
    for (i, (from_ring, from_broadcast)) in replayed.iter().zip(seen.iter()).enumerate() {
        assert_eq!(from_ring.seq, (i + 1) as u64);
        assert_eq!(
            serde_json::to_value(&**from_broadcast).unwrap(),
            serde_json::to_value(from_ring).unwrap(),
            "ring and broadcast delta {i} must be equal"
        );
    }
    handle.close().await.unwrap();
}

#[tokio::test]
async fn ansi_colors_wide_chars_and_styles_reach_protocol() {
    let handle = spawn_actor_with_options(
        "s-style".into(),
        2,
        Box::new(MockIo::new(vec![
            b"\x1b[31mred\x1b[38;2;1;2;3mrgb\x1b[0m \xe4\xb8\xad\xe6\x96\x87".to_vec(),
        ])),
        20,
        3,
        8,
        5,
    );
    handle.flush().await.unwrap();
    let snap = handle.snapshot().await.unwrap();
    let line = &snap.lines[0];
    assert_eq!(rabby_terminal_model::line_text(line), "redrgb 中文");
    assert!(line.runs.iter().any(|r| r.style == 2)); // ANSI red fg
    assert!(line.runs.iter().any(|r| rabby_terminal_model::style::is_extended(r.style)));
    assert!(!snap.styles.is_empty());
    assert_eq!(snap.styles.start_id, 1);
    // Wide CJK characters occupy two cells each: "redrgb " = 7 columns + 4 = 11.
    assert_eq!(snap.cursor_column, 11);
    handle.close().await.unwrap();
}

#[tokio::test]
async fn eof_terminates_actor() {
    let handle = spawn_actor_with_options(
        "s-eof".into(),
        1,
        Box::new(MockIo::new(vec![b"bye\r\n".to_vec()]).with_eof()),
        20,
        5,
        8,
        5,
    );
    let mut rx = handle.subscribe();
    let _ = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap();
    // After EOF the actor stops and rejects further commands.
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(handle.input(b"x".to_vec()).await.is_err());
}

#[tokio::test]
async fn reconnect_restores_transport_keeps_history_and_seq_and_rejects_input_while_down() {
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let factory: ReconnectFactory = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                if n == 0 {
                    // First retry attempt fails (transport still down).
                    Err(io::Error::other("flaky connect failure"))
                } else {
                    Ok(Box::new(MockIo::new(vec![b"after\r\n".to_vec()]))
                        as Box<dyn TerminalIo>)
                }
            }) as IoConnectFuture
        })
    };
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let handle = spawn_actor_with_reconnect(
        "s-reconnect".into(),
        4,
        Box::new(MockIo::new(vec![b"before\r\n".to_vec()]).with_eof()),
        30,
        6,
        ReconnectSetup {
            policy: policy(3, 60, 120),
            factory,
            clear_on_connect: false,
        },
        Some(callback),
    );
    let mut rx = handle.subscribe();
    let first = recv_until(&mut rx, "before").await;
    let first_seq = first.last().unwrap().seq;

    // Input is explicitly rejected while the transport is down.
    wait_for_state(&states, SessionState::Reconnecting, Duration::from_secs(2)).await;
    let err = handle.input(b"typed-while-down".to_vec()).await.unwrap_err();
    assert!(matches!(err, SessionError::NotConnected(ref id) if id == "s-reconnect"), "unexpected error: {err:?}");

    // Snapshot still serves the preserved history during reconnect.
    let snap_down = handle.snapshot().await.unwrap();
    assert!(snap_down.seq > first_seq);
    assert!(snapshot_text(&snap_down).contains("before"));

    // Reconnect succeeds on the second attempt.
    wait_for_state(&states, SessionState::Connected, Duration::from_secs(3)).await;
    assert_eq!(
        *states.lock().unwrap(),
        vec![
            SessionState::Disconnected,
            SessionState::Reconnecting,
            SessionState::Connected
        ]
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);

    // Client input works again on the new transport and output arrives.
    handle.input(b"cmd\r".to_vec()).await.unwrap();
    handle.flush().await.unwrap();
    let snap_seq_at_down = snap_down.seq;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut seqs: Vec<u64> = Vec::new();
    let mut saw_after = false;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "reconnected output never arrived");
        match tokio::time::timeout(remaining, rx.recv()).await {
            Ok(Ok(delta)) => {
                if delta_text(&delta).contains("after") {
                    saw_after = true;
                }
                if delta.seq > snap_seq_at_down {
                    seqs.push(delta.seq);
                }
                if saw_after {
                    break;
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                panic!("delta stream lagged by {n}")
            }
            Ok(Err(broadcast::error::RecvError::Closed)) => break,
            Err(_) => break,
        }
    }
    assert!(saw_after, "reconnected output never arrived: {seqs:?}");
    // Terminal resync emits a full-grid delta right after the snapshot that
    // was taken while disconnected; subsequent deltas continue seq + 1.
    assert_eq!(seqs[0], snap_seq_at_down + 1, "seq must resume at snapshot.seq + 1: {seqs:?}");
    for pair in seqs.windows(2) {
        assert_eq!(pair[1], pair[0] + 1, "seq must not skip or reuse: {seqs:?}");
    }
    let snap = handle.snapshot().await.unwrap();
    let text = snapshot_text(&snap);
    assert!(text.contains("before"), "scrollback history lost: {text}");
    assert!(text.contains("after"), "new output missing: {text}");
    handle.close().await.unwrap();
}

#[tokio::test]
async fn reconnect_exhausts_retries_then_failed_and_keeps_snapshot() {
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let factory: ReconnectFactory = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                Err(io::Error::other("always down")) as io::Result<Box<dyn TerminalIo>>
            }) as IoConnectFuture
        })
    };
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let handle = spawn_actor_with_reconnect(
        "s-fail".into(),
        1,
        Box::new(MockIo::new(vec![b"history-line\r\n".to_vec()]).with_eof()),
        30,
        6,
        ReconnectSetup {
            policy: policy(2, 10, 20),
            factory,
            clear_on_connect: false,
        },
        Some(callback),
    );
    wait_for_state(&states, SessionState::Failed, Duration::from_secs(3)).await;
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(
        *states.lock().unwrap(),
        vec![
            SessionState::Disconnected,
            SessionState::Reconnecting,
            SessionState::Failed
        ]
    );
    // Failed sessions reject input but remain inspectable/closeable.
    let err = handle.input(b"x".to_vec()).await.unwrap_err();
    assert!(matches!(err, SessionError::NotConnected(_)));
    let snap = handle.snapshot().await.unwrap();
    assert!(snapshot_text(&snap).contains("history-line"));
    handle.close().await.unwrap();
}

#[tokio::test]
async fn reconnect_read_error_also_triggers_backoff() {
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let factory: ReconnectFactory = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                Ok(Box::new(MockIo::new(vec![b"recovered\r\n".to_vec()]))
                    as Box<dyn TerminalIo>)
            }) as IoConnectFuture
        })
    };
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let handle = spawn_actor_with_reconnect(
        "s-err".into(),
        1,
        Box::new(MockIo::new(vec![b"partial\r\n".to_vec()]).with_read_error()),
        30,
        6,
        ReconnectSetup {
            policy: policy(2, 10, 20),
            factory,
            clear_on_connect: false,
        },
        Some(callback),
    );
    wait_for_state(&states, SessionState::Connected, Duration::from_secs(3)).await;
    assert!(states.lock().unwrap().contains(&SessionState::Reconnecting));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let snap = handle.snapshot().await.unwrap();
        if snapshot_text(&snap).contains("recovered") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    handle.close().await.unwrap();
}

#[tokio::test]
async fn close_cancels_connect_attempt_and_long_backoff() {
    // Case 1: close cancels a hanging connect attempt.
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let handle = spawn_actor_with_reconnect(
        "s-cancel-connect".into(),
        1,
        Box::new(MockIo::new(vec![]).with_eof()),
        20,
        5,
        ReconnectSetup {
            policy: policy(5, 5, 20),
            factory: pending_factory(),
            clear_on_connect: false,
        },
        Some(callback),
    );
    wait_for_state(&states, SessionState::Reconnecting, Duration::from_secs(2)).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    tokio::time::timeout(Duration::from_secs(1), handle.close())
        .await
        .expect("close must cancel in-flight connect")
        .unwrap();
    assert_eq!(states.lock().unwrap().last().copied(), Some(SessionState::Closed));

    // Case 2: close cancels a long backoff without ever connecting.
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls2 = Arc::clone(&calls);
    let factory: ReconnectFactory = Arc::new(move || {
        calls2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(std::future::pending::<io::Result<Box<dyn TerminalIo>>>())
            as IoConnectFuture
    });
    let states2: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let cb2 = Arc::clone(&states2);
    let callback2: StateCallback = Arc::new(move |s| cb2.lock().unwrap().push(s));
    let handle2 = spawn_actor_with_reconnect(
        "s-cancel-backoff".into(),
        1,
        Box::new(MockIo::new(vec![]).with_eof()),
        20,
        5,
        ReconnectSetup {
            policy: policy(3, 60_000, 60_000),
            factory,
            clear_on_connect: false,
        },
        Some(callback2),
    );
    wait_for_state(&states2, SessionState::Reconnecting, Duration::from_secs(2)).await;
    tokio::time::timeout(Duration::from_secs(1), handle2.close())
        .await
        .expect("close must cancel backoff timer")
        .unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(states2.lock().unwrap().last().copied(), Some(SessionState::Closed));
}

#[tokio::test]
async fn slow_subscriber_lags_while_actor_stays_bounded_and_snapshot_recovers() {
    // Small ring/broadcast capacities to exercise lag + replay overflow fast.
    let chunks: Vec<Vec<u8>> = (0..12)
        .map(|i| format!("lag-line-{i}\r\n").into_bytes())
        .collect();
    let handle = TerminalActor::spawn(
        "s-lag".into(),
        1,
        Box::new(MockIo::delayed(chunks, 15)),
        40,
        8,
        3,  // ring capacity
        5,  // coalesce ms
        64,
        4,  // broadcast capacity (slow subscriber will lag)
        None,
        None,
        None,
        SessionMiddleware::default(),
    );
    let mut fast = handle.subscribe();
    let mut slow = handle.subscribe();
    // Drain the fast receiver until the last line arrives; the slow
    // receiver is never polled.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let delta = tokio::time::timeout_at(deadline, fast.recv())
            .await
            .expect("timed out waiting for fast delta")
            .expect("fast channel closed");
        if delta_text(&delta).contains("lag-line-11") {
            break;
        }
    }
    // The slow subscriber must observe Lagged (bounded broadcast), not block
    // the actor.
    let mut lagged = false;
    loop {
        match slow.try_recv() {
            Err(broadcast::error::TryRecvError::Lagged(n)) => {
                lagged = true;
                assert!(n > 0);
                break;
            }
            Err(broadcast::error::TryRecvError::Empty) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(broadcast::error::TryRecvError::Closed) => break,
            Ok(_) => continue,
        }
    }
    assert!(lagged, "slow subscriber should have lagged");
    // Ring overflow: caller behind the window must be told to snapshot.
    let (replayed, needs_snapshot) = handle.deltas_since(0).await.unwrap();
    assert!(needs_snapshot);
    assert!(replayed.len() <= 3, "ring must stay bounded: {}", replayed.len());
    // Actor remains responsive and snapshot contains the full tail.
    let snap = handle.snapshot().await.unwrap();
    assert!(snapshot_text(&snap).contains("lag-line-11"));
    handle.close().await.unwrap();
}

#[tokio::test]
async fn snapshot_slices_share_seq_reassemble_and_invalidate_on_output() {
    let handle = spawn_actor_with_options(
        "s-slice".into(),
        1,
        Box::new(MockIo::new(vec![b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n".to_vec()])),
        20,
        5,
        8,
        5,
    );
    handle.flush().await.unwrap();
    let mut assembled: Vec<rabby_protocol::LineDelta> = Vec::new();
    let mut first_seq = None;
    let mut start = 0u16;
    loop {
        let slice = handle.snapshot_slice(start, 2).await.unwrap();
        assert_eq!(slice.total_rows, 5);
        assert_eq!(slice.start_row, start);
        assert!(slice.lines.len() <= 2);
        assert_eq!(slice.cols, 20);
        if let Some(seq) = first_seq {
            assert_eq!(slice.seq, seq, "all pages of one snapshot share seq");
        } else {
            first_seq = Some(slice.seq);
            assert!(slice.styles.is_empty(), "empty style table stays empty");
        }
        assembled.extend(slice.lines.iter().cloned());
        if slice.done {
            assert_eq!(start + 2 >= 5, true);
            break;
        }
        start = slice.start_row + slice.lines.len() as u16;
    }
    let rows: Vec<u16> = assembled.iter().map(|l| l.row).collect();
    assert_eq!(rows, vec![0, 1, 2, 3, 4]);
    let text: String = assembled
        .iter()
        .map(rabby_terminal_model::line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("two") && text.contains("five"), "{text}");

    // New output invalidates the cache so the next slice starts a new seq.
    handle.input(b"x".to_vec()).await.unwrap();
    handle.flush().await.unwrap();
    // Trigger a mutation via resize (MockIo writes are no-ops for output).
    handle.resize(20, 5, 0, 0).await.unwrap();
    let other = handle.snapshot_slice(0, 2).await.unwrap();
    assert!(other.seq > first_seq.unwrap());
    handle.close().await.unwrap();
}

#[tokio::test]
async fn idle_actor_does_not_emit_cursor_only_deltas() {
    let handle = spawn_actor_with_options(
        "s-idle".into(),
        1,
        Box::new(MockIo::new(vec![])),
        40,
        5,
        8,
        5,
    );
    let mut rx = handle.subscribe();
    // Several coalescing ticks pass without any terminal mutation: no delta.
    assert!(
        tokio::time::timeout(Duration::from_millis(120), rx.recv())
            .await
            .is_err(),
        "idle actor must not emit cursor-only deltas"
    );
    // Snapshots still work and carry a fresh seq.
    let snap = handle.snapshot().await.unwrap();
    assert_eq!(snap.session_id, "s-idle");
    assert!(snap.seq >= 1);
    handle.close().await.unwrap();
}

#[tokio::test]
async fn manual_reconnect_coalesces_fails_retryably_and_keeps_history() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let calls = Arc::new(AtomicUsize::new(0));
    let factory: ReconnectFactory = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                if attempt == 0 {
                    return Err(io::Error::other("simulated connect failure"));
                }
                // Keep the second attempt in flight briefly so repeated
                // reconnect clicks arrive while it is connecting.
                tokio::time::sleep(Duration::from_millis(120)).await;
                Ok(Box::new(MockIo::new(vec![b"back-online\r\n".to_vec()]))
                    as Box<dyn TerminalIo>)
            }) as IoConnectFuture
        })
    };
    let handle = spawn_actor_with_hooks(
        "s-manual".into(),
        1,
        Box::new(MockIo::new(vec![b"start-banner\r\n".to_vec()]).with_eof()),
        40,
        8,
        Some(ReconnectSetup {
            policy: ReconnectPolicy::disabled(),
            factory,
            clear_on_connect: false,
        }),
        Some(callback),
    );
    // Initial transport EOF -> Disconnected (policy disabled, retryable).
    wait_for_state(&states, SessionState::Disconnected, Duration::from_secs(2)).await;
    let snap = handle.snapshot().await.unwrap();
    assert!(snapshot_text(&snap).contains("start-banner"));
    assert!(handle.input(b"x".to_vec()).await.is_err());

    // First manual reconnect fails -> Failed, session/history survive.
    handle.reconnect().await.unwrap();
    wait_for_state(&states, SessionState::Failed, Duration::from_secs(2)).await;
    assert!(matches!(
        handle.input(b"x".to_vec()).await,
        Err(SessionError::NotConnected(_))
    ));
    let snap = handle.snapshot().await.unwrap();
    assert!(snapshot_text(&snap).contains("start-banner"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Retry from Failed succeeds; duplicate clicks while connecting are
    // coalesced into the single in-flight attempt.
    handle.reconnect().await.unwrap();
    handle.reconnect().await.unwrap();
    wait_for_state(&states, SessionState::Connected, Duration::from_secs(3)).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let snap = handle.snapshot().await.unwrap();
        if snapshot_text(&snap).contains("back-online") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "reconnected output missing");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let snap = handle.snapshot().await.unwrap();
    let text = snapshot_text(&snap);
    assert!(text.contains("start-banner"), "history lost: {text}");
    assert!(text.contains("back-online"), "new output missing: {text}");
    assert_eq!(calls.load(Ordering::SeqCst), 2, "duplicate clicks must not spawn extra attempts");
    assert!(handle.input(b"ok\r".to_vec()).await.is_ok());
    handle.close().await.unwrap();
}

#[tokio::test]
async fn manual_reconnect_while_connected_closes_old_transport_then_rebuilds() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let close_count = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let factory_close_snapshot = Arc::new(Mutex::new(Vec::<usize>::new()));
    let factory: ReconnectFactory = {
        let calls = Arc::clone(&calls);
        let close_count = Arc::clone(&close_count);
        let snapshot = Arc::clone(&factory_close_snapshot);
        Arc::new(move || {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            snapshot.lock().unwrap().push(close_count.load(Ordering::SeqCst));
            Box::pin(async move {
                if attempt == 0 {
                    // Keep the manual attempt in flight so the duplicate click
                    // arrives while reconnecting and is coalesced.
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
                Ok(Box::new(MockIo::new(vec![b"fresh-after-reconnect\r\n".to_vec()]))
                    as Box<dyn TerminalIo>)
            }) as IoConnectFuture
        })
    };
    let handle = spawn_actor_with_hooks(
        "s-active-reconnect".into(),
        1,
        Box::new(
            MockIo::new(vec![b"before-reconnect\r\n".to_vec()])
                .with_close_count(Arc::clone(&close_count)),
        ),
        40,
        8,
        Some(ReconnectSetup {
            policy: ReconnectPolicy::disabled(),
            factory,
            clear_on_connect: false,
        }),
        Some(callback),
    );
    let mut rx = handle.subscribe();
    recv_until(&mut rx, "before-reconnect").await;
    assert_eq!(close_count.load(Ordering::SeqCst), 0);

    // Connected + explicit reconnect follows Tabby semantics: disconnect the
    // old transport first, then rebuild through the factory (not a no-op).
    handle.reconnect().await.unwrap();
    handle.reconnect().await.unwrap();
    wait_for_state(&states, SessionState::Connected, Duration::from_secs(3)).await;
    wait_for_snapshot_text(&handle, "fresh-after-reconnect").await;

    assert_eq!(calls.load(Ordering::SeqCst), 1, "duplicate triggers must coalesce");
    assert_eq!(
        close_count.load(Ordering::SeqCst),
        1,
        "old transport must be closed exactly once"
    );
    assert_eq!(
        *factory_close_snapshot.lock().unwrap(),
        vec![1],
        "factory must run only after the old transport was closed"
    );
    assert_eq!(
        *states.lock().unwrap(),
        vec![
            SessionState::Disconnected,
            SessionState::Reconnecting,
            SessionState::Connected
        ]
    );
    let snap = handle.snapshot().await.unwrap();
    let text = snapshot_text(&snap);
    assert!(text.contains("before-reconnect"), "history lost: {text}");
    assert!(text.contains("fresh-after-reconnect"), "new output missing: {text}");
    // Fresh transport accepts input after the rebuild.
    handle.input(b"ok\r".to_vec()).await.unwrap();
    handle.close().await.unwrap();
}

#[tokio::test]
async fn initial_failed_transport_retries_through_reconnect_and_clears_on_connect() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let calls = Arc::new(AtomicUsize::new(0));
    let factory: ReconnectFactory = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                Ok(Box::new(MockIo::new(vec![b"fresh-login\r\n".to_vec()]))
                    as Box<dyn TerminalIo>)
            }) as IoConnectFuture
        })
    };
    let handle = spawn_actor_with_hooks(
        "s-initial-failed".into(),
        1,
        Box::new(crate::FailedTransport),
        40,
        8,
        Some(ReconnectSetup {
            policy: ReconnectPolicy::disabled(),
            factory,
            clear_on_connect: true,
        }),
        Some(callback),
    );
    // Initial Failed session rejects input until the user triggers reconnect.
    assert!(matches!(
        handle.input(b"x".to_vec()).await,
        Err(SessionError::NotConnected(_))
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0, "initial failure must not auto-connect");
    handle.reconnect().await.unwrap();
    wait_for_state(&states, SessionState::Connected, Duration::from_secs(2)).await;
    wait_for_snapshot_text(&handle, "fresh-login").await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *states.lock().unwrap(),
        vec![SessionState::Reconnecting, SessionState::Connected]
    );
    assert!(handle.input(b"ok\r".to_vec()).await.is_ok());
    handle.close().await.unwrap();

    // clear_on_connect=true (SSH default) clears old viewport/scrollback after
    // the new transport opens; false (Serial/Telnet default) keeps old output.
    for (clear, expect_old) in [(true, false), (false, true)] {
        let calls = Arc::new(AtomicUsize::new(0));
        let factory: ReconnectFactory = {
            let calls = Arc::clone(&calls);
            Arc::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    Ok(Box::new(MockIo::new(vec![b"new-prompt\r\n".to_vec()]))
                        as Box<dyn TerminalIo>)
                }) as IoConnectFuture
            })
        };
        let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
        let cb_states = Arc::clone(&states);
        let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
        let handle = spawn_actor_with_hooks(
            format!("s-clear-on-connect-{clear}"),
            1,
            Box::new(MockIo::new(vec![b"old-banner\r\n".to_vec()]).with_eof()),
            40,
            8,
            Some(ReconnectSetup {
                policy: ReconnectPolicy::disabled(),
                factory,
                clear_on_connect: clear,
            }),
            Some(callback),
        );
        wait_for_state(&states, SessionState::Disconnected, Duration::from_secs(2)).await;
        wait_for_snapshot_text(&handle, "old-banner").await;
        handle.reconnect().await.unwrap();
        wait_for_state(&states, SessionState::Connected, Duration::from_secs(2)).await;
        wait_for_snapshot_text(&handle, "new-prompt").await;
        let snap = handle.snapshot().await.unwrap();
        let text = snapshot_text(&snap);
        assert_eq!(
            text.contains("old-banner"),
            expect_old,
            "clear={clear} unexpected text: {text}"
        );
        handle.close().await.unwrap();
    }
}

async fn wait_for_snapshot_text(handle: &ActorHandle, needle: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let snap = handle.snapshot().await.unwrap();
        if snapshot_text(&snap).contains(needle) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for snapshot text '{needle}'"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn stats_count_io_control_and_oob_replies() {
    let handle = spawn_actor(
        "s-stats".into(),
        1,
        Box::new(MockIo::new(vec![b"hello\x1b[6n".to_vec()])),
        80,
        24,
    );
    handle.resize(100, 30, 800, 600).await.unwrap();
    handle.input(b"ls\r".to_vec()).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let stats = handle.stats().await.unwrap();
        if stats.output_bytes >= 9 && stats.oob_events >= 1 && stats.control_events >= 2 {
            assert!(stats.input_bytes >= 3);
            assert!(stats.oob_bytes > 0);
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "stats not updated: {stats:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    handle.close().await.unwrap();
}

#[tokio::test]
async fn local_transport_exit_reports_closed_without_reconnect() {
    let states: Arc<Mutex<Vec<SessionState>>> = Arc::new(Mutex::new(Vec::new()));
    let cb_states = Arc::clone(&states);
    let callback: StateCallback = Arc::new(move |s| cb_states.lock().unwrap().push(s));
    let handle = TerminalActor::spawn(
        "s-local-eof".into(),
        1,
        Box::new(MockIo::new(vec![b"bye\r\n".to_vec()]).with_eof()),
        20,
        5,
        8,
        5,
        64,
        64,
        None,
        Some(callback),
        None,
        SessionMiddleware::default(),
    );
    wait_for_state(&states, SessionState::Closed, Duration::from_secs(2)).await;
    assert_eq!(*states.lock().unwrap(), vec![SessionState::Closed]);
    assert!(handle.input(b"x".to_vec()).await.is_err());
}

#[test]
fn normalize_scrollback_strips_controls_and_normalizes_line_endings() {
    // CRLF, bare CR and bare LF all become one CRLF line break.
    assert_eq!(normalize_scrollback_bytes("a\nb\rc\r\nd"), b"a\r\nb\r\nc\r\nd\r\n");
    // A trailing newline is not doubled.
    assert_eq!(normalize_scrollback_bytes("a\r\n"), b"a\r\n");
    assert_eq!(normalize_scrollback_bytes("a\n"), b"a\r\n");
    // ESC/C0/C1 control characters cannot re-inject terminal sequences.
    let injected = "safe\x1b[2J\x1b]52;c;c2VjcmV0\x07\u{9b}31mstill-safe\n";
    let normalized = normalize_scrollback_bytes(injected);
    assert!(!normalized.contains(&0x1b), "ESC must be stripped: {normalized:?}");
    assert!(!normalized.contains(&0x07), "BEL must be stripped: {normalized:?}");
    assert!(
        !normalized.iter().any(|b| *b == 0x9b || (*b < 0x20 && *b != b'\r' && *b != b'\n')),
        "control bytes must be stripped: {normalized:?}"
    );
    assert_eq!(
        normalized,
        concat!("safe[2J]52;c;c2VjcmV0", "31mstill-safe\r\n").as_bytes()
    );
    // UTF-8 payload survives intact.
    assert_eq!(normalize_scrollback_bytes("中文\n"), "中文\r\n".as_bytes());
}

#[test]
fn normalize_scrollback_caps_from_newest_end() {
    let mut huge = String::new();
    huge.push_str(&"old\n".repeat(MAX_RESTORED_SCROLLBACK_BYTES / 4 + 16));
    huge.push_str("NEWEST-MARKER\n");
    let normalized = normalize_scrollback_bytes(&huge);
    assert!(normalized.len() <= MAX_RESTORED_SCROLLBACK_BYTES);
    assert!(normalized.ends_with(b"NEWEST-MARKER\r\n"));
    // Must stay valid UTF-8 after the tail cut.
    assert!(std::str::from_utf8(&normalized).is_ok());
}

#[tokio::test]
async fn middleware_local_echo_echoes_and_translates_input() {
    use crate::middleware::SessionMiddlewareConfig;
    use rabby_profile::model::{NewlineMode, StreamInputMode};
    let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let io = MockIo::new(vec![]).with_written_log(Arc::clone(&written));
    let mw = SessionMiddleware::new(SessionMiddlewareConfig {
        input_mode: StreamInputMode::LocalEcho,
        input_newlines: NewlineMode::Crlf,
        ..Default::default()
    });
    let handle = spawn_actor_with_middleware("s-mw-echo".into(), 1, Box::new(io), 40, 6, mw);
    handle.input(b"hi\r".to_vec()).await.unwrap();
    let snap = handle.snapshot().await.unwrap();
    assert!(snapshot_text(&snap).contains("hi"), "echo missing");
    assert_eq!(written.lock().unwrap().as_slice(), &[b"hi\r\n".to_vec()]);
    handle.close().await.unwrap();
}

#[tokio::test]
async fn middleware_readline_buffers_until_enter_and_writes_line() {
    use crate::middleware::SessionMiddlewareConfig;
    use rabby_profile::model::StreamInputMode;
    let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let io = MockIo::new(vec![]).with_written_log(Arc::clone(&written));
    let mw = SessionMiddleware::new(SessionMiddlewareConfig {
        input_mode: StreamInputMode::Readline,
        ..Default::default()
    });
    let handle = spawn_actor_with_middleware("s-mw-rl".into(), 1, Box::new(io), 40, 6, mw);
    handle.input(b"ab".to_vec()).await.unwrap();
    assert!(written.lock().unwrap().is_empty(), "must buffer until Enter");
    let snap = handle.snapshot().await.unwrap();
    assert!(snapshot_text(&snap).contains("ab"));
    handle.input(b"\x7fc\r".to_vec()).await.unwrap();
    assert_eq!(written.lock().unwrap().as_slice(), &[b"ac\n".to_vec()]);
    handle.close().await.unwrap();
}

fn trigger_spec(id: &str, pattern: &str, send: &str) -> crate::triggers::TriggerRuleSpec {
    crate::triggers::TriggerRuleSpec {
        id: id.into(),
        name: id.into(),
        pattern: pattern.into(),
        is_regex: false,
        line_start: false,
        case_sensitive: false,
        whole_line: false,
        once_per_session: false,
        delay_ms: 0,
        send: send.into(),
    }
}

async fn wait_written(
    written: &Arc<Mutex<Vec<Vec<u8>>>>,
    pred: impl Fn(&[Vec<u8>]) -> bool,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        if pred(&written.lock().unwrap()) {
            return;
        }
        assert!(tokio::time::Instant::now() < deadline, "trigger did not write");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn trigger_fires_action_on_matching_output() {
    let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    // Delay the chunk slightly so the initial `update_triggers` command is
    // installed before the actor's first read (multi-thread scheduling).
    let io = MockIo::delayed(vec![b"kernel panic: fatal\r\n".to_vec()], 30)
        .with_written_log(Arc::clone(&written));
    let handle = spawn_actor("s-trigger".into(), 1, Box::new(io), 40, 6);
    handle
        .update_triggers(vec![trigger_spec("panic", "panic:", "dmesg\\r")])
        .await
        .unwrap();
    wait_written(&written, |writes| !writes.is_empty()).await;
    assert_eq!(written.lock().unwrap().as_slice(), &[b"dmesg\r".to_vec()]);
    handle.close().await.unwrap();
}

#[tokio::test]
async fn trigger_delayed_send_is_cancelled_when_rules_are_disabled() {
    let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let io = MockIo::delayed(vec![b"go\r\n".to_vec()], 30)
        .with_written_log(Arc::clone(&written));
    let handle = spawn_actor("s-trigger-cancel".into(), 1, Box::new(io), 40, 6);
    let mut immediate = trigger_spec("ack", "go", "ack\\r");
    immediate.line_start = true;
    let mut delayed = trigger_spec("late", "go", "late\\r");
    delayed.line_start = true;
    delayed.delay_ms = 150;
    handle.update_triggers(vec![immediate, delayed]).await.unwrap();
    wait_written(&written, |writes| {
        writes.iter().any(|bytes| bytes == b"ack\r")
    })
    .await;
    // Disabling/removing rules cancels the pending delayed send immediately.
    handle.update_triggers(Vec::new()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(
        !written
            .lock()
            .unwrap()
            .iter()
            .any(|bytes| bytes == b"late\r"),
        "delayed send must be cancelled: {:?}",
        written.lock().unwrap()
    );
    handle.close().await.unwrap();
}

#[tokio::test]
async fn trigger_send_delay_splits_text_writes() {
    let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let io = MockIo::delayed(vec![b"go\r\n".to_vec()], 30)
        .with_written_log(Arc::clone(&written));
    let handle = spawn_actor("s-trigger-delay".into(), 1, Box::new(io), 40, 6);
    let mut rule = trigger_spec("steps", "go", "a\\s40b");
    rule.line_start = true;
    handle.update_triggers(vec![rule]).await.unwrap();
    wait_written(&written, |writes| writes.len() >= 2).await;
    let writes = written.lock().unwrap().clone();
    assert_eq!(writes, vec![b"a".to_vec(), b"b".to_vec()]);
    handle.close().await.unwrap();
}

#[tokio::test]
async fn middleware_hex_output_shows_dump_in_terminal() {
    use crate::middleware::SessionMiddlewareConfig;
    use rabby_profile::model::StreamOutputMode;
    let mw = SessionMiddleware::new(SessionMiddlewareConfig {
        output_mode: StreamOutputMode::Hex,
        ..Default::default()
    });
    let handle = spawn_actor_with_middleware(
        "s-mw-hex".into(),
        1,
        Box::new(MockIo::new(vec![b"hi\r\n".to_vec()])),
        60,
        8,
        mw,
    );
    handle.flush().await.unwrap();
    let snap = handle.snapshot().await.unwrap();
    let text = snapshot_text(&snap);
    assert!(text.contains("00000000"), "{text}");
    assert!(text.contains("68 69 0d 0a"), "{text}");
    handle.close().await.unwrap();
}

#[tokio::test]
async fn middleware_login_scripts_run_at_start_and_on_output() {
    use crate::middleware::SessionMiddlewareConfig;
    use rabby_profile::model::LoginScriptConfig;
    let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let io = MockIo::new(vec![b"welcome login:".to_vec()]).with_written_log(Arc::clone(&written));
    let mw = SessionMiddleware::new(SessionMiddlewareConfig {
        scripts: vec![
            LoginScriptConfig {
                expect: String::new(),
                send: "init".into(),
                is_regex: false,
                optional: false,
            },
            LoginScriptConfig {
                expect: "login:".into(),
                send: "user".into(),
                is_regex: false,
                optional: false,
            },
        ],
        ..Default::default()
    });
    let handle = spawn_actor_with_middleware("s-mw-login".into(), 1, Box::new(io), 40, 6, mw);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let got = written.lock().unwrap().clone();
        if got.len() >= 2 {
            assert_eq!(got[0], b"init\n");
            assert_eq!(got[1], b"user\n");
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "login scripts did not write: {got:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let snap = handle.snapshot().await.unwrap();
    assert!(snapshot_text(&snap).contains("welcome login:"));
    handle.close().await.unwrap();
}
