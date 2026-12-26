//! Observe-only Hook DTOs and filters (docs/10 §7).
//!
//! Core only delivers `hookEvent` envelopes to connections bound to a plugin
//! identity via `plugin.hello`, so subscribing lives on
//! [`crate::PluginClient`] rather than on the plain SDK [`crate::Client`].
//! [`HookEvent`] is strongly typed and its `Debug` output never prints the
//! event payload (terminal output may contain sensitive data).

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::{ProfileId, SessionId};

/// Stable envelope schema version of [`HookEvent`].
pub const HOOK_EVENT_VERSION: u32 = dotterm_protocol::HOOK_EVENT_VERSION;
/// Hook event name emitted when a subscription queue overflowed.
pub const HOOK_DROPPED_EVENT: &str = "hook.dropped";
/// High-frequency Hook event carrying coalesced terminal output.
pub const TERMINAL_OUTPUT_EVENT: &str = "terminal.output";

/// Hook event envelope pushed to plugin subscriptions (docs/10 §5, §7).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct HookEvent {
    /// Unique event id.
    pub id: String,
    /// Monotonic per-subscriber sequence (gaps allowed when dropped).
    pub seq: u64,
    /// Dot-separated event name, e.g. `session.state_changed`.
    pub name: String,
    /// Envelope schema version (currently [`HOOK_EVENT_VERSION`]).
    pub version: u32,
    /// Milliseconds since the Unix epoch when Core emitted the event.
    pub emitted_at_ms: u64,
    /// Origin plugin id when triggered by a plugin operation.
    #[serde(default)]
    pub plugin_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<SessionId>,
    #[serde(default)]
    pub profile_id: Option<ProfileId>,
    /// Event payload; `Debug` never prints it.
    #[serde(default)]
    pub data: Value,
}

impl fmt::Debug for HookEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HookEvent")
            .field("id", &self.id)
            .field("seq", &self.seq)
            .field("name", &self.name)
            .field("version", &self.version)
            .field("emitted_at_ms", &self.emitted_at_ms)
            .field("plugin_id", &self.plugin_id)
            .field("session_id", &self.session_id)
            .field("profile_id", &self.profile_id)
            .field("data_len", &self.data.to_string().len())
            .finish()
    }
}

impl From<dotterm_protocol::HookEvent> for HookEvent {
    fn from(value: dotterm_protocol::HookEvent) -> Self {
        Self {
            id: value.id,
            seq: value.seq,
            name: value.name,
            version: value.version,
            emitted_at_ms: value.emitted_at_ms,
            plugin_id: value.plugin_id,
            session_id: value.session_id.map(Into::into),
            profile_id: value.profile_id.map(Into::into),
            data: value.data,
        }
    }
}

impl HookEvent {
    /// Whether this envelope is a `hook.dropped` overflow notice.
    pub fn is_dropped(&self) -> bool {
        self.name == HOOK_DROPPED_EVENT
    }

    /// Parsed `hook.dropped` payload when this envelope is a drop notice.
    pub fn dropped(&self) -> Option<HookDropped> {
        if !self.is_dropped() {
            return None;
        }
        serde_json::from_value(self.data.clone()).ok()
    }

    /// Parsed coalesced `terminal.output` batch when this envelope carries one.
    pub fn terminal_output(&self) -> Option<TerminalOutputBatch> {
        if self.name != TERMINAL_OUTPUT_EVENT {
            return None;
        }
        serde_json::from_value(self.data.clone()).ok()
    }

    /// Whether this event is high-frequency and requires explicit grants.
    pub fn is_high_frequency(&self) -> bool {
        matches!(self.name.as_str(), TERMINAL_OUTPUT_EVENT | "session.input")
    }
}

/// Parsed `hook.dropped` payload (`{ name, dropped_count, last_seq }`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct HookDropped {
    /// Name of the dropped event (e.g. `terminal.output`).
    #[serde(default)]
    pub name: String,
    /// Number of dropped events coalesced into this notice.
    #[serde(default)]
    pub dropped_count: u64,
    /// Latest sequence number known at drop time.
    #[serde(default)]
    pub last_seq: u64,
}

/// Parsed coalesced `terminal.output` Hook payload.
/// `Debug` never prints the terminal text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct TerminalOutputBatch {
    /// Merged visible output text.
    pub text: String,
    /// Number of coalesced output chunks.
    #[serde(default)]
    pub chunks: u32,
    /// Sequence of the last delta included in the batch.
    #[serde(default)]
    pub last_seq: u64,
}

impl fmt::Debug for TerminalOutputBatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalOutputBatch")
            .field("text_len", &self.text.len())
            .field("chunks", &self.chunks)
            .field("last_seq", &self.last_seq)
            .finish()
    }
}

/// Filter for `hooks.subscribe` (`events` empty = all granted events).
///
/// Core validates event names against the plugin allowlist and effective
/// grants; SDK does not bypass that check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HookFilter {
    /// Hook event names (`session.opened`, `session.state_changed`, ...).
    pub events: Vec<String>,
    /// Restrict to one session.
    pub session_id: Option<SessionId>,
    /// Restrict to one Profile.
    pub profile_id: Option<ProfileId>,
}

impl HookFilter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Restrict to the given dot-separated hook event names.
    pub fn events<I, S>(mut self, events: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.events = events.into_iter().map(Into::into).collect();
        self
    }

    /// Add one hook event name.
    pub fn event(mut self, event: impl Into<String>) -> Self {
        self.events.push(event.into());
        self
    }

    /// Restrict to one session.
    pub fn session_id(mut self, session_id: impl Into<SessionId>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    /// Restrict to one Profile.
    pub fn profile_id(mut self, profile_id: impl Into<ProfileId>) -> Self {
        self.profile_id = Some(profile_id.into());
        self
    }

    pub(crate) fn to_params(&self) -> dotterm_core_client::HooksSubscribeParams {
        dotterm_core_client::HooksSubscribeParams {
            events: self.events.clone(),
            session_id: self.session_id.as_ref().map(|id| id.as_str().to_string()),
            profile_id: self.profile_id.as_ref().map(|id| id.as_str().to_string()),
        }
    }
}

/// Result of a successful `hooks.subscribe` (effective granted event names).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct HooksSubscribed {
    pub events: Vec<String>,
}

impl From<dotterm_core_client::HooksSubscribedResult> for HooksSubscribed {
    fn from(value: dotterm_core_client::HooksSubscribedResult) -> Self {
        Self { events: value.events }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_event_debug_redacts_payload_and_parses_typed_helpers() {
        let event = HookEvent {
            id: "evt-1".into(),
            seq: 3,
            name: TERMINAL_OUTPUT_EVENT.into(),
            version: HOOK_EVENT_VERSION,
            emitted_at_ms: 10,
            plugin_id: None,
            session_id: Some("s-1".into()),
            profile_id: Some("p-1".into()),
            data: serde_json::json!({"text": "SECRET_SENTINEL", "chunks": 2, "last_seq": 9}),
        };
        let debug = format!("{event:?}");
        assert!(!debug.contains("SECRET_SENTINEL"), "{debug}");
        assert_eq!(event.dropped(), None);
        let batch = event.terminal_output().unwrap();
        assert_eq!(batch.chunks, 2);
        assert!(!format!("{batch:?}").contains("SECRET_SENTINEL"));
        assert!(event.is_high_frequency());

        let dropped = HookEvent {
            name: HOOK_DROPPED_EVENT.into(),
            data: serde_json::json!({"name": "terminal.output", "dropped_count": 4, "last_seq": 12}),
            ..event
        };
        assert!(dropped.is_dropped());
        let parsed = dropped.dropped().unwrap();
        assert_eq!(parsed.name, "terminal.output");
        assert_eq!(parsed.dropped_count, 4);
        assert_eq!(parsed.last_seq, 12);
    }

    #[test]
    fn hook_filter_builders_map_to_shared_params() {
        let filter = HookFilter::new()
            .events(["session.opened"])
            .event("session.closed")
            .session_id("s-1")
            .profile_id("p-1");
        let params = filter.to_params();
        assert_eq!(params.events, vec!["session.opened", "session.closed"]);
        assert_eq!(params.session_id.as_deref(), Some("s-1"));
        assert_eq!(params.profile_id.as_deref(), Some("p-1"));
    }
}
