use super::*;


#[tokio::test]
async fn quick_commands_profile_is_a_core_managed_user_override() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        rabby_profile_store::ProfileScope::User,
    )]));
    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel(256);
    let state = Arc::new(CoreState::new(store, supervisor, events));

    let Response::Profiles(summaries) = call(&state, Request::ProfileList).await else {
        panic!("expected profiles");
    };
    let quick = summaries
        .iter()
        .find(|profile| profile.id == "quick-commands")
        .expect("builtin quick-commands profile listed");
    assert_eq!(quick.kind, "quick-commands");

    let Response::Profile(doc) = call(
        &state,
        Request::ProfileRead { id: "quick-commands".into() },
    )
    .await
    else {
        panic!("expected quick-commands document");
    };
    assert!(doc.content.contains("kind: quick-commands"));
    assert!(doc.path.starts_with("builtin://"));

    // Builtin is read-only; first save requires materialising the override.
    let (code, _) = expect_error(
        call(
            &state,
            Request::ProfileSave {
                id: "quick-commands".into(),
                expected_revision: doc.revision,
                content: doc.content.clone(),
            },
        )
        .await,
    );
    assert_eq!(code, "builtin_read_only");

    let override_content = doc
        .content
        .replacen("enabled: true\n", "enabled: false\n", 1)
        .replace(
            "        command: help\n        enabled: true\n",
            "        command: help\n        enabled: false\n",
        );
    let Response::Saved { revision } = call(
        &state,
        Request::ProfileCreate {
            id: "quick-commands".into(),
            content: override_content,
        },
    )
    .await
    else {
        panic!("expected quick-commands create to succeed");
    };
    assert_eq!(revision, 1);

    let Response::Profile(created) = call(
        &state,
        Request::ProfileRead { id: "quick-commands".into() },
    )
    .await
    else {
        panic!("expected user quick-commands document");
    };
    assert!(created.content.contains("enabled: false"));
    assert!(!created.path.starts_with("builtin://"));

    let updated = created.content.replace("enabled: false", "enabled: true");
    let Response::Saved { revision } = call(
        &state,
        Request::ProfileSave {
            id: "quick-commands".into(),
            expected_revision: created.revision,
            content: updated,
        },
    )
    .await
    else {
        panic!("expected quick-commands save to succeed");
    };
    assert_eq!(revision, 2);
    let Response::Profile(saved) = call(
        &state,
        Request::ProfileRead { id: "quick-commands".into() },
    )
    .await
    else {
        panic!("expected saved quick-commands document");
    };
    assert!(saved.content.contains("enabled: true"));
    assert!(saved.content.contains("id: help"));
}


#[tokio::test]
async fn scrollback_resolution_and_session_history_follow_global_and_profile() {
    let global = "schema_version: 1\nid: global\nkind: global\nterminal:\n  scrollback_lines: 1000\n";
    let (_dir, state) = core_state(&[
        ("global.yaml", global),
        ("hist-default.yaml", &local_profile_yaml("hist-default", "")),
        (
            "hist-override.yaml",
            &local_profile_yaml("hist-override", "terminal:\n  scrollback_lines: 100000\n"),
        ),
        (
            "hist-invalid.yaml",
            &local_profile_yaml("hist-invalid", "terminal:\n  scrollback_lines: 50\n"),
        ),
    ]);
    let resolve = |id: &str| state.store.resolve(id).unwrap().profile;
    assert_eq!(state.effective_scrollback_lines(&resolve("hist-default")), 1_000);
    assert_eq!(state.effective_scrollback_lines(&resolve("hist-override")), 100_000);
    // Invalid Profile override falls back to the valid global value.
    assert_eq!(state.effective_scrollback_lines(&resolve("hist-invalid")), 1_000);

    // Core resolution feeds the session actor terminal model directly.
    let lines = |start: usize| -> Vec<u8> {
        (start..start + 1_500)
            .map(|i| format!("line-{i}\r\n"))
            .collect::<String>()
            .into_bytes()
    };
    let requested = state.effective_scrollback_lines(&resolve("hist-default"));
    let io = HistoryIo {
        chunks: std::collections::VecDeque::from(vec![lines(0)]),
        status: rabby_session::TransportStatus::Connected,
    };
    let info = state
        .supervisor
        .create_with_scrollback(
            "hist-default",
            ConnectionType::Local,
            1,
            || Ok(Box::new(io) as Box<dyn TerminalIo>),
            80,
            24,
            None,
            None,
            SessionMiddleware::default(),
            requested,
        )
        .unwrap();
    wait_snapshot_marker(&state, &info.id, "line-1499").await;
    let history = state.supervisor.history(&info.id, 0).await.unwrap();
    assert_eq!(history.total_lines, 1_000);
    state.supervisor.close(&info.id).await.unwrap();

    let requested = state.effective_scrollback_lines(&resolve("hist-override"));
    let io2 = HistoryIo {
        chunks: std::collections::VecDeque::from(vec![lines(2_000)]),
        status: rabby_session::TransportStatus::Connected,
    };
    let info2 = state
        .supervisor
        .create_with_scrollback(
            "hist-override",
            ConnectionType::Local,
            1,
            || Ok(Box::new(io2) as Box<dyn TerminalIo>),
            80,
            24,
            None,
            None,
            SessionMiddleware::default(),
            requested,
        )
        .unwrap();
    wait_snapshot_marker(&state, &info2.id, "line-3499").await;
    let history2 = state.supervisor.history(&info2.id, 0).await.unwrap();
    assert!(
        history2.total_lines > 1_000 && history2.total_lines < 1_500,
        "Profile override must increase retained history, got {}",
        history2.total_lines
    );
    state.supervisor.close(&info2.id).await.unwrap();

    // Invalid global value falls back to the default 10000.
    let (_dir2, state2) = core_state(&[
        ("global.yaml", "schema_version: 1\nid: global\nkind: global\nterminal:\n  scrollback_lines: 500\n"),
        ("hist-default.yaml", &local_profile_yaml("hist-default", "")),
    ]);
    let profile = state2.store.resolve("hist-default").unwrap().profile;
    assert_eq!(state2.effective_scrollback_lines(&profile), 10_000);
}


#[tokio::test]
async fn logging_binding_resolves_builtin_and_ssh_import_virtual_groups() {
    let auto_profiles = vec![
        rabby_profile_store::AutoProfile {
            id: "auto-ssh-dev".into(),
            name: "Dev".into(),
            origin: rabby_profile_store::AutoOrigin::SshConfig,
            content: "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: Dev\nconnection:\n  type: ssh\n  host: example.com\n  username: dev\n".into(),
        },
        rabby_profile_store::AutoProfile {
            id: "auto-shell-test".into(),
            name: "Shell".into(),
            origin: rabby_profile_store::AutoOrigin::Shell,
            content: "schema_version: 1\nid: auto-shell-test\nkind: terminal\nname: Shell\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n".into(),
        },
    ];
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("global.yaml"),
        "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: true\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("local-user.yaml"),
        local_profile_yaml("local-user", ""),
    )
    .unwrap();
    let store = ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        rabby_profile_store::ProfileScope::Extra,
    )])
    .with_auto_detector(Arc::new(move || auto_profiles.clone()));
    store.refresh_auto_blocking();
    let store = Arc::new(store);
    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel(64);
    let state = Arc::new(CoreState::new(store, supervisor, events));

    let builtin = state.store.resolve("windows-pwsh").unwrap().profile;
    let auto_ssh = state.store.resolve("auto-ssh-dev").unwrap().profile;
    let auto_shell = state.store.resolve("auto-shell-test").unwrap().profile;
    let user = state.store.resolve("local-user").unwrap().profile;
    assert_eq!(
        state.effective_profile_binding_group(&builtin).as_deref(),
        Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
    );
    assert_eq!(
        state.effective_profile_binding_group(&auto_ssh).as_deref(),
        Some(rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG)
    );
    assert_eq!(
        state.effective_profile_binding_group(&auto_shell).as_deref(),
        Some(rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN)
    );
    assert_eq!(state.effective_profile_binding_group(&user), None);

    // Global default-on recording must not auto-enable built-in/SSH groups.
    assert!(!state.resolve_session_log(Some(&builtin), false).enabled);
    assert!(!state.resolve_session_log(Some(&auto_ssh), false).enabled);
    assert!(!state.resolve_session_log(Some(&auto_shell), false).enabled);
    assert!(state.resolve_session_log(Some(&user), false).enabled);
    // Live status-bar forced enable still works for any session.
    assert!(state.resolve_session_log(Some(&builtin), true).enabled);

    let reload_global = |yaml: &str| {
        std::fs::write(dir.path().join("global.yaml"), yaml).unwrap();
        state.store.reload().unwrap();
    };
    reload_global(
        "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: true\n    group_defaults:\n      __builtin__: true\n      __sshconfig__: true\n",
    );
    assert!(state.resolve_session_log(Some(&builtin), false).enabled);
    assert!(state.resolve_session_log(Some(&auto_ssh), false).enabled);
    reload_global(
        "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    feature_enabled: true\n    enabled: false\n    profile_defaults:\n      windows-pwsh: true\n      auto-ssh-dev: true\n",
    );
    assert!(state.resolve_session_log(Some(&builtin), false).enabled);
    assert!(state.resolve_session_log(Some(&auto_ssh), false).enabled);
    assert!(!state.resolve_session_log(Some(&auto_shell), false).enabled);
    reload_global(
        "schema_version: 1\nid: global\nkind: global\nlogging:\n  sessions:\n    feature_enabled: false\n    enabled: true\n    profile_defaults:\n      windows-pwsh: true\n",
    );
    assert!(!state.resolve_session_log(Some(&builtin), false).enabled);
}

#[tokio::test]
async fn sftp_rpcs_reject_missing_session_without_leaking_secrets() {
    let (_dir, state) = core_state(&[]);
    let requests = vec![
        Request::SftpOpen { session_id: "s-missing".into() },
        Request::SftpList { session_id: "s-missing".into(), path: "/".into() },
        Request::SftpMkdir { session_id: "s-missing".into(), path: "/x".into() },
        Request::SftpRename { session_id: "s-missing".into(), from: "/a".into(), to: "/b".into(), overwrite: false },
        Request::SftpDelete { session_id: "s-missing".into(), path: "/a".into(), recursive: false },
        Request::SftpUpload { session_id: "s-missing".into(), local_paths: vec!["C:/a".into()], remote_dir: "/".into(), overwrite: false },
        Request::SftpDownload { session_id: "s-missing".into(), remote_paths: vec!["/a".into()], local_dir: "C:/tmp".into(), overwrite: false },
        Request::SftpStageDownload { session_id: "s-missing".into(), remote_paths: vec!["/a".into()] },
        Request::SftpCancel { session_id: "s-missing".into(), transfer_id: "t-1".into() },
        Request::SftpTransfers { session_id: "s-missing".into() },
        Request::ScpUpload { session_id: "s-missing".into(), local_paths: vec!["C:/a".into()], remote_target: "/tmp".into(), recursive: false, preserve_times: false },
        Request::ScpDownload { session_id: "s-missing".into(), remote_paths: vec!["/a".into()], local_target: "C:/tmp".into(), recursive: false },
    ];
    for req in requests {
        let name = audit_operation_name(&req);
        assert!(name.starts_with("sftp.") || name.starts_with("scp."), "audit name for {name}");
        assert!(matches!(plugin_decision(&req), PluginDecision::Denied("sftp")));
        let resp = call(&state, req).await;
        if let Response::Error { code, message, .. } = resp {
            assert!(
                code == "sftp_unavailable" || (code == "sftp_not_found" && name == "sftp.cancel"),
                "unexpected error code {code} for {name}"
            );
            assert!(!message.contains("secret://"));
        } else if let Response::SftpTransfers { transfers } = resp {
            assert!(transfers.is_empty());
        } else {
            panic!("unexpected response for SFTP RPC");
        }
    }
}

#[test]
fn sftp_list_and_internal_staging_bypass_the_connection_request_queue() {
    // Read-only directory navigation and internal drag-out staging must never
    // queue behind each other or behind recursive transfer preparation; this
    // was the root cause of subdirectory listings staying in "loading" after
    // hover-triggered staging requests flooded the serial queue.
    let list = Request::SftpList { session_id: "s-1".into(), path: "/home/u".into() };
    let stage = Request::SftpStageDownload {
        session_id: "s-1".into(),
        remote_paths: vec!["/home/u/big".into()],
    };
    let close = Request::SftpClose { session_id: "s-1".into() };
    let cancel = Request::SftpCancel { session_id: "s-1".into(), transfer_id: "t-1".into() };
    let transfers = Request::SftpTransfers { session_id: "s-1".into() };
    assert!(!sftp_request_serialized(&list));
    assert!(!sftp_request_serialized(&stage));
    assert!(!sftp_request_serialized(&close));
    assert!(!sftp_request_serialized(&cancel));
    assert!(!sftp_request_serialized(&transfers));

    let mkdir = Request::SftpMkdir { session_id: "s-1".into(), path: "/x".into() };
    let rename = Request::SftpRename {
        session_id: "s-1".into(),
        from: "/a".into(),
        to: "/b".into(),
        overwrite: false,
    };
    let delete = Request::SftpDelete {
        session_id: "s-1".into(),
        path: "/a".into(),
        recursive: false,
    };
    assert!(sftp_request_serialized(&mkdir));
    assert!(sftp_request_serialized(&rename));
    assert!(sftp_request_serialized(&delete));
    // Every SFTP request still stays on the off-read-loop worker path.
    for req in [list, stage, close, cancel, transfers, mkdir, rename, delete] {
        assert!(is_sftp_request(&req));
    }
}

#[tokio::test]
async fn restore_skips_wsl_sessions_without_waiting_for_wsl() {
    let state_dir = tempfile::tempdir().unwrap();
    let yaml = "schema_version: 1\nid: wsl-restore\nkind: terminal\nname: WSL Restore\nconnection:\n  type: wsl\n  distro: \"PtNoSuchDistroForRestore\"\nruntime:\n  restore:\n    enabled: true\n    include_scrollback: false\n";
    let (_profiles, state) =
        core_state_with_runtime_state(&[("wsl-restore.yaml", yaml)], state_dir.path());
    let store = RuntimeStateStore::new(state_dir.path());
    store
        .save(&PersistedRuntimeState::capture(vec![rabby_protocol::SessionInfo {
            id: "s-wsl-old".into(),
            profile_id: "wsl-restore".into(),
            state: rabby_protocol::SessionState::Connected,
            connection_type: ConnectionType::Wsl,
            profile_revision: 1,
            recording: false,
            display_name: "WSL Restore".into(),
            alias: None,
        }]))
        .unwrap();
    let started = std::time::Instant::now();
    let summary = state.restore_from_state_store().await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "WSL restore must not invoke/await wsl.exe: {:?}",
        started.elapsed()
    );
    assert_eq!(
        summary,
        RestoreSummary {
            restored: 0,
            skipped: 1,
            failed: 0
        }
    );
    assert_eq!(state.supervisor.session_count(), 0);
}

#[tokio::test]
async fn profile_revision_returns_current_revision_without_content() {
    let (_dir, state) = core_state(&[(
        "global.yaml",
        "schema_version: 1\nid: global\nkind: global\n",
    )]);
    let Response::ProfileRevision { revision } =
        call(&state, Request::ProfileRevision { id: "global".into() }).await
    else {
        panic!("expected profileRevision response");
    };
    assert_eq!(revision, 1);
    let (code, _) =
        expect_error(call(&state, Request::ProfileRevision { id: "missing".into() }).await);
    assert_eq!(code, "not_found");
}
