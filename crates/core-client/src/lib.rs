//! Shared operation layer between the CLI and the MCP Server (docs/02 §2.5).
//!
//! - Canonical operation catalog, parameter validation, `target` parsing,
//!   snapshot text rendering, input encoding, wait polling and result DTOs.
//! - Fixed audit `source` per adapter (CLI = `cli`, MCP = `mcp`).
//! - Blocking client (CLI) and Tokio client (MCP Server) over `crates/ipc`.
//! - `ensure_core_running` auto-start helper for ordinary CLI / GUI commands
//!   (MCP Server must never call it).
//! - Permission policy evaluation shared with `mcp-server`.

mod async_connection;
mod async_shared;
pub mod client_async;
pub mod client_blocking;
pub mod dto;
pub mod error;
pub mod events;
pub mod input;
pub mod launch;
pub mod params;
pub mod permissions;
pub mod snapshot;
pub mod stream;
pub mod target;
pub mod wait;

pub use client_async::{AsyncClient, AsyncConnection, DEFAULT_CALL_TIMEOUT, DEFAULT_CONNECT_TIMEOUT};
pub use client_blocking::BlockingClient;
pub use dto::{
    source_name, CommandRunResult, HelloInfo, HooksSubscribedResult, PluginHelloResult,
    PluginListResult, ProfileImportResult, ProfileListResult, ProfileSaveResult, ProfileShowResult,
    ProfileValidateResult, SessionCloseResult, SessionFocusResult, SessionInputResult,
    SessionListResult, SessionLoggingResult, SessionOpenResult, SessionReconnectResult,
    SessionResizeResult, SessionSnapshotResult, SessionStatsResult, SftpListResult,
    SftpStagedResult, SftpTransferResult, SftpTransfersResult, SystemStatus, WaitMatch,
};
pub use error::{
    response_name, unexpected_response, ClientError, CORE_UNAVAILABLE, INVALID_ARGUMENT,
    IPC_TIMEOUT, MCP_TOOL_NOT_ALLOWED,
};
pub use events::AsyncEventConnection;
pub use input::{encode_base64, encode_session_input};
pub use launch::{
    ensure_core_endpoint, ensure_core_endpoint_with, ensure_core_running, ensure_core_running_with,
    locate_core_binary, probe_core, probe_core_with_timeout, resolve_endpoint,
    CoreStartOutcome, EndpointSource, EnsureOptions, ResolvedEndpoint, CORE_ENV_VAR,
    DEFAULT_START_POLL_MS, DEFAULT_START_TIMEOUT_MS, PROBE_READ_TIMEOUT,
};
pub use params::{
    require_non_empty, CommandRunParams, HooksSubscribeParams, PluginActionParams, PluginHelloParams,
    PluginStatusParams, PreparedSessionInput, ProfileCreateParams, ProfileIdParams,
    ProfileImportParams, ProfileSaveParams, ResolvedSessionRead, SessionCloseParams, SessionFocusParams,
    SessionHistoryParams, SessionInputParams, SessionLoggingParams, SessionOpenParams,
    SessionReadParams, SessionReconnectParams, SessionRenameParams, SessionResizeParams, SessionSnapshotParams,
    SessionStatsParams, SessionWaitParams, LogReadParams, LogSearchParams,
    ScpDownloadParams, ScpUploadParams, SftpCancelParams,
    SftpDeleteParams, SftpDownloadParams, SftpPathParams, SftpRenameParams, SftpSessionParams,
    SftpUploadParams, SnapshotFormat, WaitOptions,
};
pub use permissions::{PermissionDenied, PermissionPolicy};
pub use rabby_profile::{
    find_operation, is_hard_forbidden, is_secret_like, OperationInfo, OperationKind, OPERATIONS,
};
pub use snapshot::{
    history_lines, line_text, snapshot_lines, snapshot_payload, snapshot_text, CursorPosition, Screen,
    SessionSnapshotPayload,
};
pub use wait::{find_line_match, TextMatch};
pub use stream::{recv_event, spawn_message_reader, stream_events, StreamOutcome};
pub use target::{parse_target, resolve_command_target, target_to_string};

/// Resolve the local IPC socket/pipe name (explicit > `RABBY_SOCKET` > default).
///
/// This is the non-probing name resolver (used by SDK/config helpers). Clients
/// that connect to Core should use [`resolve_endpoint`] so the per-user daemon
/// discovery file is honored.
pub fn resolve_socket_name(explicit: Option<&str>) -> String {
    rabby_ipc::resolve_socket_name(explicit)
}
