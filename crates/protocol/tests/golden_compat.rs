//! Current-protocol JSON wire-format regression checks.

use dotterm_protocol::{ClientSource, Message, Request, Response, PROTOCOL_VERSION};
use serde_json::{json, Value};

fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn hello_request_and_response_roundtrip() {
    let req: Message = serde_json::from_value(json!({
        "kind": "request",
        "id": 1,
        "body": {
            "method": "systemHello",
            "params": {
                "client_name": "dotterm-gui",
                "client_source": "gui",
                "protocol_version": PROTOCOL_VERSION
            }
        }
    }))
    .unwrap();
    match &req {
        Message::Request {
            id: 1,
            body: Request::SystemHello {
                client_name,
                client_source,
                protocol_version,
            },
        } => {
            assert_eq!(client_name, "dotterm-gui");
            assert_eq!(*client_source, ClientSource::Gui);
            assert_eq!(*protocol_version, PROTOCOL_VERSION);
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(value(&serde_json::to_string(&req).unwrap()), json!({
        "kind": "request",
        "id": 1,
        "body": {
            "method": "systemHello",
            "params": {
                "client_name": "dotterm-gui",
                "client_source": "gui",
                "protocol_version": PROTOCOL_VERSION
            }
        }
    }));

    let resp: Message = serde_json::from_value(json!({
        "kind": "response",
        "id": 1,
        "body": {
            "result": "hello",
            "data": {
                "protocol_version": PROTOCOL_VERSION,
                "capabilities": ["session.focus", "session.subscribe"]
            }
        }
    }))
    .unwrap();
    match &resp {
        Message::Response {
            id: 1,
            body: Response::Hello {
                protocol_version,
                capabilities,
            },
        } => {
            assert_eq!(*protocol_version, PROTOCOL_VERSION);
            assert!(capabilities.contains(&"session.focus".to_string()));
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(value(&serde_json::to_string(&resp).unwrap()), json!({
        "kind": "response",
        "id": 1,
        "body": {
            "result": "hello",
            "data": {
                "protocol_version": PROTOCOL_VERSION,
                "capabilities": ["session.focus", "session.subscribe"]
            }
        }
    }));
}

#[test]
fn unknown_method_and_event_are_rejected() {
    assert!(serde_json::from_value::<Message>(json!({
        "kind": "request",
        "id": 2,
        "body": {"method": "systemNegotiate", "params": {}}
    }))
    .is_err());
    assert!(serde_json::from_value::<Message>(json!({
        "kind": "event",
        "event": "futureEvent",
        "data": {"seq": 42}
    }))
    .is_err());
}
