//! Core transport / delta-pipeline counters (`system.metrics`, docs/02 §5.6).
//!
//! Metrics are safe to expose: they only count frame bytes, timings and
//! drop/resync counters, never terminal contents or secrets.

use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Mutex,
};

use rabby_ipc::FrameStats;
use rabby_protocol::{CoreMetrics, Event, Message};

/// Number of recent frame latency samples kept for rolling percentiles.
const LATENCY_WINDOW: usize = 1024;

/// Bounded rolling latency histogram (nanoseconds -> microsecond percentiles).
#[derive(Debug, Default)]
struct LatencyWindow {
    samples: VecDeque<u64>,
    scratch: Vec<u64>,
}

impl LatencyWindow {
    fn push(&mut self, nanos: u64) {
        if self.samples.len() >= LATENCY_WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(nanos);
    }

    /// Return rolling (p50, p95, p99) in microseconds, rounded up.
    fn percentiles_us(&mut self) -> (u64, u64, u64) {
        if self.samples.is_empty() {
            return (0, 0, 0);
        }
        self.scratch.clear();
        self.scratch.extend(&self.samples);
        self.scratch.sort_unstable();
        let pick = |q: f64| -> u64 {
            let idx = ((self.scratch.len() - 1) as f64 * q).round() as usize;
            self.scratch[idx].div_ceil(1000)
        };
        (pick(0.50), pick(0.95), pick(0.99))
    }
}

#[derive(Debug, Default)]
pub struct MetricsStore {
    frames_sent: AtomicU64,
    bytes_sent: AtomicU64,
    frames_received: AtomicU64,
    bytes_received: AtomicU64,
    serialize_nanos_total: AtomicU64,
    deserialize_nanos_total: AtomicU64,
    deltas_sent: AtomicU64,
    deltas_dropped: AtomicU64,
    deltas_coalesced: AtomicU64,
    resyncs: AtomicU64,
    snapshot_slices: AtomicU64,
    connected_clients: AtomicU64,
    shm_frames_sent: AtomicU64,
    shm_bytes_sent: AtomicU64,
    shm_fallbacks: AtomicU64,
    hook_subscriptions: AtomicU64,
    hook_events_delivered: AtomicU64,
    hook_events_dropped: AtomicU64,
    hook_events_failed: AtomicU64,
    encode_latency: Mutex<LatencyWindow>,
    decode_latency: Mutex<LatencyWindow>,
    outbox_delta_queue_depth: AtomicU64,
    outbox_delta_queue_max: AtomicU64,
    shm_fallback_too_large: AtomicU64,
    shm_fallback_full: AtomicU64,
}

fn add(atom: &AtomicU64, value: u64) {
    let _ = atom.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
        Some(cur.saturating_add(value))
    });
}

impl MetricsStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn client_connected(&self) {
        add(&self.connected_clients, 1);
    }

    pub fn client_disconnected(&self) {
        let _ = self
            .connected_clients
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(1))
            });
    }

    pub fn record_received(&self, stats: FrameStats) {
        add(&self.frames_received, 1);
        add(&self.bytes_received, stats.bytes as u64);
        add(&self.deserialize_nanos_total, stats.decode_nanos);
        if let Ok(mut window) = self.decode_latency.lock() {
            window.push(stats.decode_nanos);
        }
    }

    pub fn record_sent(&self, stats: FrameStats, msg: &Message) {
        add(&self.frames_sent, 1);
        add(&self.bytes_sent, stats.bytes as u64);
        add(&self.serialize_nanos_total, stats.encode_nanos);
        if let Ok(mut window) = self.encode_latency.lock() {
            window.push(stats.encode_nanos);
        }
        match msg {
            Message::Event(Event::TerminalDelta(_)) => add(&self.deltas_sent, 1),
            Message::Event(Event::TerminalResync { .. }) => add(&self.resyncs, 1),
            Message::Event(Event::TerminalDeltaShm { .. }) => add(&self.shm_frames_sent, 1),
            Message::Response { body: rabby_protocol::Response::SnapshotSlice(_), .. } => {
                add(&self.snapshot_slices, 1)
            }
            _ => {}
        }
    }

    pub fn record_dropped(&self, deltas: u64, coalesced: u64) {
        add(&self.deltas_dropped, deltas);
        add(&self.deltas_coalesced, coalesced);
    }

    /// Count one delta payload transported through the shared-memory ring.
    pub fn record_shm_sent(&self, bytes: usize) {
        add(&self.shm_bytes_sent, bytes as u64);
    }

    /// Count one shared-memory publish failure that fell back to JSON/resync,
    /// decomposed by reason (`TooLarge` vs `Full`).
    pub fn record_shm_fallback(&self, too_large: bool) {
        add(&self.shm_fallbacks, 1);
        if too_large {
            add(&self.shm_fallback_too_large, 1);
        } else {
            add(&self.shm_fallback_full, 1);
        }
    }

    /// Record current and peak per-client bounded delta queue depth.
    pub fn record_outbox_depth(&self, depth: u64) {
        self.outbox_delta_queue_depth.store(depth, Ordering::Relaxed);
        let _ = self
            .outbox_delta_queue_max
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.max(depth))
            });
    }

    pub fn hook_subscribed(&self) {
        add(&self.hook_subscriptions, 1);
    }

    pub fn hook_unsubscribed(&self) {
        let _ = self
            .hook_subscriptions
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(1))
            });
    }

    pub fn hook_delivered(&self) {
        add(&self.hook_events_delivered, 1);
    }

    pub fn hook_dropped(&self, count: u64) {
        add(&self.hook_events_dropped, count);
    }

    pub fn hook_failed(&self) {
        add(&self.hook_events_failed, 1);
    }

    pub fn snapshot(&self) -> CoreMetrics {
        let (encode_p50_us, encode_p95_us, encode_p99_us) = self
            .encode_latency
            .lock()
            .map(|mut w| w.percentiles_us())
            .unwrap_or((0, 0, 0));
        let (decode_p50_us, decode_p95_us, decode_p99_us) = self
            .decode_latency
            .lock()
            .map(|mut w| w.percentiles_us())
            .unwrap_or((0, 0, 0));
        CoreMetrics {
            frames_sent: self.frames_sent.load(Ordering::Relaxed),
            bytes_sent: self.bytes_sent.load(Ordering::Relaxed),
            frames_received: self.frames_received.load(Ordering::Relaxed),
            bytes_received: self.bytes_received.load(Ordering::Relaxed),
            serialize_nanos_total: self.serialize_nanos_total.load(Ordering::Relaxed),
            deserialize_nanos_total: self.deserialize_nanos_total.load(Ordering::Relaxed),
            deltas_sent: self.deltas_sent.load(Ordering::Relaxed),
            deltas_dropped: self.deltas_dropped.load(Ordering::Relaxed),
            deltas_coalesced: self.deltas_coalesced.load(Ordering::Relaxed),
            resyncs: self.resyncs.load(Ordering::Relaxed),
            snapshot_slices: self.snapshot_slices.load(Ordering::Relaxed),
            connected_clients: self.connected_clients.load(Ordering::Relaxed),
            rss_bytes: current_rss_bytes(),
            shm_frames_sent: self.shm_frames_sent.load(Ordering::Relaxed),
            shm_bytes_sent: self.shm_bytes_sent.load(Ordering::Relaxed),
            shm_fallbacks: self.shm_fallbacks.load(Ordering::Relaxed),
            hook_subscriptions: self.hook_subscriptions.load(Ordering::Relaxed),
            hook_events_delivered: self.hook_events_delivered.load(Ordering::Relaxed),
            hook_events_dropped: self.hook_events_dropped.load(Ordering::Relaxed),
            hook_events_failed: self.hook_events_failed.load(Ordering::Relaxed),
            encode_p50_us,
            encode_p95_us,
            encode_p99_us,
            decode_p50_us,
            decode_p95_us,
            decode_p99_us,
            outbox_delta_queue_depth: self.outbox_delta_queue_depth.load(Ordering::Relaxed),
            outbox_delta_queue_max: self.outbox_delta_queue_max.load(Ordering::Relaxed),
            shm_fallback_too_large: self.shm_fallback_too_large.load(Ordering::Relaxed),
            shm_fallback_full: self.shm_fallback_full.load(Ordering::Relaxed),
        }
    }
}

/// Resident set size of the current process in bytes, when the platform
/// exposes it without extra dependencies beyond what Core already links.
pub fn current_rss_bytes() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
        if ok != 0 {
            return Some(counters.WorkingSetSize as u64);
        }
        None
    }
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages * 4096)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::{GlyphRun, LineDelta, TerminalDelta, TerminalSnapshotSlice};

    fn delta(seq: u64) -> TerminalDelta {
        TerminalDelta {
            history_len: 0,
            session_id: "s1".into(),
            seq,
            revision: 1,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun { column: 0, text: "hi".into(), style: 0 }],
            }],
            cursor_row: 0,
            cursor_column: 2,
            modes: Default::default(),
            styles: Default::default(),
        }
    }

    #[test]
    fn records_transport_and_delta_counters() {
        let m = MetricsStore::new();
        m.client_connected();
        m.client_connected();
        m.client_disconnected();
        m.record_received(FrameStats { bytes: 100, encode_nanos: 0, decode_nanos: 7 });
        m.record_sent(
            FrameStats { bytes: 50, encode_nanos: 3, decode_nanos: 0 },
            &Message::Event(Event::TerminalDelta(delta(1))),
        );
        m.record_sent(
            FrameStats { bytes: 20, encode_nanos: 1, decode_nanos: 0 },
            &Message::Event(Event::TerminalResync { session_id: "s1".into(), latest_seq: 3 }),
        );
        m.record_sent(
            FrameStats { bytes: 30, encode_nanos: 2, decode_nanos: 0 },
            &Message::Response {
                id: 1,
                body: rabby_protocol::Response::SnapshotSlice(TerminalSnapshotSlice {
                    session_id: "s1".into(),
                    seq: 1,
                    revision: 1,
                    cols: 4,
                    rows: 2,
                    start_row: 0,
                    total_rows: 2,
                    lines: vec![],
                    cursor_row: 0,
                    cursor_column: 0,
                    modes: Default::default(),
                    styles: Default::default(),
                    done: true,
                }),
            },
        );
        m.record_dropped(3, 2);
        let snap = m.snapshot();
        assert_eq!(snap.connected_clients, 1);
        assert_eq!(snap.frames_received, 1);
        assert_eq!(snap.bytes_received, 100);
        assert_eq!(snap.deserialize_nanos_total, 7);
        assert_eq!(snap.frames_sent, 3);
        assert_eq!(snap.bytes_sent, 100);
        assert_eq!(snap.serialize_nanos_total, 6);
        assert_eq!(snap.deltas_sent, 1);
        assert_eq!(snap.resyncs, 1);
        assert_eq!(snap.snapshot_slices, 1);
        assert_eq!(snap.deltas_dropped, 3);
        assert_eq!(snap.deltas_coalesced, 2);
    }

    #[test]
    fn rolling_percentiles_and_queue_depth_observability() {
        let m = MetricsStore::new();
        // 100 samples: 1_000_000 ns (1 ms) for 50, 2_000_000 for 30, 5_000_000 for 20.
        for i in 0..100 {
            let nanos = match i {
                0..=49 => 1_000_000,
                50..=79 => 2_000_000,
                _ => 5_000_000,
            };
            m.record_sent(
                FrameStats { bytes: 10, encode_nanos: nanos, decode_nanos: 0 },
                &Message::Event(Event::TerminalDelta(delta(1))),
            );
        }
        m.record_received(FrameStats { bytes: 10, encode_nanos: 0, decode_nanos: 3_000_000 });
        m.record_outbox_depth(7);
        m.record_outbox_depth(3);
        m.record_shm_fallback(true);
        m.record_shm_fallback(false);

        let snap = m.snapshot();
        // 50 samples at 1 ms (indices 0..50), 30 at 2 ms (50..80), 20 at 5 ms
        // (80..100); nearest-rank on 99 * q rounds p50 to index 50 = 2000 us.
        assert_eq!((snap.encode_p50_us, snap.encode_p95_us, snap.encode_p99_us), (2000, 5000, 5000));
        assert_eq!((snap.decode_p50_us, snap.decode_p95_us, snap.decode_p99_us), (3000, 3000, 3000));
        assert_eq!(snap.outbox_delta_queue_depth, 3);
        assert_eq!(snap.outbox_delta_queue_max, 7);
        assert_eq!(snap.shm_fallbacks, 2);
        assert_eq!(snap.shm_fallback_too_large, 1);
        assert_eq!(snap.shm_fallback_full, 1);
    }
}
