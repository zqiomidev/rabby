//! Event subscription with bounded queues and filters.
//!
//! A [`Subscription`] reads from a dedicated long-lived Core connection in a
//! background task and forwards events through a bounded channel. If the
//! consumer falls behind, the reader never blocks Core: it drops events and
//! coalesces the count into an [`Event::Lagged`] marker (docs/10 §4.3).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::client::Client;
use crate::error::{ErrorCode, SdkError};
use crate::hooks::HookEvent;
use crate::types::{
    Diagnostic, ProfileId, SessionId, SessionInfo, SessionState, TerminalDelta,
};

/// SDK public API major version (`docs/10 §3.1` manifest `api_version`).
pub const SDK_API_VERSION: &str = "1";
/// SDK crate version reported by the SDK.
pub const SDK_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Stable SDK event enum.
/// `Debug` never prints terminal contents, titles or hook payloads.
#[derive(Clone, PartialEq)]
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
    /// Resolved display name changed (rename, OSC title, Profile rename).
    SessionRenamed {
        session_id: SessionId,
        display_name: String,
        alias: Option<String>,
    },
    SessionStateChanged {
        session_id: SessionId,
        state: SessionState,
    },
    /// Connection/reconnect progress (SSH/Serial/Telnet; never contains
    /// secrets). `stage` is one of `connecting`, `handshake`, `host_key`,
    /// `auth`, `auth_attempt`, `opening`, `connected`, `failed`.
    SessionConnectProgress {
        session_id: SessionId,
        stage: String,
        target: Option<String>,
        fingerprint: Option<String>,
        auth_method: Option<String>,
        key_path: Option<String>,
        attempt: Option<u32>,
        message: Option<String>,
        error_code: Option<String>,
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
    /// Observe-only Hook event delivered on a plugin-bound connection
    /// (`hookEvent`; docs/10 §7). `data` is never printed by `Debug`.
    HookEvent(HookEvent),
    /// Core-managed configuration sync status changed (`syncStatus`).
    SyncStatus(rabby_protocol::SyncStatus),
    /// SFTP transfer progress (GUI file panel; contains no secrets).
    SftpTransferProgress {
        session_id: SessionId,
        transfer_id: String,
        transferred: u64,
        total: u64,
        state: String,
    },
    CoreShutdown,
    /// The SDK subscription queue overflowed and dropped `dropped` events.
    Lagged { dropped: u64 },
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProfileChanged { id, revision } => f
                .debug_struct("ProfileChanged")
                .field("id", id)
                .field("revision", revision)
                .finish(),
            Self::ProfileDiagnostics { id, diagnostics } => f
                .debug_struct("ProfileDiagnostics")
                .field("id", id)
                .field("diagnostics", &diagnostics.len())
                .finish(),
            Self::SessionCreated(info) => f.debug_tuple("SessionCreated").field(info).finish(),
            Self::SessionRenamed {
                session_id,
                display_name,
                alias,
            } => f
                .debug_struct("SessionRenamed")
                .field("session_id", session_id)
                .field("display_name_len", &display_name.len())
                .field("alias_present", &alias.is_some())
                .finish(),
            Self::SessionStateChanged { session_id, state } => f
                .debug_struct("SessionStateChanged")
                .field("session_id", session_id)
                .field("state", state)
                .finish(),
            Self::SessionConnectProgress {
                session_id,
                stage,
                target,
                fingerprint,
                auth_method,
                key_path,
                attempt,
                message,
                error_code,
            } => f
                .debug_struct("SessionConnectProgress")
                .field("session_id", session_id)
                .field("stage", stage)
                .field("target", target)
                .field("fingerprint", fingerprint)
                .field("auth_method", auth_method)
                .field("key_path", key_path)
                .field("attempt", attempt)
                .field("message", message)
                .field("error_code", error_code)
                .finish(),
            Self::TerminalDelta(delta) => f.debug_tuple("TerminalDelta").field(delta).finish(),
            Self::TerminalResync {
                session_id,
                latest_seq,
            } => f
                .debug_struct("TerminalResync")
                .field("session_id", session_id)
                .field("latest_seq", latest_seq)
                .finish(),
            Self::TerminalTitleChanged { session_id, title } => f
                .debug_struct("TerminalTitleChanged")
                .field("session_id", session_id)
                .field("title_len", &title.len())
                .finish(),
            Self::TerminalBell { session_id } => f
                .debug_struct("TerminalBell")
                .field("session_id", session_id)
                .finish(),
            Self::TerminalDeltaShm { session_id, seq } => f
                .debug_struct("TerminalDeltaShm")
                .field("session_id", session_id)
                .field("seq", seq)
                .finish(),
            Self::HookEvent(hook) => f.debug_tuple("HookEvent").field(hook).finish(),
            Self::SyncStatus(status) => f
                .debug_struct("SyncStatus")
                .field("phase", &status.phase)
                .finish(),
            Self::SftpTransferProgress {
                session_id,
                transfer_id,
                transferred,
                total,
                state,
            } => f
                .debug_struct("SftpTransferProgress")
                .field("session_id", session_id)
                .field("transfer_id", transfer_id)
                .field("transferred", transferred)
                .field("total", total)
                .field("state", state)
                .finish(),
            Self::CoreShutdown => f.write_str("CoreShutdown"),
            Self::Lagged { dropped } => f
                .debug_struct("Lagged")
                .field("dropped", dropped)
                .finish(),
        }
    }
}

impl Event {
    /// Wire event name (`profileChanged`, `sessionStateChanged`, ...).
    pub fn name(&self) -> &str {
        match self {
            Self::ProfileChanged { .. } => "profileChanged",
            Self::ProfileDiagnostics { .. } => "profileDiagnostics",
            Self::SessionCreated(_) => "sessionCreated",
            Self::SessionRenamed { .. } => "sessionRenamed",
            Self::SessionStateChanged { .. } => "sessionStateChanged",
            Self::SessionConnectProgress { .. } => "sessionConnectProgress",
            Self::TerminalDelta(_) => "terminalDelta",
            Self::TerminalResync { .. } => "terminalResync",
            Self::TerminalTitleChanged { .. } => "terminalTitleChanged",
            Self::TerminalBell { .. } => "terminalBell",
            Self::TerminalDeltaShm { .. } => "terminalDeltaShm",
            Self::HookEvent(_) => "hookEvent",
            Self::SyncStatus(_) => "syncStatus",
            Self::SftpTransferProgress { .. } => "sftpTransferProgress",
            Self::CoreShutdown => "coreShutdown",
            Self::Lagged { .. } => "lagged",
        }
    }

    /// Session this event belongs to, when the event is session-scoped.
    pub fn session_id(&self) -> Option<&SessionId> {
        match self {
            Self::SessionCreated(info) => Some(&info.id),
            Self::SessionStateChanged { session_id, .. }
            | Self::SessionConnectProgress { session_id, .. }
            | Self::SessionRenamed { session_id, .. }
            | Self::TerminalResync { session_id, .. }
            | Self::TerminalTitleChanged { session_id, .. }
            | Self::TerminalBell { session_id }
            | Self::TerminalDeltaShm { session_id, .. } => Some(session_id),
            Self::TerminalDelta(delta) => Some(&delta.session_id),
            Self::HookEvent(hook) => hook.session_id.as_ref(),
            _ => None,
        }
    }

    /// Profile this event belongs to, when known.
    pub fn profile_id(&self) -> Option<&ProfileId> {
        match self {
            Self::ProfileChanged { id, .. } | Self::ProfileDiagnostics { id, .. } => Some(id),
            Self::SessionCreated(info) => Some(&info.profile_id),
            Self::HookEvent(hook) => hook.profile_id.as_ref(),
            _ => None,
        }
    }

    /// Whether this is a high-frequency terminal output event (deltas or the
    /// `terminal.output` Hook envelope).
    pub fn is_terminal_output(&self) -> bool {
        match self {
            Self::TerminalDelta(_) | Self::TerminalDeltaShm { .. } => true,
            Self::HookEvent(hook) => hook.name == crate::hooks::TERMINAL_OUTPUT_EVENT,
            _ => false,
        }
    }
}

impl From<rabby_protocol::Event> for Event {
    fn from(value: rabby_protocol::Event) -> Self {
        use rabby_protocol::Event as P;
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
            P::SessionRenamed {
                session_id,
                display_name,
                alias,
            } => Self::SessionRenamed {
                session_id: session_id.into(),
                display_name,
                alias,
            },
            P::SessionStateChanged { session_id, state } => Self::SessionStateChanged {
                session_id: session_id.into(),
                state: state.into(),
            },
            P::SessionConnectProgress(progress) => Self::SessionConnectProgress {
                session_id: progress.session_id.into(),
                stage: match progress.stage {
                    rabby_protocol::ConnectStage::Connecting => "connecting",
                    rabby_protocol::ConnectStage::Handshake => "handshake",
                    rabby_protocol::ConnectStage::HostKey => "host_key",
                    rabby_protocol::ConnectStage::Auth => "auth",
                    rabby_protocol::ConnectStage::AuthAttempt => "auth_attempt",
                    rabby_protocol::ConnectStage::Opening => "opening",
                    rabby_protocol::ConnectStage::Connected => "connected",
                    rabby_protocol::ConnectStage::Failed => "failed",
                }
                .to_string(),
                target: progress.target,
                fingerprint: progress.fingerprint,
                auth_method: progress.auth_method,
                key_path: progress.key_path,
                attempt: progress.attempt,
                message: progress.message,
                error_code: progress.error_code,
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
            P::HookEvent(hook) => Self::HookEvent(hook.into()),
            P::SyncStatus(status) => Self::SyncStatus(status),
            P::SftpTransferProgress(info) => Self::SftpTransferProgress {
                session_id: info.session_id.into(),
                transfer_id: info.transfer_id,
                transferred: info.transferred,
                total: info.total,
                state: format!("{:?}", info.state),
            },
            P::CoreShutdown => Self::CoreShutdown,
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
    ///
    /// For [`Event::HookEvent`], filter names may match either the wire event
    /// name (`hookEvent`) or the inner dot-separated hook name
    /// (`session.state_changed`, `hook.dropped`, ...).
    pub fn matches(&self, event: &Event) -> bool {
        if !self.include_terminal_output && event.is_terminal_output() {
            return false;
        }
        if !self.events.is_empty()
            && !self.events.iter().any(|name| name == event.name())
            && !matches!(event, Event::HookEvent(hook) if self.events.iter().any(|name| name == &hook.name))
        {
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

    /// Wait up to `timeout` for the next event.
    ///
    /// - `Ok(Some(event))`: an event arrived.
    /// - `Ok(None)`: the timeout elapsed without an event.
    /// - `Err(error)`: the subscription failed or the Core connection closed.
    pub async fn next_timeout(&mut self, timeout: Duration) -> Result<Option<Event>, SdkError> {
        match tokio::time::timeout(timeout, self.next()).await {
            Err(_) => Ok(None),
            Ok(Some(Ok(event))) => Ok(Some(event)),
            Ok(Some(Err(error))) => Err(error),
            Ok(None) => Err(SdkError::new(
                ErrorCode::IpcError,
                "event subscription closed",
            )),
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
        mut conn: rabby_core_client::AsyncEventConnection,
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
                let proto_event = match conn.next_event().await {
                    Ok(event) => event,
                    Err(error) => {
                        task_shared.finish(Some(SdkError::from(error)));
                        break;
                    }
                };
                let event = Event::from(proto_event);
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
        let visible = if let Some(session_id) = &filter.session_id {
            if self.client.supports("session.visible") {
                Some(vec![session_id.as_str().to_string()])
            } else {
                None
            }
        } else {
            None
        };
        self.subscribe_inner(filter, visible).await
    }

    /// Open a dedicated event connection, declare the visible session set
    /// (`session.setVisible`; Core then pushes terminal deltas only for these
    /// sessions) and start a filtered subscription.
    ///
    /// `session.setVisible` is per-connection state: setting it on a one-shot
    /// request connection has no effect, so it is exposed here on the
    /// long-lived event connection.
    pub async fn subscribe_with_visible<I, S>(
        &self,
        filter: EventFilter,
        session_ids: I,
    ) -> Result<Subscription, SdkError>
    where
        I: IntoIterator<Item = S>,
        S: Into<SessionId>,
    {
        self.client.require_capability("session.visible")?;
        let visible: Vec<String> = session_ids
            .into_iter()
            .map(|id| id.into().into_string())
            .collect();
        self.subscribe_inner(filter, Some(visible)).await
    }

    async fn subscribe_inner(
        &self,
        filter: EventFilter,
        visible: Option<Vec<String>>,
    ) -> Result<Subscription, SdkError> {
        let mut conn = self.client.open_event_connection().await?;
        if let Some(session_ids) = visible {
            conn.session_set_visible(&session_ids)
                .await
                .map_err(SdkError::from)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::HookEvent as ProtoHookEvent;

    fn hook(name: &str, session: Option<&str>, profile: Option<&str>) -> Event {
        Event::HookEvent(
            ProtoHookEvent {
                id: "evt".into(),
                seq: 1,
                name: name.into(),
                version: 1,
                emitted_at_ms: 1,
                plugin_id: None,
                session_id: session.map(str::to_string),
                profile_id: profile.map(str::to_string),
                data: serde_json::json!({}),
            }
            .into(),
        )
    }

    #[test]
    fn hook_events_expose_wire_name_scope_and_filter_by_inner_name() {
        let event = hook("session.state_changed", Some("s-1"), Some("p-1"));
        assert_eq!(event.name(), "hookEvent");
        assert_eq!(event.session_id().map(|id| id.as_str()), Some("s-1"));
        assert_eq!(event.profile_id().map(|id| id.as_str()), Some("p-1"));
        assert!(!event.is_terminal_output());

        assert!(EventFilter::new().events(["hookEvent"]).matches(&event));
        assert!(EventFilter::new().events(["session.state_changed"]).matches(&event));
        assert!(!EventFilter::new().events(["session.opened"]).matches(&event));
        assert!(EventFilter::for_session("s-1").matches(&event));
        assert!(!EventFilter::for_session("s-2").matches(&event));
        assert!(EventFilter::new().profile("p-1").matches(&event));
        assert!(!EventFilter::new().profile("p-2").matches(&event));
    }

    #[test]
    fn terminal_output_hook_events_respect_include_terminal_output() {
        let event = hook("terminal.output", Some("s-1"), None);
        assert!(event.is_terminal_output());
        assert!(EventFilter::new().matches(&event));
        assert!(!EventFilter::new().include_terminal_output(false).matches(&event));
        assert!(EventFilter::new()
            .include_terminal_output(false)
            .events(["session.opened"])
            .matches(&hook("session.opened", Some("s-1"), None)));
    }
}
