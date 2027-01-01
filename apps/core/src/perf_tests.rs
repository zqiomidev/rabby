//! Performance acceptance measurements (`scripts/perf/run-perf.sh`).
//!
//! These tests are `#[ignore]` so the normal `cargo test --workspace` run stays
//! fast; the perf script runs them explicitly and prints the measured numbers.

use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

use rabby_profile_store::{ProfileScope, ProfileStore};

fn write_terminal_profile(dir: &std::path::Path, index: usize) {
    let yaml = format!(
        "schema_version: 1\nid: perf-{index:03}\nkind: terminal\nname: Perf {index}\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n  cwd: \"~\"\n"
    );
    std::fs::write(dir.join(format!("perf-{index:03}.yaml")), yaml).unwrap();
}

/// 100 Profiles full Registry load <= 500 ms.
#[test]
#[ignore = "perf acceptance; run scripts/perf/run-perf.sh"]
fn perf_profile_load_100_profiles() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..100 {
        write_terminal_profile(dir.path(), i);
    }
    let dirs = vec![(dir.path().to_path_buf(), ProfileScope::Extra)];
    let start = Instant::now();
    let store = ProfileStore::with_dirs(dirs);
    let summaries = store.list_summaries();
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let loaded_disk = summaries.iter().filter(|s| s.id.starts_with("perf-")).count();
    assert_eq!(loaded_disk, 100, "all 100 profiles must load");
    println!(
        "PERF profile_load_100_ms={elapsed_ms:.1} target_ms=500 total_profiles={}",
        summaries.len()
    );
    assert!(
        elapsed_ms <= 500.0,
        "100 Profile load took {elapsed_ms:.1} ms (> 500 ms target)"
    );
}

/// Hot update (external file change -> Registry update) <= 300 ms.
#[test]
#[ignore = "perf acceptance; run scripts/perf/run-perf.sh"]
fn perf_profile_hot_update() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..100 {
        write_terminal_profile(dir.path(), i);
    }
    let store = Arc::new(ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        ProfileScope::Extra,
    )]));
    let (tx, rx) = mpsc::channel();
    let _watcher = store.clone().watch(tx).expect("profile watcher");
    // Let the watcher settle before measuring.
    std::thread::sleep(Duration::from_millis(250));

    let updated = dir.path().join("perf-000.yaml");
    let start = Instant::now();
    std::fs::write(
        &updated,
        "schema_version: 1\nid: perf-000\nkind: terminal\nname: Perf 0 Updated\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n",
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut updated_ms = None;
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(changes) => {
                if changes.iter().any(|c| c.id == "perf-000" && c.revision == 2) {
                    updated_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let elapsed_ms = updated_ms.expect("watcher did not report the updated profile");
    let resolved = store.resolve("perf-000").expect("profile resolves");
    assert_eq!(
        resolved.profile.name.as_deref(),
        Some("Perf 0 Updated"),
        "registry content updated"
    );
    println!("PERF hot_update_ms={elapsed_ms:.1} target_ms=300");
    assert!(
        elapsed_ms <= 300.0,
        "hot update took {elapsed_ms:.1} ms (> 300 ms target)"
    );
}

/// P0 IPC transport metrics: delta frame size/encode/decode cost, snapshot
/// bytes, visibility filtering and bounded-outbox drops/resyncs.
/// Run with: cargo test -p rabby-daemon --bin rabby-daemon perf_ipc_p0 -- --ignored --nocapture
#[tokio::test]
#[ignore = "perf acceptance; run scripts/perf/run-ipc-p0.sh"]
async fn perf_ipc_p0_delta_metrics_and_backpressure() {
    use rabby_ipc::{read_frame_async_stats, write_frame_async_stats};
    use rabby_protocol::{
        Event, GlyphRun, LineDelta, Message, TerminalDelta, TerminalSnapshot, TerminalSnapshotSlice,
        StyleTableUpdate,
    };
    use std::collections::HashSet;
    use crate::metrics::MetricsStore;
    use crate::outbox::{ClientOutbox, DEFAULT_DELTA_QUEUE_CAPACITY};

    let make_delta = |seq: u64, session: &str| TerminalDelta {
        history_len: 0,
        session_id: session.into(),
        seq,
        revision: 1,
        // Two dirty rows of 80 columns (typical incremental terminal update).
        lines: (0..2u16)
            .map(|row| LineDelta {
                row,
                runs: vec![GlyphRun {
                    column: 0,
                    text: format!("row{row}-{}", "x".repeat(64)),
                    style: 0,
                }],
            })
            .collect(),
        cursor_row: 23,
        cursor_column: 5,
        modes: Default::default(),
        styles: StyleTableUpdate::default(),
    };

    // Measure framed delta transport over a duplex pipe (JSON IPC).
    const ROUNDS: usize = 500;
    let (mut a, mut b) = tokio::io::duplex(1024 * 1024);
    let mut bytes = Vec::with_capacity(ROUNDS);
    let mut enc_nanos = Vec::with_capacity(ROUNDS);
    let mut dec_nanos = Vec::with_capacity(ROUNDS);
    for i in 0..ROUNDS as u64 {
        let msg = Message::Event(Event::TerminalDelta(make_delta(i + 1, "s-visible")));
        let w = write_frame_async_stats(&mut a, &msg).await.unwrap();
        let (decoded, r) = read_frame_async_stats(&mut b).await.unwrap();
        assert!(matches!(decoded, Message::Event(Event::TerminalDelta(d)) if d.seq == i + 1));
        bytes.push(w.bytes as f64);
        enc_nanos.push(w.encode_nanos as f64);
        dec_nanos.push(r.decode_nanos as f64);
    }
    let avg_bytes = bytes.iter().sum::<f64>() / bytes.len() as f64;
    let p95 = |mut v: Vec<f64>| -> f64 {
        v.sort_by(|a, b| a.total_cmp(b));
        let idx = ((0.95 * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1;
        v[idx]
    };
    let enc_avg = enc_nanos.iter().sum::<f64>() / enc_nanos.len() as f64;
    let dec_avg = dec_nanos.iter().sum::<f64>() / dec_nanos.len() as f64;

    // Full visible snapshot (80x24) vs 8-row slices.
    let snapshot = TerminalSnapshot {
        session_id: "s-visible".into(),
        seq: 10,
        revision: 1,
        cols: 80,
        rows: 24,
        lines: (0..24u16)
            .map(|row| LineDelta {
                row,
                runs: vec![GlyphRun { column: 0, text: format!("snapshot-row-{row}-{}", "y".repeat(56)), style: 0 }],
            })
            .collect(),
        cursor_row: 23,
        cursor_column: 0,
        modes: Default::default(),
        styles: StyleTableUpdate::default(),
    };
    let snapshot_bytes = serde_json::to_vec(&snapshot).unwrap().len();
    let slice_bytes: Vec<usize> = (0..3)
        .map(|page| {
            let start = (page * 8) as u16;
            let slice = TerminalSnapshotSlice {
                session_id: snapshot.session_id.clone(),
                seq: snapshot.seq,
                revision: snapshot.revision,
                cols: snapshot.cols,
                rows: snapshot.rows,
                start_row: start,
                total_rows: snapshot.rows,
                lines: snapshot.lines[start as usize..(start + 8) as usize].to_vec(),
                cursor_row: snapshot.cursor_row,
                cursor_column: snapshot.cursor_column,
                modes: Default::default(),
                styles: if start == 0 { snapshot.styles.clone() } else { Default::default() },
                done: start + 8 >= snapshot.rows,
            };
            serde_json::to_vec(&slice).unwrap().len()
        })
        .collect();
    let max_slice_bytes = *slice_bytes.iter().max().unwrap();
    let slice_total_bytes: usize = slice_bytes.iter().sum();

    // Visibility filter: 100 deltas for a hidden background session are not queued at all.
    let metrics = Arc::new(MetricsStore::new());
    let hidden_outbox = ClientOutbox::new(DEFAULT_DELTA_QUEUE_CAPACITY, Arc::clone(&metrics));
    let visible: HashSet<String> = ["s-visible".to_string()].into_iter().collect();
    for seq in 1..=100 {
        hidden_outbox.push_event(Event::TerminalDelta(make_delta(seq, "s-hidden")), &visible);
    }
    assert_eq!(hidden_outbox.pending_deltas(), 0, "hidden session deltas must be filtered");

    // Bounded queue overflow folds intermediates into one resync marker.
    let bp_metrics = Arc::new(MetricsStore::new());
    let bp_outbox = ClientOutbox::new(DEFAULT_DELTA_QUEUE_CAPACITY, Arc::clone(&bp_metrics));
    for seq in 1..=40 {
        bp_outbox.push_delta(make_delta(seq, "s-visible"));
        while bp_outbox.pending_deltas() > 0 {
            let _ = bp_outbox.recv().await;
        }
    }
    for seq in 41..=140 {
        bp_outbox.push_delta(make_delta(seq, "s-visible"));
    }
    let mut resync_events = 0usize;
    loop {
        match tokio::time::timeout(Duration::from_millis(20), bp_outbox.recv()).await {
            Ok(Some(Message::Event(Event::TerminalResync { .. }))) => resync_events += 1,
            Ok(Some(_)) => continue,
            _ => break,
        }
    }
    let bp_snap = bp_metrics.snapshot();
    let rss_mib = crate::metrics::current_rss_bytes()
        .map(|b| b as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0);
    println!(
        "PERF ipc_p0: delta_avg_bytes={avg_bytes:.0} delta_p95_bytes={:.0} encode_avg_us={:.1} decode_avg_us={:.1} encode_p95_us={:.1} decode_p95_us={:.1} snapshot_bytes={snapshot_bytes} snapshot_8row_slice_max_bytes={max_slice_bytes} snapshot_3slices_total_bytes={slice_total_bytes} hidden_100_deltas_queued=0 dropped={} coalesced={} resync_markers={resync_events} rss_mib={rss_mib:.1}",
        p95(bytes),
        enc_avg / 1000.0,
        dec_avg / 1000.0,
        p95(enc_nanos) / 1000.0,
        p95(dec_nanos) / 1000.0,
        bp_snap.deltas_dropped,
        bp_snap.deltas_coalesced,
    );
    assert!(avg_bytes > 100.0 && avg_bytes < 4096.0, "delta frame size {avg_bytes}");
    assert!(enc_avg < 100_000.0 && dec_avg < 100_000.0, "encode/decode should be fast");
    assert!(max_slice_bytes < snapshot_bytes, "each slice frame is smaller than the full snapshot");
    assert!(slice_total_bytes < snapshot_bytes * 2, "pagination overhead stays bounded");
    assert!(bp_snap.deltas_dropped > 0, "bounded queue must drop intermediates on stall");
    assert!(resync_events >= 1, "stalled client receives a resync marker");
}

// ---------------------------------------------------------------------------
// Input / echo latency benchmark (Core + real PTY + JSON IPC)
// ---------------------------------------------------------------------------

fn latency_percentile(sorted_ms: &[f64], p: f64) -> f64 {
    if sorted_ms.is_empty() {
        return 0.0;
    }
    let rank = ((p / 100.0 * sorted_ms.len() as f64).ceil() as usize).clamp(1, sorted_ms.len());
    sorted_ms[rank - 1]
}

fn latency_stats(samples: &[f64]) -> (f64, f64, f64, f64, f64) {
    let mut v: Vec<f64> = samples.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let mean = if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    (
        latency_percentile(&v, 50.0),
        latency_percentile(&v, 95.0),
        latency_percentile(&v, 99.0),
        v.last().copied().unwrap_or(0.0),
        mean,
    )
}

/// Real end-to-end input latency through Core + local PTY (ConPTY) + JSON IPC,
/// measured with a GUI-like IPC client (snapshot + `session.setVisible` +
/// `session.input` per keystroke). Reports:
///   - short `ll` typing: first keystroke send -> first char visible in a delta,
///     first keystroke send -> last char visible, second keystroke -> all visible
///   - input RPC round trip (send -> Response::Ok)
/// Run with:
///   cargo test -p rabby-daemon --bin rabby-daemon perf_input_latency -- --ignored --nocapture --test-threads=1
#[tokio::test]
#[ignore = "perf acceptance; run scripts/perf/run-input-latency.sh"]
async fn perf_input_latency_short_typing_ll() {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
    use rabby_ipc::{IpcConnection, IpcListener};
    use rabby_protocol::{
        ClientSource, Event, Message, Request, Response, Target, TerminalDelta,
    };
    use std::time::Instant;
    use tokio::sync::broadcast;

    struct Client {
        conn: IpcConnection,
        next_id: u64,
        events: Vec<(Instant, Event)>,
    }

    impl Client {
        async fn connect(socket: &str) -> Self {
            Self {
                conn: IpcConnection::connect(socket).await.unwrap(),
                next_id: 1,
                events: Vec::new(),
            }
        }

        async fn call(&mut self, body: Request) -> (Response, Duration) {
            let id = self.next_id;
            self.next_id += 1;
            let started = Instant::now();
            self.conn
                .write_message(&Message::Request { id, body })
                .await
                .unwrap();
            loop {
                let msg = tokio::time::timeout(Duration::from_secs(10), self.conn.read_message())
                    .await
                    .expect("timed out waiting for response")
                    .expect("read response");
                match msg {
                    Message::Response { id: rid, body } if rid == id => {
                        return (body, started.elapsed());
                    }
                    Message::Event(ev) => self.events.push((Instant::now(), ev)),
                    other => panic!("unexpected server message: {other:?}"),
                }
            }
        }

        async fn read_until<F>(&mut self, timeout: Duration, mut pred: F) -> Option<(Instant, Event)>
        where
            F: FnMut(&Event) -> bool,
        {
            if let Some((t, e)) = self.events.iter().find(|(_, e)| pred(e)) {
                return Some((*t, e.clone()));
            }
            let deadline = Instant::now() + timeout;
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return None;
                }
                match tokio::time::timeout(remaining, self.conn.read_message()).await {
                    Ok(Ok(Message::Event(ev))) => {
                        let at = Instant::now();
                        let matched = pred(&ev);
                        self.events.push((at, ev.clone()));
                        if matched {
                            return Some((at, ev));
                        }
                    }
                    Ok(Ok(_)) => continue,
                    Ok(Err(_)) | Err(_) => return None,
                }
            }
        }
    }

    fn cursor_row_matches(delta: &TerminalDelta, row: u16) -> bool {
        delta.cursor_row == row
    }

    #[cfg(windows)]
    let (program, args_yaml) = ("cmd.exe", "    args: [\"/Q\"]\n");
    #[cfg(not(windows))]
    let (program, args_yaml) = ("/bin/sh", "");
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let yaml = format!(
        "schema_version: 1\nid: local-lat\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n{args_yaml}  cwd: '{}'\n",
        work.display().to_string().replace('\\', "/")
    );
    std::fs::write(dir.path().join("local-lat.yaml"), yaml).unwrap();
    let store = Arc::new(ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        ProfileScope::Extra,
    )]));
    let supervisor = Arc::new(rabby_session::SessionSupervisor::new());
    let (events, _) = broadcast::channel::<Event>(1024);
    let state = Arc::new(crate::rpc::CoreState::new(store, supervisor, events));
    let socket = format!(
        "pt-core-lat-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let listener = IpcListener::bind(&socket).await.unwrap();
    let serve_state = Arc::clone(&state);
    let accept_task = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok(conn) => {
                    let st = Arc::clone(&serve_state);
                    tokio::spawn(async move {
                        crate::serve_client(conn, st).await;
                    });
                }
                Err(_) => break,
            }
        }
    });

    let mut client = Client::connect(&socket).await;
    let (hello, _) = client
        .call(Request::SystemHello {
            client_name: "perf-gui-like".into(),
            client_source: ClientSource::Gui,
            protocol_version: rabby_protocol::PROTOCOL_VERSION,
        })
        .await;
    assert!(matches!(hello, Response::Hello { .. }));

    let sid = match client
        .call(Request::SessionOpen { profile_id: "local-lat".into(), background: false })
        .await
        .0
    {
        Response::Session(info) => info.id,
        other => panic!("unexpected open: {other:?}"),
    };
    assert!(matches!(
        client
            .call(Request::SessionSubscribe { session_id: sid.clone(), last_seq: 0 })
            .await
            .0,
        Response::Snapshot(_)
    ));
    assert!(matches!(
        client
            .call(Request::SessionSetVisible { session_ids: vec![sid.clone()] })
            .await
            .0,
        Response::Ok
    ));

    // Wait for the shell prompt to settle.
    assert!(matches!(
        client
            .call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode("echo WARMUP\r"),
                source: ClientSource::Gui,
            })
            .await
            .0,
        Response::Ok
    ));
    let _ = client
        .read_until(Duration::from_secs(8), |e| {
            matches!(e, Event::TerminalDelta(d) if d.session_id == sid && d.lines.iter().any(|l| l.runs.iter().any(|r| r.text.contains("WARMUP"))))
        })
        .await
        .expect("warmup echo");
    tokio::time::sleep(Duration::from_millis(120)).await;
    client.events.clear();

    const ITERATIONS: usize = 30;
    let mut first_char_ms = Vec::with_capacity(ITERATIONS);
    let mut all_chars_ms = Vec::with_capacity(ITERATIONS);
    let mut last_key_to_all_ms = Vec::with_capacity(ITERATIONS);
    let mut rpc_ms = Vec::with_capacity(ITERATIONS * 2);

    for i in 0..ITERATIONS {
        // Ctrl+C clears the current line and yields a fresh prompt; read the
        // fresh cursor column from a snapshot as the per-iteration baseline.
        let (resp, _) = client
            .call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode("\x03"),
                source: ClientSource::Gui,
            })
            .await;
        assert!(matches!(resp, Response::Ok));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let (base_row, base_col) = match client
            .call(Request::SessionSnapshot { session_id: sid.clone() })
            .await
            .0
        {
            Response::Snapshot(snap) => (snap.cursor_row, snap.cursor_column),
            other => panic!("unexpected snapshot: {other:?}"),
        };
        client.events.clear();

        // Type "ll" as two separate keystroke requests (one character each).
        let t_first = Instant::now();
        let (resp, rtt1) = client
            .call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode("l"),
                source: ClientSource::Gui,
            })
            .await;
        assert!(matches!(resp, Response::Ok));
        rpc_ms.push(rtt1.as_secs_f64() * 1000.0);

        let t_second = Instant::now();
        let (resp, rtt2) = client
            .call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode("l"),
                source: ClientSource::Gui,
            })
            .await;
        assert!(matches!(resp, Response::Ok));
        rpc_ms.push(rtt2.as_secs_f64() * 1000.0);

        // First character visible: cursor advances past the prompt baseline.
        let (t_first_seen, _) = client
            .read_until(Duration::from_secs(5), |e| {
                matches!(e, Event::TerminalDelta(d) if d.session_id == sid && cursor_row_matches(d, base_row) && d.cursor_column >= base_col + 1)
            })
            .await
            .unwrap_or_else(|| panic!("iteration {i}: first 'l' echo never arrived (base {base_row},{base_col})"));

        // All characters visible: cursor is two columns past the baseline.
        let (t_all_seen, _) = match client
            .events
            .iter()
            .find(|(_, e)| matches!(e, Event::TerminalDelta(d) if d.session_id == sid && cursor_row_matches(d, base_row) && d.cursor_column >= base_col + 2))
            .cloned()
        {
            Some(found) => found,
            None => client
                .read_until(Duration::from_secs(5), |e| {
                    matches!(e, Event::TerminalDelta(d) if d.session_id == sid && cursor_row_matches(d, base_row) && d.cursor_column >= base_col + 2)
                })
                .await
                .unwrap_or_else(|| panic!("iteration {i}: 'll' echo never arrived (base {base_row},{base_col})")),
        };

        first_char_ms.push(t_first_seen.saturating_duration_since(t_first).as_secs_f64() * 1000.0);
        all_chars_ms.push(t_all_seen.saturating_duration_since(t_first).as_secs_f64() * 1000.0);
        last_key_to_all_ms.push(t_all_seen.saturating_duration_since(t_second).as_secs_f64() * 1000.0);
    }

    let fv = latency_stats(&first_char_ms);
    let av = latency_stats(&all_chars_ms);
    let lv = latency_stats(&last_key_to_all_ms);
    let rv = latency_stats(&rpc_ms);
    let fmt = |v: (f64, f64, f64, f64, f64)| {
        format!("p50={:.2} p95={:.2} p99={:.2} max={:.2} mean={:.2}", v.0, v.1, v.2, v.3, v.4)
    };
    println!(
        "PERF input_latency: iterations={ITERATIONS} first_key_to_first_visible_ms[{}] first_key_to_all_visible_ms[{}] second_key_to_all_visible_ms[{}] input_rpc_ms[{}]",
        fmt(fv),
        fmt(av),
        fmt(lv),
        fmt(rv)
    );
    // Load-bearing sanity bounds (generous to avoid flaky CI, still catches regressions
    // like a stuck 20ms+ coalescer or hung echo).
    assert!(av.0 < 200.0, "p50 first-key->all-visible {:.2} ms is unexpectedly high", av.0);
    assert!(rv.1 < 100.0, "input RPC p95 {:.2} ms is unexpectedly high", rv.1);

    let _ = client.call(Request::SessionClose { session_id: sid }).await;
    accept_task.abort();
}

/// Compare the default JSON delta stream against the optional shared-memory
/// data plane for a high-throughput burst (1200-line `type` into the visible
/// session). Reports wall time to last output line, delta count, IPC wire bytes
/// and shared-memory payload bytes (Windows only: the SHM transport is
/// Windows-first; other platforms fall back to JSON).
#[cfg(windows)]
#[tokio::test]
#[ignore = "perf acceptance; run scripts/perf/run-input-latency.sh"]
async fn perf_data_plane_json_vs_shm_bulk_output() {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
    use rabby_ipc::data_plane::{ReadError, ShmReader};
    use rabby_ipc::{IpcConnection, IpcListener};
    use rabby_protocol::{ClientSource, Event, Message, Request, Response, Target, TerminalDelta};
    use std::time::Instant;
    use tokio::sync::broadcast;

    struct Client {
        conn: IpcConnection,
        next_id: u64,
        events: Vec<Event>,
    }
    impl Client {
        async fn connect(socket: &str) -> Self {
            Self { conn: IpcConnection::connect(socket).await.unwrap(), next_id: 1, events: Vec::new() }
        }
        async fn call(&mut self, body: Request) -> Response {
            let id = self.next_id;
            self.next_id += 1;
            self.conn.write_message(&Message::Request { id, body }).await.unwrap();
            loop {
                let msg = tokio::time::timeout(Duration::from_secs(10), self.conn.read_message())
                    .await.expect("response timeout").expect("read");
                match msg {
                    Message::Response { id: rid, body } if rid == id => return body,
                    Message::Event(ev) => self.events.push(ev),
                    other => panic!("unexpected: {other:?}"),
                }
            }
        }
        async fn next_event(&mut self, timeout: Duration) -> Option<Event> {
            if !self.events.is_empty() {
                return Some(self.events.remove(0));
            }
            match tokio::time::timeout(timeout, self.conn.read_message()).await {
                Ok(Ok(Message::Event(ev))) => Some(ev),
                _ => None,
            }
        }
    }

    fn delta_text(delta: &TerminalDelta) -> String {
        delta.lines.iter()
            .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
            .collect::<Vec<_>>().join("\n")
    }

    struct ModeResult {
        elapsed_ms: f64,
        deltas: u64,
        ipc_frames: u64,
        ipc_bytes: u64,
        shm_frames: u64,
        shm_bytes: u64,
        shm_fallbacks: u64,
    }

    async fn run_mode(shm: bool, file_arg: &str) -> ModeResult {
        let dir = tempfile::tempdir().unwrap();
        let yaml = "schema_version: 1\nid: local-bulk\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n    args: [\"/Q\"]\n  cwd: \"~\"\n";
        std::fs::write(dir.path().join("local-bulk.yaml"), yaml).unwrap();
        let store = Arc::new(ProfileStore::with_dirs(vec![(
            dir.path().to_path_buf(),
            ProfileScope::Extra,
        )]));
        let supervisor = Arc::new(rabby_session::SessionSupervisor::new());
        let (events, _) = broadcast::channel::<Event>(1024);
        let state = Arc::new(
            crate::rpc::CoreState::new(store, supervisor, events).with_data_plane_shm(shm),
        );
        let socket = format!(
            "pt-core-bulk-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        );
        let listener = IpcListener::bind(&socket).await.unwrap();
        let serve_state = Arc::clone(&state);
        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(conn) => {
                        let st = Arc::clone(&serve_state);
                        tokio::spawn(async move { crate::serve_client(conn, st).await; });
                    }
                    Err(_) => break,
                }
            }
        });
        let mut client = Client::connect(&socket).await;
        assert!(matches!(
            client.call(Request::SystemHello {
                client_name: "perf-bulk".into(),
                client_source: ClientSource::Gui,
                protocol_version: rabby_protocol::PROTOCOL_VERSION,
            }).await,
            Response::Hello { .. }
        ));
        let sid = match client.call(Request::SessionOpen { profile_id: "local-bulk".into(), background: false }).await {
            Response::Session(info) => info.id,
            other => panic!("open: {other:?}"),
        };
        assert!(matches!(client.call(Request::SessionSubscribe { session_id: sid.clone(), last_seq: 0 }).await, Response::Snapshot(_)));
        assert!(matches!(client.call(Request::SessionSetVisible { session_ids: vec![sid.clone()] }).await, Response::Ok));
        // Warmup so the prompt is ready.
        assert!(matches!(
            client.call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode("echo READY\r"),
                source: ClientSource::Gui,
            }).await,
            Response::Ok
        ));
        let wd = Instant::now();
        loop {
            let ev = client.next_event(Duration::from_secs(5)).await.expect("warmup event");
            if let Event::TerminalDelta(d) = &ev {
                if delta_text(d).contains("READY") { break; }
            }
            assert!(wd.elapsed() < Duration::from_secs(8));
        }
        let mut reader = if shm {
            let info = match client.call(Request::DataPlaneAttach { session_id: sid.clone() }).await {
                Response::DataPlane(info) => info,
                other => panic!("attach: {other:?}"),
            };
            Some(ShmReader::open(&info.segment_name, info.slot_count, info.slot_size).expect("open shm"))
        } else {
            None
        };
        tokio::time::sleep(Duration::from_millis(80)).await;
        let before = match client.call(Request::SystemMetrics).await {
            Response::Metrics(m) => m,
            other => panic!("metrics: {other:?}"),
        };
        client.events.clear();
        let started = Instant::now();
        assert!(matches!(
            client.call(Request::SessionInput {
                session_id: sid.clone(),
                target: Target::Session(sid.clone()),
                data_base64: BASE64.encode(format!("type \"{file_arg}\"\r")),
                source: ClientSource::Gui,
            }).await,
            Response::Ok
        ));
        let mut deltas = 0u64;
        let mut done = false;
        while !done {
            let ev = client.next_event(Duration::from_secs(15)).await.expect("bulk output timeout");
            match ev {
                Event::TerminalDelta(d) => {
                    deltas += 1;
                    if delta_text(&d).contains("BULK_END_MARKER") { done = true; }
                }
                Event::TerminalDeltaShm { session_id, seq } => {
                    assert_eq!(session_id, sid);
                    let reader = reader.as_mut().expect("shm reader");
                    let payload = match reader.read(seq) {
                        Ok(p) => p,
                        Err(ReadError::Gap) | Err(ReadError::NotReady) => {
                            // Client fell behind; emulate the GUI fallback and
                            // wait for the resync snapshot instead.
                            panic!("ring gap during perf run at seq {seq}");
                        }
                    };
                    let d: TerminalDelta = serde_json::from_slice(&payload).unwrap();
                    if delta_text(&d).contains("BULK_END_MARKER") { done = true; }
                }
                Event::TerminalResync { .. } => panic!("unexpected resync during bulk perf"),
                _ => {}
            }
        }
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let after = match client.call(Request::SystemMetrics).await {
            Response::Metrics(m) => m,
            other => panic!("metrics: {other:?}"),
        };
        let _ = client.call(Request::SessionClose { session_id: sid }).await;
        drop(reader);
        accept_task.abort();
        ModeResult {
            elapsed_ms,
            deltas,
            ipc_frames: after.frames_sent.saturating_sub(before.frames_sent),
            ipc_bytes: after.bytes_sent.saturating_sub(before.bytes_sent),
            shm_frames: after.shm_frames_sent.saturating_sub(before.shm_frames_sent),
            shm_bytes: after.shm_bytes_sent.saturating_sub(before.shm_bytes_sent),
            shm_fallbacks: after.shm_fallbacks.saturating_sub(before.shm_fallbacks),
        }
    }

    // Build a ~90 KB output file whose last line is a unique marker.
    let bulk_dir = tempfile::tempdir().unwrap();
    let file_path = bulk_dir.path().join("bulk.txt");
    let mut content = String::new();
    for i in 0..1200 {
        content.push_str(&format!("LINE-{i:04}-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\n"));
    }
    content.push_str("BULK_END_MARKER\n");
    std::fs::write(&file_path, &content).unwrap();
    let file_arg = file_path.display().to_string();
    let mut json_runs = Vec::new();
    let mut shm_runs = Vec::new();
    for _ in 0..3 {
        json_runs.push(run_mode(false, &file_arg).await);
        shm_runs.push(run_mode(true, &file_arg).await);
    }
    let median = |values: Vec<f64>| {
        let mut v = values;
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let json_ms = median(json_runs.iter().map(|r| r.elapsed_ms).collect());
    let shm_ms = median(shm_runs.iter().map(|r| r.elapsed_ms).collect());
    let json_ipc_bytes = median(json_runs.iter().map(|r| r.ipc_bytes as f64).collect());
    let shm_ipc_bytes = median(shm_runs.iter().map(|r| r.ipc_bytes as f64).collect());
    let json_frames = median(json_runs.iter().map(|r| r.ipc_frames as f64).collect());
    let shm_frames = median(shm_runs.iter().map(|r| r.ipc_frames as f64).collect());
    let shm_payload_bytes = median(shm_runs.iter().map(|r| r.shm_bytes as f64).collect());
    let shm_delta_frames = median(shm_runs.iter().map(|r| r.shm_frames as f64).collect());
    let json_deltas = median(json_runs.iter().map(|r| r.deltas as f64).collect());
    println!(
        "PERF data_plane_bulk: input_bytes={} json_elapsed_ms={json_ms:.1} shm_elapsed_ms={shm_ms:.1} json_deltas={json_deltas:.0} shm_delta_frames={shm_delta_frames:.0} json_ipc_frames={json_frames:.0} json_ipc_bytes={json_ipc_bytes:.0} shm_ipc_frames={shm_frames:.0} shm_ipc_bytes={shm_ipc_bytes:.0} shm_payload_bytes={shm_payload_bytes:.0}",
        content.len()
    );
    let shm_sample = &shm_runs[0];
    assert_eq!(shm_sample.shm_fallbacks, 0, "shm run must not fall back to JSON");
    assert!(shm_sample.shm_frames > 0, "shm frames must be used");
    assert!(shm_sample.shm_bytes > 0, "shm payload bytes must be counted");
    let json_sample = &json_runs[0];
    assert_eq!(json_sample.shm_frames, 0, "JSON mode must not use shm");
    assert!(json_sample.shm_bytes == 0);
    assert!(shm_ipc_bytes < json_ipc_bytes, "shm must reduce IPC wire bytes for bulk output");
    assert!(median(shm_runs.iter().map(|r| r.shm_fallbacks as f64).collect()) == 0.0);
}
