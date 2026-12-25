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
    known_event, legacy_capabilities, raw_event, spawn_fake_core, FakeConfig,
};
use dotterm_protocol::{
    ClientSource, Event as ProtoEvent, Request, SessionState as ProtoSessionState,
    Target as ProtoTarget,
};
use dotterm_sdk::{
    Client, ClientOptions, CommandRunOptions, ErrorCode, Event, RetryPolicy, SDK_VERSION,
    SessionCloseOptions, SessionInput, SessionInputOptions, SessionOpenOptions,
    SessionSnapshotOptions, SessionState, SessionSubscription, SessionWaitOptions, SnapshotFormat,
    Target,
};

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
