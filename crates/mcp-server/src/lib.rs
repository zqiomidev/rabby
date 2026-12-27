//! MCP Server for dotterm.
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

pub mod auth;
pub mod config;
pub mod connections;
pub mod runner;
pub mod security;
pub mod server;
pub mod util;

pub use connections::{ConnectionInfo, ConnectionTracker};
pub use runner::{
    build_http_router, build_http_router_with_config, build_http_router_with_tracker, prepare_context, resolve_http_settings, run,
    run_http, run_stdio, run_stdio_blocking, start_http_listener, HttpListenerHandle,
    ServerOptions, TransportKind, MAX_HTTP_REQUEST_BYTES,
};
pub use security::{resolve_runtime_config, AccessPolicy, HttpRuntimeConfig};
pub use server::{McpServer, ServerContext, TransportMode};
