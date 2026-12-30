//! Core transport / delta-pipeline counters (`system.metrics`, docs/02 §5.6).
//!
//! Metrics are safe to expose: they only count frame bytes, timings and
//! drop/resync counters, never terminal contents or secrets.

use std::sync::atomic::{AtomicU64, Ordering};

use rabby_ipc::FrameStats;
use rabby_protocol::{CoreMetrics, Event, Message};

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
    }

    pub fn record_sent(&self, stats: FrameStats, msg: &Message) {
        add(&self.frames_sent, 1);
        add(&self.bytes_sent, stats.bytes as u64);
        add(&self.serialize_nanos_total, stats.encode_nanos);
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

    /// Count one shared-memory publish failure that fell back to JSON/resync.
    pub fn record_shm_fallback(&self) {
        add(&self.shm_fallbacks, 1);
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
}
