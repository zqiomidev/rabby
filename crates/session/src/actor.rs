//! One Terminal Actor per Session: owns the adapter, the visible grid,
//! monotonic `seq`, a bounded delta ring buffer and 16-32ms delta coalescing.
//!
//! For transports with an independent transport layer (SSH/Serial/Telnet) the
//! actor can rebuild the adapter per `runtime.reconnect` (docs/02 §4.1,
//! docs/05 §10.1) while keeping the same terminal model, scrollback and `seq`.

use std::{
    collections::VecDeque,
    future::Future,
    io,
    pin::pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use rabby_protocol::{
    SessionStats, TerminalDelta, TerminalSnapshot, TerminalSnapshotSlice,
};
use rabby_terminal_model::{Terminal, TerminalNotice};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use rabby_logging::{SessionLogTarget, SESSION_CLOSE_TIMEOUT};

use crate::{
    io::{TerminalIo, TransportStatus},
    middleware::SessionMiddleware,
    reconnect::{IoConnectFuture, ReconnectFactory, ReconnectPolicy, ReconnectSetup, StateCallback},
    triggers::{SendStep, TriggerRuleSpec, TriggerScanner},
    SessionError, SessionState,
};

/// Coalescing window (docs/02 §4.3: 16-32ms) for sustained high-throughput
/// output. Interactive output is flushed sooner: when no delta was emitted in
/// the last [`DELTA_IDLE_FLUSH_MS`], the first chunk is emitted immediately;
/// trailing chunks of a burst are flushed after a short idle gap (or the
/// coalescing tick, whichever comes first). This keeps keystroke latency low
/// without giving up batching for floods of output.
pub const DELTA_COALESCE_MS: u64 = 20;
/// Idle-gap / low-latency flush threshold for the delta coalescer.
pub const DELTA_IDLE_FLUSH_MS: u64 = 2;
/// Default bounded ring buffer size for replay.
pub const DEFAULT_DELTA_RING_CAPACITY: usize = 256;

pub enum ActorCommand {
    Input {
        data: Vec<u8>,
        ack: oneshot::Sender<io::Result<()>>,
    },
    Resize {
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    },
    Flush,
    Snapshot(oneshot::Sender<TerminalSnapshot>),
    /// Paginated slice of a cached visible-grid snapshot (same `seq` across pages).
    SnapshotSlice {
        start_row: u16,
        max_rows: u16,
        reply: oneshot::Sender<TerminalSnapshotSlice>,
    },
    DeltasSince {
        last_seq: u64,
        reply: oneshot::Sender<(Vec<TerminalDelta>, bool)>,
    },
    /// Tabby-style reconnect: close the current transport first (even while
    /// Connected), reset stream/terminal-mode state, then rebuild via the
    /// reconnect factory while keeping the same session id, terminal model and
    /// scrollback. Returns after the attempt has been accepted/started (state
    /// events report Disconnected/Reconnecting/Connected/Failed). Repeated
    /// requests while already reconnecting are coalesced.
    Reconnect {
        reply: oneshot::Sender<Result<(), SessionError>>,
    },
    /// Clear the visible viewport + scrollback and home the cursor. Keeps the
    /// transport/shell untouched and emits a full-viewport blank delta.
    ClearScreen {
        reply: oneshot::Sender<()>,
    },
    /// Per-session I/O/control counters.
    Stats {
        reply: oneshot::Sender<SessionStats>,
    },
    /// Query or toggle the live session-log recorder. The sink is opened by
    /// the registered session-log extension provider (builtin logging plugin),
    /// not constructed by the Actor itself.
    Logging {
        enabled: bool,
        sink: Option<Box<dyn SessionLogTarget>>,
        reply: oneshot::Sender<Result<bool, String>>,
    },
    LoggingStatus {
        reply: oneshot::Sender<bool>,
    },
    /// Scrollback history above the viewport (`session.history`).
    History {
        max_lines: usize,
        reply: oneshot::Sender<rabby_protocol::TerminalHistory>,
    },
    /// Plain-text scrollback snapshot for `runtime.restore.include_scrollback`.
    ScrollbackText {
        max_lines: usize,
        max_bytes: usize,
        reply: oneshot::Sender<(String, bool)>,
    },
    /// Seed restored scrollback into an empty terminal before/while it starts
    /// (docs/02 §6 `runtime.restore.include_scrollback`). Plain text is fed as
    /// CRLF lines into the terminal model; never echoed to the transport.
    SeedScrollback {
        text: String,
        reply: oneshot::Sender<()>,
    },
    /// Replace the session's compiled continuous triggers (hot reload on
    /// quick-commands Profile save / config sync).
    UpdateTriggers {
        rules: Vec<TriggerRuleSpec>,
        reply: oneshot::Sender<()>,
    },
    /// Hot-replace or unmount the terminal output highlight rules (issue #32
    /// feature 3). `None` flushes the carry tail and removes the middleware.
    UpdateHighlights {
        rules: Option<Arc<rabby_logging::HighlightRuleSet>>,
        reply: oneshot::Sender<()>,
    },
    Close(oneshot::Sender<()>),
}

#[derive(Debug, Clone)]
pub struct ActorHandle {
    pub session_id: String,
    cmd_tx: mpsc::Sender<ActorCommand>,
    delta_tx: broadcast::Sender<Arc<TerminalDelta>>,
    /// Latest OSC title (`None` = reset/no title). A watch channel keeps the
    /// current value readable even if the subscriber attaches after output.
    title_tx: watch::Sender<Option<String>>,
}

impl ActorHandle {
    /// Observe the session's latest OSC title (initial value included).
    pub fn subscribe_title(&self) -> watch::Receiver<Option<String>> {
        self.title_tx.subscribe()
    }

    pub async fn input(&self, data: Vec<u8>) -> Result<(), SessionError> {
        let (ack_tx, ack_rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::Input {
                data,
                ack: ack_tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        match ack_rx.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotConnected => {
                Err(SessionError::NotConnected(self.session_id.clone()))
            }
            Ok(Err(e)) => Err(SessionError::Io(e)),
            Err(_) => Err(SessionError::ActorStopped(self.session_id.clone())),
        }
    }

    pub async fn resize(
        &self,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> Result<(), SessionError> {
        self.cmd_tx
            .send(ActorCommand::Resize {
                cols,
                rows,
                pixel_width,
                pixel_height,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn flush(&self) -> Result<(), SessionError> {
        self.cmd_tx
            .send(ActorCommand::Flush)
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Request a full snapshot sharing the actor's current `seq`.
    pub async fn snapshot(&self) -> Result<TerminalSnapshot, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::Snapshot(tx))
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await.map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Request one paginated slice of the visible grid. Slices fetched while
    /// the grid is unchanged share the same `seq`; any new output starts a new
    /// snapshot seq (clients detect the change and restart assembly).
    pub async fn snapshot_slice(
        &self,
        start_row: u16,
        max_rows: u16,
    ) -> Result<TerminalSnapshotSlice, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::SnapshotSlice { start_row, max_rows, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await.map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Replay deltas after `last_seq`. The bool is `true` when the caller fell
    /// behind the ring window and must request a snapshot instead.
    pub async fn deltas_since(&self, last_seq: u64) -> Result<(Vec<TerminalDelta>, bool), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::DeltasSince { last_seq, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await.map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<TerminalDelta>> {
        self.delta_tx.subscribe()
    }

    /// Hot-swap the compiled continuous triggers for this session.
    pub async fn update_triggers(&self, rules: Vec<TriggerRuleSpec>) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::UpdateTriggers { rules, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await.map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Enqueue a trigger replacement without awaiting an ack (used synchronously
    /// on session open so rules are installed before the first output is read).
    pub fn update_triggers_now(&self, rules: Vec<TriggerRuleSpec>) {
        let (tx, _rx) = oneshot::channel();
        let _ = self.cmd_tx.try_send(ActorCommand::UpdateTriggers { rules, reply: tx });
    }

    /// Hot-replace or unmount the terminal highlight rules for this session.
    /// `None` flushes pending carry and removes the middleware (zero residue).
    pub async fn update_highlights(
        &self,
        rules: Option<Arc<rabby_logging::HighlightRuleSet>>,
    ) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::UpdateHighlights { rules, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await.map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Synchronous enqueue of a highlight rule update on session open.
    pub fn update_highlights_now(
        &self,
        rules: Option<Arc<rabby_logging::HighlightRuleSet>>,
    ) {
        let (tx, _rx) = oneshot::channel();
        let _ = self.cmd_tx.try_send(ActorCommand::UpdateHighlights { rules, reply: tx });
    }

    /// Request reconnect (disconnect the current transport if connected, then
    /// rebuild through the factory). Keeps the same session id, terminal model,
    /// scrollback and `seq`.
    pub async fn reconnect(&self) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::Reconnect { reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
    }

    /// Clear the session terminal viewport + scrollback (context-menu Clear).
    pub async fn clear_screen(&self) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::ClearScreen { reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Fetch per-session I/O/control counters.
    pub async fn stats(&self) -> Result<SessionStats, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::Stats { reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Scrollback history above the visible viewport (newest `max_lines`;
    /// `0` = all retained history).
    pub async fn history(
        &self,
        max_lines: u32,
    ) -> Result<rabby_protocol::TerminalHistory, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::History {
                max_lines: max_lines as usize,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Plain-text scrollback snapshot (bounded by bytes) for persistence.
    pub async fn scrollback_text(
        &self,
        max_lines: usize,
        max_bytes: usize,
    ) -> Result<(String, bool), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::ScrollbackText {
                max_lines,
                max_bytes,
                reply: tx,
            })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Seed restored scrollback text into the terminal model.
    pub async fn seed_scrollback(&self, text: String) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::SeedScrollback { text, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    /// Toggle the live session-log recorder for this session. When `enabled`
    /// is true the caller supplies a sink opened through the logging plugin.
    pub async fn set_logging(
        &self,
        enabled: bool,
        sink: Option<Box<dyn SessionLogTarget>>,
    ) -> Result<bool, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::Logging { enabled, sink, reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
            .map_err(SessionError::Logging)
    }

    /// Whether the live session-log recorder is currently attached.
    pub async fn logging_status(&self) -> Result<bool, SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::LoggingStatus { reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))
    }

    pub async fn close(&self) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        if self.cmd_tx.send(ActorCommand::Close(tx)).await.is_ok() {
            let _ = rx.await;
        }
        Ok(())
    }
}

struct ActorState {
    session_id: String,
    terminal: Terminal,
    /// Shared delta history: `Arc` avoids one deep `TerminalDelta` clone per
    /// emitted delta when storing into the bounded ring.
    ring: VecDeque<Arc<TerminalDelta>>,
    ring_capacity: usize,
    delta_tx: broadcast::Sender<Arc<TerminalDelta>>,
    /// Pending terminal mutation (output chunk, resize, resync). The terminal
    /// model always reports the cursor cell as damaged, so polling `delta()`
    /// without this guard would emit redundant cursor-only deltas every
    /// coalescing tick for idle sessions (50 deltas/s per idle session).
    dirty: bool,
    /// Cached full visible-grid snapshot backing paginated slices. Invalidated
    /// by any terminal mutation so all pages of one snapshot stay consistent.
    snapshot_cache: Option<TerminalSnapshot>,
    /// Cumulative I/O/control counters (never contents or secrets).
    stats: SessionStats,
    /// Last time a delta was actually emitted (used for low-latency first flush).
    last_emit: Option<tokio::time::Instant>,
    /// Optional Tabby-style stream/input/login-script middleware.
    middleware: SessionMiddleware,
    /// Terminal-output trigger scanner (empty when no triggers apply).
    triggers: TriggerScanner,
    /// Delayed trigger sends waiting for their next text/delay step.
    pending_triggers: VecDeque<PendingTriggerSend>,
    /// Bumped whenever trigger rules are replaced so stale scheduled sends are
    /// cancelled immediately.
    trigger_generation: u64,
    /// Next highlight carry fallback deadline (16ms text / 50ms escape).
    highlight_flush_at: Option<tokio::time::Instant>,
    /// Latest OSC title published to Core for display-name resolution.
    title_tx: watch::Sender<Option<String>>,
}

/// One scheduled trigger send: pre-delay already applied to `due`, remaining
/// text/delay steps processed in order.
struct PendingTriggerSend {
    rule_id: String,
    generation: u64,
    steps: VecDeque<SendStep>,
    due: tokio::time::Instant,
}

impl ActorState {
    /// Log hits (rule name + truncated match only, never send content) and
    /// enqueue asynchronous sends. `delay_ms == 0` still goes through the
    /// actor loop so output ingestion is never re-entered synchronously.
    fn enqueue_trigger_hits(&mut self, hits: Vec<crate::triggers::TriggerHit>) {
        let now = tokio::time::Instant::now();
        for hit in hits {
            tracing::info!(
                session = %self.session_id,
                rule = %hit.rule_name,
                rule_id = %hit.rule_id,
                matched = %trigger_match_preview(&hit.matched),
                "trigger matched"
            );
            let steps = hit.send.expand(&hit.captures);
            let has_text = steps
                .iter()
                .any(|step| matches!(step, SendStep::Text(bytes) if !bytes.is_empty()));
            if !has_text {
                continue;
            }
            self.pending_triggers.push_back(PendingTriggerSend {
                rule_id: hit.rule_id,
                generation: self.trigger_generation,
                steps: steps.into(),
                due: now + Duration::from_millis(hit.delay_ms),
            });
        }
    }

    fn next_trigger_due(&self) -> Option<tokio::time::Instant> {
        self.pending_triggers.iter().map(|pending| pending.due).min()
    }
}

/// Truncated single-line match preview for logs (never includes send text).
fn trigger_match_preview(text: &str) -> String {
    const MAX_CHARS: usize = 80;
    let mut out = String::new();
    for (index, ch) in text.chars().enumerate() {
        if index >= MAX_CHARS {
            out.push('…');
            break;
        }
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

impl ActorState {
    /// Drain parser notices after feeding output; publish OSC title updates.
    fn emit_terminal_notices(&mut self) {
        for notice in self.terminal.drain_notices() {
            match notice {
                TerminalNotice::Title(title) => self.publish_title(Some(title)),
                TerminalNotice::ResetTitle => self.publish_title(None),
                _ => {}
            }
        }
    }

    fn publish_title(&mut self, title: Option<String>) {
        if *self.title_tx.borrow() == title {
            return;
        }
        let _ = self.title_tx.send(title);
    }

    fn push_delta(&mut self, delta: TerminalDelta) {
        self.snapshot_cache = None;
        if self.ring.len() >= self.ring_capacity {
            self.ring.pop_front();
        }
        // One deep copy total for ring + broadcast subscribers (previously two
        // even with a single subscriber). When no subscriber exists, Arc keeps
        // the delta in the ring without cloning its lines/runs at all.
        let shared = Arc::new(delta);
        self.ring.push_back(Arc::clone(&shared));
        let _ = self.delta_tx.send(shared);
    }

    /// Emit the next delta (single serial task owns the terminal, `seq` and grid).
    fn flush_delta(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Some(delta) = self.terminal.delta() {
            self.last_emit = Some(tokio::time::Instant::now());
            self.push_delta(delta);
        }
    }

    /// True when no delta was emitted recently (interactive/idle path).
    fn idle_for(&self, threshold: Duration) -> bool {
        self.last_emit
            .map(|at| at.elapsed() >= threshold)
            .unwrap_or(true)
    }

    /// Feed pending changes, then take a full snapshot at a fresh `seq`.
    fn snapshot(&mut self) -> TerminalSnapshot {
        self.flush_delta();
        self.terminal.snapshot()
    }

    /// Return a slice of a cached visible-grid snapshot, creating the snapshot
    /// on first use. `max_rows == 0` returns all remaining rows.
    fn snapshot_slice(&mut self, start_row: u16, max_rows: u16) -> TerminalSnapshotSlice {
        if self.snapshot_cache.is_none() {
            let snap = self.snapshot();
            self.snapshot_cache = Some(snap);
        }
        let snap = self.snapshot_cache.as_ref().expect("snapshot cached above");
        let total = snap.rows;
        let start = start_row.min(total);
        let remaining = total - start;
        let count = if max_rows == 0 { remaining } else { max_rows.min(remaining) };
        let end = start.saturating_add(count);
        let lines: Vec<rabby_protocol::LineDelta> = snap
            .lines
            .iter()
            .filter(|line| line.row >= start && line.row < end)
            .cloned()
            .collect();
        let done = end >= total;
        TerminalSnapshotSlice {
            session_id: snap.session_id.clone(),
            seq: snap.seq,
            revision: snap.revision,
            cols: snap.cols,
            rows: snap.rows,
            start_row: start,
            total_rows: total,
            lines,
            cursor_row: snap.cursor_row,
            cursor_column: snap.cursor_column,
            modes: snap.modes,
            styles: if start == 0 {
                snap.styles.clone()
            } else {
                Default::default()
            },
            done,
        }
    }

    /// Feed one adapter output chunk into the terminal, answering embedded
    /// Device Status Report (cursor position) queries such as ConPTY's.
    /// When a session log sink is attached, the raw bytes are enqueued
    /// non-blockingly (never blocks the actor).
    async fn ingest(
        &mut self,
        io: &mut dyn TerminalIo,
        bytes: &[u8],
        logger: &mut Option<Box<dyn SessionLogTarget>>,
    ) {
        self.dirty = true;
        self.snapshot_cache = None;
        self.stats.output_bytes = self.stats.output_bytes.saturating_add(bytes.len() as u64);
        if let Some(log) = logger.as_mut() {
            log.log_output(bytes);
        }
        // Unconfigured sessions take the exact original path (no middleware,
        // no extra copy/allocation). Configured sessions match login scripts
        // against the raw output and then translate/format the display bytes.
        let display: std::borrow::Cow<'_, [u8]> = if self.middleware.is_noop() {
            std::borrow::Cow::Borrowed(bytes)
        } else {
            let out = self.middleware.on_session_output(bytes);
            for send in out.sends {
                match io.write_bytes(&send).await {
                    Ok(()) => {
                        self.stats.input_bytes =
                            self.stats.input_bytes.saturating_add(send.len() as u64);
                    }
                    Err(e) => {
                        tracing::warn!(session = %self.session_id, error = %e, "login script write failed");
                    }
                }
            }
            std::borrow::Cow::Owned(out.display)
        };
        self.refresh_highlight_deadline();
        // Terminal-output triggers observe the raw output bytes (before any
        // middleware display transformation). Matching only enqueues scheduled
        // sends; writes happen asynchronously in the actor loop so the output
        // callback is never re-entered.
        if !self.triggers.is_empty() {
            let hits = self.triggers.scan(bytes);
            self.enqueue_trigger_hits(hits);
            if self.triggers.alt_screen_active() {
                // Full-screen apps (vim/less): cancel any pending delayed send.
                self.pending_triggers.clear();
            }
        }
        let bytes: &[u8] = display.as_ref();
        if bytes.is_empty() {
            return;
        }
        self.terminal.feed(bytes);
        self.emit_terminal_notices();
        if bytes.windows(4).any(|w| w == b"\x1b[6n") {
            let (row, column) = self.terminal.cursor();
            let reply = format!("\x1b[{};{}R", row + 1, column + 1);
            let _ = io.write_bytes(reply.as_bytes()).await;
            self.stats.control_events = self.stats.control_events.saturating_add(1);
            self.stats.oob_events = self.stats.oob_events.saturating_add(1);
            self.stats.oob_bytes = self.stats.oob_bytes.saturating_add(reply.len() as u64);
        }
    }

    /// Feed middleware-produced display bytes (local-echo / readline echo) into
    /// the terminal model without touching session logging or the transport.
    fn feed_display(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.dirty = true;
        self.snapshot_cache = None;
        self.terminal.feed(bytes);
        self.emit_terminal_notices();
    }

    fn refresh_highlight_deadline(&mut self) {
        self.highlight_flush_at = self
            .middleware
            .next_highlight_deadline()
            .map(tokio::time::Instant::from_std);
    }

    /// Flush highlight carry whose fallback deadline elapsed and feed it to
    /// the terminal model. Returns true when bytes were fed.
    fn flush_highlight_due(&mut self, now: std::time::Instant) -> bool {
        let bytes = self.middleware.flush_highlights(now);
        self.refresh_highlight_deadline();
        if bytes.is_empty() {
            return false;
        }
        self.feed_display(&bytes);
        true
    }

    /// Force-flush any pending highlight carry (close/unmount/reconnect).
    fn force_flush_highlights(&mut self, now: std::time::Instant) {
        let bytes = self.middleware.force_flush_highlights(now);
        self.refresh_highlight_deadline();
        if !bytes.is_empty() {
            self.feed_display(&bytes);
        }
    }
}

/// Poll `fut` exactly once; `None` means it is still pending.
///
/// Cancelling a pending `TerminalIo::read_bytes` must not lose data: the actor's
/// `select!` already drops a pending read whenever a command arrives, so every
/// adapter keeps at most one read in flight and buffers internally.
fn poll_once<F: Future>(fut: F) -> Option<F::Output> {
    let mut fut = pin!(fut);
    let mut cx = Context::from_waker(std::task::Waker::noop());
    match fut.as_mut().poll(&mut cx) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

/// Outcome of a non-blocking adapter drain.
enum Drained {
    /// The adapter had nothing buffered.
    Idle,
    /// Output was ingested (terminal state advanced; caller should flush).
    Data,
    /// The adapter reported EOF or an error (output was still ingested).
    Eof,
}

/// Feed every byte chunk the adapter has buffered *right now* into the terminal,
/// without waiting for more.
///
/// `tokio::select!` picks randomly among ready branches, so a queued command can
/// be processed before an already-readable adapter chunk unless state-reporting
/// commands (`Flush`, `Snapshot`, `DeltasSince`, `Close`) explicitly drain first.
/// This makes "all output available when the command was handled" visible to it.
async fn drain_ready(
    state: &mut ActorState,
    io: &mut dyn TerminalIo,
    logger: &mut Option<Box<dyn SessionLogTarget>>,
) -> Drained {
    let mut drained = Drained::Idle;
    loop {
        match poll_once(io.read_bytes()) {
            Some(Ok(Some(bytes))) if !bytes.is_empty() => {
                state.ingest(io, &bytes, logger).await;
                if matches!(drained, Drained::Idle) {
                    drained = Drained::Data;
                }
            }
            Some(Ok(Some(_))) => {
                if matches!(drained, Drained::Idle) {
                    drained = Drained::Data;
                }
            }
            Some(Ok(None)) => return Drained::Eof,
            Some(Err(e)) => {
                tracing::debug!(session = %state.session_id, error = %e, "terminal read failed while draining");
                return Drained::Eof;
            }
            None => return drained,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkStatus {
    Active,
    Reconnecting,
    /// Transport is down but the session stays alive for manual reconnect.
    Down,
    Failed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReconnectPhase {
    Backoff,
    Connecting,
}

struct ReconnectRuntime {
    policy: ReconnectPolicy,
    factory: ReconnectFactory,
    clear_on_connect: bool,
}

struct ReconnectState {
    attempts: u32,
    phase: ReconnectPhase,
    resume_at: Option<tokio::time::Instant>,
    in_flight: Option<IoConnectFuture>,
    /// True for explicit `session.reconnect`: one immediate attempt, then
    /// either Connected or Failed (retryable). Automatic transport reconnect
    /// keeps the configured exponential-retry policy.
    manual: bool,
}

enum ReconnectEvent {
    /// Backoff elapsed; start a connect attempt on the next loop iteration.
    StartAttempt,
    Connected(Box<dyn TerminalIo>),
    AttemptFailed(io::Error),
}

/// Read from the active adapter, or stay pending while no transport is attached.
async fn read_io(io: &mut Option<Box<dyn TerminalIo>>) -> io::Result<Option<Vec<u8>>> {
    match io {
        Some(io) => io.read_bytes().await,
        None => std::future::pending::<io::Result<Option<Vec<u8>>>>().await,
    }
}

/// Drive reconnect backoff / connect without blocking command handling.
///
/// Cancel-safe: the in-flight connect future is stored in `ReconnectState` so a
/// dropped step future (when a command arrives) does not restart the attempt.
async fn reconnect_step(
    slot: &mut Option<ReconnectState>,
    cfg: &Option<ReconnectRuntime>,
) -> ReconnectEvent {
    let Some(rs) = slot.as_mut() else {
        return std::future::pending::<ReconnectEvent>().await;
    };
    match rs.phase {
        ReconnectPhase::Backoff => {
            if let Some(at) = rs.resume_at {
                tokio::time::sleep_until(at).await;
            }
            ReconnectEvent::StartAttempt
        }
        ReconnectPhase::Connecting => {
            let Some(runtime) = cfg.as_ref() else {
                return std::future::pending::<ReconnectEvent>().await;
            };
            if rs.in_flight.is_none() {
                rs.in_flight = Some((runtime.factory)());
            }
            let fut = rs.in_flight.as_mut().expect("in-flight connect future");
            let result = fut.as_mut().await;
            rs.in_flight = None;
            match result {
                Ok(io) => ReconnectEvent::Connected(io),
                Err(e) => ReconnectEvent::AttemptFailed(e),
            }
        }
    }
}

struct TerminalActor {
    state: ActorState,
    io: Option<Box<dyn TerminalIo>>,
    link: LinkStatus,
    reconnect: Option<ReconnectRuntime>,
    reconnect_state: Option<ReconnectState>,
    state_callback: Option<StateCallback>,
    /// Optional session log sink (docs/08). Writes are enqueued into a bounded
    /// queue; a full queue or disk error is counted and never blocks/panics.
    logger: Option<Box<dyn SessionLogTarget>>,
    last_resize: Option<(u16, u16, u16, u16)>,
    /// Leading unconditional login scripts are sent once, the first time a
    /// transport is active (deferred for initial-Failed reconnectable sessions).
    startup_sends_done: bool,
    cmd_rx: mpsc::Receiver<ActorCommand>,
    coalesce: Duration,
    idle_flush: Duration,
}

impl TerminalActor {
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        session_id: String,
        revision: u64,
        io: Box<dyn TerminalIo>,
        cols: u16,
        rows: u16,
        ring_capacity: usize,
        coalesce_ms: u64,
        cmd_buffer: usize,
        broadcast_capacity: usize,
        reconnect: Option<ReconnectSetup>,
        state_callback: Option<StateCallback>,
        logger: Option<Box<dyn SessionLogTarget>>,
        middleware: SessionMiddleware,
    ) -> ActorHandle {
        Self::spawn_with_history(
            session_id,
            revision,
            io,
            cols,
            rows,
            ring_capacity,
            coalesce_ms,
            cmd_buffer,
            broadcast_capacity,
            reconnect,
            state_callback,
            logger,
            middleware,
            rabby_terminal_model::DEFAULT_HISTORY_LINES,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_with_history(
        session_id: String,
        revision: u64,
        io: Box<dyn TerminalIo>,
        cols: u16,
        rows: u16,
        ring_capacity: usize,
        coalesce_ms: u64,
        cmd_buffer: usize,
        broadcast_capacity: usize,
        reconnect: Option<ReconnectSetup>,
        state_callback: Option<StateCallback>,
        logger: Option<Box<dyn SessionLogTarget>>,
        middleware: SessionMiddleware,
        history_lines: usize,
    ) -> ActorHandle {
        let (cmd_tx, cmd_rx) = mpsc::channel(cmd_buffer);
        let (delta_tx, _) = broadcast::channel(broadcast_capacity);
        let (title_tx, _) = watch::channel(None);
        let mut terminal = Terminal::with_history(session_id.clone(), cols, rows, history_lines);
        terminal.set_revision(revision);
        let initial_failed = io.status() == TransportStatus::Failed;
        let actor = Self {
            state: ActorState {
                session_id: session_id.clone(),
                terminal,
                ring: VecDeque::with_capacity(ring_capacity.min(4096)),
                ring_capacity,
                delta_tx: delta_tx.clone(),
                dirty: false,
                snapshot_cache: None,
                stats: SessionStats::default(),
                last_emit: None,
                middleware,
                triggers: TriggerScanner::default(),
                pending_triggers: VecDeque::new(),
                trigger_generation: 0,
                highlight_flush_at: None,
                title_tx: title_tx.clone(),
            },
            io: (!initial_failed).then_some(io),
            link: if initial_failed {
                LinkStatus::Failed
            } else {
                LinkStatus::Active
            },
            reconnect: reconnect.map(|setup| ReconnectRuntime {
                policy: setup.policy,
                factory: setup.factory,
                clear_on_connect: setup.clear_on_connect,
            }),
            reconnect_state: None,
            state_callback,
            logger,
            last_resize: None,
            startup_sends_done: false,
            cmd_rx,
            coalesce: Duration::from_millis(coalesce_ms),
            idle_flush: Duration::from_millis(coalesce_ms.min(DELTA_IDLE_FLUSH_MS).max(1)),
        };
        tokio::spawn(async move {
            actor.run().await;
        });
        ActorHandle {
            session_id,
            cmd_tx,
            delta_tx,
            title_tx,
        }
    }

    fn notify_state(&self, state: SessionState) {
        if let Some(cb) = &self.state_callback {
            cb(state);
        }
    }

    /// Send leading unconditional login scripts once a transport is active.
    /// For sessions created in initial `Failed` state this runs on the first
    /// successful reconnect instead of actor startup (when no transport exists).
    async fn send_startup_sends(&mut self) {
        if self.startup_sends_done || self.link != LinkStatus::Active || self.io.is_none() {
            return;
        }
        self.startup_sends_done = true;
        let initial_sends = self.state.middleware.start();
        for send in initial_sends {
            if let Some(io) = self.io.as_mut() {
                match io.write_bytes(&send).await {
                    Ok(()) => {
                        self.state.stats.input_bytes =
                            self.state.stats.input_bytes.saturating_add(send.len() as u64);
                    }
                    Err(e) => {
                        tracing::warn!(session = %self.state.session_id, error = %e, "login script write failed");
                    }
                }
            }
        }
    }

    async fn run(mut self) {
        // Session start: send any leading unconditional login scripts.
        self.send_startup_sends().await;
        let mut tick = tokio::time::interval(self.coalesce);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;

        enum Step {
            Cmd(Option<ActorCommand>),
            Read(io::Result<Option<Vec<u8>>>),
            Reconnect(ReconnectEvent),
            Tick,
            IdleFlush,
            HighlightFlush,
            TriggerSend,
        }

        // Low-latency trailing flush after a burst of output ends (see
        // `DELTA_IDLE_FLUSH_MS`); `None` = nothing pending.
        let mut idle_deadline: Option<tokio::time::Instant> = None;

        loop {
            if self.link == LinkStatus::Closed {
                break;
            }
            let trigger_at = self.state.next_trigger_due();
            let step = {
                let io = &mut self.io;
                let rs = &mut self.reconnect_state;
                let cfg = &self.reconnect;
                let cmd_rx = &mut self.cmd_rx;
                let tick_ref = &mut tick;
                let idle_at = idle_deadline;
                let highlight_at = self.state.highlight_flush_at;
                tokio::select! {
                    cmd = cmd_rx.recv() => Step::Cmd(cmd),
                    read = read_io(io) => Step::Read(read),
                    ev = reconnect_step(rs, cfg) => Step::Reconnect(ev),
                    _ = tick_ref.tick() => Step::Tick,
                    _ = async move {
                        match idle_at {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending::<()>().await,
                        }
                    } => Step::IdleFlush,
                    _ = async move {
                        match highlight_at {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending::<()>().await,
                        }
                    } => Step::HighlightFlush,
                    _ = async move {
                        match trigger_at {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending::<()>().await,
                        }
                    } => Step::TriggerSend,
                }
            };
            match step {
                Step::Cmd(cmd) => {
                    if self.handle_command(cmd).await {
                        break;
                    }
                    // Command handlers flush synchronously; avoid a stale
                    // idle timer firing for an already flushed mutation.
                    if !self.state.dirty {
                        idle_deadline = None;
                    }
                }
                Step::Read(Ok(Some(bytes))) if !bytes.is_empty() => {
                    if let Some(io) = self.io.as_deref_mut() {
                        self.state.ingest(io, &bytes, &mut self.logger).await;
                    }
                    if self.state.idle_for(self.idle_flush) {
                        // Interactive path: first output after an idle gap is
                        // visible immediately instead of waiting for the tick.
                        self.state.flush_delta();
                        idle_deadline = None;
                    } else {
                        // Trailing chunk of a burst: flush once it settles.
                        idle_deadline = Some(tokio::time::Instant::now() + self.idle_flush);
                    }
                }
                Step::Read(Ok(Some(_))) => {}
                Step::Read(Ok(None)) | Step::Read(Err(_)) => {
                    idle_deadline = None;
                    self.on_transport_lost().await;
                }
                Step::Reconnect(ReconnectEvent::StartAttempt) => {
                    if let Some(rs) = self.reconnect_state.as_mut() {
                        rs.phase = ReconnectPhase::Connecting;
                        rs.resume_at = None;
                    }
                }
                Step::Reconnect(ReconnectEvent::Connected(io)) => {
                    idle_deadline = None;
                    self.on_reconnected(io).await;
                }
                Step::Reconnect(ReconnectEvent::AttemptFailed(e)) => {
                    self.on_attempt_failed(e);
                }
                Step::Tick => {
                    self.state.flush_delta();
                    idle_deadline = None;
                }
                Step::IdleFlush => {
                    self.state.flush_delta();
                    idle_deadline = None;
                }
                Step::HighlightFlush => {
                    if self.state.flush_highlight_due(std::time::Instant::now()) {
                        self.state.flush_delta();
                    }
                }
                Step::TriggerSend => {
                    self.process_trigger_sends().await;
                }
            }
        }
        self.state.force_flush_highlights(std::time::Instant::now());
        self.state.flush_delta();
        // Drain already-queued commands so callers awaiting replies do not hang.
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            match cmd {
                ActorCommand::Snapshot(reply) => {
                    let snap = self.state.snapshot();
                    let _ = reply.send(snap);
                }
                ActorCommand::SnapshotSlice { start_row, max_rows, reply } => {
                    let slice = self.state.snapshot_slice(start_row, max_rows);
                    let _ = reply.send(slice);
                }
                ActorCommand::DeltasSince { reply, .. } => {
                    let _ = reply.send((Vec::new(), false));
                }
                ActorCommand::Input { ack, .. } => {
                    let _ = ack.send(Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "session actor stopped",
                    )));
                }
                ActorCommand::UpdateTriggers { reply, .. } => {
                    let _ = reply.send(());
                }
                ActorCommand::UpdateHighlights { reply, .. } => {
                    let _ = reply.send(());
                }
                ActorCommand::Close(reply) => {
                    let _ = reply.send(());
                }
                ActorCommand::Reconnect { reply } => {
                    let _ = reply.send(Err(SessionError::ActorStopped(
                        self.state.session_id.clone(),
                    )));
                }
                ActorCommand::Stats { reply } => {
                    let _ = reply.send(self.state.stats);
                }
                ActorCommand::Logging { reply, .. } => {
                    let _ = reply.send(Err("session actor stopped".into()));
                }
                ActorCommand::LoggingStatus { reply } => {
                    let _ = reply.send(false);
                }
                ActorCommand::History { max_lines, reply } => {
                    let history = self.state.terminal.history_snapshot(max_lines);
                    let _ = reply.send(history);
                }
                ActorCommand::ScrollbackText { max_lines, max_bytes, reply } => {
                    let result = self.state.terminal.scrollback_text(max_lines, max_bytes);
                    let _ = reply.send(result);
                }
                ActorCommand::SeedScrollback { reply, .. } => {
                    let _ = reply.send(());
                }
                _ => {}
            }
        }
        if let Some(mut io) = self.io.take() {
            let _ = io.close().await;
        }
        // Flush and finalize the session log if it was not already closed by an
        // explicit Close command or local EOF.
        self.close_log();
        let (row, column) = self.state.terminal.cursor();
        tracing::debug!(session = %self.state.session_id, seq = self.state.terminal.seq(), cursor_row = row, cursor_column = column, "terminal actor stopped");
    }

    /// Drain buffered adapter bytes when a transport is attached.
    async fn drain_if_active(&mut self) -> Drained {
        if self.link != LinkStatus::Active {
            return Drained::Idle;
        }
        let Some(io) = self.io.as_mut() else {
            return Drained::Idle;
        };
        let mut logger = self.logger.take();
        let drained = drain_ready(&mut self.state, io.as_mut(), &mut logger).await;
        self.logger = logger;
        drained
    }

    /// Flush and finalize/archive the session log (bounded wait, idempotent).
    fn close_log(&mut self) {
        if let Some(mut log) = self.logger.take() {
            let _ = log.shutdown(SESSION_CLOSE_TIMEOUT);
        }
    }

    /// Deliver the next due step of one or more scheduled trigger sends.
    /// Every step re-checks that the rule generation/set is still active and
    /// the transport is connected; disabling triggers cancels remaining steps.
    async fn process_trigger_sends(&mut self) {
        loop {
            let now = tokio::time::Instant::now();
            let Some(index) = self
                .state
                .pending_triggers
                .iter()
                .position(|pending| pending.due <= now)
            else {
                break;
            };
            let still_active = {
                let pending = &self.state.pending_triggers[index];
                pending.generation == self.state.trigger_generation
                    && self.state.triggers.has_rule(&pending.rule_id)
                    && self.link == LinkStatus::Active
                    && self.io.is_some()
            };
            if !still_active {
                self.state.pending_triggers.remove(index);
                continue;
            }
            let step = self
                .state
                .pending_triggers
                .get_mut(index)
                .and_then(|pending| pending.steps.pop_front());
            match step {
                None => {
                    self.state.pending_triggers.remove(index);
                }
                Some(SendStep::Delay(ms)) => {
                    if let Some(pending) = self.state.pending_triggers.get_mut(index) {
                        pending.due = now + Duration::from_millis(ms);
                    }
                }
                Some(SendStep::Text(bytes)) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    let result = match self.io.as_mut() {
                        Some(io) => io.write_bytes(&bytes).await,
                        None => {
                            self.state.pending_triggers.remove(index);
                            continue;
                        }
                    };
                    match result {
                        Ok(()) => {
                            self.state.stats.input_bytes =
                                self.state.stats.input_bytes.saturating_add(bytes.len() as u64);
                        }
                        Err(e) => {
                            tracing::warn!(
                                session = %self.state.session_id,
                                error = %e,
                                "trigger action write failed"
                            );
                            self.state.pending_triggers.remove(index);
                        }
                    }
                }
            }
        }
    }

    /// Reset stream-parser/highlight/trigger state and terminal protocol modes
    /// (mouse tracking + bracketed paste, Tabby `resetTerminalModes` parity)
    /// before a transport is replaced. Terminal content/scrollback is kept.
    fn reset_streams_for_reconnect(&mut self) {
        self.state.force_flush_highlights(std::time::Instant::now());
        self.state.middleware.reset_highlight_stream();
        self.state.refresh_highlight_deadline();
        self.state.pending_triggers.clear();
        self.state.triggers.reset_stream();
        self.state.terminal.reset_protocol_modes();
        self.state.snapshot_cache = None;
        self.state.dirty = true;
        self.state.flush_delta();
    }

    /// Tabby-style reconnect disconnect: drain buffered output, reset stream and
    /// terminal-mode state, then close the old transport before the reconnect
    /// factory opens a fresh session. History/terminal model stay intact.
    async fn disconnect_transport_for_reconnect(&mut self) {
        if self.link == LinkStatus::Active {
            let _ = self.drain_if_active().await;
        }
        self.reset_streams_for_reconnect();
        if let Some(mut io) = self.io.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), io.close()).await;
        }
    }

    /// Transport EOF/error: either enter the reconnect state machine (only for
    /// adapters with an independent transport layer) or finish the session.
    async fn on_transport_lost(&mut self) {
        self.reset_streams_for_reconnect();
        if let Some(mut io) = self.io.take() {
            let _ = io.close().await;
        }
        let Some(runtime) = self.reconnect.as_ref() else {
            // No reconnect factory (bare test actors): process exit is terminal
            // `Closed` (docs/02 §4.1).
            self.reconnect_state = None;
            self.link = LinkStatus::Closed;
            self.close_log();
            self.notify_state(SessionState::Closed);
            return;
        };
        let policy = runtime.policy;
        // Session stays alive with its terminal history/scrollback; record it
        // as Disconnected first so manual reconnect can start from there.
        self.notify_state(SessionState::Disconnected);
        if !policy.enabled {
            // Local PTY / WSL / policy-disabled transports: stay unavailable
            // (retryable via `session.reconnect`) instead of closing the session.
            self.reconnect_state = None;
            self.link = LinkStatus::Down;
            return;
        }
        self.notify_state(SessionState::Reconnecting);
        if policy.max_retries == 0 {
            self.reconnect_state = None;
            self.link = LinkStatus::Failed;
            self.notify_state(SessionState::Failed);
            return;
        }
        let delay = policy.backoff(0);
        self.link = LinkStatus::Reconnecting;
        self.reconnect_state = Some(ReconnectState {
            attempts: 0,
            phase: ReconnectPhase::Backoff,
            resume_at: Some(tokio::time::Instant::now() + delay),
            in_flight: None,
            manual: false,
        });
    }

    async fn on_reconnected(&mut self, mut io: Box<dyn TerminalIo>) {
        if self.reconnect.is_none() {
            return;
        }
        tracing::info!(session = %self.state.session_id, "transport reconnected");
        // Reconnected session starts a fresh stream: flush the old carry tail,
        // then reset the highlight stream state machine (rules stay mounted).
        self.state.force_flush_highlights(std::time::Instant::now());
        self.state.middleware.reset_highlight_stream();
        self.state.refresh_highlight_deadline();
        if let Some((cols, rows, pixel_width, pixel_height)) = self.last_resize {
            if let Err(e) = io.resize(cols, rows, pixel_width, pixel_height).await {
                tracing::warn!(session = %self.state.session_id, error = %e, "applying terminal size after reconnect failed");
            }
        }
        self.state.pending_triggers.clear();
        self.state.triggers.reset_stream();
        self.state.terminal.reset_protocol_modes();
        self.io = Some(io);
        self.link = LinkStatus::Active;
        self.reconnect_state = None;
        // Tabby `clearServiceMessagesOnConnect`: only after the new transport
        // is open (success path), clear the old viewport/scrollback before
        // notifying Connected/resyncing so the fresh session starts clean.
        // Serial/Telnet default false keeps old output/history.
        if self
            .reconnect
            .as_ref()
            .is_some_and(|runtime| runtime.clear_on_connect)
        {
            self.state.terminal.reset_for_new_connection();
            self.state.snapshot_cache = None;
            self.state.dirty = true;
        }
        self.notify_state(SessionState::Connected);
        // Terminal resync (docs/05 §10.1): mark the whole viewport damaged so
        // the first delta after reconnect carries the full visible grid while
        // `seq` continues without gaps (and scrollback history is preserved
        // unless clearServiceMessagesOnConnect cleared it above).
        let (cols, rows) = (self.state.terminal.cols(), self.state.terminal.rows());
        self.state.terminal.resize(cols, rows);
        self.state.snapshot_cache = None;
        self.state.dirty = true;
        self.state.flush_delta();
        self.send_startup_sends().await;
    }

    fn on_attempt_failed(&mut self, error: io::Error) {
        let Some(runtime) = self.reconnect.as_ref() else {
            return;
        };
        let max_retries = runtime.policy.max_retries;
        let Some(rs) = self.reconnect_state.as_mut() else {
            return;
        };
        rs.attempts += 1;
        rs.in_flight = None;
        let attempts = rs.attempts;
        let manual = rs.manual;
        tracing::warn!(session = %self.state.session_id, attempt = attempts, max_retries, manual, error = %error, "transport reconnect attempt failed");
        if manual || attempts >= max_retries {
            // Keep the session alive in Failed so a later retry can succeed.
            self.reconnect_state = None;
            self.link = LinkStatus::Failed;
            self.notify_state(SessionState::Failed);
        } else if let Some(rs) = self.reconnect_state.as_mut() {
            let delay = runtime.policy.backoff(attempts);
            rs.phase = ReconnectPhase::Backoff;
            rs.resume_at = Some(tokio::time::Instant::now() + delay);
            self.link = LinkStatus::Reconnecting;
        }
    }

    /// Returns `true` when the actor loop must stop.
    async fn handle_command(&mut self, cmd: Option<ActorCommand>) -> bool {
        match cmd {
            Some(ActorCommand::Input { data, ack }) => {
                if self.link != LinkStatus::Active || self.io.is_none() {
                    let _ = ack.send(Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "session transport is not connected",
                    )));
                    return false;
                }
                // Apply the configured stream/input middleware. Pure no-op
                // configurations keep the exact original write path.
                let data = if self.state.middleware.is_noop() {
                    data
                } else {
                    let transformed = self.state.middleware.on_terminal_input(&data);
                    if !transformed.echo.is_empty() {
                        self.state.feed_display(&transformed.echo);
                        self.state.flush_delta();
                    }
                    if transformed.sends.is_empty() {
                        // Readline modes buffer input until Enter.
                        let _ = ack.send(Ok(()));
                        return false;
                    }
                    transformed.sends
                };
                let result = match self.io.as_mut() {
                    Some(io) => io.write_bytes(&data).await,
                    None => Err(io::Error::new(
                        io::ErrorKind::NotConnected,
                        "session transport is not connected",
                    )),
                };
                match result {
                    Ok(()) => {
                        self.state.stats.input_bytes =
                            self.state.stats.input_bytes.saturating_add(data.len() as u64);
                        if let Some(log) = self.logger.as_mut() {
                            log.log_input(&data);
                        }
                        let _ = ack.send(Ok(()));
                    }
                    Err(e) => {
                        tracing::warn!(session = %self.state.session_id, error = %e, "terminal input write failed");
                        let kind = e.kind();
                        let message = e.to_string();
                        let _ = ack.send(Err(io::Error::new(kind, message)));
                        self.on_transport_lost().await;
                    }
                }
            }
            Some(ActorCommand::Resize {
                cols,
                rows,
                pixel_width,
                pixel_height,
            }) => {
                self.last_resize = Some((cols, rows, pixel_width, pixel_height));
                self.state.stats.control_events =
                    self.state.stats.control_events.saturating_add(1);
                if self.link == LinkStatus::Active {
                    if let Some(io) = self.io.as_mut() {
                        if let Err(e) = io.resize(cols, rows, pixel_width, pixel_height).await {
                            tracing::warn!(session = %self.state.session_id, error = %e, "terminal resize failed");
                        }
                    }
                }
                self.state.terminal.resize(cols, rows);
                self.state.snapshot_cache = None;
                self.state.dirty = true;
                self.state.flush_delta();
            }
            Some(ActorCommand::Flush) => {
                let drained = self.drain_if_active().await;
                if !matches!(drained, Drained::Idle) {
                    self.state.flush_delta();
                }
                if matches!(drained, Drained::Eof) {
                    self.on_transport_lost().await;
                }
            }
            Some(ActorCommand::Snapshot(reply)) => {
                let drained = self.drain_if_active().await;
                let snap = self.state.snapshot();
                let _ = reply.send(snap);
                if matches!(drained, Drained::Eof) {
                    self.on_transport_lost().await;
                }
            }
            Some(ActorCommand::SnapshotSlice { start_row, max_rows, reply }) => {
                let drained = self.drain_if_active().await;
                if !matches!(drained, Drained::Idle) {
                    self.state.flush_delta();
                }
                let slice = self.state.snapshot_slice(start_row, max_rows);
                let _ = reply.send(slice);
                if matches!(drained, Drained::Eof) {
                    self.on_transport_lost().await;
                }
            }
            Some(ActorCommand::History { max_lines, reply }) => {
                let drained = self.drain_if_active().await;
                if !matches!(drained, Drained::Idle) {
                    self.state.flush_delta();
                }
                let history = self.state.terminal.history_snapshot(max_lines);
                let _ = reply.send(history);
                if matches!(drained, Drained::Eof) {
                    self.on_transport_lost().await;
                }
            }
            Some(ActorCommand::ScrollbackText { max_lines, max_bytes, reply }) => {
                let drained = self.drain_if_active().await;
                if !matches!(drained, Drained::Idle) {
                    self.state.flush_delta();
                }
                let result = self.state.terminal.scrollback_text(max_lines, max_bytes);
                let _ = reply.send(result);
                if matches!(drained, Drained::Eof) {
                    self.on_transport_lost().await;
                }
            }
            Some(ActorCommand::ClearScreen { reply }) => {
                let drained = self.drain_if_active().await;
                if !matches!(drained, Drained::Idle) {
                    self.state.flush_delta();
                }
                self.state.terminal.clear_screen();
                self.state.snapshot_cache = None;
                self.state.dirty = true;
                self.state.flush_delta();
                let _ = reply.send(());
                if matches!(drained, Drained::Eof) {
                    self.on_transport_lost().await;
                }
            }
            Some(ActorCommand::SeedScrollback { text, reply }) => {
                if !text.is_empty() {
                    let normalized = normalize_scrollback_bytes(&text);
                    self.state.terminal.feed(&normalized);
                    self.state.emit_terminal_notices();
                    self.state.snapshot_cache = None;
                    self.state.dirty = true;
                    self.state.flush_delta();
                }
                let _ = reply.send(());
            }
            Some(ActorCommand::UpdateTriggers { rules, reply }) => {
                self.state.trigger_generation = self.state.trigger_generation.wrapping_add(1);
                self.state.pending_triggers.clear();
                self.state.triggers.replace_rules(rules);
                let _ = reply.send(());
            }
            Some(ActorCommand::UpdateHighlights { rules, reply }) => {
                let now = std::time::Instant::now();
                let tail = self.state.middleware.update_highlights(rules, now);
                if !tail.is_empty() {
                    self.state.feed_display(&tail);
                    self.state.flush_delta();
                }
                self.state.refresh_highlight_deadline();
                let _ = reply.send(());
            }
            Some(ActorCommand::DeltasSince { last_seq, reply }) => {
                let drained = self.drain_if_active().await;
                if !matches!(drained, Drained::Idle) {
                    // Make drained output visible to the replay.
                    self.state.flush_delta();
                }
                let state = &mut self.state;
                let needs_snapshot = state
                    .ring
                    .front()
                    .map(|first| first.seq > last_seq.saturating_add(1))
                    .unwrap_or(false);
                let deltas: Vec<TerminalDelta> = state
                    .ring
                    .iter()
                    .filter(|d| d.seq > last_seq)
                    .map(|d| (**d).clone())
                    .collect();
                let _ = reply.send((deltas, needs_snapshot));
                if matches!(drained, Drained::Eof) {
                    self.on_transport_lost().await;
                }
            }
            Some(ActorCommand::Reconnect { reply }) => {
                if self.link == LinkStatus::Closed {
                    let _ = reply.send(Err(SessionError::NotConnected(
                        self.state.session_id.clone(),
                    )));
                    return false;
                }
                if self.reconnect.is_none() {
                    let _ = reply.send(Err(SessionError::NotConnected(
                        self.state.session_id.clone(),
                    )));
                    return false;
                }
                if let Some(rs) = self.reconnect_state.as_mut() {
                    // Coalesce repeated clicks: skip any backoff and let the
                    // single in-flight/manual attempt continue.
                    if rs.phase == ReconnectPhase::Backoff {
                        rs.phase = ReconnectPhase::Connecting;
                        rs.resume_at = None;
                    }
                    let _ = reply.send(Ok(()));
                    return false;
                }
                if self.link == LinkStatus::Reconnecting {
                    let _ = reply.send(Ok(()));
                    return false;
                }
                // Tabby reconnect semantics: always disconnect the old transport
                // first (even while Connected), then rebuild through the connect
                // factory. History/model/scrollback stay intact; Tabby resets
                // terminal mouse/bracketed-paste modes on reconnect.
                let was_active = self.link == LinkStatus::Active;
                if was_active {
                    self.disconnect_transport_for_reconnect().await;
                    self.notify_state(SessionState::Disconnected);
                } else {
                    // Retrying from Down/Failed: reset any stale stream/mode state
                    // before opening a new transport.
                    self.reset_streams_for_reconnect();
                }
                self.link = LinkStatus::Reconnecting;
                self.reconnect_state = Some(ReconnectState {
                    attempts: 0,
                    phase: ReconnectPhase::Connecting,
                    resume_at: None,
                    in_flight: None,
                    manual: true,
                });
                self.notify_state(SessionState::Reconnecting);
                let _ = reply.send(Ok(()));
            }
            Some(ActorCommand::Stats { reply }) => {
                let _ = reply.send(self.state.stats);
            }
            Some(ActorCommand::Logging { enabled, sink, reply }) => {
                if enabled {
                    if let Some(log) = self.logger.as_mut() {
                        let _ = log.flush(std::time::Duration::from_millis(200));
                        let _ = reply.send(Ok(true));
                    } else if let Some(sink) = sink {
                        self.logger = Some(sink);
                        let _ = reply.send(Ok(true));
                    } else {
                        tracing::warn!(
                            session = %self.state.session_id,
                            "session log sink is unavailable (logging plugin disabled or open failed)"
                        );
                        let _ = reply.send(Err(
                            "session log sink is unavailable (logging plugin disabled or open failed)"
                                .to_string(),
                        ));
                    }
                } else {
                    self.close_log();
                    let _ = reply.send(Ok(false));
                }
            }
            Some(ActorCommand::LoggingStatus { reply }) => {
                let _ = reply.send(self.logger.is_some());
            }
            Some(ActorCommand::Close(reply)) => {
                if self.link == LinkStatus::Active {
                    let _ = self.drain_if_active().await;
                }
                self.state.force_flush_highlights(std::time::Instant::now());
                self.state.flush_delta();
                // Cancels any pending backoff timer or in-flight connect future.
                self.reconnect_state = None;
                if let Some(mut io) = self.io.take() {
                    let _ = io.close().await;
                }
                self.link = LinkStatus::Closed;
                self.notify_state(SessionState::Closed);
                self.close_log();
                let _ = reply.send(());
                return true;
            }
            None => return true,
        }
        false
    }
}

/// Hard cap for restored scrollback (docs/02 §6, docs/03 §10: 16 MiB).
const MAX_RESTORED_SCROLLBACK_BYTES: usize = 16 * 1024 * 1024;

/// Normalize persisted plain-text scrollback into safe CRLF-terminated
/// terminal input so each restored line starts at column 0 (LF alone only
/// moves the cursor down). Every CR/LF form (CRLF, bare CR, bare LF) becomes a
/// single CRLF line break, and all other control characters (ESC, C0/C1) are
/// stripped so a tampered or corrupted `runtime-state.json` cannot inject
/// escape/control sequences into the terminal model. Output is capped at
/// [`MAX_RESTORED_SCROLLBACK_BYTES`] from the newest end.
fn normalize_scrollback_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len().min(MAX_RESTORED_SCROLLBACK_BYTES) + 16);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.extend_from_slice(b"\r\n");
            }
            '\n' => out.extend_from_slice(b"\r\n"),
            c if c.is_control() => {}
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    if !out.ends_with(b"\n") {
        out.extend_from_slice(b"\r\n");
    }
    if out.len() > MAX_RESTORED_SCROLLBACK_BYTES {
        let mut cut = out.len() - MAX_RESTORED_SCROLLBACK_BYTES;
        while cut < out.len() && (out[cut] & 0b1100_0000) == 0b1000_0000 {
            cut += 1;
        }
        out.drain(..cut);
    }
    out
}

/// Spawn a Terminal Actor for a session.
pub fn spawn_actor(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        DEFAULT_DELTA_RING_CAPACITY,
        DELTA_COALESCE_MS,
        64,
        512,
        None,
        None,
        None,
        SessionMiddleware::default(),
    )
}

/// Spawn a Terminal Actor with a transport reconnect factory and lifecycle
/// callback (docs/02 §4.1, docs/05 §10.1).
pub fn spawn_actor_with_reconnect(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    reconnect: ReconnectSetup,
    state_callback: Option<StateCallback>,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        DEFAULT_DELTA_RING_CAPACITY,
        DELTA_COALESCE_MS,
        64,
        512,
        Some(reconnect),
        state_callback,
        None,
        SessionMiddleware::default(),
    )
}

/// Spawn a Terminal Actor with optional reconnect hooks (used by the Supervisor
/// to observe lifecycle transitions even for non-reconnecting adapters).
pub fn spawn_actor_with_hooks(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    reconnect: Option<ReconnectSetup>,
    state_callback: Option<StateCallback>,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        DEFAULT_DELTA_RING_CAPACITY,
        DELTA_COALESCE_MS,
        64,
        512,
        reconnect,
        state_callback,
        None,
        SessionMiddleware::default(),
    )
}

/// Spawn a Terminal Actor with optional lifecycle hooks and an optional session
/// log sink (docs/08). The sink is polled non-blockingly for output/input and
/// flushed/archived on close or EOF.
#[allow(clippy::too_many_arguments)]
pub fn spawn_actor_with_hooks_and_log(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    reconnect: Option<ReconnectSetup>,
    state_callback: Option<StateCallback>,
    logger: Option<Box<dyn SessionLogTarget>>,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        DEFAULT_DELTA_RING_CAPACITY,
        DELTA_COALESCE_MS,
        64,
        512,
        reconnect,
        state_callback,
        logger,
        SessionMiddleware::default(),
    )
}

/// Spawn a Terminal Actor with lifecycle hooks, an optional session log sink
/// and a session middleware instance (stream processing / login scripts).
#[allow(clippy::too_many_arguments)]
pub fn spawn_actor_with_hooks_and_log_and_middleware(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    reconnect: Option<ReconnectSetup>,
    state_callback: Option<StateCallback>,
    logger: Option<Box<dyn SessionLogTarget>>,
    middleware: SessionMiddleware,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        DEFAULT_DELTA_RING_CAPACITY,
        DELTA_COALESCE_MS,
        64,
        512,
        reconnect,
        state_callback,
        logger,
        middleware,
    )
}

/// Spawn a Terminal Actor with lifecycle hooks, an optional session log sink,
/// a session middleware instance and an explicit terminal scrollback line
/// capacity (Core resolves the effective `terminal.scrollback_lines`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_actor_with_hooks_and_log_and_middleware_and_history(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    reconnect: Option<ReconnectSetup>,
    state_callback: Option<StateCallback>,
    logger: Option<Box<dyn SessionLogTarget>>,
    middleware: SessionMiddleware,
    history_lines: usize,
) -> ActorHandle {
    TerminalActor::spawn_with_history(
        session_id,
        revision,
        io,
        cols,
        rows,
        DEFAULT_DELTA_RING_CAPACITY,
        DELTA_COALESCE_MS,
        64,
        512,
        reconnect,
        state_callback,
        logger,
        middleware,
        history_lines,
    )
}

/// Spawn a Terminal Actor with a session middleware instance (used in tests).
#[allow(clippy::too_many_arguments)]
pub fn spawn_actor_with_middleware(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    middleware: SessionMiddleware,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        DEFAULT_DELTA_RING_CAPACITY,
        DELTA_COALESCE_MS,
        64,
        512,
        None,
        None,
        None,
        middleware,
    )
}

/// Spawn a Terminal Actor with custom tuning (used in tests).
#[allow(clippy::too_many_arguments)]
pub fn spawn_actor_with_options(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    ring_capacity: usize,
    coalesce_ms: u64,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        ring_capacity.max(1),
        coalesce_ms,
        64,
        512,
        None,
        None,
        None,
        SessionMiddleware::default(),
    )
}

/// Spawn a Terminal Actor with custom tuning and an optional session log sink
/// (used by session logging tests).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn spawn_actor_with_options_and_log(
    session_id: String,
    revision: u64,
    io: Box<dyn TerminalIo>,
    cols: u16,
    rows: u16,
    ring_capacity: usize,
    coalesce_ms: u64,
    logger: Option<Box<dyn SessionLogTarget>>,
) -> ActorHandle {
    TerminalActor::spawn(
        session_id,
        revision,
        io,
        cols,
        rows,
        ring_capacity.max(1),
        coalesce_ms,
        64,
        512,
        None,
        None,
        logger,
        SessionMiddleware::default(),
    )
}

/// Mock adapter for unit tests.
#[cfg(test)]
pub struct MockIo {
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
    pub written: Vec<Vec<u8>>,
    written_log: Option<std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>>,
    pub resizes: Vec<(u16, u16, u16, u16)>,
    pub close_calls: usize,
    close_count: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    status: TransportStatus,
    keep_alive: bool,
    fail_reads: bool,
}

#[cfg(test)]
impl MockIo {
    pub fn new(chunks: Vec<Vec<u8>>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        for c in chunks {
            let _ = tx.send(c);
        }
        Self {
            rx,
            written: Vec::new(),
            written_log: None,
            resizes: Vec::new(),
            close_calls: 0,
            close_count: None,
            status: TransportStatus::Connected,
            keep_alive: true,
            fail_reads: false,
        }
    }

    /// Emit chunks at a fixed interval, letting the coalescing tick fire between them.
    pub fn delayed(chunks: Vec<Vec<u8>>, interval_ms: u64) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            for c in chunks {
                tokio::time::sleep(Duration::from_millis(interval_ms)).await;
                if tx.send(c).is_err() {
                    break;
                }
            }
        });
        Self {
            rx,
            written: Vec::new(),
            written_log: None,
            resizes: Vec::new(),
            close_calls: 0,
            close_count: None,
            status: TransportStatus::Connected,
            keep_alive: true,
            fail_reads: false,
        }
    }

    /// Mirror written chunks into a shared log so tests can inspect them after
    /// the actor takes ownership of the adapter.
    pub fn with_written_log(
        mut self,
        log: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    ) -> Self {
        self.written_log = Some(log);
        self
    }

    /// Record close() calls in a shared counter so tests can assert that a
    /// manual reconnect closed the old transport before invoking the factory.
    pub fn with_close_count(
        mut self,
        count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> Self {
        self.close_count = Some(count);
        self
    }

    /// Signal EOF so the actor terminates on its own.
    pub fn with_eof(mut self) -> Self {
        self.keep_alive = false;
        self
    }

    /// Signal an I/O error instead of EOF after buffered chunks.
    pub fn with_read_error(mut self) -> Self {
        self.fail_reads = true;
        self.keep_alive = false;
        self
    }
}

#[cfg(test)]
#[async_trait::async_trait]
impl TerminalIo for MockIo {
    async fn read_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        match self.rx.recv().await {
            Some(c) => Ok(Some(c)),
            None => {
                if self.keep_alive {
                    std::future::pending::<()>().await;
                }
                if self.fail_reads {
                    self.status = TransportStatus::Failed;
                    Err(io::Error::other("mock transport error"))
                } else {
                    Ok(None) // EOF terminates the actor
                }
            }
        }
    }

    async fn write_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        if self.status != TransportStatus::Connected {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "mock transport is not connected",
            ));
        }
        if let Some(log) = self.written_log.as_ref() {
            log.lock().unwrap().push(data.to_vec());
        }
        self.written.push(data.to_vec());
        Ok(())
    }

    async fn resize(&mut self, cols: u16, rows: u16, pw: u16, ph: u16) -> io::Result<()> {
        self.resizes.push((cols, rows, pw, ph));
        Ok(())
    }

    async fn close(&mut self) -> io::Result<()> {
        self.close_calls += 1;
        if let Some(count) = self.close_count.as_ref() {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.status = TransportStatus::Closed;
        Ok(())
    }

    fn status(&self) -> TransportStatus {
        self.status
    }
}

#[cfg(test)]
mod tests;
