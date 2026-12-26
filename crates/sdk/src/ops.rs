//! Canonical Core operations exposed by the SDK.
//!
//! Every operation delegates parameter validation, target parsing, snapshot
//! rendering, wait polling and error codes to `dotterm-core-client`, so the
//! SDK cannot drift from the CLI/MCP Server. The audit source is fixed to
//! [`dotterm_protocol::ClientSource::Sdk`] inside the shared client; there is
//! no parameter to forge it.

use std::collections::BTreeMap;
use std::fmt;

use dotterm_core_client::{
    CommandRunParams, ProfileIdParams, ProfileSaveParams, SessionCloseParams, SessionFocusParams,
    SessionHistoryParams, SessionInputParams, SessionLoggingParams, SessionOpenParams,
    SessionReadParams, SessionReconnectParams, SessionResizeParams, SessionSnapshotParams,
    SessionStatsParams, SessionWaitParams, SnapshotFormat as CoreSnapshotFormat,
};
use dotterm_protocol::{
    CAP_SESSION_BACKGROUND, CAP_SESSION_FOCUS, CAP_SESSION_RECONNECT, CAP_SESSION_SUBSCRIBE,
};

use crate::client::{Cancellation, Client};
use crate::data_plane::DataPlaneSession;
use crate::error::{ErrorCode, SdkError};
use crate::events::{Event, EventFilter, Subscription};
use crate::types::{
    CommandRunResult, CoreMetrics, HelloInfo, ProfileDocument, ProfileId, ProfileListResult,
    ProfileSaveResult, ProfileShowResult, ProfileValidateResult, SessionCloseResult,
    SessionFocusResult, SessionHistory, SessionId, SessionInputResult, SessionListResult,
    SessionLoggingResult, SessionOpenResult, SessionReadResult, SessionReconnectResult,
    SessionResizeResult, SessionSnapshot, SessionSnapshotSlice, SessionStatsResult, SystemStatus,
    Target, WaitMatch,
};

// ---------------------------------------------------------------------------
// Option structs (builder style; `#[non_exhaustive]` for forward compatibility)
// ---------------------------------------------------------------------------

/// Options for `session.open`. `background = true` requires Core capability
/// `session.background` and never changes the focused session/GUI tab.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionOpenOptions {
    pub background: bool,
}

impl SessionOpenOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `session.close`.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionCloseOptions {
    pub background: bool,
}

impl SessionCloseOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `session.input`.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionInputOptions {
    /// Routing target (`None` = the explicit `session_id` session).
    pub target: Option<Target>,
    /// Non-focusing/background mode (capability-gated).
    pub background: bool,
}

impl SessionInputOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn target(mut self, target: Target) -> Self {
        self.target = Some(target);
        self
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Input payload for `session.input`. `Debug` never prints data/bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionInput {
    data: Option<String>,
    base64: Option<String>,
    append_cr: Option<bool>,
}

impl SessionInput {
    /// Literal text; a trailing CR is appended by default (matching CLI/MCP).
    pub fn text(data: impl Into<String>) -> Self {
        Self {
            data: Some(data.into()),
            base64: None,
            append_cr: None,
        }
    }

    /// Literal text sent verbatim (no CR appended).
    pub fn raw_text(data: impl Into<String>) -> Self {
        Self {
            data: Some(data.into()),
            base64: None,
            append_cr: Some(false),
        }
    }

    /// Raw bytes, sent verbatim without CR.
    pub fn bytes(bytes: impl AsRef<[u8]>) -> Self {
        Self {
            data: None,
            base64: Some(dotterm_core_client::encode_base64(bytes.as_ref())),
            append_cr: None,
        }
    }

    /// Pre-encoded base64 bytes (validated by the shared operation layer).
    pub fn base64(encoded: impl Into<String>) -> Self {
        Self {
            data: None,
            base64: Some(encoded.into()),
            append_cr: None,
        }
    }

    /// Control whether `text` gets a trailing CR (ignored for raw bytes).
    pub fn append_cr(mut self, append: bool) -> Self {
        self.append_cr = Some(append);
        self
    }

    pub(crate) fn into_parts(self) -> (Option<String>, Option<String>, Option<bool>) {
        (self.data, self.base64, self.append_cr)
    }
}

impl fmt::Debug for SessionInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionInput")
            .field("text_len", &self.data.as_ref().map(String::len))
            .field("base64_len", &self.base64.as_ref().map(String::len))
            .field("append_cr", &self.append_cr)
            .finish()
    }
}

/// Options for `session.resize`.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SessionResizeOptions {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: Option<u16>,
    pub pixel_height: Option<u16>,
    pub background: bool,
}

impl SessionResizeOptions {
    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            pixel_width: None,
            pixel_height: None,
            background: false,
        }
    }

    pub fn pixel_size(mut self, width: u16, height: u16) -> Self {
        self.pixel_width = Some(width);
        self.pixel_height = Some(height);
        self
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `session.snapshot`.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionSnapshotOptions {
    pub format: crate::types::SnapshotFormat,
    pub background: bool,
}

impl SessionSnapshotOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn format(mut self, format: crate::types::SnapshotFormat) -> Self {
        self.format = format;
        self
    }

    /// Include raw `lines`/`styles` in the returned snapshot.
    pub fn json(mut self) -> Self {
        self.format = crate::types::SnapshotFormat::Json;
        self
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `session.wait`.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionWaitOptions {
    pub timeout_ms: Option<u64>,
    pub interval_ms: Option<u64>,
    pub background: bool,
    /// Cooperative cancellation token; cancelling returns
    /// [`ErrorCode::Cancelled`] without waiting for `timeout_ms`.
    pub cancel: Option<Cancellation>,
}

impl SessionWaitOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    pub fn interval_ms(mut self, interval_ms: u64) -> Self {
        self.interval_ms = Some(interval_ms);
        self
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }

    /// Attach a cancellation token; cancelling the token makes the wait fail
    /// with the stable `cancelled` error code.
    pub fn cancellation(mut self, cancel: Cancellation) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

/// Options for `session.read` (bounded read-only tail read, docs/11 §6.4).
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionReadOptions {
    pub max_lines: Option<u32>,
    pub max_bytes: Option<u32>,
    pub filter: Option<String>,
    pub background: bool,
}

impl SessionReadOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn max_lines(mut self, max_lines: u32) -> Self {
        self.max_lines = Some(max_lines);
        self
    }

    pub fn max_bytes(mut self, max_bytes: u32) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }

    pub fn filter(mut self, filter: impl Into<String>) -> Self {
        self.filter = Some(filter.into());
        self
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `session.history`.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct SessionHistoryOptions {
    /// Maximum newest history lines (`None` = all retained lines).
    pub max_lines: Option<u32>,
    pub background: bool,
}

impl SessionHistoryOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn max_lines(mut self, max_lines: u32) -> Self {
        self.max_lines = Some(max_lines);
        self
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `session.snapshotSlice`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SnapshotSliceOptions {
    pub start_row: u16,
    pub max_rows: u16,
    pub background: bool,
}

impl SnapshotSliceOptions {
    pub fn new(start_row: u16, max_rows: u16) -> Self {
        Self {
            start_row,
            max_rows,
            background: false,
        }
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `session.logging` toggle.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct SessionLoggingOptions {
    pub background: bool,
}

impl SessionLoggingOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

/// Options for `command.run`.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct CommandRunOptions {
    pub args: BTreeMap<String, String>,
    pub target: Option<Target>,
    pub session_id: Option<SessionId>,
    pub background: bool,
}

impl CommandRunOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn arg(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.args.insert(key.into(), value.into());
        self
    }

    pub fn args(mut self, args: BTreeMap<String, String>) -> Self {
        self.args = args;
        self
    }

    pub fn target(mut self, target: Target) -> Self {
        self.target = Some(target);
        self
    }

    pub fn session_id(mut self, session_id: impl Into<SessionId>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }
}

// ---------------------------------------------------------------------------
// `system.*`
// ---------------------------------------------------------------------------

/// Handle for `system.*` operations.
#[derive(Debug, Clone, Copy)]
pub struct SystemOps<'a> {
    client: &'a Client,
}

impl<'a> SystemOps<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    /// `system.status`: Core version, uptime, session count, protocol version
    /// and capabilities.
    pub async fn status(&self) -> Result<SystemStatus, SdkError> {
        let result = self
            .client
            .read_call(|inner| Box::pin(async move { inner.system_status().await }))
            .await?;
        Ok(result.into())
    }

    /// `system.metrics`: aggregate transport/performance counters (never
    /// terminal content or secrets).
    pub async fn metrics(&self) -> Result<CoreMetrics, SdkError> {
        let result = self
            .client
            .read_call(|inner| Box::pin(async move { inner.system_metrics().await }))
            .await?;
        Ok(result.into())
    }

    /// `system.hello`: legacy handshake (protocol version + capabilities) with
    /// the fixed `sdk` source and configured client name.
    pub async fn hello(&self) -> Result<HelloInfo, SdkError> {
        let result = self
            .client
            .read_call(|inner| Box::pin(async move { inner.system_hello().await }))
            .await?;
        Ok(result.into())
    }

    /// `system.hello` + capability-gated `system.negotiate` reporting
    /// [`crate::SDK_VERSION`] and the protocol version this SDK targets.
    pub async fn negotiate(&self) -> Result<HelloInfo, SdkError> {
        let result = self
            .client
            .read_call(|inner| {
                Box::pin(async move { inner.system_negotiate(crate::events::SDK_VERSION).await })
            })
            .await?;
        Ok(result.into())
    }
}

// ---------------------------------------------------------------------------
// `profile.*` (no secret resolution by design)
// ---------------------------------------------------------------------------

/// Handle for `profile.*` operations. The SDK intentionally provides no
/// secret/keychain resolution API; Profile content only carries `secret://`
/// references.
#[derive(Debug, Clone, Copy)]
pub struct ProfileOps<'a> {
    client: &'a Client,
}

impl<'a> ProfileOps<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    pub async fn list(&self) -> Result<ProfileListResult, SdkError> {
        let result = self
            .client
            .read_call(|inner| Box::pin(async move { inner.profile_list().await }))
            .await?;
        Ok(result.into())
    }

    pub async fn show(&self, id: impl AsRef<str>) -> Result<ProfileShowResult, SdkError> {
        let params = ProfileIdParams {
            id: id.as_ref().to_string(),
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.profile_show(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// `profile.read`: canonical read of one Profile document (YAML content
    /// with `secret://` references only; no secret resolution).
    pub async fn read(&self, id: impl AsRef<str>) -> Result<ProfileDocument, SdkError> {
        Ok(self.show(id).await?.profile)
    }

    /// `profile.watch`: subscribe to Profile change/diagnostic events on a
    /// dedicated connection (bounded queue + [`Event::Lagged`] semantics).
    pub async fn watch(&self) -> Result<Subscription, SdkError> {
        self.client.require_capability("profile.watch")?;
        let mut conn = self.client.open_event_connection().await?;
        conn.profile_watch().await.map_err(SdkError::from)?;
        let filter = EventFilter::new().events(["profileChanged", "profileDiagnostics"]);
        Ok(Subscription::from_connection(
            conn,
            filter,
            self.client.options().event_queue_capacity,
        ))
    }

    pub async fn validate(&self, id: impl AsRef<str>) -> Result<ProfileValidateResult, SdkError> {
        let params = ProfileIdParams {
            id: id.as_ref().to_string(),
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.profile_validate(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// Save YAML content using optimistic locking (`expected_revision`). Write
    /// operations are never retried automatically.
    pub async fn save(
        &self,
        id: impl AsRef<str>,
        expected_revision: u64,
        content: impl Into<String>,
    ) -> Result<ProfileSaveResult, SdkError> {
        let inner = self.client.async_client().clone();
        let params = ProfileSaveParams {
            id: id.as_ref().to_string(),
            expected_revision,
            content: content.into(),
        };
        let result = self
            .client
            .write_call(move || async move { inner.profile_save(params).await })
            .await?;
        Ok(result.into())
    }
}

// ---------------------------------------------------------------------------
// `session.*`
// ---------------------------------------------------------------------------

/// Initial snapshot plus bounded event stream returned by
/// [`SessionOps::subscribe`].
pub struct SessionSubscription {
    /// Initial snapshot (`None` when subscribing from a non-zero `last_seq`
    /// without replay fallback).
    pub snapshot: Option<SessionSnapshot>,
    /// Filtered event subscription (session-scoped).
    pub subscription: Subscription,
}

impl SessionSubscription {
    pub async fn next(&mut self) -> Option<Result<Event, SdkError>> {
        self.subscription.next().await
    }

    pub fn try_next(&mut self) -> Option<Result<Event, SdkError>> {
        self.subscription.try_next()
    }
}

/// Handle for `session.*` operations. All session operations accept an
/// explicit session id; `background` options require the `session.background`
/// capability and never change Core focus/GUI tabs.
#[derive(Debug, Clone, Copy)]
pub struct SessionOps<'a> {
    client: &'a Client,
}

impl<'a> SessionOps<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    fn gate_background(&self, background: bool) -> Result<(), SdkError> {
        if background {
            self.client.require_capability(CAP_SESSION_BACKGROUND)?;
        }
        Ok(())
    }

    /// `session.open`: open a session from a Profile. With `background=true`
    /// the new session does not become the focused session.
    pub async fn open(
        &self,
        profile_id: impl AsRef<str>,
        options: SessionOpenOptions,
    ) -> Result<SessionOpenResult, SdkError> {
        self.gate_background(options.background)?;
        let inner = self.client.async_client().clone();
        let params = SessionOpenParams {
            profile_id: profile_id.as_ref().to_string(),
            background: options.background,
        };
        let result = self
            .client
            .write_call(move || async move { inner.session_open(params).await })
            .await?;
        Ok(result.into())
    }

    /// `session.list`: all sessions plus Core's focused session id.
    pub async fn list(&self) -> Result<SessionListResult, SdkError> {
        let result = self
            .client
            .read_call(|inner| Box::pin(async move { inner.session_list().await }))
            .await?;
        Ok(result.into())
    }

    /// `session.close`.
    pub async fn close(
        &self,
        session_id: impl AsRef<str>,
        options: SessionCloseOptions,
    ) -> Result<SessionCloseResult, SdkError> {
        self.gate_background(options.background)?;
        let inner = self.client.async_client().clone();
        let params = SessionCloseParams {
            session_id: session_id.as_ref().to_string(),
            background: options.background,
        };
        let result = self
            .client
            .write_call(move || async move { inner.session_close(params).await })
            .await?;
        Ok(result.into())
    }

    /// `session.focus`: set (`Some(id)`) or query (`None`) the focused session.
    pub async fn focus(
        &self,
        session_id: Option<&str>,
    ) -> Result<SessionFocusResult, SdkError> {
        self.client.require_capability(CAP_SESSION_FOCUS)?;
        let inner = self.client.async_client().clone();
        let is_write = session_id.is_some();
        let params = SessionFocusParams {
            session_id: session_id.map(str::to_string),
        };
        let result = if is_write {
            self.client
                .write_call(move || async move { inner.session_focus(params).await })
                .await?
        } else {
            self.client
                .read_call(move |inner| {
                    let params = params.clone();
                    Box::pin(async move { inner.session_focus(params).await })
                })
                .await?
        };
        Ok(result.into())
    }

    /// `session.reconnect`: reconnect a transport in place (same session id,
    /// history preserved). Idempotent; honors the opt-in retry policy.
    pub async fn reconnect(&self, session_id: impl AsRef<str>) -> Result<SessionReconnectResult, SdkError> {
        self.client.require_capability(CAP_SESSION_RECONNECT)?;
        let params = SessionReconnectParams {
            session_id: session_id.as_ref().to_string(),
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.session_reconnect(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// `session.logging` query: whether this session currently has a live
    /// session-log recorder. Idempotent read; honors the retry policy.
    pub async fn logging(&self, session_id: impl AsRef<str>) -> Result<SessionLoggingResult, SdkError> {
        let result = self
            .logging_with(session_id, None, SessionLoggingOptions::default())
            .await?;
        Ok(result)
    }

    /// `session.logging` toggle (`enabled = Some(true/false)`). Write
    /// operation; never retried automatically.
    pub async fn set_logging(
        &self,
        session_id: impl AsRef<str>,
        enabled: bool,
    ) -> Result<SessionLoggingResult, SdkError> {
        self.logging_with(
            session_id,
            Some(enabled),
            SessionLoggingOptions::default(),
        )
        .await
    }

    /// `session.logging` with explicit query (`None`) / toggle (`Some`) and
    /// options.
    pub async fn logging_with(
        &self,
        session_id: impl AsRef<str>,
        enabled: Option<bool>,
        options: SessionLoggingOptions,
    ) -> Result<SessionLoggingResult, SdkError> {
        self.client.require_capability("session.logging")?;
        self.gate_background(options.background)?;
        let inner = self.client.async_client().clone();
        let params = SessionLoggingParams {
            session_id: session_id.as_ref().to_string(),
            enabled,
        };
        let result = if enabled.is_some() {
            self.client
                .write_call(move || async move { inner.session_logging(params).await })
                .await?
        } else {
            self.client
                .read_call(move |inner| {
                    let params = params.clone();
                    Box::pin(async move { inner.session_logging(params).await })
                })
                .await?
        };
        Ok(SessionLoggingResult {
            session_id: result.session_id.into(),
            recording: result.recording,
        })
    }

    /// `session.stats`: per-session I/O and control counters (never terminal
    /// contents or secrets). Idempotent read.
    pub async fn stats(&self, session_id: impl AsRef<str>) -> Result<SessionStatsResult, SdkError> {
        self.client.require_capability("session.stats")?;
        let params = SessionStatsParams {
            session_id: session_id.as_ref().to_string(),
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.session_stats(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// `session.history`: scrollback history above the visible viewport.
    pub async fn history(&self, session_id: impl AsRef<str>) -> Result<SessionHistory, SdkError> {
        self.history_with(session_id, SessionHistoryOptions::default())
            .await
    }

    pub async fn history_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionHistoryOptions,
    ) -> Result<SessionHistory, SdkError> {
        self.client.require_capability("session.history")?;
        self.gate_background(options.background)?;
        let params = SessionHistoryParams {
            session_id: session_id.as_ref().to_string(),
            max_lines: options.max_lines,
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.session_history(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// `session.read`: bounded read-only terminal tail read (docs/11 §6.4).
    pub async fn read(&self, session_id: impl AsRef<str>) -> Result<SessionReadResult, SdkError> {
        self.read_with(session_id, SessionReadOptions::default())
            .await
    }

    pub async fn read_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionReadOptions,
    ) -> Result<SessionReadResult, SdkError> {
        self.client.require_capability("session.read")?;
        self.gate_background(options.background)?;
        let params = SessionReadParams {
            session_id: session_id.as_ref().to_string(),
            max_lines: options.max_lines,
            max_bytes: options.max_bytes,
            filter: options.filter,
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.session_read(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// `session.snapshotSlice`: one paginated visible-grid snapshot slice.
    pub async fn snapshot_slice(
        &self,
        session_id: impl AsRef<str>,
        start_row: u16,
        max_rows: u16,
    ) -> Result<SessionSnapshotSlice, SdkError> {
        self.snapshot_slice_with(
            session_id,
            SnapshotSliceOptions::new(start_row, max_rows),
        )
        .await
    }

    pub async fn snapshot_slice_with(
        &self,
        session_id: impl AsRef<str>,
        options: SnapshotSliceOptions,
    ) -> Result<SessionSnapshotSlice, SdkError> {
        self.client.require_capability("session.snapshot.slice")?;
        self.gate_background(options.background)?;
        let session_id = session_id.as_ref().to_string();
        let start_row = options.start_row;
        let max_rows = options.max_rows;
        let result = self
            .client
            .read_call(move |inner| {
                let session_id = session_id.clone();
                Box::pin(async move {
                    inner
                        .session_snapshot_slice(&session_id, start_row, max_rows)
                        .await
                })
            })
            .await?;
        Ok(result.into())
    }

    /// `session.input` with default options (text + trailing CR, routed to
    /// `session_id`).
    pub async fn input(
        &self,
        session_id: impl AsRef<str>,
        data: impl Into<String>,
    ) -> Result<SessionInputResult, SdkError> {
        self.input_with(
            session_id,
            SessionInput::text(data),
            SessionInputOptions::default(),
        )
        .await
    }

    /// `session.input` with explicit payload/options. Write operation; never
    /// retried automatically to avoid duplicate input.
    pub async fn input_with(
        &self,
        session_id: impl AsRef<str>,
        input: SessionInput,
        options: SessionInputOptions,
    ) -> Result<SessionInputResult, SdkError> {
        self.gate_background(options.background)?;
        let inner = self.client.async_client().clone();
        let params = SessionInputParams {
            session_id: session_id.as_ref().to_string(),
            data: input.data,
            base64: input.base64,
            target: options.target.map(|target| target.to_wire()),
            append_cr: input.append_cr,
            background: options.background,
        };
        let result = self
            .client
            .write_call(move || async move { inner.session_input(params).await })
            .await?;
        Ok(result.into())
    }

    /// `session.resize` with default pixel size.
    pub async fn resize(
        &self,
        session_id: impl AsRef<str>,
        cols: u16,
        rows: u16,
    ) -> Result<SessionResizeResult, SdkError> {
        self.resize_with(session_id, SessionResizeOptions::new(cols, rows))
            .await
    }

    pub async fn resize_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionResizeOptions,
    ) -> Result<SessionResizeResult, SdkError> {
        self.gate_background(options.background)?;
        let inner = self.client.async_client().clone();
        let params = SessionResizeParams {
            session_id: session_id.as_ref().to_string(),
            cols: options.cols,
            rows: options.rows,
            pixel_width: options.pixel_width,
            pixel_height: options.pixel_height,
            background: options.background,
        };
        let result = self
            .client
            .write_call(move || async move { inner.session_resize(params).await })
            .await?;
        Ok(result.into())
    }

    /// `session.snapshot` (text format).
    pub async fn snapshot(&self, session_id: impl AsRef<str>) -> Result<SessionSnapshot, SdkError> {
        self.snapshot_with(session_id, SessionSnapshotOptions::default())
            .await
    }

    pub async fn snapshot_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionSnapshotOptions,
    ) -> Result<SessionSnapshot, SdkError> {
        self.gate_background(options.background)?;
        let format = match options.format {
            crate::types::SnapshotFormat::Text => CoreSnapshotFormat::Text,
            crate::types::SnapshotFormat::Json => CoreSnapshotFormat::Json,
        };
        let params = SessionSnapshotParams {
            session_id: session_id.as_ref().to_string(),
            format: Some(format),
            background: options.background,
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.session_snapshot(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// `session.wait` with default timeout (10s) and poll interval (100ms).
    pub async fn wait(
        &self,
        session_id: impl AsRef<str>,
        text: impl AsRef<str>,
    ) -> Result<WaitMatch, SdkError> {
        self.wait_with(session_id, text, SessionWaitOptions::default())
            .await
    }

    pub async fn wait_with(
        &self,
        session_id: impl AsRef<str>,
        text: impl AsRef<str>,
        options: SessionWaitOptions,
    ) -> Result<WaitMatch, SdkError> {
        self.gate_background(options.background)?;
        let cancel = options.cancel.clone();
        let params = SessionWaitParams {
            session_id: session_id.as_ref().to_string(),
            text: text.as_ref().to_string(),
            timeout_ms: options.timeout_ms,
            interval_ms: options.interval_ms,
            background: options.background,
        };
        let wait = self.client.read_call(move |inner| {
            let params = params.clone();
            Box::pin(async move { inner.session_wait(params).await })
        });
        let result = match cancel {
            Some(cancel) => {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        return Err(SdkError::new(
                            ErrorCode::Cancelled,
                            "session.wait was cancelled",
                        ));
                    }
                    result = wait => result?,
                }
            }
            None => wait.await?,
        };
        Ok(result.into())
    }

    /// Opt into the optional shared-memory data plane for one session
    /// (`dataPlane.attach`). Requires capability `session.dataplane.shm`; JSON
    /// IPC remains the control plane and automatic fallback.
    pub async fn attach_data_plane(
        &self,
        session_id: impl AsRef<str>,
    ) -> Result<DataPlaneSession, SdkError> {
        self.client.require_capability("session.dataplane.shm")?;
        let session_id = session_id.as_ref().to_string();
        if session_id.trim().is_empty() {
            return Err(SdkError::invalid_argument("session_id must not be empty"));
        }
        let mut conn = self.client.open_event_connection().await?;
        if self.client.supports("session.visible") {
            conn.session_set_visible(&[session_id.clone()])
                .await
                .map_err(SdkError::from)?;
        }
        let info = conn
            .data_plane_attach(&session_id)
            .await
            .map_err(SdkError::from)?;
        let reader = dotterm_ipc::data_plane::ShmReader::open(
            &info.segment_name,
            info.slot_count,
            info.slot_size,
        )
        .map_err(|e| {
            SdkError::new(
                ErrorCode::DataPlaneUnavailable,
                format!("failed to open shared-memory data-plane segment: {e}"),
            )
        })?;
        let info = crate::types::DataPlaneInfo::from(info);
        Ok(DataPlaneSession::new(conn, info, reader))
    }

    /// `session.subscribe`: subscribe to one session's terminal stream on a
    /// dedicated connection, returning the optional initial snapshot and a
    /// bounded [`Subscription`] for replayed/live events.
    pub async fn subscribe(
        &self,
        session_id: impl AsRef<str>,
        last_seq: u64,
    ) -> Result<SessionSubscription, SdkError> {
        let session_id = session_id.as_ref();
        if session_id.trim().is_empty() {
            return Err(SdkError::invalid_argument("session_id must not be empty"));
        }
        self.client.require_capability(CAP_SESSION_SUBSCRIBE)?;
        let mut conn = self.client.open_event_connection().await?;
        if self.client.supports("session.visible") {
            conn.session_set_visible(&[session_id.to_string()])
                .await
                .map_err(SdkError::from)?;
        }
        let snapshot = conn
            .session_subscribe(session_id, last_seq)
            .await
            .map_err(SdkError::from)?;
        let filter = EventFilter::for_session(session_id.to_string());
        let subscription = Subscription::from_connection(
            conn,
            filter,
            self.client.options().event_queue_capacity,
        );
        Ok(SessionSubscription {
            snapshot: snapshot.map(Into::into),
            subscription,
        })
    }
}

// ---------------------------------------------------------------------------
// `command.run`
// ---------------------------------------------------------------------------

/// Handle for `command.run`.
#[derive(Debug, Clone, Copy)]
pub struct CommandOps<'a> {
    client: &'a Client,
}

impl<'a> CommandOps<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    /// Expand a Profile quick command and write it to the target session.
    pub async fn run(
        &self,
        profile_id: impl AsRef<str>,
        command_id: impl AsRef<str>,
        args: BTreeMap<String, String>,
    ) -> Result<CommandRunResult, SdkError> {
        self.run_with(
            profile_id,
            command_id,
            CommandRunOptions::default().args(args),
        )
        .await
    }

    pub async fn run_with(
        &self,
        profile_id: impl AsRef<str>,
        command_id: impl AsRef<str>,
        options: CommandRunOptions,
    ) -> Result<CommandRunResult, SdkError> {
        if options.background {
            self.client.require_capability(CAP_SESSION_BACKGROUND)?;
        }
        let inner = self.client.async_client().clone();
        let params = CommandRunParams {
            profile_id: profile_id.as_ref().to_string(),
            command_id: command_id.as_ref().to_string(),
            args: Some(options.args),
            target: options.target.map(|target| target.to_wire()),
            session_id: options.session_id.map(|id| id.into_string()),
            background: options.background,
        };
        let result = self
            .client
            .write_call(move || async move { inner.command_run(params).await })
            .await?;
        Ok(result.into())
    }
}

/// Convenience alias for callers that want a strongly typed profile id.
pub fn profile_id(id: impl Into<ProfileId>) -> ProfileId {
    id.into()
}
