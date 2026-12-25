//! Plugin management operations (SDK client) and the plugin-side client
//! (plugin connection + observe-only Hooks).
//!
//! Two distinct identities exist and must not be confused:
//!
//! - [`crate::Client`] is a regular SDK client with the fixed audit source
//!   `sdk`. It can list/query/invoke plugins (`plugin.list`/`plugin.status`/
//!   `plugin.action`) but Core rejects `plugin.hello` and `hooks.subscribe` on
//!   this connection.
//! - [`PluginClient`] is for the external plugin process itself. Its audit
//!   source is fixed to `plugin` by Core and it binds a single persistent
//!   connection via `plugin.hello`, after which Core enforces the plugin's
//!   effective grants for every request on that connection (including
//!   `session.read`, `session.input` and `hooks.subscribe`).
//!
//! Neither identity can forge `source` or access secrets/keychain values.

use std::collections::BTreeMap;
use std::fmt;

use dotterm_core_client::{
    HooksSubscribeParams, PluginActionParams, PluginHelloParams, PluginStatusParams,
    SessionInputParams, SessionReadParams,
};
use dotterm_protocol::{ClientSource, PLUGIN_API_MAJOR};

use crate::client::{Client, ClientOptions};
use crate::error::{ErrorCode, SdkError};
use crate::events::{Event, SDK_VERSION};
use crate::hooks::{HookEvent, HookFilter, HooksSubscribed};
use crate::ops::{
    SessionInput, SessionInputOptions, SessionReadOptions, SessionSnapshotOptions,
    SnapshotSliceOptions,
};
use crate::types::{
    SessionId, SessionInputResult, SessionListResult, SessionReadResult, SessionSnapshot,
    SessionSnapshotSlice,
};

// ---------------------------------------------------------------------------
// Stable plugin DTOs
// ---------------------------------------------------------------------------

/// Plugin lifecycle state (`plugin.list` / `plugin.status`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PluginRuntimeState {
    #[default]
    Disabled,
    Stopped,
    Starting,
    Running,
    Restarting,
    Failed,
    Invalid,
}

impl From<dotterm_protocol::PluginRuntimeState> for PluginRuntimeState {
    fn from(value: dotterm_protocol::PluginRuntimeState) -> Self {
        match value {
            dotterm_protocol::PluginRuntimeState::Disabled => Self::Disabled,
            dotterm_protocol::PluginRuntimeState::Stopped => Self::Stopped,
            dotterm_protocol::PluginRuntimeState::Starting => Self::Starting,
            dotterm_protocol::PluginRuntimeState::Running => Self::Running,
            dotterm_protocol::PluginRuntimeState::Restarting => Self::Restarting,
            dotterm_protocol::PluginRuntimeState::Failed => Self::Failed,
            dotterm_protocol::PluginRuntimeState::Invalid => Self::Invalid,
        }
    }
}

/// Plugin validation/runtime diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginDiagnostic {
    pub severity: String,
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub path: String,
}

impl From<dotterm_protocol::PluginDiagnostic> for PluginDiagnostic {
    fn from(value: dotterm_protocol::PluginDiagnostic) -> Self {
        Self {
            severity: value.severity,
            code: value.code,
            message: value.message,
            path: value.path,
        }
    }
}

/// Declarative toolbar contribution.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginToolbarItem {
    pub id: String,
    pub label: String,
    pub icon: Option<String>,
    pub location: String,
    pub action: String,
    pub tooltip: Option<String>,
}

impl From<dotterm_protocol::PluginToolbarItem> for PluginToolbarItem {
    fn from(value: dotterm_protocol::PluginToolbarItem) -> Self {
        Self {
            id: value.id,
            label: value.label,
            icon: value.icon,
            location: value.location,
            action: value.action,
            tooltip: value.tooltip,
        }
    }
}

/// Declarative plugin action metadata.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginActionItem {
    pub id: String,
    pub label: Option<String>,
    pub description: Option<String>,
}

impl From<dotterm_protocol::PluginActionItem> for PluginActionItem {
    fn from(value: dotterm_protocol::PluginActionItem) -> Self {
        Self {
            id: value.id,
            label: value.label,
            description: value.description,
        }
    }
}

/// Declarative status-bar contribution.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginStatusBarItem {
    pub id: String,
    pub text: Option<String>,
    pub icon: Option<String>,
    pub action: Option<String>,
}

impl From<dotterm_protocol::PluginStatusBarItem> for PluginStatusBarItem {
    fn from(value: dotterm_protocol::PluginStatusBarItem) -> Self {
        Self {
            id: value.id,
            text: value.text,
            icon: value.icon,
            action: value.action,
        }
    }
}

/// Declarative plugin contributions (pure data, no UI code).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginContributions {
    pub toolbar: Vec<PluginToolbarItem>,
    pub actions: Vec<PluginActionItem>,
    pub status_bar: Vec<PluginStatusBarItem>,
    pub quick_commands: Vec<String>,
    pub profiles: Vec<String>,
    pub themes: Vec<String>,
    pub icons: Vec<String>,
}

impl From<dotterm_protocol::PluginContributions> for PluginContributions {
    fn from(value: dotterm_protocol::PluginContributions) -> Self {
        Self {
            toolbar: value.toolbar.into_iter().map(Into::into).collect(),
            actions: value.actions.into_iter().map(Into::into).collect(),
            status_bar: value.status_bar.into_iter().map(Into::into).collect(),
            quick_commands: value.quick_commands,
            profiles: value.profiles,
            themes: value.themes,
            icons: value.icons,
        }
    }
}

/// One plugin audit summary entry (metadata only; never payloads/secrets).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginAuditEntry {
    pub at_ms: u64,
    pub plugin_id: String,
    pub operation: String,
    pub outcome: String,
    pub detail: Option<String>,
}

impl From<dotterm_protocol::PluginAuditEntry> for PluginAuditEntry {
    fn from(value: dotterm_protocol::PluginAuditEntry) -> Self {
        Self {
            at_ms: value.at_ms,
            plugin_id: value.plugin_id,
            operation: value.operation,
            outcome: value.outcome,
            detail: value.detail,
        }
    }
}

/// Full plugin status (`plugin.list` / `plugin.status`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub manifest_digest: String,
    pub enabled: bool,
    pub valid: bool,
    pub state: PluginRuntimeState,
    pub declared_operations: Vec<String>,
    pub declared_events: Vec<String>,
    pub granted_operations: Vec<String>,
    pub granted_events: Vec<String>,
    pub effective_operations: Vec<String>,
    pub effective_events: Vec<String>,
    pub diagnostics: Vec<PluginDiagnostic>,
    pub contributions: PluginContributions,
    pub last_error: Option<String>,
    pub restart_count: u32,
    pub audit: Vec<PluginAuditEntry>,
}

impl From<dotterm_protocol::PluginStatus> for PluginStatus {
    fn from(value: dotterm_protocol::PluginStatus) -> Self {
        Self {
            id: value.id,
            name: value.name,
            version: value.version,
            description: value.description,
            manifest_digest: value.manifest_digest,
            enabled: value.enabled,
            valid: value.valid,
            state: value.state.into(),
            declared_operations: value.declared_operations,
            declared_events: value.declared_events,
            granted_operations: value.granted_operations,
            granted_events: value.granted_events,
            effective_operations: value.effective_operations,
            effective_events: value.effective_events,
            diagnostics: value.diagnostics.into_iter().map(Into::into).collect(),
            contributions: value.contributions.into(),
            last_error: value.last_error,
            restart_count: value.restart_count,
            audit: value.audit.into_iter().map(Into::into).collect(),
        }
    }
}

/// `plugin.list` result.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginListResult {
    pub plugins: Vec<PluginStatus>,
}

impl From<dotterm_core_client::PluginListResult> for PluginListResult {
    fn from(value: dotterm_core_client::PluginListResult) -> Self {
        Self {
            plugins: value.plugins.into_iter().map(Into::into).collect(),
        }
    }
}

/// `plugin.action` result.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginActionResult {
    pub plugin_id: String,
    pub action_id: String,
    pub request_id: String,
    pub ok: bool,
    pub message: Option<String>,
    pub elapsed_ms: u64,
}

impl From<dotterm_protocol::PluginActionResult> for PluginActionResult {
    fn from(value: dotterm_protocol::PluginActionResult) -> Self {
        Self {
            plugin_id: value.plugin_id,
            action_id: value.action_id,
            request_id: value.request_id,
            ok: value.ok,
            message: value.message,
            elapsed_ms: value.elapsed_ms,
        }
    }
}

/// Options for `plugin.action`.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PluginActionOptions {
    pub session_id: Option<SessionId>,
    pub args: BTreeMap<String, String>,
}

impl fmt::Debug for PluginActionOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Action argument values may contain sensitive user input; Debug only
        // shows the keys/count.
        f.debug_struct("PluginActionOptions")
            .field("session_id", &self.session_id)
            .field("arg_count", &self.args.len())
            .field("arg_keys", &self.args.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl PluginActionOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn session_id(mut self, session_id: impl Into<SessionId>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn arg(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.args.insert(key.into(), value.into());
        self
    }

    pub fn args(mut self, args: BTreeMap<String, String>) -> Self {
        self.args = args;
        self
    }
}

/// Identity a plugin process reports in `plugin.hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginIdentity {
    pub plugin_id: String,
    /// Deterministic manifest digest of `plugin.yaml` (SHA-256 hex), as
    /// announced by the Plugin Host.
    pub manifest_digest: String,
    /// Target SDK API major version (defaults to [`PLUGIN_API_MAJOR`]).
    pub api_version: String,
}

impl PluginIdentity {
    pub fn new(plugin_id: impl Into<String>, manifest_digest: impl Into<String>) -> Self {
        Self {
            plugin_id: plugin_id.into(),
            manifest_digest: manifest_digest.into(),
            api_version: PLUGIN_API_MAJOR.to_string(),
        }
    }

    pub fn api_version(mut self, api_version: impl Into<String>) -> Self {
        self.api_version = api_version.into();
        self
    }
}

/// `plugin.hello` result: bound identity + effective grants.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub struct PluginHelloResult {
    pub plugin_id: String,
    pub manifest_digest: String,
    pub api_version: String,
    pub granted_operations: Vec<String>,
    pub granted_events: Vec<String>,
}

impl From<dotterm_core_client::PluginHelloResult> for PluginHelloResult {
    fn from(value: dotterm_core_client::PluginHelloResult) -> Self {
        Self {
            plugin_id: value.plugin_id,
            manifest_digest: value.manifest_digest,
            api_version: value.api_version,
            granted_operations: value.granted_operations,
            granted_events: value.granted_events,
        }
    }
}

impl PluginHelloResult {
    pub fn can_operate(&self, operation: &str) -> bool {
        self.granted_operations.iter().any(|op| op == operation)
    }

    pub fn can_subscribe(&self, event: &str) -> bool {
        self.granted_events.iter().any(|name| name == event)
    }
}

// ---------------------------------------------------------------------------
// SDK client plugin management (`plugin.list` / `plugin.status` / `plugin.action`)
// ---------------------------------------------------------------------------

/// Handle for plugin management operations on a regular SDK [`Client`].
#[derive(Debug, Clone, Copy)]
pub struct PluginOps<'a> {
    client: &'a Client,
}

impl<'a> PluginOps<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    /// `plugin.list`: discovered plugins with grants, state and contributions.
    pub async fn list(&self) -> Result<PluginListResult, SdkError> {
        self.client.require_capability("plugins.manifest-v1")?;
        let result = self
            .client
            .read_call(|inner| Box::pin(async move { inner.plugin_list().await }))
            .await?;
        Ok(result.into())
    }

    /// `plugin.status`: one plugin's status (capability-gated).
    pub async fn status(&self, plugin_id: impl AsRef<str>) -> Result<PluginStatus, SdkError> {
        self.client.require_capability("plugins.manifest-v1")?;
        let params = PluginStatusParams {
            plugin_id: plugin_id.as_ref().to_string(),
        };
        let result = self
            .client
            .read_call(move |inner| {
                let params = params.clone();
                Box::pin(async move { inner.plugin_status(params).await })
            })
            .await?;
        Ok(result.into())
    }

    /// `plugin.action`: invoke a declared plugin action. Write operation; never
    /// retried automatically.
    pub async fn action(
        &self,
        plugin_id: impl AsRef<str>,
        action_id: impl AsRef<str>,
    ) -> Result<PluginActionResult, SdkError> {
        self.action_with(plugin_id, action_id, PluginActionOptions::default())
            .await
    }

    /// `plugin.action` with optional session id and arguments.
    pub async fn action_with(
        &self,
        plugin_id: impl AsRef<str>,
        action_id: impl AsRef<str>,
        options: PluginActionOptions,
    ) -> Result<PluginActionResult, SdkError> {
        self.client.require_capability("plugins.actions")?;
        let params = PluginActionParams {
            plugin_id: plugin_id.as_ref().to_string(),
            action_id: action_id.as_ref().to_string(),
            session_id: options.session_id.map(|id| id.into_string()),
            args: options.args,
        };
        let inner = self.client.async_client().clone();
        let result = self
            .client
            .write_call(move || async move { inner.plugin_action(params).await })
            .await?;
        Ok(result.into())
    }
}

// ---------------------------------------------------------------------------
// Plugin-side client (single persistent connection, source fixed `plugin`)
// ---------------------------------------------------------------------------

/// Plugin-process client: a single persistent Core connection bound to one
/// plugin identity, with the fixed audit source `plugin`.
///
/// Requests are sent sequentially on the same connection (`&mut self`):
/// `plugin.hello` binds the connection, after which Core enforces the plugin's
/// effective grants on every request. `hooks.subscribe` registers observe-only
/// Hook delivery on this connection; use [`Self::next_hook_event`] or
/// [`Self::next_event`] to consume events.
///
/// Cancellation caveat: event reads are not cancellation-safe mid-frame. If a
/// caller stops polling an in-flight event future, drop the client instead of
/// issuing another request on the same connection.
pub struct PluginClient {
    conn: dotterm_core_client::AsyncEventConnection,
    options: ClientOptions,
    socket: String,
    identity: PluginIdentity,
    hello: PluginHelloResult,
    capabilities: Vec<String>,
}

impl fmt::Debug for PluginClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginClient")
            .field("plugin_id", &self.identity.plugin_id)
            .field("socket", &self.socket)
            .field("granted_operations", &self.hello.granted_operations)
            .field("granted_events", &self.hello.granted_events)
            .finish()
    }
}

impl PluginClient {
    /// Connect as a plugin, run `system.hello` (`client_source: "plugin"`),
    /// then immediately bind via `plugin.hello`.
    ///
    /// Core rejects every request other than `plugin.hello` between
    /// `system.hello` and plugin binding on a plugin connection, so the
    /// capability-gated `system.negotiate` step is intentionally skipped here.
    ///
    /// Core is not launched unless [`ClientOptions::auto_start_core`] is
    /// explicitly enabled (plugin processes normally inherit a running Core).
    pub async fn connect(
        options: ClientOptions,
        identity: PluginIdentity,
    ) -> Result<Self, SdkError> {
        if identity.plugin_id.trim().is_empty() {
            return Err(SdkError::invalid_argument("plugin_id must not be empty"));
        }
        if identity.manifest_digest.trim().is_empty() {
            return Err(SdkError::invalid_argument(
                "manifest_digest must not be empty",
            ));
        }
        if identity.api_version.trim().is_empty() {
            return Err(SdkError::invalid_argument("api_version must not be empty"));
        }
        let socket = crate::client::resolve_socket(&options);
        crate::client::maybe_auto_start_core(&options, &socket).await?;
        let (mut conn, hello) =
            crate::client::connect_event_connection(&socket, &options, ClientSource::Plugin)
                .await?;
        if !hello
            .capabilities
            .iter()
            .any(|cap| cap == dotterm_protocol::CAP_SDK_SOURCE)
        {
            return Err(SdkError::unsupported_capability(
                dotterm_protocol::CAP_SDK_SOURCE,
            ));
        }
        if !hello
            .capabilities
            .iter()
            .any(|cap| cap == "plugins.manifest-v1")
        {
            return Err(SdkError::unsupported_capability("plugins.manifest-v1"));
        }
        let capabilities = hello.capabilities;
        let params = PluginHelloParams {
            plugin_id: identity.plugin_id.clone(),
            manifest_digest: identity.manifest_digest.clone(),
            sdk_version: SDK_VERSION.to_string(),
            api_version: identity.api_version.clone(),
        };
        let hello = conn
            .plugin_hello(params)
            .await
            .map_err(SdkError::from)?
            .into();
        Ok(Self {
            conn,
            options,
            socket,
            identity,
            hello,
            capabilities,
        })
    }

    /// Bound plugin id.
    pub fn plugin_id(&self) -> &str {
        &self.identity.plugin_id
    }

    /// Bound manifest digest.
    pub fn manifest_digest(&self) -> &str {
        &self.identity.manifest_digest
    }

    /// Bound SDK API version.
    pub fn api_version(&self) -> &str {
        &self.identity.api_version
    }

    /// Fixed audit source (`"plugin"`; cannot be overridden).
    pub fn source(&self) -> &'static str {
        "plugin"
    }

    /// Resolved local IPC socket/pipe name.
    pub fn socket(&self) -> &str {
        &self.socket
    }

    pub fn options(&self) -> &ClientOptions {
        &self.options
    }

    /// Effective grants returned by `plugin.hello`.
    pub fn hello(&self) -> &PluginHelloResult {
        &self.hello
    }

    /// Effective granted operations.
    pub fn granted_operations(&self) -> &[String] {
        &self.hello.granted_operations
    }

    /// Effective granted hook events.
    pub fn granted_events(&self) -> &[String] {
        &self.hello.granted_events
    }

    /// Whether `operation` was granted at `plugin.hello` time (Core re-checks
    /// grants on every request, so revocation takes effect immediately).
    pub fn can_operate(&self, operation: &str) -> bool {
        self.hello.can_operate(operation)
    }

    /// Whether `event` was granted at `plugin.hello` time.
    pub fn can_subscribe(&self, event: &str) -> bool {
        self.hello.can_subscribe(event)
    }

    fn require_capability(&self, capability: &str) -> Result<(), SdkError> {
        if self.capabilities.iter().any(|cap| cap == capability) {
            Ok(())
        } else {
            Err(SdkError::unsupported_capability(capability))
        }
    }

    fn gate_background(&self, background: bool) -> Result<(), SdkError> {
        if background {
            self.require_capability(dotterm_protocol::CAP_SESSION_BACKGROUND)?;
        }
        Ok(())
    }

    /// `session.list` on the plugin connection (focus is not queryable by
    /// plugins, so `focused_session_id` is always `None`).
    pub async fn session_list(&mut self) -> Result<SessionListResult, SdkError> {
        let result = self.conn.session_list().await.map_err(SdkError::from)?;
        Ok(result.into())
    }

    /// `session.snapshot` rendered locally from the raw snapshot (text or json
    /// format, same rendering as [`crate::SessionOps::snapshot_with`]).
    pub async fn session_snapshot(
        &mut self,
        session_id: impl AsRef<str>,
        options: SessionSnapshotOptions,
    ) -> Result<SessionSnapshot, SdkError> {
        self.gate_background(options.background)?;
        let snapshot = self
            .conn
            .terminal_snapshot(session_id.as_ref())
            .await
            .map_err(SdkError::from)?;
        let include_lines = matches!(options.format, crate::types::SnapshotFormat::Json);
        Ok(dotterm_core_client::snapshot_payload(&snapshot, include_lines).into())
    }

    /// `session.snapshotSlice` on the plugin connection.
    pub async fn session_snapshot_slice(
        &mut self,
        session_id: impl AsRef<str>,
        options: SnapshotSliceOptions,
    ) -> Result<SessionSnapshotSlice, SdkError> {
        self.gate_background(options.background)?;
        let slice = self
            .conn
            .session_snapshot_slice(session_id.as_ref(), options.start_row, options.max_rows)
            .await
            .map_err(SdkError::from)?;
        Ok(slice.into())
    }

    /// `session.read` bounded tail read on the plugin connection.
    pub async fn session_read(
        &mut self,
        session_id: impl AsRef<str>,
        options: SessionReadOptions,
    ) -> Result<SessionReadResult, SdkError> {
        self.require_capability("session.read")?;
        self.gate_background(options.background)?;
        let params = SessionReadParams {
            session_id: session_id.as_ref().to_string(),
            max_lines: options.max_lines,
            max_bytes: options.max_bytes,
            filter: options.filter,
        };
        let result = self
            .conn
            .session_read(params)
            .await
            .map_err(SdkError::from)?;
        Ok(result.into())
    }

    /// `session.input` on the plugin connection (Core forces
    /// `source = "plugin"` and records plugin audit/attribution).
    pub async fn session_input(
        &mut self,
        session_id: impl AsRef<str>,
        input: SessionInput,
        options: SessionInputOptions,
    ) -> Result<SessionInputResult, SdkError> {
        self.gate_background(options.background)?;
        let (data, base64, append_cr) = input.into_parts();
        let params = SessionInputParams {
            session_id: session_id.as_ref().to_string(),
            data,
            base64,
            target: options.target.map(|target| target.to_wire()),
            append_cr,
            background: options.background,
        };
        let result = self
            .conn
            .session_input(params)
            .await
            .map_err(SdkError::from)?;
        Ok(result.into())
    }

    /// `hooks.subscribe`: register observe-only Hook delivery on this
    /// connection. Core validates the plugin's grants and event allowlist.
    pub async fn hooks_subscribe(
        &mut self,
        filter: HookFilter,
    ) -> Result<HooksSubscribed, SdkError> {
        self.require_capability("hooks.subscribe")?;
        let params: HooksSubscribeParams = filter.to_params();
        let result = self
            .conn
            .hooks_subscribe(params)
            .await
            .map_err(SdkError::from)?;
        Ok(result.into())
    }

    /// `hooks.unsubscribe`: remove this connection's Hook subscription.
    pub async fn hooks_unsubscribe(&mut self) -> Result<(), SdkError> {
        self.conn.hooks_unsubscribe().await.map_err(SdkError::from)
    }

    /// Read the next event pushed on this connection (unknown events become
    /// [`Event::Unknown`]). Sequential: do not race this with another request
    /// on the same client.
    pub async fn next_event(&mut self) -> Result<Event, SdkError> {
        match self.conn.next_event().await.map_err(SdkError::from)? {
            dotterm_core_client::AsyncEventItem::Event(event) => Ok(event.into()),
            dotterm_core_client::AsyncEventItem::Unknown { name, raw } => {
                Ok(Event::Unknown { name, raw })
            }
        }
    }

    /// Wait for the next [`HookEvent`] envelope, skipping non-hook protocol
    /// events (e.g. terminal deltas or state events) received on the shared
    /// broadcast stream. Returns `IpcError` if Core shuts down/closes.
    pub async fn next_hook_event(&mut self) -> Result<HookEvent, SdkError> {
        loop {
            match self.next_event().await? {
                Event::HookEvent(hook) => return Ok(hook),
                Event::CoreShutdown => {
                    return Err(SdkError::new(
                        ErrorCode::IpcError,
                        "Core connection closed (coreShutdown)",
                    ));
                }
                _ => continue,
            }
        }
    }
}
