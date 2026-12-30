use super::*;


#[tokio::test]
async fn session_history_and_scrollback_restore_roundtrip() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn spawn_banner_server(lines: usize, banner: &'static str, wait_for_input: bool) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                if wait_for_input {
                    // Ignore initial telnet negotiation bytes and wait for
                    // the test's explicit trigger payload.
                    let mut seen = Vec::new();
                    let mut buf = [0u8; 64];
                    while !seen.windows(7).any(|w| w == b"trigger") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => seen.extend_from_slice(&buf[..n]),
                        }
                    }
                }
                let mut payload = String::new();
                for i in 0..lines {
                    payload.push_str(&format!("SCROLL-OLD-{i}\r\n"));
                }
                payload.push_str(banner);
                let _ = socket.write_all(payload.as_bytes()).await;
                let mut buf = [0u8; 64];
                let _ = socket.read(&mut buf).await;
                let _ = socket.shutdown().await;
            }
        });
        port
    }

    let port1 = spawn_banner_server(60, "END-OLD-MARKER\r\n", false).await;
    let yaml1 = format!(
        "schema_version: 1\nid: telnet-scroll\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port1}\n  connect_timeout_seconds: 5\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: true\n    max_scrollback_mb: 1\n"
    );
    let state_dir = tempfile::tempdir().unwrap();
    let (_profiles1, state1) = core_state_with_runtime_state(
        &[("telnet-scroll.yaml", yaml1.as_str())],
        state_dir.path(),
    );
    let response = call(
        &state1,
        Request::SessionOpen { profile_id: "telnet-scroll".into(), background: false },
    )
    .await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("unexpected open response: {other:?}"),
    };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let snap = state1.supervisor.snapshot(&info.id).await.unwrap();
        if snapshot_text(&snap).contains("END-OLD-MARKER") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "server output not rendered");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // 1) `session.history` returns scrollback older than the viewport.
    let response = call(
        &state1,
        Request::SessionHistory { session_id: info.id.clone(), max_lines: 0 },
    )
    .await;
    let history = match response {
        Response::History(h) => h,
        other => panic!("unexpected history response: {other:?}"),
    };
    assert!(history.total_lines >= 30, "expected retained history, got {}", history.total_lines);
    assert!(!history.truncated);
    assert_eq!(history.lines.len(), history.total_lines);
    let text: String = history
        .lines
        .iter()
        .map(|l| line_delta_text(l))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("SCROLL-OLD-0"), "oldest history line missing: {text}");
    assert!(text.contains("SCROLL-OLD-30"), "newer history line missing: {text}");

    let response = call(
        &state1,
        Request::SessionHistory { session_id: info.id.clone(), max_lines: 5 },
    )
    .await;
    match response {
        Response::History(h) => {
            assert_eq!(h.lines.len(), 5);
            assert!(h.truncated);
            let text: String = h
                .lines
                .iter()
                .map(|l| line_delta_text(l))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(!text.contains("SCROLL-OLD-0\n"));
        }
        other => panic!("unexpected history response: {other:?}"),
    }

    // 2) Graceful shutdown persists opt-in scrollback text.
    let closed = state1.shutdown(std::time::Duration::ZERO).await;
    assert_eq!(closed, 1);
    let persisted = RuntimeStateStore::new(state_dir.path()).load().unwrap().unwrap();
    let saved = persisted.sessions[0]
        .scrollback
        .as_ref()
        .expect("include_scrollback profile must persist scrollback");
    assert!(saved.text.contains("SCROLL-OLD-0"), "persisted text missing old line");
    assert!(saved.text.contains("END-OLD-MARKER"), "persisted text missing marker");
    assert!(saved.text.len() <= 1024 * 1024, "max_scrollback_mb bound exceeded");

    // 3) Restore reuses the persisted session id and seeds its scrollback.
    let port2 = spawn_banner_server(0, "NEW-BANNER\r\n", true).await;
    let yaml2 = format!(
        "schema_version: 1\nid: telnet-scroll\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port2}\n  connect_timeout_seconds: 5\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: true\n    max_scrollback_mb: 1\n"
    );
    let (_profiles2, state2) = core_state_with_runtime_state(
        &[("telnet-scroll.yaml", yaml2.as_str())],
        state_dir.path(),
    );
    let summary = state2.restore_from_state_store().await;
    assert_eq!(summary.restored, 1);
    let restored = state2.supervisor.list();
    assert_eq!(restored.len(), 1);
    let sid = restored[0].id.clone();
    assert_eq!(sid, info.id, "restore must reuse the persisted session id");
    // Wait for the restored transport and seeded scrollback before asking the
    // server to emit its new banner; otherwise the banner can arrive first
    // and be pushed out of the viewport by the seeded history.
    let connected_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let connected = state2
            .supervisor
            .list()
            .into_iter()
            .any(|s| s.id == sid && s.state == rabby_protocol::SessionState::Connected);
        if connected {
            break;
        }
        assert!(
            tokio::time::Instant::now() < connected_deadline,
            "restored telnet session did not connect"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // Seeded scrollback is applied asynchronously after reconnect; wait
    // until it is rendered so the new banner is not pushed out later.
    let seeded_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let snap = state2.supervisor.snapshot(&sid).await.unwrap();
        if snapshot_text(&snap).contains("END-OLD-MARKER") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < seeded_deadline,
            "restored scrollback not seeded"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let response = call(
        &state2,
        Request::SessionInput {
            session_id: sid.clone(),
            target: Target::Session(sid.clone()),
            data_base64: BASE64.encode(b"trigger\r"),
            source: ClientSource::Cli,
        },
    )
    .await;
    assert!(matches!(response, Response::Ok), "trigger input failed: {response:?}");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let snap = state2.supervisor.snapshot(&sid).await.unwrap();
        if snapshot_text(&snap).contains("NEW-BANNER") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "new banner not rendered");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let snap_text = snapshot_text(&state2.supervisor.snapshot(&sid).await.unwrap());
    let history = match call(
        &state2,
        Request::SessionHistory { session_id: sid.clone(), max_lines: 0 },
    )
    .await
    {
        Response::History(h) => h,
        other => panic!("unexpected history response: {other:?}"),
    };
    let history_text: String = history
        .lines
        .iter()
        .map(|l| line_delta_text(l))
        .collect::<Vec<_>>()
        .join("\n");
    let combined = format!("{snap_text}\n{history_text}");
    assert!(combined.contains("SCROLL-OLD-0"), "restored scrollback missing old content: {combined}");
    assert!(combined.contains("END-OLD-MARKER"), "restored scrollback missing marker: {combined}");
    assert!(combined.contains("NEW-BANNER"), "new session output missing: {combined}");
    let _ = call(&state2, Request::SessionClose { session_id: sid }).await;
}


#[test]
fn truncate_utf8_tail_keeps_newest_bytes_on_char_boundary() {
    assert_eq!(truncate_utf8_tail("abcdef", 6), ("abcdef", false));
    assert_eq!(truncate_utf8_tail("abcdef", 10), ("abcdef", false));
    assert_eq!(truncate_utf8_tail("abcdef", 3), ("def", true));
    // Never split a multi-byte character: "a" + 3-byte char + "b".
    let text = "a中b";
    let (kept, dropped) = truncate_utf8_tail(text, 3);
    assert!(dropped);
    assert!(kept.len() <= 3);
    assert!(std::str::from_utf8(kept.as_bytes()).is_ok());
    assert!(kept.ends_with('b') || kept.is_empty());
}


#[test]
fn fit_history_frame_truncates_oversized_history_to_newest_lines() {
    use rabby_protocol::{GlyphRun, LineDelta, StyleTableUpdate, TerminalHistory};
    let make_line = |row: usize, width: usize| LineDelta {
        row: row as u16,
        runs: vec![GlyphRun { column: 0, text: "x".repeat(width), style: 0 }],
    };
    // Small histories pass through untouched.
    let small = TerminalHistory {
        session_id: "s".into(),
        seq: 1,
        revision: 0,
        cols: 80,
        lines: vec![make_line(0, 8), make_line(1, 8)],
        styles: StyleTableUpdate::default(),
        total_lines: 2,
        truncated: false,
    };
    let fitted = fit_history_frame(small.clone());
    assert_eq!(fitted.lines.len(), 2);
    assert!(!fitted.truncated);
    assert_eq!(fitted.lines[0].runs[0].text, small.lines[0].runs[0].text);

    // ~9 MiB of lines: exceeds MAX_FRAME_BYTES, so only the newest lines stay.
    let line_bytes = 128 * 1024;
    let count = 72; // ~9 MiB
    let mut lines = Vec::with_capacity(count);
    for row in 0..count {
        let mut line = make_line(row, line_bytes - 8);
        line.runs[0].text = format!("{row:06}-{}", "y".repeat(line_bytes - 8));
        lines.push(line);
    }
    let huge = TerminalHistory {
        session_id: "s".into(),
        seq: 2,
        revision: 0,
        cols: u16::MAX,
        lines,
        styles: StyleTableUpdate::default(),
        total_lines: count,
        truncated: false,
    };
    let fitted = fit_history_frame(huge.clone());
    assert!(fitted.truncated);
    assert!(fitted.lines.len() < count);
    assert!(!fitted.lines.is_empty());
    assert!(serde_json::to_vec(&fitted).unwrap().len() <= rabby_protocol::MAX_FRAME_BYTES);
    assert_eq!(fitted.total_lines, count);
    // Kept lines are the newest suffix, in order.
    let first_kept = fitted.lines[0].runs[0].text[..6].parse::<usize>().unwrap();
    assert_eq!(first_kept, count - fitted.lines.len());
    let last_kept = fitted.lines.last().unwrap().runs[0].text[..6].parse::<usize>().unwrap();
    assert_eq!(last_kept, count - 1);
}

#[test]
fn fit_history_frame_to_budget_keeps_exact_suffix_and_clears_oversized_styles() {
    use rabby_protocol::{CellStyle, GlyphRun, LineDelta, StyleColor, StyleTableUpdate, TerminalHistory};
    let line = |row: usize, width: usize| LineDelta {
        row: row as u16,
        runs: vec![GlyphRun {
            column: 0,
            text: format!("{row:03}-{}", "z".repeat(width)),
            style: 0,
        }],
    };
    let base = TerminalHistory {
        session_id: "s".into(),
        seq: 4,
        revision: 1,
        cols: 80,
        lines: vec![line(0, 10), line(1, 10), line(2, 10), line(3, 10)],
        styles: StyleTableUpdate::default(),
        total_lines: 4,
        truncated: false,
    };
    let mut expected = base.clone();
    expected.lines = base.lines[2..].to_vec();
    expected.truncated = true;
    let budget = serde_json::to_vec(&expected).unwrap().len();

    let fitted = fit_history_frame_to_budget(base.clone(), budget);
    assert_eq!(fitted.lines, expected.lines);
    assert!(fitted.truncated);
    assert_eq!(serde_json::to_vec(&fitted).unwrap().len(), budget);
    assert_eq!(fitted.total_lines, 4);

    // One byte tighter drops the next-oldest retained line.
    let tighter = fit_history_frame_to_budget(base.clone(), budget - 1);
    assert_eq!(tighter.lines.len(), 1);
    assert!(tighter.truncated);

    // An oversized style table that cannot fit even with zero lines clears
    // both lines and styles rather than emitting an over-budget frame.
    let styled = TerminalHistory {
        styles: StyleTableUpdate {
            start_id: 1,
            entries: (0..8)
                .map(|i| CellStyle {
                    fg: StyleColor::Rgb(i, i, i),
                    bg: StyleColor::Default,
                    flags: 0,
                })
                .collect(),
        },
        ..base
    };
    let cleared = fit_history_frame_to_budget(styled, 16);
    assert!(cleared.lines.is_empty());
    assert!(cleared.styles.entries.is_empty());
    assert!(cleared.truncated);
}


/// Ten concurrent SSH sessions with heavy output + bounded ring/backpressure
/// acceptance. Requires the WSL sshd environment from
/// `scripts/runtime/run-ssh-stress.sh` (ignored by default).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires WSL sshd env (PT_STRESS_SSH_KEY); run scripts/runtime/run-ssh-stress.sh"]
async fn stress_ten_ssh_sessions_concurrent_output_and_backpressure() {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    let port: u16 = std::env::var("PT_STRESS_SSH_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2223);
    let user = std::env::var("PT_STRESS_SSH_USER").unwrap_or_else(|_| "ptcore".into());
    let key_spec = std::env::var("PT_STRESS_SSH_KEY")
        .expect("PT_STRESS_SSH_KEY must point to the private key file");
    let key_path = std::path::PathBuf::from(&key_spec);
    assert!(key_path.is_file(), "missing SSH key at {}", key_path.display());
    let sessions_n: usize = std::env::var("PT_STRESS_SESSIONS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let lines: usize = std::env::var("PT_STRESS_LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30_000);
    let rounds: usize = std::env::var("PT_STRESS_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);
    let bp_lines: usize = std::env::var("PT_STRESS_BP_LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(360);
    let key_yaml = key_path.to_string_lossy().replace('\\', "/");
    let line_payload = "PT_STRESS_DATA_LINE_0123456789"; // 29 chars + CRLF = 30 bytes
    let line_bytes = (line_payload.len() + 1) as f64;

    let dir = tempfile::tempdir().unwrap();
    let known_hosts = dir.path().join("known_hosts");
    let known_yaml = known_hosts.to_string_lossy().replace('\\', "/");
    for i in 0..sessions_n {
        let yaml = format!(
            "schema_version: 1\nid: ssh-stress-{i}\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: {user}\n  connect_timeout_seconds: 10\n  auth:\n    method: private_key\n    private_keys:\n      - '{key_yaml}'\n  known_hosts:\n    policy: accept-new\n    path: '{known_yaml}'\n"
        );
        std::fs::write(dir.path().join(format!("ssh-stress-{i}.yaml")), yaml).unwrap();
    }
    let store = Arc::new(ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        rabby_profile_store::ProfileScope::Extra,
    )]));
    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel::<Event>(1024);
    let state = Arc::new(CoreState::new(store, supervisor, events.clone()));

    // Global Core event bus consumer (like a connected GUI): must keep up /
    // handle lag without crashing.
    let bus_deltas = Arc::new(AtomicU64::new(0));
    let bus_lagged = Arc::new(AtomicU64::new(0));
    let bus_task = {
        let mut rx = events.subscribe();
        let deltas = Arc::clone(&bus_deltas);
        let lagged = Arc::clone(&bus_lagged);
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(Event::TerminalDelta(_)) => {
                        deltas.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        lagged.fetch_add(n, Ordering::Relaxed);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
    };

    let rss_start = rss_mib();
    let open_start = std::time::Instant::now();
    let mut session_ids = Vec::new();
    for i in 0..sessions_n {
        let response = call(
            &state,
            Request::SessionOpen {
                profile_id: format!("ssh-stress-{i}"),
                background: false,
            },
        )
        .await;
        match response {
            Response::Session(info) => session_ids.push(info.id),
            other => panic!("session open {i} failed: {other:?}"),
        }
    }
    let open_ms = open_start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(session_ids.len(), sessions_n);
    let rss_open = rss_mib();
    println!(
        "STRESS open: sessions={sessions_n} open_total_ms={open_ms:.1} rss_start={rss_start:.1}MiB rss_after_open={rss_open:.1}MiB"
    );

    let token_base = format!("{:x}", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis());
    let mut rss_rounds = Vec::new();
    let mut total_deltas_fast = 0u64;
    let mut total_lag_fast = 0u64;
    let mut total_bytes = 0.0f64;

    for round in 0..rounds {
        let round_start = std::time::Instant::now();
        let mut collectors = Vec::new();
        for (i, sid) in session_ids.iter().enumerate() {
            let mut rx = state.supervisor.subscribe_deltas(sid).unwrap();
            let done_marker = format!("STRESS_DONE_{round}_{i}_{token_base}");
            collectors.push(tokio::spawn(async move {
                let started = std::time::Instant::now();
                let mut deltas = 0u64;
                let mut lagged = 0u64;
                let mut last_seq = 0u64;
                let mut monotonic = true;
                let mut got_done = false;
                let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
                loop {
                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    match tokio::time::timeout(remaining, rx.recv()).await {
                        Ok(Ok(delta)) => {
                            if delta.seq <= last_seq {
                                monotonic = false;
                            }
                            last_seq = delta.seq;
                            deltas += 1;
                            if delta_text_all(&delta).contains(&done_marker) {
                                got_done = true;
                                break;
                            }
                        }
                        Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                            lagged += n;
                        }
                        Ok(Err(broadcast::error::RecvError::Closed)) => break,
                        Err(_) => break,
                    }
                }
                (i, deltas, lagged, monotonic, got_done, last_seq, started.elapsed().as_secs_f64() * 1000.0)
            }));
        }
        // Fire all inputs concurrently.
        let mut senders = Vec::new();
        for (i, sid) in session_ids.iter().enumerate() {
            let sup = Arc::clone(&state.supervisor);
            let sid = sid.clone();
            let done_prefix = format!("STRESS_DONE_{round}_{i}_");
            // Build the marker remotely with shell string concatenation so
            // the command echo does not contain the completed marker.
            let cmd = format!(
                "yes '{line_payload}' | head -n {lines}; echo '{done_prefix}'\"{token_base}\"\r"
            );
            senders.push(tokio::spawn(async move {
                sup.input(&sid, &Target::Session(sid.clone()), cmd.into_bytes(), ClientSource::Cli)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }));
        }
        let mut results = Vec::new();
        for h in collectors {
            results.push(h.await.expect("collector task panicked"));
        }
        for h in senders {
            h.await.expect("input task panicked").expect("input failed");
        }
        let wall = round_start.elapsed();
        let mut latencies_ms = Vec::new();
        let mut round_deltas = 0u64;
        let mut round_lag = 0u64;
        for (i, deltas, lagged, monotonic, got_done, _last_seq, elapsed_ms) in results {
            assert!(got_done, "round {round} session {i} never reached done marker");
            assert!(monotonic, "round {round} session {i} delta seq not monotonic");
            assert_eq!(lagged, 0, "round {round} session {i} fast consumer lagged {lagged}");
            round_deltas += deltas;
            round_lag += lagged;
            latencies_ms.push(elapsed_ms);
        }
        total_deltas_fast += round_deltas;
        total_lag_fast += round_lag;
        let bytes = sessions_n as f64 * lines as f64 * line_bytes;
        total_bytes += bytes;
        let mib = bytes / (1024.0 * 1024.0);
        let mib_s = mib / wall.as_secs_f64();
        let lines_s = (sessions_n * lines) as f64 / wall.as_secs_f64();
        let rss_now = rss_mib();
        rss_rounds.push(rss_now);
        let mut sorted = latencies_ms.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p50 = sorted[sorted.len() / 2];
        println!(
            "STRESS round {round}: sessions={sessions_n} lines/session={lines} wall={:.2}s lines_per_s={lines_s:.0} throughput={mib_s:.2}MiB/s deltas={round_deltas} fast_lag=0 rss={rss_now:.1}MiB latency_ms(min/p50/max)={:.1}/{:.1}/{:.1}",
            wall.as_secs_f64(),
            sorted.first().copied().unwrap_or(0.0),
            p50,
            sorted.last().copied().unwrap_or(0.0),
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let rss_after_rounds = *rss_rounds.last().unwrap();
    let rss_growth_rounds = if rss_rounds.len() >= 2 {
        rss_rounds[rss_rounds.len() - 1] - rss_rounds[rss_rounds.len() - 2]
    } else {
        rss_after_rounds - rss_open
    };
    assert!(
        rss_growth_rounds < 96.0,
        "RSS kept growing between stress rounds by {rss_growth_rounds:.1} MiB (bounded scrollback expected)"
    );

    // Bounded ring / backpressure: one session produces >256 coalesced
    // deltas while no slow consumer drains; ring must stay bounded and the
    // caller must be told to snapshot, which still shows the final marker.
    let sid0 = session_ids[0].clone();
    let mut slow_rx = state.supervisor.subscribe_deltas(&sid0).unwrap();
    let mut fast_rx = state.supervisor.subscribe_deltas(&sid0).unwrap();
    let bp_done = format!("BP_DONE_{token_base}");
    let bp_cmd = format!(
        "for i in $(seq 1 {bp_lines}); do echo BP_LINE_$i; sleep 0.021; done; echo 'BP_DONE_'\"{token_base}\"\r"
    );
    state
        .supervisor
        .input(&sid0, &Target::Session(sid0.clone()), bp_cmd.into_bytes(), ClientSource::Cli)
        .await
        .unwrap();
    let bp_start = std::time::Instant::now();
    let mut bp_fast_deltas = 0u64;
    let mut bp_last_seq = 0u64;
    let mut bp_monotonic = true;
    let mut bp_saw_done = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while !bp_saw_done {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "backpressure marker never arrived");
        match tokio::time::timeout(remaining, fast_rx.recv()).await {
            Ok(Ok(delta)) => {
                if delta.seq <= bp_last_seq {
                    bp_monotonic = false;
                }
                bp_last_seq = delta.seq;
                bp_fast_deltas += 1;
                if delta_text_all(&delta).contains(&bp_done) {
                    bp_saw_done = true;
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                panic!("fast receiver lagged by {n} during backpressure test");
            }
            Ok(Err(broadcast::error::RecvError::Closed)) => break,
            Err(_) => panic!("timed out waiting for backpressure marker"),
        }
    }
    assert!(bp_saw_done);
    assert!(bp_monotonic, "delta seq must stay monotonic during backpressure");
    let bp_wall = bp_start.elapsed();
    let (replay, needs_snapshot) = state.supervisor.deltas_since(&sid0, 0).await.unwrap();
    assert!(
        needs_snapshot,
        "ring should overflow after {bp_fast_deltas} deltas and request snapshot"
    );
    assert!(
        replay.len() <= rabby_session::DEFAULT_DELTA_RING_CAPACITY,
        "ring exceeded bound: {} > {}",
        replay.len(),
        rabby_session::DEFAULT_DELTA_RING_CAPACITY
    );
    let snap = state.supervisor.snapshot(&sid0).await.unwrap();
    assert!(snapshot_text(&snap).contains(&bp_done));
    let rss_after_bp = rss_mib();
    // Slow subscriber (never polled) must have hit bounded-channel lag or
    // still have queued deltas; either way it must not block the actor.
    let mut slow_lag = 0u64;
    loop {
        match slow_rx.try_recv() {
            Ok(_) => continue,
            Err(broadcast::error::TryRecvError::Lagged(n)) => {
                slow_lag += n;
                break;
            }
            Err(broadcast::error::TryRecvError::Empty) => break,
            Err(broadcast::error::TryRecvError::Closed) => break,
        }
    }
    println!(
        "STRESS backpressure: bp_lines={bp_lines} bp_wall={:.2}s fast_deltas={bp_fast_deltas} ring_replay={} needs_snapshot={} snapshot_recovered=true slow_lag={slow_lag} rss_after_bp={rss_after_bp:.1}MiB",
        bp_wall.as_secs_f64(),
        replay.len(),
        needs_snapshot,
    );

    println!(
        "STRESS memory: rss_start={rss_start:.1}MiB rss_after_open={rss_open:.1}MiB rss_rounds={:?}MiB growth_last_round={rss_growth_rounds:.1}MiB rss_after_bp={rss_after_bp:.1}MiB",
        rss_rounds.iter().map(|v| (*v * 10.0).round() / 10.0).collect::<Vec<_>>()
    );
    println!(
        "STRESS summary: total_output={:.1}MiB total_fast_deltas={total_deltas_fast} fast_lag={total_lag_fast} core_bus_deltas={} core_bus_lagged={}",
        total_bytes / (1024.0 * 1024.0),
        bus_deltas.load(Ordering::Relaxed),
        bus_lagged.load(Ordering::Relaxed),
    );

    let closed = state.supervisor.close_all().await;
    assert_eq!(closed, sessions_n);
    assert_eq!(state.supervisor.session_count(), 0);
    bus_task.abort();
}


#[tokio::test]
async fn session_open_focus_query_switch_and_close_fallback() {
    #[cfg(windows)]
    let program = "cmd.exe";
    #[cfg(not(windows))]
    let program = "/bin/sh";
    let yaml = format!(
        "schema_version: 1\nid: local-focus\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
    );
    let (_dir, state) = core_state(&[("local-focus.yaml", yaml.as_str())]);
    let first = match call(&state, Request::SessionOpen { profile_id: "local-focus".into(), background: false }).await {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    // Opening a session focuses it automatically.
    match call(&state, Request::SessionFocus { session_id: None }).await {
        Response::SessionFocus { focused: true, session_id, .. } => {
            assert_eq!(session_id.as_deref(), Some(first.id.as_str()));
        }
        other => panic!("unexpected focus query: {other:?}"),
    }
    let second = match call(&state, Request::SessionOpen { profile_id: "local-focus".into(), background: false }).await {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    match call(&state, Request::SessionFocus { session_id: Some(second.id.clone()) }).await {
        Response::SessionFocus { focused: true, session_id, session } => {
            assert_eq!(session_id.as_deref(), Some(second.id.as_str()));
            assert_eq!(session.as_ref().map(|s| s.id.as_str()), Some(second.id.as_str()));
        }
        other => panic!("unexpected focus set: {other:?}"),
    }
    // Switch focus back to the first session and send through `active` with
    // the second session id as a hint; the focused session wins.
    match call(&state, Request::SessionFocus { session_id: Some(first.id.clone()) }).await {
        Response::SessionFocus { focused: true, .. } => {}
        other => panic!("unexpected focus switch: {other:?}"),
    }
    let marker = "CORE_FOCUS_ACTIVE_OK";
    let response = call(
        &state,
        Request::SessionInput {
            session_id: second.id.clone(),
            target: Target::Active,
            data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
            source: ClientSource::Cli,
        },
    )
    .await;
    assert!(matches!(response, Response::Ok), "unexpected input response: {response:?}");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let first_text = snapshot_text(&state.supervisor.snapshot(&first.id).await.unwrap());
        let second_text = snapshot_text(&state.supervisor.snapshot(&second.id).await.unwrap());
        if first_text.contains(marker) {
            assert!(!second_text.contains(marker), "active input leaked to non-focused session");
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "focused session did not receive active input");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    // Unknown session focus is rejected with a structured error.
    let (code, _) = expect_error(
        call(&state, Request::SessionFocus { session_id: Some("s-missing".into()) }).await,
    );
    assert_eq!(code, "not_found");
    // Closing the focused session falls back to the remaining session.
    assert!(matches!(call(&state, Request::SessionClose { session_id: first.id }).await, Response::Ok));
    match call(&state, Request::SessionFocus { session_id: None }).await {
        Response::SessionFocus { focused: true, session_id, .. } => {
            assert_eq!(session_id.as_deref(), Some(second.id.as_str()));
        }
        other => panic!("unexpected focus fallback: {other:?}"),
    }
    assert!(matches!(call(&state, Request::SessionClose { session_id: second.id }).await, Response::Ok));
    match call(&state, Request::SessionFocus { session_id: None }).await {
        Response::SessionFocus { focused: false, session_id: None, session: None } => {}
        other => panic!("unexpected empty focus: {other:?}"),
    }
}


#[tokio::test]
async fn background_session_open_input_and_command_run_keep_focus() {
    #[cfg(windows)]
    let program = "cmd.exe";
    #[cfg(not(windows))]
    let program = "/bin/sh";
    let yaml = format!(
        "schema_version: 1\nid: local-bg\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\nquick_commands:\n  - id: ping\n    command: \"echo ${{name}}\"\n    parameters:\n      - name: name\n        required: true\n"
    );
    let (_dir, state) = core_state(&[("local-bg.yaml", yaml.as_str())]);
    let focused = match call(&state, Request::SessionOpen { profile_id: "local-bg".into(), background: false }).await {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    // Background open creates a session without moving focus.
    let background = match call(&state, Request::SessionOpen { profile_id: "local-bg".into(), background: true }).await {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert_ne!(focused.id, background.id);
    match call(&state, Request::SessionFocus { session_id: None }).await {
        Response::SessionFocus { focused: true, session_id, .. } => {
            assert_eq!(session_id.as_deref(), Some(focused.id.as_str()), "background open must not change focus");
        }
        other => panic!("unexpected focus: {other:?}"),
    }
    // Input aimed at the background session does not move focus.
    let marker = "BG_INPUT_MARK";
    assert!(matches!(
        call(
            &state,
            Request::SessionInput {
                session_id: background.id.clone(),
                target: Target::Session(background.id.clone()),
                data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
                source: ClientSource::Cli,
            }
        )
        .await,
        Response::Ok
    ));
    // command.run aimed at the background session does not move focus.
    assert!(matches!(
        call(
            &state,
            Request::CommandRun {
                profile_id: "local-bg".into(),
                command_id: "ping".into(),
                args: BTreeMap::from([("name".to_string(), "BG_OK".to_string())]),
                target: Target::Session(background.id.clone()),
                source: ClientSource::Mcp,
            }
        )
        .await,
        Response::Ok
    ));
    match call(&state, Request::SessionFocus { session_id: None }).await {
        Response::SessionFocus { focused: true, session_id, .. } => {
            assert_eq!(session_id.as_deref(), Some(focused.id.as_str()), "input/command must not change focus");
        }
        other => panic!("unexpected focus after input: {other:?}"),
    }
    // The background session actually received output.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let text = snapshot_text(&state.supervisor.snapshot(&background.id).await.unwrap());
        if text.contains(marker) && text.contains("BG_OK") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "background session did not receive input: {text}");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    // Explicit focus still works even from a background-oriented client.
    match call(&state, Request::SessionFocus { session_id: Some(background.id.clone()) }).await {
        Response::SessionFocus { focused: true, session_id, .. } => {
            assert_eq!(session_id.as_deref(), Some(background.id.as_str()));
        }
        other => panic!("unexpected explicit focus: {other:?}"),
    }
    let _ = call(&state, Request::SessionClose { session_id: focused.id }).await;
    let _ = call(&state, Request::SessionClose { session_id: background.id }).await;
}


#[tokio::test]
async fn session_open_local_path_and_command_run_still_work() {
    #[cfg(windows)]
    let (program, id) = ("cmd.exe", "local-core-test");
    #[cfg(not(windows))]
    let (program, id) = ("/bin/sh", "local-core-test");
    let yaml = format!(
        "schema_version: 1\nid: {id}\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\nquick_commands:\n  - id: greet\n    command: \"echo hello ${{name}}\"\n    parameters:\n      - name: name\n        required: true\n"
    );
    let (_dir, state) = core_state(&[("local-core-test.yaml", yaml.as_str())]);
    let response = call(&state, Request::SessionOpen { profile_id: id.into(), background: false }).await;
    let rabby_protocol::SessionInfo { id: session_id, connection_type, .. } = match response {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert_eq!(connection_type, ConnectionType::Local);
    assert_eq!(state.supervisor.session_count(), 1);

    // command.run still routes to the local session.
    let response = call(
        &state,
        Request::CommandRun {
            profile_id: id.into(),
            command_id: "greet".into(),
            args: BTreeMap::from([("name".to_string(), "world".to_string())]),
            target: Target::Session(session_id.clone()),
            source: ClientSource::Cli,
        },
    )
    .await;
    assert!(matches!(response, Response::Ok), "unexpected response: {response:?}");

    let response = call(&state, Request::SessionClose { session_id }).await;
    assert!(matches!(response, Response::Ok), "unexpected response: {response:?}");
    assert_eq!(state.supervisor.session_count(), 0);
}


#[test]
fn parameter_validation_and_choices() {
    let ok = expand_command(
        &qc(),
        &BTreeMap::from([("environment".into(), "staging".into())]),
        ShellFamily::Posix,
    )
    .unwrap();
    assert_eq!(ok, "./deploy.sh 'staging' 'latest'\r");

    assert!(matches!(
        expand_command(&qc(), &BTreeMap::new(), ShellFamily::Posix),
        Err(Response::Error { code, .. }) if code == "missing_parameter"
    ));
    assert!(matches!(
        expand_command(
            &qc(),
            &BTreeMap::from([("environment".into(), "evil".into())]),
            ShellFamily::Posix
        ),
        Err(Response::Error { code, .. }) if code == "invalid_choice"
    ));
    assert!(matches!(
        expand_command(
            &qc(),
            &BTreeMap::from([
                ("environment".into(), "staging".into()),
                ("extra".into(), "x".into()),
            ]),
            ShellFamily::Posix
        ),
        Err(Response::Error { code, .. }) if code == "unknown_parameter"
    ));
}


#[test]
fn shell_specific_escaping_prevents_injection() {
    let attack = "staging'; rm -rf / #";
    let posix = escape_shell_arg(attack, ShellFamily::Posix);
    assert_eq!(posix, "'staging'\\''; rm -rf / #'");
    let ps = escape_shell_arg("prod'; Invoke-Expression 'evil", ShellFamily::PowerShell);
    assert_eq!(ps, "'prod''; Invoke-Expression ''evil'");
}


#[tokio::test]
async fn session_open_ssh_extended_config_errors() {
    let dir = tempfile::tempdir().unwrap();
    let known = dir.path().join("known_hosts");
    std::fs::write(&known, "").unwrap();
    let bad_forward = format!(
        "schema_version: 1\nid: ssh-bad-fwd\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: strict\n    path: '{}'\n  forwards:\n    local:\n      - bind: 127.0.0.1\n        destination: 127.0.0.1:80\n",
        known.display()
    );
    let missing_jump = format!(
        "schema_version: 1\nid: ssh-missing-jump\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: strict\n    path: '{}'\n  jump_hosts:\n    - id: no-such-bastion\n",
        known.display()
    );
    let (_guard, state) = core_state(&[
        ("ssh-bad-fwd.yaml", bad_forward.as_str()),
        ("ssh-missing-jump.yaml", missing_jump.as_str()),
    ]);
    let (code, message) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "ssh-bad-fwd".into(), background: false }).await,
    );
    assert_eq!(code, "ssh_config_error");
    assert!(message.contains("forwards.local[0].bind"), "unexpected: {message}");

    let (code, message) = expect_error(
        call(&state, Request::SessionOpen { profile_id: "ssh-missing-jump".into(), background: false }).await,
    );
    assert_eq!(code, "ssh_config_error");
    assert!(message.contains("no-such-bastion"), "unexpected: {message}");
}


#[test]
fn ssh_host_key_confirmation_error_carries_machine_readable_details() {
    let response = ssh_error(SshAdapterError::HostKeyConfirmationRequired {
        host: "example.com".into(),
        port: 2222,
        fingerprint: "SHA256:abc".into(),
        known_hosts_path: "/home/dev/.ssh/known_hosts".into(),
        key_type: "ssh-ed25519".into(),
        key_base64: "AAAAC3NzaC1lZDI1NTE5AAAAIAAA".into(),
    });
    let Response::Error { code, message, details } = response else {
        panic!("expected error response");
    };
    assert_eq!(code, "ssh_host_key_confirmation_required");
    assert!(message.contains("example.com:2222"));
    assert!(message.contains("SHA256:abc"));
    assert!(!message.contains("ssh_confirmation="));
    let details = details.expect("structured details");
    assert_eq!(details["host"], "example.com");
    assert_eq!(details["port"], 2222);
    assert_eq!(details["fingerprint"], "SHA256:abc");
    assert_eq!(details["known_hosts_path"], "/home/dev/.ssh/known_hosts");
    assert_eq!(details["key_type"], "ssh-ed25519");
    assert_eq!(details["key_base64"], "AAAAC3NzaC1lZDI1NTE5AAAAIAAA");
}


#[tokio::test]
async fn auto_profiles_list_read_open_and_reject_save() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let content = format!(
        "schema_version: 1\nid: auto-shell-test\nkind: terminal\nname: Auto Shell Test\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
    );
    let profiles = vec![rabby_profile_store::AutoProfile {
        id: "auto-shell-test".into(),
        name: "Auto Shell Test".into(),
        origin: rabby_profile_store::AutoOrigin::Shell,
        content: content.clone(),
    }];
    let dir = tempfile::tempdir().unwrap();
    let store = ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        rabby_profile_store::ProfileScope::Extra,
    )])
    .with_auto_detector(std::sync::Arc::new(move || profiles.clone()));
    store.refresh_auto_blocking();
    let store = Arc::new(store);
    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel(256);
    let state = Arc::new(CoreState::new(store, supervisor, events));

    let Response::Profiles(summaries) = call(&state, Request::ProfileList).await else {
        panic!("expected profiles response");
    };
    let auto = summaries.iter().find(|p| p.id == "auto-shell-test").expect("auto profile listed");
    assert!(auto.auto);
    assert_eq!(auto.name, "Auto Shell Test");
    assert_eq!(auto.kind, "terminal");

    let Response::Profile(doc) = call(
        &state,
        Request::ProfileRead { id: "auto-shell-test".into() },
    )
    .await
    else {
        panic!("expected profile document");
    };
    assert_eq!(doc.path, "auto://auto-shell-test");
    assert!(doc.content.contains("type: local"));

    let Response::Diagnostics(diags) = call(
        &state,
        Request::ProfileValidate { id: "auto-shell-test".into() },
    )
    .await
    else {
        panic!("expected diagnostics");
    };
    assert!(diags.is_empty());

    let (code, message) = expect_error(
        call(
            &state,
            Request::ProfileSave {
                id: "auto-shell-test".into(),
                expected_revision: 1,
                content: content.clone(),
            },
        )
        .await,
    );
    assert_eq!(code, "builtin_read_only");
    assert!(message.contains("read-only"));

    let info = match call(
        &state,
        Request::SessionOpen { profile_id: "auto-shell-test".into(), background: false },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("expected session from auto profile, got {other:?}"),
    };
    assert_eq!(info.profile_id, "auto-shell-test");
    assert_eq!(info.connection_type, ConnectionType::Local);
    let close = call(&state, Request::SessionClose { session_id: info.id }).await;
    assert!(matches!(close, Response::Ok), "unexpected close response: {close:?}");
}
