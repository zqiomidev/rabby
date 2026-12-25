//! # dotterm-sdk
//!
//! Stable Rust SDK for external programs, scripts and (in a later phase)
//! plugins to control Dotterm Core (docs/15-plugin-sdk.md).
//!
//! The SDK is a thin facade over `dotterm-core-client`: parameter validation,
//! routing targets, snapshot rendering, wait polling and error codes are shared
//! with the CLI and MCP Server, so behavior cannot drift. Every call uses the
//! fixed audit source `sdk`; secrets/keychain values are never exposed.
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
//! Implemented: Phase 0 (protocol compatibility hardening) and Phase 1
//! (external SDK). Plugin Manifest/Host (Phase 2) and Hook subscriptions
//! (Phase 3) are not included yet.

pub mod client;
pub mod error;
pub mod events;
pub mod ops;
pub mod types;

pub use client::{Client, ClientOptions, Handshake, RetryPolicy};
pub use error::{ErrorCode, SdkError};
pub use events::{
    Event, EventFilter, Events, Subscription, SDK_API_VERSION, SDK_VERSION,
};
pub use ops::{
    CommandOps, CommandRunOptions, ProfileOps, SessionCloseOptions, SessionInput,
    SessionInputOptions, SessionOpenOptions, SessionOps, SessionResizeOptions, SessionSubscription,
    SessionSnapshotOptions, SessionWaitOptions, SystemOps,
};
pub use types::{
    CellStyle, CommandRunResult, ConnectionType, CoreMetrics, CursorPosition, Diagnostic, GlyphRun,
    LineDelta, ProfileDocument, ProfileId, ProfileListResult, ProfileSaveResult, ProfileShowResult,
    ProfileSummary, ProfileValidateResult, SessionCloseResult, SessionFocusResult, SessionId,
    SessionInfo, SessionInputResult, SessionListResult, SessionOpenResult, SessionReconnectResult,
    SessionResizeResult, SessionSnapshot, SessionState, SnapshotFormat, StyleColor, StyleTableUpdate,
    SystemStatus, Target, TerminalDelta, WaitMatch,
};
