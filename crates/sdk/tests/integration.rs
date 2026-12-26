//! Integration tests against a fake Core over a real local IPC socket.
//!
//! These cover protocol compatibility fixtures (old/new Core handshake),
//! shared-operation semantics (fixed `sdk` source, background gating),
//! unknown events/errors, bounded-queue lag, read-only retry vs no write
//! retry, and secret redaction in `Debug` output.

mod common;

use std::sync::atomic::AtomicUsize;
use std::sync::Arc;

use common::{
    known_event, legacy_capabilities, new_capabilities, raw_event, spawn_fake_core, FakeConfig,
};
use dotterm_protocol::{
    ClientSource, Event as ProtoEvent, HookEvent as ProtoHookEvent, Request,
    SessionState as ProtoSessionState, Target as ProtoTarget, PROTOCOL_VERSION,
};
use dotterm_sdk::{
    BlockingClient, Cancellation, Client, ClientOptions, CommandRunOptions, ErrorCode, Event,
    EventFilter, HookEvent, HookFilter, PluginClient, PluginIdentity, RetryPolicy, SDK_VERSION,
    SessionCloseOptions, SessionHistoryOptions, SessionInput, SessionInputOptions,
    SessionLoggingOptions, SessionOpenOptions, SessionReadOptions, SessionSnapshotOptions,
    SessionState, SessionSubscription, SessionWaitOptions, SnapshotFormat, SnapshotSliceOptions,
    Target,
};
use std::time::Duration;

fn socket_options(core: &common::FakeCore) -> ClientOptions {
    ClientOptions::default().socket(core.socket.clone())
}

#[tokio::test]
async fn handshake_and_all_documented_operations_use_shared_semantics() {
    let core = spawn_fake_core(FakeConfig::default()).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();

    assert_eq!(client.handshake().protocol_version, 1);
    assert_eq!(client.handshake().core_version, "0.1.0-fake");
    assert_eq!(client.handshake().client_version, SDK_VERSION);
    assert!(client.handshake().negotiated);
    assert_eq!(client.source(), "sdk");
    assert!(client.supports("sdk.source"));
    assert!(client.supports("session.background"));

    let status = client.system().status().await.unwrap();
    assert_eq!(status.version, "0.1.0-fake");
    assert_eq!(status.session_count, 0);
    let metrics = client.system().metrics().await.unwrap();
    assert_eq!(metrics.frames_sent, 0);

    let list = client.profiles().list().await.unwrap();
    assert_eq!(list.profiles.len(), 1);
    assert_eq!(list.profiles[0].id.as_str(), "demo");
    let shown = client.profiles().show("demo").await.unwrap();
    assert_eq!(shown.profile.id.as_str(), "demo");
    // Secret references are returned verbatim; no resolved secret values exist.
    assert!(shown.profile.content.contains("secret://demo/password"));
    let diagnostics = client.profiles().validate("demo").await.unwrap();
    assert_eq!(diagnostics.diagnostics.len(), 1);
    let saved = client.profiles().save("demo", 3, "schema_version: 1\n").await.unwrap();
    assert!(saved.saved);
    assert_eq!(saved.revision, 4);

    let opened = client
        .sessions()
        .open("demo", SessionOpenOptions::default().background(true))
        .await
        .unwrap();
    assert_eq!(opened.session_id.as_str(), "s-1");
    let sessions = client.sessions().list().await.unwrap();
    assert_eq!(sessions.sessions.len(), 1);
    assert_eq!(sessions.focused_session_id.as_ref().map(|id| id.as_str()), Some("s-1"));
    let focus = client.sessions().focus(Some("s-1")).await.unwrap();
    assert!(focus.focused);

    let input = client.sessions().input(&opened.session_id, "echo hi").await.unwrap();
    assert!(input.sent);
    assert_eq!(input.source, "sdk");
    assert_eq!(input.bytes, 8);
    let input_bytes = client
        .sessions()
        .input_with(
            "s-1",
            SessionInput::bytes(b"raw"),
            SessionInputOptions::default().target(Target::Active),
        )
        .await
        .unwrap();
    assert_eq!(input_bytes.bytes, 3);
    assert_eq!(input_bytes.target, "active");

    let resized = client.sessions().resize("s-1", 100, 30).await.unwrap();
    assert_eq!((resized.cols, resized.rows), (100, 30));

    let snap = client.sessions().snapshot("s-1").await.unwrap();
    assert_eq!(snap.text, "READY");
    assert!(snap.lines.is_none());
    let snap_json = client
        .sessions()
        .snapshot_with("s-1", SessionSnapshotOptions::default().json())
        .await
        .unwrap();
    assert_eq!(snap_json.cursor.row, 0);
    assert!(snap_json.lines.is_some());

    let wait = client
        .sessions()
        .wait_with(
            "s-1",
            "READY",
            SessionWaitOptions::default().timeout_ms(1000).interval_ms(5),
        )
        .await
        .unwrap();
    assert!(wait.matched);
    assert_eq!(wait.seq, 9);

    let reconnected = client.sessions().reconnect("s-1").await.unwrap();
    assert!(reconnected.accepted);
    assert_eq!(reconnected.session.id.as_str(), "s-1");

    let run = client
        .commands()
        .run_with(
            "demo",
            "greet",
            CommandRunOptions::default().arg("name", "world").session_id("s-1"),
        )
        .await
        .unwrap();
    assert!(run.sent);
    assert_eq!(run.source, "sdk");
    assert_eq!(run.target, "session:s-1");

    let closed = client.sessions().close("s-1", SessionCloseOptions::default()).await.unwrap();
    assert!(closed.closed);
    assert_eq!(closed.session_id.as_str(), "s-1");

    let requests = core.request_log();
    // Handshake used the SDK source and capability-gated negotiation.
    assert!(requests.iter().any(|request| matches!(
        request,
        Request::SystemHello { client_name, client_source: ClientSource::Sdk }
            if client_name == "dotterm-sdk"
    )));
    assert!(requests.iter().any(|request| matches!(
        request,
        Request::SystemNegotiate { client_source: ClientSource::Sdk, client_version, protocol_version: 1, .. }
            if client_version == SDK_VERSION
    )));
    assert!(requests.iter().any(|request| matches!(
        request,
        Request::SessionOpen { profile_id, background: true } if profile_id == "demo"
    )));
    // Input carried the fixed sdk source and encoded text with default CR.
    assert!(requests.iter().any(|request| matches!(
        request,
        Request::SessionInput {
            session_id,
            target: ProtoTarget::Session(target),
            data_base64,
            source: ClientSource::Sdk,
        } if session_id == "s-1" && target == "s-1" && data_base64 == "ZWNobyBoaQ0="
    )));
    assert!(requests.iter().any(|request| matches!(
        request,
        Request::CommandRun { source: ClientSource::Sdk, target: ProtoTarget::Session(id), .. }
            if id == "s-1"
    )));
    // No caller-forged source can appear: every request with a source says sdk.
    for request in &requests {
        match request {
            Request::SystemHello { client_source, .. }
            | Request::SystemNegotiate { client_source, .. } => {
                assert_eq!(*client_source, ClientSource::Sdk);
            }
            Request::SessionInput { source, .. } | Request::CommandRun { source, .. } => {
                assert_eq!(*source, ClientSource::Sdk);
            }
            _ => {}
        }
    }
    core.shutdown();
}

#[tokio::test]
async fn old_core_without_negotiation_connect_and_gate_background() {
    let mut config = FakeConfig::default();
    config.capabilities = legacy_capabilities();
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    assert!(!client.handshake().negotiated);
    assert!(client.supports("sdk.source"));
    assert!(!client.supports("session.background"));

    // Default foreground open works.
    let opened = client.sessions().open("demo", SessionOpenOptions::default()).await.unwrap();
    assert_eq!(opened.session_id.as_str(), "s-1");
    // Background option requires capability and returns unsupported_capability
    // WITHOUT sending the request to the old Core.
    let err = client
        .sessions()
        .open("demo", SessionOpenOptions::default().background(true))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::UnsupportedCapability);
    assert_eq!(err.code_str(), "unsupported_capability");
    assert_eq!(err.details.unwrap()["capability"], "session.background");
    assert!(!err.retryable);

    let requests = core.request_log();
    assert!(!requests.iter().any(|r| matches!(r, Request::SystemNegotiate { .. })));
    assert_eq!(
        requests.iter().filter(|r| matches!(r, Request::SessionOpen { .. })).count(),
        1
    );
    core.shutdown();
}

#[tokio::test]
async fn protocol_version_mismatch_is_a_structured_error() {
    // New-style Core advertising handshake but speaking protocol 2.
    let mut config = FakeConfig::default();
    config.protocol_version = 2;
    let core = spawn_fake_core(config).await;
    let err = Client::connect(socket_options(&core)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::UnsupportedProtocolVersion);
    assert_eq!(err.code_str(), "unsupported_protocol_version");
    core.shutdown();

    // Legacy-style Core speaking protocol 2 (client-side version check).
    let mut config = FakeConfig::default();
    config.protocol_version = 2;
    config.capabilities = legacy_capabilities();
    let core = spawn_fake_core(config).await;
    let err = Client::connect(socket_options(&core)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::UnsupportedProtocolVersion);
    core.shutdown();
}

#[tokio::test]
async fn unknown_event_maps_to_event_unknown_and_stream_continues() {
    let mut config = FakeConfig::default();
    config.events_after_hello = vec![
        raw_event("futureEvent", serde_json::json!({"value": 42})),
        known_event(ProtoEvent::ProfileChanged {
            id: "demo".into(),
            revision: 7,
        }),
    ];
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    let mut subscription = client.events().subscribe_all().await.unwrap();

    let first = subscription.next().await.unwrap().unwrap();
    match first {
        Event::Unknown { name, raw } => {
            assert_eq!(name, "futureEvent");
            assert_eq!(raw["value"], 42);
        }
        other => panic!("expected unknown event, got {other:?}"),
    }
    let second = subscription.next().await.unwrap().unwrap();
    match second {
        Event::ProfileChanged { id, revision } => {
            assert_eq!(id.as_str(), "demo");
            assert_eq!(revision, 7);
        }
        other => panic!("expected profileChanged, got {other:?}"),
    }
    core.shutdown();
}

#[tokio::test]
async fn event_filter_restricts_names_and_terminal_output() {
    let mut config = FakeConfig::default();
    config.events_after_hello = vec![
        raw_event("futureEvent", serde_json::json!({"value": 1})),
        known_event(ProtoEvent::ProfileChanged {
            id: "demo".into(),
            revision: 3,
        }),
        known_event(ProtoEvent::TerminalDelta(dotterm_protocol::TerminalDelta {
            session_id: "s-1".into(),
            seq: 1,
            revision: 1,
            lines: vec![],
            cursor_row: 0,
            cursor_column: 0,
            styles: Default::default(),
        })),
    ];
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    let mut subscription = client
        .events()
        .subscribe(
            dotterm_sdk::EventFilter::new()
                .events(["profileChanged"])
                .include_terminal_output(false),
        )
        .await
        .unwrap();
    match subscription.next().await.unwrap().unwrap() {
        Event::ProfileChanged { id, revision } => {
            assert_eq!(id.as_str(), "demo");
            assert_eq!(revision, 3);
        }
        other => panic!("unexpected filtered event: {other:?}"),
    }
    core.shutdown();
}

#[tokio::test]
async fn bounded_queue_overflow_reports_lagged_and_keeps_connection_healthy() {
    let mut config = FakeConfig::default();
    config.events_after_hello = (1..=5)
        .map(|revision| {
            known_event(ProtoEvent::ProfileChanged {
                id: "demo".into(),
                revision,
            })
        })
        .collect();
    let core = spawn_fake_core(config).await;
    let client = Client::connect(
        socket_options(&core).event_queue_capacity(2),
    )
    .await
    .unwrap();
    let mut subscription = client.events().subscribe_all().await.unwrap();

    let mut revisions = Vec::new();
    let mut lagged = None;
    for _ in 0..4 {
        match subscription.next().await.unwrap().unwrap() {
            Event::ProfileChanged { revision, .. } => revisions.push(revision),
            Event::Lagged { dropped } => {
                lagged = Some(dropped);
                break;
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert_eq!(revisions, vec![1, 2]);
    assert_eq!(lagged, Some(3));
    core.shutdown();
}

#[tokio::test]
async fn session_subscribe_returns_initial_snapshot_and_replayed_live_events() {
    let mut config = FakeConfig::default();
    config.snapshot_text = "READY".into();
    config.events_before_subscribe_response = vec![known_event(ProtoEvent::TerminalDelta(
        dotterm_protocol::TerminalDelta {
            session_id: "s-1".into(),
            seq: 1,
            revision: 1,
            lines: vec![dotterm_protocol::LineDelta {
                row: 0,
                runs: vec![dotterm_protocol::GlyphRun {
                    column: 0,
                    text: "replayed".into(),
                    style: 0,
                }],
            }],
            cursor_row: 0,
            cursor_column: 8,
            styles: Default::default(),
        },
    ))];
    config.events_after_subscribe_response = vec![known_event(ProtoEvent::SessionStateChanged {
        session_id: "s-1".into(),
        state: ProtoSessionState::Disconnected,
    })];
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    let mut subscription: SessionSubscription = client.sessions().subscribe("s-1", 0).await.unwrap();
    let snapshot = subscription.snapshot.take().expect("initial snapshot");
    assert_eq!(snapshot.text, "READY");

    match subscription.next().await.unwrap().unwrap() {
        Event::TerminalDelta(delta) => {
            assert_eq!(delta.session_id.as_str(), "s-1");
            assert_eq!(delta.seq, 1);
        }
        other => panic!("expected replayed terminalDelta, got {other:?}"),
    }
    match subscription.next().await.unwrap().unwrap() {
        Event::SessionStateChanged { session_id, state } => {
            assert_eq!(session_id.as_str(), "s-1");
            assert_eq!(state, SessionState::Disconnected);
        }
        other => panic!("expected sessionStateChanged, got {other:?}"),
    }
    core.shutdown();
}

#[tokio::test]
async fn unknown_error_codes_map_to_other_and_not_found_stays_structured() {
    let mut config = FakeConfig::default();
    config.profile_list_error = Some(("future_error_code".into(), "not known yet".into()));
    config.profile_list_failures = Arc::new(AtomicUsize::new(1));
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();

    let err = client.profiles().list().await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Other("future_error_code".into()));
    assert_eq!(err.code_str(), "future_error_code");
    assert_eq!(err.message, "not known yet");
    assert!(!err.retryable);

    let err = client.sessions().focus(Some("missing-session")).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(err.code_str(), "not_found");
    core.shutdown();
}

#[tokio::test]
async fn read_operations_retry_transient_errors_but_writes_never_retry() {
    let mut config = FakeConfig::default();
    config.profile_list_failures = Arc::new(AtomicUsize::new(2));
    config.profile_save_failures = Arc::new(AtomicUsize::new(5));
    let core = spawn_fake_core(config).await;
    let client = Client::connect(
        socket_options(&core).retry(RetryPolicy::new(2).with_base_delay_ms(0)),
    )
    .await
    .unwrap();

    // Read: two transient failures then success (3 total attempts).
    let list = client.profiles().list().await.unwrap();
    assert_eq!(list.profiles.len(), 1);
    assert_eq!(
        core.request_log()
            .iter()
            .filter(|r| matches!(r, Request::ProfileList))
            .count(),
        3
    );

    // Write: never retried even though the error is marked retryable/transient.
    let err = client.profiles().save("demo", 1, "schema_version: 1\n").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::CoreUnavailable);
    assert!(err.retryable);
    assert_eq!(
        core.request_log()
            .iter()
            .filter(|r| matches!(r, Request::ProfileSave { .. }))
            .count(),
        1
    );
    core.shutdown();
}

#[tokio::test]
async fn secrets_and_terminal_contents_are_redacted_in_debug_output() {
    const SECRET: &str = "SUPER_SECRET_SENTINEL_9f3a";
    let mut config = FakeConfig::default();
    config.snapshot_text = SECRET.to_string();
    config.events_after_hello = vec![known_event(ProtoEvent::TerminalDelta(
        dotterm_protocol::TerminalDelta {
            session_id: "s-1".into(),
            seq: 1,
            revision: 1,
            lines: vec![dotterm_protocol::LineDelta {
                row: 0,
                runs: vec![dotterm_protocol::GlyphRun {
                    column: 0,
                    text: SECRET.into(),
                    style: 0,
                }],
            }],
            cursor_row: 0,
            cursor_column: SECRET.len() as u16,
            styles: Default::default(),
        },
    ))];
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    // Client/handshake Debug never contains terminal content (never cached).
    assert!(!format!("{:?}", client).contains(SECRET));

    let input = SessionInput::text(SECRET);
    assert!(!format!("{:?}", input).contains(SECRET));
    let input_result = client.sessions().input("s-1", SECRET).await.unwrap();
    assert!(!format!("{:?}", input_result).contains(SECRET));

    let snapshot = client.sessions().snapshot("s-1").await.unwrap();
    // Content is available to the caller, but Debug output is redacted.
    assert_eq!(snapshot.text, SECRET);
    assert!(!format!("{:?}", snapshot).contains(SECRET));

    // Profile show returns only secret:// references, never a value.
    let profile = client.profiles().show("demo").await.unwrap().profile;
    assert!(profile.content.contains("secret://"));
    assert!(!format!("{:?}", profile).contains(SECRET));

    let mut subscription = client.events().subscribe_all().await.unwrap();
    // Skip any non-terminal events until the terminal delta arrives.
    loop {
        match subscription.next().await.unwrap().unwrap() {
            event @ Event::TerminalDelta(_) => {
                assert!(!format!("{:?}", event).contains(SECRET));
                break;
            }
            _ => continue,
        }
    }
    core.shutdown();
}

#[test]
fn snapshot_format_enum_matches_documented_values() {
    // Sanity: SDK's stable snapshot format maps to both text and json.
    let text = SessionSnapshotOptions::default().format(SnapshotFormat::Text);
    assert_eq!(text.format, SnapshotFormat::Text);
    let json = SessionSnapshotOptions::default().json();
    assert_eq!(json.format, SnapshotFormat::Json);
}

#[test]
fn public_error_and_options_types_are_debug_safe() {
    // Options contain no secrets; Debug output is safe to print.
    let options = ClientOptions::default()
        .socket("socket")
        .call_timeout(std::time::Duration::from_secs(1));
    assert!(!format!("{options:?}").contains("secret"));
}

#[tokio::test]
async fn extended_system_profile_and_session_operations_roundtrip() {
    let mut config = FakeConfig::default();
    config.profile_watch_events = vec![known_event(ProtoEvent::ProfileChanged {
        id: "demo".into(),
        revision: 11,
    })];
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();

    let hello = client.system().hello().await.unwrap();
    assert_eq!(hello.protocol_version, PROTOCOL_VERSION);
    assert!(hello.capabilities.contains(&"sdk.source".to_string()));
    let negotiated = client.system().negotiate().await.unwrap();
    assert_eq!(negotiated.protocol_version, PROTOCOL_VERSION);
    let metrics = client.system().metrics().await.unwrap();
    assert_eq!(metrics.hook_subscriptions, 0);

    let doc = client.profiles().read("demo").await.unwrap();
    assert_eq!(doc.id.as_str(), "demo");
    assert_eq!(doc.revision, 3);
    assert!(format!("{doc:?}").contains("secret://"));
    let mut watch = client.profiles().watch().await.unwrap();
    match watch.next_timeout(Duration::from_secs(1)).await.unwrap().unwrap() {
        Event::ProfileChanged { id, revision } => {
            assert_eq!(id.as_str(), "demo");
            assert_eq!(revision, 11);
        }
        other => panic!("expected profileChanged, got {other:?}"),
    }

    let opened = client
        .sessions()
        .open("demo", SessionOpenOptions::default().background(true))
        .await
        .unwrap();
    let sid = opened.session_id.as_str();

    let logging = client.sessions().logging(sid).await.unwrap();
    assert!(!logging.recording);
    let logging_on = client.sessions().set_logging(sid, true).await.unwrap();
    assert!(logging_on.recording);
    let logging_query = client.sessions().logging(sid).await.unwrap();
    assert!(logging_query.recording);
    let logging_query_bg = client
        .sessions()
        .logging_with(sid, None, SessionLoggingOptions::default().background(true))
        .await
        .unwrap();
    assert!(logging_query_bg.recording);

    let stats = client.sessions().stats(sid).await.unwrap();
    assert_eq!(stats.session_id.as_str(), sid);
    assert_eq!(stats.stats.input_bytes, 11);
    assert_eq!(stats.stats.output_bytes, 22);
    assert_eq!(stats.stats.oob_bytes, 5);

    let history = client.sessions().history(sid).await.unwrap();
    assert_eq!(history.session_id.as_str(), sid);
    assert!(history.lines[0].runs[0].text.contains("max_lines=0"));
    let history = client
        .sessions()
        .history_with(sid, SessionHistoryOptions::new().max_lines(5).background(true))
        .await
        .unwrap();
    assert!(history.lines[0].runs[0].text.contains("max_lines=5"));

    let read = client.sessions().read(sid).await.unwrap();
    assert_eq!(read.text, "READY");
    assert_eq!(read.line_count, 1);
    let read = client
        .sessions()
        .read_with(
            sid,
            SessionReadOptions::new()
                .max_lines(2)
                .max_bytes(16)
                .filter("READY")
                .background(true),
        )
        .await
        .unwrap();
    assert_eq!(read.text, "READY");
    let filtered = client
        .sessions()
        .read_with(sid, SessionReadOptions::new().filter("NO_MATCH"))
        .await
        .unwrap();
    assert_eq!(filtered.text, "");
    assert_eq!(filtered.line_count, 0);

    let slice = client.sessions().snapshot_slice(sid, 0, 8).await.unwrap();
    assert_eq!(slice.start_row, 0);
    assert!(slice.done);
    let slice = client
        .sessions()
        .snapshot_slice_with(sid, SnapshotSliceOptions::new(0, 8).background(true))
        .await
        .unwrap();
    assert_eq!(slice.session_id.as_str(), sid);
    assert_eq!(slice.cursor.row, 0);

    let requests = core.request_log();
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SessionLogging { session_id, enabled: Some(true) } if session_id == sid
    )));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SessionLogging { session_id, enabled: None } if session_id == sid
    )));
    assert!(requests.iter().any(|r| matches!(r, Request::SessionStats { .. })));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SessionHistory { session_id, max_lines: 5 } if session_id == sid
    )));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SessionRead { max_lines: Some(2), max_bytes: Some(16), filter: Some(f), .. }
            if f == "READY"
    )));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SessionSnapshotSlice { start_row: 0, max_rows: 8, .. }
    )));
    assert!(requests.iter().any(|r| matches!(r, Request::ProfileWatch)));
    core.shutdown();
}

#[tokio::test]
async fn extended_operations_are_capability_gated_before_sending() {
    let gated = [
        "session.stats",
        "session.logging",
        "session.snapshot.slice",
        "session.history",
        "session.read",
        "session.visible",
        "profile.watch",
        "plugins.manifest-v1",
        "plugins.actions",
        "session.dataplane.shm",
    ];
    let mut config = FakeConfig::default();
    config.capabilities = new_capabilities()
        .into_iter()
        .filter(|cap| !gated.contains(&cap.as_str()))
        .collect();
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();

    let checks: Vec<(&str, dotterm_sdk::SdkError)> = vec![
        ("session.stats", client.sessions().stats("s-1").await.unwrap_err()),
        ("session.logging", client.sessions().logging("s-1").await.unwrap_err()),
        ("session.snapshot.slice", client.sessions().snapshot_slice("s-1", 0, 8).await.unwrap_err()),
        ("session.history", client.sessions().history("s-1").await.unwrap_err()),
        ("session.read", client.sessions().read("s-1").await.unwrap_err()),
        ("profile.watch", client.profiles().watch().await.err().unwrap()),
        ("plugins.manifest-v1", client.plugins().list().await.unwrap_err()),
        ("plugins.actions", client.plugins().action("p", "a").await.unwrap_err()),
        ("session.dataplane.shm", client.sessions().attach_data_plane("s-1").await.err().unwrap()),
        (
            "session.visible",
            client
                .events()
                .subscribe_with_visible(EventFilter::default(), ["s-1"])
                .await
                .err()
                .unwrap(),
        ),
    ];
    for (capability, error) in checks {
        assert_eq!(error.code, ErrorCode::UnsupportedCapability, "{capability}: {error:?}");
        assert_eq!(error.details.as_ref().unwrap()["capability"], capability);
        assert!(!error.retryable);
    }
    let requests = core.request_log();
    for forbidden in [
        |r: &Request| matches!(r, Request::SessionStats { .. }),
        |r: &Request| matches!(r, Request::SessionLogging { .. }),
        |r: &Request| matches!(r, Request::SessionSnapshotSlice { .. }),
        |r: &Request| matches!(r, Request::SessionHistory { .. }),
        |r: &Request| matches!(r, Request::SessionRead { .. }),
        |r: &Request| matches!(r, Request::ProfileWatch),
        |r: &Request| matches!(r, Request::PluginList | Request::PluginAction { .. }),
        |r: &Request| matches!(r, Request::DataPlaneAttach { .. }),
        |r: &Request| matches!(r, Request::SessionSetVisible { .. }),
    ] {
        assert!(!requests.iter().any(|r| forbidden(r)), "gated request was sent");
    }
    core.shutdown();
}

#[cfg(windows)]
#[tokio::test]
async fn data_plane_session_reads_shm_deltas_and_falls_back_to_json_and_resync() {
    use dotterm_ipc::data_plane::{PublishOutcome, ShmWriter};

    fn delta(session_id: &str, seq: u64, marker: &str) -> dotterm_protocol::TerminalDelta {
        dotterm_protocol::TerminalDelta {
            session_id: session_id.into(),
            seq,
            revision: seq,
            lines: vec![dotterm_protocol::LineDelta {
                row: 0,
                runs: vec![dotterm_protocol::GlyphRun {
                    column: 0,
                    text: marker.into(),
                    style: 0,
                }],
            }],
            cursor_row: 0,
            cursor_column: 0,
            styles: Default::default(),
        }
    }
    fn delta_text(delta: &dotterm_sdk::TerminalDelta) -> String {
        delta
            .lines
            .iter()
            .flat_map(|line| line.runs.iter().map(|run| run.text.as_str()))
            .collect()
    }

    let slot_count = 8;
    let slot_size = 1024;
    let segment_name = format!(
        "Local\\dotterm-sdk-test-shm-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut writer = ShmWriter::create(&segment_name, std::process::id(), slot_count, slot_size)
        .expect("create shared-memory test segment");
    let shm_delta = delta("s-1", 1, "SHM_ONE");
    assert_eq!(
        writer.publish(1, &serde_json::to_vec(&shm_delta).unwrap()),
        PublishOutcome::Published
    );

    let mut config = FakeConfig::default();
    config.capabilities.push("session.dataplane.shm".into());
    config.data_plane_info = Some(dotterm_protocol::DataPlaneInfo {
        session_id: "s-1".into(),
        segment_name: segment_name.clone(),
        slot_count,
        slot_size,
        version: dotterm_ipc::data_plane::SHM_VERSION,
    });
    config.events_after_data_plane_attach = vec![
        known_event(ProtoEvent::TerminalDeltaShm {
            session_id: "s-1".into(),
            seq: 1,
        }),
        known_event(ProtoEvent::TerminalDelta(delta("s-1", 2, "JSON_TWO"))),
        known_event(ProtoEvent::TerminalDelta(delta("other", 3, "OTHER_SESSION"))),
        known_event(ProtoEvent::TerminalResync {
            session_id: "other".into(),
            latest_seq: 5,
        }),
        known_event(ProtoEvent::TerminalResync {
            session_id: "s-1".into(),
            latest_seq: 9,
        }),
    ];
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    let mut data_plane = client.sessions().attach_data_plane("s-1").await.unwrap();
    assert!(data_plane.is_attached());
    assert_eq!(data_plane.info().session_id.as_str(), "s-1");
    assert_eq!(data_plane.info().slot_count, slot_count);
    assert!(!format!("{data_plane:?}").contains(&segment_name));

    let from_shm = data_plane.next_delta().await.unwrap();
    assert_eq!(from_shm.seq, 1);
    assert_eq!(delta_text(&from_shm), "SHM_ONE");

    let json_fallback = data_plane.next_delta().await.unwrap();
    assert_eq!(json_fallback.seq, 2);
    assert_eq!(delta_text(&json_fallback), "JSON_TWO");

    let resync = data_plane.next_delta().await.unwrap_err();
    assert_eq!(resync.code, ErrorCode::DataPlaneError);
    assert_eq!(resync.code_str(), "data_plane_error");
    let details = resync.details.unwrap();
    assert_eq!(details["reason"], "resync");
    assert_eq!(details["session_id"], "s-1");
    assert_eq!(details["latest_seq"], 9);

    data_plane.detach().await.unwrap();
    assert!(!data_plane.is_attached());
    let detached = data_plane.read_delta(1).unwrap_err();
    assert_eq!(detached.code, ErrorCode::DataPlaneError);
    assert_eq!(detached.details.unwrap()["reason"], "detached");
    assert!(core
        .request_log()
        .iter()
        .any(|r| matches!(r, Request::DataPlaneDetach { session_id } if session_id == "s-1")));
    core.shutdown();
}

#[tokio::test]
async fn data_plane_attach_requires_capability_and_maps_unavailable_error() {
    let mut config = FakeConfig::default();
    config.capabilities.push("session.dataplane.shm".into());
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    let err = client
        .sessions()
        .attach_data_plane("s-1")
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::DataPlaneUnavailable);
    assert_eq!(err.code_str(), "data_plane_unavailable");
    let requests = core.request_log();
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SessionSetVisible { session_ids } if session_ids == &vec!["s-1".to_string()]
    )));
    assert!(requests.iter().any(|r| matches!(r, Request::DataPlaneAttach { .. })));
    core.shutdown();
}

#[tokio::test]
async fn plugin_runtime_hello_connects_client_to_host_socket() {
    let core = spawn_fake_core(FakeConfig::default()).await;
    let hello = dotterm_sdk::RuntimeHello {
        plugin_id: "com.example.demo".into(),
        manifest_digest: "digest-abc".into(),
        api_version: "1".into(),
        protocol_version: 1,
        socket: Some(core.socket.clone()),
    };
    let mut client = hello
        .connect_client(socket_options(&core))
        .await
        .unwrap();
    assert_eq!(client.plugin_id(), "com.example.demo");
    assert_eq!(client.source(), "plugin");
    assert!(client.can_operate("session.logging"));
    let logging = client.session_logging("s-1").await.unwrap();
    assert!(!logging.recording);
    let requests = core.request_log();
    assert!(requests.iter().any(|r| matches!(r, Request::PluginHello { .. })));
    assert!(requests.iter().any(|r| matches!(r, Request::SessionLogging { .. })));
    core.shutdown();
}

#[tokio::test]
async fn plugin_management_operations_map_results_and_errors() {
    let core = spawn_fake_core(FakeConfig::default()).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();

    let list = client.plugins().list().await.unwrap();
    assert_eq!(list.plugins.len(), 1);
    assert_eq!(list.plugins[0].id, "com.example.demo");
    assert_eq!(list.plugins[0].state, dotterm_sdk::PluginRuntimeState::Running);
    assert_eq!(list.plugins[0].kind, dotterm_sdk::PluginKind::External);
    assert_eq!(
        list.plugins[0].targets,
        vec![dotterm_sdk::PluginTarget::Core, dotterm_sdk::PluginTarget::Gui]
    );
    assert_eq!(list.plugins[0].contributions.toolbar[0].action, "greet");
    assert_eq!(list.plugins[0].audit.len(), 1);

    let status = client.plugins().status("com.example.demo").await.unwrap();
    assert!(status.enabled);
    assert!(status.valid);
    let missing = client.plugins().status("missing").await.unwrap_err();
    assert_eq!(missing.code, ErrorCode::PluginNotFound);
    assert_eq!(missing.code_str(), "plugin_not_found");

    let action = client
        .plugins()
        .action_with(
            "com.example.demo",
            "greet",
            dotterm_sdk::PluginActionOptions::default()
                .session_id("s-1")
                .arg("name", "world"),
        )
        .await
        .unwrap();
    assert!(action.ok);
    assert_eq!(action.action_id, "greet");
    assert_eq!(action.message.as_deref(), Some("done"));
    let unknown = client
        .plugins()
        .action("com.example.demo", "missing")
        .await
        .unwrap_err();
    assert_eq!(unknown.code, ErrorCode::PluginActionUnknown);

    let requests = core.request_log();
    assert!(requests.iter().any(|r| matches!(r, Request::PluginList)));
    assert!(requests.iter().any(|r| matches!(r, Request::PluginStatus { .. })));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::PluginAction { plugin_id, action_id, session_id: Some(sid), args }
            if plugin_id == "com.example.demo" && action_id == "greet" && sid == "s-1"
                && args.get("name").map(String::as_str) == Some("world")
    )));
    assert!(requests.iter().all(|r| match r {
        Request::SystemHello { client_source, .. }
        | Request::SystemNegotiate { client_source, .. } => *client_source == ClientSource::Sdk,
        _ => true,
    }));
    core.shutdown();
}

#[tokio::test]
async fn plugin_client_binds_identity_and_receives_typed_hooks() {
    const SECRET_HOOK_TEXT: &str = "SECRET_HOOK_PAYLOAD_5d1e";
    let mut config = FakeConfig::default();
    config.hook_events_after_subscribe = vec![
        known_event(ProtoEvent::HookEvent(ProtoHookEvent {
            id: "evt-1".into(),
            seq: 1,
            name: "session.opened".into(),
            version: 1,
            emitted_at_ms: 10,
            plugin_id: None,
            session_id: Some("s-1".into()),
            profile_id: Some("demo".into()),
            data: serde_json::json!({"state": "Connected"}),
        })),
        known_event(ProtoEvent::HookEvent(ProtoHookEvent {
            id: "evt-2".into(),
            seq: 2,
            name: "hook.dropped".into(),
            version: 1,
            emitted_at_ms: 11,
            plugin_id: None,
            session_id: Some("s-1".into()),
            profile_id: None,
            data: serde_json::json!({
                "name": "terminal.output",
                "dropped_count": 3,
                "last_seq": 9,
                "text": SECRET_HOOK_TEXT,
            }),
        })),
        raw_event("futureEvent", serde_json::json!({"k": 1})),
    ];
    let core = spawn_fake_core(config).await;
    let sdk = Client::connect(socket_options(&core)).await.unwrap();
    let opened = sdk
        .sessions()
        .open("demo", SessionOpenOptions::default().background(true))
        .await
        .unwrap();
    let sid = opened.session_id.as_str().to_string();

    let mut plugin = PluginClient::connect(
        socket_options(&core),
        PluginIdentity::new("com.example.demo", "digest-abc"),
    )
    .await
    .unwrap();
    assert_eq!(plugin.plugin_id(), "com.example.demo");
    assert_eq!(plugin.manifest_digest(), "digest-abc");
    assert_eq!(plugin.api_version(), "1");
    assert_eq!(plugin.source(), "plugin");
    assert_eq!(plugin.hello().plugin_id, "com.example.demo");
    assert!(plugin.can_operate("session.read"));
    assert!(plugin.can_operate("hooks.subscribe"));
    assert!(plugin.can_subscribe("session.opened"));
    assert!(!plugin.can_operate("command.run"));

    let subscribed = plugin
        .hooks_subscribe(
            HookFilter::new()
                .events(["session.opened", "hook.dropped"])
                .session_id(sid.as_str()),
        )
        .await
        .unwrap();
    assert_eq!(subscribed.events, vec!["session.opened", "hook.dropped"]);

    let first = plugin.next_hook_event().await.unwrap();
    assert_eq!(first.name, "session.opened");
    assert_eq!(first.session_id.as_ref().map(|id| id.as_str()), Some(sid.as_str()));
    assert_eq!(first.profile_id.as_ref().map(|id| id.as_str()), Some("demo"));
    assert_eq!(first.data["state"], "Connected");

    let dropped = plugin.next_hook_event().await.unwrap();
    assert!(dropped.is_dropped());
    let parsed = dropped.dropped().unwrap();
    assert_eq!(parsed.name, "terminal.output");
    assert_eq!(parsed.dropped_count, 3);
    assert_eq!(parsed.last_seq, 9);
    let debug = format!("{dropped:?}");
    assert!(!debug.contains(SECRET_HOOK_TEXT), "{debug}");

    // Unknown events are skipped by next_hook_event and preserved by next_event.
    let list = plugin.session_list().await.unwrap();
    assert_eq!(list.sessions.len(), 1);
    assert!(list.focused_session_id.is_none());

    let read = plugin
        .session_read(&sid, SessionReadOptions::new().max_lines(4))
        .await
        .unwrap();
    assert_eq!(read.text, "READY");

    // Plugin-side session.logging (query + toggle) with granted operation.
    assert!(plugin.can_operate("session.logging"));
    let logging = plugin.session_logging(&sid).await.unwrap();
    assert_eq!(logging.session_id.as_str(), sid);
    assert!(!logging.recording);
    let started = plugin.set_session_logging(&sid, true).await.unwrap();
    assert!(started.recording);
    let stopped = plugin.set_session_logging(&sid, false).await.unwrap();
    assert!(!stopped.recording);

    let snapshot = plugin
        .session_snapshot(&sid, SessionSnapshotOptions::default().json())
        .await
        .unwrap();
    assert_eq!(snapshot.text, "READY");
    assert!(snapshot.lines.is_some());
    let slice = plugin
        .session_snapshot_slice(&sid, SnapshotSliceOptions::new(0, 8))
        .await
        .unwrap();
    assert!(slice.done);

    let input = plugin
        .session_input(
            &sid,
            SessionInput::bytes(b"raw"),
            SessionInputOptions::default().target(Target::Active),
        )
        .await
        .unwrap();
    assert_eq!(input.bytes, 3);
    assert_eq!(input.target, "active");
    assert_eq!(input.source, "plugin");

    plugin.hooks_unsubscribe().await.unwrap();

    let requests = core.request_log();
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SystemHello { client_source: ClientSource::Plugin, .. }
    )));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::PluginHello { plugin_id, manifest_digest, sdk_version, api_version }
            if plugin_id == "com.example.demo" && manifest_digest == "digest-abc"
                && sdk_version == SDK_VERSION && api_version == "1"
    )));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::HooksSubscribe { events, session_id: Some(s), .. }
            if events == &vec!["session.opened".to_string(), "hook.dropped".to_string()]
                && s == &sid
    )));
    assert!(requests.iter().any(|r| matches!(r, Request::HooksUnsubscribe)));
    assert!(requests.iter().any(|r| matches!(
        r,
        Request::SessionInput { session_id, target: ProtoTarget::Active, data_base64, source: ClientSource::Plugin }
            if session_id == &sid && data_base64 == "cmF3"
    )));
    assert!(requests.iter().any(|r| matches!(r, Request::SessionRead { .. })));
    // Core requires plugin.hello immediately after system.hello on plugin
    // connections; no system.negotiate may be sent before binding.
    assert!(!requests.iter().any(|r| matches!(
        r,
        Request::SystemNegotiate { client_source: ClientSource::Plugin, .. }
    )));
    let plugin_hello_index = requests
        .iter()
        .position(|r| matches!(r, Request::PluginHello { .. }))
        .expect("plugin.hello recorded");
    assert!(matches!(
        &requests[plugin_hello_index - 1],
        Request::SystemHello { client_source: ClientSource::Plugin, .. }
    ));
    core.shutdown();
}

#[tokio::test]
async fn plugin_client_maps_bind_errors_and_gates_capabilities() {
    let mut config = FakeConfig::default();
    config.plugin_hello_error = Some(("plugin_disabled".into(), "plugin is disabled".into()));
    let core = spawn_fake_core(config).await;
    let err = PluginClient::connect(
        socket_options(&core),
        PluginIdentity::new("com.example.demo", "digest-abc"),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::PluginDisabled);
    assert_eq!(err.code_str(), "plugin_disabled");
    core.shutdown();

    let mut config = FakeConfig::default();
    config.capabilities = legacy_capabilities()
        .into_iter()
        .filter(|cap| cap != "plugins.manifest-v1")
        .collect();
    let core = spawn_fake_core(config).await;
    let err = PluginClient::connect(
        socket_options(&core),
        PluginIdentity::new("com.example.demo", "digest-abc"),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::UnsupportedCapability);
    assert_eq!(err.details.unwrap()["capability"], "plugins.manifest-v1");
    assert!(!core
        .request_log()
        .iter()
        .any(|r| matches!(r, Request::PluginHello { .. })));
    core.shutdown();
}

#[tokio::test]
async fn session_wait_supports_cancellation_and_wait_timeout() {
    let core = spawn_fake_core(FakeConfig::default()).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();

    let cancel = Cancellation::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        trigger.cancel();
    });
    let started = std::time::Instant::now();
    let err = client
        .sessions()
        .wait_with(
            "s-1",
            "NEVER_PRESENT",
            SessionWaitOptions::default()
                .timeout_ms(60_000)
                .interval_ms(5)
                .cancellation(cancel),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled);
    assert_eq!(err.code_str(), "cancelled");
    assert!(!err.retryable);
    assert!(started.elapsed() < Duration::from_secs(2));

    // A pre-cancelled token cancels immediately.
    let pre = Cancellation::new();
    pre.cancel();
    let err = client
        .sessions()
        .wait_with(
            "s-1",
            "NEVER_PRESENT",
            SessionWaitOptions::default().cancellation(pre),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled);

    // Wait timeout keeps the shared structured error details.
    let err = client
        .sessions()
        .wait_with(
            "s-1",
            "NEVER_PRESENT",
            SessionWaitOptions::default()
                .timeout_ms(30)
                .interval_ms(5),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::WaitTimeout);
    assert_eq!(err.details.unwrap()["timeout_ms"], 30);
    core.shutdown();
}

#[tokio::test]
async fn blocking_client_facade_matches_async_semantics() {
    let mut config = FakeConfig::default();
    config.events_after_hello = vec![known_event(ProtoEvent::ProfileChanged {
        id: "demo".into(),
        revision: 5,
    })];
    let core = spawn_fake_core(config).await;
    let socket = core.socket.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<(usize, u64, usize, usize, usize, u64), dotterm_sdk::SdkError> {
        let client = BlockingClient::connect(ClientOptions::default().socket(socket))?;
        assert_eq!(client.source(), "sdk");
        let status = client.system().status()?;
        assert_eq!(status.version, "0.1.0-fake");
        let profiles = client.profiles().list()?;
        let opened = client
            .sessions()
            .open("demo", SessionOpenOptions::default().background(true))?;
        let input = client.sessions().input(&opened.session_id, "echo hi")?;
        let stats = client.sessions().stats(&opened.session_id)?;
        let read = client
            .sessions()
            .read_with(&opened.session_id, SessionReadOptions::new().max_lines(3))?;
        let plugins = client.plugins().list()?;

        let mut sub = client.events().subscribe_all()?;
        let event = sub.next_timeout(Duration::from_secs(1))?;
        let revision = match event {
            Some(Event::ProfileChanged { id, revision }) => {
                assert_eq!(id.as_str(), "demo");
                revision
            }
            other => panic!("expected profileChanged, got {other:?}"),
        };
        Ok((
            profiles.profiles.len(),
            input.bytes as u64,
            stats.stats.output_bytes as usize,
            read.line_count as usize,
            plugins.plugins.len(),
            revision,
        ))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(outcome.0, 1);
    assert_eq!(outcome.1, 8);
    assert_eq!(outcome.2, 22);
    assert_eq!(outcome.3, 1);
    assert_eq!(outcome.4, 1);
    assert_eq!(outcome.5, 5);
    core.shutdown();
}

#[tokio::test]
async fn blocking_plugin_client_matches_async_plugin_semantics() {
    let mut config = FakeConfig::default();
    config.events_after_hello = vec![];
    let core = spawn_fake_core(config).await;
    let socket = core.socket.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<(usize, usize), dotterm_sdk::SdkError> {
        let mut plugin = dotterm_sdk::BlockingPluginClient::connect(
            ClientOptions::default().socket(socket),
            PluginIdentity::new("com.example.demo", "digest-abc"),
        )?;
        assert_eq!(plugin.source(), "plugin");
        assert_eq!(plugin.plugin_id(), "com.example.demo");
        assert_eq!(plugin.options().socket.as_deref(), Some(plugin.socket()));
        assert!(plugin.can_operate("session.read"));
        let subscribed = plugin.hooks_subscribe(HookFilter::new().events(["session.opened"]))?;
        let sessions = plugin.session_list()?;
        plugin.hooks_unsubscribe()?;
        Ok((subscribed.events.len(), sessions.sessions.len()))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(outcome, (1, 0));
    core.shutdown();
}

#[tokio::test]
async fn new_result_and_option_debug_outputs_redact_sensitive_content() {
    const SECRET: &str = "SECRET_SENTINEL_NEW_TYPES_77ac";
    let mut config = FakeConfig::default();
    config.snapshot_text = SECRET.to_string();
    let core = spawn_fake_core(config).await;
    let client = Client::connect(socket_options(&core)).await.unwrap();
    let read = client.sessions().read("s-1").await.unwrap();
    assert_eq!(read.text, SECRET);
    assert!(!format!("{read:?}").contains(SECRET));
    let slice = client.sessions().snapshot_slice("s-1", 0, 8).await.unwrap();
    assert!(!format!("{slice:?}").contains(SECRET));
    let snapshot = client.sessions().snapshot("s-1").await.unwrap();
    assert!(!format!("{snapshot:?}").contains(SECRET));
    let input = SessionInput::text(SECRET);
    assert!(!format!("{input:?}").contains(SECRET));
    let options = dotterm_sdk::PluginActionOptions::default().arg("token", SECRET);
    assert!(!format!("{options:?}").contains(SECRET));
    assert!(format!("{options:?}").contains("token"));
    let hook: HookEvent = ProtoHookEvent {
        id: "evt".into(),
        seq: 1,
        name: "terminal.output".into(),
        version: 1,
        emitted_at_ms: 1,
        plugin_id: None,
        session_id: Some("s-1".into()),
        profile_id: None,
        data: serde_json::json!({"text": SECRET}),
    }
    .into();
    assert!(!format!("{hook:?}").contains(SECRET));
    assert!(!format!("{:?}", Event::HookEvent(hook)).contains(SECRET));
    core.shutdown();
}
