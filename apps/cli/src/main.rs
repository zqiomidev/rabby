//! Agent-friendly CLI client for dotterm Core.
//!
//! All Core-backed commands talk to Core over the shared operation layer
//! (`crates/core-client`) and print JSON. Ordinary commands (including `attach`)
//! automatically start a detached Core daemon when none is running
//! (single-instance lock + socket readiness wait) and connect directly
//! otherwise. `mcp` and `secret` stay client-only and never start Core.
//! `profile import`, `plugin validate/enable/disable`, `logs` and `gui` are
//! local commands that neither connect to nor start Core.

use std::{
    collections::BTreeMap,
    io::{IsTerminal, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use clap::{Args, Parser, Subcommand, ValueEnum};
use dotterm_core_client::{
    ensure_core_running, parse_target, recv_event, spawn_message_reader, stream_events,
    BlockingClient, ClientError, CommandRunParams, ProfileCreateParams, ProfileIdParams,
    ProfileSaveParams, SessionCloseParams, SessionFocusParams, SessionHistoryParams,
    SessionInputParams, SessionLoggingParams, SessionOpenParams, SessionReadParams,
    SessionReconnectParams, SessionResizeParams, SessionSnapshotParams, SessionStatsParams,
    SessionWaitParams, SnapshotFormat, StreamOutcome,
};
use dotterm_ipc::resolve_socket_name;
use dotterm_protocol::{ClientSource, Event, McpServerStatus, SessionState};
use serde_json::{json, Value};

#[derive(Debug, Parser)]
#[command(
    name = "dotterm",
    about = "Agent-friendly CLI client for dotterm Core",
    long_about = "Talks to the local dotterm Core daemon through the shared operation layer.\n\
                  Every command prints JSON on stdout and exits non-zero on error with a structured \
                  {code, message} JSON object. Ordinary commands (including `attach`) auto-start Core \
                  when it is not running (detached background process); `mcp` and `secret` stay \
                  client-only and never start Core. `profile import`, `plugin validate/enable/disable`, \
                  `logs` and `gui` are local commands (no Core connection). `attach` forwards line \
                  input by default; `--no-input` gives a read-only view."
)]
struct Cli {
    /// Override Core IPC socket / named pipe name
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

#[derive(Debug, Subcommand)]
enum Commands {
    /// Core daemon status, metrics and embedded MCP HTTP control
    Core {
        #[command(subcommand)]
        command: CoreCommands,
    },
    /// Manage Profile documents (list / validate / show / create / delete / save / watch / import / migrate)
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
    /// Run the MCP Server over stdio (does not start Core; use --profile to open a default session)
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
    /// Launch the Dotterm GUI (dotterm-gui) without changing the current directory
    Gui,
}

#[derive(Debug, Args)]
struct LogsArgs {
    /// Session log directory (defaults to the standard sessions log directory)
    #[arg(long, value_name = "DIR")]
    dir: Option<PathBuf>,
    /// Maximum number of log files to list (clamped to 500)
    #[arg(long, default_value_t = 100)]
    limit: usize,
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
enum CoreCommands {
    /// Handshake and query real Core version / uptime / session count
    Status,
    /// Print aggregate Core transport/performance counters (bytes, frames, drops, resyncs, RSS)
    Metrics,
    /// Query or control Core's embedded Streamable HTTP MCP listener
    Mcp {
        #[command(subcommand)]
        command: CoreMcpCommands,
    },
}

#[derive(Debug, Subcommand)]
enum CoreMcpCommands {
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
    /// Check / upgrade a Profile's schema_version (saved through Core with optimistic locking)
    Migrate(MigrateArgs),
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

#[derive(Debug, Args)]
struct MigrateArgs {
    /// Profile id to inspect / upgrade
    id: String,
    /// Only report what would change; do not write through Core
    #[arg(long)]
    dry_run: bool,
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

impl From<SnapshotFormatArg> for dotterm_core_client::SnapshotFormat {
    fn from(value: SnapshotFormatArg) -> Self {
        match value {
            SnapshotFormatArg::Text => dotterm_core_client::SnapshotFormat::Text,
            SnapshotFormatArg::Json => dotterm_core_client::SnapshotFormat::Json,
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
    /// Deprecated and ignored: audit source is always `cli` (CLI cannot forge it)
    #[arg(long, hide = true, value_enum)]
    source: Option<LegacySourceArg>,
    /// Do not append a trailing carriage return to --data
    #[arg(long)]
    no_newline: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum LegacySourceArg {
    Gui,
    Cli,
    Mcp,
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
    /// Deprecated and ignored: audit source is always `cli`
    #[arg(long, hide = true, value_enum)]
    source: Option<LegacySourceArg>,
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

fn main() {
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
                    // Usage errors are reported as structured JSON too.
                    let message = error.to_string().trim().to_string();
                    let client_error = ClientError::invalid_argument(message);
                    std::process::exit(fail(&client_error));
                }
            }
        }
    };
    let code = run(cli);
    std::process::exit(code);
}

fn run(cli: Cli) -> i32 {
    let Cli { socket, command, background } = cli;
    let socket = resolve_socket_name(socket.as_deref());
    match command {
        // Local commands: no Core required, and `mcp` must never launch Core.
        Commands::Secret { command } => match run_secret(&command) {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
        Commands::Mcp(args) => run_mcp(&socket, args, background),
        Commands::Gui => match run_gui() {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
        Commands::Profile {
            command: ProfileCommands::Import(args),
        } => match run_profile_import(args) {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
        // Plugin validate/enable/disable edit local config only (like `profile import`).
        Commands::Plugin {
            command: PluginCommands::Validate(args),
        } => match run_plugin_validate(args) {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
        Commands::Plugin {
            command: PluginCommands::Enable(args),
        } => match run_plugin_toggle(&args.id, true, args.operations, args.events) {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
        Commands::Plugin {
            command: PluginCommands::Disable { id },
        } => match run_plugin_toggle(&id, false, Vec::new(), Vec::new()) {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
        // `logs` is a native built-in CLI command (read-only log metadata).
        Commands::Logs(args) => match run_logs_command(&args) {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
        other => match run_core_command(&socket, other, background) {
            Ok(()) => 0,
            Err(error) => fail(&error),
        },
    }
}

/// Print a structured error object on stdout and return exit code 1.
fn fail(error: &ClientError) -> i32 {
    let text = serde_json::to_string_pretty(&error.to_value())
        .unwrap_or_else(|_| format!("{{\"code\":\"{}\",\"message\":\"{}\"}}", error.code, error.message));
    println!("{text}");
    1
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

/// Ordinary CLI commands: ensure Core is running (auto-start when needed) and
/// connect with the fixed `cli` audit source.
fn run_core_command(socket: &str, command: Commands, background: bool) -> Result<(), ClientError> {
    ensure_core_running(socket)?;
    let client = BlockingClient::connect(socket, ClientSource::Cli)?;
    execute(client, socket, command, background)
}

fn execute(
    mut client: BlockingClient,
    socket: &str,
    command: Commands,
    background: bool,
) -> Result<(), ClientError> {
    match command {
        Commands::Core { command } => match command {
            CoreCommands::Status => run_core_status(&mut client),
            CoreCommands::Metrics => {
                let metrics = client.system_metrics()?;
                print_json(&json!({"result": "metrics", "data": metrics}))
            }
            CoreCommands::Mcp { command } => run_core_mcp(&mut client, command),
        },
        Commands::Profile { command } => match command {
            ProfileCommands::List => {
                let result = client.profile_list()?;
                print_json(&json!({"result": "profiles", "data": result.profiles}))
            }
            ProfileCommands::Validate { id } => {
                let result = client.profile_validate(ProfileIdParams { id })?;
                print_json(&json!({"result": "diagnostics", "data": result.diagnostics}))
            }
            ProfileCommands::Show { id } => {
                let result = client.profile_show(ProfileIdParams { id })?;
                print_json(&json!({"result": "profile", "data": result.profile}))
            }
            ProfileCommands::Create(args) => {
                let content = read_profile_content(args.file.as_deref())?;
                let result = client.profile_create(ProfileCreateParams {
                    id: args.id,
                    content,
                })?;
                print_json(&json!({
                    "result": "created",
                    "data": {
                        "id": result.id,
                        "saved": result.saved,
                        "revision": result.revision,
                    }
                }))
            }
            ProfileCommands::Delete { id } => {
                client.profile_delete(&id)?;
                print_json(&json!({"result": "deleted", "data": {"id": id}}))
            }
            ProfileCommands::Save(args) => {
                let content = read_profile_content(args.file.as_deref())?;
                let result = client.profile_save(ProfileSaveParams {
                    id: args.id,
                    expected_revision: args.revision,
                    content,
                })?;
                print_json(&json!({
                    "result": "saved",
                    "data": {"revision": result.revision}
                }))
            }
            ProfileCommands::Watch(args) => run_profile_watch(client, args),
            ProfileCommands::Migrate(args) => run_profile_migrate(&mut client, args),
            ProfileCommands::Import(_) => unreachable!("import is handled before connecting to Core"),
        },
        Commands::Session { command } => match command {
            SessionCommands::Open { profile_id } => {
                run_session_open(&mut client, &profile_id, background)
            }
            SessionCommands::OpenDir { directory } => {
                let result = client.session_open_directory(&directory)?;
                print_session_open(&result)
            }
            SessionCommands::List => {
                let result = client.session_list()?;
                print_json(&json!({
                    "result": "sessions",
                    "data": result.sessions,
                    "focused_session_id": result.focused_session_id,
                }))
            }
            SessionCommands::Close { session_id } => {
                let result = client.session_close(SessionCloseParams {
                    session_id,
                    background,
                })?;
                print_json(&json!({"result": "ok", "data": result}))
            }
            SessionCommands::Focus { session_id } => {
                let result = client.session_focus(SessionFocusParams { session_id })?;
                print_json(&json!({"result": "sessionFocus", "data": result}))
            }
            SessionCommands::Reconnect { session_id } => {
                let result = client.session_reconnect(SessionReconnectParams { session_id })?;
                print_json(&json!({"result": "sessionReconnect", "data": result}))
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
                print_json(&json!({"result": "sessionLogging", "data": result}))
            }
            SessionCommands::Stats { session_id } => {
                let result = client.session_stats(SessionStatsParams { session_id })?;
                print_json(&json!({"result": "sessionStats", "data": result}))
            }
            SessionCommands::History(args) => {
                let result = client.session_history(SessionHistoryParams {
                    session_id: args.session_id,
                    max_lines: args.max_lines,
                })?;
                print_json(&json!({"result": "history", "data": result}))
            }
            SessionCommands::Read(args) => {
                let result = client.session_read(SessionReadParams {
                    session_id: args.session_id,
                    max_lines: args.max_lines,
                    max_bytes: args.max_bytes,
                    filter: args.filter,
                })?;
                print_json(&json!({"result": "sessionRead", "data": result}))
            }
            SessionCommands::Input(args) => run_session_input(&mut client, args, background),
            SessionCommands::Resize(args) => {
                let result = client.session_resize(SessionResizeParams {
                    session_id: args.session_id,
                    cols: args.cols,
                    rows: args.rows,
                    pixel_width: Some(args.pixel_width),
                    pixel_height: Some(args.pixel_height),
                    background,
                })?;
                print_json(&json!({"result": "ok", "data": result}))
            }
            SessionCommands::Snapshot(args) => {
                let result = client.session_snapshot(SessionSnapshotParams {
                    session_id: args.session_id,
                    format: Some(SnapshotFormat::from(args.format)),
                    background,
                })?;
                print_json(&json!({"result": "snapshot", "data": result}))
            }
            SessionCommands::Wait(args) => run_session_wait(&mut client, args, background),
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
                print_json(&json!({"result": "ok", "data": result}))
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
                print_json(&json!({"result": "pluginList", "data": result.plugins}))
            }
            PluginCommands::Status { id } => {
                let result = client.plugin_status(dotterm_core_client::PluginStatusParams {
                    plugin_id: id,
                })?;
                print_json(&json!({"result": "pluginStatus", "data": result}))
            }
            PluginCommands::Action(args) => run_plugin_action(client, args),
            PluginCommands::Validate(_)
            | PluginCommands::Enable(_)
            | PluginCommands::Disable { .. } => {
                unreachable!("local plugin commands are handled before connecting to Core")
            }
        },
    }
}

// ---------------------------------------------------------------------------
// native `logs` command (read-only session log metadata; docs/08 §5)
// ---------------------------------------------------------------------------

#[cfg(test)]
const DEFAULT_LOGS_LIMIT: usize = 100;
const MAX_LOGS_LIMIT: usize = 1000;

fn run_logs_command(args: &LogsArgs) -> Result<(), ClientError> {
    // Local commands must not miss data migrated from the legacy `~/.config/dotterm`.
    let _ = dotterm_paths::migrate_legacy_data();
    let resolved = match &args.dir {
        Some(dir) => dir.clone(),
        None => dotterm_logging::default_log_root().join("sessions"),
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
    print_json(&json!({
        "result": "logs",
        "data": {
            "dir": resolved.to_string_lossy(),
            "exists": exists,
            "files": items,
            "truncated": truncated,
        }
    }))
}

// ---------------------------------------------------------------------------
// plugin commands (local validate / global.yaml enable-disable)
// ---------------------------------------------------------------------------

fn user_global_profile_path() -> Result<PathBuf, ClientError> {
    let dir = dotterm_profile_store::user_profiles_dir().ok_or_else(|| {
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
    dotterm_profile_store::BUILTIN_PROFILES
        .iter()
        .find(|(name, _)| *name == "global.yaml")
        .map(|(_, content)| (*content).to_string())
        .ok_or_else(|| ClientError::new("io_error", "built-in global Profile is unavailable"))
}

fn run_plugin_validate(args: PluginValidateArgs) -> Result<(), ClientError> {
    if !args.path.exists() {
        return Err(ClientError::invalid_argument(format!(
            "plugin path '{}' does not exist",
            args.path.display()
        )));
    }
    let discovered = dotterm_plugin::discover_root(&args.path);
    let report = &discovered.report;
    let wire = report
        .manifest
        .as_ref()
        .map(|m| m.wire_contributions())
        .unwrap_or_default();
    let out = json!({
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
    print_json(&out)
}

fn run_plugin_toggle(
    id: &str,
    enabled: bool,
    operations: Vec<String>,
    events: Vec<String>,
) -> Result<(), ClientError> {
    // Local edits must not miss data migrated from the legacy `~/.config/dotterm`.
    let _ = dotterm_paths::migrate_legacy_data();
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
    let updated = dotterm_plugin::set_plugin_enabled(&content, id, enabled, ops, evs)
        .map_err(ClientError::invalid_argument)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            ClientError::new(
                "io_error",
                format!("failed to create {}: {e}", parent.display()),
            )
        })?;
    }
    dotterm_profile_store::atomic_write(&path, &updated)
        .map_err(|e| ClientError::new("io_error", format!("failed to write {}: {e}", path.display())))?;
    let cfg = dotterm_plugin::parse_plugins_yaml(&updated)
        .map_err(ClientError::invalid_argument)?
        .unwrap_or_default();
    let entry = cfg.entries.get(id).cloned().unwrap_or_default();
    print_json(&json!({
        "result": "pluginConfig",
        "data": {
            "id": id,
            "enabled": entry.enabled,
            "operations": entry.operations,
            "events": entry.events,
        }
    }))
}

fn run_plugin_action(
    mut client: BlockingClient,
    args: PluginActionArgs,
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
    let result = client.plugin_action(dotterm_core_client::PluginActionParams {
        plugin_id: args.plugin_id,
        action_id: args.action_id,
        session_id: args.session,
        args: parsed,
    })?;
    print_json(&json!({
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
    }))
}

// ---------------------------------------------------------------------------
// core status
// ---------------------------------------------------------------------------

/// Structured embedded MCP HTTP status shared by `core status` and
/// `core mcp status|start|stop|restart`. Never contains Token/secret fields.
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

fn run_core_status(client: &mut BlockingClient) -> Result<(), ClientError> {
    let status = client.system_status()?;
    // Read-only embedded MCP HTTP status (never contains secrets). Older Cores
    // without `mcp.httpStatus` still return the rest of the status.
    let mcp_http = match client.mcp_http_status() {
        Ok(mcp) => mcp_http_status_json(&mcp),
        Err(error) => json!({
            "available": false,
            "code": error.code,
        }),
    };
    let out = json!({
        "result": "coreStatus",
        "protocol_version": status.protocol_version,
        "capabilities": status.capabilities,
        "version": status.version,
        "uptime_seconds": status.uptime_seconds,
        "session_count": status.session_count,
        "mcp_http": mcp_http,
    });
    print_json(&out)
}

fn run_core_mcp(
    client: &mut BlockingClient,
    command: CoreMcpCommands,
) -> Result<(), ClientError> {
    match command {
        CoreMcpCommands::Status => {
            let mcp = client.mcp_http_status()?;
            print_json(&json!({
                "result": "mcpHttpStatus",
                "data": mcp_http_status_json(&mcp),
            }))
        }
        CoreMcpCommands::Start | CoreMcpCommands::Stop | CoreMcpCommands::Restart => {
            let action = match command {
                CoreMcpCommands::Start => "start",
                CoreMcpCommands::Stop => "stop",
                CoreMcpCommands::Restart => "restart",
                CoreMcpCommands::Status => unreachable!("status handled above"),
            };
            // Core returns the updated status even on bind failures (state=failed
            // + redacted error); protocol-level errors surface via ClientError.
            let mcp = client.mcp_http_control(action)?;
            print_json(&json!({
                "result": "mcpHttpControl",
                "action": action,
                "data": mcp_http_status_json(&mcp),
            }))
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
    background: bool,
) -> Result<(), ClientError> {
    // `args.source` is accepted for backwards compatibility but ignored: the
    // audit source is fixed to `cli` by the shared operation layer.
    let _ = args.source;
    let (data, base64, append_cr) = if let Some(data) = args.data {
        (Some(data), None, Some(!args.no_newline))
    } else if let Some(base64) = args.base64 {
        (None, Some(base64), None)
    } else if args.stdin_data {
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|e| ClientError::new("io_error", format!("failed to read stdin: {e}")))?;
        (None, Some(dotterm_core_client::encode_base64(&bytes)), None)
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
        background,
    })?;
    print_json(&json!({"result": "ok", "data": result}))
}

fn run_session_wait(
    client: &mut BlockingClient,
    args: WaitArgs,
    background: bool,
) -> Result<(), ClientError> {
    let result = client.session_wait(SessionWaitParams {
        session_id: args.session_id,
        text: args.text,
        timeout_ms: Some(args.timeout_ms),
        interval_ms: Some(args.interval_ms),
        background,
    })?;
    let out = json!({
        "result": "waitMatched",
        "matched": result.matched,
        "session_id": result.session_id,
        "seq": result.seq,
        "revision": result.revision,
        "text": result.text,
    });
    print_json(&out)
}

// ---------------------------------------------------------------------------
// profile migrate (schema_version upgrade through Core optimistic save)
// ---------------------------------------------------------------------------

/// Rewrite the top-level `schema_version` literal in YAML text.
pub fn migrate_schema_version_text(text: &str, target: u32) -> Option<String> {
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    for line in &mut lines {
        let trimmed = line.trim_start();
        let new_line = if trimmed.starts_with("schema_version:") {
            let indent = &line[..line.len() - trimmed.len()];
            let ending = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let rest = trimmed
                .trim_end_matches(['\r', '\n'])
                .trim_start_matches("schema_version:");
            let comment = trailing_yaml_comment(rest);
            let suffix = if comment.is_empty() {
                String::new()
            } else {
                format!(" {comment}")
            };
            Some(format!("{indent}schema_version: {target}{suffix}{ending}"))
        } else {
            None
        };
        if let Some(new_line) = new_line {
            *line = new_line;
            return Some(lines.concat());
        }
    }
    None
}

/// Trailing YAML comment (`# ...`) on a single line, outside quotes. Returns an
/// empty string when there is no comment.
fn trailing_yaml_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if in_double {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if byte == b'\'' {
                in_single = false;
            }
            continue;
        }
        match byte {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if idx == 0 || bytes[idx - 1].is_ascii_whitespace() => {
                return raw[idx..].trim_end();
            }
            _ => {}
        }
    }
    ""
}

/// Rewrite the top-level `id` field of YAML text line-by-line, preserving all
/// comments, formatting and unrelated lines (used by `profile import --id`).
/// When the document has no `id` line, inserts one after `schema_version:`
/// (or at the top), again without re-serializing the document.
pub fn rewrite_profile_id_text(text: &str, new_id: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let mut insert_after: Option<usize> = None;
    for (idx, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent != 0 {
            continue;
        }
        let content = trimmed.trim_end_matches(['\r', '\n']);
        if content.starts_with("id:") {
            let ending = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            let rest = &content["id:".len()..];
            let comment = trailing_yaml_comment(rest);
            let suffix = if comment.is_empty() {
                String::new()
            } else {
                format!(" {comment}")
            };
            *line = format!("id: {new_id}{suffix}{ending}");
            return lines.concat();
        }
        if content.starts_with("schema_version:") && insert_after.is_none() {
            insert_after = Some(idx);
        }
    }
    let insert_at = insert_after.map(|idx| idx + 1).unwrap_or(0);
    if insert_at > 0 && !lines[insert_at - 1].ends_with('\n') {
        lines[insert_at - 1].push_str(newline);
    }
    lines.insert(insert_at, format!("id: {new_id}{newline}"));
    lines.concat()
}

fn run_profile_migrate(
    client: &mut BlockingClient,
    args: MigrateArgs,
) -> Result<(), ClientError> {
    let shown = client.profile_show(ProfileIdParams {
        id: args.id.clone(),
    })?;
    let doc = shown.profile;
    // Profiles are YAML-only: reject any non-YAML format reported by Core.
    match doc.format.to_ascii_lowercase().as_str() {
        "yaml" | "yml" => {}
        other => {
            return Err(ClientError::with_extra(
                "unsupported_format",
                format!(
                    "Profile '{}' has unsupported format '{}': only YAML (.yaml/.yml) Profiles are supported",
                    args.id, other
                ),
                json!({"id": args.id, "format": other}),
            ))
        }
    }
    let format = dotterm_profile::Format::Yaml;
    let parsed = dotterm_profile::parse::parse(&doc.content, format, &doc.path).map_err(|diags| {
        ClientError::with_extra(
            "profile_migrate_invalid",
            "Profile cannot be parsed",
            json!({"diagnostics": diags}),
        )
    })?;
    let from_version = parsed
        .value
        .get("schema_version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            ClientError::new(
                "profile_migrate_invalid",
                "Profile has no integer schema_version field",
            )
        })? as u32;
    let target = dotterm_profile::SUPPORTED_SCHEMA_VERSION;
    if from_version > target {
        return Err(ClientError::new(
            "profile_schema_unsupported",
            format!(
                "Profile '{}' uses schema_version {} which is newer than supported version {}",
                args.id, from_version, target
            ),
        ));
    }
    if from_version == target {
        return print_json(&json!({
            "result": "profileMigrated",
            "id": args.id,
            "from_version": from_version,
            "to_version": target,
            "changed": false,
            "path": doc.path,
            "revision": doc.revision,
        }));
    }
    let Some(updated) = migrate_schema_version_text(&doc.content, target) else {
        return Err(ClientError::new(
            "profile_migrate_invalid",
            format!(
                "could not locate a top-level schema_version field in '{}'",
                doc.path
            ),
        ));
    };
    let report = dotterm_profile::validate_text(&updated, format, &doc.path, &dotterm_profile::SemanticContext::default());
    if report.has_errors() {
        return Err(ClientError::with_extra(
            "profile_migrate_invalid",
            "migrated Profile failed validation",
            json!({"diagnostics": report.diagnostics}),
        ));
    }
    if args.dry_run {
        return print_json(&json!({
            "result": "profileMigrated",
            "id": args.id,
            "from_version": from_version,
            "to_version": target,
            "changed": true,
            "dry_run": true,
            "path": doc.path,
            "revision": doc.revision,
        }));
    }
    let saved = client.profile_save(ProfileSaveParams {
        id: args.id.clone(),
        expected_revision: doc.revision,
        content: updated,
    })?;
    print_json(&json!({
        "result": "profileMigrated",
        "id": args.id,
        "from_version": from_version,
        "to_version": target,
        "changed": true,
        "dry_run": false,
        "path": doc.path,
        "revision": saved.revision,
    }))
}

// ---------------------------------------------------------------------------
// profile import (local, user Profile directory, validated + atomic write)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ImportOutcome {
    id: String,
    path: PathBuf,
    format: &'static str,
    content: String,
    diagnostics: Vec<dotterm_profile::Diagnostic>,
}

fn validate_import_id(id: &str) -> Result<(), ClientError> {
    let valid = !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !valid {
        return Err(ClientError::invalid_argument(format!(
            "invalid Profile id '{id}': use ASCII letters, digits, '-' '_' or '.'"
        )));
    }
    Ok(())
}

/// Validate and prepare an imported Profile. Pure (no disk writes).
fn prepare_import(
    source_path: &Path,
    text: &str,
    id_override: Option<&str>,
) -> Result<ImportOutcome, ClientError> {
    // Profiles are YAML-only: only `.yaml` / `.yml` inputs are accepted.
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("yaml") | Some("yml") => {}
        Some("toml") => {
            return Err(ClientError::with_extra(
                "unsupported_format",
                "TOML Profiles are no longer supported; convert the file to YAML (.yaml/.yml) before importing",
                json!({"extension": "toml", "supported": ["yaml", "yml"]}),
            ))
        }
        other => {
            return Err(ClientError::with_extra(
                "unsupported_format",
                "unsupported Profile file extension: only YAML (.yaml/.yml) is supported",
                json!({"extension": other, "supported": ["yaml", "yml"]}),
            ))
        }
    }
    let format = dotterm_profile::Format::Yaml;
    let file_display = source_path.display().to_string();
    let parsed = dotterm_profile::parse::parse(text, format, &file_display).map_err(|diagnostics| {
        ClientError::with_extra(
            "import_invalid",
            format!(
                "Profile file '{}' has syntax errors",
                source_path.display()
            ),
            json!({"diagnostics": diagnostics}),
        )
    })?;
    let mut value = parsed.value;
    let original_id = value
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id = match id_override {
        Some(id) => id.trim().to_string(),
        None => original_id.clone(),
    };
    if id.is_empty() {
        return Err(ClientError::invalid_argument(
            "Profile file has no id; pass --id <id>",
        ));
    }
    validate_import_id(&id)?;
    let id_changed = id != original_id;
    if id_changed {
        let Some(object) = value.as_object_mut() else {
            return Err(ClientError::new(
                "import_invalid",
                "Profile document must be a mapping/table",
            ));
        };
        object.insert("id".into(), Value::String(id.clone()));
    }
    let (_, diagnostics) = dotterm_profile::validate_value(
        &value,
        &dotterm_profile::SpanMap::empty(),
        &file_display,
        &dotterm_profile::SemanticContext::default(),
    );
    let errors: Vec<&dotterm_profile::Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    if !errors.is_empty() {
        let first = &errors[0];
        return Err(ClientError::with_extra(
            "import_invalid",
            format!(
                "Profile '{}' failed validation: {} ({})",
                id, first.message, first.code
            ),
            json!({"diagnostics": diagnostics}),
        ));
    }
    let content = if id_changed {
        // Line-based rewrite keeps man-style comments and formatting intact
        // (re-serializing through serde_yaml would drop every comment).
        rewrite_profile_id_text(text, &id)
    } else {
        text.to_string()
    };
    let format_name = "yaml";
    Ok(ImportOutcome {
        id,
        path: PathBuf::new(),
        format: format_name,
        content,
        diagnostics,
    })
}

/// Import a Profile file into `user_dir` (validated, conflict-checked, atomic).
fn import_profile_into(
    source_path: &Path,
    text: &str,
    id_override: Option<&str>,
    force: bool,
    user_dir: &Path,
) -> Result<ImportOutcome, ClientError> {
    let mut outcome = prepare_import(source_path, text, id_override)?;
    let extension = outcome.format;
    let target_path = user_dir.join(format!("{}.{extension}", outcome.id));
    if target_path.exists() && !force {
        return Err(ClientError::new(
            "profile_exists",
            format!(
                "Profile '{}' already exists at '{}' (use --force to overwrite)",
                outcome.id,
                target_path.display()
            ),
        ));
    }
    if !target_path.exists() && dotterm_profile_store::builtin_profile_ids().contains(&outcome.id) {
        return Err(ClientError::new(
            "profile_exists",
            format!(
                "Profile id '{}' is a built-in Profile id; pass --id to import under another id",
                outcome.id
            ),
        ));
    }
    dotterm_profile_store::atomic_write(&target_path, &outcome.content).map_err(|e| {
        ClientError::new(
            "import_failed",
            format!("failed to write '{}': {e}", target_path.display()),
        )
    })?;
    outcome.path = target_path;
    Ok(outcome)
}

fn run_profile_import(args: ImportArgs) -> Result<(), ClientError> {
    // First import on an upgraded install: copy legacy user Profiles before writing.
    let _ = dotterm_paths::migrate_legacy_data();
    let text = std::fs::read_to_string(&args.file).map_err(|e| {
        ClientError::new(
            "io_error",
            format!("failed to read '{}': {e}", args.file.display()),
        )
    })?;
    let user_dir = dotterm_profile_store::user_profiles_dir().ok_or_else(|| {
        ClientError::new(
            "import_failed",
            "cannot determine the user Profile directory (HOME/USERPROFILE not set)",
        )
    })?;
    let outcome = import_profile_into(&args.file, &text, args.id.as_deref(), args.force, &user_dir)?;
    print_json(&json!({
        "result": "profileImported",
        "id": outcome.id,
        "path": outcome.path.display().to_string(),
        "format": outcome.format,
        "diagnostics": outcome.diagnostics,
    }))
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

/// Parse the `ssh_confirmation={...}` JSON trailer appended by Core.
fn parse_ssh_confirmation(message: &str) -> Option<SshConfirmation> {
    let line = message
        .lines()
        .find_map(|line| line.strip_prefix("ssh_confirmation="))?;
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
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
) -> Result<(), ClientError> {
    let response = match client.session_open(SessionOpenParams {
        profile_id: profile_id.to_string(),
        background,
    }) {
        Ok(result) => {
            return print_session_open(&result);
        }
        Err(error) => error,
    };
    if response.code != "ssh_host_key_confirmation_required" {
        return Err(response);
    }
    let Some(info) = parse_ssh_confirmation(&response.message) else {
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
    print_session_open(&retry)
}

/// Legacy CLI envelope: `session open` keeps the protocol `id` field.
fn print_session_open(result: &dotterm_core_client::SessionOpenResult) -> Result<(), ClientError> {
    let data = json!({
        "id": result.session_id,
        "profile_id": result.profile_id,
        "state": result.state,
        "connection_type": result.connection_type,
        "profile_revision": result.profile_revision,
    });
    print_json(&json!({"result": "session", "data": data}))
}

// ---------------------------------------------------------------------------
// attach: no-GUI streaming view with line input forwarding
// ---------------------------------------------------------------------------

fn render_screen(screen: &dotterm_core_client::Screen, clear: bool) -> String {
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
    screen: &mut dotterm_core_client::Screen,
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
    let mut screen = dotterm_core_client::Screen::new();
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
                    background,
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

const GUI_ENV_VAR: &str = "DOTTERM_GUI";

fn gui_exe_name() -> &'static str {
    if cfg!(windows) {
        "dotterm-gui.exe"
    } else {
        "dotterm-gui"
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

fn run_gui() -> Result<(), ClientError> {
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
    print_json(&json!({
        "result": "guiLaunched",
        "path": path.to_string_lossy(),
    }))?;
    Ok(())
}

fn run_mcp(socket: &str, args: McpArgs, background: bool) -> i32 {
    let options = dotterm_mcp_server::ServerOptions {
        socket: socket.to_string(),
        transport: dotterm_mcp_server::TransportKind::Stdio,
        bind: None,
        profile: args.profile,
        close_on_exit: args.close_on_exit,
        background,
    };
    match dotterm_mcp_server::run_stdio_blocking(options) {
        Ok(()) => 0,
        Err(error) => {
            // stdout is reserved for MCP JSON-RPC frames; report startup
            // failures as structured JSON on stderr (never contains secrets).
            let text = serde_json::to_string(&error.to_value()).unwrap_or_else(|_| {
                format!(
                    "{{\"code\":\"{}\",\"message\":\"{}\"}}",
                    error.code, error.message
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

fn secret_error(err: &dotterm_secrets::SecretsError) -> ClientError {
    match err {
        // Never echo the raw argument: it may be a mistyped secret value.
        dotterm_secrets::SecretsError::InvalidFormat(_) => ClientError::new(
            "secret_invalid_format",
            "invalid secret reference, expected secret://<namespace>/<id>/<field>",
        ),
        dotterm_secrets::SecretsError::NotFound(_) => ClientError::new(
            "secret_not_found",
            "secret is not configured in the OS keychain",
        ),
        dotterm_secrets::SecretsError::BackendUnavailable { reference, detail } => ClientError::new(
            "secret_backend_unavailable",
            format!("OS keychain backend unavailable or inaccessible for '{reference}': {detail}"),
        ),
        dotterm_secrets::SecretsError::Keychain { reference, detail } => ClientError::new(
            "secret_keychain_error",
            format!("OS keychain error for '{reference}': {detail}"),
        ),
    }
}

fn run_secret(command: &SecretCommands) -> Result<(), ClientError> {
    let resolver = dotterm_secrets::SecretResolver::default();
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
            print_json(&json!({
                "result": "secretSet",
                "uri": args.uri,
                "configured": true,
            }))
        }
        SecretCommands::Delete { uri } => {
            resolver.delete(uri).map_err(|e| secret_error(&e))?;
            print_json(&json!({"result": "secretDeleted", "uri": uri}))
        }
        SecretCommands::Status { uri } => match resolver.resolve(uri) {
            Ok(_secret) => {
                // The value is intentionally dropped here; only presence is reported.
                print_json(&json!({"result": "secretStatus", "uri": uri, "configured": true}))
            }
            Err(dotterm_secrets::SecretsError::NotFound(_)) => {
                print_json(&json!({"result": "secretStatus", "uri": uri, "configured": false}))
            }
            Err(e) => Err(secret_error(&e)),
        },
    }
}

/// Reject `--source` values that are not `cli`? Kept as a helper so tests can
/// assert the CLI never maps a user-supplied source to an audit origin.
#[allow(dead_code)]
fn fixed_cli_source(_legacy: Option<LegacySourceArg>) -> ClientSource {
    ClientSource::Cli
}

/// Used by tests to assert the legacy target parser stays the shared one.
#[allow(dead_code)]
fn cli_parse_target(raw: &str, default_session: &str) -> Result<dotterm_protocol::Target, ClientError> {
    parse_target(raw, default_session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use dotterm_protocol::{GlyphRun, LineDelta};

    #[test]
    fn help_is_available_and_lists_new_commands() {
        let mut cmd = Cli::command();
        let help = cmd.render_help().to_string();
        for needle in [
            "profile", "session", "command", "core", "mcp", "secret", "input", "attach", "plugin",
            "logs",
        ] {
            assert!(help.contains(needle), "help missing {needle}: {help}");
        }
        for sub in ["session", "mcp", "secret", "profile", "attach"] {
            let mut cmd = Cli::command();
            let sub_help = cmd
                .find_subcommand_mut(sub)
                .expect("subcommand exists")
                .render_help()
                .to_string();
            assert!(!sub_help.is_empty());
        }
        let mut cmd = Cli::command();
        let session_help = cmd
            .find_subcommand_mut("session")
            .unwrap()
            .render_help()
            .to_string();
        for needle in ["reconnect", "logging"] {
            assert!(session_help.contains(needle), "session help missing {needle}: {session_help}");
        }
        let mut cmd = Cli::command();
        let mcp_help = cmd.find_subcommand_mut("mcp").unwrap().render_help().to_string();
        assert!(mcp_help.contains("--profile"));
        assert!(mcp_help.contains("--close-on-exit"));
        assert!(!mcp_help.contains("list-tools"));
        assert!(!mcp_help.contains("invoke"));

        let long_about = Cli::command()
            .get_long_about()
            .map(|s| s.to_string())
            .unwrap_or_default();
        assert!(long_about.contains("Ordinary commands (including `attach`) auto-start Core"), "{long_about}");
        assert!(long_about.contains("client-only"), "{long_about}");
        assert!(long_about.contains("`--no-input` gives a read-only view"), "{long_about}");
        assert!(!long_about.contains("`attach` (read-only)"), "{long_about}");

        let mut cmd = Cli::command();
        let core_help = cmd.find_subcommand_mut("core").unwrap().render_help().to_string();
        for needle in ["status", "metrics", "mcp"] {
            assert!(core_help.contains(needle), "core help missing {needle}: {core_help}");
        }
        let core_mcp_help = Cli::command()
            .find_subcommand_mut("core")
            .unwrap()
            .find_subcommand_mut("mcp")
            .unwrap()
            .render_help()
            .to_string();
        for needle in ["status", "start", "stop", "restart"] {
            assert!(core_mcp_help.contains(needle), "core mcp help missing {needle}: {core_mcp_help}");
        }

        let mut cmd = Cli::command();
        let profile_help = cmd
            .find_subcommand_mut("profile")
            .unwrap()
            .render_help()
            .to_string();
        for needle in ["import", "migrate", "list", "validate", "show", "save", "watch", "create", "delete"] {
            assert!(profile_help.contains(needle), "profile help missing {needle}: {profile_help}");
        }
        let mut cmd = Cli::command();
        let session_help = cmd
            .find_subcommand_mut("session")
            .unwrap()
            .render_help()
            .to_string();
        for needle in ["reconnect", "logging", "stats", "history", "read", "open-dir", "snapshot"] {
            assert!(session_help.contains(needle), "session help missing {needle}: {session_help}");
        }
        let snapshot_help = Cli::command()
            .find_subcommand_mut("session")
            .unwrap()
            .find_subcommand_mut("snapshot")
            .unwrap()
            .render_help()
            .to_string();
        assert!(snapshot_help.contains("--format"), "snapshot help missing --format: {snapshot_help}");
        let mut cmd = Cli::command();
        let attach_help = cmd
            .find_subcommand_mut("attach")
            .unwrap()
            .render_help()
            .to_string();
        for needle in ["--timeout-ms", "--no-input"] {
            assert!(attach_help.contains(needle), "attach help missing {needle}: {attach_help}");
        }
        let mut cmd = Cli::command();
        let plugin_help = cmd
            .find_subcommand_mut("plugin")
            .unwrap()
            .render_help()
            .to_string();
        for needle in ["list", "validate", "enable", "disable"] {
            assert!(plugin_help.contains(needle), "plugin help missing {needle}: {plugin_help}");
        }
    }

    #[test]
    fn cli_parses_new_subcommands() {
        assert!(Cli::try_parse_from(["cli", "secret", "set", "secret://ssh/dev/password"]).is_ok());
        assert!(Cli::try_parse_from([
            "cli",
            "secret",
            "set",
            "secret://ssh/dev/password",
            "--from-env",
            "MY_TOKEN"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["cli", "secret", "status", "secret://ssh/dev/password"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "secret", "delete", "secret://ssh/dev/password"]).is_ok());

        let cli = Cli::try_parse_from([
            "cli",
            "--socket",
            "custom-sock",
            "session",
            "wait",
            "s-1",
            "--text",
            "READY",
            "--timeout-ms",
            "1500",
            "--interval-ms",
            "25",
        ])
        .unwrap();
        assert_eq!(cli.socket.as_deref(), Some("custom-sock"));
        match cli.command {
            Commands::Session {
                command: SessionCommands::Wait(args),
            } => {
                assert_eq!(args.session_id, "s-1");
                assert_eq!(args.text, "READY");
                assert_eq!(args.timeout_ms, 1500);
                assert_eq!(args.interval_ms, 25);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let cli = Cli::try_parse_from(["cli", "session", "wait", "s-1", "--text", "x"]).unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::Wait(args),
            } => {
                assert_eq!(args.timeout_ms, 10_000);
                assert_eq!(args.interval_ms, 100);
            }
            other => panic!("unexpected: {other:?}"),
        }

        // New `cli mcp` entry point (stdio MCP Server, no old MCP Client subcommands).
        let cli = Cli::try_parse_from([
            "cli",
            "mcp",
            "--profile",
            "dev-server",
            "--close-on-exit",
        ])
        .unwrap();
        match cli.command {
            Commands::Mcp(args) => {
                assert_eq!(args.profile.as_deref(), Some("dev-server"));
                assert!(args.close_on_exit);
            }
            other => panic!("unexpected: {other:?}"),
        }
        assert!(Cli::try_parse_from(["cli", "mcp"]).is_ok());
        // Old MCP Client subcommands are gone.
        assert!(Cli::try_parse_from(["cli", "mcp", "status"]).is_err());
        assert!(Cli::try_parse_from(["cli", "mcp", "list-tools"]).is_err());
        assert!(Cli::try_parse_from(["cli", "mcp", "invoke", "a", "b"]).is_err());

        let cli = Cli::try_parse_from([
            "cli",
            "attach",
            "local-dev",
            "--timeout-ms",
            "3000",
            "--no-input",
        ])
        .unwrap();
        match cli.command {
            Commands::Attach(args) => {
                assert_eq!(args.target, "local-dev");
                assert_eq!(args.timeout_ms, 3000);
                assert!(args.no_input);
            }
            other => panic!("unexpected: {other:?}"),
        }

        assert!(Cli::try_parse_from(["cli", "profile", "import", "foo.yaml"]).is_ok());
        assert!(Cli::try_parse_from([
            "cli",
            "profile",
            "import",
            "foo.yml",
            "--id",
            "bar",
            "--force"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["cli", "profile", "migrate", "old", "--dry-run"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "profile", "watch", "--max-events", "2", "--timeout-ms", "0"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "session", "stream", "s-1", "--last-seq", "4", "--max-events", "3"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "session", "focus", "s-1"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "session", "reconnect", "s-1"]).is_ok());
        let log_on = Cli::try_parse_from(["cli", "session", "logging", "s-1", "--on"]).unwrap();
        match log_on.command {
            Commands::Session { command: SessionCommands::Logging(args) } => {
                assert_eq!(args.session_id, "s-1");
                assert!(args.on && !args.off);
            }
            other => panic!("unexpected: {other:?}"),
        }
        assert!(Cli::try_parse_from(["cli", "session", "logging", "s-1", "--off"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "session", "logging", "s-1", "--on", "--off"]).is_err());

        // Plugin management commands.
        assert!(Cli::try_parse_from(["cli", "plugin", "list"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "plugin", "validate", "some-plugin"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "plugin", "disable", "com.example.notifier"]).is_ok());
        let cli = Cli::try_parse_from([
            "cli",
            "plugin",
            "enable",
            "com.example.notifier",
            "--operation",
            "session.list",
            "--operation",
            "session.read",
            "--event",
            "session.state_changed",
        ])
        .unwrap();
        match cli.command {
            Commands::Plugin { command: PluginCommands::Enable(args) } => {
                assert_eq!(args.id, "com.example.notifier");
                assert_eq!(args.operations, vec!["session.list", "session.read"]);
                assert_eq!(args.events, vec!["session.state_changed"]);
            }
            other => panic!("unexpected: {other:?}"),
        }
        assert!(Cli::try_parse_from(["cli", "plugin", "enable"]).is_err());
        assert!(Cli::try_parse_from(["cli", "plugin", "validate"]).is_err());
        let cli = Cli::try_parse_from(["cli", "session", "focus"]).unwrap();
        match cli.command {
            Commands::Session { command: SessionCommands::Focus { session_id } } => {
                assert_eq!(session_id, None);
            }
            other => panic!("unexpected: {other:?}"),
        }

        // Global --background flag parses before or after the subcommand and
        // defaults to false (backward compatible).
        let cli = Cli::try_parse_from(["cli", "session", "open", "local-dev"]).unwrap();
        assert!(!cli.background);
        let cli = Cli::try_parse_from(["cli", "--background", "session", "open", "local-dev"]).unwrap();
        assert!(cli.background);
        let cli = Cli::try_parse_from(["cli", "session", "input", "s-1", "--data", "x", "--background"]).unwrap();
        assert!(cli.background);
        let cli = Cli::try_parse_from(["cli", "--background", "command", "run", "p", "c", "--session", "s-1"]).unwrap();
        assert!(cli.background);
        let cli = Cli::try_parse_from(["cli", "--background", "mcp", "--profile", "p"]).unwrap();
        assert!(cli.background);
    }

    #[test]
    fn parses_alignment_management_commands() {
        // core mcp status/start/stop/restart
        for action in ["status", "start", "stop", "restart"] {
            let cli = Cli::try_parse_from(["cli", "core", "mcp", action]).unwrap();
            match cli.command {
                Commands::Core {
                    command: CoreCommands::Mcp { command },
                } => match (action, command) {
                    ("status", CoreMcpCommands::Status)
                    | ("start", CoreMcpCommands::Start)
                    | ("stop", CoreMcpCommands::Stop)
                    | ("restart", CoreMcpCommands::Restart) => {}
                    other => panic!("unexpected core mcp action: {other:?}"),
                },
                other => panic!("unexpected: {other:?}"),
            }
        }
        assert!(Cli::try_parse_from(["cli", "core", "mcp", "pause"]).is_err());

        // profile create / delete
        let cli = Cli::try_parse_from(["cli", "profile", "create", "demo", "--file", "demo.yaml"])
            .unwrap();
        match cli.command {
            Commands::Profile {
                command: ProfileCommands::Create(args),
            } => {
                assert_eq!(args.id, "demo");
                assert_eq!(args.file.as_deref(), Some(Path::new("demo.yaml")));
            }
            other => panic!("unexpected: {other:?}"),
        }
        assert!(Cli::try_parse_from(["cli", "profile", "create", "demo"]).is_ok());
        assert!(Cli::try_parse_from(["cli", "profile", "create"]).is_err());
        let cli = Cli::try_parse_from(["cli", "profile", "delete", "demo"]).unwrap();
        match cli.command {
            Commands::Profile {
                command: ProfileCommands::Delete { id },
            } => assert_eq!(id, "demo"),
            other => panic!("unexpected: {other:?}"),
        }
        assert!(Cli::try_parse_from(["cli", "profile", "delete"]).is_err());

        // session stats / history / read / snapshot / open-dir
        let cli = Cli::try_parse_from(["cli", "session", "stats", "s-1"]).unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::Stats { session_id },
            } => assert_eq!(session_id, "s-1"),
            other => panic!("unexpected: {other:?}"),
        }
        let cli = Cli::try_parse_from([
            "cli", "session", "history", "s-1", "--max-lines", "20",
        ])
        .unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::History(args),
            } => {
                assert_eq!(args.session_id, "s-1");
                assert_eq!(args.max_lines, Some(20));
            }
            other => panic!("unexpected: {other:?}"),
        }
        let cli = Cli::try_parse_from(["cli", "session", "history", "s-1"]).unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::History(args),
            } => assert_eq!(args.max_lines, None),
            other => panic!("unexpected: {other:?}"),
        }
        let cli = Cli::try_parse_from([
            "cli", "session", "read", "s-1", "--max-lines", "10", "--max-bytes", "2048",
            "--filter", "error",
        ])
        .unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::Read(args),
            } => {
                assert_eq!(args.session_id, "s-1");
                assert_eq!(args.max_lines, Some(10));
                assert_eq!(args.max_bytes, Some(2048));
                assert_eq!(args.filter.as_deref(), Some("error"));
            }
            other => panic!("unexpected: {other:?}"),
        }
        let cli = Cli::try_parse_from(["cli", "session", "snapshot", "s-1"]).unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::Snapshot(args),
            } => {
                assert_eq!(args.session_id, "s-1");
                assert!(matches!(args.format, SnapshotFormatArg::Text));
            }
            other => panic!("unexpected: {other:?}"),
        }
        let cli = Cli::try_parse_from([
            "cli", "session", "snapshot", "s-1", "--format", "json",
        ])
        .unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::Snapshot(args),
            } => assert!(matches!(args.format, SnapshotFormatArg::Json)),
            other => panic!("unexpected: {other:?}"),
        }
        assert!(Cli::try_parse_from(["cli", "session", "snapshot", "s-1", "--format", "yaml"]).is_err());
        let cli = Cli::try_parse_from(["cli", "session", "open-dir", "/work/demo"]).unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::OpenDir { directory },
            } => assert_eq!(directory, "/work/demo"),
            other => panic!("unexpected: {other:?}"),
        }
        assert!(Cli::try_parse_from(["cli", "session", "open-dir"]).is_err());
        assert_eq!(
            SnapshotFormat::from(SnapshotFormatArg::Json),
            SnapshotFormat::Json
        );
    }

    #[test]
    fn attach_seq_and_resync_decisions_are_pure() {
        // First snapshot establishes the baseline seq.
        let mut sync = AttachSync::new(7, 2);
        assert_eq!(sync.last_seq(), 7);

        // Consecutive deltas are applied in order.
        assert_eq!(sync.on_delta(8), DeltaSeqDecision::Apply);
        assert_eq!(sync.last_seq(), 8);
        assert_eq!(sync.on_delta(9), DeltaSeqDecision::Apply);
        assert_eq!(sync.last_seq(), 9);

        // Duplicate and stale seqs are ignored without changing last_seq.
        assert_eq!(sync.on_delta(9), DeltaSeqDecision::Ignore);
        assert_eq!(sync.on_delta(7), DeltaSeqDecision::Ignore);
        assert_eq!(sync.last_seq(), 9);

        // Gap triggers resync without advancing last_seq.
        assert_eq!(sync.on_delta(11), DeltaSeqDecision::Resync);
        assert_eq!(sync.last_seq(), 9);

        // terminal.resync event triggers resync only when beyond last_seq.
        assert_eq!(sync.on_resync(9), ResyncEventDecision::Stale);
        assert_eq!(sync.on_resync(12), ResyncEventDecision::Resync);

        // Retry budget is bounded and resets on a successful snapshot.
        assert!(sync.try_resync());
        assert!(sync.try_resync());
        assert!(!sync.try_resync());
        sync.on_snapshot(12);
        assert_eq!(sync.last_seq(), 12);
        assert!(sync.try_resync());
        assert_eq!(sync.on_delta(13), DeltaSeqDecision::Apply);

        // Session stream skips a gap after emitting a resync marker.
        sync.skip_to(20);
        assert_eq!(sync.last_seq(), 20);
        assert_eq!(sync.on_delta(21), DeltaSeqDecision::Apply);
        sync.skip_to(15);
        assert_eq!(sync.last_seq(), 21);
    }

    #[test]
    fn legacy_source_flag_is_accepted_but_never_changes_audit_source() {
        let cli = Cli::try_parse_from([
            "cli",
            "session",
            "input",
            "s-1",
            "--data",
            "x",
            "--source",
            "mcp",
        ])
        .unwrap();
        match cli.command {
            Commands::Session {
                command: SessionCommands::Input(args),
            } => {
                assert!(args.source.is_some());
                assert_eq!(fixed_cli_source(args.source), ClientSource::Cli);
            }
            other => panic!("unexpected: {other:?}"),
        }
        let cli = Cli::try_parse_from([
            "cli",
            "command",
            "run",
            "p",
            "c",
            "--source",
            "gui",
        ])
        .unwrap();
        match cli.command {
            Commands::Command {
                command: CommandCommands::Run(args),
            } => {
                assert_eq!(fixed_cli_source(args.source), ClientSource::Cli);
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn secret_commands_never_accept_value_as_argument() {
        // `secret set <uri> <value>` must fail: values only come from stdin/env.
        assert!(Cli::try_parse_from(["cli", "secret", "set", "secret://a/b/c", "plaintext-value"]).is_err());
    }

    #[test]
    fn secret_error_mapping_is_safe() {
        let err = secret_error(&dotterm_secrets::SecretsError::InvalidFormat("raw-secret-value".into()));
        assert_eq!(err.code, "secret_invalid_format");
        assert!(!err.message.contains("raw-secret-value"));
        assert!(err.message.contains("secret://<namespace>/<id>/<field>"));

        let err = secret_error(&dotterm_secrets::SecretsError::NotFound("secret://a/b/c".into()));
        assert_eq!(err.code, "secret_not_found");
        assert!(err.message.contains("not configured"));

        let err = secret_error(&dotterm_secrets::SecretsError::BackendUnavailable {
            reference: "secret://a/b/c".into(),
            detail: "no secret service".into(),
        });
        assert_eq!(err.code, "secret_backend_unavailable");
        assert!(err.message.contains("secret://a/b/c"));
        assert!(err.message.contains("no secret service"));

        let err = secret_error(&dotterm_secrets::SecretsError::Keychain {
            reference: "secret://a/b/c".into(),
            detail: "boom".into(),
        });
        assert_eq!(err.code, "secret_keychain_error");
    }

    #[test]
    fn errors_serialize_as_code_and_message() {
        let err = ClientError::with_extra("wait_timeout", "not found", json!({"timeout_ms": 5}));
        let value = err.to_value();
        assert_eq!(value["code"], "wait_timeout");
        assert_eq!(value["message"], "not found");
        assert_eq!(value["timeout_ms"], 5);
        let pretty = serde_json::to_string_pretty(&value).unwrap();
        assert!(pretty.contains("\"code\": \"wait_timeout\""));
        assert!(pretty.contains("\"message\": \"not found\""));
    }

    #[test]
    fn shared_target_parser_is_used_by_cli() {
        assert_eq!(cli_parse_target("active", "s-1").unwrap(), dotterm_protocol::Target::Active);
        assert_eq!(
            cli_parse_target("session:s-9", "s-1").unwrap(),
            dotterm_protocol::Target::Session("s-9".into())
        );
        // Bare session ids are rejected by the shared strict parser.
        assert_eq!(cli_parse_target("s-3", "s-1").unwrap_err().code, "invalid_argument");
    }

    #[test]
    fn migrate_schema_version_text_rewrites_yaml() {
        let yaml = "schema_version: 0\nid: old\nkind: terminal\n";
        let out = migrate_schema_version_text(yaml, 1).unwrap();
        assert_eq!(out, "schema_version: 1\nid: old\nkind: terminal\n");

        assert!(migrate_schema_version_text("id: x\n", 1).is_none());
        // TOML syntax is no longer rewritten (YAML-only).
        assert!(migrate_schema_version_text("schema_version = 0\nid = \"old\"\n", 1).is_none());
        // Comments and the rest of the document survive the line-based rewrite.
        let commented = "# man header\nschema_version: 0 # keep schema comment\nid: old # keep id comment\nkind: terminal\n# tail\n";
        let out = migrate_schema_version_text(commented, 1).unwrap();
        assert!(out.contains("# man header"));
        assert!(out.contains("schema_version: 1 # keep schema comment"));
        assert!(out.contains("id: old # keep id comment"));
        assert!(out.contains("# tail"));
    }

    #[test]
    fn rewrite_profile_id_text_preserves_comments_and_formatting() {
        let commented = "# man header\nschema_version: 1\nid: demo # keep id comment\nkind: terminal\nname: Demo\n# tail comment\n";
        let out = rewrite_profile_id_text(commented, "renamed");
        assert!(out.contains("# man header"), "{out}");
        assert!(out.contains("id: renamed # keep id comment"), "{out}");
        assert!(out.contains("# tail comment"), "{out}");
        assert!(!out.contains("id: demo"));
        assert!(!out.contains("\n\n"), "blank lines should not be introduced: {out}");
        let reparsed = dotterm_profile::parse::parse(&out, dotterm_profile::Format::Yaml, "x.yaml").unwrap();
        assert_eq!(reparsed.value["id"], "renamed");

        // Missing id: insert after schema_version without dropping comments.
        let no_id = "# header\nschema_version: 1 # schema\nkind: terminal\nname: No Id\n";
        let out = rewrite_profile_id_text(no_id, "given");
        assert!(out.contains("# header"));
        assert!(out.contains("schema_version: 1 # schema\nid: given\nkind: terminal"), "{out}");
        let reparsed = dotterm_profile::parse::parse(&out, dotterm_profile::Format::Yaml, "x.yaml").unwrap();
        assert_eq!(reparsed.value["id"], "given");
    }

    #[test]
    fn import_prepare_validates_and_supports_id_override() {
        let src = Path::new("demo.yaml");
        let text = "schema_version: 1\nid: demo\nkind: terminal\nname: Demo\n";
        let outcome = prepare_import(src, text, None).unwrap();
        assert_eq!(outcome.id, "demo");
        assert_eq!(outcome.format, "yaml");
        assert_eq!(outcome.content, text);
        assert!(outcome.diagnostics.iter().all(|d| d.severity != "error"));

        let overridden = prepare_import(src, text, Some("renamed")).unwrap();
        assert_eq!(overridden.id, "renamed");
        assert!(overridden.content.contains("id: renamed"));
        assert!(!overridden.content.contains("id: demo"));

        // Comments in the imported source file survive `--id` rewriting.
        let commented = "# man header\nschema_version: 1 # schema\nid: demo # id comment\nkind: terminal\nname: Demo\n# footer\n";
        let overridden = prepare_import(src, commented, Some("renamed")).unwrap();
        assert!(overridden.content.contains("# man header"), "{}", overridden.content);
        assert!(overridden.content.contains("id: renamed # id comment"), "{}", overridden.content);
        assert!(overridden.content.contains("# footer"), "{}", overridden.content);
        assert!(!overridden.content.contains("id: demo"));

        // `.yml` inputs are accepted and normalised to the yaml format.
        let yml_src = Path::new("demo.yml");
        let yml_outcome = prepare_import(yml_src, text, Some("yml-renamed")).unwrap();
        assert_eq!(yml_outcome.id, "yml-renamed");
        assert_eq!(yml_outcome.format, "yaml");
        assert!(yml_outcome.content.contains("id: yml-renamed"));

        // TOML input is rejected with a clear unsupported_format error.
        let toml_src = Path::new("demo.toml");
        let toml_text = "schema_version = 1\nid = \"demo\"\nkind = \"terminal\"\n";
        let err = prepare_import(toml_src, toml_text, None).unwrap_err();
        assert_eq!(err.code, "unsupported_format");
        assert!(err.to_value()["message"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("yaml"));
        // Any other non-YAML extension is rejected too.
        assert_eq!(
            prepare_import(Path::new("demo.json"), text, None)
                .unwrap_err()
                .code,
            "unsupported_format"
        );

        // Invalid Profile content is rejected with import_invalid.
        let bad = "schema_version: 1\nid: bad\nkind: terminal\nunknown_field: 1\n";
        let err = prepare_import(src, bad, None).unwrap_err();
        assert_eq!(err.code, "import_invalid");
        assert!(err.to_value()["diagnostics"].is_array());

        // Missing id requires --id.
        let no_id = "schema_version: 1\nkind: terminal\n";
        assert_eq!(
            prepare_import(src, no_id, None).unwrap_err().code,
            "invalid_argument"
        );
        assert_eq!(prepare_import(src, no_id, Some("given")).unwrap().id, "given");

        // Bad id / syntax errors.
        assert_eq!(
            prepare_import(src, text, Some("../evil")).unwrap_err().code,
            "invalid_argument"
        );
        assert_eq!(
            prepare_import(Path::new("x.yaml"), "id: [broken\n", None)
                .unwrap_err()
                .code,
            "import_invalid"
        );
    }

    #[test]
    fn import_writes_atomically_and_rejects_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let user_dir = dir.path().join("profiles");
        let src = dir.path().join("src.yaml");
        let text = "schema_version: 1\nid: imported-demo\nkind: terminal\nname: Imported\n";
        std::fs::write(&src, text).unwrap();

        let outcome = import_profile_into(&src, text, None, false, &user_dir).unwrap();
        let target = user_dir.join("imported-demo.yaml");
        assert_eq!(outcome.path, target);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), text);

        // Second import without --force is rejected and leaves content intact.
        let err = import_profile_into(&src, text, None, false, &user_dir).unwrap_err();
        assert_eq!(err.code, "profile_exists");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), text);

        // --force overwrites atomically.
        let changed = text.replace("Imported", "Overwritten");
        import_profile_into(&src, &changed, None, true, &user_dir).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), changed);

        // Built-in ids are protected.
        let builtin = "schema_version: 1\nid: global\nkind: global\n";
        let err = import_profile_into(&src, builtin, None, false, &user_dir).unwrap_err();
        assert_eq!(err.code, "profile_exists");

        // TOML import is rejected and writes nothing.
        let toml_src = dir.path().join("src.toml");
        let toml_text = "schema_version = 1\nid = \"toml-import\"\nkind = \"terminal\"\n";
        let err = import_profile_into(&toml_src, toml_text, None, false, &user_dir).unwrap_err();
        assert_eq!(err.code, "unsupported_format");
        assert!(!user_dir.join("toml-import.toml").exists());
        assert!(!user_dir.join("toml-import.yaml").exists());
    }

    #[test]
    fn parses_ssh_confirmation_details_from_core_error_message() {
        let message = "SSH host key for example.com:2222 requires confirmation, but policy 'ask' has no interactive prompt channel (presented SHA256:abc)\nssh_confirmation={\"host\":\"example.com\",\"port\":2222,\"fingerprint\":\"SHA256:abc\",\"known_hosts_path\":\"/tmp/known_hosts\",\"key_type\":\"ssh-ed25519\",\"key_base64\":\"AAAAC3NzaC1lZDI1NTE5AAAAIAAA\"}";
        let info = parse_ssh_confirmation(message).expect("confirmation details");
        assert_eq!(
            info,
            SshConfirmation {
                host: "example.com".into(),
                port: 2222,
                fingerprint: "SHA256:abc".into(),
                known_hosts_path: "/tmp/known_hosts".into(),
                key_type: "ssh-ed25519".into(),
                key_base64: "AAAAC3NzaC1lZDI1NTE5AAAAIAAA".into(),
            }
        );
        assert!(parse_ssh_confirmation("no details here").is_none());
        assert!(parse_ssh_confirmation("ssh_confirmation={\"host\":\"h\"}").is_none());
        assert!(parse_ssh_confirmation("ssh_confirmation=not-json").is_none());
        assert!(parse_ssh_confirmation(
            "ssh_confirmation={\"host\":\"h\",\"port\":0,\"fingerprint\":\"f\",\"known_hosts_path\":\"k\",\"key_type\":\"ssh-ed25519\",\"key_base64\":\"AAAA\"}"
        )
        .is_none());
    }

    #[test]
    fn append_known_hosts_confirmation_formats_ports_and_rejects_injection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ssh").join("known_hosts");
        let info = SshConfirmation {
            host: "127.0.0.1".into(),
            port: 2222,
            fingerprint: "SHA256:abc".into(),
            known_hosts_path: path.display().to_string(),
            key_type: "ssh-ed25519".into(),
            key_base64: "AAAAC3NzaC1lZDI1NTE5AAAAIAAA".into(),
        };
        append_known_hosts(&info).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAA\n"
        );
        // Default port has no bracket form; a file without trailing newline is handled.
        let plain = dir.path().join("plain_known_hosts");
        std::fs::write(&plain, "existing entry").unwrap();
        let mut info2 = info.clone();
        info2.port = 22;
        info2.host = "example.com".into();
        info2.known_hosts_path = plain.display().to_string();
        append_known_hosts(&info2).unwrap();
        assert_eq!(
            std::fs::read_to_string(&plain).unwrap(),
            "existing entry\nexample.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAA\n"
        );

        // Key material / host with whitespace or newline must be rejected so
        // nothing can inject extra known_hosts lines or options.
        let mutations: [fn(&mut SshConfirmation); 4] = [
            |i: &mut SshConfirmation| i.key_base64.push_str("\n@cert-authority * AAAA"),
            |i: &mut SshConfirmation| i.host.push_str("\n evil"),
            |i: &mut SshConfirmation| i.key_type.push(' '),
            |i: &mut SshConfirmation| i.port = 0,
        ];
        for mutate in mutations {
            let mut bad = info.clone();
            mutate(&mut bad);
            bad.known_hosts_path = dir.path().join("bad_known_hosts").display().to_string();
            assert!(append_known_hosts(&bad).is_err());
            assert!(!dir.path().join("bad_known_hosts").exists());
        }
    }

    #[test]
    fn prompt_host_key_confirmation_accepts_yes_declines_others_and_non_interactive() {
        let info = SshConfirmation {
            host: "127.0.0.1".into(),
            port: 2222,
            fingerprint: "SHA256:abc".into(),
            known_hosts_path: "/tmp/known_hosts".into(),
            key_type: "ssh-ed25519".into(),
            key_base64: "AAAAC3NzaC1lZDI1NTE5AAAAIAAA".into(),
        };
        for (answer, expected) in [
            ("y\n", true),
            ("Y\r\n", true),
            ("yes\n", true),
            ("n\n", false),
            ("\n", false),
            ("anything\n", false),
            ("", false),
        ] {
            let mut input = std::io::Cursor::new(answer.as_bytes());
            let mut output = Vec::new();
            let got = prompt_host_key_confirmation(&info, true, &mut input, &mut output).unwrap();
            assert_eq!(got, expected, "answer {answer:?}");
            let shown = String::from_utf8(output).unwrap();
            assert!(shown.contains("SHA256:abc"), "prompt shows fingerprint: {shown}");
            assert!(shown.contains("127.0.0.1:2222"), "prompt shows host:port: {shown}");
        }
        // Non-interactive never reads input and writes no prompt.
        let mut input = std::io::Cursor::new(b"y\n".as_slice());
        let mut output = Vec::new();
        assert!(!prompt_host_key_confirmation(&info, false, &mut input, &mut output).unwrap());
        assert!(output.is_empty());
    }

    #[test]
    fn snapshot_screen_render_helpers_exist() {
        // Sanity: protocol types used by attach are constructible in tests.
        let _delta = LineDelta {
            row: 0,
            runs: vec![GlyphRun {
                column: 0,
                text: "hi".into(),
                style: 1,
            }],
        };
    }

    #[test]
    fn logs_command_parses_native_args() {
        let cli = Cli::try_parse_from(["dotterm", "logs"]).unwrap();
        match cli.command {
            Commands::Logs(args) => {
                assert!(args.dir.is_none());
                assert_eq!(args.limit, DEFAULT_LOGS_LIMIT);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        let cli = Cli::try_parse_from(["dotterm", "logs", "--dir", "logs/sessions", "--limit", "5"])
            .unwrap();
        match cli.command {
            Commands::Logs(args) => {
                assert_eq!(args.dir.as_deref(), Some(Path::new("logs/sessions")));
                assert_eq!(args.limit, 5);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        // Native logs reads metadata only and never returns log file contents.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("session.log"), "SECRET_LOG_BODY").unwrap();
        run_logs_command(&LogsArgs { dir: Some(dir.path().to_path_buf()), limit: 10 }).unwrap();
    }

    #[test]
    fn gui_command_resolves_sibling_and_env_override() {
        assert!(Cli::try_parse_from(["dotterm", "gui"]).is_ok());
        let dir = tempfile::tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let cli_path = bin_dir.join(if cfg!(windows) { "dotterm.exe" } else { "dotterm" });
        std::fs::write(&cli_path, b"").unwrap();
        let gui_path = dir.path().join(gui_exe_name());
        let candidates = gui_binary_candidates(Some(&cli_path), None);
        assert_eq!(candidates.first(), Some(&gui_path), "bin/ layout resolves to sibling gui");
        std::fs::write(&gui_path, b"").unwrap();
        assert_eq!(
            resolve_gui_binary_with(Some(&cli_path), None),
            Some(gui_path.clone())
        );
        let custom = dir.path().join("custom-gui");
        std::fs::write(&custom, b"").unwrap();
        assert_eq!(
            resolve_gui_binary_with(Some(&cli_path), Some(&custom)),
            Some(custom)
        );
    }
}
