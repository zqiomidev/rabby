//! Session Supervisor: registry, state transitions, input routing and audit.

use std::{
    collections::BTreeMap,
    io,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, RwLock,
    },
};

use dotterm_protocol::{ClientSource, ConnectionType, SessionInfo, Target};
use tokio::sync::broadcast;

use crate::{
    actor::{
        spawn_actor_with_hooks_and_log_and_middleware_and_history, ActorHandle,
    },
    io::{TerminalIo, TransportStatus},
    middleware::SessionMiddleware,
    reconnect::{ReconnectSetup, StateCallback},
    state::{SessionState, StateMachine, StateTransitionError},
};

#[derive(Debug, Clone)]
pub enum SupervisorEvent {
    StateChanged {
        session_id: String,
        state: dotterm_protocol::SessionState,
    },
    Closed {
        session_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct SessionRecord {
    pub info: SessionInfo,
    pub state: StateMachine,
    pub actor: ActorHandle,
}

/// Structured audit record for `session.input` / `command.run`.
/// Never contains raw input bytes.
#[derive(Debug, Clone)]
pub struct InputAudit {
    pub source: ClientSource,
    pub target: Target,
    pub session_id: String,
    pub byte_len: usize,
}

/// Deferred session-log sink opener. Called once the supervisor has assigned
/// the session id; the builtin logging plugin opens the concrete sink.
pub type SessionLogOpener =
    Box<dyn FnOnce(&str, &str) -> Result<Box<dyn dotterm_logging::SessionLogTarget>, String> + Send>;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("session '{0}' not found")]
    NotFound(String),
    #[error("no connected session matches target {0:?}")]
    NoTarget(Target),
    #[error("session actor '{0}' stopped")]
    ActorStopped(String),
    #[error("session '{0}' is not connected; input rejected")]
    NotConnected(String),
    #[error("session logging error: {0}")]
    Logging(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error(transparent)]
    State(#[from] StateTransitionError),
}

pub struct SessionSupervisor {
    sessions: Arc<RwLock<BTreeMap<String, SessionRecord>>>,
    next_id: AtomicU64,
    event_tx: broadcast::Sender<SupervisorEvent>,
    /// Core-wide focused/active session used by `Target::Active` and by
    /// clients that omit an explicit session id.
    focused_session: RwLock<Option<String>>,
}

impl Default for SessionSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionSupervisor {
    pub fn new() -> Self {
        let (event_tx, _) = broadcast::channel(512);
        Self {
            sessions: Arc::new(RwLock::new(BTreeMap::new())),
            next_id: AtomicU64::new(1),
            event_tx,
            focused_session: RwLock::new(None),
        }
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<SupervisorEvent> {
        self.event_tx.subscribe()
    }

    /// Create a session using a transport adapter constructed by `io_factory`.
    pub fn create(
        &self,
        profile_id: &str,
        connection_type: ConnectionType,
        profile_revision: u64,
        io_factory: impl FnOnce() -> io::Result<Box<dyn TerminalIo>>,
        cols: u16,
        rows: u16,
    ) -> Result<SessionInfo, SessionError> {
        self.create_with_reconnect(
            profile_id,
            connection_type,
            profile_revision,
            io_factory,
            cols,
            rows,
            None,
        )
    }

    /// Create a session that can rebuild its transport per `runtime.reconnect`
    /// (SSH / Serial / Telnet; local PTY passes `None`).
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_reconnect(
        &self,
        profile_id: &str,
        connection_type: ConnectionType,
        profile_revision: u64,
        io_factory: impl FnOnce() -> io::Result<Box<dyn TerminalIo>>,
        cols: u16,
        rows: u16,
        reconnect: Option<ReconnectSetup>,
    ) -> Result<SessionInfo, SessionError> {
        self.create_with_logging(
            profile_id,
            connection_type,
            profile_revision,
            io_factory,
            cols,
            rows,
            reconnect,
            None,
        )
    }

    /// Create a session with an optional session log sink opener (docs/08).
    /// Logging is opt-in: `None` means no session log. The opener is supplied
    /// by the registered session-log extension provider (builtin logging Core
    /// plugin); Core never constructs concrete log writers itself. Failure to
    /// open the log file is logged as a warning and never prevents the session
    /// from opening.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_logging(
        &self,
        profile_id: &str,
        connection_type: ConnectionType,
        profile_revision: u64,
        io_factory: impl FnOnce() -> io::Result<Box<dyn TerminalIo>>,
        cols: u16,
        rows: u16,
        reconnect: Option<ReconnectSetup>,
        session_log: Option<SessionLogOpener>,
    ) -> Result<SessionInfo, SessionError> {
        self.create_with_logging_and_middleware(
            profile_id,
            connection_type,
            profile_revision,
            io_factory,
            cols,
            rows,
            reconnect,
            session_log,
            SessionMiddleware::default(),
        )
    }

    /// Create a session with an optional session log sink opener (docs/08),
    /// and a Tabby-style session middleware (stream processing, input
    /// backspace mapping and login scripts). An empty middleware is a no-op.
    /// Uses the default terminal scrollback capacity.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_logging_and_middleware(
        &self,
        profile_id: &str,
        connection_type: ConnectionType,
        profile_revision: u64,
        io_factory: impl FnOnce() -> io::Result<Box<dyn TerminalIo>>,
        cols: u16,
        rows: u16,
        reconnect: Option<ReconnectSetup>,
        session_log: Option<SessionLogOpener>,
        middleware: SessionMiddleware,
    ) -> Result<SessionInfo, SessionError> {
        self.create_with_scrollback(
            profile_id,
            connection_type,
            profile_revision,
            io_factory,
            cols,
            rows,
            reconnect,
            session_log,
            middleware,
            dotterm_terminal_model::DEFAULT_HISTORY_LINES,
        )
    }

    /// Create a session with an explicit terminal scrollback line capacity
    /// (`terminal.scrollback_lines` effective value resolved by Core; the
    /// terminal model still applies the per-session memory budget cap).
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_scrollback(
        &self,
        profile_id: &str,
        connection_type: ConnectionType,
        profile_revision: u64,
        io_factory: impl FnOnce() -> io::Result<Box<dyn TerminalIo>>,
        cols: u16,
        rows: u16,
        reconnect: Option<ReconnectSetup>,
        session_log: Option<SessionLogOpener>,
        middleware: SessionMiddleware,
        history_lines: usize,
    ) -> Result<SessionInfo, SessionError> {
        let id = format!("s-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let io = io_factory()?;
        let initial_state = match io.status() {
            TransportStatus::Connected => SessionState::Connected,
            TransportStatus::Failed => SessionState::Failed,
            _ => SessionState::Starting,
        };
        let mut sm = StateMachine::new();
        if initial_state != SessionState::Starting {
            sm.transition(initial_state)?;
        }
        let state_callback = self.actor_state_callback(&id);
        let logger: Option<Box<dyn dotterm_logging::SessionLogTarget>> =
            session_log.and_then(|open| match open(&id, profile_id) {
                Ok(sink) => Some(sink),
                Err(e) => {
                    tracing::warn!(
                        session = %id,
                        profile = %profile_id,
                        error = %e,
                        "failed to open session log; continuing without session logging"
                    );
                    None
                }
            });
        let recording = logger.is_some();
        let actor = spawn_actor_with_hooks_and_log_and_middleware_and_history(
            id.clone(),
            profile_revision,
            io,
            cols,
            rows,
            reconnect,
            Some(state_callback),
            logger,
            middleware,
            history_lines,
        );
        let info = SessionInfo {
            id: id.clone(),
            profile_id: profile_id.to_string(),
            state: initial_state.to_protocol(),
            connection_type,
            profile_revision,
            recording,
        };
        self.sessions.write().unwrap().insert(
            id.clone(),
            SessionRecord {
                info: info.clone(),
                state: sm,
                actor,
            },
        );
        self.emit(SupervisorEvent::StateChanged {
            session_id: id,
            state: info.state.clone(),
        });
        Ok(info)
    }

    /// Build the callback the actor uses to report lifecycle transitions
    /// (`Disconnected` / `Reconnecting` / `Connected` / `Failed` / `Closed`).
    fn actor_state_callback(&self, session_id: &str) -> StateCallback {
        let sessions = Arc::clone(&self.sessions);
        let event_tx = self.event_tx.clone();
        let id = session_id.to_string();
        Arc::new(move |next: SessionState| {
            let mut map = sessions.write().unwrap();
            let Some(record) = map.get_mut(&id) else {
                return;
            };
            if record.state.state() == next {
                return;
            }
            match record.state.transition(next) {
                Ok(_) => {
                    record.info.state = next.to_protocol();
                    let state = record.info.state.clone();
                    drop(map);
                    let _ = event_tx.send(SupervisorEvent::StateChanged {
                        session_id: id.clone(),
                        state,
                    });
                }
                Err(e) => {
                    tracing::debug!(session = %id, error = %e, "ignoring actor state transition");
                }
            }
        })
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        self.sessions
            .read()
            .unwrap()
            .values()
            .map(|r| r.info.clone())
            .collect()
    }

    pub fn get_info(&self, id: &str) -> Option<SessionInfo> {
        self.sessions.read().unwrap().get(id).map(|r| r.info.clone())
    }

    /// Query the focused session id (if any).
    pub fn focused_session(&self) -> Option<String> {
        self.focused_session.read().unwrap().clone()
    }

    /// Set or query the focused session. Setting validates the session exists
    /// and returns the newly focused id; `None` returns the current focus.
    pub fn focus(&self, session_id: Option<&str>) -> Result<Option<String>, SessionError> {
        match session_id {
            Some(id) => {
                let sessions = self.sessions.read().unwrap();
                if !sessions.contains_key(id) {
                    return Err(SessionError::NotFound(id.to_string()));
                }
                drop(sessions);
                *self.focused_session.write().unwrap() = Some(id.to_string());
                Ok(Some(id.to_string()))
            }
            None => Ok(self.focused_session()),
        }
    }

    /// Clear the focus when `session_id` was the focused session. When other
    /// sessions remain, focus falls back to the first connected (or first
    /// known) session so `active` routing keeps working.
    fn clear_focus_for(&self, session_id: &str) {
        let sessions = self.sessions.read().unwrap();
        let next = sessions
            .values()
            .find(|r| r.info.state == dotterm_protocol::SessionState::Connected)
            .or_else(|| sessions.values().next())
            .map(|r| r.info.id.clone());
        drop(sessions);
        let mut focus = self.focused_session.write().unwrap();
        if focus.as_deref() == Some(session_id) {
            *focus = next;
        }
    }

    pub fn actor(&self, id: &str) -> Option<ActorHandle> {
        self.sessions.read().unwrap().get(id).map(|r| r.actor.clone())
    }

    /// Explicit state transition (used when transport reports disconnect/failure).
    pub fn set_state(&self, id: &str, next: SessionState) -> Result<SessionInfo, SessionError> {
        let mut sessions = self.sessions.write().unwrap();
        let record = sessions.get_mut(id).ok_or_else(|| SessionError::NotFound(id.into()))?;
        record.state.transition(next)?;
        record.info.state = next.to_protocol();
        let info = record.info.clone();
        drop(sessions);
        self.emit(SupervisorEvent::StateChanged {
            session_id: id.to_string(),
            state: info.state.clone(),
        });
        Ok(info)
    }

    /// Resolve Target to concrete connected session ids.
    pub fn resolve_targets(&self, requested: &str, target: &Target) -> Result<Vec<String>, SessionError> {
        let sessions = self.sessions.read().unwrap();
        let connected: Vec<String> = sessions
            .values()
            .filter(|r| r.info.state == dotterm_protocol::SessionState::Connected)
            .map(|r| r.info.id.clone())
            .collect();
        match target {
            Target::Session(id) => {
                if !sessions.contains_key(id) {
                    return Err(SessionError::NotFound(id.clone()));
                }
                Ok(vec![id.clone()])
            }
            Target::Active => {
                let focused = self.focused_session.read().unwrap().clone();
                if let Some(focused_id) = focused {
                    if connected.iter().any(|x| x == &focused_id) {
                        return Ok(vec![focused_id]);
                    }
                }
                if connected.iter().any(|x| x == requested) {
                    Ok(vec![requested.to_string()])
                } else {
                    connected
                        .first()
                        .cloned()
                        .map(|x| vec![x])
                        .ok_or_else(|| SessionError::NoTarget(target.clone()))
                }
            }
            Target::AllSplits => {
                if connected.is_empty() {
                    Err(SessionError::NoTarget(target.clone()))
                } else {
                    Ok(connected)
                }
            }
        }
    }

    /// Unified Agent/GUI input entry point: routes bytes to target sessions
    /// and returns an audit record (never containing the bytes themselves).
    pub async fn input(
        &self,
        session_id: &str,
        target: &Target,
        data: Vec<u8>,
        source: ClientSource,
    ) -> Result<InputAudit, SessionError> {
        let targets = self.resolve_targets(session_id, target)?;
        let byte_len = data.len();
        for id in &targets {
            let actor = self.actor(id).ok_or_else(|| SessionError::NotFound(id.clone()))?;
            actor.input(data.clone()).await?;
        }
        let audit = InputAudit {
            source,
            target: target.clone(),
            session_id: session_id.to_string(),
            byte_len,
        };
        tracing::info!(
            source = ?audit.source,
            target = ?audit.target,
            session_id = %audit.session_id,
            byte_len = audit.byte_len,
            "session.input audit"
        );
        Ok(audit)
    }

    pub async fn resize(
        &self,
        session_id: &str,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> Result<(), SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.resize(cols, rows, pixel_width, pixel_height).await
    }

    pub async fn snapshot(&self, session_id: &str) -> Result<dotterm_protocol::TerminalSnapshot, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.snapshot().await
    }

    pub async fn snapshot_slice(
        &self,
        session_id: &str,
        start_row: u16,
        max_rows: u16,
    ) -> Result<dotterm_protocol::TerminalSnapshotSlice, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.snapshot_slice(start_row, max_rows).await
    }

    pub async fn deltas_since(
        &self,
        session_id: &str,
        last_seq: u64,
    ) -> Result<(Vec<dotterm_protocol::TerminalDelta>, bool), SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.deltas_since(last_seq).await
    }

    /// Scrollback history above the viewport (`session.history`).
    pub async fn history(
        &self,
        session_id: &str,
        max_lines: u32,
    ) -> Result<dotterm_protocol::TerminalHistory, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.history(max_lines).await
    }

    /// Bounded plain-text scrollback snapshot for `runtime.restore`.
    pub async fn scrollback_text(
        &self,
        session_id: &str,
        max_lines: usize,
        max_bytes: usize,
    ) -> Result<(String, bool), SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.scrollback_text(max_lines, max_bytes).await
    }

    /// Seed restored scrollback text into a session's terminal model.
    pub async fn seed_scrollback(&self, session_id: &str, text: String) -> Result<(), SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.seed_scrollback(text).await
    }

    pub fn subscribe_deltas(&self, session_id: &str) -> Result<broadcast::Receiver<dotterm_protocol::TerminalDelta>, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        Ok(actor.subscribe())
    }

    /// Reconnect a session's transport in place, preserving the same session
    /// id, terminal model, scrollback history and `seq`. Returns the latest
    /// `SessionInfo` after the attempt has been accepted/started; state events
    /// report Connected/Failed. Repeated calls while reconnecting coalesce.
    pub async fn reconnect(&self, session_id: &str) -> Result<SessionInfo, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.reconnect().await?;
        self.get_info(session_id)
            .ok_or_else(|| SessionError::NotFound(session_id.into()))
    }

    /// Per-session I/O and control counters (no contents/secrets).
    pub async fn stats(&self, session_id: &str) -> Result<dotterm_protocol::SessionStats, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.stats().await
    }

    /// Query or toggle live session-log recording; updates `SessionInfo::recording`.
    /// When `enabled`, the caller supplies a sink opened through the logging
    /// extension provider; when disabled the active sink is flushed/archived.
    pub async fn set_logging(
        &self,
        session_id: &str,
        enabled: bool,
        sink: Option<Box<dyn dotterm_logging::SessionLogTarget>>,
    ) -> Result<bool, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        let recording = actor.set_logging(enabled, sink).await?;
        if let Some(record) = self.sessions.write().unwrap().get_mut(session_id) {
            record.info.recording = recording;
        }
        Ok(recording)
    }

    pub async fn logging_status(&self, session_id: &str) -> Result<bool, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        let recording = actor.logging_status().await?;
        if let Some(record) = self.sessions.write().unwrap().get_mut(session_id) {
            record.info.recording = recording;
        }
        Ok(recording)
    }

    pub async fn close(&self, session_id: &str) -> Result<(), SessionError> {
        let actor = {
            let mut sessions = self.sessions.write().unwrap();
            let record = sessions
                .get_mut(session_id)
                .ok_or_else(|| SessionError::NotFound(session_id.into()))?;
            record.state.close();
            record.info.state = dotterm_protocol::SessionState::Closed;
            record.actor.clone()
        };
        actor.close().await?;
        {
            let mut sessions = self.sessions.write().unwrap();
            sessions.remove(session_id);
        }
        self.clear_focus_for(session_id);
        self.emit(SupervisorEvent::StateChanged {
            session_id: session_id.to_string(),
            state: dotterm_protocol::SessionState::Closed,
        });
        self.emit(SupervisorEvent::Closed {
            session_id: session_id.to_string(),
        });
        Ok(())
    }

    pub fn session_count(&self) -> usize {
        self.sessions.read().unwrap().len()
    }

    /// Close every open session (used by Core graceful shutdown). Returns how
    /// many sessions were closed; individual errors are logged and do not stop
    /// the remaining cleanup.
    pub async fn close_all(&self) -> usize {
        let ids: Vec<String> = self.sessions.read().unwrap().keys().cloned().collect();
        let mut closed = 0;
        for id in ids {
            match self.close(&id).await {
                Ok(()) => closed += 1,
                Err(e) => tracing::warn!(session = %id, error = %e, "failed to close session"),
            }
        }
        closed
    }

    fn emit(&self, event: SupervisorEvent) {
        let _ = self.event_tx.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::MockIo;
    use dotterm_protocol::SessionState as ProtoState;

    #[tokio::test]
    async fn create_list_state_close() {
        let sup = SessionSupervisor::new();
        let info = sup
            .create(
                "windows-pwsh",
                ConnectionType::Local,
                3,
                || Ok(Box::new(MockIo::new(vec![]))),
                80,
                24,
            )
            .unwrap();
        assert_eq!(info.id, "s-1");
        assert_eq!(info.state, ProtoState::Connected);
        assert_eq!(info.profile_revision, 3);
        assert_eq!(sup.list().len(), 1);
        let disconnected = sup.set_state("s-1", SessionState::Disconnected).unwrap();
        assert_eq!(disconnected.state, ProtoState::Disconnected);
        sup.set_state("s-1", SessionState::Reconnecting).unwrap();
        assert!(sup.set_state("s-1", SessionState::Connected).is_ok());
        assert!(sup.set_state("s-1", SessionState::Reconnecting).is_err());
        sup.close("s-1").await.unwrap();
        assert_eq!(sup.session_count(), 0);
        assert!(sup.get_info("s-1").is_none());
    }

    #[tokio::test]
    async fn input_target_routing_and_audit() {
        let sup = SessionSupervisor::new();
        for _ in 0..2 {
            sup.create(
                "windows-pwsh",
                ConnectionType::Local,
                1,
                || Ok(Box::new(MockIo::new(vec![]))),
                80,
                24,
            )
            .unwrap();
        }
        let audit = sup
            .input("s-2", &Target::Active, b"echo hi\r".to_vec(), ClientSource::Mcp)
            .await
            .unwrap();
        assert_eq!(audit.source, ClientSource::Mcp);
        assert_eq!(audit.byte_len, 8);
        assert!(sup
            .input("s-1", &Target::AllSplits, b"ls\r".to_vec(), ClientSource::Cli)
            .await
            .is_ok());
        assert!(sup
            .input("s-1", &Target::Session("missing".into()), b"x".to_vec(), ClientSource::Cli)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn focus_selects_active_target_and_falls_back_on_close() {
        let sup = SessionSupervisor::new();
        for _ in 0..3 {
            sup.create(
                "windows-pwsh",
                ConnectionType::Local,
                1,
                || Ok(Box::new(MockIo::new(vec![]))),
                80,
                24,
            )
            .unwrap();
        }
        assert_eq!(sup.focused_session(), None);
        assert_eq!(sup.focus(Some("s-2")).unwrap().as_deref(), Some("s-2"));
        assert_eq!(sup.focused_session().as_deref(), Some("s-2"));
        assert!(matches!(sup.focus(Some("missing")), Err(SessionError::NotFound(_))));
        // Active routing follows the focused session even when another id is
        // supplied as a hint.
        assert_eq!(sup.resolve_targets("s-1", &Target::Active).unwrap(), vec!["s-2".to_string()]);
        let audit = sup
            .input("s-1", &Target::Active, b"x".to_vec(), ClientSource::Cli)
            .await
            .unwrap();
        assert_eq!(audit.session_id, "s-1"); // audit keeps the request hint
        // Closing the focused session falls back to a remaining session.
        sup.close("s-2").await.unwrap();
        assert!(matches!(sup.focused_session().as_deref(), Some("s-1") | Some("s-3")));
        sup.close("s-1").await.unwrap();
        let last = sup.focused_session();
        if let Some(id) = last {
            sup.close(&id).await.unwrap();
        }
        assert_eq!(sup.focused_session(), None);
        assert!(sup.close("missing").await.is_err());
    }

    #[tokio::test]
    async fn reconnect_updates_supervisor_state_and_events() {
        use crate::reconnect::{IoConnectFuture, ReconnectFactory, ReconnectPolicy, ReconnectSetup};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let sup = SessionSupervisor::new();
        let mut events = sup.subscribe_events();
        let calls = Arc::new(AtomicUsize::new(0));
        let factory: ReconnectFactory = {
            let calls = Arc::clone(&calls);
            Arc::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    Ok(Box::new(MockIo::new(vec![b"back-online\r\n".to_vec()]))
                        as Box<dyn TerminalIo>)
                }) as IoConnectFuture
            })
        };
        let info = sup
            .create_with_reconnect(
                "ssh-it",
                ConnectionType::Ssh,
                2,
                || Ok(Box::new(MockIo::new(vec![b"hello\r\n".to_vec()]).with_eof())),
                80,
                24,
                Some(ReconnectSetup {
                    policy: ReconnectPolicy {
                        enabled: true,
                        max_retries: 2,
                        initial_backoff_ms: 20,
                        max_backoff_ms: 40,
                    },
                    factory,
                }),
            )
            .unwrap();
        let id = info.id.clone();
        // Wait until the actor reconnects and the supervisor reflects Connected again.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let snap = sup.snapshot(&id).await.unwrap();
            let text = snap
                .lines
                .iter()
                .map(dotterm_terminal_model::line_text)
                .collect::<Vec<_>>()
                .join("\n");
            let state = sup.get_info(&id).unwrap().state;
            if text.contains("back-online") && state == ProtoState::Connected {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "session did not reconnect: state={state:?} text={text:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Events include Disconnected -> Reconnecting -> Connected transitions.
        let mut seen_states = Vec::new();
        while let Ok(ev) = events.try_recv() {
            if let SupervisorEvent::StateChanged { session_id, state } = ev {
                if session_id == id {
                    seen_states.push(state);
                }
            }
        }
        assert!(seen_states.contains(&ProtoState::Disconnected), "{seen_states:?}");
        assert!(seen_states.contains(&ProtoState::Reconnecting), "{seen_states:?}");
        assert_eq!(seen_states.last(), Some(&ProtoState::Connected), "{seen_states:?}");
        assert_eq!(sup.close_all().await, 1);
        assert_eq!(sup.session_count(), 0);
    }

    #[tokio::test]
    async fn input_during_reconnect_maps_to_not_connected() {
        use crate::reconnect::{IoConnectFuture, ReconnectFactory, ReconnectPolicy, ReconnectSetup};

        let sup = SessionSupervisor::new();
        let factory: ReconnectFactory = Arc::new(|| {
            Box::pin(std::future::pending::<io::Result<Box<dyn TerminalIo>>>())
                as IoConnectFuture
        });
        let info = sup
            .create_with_reconnect(
                "telnet-it",
                ConnectionType::Telnet,
                1,
                || Ok(Box::new(MockIo::new(vec![]).with_eof())),
                80,
                24,
                Some(ReconnectSetup {
                    policy: ReconnectPolicy {
                        enabled: true,
                        max_retries: 2,
                        initial_backoff_ms: 5_000,
                        max_backoff_ms: 5_000,
                    },
                    factory,
                }),
            )
            .unwrap();
        let id = info.id.clone();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while sup.get_info(&id).unwrap().state != ProtoState::Reconnecting {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let err = sup
            .input(&id, &Target::Session(id.clone()), b"x".to_vec(), ClientSource::Cli)
            .await
            .unwrap_err();
        assert!(matches!(err, SessionError::NotConnected(ref s) if s == &id), "{err:?}");
        // Active/AllSplits targets skip reconnecting sessions.
        assert!(matches!(
            sup.input(&id, &Target::AllSplits, b"x".to_vec(), ClientSource::Cli).await,
            Err(SessionError::NoTarget(Target::AllSplits))
        ));
        sup.close(&id).await.unwrap();
        assert_eq!(sup.session_count(), 0);
    }

    #[tokio::test]
    async fn create_with_scrollback_caps_history_by_configuration() {
        let sup = SessionSupervisor::new();
        let payload = |start: usize| -> Vec<u8> {
            (start..start + 1500)
                .map(|i| format!("line-{i}\r\n"))
                .collect::<String>()
                .into_bytes()
        };
        let wait_last = |id: String, marker: String| {
            let sup = &sup;
            async move {
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
                loop {
                    let snap = sup.snapshot(&id).await.unwrap();
                    let text = snap
                        .lines
                        .iter()
                        .map(dotterm_terminal_model::line_text)
                        .collect::<Vec<_>>()
                        .join("\n");
                    if text.contains(&marker) {
                        break;
                    }
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "marker {marker} never rendered"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            }
        };

        let info = sup
            .create_with_scrollback(
                "windows-pwsh",
                ConnectionType::Local,
                1,
                || Ok(Box::new(MockIo::new(vec![payload(0)]))),
                80,
                24,
                None,
                None,
                SessionMiddleware::default(),
                1_000,
            )
            .unwrap();
        wait_last(info.id.clone(), "line-1499".into()).await;
        let history = sup.history(&info.id, 0).await.unwrap();
        assert_eq!(history.total_lines, 1_000, "configured 1000-line history must be enforced");
        sup.close(&info.id).await.unwrap();

        let info2 = sup
            .create_with_scrollback(
                "windows-pwsh",
                ConnectionType::Local,
                1,
                || Ok(Box::new(MockIo::new(vec![payload(2_000)]))),
                80,
                24,
                None,
                None,
                SessionMiddleware::default(),
                100_000,
            )
            .unwrap();
        wait_last(info2.id.clone(), "line-3499".into()).await;
        let history2 = sup.history(&info2.id, 0).await.unwrap();
        assert!(
            history2.total_lines > 1_000 && history2.total_lines < 1_500,
            "larger configured capacity keeps more history, got {}",
            history2.total_lines
        );
        sup.close(&info2.id).await.unwrap();
        assert_eq!(sup.session_count(), 0);
    }

    #[tokio::test]
    async fn close_all_closes_every_session() {
        let sup = SessionSupervisor::new();
        for _ in 0..3 {
            sup.create(
                "windows-pwsh",
                ConnectionType::Local,
                1,
                || Ok(Box::new(MockIo::new(vec![]))),
                80,
                24,
            )
            .unwrap();
        }
        assert_eq!(sup.close_all().await, 3);
        assert_eq!(sup.session_count(), 0);
    }
}
