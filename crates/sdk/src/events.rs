//! Event subscription with bounded queues, filters and unknown-event tolerance.
//!
//! A [`Subscription`] reads from a dedicated long-lived Core connection in a
//! background task and forwards events through a bounded channel. If the
//! consumer falls behind, the reader never blocks Core: it drops events and
//! coalesces the count into an [`Event::Lagged`] marker (docs/15 §4.3).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::client::Client;
use crate::error::SdkError;
use crate::types::{
    Diagnostic, ProfileId, SessionId, SessionInfo, SessionState, TerminalDelta,
};

/// SDK public API major version (`docs/15 §3.1` manifest `api_version`).
pub const SDK_API_VERSION: &str = "1";
/// SDK crate version reported in `system.negotiate`.
pub const SDK_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Stable SDK event enum. Unknown future event names map to [`Event::Unknown`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Event {
    ProfileChanged {
        id: ProfileId,
        revision: u64,
    },
    ProfileDiagnostics {
        id: ProfileId,
        diagnostics: Vec<Diagnostic>,
    },
    SessionCreated(SessionInfo),
    SessionStateChanged {
        session_id: SessionId,
        state: SessionState,
    },
    TerminalDelta(TerminalDelta),
    /// Bounded queue overflowed; intermediate deltas were dropped. Request a
    /// fresh `session.snapshot` to resynchronize.
    TerminalResync {
        session_id: SessionId,
        latest_seq: u64,
    },
    TerminalTitleChanged {
        session_id: SessionId,
        title: String,
    },
    TerminalBell {
        session_id: SessionId,
    },
    TerminalDeltaShm {
        session_id: SessionId,
        seq: u64,
    },
    McpRequested {
        request_id: String,
    },
    McpResult {
        request_id: String,
        data_json: String,
    },
    CoreShutdown,
    /// The SDK subscription queue overflowed and dropped `dropped` events.
    Lagged { dropped: u64 },
    /// Event name this SDK build does not know; `raw` is the raw `data` payload.
    Unknown { name: String, raw: Value },
}

impl Event {
    /// Wire event name (`profileChanged`, `sessionStateChanged`, ...).
    pub fn name(&self) -> &str {
        match self {
            Self::ProfileChanged { .. } => "profileChanged",
            Self::ProfileDiagnostics { .. } => "profileDiagnostics",
            Self::SessionCreated(_) => "sessionCreated",
            Self::SessionStateChanged { .. } => "sessionStateChanged",
            Self::TerminalDelta(_) => "terminalDelta",
            Self::TerminalResync { .. } => "terminalResync",
            Self::TerminalTitleChanged { .. } => "terminalTitleChanged",
            Self::TerminalBell { .. } => "terminalBell",
            Self::TerminalDeltaShm { .. } => "terminalDeltaShm",
            Self::McpRequested { .. } => "mcpRequested",
            Self::McpResult { .. } => "mcpResult",
            Self::CoreShutdown => "coreShutdown",
            Self::Lagged { .. } => "lagged",
            Self::Unknown { name, .. } => name,
        }
    }

    /// Session this event belongs to, when the event is session-scoped.
    pub fn session_id(&self) -> Option<&SessionId> {
        match self {
            Self::SessionCreated(info) => Some(&info.id),
            Self::SessionStateChanged { session_id, .. }
            | Self::TerminalResync { session_id, .. }
            | Self::TerminalTitleChanged { session_id, .. }
            | Self::TerminalBell { session_id }
            | Self::TerminalDeltaShm { session_id, .. } => Some(session_id),
            Self::TerminalDelta(delta) => Some(&delta.session_id),
            _ => None,
        }
    }

    /// Profile this event belongs to, when known.
    pub fn profile_id(&self) -> Option<&ProfileId> {
        match self {
            Self::ProfileChanged { id, .. } | Self::ProfileDiagnostics { id, .. } => Some(id),
            Self::SessionCreated(info) => Some(&info.profile_id),
            _ => None,
        }
    }
}

impl From<dotterm_protocol::Event> for Event {
    fn from(value: dotterm_protocol::Event) -> Self {
        use dotterm_protocol::Event as P;
        match value {
            P::ProfileChanged { id, revision } => Self::ProfileChanged {
                id: id.into(),
                revision,
            },
            P::ProfileDiagnostics { id, diagnostics } => Self::ProfileDiagnostics {
                id: id.into(),
                diagnostics: diagnostics.into_iter().map(Into::into).collect(),
            },
            P::SessionCreated(info) => Self::SessionCreated(info.into()),
            P::SessionStateChanged { session_id, state } => Self::SessionStateChanged {
                session_id: session_id.into(),
                state: state.into(),
            },
            P::TerminalDelta(delta) => Self::TerminalDelta(delta.into()),
            P::TerminalResync {
                session_id,
                latest_seq,
            } => Self::TerminalResync {
                session_id: session_id.into(),
                latest_seq,
            },
            P::TerminalTitleChanged { session_id, title } => Self::TerminalTitleChanged {
                session_id: session_id.into(),
                title,
            },
            P::TerminalBell { session_id } => Self::TerminalBell {
                session_id: session_id.into(),
            },
            P::TerminalDeltaShm { session_id, seq } => Self::TerminalDeltaShm {
                session_id: session_id.into(),
                seq,
            },
            P::McpRequested { request_id } => Self::McpRequested { request_id },
            P::McpResult {
                request_id,
                data_json,
            } => Self::McpResult {
                request_id,
                data_json,
            },
            P::CoreShutdown => Self::CoreShutdown,
            P::HookEvent(hook) => Self::Unknown {
                name: "hookEvent".into(),
                raw: serde_json::to_value(hook).unwrap_or(Value::Null),
            },
        }
    }
}

/// Client-side event filter. An empty `events` list matches all known/unknown
/// names; `session_id`/`profile_id` restrict to events carrying that scope.
#[derive(Debug, Clone)]
pub struct EventFilter {
    pub events: Vec<String>,
    pub session_id: Option<SessionId>,
    pub profile_id: Option<ProfileId>,
    /// Whether high-frequency terminal deltas are delivered (default `true`
    /// for SDK subscriptions; hooks default them off separately in Phase 3).
    pub include_terminal_output: bool,
}

impl Default for EventFilter {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            session_id: None,
            profile_id: None,
            include_terminal_output: true,
        }
    }
}

impl EventFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Restrict to the given event names (`Event::name()` wire names, e.g.
    /// `sessionCreated`, `terminalDelta`).
    pub fn events<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.events = names.into_iter().map(Into::into).collect();
        self
    }

    /// Restrict to one session.
    pub fn session(mut self, session_id: impl Into<SessionId>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    /// Restrict to one Profile (applies to events that carry a profile id).
    pub fn profile(mut self, profile_id: impl Into<ProfileId>) -> Self {
        self.profile_id = Some(profile_id.into());
        self
    }

    /// Include/exclude terminal delta/control events.
    pub fn include_terminal_output(mut self, include: bool) -> Self {
        self.include_terminal_output = include;
        self
    }

    /// Convenience: all events for one session.
    pub fn for_session(session_id: impl Into<SessionId>) -> Self {
        Self::default().session(session_id)
    }

    /// Whether `event` passes this filter.
    pub fn matches(&self, event: &Event) -> bool {
        if !self.include_terminal_output
            && matches!(
                event,
                Event::TerminalDelta(_) | Event::TerminalDeltaShm { .. }
            )
        {
            return false;
        }
        if !self.events.is_empty() && !self.events.iter().any(|name| name == event.name()) {
            return false;
        }
        if matches!(event, Event::Lagged { .. } | Event::CoreShutdown) {
            return true;
        }
        if let Some(session_id) = &self.session_id {
            let matches_session = event.session_id().is_some_and(|id| id == session_id);
            if !matches_session {
                return false;
            }
        }
        if let Some(profile_id) = &self.profile_id {
            let matches_profile = event.profile_id().is_some_and(|id| id == profile_id);
            if !matches_profile {
                return false;
            }
        }
        true
    }
}

struct QueueState {
    items: VecDeque<Result<Event, SdkError>>,
    dropped: u64,
    capacity: usize,
    closed: bool,
    terminal_error: Option<SdkError>,
}

struct SharedQueue {
    state: Mutex<QueueState>,
    notify: Notify,
}

impl SharedQueue {
    fn push_event(&self, event: Event) {
        let should_notify = {
            let mut state = self.state.lock().expect("subscription queue lock");
            if state.closed {
                return;
            }
            if state.items.len() >= state.capacity {
                state.dropped = state.dropped.saturating_add(1);
                false
            } else {
                state.items.push_back(Ok(event));
                true
            }
        };
        if should_notify {
            self.notify.notify_one();
        }
    }

    fn finish(&self, error: Option<SdkError>) {
        {
            let mut state = self.state.lock().expect("subscription queue lock");
            if state.closed {
                return;
            }
            state.terminal_error = error;
            state.closed = true;
        }
        self.notify.notify_one();
    }
}

/// Bounded event subscription. `next()` yields `None` once the Core
/// connection closes and all queued items were consumed.
pub struct Subscription {
    shared: Arc<SharedQueue>,
    task: JoinHandle<()>,
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.shared.state.lock().expect("subscription queue lock");
        f.debug_struct("Subscription")
            .field("queued", &state.items.len())
            .field("dropped", &state.dropped)
            .field("closed", &state.closed)
            .finish()
    }
}

impl Subscription {
    /// Wait for the next event. `Lagged { dropped }` indicates the bounded
    /// queue overflowed; take a fresh snapshot to resynchronize.
    pub async fn next(&mut self) -> Option<Result<Event, SdkError>> {
        loop {
            {
                let mut state = self.shared.state.lock().expect("subscription queue lock");
                if let Some(item) = state.items.pop_front() {
                    // Report coalesced drops as soon as a slot frees up, even
                    // if the Core event stream has gone quiet.
                    if state.dropped > 0 && state.items.len() < state.capacity {
                        let dropped = std::mem::take(&mut state.dropped);
                        state
                            .items
                            .push_back(Ok(Event::Lagged { dropped }));
                    }
                    return Some(item);
                }
                if let Some(error) = state.terminal_error.take() {
                    return Some(Err(error));
                }
                if state.closed {
                    return None;
                }
            }
            self.shared.notify.notified().await;
        }
    }

    /// Non-blocking poll for the next event.
    pub fn try_next(&mut self) -> Option<Result<Event, SdkError>> {
        let mut state = self.shared.state.lock().expect("subscription queue lock");
        if let Some(item) = state.items.pop_front() {
            if state.dropped > 0 && state.items.len() < state.capacity {
                let dropped = std::mem::take(&mut state.dropped);
                state
                    .items
                    .push_back(Ok(Event::Lagged { dropped }));
            }
            return Some(item);
        }
        if let Some(error) = state.terminal_error.take() {
            return Some(Err(error));
        }
        None
    }

    /// Remaining queue capacity (0 means full/likely lagging).
    pub fn capacity(&self) -> usize {
        let state = self.shared.state.lock().expect("subscription queue lock");
        state.capacity.saturating_sub(state.items.len())
    }

    pub(crate) fn from_connection(
        mut conn: dotterm_core_client::AsyncEventConnection,
        filter: EventFilter,
        capacity: usize,
    ) -> Self {
        let shared = Arc::new(SharedQueue {
            state: Mutex::new(QueueState {
                items: VecDeque::new(),
                dropped: 0,
                capacity: capacity.max(1),
                closed: false,
                terminal_error: None,
            }),
            notify: Notify::new(),
        });
        let task_shared = Arc::clone(&shared);
        let task = tokio::spawn(async move {
            loop {
                let item = match conn.next_event().await {
                    Ok(item) => item,
                    Err(error) => {
                        task_shared.finish(Some(SdkError::from(error)));
                        break;
                    }
                };
                let event = match item {
                    dotterm_core_client::AsyncEventItem::Event(event) => Event::from(event),
                    dotterm_core_client::AsyncEventItem::Unknown { name, raw } => {
                        Event::Unknown { name, raw }
                    }
                };
                let is_shutdown = matches!(event, Event::CoreShutdown);
                if filter.matches(&event) {
                    task_shared.push_event(event);
                }
                if is_shutdown {
                    task_shared.finish(None);
                    break;
                }
            }
        });
        Self { shared, task }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Handle for subscribing to Core events via an [`crate::Client`].
#[derive(Debug, Clone, Copy)]
pub struct Events<'a> {
    client: &'a Client,
}

impl<'a> Events<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    /// Open a dedicated event connection and start a filtered subscription.
    pub async fn subscribe(&self, filter: EventFilter) -> Result<Subscription, SdkError> {
        let mut conn = self.client.open_event_connection().await?;
        let hello_capabilities = self.client.handshake_capabilities();
        // Filtering terminal deltas server-side is only an optimization and
        // requires the capability; old Cores keep sending all deltas and the
        // client-side filter still applies.
        if let Some(session_id) = &filter.session_id {
            if hello_capabilities
                .iter()
                .any(|cap| cap == "session.visible")
            {
                conn.session_set_visible(&[session_id.to_string()])
                    .await
                    .map_err(SdkError::from)?;
            }
        }
        Ok(Subscription::from_connection(
            conn,
            filter,
            self.client.options().event_queue_capacity,
        ))
    }

    /// Subscribe to all events with default filtering.
    pub async fn subscribe_all(&self) -> Result<Subscription, SdkError> {
        self.subscribe(EventFilter::default()).await
    }
}
