//! Golden JSON compatibility fixtures (docs/11 §3.2 rule 8).
//!
//! Offline, deterministic wire-format checks for legacy v1 clients/Cores and
//! forward-compatible unknown fields/events/error codes.

use dotterm_protocol::{
    ClientSource, Event, Message, Request, Response, PROTOCOL_VERSION,
};
use serde_json::Value;

const HELLO_REQUEST_V1: &str = include_str!("fixtures/message_request_hello_v1.json");
const HELLO_RESPONSE_V1: &str = include_str!("fixtures/message_response_hello_v1.json");
const NEGOTIATE_REQUEST_V1: &str = include_str!("fixtures/message_request_negotiate_v1.json");
const ERROR_UNKNOWN: &str = include_str!("fixtures/message_response_error_unknown.json");
const EVENT_PROFILE_CHANGED_V1: &str =
    include_str!("fixtures/message_event_profile_changed_v1.json");
const EVENT_UNKNOWN_V2: &str = include_str!("fixtures/message_event_unknown_v2.json");
const STATUS_UNKNOWN_FIELD: &str =
    include_str!("fixtures/message_response_status_unknown_field.json");
const HELLO_FUTURE_FIELDS: &str = include_str!("fixtures/message_request_hello_future_fields.json");

fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn legacy_v1_hello_request_and_response_roundtrip_unchanged() {
    let parsed: Message = serde_json::from_str(HELLO_REQUEST_V1).unwrap();
    match &parsed {
        Message::Request {
            id: 1,
            body: Request::SystemHello {
                client_name,
                client_source,
            },
        } => {
            assert_eq!(client_name, "dotterm-gui");
            assert_eq!(*client_source, ClientSource::Gui);
        }
        other => panic!("unexpected: {other:?}"),
    }
    // Old wire shape remains byte-for-byte equivalent (new fields are omitted).
    assert_eq!(value(&serde_json::to_string(&parsed).unwrap()), value(HELLO_REQUEST_V1));

    let parsed: Message = serde_json::from_str(HELLO_RESPONSE_V1).unwrap();
    match &parsed {
        Message::Response {
            id: 1,
            body:
                Response::Hello {
                    protocol_version,
                    capabilities,
                },
        } => {
            assert_eq!(*protocol_version, PROTOCOL_VERSION);
            assert!(capabilities.contains(&"session.focus".to_string()));
            assert!(!capabilities.iter().any(|c| c == "sdk.handshake"));
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(value(&serde_json::to_string(&parsed).unwrap()), value(HELLO_RESPONSE_V1));
}

#[test]
fn v1_negotiation_fixture_tracks_sdk_source_and_version_fields() {
    let parsed: Message = serde_json::from_str(NEGOTIATE_REQUEST_V1).unwrap();
    assert_eq!(value(&serde_json::to_string(&parsed).unwrap()), value(NEGOTIATE_REQUEST_V1));
    match parsed {
        Message::Request {
            id: 2,
            body:
                Request::SystemNegotiate {
                    client_name,
                    client_source,
                    client_version,
                    protocol_version,
                    capabilities,
                },
        } => {
            assert_eq!(client_name, "dotterm-sdk");
            assert_eq!(client_source, ClientSource::Sdk);
            assert_eq!(client_version, "1.0.0");
            assert_eq!(protocol_version, 1);
            assert_eq!(capabilities, vec!["sdk.source".to_string()]);
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn unknown_error_codes_and_fields_are_tolerated() {
    let parsed: Message = serde_json::from_str(ERROR_UNKNOWN).unwrap();
    match parsed {
        Message::Response {
            id: 2,
            body: Response::Error { code, message },
        } => {
            assert_eq!(code, "future_error_code");
            assert_eq!(message, "unknown future code");
        }
        other => panic!("unexpected: {other:?}"),
    }

    let parsed: Message = serde_json::from_str(STATUS_UNKNOWN_FIELD).unwrap();
    match parsed {
        Message::Response {
            id: 3,
            body:
                Response::Status {
                    version,
                    uptime_seconds,
                    session_count,
                },
        } => {
            assert_eq!(version, "0.1.0");
            assert_eq!(uptime_seconds, 5);
            assert_eq!(session_count, 1);
        }
        other => panic!("unexpected: {other:?}"),
    }

    let parsed: Message = serde_json::from_str(HELLO_FUTURE_FIELDS).unwrap();
    assert!(matches!(
        parsed,
        Message::Request {
            id: 3,
            body: Request::SystemHello {
                client_source: ClientSource::Plugin,
                ..
            }
        }
    ));
}

#[test]
fn known_event_ignores_extra_fields_and_unknown_event_stays_parseable_raw() {
    let parsed: Message = serde_json::from_str(EVENT_PROFILE_CHANGED_V1).unwrap();
    match parsed {
        Message::Event(Event::ProfileChanged { id, revision }) => {
            assert_eq!(id, "demo");
            assert_eq!(revision, 4);
        }
        other => panic!("unexpected: {other:?}"),
    }

    // Unknown event names are not representable by the strict protocol enum
    // (GUI/legacy decoders); the lenient IPC decoder preserves them (tested in
    // crates/ipc/tests/lenient_golden.rs), and the SDK maps them to
    // `Event::Unknown`.
    let raw = value(EVENT_UNKNOWN_V2);
    assert_eq!(raw["kind"], "event");
    assert_eq!(raw["event"], "hookEvent");
    assert_eq!(raw["data"]["seq"], 42);
    assert!(serde_json::from_str::<Message>(EVENT_UNKNOWN_V2).is_err());
}
