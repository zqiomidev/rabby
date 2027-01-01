//! Per-client bounded latest-state outbox (docs/02 §5.6 P0).
//!
//! Core never blocks a Session Actor or the global event broadcast on a slow
//! client: each connection owns a small bounded delta queue. When the queue is
//! full, intermediate deltas are dropped, a single `terminal.resync` marker is
//! queued for the affected session, and the client recovers via
//! `session.snapshot`. Counters are recorded in [`MetricsStore`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use rabby_protocol::{Event, Message, TerminalDelta};
use tokio::sync::Notify;

use crate::metrics::MetricsStore;

/// Default per-client bounded delta queue capacity.
pub const DEFAULT_DELTA_QUEUE_CAPACITY: usize = 32;
/// Bounded per-client hook event queue capacity (docs/10 §7.2): overflow drops
/// events and the hook dispatcher emits `hook.dropped` via the control queue.
pub const DEFAULT_HOOK_QUEUE_CAPACITY: usize = 64;
/// Soft cap for the control queue (responses + non-delta events). Exceeding it
/// evicts the oldest droppable event rather than growing without bound.
pub const DEFAULT_CONTROL_QUEUE_CAPACITY: usize = 512;
/// Hard cap reached only when every queued control message is a response or a
/// critical event; the connection is closed so the client reconnects instead of
/// letting memory grow unbounded.
pub const MAX_CONTROL_QUEUE_CAPACITY: usize = 1024;

/// Whether a control message may be dropped without breaking RPC or state
/// recovery. Responses and shutdown/resync markers must never be discarded.
fn is_droppable_control(msg: &Message) -> bool {
    match msg {
        Message::Response { .. } => false,
        Message::Event(Event::CoreShutdown | Event::TerminalResync { .. }) => false,
        Message::Event(_) | Message::Request { .. } => true,
    }
}

#[derive(Debug)]
struct OutboxState {
    /// Responses and non-delta events (bounded; see `push_control`).
    control: VecDeque<Message>,
    control_capacity: usize,
    /// Observe-only hook events (bounded; overflow reported as `hook.dropped`).
    hooks: VecDeque<Event>,
    hook_capacity: usize,
    /// Pending `terminal.resync` markers keyed by session id -> latest seq.
    resyncs: VecDeque<(String, u64)>,
    resync_index: HashMap<String, u64>,
    /// Bounded latest-state delta queue.
    deltas: VecDeque<TerminalDelta>,
    capacity: usize,
    closed: bool,
}

impl OutboxState {
    fn queue_resync(&mut self, session_id: &str, latest_seq: u64) {
        if let Some(existing) = self.resync_index.get(session_id).copied() {
            let seq = existing.max(latest_seq);
            if let Some(slot) = self.resyncs.iter_mut().find(|(id, _)| id == session_id) {
                slot.1 = seq;
            }
            self.resync_index.insert(session_id.to_string(), seq);
            return;
        }
        self.resyncs.push_back((session_id.to_string(), latest_seq));
        self.resync_index.insert(session_id.to_string(), latest_seq);
    }

    fn pop_next(&mut self) -> Option<Message> {
        if let Some(msg) = self.control.pop_front() {
            return Some(msg);
        }
        if let Some(event) = self.hooks.pop_front() {
            return Some(Message::Event(event));
        }
        if let Some((session_id, latest_seq)) = self.resyncs.pop_front() {
            self.resync_index.remove(&session_id);
            return Some(Message::Event(Event::TerminalResync { session_id, latest_seq }));
        }
        if let Some(delta) = self.deltas.pop_front() {
            return Some(Message::Event(Event::TerminalDelta(delta)));
        }
        None
    }
}

pub struct ClientOutbox {
    state: Mutex<OutboxState>,
    notify: Notify,
    metrics: std::sync::Arc<MetricsStore>,
    /// Count of control events evicted or rejected due to the bounded queue.
    control_dropped: std::sync::atomic::AtomicU64,
}

impl ClientOutbox {
    pub fn new(capacity: usize, metrics: std::sync::Arc<MetricsStore>) -> Self {
        Self {
            state: Mutex::new(OutboxState {
                control: VecDeque::new(),
                control_capacity: DEFAULT_CONTROL_QUEUE_CAPACITY,
                hooks: VecDeque::new(),
                hook_capacity: DEFAULT_HOOK_QUEUE_CAPACITY,
                resyncs: VecDeque::new(),
                resync_index: HashMap::new(),
                deltas: VecDeque::new(),
                capacity: capacity.max(1),
                closed: false,
            }),
            notify: Notify::new(),
            metrics,
            control_dropped: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Override the bounded hook queue capacity (tests / diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn with_hook_capacity(self, capacity: usize) -> Self {
        self.state.lock().expect("outbox lock").hook_capacity = capacity.max(1);
        self
    }

    /// Override the bounded control queue capacity (tests / diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn with_control_capacity(self, capacity: usize) -> Self {
        self.state.lock().expect("outbox lock").control_capacity = capacity.max(1);
        self
    }

    /// Number of control events evicted or rejected by the bounded queue.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn control_dropped(&self) -> u64 {
        self.control_dropped
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Queue an observe-only hook event into the bounded hook queue. Returns
    /// `false` when the queue is full or closed (the caller records the drop
    /// and reports `hook.dropped`); Core never blocks on a slow subscriber.
    pub fn push_hook(&self, event: Event) -> bool {
        let mut state = self.state.lock().expect("outbox lock");
        if state.closed || state.hooks.len() >= state.hook_capacity {
            return false;
        }
        state.hooks.push_back(event);
        drop(state);
        self.notify.notify_one();
        true
    }

    /// Queue a response or non-delta event with a bounded capacity.
    ///
    /// Overflow evicts the oldest droppable control event (keeping responses
    /// and shutdown/resync markers intact). When only responses/critical events
    /// remain and the hard cap is reached, the outbox closes so the slow client
    /// reconnects instead of accumulating unbounded memory.
    pub fn push_control(&self, msg: Message) {
        let mut state = self.state.lock().expect("outbox lock");
        if state.closed {
            return;
        }
        if state.control.len() >= state.control_capacity {
            if let Some(idx) = state.control.iter().position(is_droppable_control) {
                state.control.remove(idx);
                self.control_dropped
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                tracing::debug!(
                    dropped = self.control_dropped(),
                    capacity = state.control_capacity,
                    "control queue overflow: evicted oldest droppable event"
                );
            } else {
                let hard_cap = state
                    .control_capacity
                    .saturating_mul(2)
                    .min(MAX_CONTROL_QUEUE_CAPACITY.max(state.control_capacity));
                if state.control.len() >= hard_cap {
                    state.closed = true;
                    self.control_dropped
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    tracing::warn!(
                        pending = state.control.len(),
                        "control queue hard limit exceeded with only critical messages; closing slow client"
                    );
                    drop(state);
                    self.notify.notify_waiters();
                    return;
                }
            }
        }
        state.control.push_back(msg);
        drop(state);
        self.notify.notify_one();
    }

    /// Filter + queue one global event; drops deltas for hidden sessions.
    pub fn push_event(&self, event: Event, visible: &HashSet<String>) {
        match event {
            Event::TerminalDelta(delta) => {
                if visible.contains(&delta.session_id) {
                    self.push_delta(delta);
                }
            }
            other => self.push_control(Message::Event(other)),
        }
    }

    /// Queue a delta with bounded latest-state backpressure.
    pub fn push_delta(&self, delta: TerminalDelta) {
        let mut state = self.state.lock().expect("outbox lock");
        if state.closed {
            return;
        }
        let session_id = delta.session_id.clone();
        // While a resync marker is pending for this session, further deltas are
        // folded into its latest_seq instead of growing the queue; the client
        // will request a snapshot to recover the full state.
        if state.resync_index.contains_key(&session_id) {
            state.queue_resync(&session_id, delta.seq);
            self.metrics.record_dropped(1, 1);
            drop(state);
            self.notify.notify_one();
            return;
        }
        if state.deltas.len() >= state.capacity {
            // Overflow: drop every intermediate delta, remember dirty/resync
            // markers per affected session and keep the latest state marker.
            let dropped = state.deltas.len() as u64 + 1;
            let mut affected: Vec<(String, u64)> = Vec::new();
            for old in state.deltas.drain(..) {
                if let Some(entry) = affected.iter_mut().find(|(id, _)| id == &old.session_id) {
                    entry.1 = entry.1.max(old.seq);
                } else {
                    affected.push((old.session_id, old.seq));
                }
            }
            if let Some(entry) = affected.iter_mut().find(|(id, _)| id == &session_id) {
                entry.1 = entry.1.max(delta.seq);
            } else {
                affected.push((session_id.clone(), delta.seq));
            }
            for (id, seq) in affected {
                state.queue_resync(&id, seq);
            }
            self.metrics.record_dropped(dropped, dropped);
            drop(state);
            self.notify.notify_one();
            return;
        }
        state.deltas.push_back(delta);
        self.metrics.record_outbox_depth(state.deltas.len() as u64);
        drop(state);
        self.notify.notify_one();
    }

    /// Mark a session as needing a resync (e.g. after a broadcast lag).
    pub fn mark_resync(&self, session_id: &str, latest_seq: u64) {
        let mut state = self.state.lock().expect("outbox lock");
        if state.closed {
            return;
        }
        state.queue_resync(session_id, latest_seq);
        drop(state);
        self.notify.notify_one();
    }

    /// Block until the next outbound message is available or the outbox closes.
    pub async fn recv(&self) -> Option<Message> {
        loop {
            {
                let mut state = self.state.lock().expect("outbox lock");
                if let Some(msg) = state.pop_next() {
                    return Some(msg);
                }
                if state.closed {
                    return None;
                }
            }
            self.notify.notified().await;
        }
    }

    /// Number of pending deltas (for tests / diagnostics).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn pending_deltas(&self) -> usize {
        self.state.lock().expect("outbox lock").deltas.len()
    }

    pub fn close(&self) {
        let mut state = self.state.lock().expect("outbox lock");
        state.closed = true;
        drop(state);
        self.notify.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::{GlyphRun, LineDelta};
    use std::sync::Arc;

    fn delta(session: &str, seq: u64) -> TerminalDelta {
        TerminalDelta {
            history_len: 0,
            session_id: session.into(),
            seq,
            revision: 1,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun { column: 0, text: format!("s{seq}"), style: 0 }],
            }],
            cursor_row: 0,
            cursor_column: 2,
            modes: Default::default(),
            styles: Default::default(),
        }
    }

    fn take_all(outbox: &ClientOutbox) -> Vec<Message> {
        let mut out = Vec::new();
        loop {
            let mut st = outbox.state.lock().unwrap();
            match st.pop_next() {
                Some(m) => out.push(m),
                None => break,
            }
        }
        out
    }

    #[test]
    fn visibility_filter_drops_hidden_session_deltas() {
        let metrics = Arc::new(MetricsStore::new());
        let outbox = ClientOutbox::new(8, metrics);
        let visible: HashSet<String> = ["s-visible".to_string()].into_iter().collect();
        outbox.push_event(Event::TerminalDelta(delta("s-visible", 1)), &visible);
        outbox.push_event(Event::TerminalDelta(delta("s-hidden", 1)), &visible);
        outbox.push_event(Event::SessionCreated(rabby_protocol::SessionInfo {
            id: "s-hidden".into(),
            profile_id: "p".into(),
            state: rabby_protocol::SessionState::Connected,
            connection_type: rabby_protocol::ConnectionType::Local,
            profile_revision: 1,
            recording: false,
            display_name: "hidden".into(),
            alias: None,
        }), &visible);
        let msgs = take_all(&outbox);
        assert_eq!(msgs.len(), 2, "hidden delta must be filtered: {msgs:?}");
        // Control events (SessionCreated) are flushed before queued deltas.
        assert!(matches!(&msgs[0], Message::Event(Event::SessionCreated(i)) if i.id == "s-hidden"));
        assert!(matches!(&msgs[1], Message::Event(Event::TerminalDelta(d)) if d.session_id == "s-visible"));
    }

    #[test]
    fn overflow_drops_intermediates_and_emits_single_resync_then_recovers() {
        let metrics = Arc::new(MetricsStore::new());
        let outbox = ClientOutbox::new(4, Arc::clone(&metrics));
        // Fill exactly to capacity: deltas queue normally.
        for seq in 1..=4 {
            outbox.push_delta(delta("s1", seq));
        }
        assert_eq!(outbox.pending_deltas(), 4);
        // Overflow: everything pending is folded into a resync marker.
        outbox.push_delta(delta("s1", 5));
        assert_eq!(outbox.pending_deltas(), 0);
        // Deltas arriving while the resync marker is pending only bump seq.
        outbox.push_delta(delta("s1", 6));
        outbox.push_delta(delta("s1", 7));
        let msgs = take_all(&outbox);
        assert_eq!(msgs.len(), 1, "only the resync marker is retained: {msgs:?}");
        match &msgs[0] {
            Message::Event(Event::TerminalResync { session_id, latest_seq }) => {
                assert_eq!(session_id, "s1");
                assert_eq!(*latest_seq, 7);
            }
            other => panic!("unexpected: {other:?}"),
        }
        let snap = metrics.snapshot();
        // 4 queued + the overflowing 5th + 2 further deltas folded into the marker.
        assert_eq!(snap.deltas_dropped, 7);
        assert_eq!(snap.deltas_coalesced, 7);

        // After the marker is sent, fresh deltas queue normally again.
        outbox.push_delta(delta("s1", 8));
        outbox.push_delta(delta("s1", 9));
        let msgs = take_all(&outbox);
        assert_eq!(msgs.len(), 2);
        assert!(matches!(&msgs[0], Message::Event(Event::TerminalDelta(d)) if d.seq == 8));
        assert!(matches!(&msgs[1], Message::Event(Event::TerminalDelta(d)) if d.seq == 9));
    }

    #[test]
    fn overflow_marks_each_affected_session_and_control_is_never_dropped() {
        let metrics = Arc::new(MetricsStore::new());
        let outbox = ClientOutbox::new(2, metrics);
        outbox.push_control(Message::Response { id: 7, body: rabby_protocol::Response::Ok });
        outbox.push_delta(delta("a", 1));
        outbox.push_delta(delta("b", 2));
        outbox.push_delta(delta("c", 3));
        let msgs = take_all(&outbox);
        // Response first, then one resync marker per affected session.
        assert!(matches!(&msgs[0], Message::Response { id: 7, .. }));
        let mut resync_ids: Vec<String> = msgs[1..]
            .iter()
            .filter_map(|m| match m {
                Message::Event(Event::TerminalResync { session_id, .. }) => Some(session_id.clone()),
                _ => None,
            })
            .collect();
        resync_ids.sort();
        assert_eq!(resync_ids, vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        assert_eq!(msgs.len(), 4);
    }

    #[test]
    fn control_queue_is_bounded_evicts_events_and_preserves_responses() {
        let outbox = ClientOutbox::new(4, Arc::new(MetricsStore::new()))
            .with_control_capacity(3);
        outbox.push_control(Message::Response { id: 1, body: rabby_protocol::Response::Ok });
        for seq in 1..=3 {
            outbox.push_control(Message::Event(Event::HookEvent(rabby_protocol::HookEvent {
                id: format!("evt_{seq}"),
                seq,
                name: "session.opened".into(),
                version: 1,
                emitted_at_ms: 1,
                plugin_id: None,
                session_id: None,
                profile_id: None,
                data: serde_json::json!({}),
            })));
        }
        // Soft cap reached: pushing a new event evicts the oldest droppable event
        // while keeping the response and resync marker intact.
        outbox.push_control(Message::Event(Event::TerminalResync {
            session_id: "s1".into(),
            latest_seq: 9,
        }));
        assert_eq!(outbox.control_dropped(), 2);
        let msgs = take_all(&outbox);
        assert_eq!(msgs.len(), 3, "{msgs:?}");
        assert!(matches!(&msgs[0], Message::Response { id: 1, .. }));
        assert!(matches!(&msgs[1], Message::Event(Event::HookEvent(h)) if h.seq == 3));
        assert!(matches!(&msgs[2], Message::Event(Event::TerminalResync { latest_seq: 9, .. })));
    }

    #[test]
    fn control_queue_hard_cap_closes_slow_client_without_dropping_responses() {
        let outbox = ClientOutbox::new(4, Arc::new(MetricsStore::new()))
            .with_control_capacity(2);
        for id in 1..=4 {
            outbox.push_control(Message::Response { id, body: rabby_protocol::Response::Ok });
        }
        // Soft cap 2 -> hard cap 4: responses are never evicted.
        assert_eq!(outbox.control_dropped(), 0);
        let msgs = take_all(&outbox);
        assert_eq!(msgs.len(), 4);
        for (idx, msg) in msgs.iter().enumerate() {
            assert!(matches!(msg, Message::Response { id, .. } if *id == (idx + 1) as u64));
        }
        // Refill to hard cap with responses only, then one more closes the outbox.
        for id in 5..=8 {
            outbox.push_control(Message::Response { id, body: rabby_protocol::Response::Ok });
        }
        outbox.push_control(Message::Response { id: 9, body: rabby_protocol::Response::Ok });
        assert!(outbox.control_dropped() > 0);
        assert!(outbox.state.lock().unwrap().closed, "hard cap must close outbox");
        outbox.push_control(Message::Response { id: 10, body: rabby_protocol::Response::Ok });
        assert_eq!(take_all(&outbox).len(), 4, "closed outbox must keep responses bounded");
    }

    #[tokio::test]
    async fn recv_waits_for_push_and_returns_none_after_close() {
        let outbox = Arc::new(ClientOutbox::new(4, Arc::new(MetricsStore::new())));
        let o = Arc::clone(&outbox);
        let task = tokio::spawn(async move {
            let first = o.recv().await;
            let second = o.recv().await;
            (first, second)
        });
        tokio::task::yield_now().await;
        outbox.push_delta(delta("s1", 1));
        outbox.close();
        let (first, second) = task.await.unwrap();
        assert!(matches!(first, Some(Message::Event(Event::TerminalDelta(d))) if d.seq == 1));
        assert!(second.is_none());
    }

    fn hook_event(seq: u64) -> Event {
        Event::HookEvent(rabby_protocol::HookEvent {
            id: format!("evt_{seq}"),
            seq,
            name: "session.opened".into(),
            version: 1,
            emitted_at_ms: 1,
            plugin_id: None,
            session_id: Some("s1".into()),
            profile_id: Some("p".into()),
            data: serde_json::json!({}),
        })
    }

    #[test]
    fn hook_queue_is_bounded_and_isolated_from_control_and_deltas() {
        let outbox = ClientOutbox::new(2, Arc::new(MetricsStore::new())).with_hook_capacity(2);
        assert!(outbox.push_hook(hook_event(1)));
        assert!(outbox.push_hook(hook_event(2)));
        // Queue full: caller gets false (at-most-once; hook.dropped reported separately).
        assert!(!outbox.push_hook(hook_event(3)));
        outbox.push_delta(delta("s1", 10));
        outbox.push_control(Message::Event(Event::CoreShutdown));
        let msgs = take_all(&outbox);
        assert_eq!(msgs.len(), 4, "{msgs:?}");
        // Control first, then bounded hooks, then delta.
        assert!(matches!(msgs[0], Message::Event(Event::CoreShutdown)));
        assert!(matches!(&msgs[1], Message::Event(Event::HookEvent(h)) if h.seq == 1));
        assert!(matches!(&msgs[2], Message::Event(Event::HookEvent(h)) if h.seq == 2));
        assert!(matches!(&msgs[3], Message::Event(Event::TerminalDelta(d)) if d.seq == 10));
        // After draining, hook pushes succeed again (at-most-once, no replay).
        assert!(outbox.push_hook(hook_event(4)));
    }
}
