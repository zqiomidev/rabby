//! MCP Server for dotterm.
//!
//! Exposes terminal operations (Profiles, sessions, quick commands) to external
//! Agents over the Model Context Protocol. The server is a thin adapter over
//! `crates/core-client` (shared with the CLI): every tool call is forwarded to
//! the local Core daemon through the shared IPC contract. It never reads
//! Profile files directly, never spawns Core, and never exposes secret values.

pub mod auth;
pub mod config;
pub mod runner;
pub mod server;
pub mod util;

pub use runner::{
    build_http_router, prepare_context, resolve_http_settings, run, run_http, run_stdio,
    run_stdio_blocking, ServerOptions, TransportKind, MAX_HTTP_REQUEST_BYTES,
};
pub use server::{McpServer, ServerContext, TransportMode};
