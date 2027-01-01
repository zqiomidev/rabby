//! CLI client for rabby Core.
//!
//! All Core-backed commands talk to Core over the shared operation layer
//! (`crates/core-client`). By default commands print concise human-friendly
//! text; the global `--json` flag prints the structured JSON contract used by
//! scripts and Agents (`{result, data}` / `{code, message}` errors). Ordinary
//! commands (including `attach` and `profile import`) automatically start a
//! detached Core daemon when none is running (per-user single-instance lock +
//! endpoint discovery + socket readiness wait) and connect directly otherwise.
//! `mcp` requires explicit `--json` and stays a thin launcher for
//! `rabby-daemon --mcp-stdio`; `secret` uses the local keychain; neither starts
//! Core. `plugin validate/enable/disable`, `logs` and `gui` are local commands
//! that neither connect to nor start Core.

mod human;

use std::{
    collections::BTreeMap,
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use clap::{Args, Parser, Subcommand, ValueEnum};
use rabby_core_client::{
    ensure_core_endpoint, parse_target, recv_event, resolve_endpoint, spawn_message_reader,
    stream_events, BlockingClient, ClientError, CommandRunParams, ProfileCreateParams,
    ProfileIdParams, ProfileImportParams, ProfileSaveParams, SessionCloseParams,
    SessionFocusParams, SessionHistoryParams, SessionInputParams, SessionLoggingParams,
    SessionOpenParams, SessionReadParams, SessionReconnectParams, SessionResizeParams,
    SessionSnapshotParams, SessionStatsParams, SessionWaitParams, SnapshotFormat, StreamOutcome,
    LogReadParams, LogSearchParams,
};
use rabby_protocol::{ClientSource, Event, McpServerStatus, SessionState};
use serde_json::{json, Map, Value};

#[derive(Debug, Parser)]
#[command(
    name = rabby_brand::CLI_BIN,
    about = "CLI client for rabby Core",
    long_about = "Talks to the local rabby daemon through the shared operation layer.\n\
                  Commands print concise human-friendly text by default; pass `--json` (before \
                  or after the subcommand) for the structured `{result, data}` JSON contract and \
                  structured `{code, message}` errors. Without `--json`, errors are printed to \
                  stderr and the process exits non-zero. Ordinary commands (including `attach`) \
                  auto-start Core when it is not running (detached background process, one daemon \
                  per user); `mcp` requires explicit `--json` and never starts Core; `secret` stays \
                  client-only. `plugin validate/enable/disable`, `logs` and `gui` are local \
                  commands (no Core connection). `attach` forwards line input by default; \
                  `--no-input` gives a read-only view. `profile watch` and `session stream` emit \
                  JSON lines (machine streams) in both output modes."
)]
struct Cli {
    /// Print structured JSON output instead of human-friendly text
    #[arg(long, global = true)]
    json: bool,

    /// Override Core IPC socket / named pipe name (overrides discovery/default)
    #[arg(long, global = true)]
    socket: Option<String>,

    /// Background / non-focusing mode: never change Core's focused session or
    /// activate a GUI tab (explicit `session focus` still focuses). Read-only
    /// commands are always non-focusing.
    #[arg(long, global = true)]
    background: bool,

    #[command(subcommand)]
    command: Commands,
}

/// Output mode derived from the global `--json` flag.
#[derive(Debug, Clone, Copy, Default)]
struct Output {
    json: bool,
}

impl Output {
    fn emit(
        &self,
        value: &Value,
        render_human: impl FnOnce(&Value) -> String,
    ) -> Result<(), ClientError> {
        if self.json {
            print_json(value)
        } else {
            println!("{}", render_human(value));
            Ok(())
        }
    }

    /// Emit raw content (snapshot/read/history text) in human mode while
    /// keeping the structured JSON value untouched in `--json` mode.
    fn emit_content(&self, value: &Value, content: &str) -> Result<(), ClientError> {
        if self.json {
            print_json(value)
        } else {
            print!("{content}");
            if !content.ends_with('\n') {
                println!();
            }
            Ok(())
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Daemon status, metrics and embedded MCP HTTP control
    Daemon {
        #[command(subcommand)]
        command: DaemonCommands,
    },
    /// Manage Profile documents (list / validate / show / create / delete / save / watch / import)
    Profile {
        #[command(subcommand)]
        command: ProfileCommands,
    },
    /// Manage running terminal Sessions (open / open-dir / list / close / input / stats / history / read / resize / snapshot / wait / stream)
    Session {
        #[command(subcommand)]
        command: SessionCommands,
    },
    /// Expand a Profile quick command and send it to a session (Agent automation)
    Command {
        #[command(subcommand)]
        command: CommandCommands,
    },
    /// Run the MCP Server over stdio (requires --json; never starts Core; use --profile to open a default session)
    Mcp(McpArgs),
    /// Attach to a session or Profile without a GUI (line input + incremental screen output)
    Attach(AttachArgs),
    /// Manage OS keychain secrets referenced as secret://<namespace>/<id>/<field>
    Secret {
        #[command(subcommand)]
        command: SecretCommands,
    },
    /// Manage plugins (list / validate / enable / disable)
    Plugin {
        #[command(subcommand)]
        command: PluginCommands,
    },
    /// List session log files (read-only native built-in command)
    Logs(LogsArgs),
    /// Launch the Rabby GUI (rabby-gui) without changing the current directory
    Gui,
    /// Manage remote files over SFTP (SSH sessions only; docs/15)
    Sftp {
        #[command(subcommand)]
        command: SftpCommands,
    },
    /// Copy files over SCP v1 (SSH sessions only; no GUI; docs/15)
    Scp {
        #[command(subcommand)]
        command: ScpCommands,
    },
}

#[derive(Debug, Subcommand)]
enum SftpCommands {
    /// Open SFTP for a session and list its home directory
    Open { session_id: String },
    /// Close SFTP for a session and cancel its transfers
    Close { session_id: String },
    /// List a remote directory
    List { session_id: String, path: String },
    /// Create a remote directory
    Mkdir { session_id: String, path: String },
    /// Rename a remote file or directory
    Rename {
        session_id: String,
        from: String,
        to: String,
        #[arg(long)]
        overwrite: bool,
    },
    /// Delete a remote file or directory (--recursive for non-empty dirs)
    Delete {
        session_id: String,
        path: String,
        #[arg(long)]
        recursive: bool,
    },
    /// Upload local files/directories into a remote directory
    Upload {
        session_id: String,
        remote_dir: String,
        #[arg(long = "local-path", required = true)]
        local_paths: Vec<String>,
        #[arg(long)]
        overwrite: bool,
    },
    /// Download remote files/directories into a local directory
    Download {
        session_id: String,
        local_dir: String,
        #[arg(long = "remote-path", required = true)]
        remote_paths: Vec<String>,
        #[arg(long)]
        overwrite: bool,
    },
    /// Query active transfers for a session
    Transfers { session_id: String },
    /// Cancel a running transfer
    Cancel { session_id: String, transfer_id: String },
}

#[derive(Debug, Subcommand)]
enum ScpCommands {
    /// Copy local files/directories to a remote target (`scp -t`)
    Upload {
        session_id: String,
        remote_target: String,
        #[arg(long = "local-path", required = true)]
        local_paths: Vec<String>,
        #[arg(long, short)]
        recursive: bool,
        #[arg(long, short = 'p')]
        preserve_times: bool,
    },
    /// Copy remote files/directories into a local directory (`scp -f`)
    Download {
        session_id: String,
        local_target: String,
        #[arg(long = "remote-path", required = true)]
        remote_paths: Vec<String>,
        #[arg(long, short)]
        recursive: bool,
    },
}

#[derive(Debug, Args)]
struct LogsArgs {
    /// Search or read recorded session logs (omit to list log file metadata)
    #[command(subcommand)]
    command: Option<LogsCommand>,
    /// Session log directory (defaults to the standard sessions log directory; list only)
    #[arg(long, value_name = "DIR")]
    dir: Option<PathBuf>,
    /// Maximum number of log files to list (clamped to 500)
    #[arg(long, default_value_t = 100)]
    limit: usize,
}

#[derive(Debug, Subcommand)]
enum LogsCommand {
    /// Search recorded session logs for a plain substring (newest files first)
    Search(LogsSearchArgs),
    /// Read the tail of one recorded session log file
    Read(LogsReadArgs),
}

#[derive(Debug, Args)]
struct LogsSearchArgs {
    /// Plain substring to search for (1-512 bytes)
    query: String,
    /// Match case-sensitively
    #[arg(long)]
    case_sensitive: bool,
    /// Restrict the search to one log file (relative path from `rabby logs`)
    #[arg(long)]
    file: Option<String>,
    /// Maximum matches to return (1-500)
    #[arg(long)]
    max_matches: Option<u32>,
    /// Context lines before/after each match (0-20)
    #[arg(long, default_value_t = 0)]
    context_lines: u32,
    /// Pagination offset into the match list
    #[arg(long, default_value_t = 0)]
    offset: u32,
    /// Keep ANSI/control sequences in returned text
    #[arg(long)]
    keep_ansi: bool,
}

#[derive(Debug, Args)]
struct LogsReadArgs {
    /// Log file path relative to the session log directory (e.g. local-cmd-s-1.log)
    file: String,
    /// Maximum newest lines to return (1-2000)
    #[arg(long)]
    max_lines: Option<u32>,
    /// Keep ANSI/control sequences in returned text
    #[arg(long)]
    keep_ansi: bool,
}

#[derive(Debug, Subcommand)]
enum PluginCommands {
    /// List discovered plugins with validation, grants, runtime state and contributions
    List,
    /// Validate a plugin directory (or plugin.yaml) locally without Core
    Validate(PluginValidateArgs),
    /// Enable a plugin and optionally grant operations/events in user global.yaml
    Enable(PluginEnableArgs),
    /// Disable a plugin in user global.yaml (grants are preserved)
    Disable {
        /// Plugin id
        id: String,
    },
    /// Query one discovered plugin's status via Core
    Status {
        /// Plugin id
        id: String,
    },
    /// Invoke a declared action on an external or WASM plugin via Core
    Action(PluginActionArgs),
}

#[derive(Debug, Args)]
struct PluginActionArgs {
    /// Plugin id
    plugin_id: String,
    /// Declared action id
    action_id: String,
    /// Optional target session id
    #[arg(long)]
    session: Option<String>,
    /// Action argument in KEY=VALUE form (repeatable)
    #[arg(long = "arg", value_name = "KEY=VALUE")]
    args: Vec<String>,
}

#[derive(Debug, Args)]
struct PluginValidateArgs {
    /// Plugin directory or plugin.yaml path
    path: PathBuf,
}

#[derive(Debug, Args)]
struct PluginEnableArgs {
    /// Plugin id
    id: String,
    /// Grant an operation (repeatable): session.list, session.snapshot, session.read, session.input, hooks.subscribe
    #[arg(long = "operation", value_name = "OP")]
    operations: Vec<String>,
    /// Grant a hook event (repeatable): session.opened, terminal.output, ...
    #[arg(long = "event", value_name = "EVENT")]
    events: Vec<String>,
}

#[derive(Debug, Subcommand)]
enum DaemonCommands {
    /// Handshake and query real Core version / uptime / session count
    Status,
    /// Print aggregate Core transport/performance counters (bytes, frames, drops, resyncs, RSS)
    Metrics,
    /// Gracefully shut down the Core daemon (closes sessions, flushes logs/state)
    Shutdown,
    /// Query or control Core's embedded Streamable HTTP MCP listener
    Mcp {
        #[command(subcommand)]
        command: DaemonMcpCommands,
    },
}

#[derive(Debug, Subcommand)]
enum DaemonMcpCommands {
    /// Show embedded MCP HTTP status (never contains tokens)
    Status,
    /// Start the embedded MCP HTTP listener
    Start,
    /// Stop the embedded MCP HTTP listener
    Stop,
    /// Restart the embedded MCP HTTP listener
    Restart,
}

#[derive(Debug, Subcommand)]
enum ProfileCommands {
    /// List all discovered Profiles
    List,
    /// Return L1/L2/L3 diagnostics for a Profile
    Validate { id: String },
    /// Show raw content, path, format and revision of a Profile
    Show { id: String },
    /// Create a new user Profile from a YAML file or stdin
    Create(CreateArgs),
    /// Delete a user Profile by id (built-in/auto Profiles are read-only)
    Delete { id: String },
    /// Atomically save a Profile with optimistic locking
    Save(SaveArgs),
    /// Subscribe to Profile change events (prints JSON lines, one per event)
    Watch(WatchArgs),
    /// Import a YAML Profile file as a user Profile (validated + atomic write, no Core needed)
    Import(ImportArgs),
}

#[derive(Debug, Args)]
struct SaveArgs {
    /// Profile id
    id: String,
    /// Expected current revision (optimistic lock; obtain via `profile show`)
    #[arg(long)]
    revision: u64,
    /// Read new content from this file (otherwise read from stdin)
    #[arg(long)]
    file: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct CreateArgs {
    /// New Profile id (ASCII letters, digits, '-' or '_')
    id: String,
    /// Read YAML content from this file (otherwise read from stdin)
    #[arg(long)]
    file: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct WatchArgs {
    /// Exit after printing this many events (0 = unlimited)
    #[arg(long, default_value_t = 1)]
    max_events: usize,
    /// Give up after this many milliseconds (0 = wait forever)
    #[arg(long, default_value_t = 5000)]
    timeout_ms: u64,
}

#[derive(Debug, Args)]
struct ImportArgs {
    /// Profile file to import (.yaml / .yml; TOML is not supported)
    file: PathBuf,
    /// Override the Profile id (defaults to the id declared in the file)
    #[arg(long)]
    id: Option<String>,
    /// Overwrite an existing imported Profile with the same id
    #[arg(long)]
    force: bool,
}

#[derive(Debug, Subcommand)]
enum SessionCommands {
    /// Open a session from a terminal Profile
    Open { profile_id: String },
    /// Open a local terminal in an existing directory (Shell integration)
    OpenDir { directory: String },
    /// List active sessions
    List,
    /// Close a session
    Close { session_id: String },
    /// Set or query the focused session (used by `target: active`)
    Focus { session_id: Option<String> },
    /// Reconnect a session's transport in place (same session id and history)
    Reconnect { session_id: String },
    /// Query or toggle live session-log recording
    Logging(LoggingArgs),
    /// Query per-session input/output/control counters (no contents or secrets)
    Stats { session_id: String },
    /// Return scrollback history above the visible viewport
    History(HistoryArgs),
    /// Bounded read-only terminal tail read
    Read(ReadArgs),
    /// Send raw input bytes into a session (unified Agent/GUI entry point)
    Input(InputArgs),
    /// Resize a session's terminal grid
    Resize(ResizeArgs),
    /// Fetch the full visible grid snapshot of a session
    Snapshot(SnapshotArgs),
    /// Poll snapshots until the given text appears (or fail with a JSON error)
    Wait(WaitArgs),
    /// Subscribe to a session and print TerminalDelta / TerminalResync events as JSON lines
    Stream(StreamArgs),
}

#[derive(Debug, Args)]
struct HistoryArgs {
    /// Target session id
    session_id: String,
    /// Maximum newest history lines (omit or 0 for all retained scrollback)
    #[arg(long)]
    max_lines: Option<u32>,
}

#[derive(Debug, Args)]
struct ReadArgs {
    /// Target session id
    session_id: String,
    /// Maximum lines to return (1..=200, default 50)
    #[arg(long)]
    max_lines: Option<u32>,
    /// Maximum UTF-8 bytes to return (1..=65536, default 8192)
    #[arg(long)]
    max_bytes: Option<u32>,
    /// Optional substring filter (at most 256 bytes)
    #[arg(long)]
    filter: Option<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SnapshotFormatArg {
    /// Plain rendered text plus metadata (default)
    Text,
    /// Plain rendered text plus raw `lines` / `styles` structures
    Json,
}

impl From<SnapshotFormatArg> for rabby_core_client::SnapshotFormat {
    fn from(value: SnapshotFormatArg) -> Self {
        match value {
            SnapshotFormatArg::Text => rabby_core_client::SnapshotFormat::Text,
            SnapshotFormatArg::Json => rabby_core_client::SnapshotFormat::Json,
        }
    }
}

#[derive(Debug, Args)]
struct SnapshotArgs {
    /// Target session id
    session_id: String,
    /// Output format: text (default) | json (includes lines/styles)
    #[arg(long, value_enum, default_value_t = SnapshotFormatArg::Text)]
    format: SnapshotFormatArg,
}

#[derive(Debug, Args)]
struct LoggingArgs {
    /// Target session id
    session_id: String,
    /// Start recording session output
    #[arg(long)]
    on: bool,
    /// Stop recording session output
    #[arg(long, conflicts_with = "on")]
    off: bool,
}

#[derive(Debug, Args)]
struct InputArgs {
    /// Target session id
    session_id: String,
    /// Literal text to send (a trailing CR is appended unless --no-newline)
    #[arg(long, conflicts_with_all = ["base64", "stdin_data"])]
    data: Option<String>,
    /// Base64-encoded raw bytes to send verbatim
    #[arg(long, conflicts_with_all = ["data", "stdin_data"])]
    base64: Option<String>,
    /// Read raw bytes from stdin (pipe friendly for Agents)
    #[arg(long, conflicts_with_all = ["data", "base64"])]
    stdin_data: bool,
    /// Routing target: session (default) | active | all-splits | session:<id>
    #[arg(long, default_value = "session")]
    target: String,
    /// Do not append a trailing carriage return to --data
    #[arg(long)]
    no_newline: bool,
}

#[derive(Debug, Args)]
struct ResizeArgs {
    session_id: String,
    #[arg(long)]
    cols: u16,
    #[arg(long)]
    rows: u16,
    #[arg(long, default_value_t = 0)]
    pixel_width: u16,
    #[arg(long, default_value_t = 0)]
    pixel_height: u16,
}

#[derive(Debug, Args)]
struct WaitArgs {
    /// Target session id
    session_id: String,
    /// Text to wait for in the rendered snapshot (plain substring match)
    #[arg(long)]
    text: String,
    /// Overall timeout in milliseconds
    #[arg(long, default_value_t = 10_000)]
    timeout_ms: u64,
    /// Poll interval in milliseconds
    #[arg(long, default_value_t = 100)]
    interval_ms: u64,
    /// Surrounding lines returned in `context` (0-20)
    #[arg(long, default_value_t = 3)]
    context_lines: u32,
}

#[derive(Debug, Args)]
struct StreamArgs {
    /// Target session id
    session_id: String,
    /// Last sequence number already seen (0 asks for an initial snapshot)
    #[arg(long, default_value_t = 0)]
    last_seq: u64,
    /// Exit after printing this many TerminalDelta events (0 = unlimited)
    #[arg(long, default_value_t = 1)]
    max_events: usize,
    /// Give up after this many milliseconds (0 = wait forever)
    #[arg(long, default_value_t = 5000)]
    timeout_ms: u64,
}

#[derive(Debug, Subcommand)]
enum CommandCommands {
    /// Validate quick command parameters, shell-escape them and write to a session
    Run(RunArgs),
}

#[derive(Debug, Args)]
struct RunArgs {
    /// Profile id declaring the quick command
    profile_id: String,
    /// Quick command id
    command_id: String,
    /// Template parameter as key=value (repeatable)
    #[arg(long = "arg", value_name = "KEY=VALUE")]
    args: Vec<String>,
    /// Routing target: active (default) | all-splits | session | session:<id>
    #[arg(long)]
    target: Option<String>,
    /// Preferred session id when --target is omitted (routes to session:<id>)
    #[arg(long, default_value = "")]
    session: String,
}

#[derive(Debug, Args)]
struct McpArgs {
    /// Profile to open on startup and use as the default session (requires running Core)
    #[arg(long, value_name = "PROFILE_ID")]
    profile: Option<String>,
    /// Close sessions opened by the MCP Server when it exits (default: keep running)
    #[arg(long)]
    close_on_exit: bool,
}

#[derive(Debug, Args)]
struct AttachArgs {
    /// Session id (if already open) or Profile id (opened first)
    target: String,
    /// Exit after this many milliseconds (0 = until the session closes / Ctrl+C)
    #[arg(long, default_value_t = 0)]
    timeout_ms: u64,
    /// Do not forward stdin to the session (read-only view)
    #[arg(long)]
    no_input: bool,
}

#[derive(Debug, Subcommand)]
enum SecretCommands {
    /// Store a secret value (read from stdin, or from `--from-env VAR`; never from argv)
    Set(SecretSetArgs),
    /// Delete a stored secret
    Delete {
        /// secret://<namespace>/<id>/<field>
        uri: String,
    },
    /// Report whether a secret is configured (never prints the value)
    Status {
        /// secret://<namespace>/<id>/<field>
        uri: String,
    },
}

#[derive(Debug, Args)]
struct SecretSetArgs {
    /// secret://<namespace>/<id>/<field>
    uri: String,
    /// Read the secret value from this environment variable instead of stdin
    #[arg(long, value_name = "VAR")]
    from_env: Option<String>,
}

fn args_request_json() -> bool {
    std::env::args().skip(1).any(|arg| arg == "--json")
}

fn main() {
    let requested_json = args_request_json();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            use clap::error::ErrorKind;
            match error.kind() {
                // `--help` / `--version` keep standard clap behavior (exit 0).
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
                    let _ = error.print();
                    std::process::exit(if matches!(error.kind(), ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand) { 2 } else { 0 });
                }
                _ => {
                    let message = error.to_string().trim().to_string();
                    if requested_json {
                        // Usage errors keep the structured JSON contract with --json.
                        let client_error = ClientError::invalid_argument(message);
                        std::process::exit(fail(&client_error, true));
                    }
                    eprintln!("error: {message}");
                    std::process::exit(2);
                }
            }
        }
    };
    let logging = rabby_logging::init_process_logging(rabby_logging::ProcessLoggingOptions::new(rabby_logging::PROCESS_LOG_CLI));
    let out = Output { json: cli.json };
    let code = run(cli, out);
    logging.exit(code);
}
fn run(cli: Cli, out: Output) -> i32 {
    let Cli { json: _, socket, command, background } = cli;
    let socket = socket.filter(|s| !s.trim().is_empty());
    match command {
        // Local commands: no Core required, and `mcp` must never launch Core.
        Commands::Secret { command } => match run_secret(&command, out) {
            Ok(()) => 0,
            Err(error) => fail(&error, out.json),
        },
        Commands::Mcp(args) => run_mcp(socket.as_deref(), args, background, out.json),
        Commands::Gui => match run_gui(out) {
            Ok(()) => 0,
            Err(error) => fail(&error, out.json),
        },
        // Plugin validate/enable/disable edit local config only.
        Commands::Plugin {
            command: PluginCommands::Validate(args),
        } => match run_plugin_validate(args, out) {
            Ok(()) => 0,
            Err(error) => fail(&error, out.json),
        },
        Commands::Plugin {
            command: PluginCommands::Enable(args),
        } => match run_plugin_toggle(&args.id, true, args.operations, args.events, out) {
            Ok(()) => 0,
            Err(error) => fail(&error, out.json),
        },
        Commands::Plugin {
            command: PluginCommands::Disable { id },
        } => match run_plugin_toggle(&id, false, Vec::new(), Vec::new(), out) {
            Ok(()) => 0,
            Err(error) => fail(&error, out.json),
        },
        // `logs` (no subcommand) is a local metadata-only command; `logs
        // search|read` query recorded logs through Core (shared operation layer).
        Commands::Logs(args) => match args.command {
            None => match run_logs_command(&args, out) {
                Ok(()) => 0,
                Err(error) => fail(&error, out.json),
            },
            Some(command) => match run_logs_query_command(socket.as_deref(), command, out) {
                Ok(()) => 0,
                Err(error) => fail(&error, out.json),
            },
        },
        // `attach` stays an interactive terminal view; it never emits JSON.
        other => match run_core_command(socket.as_deref(), other, background, out) {
            Ok(()) => 0,
            Err(error) => fail(&error, out.json),
        },
    }
}

/// Report an error. With `--json` the structured `{code, message}` object is
/// printed on stdout (existing contract); otherwise a readable message goes to
/// stderr (non-zero exit is returned by the caller).
fn fail(error: &ClientError, json: bool) -> i32 {
    if json {
        print_json_error(error);
    } else {
        eprintln!("{}", format_error_human(error));
    }
    1
}

fn print_json_error(error: &ClientError) {
    let text = serde_json::to_string_pretty(&error.to_value())
        .unwrap_or_else(|_| format!("{{\"code\":\"{}\",\"message\":\"{}\"}}", error.code, error.message));
    println!("{text}");
}

/// Pure human-readable error line (stderr in default mode).
fn format_error_human(error: &ClientError) -> String {
    if error.code.is_empty() {
        format!("error: {}", error.message)
    } else {
        format!("error: {} (code: {})", error.message, error.code)
    }
}

fn print_json(value: &Value) -> Result<(), ClientError> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|e| ClientError::new("serialization_error", format!("cannot serialize output: {e}")))?;
    println!("{text}");
    Ok(())
}

/// Read Profile YAML content from `--file` or stdin (shared by `profile save`
/// and `profile create`).
fn read_profile_content(file: Option<&Path>) -> Result<String, ClientError> {
    match file {
        Some(path) => std::fs::read_to_string(path).map_err(|e| {
            ClientError::new("io_error", format!("failed to read {}: {e}", path.display()))
        }),
        None => {
            let mut buf = String::new();
            std::io::stdin().read_to_string(&mut buf).map_err(|e| {
                ClientError::new("io_error", format!("failed to read stdin: {e}"))
            })?;
            Ok(buf)
        }
    }
}

/// Ordinary CLI commands: resolve the Core endpoint (explicit override ->
/// discovery file -> default socket), auto-start a daemon when needed and
/// connect with the fixed `cli` audit source.
fn run_core_command(
    socket_explicit: Option<&str>,
    command: Commands,
    background: bool,
    out: Output,
) -> Result<(), ClientError> {
    let endpoint = ensure_core_endpoint(socket_explicit)?;
    let socket = endpoint.socket;
    let client = BlockingClient::connect(&socket, ClientSource::Cli)?;
    execute(client, &socket, command, background, out)
}

fn execute(
    mut client: BlockingClient,
    socket: &str,
    command: Commands,
    background: bool,
    out: Output,
) -> Result<(), ClientError> {
    match command {
        Commands::Daemon { command } => match command {
            DaemonCommands::Status => run_daemon_status(&mut client, out),
            DaemonCommands::Metrics => {
                let metrics = client.system_metrics()?;
                out.emit(&json!({"result": "metrics", "data": metrics}), human::render_metrics)
            }
            DaemonCommands::Shutdown => {
                client.system_shutdown()?;
                out.emit(
                    &json!({"result": "shutdown", "data": {"shutting_down": true}}),
                    human::render_daemon_shutdown,
                )
            }
            DaemonCommands::Mcp { command } => run_daemon_mcp(&mut client, command, out),
        },
        Commands::Profile { command } => match command {
            ProfileCommands::List => {
                let result = client.profile_list()?;
                out.emit(
                    &json!({"result": "profiles", "data": result.profiles}),
                    human::render_profiles,
                )
            }
            ProfileCommands::Validate { id } => {
                let result = client.profile_validate(ProfileIdParams { id })?;
                out.emit(
                    &json!({"result": "diagnostics", "data": result.diagnostics}),
                    human::render_diagnostics,
                )
            }
            ProfileCommands::Show { id } => {
                let result = client.profile_show(ProfileIdParams { id })?;
                out.emit(
                    &json!({"result": "profile", "data": result.profile}),
                    human::render_profile_document,
                )
            }
            ProfileCommands::Create(args) => {
                let content = read_profile_content(args.file.as_deref())?;
                let result = client.profile_create(ProfileCreateParams {
                    id: args.id,
                    content,
                })?;
                let value = json!({
                    "result": "created",
                    "data": {
                        "id": result.id,
                        "saved": result.saved,
                        "revision": result.revision,
                    }
                });
                out.emit(&value, human::render_profile_created)
            }
            ProfileCommands::Delete { id } => {
                client.profile_delete(&id)?;
                let value = json!({"result": "deleted", "data": {"id": id}});
                out.emit(&value, human::render_profile_deleted)
            }
            ProfileCommands::Save(args) => {
                let content = read_profile_content(args.file.as_deref())?;
                let id = args.id;
                let result = client.profile_save(ProfileSaveParams {
                    id: id.clone(),
                    expected_revision: args.revision,
                    content,
                })?;
                let value = json!({
                    "result": "saved",
                    "data": {"revision": result.revision}
                });
                if out.json {
                    print_json(&value)
                } else {
                    println!("{}", human::render_profile_saved(&id, &value));
                    Ok(())
                }
            }
            ProfileCommands::Watch(args) => run_profile_watch(client, args),
            ProfileCommands::Import(args) => run_profile_import(&mut client, args, out),
        },
        Commands::Session { command } => match command {
            SessionCommands::Open { profile_id } => {
                run_session_open(&mut client, &profile_id, background, out)
            }
            SessionCommands::OpenDir { directory } => {
                let result = client.session_open_directory(&directory)?;
                print_session_open(&result, out)
            }
            SessionCommands::List => {
                let result = client.session_list()?;
                out.emit(
                    &json!({
                        "result": "sessions",
                        "data": result.sessions,
                        "focused_session_id": result.focused_session_id,
                    }),
                    human::render_sessions,
                )
            }
            SessionCommands::Close { session_id } => {
                let result = client.session_close(SessionCloseParams {
                    session_id,
                })?;
                let value = json!({"result": "ok", "data": result});
                out.emit(&value, human::render_session_close)
            }
            SessionCommands::Focus { session_id } => {
                let result = client.session_focus(SessionFocusParams { session_id })?;
                let value = json!({"result": "sessionFocus", "data": result});
                out.emit(&value, human::render_session_focus)
            }
            SessionCommands::Reconnect { session_id } => {
                let result = client.session_reconnect(SessionReconnectParams { session_id })?;
                let value = json!({"result": "sessionReconnect", "data": result});
                out.emit(&value, human::render_session_reconnect)
            }
            SessionCommands::Logging(args) => {
                let enabled = if args.on {
                    Some(true)
                } else if args.off {
                    Some(false)
                } else {
                    None
                };
                let result = client.session_logging(SessionLoggingParams {
                    session_id: args.session_id,
                    enabled,
                })?;
                let value = json!({"result": "sessionLogging", "data": result});
                out.emit(&value, human::render_session_logging)
            }
            SessionCommands::Stats { session_id } => {
                let result = client.session_stats(SessionStatsParams { session_id })?;
                let value = json!({"result": "sessionStats", "data": result});
                out.emit(&value, human::render_session_stats)
            }
            SessionCommands::History(args) => {
                let result = client.session_history(SessionHistoryParams {
                    session_id: args.session_id,
                    max_lines: args.max_lines,
                })?;
                let value = json!({"result": "history", "data": result});
                if out.json {
                    print_json(&value)
                } else {
                    let text = result
                        .lines
                        .iter()
                        .map(rabby_core_client::line_text)
                        .collect::<Vec<_>>()
                        .join("\n");
                    out.emit_content(&value, &text)
                }
            }
            SessionCommands::Read(args) => {
                let result = client.session_read(SessionReadParams {
                    session_id: args.session_id,
                    max_lines: args.max_lines,
                    max_bytes: args.max_bytes,
                    filter: args.filter,
                })?;
                let value = json!({"result": "sessionRead", "data": result});
                out.emit_content(&value, &result.text)
            }
            SessionCommands::Input(args) => run_session_input(&mut client, args, out),
            SessionCommands::Resize(args) => {
                let result = client.session_resize(SessionResizeParams {
                    session_id: args.session_id,
                    cols: args.cols,
                    rows: args.rows,
                    pixel_width: Some(args.pixel_width),
                    pixel_height: Some(args.pixel_height),
                })?;
                let value = json!({"result": "ok", "data": result});
                out.emit(&value, human::render_session_resize)
            }
            SessionCommands::Snapshot(args) => {
                let explicit_json_format = matches!(args.format, SnapshotFormatArg::Json);
                let result = client.session_snapshot(SessionSnapshotParams {
                    session_id: args.session_id,
                    format: Some(SnapshotFormat::from(args.format)),
                })?;
                let value = json!({"result": "snapshot", "data": result});
                if out.json || explicit_json_format {
                    // `--format json` is an explicit structured-format request
                    // (raw lines/styles); keep it JSON even without global --json.
                    print_json(&value)
                } else {
                    out.emit_content(&value, &result.text)
                }
            }
            SessionCommands::Wait(args) => run_session_wait(&mut client, args, out),
            SessionCommands::Stream(args) => run_session_stream(client, args),
        },
        Commands::Command { command } => match command {
            CommandCommands::Run(args) => {
                let mut params = BTreeMap::new();
                for item in args.args {
                    let Some((k, v)) = item.split_once('=') else {
                        return Err(ClientError::invalid_argument(format!(
                            "--arg must be KEY=VALUE, got '{item}'"
                        )));
                    };
                    params.insert(k.to_string(), v.to_string());
                }
                let session_id = if args.session.is_empty() {
                    None
                } else {
                    Some(args.session)
                };
                let result = client.command_run(CommandRunParams {
                    profile_id: args.profile_id,
                    command_id: args.command_id,
                    args: Some(params),
                    target: args.target,
                    session_id,
                    background,
                })?;
                let value = json!({"result": "ok", "data": result});
                out.emit(&value, human::render_command_run)
            }
        },
        Commands::Attach(args) => run_attach(client, socket, args, background),
        Commands::Mcp(_) => unreachable!("mcp is handled before connecting to Core"),
        Commands::Gui => unreachable!("gui is handled before connecting to Core"),
        Commands::Logs(_) => unreachable!("logs is handled before connecting to Core"),
        Commands::Secret { .. } => unreachable!("secret is handled before connecting to Core"),
        Commands::Plugin { command } => match command {
            PluginCommands::List => {
                let result = client.plugin_list()?;
                out.emit(
                    &json!({"result": "pluginList", "data": result.plugins}),
                    human::render_plugin_list,
                )
            }
            PluginCommands::Status { id } => {
                let result = client.plugin_status(rabby_core_client::PluginStatusParams {
                    plugin_id: id,
                })?;
                let value = json!({"result": "pluginStatus", "data": result});
                out.emit(&value, human::render_plugin_status)
            }
            PluginCommands::Action(args) => run_plugin_action(client, args, out),
            PluginCommands::Validate(_)
            | PluginCommands::Enable(_)
            | PluginCommands::Disable { .. } => {
                unreachable!("local plugin commands are handled before connecting to Core")
            }
        },
        Commands::Sftp { command } => run_sftp_command(&mut client, command, out),
        Commands::Scp { command } => run_scp_command(&mut client, command, out),
    }
}

// ---------------------------------------------------------------------------
// SFTP / SCP commands (docs/15; CLI + MCP, no GUI for SCP)
// ---------------------------------------------------------------------------

fn run_sftp_command(
    client: &mut BlockingClient,
    command: SftpCommands,
    out: Output,
) -> Result<(), ClientError> {
    use rabby_core_client::{
        SftpCancelParams, SftpDeleteParams, SftpDownloadParams, SftpPathParams, SftpRenameParams,
        SftpSessionParams, SftpUploadParams,
    };
    match command {
        SftpCommands::Open { session_id } => {
            let r = client.sftp_open(SftpSessionParams { session_id })?;
            out.emit(&json!({"result": "sftpListed", "data": r}), human::render_sftp_listed)
        }
        SftpCommands::Close { session_id } => {
            client.sftp_close(SftpSessionParams { session_id })?;
            out.emit(&json!({"result": "ok", "data": {}}), human::render_ok)
        }
        SftpCommands::List { session_id, path } => {
            let r = client.sftp_list(SftpPathParams { session_id, path })?;
            out.emit(&json!({"result": "sftpListed", "data": r}), human::render_sftp_listed)
        }
        SftpCommands::Mkdir { session_id, path } => {
            client.sftp_mkdir(SftpPathParams { session_id, path })?;
            out.emit(&json!({"result": "ok", "data": {}}), human::render_ok)
        }
        SftpCommands::Rename { session_id, from, to, overwrite } => {
            client.sftp_rename(SftpRenameParams { session_id, from, to, overwrite })?;
            out.emit(&json!({"result": "ok", "data": {}}), human::render_ok)
        }
        SftpCommands::Delete { session_id, path, recursive } => {
            client.sftp_delete(SftpDeleteParams { session_id, path, recursive })?;
            out.emit(&json!({"result": "ok", "data": {}}), human::render_ok)
        }
        SftpCommands::Upload { session_id, remote_dir, local_paths, overwrite } => {
            let r = client.sftp_upload(SftpUploadParams { session_id, local_paths, remote_dir, overwrite })?;
            out.emit(&json!({"result": "sftpTransfer", "data": r}), human::render_sftp_transfer)
        }
        SftpCommands::Download { session_id, local_dir, remote_paths, overwrite } => {
            let r = client.sftp_download(SftpDownloadParams { session_id, remote_paths, local_dir, overwrite })?;
            out.emit(&json!({"result": "sftpTransfer", "data": r}), human::render_sftp_transfer)
        }
        SftpCommands::Transfers { session_id } => {
            let r = client.sftp_transfers(SftpSessionParams { session_id })?;
            out.emit(&json!({"result": "sftpTransfers", "data": r}), human::render_sftp_transfers)
        }
        SftpCommands::Cancel { session_id, transfer_id } => {
            client.sftp_cancel(SftpCancelParams { session_id, transfer_id })?;
            out.emit(&json!({"result": "ok", "data": {}}), human::render_ok)
        }
    }
}

fn run_scp_command(
    client: &mut BlockingClient,
    command: ScpCommands,
    out: Output,
) -> Result<(), ClientError> {
    use rabby_core_client::{ScpDownloadParams, ScpUploadParams};
    match command {
        ScpCommands::Upload { session_id, remote_target, local_paths, recursive, preserve_times } => {
            let r = client.scp_upload(ScpUploadParams {
                session_id,
                local_paths,
                remote_target,
                recursive,
                preserve_times,
            })?;
            out.emit(&json!({"result": "sftpTransfer", "data": r}), human::render_sftp_transfer)
        }
        ScpCommands::Download { session_id, local_target, remote_paths, recursive } => {
            let r = client.scp_download(ScpDownloadParams {
                session_id,
                remote_paths,
                local_target,
                recursive,
            })?;
            out.emit(&json!({"result": "sftpTransfer", "data": r}), human::render_sftp_transfer)
        }
    }
}

// ---------------------------------------------------------------------------
// native `logs` command (read-only session log metadata; docs/08 §5)
// ---------------------------------------------------------------------------

#[cfg(test)]
const DEFAULT_LOGS_LIMIT: usize = 100;
const MAX_LOGS_LIMIT: usize = 1000;

fn run_logs_command(args: &LogsArgs, output: Output) -> Result<(), ClientError> {
    let resolved = match &args.dir {
        Some(dir) => dir.clone(),
        None => rabby_paths::logs_dir().join("sessions"),
    };
    let limit = args.limit.clamp(1, MAX_LOGS_LIMIT);
    let mut files: Vec<(u64, String, u64)> = Vec::new();
    let mut exists = false;
    match std::fs::read_dir(&resolved) {
        Ok(rd) => {
            exists = true;
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || !(name.ends_with(".log") || name.ends_with(".log.gz")) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                files.push((modified_ms, name, meta.len()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(ClientError::new(
                "io_error",
                format!("cannot read session log directory: {e}"),
            ));
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let total = files.len();
    let truncated = total > limit;
    files.truncate(limit);
    let items: Vec<Value> = files
        .into_iter()
        .map(|(modified_ms, name, bytes)| {
            json!({
                "name": name,
                "bytes": bytes,
                "modified_ms": if modified_ms == 0 { None } else { Some(modified_ms) },
            })
        })
        .collect();
    let value = json!({
        "result": "logs",
        "data": {
            "dir": resolved.to_string_lossy(),
            "exists": exists,
            "files": items,
            "truncated": truncated,
        }
    });
    output.emit(&value, human::render_logs)
}

/// `logs search|read`: read-only queries over Core-resolved session logs.
fn run_logs_query_command(
    socket_explicit: Option<&str>,
    command: LogsCommand,
    output: Output,
) -> Result<(), ClientError> {
    let endpoint = ensure_core_endpoint(socket_explicit)?;
    let socket = endpoint.socket;
    let mut client = BlockingClient::connect(&socket, ClientSource::Cli)?;
    match command {
        LogsCommand::Search(args) => {
            let result = client.log_search(LogSearchParams {
                query: args.query,
                case_sensitive: args.case_sensitive,
                file: args.file,
                max_matches: args.max_matches,
                context_lines: Some(args.context_lines),
                offset: Some(args.offset),
                strip_ansi: Some(!args.keep_ansi),
            })?;
            output.emit(
                &json!({"result": "logsSearch", "data": result}),
                human::render_logs_search,
            )
        }
        LogsCommand::Read(args) => {
            let result = client.log_read(LogReadParams {
                file: args.file,
                max_lines: args.max_lines,
                strip_ansi: Some(!args.keep_ansi),
            })?;
            output.emit(
                &json!({"result": "logsRead", "data": result}),
                human::render_logs_read,
            )
        }
    }
}

// ---------------------------------------------------------------------------
// plugin commands (local validate / global.yaml enable-disable)
// ---------------------------------------------------------------------------

fn user_global_profile_path() -> Result<PathBuf, ClientError> {
    let dir = rabby_paths::user_profiles_dir().ok_or_else(|| {
        ClientError::new(
            "io_error",
            "cannot resolve the user Profile directory (HOME/USERPROFILE not set)",
        )
    })?;
    Ok(dir.join("global.yaml"))
}

fn read_global_profile_text(path: &Path) -> Result<String, ClientError> {
    if path.is_file() {
        return std::fs::read_to_string(path).map_err(|e| {
            ClientError::new(
                "io_error",
                format!("failed to read {}: {e}", path.display()),
            )
        });
    }
    rabby_profile::BUILTIN_PROFILES
        .iter()
        .find(|(name, _)| *name == "global.yaml")
        .map(|(_, content)| (*content).to_string())
        .ok_or_else(|| ClientError::new("io_error", "built-in global Profile is unavailable"))
}

fn atomic_write_file(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("rabby-cli"),
        std::process::id()
    ));
    std::fs::write(&tmp, content)?;
    #[cfg(windows)]
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn run_plugin_validate(args: PluginValidateArgs, output: Output) -> Result<(), ClientError> {
    if !args.path.exists() {
        return Err(ClientError::invalid_argument(format!(
            "plugin path '{}' does not exist",
            args.path.display()
        )));
    }
    let discovered = rabby_plugin::discover_root(&args.path);
    let report = &discovered.report;
    let wire = report
        .manifest
        .as_ref()
        .map(|m| m.wire_contributions())
        .unwrap_or_default();
    let value = json!({
        "result": "pluginValidate",
        "data": {
            "id": discovered.id,
            "name": discovered.name,
            "version": discovered.version,
            "kind": report.manifest.as_ref().map(|m| m.kind),
            "targets": report.manifest.as_ref().map(|m| m.targets.clone()),
            "valid": discovered.is_valid(),
            "digest": report.digest,
            "error_count": report.error_count(),
            "warning_count": report.warning_count(),
            "diagnostics": report.diagnostics,
            "contributions": wire,
        }
    });
    output.emit(&value, human::render_plugin_validate)
}

fn run_plugin_toggle(
    id: &str,
    enabled: bool,
    operations: Vec<String>,
    events: Vec<String>,
    output: Output,
) -> Result<(), ClientError> {
    let path = user_global_profile_path()?;
    let content = read_global_profile_text(&path)?;
    let ops = if enabled && !operations.is_empty() {
        Some(operations)
    } else {
        None
    };
    let evs = if enabled && !events.is_empty() {
        Some(events)
    } else {
        None
    };
    let updated = rabby_plugin::set_plugin_enabled(&content, id, enabled, ops, evs)
        .map_err(ClientError::invalid_argument)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            ClientError::new(
                "io_error",
                format!("failed to create {}: {e}", parent.display()),
            )
        })?;
    }
    atomic_write_file(&path, &updated)
        .map_err(|e| ClientError::new("io_error", format!("failed to write {}: {e}", path.display())))?;
    let cfg = rabby_plugin::parse_plugins_yaml(&updated)
        .map_err(ClientError::invalid_argument)?
        .unwrap_or_default();
    let entry = cfg.entries.get(id).cloned().unwrap_or_default();
    let value = json!({
        "result": "pluginConfig",
        "data": {
            "id": id,
            "enabled": entry.enabled,
            "operations": entry.operations,
            "events": entry.events,
        }
    });
    output.emit(&value, human::render_plugin_toggle)
}

fn run_plugin_action(
    mut client: BlockingClient,
    args: PluginActionArgs,
    output: Output,
) -> Result<(), ClientError> {
    let mut parsed = BTreeMap::new();
    for raw in &args.args {
        let (key, value) = raw.split_once('=').ok_or_else(|| {
            ClientError::invalid_argument(format!(
                "invalid --arg '{raw}': expected KEY=VALUE"
            ))
        })?;
        if key.trim().is_empty() {
            return Err(ClientError::invalid_argument("--arg key must not be empty"));
        }
        parsed.insert(key.trim().to_string(), value.to_string());
    }
    let result = client.plugin_action(rabby_core_client::PluginActionParams {
        plugin_id: args.plugin_id,
        action_id: args.action_id,
        session_id: args.session,
        args: parsed,
    })?;
    let value = json!({
        "result": "pluginAction",
        "data": {
            "plugin_id": result.plugin_id,
            "action_id": result.action_id,
            "request_id": result.request_id,
            "ok": result.ok,
            "message": result.message,
            "elapsed_ms": result.elapsed_ms,
            "data": result.data,
        }
    });
    output.emit(&value, human::render_plugin_action)
}

// ---------------------------------------------------------------------------
// daemon status
// ---------------------------------------------------------------------------

/// Structured embedded MCP HTTP status shared by `daemon status` and
/// `daemon mcp status|start|stop|restart`. Never contains Token/secret fields.
fn mcp_http_status_json(mcp: &McpServerStatus) -> Value {
    json!({
        "id": mcp.id,
        "transport": mcp.transport,
        "enabled": mcp.enabled,
        "auto_start": mcp.auto_start,
        "state": mcp.state,
        "connected": mcp.connected,
        "bind": mcp.bind,
        "error": mcp.error,
        "connections": mcp.connections.iter().map(|c| json!({
            "id": c.id,
            "remote_addr": c.remote_addr,
            "user_agent": c.user_agent,
            "duration_seconds": c.duration_seconds,
            "idle_seconds": c.idle_seconds,
            "requests": c.requests,
        })).collect::<Vec<_>>(),
    })
}

fn run_daemon_status(client: &mut BlockingClient, output: Output) -> Result<(), ClientError> {
    let status = client.system_status()?;
    // Read-only embedded MCP HTTP status (never contains secrets).
    let mcp_http = mcp_http_status_json(&client.mcp_http_status()?);
    let value = json!({
        "result": "coreStatus",
        "protocol_version": status.protocol_version,
        "capabilities": status.capabilities,
        "version": status.version,
        "uptime_seconds": status.uptime_seconds,
        "session_count": status.session_count,
        "mcp_http": mcp_http,
    });
    output.emit(&value, human::render_daemon_status)
}

fn run_daemon_mcp(
    client: &mut BlockingClient,
    command: DaemonMcpCommands,
    output: Output,
) -> Result<(), ClientError> {
    match command {
        DaemonMcpCommands::Status => {
            let mcp = client.mcp_http_status()?;
            let value = json!({
                "result": "mcpHttpStatus",
                "data": mcp_http_status_json(&mcp),
            });
            output.emit(&value, human::render_mcp_http)
        }
        DaemonMcpCommands::Start | DaemonMcpCommands::Stop | DaemonMcpCommands::Restart => {
            let action = match command {
                DaemonMcpCommands::Start => "start",
                DaemonMcpCommands::Stop => "stop",
                DaemonMcpCommands::Restart => "restart",
                DaemonMcpCommands::Status => unreachable!("status handled above"),
            };
            // Core returns the updated status even on bind failures (state=failed
            // + redacted error); protocol-level errors surface via ClientError.
            let mcp = client.mcp_http_control(action)?;
            let value = json!({
                "result": "mcpHttpControl",
                "action": action,
                "data": mcp_http_status_json(&mcp),
            });
            output.emit(&value, human::render_mcp_http)
        }
    }
}

// ---------------------------------------------------------------------------
// Event streaming: profile watch / session stream
// ---------------------------------------------------------------------------

fn run_profile_watch(client: BlockingClient, args: WatchArgs) -> Result<(), ClientError> {
    let mut client = client;
    client.profile_watch()?;
    let conn = client.into_connection();
    let outcome = stream_events(
        conn,
        args.max_events,
        args.timeout_ms,
        |event| {
            matches!(
                event,
                Event::ProfileChanged { .. } | Event::ProfileDiagnostics { .. }
            )
        },
        |event| {
            println!("{}", serde_json::to_string(event).unwrap_or_default());
            let _ = std::io::stdout().flush();
            Ok(())
        },
    )?;
    match outcome {
        StreamOutcome::ReachedMax => Ok(()),
        StreamOutcome::TimedOut => Err(ClientError::new(
            "watch_timeout",
            format!("no Profile change event within {} ms", args.timeout_ms),
        )),
    }
}

/// Pure decision for one incoming `TerminalDelta` against the last applied
/// sequence number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeltaSeqDecision {
    /// `seq == last_seq + 1`: safe to apply to the screen / emit.
    Apply,
    /// `seq <= last_seq`: stale or replayed event, ignore.
    Ignore,
    /// `seq > last_seq + 1`: gap in the delta stream, snapshot resync needed.
    Resync,
}

fn decide_delta_seq(last_seq: u64, seq: u64) -> DeltaSeqDecision {
    if seq <= last_seq {
        DeltaSeqDecision::Ignore
    } else if seq == last_seq.saturating_add(1) {
        DeltaSeqDecision::Apply
    } else {
        DeltaSeqDecision::Resync
    }
}

/// Pure decision for an incoming `terminal.resync` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResyncEventDecision {
    /// The event refers to a point already covered by the current snapshot.
    Stale,
    /// A fresh snapshot is required.
    Resync,
}

fn decide_resync_event(last_seq: u64, latest_seq: u64) -> ResyncEventDecision {
    if latest_seq <= last_seq {
        ResyncEventDecision::Stale
    } else {
        ResyncEventDecision::Resync
    }
}

/// Bounded retry budget for automatic snapshot resyncs.
#[derive(Debug, Clone, Copy)]
struct ResyncBudget {
    attempts: u32,
    max_attempts: u32,
}

impl ResyncBudget {
    fn new(max_attempts: u32) -> Self {
        Self {
            attempts: 0,
            max_attempts,
        }
    }

    fn try_attempt(&mut self) -> bool {
        if self.attempts >= self.max_attempts {
            return false;
        }
        self.attempts += 1;
        true
    }

    fn reset(&mut self) {
        self.attempts = 0;
    }
}

/// Pure sequence/resync state shared by `attach` and `session stream`.
#[derive(Debug)]
struct AttachSync {
    last_seq: u64,
    budget: ResyncBudget,
}

impl AttachSync {
    fn new(snapshot_seq: u64, max_resync_attempts: u32) -> Self {
        Self {
            last_seq: snapshot_seq,
            budget: ResyncBudget::new(max_resync_attempts),
        }
    }

    fn last_seq(&self) -> u64 {
        self.last_seq
    }

    /// Record a freshly applied snapshot; resets the retry budget.
    fn on_snapshot(&mut self, seq: u64) {
        self.last_seq = seq;
        self.budget.reset();
    }

    /// Decide on a delta; advances `last_seq` only when applying.
    fn on_delta(&mut self, seq: u64) -> DeltaSeqDecision {
        match decide_delta_seq(self.last_seq, seq) {
            DeltaSeqDecision::Apply => {
                self.last_seq = seq;
                DeltaSeqDecision::Apply
            }
            other => other,
        }
    }

    fn on_resync(&self, latest_seq: u64) -> ResyncEventDecision {
        decide_resync_event(self.last_seq, latest_seq)
    }

    /// Machine consumers emit a resync marker and skip the gap; `attach`
    /// recovers with a full snapshot instead, so only `session stream` calls
    /// this.
    fn skip_to(&mut self, seq: u64) {
        if seq > self.last_seq {
            self.last_seq = seq;
        }
    }

    fn try_resync(&mut self) -> bool {
        self.budget.try_attempt()
    }
}

fn print_event_line(event: &Event) -> Result<(), ClientError> {
    println!("{}", serde_json::to_string(event).unwrap_or_default());
    let _ = std::io::stdout().flush();
    Ok(())
}

fn run_session_stream(mut client: BlockingClient, args: StreamArgs) -> Result<(), ClientError> {
    let session_id = args.session_id.clone();
    let mut sync = AttachSync::new(0, 0);
    if let Some(snapshot) = client.session_subscribe(&args.session_id, args.last_seq)? {
        sync.on_snapshot(snapshot.seq);
        // JSON-lines stream output stays compact (one frame per line).
        let line = json!({"result": "snapshot", "data": snapshot});
        println!("{}", serde_json::to_string(&line).unwrap_or_default());
        let _ = std::io::stdout().flush();
    } else if args.last_seq > 0 {
        sync.skip_to(args.last_seq);
    }
    // Declare the target session visible so Core only pushes its deltas.
    // Local session_id filtering below stays for older Cores / boundary cases.
    client.session_set_visible(&[session_id.clone()])?;
    let conn = client.into_connection();
    let rx = spawn_message_reader(conn);
    let deadline = (args.timeout_ms > 0)
        .then(|| Instant::now() + Duration::from_millis(args.timeout_ms));
    let mut printed = 0usize;
    loop {
        if args.max_events > 0 && printed >= args.max_events {
            return Ok(());
        }
        match recv_event(&rx, deadline)? {
            Some(Event::TerminalDelta(delta)) if delta.session_id == session_id => {
                match sync.on_delta(delta.seq) {
                    DeltaSeqDecision::Ignore => continue,
                    DeltaSeqDecision::Apply => {
                        print_event_line(&Event::TerminalDelta(delta))?;
                        printed += 1;
                    }
                    DeltaSeqDecision::Resync => {
                        // Never silently emit an incomplete delta stream: emit a
                        // `terminalResync` marker so machine consumers can
                        // refetch a snapshot, then skip the gap.
                        let latest_seq = delta.seq;
                        sync.skip_to(latest_seq);
                        print_event_line(&Event::TerminalResync {
                            session_id: session_id.clone(),
                            latest_seq,
                        })?;
                        printed += 1;
                    }
                }
            }
            Some(Event::TerminalResync {
                session_id: changed,
                latest_seq,
            }) if changed == session_id => {
                if matches!(sync.on_resync(latest_seq), ResyncEventDecision::Resync) {
                    sync.skip_to(latest_seq);
                    print_event_line(&Event::TerminalResync {
                        session_id: session_id.clone(),
                        latest_seq,
                    })?;
                    printed += 1;
                }
            }
            Some(_) => continue,
            None => {
                return Err(ClientError::new(
                    "stream_timeout",
                    format!("no TerminalDelta event within {} ms", args.timeout_ms),
                ))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// session input / wait
// ---------------------------------------------------------------------------

fn run_session_input(
    client: &mut BlockingClient,
    args: InputArgs,
    output: Output,
) -> Result<(), ClientError> {
    let (data, base64, append_cr) = if let Some(data) = args.data {
        (Some(data), None, Some(!args.no_newline))
    } else if let Some(base64) = args.base64 {
        (None, Some(base64), None)
    } else if args.stdin_data {
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|e| ClientError::new("io_error", format!("failed to read stdin: {e}")))?;
        (None, Some(rabby_core_client::encode_base64(&bytes)), None)
    } else {
        return Err(ClientError::invalid_argument(
            "provide one of --data, --base64 or --stdin",
        ));
    };
    let result = client.session_input(SessionInputParams {
        session_id: args.session_id,
        data,
        base64,
        target: Some(args.target),
        append_cr,
    })?;
    let value = json!({"result": "ok", "data": result});
    output.emit(&value, human::render_session_input)
}

fn run_session_wait(
    client: &mut BlockingClient,
    args: WaitArgs,
    output: Output,
) -> Result<(), ClientError> {
    let result = client.session_wait(SessionWaitParams {
        session_id: args.session_id,
        text: args.text,
        timeout_ms: Some(args.timeout_ms),
        interval_ms: Some(args.interval_ms),
        context_lines: Some(args.context_lines),
    })?;
    let value = json!({
        "result": "waitMatched",
        "matched": result.matched,
        "session_id": result.session_id,
        "seq": result.seq,
        "revision": result.revision,
        "text": result.text,
        "matched_line": result.matched_line,
        "context": result.context,
        "source": result.source,
    });
    output.emit(&value, human::render_wait)
}

fn run_profile_import(
    client: &mut BlockingClient,
    args: ImportArgs,
    output: Output,
) -> Result<(), ClientError> {
    let text = std::fs::read_to_string(&args.file).map_err(|e| {
        ClientError::new(
            "io_error",
            format!("failed to read '{}': {e}", args.file.display()),
        )
    })?;
    let result = client.profile_import(ProfileImportParams {
        file_name: args.file.display().to_string(),
        content: text,
        id: args.id,
        force: args.force,
    })?;
    let value = json!({
        "result": "profileImported",
        "id": result.id,
        "path": result.path,
        "format": result.format,
        "diagnostics": result.diagnostics,
    });
    output.emit(&value, human::render_profile_import)
}

// ---------------------------------------------------------------------------
// session open (known_hosts ask confirmation preserved)
// ---------------------------------------------------------------------------

/// Structured host key details carried by Core's
/// `ssh_host_key_confirmation_required` error (`known_hosts` policy `ask`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SshConfirmation {
    host: String,
    port: u16,
    fingerprint: String,
    known_hosts_path: String,
    key_type: String,
    key_base64: String,
}

/// Parse structured host-key confirmation details from Core's error payload.
fn parse_ssh_confirmation(extra: Option<&Map<String, Value>>) -> Option<SshConfirmation> {
    let value = extra?;
    let host = value.get("host")?.as_str()?.to_string();
    let port = u16::try_from(value.get("port")?.as_u64()?).ok()?;
    let fingerprint = value.get("fingerprint")?.as_str()?.to_string();
    let known_hosts_path = value.get("known_hosts_path")?.as_str()?.to_string();
    let key_type = value.get("key_type")?.as_str()?.to_string();
    let key_base64 = value.get("key_base64")?.as_str()?.to_string();
    if host.is_empty()
        || port == 0
        || fingerprint.is_empty()
        || known_hosts_path.is_empty()
        || key_type.is_empty()
        || key_base64.is_empty()
    {
        return None;
    }
    Some(SshConfirmation {
        host,
        port,
        fingerprint,
        known_hosts_path,
        key_type,
        key_base64,
    })
}

/// Safely append a user-confirmed host key to `known_hosts` (policy `ask`).
///
/// Fields are validated before writing so malicious server-supplied key data
/// can never inject extra lines or flags into the file.
fn append_known_hosts(info: &SshConfirmation) -> Result<(), String> {
    let valid_host = !info.host.is_empty()
        && info.host.len() <= 255
        && !info
            .host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control());
    if !valid_host || info.port == 0 {
        return Err("invalid host or port in confirmation details".into());
    }
    let valid_key_type = info
        .key_type
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '@' | '.' | '_'));
    let valid_key_data = !info.key_base64.is_empty()
        && info
            .key_base64
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
    if !valid_key_type || !valid_key_data {
        return Err("invalid host key type or key data in confirmation details".into());
    }
    let host_field = if info.port == 22 {
        info.host.clone()
    } else {
        format!("[{}]:{}", info.host, info.port)
    };
    let line = format!("{host_field} {} {}\n", info.key_type, info.key_base64);
    let path = Path::new(&info.known_hosts_path);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let needs_newline = match std::fs::read(path) {
        Ok(bytes) => !bytes.is_empty() && bytes.last() != Some(&b'\n'),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.to_string()),
    };
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| e.to_string())?;
    if needs_newline {
        file.write_all(b"\n").map_err(|e| e.to_string())?;
    }
    file.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// Show the host key prompt and read a y/N answer. Returns `false` for
/// non-interactive callers, EOF, or anything other than `y`/`yes`.
fn prompt_host_key_confirmation(
    info: &SshConfirmation,
    interactive: bool,
    input: &mut impl std::io::BufRead,
    output: &mut impl Write,
) -> std::io::Result<bool> {
    if !interactive {
        return Ok(false);
    }
    write!(
        output,
        "The authenticity of host '{}:{}' cannot be established.\n\
         Host key fingerprint is {}.\n\
         Accept this host key and add it to {}? [y/N] ",
        info.host, info.port, info.fingerprint, info.known_hosts_path
    )?;
    output.flush()?;
    let mut answer = String::new();
    if input.read_line(&mut answer)? == 0 {
        return Ok(false);
    }
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// Open a session; for `known_hosts.policy: ask` an unknown host returns
/// `ssh_host_key_confirmation_required` with host key details. On an
/// interactive TTY the CLI shows the fingerprint, asks for confirmation, writes
/// the key to known_hosts and retries the open. Non-interactive invocations
/// keep the JSON error and exit non-zero (never auto-trust).
fn run_session_open(
    client: &mut BlockingClient,
    profile_id: &str,
    background: bool,
    output: Output,
) -> Result<(), ClientError> {
    let response = match client.session_open(SessionOpenParams {
        profile_id: profile_id.to_string(),
        background,
    }) {
        Ok(result) => {
            return print_session_open(&result, output);
        }
        Err(error) => error,
    };
    if response.code != "ssh_host_key_confirmation_required" {
        return Err(response);
    }
    let Some(info) = parse_ssh_confirmation(response.extra.as_ref()) else {
        return Err(response);
    };
    let interactive = std::io::stdin().is_terminal();
    let confirmed = {
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        let stderr = std::io::stderr();
        let mut output = stderr.lock();
        prompt_host_key_confirmation(&info, interactive, &mut input, &mut output)
            .map_err(|e| ClientError::new("io_error", format!("host key prompt failed: {e}")))?
    };
    if !confirmed {
        return Err(response);
    }
    if let Err(e) = append_known_hosts(&info) {
        return Err(ClientError::new(
            "ssh_known_hosts_write_failed",
            format!("cannot update known_hosts '{}': {e}", info.known_hosts_path),
        ));
    }
    eprintln!(
        "Host key added to '{}'; retrying session open.",
        info.known_hosts_path
    );
    let retry = client.session_open(SessionOpenParams {
        profile_id: profile_id.to_string(),
        background,
    })?;
    print_session_open(&retry, output)
}

fn print_session_open(
    result: &rabby_core_client::SessionOpenResult,
    output: Output,
) -> Result<(), ClientError> {
    let value = json!({"result": "session", "data": result});
    output.emit(&value, human::render_session_open)
}

// ---------------------------------------------------------------------------
// attach: no-GUI streaming view with line input forwarding
// ---------------------------------------------------------------------------

fn render_screen(screen: &rabby_core_client::Screen, clear: bool) -> String {
    let text = screen.render_text();
    if clear {
        format!("\x1b[2J\x1b[H{text}")
    } else {
        format!("{text}\n")
    }
}

/// Upper bound on automatic full-snapshot resyncs during one `attach` run
/// (avoids tight loops against a struggling Core).
const ATTACH_MAX_RESYNC_ATTEMPTS: u32 = 3;

/// Fetch a fresh full snapshot over an independent control connection and
/// reset the attach screen. The main connection is owned by the reader thread,
/// so requesting a snapshot there would interleave frames with the event
/// stream; a separate `BlockingClient` keeps the event flow unblocked.
fn resync_attach_screen(
    socket: &str,
    session_id: &str,
    sync: &mut AttachSync,
    screen: &mut rabby_core_client::Screen,
    last_text: &mut String,
    clear: bool,
) -> Result<(), ClientError> {
    if !sync.try_resync() {
        return Err(ClientError::new(
            "attach_resync_failed",
            format!("attach resync retry budget exhausted for session '{session_id}'"),
        ));
    }
    let mut control = BlockingClient::connect(socket, ClientSource::Cli)?;
    let snapshot = match control.terminal_snapshot(session_id) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return Err(ClientError::new(
                "attach_resync_failed",
                format!(
                    "cannot resync session '{session_id}' (attempt budget {}): {}",
                    ATTACH_MAX_RESYNC_ATTEMPTS, error.message
                ),
            ));
        }
    };
    sync.on_snapshot(snapshot.seq);
    screen.apply_snapshot(&snapshot);
    let rendered = render_screen(screen, clear);
    print!("{rendered}");
    let _ = std::io::stdout().flush();
    *last_text = screen.render_text();
    Ok(())
}

fn run_attach(
    client: BlockingClient,
    socket: &str,
    args: AttachArgs,
    background: bool,
) -> Result<(), ClientError> {
    let mut client = client;
    // Determine the session: an existing session id attaches directly, any
    // other value is treated as a Profile id and opened first.
    let sessions = client.session_list()?.sessions;
    let session_id = match sessions.iter().find(|s| s.id == args.target) {
        Some(session) => session.id.clone(),
        None => {
            let opened = client.session_open(SessionOpenParams {
                profile_id: args.target.clone(),
                background,
            })?;
            opened.session_id
        }
    };
    let initial = client.session_subscribe(&session_id, 0)?;
    let mut sync = AttachSync::new(
        initial.as_ref().map(|s| s.seq).unwrap_or(0),
        ATTACH_MAX_RESYNC_ATTEMPTS,
    );
    let mut screen = rabby_core_client::Screen::new();
    let clear = std::io::stdout().is_terminal();
    let mut last_text = String::new();
    if let Some(snapshot) = &initial {
        screen.apply_snapshot(snapshot);
        let rendered = render_screen(&screen, clear);
        print!("{rendered}");
        let _ = std::io::stdout().flush();
        last_text = screen.render_text();
    }

    // Line-based stdin forwarding on a dedicated Core connection. Windows raw
    // mode is intentionally not implemented: input is forwarded line by line
    // (a CR is appended), which keeps attach usable in any terminal/pipe.
    if !args.no_input {
        let input_socket = socket.to_string();
        let input_session = session_id.clone();
        std::thread::spawn(move || {
            let Ok(mut input_client) = BlockingClient::connect(&input_socket, ClientSource::Cli)
            else {
                return;
            };
            let stdin = std::io::stdin();
            let mut line = String::new();
            loop {
                line.clear();
                match stdin.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let text = line.trim_end_matches(['\r', '\n']).to_string();
                let params = SessionInputParams {
                    session_id: input_session.clone(),
                    data: Some(text),
                    base64: None,
                    target: None,
                    append_cr: Some(true),
                };
                if input_client.session_input(params).is_err() {
                    break;
                }
            }
        });
    }

    // Declare the target session visible before handing the main connection
    // to the reader thread, so Core only pushes deltas for this session.
    client.session_set_visible(&[session_id.clone()])?;
    let conn = client.into_connection();
    let rx = spawn_message_reader(conn);
    let deadline = (args.timeout_ms > 0)
        .then(|| Instant::now() + Duration::from_millis(args.timeout_ms));
    loop {
        match recv_event(&rx, deadline)? {
            Some(Event::TerminalDelta(delta)) if delta.session_id == session_id => {
                match sync.on_delta(delta.seq) {
                    DeltaSeqDecision::Ignore => continue,
                    DeltaSeqDecision::Apply => {
                        screen.apply_delta(&delta);
                        let text = screen.render_text();
                        if text != last_text {
                            print!("{}", render_screen(&screen, clear));
                            let _ = std::io::stdout().flush();
                            last_text = text;
                        }
                    }
                    DeltaSeqDecision::Resync => {
                        eprintln!(
                            "attach: delta seq gap for session '{session_id}' (last {}, got {}); resyncing",
                            sync.last_seq(),
                            delta.seq
                        );
                        resync_attach_screen(
                            socket,
                            &session_id,
                            &mut sync,
                            &mut screen,
                            &mut last_text,
                            clear,
                        )?;
                    }
                }
            }
            Some(Event::TerminalResync {
                session_id: changed,
                latest_seq,
            }) if changed == session_id => {
                if matches!(sync.on_resync(latest_seq), ResyncEventDecision::Resync) {
                    eprintln!(
                        "attach: terminal.resync for session '{session_id}' (latest_seq {latest_seq}); resyncing"
                    );
                    resync_attach_screen(
                        socket,
                        &session_id,
                        &mut sync,
                        &mut screen,
                        &mut last_text,
                        clear,
                    )?;
                }
            }
            Some(Event::SessionStateChanged {
                session_id: changed,
                state,
            }) if changed == session_id && matches!(state, SessionState::Closed | SessionState::Failed) => {
                eprintln!("attach: session '{session_id}' is now {state:?}; detaching");
                break;
            }
            Some(Event::CoreShutdown) => break,
            Some(_) => continue,
            None => break,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// mcp: run the stdio MCP Server (never starts Core)
// ---------------------------------------------------------------------------

const GUI_ENV_VAR: &str = rabby_brand::ENV_GUI;

fn gui_exe_name() -> &'static str {
    if cfg!(windows) {
        rabby_brand::GUI_BIN_EXE
    } else {
        rabby_brand::GUI_BIN
    }
}

fn gui_binary_candidates(exe: Option<&Path>, env_override: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !out.contains(&path) {
            out.push(path);
        }
    };
    if let Some(path) = env_override {
        push(path.to_path_buf());
    }
    let name = gui_exe_name();
    if let Some(exe_path) = exe {
        if let Some(dir) = exe_path.parent() {
            let in_bin = dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case("bin"))
                .unwrap_or(false);
            if in_bin {
                if let Some(root) = dir.parent() {
                    push(root.join(name));
                }
                push(dir.join(name));
            } else {
                push(dir.join(name));
                if let Some(parent) = dir.parent() {
                    push(parent.join(name));
                }
            }
        }
    }
    if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR").map(Path::new) {
        if let Some(workspace) = manifest.parent().and_then(|p| p.parent()) {
            push(workspace.join("target").join("debug").join(name));
            push(workspace.join("target").join("release").join(name));
        }
    }
    out
}

fn resolve_gui_binary_with(exe: Option<&Path>, env_override: Option<&Path>) -> Option<PathBuf> {
    gui_binary_candidates(exe, env_override)
        .into_iter()
        .find(|path| path.is_file())
}

fn run_gui(output: Output) -> Result<(), ClientError> {
    let env_override = std::env::var_os(GUI_ENV_VAR)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let exe = std::env::current_exe().ok();
    let path = resolve_gui_binary_with(exe.as_deref(), env_override.as_deref()).ok_or_else(|| {
        ClientError::new(
            "gui_not_found",
            format!("cannot locate {} (set {GUI_ENV_VAR} to override)", gui_exe_name()),
        )
    })?;
    let mut command = std::process::Command::new(&path);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    command.spawn().map_err(|e| {
        ClientError::new(
            "gui_launch_failed",
            format!("failed to launch {}: {e}", path.display()),
        )
    })?;
    let value = json!({
        "result": "guiLaunched",
        "path": path.to_string_lossy(),
    });
    output.emit(&value, human::render_gui_launched)
}

fn locate_daemon_for_mcp() -> Result<PathBuf, ClientError> {
    let name = if cfg!(windows) {
        rabby_brand::DAEMON_BIN_EXE
    } else {
        rabby_brand::DAEMON_BIN
    };
    if let Some(path) = std::env::var_os(rabby_brand::ENV_CORE)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        if path.is_file() {
            return Ok(path);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::current_exe().map(|p| p.parent().map(Path::to_path_buf)) {
        if let Some(dir) = dir {
            candidates.push(dir.join(name));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join(name));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let mut cursor = Some(cwd.as_path());
        while let Some(dir) = cursor {
            candidates.push(dir.join("target").join("debug").join(name));
            candidates.push(dir.join("target").join("release").join(name));
            cursor = dir.parent();
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| {
            ClientError::new(
                "daemon_not_found",
                format!("cannot locate the Core executable '{name}' for MCP stdio mode"),
            )
        })
}

fn run_mcp(socket_explicit: Option<&str>, args: McpArgs, background: bool, json: bool) -> i32 {
    if !json {
        eprintln!(
            "error: `rabby mcp` runs the stdio MCP server only with explicit `--json` \
             (e.g. `rabby mcp --json [--profile <id>] [--close-on-exit]`). \
             It never starts Core."
        );
        return 1;
    }
    // Connect to the unique existing daemon through shared endpoint resolution
    // (explicit --socket / RABBY_SOCKET -> discovery file -> default socket).
    // Never launches Core.
    let socket = resolve_endpoint(socket_explicit).socket;
    let daemon = match locate_daemon_for_mcp() {
        Ok(path) => path,
        Err(error) => {
            let text = serde_json::to_string(&error.to_value()).unwrap_or_else(|_| {
                format!(
                    "{{\"code\":\"{}\",\"message\":\"{}\"}}",
                    error.code, error.message
                )
            });
            eprintln!("{text}");
            return 1;
        }
    };
    let mut command = std::process::Command::new(daemon);
    command
        .arg("--mcp-stdio")
        .arg("--socket")
        .arg(&socket);
    if let Some(profile) = args.profile {
        command.arg("--mcp-profile").arg(profile);
    }
    if args.close_on_exit {
        command.arg("--mcp-close-on-exit");
    }
    if background {
        command.arg("--mcp-background");
    }
    match command.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            let client_error = ClientError::new(
                "daemon_start_failed",
                format!("failed to launch MCP stdio helper: {error}"),
            );
            let text = serde_json::to_string(&client_error.to_value()).unwrap_or_else(|_| {
                format!(
                    "{{\"code\":\"{}\",\"message\":\"{}\"}}",
                    client_error.code, client_error.message
                )
            });
            eprintln!("{text}");
            1
        }
    }
}

// ---------------------------------------------------------------------------
// Local secret commands (OS keychain)
// ---------------------------------------------------------------------------

fn secret_error(err: &rabby_secrets::SecretsError) -> ClientError {
    match err {
        // Never echo the raw argument: it may be a mistyped secret value.
        rabby_secrets::SecretsError::InvalidFormat(_) => ClientError::new(
            "secret_invalid_format",
            "invalid secret reference, expected secret://<namespace>/<id>/<field>",
        ),
        rabby_secrets::SecretsError::NotFound(_) => ClientError::new(
            "secret_not_found",
            "secret is not configured in the OS keychain",
        ),
        rabby_secrets::SecretsError::BackendUnavailable { reference, detail } => ClientError::new(
            "secret_backend_unavailable",
            format!("OS keychain backend unavailable or inaccessible for '{reference}': {detail}"),
        ),
        rabby_secrets::SecretsError::Keychain { reference, detail } => ClientError::new(
            "secret_keychain_error",
            format!("OS keychain error for '{reference}': {detail}"),
        ),
    }
}

fn run_secret(command: &SecretCommands, output: Output) -> Result<(), ClientError> {
    let resolver = rabby_secrets::SecretResolver::default();
    match command {
        SecretCommands::Set(args) => {
            let raw = match &args.from_env {
                Some(var) => match std::env::var(var) {
                    Ok(value) => value,
                    Err(_) => {
                        return Err(ClientError::new(
                            "secret_source_missing",
                            format!("environment variable '{var}' is not set"),
                        ))
                    }
                },
                None => {
                    let mut buf = String::new();
                    std::io::stdin().read_to_string(&mut buf).map_err(|e| {
                        ClientError::new("io_error", format!("failed to read stdin: {e}"))
                    })?;
                    buf
                }
            };
            let value = raw.trim_end_matches(['\r', '\n']).to_string();
            if value.is_empty() {
                return Err(ClientError::new(
                    "secret_value_empty",
                    "no secret value provided on stdin or --from-env",
                ));
            }
            resolver.set(&args.uri, &value).map_err(|e| secret_error(&e))?;
            let value = json!({
                "result": "secretSet",
                "uri": args.uri,
                "configured": true,
            });
            output.emit(&value, human::render_secret_set)
        }
        SecretCommands::Delete { uri } => {
            resolver.delete(uri).map_err(|e| secret_error(&e))?;
            let value = json!({"result": "secretDeleted", "uri": uri});
            output.emit(&value, human::render_secret_deleted)
        }
        SecretCommands::Status { uri } => match resolver.resolve(uri) {
            Ok(_secret) => {
                // The value is intentionally dropped here; only presence is reported.
                let value = json!({"result": "secretStatus", "uri": uri, "configured": true});
                output.emit(&value, human::render_secret_status)
            }
            Err(rabby_secrets::SecretsError::NotFound(_)) => {
                let value = json!({"result": "secretStatus", "uri": uri, "configured": false});
                output.emit(&value, human::render_secret_status)
            }
            Err(e) => Err(secret_error(&e)),
        },
    }
}

/// Used by tests to assert the target parser stays the shared one.
#[allow(dead_code)]
fn cli_parse_target(raw: &str, default_session: &str) -> Result<rabby_protocol::Target, ClientError> {
    parse_target(raw, default_session)
}

#[cfg(test)]
mod tests;
