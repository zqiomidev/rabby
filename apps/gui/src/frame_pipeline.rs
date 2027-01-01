//! GUI P0 frame pipeline: coalesce terminal deltas between UI frames and
//! record frame-time percentiles (docs/02 §5.6).
//!
//! Pure logic (no GPUI types) so it is unit-testable without the `gpu`
//! feature. The UI thread receives decoded `TerminalDelta`s from the IPC
//! worker thread, buffers them, and applies + notifies at most once per
//! refresh interval instead of per delta.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use rabby_protocol::TerminalDelta;

/// Target UI refresh interval (~120 Hz) used to batch incoming deltas.
pub const FRAME_FLUSH_INTERVAL: Duration = Duration::from_millis(8);

/// Leading-edge throttle for the delta coalescer: flush immediately when the
/// last flush is at least `interval` ago (`None`), otherwise schedule the
/// remaining time so a burst still merges into one batch. Isolated keystroke
/// echoes therefore render without the full refresh-interval delay.
pub fn flush_delay(elapsed_since_last_flush: Duration, interval: Duration) -> Option<Duration> {
    if elapsed_since_last_flush >= interval {
        None
    } else {
        Some(interval - elapsed_since_last_flush)
    }
}

/// Whether a coalesced delta flush must request a repaint: only deltas for
/// the active session (or a pending-open -> ready state transition that tab
/// chrome shows) affect the visible UI. Non-active session output must not
/// trigger a full-window repaint (PERF-05).
pub fn delta_flush_requires_repaint(active_changed: bool, non_active_state_changed: bool) -> bool {
    active_changed || non_active_state_changed
}

/// Trailing window used by the status-bar FPS readout.
pub const FPS_WINDOW: Duration = Duration::from_secs(1);

/// Counts rendered frames in a trailing one-second window for the optional
/// status-bar FPS readout (`app.show_fps`). Frames are recorded from the root
/// `Render::render` pass, so the value tracks the real repaint cadence (idle
/// cursor blink reads ~2 FPS; a continuous output stream reads the achieved
/// frame rate). The meter never requests repaints on its own: refreshes
/// piggyback on frames that already happen.
#[derive(Debug, Default)]
pub struct FpsMeter {
    frames: VecDeque<Instant>,
    current: u32,
}

impl FpsMeter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one rendered frame at `now` and return the number of frames
    /// rendered in the trailing [`FPS_WINDOW`] ending at `now`.
    pub fn record_frame(&mut self, now: Instant) -> u32 {
        self.frames.push_back(now);
        while let Some(front) = self.frames.front() {
            if now.saturating_duration_since(*front) >= FPS_WINDOW {
                self.frames.pop_front();
            } else {
                break;
            }
        }
        self.current = self.frames.len().min(u32::MAX as usize) as u32;
        self.current
    }

    /// Most recent FPS reading (frames in the last second at the last render).
    pub fn current(&self) -> u32 {
        self.current
    }
}

/// Max frame-time samples retained for p95/p99 (ring buffer).
pub const MAX_TIMING_SAMPLES: usize = 4096;

/// Hard caps for the pending coalescer queue (PERF-08). Per-session excess
/// drops the oldest deltas (the newest suffix is kept, preserving per-session
/// order); the GUI then detects the seq gap and requests a snapshot resync.
pub const MAX_PENDING_DELTAS_PER_SESSION: usize = 256;
/// Cap across all sessions.
pub const MAX_PENDING_DELTAS_TOTAL: usize = 1024;
/// Approximate payload budget across all pending deltas. A single newest
/// delta is always retained even if it alone exceeds the budget.
pub const MAX_PENDING_BYTES: usize = 8 * 1024 * 1024;

fn delta_estimated_bytes(delta: &TerminalDelta) -> usize {
    let lines = delta.lines.iter().map(|line| {
        let runs: usize = line
            .runs
            .iter()
            .map(|run| 24usize.saturating_add(run.text.len()))
            .sum();
        24usize.saturating_add(runs)
    });
    delta
        .session_id
        .len()
        .saturating_add(128)
        .saturating_add(lines.sum::<usize>())
        .saturating_add(delta.styles.entries.len().saturating_mul(16))
}

/// Buffers incoming deltas per session until the next flush.
#[derive(Debug, Default)]
pub struct FrameCoalescer {
    pending: HashMap<String, VecDeque<TerminalDelta>>,
    order: Vec<String>,
    pending_total: usize,
    pending_bytes: usize,
    deltas_received: u64,
    deltas_flushed: u64,
    batches_flushed: u64,
    merged_batches: u64,
    deltas_dropped: u64,
    overflow_events: u64,
}

impl FrameCoalescer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue a delta for the next flush. Returns true when a flush was not
    /// already pending before this call (caller should schedule one).
    pub fn push(&mut self, delta: TerminalDelta) -> bool {
        let was_empty = self.pending.is_empty();
        self.deltas_received += 1;
        let sid = delta.session_id.clone();
        let delta_bytes = delta_estimated_bytes(&delta);
        if !self.pending.contains_key(&sid) {
            self.order.push(sid.clone());
        }
        let queue = self.pending.entry(sid).or_default();
        queue.push_back(delta);
        self.pending_total += 1;
        self.pending_bytes = self.pending_bytes.saturating_add(delta_bytes);
        let mut overflowed = false;
        while queue.len() > MAX_PENDING_DELTAS_PER_SESSION {
            if let Some(old) = queue.pop_front() {
                self.pending_bytes =
                    self.pending_bytes.saturating_sub(delta_estimated_bytes(&old));
                self.pending_total = self.pending_total.saturating_sub(1);
                self.deltas_dropped += 1;
                overflowed = true;
            }
        }
        while self.pending_total > MAX_PENDING_DELTAS_TOTAL {
            if !self.drop_oldest_pending(false) {
                break;
            }
            overflowed = true;
        }
        while self.pending_bytes > MAX_PENDING_BYTES && self.pending_total > 1 {
            // Prefer stripping older deltas from sessions that still have a
            // newer delta queued, so every session keeps its latest state.
            if !self.drop_oldest_pending(true) {
                break;
            }
            overflowed = true;
        }
        if overflowed {
            self.overflow_events += 1;
        }
        was_empty
    }

    /// Drop one oldest pending delta. With `prefer_multi` sessions holding
    /// more than one delta are drained first; otherwise the oldest session
    /// (in first-arrival order) yields its oldest delta.
    fn drop_oldest_pending(&mut self, prefer_multi: bool) -> bool {
        let find_victim = |pending: &HashMap<String, VecDeque<TerminalDelta>>,
                           order: &[String],
                           min_len: usize| {
            order
                .iter()
                .find(|sid| {
                    pending
                        .get(sid.as_str())
                        .is_some_and(|queue| queue.len() >= min_len)
                })
                .cloned()
        };
        let victim = if prefer_multi {
            find_victim(&self.pending, &self.order, 2)
                .or_else(|| find_victim(&self.pending, &self.order, 1))
        } else {
            find_victim(&self.pending, &self.order, 1)
        };
        let Some(sid) = victim else {
            return false;
        };
        let mut became_empty = false;
        if let Some(queue) = self.pending.get_mut(&sid) {
            if let Some(old) = queue.pop_front() {
                self.pending_bytes =
                    self.pending_bytes.saturating_sub(delta_estimated_bytes(&old));
                self.pending_total = self.pending_total.saturating_sub(1);
                self.deltas_dropped += 1;
            }
            became_empty = queue.is_empty();
        }
        if became_empty {
            self.pending.remove(&sid);
            self.order.retain(|existing| existing != &sid);
        }
        true
    }

    pub fn has_pending(&self) -> bool {
        self.pending_total > 0
    }

    pub fn pending_deltas(&self) -> usize {
        self.pending_total
    }

    pub fn pending_bytes(&self) -> usize {
        self.pending_bytes
    }

    /// Take every queued delta grouped by session (in arrival order).
    /// A session with multiple deltas in one flush counts as one merged batch.
    pub fn drain(&mut self) -> Vec<(String, Vec<TerminalDelta>)> {
        let order = std::mem::take(&mut self.order);
        let mut out = Vec::with_capacity(order.len());
        for sid in order {
            if let Some(deltas) = self.pending.remove(&sid) {
                if deltas.is_empty() {
                    continue;
                }
                let deltas: Vec<TerminalDelta> = deltas.into_iter().collect();
                let bytes: usize = deltas.iter().map(delta_estimated_bytes).sum();
                self.pending_bytes = self.pending_bytes.saturating_sub(bytes);
                self.pending_total = self.pending_total.saturating_sub(deltas.len());
                self.batches_flushed += 1;
                self.deltas_flushed += deltas.len() as u64;
                if deltas.len() > 1 {
                    self.merged_batches += 1;
                }
                out.push((sid, deltas));
            }
        }
        out
    }

    pub fn metrics(&self) -> CoalescerMetrics {
        CoalescerMetrics {
            deltas_received: self.deltas_received,
            deltas_flushed: self.deltas_flushed,
            batches_flushed: self.batches_flushed,
            merged_batches: self.merged_batches,
            deltas_dropped: self.deltas_dropped,
            overflow_events: self.overflow_events,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CoalescerMetrics {
    pub deltas_received: u64,
    pub deltas_flushed: u64,
    pub batches_flushed: u64,
    pub merged_batches: u64,
    /// Deltas dropped from pending queues by the hard caps/byte budget.
    pub deltas_dropped: u64,
    /// Push calls that had to drop at least one pending delta.
    pub overflow_events: u64,
}

impl CoalescerMetrics {
    /// Fraction of queued deltas that were merged into a multi-delta batch
    /// (0.0 = one delta per flush, approaching 1.0 = many deltas per flush).
    pub fn merge_ratio(&self) -> f64 {
        if self.deltas_flushed == 0 {
            return 0.0;
        }
        1.0 - (self.batches_flushed as f64 / self.deltas_flushed as f64)
    }
}

/// Ring buffer of frame timings (milliseconds) with percentile queries.
#[derive(Debug, Default)]
pub struct FrameTiming {
    samples: VecDeque<f64>,
    total_frames: u64,
}

impl FrameTiming {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_ms(&mut self, ms: f64) {
        self.total_frames += 1;
        if self.samples.len() >= MAX_TIMING_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(ms.max(0.0));
    }

    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub fn percentile_ms(&self, percentile: f64) -> f64 {
        percentile_of(self.samples.iter().copied(), percentile)
    }

    pub fn p50_ms(&self) -> f64 {
        self.percentile_ms(50.0)
    }

    pub fn p95_ms(&self) -> f64 {
        self.percentile_ms(95.0)
    }

    pub fn p99_ms(&self) -> f64 {
        self.percentile_ms(99.0)
    }

    pub fn mean_ms(&self) -> f64 {
        if self.samples.is_empty() {
            return 0.0;
        }
        self.samples.iter().sum::<f64>() / self.samples.len() as f64
    }
}

/// Nearest-rank percentile over unsorted samples (returns 0.0 when empty).
pub fn percentile_of(samples: impl IntoIterator<Item = f64>, percentile: f64) -> f64 {
    let mut values: Vec<f64> = samples.into_iter().collect();
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let p = percentile.clamp(0.0, 100.0) / 100.0;
    let rank = ((p * values.len() as f64).ceil() as usize).clamp(1, values.len());
    values[rank - 1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::{GlyphRun, LineDelta};
    use rabby_terminal_render::TerminalGrid;
    use std::time::Instant;

    fn delta(session: &str, seq: u64) -> TerminalDelta {
        TerminalDelta {
            history_len: 0,
            session_id: session.into(),
            seq,
            revision: 1,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun { column: 0, text: format!("{seq}"), style: 0 }],
            }],
            cursor_row: 0,
            cursor_column: 1,
            modes: Default::default(),
            styles: Default::default(),
        }
    }

    #[test]
    fn coalesces_multiple_deltas_per_session_and_reports_merge_ratio() {
        let mut c = FrameCoalescer::new();
        assert!(c.push(delta("a", 1)), "first delta schedules a flush");
        assert!(!c.push(delta("a", 2)), "already scheduled");
        assert!(!c.push(delta("b", 1)));
        assert!(!c.push(delta("a", 3)));
        assert_eq!(c.pending_deltas(), 4);

        let drained = c.drain();
        assert_eq!(drained.len(), 2, "two sessions in arrival order");
        assert_eq!(drained[0].0, "a");
        let a_seqs: Vec<u64> = drained[0].1.iter().map(|d| d.seq).collect();
        assert_eq!(a_seqs, vec![1, 2, 3], "delta order per session preserved");
        assert_eq!(drained[1].0, "b");
        assert!(!c.has_pending());

        let metrics = c.metrics();
        assert_eq!(metrics.deltas_received, 4);
        assert_eq!(metrics.deltas_flushed, 4);
        assert_eq!(metrics.batches_flushed, 2);
        assert_eq!(metrics.merged_batches, 1, "session a had 3 deltas in one batch");
        // 4 deltas -> 2 batches: half were merged away.
        assert!((metrics.merge_ratio() - 0.5).abs() < 1e-9);

        // A second flush after the buffer emptied schedules again.
        assert!(c.push(delta("a", 4)));
        assert_eq!(c.drain().len(), 1);
        assert_eq!(c.metrics().batches_flushed, 3);
    }

    #[test]
    fn pending_queue_caps_drop_oldest_deltas_and_keep_newest_suffix_in_order() {
        // Per-session cap: oldest deltas are dropped, newest suffix remains
        // ordered so the GUI observes a seq gap and requests a resync snapshot.
        let mut c = FrameCoalescer::new();
        let extra = 5usize;
        for seq in 1..=(MAX_PENDING_DELTAS_PER_SESSION + extra) as u64 {
            c.push(delta("a", seq));
        }
        assert_eq!(c.pending_deltas(), MAX_PENDING_DELTAS_PER_SESSION);
        let metrics = c.metrics();
        assert_eq!(metrics.deltas_dropped, extra as u64);
        assert_eq!(metrics.overflow_events, extra as u64);
        let drained = c.drain();
        assert_eq!(drained.len(), 1);
        let seqs: Vec<u64> = drained[0].1.iter().map(|d| d.seq).collect();
        assert_eq!(seqs.first().copied(), Some(extra as u64 + 1), "oldest dropped → resync gap");
        assert_eq!(seqs.last().copied(), Some((MAX_PENDING_DELTAS_PER_SESSION + extra) as u64));
        assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "newest suffix order preserved");
        assert!(!c.has_pending());
        assert_eq!(c.pending_bytes(), 0);

        // Global byte budget: keeps the latest state and drains older pending
        // deltas first rather than exceeding the cap.
        let mut big = FrameCoalescer::new();
        let text = "x".repeat(3 * 1024 * 1024);
        for seq in 1..=3u64 {
            let mut d = delta("big", seq);
            d.lines[0].runs[0].text = format!("{seq}:{text}");
            big.push(d);
        }
        assert!(big.pending_bytes() <= MAX_PENDING_BYTES);
        assert!(big.has_pending());
        let metrics = big.metrics();
        assert_eq!(metrics.deltas_dropped, 1);
        assert_eq!(metrics.overflow_events, 1);
        let drained = big.drain();
        let seqs: Vec<u64> = drained[0].1.iter().map(|d| d.seq).collect();
        assert_eq!(seqs, vec![2, 3], "newest delta kept, order preserved");
        assert_eq!(big.pending_bytes(), 0);
    }

    #[test]
    fn leading_edge_flush_delay_flushes_immediately_when_idle_and_waits_in_burst() {
        let interval = Duration::from_millis(8);
        assert_eq!(flush_delay(Duration::from_millis(8), interval), None);
        assert_eq!(flush_delay(Duration::from_millis(20), interval), None);
        assert_eq!(
            flush_delay(Duration::from_millis(0), interval),
            Some(Duration::from_millis(8))
        );
        assert_eq!(
            flush_delay(Duration::from_millis(3), interval),
            Some(Duration::from_millis(5))
        );
    }

    #[test]
    fn no_merge_ratio_is_zero_when_batches_match_deltas() {
        let mut c = FrameCoalescer::new();
        c.push(delta("a", 1));
        c.drain();
        c.push(delta("a", 2));
        c.drain();
        let m = c.metrics();
        assert_eq!(m.merged_batches, 0);
        assert_eq!(m.merge_ratio(), 0.0);
    }

    #[test]
    fn frame_timing_ring_buffer_and_percentiles() {
        let mut timing = FrameTiming::new();
        assert_eq!(timing.p95_ms(), 0.0);
        for i in 1..=100 {
            timing.record_ms(i as f64);
        }
        assert_eq!(timing.sample_count(), 100);
        assert_eq!(timing.total_frames(), 100);
        assert_eq!(timing.p50_ms(), 50.0);
        assert_eq!(timing.p95_ms(), 95.0);
        assert_eq!(timing.p99_ms(), 99.0);
        assert!((timing.mean_ms() - 50.5).abs() < 1e-9);

        // Ring buffer caps stored samples but keeps the total frame count.
        let mut capped = FrameTiming::new();
        for i in 0..(MAX_TIMING_SAMPLES + 25) {
            capped.record_ms(i as f64);
        }
        assert_eq!(capped.sample_count(), MAX_TIMING_SAMPLES);
        assert_eq!(capped.total_frames() as usize, MAX_TIMING_SAMPLES + 25);
        assert!(capped.p95_ms() > 3800.0, "window holds the newest samples");
    }

    #[test]
    fn fps_meter_counts_frames_in_trailing_second_window() {
        let start = Instant::now();
        let mut meter = FpsMeter::new();
        assert_eq!(meter.current(), 0);
        // 60 frames over the first second.
        for i in 0..60 {
            meter.record_frame(start + Duration::from_millis(i * 16));
        }
        assert_eq!(meter.current(), 60);
        // After a >1s gap only the new frame is inside the window.
        let later = start + Duration::from_secs(3);
        assert_eq!(meter.record_frame(later), 1);
        // Idle cursor blink: 2 frames/second.
        assert_eq!(meter.record_frame(later + Duration::from_millis(500)), 2);
        assert_eq!(meter.record_frame(later + Duration::from_millis(1000)), 2);
        assert_eq!(meter.record_frame(later + Duration::from_millis(1500)), 2);
    }

    #[test]
    fn delta_flush_only_repaints_when_visible_ui_changed() {
        assert!(!delta_flush_requires_repaint(false, false), "non-active delta must not repaint");
        assert!(delta_flush_requires_repaint(true, false), "active session delta repaints");
        assert!(delta_flush_requires_repaint(false, true), "pending-open transition repaints");
        assert!(delta_flush_requires_repaint(true, true));
    }

    #[test]
    fn percentile_of_handles_small_and_unsorted_inputs() {
        assert_eq!(percentile_of(Vec::<f64>::new(), 95.0), 0.0);
        assert_eq!(percentile_of([42.0], 95.0), 42.0);
        assert_eq!(percentile_of([10.0, 1.0, 5.0, 3.0], 50.0), 3.0);
        assert_eq!(percentile_of([10.0, 1.0, 5.0, 3.0], 100.0), 10.0);
        assert_eq!(percentile_of([10.0, 1.0, 5.0, 3.0], 95.0), 10.0);
    }

    /// 100k lines of scrolling output must render at >= 60 fps with p95 frame
    /// time <= 16 ms. Measures apply + frame build per coalesced
    /// UI frame (4 deltas/frame, matching 120 Hz batching of full-speed output).
    #[test]
    #[ignore = "perf acceptance; run scripts/perf/run-ipc-p0.sh"]
    fn perf_gui_scroll_100k_lines_frame_p95() {
        const COLS: u16 = 80;
        const ROWS: u16 = 24;
        const TOTAL_LINES: u64 = 100_000;
        const DELTAS_PER_FRAME: usize = 4;

        let mut grid = TerminalGrid::new(COLS, ROWS);
        let rows_lines = |seq: u64| -> Vec<LineDelta> {
            (0..ROWS)
                .map(|row| LineDelta {
                    row,
                    runs: vec![GlyphRun {
                        column: 0,
                        // Long-ish line (~60 cols) similar to real shell output.
                        text: format!("line-{seq}-{row}-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ"),
                        style: 0,
                    }],
                })
                .collect()
        };
        let mut snapshot = rabby_protocol::TerminalSnapshot {
            session_id: "perf".into(),
            seq: 1,
            revision: 1,
            cols: COLS,
            rows: ROWS,
            lines: rows_lines(1),
            cursor_row: ROWS - 1,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        };
        snapshot.seq = 1;
        grid.apply_snapshot(&snapshot).unwrap();
        let template = TerminalDelta {
            history_len: 0,
            session_id: "perf".into(),
            seq: 2,
            revision: 1,
            lines: rows_lines(2),
            cursor_row: ROWS - 1,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        };

        let mut coalescer = FrameCoalescer::new();
        let mut timing = FrameTiming::new();
        let mut seq = 2u64;
        let mut pending = 0usize;
        let started = Instant::now();
        for line in 0..TOTAL_LINES {
            let mut delta = template.clone();
            delta.seq = seq;
            seq += 1;
            delta.lines[0].runs[0].text = format!("line-{line}");
            coalescer.push(delta);
            pending += 1;
            if pending == DELTAS_PER_FRAME || line + 1 == TOTAL_LINES {
                let frame_start = Instant::now();
                for (_, deltas) in coalescer.drain() {
                    for d in &deltas {
                        grid.apply_delta(d).unwrap();
                    }
                }
                let frame = grid.frame();
                assert_eq!(frame.lines.len(), ROWS as usize);
                timing.record_ms(frame_start.elapsed().as_secs_f64() * 1000.0);
                pending = 0;
            }
        }
        let elapsed = started.elapsed();
        let total_frames = timing.total_frames();
        let effective_fps = total_frames as f64 / elapsed.as_secs_f64();
        let metrics = coalescer.metrics();
        let build = grid.frame_build_stats();
        println!(
            "PERF gui_scroll_100k: lines={TOTAL_LINES} frames={total_frames} elapsed_ms={:.1} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} mean_ms={:.3} effective_fps={effective_fps:.0} merge_ratio={:.3} rows_rebuilt={} rows_reused={}",
            elapsed.as_secs_f64() * 1000.0,
            timing.p50_ms(),
            timing.p95_ms(),
            timing.p99_ms(),
            timing.mean_ms(),
            metrics.merge_ratio(),
            build.rows_rebuilt,
            build.rows_reused
        );
        assert_eq!(metrics.deltas_received, TOTAL_LINES);
        assert!((metrics.merge_ratio() - 0.75).abs() < 1e-6, "4 deltas/frame => 0.75");
        assert!(timing.p95_ms() <= 16.0, "p95 frame time {} ms > 16 ms", timing.p95_ms());
        assert!(effective_fps >= 60.0, "effective fps {effective_fps:.1} < 60");
        // Full-row deltas legitimately rebuild every row; frame cache is still
        // exercised for cursor-only/dirty-row updates in unit tests.
        assert!(build.rows_rebuilt >= TOTAL_LINES);
    }
}
