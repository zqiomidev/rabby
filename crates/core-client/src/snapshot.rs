//! Snapshot text rendering and structured snapshot payloads.

use rabby_protocol::{LineDelta, TerminalSnapshot};
use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthStr;

/// Cursor position inside the visible grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CursorPosition {
    pub row: u16,
    pub column: u16,
}

/// Canonical `session.snapshot` result payload (`format=text|json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshotPayload {
    pub session_id: String,
    pub seq: u64,
    pub revision: u64,
    pub cols: u16,
    pub rows: u16,
    pub cursor: CursorPosition,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<LineDelta>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<rabby_protocol::StyleTableUpdate>,
}

/// Render the visible grid of a snapshot as plain text (rows joined by `\n`,
/// runs placed at their cell columns with gaps filled by spaces).
pub fn snapshot_text(snapshot: &TerminalSnapshot) -> String {
    let row_count = (snapshot.rows as usize).max(
        snapshot
            .lines
            .iter()
            .map(|line| line.row as usize + 1)
            .max()
            .unwrap_or(0),
    );
    let mut rows: Vec<String> = vec![String::new(); row_count];
    for line in &snapshot.lines {
        if let Some(slot) = rows.get_mut(line.row as usize) {
            *slot = line_text(line);
        }
    }
    rows.join("\n")
}

/// Render scrollback history lines (oldest first) into trimmed text strings.
pub fn history_lines(history: &rabby_protocol::TerminalHistory) -> Vec<String> {
    history
        .lines
        .iter()
        .map(|line| line_text(line).trim_end().to_string())
        .collect()
}

/// Render visible snapshot rows into trimmed text strings (top to bottom).
pub fn snapshot_lines(snapshot: &rabby_protocol::TerminalSnapshot) -> Vec<String> {
    snapshot_text(snapshot)
        .lines()
        .map(|line| line.trim_end().to_string())
        .collect()
}

/// Render one line's glyph runs into a string (gaps filled with spaces).
pub fn line_text(line: &LineDelta) -> String {
    let mut out = String::new();
    let mut col = 0usize;
    for run in &line.runs {
        let target = run.column as usize;
        if target > col {
            out.extend(std::iter::repeat(' ').take(target - col));
            col = target;
        }
        out.push_str(&run.text);
        col += UnicodeWidthStr::width(run.text.as_str());
    }
    out.trim_end().to_string()
}

/// Build the structured JSON payload for a snapshot result.
pub fn snapshot_payload(snapshot: &TerminalSnapshot, include_lines: bool) -> SessionSnapshotPayload {
    SessionSnapshotPayload {
        session_id: snapshot.session_id.clone(),
        seq: snapshot.seq,
        revision: snapshot.revision,
        cols: snapshot.cols,
        rows: snapshot.rows,
        cursor: CursorPosition {
            row: snapshot.cursor_row,
            column: snapshot.cursor_column,
        },
        text: snapshot_text(snapshot),
        lines: include_lines.then(|| snapshot.lines.clone()),
        styles: include_lines.then(|| snapshot.styles.clone()),
    }
}

/// Small local screen buffer used by `cli attach` to apply snapshot + delta
/// updates and render visible text.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    cols: u16,
    rows: u16,
    rows_text: Vec<String>,
    pub cursor_row: u16,
    pub cursor_column: u16,
}

impl Screen {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    pub fn apply_snapshot(&mut self, snapshot: &TerminalSnapshot) {
        self.cols = snapshot.cols;
        self.rows = snapshot.rows;
        let row_count = (snapshot.rows as usize)
            .max(
                snapshot
                    .lines
                    .iter()
                    .map(|line| line.row as usize + 1)
                    .max()
                    .unwrap_or(0),
            )
            .max(1);
        self.rows_text = vec![String::new(); row_count];
        for line in &snapshot.lines {
            if let Some(slot) = self.rows_text.get_mut(line.row as usize) {
                *slot = line_text(line);
            }
        }
        self.cursor_row = snapshot.cursor_row;
        self.cursor_column = snapshot.cursor_column;
    }

    pub fn apply_delta(&mut self, delta: &rabby_protocol::TerminalDelta) {
        let row_count = (self.rows as usize).max(
            delta
                .lines
                .iter()
                .map(|line| line.row as usize + 1)
                .max()
                .unwrap_or(0),
        );
        if self.rows_text.len() < row_count {
            self.rows_text.resize(row_count, String::new());
        }
        for line in &delta.lines {
            if let Some(slot) = self.rows_text.get_mut(line.row as usize) {
                *slot = line_text(line);
            }
        }
        self.cursor_row = delta.cursor_row;
        self.cursor_column = delta.cursor_column;
    }

    /// Visible grid rendered as rows joined by newlines.
    pub fn render_text(&self) -> String {
        self.rows_text.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::{GlyphRun, LineDelta, StyleTableUpdate};

    fn sample_snapshot() -> TerminalSnapshot {
        TerminalSnapshot {
            session_id: "s1".into(),
            seq: 7,
            revision: 1,
            cols: 20,
            rows: 3,
            lines: vec![
                LineDelta {
                    row: 0,
                    runs: vec![
                        GlyphRun { column: 0, text: "hello".into(), style: 1 },
                        GlyphRun { column: 6, text: "world".into(), style: 1 },
                    ],
                },
                LineDelta {
                    row: 1,
                    runs: vec![GlyphRun { column: 0, text: "READY>".into(), style: 1 }],
                },
            ],
            cursor_row: 1,
            cursor_column: 6,
            modes: Default::default(),
            styles: StyleTableUpdate::default(),
        }
    }

    #[test]
    fn snapshot_text_places_runs_at_columns() {
        let text = snapshot_text(&sample_snapshot());
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines[0], "hello world");
        assert_eq!(lines[1], "READY>");
        assert_eq!(lines[2], "");
    }

    #[test]
    fn snapshot_text_handles_wide_characters() {
        let snapshot = TerminalSnapshot {
            session_id: "s1".into(),
            seq: 1,
            revision: 1,
            cols: 10,
            rows: 1,
            lines: vec![LineDelta {
                row: 0,
                runs: vec![
                    GlyphRun { column: 0, text: "中文".into(), style: 1 },
                    GlyphRun { column: 5, text: "x".into(), style: 1 },
                ],
            }],
            cursor_row: 0,
            cursor_column: 6,
            modes: Default::default(),
            styles: StyleTableUpdate::default(),
        };
        assert_eq!(snapshot_text(&snapshot), "中文 x");
    }

    #[test]
    fn snapshot_payload_includes_metadata_and_optional_lines() {
        let snapshot = sample_snapshot();
        let payload = snapshot_payload(&snapshot, false);
        let value = serde_json::to_value(&payload).unwrap();
        assert_eq!(value["session_id"], "s1");
        assert_eq!(value["seq"], 7);
        assert_eq!(value["revision"], 1);
        assert_eq!(value["cols"], 20);
        assert_eq!(value["rows"], 3);
        assert_eq!(value["cursor"]["row"], 1);
        assert_eq!(value["cursor"]["column"], 6);
        assert_eq!(value["text"], "hello world\nREADY>\n");
        assert!(value.get("lines").is_none());
        assert!(value.get("styles").is_none());

        let detailed = serde_json::to_value(snapshot_payload(&snapshot, true)).unwrap();
        assert!(detailed["lines"].is_array());
        assert_eq!(detailed["lines"][0]["row"], 0);
        assert_eq!(detailed["lines"][0]["runs"][0]["text"], "hello");
        assert!(detailed["styles"].is_object());
    }

    #[test]
    fn screen_applies_snapshot_and_deltas() {
        let snapshot = sample_snapshot();
        let mut screen = Screen::new();
        screen.apply_snapshot(&snapshot);
        assert_eq!(screen.cols(), 20);
        assert_eq!(screen.rows(), 3);
        assert!(screen.render_text().contains("hello world"));
        assert!(screen.render_text().contains("READY>"));

        screen.apply_delta(&rabby_protocol::TerminalDelta {
            history_len: 0,
            session_id: "s1".into(),
            seq: 8,
            revision: 2,
            lines: vec![LineDelta {
                row: 2,
                runs: vec![GlyphRun { column: 0, text: "DONE".into(), style: 1 }],
            }],
            cursor_row: 2,
            cursor_column: 4,
            modes: Default::default(),
            styles: StyleTableUpdate::default(),
        });
        let text = screen.render_text();
        assert!(text.contains("DONE"));
        assert!(text.contains("hello world"));
        assert_eq!(screen.cursor_row, 2);
        assert_eq!(screen.cursor_column, 4);
    }
}
