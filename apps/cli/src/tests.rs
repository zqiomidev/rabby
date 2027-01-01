use super::*;
use clap::CommandFactory;
use rabby_protocol::{GlyphRun, LineDelta};

#[test]
fn help_is_available_and_lists_new_commands() {
    let mut cmd = Cli::command();
    let help = cmd.render_help().to_string();
    for needle in [
        "profile", "session", "command", "daemon", "mcp", "secret", "input", "attach", "plugin",
        "logs", "sftp", "scp",
    ] {
        assert!(help.contains(needle), "help missing {needle}: {help}");
    }
    assert!(help.contains("--json"), "help missing --json: {help}");
    assert!(!help.contains("\n  core "), "legacy core subcommand must be removed: {help}");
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
    let daemon_help = cmd.find_subcommand_mut("daemon").unwrap().render_help().to_string();
    for needle in ["status", "metrics", "shutdown", "mcp"] {
        assert!(daemon_help.contains(needle), "daemon help missing {needle}: {daemon_help}");
    }
    let daemon_mcp_help = Cli::command()
        .find_subcommand_mut("daemon")
        .unwrap()
        .find_subcommand_mut("mcp")
        .unwrap()
        .render_help()
        .to_string();
    for needle in ["status", "start", "stop", "restart"] {
        assert!(daemon_mcp_help.contains(needle), "daemon mcp help missing {needle}: {daemon_mcp_help}");
    }

    let mut cmd = Cli::command();
    let profile_help = cmd
        .find_subcommand_mut("profile")
        .unwrap()
        .render_help()
        .to_string();
    for needle in ["import", "list", "validate", "show", "save", "watch", "create", "delete"] {
        assert!(profile_help.contains(needle), "profile help missing {needle}: {profile_help}");
    }
    assert!(!profile_help.contains("migrate"), "profile help should not list migrate: {profile_help}");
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
fn cli_parses_sftp_and_scp_commands() {
    for (args, expected) in [
        (vec!["cli", "sftp", "open", "s-1"], "sftp open"),
        (vec!["cli", "sftp", "list", "s-1", "/home"], "sftp list"),
        (vec!["cli", "sftp", "mkdir", "s-1", "/home/new"], "sftp mkdir"),
        (
            vec!["cli", "sftp", "rename", "s-1", "/a", "/b", "--overwrite"],
            "sftp rename",
        ),
        (
            vec!["cli", "sftp", "delete", "s-1", "/a", "--recursive"],
            "sftp delete",
        ),
        (
            vec!["cli", "sftp", "upload", "s-1", "/home", "--local-path", "a.txt", "--overwrite"],
            "sftp upload",
        ),
        (
            vec!["cli", "sftp", "download", "s-1", "C:/tmp", "--remote-path", "/a.txt"],
            "sftp download",
        ),
        (vec!["cli", "sftp", "transfers", "s-1"], "sftp transfers"),
        (vec!["cli", "sftp", "cancel", "s-1", "t-1"], "sftp cancel"),
        (vec!["cli", "sftp", "close", "s-1"], "sftp close"),
        (
            vec!["cli", "scp", "upload", "s-1", "/tmp/a.txt", "--local-path", "a.txt", "-r", "--preserve-times"],
            "scp upload",
        ),
        (
            vec!["cli", "scp", "download", "s-1", "C:/tmp", "--remote-path", "/a.txt", "-r"],
            "scp download",
        ),
    ] {
        let parsed = Cli::try_parse_from(&args)
            .unwrap_or_else(|e| panic!("failed to parse {expected}: {e}"));
        let _ = parsed;
    }
    assert!(Cli::try_parse_from(["cli", "sftp", "upload", "s-1", "/home"]).is_err());
    assert!(Cli::try_parse_from(["cli", "scp", "upload", "s-1", "/tmp"]).is_err());
    let sftp_help = Cli::command()
        .find_subcommand_mut("sftp")
        .unwrap()
        .render_help()
        .to_string();
    for needle in ["open", "close", "list", "mkdir", "rename", "delete", "upload", "download", "transfers", "cancel"] {
        assert!(sftp_help.contains(needle), "sftp help missing {needle}");
    }
    let scp_help = Cli::command()
        .find_subcommand_mut("scp")
        .unwrap()
        .render_help()
        .to_string();
    assert!(scp_help.contains("upload") && scp_help.contains("download"));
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
    assert!(Cli::try_parse_from(["cli", "profile", "migrate", "old", "--dry-run"]).is_err());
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
    // defaults to false.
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
fn global_json_flag_works_before_and_after_subcommands() {
    // Default output mode is human-friendly text (not JSON).
    let cli = Cli::try_parse_from(["rabby", "daemon", "status"]).unwrap();
    assert!(!cli.json);
    assert!(matches!(
        cli.command,
        Commands::Daemon { command: DaemonCommands::Status }
    ));
    assert!(!Output { json: cli.json }.json);

    // Global --json can be placed before or after the subcommand.
    let before = Cli::try_parse_from(["rabby", "--json", "daemon", "status"]).unwrap();
    assert!(before.json);
    let after = Cli::try_parse_from(["rabby", "daemon", "status", "--json"]).unwrap();
    assert!(after.json);
    let middle = Cli::try_parse_from(["rabby", "session", "list", "--json"]).unwrap();
    assert!(middle.json);
    let mcp_before = Cli::try_parse_from(["rabby", "--json", "mcp", "--profile", "dev"]).unwrap();
    assert!(mcp_before.json);
    let mcp_after = Cli::try_parse_from(["rabby", "mcp", "--json", "--profile", "dev"]).unwrap();
    assert!(mcp_after.json);
    let mcp_default = Cli::try_parse_from(["rabby", "mcp"]).unwrap();
    assert!(!mcp_default.json);

    // `--json` stays compatible with the snapshot `--format json` option.
    let snap = Cli::try_parse_from(["rabby", "session", "snapshot", "s-1", "--format", "json", "--json"]).unwrap();
    assert!(snap.json);
    match snap.command {
        Commands::Session { command: SessionCommands::Snapshot(args) } => {
            assert!(matches!(args.format, SnapshotFormatArg::Json));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn error_output_switches_between_human_stderr_and_structured_json() {
    let err = ClientError::with_extra("wait_timeout", "text not found", json!({"timeout_ms": 5}));
    let human = format_error_human(&err);
    assert_eq!(human, "error: text not found (code: wait_timeout)");
    assert!(!human.starts_with('{'), "human error must not be JSON: {human}");
    let json_text = serde_json::to_string(&err.to_value()).unwrap();
    assert!(json_text.starts_with('{'));
    assert!(json_text.contains("\"code\":\"wait_timeout\""));
    assert!(json_text.contains("\"message\":\"text not found\""));
    assert!(!Output::default().json, "default output mode must be text");

    // Unsupported SFTP keeps the stable code and includes the SCP hint in
    // both human and structured output.
    let message = "SFTP is not supported by host:22: the SSH server rejected the 'sftp' subsystem request; use `rabby scp` (CLI) or `scp_upload`/`scp_download` (MCP) instead";
    let unsupported = ClientError::new("sftp_unsupported", message);
    let human = format_error_human(&unsupported);
    assert!(human.contains("code: sftp_unsupported"), "{human}");
    assert!(human.contains("rabby scp"), "{human}");
    let value = unsupported.to_value();
    assert_eq!(value["code"], "sftp_unsupported");
    assert!(value["message"].as_str().unwrap().contains("rabby scp"));
}

#[test]
fn default_text_renderers_emit_readable_text_not_json() {
    use serde_json::json;
    let status = json!({
        "result": "coreStatus",
        "protocol_version": 2,
        "capabilities": ["profile.list"],
        "version": "0.1.0",
        "uptime_seconds": 5,
        "session_count": 0,
        "mcp_http": {"state": "stopped", "enabled": false, "connected": false,
                     "auto_start": false, "bind": "127.0.0.1:8787", "connections": []}
    });
    let text = human::render_daemon_status(&status);
    assert!(text.contains("Rabby daemon 0.1.0"));
    assert!(!text.trim_start().starts_with('{'));
    assert!(!text.contains("\"result\""));
    // Structured mode keeps the existing JSON contract.
    let pretty = serde_json::to_string_pretty(&status).unwrap();
    assert!(pretty.trim_start().starts_with('{'));
    assert!(pretty.contains("\"result\": \"coreStatus\""));
}

#[test]
fn parses_alignment_management_commands() {
    // daemon mcp status/start/stop/restart
    for action in ["status", "start", "stop", "restart"] {
        let cli = Cli::try_parse_from(["cli", "daemon", "mcp", action]).unwrap();
        match cli.command {
            Commands::Daemon {
                command: DaemonCommands::Mcp { command },
            } => match (action, command) {
                ("status", DaemonMcpCommands::Status)
                | ("start", DaemonMcpCommands::Start)
                | ("stop", DaemonMcpCommands::Stop)
                | ("restart", DaemonMcpCommands::Restart) => {}
                other => panic!("unexpected daemon mcp action: {other:?}"),
            },
            other => panic!("unexpected: {other:?}"),
        }
    }
    assert!(Cli::try_parse_from(["cli", "daemon", "mcp", "pause"]).is_err());
    let shutdown = Cli::try_parse_from(["cli", "daemon", "shutdown"]).unwrap();
    assert!(matches!(
        shutdown.command,
        Commands::Daemon { command: DaemonCommands::Shutdown }
    ));
    // The old `core` subcommand is removed without compatibility alias.
    assert!(Cli::try_parse_from(["cli", "core", "status"]).is_err());
    assert!(Cli::try_parse_from(["cli", "core", "metrics"]).is_err());
    assert!(Cli::try_parse_from(["cli", "core", "mcp", "status"]).is_err());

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
fn source_flag_is_rejected_by_clap() {
    assert!(Cli::try_parse_from([
        "cli", "session", "input", "s-1", "--data", "x", "--source", "mcp",
    ])
    .is_err());
    assert!(Cli::try_parse_from(["cli", "command", "run", "p", "c", "--source", "gui"]).is_err());
}

#[test]
fn secret_commands_never_accept_value_as_argument() {
    // `secret set <uri> <value>` must fail: values only come from stdin/env.
    assert!(Cli::try_parse_from(["cli", "secret", "set", "secret://a/b/c", "plaintext-value"]).is_err());
}

#[test]
fn secret_error_mapping_is_safe() {
    let err = secret_error(&rabby_secrets::SecretsError::InvalidFormat("raw-secret-value".into()));
    assert_eq!(err.code, "secret_invalid_format");
    assert!(!err.message.contains("raw-secret-value"));
    assert!(err.message.contains("secret://<namespace>/<id>/<field>"));

    let err = secret_error(&rabby_secrets::SecretsError::NotFound("secret://a/b/c".into()));
    assert_eq!(err.code, "secret_not_found");
    assert!(err.message.contains("not configured"));

    let err = secret_error(&rabby_secrets::SecretsError::BackendUnavailable {
        reference: "secret://a/b/c".into(),
        detail: "no secret service".into(),
    });
    assert_eq!(err.code, "secret_backend_unavailable");
    assert!(err.message.contains("secret://a/b/c"));
    assert!(err.message.contains("no secret service"));

    let err = secret_error(&rabby_secrets::SecretsError::Keychain {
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
    assert_eq!(cli_parse_target("active", "s-1").unwrap(), rabby_protocol::Target::Active);
    assert_eq!(
        cli_parse_target("session:s-9", "s-1").unwrap(),
        rabby_protocol::Target::Session("s-9".into())
    );
    // Bare session ids are rejected by the shared strict parser.
    assert_eq!(cli_parse_target("s-3", "s-1").unwrap_err().code, "invalid_argument");
}

#[test]
fn parses_ssh_confirmation_details_from_core_error_details() {
    let good = json!({
        "host": "example.com",
        "port": 2222,
        "fingerprint": "SHA256:abc",
        "known_hosts_path": "/tmp/known_hosts",
        "key_type": "ssh-ed25519",
        "key_base64": "AAAAC3NzaC1lZDI1NTE5AAAAIAAA"
    })
    .as_object()
    .cloned();
    let info = parse_ssh_confirmation(good.as_ref()).expect("confirmation details");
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
    assert!(parse_ssh_confirmation(None).is_none());
    assert!(parse_ssh_confirmation(Some(&Map::new())).is_none());
    let partial = json!({"host": "h"}).as_object().cloned();
    assert!(parse_ssh_confirmation(partial.as_ref()).is_none());
    let zero_port = json!({
        "host": "h", "port": 0, "fingerprint": "f", "known_hosts_path": "k",
        "key_type": "ssh-ed25519", "key_base64": "AAAA"
    })
    .as_object()
    .cloned();
    assert!(parse_ssh_confirmation(zero_port.as_ref()).is_none());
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
    let cli = Cli::try_parse_from(["rabby", "logs"]).unwrap();
    match cli.command {
        Commands::Logs(args) => {
            assert!(args.dir.is_none());
            assert_eq!(args.limit, DEFAULT_LOGS_LIMIT);
        }
        other => panic!("unexpected command: {other:?}"),
    }
    let cli = Cli::try_parse_from(["rabby", "logs", "--dir", "logs/sessions", "--limit", "5"])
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
    run_logs_command(
        &LogsArgs { command: None, dir: Some(dir.path().to_path_buf()), limit: 10 },
        Output::default(),
    )
    .unwrap();
}

#[test]
fn gui_command_resolves_sibling_and_env_override() {
    assert!(Cli::try_parse_from(["rabby", "gui"]).is_ok());
    let dir = tempfile::tempdir().unwrap();
    let bin_dir = dir.path().join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let cli_path = bin_dir.join(if cfg!(windows) { "rabby.exe" } else { "rabby" });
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
