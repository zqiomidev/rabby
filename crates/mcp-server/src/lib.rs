//! MCP Server for rabby.
//!
//! Exposes terminal operations (Profiles, sessions, quick commands) to external
//! Agents over the Model Context Protocol. The server is a thin adapter over
//! `crates/core-client` (shared with the CLI): every tool call is forwarded to
//! the local Core daemon through the shared IPC contract. It never reads
//! Profile files directly, never spawns Core, and never exposes secret values.
//!
//! The same library also backs Core's embedded Streamable HTTP listener
//! (`auto_start`); Core self-connects over its own IPC socket so every tool
//! call still carries the fixed `source=mcp` audit source.

#[cfg(feature = "http")]
pub mod auth;
pub mod config;
#[cfg(feature = "http")]
pub mod connections;
mod context;
pub mod runner;
#[cfg(feature = "http")]
pub mod security;
mod ops;
mod params;
pub mod server;
pub mod util;

#[cfg(feature = "http")]
pub use connections::{ConnectionInfo, ConnectionTracker};
pub use runner::{
    prepare_context, run_stdio, run_stdio_blocking, ServerOptions, TransportKind,
};
#[cfg(feature = "http")]
pub use runner::{
    build_http_router, build_http_router_with_config, build_http_router_with_tracker, run,
    run_http, resolve_http_settings, start_http_listener, HttpListenerHandle,
    MAX_HTTP_REQUEST_BYTES,
};
#[cfg(feature = "http")]
pub use security::{resolve_runtime_config, AccessPolicy, HttpRuntimeConfig};
pub use server::{McpServer, ServerContext, TransportMode};
