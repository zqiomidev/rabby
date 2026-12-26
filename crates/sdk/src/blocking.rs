//! Blocking facade over the async SDK client (`docs/11 §4.1`).
//!
//! Every blocking method drives the exact same async operation (same
//! validation, capability gates, retry policy, timeout and error codes) on a
//! private Tokio runtime, so the two APIs cannot drift. The runtime has a
//! single worker thread so background event-subscription tasks keep draining
//! Core while the caller is blocked in another request.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Runtime;

use crate::client::{Client, ClientOptions, Handshake};
use crate::data_plane::DataPlaneSession;
use crate::error::{ErrorCode, SdkError};
use crate::events::{Event, EventFilter, Subscription};
use crate::hooks::{HookEvent, HookFilter, HooksSubscribed};
use crate::ops::{
    CommandRunOptions, SessionCloseOptions, SessionHistoryOptions, SessionInput,
    SessionInputOptions, SessionLoggingOptions, SessionOpenOptions, SessionReadOptions,
    SessionResizeOptions, SessionSnapshotOptions, SessionSubscription, SessionWaitOptions,
    SnapshotSliceOptions,
};
use crate::plugin::{
    PluginActionOptions, PluginActionResult, PluginClient, PluginHelloResult, PluginIdentity,
    PluginListResult, PluginStatus,
};
use crate::types::{
    CommandRunResult, CoreMetrics, DataPlaneInfo, HelloInfo, ProfileDocument, ProfileListResult,
    ProfileSaveResult, ProfileShowResult, ProfileValidateResult, SessionCloseResult,
    SessionFocusResult, SessionHistory, SessionId, SessionInputResult, SessionListResult,
    SessionLoggingResult, SessionOpenResult, SessionReadResult, SessionReconnectResult,
    SessionResizeResult, SessionSnapshot, SessionSnapshotSlice, SessionStatsResult, SystemStatus,
    Target, TerminalDelta, WaitMatch,
};

fn build_runtime() -> Result<Runtime, SdkError> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("dotterm-sdk-blocking")
        .enable_all()
        .build()
        .map_err(|e| {
            SdkError::new(
                ErrorCode::IpcError,
                format!("failed to start SDK blocking runtime: {e}"),
            )
        })
}

/// Blocking SDK client (sync facade over [`Client`]). Cheap to clone.
#[derive(Clone)]
pub struct BlockingClient {
    runtime: Arc<Runtime>,
    inner: Client,
}

impl std::fmt::Debug for BlockingClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockingClient")
            .field("socket", &self.inner.socket())
            .field("handshake", &self.inner.handshake())
            .finish()
    }
}

impl BlockingClient {
    /// Blocking equivalent of [`Client::connect`].
    pub fn connect(options: ClientOptions) -> Result<Self, SdkError> {
        let runtime = build_runtime()?;
        let inner = runtime.block_on(Client::connect(options))?;
        Ok(Self {
            runtime: Arc::new(runtime),
            inner,
        })
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    pub fn handshake(&self) -> &Handshake {
        self.inner.handshake()
    }

    pub fn capabilities(&self) -> &[String] {
        self.inner.capabilities()
    }

    pub fn supports(&self, capability: &str) -> bool {
        self.inner.supports(capability)
    }

    pub fn socket(&self) -> &str {
        self.inner.socket()
    }

    pub fn source(&self) -> &'static str {
        "sdk"
    }

    pub fn options(&self) -> &ClientOptions {
        self.inner.options()
    }

    pub fn system(&self) -> BlockingSystemOps<'_> {
        BlockingSystemOps { client: self }
    }

    pub fn profiles(&self) -> BlockingProfileOps<'_> {
        BlockingProfileOps { client: self }
    }

    pub fn sessions(&self) -> BlockingSessionOps<'_> {
        BlockingSessionOps { client: self }
    }

    pub fn commands(&self) -> BlockingCommandOps<'_> {
        BlockingCommandOps { client: self }
    }

    pub fn plugins(&self) -> BlockingPluginOps<'_> {
        BlockingPluginOps { client: self }
    }

    pub fn events(&self) -> BlockingEvents<'_> {
        BlockingEvents { client: self }
    }
}

/// Blocking `system.*` handle.
#[derive(Debug, Clone, Copy)]
pub struct BlockingSystemOps<'a> {
    client: &'a BlockingClient,
}

impl<'a> BlockingSystemOps<'a> {
    pub fn status(&self) -> Result<SystemStatus, SdkError> {
        self.client.block_on(self.client.inner.system().status())
    }

    pub fn metrics(&self) -> Result<CoreMetrics, SdkError> {
        self.client.block_on(self.client.inner.system().metrics())
    }

    pub fn hello(&self) -> Result<HelloInfo, SdkError> {
        self.client.block_on(self.client.inner.system().hello())
    }

    pub fn negotiate(&self) -> Result<HelloInfo, SdkError> {
        self.client.block_on(self.client.inner.system().negotiate())
    }
}

/// Blocking bounded event subscription.
pub struct BlockingSubscription {
    runtime: Arc<Runtime>,
    inner: Subscription,
}

impl std::fmt::Debug for BlockingSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockingSubscription")
            .field("inner", &self.inner)
            .finish()
    }
}

impl BlockingSubscription {
    pub fn next(&mut self) -> Option<Result<Event, SdkError>> {
        self.runtime.block_on(self.inner.next())
    }

    pub fn try_next(&mut self) -> Option<Result<Event, SdkError>> {
        self.inner.try_next()
    }

    pub fn next_timeout(&mut self, timeout: Duration) -> Result<Option<Event>, SdkError> {
        self.runtime.block_on(self.inner.next_timeout(timeout))
    }

    pub fn capacity(&self) -> usize {
        self.inner.capacity()
    }
}

/// Blocking `profile.*` handle.
#[derive(Debug, Clone, Copy)]
pub struct BlockingProfileOps<'a> {
    client: &'a BlockingClient,
}

impl<'a> BlockingProfileOps<'a> {
    pub fn list(&self) -> Result<ProfileListResult, SdkError> {
        self.client.block_on(self.client.inner.profiles().list())
    }

    pub fn show(&self, id: impl AsRef<str>) -> Result<ProfileShowResult, SdkError> {
        self.client.block_on(self.client.inner.profiles().show(id))
    }

    pub fn read(&self, id: impl AsRef<str>) -> Result<ProfileDocument, SdkError> {
        self.client.block_on(self.client.inner.profiles().read(id))
    }

    pub fn validate(&self, id: impl AsRef<str>) -> Result<ProfileValidateResult, SdkError> {
        self.client
            .block_on(self.client.inner.profiles().validate(id))
    }

    pub fn save(
        &self,
        id: impl AsRef<str>,
        expected_revision: u64,
        content: impl Into<String>,
    ) -> Result<ProfileSaveResult, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .profiles()
                .save(id, expected_revision, content),
        )
    }

    pub fn watch(&self) -> Result<BlockingSubscription, SdkError> {
        let inner = self.client.block_on(self.client.inner.profiles().watch())?;
        Ok(BlockingSubscription {
            runtime: Arc::clone(&self.client.runtime),
            inner,
        })
    }
}

/// Blocking session subscription (initial snapshot + bounded event stream).
pub struct BlockingSessionSubscription {
    pub snapshot: Option<SessionSnapshot>,
    pub subscription: BlockingSubscription,
}

impl BlockingSessionSubscription {
    pub fn next(&mut self) -> Option<Result<Event, SdkError>> {
        self.subscription.next()
    }

    pub fn try_next(&mut self) -> Option<Result<Event, SdkError>> {
        self.subscription.try_next()
    }

    pub fn next_timeout(&mut self, timeout: Duration) -> Result<Option<Event>, SdkError> {
        self.subscription.next_timeout(timeout)
    }
}

impl From<(SessionSubscription, Arc<Runtime>)> for BlockingSessionSubscription {
    fn from((mut subscription, runtime): (SessionSubscription, Arc<Runtime>)) -> Self {
        Self {
            snapshot: subscription.snapshot.take(),
            subscription: BlockingSubscription {
                runtime,
                inner: subscription.subscription,
            },
        }
    }
}

/// Blocking wrapper around a [`DataPlaneSession`].
pub struct BlockingDataPlaneSession {
    runtime: Arc<Runtime>,
    inner: DataPlaneSession,
}

impl std::fmt::Debug for BlockingDataPlaneSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockingDataPlaneSession")
            .field("inner", &self.inner)
            .finish()
    }
}

impl BlockingDataPlaneSession {
    pub fn info(&self) -> &DataPlaneInfo {
        self.inner.info()
    }

    pub fn is_attached(&self) -> bool {
        self.inner.is_attached()
    }

    pub fn next_event(&mut self) -> Result<Event, SdkError> {
        self.runtime.block_on(self.inner.next_event())
    }

    pub fn read_delta(&mut self, seq: u64) -> Result<TerminalDelta, SdkError> {
        self.inner.read_delta(seq)
    }

    pub fn next_delta(&mut self) -> Result<TerminalDelta, SdkError> {
        self.runtime.block_on(self.inner.next_delta())
    }

    pub fn detach(&mut self) -> Result<(), SdkError> {
        self.runtime.block_on(self.inner.detach())
    }
}

/// Blocking `session.*` handle.
#[derive(Debug, Clone, Copy)]
pub struct BlockingSessionOps<'a> {
    client: &'a BlockingClient,
}

impl<'a> BlockingSessionOps<'a> {
    pub fn open(
        &self,
        profile_id: impl AsRef<str>,
        options: SessionOpenOptions,
    ) -> Result<SessionOpenResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().open(profile_id, options))
    }

    pub fn list(&self) -> Result<SessionListResult, SdkError> {
        self.client.block_on(self.client.inner.sessions().list())
    }

    pub fn close(
        &self,
        session_id: impl AsRef<str>,
        options: SessionCloseOptions,
    ) -> Result<SessionCloseResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().close(session_id, options))
    }

    pub fn focus(&self, session_id: Option<&str>) -> Result<SessionFocusResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().focus(session_id))
    }

    pub fn reconnect(&self, session_id: impl AsRef<str>) -> Result<SessionReconnectResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().reconnect(session_id))
    }

    pub fn logging(&self, session_id: impl AsRef<str>) -> Result<SessionLoggingResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().logging(session_id))
    }

    pub fn set_logging(
        &self,
        session_id: impl AsRef<str>,
        enabled: bool,
    ) -> Result<SessionLoggingResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().set_logging(session_id, enabled))
    }

    pub fn logging_with(
        &self,
        session_id: impl AsRef<str>,
        enabled: Option<bool>,
        options: SessionLoggingOptions,
    ) -> Result<SessionLoggingResult, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .logging_with(session_id, enabled, options),
        )
    }

    pub fn stats(&self, session_id: impl AsRef<str>) -> Result<SessionStatsResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().stats(session_id))
    }

    pub fn history(&self, session_id: impl AsRef<str>) -> Result<SessionHistory, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().history(session_id))
    }

    pub fn history_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionHistoryOptions,
    ) -> Result<SessionHistory, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .history_with(session_id, options),
        )
    }

    pub fn read(&self, session_id: impl AsRef<str>) -> Result<SessionReadResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().read(session_id))
    }

    pub fn read_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionReadOptions,
    ) -> Result<SessionReadResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().read_with(session_id, options))
    }

    pub fn input(
        &self,
        session_id: impl AsRef<str>,
        data: impl Into<String>,
    ) -> Result<SessionInputResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().input(session_id, data))
    }

    pub fn input_with(
        &self,
        session_id: impl AsRef<str>,
        input: SessionInput,
        options: SessionInputOptions,
    ) -> Result<SessionInputResult, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .input_with(session_id, input, options),
        )
    }

    pub fn resize(
        &self,
        session_id: impl AsRef<str>,
        cols: u16,
        rows: u16,
    ) -> Result<SessionResizeResult, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().resize(session_id, cols, rows))
    }

    pub fn resize_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionResizeOptions,
    ) -> Result<SessionResizeResult, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .resize_with(session_id, options),
        )
    }

    pub fn snapshot(&self, session_id: impl AsRef<str>) -> Result<SessionSnapshot, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().snapshot(session_id))
    }

    pub fn snapshot_with(
        &self,
        session_id: impl AsRef<str>,
        options: SessionSnapshotOptions,
    ) -> Result<SessionSnapshot, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .snapshot_with(session_id, options),
        )
    }

    pub fn snapshot_slice(
        &self,
        session_id: impl AsRef<str>,
        start_row: u16,
        max_rows: u16,
    ) -> Result<SessionSnapshotSlice, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .snapshot_slice(session_id, start_row, max_rows),
        )
    }

    pub fn snapshot_slice_with(
        &self,
        session_id: impl AsRef<str>,
        options: SnapshotSliceOptions,
    ) -> Result<SessionSnapshotSlice, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .snapshot_slice_with(session_id, options),
        )
    }

    pub fn wait(
        &self,
        session_id: impl AsRef<str>,
        text: impl AsRef<str>,
    ) -> Result<WaitMatch, SdkError> {
        self.client
            .block_on(self.client.inner.sessions().wait(session_id, text))
    }

    pub fn wait_with(
        &self,
        session_id: impl AsRef<str>,
        text: impl AsRef<str>,
        options: SessionWaitOptions,
    ) -> Result<WaitMatch, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .sessions()
                .wait_with(session_id, text, options),
        )
    }

    pub fn subscribe(
        &self,
        session_id: impl AsRef<str>,
        last_seq: u64,
    ) -> Result<BlockingSessionSubscription, SdkError> {
        let subscription = self
            .client
            .block_on(self.client.inner.sessions().subscribe(session_id, last_seq))?;
        Ok((subscription, Arc::clone(&self.client.runtime)).into())
    }

    pub fn attach_data_plane(
        &self,
        session_id: impl AsRef<str>,
    ) -> Result<BlockingDataPlaneSession, SdkError> {
        let inner = self
            .client
            .block_on(self.client.inner.sessions().attach_data_plane(session_id))?;
        Ok(BlockingDataPlaneSession {
            runtime: Arc::clone(&self.client.runtime),
            inner,
        })
    }
}

/// Blocking `command.run` handle.
#[derive(Debug, Clone, Copy)]
pub struct BlockingCommandOps<'a> {
    client: &'a BlockingClient,
}

impl<'a> BlockingCommandOps<'a> {
    pub fn run(
        &self,
        profile_id: impl AsRef<str>,
        command_id: impl AsRef<str>,
        args: BTreeMap<String, String>,
    ) -> Result<CommandRunResult, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .commands()
                .run(profile_id, command_id, args),
        )
    }

    pub fn run_with(
        &self,
        profile_id: impl AsRef<str>,
        command_id: impl AsRef<str>,
        options: CommandRunOptions,
    ) -> Result<CommandRunResult, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .commands()
                .run_with(profile_id, command_id, options),
        )
    }
}

/// Blocking plugin management handle (`plugin.list`/`status`/`action`).
#[derive(Debug, Clone, Copy)]
pub struct BlockingPluginOps<'a> {
    client: &'a BlockingClient,
}

impl<'a> BlockingPluginOps<'a> {
    pub fn list(&self) -> Result<PluginListResult, SdkError> {
        self.client.block_on(self.client.inner.plugins().list())
    }

    pub fn status(&self, plugin_id: impl AsRef<str>) -> Result<PluginStatus, SdkError> {
        self.client
            .block_on(self.client.inner.plugins().status(plugin_id))
    }

    pub fn action(
        &self,
        plugin_id: impl AsRef<str>,
        action_id: impl AsRef<str>,
    ) -> Result<PluginActionResult, SdkError> {
        self.client
            .block_on(self.client.inner.plugins().action(plugin_id, action_id))
    }

    pub fn action_with(
        &self,
        plugin_id: impl AsRef<str>,
        action_id: impl AsRef<str>,
        options: PluginActionOptions,
    ) -> Result<PluginActionResult, SdkError> {
        self.client.block_on(
            self.client
                .inner
                .plugins()
                .action_with(plugin_id, action_id, options),
        )
    }
}

/// Blocking event subscription handle.
#[derive(Debug, Clone, Copy)]
pub struct BlockingEvents<'a> {
    client: &'a BlockingClient,
}

impl<'a> BlockingEvents<'a> {
    pub fn subscribe(&self, filter: EventFilter) -> Result<BlockingSubscription, SdkError> {
        let inner = self.client.block_on(self.client.inner.events().subscribe(filter))?;
        Ok(BlockingSubscription {
            runtime: Arc::clone(&self.client.runtime),
            inner,
        })
    }

    pub fn subscribe_with_visible<I, S>(
        &self,
        filter: EventFilter,
        session_ids: I,
    ) -> Result<BlockingSubscription, SdkError>
    where
        I: IntoIterator<Item = S>,
        S: Into<SessionId>,
    {
        let inner = self
            .client
            .block_on(self.client.inner.events().subscribe_with_visible(filter, session_ids))?;
        Ok(BlockingSubscription {
            runtime: Arc::clone(&self.client.runtime),
            inner,
        })
    }

    pub fn subscribe_all(&self) -> Result<BlockingSubscription, SdkError> {
        let inner = self.client.block_on(self.client.inner.events().subscribe_all())?;
        Ok(BlockingSubscription {
            runtime: Arc::clone(&self.client.runtime),
            inner,
        })
    }
}

/// Blocking plugin-side client facade over [`PluginClient`].
pub struct BlockingPluginClient {
    runtime: Arc<Runtime>,
    inner: PluginClient,
}

impl std::fmt::Debug for BlockingPluginClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockingPluginClient")
            .field("inner", &self.inner)
            .finish()
    }
}

impl BlockingPluginClient {
    pub fn connect(options: ClientOptions, identity: PluginIdentity) -> Result<Self, SdkError> {
        let runtime = build_runtime()?;
        let inner = runtime.block_on(PluginClient::connect(options, identity))?;
        Ok(Self {
            runtime: Arc::new(runtime),
            inner,
        })
    }

    fn block_on<F: Future>(runtime: &Runtime, future: F) -> F::Output {
        runtime.block_on(future)
    }

    pub fn plugin_id(&self) -> &str {
        self.inner.plugin_id()
    }

    pub fn manifest_digest(&self) -> &str {
        self.inner.manifest_digest()
    }

    pub fn api_version(&self) -> &str {
        self.inner.api_version()
    }

    pub fn source(&self) -> &'static str {
        "plugin"
    }

    pub fn socket(&self) -> &str {
        self.inner.socket()
    }

    pub fn options(&self) -> &ClientOptions {
        self.inner.options()
    }

    pub fn hello(&self) -> &PluginHelloResult {
        self.inner.hello()
    }

    pub fn granted_operations(&self) -> &[String] {
        self.inner.granted_operations()
    }

    pub fn granted_events(&self) -> &[String] {
        self.inner.granted_events()
    }

    pub fn can_operate(&self, operation: &str) -> bool {
        self.inner.can_operate(operation)
    }

    pub fn can_subscribe(&self, event: &str) -> bool {
        self.inner.can_subscribe(event)
    }

    pub fn session_list(&mut self) -> Result<SessionListResult, SdkError> {
        Self::block_on(&self.runtime, self.inner.session_list())
    }

    pub fn session_snapshot(
        &mut self,
        session_id: impl AsRef<str>,
        options: SessionSnapshotOptions,
    ) -> Result<SessionSnapshot, SdkError> {
        Self::block_on(&self.runtime, self.inner.session_snapshot(session_id, options))
    }

    pub fn session_snapshot_slice(
        &mut self,
        session_id: impl AsRef<str>,
        options: SnapshotSliceOptions,
    ) -> Result<SessionSnapshotSlice, SdkError> {
        Self::block_on(
            &self.runtime,
            self.inner.session_snapshot_slice(session_id, options),
        )
    }

    pub fn session_read(
        &mut self,
        session_id: impl AsRef<str>,
        options: SessionReadOptions,
    ) -> Result<SessionReadResult, SdkError> {
        Self::block_on(&self.runtime, self.inner.session_read(session_id, options))
    }

    pub fn session_logging(
        &mut self,
        session_id: impl AsRef<str>,
    ) -> Result<SessionLoggingResult, SdkError> {
        Self::block_on(&self.runtime, self.inner.session_logging(session_id))
    }

    pub fn set_session_logging(
        &mut self,
        session_id: impl AsRef<str>,
        enabled: bool,
    ) -> Result<SessionLoggingResult, SdkError> {
        Self::block_on(&self.runtime, self.inner.set_session_logging(session_id, enabled))
    }

    pub fn session_logging_with(
        &mut self,
        session_id: impl AsRef<str>,
        enabled: Option<bool>,
    ) -> Result<SessionLoggingResult, SdkError> {
        Self::block_on(
            &self.runtime,
            self.inner.session_logging_with(session_id, enabled),
        )
    }

    pub fn session_input(
        &mut self,
        session_id: impl AsRef<str>,
        input: SessionInput,
        options: SessionInputOptions,
    ) -> Result<SessionInputResult, SdkError> {
        Self::block_on(
            &self.runtime,
            self.inner.session_input(session_id, input, options),
        )
    }

    pub fn hooks_subscribe(&mut self, filter: HookFilter) -> Result<HooksSubscribed, SdkError> {
        Self::block_on(&self.runtime, self.inner.hooks_subscribe(filter))
    }

    pub fn hooks_unsubscribe(&mut self) -> Result<(), SdkError> {
        Self::block_on(&self.runtime, self.inner.hooks_unsubscribe())
    }

    pub fn next_event(&mut self) -> Result<Event, SdkError> {
        Self::block_on(&self.runtime, self.inner.next_event())
    }

    pub fn next_hook_event(&mut self) -> Result<HookEvent, SdkError> {
        Self::block_on(&self.runtime, self.inner.next_hook_event())
    }
}

/// Convenience alias for `Target` in blocking code paths.
pub type BlockingTarget = Target;
