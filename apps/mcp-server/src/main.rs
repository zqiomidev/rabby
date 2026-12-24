//! `mcp-server` binary: runs the dotterm MCP Server over stdio
//! (default) or Streamable HTTP, bridged to the local Core IPC endpoint.
//!
//! The server never starts Core. Streamable HTTP always requires a bearer
//! token configured in `global.mcp_server.http.auth.token_secret`.

use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use dotterm_ipc::resolve_socket_name;
use dotterm_mcp_server::{run, ServerOptions, TransportKind};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "dotterm-mcp-server",
    version,
    about = "dotterm MCP Server: drive Core terminal sessions from any MCP client",
    long_about = "Runs the dotterm MCP Server that exposes Core terminal operations \
                  (Profiles, sessions, quick commands) as MCP tools.\n\n\
                  Transports:\n  \
                    stdio (default): MCP client launches this binary as a child process; \
                  stdin/stdout speak MCP, logs go to stderr. Local trust boundary, no token.\n  \
                    http: Streamable HTTP MCP endpoint served at http://<bind>/mcp. \
                  Requires global.mcp_server.http.auth.token_secret (secret://...) and \
                  Authorization: Bearer <token>; defaults to loopback 127.0.0.1:8787.\n\n\
                  Core connection: --socket, else DOTTERM_SOCKET, else the \
                  per-user default IPC socket / named pipe. All operations go through Core RPC. \
                  The MCP Server never starts Core: if Core is not running, tool calls return \
                  a structured core_unavailable error."
)]
struct Args {
    /// Override Core IPC socket / named pipe name
    #[arg(long, global = true)]
    socket: Option<String>,

    /// Transport to serve MCP on
    #[arg(long, value_enum, default_value_t = TransportArg::Stdio)]
    transport: TransportArg,

    /// Bind address for Streamable HTTP (defaults to global.mcp_server.http.bind or 127.0.0.1:8787)
    #[arg(long, value_name = "IP:PORT")]
    bind: Option<String>,

    /// Open this Profile on startup and use its session as the default session
    #[arg(long, value_name = "PROFILE_ID")]
    profile: Option<String>,

    /// Close sessions opened by this server when it exits (default: leave running)
    #[arg(long)]
    close_on_exit: bool,

    /// Background / non-focusing mode: do not change Core's focused session or
    /// activate a GUI tab for --profile or tool calls unless a tool passes
    /// background: false. Explicit session_focus calls still focus.
    #[arg(long)]
    background: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum TransportArg {
    /// MCP over stdin/stdout (default; for MCP client child-process launch)
    Stdio,
    /// MCP Streamable HTTP endpoint at /mcp (bearer token required)
    Http,
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
}

#[tokio::main]
async fn main() -> ExitCode {
    init_logging();
    let args = Args::parse();
    let socket = resolve_socket_name(args.socket.as_deref());
    let options = ServerOptions {
        socket,
        transport: match args.transport {
            TransportArg::Stdio => TransportKind::Stdio,
            TransportArg::Http => TransportKind::Http,
        },
        bind: args.bind,
        profile: args.profile,
        close_on_exit: args.close_on_exit,
        background: args.background,
    };
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // stdout is reserved for MCP protocol frames; structured errors go
            // to stderr (never contains secret values).
            eprintln!(
                "{}",
                serde_json::to_string(&error.to_value())
                    .unwrap_or_else(|_| format!("{{\"code\":\"{}\",\"message\":\"{}\"}}", error.code, error.message))
            );
            ExitCode::from(1)
        }
    }
}
