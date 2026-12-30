//! Session Supervisor: registry, state transitions, input routing and audit.

use std::{
    collections::BTreeMap,
    io,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, OnceLock, RwLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use rabby_protocol::{ClientSource, ConnectionType, SessionInfo, Target};
use tokio::sync::{broadcast, watch};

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
        state: rabby_protocol::SessionState,
    },
    Renamed {
        session_id: String,
        display_name: String,
        alias: Option<String>,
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
    /// Profile display name resolved at open/profile-change time.
    profile_name: Option<String>,
    /// Profile `disable_dynamic_title`: ignore OSC title updates for naming.
    disable_dynamic_title: bool,
    /// Latest OSC title reported by the terminal emulator (sanitized).
    dynamic_title: Option<String>,
}

/// Optional creation overrides used by Core (restore/session naming). The
/// simpler `create*` wrappers use defaults.
#[derive(Debug)]
pub struct SessionCreateOptions {
    /// Explicit id (used by `runtime.restore` so persisted state/references by
    /// session id continue to apply). New sessions leave this `None` so the
    /// supervisor assigns a globally unique id.
    pub explicit_id: Option<String>,
    /// Persisted explicit alias (restored sessions).
    pub alias: Option<String>,
    /// Profile display name (fallback when alias/title do not apply).
    pub profile_name: Option<String>,
    /// Profile `disable_dynamic_title`.
    pub disable_dynamic_title: bool,
    /// Tabby-style stream/input/login-script middleware.
    pub middleware: SessionMiddleware,
    /// Terminal scrollback line capacity.
    pub history_lines: usize,
}

impl Default for SessionCreateOptions {
    fn default() -> Self {
        Self {
            explicit_id: None,
            alias: None,
            profile_name: None,
            disable_dynamic_title: false,
            middleware: SessionMiddleware::default(),
            history_lines: rabby_terminal_model::DEFAULT_HISTORY_LINES,
        }
    }
}

/// Process-start namespace for generated session ids: `s-<epoch>-<counter>`.
/// Combining a per-process startup seed with a process-global counter means a
/// restarted Core never reuses an id from a previous run (even without a
/// runtime-state file), and concurrent supervisors inside one process never
/// collide either.
fn session_id_namespace() -> &'static str {
    static NAMESPACE: OnceLock<String> = OnceLock::new();
    NAMESPACE.get_or_init(|| {
        let since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let nanos = since_epoch.as_nanos() as u64;
        let pid = u64::from(std::process::id());
        let seed = nanos ^ pid.rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15;
        format!("s-{:010x}-", seed & 0xff_ffff_ffff)
    })
}

static NEXT_SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_generated_session_id() -> String {
    format!(
        "{}{}",
        session_id_namespace(),
        NEXT_SESSION_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// Sanitize a session display alias / OSC title: strip control characters,
/// trim, collapse empty to `None`, bound length.
pub fn sanitize_session_display(raw: &str, max_chars: usize) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    if cleaned.is_empty() {
        return None;
    }
    let bounded: String = cleaned.chars().take(max_chars).collect();
    Some(bounded.trim().to_string()).filter(|s| !s.is_empty())
}

/// Unified session display-name resolution (docs/02 §4/§5.4):
/// explicit alias > OSC dynamic title (unless disabled) > Profile name >
/// Profile id.
pub fn resolve_session_display_name(
    alias: Option<&str>,
    dynamic_title: Option<&str>,
    disable_dynamic_title: bool,
    profile_name: Option<&str>,
    profile_id: &str,
) -> String {
    fn non_empty(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|v| !v.is_empty())
    }
    if let Some(alias) = non_empty(alias) {
        return alias.to_string();
    }
    if !disable_dynamic_title {
        if let Some(title) = non_empty(dynamic_title) {
            return title.to_string();
        }
    }
    if let Some(name) = non_empty(profile_name) {
        return name.to_string();
    }
    profile_id.trim().to_string()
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
    Box<dyn FnOnce(&str, &str) -> Result<Box<dyn rabby_logging::SessionLogTarget>, String> + Send>;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("session '{0}' not found")]
    NotFound(String),
    #[error("session '{0}' already exists")]
    AlreadyExists(String),
    #[error("invalid session id '{0}'")]
    InvalidId(String),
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
            rabby_terminal_model::DEFAULT_HISTORY_LINES,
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
        self.create_session(
            profile_id,
            connection_type,
            profile_revision,
            cols,
            rows,
            reconnect,
            session_log,
            SessionCreateOptions {
                middleware,
                history_lines,
                ..Default::default()
            },
            io_factory,
        )
    }

    /// Master session creation entry point. Existing wrappers delegate here;
    /// Core uses it directly when restoring persisted sessions (explicit id +
    /// alias) or supplying Profile naming metadata.
    #[allow(clippy::too_many_arguments)]
    pub fn create_session(
        &self,
        profile_id: &str,
        connection_type: ConnectionType,
        profile_revision: u64,
        cols: u16,
        rows: u16,
        reconnect: Option<ReconnectSetup>,
        session_log: Option<SessionLogOpener>,
        options: SessionCreateOptions,
        io_factory: impl FnOnce() -> io::Result<Box<dyn TerminalIo>>,
    ) -> Result<SessionInfo, SessionError> {
        let id = match options.explicit_id {
            Some(explicit) => {
                let id = explicit.trim().to_string();
                if id.is_empty() {
                    return Err(SessionError::InvalidId(explicit));
                }
                if self
                    .sessions
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .contains_key(&id)
                {
                    return Err(SessionError::AlreadyExists(id));
                }
                id
            }
            None => {
                // Generated ids include a per-process startup namespace so a
                // Core restart never reuses a previous run's id.
                let existing = self.sessions.read().unwrap_or_else(|p| p.into_inner());
                loop {
                    let candidate = next_generated_session_id();
                    if !existing.contains_key(&candidate) {
                        break candidate;
                    }
                }
            }
        };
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
        let logger: Option<Box<dyn rabby_logging::SessionLogTarget>> =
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
        let alias = options
            .alias
            .as_deref()
            .and_then(|value| sanitize_session_display(value, 128));
        let profile_name = options
            .profile_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let display_name = resolve_session_display_name(
            alias.as_deref(),
            None,
            options.disable_dynamic_title,
            profile_name.as_deref(),
            profile_id,
        );
        let actor = spawn_actor_with_hooks_and_log_and_middleware_and_history(
            id.clone(),
            profile_revision,
            io,
            cols,
            rows,
            reconnect,
            Some(state_callback),
            logger,
            options.middleware,
            options.history_lines,
        );
        let info = SessionInfo {
            id: id.clone(),
            profile_id: profile_id.to_string(),
            state: initial_state.to_protocol(),
            connection_type,
            profile_revision,
            recording,
            display_name,
            alias,
        };
        self.sessions.write().unwrap().insert(
            id.clone(),
            SessionRecord {
                info: info.clone(),
                state: sm,
                actor,
                profile_name,
                disable_dynamic_title: options.disable_dynamic_title,
                dynamic_title: None,
            },
        );
        self.emit(SupervisorEvent::StateChanged {
            session_id: id,
            state: info.state.clone(),
        });
        Ok(info)
    }

    /// Observe the session's latest OSC title (initial value included).
    pub fn subscribe_title(&self, session_id: &str) -> Option<watch::Receiver<Option<String>>> {
        self.sessions
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(session_id)
            .map(|record| record.actor.subscribe_title())
    }

    /// Set (`Some`) or clear (`None`) the explicit per-session display alias.
    /// Ids are immutable and always remain the addressing key.
    pub fn rename(&self, session_id: &str, alias: Option<&str>) -> Result<SessionInfo, SessionError> {
        let new_alias = alias.and_then(|value| sanitize_session_display(value, 128));
        let info = {
            let mut sessions = self.sessions.write().unwrap_or_else(|p| p.into_inner());
            let record = sessions
                .get_mut(session_id)
                .ok_or_else(|| SessionError::NotFound(session_id.to_string()))?;
            record.info.alias = new_alias;
            record.info.display_name = resolve_session_display_name(
                record.info.alias.as_deref(),
                record.dynamic_title.as_deref(),
                record.disable_dynamic_title,
                record.profile_name.as_deref(),
                &record.info.profile_id,
            );
            record.info.clone()
        };
        self.emit(SupervisorEvent::Renamed {
            session_id: info.id.clone(),
            display_name: info.display_name.clone(),
            alias: info.alias.clone(),
        });
        Ok(info)
    }

    /// Update the latest OSC dynamic title (sanitized). Ignored when the
    /// Profile sets `disable_dynamic_title`. Returns the updated info only when
    /// the resolved display name changed.
    pub fn set_dynamic_title(
        &self,
        session_id: &str,
        title: Option<&str>,
    ) -> Option<SessionInfo> {
        let sanitized = title.and_then(|value| sanitize_session_display(value, 256));
        let changed = {
            let mut sessions = self.sessions.write().unwrap_or_else(|p| p.into_inner());
            let record = sessions.get_mut(session_id)?;
            if record.disable_dynamic_title {
                return None;
            }
            if record.dynamic_title == sanitized {
                return None;
            }
            record.dynamic_title = sanitized;
            let display = resolve_session_display_name(
                record.info.alias.as_deref(),
                record.dynamic_title.as_deref(),
                record.disable_dynamic_title,
                record.profile_name.as_deref(),
                &record.info.profile_id,
            );
            if display == record.info.display_name {
                None
            } else {
                record.info.display_name = display;
                Some(record.info.clone())
            }
        }?;
        self.emit(SupervisorEvent::Renamed {
            session_id: changed.id.clone(),
            display_name: changed.display_name.clone(),
            alias: changed.alias.clone(),
        });
        Some(changed)
    }

    /// Refresh Profile-derived naming for all open sessions of a Profile
    /// (after the Profile was renamed or `disable_dynamic_title` changed).
    /// Explicit aliases always win; sessions without an alias recompute their
    /// default name (OSC dynamic title still outranks Profile name).
    pub fn refresh_profile_naming(
        &self,
        profile_id: &str,
        profile_name: Option<&str>,
        disable_dynamic_title: bool,
    ) -> Vec<SessionInfo> {
        let profile_name = profile_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let mut changed = Vec::new();
        let mut sessions = self.sessions.write().unwrap_or_else(|p| p.into_inner());
        for record in sessions.values_mut() {
            if record.info.profile_id != profile_id {
                continue;
            }
            record.profile_name = profile_name.clone();
            record.disable_dynamic_title = disable_dynamic_title;
            let display = resolve_session_display_name(
                record.info.alias.as_deref(),
                record.dynamic_title.as_deref(),
                disable_dynamic_title,
                record.profile_name.as_deref(),
                &record.info.profile_id,
            );
            if display != record.info.display_name {
                record.info.display_name = display;
                changed.push(record.info.clone());
            }
        }
        drop(sessions);
        for info in &changed {
            self.emit(SupervisorEvent::Renamed {
                session_id: info.id.clone(),
                display_name: info.display_name.clone(),
                alias: info.alias.clone(),
            });
        }
        changed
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
            .find(|r| r.info.state == rabby_protocol::SessionState::Connected)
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
            .filter(|r| r.info.state == rabby_protocol::SessionState::Connected)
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

    pub async fn snapshot(&self, session_id: &str) -> Result<rabby_protocol::TerminalSnapshot, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.snapshot().await
    }

    pub async fn snapshot_slice(
        &self,
        session_id: &str,
        start_row: u16,
        max_rows: u16,
    ) -> Result<rabby_protocol::TerminalSnapshotSlice, SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.snapshot_slice(start_row, max_rows).await
    }

    pub async fn deltas_since(
        &self,
        session_id: &str,
        last_seq: u64,
    ) -> Result<(Vec<rabby_protocol::TerminalDelta>, bool), SessionError> {
        let actor = self.actor(session_id).ok_or_else(|| SessionError::NotFound(session_id.into()))?;
        actor.deltas_since(last_seq).await
    }

    /// Scrollback history above the viewport (`session.history`).
    pub async fn history(
        &self,
        session_id: &str,
        max_lines: u32,
    ) -> Result<rabby_protocol::TerminalHistory, SessionError> {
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

    pub fn subscribe_deltas(&self, session_id: &str) -> Result<broadcast::Receiver<rabby_protocol::TerminalDelta>, SessionError> {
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
    pub async fn stats(&self, session_id: &str) -> Result<rabby_protocol::SessionStats, SessionError> {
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
        sink: Option<Box<dyn rabby_logging::SessionLogTarget>>,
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
            record.info.state = rabby_protocol::SessionState::Closed;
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
            state: rabby_protocol::SessionState::Closed,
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
    use rabby_protocol::SessionState as ProtoState;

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
        assert!(info.id.starts_with("s-"), "generated id: {}", info.id);
        assert_ne!(info.id, "s-1", "generated ids carry a startup namespace");
        assert_eq!(info.display_name, "windows-pwsh");
        assert_eq!(info.alias, None);
        assert_eq!(info.state, ProtoState::Connected);
        assert_eq!(info.profile_revision, 3);
        assert_eq!(sup.list().len(), 1);
        let id = info.id.clone();
        let disconnected = sup.set_state(&id, SessionState::Disconnected).unwrap();
        assert_eq!(disconnected.state, ProtoState::Disconnected);
        sup.set_state(&id, SessionState::Reconnecting).unwrap();
        assert!(sup.set_state(&id, SessionState::Connected).is_ok());
        assert!(sup.set_state(&id, SessionState::Reconnecting).is_err());
        sup.close(&id).await.unwrap();
        assert_eq!(sup.session_count(), 0);
        assert!(sup.get_info(&id).is_none());
    }

    #[tokio::test]
    async fn input_target_routing_and_audit() {
        let sup = SessionSupervisor::new();
        let mut ids = Vec::new();
        for _ in 0..2 {
            let info = sup
                .create(
                    "windows-pwsh",
                    ConnectionType::Local,
                    1,
                    || Ok(Box::new(MockIo::new(vec![]))),
                    80,
                    24,
                )
                .unwrap();
            ids.push(info.id);
        }
        let audit = sup
            .input(&ids[1], &Target::Active, b"echo hi\r".to_vec(), ClientSource::Mcp)
            .await
            .unwrap();
        assert_eq!(audit.source, ClientSource::Mcp);
        assert_eq!(audit.byte_len, 8);
        assert!(sup
            .input(&ids[0], &Target::AllSplits, b"ls\r".to_vec(), ClientSource::Cli)
            .await
            .is_ok());
        assert!(sup
            .input(&ids[0], &Target::Session("missing".into()), b"x".to_vec(), ClientSource::Cli)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn focus_selects_active_target_and_falls_back_on_close() {
        let sup = SessionSupervisor::new();
        let mut ids = Vec::new();
        for _ in 0..3 {
            let info = sup
                .create(
                    "windows-pwsh",
                    ConnectionType::Local,
                    1,
                    || Ok(Box::new(MockIo::new(vec![]))),
                    80,
                    24,
                )
                .unwrap();
            ids.push(info.id);
        }
        assert_eq!(sup.focused_session(), None);
        assert_eq!(sup.focus(Some(&ids[1])).unwrap().as_deref(), Some(ids[1].as_str()));
        assert_eq!(sup.focused_session().as_deref(), Some(ids[1].as_str()));
        assert!(matches!(sup.focus(Some("missing")), Err(SessionError::NotFound(_))));
        // Active routing follows the focused session even when another id is
        // supplied as a hint.
        assert_eq!(
            sup.resolve_targets(&ids[0], &Target::Active).unwrap(),
            vec![ids[1].clone()]
        );
        let audit = sup
            .input(&ids[0], &Target::Active, b"x".to_vec(), ClientSource::Cli)
            .await
            .unwrap();
        assert_eq!(audit.session_id, ids[0]); // audit keeps the request hint
        // Closing the focused session falls back to a remaining session.
        sup.close(&ids[1]).await.unwrap();
        assert!(matches!(
            sup.focused_session().as_deref(),
            Some(id) if id == ids[0] || id == ids[2]
        ));
        sup.close(&ids[0]).await.unwrap();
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
                .map(rabby_terminal_model::line_text)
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
                        .map(rabby_terminal_model::line_text)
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
    async fn session_ids_are_globally_unique_and_restore_reuses_explicit_id() {
        let sup_a = SessionSupervisor::new();
        let first = sup_a
            .create("p", ConnectionType::Local, 1, || Ok(Box::new(MockIo::new(vec![]))), 80, 24)
            .unwrap();
        let sup_b = SessionSupervisor::new();
        let second = sup_b
            .create("p", ConnectionType::Local, 1, || Ok(Box::new(MockIo::new(vec![]))), 80, 24)
            .unwrap();
        assert_ne!(first.id, second.id);
        assert!(first.id.starts_with("s-"));
        assert!(second.id.starts_with("s-"));

        let restored = sup_a
            .create_session(
                "p",
                ConnectionType::Local,
                2,
                80,
                24,
                None,
                None,
                SessionCreateOptions {
                    explicit_id: Some("s-old-99".into()),
                    alias: Some("  saved alias  ".into()),
                    profile_name: Some("Profile Name".into()),
                    ..Default::default()
                },
                || Ok(Box::new(MockIo::new(vec![]))),
            )
            .unwrap();
        assert_eq!(restored.id, "s-old-99", "restore must reuse the persisted id");
        assert_eq!(restored.display_name, "saved alias");
        assert_eq!(restored.alias.as_deref(), Some("saved alias"));

        // Duplicate explicit ids are rejected (restore skips/fails cleanly).
        let duplicate = sup_a.create_session(
            "p",
            ConnectionType::Local,
            2,
            80,
            24,
            None,
            None,
            SessionCreateOptions {
                explicit_id: Some("s-old-99".into()),
                ..Default::default()
            },
            || Ok(Box::new(MockIo::new(vec![]))),
        );
        assert!(matches!(duplicate, Err(SessionError::AlreadyExists(id)) if id == "s-old-99"));
    }

    #[tokio::test]
    async fn display_name_resolution_alias_title_profile_and_refresh() {
        let sup = SessionSupervisor::new();
        let mut events = sup.subscribe_events();
        let info = sup
            .create_session(
                "dev-ssh",
                ConnectionType::Ssh,
                1,
                80,
                24,
                None,
                None,
                SessionCreateOptions {
                    profile_name: Some("Dev Server".into()),
                    ..Default::default()
                },
                || Ok(Box::new(MockIo::new(vec![]))),
            )
            .unwrap();
        assert_eq!(info.display_name, "Dev Server");
        let id = info.id.clone();

        // Alias wins over OSC title.
        let renamed = sup.rename(&id, Some("  deploy  ")).unwrap();
        assert_eq!(renamed.display_name, "deploy");
        assert_eq!(renamed.alias.as_deref(), Some("deploy"));
        let mut saw_renamed = false;
        while let Ok(event) = events.try_recv() {
            if let SupervisorEvent::Renamed { session_id, display_name, .. } = event {
                if session_id == id && display_name == "deploy" {
                    saw_renamed = true;
                }
            }
        }
        assert!(saw_renamed, "rename must emit SupervisorEvent::Renamed");
        assert!(sup.set_dynamic_title(&id, Some("vim main.rs")).is_none());
        assert_eq!(sup.get_info(&id).unwrap().display_name, "deploy");

        // Clearing the alias falls back to OSC title.
        let cleared = sup.rename(&id, None).unwrap();
        assert_eq!(cleared.alias, None);
        assert_eq!(cleared.display_name, "vim main.rs");

        // Profile rename updates automatic names (no alias) but not aliases.
        let titled = sup.set_dynamic_title(&id, None).unwrap();
        assert_eq!(titled.display_name, "Dev Server");
        let changed = sup.refresh_profile_naming("dev-ssh", Some("Renamed Server"), false);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].display_name, "Renamed Server");
        assert_eq!(sup.get_info(&id).unwrap().display_name, "Renamed Server");

        sup.rename(&id, Some("custom")).unwrap();
        let changed = sup.refresh_profile_naming("dev-ssh", Some("Another Name"), false);
        assert!(changed.is_empty());
        assert_eq!(sup.get_info(&id).unwrap().display_name, "custom");

        // disable_dynamic_title ignores OSC titles.
        let fixed = sup
            .create_session(
                "fixed",
                ConnectionType::Ssh,
                1,
                80,
                24,
                None,
                None,
                SessionCreateOptions {
                    profile_name: Some("Pinned Profile".into()),
                    disable_dynamic_title: true,
                    ..Default::default()
                },
                || Ok(Box::new(MockIo::new(vec![]))),
            )
            .unwrap();
        assert!(sup.set_dynamic_title(&fixed.id, Some("ignored")).is_none());
        assert_eq!(sup.get_info(&fixed.id).unwrap().display_name, "Pinned Profile");

        // Duplicate display names are allowed; ids stay unique.
        sup.rename(&id, Some("Pinned Profile")).unwrap();
        assert_eq!(sup.get_info(&id).unwrap().display_name, "Pinned Profile");
        assert_ne!(id, fixed.id);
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
