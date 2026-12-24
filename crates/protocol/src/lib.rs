//! Core <-> clients (GUI / CLI / MCP) IPC contract.
//!
//! All clients share this single protocol. Core is the only source of truth;
//! clients are thin views / input devices. This crate depends on neither
//! Tokio, GPUI, nor any transport adapter.

use serde::{Deserialize, Serialize};

/// Current protocol version. Bump on breaking change; negotiate via `system.hello`.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum single frame payload size (bytes).
pub const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// Who originated a request. Recorded in audit log, never trusted for auth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientSource {
    Gui,
    Cli,
    Mcp,
}

/// Where a command / input should be delivered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    Active,
    AllSplits,
    Session(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum SessionState {
    Starting,
    Connected,
    Disconnected,
    Reconnecting,
    Failed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionType {
    Local,
    Ssh,
    Wsl,
    Serial,
    Telnet,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSummary {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub favorite: bool,
    pub diagnostic_error_count: usize,
    pub diagnostic_warning_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: String,
    pub code: String,
    pub message: String,
    pub source: String,
    pub file: String,
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub pointer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileDocument {
    pub id: String,
    pub path: String,
    pub format: String,
    pub content: String,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub profile_id: String,
    pub state: SessionState,
    pub connection_type: ConnectionType,
    pub profile_revision: u64,
}

/// A contiguous run of cells sharing the same attributes, in a single line.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlyphRun {
    pub column: u16,
    pub text: String,
    /// Packed style id resolved by the theme pipeline on the client side.
    pub style: u32,
}

/// Foreground/background color of an extended cell style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StyleColor {
    Default,
    /// ANSI palette entry 0..15.
    Ansi(u8),
    /// 256-color palette index.
    Indexed(u8),
    /// 24-bit RGB color.
    Rgb(u8, u8, u8),
}

/// Extended cell style definition referenced by an extended `GlyphRun::style`
/// (`style & (1 << 31) != 0`; low 31 bits are the 1-based id in the table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellStyle {
    pub fg: StyleColor,
    pub bg: StyleColor,
    /// Display attribute bits (see the terminal-model style flags).
    #[serde(default)]
    pub flags: u8,
}

/// Append-only slice of the per-session extended style table.
///
/// Entries are assigned stable 1-based ids: `entries[i]` has id
/// `start_id + i`. Snapshots carry the full table with `start_id == 1`;
/// deltas carry only newly interned entries. An empty `entries` list means no
/// table change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleTableUpdate {
    #[serde(default)]
    pub start_id: u32,
    #[serde(default)]
    pub entries: Vec<CellStyle>,
}

impl StyleTableUpdate {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineDelta {
    pub row: u16,
    pub runs: Vec<GlyphRun>,
}

/// Increment of visible grid changes. Monotonic `seq` per session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalDelta {
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    pub lines: Vec<LineDelta>,
    pub cursor_row: u16,
    pub cursor_column: u16,
    /// Newly interned extended styles referenced by this delta.
    #[serde(default, skip_serializing_if = "StyleTableUpdate::is_empty")]
    pub styles: StyleTableUpdate,
}

/// Full grid state, carrying the `seq` it represents so deltas can resume atomically.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalSnapshot {
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub rows: u16,
    pub lines: Vec<LineDelta>,
    pub cursor_row: u16,
    pub cursor_column: u16,
    /// Full extended style table (`start_id == 1` when non-empty).
    #[serde(default, skip_serializing_if = "StyleTableUpdate::is_empty")]
    pub styles: StyleTableUpdate,
}

/// One paginated slice of a [`TerminalSnapshot`] (docs/02 §5.6 P0: snapshot
/// chunks avoid sending an unbounded grid in one frame). All slices of the same
/// snapshot share `seq`; the client stitches them back into one grid and only
/// applies deltas with `seq > snapshot.seq`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalSnapshotSlice {
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub rows: u16,
    /// First visible row included in `lines`.
    pub start_row: u16,
    pub total_rows: u16,
    pub lines: Vec<LineDelta>,
    pub cursor_row: u16,
    pub cursor_column: u16,
    /// Full extended style table on the first slice (`start_row == 0`); empty on
    /// later slices so the table is not repeated.
    #[serde(default, skip_serializing_if = "StyleTableUpdate::is_empty")]
    pub styles: StyleTableUpdate,
    /// True when this slice reaches `total_rows`.
    pub done: bool,
}

/// Aggregate performance counters exposed via `system.metrics` (docs/02 §5.6).
/// Never contains session contents or secrets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreMetrics {
    #[serde(default)]
    pub frames_sent: u64,
    #[serde(default)]
    pub bytes_sent: u64,
    #[serde(default)]
    pub frames_received: u64,
    #[serde(default)]
    pub bytes_received: u64,
    #[serde(default)]
    pub serialize_nanos_total: u64,
    #[serde(default)]
    pub deserialize_nanos_total: u64,
    #[serde(default)]
    pub deltas_sent: u64,
    #[serde(default)]
    pub deltas_dropped: u64,
    #[serde(default)]
    pub deltas_coalesced: u64,
    #[serde(default)]
    pub resyncs: u64,
    #[serde(default)]
    pub snapshot_slices: u64,
    #[serde(default)]
    pub connected_clients: u64,
    /// Resident set size of the Core process, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
}

/// MCP server lifecycle state (docs/08 §9). `Degraded` is reserved for the
/// aggregate view; individual servers use the other states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpState {
    Disabled,
    Starting,
    Connected,
    Degraded,
    Disconnected,
    Failed,
    Stopped,
}

/// Tool metadata cached from an MCP server's `tools/list` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Tool input schema as returned by the server (JSON Schema object).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<serde_json::Value>,
}

/// Per-server MCP status reported by `mcp.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerStatus {
    pub id: String,
    /// `stdio` or `streamable-http`.
    pub transport: String,
    pub enabled: bool,
    pub state: McpState,
    pub connected: bool,
    #[serde(default)]
    pub tools: Vec<McpToolInfo>,
    /// Redacted error summary (never contains secret values).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Profile that declared this server (or referenced it by id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_profile: Option<String>,
}

/// Result of a successful `mcp.invoke` round trip. Tool-level errors are
/// reported with `is_error == true` and the raw `CallToolResult` in
/// `result_json`; protocol/permission failures use `Response::Error`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCallResult {
    pub server_id: String,
    pub tool: String,
    /// Core-generated request id for tracing/cancellation.
    pub request_id: String,
    pub is_error: bool,
    /// MCP `CallToolResult` serialized as JSON.
    pub result_json: String,
}

/// Client -> Core requests.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "camelCase")]
pub enum Request {
    SystemHello { client_name: String, client_source: ClientSource },
    SystemStatus,

    ProfileList,
    ProfileRead { id: String },
    ProfileValidate { id: String },
    ProfileSave { id: String, expected_revision: u64, content: String },
    ProfileWatch,

    SessionOpen { profile_id: String },
    SessionList,
    SessionClose { session_id: String },
    /// Set or query the focused (active) session. `Some(id)` validates the
    /// session exists and makes it Core's active session; `None` only queries.
    SessionFocus {
        #[serde(default)]
        session_id: Option<String>,
    },
    /// Raw input bytes (base64-encoded string) written into a session's input stream.
    /// Shared single entry point for GUI keyboard, CLI, and MCP/Agent.
    SessionInput {
        session_id: String,
        target: Target,
        data_base64: String,
        source: ClientSource,
    },
    SessionResize {
        session_id: String,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    },
    SessionSubscribe { session_id: String, last_seq: u64 },
    SessionSnapshot { session_id: String },
    /// Paginated visible-grid snapshot slice (P0: chunked snapshots).
    SessionSnapshotSlice {
        session_id: String,
        #[serde(default)]
        start_row: u16,
        #[serde(default)]
        max_rows: u16,
    },
    /// Declare which sessions are visible/active for delta push filtering.
    /// Clients that never call this keep the legacy behavior of receiving
    /// deltas for every session.
    SessionSetVisible { session_ids: Vec<String> },
    /// Aggregate transport/performance counters (never session contents).
    SystemMetrics,

    /// Expand a Profile quick command template and write the result to a session.
    /// Primary automation entry point for Agents.
    CommandRun {
        profile_id: String,
        command_id: String,
        args: std::collections::BTreeMap<String, String>,
        target: Target,
        source: ClientSource,
    },

    McpInvoke { server_id: String, tool: String, args_json: String },
    McpStatus,
}

/// Core -> Client responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "result", content = "data", rename_all = "camelCase")]
pub enum Response {
    Ok,
    Error { code: String, message: String },
    Hello { protocol_version: u32, capabilities: Vec<String> },
    Status { version: String, uptime_seconds: u64, session_count: usize },
    Profiles(Vec<ProfileSummary>),
    Profile(ProfileDocument),
    Diagnostics(Vec<Diagnostic>),
    Saved { revision: u64 },
    Session(SessionInfo),
    Sessions(Vec<SessionInfo>),
    /// Result of `Request::SessionFocus`: the focused id plus its session
    /// info when the session still exists.
    SessionFocus {
        focused: bool,
        session_id: Option<String>,
        session: Option<SessionInfo>,
    },
    Delta(TerminalDelta),
    Snapshot(TerminalSnapshot),
    SnapshotSlice(TerminalSnapshotSlice),
    Metrics(CoreMetrics),
    /// Per-server MCP status (docs/08 §9); replaces the former
    /// `unsupported_capability` error for `Request::McpStatus`.
    McpStatus { servers: Vec<McpServerStatus> },
    /// Result of `Request::McpInvoke`.
    McpResult(McpCallResult),
}

/// Core -> Client asynchronous events.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "camelCase")]
pub enum Event {
    ProfileChanged { id: String, revision: u64 },
    ProfileDiagnostics { id: String, diagnostics: Vec<Diagnostic> },
    SessionCreated(SessionInfo),
    SessionStateChanged { session_id: String, state: SessionState },
    TerminalDelta(TerminalDelta),
    /// Sent when a client's bounded delta queue overflowed and intermediate
    /// deltas were dropped. The client must request `session.snapshot` to
    /// resync; `latest_seq` is the newest delta sequence known at drop time.
    TerminalResync { session_id: String, latest_seq: u64 },
    TerminalTitleChanged { session_id: String, title: String },
    TerminalBell { session_id: String },
    McpRequested { request_id: String },
    McpResult { request_id: String, data_json: String },
    CoreShutdown,
}

/// A framed message on the wire (one JSON object per length-prefixed frame).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Message {
    Request { id: u64, body: Request },
    Response { id: u64, body: Response },
    Event(Event),
}

#[cfg(test)]
mod tests {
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
    fn new_perf_p0_messages_roundtrip_and_legacy_defaults_hold() {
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
    fn roundtrip_delta() {
        let d = TerminalDelta {
            session_id: "s1".into(),
            seq: 42,
            revision: 7,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![GlyphRun { column: 0, text: "hello".into(), style: 1 }],
            }],
            cursor_row: 0,
            cursor_column: 5,
            styles: StyleTableUpdate::default(),
        };
        let json = serde_json::to_string(&Event::TerminalDelta(d)).unwrap();
        let back: Event = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, Event::TerminalDelta(x) if x.seq == 42));
    }

    #[test]
    fn legacy_terminal_payloads_without_styles_still_parse() {
        let legacy_delta = r#"{
            "event": "terminalDelta",
            "data": {
                "session_id": "s1",
                "seq": 3,
                "revision": 1,
                "lines": [],
                "cursor_row": 0,
                "cursor_column": 0
            }
        }"#;
        let parsed: Event = serde_json::from_str(legacy_delta).unwrap();
        match parsed {
            Event::TerminalDelta(d) => assert!(d.styles.is_empty()),
            other => panic!("unexpected: {other:?}"),
        }

        let legacy_snapshot = r#"{
            "session_id": "s1",
            "seq": 4,
            "revision": 1,
            "cols": 80,
            "rows": 24,
            "lines": [],
            "cursor_row": 0,
            "cursor_column": 0
        }"#;
        let snapshot: TerminalSnapshot = serde_json::from_str(legacy_snapshot).unwrap();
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
    fn mcp_status_and_result_responses_roundtrip() {
        let status = Response::McpStatus {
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
                },
            ],
        };
        let text = serde_json::to_string(&status).unwrap();
        let back: Response = serde_json::from_str(&text).unwrap();
        match back {
            Response::McpStatus { servers } => {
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

        let result = Response::McpResult(McpCallResult {
            server_id: "filesystem".into(),
            tool: "read_file".into(),
            request_id: "req-1".into(),
            is_error: false,
            result_json: r#"{"content":[{"type":"text","text":"hi"}]}"#.into(),
        });
        let text = serde_json::to_string(&result).unwrap();
        assert!(text.contains(r#""result":"mcpResult""#));
        let back: Response = serde_json::from_str(&text).unwrap();
        match back {
            Response::McpResult(r) => {
                assert_eq!(r.server_id, "filesystem");
                assert!(!r.is_error);
                assert!(r.result_json.contains("hi"));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn mcp_state_and_tool_info_serde_are_stable_and_lenient() {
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
        // Forward-compatible: new optional fields may be omitted by older peers.
        let minimal = r#"{"id":"s","transport":"stdio","enabled":true,"state":"stopped","connected":false}"#;
        let parsed: McpServerStatus = serde_json::from_str(minimal).unwrap();
        assert!(parsed.tools.is_empty());
        assert!(parsed.error.is_none());
        assert!(parsed.source_profile.is_none());

        let minimal_legacy = r#"{"result":"profiles","data":[]}"#;
        let _: Response = serde_json::from_str(minimal_legacy).unwrap();
    }

    #[test]
    fn mcp_invoke_and_status_requests_roundtrip_with_existing_shape() {
        let msgs = [
            Message::Request { id: 1, body: Request::McpStatus },
            Message::Request {
                id: 2,
                body: Request::McpInvoke {
                    server_id: "filesystem".into(),
                    tool: "read_file".into(),
                    args_json: r#"{"path":"."}"#.into(),
                },
            },
        ];
        for msg in msgs {
            let json = serde_json::to_string(&msg).unwrap();
            let back: Message = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::to_value(&msg).unwrap());
        }
        // Existing wire names are unchanged (backward compatibility).
        let json = serde_json::to_string(&Request::McpInvoke {
            server_id: "s".into(),
            tool: "t".into(),
            args_json: "{}".into(),
        })
        .unwrap();
        assert!(json.contains(r#""method":"mcpInvoke""#));
        assert!(serde_json::to_string(&Request::McpStatus).unwrap().contains(r#""method":"mcpStatus""#));
    }
}
