use super::*;
use crate::actor::MockIo;
use rabby_protocol::SessionState as ProtoState;

#[tokio::test]
async fn create_list_state_close() {
    let sup = SessionSupervisor::new();
    let info = sup
        .create(
            "windows-pwsh",
            ConnectionType::Local,
            3,
            || Ok(Box::new(MockIo::new(vec![]))),
            80,
            24,
        )
        .unwrap();
    assert!(info.id.starts_with("s-"), "generated id: {}", info.id);
    assert_ne!(info.id, "s-1", "generated ids carry a startup namespace");
    assert_eq!(info.display_name, "windows-pwsh");
    assert_eq!(info.alias, None);
    assert_eq!(info.state, ProtoState::Connected);
    assert_eq!(info.profile_revision, 3);
    assert_eq!(sup.list().len(), 1);
    let id = info.id.clone();
    let disconnected = sup.set_state(&id, SessionState::Disconnected).unwrap();
    assert_eq!(disconnected.state, ProtoState::Disconnected);
    sup.set_state(&id, SessionState::Reconnecting).unwrap();
    assert!(sup.set_state(&id, SessionState::Connected).is_ok());
    assert!(sup.set_state(&id, SessionState::Reconnecting).is_err());
    sup.close(&id).await.unwrap();
    assert_eq!(sup.session_count(), 0);
    assert!(sup.get_info(&id).is_none());
}

#[tokio::test]
async fn input_target_routing_and_audit() {
    let sup = SessionSupervisor::new();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let info = sup
            .create(
                "windows-pwsh",
                ConnectionType::Local,
                1,
                || Ok(Box::new(MockIo::new(vec![]))),
                80,
                24,
            )
            .unwrap();
        ids.push(info.id);
    }
    let audit = sup
        .input(&ids[1], &Target::Active, b"echo hi\r".to_vec(), ClientSource::Mcp)
        .await
        .unwrap();
    assert_eq!(audit.source, ClientSource::Mcp);
    assert_eq!(audit.byte_len, 8);
    assert!(sup
        .input(&ids[0], &Target::AllSplits, b"ls\r".to_vec(), ClientSource::Cli)
        .await
        .is_ok());
    assert!(sup
        .input(&ids[0], &Target::Session("missing".into()), b"x".to_vec(), ClientSource::Cli)
        .await
        .is_err());
}

#[tokio::test]
async fn focus_selects_active_target_and_falls_back_on_close() {
    let sup = SessionSupervisor::new();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let info = sup
            .create(
                "windows-pwsh",
                ConnectionType::Local,
                1,
                || Ok(Box::new(MockIo::new(vec![]))),
                80,
                24,
            )
            .unwrap();
        ids.push(info.id);
    }
    assert_eq!(sup.focused_session(), None);
    assert_eq!(sup.focus(Some(&ids[1])).unwrap().as_deref(), Some(ids[1].as_str()));
    assert_eq!(sup.focused_session().as_deref(), Some(ids[1].as_str()));
    assert!(matches!(sup.focus(Some("missing")), Err(SessionError::NotFound(_))));
    // Active routing follows the focused session even when another id is
    // supplied as a hint.
    assert_eq!(
        sup.resolve_targets(&ids[0], &Target::Active).unwrap(),
        vec![ids[1].clone()]
    );
    let audit = sup
        .input(&ids[0], &Target::Active, b"x".to_vec(), ClientSource::Cli)
        .await
        .unwrap();
    assert_eq!(audit.session_id, ids[0]); // audit keeps the request hint
    // Closing the focused session falls back to a remaining session.
    sup.close(&ids[1]).await.unwrap();
    assert!(matches!(
        sup.focused_session().as_deref(),
        Some(id) if id == ids[0] || id == ids[2]
    ));
    sup.close(&ids[0]).await.unwrap();
    let last = sup.focused_session();
    if let Some(id) = last {
        sup.close(&id).await.unwrap();
    }
    assert_eq!(sup.focused_session(), None);
    assert!(sup.close("missing").await.is_err());
}

#[tokio::test]
async fn reconnect_updates_supervisor_state_and_events() {
    use crate::reconnect::{IoConnectFuture, ReconnectFactory, ReconnectPolicy, ReconnectSetup};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let sup = SessionSupervisor::new();
    let mut events = sup.subscribe_events();
    let calls = Arc::new(AtomicUsize::new(0));
    let factory: ReconnectFactory = {
        let calls = Arc::clone(&calls);
        Arc::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                Ok(Box::new(MockIo::new(vec![b"back-online\r\n".to_vec()]))
                    as Box<dyn TerminalIo>)
            }) as IoConnectFuture
        })
    };
    let info = sup
        .create_with_reconnect(
            "ssh-it",
            ConnectionType::Ssh,
            2,
            || Ok(Box::new(MockIo::new(vec![b"hello\r\n".to_vec()]).with_eof())),
            80,
            24,
            Some(ReconnectSetup {
                policy: ReconnectPolicy {
                    enabled: true,
                    max_retries: 2,
                    initial_backoff_ms: 20,
                    max_backoff_ms: 40,
                },
                factory,
                clear_on_connect: false,
            }),
        )
        .unwrap();
    let id = info.id.clone();
    // Wait until the actor reconnects and the supervisor reflects Connected again.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let snap = sup.snapshot(&id).await.unwrap();
        let text = snap
            .lines
            .iter()
            .map(rabby_terminal_model::line_text)
            .collect::<Vec<_>>()
            .join("\n");
        let state = sup.get_info(&id).unwrap().state;
        if text.contains("back-online") && state == ProtoState::Connected {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session did not reconnect: state={state:?} text={text:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // Events include Disconnected -> Reconnecting -> Connected transitions.
    let mut seen_states = Vec::new();
    while let Ok(ev) = events.try_recv() {
        if let SupervisorEvent::StateChanged { session_id, state } = ev {
            if session_id == id {
                seen_states.push(state);
            }
        }
    }
    assert!(seen_states.contains(&ProtoState::Disconnected), "{seen_states:?}");
    assert!(seen_states.contains(&ProtoState::Reconnecting), "{seen_states:?}");
    assert_eq!(seen_states.last(), Some(&ProtoState::Connected), "{seen_states:?}");
    assert_eq!(sup.close_all().await, 1);
    assert_eq!(sup.session_count(), 0);
}

#[tokio::test]
async fn input_during_reconnect_maps_to_not_connected() {
    use crate::reconnect::{IoConnectFuture, ReconnectFactory, ReconnectPolicy, ReconnectSetup};

    let sup = SessionSupervisor::new();
    let factory: ReconnectFactory = Arc::new(|| {
        Box::pin(std::future::pending::<io::Result<Box<dyn TerminalIo>>>())
            as IoConnectFuture
    });
    let info = sup
        .create_with_reconnect(
            "telnet-it",
            ConnectionType::Telnet,
            1,
            || Ok(Box::new(MockIo::new(vec![]).with_eof())),
            80,
            24,
            Some(ReconnectSetup {
                policy: ReconnectPolicy {
                    enabled: true,
                    max_retries: 2,
                    initial_backoff_ms: 5_000,
                    max_backoff_ms: 5_000,
                },
                factory,
                clear_on_connect: false,
            }),
        )
        .unwrap();
    let id = info.id.clone();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    while sup.get_info(&id).unwrap().state != ProtoState::Reconnecting {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let err = sup
        .input(&id, &Target::Session(id.clone()), b"x".to_vec(), ClientSource::Cli)
        .await
        .unwrap_err();
    assert!(matches!(err, SessionError::NotConnected(ref s) if s == &id), "{err:?}");
    // Active/AllSplits targets skip reconnecting sessions.
    assert!(matches!(
        sup.input(&id, &Target::AllSplits, b"x".to_vec(), ClientSource::Cli).await,
        Err(SessionError::NoTarget(Target::AllSplits))
    ));
    sup.close(&id).await.unwrap();
    assert_eq!(sup.session_count(), 0);
}

#[tokio::test]
async fn create_with_scrollback_caps_history_by_configuration() {
    let sup = SessionSupervisor::new();
    let payload = |start: usize| -> Vec<u8> {
        (start..start + 1500)
            .map(|i| format!("line-{i}\r\n"))
            .collect::<String>()
            .into_bytes()
    };
    let wait_last = |id: String, marker: String| {
        let sup = &sup;
        async move {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                let snap = sup.snapshot(&id).await.unwrap();
                let text = snap
                    .lines
                    .iter()
                    .map(rabby_terminal_model::line_text)
                    .collect::<Vec<_>>()
                    .join("\n");
                if text.contains(&marker) {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "marker {marker} never rendered"
                );
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }
    };

    let info = sup
        .create_with_scrollback(
            "windows-pwsh",
            ConnectionType::Local,
            1,
            || Ok(Box::new(MockIo::new(vec![payload(0)]))),
            80,
            24,
            None,
            None,
            SessionMiddleware::default(),
            1_000,
        )
        .unwrap();
    wait_last(info.id.clone(), "line-1499".into()).await;
    let history = sup.history(&info.id, 0).await.unwrap();
    assert_eq!(history.total_lines, 1_000, "configured 1000-line history must be enforced");
    sup.close(&info.id).await.unwrap();

    let info2 = sup
        .create_with_scrollback(
            "windows-pwsh",
            ConnectionType::Local,
            1,
            || Ok(Box::new(MockIo::new(vec![payload(2_000)]))),
            80,
            24,
            None,
            None,
            SessionMiddleware::default(),
            100_000,
        )
        .unwrap();
    wait_last(info2.id.clone(), "line-3499".into()).await;
    let history2 = sup.history(&info2.id, 0).await.unwrap();
    assert!(
        history2.total_lines > 1_000 && history2.total_lines < 1_500,
        "larger configured capacity keeps more history, got {}",
        history2.total_lines
    );
    sup.close(&info2.id).await.unwrap();
    assert_eq!(sup.session_count(), 0);
}

#[tokio::test]
async fn session_ids_are_globally_unique_and_restore_reuses_explicit_id() {
    let sup_a = SessionSupervisor::new();
    let first = sup_a
        .create("p", ConnectionType::Local, 1, || Ok(Box::new(MockIo::new(vec![]))), 80, 24)
        .unwrap();
    let sup_b = SessionSupervisor::new();
    let second = sup_b
        .create("p", ConnectionType::Local, 1, || Ok(Box::new(MockIo::new(vec![]))), 80, 24)
        .unwrap();
    assert_ne!(first.id, second.id);
    assert!(first.id.starts_with("s-"));
    assert!(second.id.starts_with("s-"));

    let restored = sup_a
        .create_session(
            "p",
            ConnectionType::Local,
            2,
            80,
            24,
            None,
            None,
            SessionCreateOptions {
                explicit_id: Some("s-old-99".into()),
                alias: Some("  saved alias  ".into()),
                profile_name: Some("Profile Name".into()),
                ..Default::default()
            },
            || Ok(Box::new(MockIo::new(vec![]))),
        )
        .unwrap();
    assert_eq!(restored.id, "s-old-99", "restore must reuse the persisted id");
    assert_eq!(restored.display_name, "saved alias");
    assert_eq!(restored.alias.as_deref(), Some("saved alias"));

    // Duplicate explicit ids are rejected (restore skips/fails cleanly).
    let duplicate = sup_a.create_session(
        "p",
        ConnectionType::Local,
        2,
        80,
        24,
        None,
        None,
        SessionCreateOptions {
            explicit_id: Some("s-old-99".into()),
            ..Default::default()
        },
        || Ok(Box::new(MockIo::new(vec![]))),
    );
    assert!(matches!(duplicate, Err(SessionError::AlreadyExists(id)) if id == "s-old-99"));
}

#[tokio::test]
async fn display_name_resolution_alias_profile_and_refresh() {
    assert_eq!(
        resolve_session_display_name(Some(" deploy "), Some("Dev Server"), "dev-ssh"),
        "deploy"
    );
    assert_eq!(
        resolve_session_display_name(None, Some("Dev Server"), "dev-ssh"),
        "Dev Server"
    );
    assert_eq!(
        resolve_session_display_name(None, Some("  "), "dev-ssh"),
        "dev-ssh"
    );

    let sup = SessionSupervisor::new();
    let mut events = sup.subscribe_events();
    let info = sup
        .create_session(
            "dev-ssh",
            ConnectionType::Ssh,
            1,
            80,
            24,
            None,
            None,
            SessionCreateOptions {
                profile_name: Some("Dev Server".into()),
                ..Default::default()
            },
            || Ok(Box::new(MockIo::new(vec![]))),
        )
        .unwrap();
    assert_eq!(info.display_name, "Dev Server");
    let id = info.id.clone();

    // Explicit alias wins over the Profile name.
    let renamed = sup.rename(&id, Some("  deploy  ")).unwrap();
    assert_eq!(renamed.display_name, "deploy");
    assert_eq!(renamed.alias.as_deref(), Some("deploy"));
    let mut saw_renamed = false;
    while let Ok(event) = events.try_recv() {
        if let SupervisorEvent::Renamed { session_id, display_name, .. } = event {
            if session_id == id && display_name == "deploy" {
                saw_renamed = true;
            }
        }
    }
    assert!(saw_renamed, "rename must emit SupervisorEvent::Renamed");
    assert_eq!(sup.get_info(&id).unwrap().display_name, "deploy");

    // Clearing the alias falls back to the Profile name.
    let cleared = sup.rename(&id, None).unwrap();
    assert_eq!(cleared.alias, None);
    assert_eq!(cleared.display_name, "Dev Server");

    // Profile rename updates automatic names (no alias) but not aliases.
    let changed = sup.refresh_profile_naming("dev-ssh", Some("Renamed Server"));
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].display_name, "Renamed Server");
    assert_eq!(sup.get_info(&id).unwrap().display_name, "Renamed Server");

    sup.rename(&id, Some("custom")).unwrap();
    let changed = sup.refresh_profile_naming("dev-ssh", Some("Another Name"));
    assert!(changed.is_empty());
    assert_eq!(sup.get_info(&id).unwrap().display_name, "custom");

    // Missing profile name falls back to the Profile id.
    let fallback = sup
        .create_session(
            "fixed",
            ConnectionType::Ssh,
            1,
            80,
            24,
            None,
            None,
            SessionCreateOptions::default(),
            || Ok(Box::new(MockIo::new(vec![]))),
        )
        .unwrap();
    assert_eq!(fallback.display_name, "fixed");

    // Duplicate display names are allowed; ids stay unique.
    sup.rename(&id, Some("Pinned Profile")).unwrap();
    assert_eq!(sup.get_info(&id).unwrap().display_name, "Pinned Profile");
    assert_ne!(id, fallback.id);
}

#[tokio::test]
async fn close_all_closes_every_session() {
    let sup = SessionSupervisor::new();
    for _ in 0..3 {
        sup.create(
            "windows-pwsh",
            ConnectionType::Local,
            1,
            || Ok(Box::new(MockIo::new(vec![]))),
            80,
            24,
        )
        .unwrap();
    }
    assert_eq!(sup.close_all().await, 3);
    assert_eq!(sup.session_count(), 0);
}
