//! Current-protocol JSON wire-format regression checks.

use rabby_protocol::{ClientSource, Message, Request, Response, PROTOCOL_VERSION};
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
                "client_name": "rabby-gui",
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
            assert_eq!(client_name, "rabby-gui");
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
                "client_name": "rabby-gui",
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
fn sftp_requests_responses_and_events_roundtrip() {
    let req: Message = serde_json::from_value(json!({
        "kind": "request",
        "id": 7,
        "body": {
            "method": "sftpUpload",
            "params": {
                "session_id": "s-1",
                "local_paths": ["C:/tmp/a.txt"],
                "remote_dir": "/home/user",
                "overwrite": true
            }
        }
    }))
    .unwrap();
    match &req {
        Message::Request {
            id: 7,
            body: Request::SftpUpload {
                session_id,
                local_paths,
                remote_dir,
                overwrite,
            },
        } => {
            assert_eq!(session_id, "s-1");
            assert_eq!(local_paths, &vec!["C:/tmp/a.txt".to_string()]);
            assert_eq!(remote_dir, "/home/user");
            assert!(*overwrite);
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(value(&serde_json::to_string(&req).unwrap()), json!({
        "kind": "request",
        "id": 7,
        "body": {
            "method": "sftpUpload",
            "params": {
                "session_id": "s-1",
                "local_paths": ["C:/tmp/a.txt"],
                "remote_dir": "/home/user",
                "overwrite": true
            }
        }
    }));

    let resp: Message = serde_json::from_value(json!({
        "kind": "response",
        "id": 7,
        "body": {
            "result": "sftpListed",
            "data": {
                "session_id": "s-1",
                "path": "/home/user",
                "files": [{
                    "name": "a.txt",
                    "path": "/home/user/a.txt",
                    "is_dir": false,
                    "is_symlink": false,
                    "size": 12,
                    "modified": 1704067200,
                    "mode": 420,
                    "mode_string": "-rw-r--r--"
                }]
            }
        }
    }))
    .unwrap();
    assert!(matches!(resp, Message::Response { id: 7, body: Response::SftpListed { .. } }));

    let ev: Message = serde_json::from_value(json!({
        "kind": "event",
        "event": "sftpTransferProgress",
        "data": {
            "transfer_id": "t-1",
            "session_id": "s-1",
            "direction": "upload",
            "source": "C:/tmp/a.txt",
            "target": "/home/user/a.txt",
            "transferred": 12,
            "total": 12,
            "state": "done"
        }
    }))
    .unwrap();
    assert!(matches!(ev, Message::Event(rabby_protocol::Event::SftpTransferProgress(_))));
}

#[test]
fn scp_requests_roundtrip() {
    let up: Message = serde_json::from_value(json!({
        "kind": "request",
        "id": 9,
        "body": {
            "method": "scpUpload",
            "params": {
                "session_id": "s-1",
                "local_paths": ["C:/tmp/a.txt"],
                "remote_target": "/home/user/a.txt",
                "recursive": true,
                "preserve_times": true
            }
        }
    }))
    .unwrap();
    match &up {
        Message::Request {
            id: 9,
            body: Request::ScpUpload { recursive, preserve_times, .. },
        } => {
            assert!(*recursive);
            assert!(*preserve_times);
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(value(&serde_json::to_string(&up).unwrap()), json!({
        "kind": "request",
        "id": 9,
        "body": {
            "method": "scpUpload",
            "params": {
                "session_id": "s-1",
                "local_paths": ["C:/tmp/a.txt"],
                "remote_target": "/home/user/a.txt",
                "recursive": true,
                "preserve_times": true
            }
        }
    }));
    let down: Message = serde_json::from_value(json!({
        "kind": "request",
        "id": 10,
        "body": {
            "method": "scpDownload",
            "params": {
                "session_id": "s-1",
                "remote_paths": ["/home/user/a.txt"],
                "local_target": "C:/tmp",
                "recursive": false
            }
        }
    }))
    .unwrap();
    assert!(matches!(down, Message::Request { id: 10, body: Request::ScpDownload { .. } }));
}

#[test]
fn session_rename_request_response_and_event_roundtrip() {
    let req: Message = serde_json::from_value(json!({
        "kind": "request",
        "id": 11,
        "body": {
            "method": "sessionRename",
            "params": {"session_id": "s-abc-1", "alias": "Build Shell"}
        }
    }))
    .unwrap();
    match &req {
        Message::Request {
            id: 11,
            body: Request::SessionRename { session_id, alias },
        } => {
            assert_eq!(session_id, "s-abc-1");
            assert_eq!(alias.as_deref(), Some("Build Shell"));
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(value(&serde_json::to_string(&req).unwrap()), json!({
        "kind": "request",
        "id": 11,
        "body": {
            "method": "sessionRename",
            "params": {"session_id": "s-abc-1", "alias": "Build Shell"}
        }
    }));

    let clear: Message = serde_json::from_value(json!({
        "kind": "request",
        "id": 12,
        "body": {"method": "sessionRename", "params": {"session_id": "s-abc-1"}}
    }))
    .unwrap();
    assert!(matches!(
        clear,
        Message::Request {
            id: 12,
            body: Request::SessionRename { alias: None, .. }
        }
    ));

    let info = json!({
        "id": "s-abc-1",
        "profile_id": "dev",
        "state": "Connected",
        "connection_type": "ssh",
        "profile_revision": 1,
        "recording": true,
        "display_name": "Build Shell",
        "alias": "Build Shell"
    });
    let resp: Message = serde_json::from_value(json!({
        "kind": "response",
        "id": 11,
        "body": {"result": "sessionRenamed", "data": info}
    }))
    .unwrap();
    match &resp {
        Message::Response {
            body: Response::SessionRenamed(session),
            ..
        } => {
            assert_eq!(session.id, "s-abc-1");
            assert_eq!(session.display_name, "Build Shell");
            assert_eq!(session.alias.as_deref(), Some("Build Shell"));
            assert!(session.recording);
        }
        other => panic!("unexpected: {other:?}"),
    }

    let ev: Message = serde_json::from_value(json!({
        "kind": "event",
        "event": "sessionRenamed",
        "data": {
            "session_id": "s-abc-1",
            "display_name": "Build Shell",
            "alias": "Build Shell"
        }
    }))
    .unwrap();
    match &ev {
        Message::Event(rabby_protocol::Event::SessionRenamed {
            session_id,
            display_name,
            alias,
        }) => {
            assert_eq!(session_id, "s-abc-1");
            assert_eq!(display_name, "Build Shell");
            assert_eq!(alias.as_deref(), Some("Build Shell"));
        }
        other => panic!("unexpected: {other:?}"),
    }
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
