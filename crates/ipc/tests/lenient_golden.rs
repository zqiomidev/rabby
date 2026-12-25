//! Golden fixtures for lenient IPC frame decoding (docs/15 §3.2 rule 3).

use dotterm_ipc::{
    decode_frame_payload, decode_frame_payload_lenient, LenientFrame,
};
use dotterm_protocol::{Event, Message};

const EVENT_UNKNOWN_V2: &str =
    include_str!("../../protocol/tests/fixtures/message_event_unknown_v2.json");
const EVENT_PROFILE_CHANGED_V1: &str =
    include_str!("../../protocol/tests/fixtures/message_event_profile_changed_v1.json");
const HELLO_REQUEST_V1: &str =
    include_str!("../../protocol/tests/fixtures/message_request_hello_v1.json");
const ERROR_UNKNOWN: &str =
    include_str!("../../protocol/tests/fixtures/message_response_error_unknown.json");

#[test]
fn unknown_event_fixture_is_preserved_by_lenient_decoder_only() {
    // Strict decoder rejects the future event name (legacy behavior).
    assert!(decode_frame_payload(EVENT_UNKNOWN_V2.as_bytes()).is_err());

    match decode_frame_payload_lenient(EVENT_UNKNOWN_V2.as_bytes()).unwrap() {
        LenientFrame::UnknownEvent { name, raw } => {
            assert_eq!(name, "hookEvent");
            assert_eq!(raw["id"], "evt_01");
            assert_eq!(raw["seq"], 42);
        }
        other => panic!("expected unknown event, got {other:?}"),
    }
}

#[test]
fn known_event_hello_and_error_fixtures_decode_leniently() {
    match decode_frame_payload_lenient(EVENT_PROFILE_CHANGED_V1.as_bytes()).unwrap() {
        LenientFrame::Known(Message::Event(Event::ProfileChanged { id, revision })) => {
            assert_eq!(id, "demo");
            assert_eq!(revision, 4);
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert!(matches!(
        decode_frame_payload_lenient(HELLO_REQUEST_V1.as_bytes()).unwrap(),
        LenientFrame::Known(Message::Request { .. })
    ));
    match decode_frame_payload_lenient(ERROR_UNKNOWN.as_bytes()).unwrap() {
        LenientFrame::Known(Message::Response {
            body: dotterm_protocol::Response::Error { code, .. },
            ..
        }) => assert_eq!(code, "future_error_code"),
        other => panic!("unexpected: {other:?}"),
    }
}
