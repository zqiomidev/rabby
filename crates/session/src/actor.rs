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
    task::{Context, Poll},
    time::Duration,
};

use rabby_protocol::{
    SessionStats, TerminalDelta, TerminalSnapshot, TerminalSnapshotSlice,
};
use rabby_terminal_model::Terminal;
use tokio::sync::{broadcast, mpsc, oneshot};

use rabby_logging::{SessionLogTarget, SESSION_CLOSE_TIMEOUT};

use crate::{
    io::TerminalIo,
    middleware::SessionMiddleware,
    reconnect::{IoConnectFuture, ReconnectFactory, ReconnectPolicy, ReconnectSetup, StateCallback},
    triggers::{AutomationEngine, TriggerRuleSpec},
    SessionError, SessionState,
};
#[cfg(test)]
use crate::io::TransportStatus;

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
    /// Reconnect the transport in place. Returns after the attempt has been
    /// accepted/started (state events report the final outcome). Repeated
    /// requests while already reconnecting are coalesced.
    Reconnect {
        reply: oneshot::Sender<Result<(), SessionError>>,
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
    Close(oneshot::Sender<()>),
}

#[derive(Debug, Clone)]
pub struct ActorHandle {
    pub session_id: String,
    cmd_tx: mpsc::Sender<ActorCommand>,
    delta_tx: broadcast::Sender<TerminalDelta>,
}

impl ActorHandle {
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

    pub fn subscribe(&self) -> broadcast::Receiver<TerminalDelta> {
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

    /// Request an in-place reconnect of this session's transport. Keeps the
    /// same session id, terminal model, scrollback and `seq`.
    pub async fn reconnect(&self) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.cmd_tx
            .send(ActorCommand::Reconnect { reply: tx })
            .await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?;
        rx.await
            .map_err(|_| SessionError::ActorStopped(self.session_id.clone()))?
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
    ring: VecDeque<TerminalDelta>,
    ring_capacity: usize,
    delta_tx: broadcast::Sender<TerminalDelta>,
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
    /// Core-native continuous trigger engine (empty when no triggers apply).
    automation: AutomationEngine,
}

impl ActorState {
    fn push_delta(&mut self, delta: TerminalDelta) {
        self.snapshot_cache = None;
        if self.ring.len() >= self.ring_capacity {
            self.ring.pop_front();
        }
        self.ring.push_back(delta.clone());
        let _ = self.delta_tx.send(delta);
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
        // Core-native continuous triggers: match the raw output bytes (before
        // any middleware display transformation) on the synchronous ingest path
        // so matches cannot be dropped by bounded async event queues.
        if !self.automation.is_empty() {
            let sends = self.automation.on_output(bytes, std::time::Instant::now());
            if !sends.is_empty() {
                match io.write_bytes(&sends).await {
                    Ok(()) => {
                        self.stats.input_bytes =
                            self.stats.input_bytes.saturating_add(sends.len() as u64);
                    }
                    Err(e) => {
                        tracing::warn!(session = %self.session_id, error = %e, "trigger action write failed");
                    }
                }
            }
        }
        let bytes: &[u8] = display.as_ref();
        if bytes.is_empty() {
            return;
        }
        self.terminal.feed(bytes);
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
        let mut terminal = Terminal::with_history(session_id.clone(), cols, rows, history_lines);
        terminal.set_revision(revision);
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
                automation: AutomationEngine::default(),
            },
            io: Some(io),
            link: LinkStatus::Active,
            reconnect: reconnect.map(|setup| ReconnectRuntime {
                policy: setup.policy,
                factory: setup.factory,
            }),
            reconnect_state: None,
            state_callback,
            logger,
            last_resize: None,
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
        }
    }

    fn notify_state(&self, state: SessionState) {
        if let Some(cb) = &self.state_callback {
            cb(state);
        }
    }

    async fn run(mut self) {
        // Session start: send any leading unconditional login scripts.
        let initial_sends = self.state.middleware.start();
        if !initial_sends.is_empty() {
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
        let mut tick = tokio::time::interval(self.coalesce);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;

        enum Step {
            Cmd(Option<ActorCommand>),
            Read(io::Result<Option<Vec<u8>>>),
            Reconnect(ReconnectEvent),
            Tick,
            IdleFlush,
        }

        // Low-latency trailing flush after a burst of output ends (see
        // `DELTA_IDLE_FLUSH_MS`); `None` = nothing pending.
        let mut idle_deadline: Option<tokio::time::Instant> = None;

        loop {
            if self.link == LinkStatus::Closed {
                break;
            }
            let step = {
                let io = &mut self.io;
                let rs = &mut self.reconnect_state;
                let cfg = &self.reconnect;
                let cmd_rx = &mut self.cmd_rx;
                let tick_ref = &mut tick;
                let idle_at = idle_deadline;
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
            }
        }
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

    /// Transport EOF/error: either enter the reconnect state machine (only for
    /// adapters with an independent transport layer) or finish the session.
    async fn on_transport_lost(&mut self) {
        self.state.flush_delta();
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
        if let Some((cols, rows, pixel_width, pixel_height)) = self.last_resize {
            if let Err(e) = io.resize(cols, rows, pixel_width, pixel_height).await {
                tracing::warn!(session = %self.state.session_id, error = %e, "applying terminal size after reconnect failed");
            }
        }
        self.io = Some(io);
        self.link = LinkStatus::Active;
        self.reconnect_state = None;
        self.notify_state(SessionState::Connected);
        // Terminal resync (docs/05 §10.1): mark the whole viewport damaged so
        // the first delta after reconnect carries the full visible grid while
        // `seq` continues without gaps and scrollback history is preserved.
        let (cols, rows) = (self.state.terminal.cols(), self.state.terminal.rows());
        self.state.terminal.resize(cols, rows);
        self.state.snapshot_cache = None;
        self.state.dirty = true;
        self.state.flush_delta();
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
            Some(ActorCommand::SeedScrollback { text, reply }) => {
                if !text.is_empty() {
                    let normalized = normalize_scrollback_bytes(&text);
                    self.state.terminal.feed(&normalized);
                    self.state.snapshot_cache = None;
                    self.state.dirty = true;
                    self.state.flush_delta();
                }
                let _ = reply.send(());
            }
            Some(ActorCommand::UpdateTriggers { rules, reply }) => {
                self.state.automation.replace_rules(rules);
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
                let deltas = state
                    .ring
                    .iter()
                    .filter(|d| d.seq > last_seq)
                    .cloned()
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
                if self.link == LinkStatus::Active && self.io.is_some() {
                    // Already connected: idempotent no-op.
                    let _ = reply.send(Ok(()));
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
                // Start one immediate manual attempt. Success -> Connected,
                // failure -> Failed (retryable) while keeping the session,
                // terminal model and scrollback intact.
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
        self.status = TransportStatus::Closed;
        Ok(())
    }

    fn status(&self) -> TransportStatus {
        self.status
    }
}

#[cfg(test)]
mod tests {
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
        rx: &mut broadcast::Receiver<TerminalDelta>,
        needle: &str,
    ) -> Vec<TerminalDelta> {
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
        // While connected, reconnect is an idempotent no-op.
        handle.reconnect().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(handle.input(b"ok\r".to_vec()).await.is_ok());
        handle.close().await.unwrap();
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

    #[tokio::test]
    async fn trigger_fires_action_on_matching_output() {
        use rabby_profile::model::TriggerMatchMode;
        use crate::triggers::TriggerRuleSpec;
        let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
        let io = MockIo::new(vec![b"kernel panic: fatal\r\n".to_vec()])
            .with_written_log(Arc::clone(&written));
        let handle = spawn_actor("s-trigger".into(), 1, Box::new(io), 40, 6);
        handle
            .update_triggers(vec![TriggerRuleSpec {
                id: "panic".into(),
                command_id: "dmesg".into(),
                pattern: "panic:".into(),
                match_mode: TriggerMatchMode::Literal,
                case_sensitive: false,
                strip_ansi: true,
                line_buffered: true,
                scope: Default::default(),
                cooldown_ms: 0,
                max_fires: 1,
                window_ms: 0,
                action: b"dmesg\r".to_vec(),
            }])
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            if !written.lock().unwrap().is_empty() {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "trigger did not write");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(written.lock().unwrap().as_slice(), &[b"dmesg\r".to_vec()]);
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
}
