//! # dotterm-sdk
//!
//! Stable Rust SDK for external programs, scripts and plugin processes to
//! control Dotterm Core (docs/15-plugin-sdk.md).
//!
//! The SDK is a thin facade over `dotterm-core-client`: parameter validation,
//! routing targets, snapshot rendering, wait polling and error codes are shared
//! with the CLI and MCP Server, so behavior cannot drift.
//!
//! Implemented: Phase 0 (protocol compatibility hardening), Phase 1 (external
//! SDK) and Phase 2/3 v1 SDK surfaces (plugin management, plugin-side
//! `plugin.hello` binding, `session.read`, observe-only Hooks, optional data
//! plane, blocking facade). Every call uses the fixed audit source `sdk`
//! (`plugin` for [`PluginClient`]); secrets/keychain values are never exposed.
//!
//! ```no_run
//! use dotterm_sdk::{Client, ClientOptions, SessionOpenOptions};
//!
//! # async fn demo() -> Result<(), dotterm_sdk::SdkError> {
//! let client = Client::connect(ClientOptions::default()).await?;
//! println!("core {} protocol {}", client.handshake().core_version, client.handshake().protocol_version);
//!
//! // Non-focusing open: does not change Core focus or GUI tabs.
//! let session = client
//!     .sessions()
//!     .open("dev-server", SessionOpenOptions::default().background(true))
//!     .await?;
//! client.sessions().input(&session.session_id, "echo READY").await?;
//! let snapshot = client.sessions().snapshot(&session.session_id).await?;
//! println!("{}", snapshot.text);
//!
//! let mut sub = client.events().subscribe_all().await?;
//! while let Some(event) = sub.next().await {
//!     match event? {
//!         dotterm_sdk::Event::SessionStateChanged { state, .. }
//!             if state == dotterm_sdk::SessionState::Closed => break,
//!         dotterm_sdk::Event::Unknown { name, .. } => eprintln!("ignored unknown event {name}"),
//!         _ => {}
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ## Connection policy
//!
//! `Client::connect` does **not** launch Core by default (no hidden side
//! effects; unreachable Core yields `core_unavailable`, same as the MCP
//! Server). Pass [`ClientOptions::auto_start_core`] = `true` explicitly to
//! opt into CLI-like auto-start.
//!
//! ## Scope
//!
//! See docs/15-plugin-sdk.md §4 for the full Core operation/event coverage
//! matrix, error codes and plugin/hook boundaries. Secret/keychain resolution
//! and MCP token access are intentionally absent and cannot be enabled.

pub mod blocking;
pub mod client;
pub mod data_plane;
pub mod error;
pub mod events;
pub mod hooks;
pub mod ops;
pub mod plugin;
pub mod plugin_runtime;
pub mod types;

/// Public multi-target plugin API (target enums, builtin Core/GUI/CLI plugin
/// traits, contribution contracts, action routing and data-directory helpers),
/// re-exported from `dotterm-plugin` for plugin authors and GUI/CLI targets.
pub use dotterm_plugin as plugin_api;

pub use blocking::{
    BlockingClient, BlockingCommandOps, BlockingDataPlaneSession, BlockingEvents,
    BlockingPluginClient, BlockingPluginOps, BlockingProfileOps, BlockingSessionOps,
    BlockingSessionSubscription, BlockingSubscription, BlockingSystemOps,
};
pub use client::{Cancellation, Client, ClientOptions, Handshake, RetryPolicy};
pub use data_plane::DataPlaneSession;
pub use error::{ErrorCode, SdkError};
pub use events::{Event, EventFilter, Events, Subscription, SDK_API_VERSION, SDK_VERSION};
pub use hooks::{
    HookDropped, HookEvent, HookFilter, HooksSubscribed, TerminalOutputBatch, HOOK_DROPPED_EVENT,
    HOOK_EVENT_VERSION, TERMINAL_OUTPUT_EVENT,
};
pub use ops::{
    CommandOps, CommandRunOptions, ProfileOps, SessionCloseOptions, SessionHistoryOptions,
    SessionInput, SessionInputOptions, SessionLoggingOptions, SessionOpenOptions, SessionOps,
    SessionReadOptions, SessionResizeOptions, SessionSnapshotOptions, SessionSubscription,
    SessionWaitOptions, SnapshotSliceOptions, SystemOps,
};
pub use plugin::{
    PluginActionItem, PluginActionOptions, PluginActionResult, PluginAuditEntry, PluginCliCommandItem,
    PluginClient, PluginCommandBarContribution, PluginContributions, PluginDiagnostic,
    PluginHelloResult, PluginIdentity, PluginKind, PluginListResult, PluginOps,
    PluginQuickCommandItem, PluginRuntimeState, PluginStatus, PluginStatusBarItem, PluginTarget,
    PluginToolbarItem,
};
pub use plugin_runtime::{
    run_stdio, serve, ActionReply, RuntimeAction, RuntimeHello,
};
pub use types::{
    CellStyle, CommandRunResult, ConnectionType, CoreMetrics, CursorPosition, DataPlaneInfo,
    Diagnostic, GlyphRun, HelloInfo, LineDelta, ProfileDocument, ProfileId, ProfileListResult,
    ProfileSaveResult, ProfileShowResult, ProfileSummary, ProfileValidateResult,
    SessionCloseResult, SessionFocusResult, SessionHistory, SessionId, SessionInfo,
    SessionInputResult, SessionListResult, SessionLoggingResult, SessionOpenResult,
    SessionReadResult, SessionReconnectResult, SessionResizeResult, SessionSnapshot,
    SessionSnapshotSlice, SessionState, SessionStats, SessionStatsResult, SnapshotFormat,
    StyleColor, StyleTableUpdate, SystemStatus, Target, TerminalDelta, WaitMatch,
};
