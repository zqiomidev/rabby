use super::*;

#[test]
fn roundtrip_request() {
    let req = Request::SessionInput {
        session_id: "s1".into(),
        target: Target::Active,
        data_base64: "ZWNobyBoaQ==".into(),
        source: ClientSource::Mcp,
    };
    let msg = Message::Request { id: 1, body: req };
    let json = serde_json::to_string(&msg).unwrap();
    let back: Message = serde_json::from_str(&json).unwrap();
    match back {
        Message::Request { id, body: Request::SessionInput { source, .. } } => {
            assert_eq!(id, 1);
            assert_eq!(source, ClientSource::Mcp);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn new_perf_p0_messages_roundtrip() {
    let slice = Response::SnapshotSlice(TerminalSnapshotSlice {
        session_id: "s1".into(),
        seq: 9,
        revision: 2,
        cols: 80,
        rows: 24,
        start_row: 8,
        total_rows: 24,
        lines: vec![LineDelta { row: 8, runs: vec![GlyphRun { column: 0, text: "x".into(), style: 0 }] }],
        cursor_row: 2,
        cursor_column: 3,
        modes: TerminalModes::default(),
        styles: StyleTableUpdate::default(),
        done: false,
    });
    let back: Response = serde_json::from_str(&serde_json::to_string(&slice).unwrap()).unwrap();
    match back {
        Response::SnapshotSlice(s) => {
            assert_eq!(s.start_row, 8);
            assert_eq!(s.total_rows, 24);
            assert!(!s.done);
        }
        other => panic!("unexpected: {other:?}"),
    }

    let metrics = Response::Metrics(CoreMetrics {
        frames_sent: 10,
        bytes_sent: 2048,
        deltas_sent: 4,
        deltas_dropped: 2,
        resyncs: 1,
        rss_bytes: Some(1024),
        ..Default::default()
    });
    let json = serde_json::to_string(&metrics).unwrap();
    assert!(json.contains(r#""result":"metrics""#));
    let back: Response = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&metrics).unwrap());

    let resync = Event::TerminalResync { session_id: "s1".into(), latest_seq: 42 };
    let json = serde_json::to_string(&resync).unwrap();
    assert!(json.contains(r#""event":"terminalResync""#));
    let back: Event = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Event::TerminalResync { session_id, latest_seq } if session_id == "s1" && latest_seq == 42));

    for req in [
        Request::SessionSetVisible { session_ids: vec!["s1".into()] },
        Request::SessionSnapshotSlice {
            session_id: "s1".into(),
            start_row: 2,
            max_rows: 8,
        },
        Request::SystemMetrics,
        Request::SessionFocus { session_id: Some("s1".into()) },
        Request::SessionFocus { session_id: None },
    ] {
        let json = serde_json::to_string(&req).unwrap();
        let back: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
    }
    // Omitted pagination fields default to the first/full page.
    let parsed: Request = serde_json::from_str(
        r#"{"method":"sessionSnapshotSlice","params":{"session_id":"s1"}}"#,
    )
    .unwrap();
    assert!(matches!(parsed, Request::SessionSnapshotSlice { start_row: 0, max_rows: 0, .. }));

    let focus = Response::SessionFocus {
        focused: true,
        session_id: Some("s1".into()),
        session: Some(SessionInfo {
            id: "s1".into(),
            profile_id: "p".into(),
            state: SessionState::Connected,
            connection_type: ConnectionType::Local,
            profile_revision: 1,
            recording: false,
            display_name: "Dev".into(),
            alias: Some("s1".into()),
        }),
    };
    let json = serde_json::to_string(&focus).unwrap();
    assert!(json.contains(r#""result":"sessionFocus""#), "{json}");
    let back: Response = serde_json::from_str(&json).unwrap();
    match back {
        Response::SessionFocus { focused, session_id, session } => {
            assert!(focused);
            assert_eq!(session_id.as_deref(), Some("s1"));
            assert_eq!(session.as_ref().map(|s| s.id.as_str()), Some("s1"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn data_plane_messages_roundtrip_and_session_open_background() {
    let info = DataPlaneInfo {
        session_id: "s1".into(),
        segment_name: "Local\\rabby-shm-1-2-3".into(),
        slot_count: 32,
        slot_size: 65536,
        version: 1,
    };
    let resp = Response::DataPlane(info.clone());
    let json = serde_json::to_string(&resp).unwrap();
    assert!(json.contains(r#""result":"dataPlane""#));
    let back: Response = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Response::DataPlane(x) if x.segment_name == info.segment_name));

    for req in [
        Request::DataPlaneAttach { session_id: "s1".into() },
        Request::DataPlaneDetach { session_id: "s1".into() },
    ] {
        let json = serde_json::to_string(&req).unwrap();
        let back: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
    }

    let notify = Event::TerminalDeltaShm { session_id: "s1".into(), seq: 9 };
    let json = serde_json::to_string(&notify).unwrap();
    assert!(json.contains(r#""event":"terminalDeltaShm""#));
    let back: Event = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Event::TerminalDeltaShm { session_id, seq } if session_id == "s1" && seq == 9));

    let bg: Request = serde_json::from_str(
        r#"{"method":"sessionOpen","params":{"profile_id":"p","background":true}}"#,
    )
    .unwrap();
    assert!(matches!(bg, Request::SessionOpen { background: true, .. }));
    assert_eq!(
        serde_json::to_value(&bg).unwrap()["params"]["background"],
        serde_json::json!(true)
    );

    // Optional CoreMetrics counters default to 0 when omitted.
    let metrics: CoreMetrics = serde_json::from_str(r#"{"frames_sent":1}"#).unwrap();
    assert_eq!(metrics.shm_frames_sent, 0);
    assert_eq!(metrics.shm_fallbacks, 0);
}

#[test]
fn roundtrip_delta() {
    let d = TerminalDelta {
        history_len: 0,
        session_id: "s1".into(),
        seq: 42,
        revision: 7,
        lines: vec![LineDelta {
            row: 0,
            runs: vec![GlyphRun { column: 0, text: "hello".into(), style: 1 }],
        }],
        cursor_row: 0,
        cursor_column: 5,
        modes: TerminalModes::default(),
        styles: StyleTableUpdate::default(),
    };
    let json = serde_json::to_string(&Event::TerminalDelta(d)).unwrap();
    let back: Event = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Event::TerminalDelta(x) if x.seq == 42));
}

#[test]
fn terminal_payloads_without_styles_use_defaults() {
    let plain_delta = r#"{
        "event": "terminalDelta",
        "data": {
            "session_id": "s1",
            "seq": 3,
            "revision": 1,
            "lines": [],
            "cursor_row": 0,
            "cursor_column": 0,
            "modes": { "bracketed_paste": false, "application_cursor_keys": false }
        }
    }"#;
    let parsed: Event = serde_json::from_str(plain_delta).unwrap();
    match parsed {
        Event::TerminalDelta(d) => assert!(d.styles.is_empty()),
        other => panic!("unexpected: {other:?}"),
    }

    let plain_snapshot = r#"{
        "session_id": "s1",
        "seq": 4,
        "revision": 1,
        "cols": 80,
        "rows": 24,
        "lines": [],
        "cursor_row": 0,
        "cursor_column": 0,
        "modes": { "bracketed_paste": false, "application_cursor_keys": false }
    }"#;
    let snapshot: TerminalSnapshot = serde_json::from_str(plain_snapshot).unwrap();
    assert!(snapshot.styles.is_empty());
}

#[test]
fn style_table_update_roundtrips_extended_colors() {
    let snap = TerminalSnapshot {
        session_id: "s1".into(),
        seq: 9,
        revision: 1,
        cols: 10,
        rows: 2,
        lines: vec![],
        cursor_row: 0,
        cursor_column: 0,
        modes: TerminalModes::default(),
        styles: StyleTableUpdate {
            start_id: 1,
            entries: vec![
                CellStyle {
                    fg: StyleColor::Rgb(1, 2, 3),
                    bg: StyleColor::Indexed(200),
                    flags: 3,
                },
                CellStyle {
                    fg: StyleColor::Ansi(2),
                    bg: StyleColor::Default,
                    flags: 0,
                },
            ],
        },
    };
    let json = serde_json::to_string(&snap).unwrap();
    let back: TerminalSnapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(back.styles, snap.styles);
}

#[test]
fn mcp_http_status_response_roundtrips() {
    let status = Response::McpHttpStatus {
        servers: vec![
            McpServerStatus {
                id: "filesystem".into(),
                transport: "stdio".into(),
                enabled: true,
                state: McpState::Connected,
                connected: true,
                tools: vec![McpToolInfo {
                    name: "read_file".into(),
                    description: Some("Read a file".into()),
                    input_schema: Some(serde_json::json!({"type": "object"})),
                }],
                error: None,
                source_profile: Some("mcp-work".into()),
                bind: None,
                auto_start: None,
                connections: vec![],
            },
            McpServerStatus {
                id: "docs".into(),
                transport: "streamable-http".into(),
                enabled: true,
                state: McpState::Failed,
                connected: false,
                tools: vec![],
                error: Some("mcp_secret_missing: secret://mcp/docs/token".into()),
                source_profile: None,
                bind: Some("127.0.0.1:8787".into()),
                auto_start: Some(true),
                connections: vec![],
            },
        ],
    };
    let text = serde_json::to_string(&status).unwrap();
    let back: Response = serde_json::from_str(&text).unwrap();
    match back {
        Response::McpHttpStatus { servers } => {
            assert_eq!(servers.len(), 2);
            assert_eq!(servers[0].state, McpState::Connected);
            assert!(servers[0].connected);
            assert_eq!(servers[0].tools[0].name, "read_file");
            assert_eq!(servers[1].state, McpState::Failed);
            assert!(!servers[1].connected);
            assert_eq!(servers[1].error.as_deref(), Some("mcp_secret_missing: secret://mcp/docs/token"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}
#[test]
fn mcp_state_and_tool_info_serde_roundtrip() {
    for (state, wire) in [
        (McpState::Disabled, "disabled"),
        (McpState::Starting, "starting"),
        (McpState::Connected, "connected"),
        (McpState::Degraded, "degraded"),
        (McpState::Disconnected, "disconnected"),
        (McpState::Failed, "failed"),
        (McpState::Stopped, "stopped"),
    ] {
        assert_eq!(serde_json::to_value(state).unwrap(), serde_json::Value::String(wire.into()));
        let back: McpState = serde_json::from_value(serde_json::Value::String(wire.into())).unwrap();
        assert_eq!(back, state);
    }
    // Optional McpServerStatus fields have defaults when omitted.
    let minimal = r#"{"id":"s","transport":"stdio","enabled":true,"state":"stopped","connected":false}"#;
    let parsed: McpServerStatus = serde_json::from_str(minimal).unwrap();
    assert!(parsed.tools.is_empty());
    assert!(parsed.error.is_none());
    assert!(parsed.source_profile.is_none());

    let empty_profiles = r#"{"result":"profiles","data":[]}"#;
    let _: Response = serde_json::from_str(empty_profiles).unwrap();
}

#[test]
fn reconnect_stats_and_logging_roundtrip() {
    let info = SessionInfo {
        id: "s1".into(),
        profile_id: "p".into(),
        state: SessionState::Reconnecting,
        connection_type: ConnectionType::Local,
        profile_revision: 2,
        recording: true,
        display_name: "Dev".into(),
        alias: None,
    };
    for req in [
        Request::SessionReconnect { session_id: "s1".into() },
        Request::SessionStats { session_id: "s1".into() },
        Request::SessionLogging { session_id: "s1".into(), enabled: Some(true) },
        Request::SessionLogging { session_id: "s1".into(), enabled: None },
    ] {
        let json = serde_json::to_string(&req).unwrap();
        let back: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
    }
    let defaults: Request =
        serde_json::from_str(r#"{"method":"sessionLogging","params":{"session_id":"s1"}}"#).unwrap();
    assert!(matches!(defaults, Request::SessionLogging { enabled: None, .. }));

    let resp = Response::SessionReconnect { accepted: true, session: info.clone() };
    let json = serde_json::to_string(&resp).unwrap();
    assert!(json.contains(r#""result":"sessionReconnect""#), "{json}");
    let back: Response = serde_json::from_str(&json).unwrap();
    match back {
        Response::SessionReconnect { accepted, session } => {
            assert!(accepted);
            assert!(session.recording);
            assert_eq!(session.state, SessionState::Reconnecting);
        }
        other => panic!("unexpected: {other:?}"),
    }

    let stats = Response::SessionStats {
        session_id: "s1".into(),
        stats: SessionStats {
            input_bytes: 10,
            output_bytes: 20,
            control_events: 3,
            oob_events: 1,
            oob_bytes: 8,
        },
    };
    let json = serde_json::to_string(&stats).unwrap();
    assert!(json.contains(r#""result":"sessionStats""#), "{json}");
    let back: Response = serde_json::from_str(&json).unwrap();
    match back {
        Response::SessionStats { stats, .. } => {
            assert_eq!(stats.output_bytes, 20);
            assert_eq!(stats.oob_events, 1);
        }
        other => panic!("unexpected: {other:?}"),
    }

    let log = Response::SessionLogging { session_id: "s1".into(), recording: true };
    let json = serde_json::to_string(&log).unwrap();
    assert!(json.contains(r#""result":"sessionLogging""#), "{json}");
    let back: Response = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Response::SessionLogging { recording: true, .. }));

    // Optional `recording` field defaults to false.
    let minimal = r#"{"id":"s1","profile_id":"p","state":"Connected","connection_type":"local","profile_revision":1}"#;
    let parsed: SessionInfo = serde_json::from_str(minimal).unwrap();
    assert!(!parsed.recording);
}

#[test]
fn session_history_request_and_response_roundtrip_with_defaults() {
    let req = Request::SessionHistory { session_id: "s1".into(), max_lines: 0 };
    let json = serde_json::to_string(&req).unwrap();
    assert!(json.contains(r#""method":"sessionHistory""#), "{json}");
    assert!(!json.contains("max_lines"), "zero max_lines is omitted: {json}");
    let back: Request = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Request::SessionHistory { max_lines: 0, .. }));

    let defaulted: Request =
        serde_json::from_str(r#"{"method":"sessionHistory","params":{"session_id":"s1"}}"#).unwrap();
    assert!(matches!(defaulted, Request::SessionHistory { max_lines: 0, .. }));

    let resp = Response::History(TerminalHistory {
        session_id: "s1".into(),
        seq: 4,
        revision: 1,
        cols: 80,
        lines: vec![LineDelta {
            row: 0,
            runs: vec![GlyphRun { column: 0, text: "hello".into(), style: 0 }],
        }],
        styles: StyleTableUpdate::default(),
        total_lines: 1,
        truncated: false,
    });
    let json = serde_json::to_string(&resp).unwrap();
    assert!(json.contains(r#""result":"history""#), "{json}");
    let back: Response = serde_json::from_str(&json).unwrap();
    match back {
        Response::History(h) => {
            assert_eq!(h.session_id, "s1");
            assert_eq!(h.lines.len(), 1);
            assert_eq!(h.lines[0].runs[0].text, "hello");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn sdk_and_plugin_client_sources_use_lowercase_wire_names() {
    for (source, wire) in [
        (ClientSource::Gui, "gui"),
        (ClientSource::Cli, "cli"),
        (ClientSource::Mcp, "mcp"),
        (ClientSource::Sdk, "sdk"),
        (ClientSource::Plugin, "plugin"),
    ] {
        assert_eq!(serde_json::to_value(source).unwrap(), serde_json::Value::String(wire.into()));
        let back: ClientSource =
            serde_json::from_value(serde_json::Value::String(wire.into())).unwrap();
        assert_eq!(back, source);
    }

    // Source travels through input/command.run envelopes and survives
    // parsing when unknown extra fields are present.
    let input = Request::SessionInput {
        session_id: "s1".into(),
        target: Target::Session("s1".into()),
        data_base64: "ZWNobyBoaQ==".into(),
        source: ClientSource::Sdk,
    };
    let json = serde_json::to_string(&input).unwrap();
    assert!(json.contains(r#""source":"sdk""#), "{json}");
    let back: Request = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Request::SessionInput { source: ClientSource::Sdk, .. }));

    let cmd = Request::CommandRun {
        profile_id: "p".into(),
        command_id: "c".into(),
        args: Default::default(),
        target: Target::Active,
        source: ClientSource::Plugin,
    };
    let json = serde_json::to_string(&cmd).unwrap();
    assert!(json.contains(r#""source":"plugin""#), "{json}");
    let back: Request = serde_json::from_str(&json).unwrap();
    assert!(matches!(back, Request::CommandRun { source: ClientSource::Plugin, .. }));
}

#[test]
fn system_hello_is_the_single_strict_handshake() {
    let hello = Request::SystemHello {
        client_name: "gui".into(),
        client_source: ClientSource::Gui,
        protocol_version: PROTOCOL_VERSION,
    };
    let json = serde_json::to_string(&hello).unwrap();
    assert!(json.contains(r#""method":"systemHello""#), "{json}");
    let back: Request = serde_json::from_str(&json).unwrap();
    assert!(matches!(
        back,
        Request::SystemHello {
            client_source: ClientSource::Gui,
            protocol_version: PROTOCOL_VERSION,
            ..
        }
    ));
    // protocol_version is mandatory; removed negotiate method is rejected.
    assert!(serde_json::from_str::<Request>(
        r#"{"method":"systemHello","params":{"client_name":"gui","client_source":"gui"}}"#
    )
    .is_err());
    assert!(serde_json::from_str::<Request>(
        r#"{"method":"systemNegotiate","params":{"client_name":"sdk","client_source":"sdk","protocol_version":1}}"#
    )
    .is_err());
}

#[test]
fn unknown_methods_and_events_are_rejected() {
    assert!(serde_json::from_str::<Request>(
        r#"{"method":"mcpInvoke","params":{"server_id":"s","tool":"t","args_json":"{}"}}"#
    )
    .is_err());
    assert!(serde_json::from_str::<Request>(r#"{"method":"mcpStatus"}"#).is_err());
    assert!(serde_json::from_str::<Event>(
        r#"{"event":"futureEvent","data":{"x":1}}"#
    )
    .is_err());
    assert!(serde_json::from_str::<PluginKind>("\"builtin\"").is_err());
}

#[test]
fn plugin_and_hook_messages_roundtrip_with_additive_defaults() {
    for (source, wire) in [
        (ClientSource::Gui, "gui"),
        (ClientSource::Cli, "cli"),
        (ClientSource::Mcp, "mcp"),
        (ClientSource::Sdk, "sdk"),
        (ClientSource::Plugin, "plugin"),
    ] {
        assert_eq!(serde_json::to_value(source).unwrap(), serde_json::json!(wire));
        let back: ClientSource = serde_json::from_value(serde_json::json!(wire)).unwrap();
        assert_eq!(back, source);
    }
    // Unknown source values are rejected (closed enum).
    assert!(serde_json::from_value::<ClientSource>(serde_json::json!("unknown")).is_err());

    let mut args = std::collections::BTreeMap::new();
    args.insert("k".to_string(), "v".to_string());
    let requests = vec![
        Request::PluginHello {
            plugin_id: "com.example.notifier".into(),
            manifest_digest: "abc".into(),
            sdk_version: "1.0.0".into(),
            api_version: "1".into(),
        },
        Request::PluginList,
        Request::PluginStatus { plugin_id: "com.example.notifier".into() },
        Request::PluginAction {
            plugin_id: "com.example.notifier".into(),
            action_id: "refresh".into(),
            session_id: Some("s1".into()),
            args,
        },
        Request::SessionRead {
            session_id: "s1".into(),
            max_lines: Some(10),
            max_bytes: Some(2048),
            filter: Some("error".into()),
        },
        Request::HooksSubscribe {
            events: vec!["session.opened".into()],
            session_id: None,
            profile_id: Some("dev".into()),
        },
        Request::HooksUnsubscribe,
    ];
    for req in requests {
        let json = serde_json::to_string(&req).unwrap();
        let back: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&req).unwrap());
    }
    // Sparse session.read params use safe defaults.
    let sparse: Request = serde_json::from_str(
        r#"{"method":"sessionRead","params":{"session_id":"s1"}}"#,
    )
    .unwrap();
    assert!(matches!(
        sparse,
        Request::SessionRead { max_lines: None, max_bytes: None, filter: None, .. }
    ));
    let wire = serde_json::to_string(&Request::HooksSubscribe {
        events: vec![],
        session_id: None,
        profile_id: None,
    })
    .unwrap();
    assert!(wire.contains(r#""method":"hooksSubscribe""#), "{wire}");
    assert!(serde_json::to_string(&Request::PluginAction {
        plugin_id: "p".into(),
        action_id: "a".into(),
        session_id: None,
        args: Default::default(),
    })
    .unwrap()
    .contains(r#""method":"pluginAction""#));

    let status = PluginStatus {
        id: "com.example.notifier".into(),
        name: "Notifier".into(),
        version: "1.2.0".into(),
        description: Some("demo".into()),
        manifest_digest: "digest".into(),
        kind: PluginKind::Wasm,
        targets: vec![PluginTarget::Core],
        enabled: true,
        valid: true,
        state: PluginRuntimeState::Running,
        declared_operations: vec!["session.read".into()],
        declared_events: vec!["session.opened".into()],
        granted_operations: vec!["session.read".into()],
        granted_events: vec![],
        effective_operations: vec!["session.read".into()],
        effective_events: vec![],
        diagnostics: vec![PluginDiagnostic {
            severity: "warning".into(),
            code: "plugin.manifest.unknown_contribution".into(),
            message: "ignored".into(),
            path: "/contributes/x".into(),
        }],
        contributions: PluginContributions {
            toolbar: vec![PluginToolbarItem {
                id: "refresh".into(),
                label: "Refresh".into(),
                icon: Some("refresh".into()),
                location: "session_toolbar_more".into(),
                action: "refresh".into(),
                tooltip: None,
            }],
            actions: vec![PluginActionItem {
                id: "refresh".into(),
                label: Some("Refresh".into()),
                description: None,
            }],
            ..Default::default()
        },
        last_error: None,
        restart_count: 1,
        audit: vec![PluginAuditEntry {
            at_ms: 1,
            plugin_id: "com.example.notifier".into(),
            operation: "session.read".into(),
            outcome: "ok".into(),
            detail: None,
        }],
    };
    let resp = Response::PluginList { plugins: vec![status.clone()] };
    let json = serde_json::to_string(&resp).unwrap();
    assert!(json.contains(r#""result":"pluginList""#), "{json}");
    let back: Response = serde_json::from_str(&json).unwrap();
    match back {
        Response::PluginList { plugins } => {
            assert_eq!(plugins.len(), 1);
            assert_eq!(plugins[0].state, PluginRuntimeState::Running);
            assert_eq!(plugins[0].contributions.toolbar[0].action, "refresh");
        }
        other => panic!("unexpected: {other:?}"),
    }
    // Optional status fields use defaults.
    let minimal = r#"{"id":"p","name":"P","version":"1.0.0"}"#;
    let parsed: PluginStatus = serde_json::from_str(minimal).unwrap();
    assert!(!parsed.enabled);
    assert_eq!(parsed.state, PluginRuntimeState::Disabled);
    assert!(parsed.diagnostics.is_empty());
    assert!(parsed.contributions.toolbar.is_empty());
    assert!(parsed.contributions.command_bar.is_none());
    assert!(parsed.contributions.cli_commands.is_empty());
    assert!(parsed.audit.is_empty());
    assert_eq!(parsed.kind, PluginKind::External);
    assert!(parsed.targets.is_empty());

    // Contribution fields round-trip; status_bar items
    // default slot/order/kind/toggle.
    let extended: Response = serde_json::from_str(
        r#"{"result":"pluginList","data":{"plugins":[{"id":"p","name":"P","version":"1.0.0","kind":"wasm","targets":["core"],"contributions":{"status_bar":[{"id":"rec","icon":"record","action":"toggle","slot":"right","order":40,"kind":"toggle","toggle":"recording"}],"command_bar":{"id":"command-bar","placeholder":"输入命令","show_input":true,"quick_commands":[{"id":"clear","name":"清屏","command":"clear"}],"data_file":"session_state.json"},"cli_commands":[{"id":"logs","about":"列出日志"}]}}]}}"#,
    )
    .unwrap();
    match extended {
        Response::PluginList { plugins } => {
            let p = &plugins[0];
            assert_eq!(p.kind, PluginKind::Wasm);
            assert_eq!(p.targets, vec![PluginTarget::Core]);
            assert_eq!(p.contributions.status_bar[0].slot, "right");
            assert_eq!(p.contributions.status_bar[0].order, 40);
            assert_eq!(p.contributions.status_bar[0].kind.as_deref(), Some("toggle"));
            assert_eq!(p.contributions.status_bar[0].toggle.as_deref(), Some("recording"));
            let cb = p.contributions.command_bar.as_ref().unwrap();
            assert!(cb.show_input);
            assert_eq!(cb.data_file.as_deref(), Some("session_state.json"));
            assert_eq!(cb.quick_commands[0].command, "clear");
            assert_eq!(p.contributions.cli_commands[0].id, "logs");
        }
        other => panic!("unexpected: {other:?}"),
    }
    let minimal_bar: PluginStatusBarItem = serde_json::from_str(
        r#"{"id":"item","text":"Hi","icon":"terminal","action":"greet"}"#,
    )
    .unwrap();
    assert_eq!(minimal_bar.slot, "right");
    assert_eq!(minimal_bar.order, 0);
    assert!(minimal_bar.kind.is_none() && minimal_bar.toggle.is_none());

    let action = Response::PluginAction(PluginActionResult {
        plugin_id: "com.example.notifier".into(),
        action_id: "refresh".into(),
        request_id: "act-1".into(),
        ok: true,
        message: Some("done".into()),
        elapsed_ms: 12,
        data: Some(serde_json::json!({"recording": true})),
    });
    let json = serde_json::to_string(&action).unwrap();
    assert!(json.contains(r#""result":"pluginAction""#), "{json}");
    assert!(json.contains(r#""data":{"recording":true}"#), "{json}");
    let _: Response = serde_json::from_str(&json).unwrap();
    let minimal_action: PluginActionResult = serde_json::from_str(
        r#"{"plugin_id":"p","action_id":"a","request_id":"r","ok":true,"elapsed_ms":1}"#,
    )
    .unwrap();
    assert!(minimal_action.data.is_none());

    let read = Response::SessionRead(SessionReadResult {
        session_id: "s1".into(),
        seq: 7,
        text: "line".into(),
        line_count: 1,
        byte_len: 4,
        truncated: false,
    });
    let json = serde_json::to_string(&read).unwrap();
    assert!(json.contains(r#""result":"sessionRead""#), "{json}");
    let _: Response = serde_json::from_str(&json).unwrap();

    let subscribed = Response::HooksSubscribed { events: vec!["session.opened".into()] };
    let json = serde_json::to_string(&subscribed).unwrap();
    assert!(json.contains(r#""result":"hooksSubscribed""#), "{json}");

    let hook = Event::HookEvent(HookEvent {
        id: "evt_1".into(),
        seq: 42,
        name: "session.state_changed".into(),
        version: HOOK_EVENT_VERSION,
        emitted_at_ms: 1760000000000,
        plugin_id: None,
        session_id: Some("s-1".into()),
        profile_id: Some("dev-server".into()),
        data: serde_json::json!({"state": "Disconnected"}),
    });
    let json = serde_json::to_string(&hook).unwrap();
    assert!(json.contains(r#""event":"hookEvent""#), "{json}");
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["data"]["name"], "session.state_changed");
    assert_eq!(value["data"]["version"], 1);
    assert_eq!(value["data"]["seq"], 42);
    let back: Event = serde_json::from_str(&json).unwrap();
    match back {
        Event::HookEvent(h) => {
            assert_eq!(h.seq, 42);
            assert_eq!(h.session_id.as_deref(), Some("s-1"));
            assert_eq!(h.profile_id.as_deref(), Some("dev-server"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn plugin_permission_helpers_enforce_curated_allowlist_and_ids() {
    assert!(is_known_plugin_operation("session.read"));
    assert!(is_known_plugin_operation("hooks.subscribe"));
    assert!(!is_known_plugin_operation("profile.read"));
    assert!(!is_known_plugin_operation("secret.resolve"));
    assert!(is_known_plugin_event("terminal.output"));
    assert!(is_known_plugin_event("session.state_changed"));
    assert!(!is_known_plugin_event("plugin.error"));
    for forbidden in [
        "secret.resolve",
        "keychain.read",
        "credential.get",
        "profile.secret",
        "mcp.token",
        "password.read",
    ] {
        assert!(is_plugin_forbidden_permission(forbidden), "{forbidden}");
    }
    assert!(!is_plugin_forbidden_permission("session.read"));

    assert!(is_valid_plugin_id("com.example.notifier"));
    assert!(is_valid_plugin_id("my-plugin_1"));
    assert!(!is_valid_plugin_id(""));
    assert!(!is_valid_plugin_id("Com.Example"));
    assert!(!is_valid_plugin_id("../escape"));
    assert!(!is_valid_plugin_id(&"a".repeat(129)));

    assert!(is_valid_contribution_id("refresh-btn"));
    assert!(!is_valid_contribution_id("-bad"));
    assert!(!is_valid_contribution_id("has space"));
    // Hard caps stay bounded.
    assert_eq!(SESSION_READ_MAX_LINES, 200);
    assert_eq!(SESSION_READ_MAX_BYTES, 64 * 1024);
    assert!(SESSION_READ_DEFAULT_LINES <= SESSION_READ_MAX_LINES);
    assert!(SESSION_READ_DEFAULT_BYTES <= SESSION_READ_MAX_BYTES);
}

#[test]
fn sync_requests_redact_password_in_debug_and_serialize_status() {
    let secret = "hunter2-sync-secret";
    let request = Request::SyncSetPassword {
        password: SecretInput::new(secret),
    };
    let debug = format!("{request:?}");
    assert!(debug.contains("<redacted>"), "{debug}");
    assert!(!debug.contains(secret), "debug leaked password: {debug}");
    let wire = serde_json::to_string(&request).unwrap();
    assert!(wire.contains(r#""method":"syncSetPassword""#), "{wire}");
    assert!(wire.contains(secret), "wire must carry the password to Core");
    match serde_json::from_str::<Request>(&wire).unwrap() {
        Request::SyncSetPassword { password } => assert_eq!(password.expose(), secret),
        other => panic!("unexpected request: {other:?}"),
    }

    let status = SyncStatus {
        enabled: true,
        mode: "webdav".into(),
        auto_sync: false,
        phase: "conflict".into(),
        last_sync_unix_secs: Some(1_700_000_000),
        uploaded: 1,
        downloaded: 2,
        deleted_local: 3,
        deleted_remote: 4,
        conflicts: vec![SyncConflict {
            file: "work.yaml".into(),
            base_hash: Some("a".repeat(64)),
            local_hash: "b".repeat(64),
            remote_hash: "c".repeat(64),
        }],
        error_code: Some("sync_auth_failed".into()),
        error_message: Some("WebDAV authentication failed (HTTP 401)".into()),
        password_configured: true,
    };
    let wire = serde_json::to_string(&Event::SyncStatus(status.clone())).unwrap();
    assert!(wire.contains(r#""event":"syncStatus""#), "{wire}");
    assert!(!wire.contains(secret));
    match serde_json::from_str::<Event>(&wire).unwrap() {
        Event::SyncStatus(back) => assert_eq!(back, status),
        other => panic!("unexpected event: {other:?}"),
    }
}
