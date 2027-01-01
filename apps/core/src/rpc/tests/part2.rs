use super::*;


#[tokio::test]
async fn session_logging_toggle_and_default_on_flag_record_output() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let yaml = format!(
        "schema_version: 1\nid: local-log\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
    );
    let logs = tempfile::tempdir().unwrap();
    let log_dir = logs.path().display().to_string().replace('\\', "/");
    let global = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: false\n    dir: '{log_dir}'\n    format: text\n"
    );
    let (_dir, state) = core_state(&[("global.yaml", global.as_str()), ("local-log.yaml", yaml.as_str())]);
    let info = match call(&state, Request::SessionOpen { profile_id: "local-log".into(), background: false }).await {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(!info.recording, "default config has recording off");
    match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: None }).await {
        Response::SessionLogging { recording: false, .. } => {}
        other => panic!("unexpected logging query: {other:?}"),
    }
    // Toggle live recording on through the same RPC the GUI status bar uses.
    match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(true) }).await {
        Response::SessionLogging { recording: true, .. } => {}
        other => panic!("unexpected logging enable: {other:?}"),
    }
    match call(&state, Request::SessionList).await {
        Response::Sessions(list) => {
            let s = list.iter().find(|s| s.id == info.id).unwrap();
            assert!(s.recording, "SessionInfo must reflect live recording state");
        }
        other => panic!("unexpected session list: {other:?}"),
    }
    let marker = "LOG_RECORD_MARKER_ABC";
    let _ = call(
        &state,
        Request::SessionInput {
            session_id: info.id.clone(),
            target: Target::Session(info.id.clone()),
            data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
            source: ClientSource::Cli,
        },
    )
    .await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        if snapshot_text(&snap).contains(marker) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "marker never rendered");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(false) }).await {
        Response::SessionLogging { recording: false, .. } => {}
        other => panic!("unexpected logging disable: {other:?}"),
    }
    call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let contents: Vec<String> = std::fs::read_dir(logs.path())
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                    .collect()
            })
            .unwrap_or_default();
        if contents.iter().any(|c| c.contains(marker)) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "manual recording did not write marker into {log_dir}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }

    // Persistent default-on flag (`global.logging.sessions.enabled: true`):
    // a new session starts recording automatically and reports it.
    let logs2 = tempfile::tempdir().unwrap();
    let log_dir2 = logs2.path().display().to_string().replace('\\', "/");
    let global_on = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: true\n    dir: '{log_dir2}'\n    format: text\n"
    );
    let (_dir2, state2) = core_state(&[("global.yaml", global_on.as_str()), ("local-log.yaml", yaml.as_str())]);
    let info2 = match call(&state2, Request::SessionOpen { profile_id: "local-log".into(), background: false }).await {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(info2.recording, "default-on flag must start recording on open");
    match call(&state2, Request::SessionLogging { session_id: info2.id.clone(), enabled: None }).await {
        Response::SessionLogging { recording: true, .. } => {}
        other => panic!("unexpected default-on logging query: {other:?}"),
    }
    let marker2 = "DEFAULT_ON_MARKER_XYZ";
    let _ = call(
        &state2,
        Request::SessionInput {
            session_id: info2.id.clone(),
            target: Target::Session(info2.id.clone()),
            data_base64: BASE64.encode(format!("echo {marker2}\r").as_bytes()),
            source: ClientSource::Cli,
        },
    )
    .await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let snap = state2.supervisor.snapshot(&info2.id).await.unwrap();
        if snapshot_text(&snap).contains(marker2) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "default-on marker never rendered");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    call(&state2, Request::SessionClose { session_id: info2.id.clone() }).await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let contents: Vec<String> = std::fs::read_dir(logs2.path())
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                    .collect()
            })
            .unwrap_or_default();
        if contents.iter().any(|c| c.contains(marker2)) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "default-on recording did not write marker into {log_dir2}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
}


#[tokio::test]
async fn session_logging_writes_timestamp_template_and_group_directory() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let logs = tempfile::tempdir().unwrap();
    let log_dir = logs.path().display().to_string().replace('\\', "/");
    let yaml = format!(
        "schema_version: 1\nid: local-group-log\nkind: terminal\ngroup: work\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
    );
    let global = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  timezone: utc\n  sessions:\n    feature_enabled: true\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n    timestamps: true\n    timestamp_template: '{{epoch}} {{date}} {{time}} {{offset}}'\n    filename_template: 'core-{{group}}-{{session}}'\n    group_dirs: true\n    scope: output\n"
    );
    let (_dir, state) = core_state(&[
        ("global.yaml", global.as_str()),
        ("local-group-log.yaml", yaml.as_str()),
    ]);
    let info = match call(
        &state,
        Request::SessionOpen {
            profile_id: "local-group-log".into(),
            background: false,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(info.recording, "enabled=true records by default");
    let marker = "GROUP_LOG_TIMESTAMP_MARKER";
    let _ = call(
        &state,
        Request::SessionInput {
            session_id: info.id.clone(),
            target: Target::Session(info.id.clone()),
            data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
            source: ClientSource::Cli,
        },
    )
    .await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        if snapshot_text(&snap).contains(marker) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "marker never rendered");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
    let group_dir = logs.path().join("work");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut found: Option<String> = None;
    while tokio::time::Instant::now() < deadline {
        if let Ok(rd) = std::fs::read_dir(&group_dir) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Ok(content) = std::fs::read_to_string(entry.path()) {
                    if content.contains(marker) {
                        assert!(
                            name.starts_with(&format!("core-work-{}.", info.id)),
                            "filename template must render group/session: {name}"
                        );
                        found = Some(content);
                        break;
                    }
                }
            }
        }
        if found.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    let content = found.expect("log file written under group directory");
    let marker_line = content
        .lines()
        .find(|line| line.contains(marker))
        .expect("marker line present");
    // `<epoch> <YYYY-MM-DD> <HH:MM:SS> Z <message>`
    let parts: Vec<&str> = marker_line.splitn(5, ' ').collect();
    assert_eq!(parts.len(), 5, "{marker_line}");
    assert!(parts[0].chars().all(|c| c.is_ascii_digit()), "{marker_line}");
    assert_eq!(parts[1].len(), 10, "{marker_line}");
    assert_eq!(parts[2].len(), 8, "{marker_line}");
    assert_eq!(parts[3], "Z", "{marker_line}");
    assert!(parts[4].contains(marker), "{marker_line}");
}


#[tokio::test]
async fn logging_is_native_core_feature_and_builtin_style_ids_are_not_plugins() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let yaml = format!(
        "schema_version: 1\nid: local-native-log\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
    );
    let logs = tempfile::tempdir().unwrap();
    let log_dir = logs.path().display().to_string().replace('\\', "/");
    // `plugins.entries.com.rabby.builtin.*` are ordinary config entries
    // with no matching discovered plugin; they never produce builtin plugins.
    let global = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: false\n    dir: '{log_dir}'\n    format: text\nplugins:\n  entries:\n    com.rabby.builtin.logging:\n      enabled: false\n      operations: []\n      events: []\n    com.rabby.builtin.command-bar:\n      enabled: false\n      operations: []\n      events: []\n"
    );
    let (dir, state) = core_state(&[
        ("global.yaml", global.as_str()),
        ("local-native-log.yaml", yaml.as_str()),
    ]);

    // No builtin plugins appear in plugin.list / plugin.status.
    let plugins = match call(&state, Request::PluginList).await {
        Response::PluginList { plugins } => plugins,
        other => panic!("unexpected plugin list: {other:?}"),
    };
    assert!(
        !plugins.iter().any(|p| p.id.starts_with("com.rabby.builtin.")),
        "builtin plugins must not be listed: {plugins:?}"
    );
    let (code, _) = expect_error(
        call(
            &state,
            Request::PluginStatus {
                plugin_id: "com.rabby.builtin.logging".into(),
            },
        )
        .await,
    );
    assert_eq!(code, "plugin_not_found");

    // Native session.logging works regardless of plugin entries.
    let info = match call(
        &state,
        Request::SessionOpen {
            profile_id: "local-native-log".into(),
            background: false,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(!info.recording);
    match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(true) }).await {
        Response::SessionLogging { recording: true, .. } => {}
        other => panic!("unexpected logging enable: {other:?}"),
    }
    let marker = "NATIVE_LOG_MARKER";
    let _ = call(
        &state,
        Request::SessionInput {
            session_id: info.id.clone(),
            target: Target::Session(info.id.clone()),
            data_base64: BASE64.encode(format!("echo {marker}\r").as_bytes()),
            source: ClientSource::Cli,
        },
    )
    .await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        let snap = state.supervisor.snapshot(&info.id).await.unwrap();
        if snapshot_text(&snap).contains(marker) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "marker never rendered");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: Some(false) }).await {
        Response::SessionLogging { recording: false, .. } => {}
        other => panic!("unexpected logging disable: {other:?}"),
    }
    call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let contents: Vec<String> = std::fs::read_dir(logs.path())
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                    .collect()
            })
            .unwrap_or_default();
        if contents.iter().any(|c| c.contains(marker)) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "native session logging did not write marker into {log_dir}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }

    // Plugin entries do not block native logging hot reloads.
    let global_default_on = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: true\n    dir: '{log_dir}'\n    format: text\nplugins:\n  entries:\n    com.rabby.builtin.logging:\n      enabled: false\n      operations: []\n      events: []\n"
    );
    std::fs::write(dir.path().join("global.yaml"), &global_default_on).unwrap();
    state.store.reload().unwrap();
    state.reload_plugins().await;
    let info2 = match call(
        &state,
        Request::SessionOpen {
            profile_id: "local-native-log".into(),
            background: false,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("session open failed: {other:?}"),
    };
    assert!(info2.recording, "global.logging.sessions.enabled=true must auto-record");
    match call(&state, Request::SessionLogging { session_id: info2.id.clone(), enabled: None }).await {
        Response::SessionLogging { recording: true, .. } => {}
        other => panic!("unexpected logging query: {other:?}"),
    }
    call(&state, Request::SessionClose { session_id: info2.id.clone() }).await;
}


#[tokio::test]
async fn session_logging_feature_master_switch_blocks_auto_and_explicit_recording() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let yaml = format!(
        "schema_version: 1\nid: local-log-master\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
    );
    let logs = tempfile::tempdir().unwrap();
    let log_dir = logs.path().display().to_string().replace('\\', "/");
    let global_off = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: false\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n"
    );
    let (dir, state) = core_state(&[
        ("global.yaml", global_off.as_str()),
        ("local-log-master.yaml", yaml.as_str()),
    ]);
    let info = match call(
        &state,
        Request::SessionOpen {
            profile_id: "local-log-master".into(),
            background: false,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(
        !info.recording,
        "feature_enabled=false must suppress default-on auto recording"
    );
    let (code, _) = expect_error(
        call(
            &state,
            Request::SessionLogging {
                session_id: info.id.clone(),
                enabled: Some(true),
            },
        )
        .await,
    );
    assert_eq!(code, "logging_disabled");
    match call(&state, Request::SessionLogging { session_id: info.id.clone(), enabled: None }).await {
        Response::SessionLogging { recording: false, .. } => {}
        other => panic!("unexpected logging query: {other:?}"),
    }

    // Hot reload: enabling the feature lets a new session auto-record;
    // turning the master switch off again stops active recordings.
    let global_on = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n"
    );
    std::fs::write(dir.path().join("global.yaml"), &global_on).unwrap();
    state.store.reload().unwrap();
    assert!(state.session_logging_feature_enabled());
    let info2 = match call(
        &state,
        Request::SessionOpen {
            profile_id: "local-log-master".into(),
            background: false,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(info2.recording, "feature_enabled=true restores auto recording");
    let global_stop = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nlogging:\n  sessions:\n    feature_enabled: false\n    enabled: true\n    dir: '{log_dir}'\n    format: text\n"
    );
    std::fs::write(dir.path().join("global.yaml"), &global_stop).unwrap();
    state.store.reload().unwrap();
    state.reload_session_logging().await;
    match call(&state, Request::SessionLogging { session_id: info2.id.clone(), enabled: None }).await {
        Response::SessionLogging { recording: false, .. } => {}
        other => panic!("master switch off did not stop active recording: {other:?}"),
    }
    call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
    call(&state, Request::SessionClose { session_id: info2.id.clone() }).await;
}


#[tokio::test]
async fn system_shutdown_rpc_requests_graceful_shutdown_once_and_emits_event() {
    let (_dir, state) = core_state(&[]);
    assert!(!state.shutdown_requested());
    // Ordinary requests never request shutdown.
    let status = call(&state, Request::SystemStatus).await;
    assert!(matches!(status, Response::Status { .. }));
    assert!(!state.shutdown_requested());
    let mut events = state.events.subscribe();
    let response = call(&state, Request::SystemShutdown).await;
    assert!(matches!(response, Response::Ok), "unexpected: {response:?}");
    assert!(state.shutdown_requested());
    // Main loop wake-up signal is observable immediately.
    tokio::time::timeout(std::time::Duration::from_secs(1), state.wait_for_shutdown())
        .await
        .expect("shutdown notification triggered");
    // Running the same graceful shutdown path closes sessions and emits
    // `core.shutdown` before exiting.
    let closed = state.shutdown(std::time::Duration::ZERO).await;
    assert_eq!(closed, 0);
    let mut saw_shutdown = false;
    while let Ok(ev) = events.try_recv() {
        if matches!(ev, Event::CoreShutdown) {
            saw_shutdown = true;
        }
    }
    assert!(saw_shutdown, "system.shutdown must lead to core.shutdown broadcast");
    // Capability is advertised so clients can feature-detect the RPC.
    assert!(state.capabilities().iter().any(|c| c == "system.shutdown"));
}


#[tokio::test]
async fn graceful_shutdown_emits_core_shutdown_and_closes_sessions() {
    #[cfg(windows)]
    let program = "cmd.exe";
    #[cfg(not(windows))]
    let program = "/bin/sh";
    let yaml = format!(
        "schema_version: 1\nid: local-shutdown\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
    );
    let (_dir, state) = core_state(&[("local-shutdown.yaml", yaml.as_str())]);
    let mut events = state.events.subscribe();
    let response = call(&state, Request::SessionOpen { profile_id: "local-shutdown".into(), background: false }).await;
    assert!(matches!(response, Response::Session(_)), "unexpected open response: {response:?}");
    assert_eq!(state.supervisor.session_count(), 1);
    let closed = state.shutdown(std::time::Duration::from_millis(50)).await;
    assert_eq!(closed, 1);
    assert_eq!(state.supervisor.session_count(), 0);
    let mut saw_shutdown = false;
    while let Ok(ev) = events.try_recv() {
        if matches!(ev, Event::CoreShutdown) {
            saw_shutdown = true;
        }
    }
    assert!(saw_shutdown, "core.shutdown event was not emitted before closing sessions");
}


#[tokio::test]
async fn system_shutdown_rpc_returns_ok_and_wakes_main_loop_waiter() {
    let (_dir, state) = core_state(&[]);
    let waiter = state.wait_for_shutdown();
    tokio::pin!(waiter);
    let response = call(&state, Request::SystemShutdown).await;
    assert!(matches!(response, Response::Ok), "unexpected response: {response:?}");
    tokio::time::timeout(std::time::Duration::from_millis(500), &mut waiter)
        .await
        .expect("system.shutdown must wake the Core main loop");
}


#[tokio::test]
async fn runtime_state_persists_session_metadata_and_updates_on_close() {
    #[cfg(windows)]
    let program = "cmd.exe";
    #[cfg(not(windows))]
    let program = "/bin/sh";
    let state_dir = tempfile::tempdir().unwrap();
    let yaml = format!(
        "schema_version: 1\nid: local-persist\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
    );
    let (_profiles, state) =
        core_state_with_runtime_state(&[("local-persist.yaml", yaml.as_str())], state_dir.path());
    let response = call(&state, Request::SessionOpen { profile_id: "local-persist".into(), background: false }).await;
    let info = match response {
        Response::Session(info) => info,
        other => panic!("unexpected open response: {other:?}"),
    };
    let store = RuntimeStateStore::new(state_dir.path());
    let persisted = store.load().unwrap().expect("state file written on session open");
    assert_eq!(persisted.schema_version, rabby_session::RUNTIME_STATE_SCHEMA_VERSION);
    assert_eq!(persisted.sessions.len(), 1);
    assert_eq!(persisted.sessions[0].id, info.id);
    assert_eq!(persisted.sessions[0].profile_id, "local-persist");
    assert_eq!(persisted.sessions[0].connection_type, ConnectionType::Local);
    assert_eq!(persisted.workspace.active_session_ids, vec![info.id.clone()]);

    let response = call(&state, Request::SessionClose { session_id: info.id.clone() }).await;
    assert!(matches!(response, Response::Ok));
    let after_close = store.load().unwrap().expect("state file still present");
    assert!(after_close.sessions.is_empty(), "closed session should be removed");
    assert!(after_close.workspace.active_session_ids.is_empty());
}


#[tokio::test]
async fn graceful_shutdown_preserves_restore_snapshot_in_state_file() {
    #[cfg(windows)]
    let program = "cmd.exe";
    #[cfg(not(windows))]
    let program = "/bin/sh";
    let state_dir = tempfile::tempdir().unwrap();
    let yaml = format!(
        "schema_version: 1\nid: local-restore-snap\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: {program}\n  cwd: \"~\"\n"
    );
    let (_profiles, state) = core_state_with_runtime_state(
        &[("local-restore-snap.yaml", yaml.as_str())],
        state_dir.path(),
    );
    let response = call(
        &state,
        Request::SessionOpen { profile_id: "local-restore-snap".into(), background: false },
    )
    .await;
    assert!(matches!(response, Response::Session(_)));
    assert_eq!(state.supervisor.session_count(), 1);
    let closed = state.shutdown(std::time::Duration::ZERO).await;
    assert_eq!(closed, 1);
    assert_eq!(state.supervisor.session_count(), 0);
    let persisted = RuntimeStateStore::new(state_dir.path()).load().unwrap().unwrap();
    assert_eq!(
        persisted.sessions.len(),
        1,
        "graceful shutdown must keep the pre-shutdown restore snapshot"
    );
    assert_eq!(persisted.sessions[0].profile_id, "local-restore-snap");
    assert_eq!(persisted.workspace.active_session_ids.len(), 1);
}


#[tokio::test]
async fn restore_reopens_only_profiles_with_restore_enabled() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let accepted_srv = Arc::clone(&accepted);
    let server = tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            accepted_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = socket.write_all(b"restored-banner\r\n").await;
            let mut buf = [0u8; 64];
            let _ = socket.read(&mut buf).await;
            let _ = socket.shutdown().await;
        }
    });
    let restore_yaml = format!(
        "schema_version: 1\nid: telnet-restore\nkind: terminal\nconnection:\n  type: telnet\n  host: 127.0.0.1\n  port: {port}\n  connect_timeout_seconds: 5\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: false\n    max_scrollback_mb: 16\n"
    );
    let no_restore_yaml = "schema_version: 1\nid: local-no-restore\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n";
    let state_dir = tempfile::tempdir().unwrap();
    let store = RuntimeStateStore::new(state_dir.path());
    store
        .save(&PersistedRuntimeState::capture(vec![
            rabby_protocol::SessionInfo {
                id: "s-old-1".into(),
                profile_id: "telnet-restore".into(),
                state: rabby_protocol::SessionState::Connected,
                connection_type: ConnectionType::Telnet,
                profile_revision: 1,
                recording: false,
                display_name: "restore".into(),
                alias: Some("Restored Telnet".into()),
            },
            rabby_protocol::SessionInfo {
                id: "s-old-2".into(),
                profile_id: "local-no-restore".into(),
                state: rabby_protocol::SessionState::Connected,
                connection_type: ConnectionType::Local,
                profile_revision: 1,
                recording: false,
                display_name: "no restore".into(),
                alias: None,
            },
            rabby_protocol::SessionInfo {
                id: "s-old-3".into(),
                profile_id: "missing-profile".into(),
                state: rabby_protocol::SessionState::Connected,
                connection_type: ConnectionType::Ssh,
                profile_revision: 1,
                recording: false,
                display_name: "missing".into(),
                alias: None,
            },
        ]))
        .unwrap();
    let (_profiles, state) = core_state_with_runtime_state(
        &[
            ("telnet-restore.yaml", restore_yaml.as_str()),
            ("local-no-restore.yaml", no_restore_yaml),
        ],
        state_dir.path(),
    );
    let summary = state.restore_from_state_store().await;
    assert_eq!(
        summary,
        RestoreSummary {
            restored: 1,
            skipped: 2,
            failed: 0
        }
    );
    assert_eq!(state.supervisor.session_count(), 1);
    let sessions = state.supervisor.list();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].profile_id, "telnet-restore");
    assert_eq!(
        sessions[0].id, "s-old-1",
        "restore reuses the persisted session id"
    );
    assert_eq!(sessions[0].alias.as_deref(), Some("Restored Telnet"));
    assert_eq!(sessions[0].display_name, "Restored Telnet");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let snap = state.supervisor.snapshot(&sessions[0].id).await.unwrap();
        if snapshot_text(&snap).contains("restored-banner") {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "restored session did not receive banner");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 1);
    // State file now reflects the newly restored session metadata.
    let persisted = store.load().unwrap().unwrap();
    assert_eq!(persisted.sessions.len(), 1);
    assert_eq!(persisted.sessions[0].profile_id, "telnet-restore");
    assert_eq!(persisted.sessions[0].id, "s-old-1");
    assert_eq!(persisted.sessions[0].alias.as_deref(), Some("Restored Telnet"));
    let response = call(
        &state,
        Request::SessionClose { session_id: sessions[0].id.clone() },
    )
    .await;
    assert!(matches!(response, Response::Ok));
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), server).await;
}


#[tokio::test]
async fn profile_rename_refreshes_open_session_display_name_unless_aliased() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let yaml = format!(
        "schema_version: 1\nid: rename-profile\nkind: terminal\nname: Old Name\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
    );
    let (_dir, state) = core_state(&[("rename-profile.yaml", yaml.as_str())]);
    let info = match call(
        &state,
        Request::SessionOpen {
            profile_id: "rename-profile".into(),
            background: false,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("unexpected open: {other:?}"),
    };
    assert_eq!(info.display_name, "Old Name");
    let updated = format!(
        "schema_version: 1\nid: rename-profile\nkind: terminal\nname: New Name\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\n"
    );
    let revision = state.store.entry("rename-profile").unwrap().revision;
    match call(
        &state,
        Request::ProfileSave {
            id: "rename-profile".into(),
            expected_revision: revision,
            content: updated.clone(),
        },
    )
    .await
    {
        Response::Saved { .. } => {}
        other => panic!("unexpected save: {other:?}"),
    }
    assert_eq!(
        state.supervisor.get_info(&info.id).unwrap().display_name,
        "New Name",
        "Profile rename refreshes default session name"
    );
    // Explicit alias wins over later Profile renames.
    match call(
        &state,
        Request::SessionRename {
            session_id: info.id.clone(),
            alias: Some("Pinned".into()),
        },
    )
    .await
    {
        Response::SessionRenamed(info) => assert_eq!(info.display_name, "Pinned"),
        other => panic!("unexpected rename: {other:?}"),
    }
    let revision = state.store.entry("rename-profile").unwrap().revision;
    let updated_again = updated.replace("New Name", "Third Name");
    match call(
        &state,
        Request::ProfileSave {
            id: "rename-profile".into(),
            expected_revision: revision,
            content: updated_again,
        },
    )
    .await
    {
        Response::Saved { .. } => {}
        other => panic!("unexpected save: {other:?}"),
    }
    let after = state.supervisor.get_info(&info.id).unwrap();
    assert_eq!(after.display_name, "Pinned");
    assert_eq!(after.alias.as_deref(), Some("Pinned"));
    call(&state, Request::SessionClose { session_id: info.id }).await;
}


#[tokio::test]
async fn restore_preserves_session_recording_alias_and_id() {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", "args: [\"/Q\"]");
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", "args: []");
    let profile_yaml = format!(
        "schema_version: 1\nid: restore-state\nkind: terminal\nname: Restore State\nconnection:\n  type: local\n  shell:\n    program: {program}\n    {args}\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: false\n    max_scrollback_mb: 16\n"
    );
    let logs = tempfile::tempdir().unwrap();
    let log_dir = logs.path().display().to_string().replace('\\', "/");
    let global_yaml = format!(
        "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: false\n    dir: '{log_dir}'\n    format: text\n"
    );
    let state_dir = tempfile::tempdir().unwrap();
    let (_profiles1, state1) = core_state_with_runtime_state(
        &[
            ("global.yaml", global_yaml.as_str()),
            ("restore-state.yaml", profile_yaml.as_str()),
        ],
        state_dir.path(),
    );
    let info = match call(
        &state1,
        Request::SessionOpen {
            profile_id: "restore-state".into(),
            background: false,
        },
    )
    .await
    {
        Response::Session(info) => info,
        other => panic!("expected session, got {other:?}"),
    };
    assert!(!info.recording);
    // Rename alias + enable live recording before graceful shutdown.
    match call(
        &state1,
        Request::SessionRename {
            session_id: info.id.clone(),
            alias: Some("  Build Shell  ".into()),
        },
    )
    .await
    {
        Response::SessionRenamed(renamed) => {
            assert_eq!(renamed.alias.as_deref(), Some("Build Shell"));
            assert_eq!(renamed.display_name, "Build Shell");
        }
        other => panic!("unexpected rename response: {other:?}"),
    }
    match call(
        &state1,
        Request::SessionLogging {
            session_id: info.id.clone(),
            enabled: Some(true),
        },
    )
    .await
    {
        Response::SessionLogging { recording: true, .. } => {}
        other => panic!("unexpected logging enable: {other:?}"),
    }
    state1.shutdown(std::time::Duration::ZERO).await;

    // Restart with a fresh Core state sharing the profile + state dirs.
    let (_profiles2, state2) = core_state_with_runtime_state(
        &[
            ("global.yaml", global_yaml.as_str()),
            ("restore-state.yaml", profile_yaml.as_str()),
        ],
        state_dir.path(),
    );
    let summary = state2.restore_from_state_store().await;
    assert_eq!(summary.restored, 1, "{summary:?}");
    let restored = state2
        .supervisor
        .list()
        .into_iter()
        .find(|s| s.id == info.id)
        .expect("restored session keeps its persisted id");
    assert_eq!(restored.id, info.id);
    assert_eq!(restored.profile_id, "restore-state");
    assert_eq!(restored.alias.as_deref(), Some("Build Shell"));
    assert_eq!(restored.display_name, "Build Shell");
    assert!(
        restored.recording,
        "persisted per-session recording=true must be restored"
    );
    match call(
        &state2,
        Request::SessionLogging {
            session_id: restored.id.clone(),
            enabled: None,
        },
    )
    .await
    {
        Response::SessionLogging { recording: true, .. } => {}
        other => panic!("unexpected restored logging query: {other:?}"),
    }
    // Clearing the alias via null restores automatic naming.
    match call(
        &state2,
        Request::SessionRename {
            session_id: restored.id.clone(),
            alias: None,
        },
    )
    .await
    {
        Response::SessionRenamed(renamed) => {
            assert_eq!(renamed.alias, None);
            assert_eq!(renamed.display_name, "Restore State");
        }
        other => panic!("unexpected rename clear response: {other:?}"),
    }
    call(
        &state2,
        Request::SessionClose {
            session_id: restored.id,
        },
    )
    .await;
}

#[tokio::test]
async fn global_save_with_gui_workspace_fields_keeps_session_log_dir() {
    let yaml = "schema_version: 1\nid: local-log\nkind: terminal\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n    args: [\"/Q\"]\n";
    let logs = tempfile::tempdir().unwrap();
    let log_dir = logs.path().display().to_string().replace('\\', "/");
    let global = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nworkspace:\n  default_profile: local-log\nlogging:\n  sessions:\n    enabled: false\n    dir: '{log_dir}'\n    format: text\n"
    );
    let (_dir, state) = core_state(&[("global.yaml", global.as_str()), ("local-log.yaml", yaml)]);
    // GUI startup patches workspace.open_profiles and
    // workspace.bottom_bar_visible_sessions into global.yaml via profile.save.
    let updated = format!(
        "schema_version: 1\nid: global\nkind: global\nname: Global\nworkspace:\n  default_profile: local-log\n  bottom_bar_height: 108\n  bottom_bar_hidden: false\n  open_profiles: [\"local-log\"]\n  bottom_bar_visible_sessions: []\nlogging:\n  sessions:\n    enabled: false\n    dir: '{log_dir}'\n    format: text\n"
    );
    match call(
        &state,
        Request::ProfileSave {
            id: "global".into(),
            expected_revision: 1,
            content: updated,
        },
    )
    .await
    {
        Response::Saved { revision: 2 } => {}
        other => panic!("unexpected global save response: {other:?}"),
    }
    let resolved = state
        .store
        .resolve("global")
        .expect("global Profile must resolve after GUI-style save");
    assert_eq!(
        resolved
            .profile
            .logging
            .as_ref()
            .and_then(|logging| logging.sessions.dir.as_deref()),
        Some(log_dir.as_str()),
        "profile.save must keep logging.sessions.dir in the resolved global config"
    );
    let effective = state.resolve_session_log(None, false);
    assert_eq!(effective.dir.as_deref(), Some(log_dir.as_str()));
    assert_eq!(effective.resolve_dir(), logs.path());
}
