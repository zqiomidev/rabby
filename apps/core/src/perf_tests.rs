//! Performance acceptance measurements (`scripts/perf/run-perf.sh`).
//!
//! These tests are `#[ignore]` so the normal `cargo test --workspace` run stays
//! fast; the perf script runs them explicitly and prints the measured numbers.
//! Targets follow `docs/11-roadmap-risks.md` §8.

use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

use dotterm_profile_store::{ProfileScope, ProfileStore};

fn write_terminal_profile(dir: &std::path::Path, index: usize) {
    let yaml = format!(
        "schema_version: 1\nid: perf-{index:03}\nkind: terminal\nname: Perf {index}\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n  cwd: \"~\"\n"
    );
    std::fs::write(dir.join(format!("perf-{index:03}.yaml")), yaml).unwrap();
}

/// 100 Profiles full Registry load <= 500 ms (docs/11 §8).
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

/// Hot update (external file change -> Registry update) <= 300 ms (docs/11 §8).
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
/// Run with: cargo test -p dotterm-core --bin dotterm-core perf_ipc_p0 -- --ignored --nocapture
#[tokio::test]
#[ignore = "perf acceptance; run scripts/perf/run-ipc-p0.sh"]
async fn perf_ipc_p0_delta_metrics_and_backpressure() {
    use dotterm_ipc::{read_frame_async_stats, write_frame_async_stats};
    use dotterm_protocol::{
        Event, GlyphRun, LineDelta, Message, TerminalDelta, TerminalSnapshot, TerminalSnapshotSlice,
        StyleTableUpdate,
    };
    use std::collections::HashSet;
    use crate::metrics::MetricsStore;
    use crate::outbox::{ClientOutbox, DEFAULT_DELTA_QUEUE_CAPACITY};

    let make_delta = |seq: u64, session: &str| TerminalDelta {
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
        hidden_outbox.push_event(Event::TerminalDelta(make_delta(seq, "s-hidden")), Some(&visible));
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
