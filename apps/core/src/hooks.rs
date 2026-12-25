//! Observe-only Hook dispatcher and Core event → hook mapper (docs/15 §7).
//!
//! - Subscriptions belong to plugin connections bound via `plugin.hello`.
//! - Delivery is asynchronous and bounded: per-connection hook queue (Core
//!   outbox) + per-subscription coalescing for `terminal.output` with a merged
//!   window and byte cap; overflow records drops and emits `hook.dropped`.
//! - Anti-loop: events triggered by a plugin's own operation carry that plugin
//!   as origin and are not sent back to the same plugin; the per-session origin
//!   chain depth is capped. Events are at-most-once, no replay after reconnect.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dotterm_protocol::{
    Event, HookEvent, Message, SessionState, HOOK_EVENT_VERSION,
};
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tracing::warn;

use crate::metrics::MetricsStore;
use crate::outbox::ClientOutbox;
use crate::rpc::CoreState;

/// Coalescing window for `terminal.output` hook batches.
pub const TERMINAL_OUTPUT_WINDOW_MS: u64 = 50;
/// Maximum bytes of terminal output delivered per coalescing window.
pub const TERMINAL_OUTPUT_MAX_BYTES: usize = 16 * 1024;
/// Minimum interval between `hook.dropped` notices per subscription.
pub const HOOK_DROP_NOTICE_MIN_INTERVAL_MS: u64 = 100;
/// Maximum Hook → operation → event chain depth before events are dropped.
pub const MAX_HOOK_DEPTH: u32 = 4;
/// How long a plugin operation marks a session's output as its origin.
pub const ORIGIN_TTL_MS: u64 = 1_000;

#[derive(Debug, Clone)]
pub struct HookFilter {
    pub events: BTreeSet<String>,
    pub session_id: Option<String>,
    pub profile_id: Option<String>,
}

impl HookFilter {
    pub fn new(
        events: BTreeSet<String>,
        session_id: Option<String>,
        profile_id: Option<String>,
    ) -> Self {
        Self {
            events,
            session_id,
            profile_id,
        }
    }

    pub fn allows(&self, name: &str, session_id: Option<&str>, profile_id: Option<&str>) -> bool {
        if !self.events.contains(name) {
            return false;
        }
        if let Some(want) = &self.session_id {
            if session_id != Some(want.as_str()) {
                return false;
            }
        }
        if let Some(want) = &self.profile_id {
            if profile_id != Some(want.as_str()) {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone)]
struct OriginEntry {
    plugin_id: String,
    depth: u32,
    expires_at: Instant,
}

/// Tracks which plugin caused recent activity on a session (for origin
/// exclusion + chain depth limiting).
#[derive(Debug, Default)]
pub struct OriginTracker {
    entries: Mutex<HashMap<String, OriginEntry>>,
}

impl OriginTracker {
    /// Note that `plugin_id` is about to perform an operation on `session_id`.
    /// A chain from a *different* plugin increments the depth; repeated
    /// operations by the same plugin keep the depth.
    pub fn note_operation(&self, plugin_id: &str, session_id: &str) {
        let now = Instant::now();
        let mut entries = self.entries.lock().expect("origin lock");
        entries.retain(|_, e| e.expires_at > now);
        let next_depth = match entries.get(session_id) {
            Some(existing) if existing.plugin_id == plugin_id => existing.depth,
            Some(existing) => existing.depth.saturating_add(1),
            None => 1,
        };
        entries.insert(
            session_id.to_string(),
            OriginEntry {
                plugin_id: plugin_id.to_string(),
                depth: next_depth.min(MAX_HOOK_DEPTH + 1),
                expires_at: now + Duration::from_millis(ORIGIN_TTL_MS),
            },
        );
    }

    pub fn origin_for(&self, session_id: &str) -> Option<(String, u32)> {
        let now = Instant::now();
        let mut entries = self.entries.lock().expect("origin lock");
        if let Some(entry) = entries.get(session_id) {
            if entry.expires_at > now {
                return Some((entry.plugin_id.clone(), entry.depth));
            }
        }
        entries.remove(session_id);
        None
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn clear(&self) {
        self.entries.lock().expect("origin lock").clear();
    }
}

#[derive(Debug)]
struct OutputBatch {
    started_at: Instant,
    session_id: String,
    profile_id: Option<String>,
    origin: Option<String>,
    text: String,
    chunks: u32,
    last_delta_seq: u64,
}

#[derive(Debug)]
struct Subscription {
    conn_id: u64,
    plugin_id: String,
    filter: HookFilter,
    seq: u64,
    outbox: Weak<ClientOutbox>,
    output: Option<OutputBatch>,
    pending_drops: u64,
    pending_drop_name: String,
    pending_drop_seq: u64,
    pending_drop_session: Option<String>,
    pending_drop_profile: Option<String>,
    last_drop_notice: Option<Instant>,
}

impl Subscription {
    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    fn note_drop(
        &mut self,
        name: &str,
        seq: u64,
        session_id: Option<&str>,
        profile_id: Option<&str>,
    ) {
        self.pending_drops = self.pending_drops.saturating_add(1);
        self.pending_drop_name = name.to_string();
        self.pending_drop_seq = seq;
        self.pending_drop_session = session_id.map(str::to_string);
        self.pending_drop_profile = profile_id.map(str::to_string);
    }
}

/// Core-wide hook hub: subscriptions, origin tracking, coalescing and bounded
/// delivery. All methods are synchronous and never await.
pub struct HookHub {
    inner: Mutex<HashMap<u64, Subscription>>,
    origins: OriginTracker,
    metrics: Arc<MetricsStore>,
}

impl HookHub {
    pub fn new(metrics: Arc<MetricsStore>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(HashMap::new()),
            origins: OriginTracker::default(),
            metrics,
        })
    }

    pub fn note_plugin_operation(&self, plugin_id: &str, session_id: &str) {
        self.origins.note_operation(plugin_id, session_id);
    }

    /// Register (or replace) the subscription for `conn_id`. Sequence numbers
    /// continue monotonically when replacing an existing subscription on the
    /// same connection.
    pub fn subscribe(
        &self,
        conn_id: u64,
        plugin_id: &str,
        filter: HookFilter,
        outbox: Arc<ClientOutbox>,
    ) {
        let mut map = self.inner.lock().expect("hook hub lock");
        let seq = map.get(&conn_id).map(|s| s.seq).unwrap_or(0);
        let existed = map.contains_key(&conn_id);
        map.insert(
            conn_id,
            Subscription {
                conn_id,
                plugin_id: plugin_id.to_string(),
                filter,
                seq,
                outbox: Arc::downgrade(&outbox),
                output: None,
                pending_drops: 0,
                pending_drop_name: String::new(),
                pending_drop_seq: 0,
                pending_drop_session: None,
                pending_drop_profile: None,
                last_drop_notice: None,
            },
        );
        drop(map);
        if !existed {
            self.metrics.hook_subscribed();
        }
    }

    pub fn unsubscribe(&self, conn_id: u64) {
        let removed = self.inner.lock().expect("hook hub lock").remove(&conn_id);
        if removed.is_some() {
            self.metrics.hook_unsubscribed();
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn subscription_count(&self) -> usize {
        self.inner.lock().expect("hook hub lock").len()
    }

    /// Publish a regular observe-only hook event to all matching subscriptions.
    pub fn publish(
        &self,
        name: &str,
        session_id: Option<&str>,
        profile_id: Option<&str>,
        origin: Option<&str>,
        data: Value,
    ) {
        let now = Instant::now();
        let depth = if origin.is_some() { 1 } else { 0 };
        let mut map = self.inner.lock().expect("hook hub lock");
        for sub in map.values_mut() {
            if !sub.filter.allows(name, session_id, profile_id) {
                continue;
            }
            if origin == Some(sub.plugin_id.as_str()) {
                continue;
            }
            if depth > MAX_HOOK_DEPTH {
                let seq = sub.seq.saturating_add(1);
                sub.note_drop(name, seq, session_id, profile_id);
                self.metrics.hook_dropped(1);
                emit_drop_notice_if_due(sub, &self.metrics, now);
                continue;
            }
            let seq = sub.next_seq();
            let envelope = build_envelope(
                sub,
                seq,
                name,
                session_id,
                profile_id,
                origin,
                data.clone(),
            );
            deliver(sub, &self.metrics, envelope, now);
            emit_drop_notice_if_due(sub, &self.metrics, now);
        }
    }

    /// Publish (coalesced) terminal output for a session.
    pub fn publish_terminal_output(
        &self,
        session_id: &str,
        profile_id: Option<&str>,
        delta_seq: u64,
        text: &str,
    ) {
        let now = Instant::now();
        let origin = self.origins.origin_for(session_id);
        let origin_id = origin.as_ref().map(|(p, _)| p.clone());
        let depth = origin.as_ref().map(|(_, d)| *d).unwrap_or(0);
        let mut map = self.inner.lock().expect("hook hub lock");
        for sub in map.values_mut() {
            if !sub
                .filter
                .allows("terminal.output", Some(session_id), profile_id)
            {
                continue;
            }
            if origin_id.as_deref() == Some(sub.plugin_id.as_str()) {
                continue;
            }
            if depth > MAX_HOOK_DEPTH {
                let seq = sub.seq.saturating_add(1);
                sub.note_drop("terminal.output", seq, Some(session_id), profile_id);
                self.metrics.hook_dropped(1);
                emit_drop_notice_if_due(sub, &self.metrics, now);
                continue;
            }
            // Flush an existing batch when the source context changes.
            let same_batch = sub
                .output
                .as_ref()
                .map(|b| {
                    b.session_id == session_id
                        && b.profile_id.as_deref() == profile_id
                        && b.origin == origin_id
                })
                .unwrap_or(false);
            if sub.output.is_some() && !same_batch {
                flush_output(sub, &self.metrics, now);
            }
            if sub.output.is_none() {
                sub.output = Some(OutputBatch {
                    started_at: now,
                    session_id: session_id.to_string(),
                    profile_id: profile_id.map(str::to_string),
                    origin: origin_id.clone(),
                    text: String::new(),
                    chunks: 0,
                    last_delta_seq: delta_seq,
                });
            }
            let addition_len = text.len() + if sub.output.as_ref().map(|b| b.text.is_empty()).unwrap_or(true) { 0 } else { 1 };
            let batch = sub.output.as_mut().expect("batch initialized");
            if batch.text.len().saturating_add(addition_len) > TERMINAL_OUTPUT_MAX_BYTES {
                // Rate/byte cap reached for this window: drop this chunk and
                // report `hook.dropped`; subscribers can catch up via session.read.
                let seq = sub.seq.saturating_add(1);
                sub.note_drop("terminal.output", seq, Some(session_id), profile_id);
                self.metrics.hook_dropped(1);
            } else {
                if !batch.text.is_empty() {
                    batch.text.push('\n');
                }
                batch.text.push_str(text);
                batch.chunks = batch.chunks.saturating_add(1);
                batch.last_delta_seq = delta_seq;
            }
            emit_drop_notice_if_due(sub, &self.metrics, now);
        }
    }

    /// Periodic flush: coalescing window expiry + pending `hook.dropped`
    /// notices. Called by the hook forwarder tick (~20 ms) and tests.
    pub fn flush_due(&self, now: Instant) {
        let mut map = self.inner.lock().expect("hook hub lock");
        for sub in map.values_mut() {
            let due = sub
                .output
                .as_ref()
                .map(|b| now.duration_since(b.started_at) >= Duration::from_millis(TERMINAL_OUTPUT_WINDOW_MS))
                .unwrap_or(false);
            if due {
                flush_output(sub, &self.metrics, now);
            }
            emit_drop_notice_if_due(sub, &self.metrics, now);
        }
    }
}

fn build_envelope(
    sub: &Subscription,
    seq: u64,
    name: &str,
    session_id: Option<&str>,
    profile_id: Option<&str>,
    origin: Option<&str>,
    data: Value,
) -> HookEvent {
    HookEvent {
        id: format!("evt_{}_{}", sub.conn_id, seq),
        seq,
        name: name.to_string(),
        version: HOOK_EVENT_VERSION,
        emitted_at_ms: now_ms(),
        plugin_id: origin.map(str::to_string),
        session_id: session_id.map(str::to_string),
        profile_id: profile_id.map(str::to_string),
        data,
    }
}

fn deliver(sub: &mut Subscription, metrics: &MetricsStore, envelope: HookEvent, now: Instant) {
    let Some(outbox) = sub.outbox.upgrade() else {
        metrics.hook_failed();
        return;
    };
    let name = envelope.name.clone();
    let seq = envelope.seq;
    let session_id = envelope.session_id.clone();
    let profile_id = envelope.profile_id.clone();
    if outbox.push_hook(Event::HookEvent(envelope)) {
        metrics.hook_delivered();
    } else {
        metrics.hook_dropped(1);
        sub.note_drop(&name, seq, session_id.as_deref(), profile_id.as_deref());
        let _ = now;
    }
}

fn flush_output(sub: &mut Subscription, metrics: &MetricsStore, now: Instant) {
    let Some(batch) = sub.output.take() else {
        return;
    };
    if batch.text.is_empty() {
        return;
    }
    let seq = sub.next_seq();
    let envelope = build_envelope(
        sub,
        seq,
        "terminal.output",
        Some(&batch.session_id),
        batch.profile_id.as_deref(),
        batch.origin.as_deref(),
        json!({
            "text": batch.text,
            "chunks": batch.chunks,
            "last_seq": batch.last_delta_seq,
        }),
    );
    deliver(sub, metrics, envelope, now);
}

fn emit_drop_notice_if_due(sub: &mut Subscription, metrics: &MetricsStore, now: Instant) {
    if sub.pending_drops == 0 {
        return;
    }
    if let Some(last) = sub.last_drop_notice {
        if now.duration_since(last) < Duration::from_millis(HOOK_DROP_NOTICE_MIN_INTERVAL_MS) {
            return;
        }
    }
    let Some(outbox) = sub.outbox.upgrade() else {
        metrics.hook_failed();
        sub.pending_drops = 0;
        return;
    };
    let dropped = sub.pending_drops;
    let data = json!({
        "name": sub.pending_drop_name,
        "dropped_count": dropped,
        "last_seq": sub.pending_drop_seq,
    });
    let seq = sub.next_seq();
    let envelope = build_envelope(
        sub,
        seq,
        "hook.dropped",
        sub.pending_drop_session.as_deref(),
        sub.pending_drop_profile.as_deref(),
        None,
        data,
    );
    outbox.push_control(Message::Event(Event::HookEvent(envelope)));
    metrics.hook_delivered();
    sub.pending_drops = 0;
    sub.last_drop_notice = Some(now);
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Spawn the Core event → hook mapper task. Observe-only: it never awaits
/// subscriber completion and failures only affect hook delivery.
pub fn spawn_hook_forwarder(state: Arc<CoreState>) {
    let mut rx = state.events.subscribe();
    tokio::spawn(async move {
        let mut session_profiles: HashMap<String, String> = HashMap::new();
        let mut last_states: HashMap<String, SessionState> = HashMap::new();
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                event = rx.recv() => match event {
                    Ok(Event::SessionCreated(info)) => {
                        let session_id = info.id.clone();
                        let profile_id = info.profile_id.clone();
                        session_profiles.insert(session_id.clone(), profile_id.clone());
                        last_states.insert(session_id.clone(), info.state.clone());
                        state.hooks.publish(
                            "session.opened",
                            Some(&session_id),
                            Some(&profile_id),
                            None,
                            json!({
                                "state": info.state,
                                "connection_type": info.connection_type,
                                "profile_revision": info.profile_revision,
                            }),
                        );
                    }
                    Ok(Event::SessionStateChanged { session_id, state: new_state }) => {
                        let previous = last_states.insert(session_id.clone(), new_state.clone());
                        let profile_id = session_profiles.get(&session_id).cloned();
                        let data = json!({
                            "state": new_state,
                            "previous_state": previous,
                        });
                        state.hooks.publish(
                            "session.state_changed",
                            Some(&session_id),
                            profile_id.as_deref(),
                            None,
                            data,
                        );
                        if new_state == SessionState::Closed {
                            state.hooks.publish(
                                "session.closed",
                                Some(&session_id),
                                profile_id.as_deref(),
                                None,
                                json!({}),
                            );
                            session_profiles.remove(&session_id);
                            last_states.remove(&session_id);
                        } else if new_state == SessionState::Connected
                            && previous == Some(SessionState::Reconnecting)
                        {
                            state.hooks.publish(
                                "session.reconnected",
                                Some(&session_id),
                                profile_id.as_deref(),
                                None,
                                json!({"state": new_state}),
                            );
                        }
                    }
                    Ok(Event::TerminalDelta(delta)) => {
                        let text = terminal_delta_text(&delta);
                        if !text.is_empty() {
                            let profile_id = session_profiles.get(&delta.session_id).cloned();
                            state.hooks.publish_terminal_output(
                                &delta.session_id,
                                profile_id.as_deref(),
                                delta.seq,
                                &text,
                            );
                        }
                    }
                    Ok(Event::ProfileChanged { id, revision }) => {
                        state.hooks.publish(
                            "profile.changed",
                            None,
                            Some(&id),
                            None,
                            json!({"revision": revision}),
                        );
                        let kind = state
                            .store
                            .entry(&id)
                            .and_then(|e| e.value)
                            .and_then(|v| dotterm_profile::kind_of(&v));
                        if kind == Some(dotterm_profile::ProfileKind::Theme) {
                            state.hooks.publish(
                                "theme.updated",
                                None,
                                Some(&id),
                                None,
                                json!({"revision": revision}),
                            );
                        }
                        if id == "global" {
                            // `global.yaml` holds both workspace layout and app theme.
                            state.hooks.publish(
                                "workspace.updated",
                                None,
                                Some(&id),
                                None,
                                json!({"revision": revision}),
                            );
                            state.hooks.publish(
                                "theme.updated",
                                None,
                                Some(&id),
                                None,
                                json!({"revision": revision}),
                            );
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(skipped, "hook event mapper lagged; events skipped");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                _ = tick.tick() => {
                    state.hooks.flush_due(Instant::now());
                }
            }
        }
    });
}

fn terminal_delta_text(delta: &dotterm_protocol::TerminalDelta) -> String {
    let mut lines: Vec<String> = Vec::with_capacity(delta.lines.len());
    for line in &delta.lines {
        let text: String = line.runs.iter().map(|r| r.text.as_str()).collect();
        lines.push(text);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox::ClientOutbox;

    #[test]
    fn origin_tracker_increments_only_across_plugins_and_expires() {
        let tracker = OriginTracker::default();
        assert!(tracker.origin_for("s1").is_none());
        tracker.note_operation("com.example.a", "s1");
        assert_eq!(tracker.origin_for("s1"), Some(("com.example.a".into(), 1)));
        // Same plugin repeated operation keeps depth.
        tracker.note_operation("com.example.a", "s1");
        assert_eq!(tracker.origin_for("s1"), Some(("com.example.a".into(), 1)));
        // Different plugin increments chain depth, capped at MAX+1.
        tracker.note_operation("com.example.b", "s1");
        assert_eq!(tracker.origin_for("s1"), Some(("com.example.b".into(), 2)));
        for i in 0..10 {
            let p = format!("com.example.p{i}");
            tracker.note_operation(&p, "s1");
        }
        assert_eq!(tracker.origin_for("s1").unwrap().1, MAX_HOOK_DEPTH + 1);
        // Sessions are independent.
        assert!(tracker.origin_for("s2").is_none());
        tracker.clear();
        assert!(tracker.origin_for("s1").is_none());
    }

    fn output_filter(events: &[&str]) -> HookFilter {
        HookFilter::new(
            events.iter().map(|s| (*s).to_string()).collect(),
            None,
            None,
        )
    }

    async fn collect_events(outbox: &ClientOutbox) -> Vec<HookEvent> {
        let mut out = Vec::new();
        while let Ok(Some(msg)) =
            tokio::time::timeout(Duration::from_millis(60), outbox.recv()).await
        {
            if let Message::Event(Event::HookEvent(h)) = msg {
                out.push(h);
            }
        }
        out
    }

    #[tokio::test]
    async fn terminal_output_coalesces_caps_bytes_and_reports_drops() {
        let metrics = Arc::new(MetricsStore::new());
        let hub = HookHub::new(Arc::clone(&metrics));
        let outbox = Arc::new(ClientOutbox::new(32, Arc::clone(&metrics)));
        hub.subscribe(
            7,
            "com.example.a",
            output_filter(&["terminal.output"]),
            Arc::clone(&outbox),
        );
        assert_eq!(metrics.snapshot().hook_subscriptions, 1);
        assert_eq!(hub.subscription_count(), 1);

        // Small chunks within the window coalesce into a single event.
        hub.publish_terminal_output("s1", Some("p1"), 1, "one");
        hub.publish_terminal_output("s1", Some("p1"), 2, "two");
        hub.flush_due(Instant::now() + Duration::from_millis(TERMINAL_OUTPUT_WINDOW_MS + 1));
        let events = collect_events(&outbox).await;
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].name, "terminal.output");
        assert_eq!(events[0].seq, 1);
        assert_eq!(events[0].data["text"], "one\ntwo");
        assert_eq!(events[0].data["chunks"], 2);

        // A single chunk above the byte cap is dropped and reported via hook.dropped.
        let huge = "x".repeat(TERMINAL_OUTPUT_MAX_BYTES + 1);
        hub.publish_terminal_output("s1", Some("p1"), 3, &huge);
        hub.publish_terminal_output("s1", Some("p1"), 4, "kept");
        hub.flush_due(Instant::now() + Duration::from_secs(1));
        let events = collect_events(&outbox).await;
        assert!(
            events.iter().any(|e| e.name == "terminal.output" && e.data["text"] == "kept"),
            "{events:?}"
        );
        let dropped = events
            .iter()
            .find(|e| e.name == "hook.dropped")
            .expect("hook.dropped for oversized chunk");
        assert_eq!(dropped.data["name"], "terminal.output");
        assert!(dropped.data["dropped_count"].as_u64().unwrap_or(0) >= 1);
        assert!(metrics.snapshot().hook_events_dropped >= 1);

        hub.unsubscribe(7);
        assert_eq!(metrics.snapshot().hook_subscriptions, 0);
    }

    #[tokio::test]
    async fn deep_origin_chain_and_dead_subscriber_are_isolated() {
        let metrics = Arc::new(MetricsStore::new());
        let hub = HookHub::new(Arc::clone(&metrics));
        let outbox = Arc::new(ClientOutbox::new(32, Arc::clone(&metrics)));
        hub.subscribe(
            9,
            "com.example.b",
            output_filter(&["terminal.output", "session.opened", "hook.dropped"]),
            Arc::clone(&outbox),
        );
        // Chain beyond MAX_HOOK_DEPTH: terminal.output is dropped with a notice,
        // never delivered, and Core stays responsive.
        for i in 0..MAX_HOOK_DEPTH + 3 {
            hub.note_plugin_operation(&format!("com.example.p{i}"), "s1");
        }
        hub.publish_terminal_output("s1", Some("p1"), 1, "deep");
        hub.flush_due(Instant::now() + Duration::from_secs(1));
        let events = collect_events(&outbox).await;
        assert!(events.iter().all(|e| e.name != "terminal.output"), "{events:?}");
        assert!(events.iter().any(|e| e.name == "hook.dropped"), "{events:?}");

        // Dropping the subscriber's outbox marks deliveries as failed instead of blocking.
        drop(outbox);
        hub.publish("session.opened", Some("s1"), Some("p1"), None, json!({}));
        let snapshot = metrics.snapshot();
        assert!(snapshot.hook_events_failed >= 1, "{snapshot:?}");
    }
}
