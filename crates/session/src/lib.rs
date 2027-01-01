//! Session Supervisor, state machine (docs/02 §4.1) and per-session Terminal Actor
//! (docs/02 §4.2-4.3). Depends on `profile` and `protocol`, never on concrete
//! PTY/SSH implementations.

pub mod actor;
pub mod highlight;
pub mod io;
pub mod middleware;
pub mod persistence;
pub mod reconnect;
pub mod state;
pub mod supervisor;
pub mod triggers;

#[cfg(test)]
mod actor_logging_tests;

pub use actor::{
    spawn_actor, spawn_actor_with_hooks, spawn_actor_with_hooks_and_log,
    spawn_actor_with_hooks_and_log_and_middleware,
    spawn_actor_with_hooks_and_log_and_middleware_and_history,
    spawn_actor_with_middleware, spawn_actor_with_options, spawn_actor_with_reconnect,
    ActorCommand, ActorHandle, DELTA_COALESCE_MS, DEFAULT_DELTA_RING_CAPACITY,
};
pub use highlight::{
    TerminalHighlighter, HIGHLIGHT_BUDGET_MS, HIGHLIGHT_BYPASS_MS, HIGHLIGHT_CARRY_MAX_BYTES,
    HIGHLIGHT_ESCAPE_FLUSH_MS, HIGHLIGHT_TEXT_FLUSH_MS,
};
pub use io::{FailedTransport, TerminalIo, TransportStatus};
pub use middleware::{
    decode_hex_tokens, hex_dump, map_backspace, replace_newlines, unescape_tabby,
    SessionMiddleware, SessionMiddlewareConfig,
};
pub use persistence::{
    PersistedRuntimeState, PersistedScrollback, PersistedSession, PersistedWorkspace,
    PersistenceError, RuntimeStateStore, RUNTIME_STATE_FILE_NAME, RUNTIME_STATE_SCHEMA_VERSION,
};
pub use reconnect::{
    IoConnectFuture, ReconnectFactory, ReconnectPolicy, ReconnectSetup, StateCallback,
};
pub use state::{SessionState, StateMachine, StateTransitionError};
pub use rabby_trigger::{TriggerCaptures, TriggerHit, TriggerRuleSpec, TriggerScanner};
pub use triggers::{LineAssembler, strip_ansi};
pub use supervisor::{
    resolve_session_display_name, sanitize_session_display, InputAudit, SessionCreateOptions,
    SessionError, SessionLogOpener, SessionRecord, SessionSupervisor, SupervisorEvent,
};
