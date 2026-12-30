//! Pure text extraction, selection and in-viewport search over a [`Frame`].
//!
//! The GUI terminal only receives visible viewport rows (`protocol` carries no
//! scrollback RPC), so selection, copy and search operate on the visible frame.
//! Everything here is GPU-independent and unit-tested.

use unicode_width::UnicodeWidthChar;

use crate::{DrawLine, Frame};

/// Zero-based cell coordinate inside the visible grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellPos {
    pub row: u16,
    pub col: u16,
}

impl CellPos {
    pub const fn new(row: u16, col: u16) -> Self {
        Self { row, col }
    }
}

/// Inclusive range selection anchored at `anchor` and extended to `head`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: CellPos,
    pub head: CellPos,
}

impl Selection {
    pub fn new(anchor: CellPos, head: CellPos) -> Self {
        Self { anchor, head }
    }

    /// Selection ordered top-left to bottom-right.
    pub fn normalized(&self) -> (CellPos, CellPos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// Whether a cell falls inside the selection (both ends inclusive).
    pub fn contains(&self, row: u16, col: u16) -> bool {
        let (start, end) = self.normalized();
        let pos = CellPos::new(row, col);
        pos >= start && pos <= end
    }

    /// Extend the selection's head to `pos` (for mouse drag).
    pub fn with_head(mut self, pos: CellPos) -> Self {
        self.head = pos;
        self
    }
}

/// A single search hit on one visible row (columns are cell coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    pub row: u16,
    pub start_col: u16,
    /// Exclusive end column.
    pub end_col: u16,
}

impl SearchMatch {
    pub fn contains(&self, row: u16, col: u16) -> bool {
        self.row == row && col >= self.start_col && col < self.end_col
    }

    pub fn label(&self) -> String {
        format!("L{}:{}", self.row + 1, self.start_col + 1)
    }
}

/// Extract one visible row as text with trailing spaces trimmed.
pub fn line_text(line: &DrawLine) -> String {
    let mut out = String::new();
    for span in &line.spans {
        out.push_str(&span.text);
    }
    out.trim_end().to_string()
}

/// Extract the full visible frame as plain text (rows joined by `\n`).
pub fn frame_text(frame: &Frame) -> String {
    let mut rows: Vec<String> = vec![String::new(); frame.lines.len()];
    for line in &frame.lines {
        if let Some(slot) = rows.get_mut(line.row as usize) {
            *slot = line_text(line);
        }
    }
    rows.join("\n")
}

/// Characters of one row with their starting cell column and width.
fn row_cells(line: &DrawLine) -> Vec<(char, u16, u16)> {
    let mut cells = Vec::new();
    fill_row_cells(line, &mut cells);
    cells
}

fn fill_row_cells(line: &DrawLine, cells: &mut Vec<(char, u16, u16)>) {
    cells.clear();
    for span in &line.spans {
        let mut col = span.column;
        for ch in span.text.chars() {
            let width = ch.width().unwrap_or(0) as u16;
            if width == 0 {
                continue;
            }
            cells.push((ch, col, width));
            col = col.saturating_add(width);
        }
    }
}

/// Copy text for a cell selection. Rows are joined with `\n`; each line is
/// trimmed at its end (terminal copy semantics). Wide characters are included
/// when any of their cells is selected.
pub fn selected_text(frame: &Frame, selection: &Selection) -> String {
    let (start, end) = selection.normalized();
    let mut lines: Vec<String> = Vec::new();
    for line in &frame.lines {
        if line.row < start.row || line.row > end.row {
            continue;
        }
        let row_start = if line.row == start.row { start.col } else { 0 };
        let row_end = if line.row == end.row { end.col } else { u16::MAX };
        let mut text = String::new();
        for (ch, col, width) in row_cells(line) {
            let last = col.saturating_add(width.saturating_sub(1));
            let intersects = if row_start <= row_end {
                col <= row_end && last >= row_start
            } else {
                false
            };
            if intersects {
                text.push(ch);
            }
        }
        let trimmed = text.trim_end().to_string();
        lines.push(trimmed);
    }
    lines.join("\n")
}

/// Find all occurrences of `query` on the visible frame (case-insensitive by
/// default). Zero-length queries return no matches.
pub fn search_frame(frame: &Frame, query: &str, case_sensitive: bool) -> Vec<SearchMatch> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = if case_sensitive {
        query.chars().collect()
    } else {
        query.chars().flat_map(char::to_lowercase).collect()
    };
    if needle.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    // Reuse per-row scratch buffers across all rows instead of allocating three
    // fresh Vecs per row; slice equality on `[char]` replaces the per-position
    // iterator chain for each candidate start.
    let mut cells: Vec<(char, u16, u16)> = Vec::new();
    let mut haystack: Vec<char> = Vec::new();
    let mut cell_of: Vec<usize> = Vec::new();
    for line in &frame.lines {
        fill_row_cells(line, &mut cells);
        // Lowercase expansion per character can yield multiple chars; flatten
        // with the source cell index so matches map back to columns.
        haystack.clear();
        cell_of.clear();
        for (idx, (ch, _, _)) in cells.iter().enumerate() {
            if case_sensitive {
                haystack.push(*ch);
                cell_of.push(idx);
            } else {
                for lower in ch.to_lowercase() {
                    haystack.push(lower);
                    cell_of.push(idx);
                }
            }
        }
        if haystack.len() < needle.len() {
            continue;
        }
        let mut start = 0usize;
        while start + needle.len() <= haystack.len() {
            if haystack[start..start + needle.len()] == needle[..] {
                let first_cell = cell_of[start];
                let last_cell = cell_of[start + needle.len() - 1];
                let start_col = cells[first_cell].1;
                let (_, last_col, last_width) = cells[last_cell];
                matches.push(SearchMatch {
                    row: line.row,
                    start_col,
                    end_col: last_col.saturating_add(last_width.max(1)),
                });
                start += needle.len();
            } else {
                start += 1;
            }
        }
    }
    matches
}

/// Cell-range highlight rectangle on one visible row (`end_col` exclusive),
/// shared by selection and search highlight painting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighlightSpan {
    pub row: u16,
    pub start_col: u16,
    pub end_col: u16,
}

/// Visible width of a draw line in cells (0 for blank lines).
pub fn line_width(line: &DrawLine) -> u16 {
    line.spans
        .iter()
        .map(|span| span.column.saturating_add(span.width()))
        .max()
        .unwrap_or(0)
}

/// Compute selection highlight spans for the visible frame. Rows outside the
/// selection are omitted; a selected blank row yields no span.
pub fn selection_highlights(frame: &Frame, selection: &Selection) -> Vec<HighlightSpan> {
    let (start, end) = selection.normalized();
    let mut out = Vec::new();
    for line in &frame.lines {
        let row = line.row;
        if row < start.row || row > end.row {
            continue;
        }
        let width = line_width(line);
        if width == 0 {
            continue;
        }
        let from = if row == start.row { start.col } else { 0 };
        let to_exclusive = if row == end.row {
            end.col.saturating_add(1)
        } else {
            width
        };
        let from = from.min(width);
        let to = to_exclusive.min(width);
        if from < to {
            out.push(HighlightSpan { row, start_col: from, end_col: to });
        }
    }
    out
}

/// Split search highlights into (normal hits, current hit).
pub fn search_highlights(
    frame: &Frame,
    matches: &[SearchMatch],
    current: Option<SearchMatch>,
) -> (Vec<HighlightSpan>, Vec<HighlightSpan>) {
    // Build a visible-row set once (O(rows)) instead of scanning all rows for
    // every match (O(matches * rows)).
    let visible: std::collections::HashSet<u16> = frame.lines.iter().map(|line| line.row).collect();
    let mut normal = Vec::new();
    let mut current_hits = Vec::new();
    for m in matches {
        if !visible.contains(&m.row) {
            continue;
        }
        let span = HighlightSpan {
            row: m.row,
            start_col: m.start_col,
            end_col: m.end_col.max(m.start_col.saturating_add(1)),
        };
        if current == Some(*m) {
            current_hits.push(span);
        } else {
            normal.push(span);
        }
    }
    (normal, current_hits)
}

/// Search session state: query, result list and the active match index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchState {
    pub open: bool,
    pub query: String,
    pub matches: Vec<SearchMatch>,
    pub current: Option<usize>,
}

impl SearchState {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.matches.clear();
        self.current = None;
    }

    /// Update query and recompute matches; selects the first hit if any.
    pub fn set_query(&mut self, frame: &Frame, query: impl Into<String>) {
        self.query = query.into();
        self.matches = search_frame(frame, &self.query, false);
        self.current = if self.matches.is_empty() { None } else { Some(0) };
    }

    /// Re-run the active query against a new frame, keeping the current hit's
    /// positional index when possible.
    pub fn refresh(&mut self, frame: &Frame) {
        if self.query.is_empty() {
            self.matches.clear();
            self.current = None;
            return;
        }
        let previous = self.current;
        self.matches = search_frame(frame, &self.query, false);
        self.current = if self.matches.is_empty() {
            None
        } else {
            Some(previous.unwrap_or(0).min(self.matches.len() - 1))
        };
    }

    pub fn next(&mut self) -> Option<SearchMatch> {
        if self.matches.is_empty() {
            self.current = None;
            return None;
        }
        let next = match self.current {
            Some(index) => (index + 1) % self.matches.len(),
            None => 0,
        };
        self.current = Some(next);
        self.matches.get(next).copied()
    }

    pub fn previous(&mut self) -> Option<SearchMatch> {
        if self.matches.is_empty() {
            self.current = None;
            return None;
        }
        let prev = match self.current {
            Some(index) => (index + self.matches.len() - 1) % self.matches.len(),
            None => self.matches.len() - 1,
        };
        self.current = Some(prev);
        self.matches.get(prev).copied()
    }

    pub fn current_match(&self) -> Option<SearchMatch> {
        self.current.and_then(|index| self.matches.get(index).copied())
    }

    pub fn label(&self) -> String {
        match (self.current, self.matches.len()) {
            (Some(index), total) if total > 0 => format!("{}/{}", index + 1, total),
            (_, 0) if !self.query.is_empty() => "0/0".into(),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DrawLine, DrawSpan, ResolvedStyle};

    fn span(column: u16, text: &str) -> DrawSpan {
        DrawSpan {
            column,
            text: text.into(),
            style: 0,
            resolved: ResolvedStyle::default(),
            glyph_keys: Vec::new(),
        }
    }

    fn frame(rows: &[(u16, Vec<DrawSpan>)]) -> Frame {
        Frame {
            seq: 1,
            revision: 1,
            cursor_row: 0,
            cursor_column: 0,
            lines: rows
                .iter()
                .map(|(row, spans)| DrawLine { row: *row, spans: spans.clone() })
                .collect(),
        }
    }

    #[test]
    fn line_and_frame_text_trim_trailing_spaces() {
        let f = frame(&[
            (0, vec![span(0, "hello   ")]),
            (1, vec![span(0, "world")]),
        ]);
        assert_eq!(line_text(&f.lines[0]), "hello");
        assert_eq!(frame_text(&f), "hello\nworld");
    }

    #[test]
    fn selection_extracts_partial_and_multirow_text() {
        let f = frame(&[
            (0, vec![span(0, "abcdef")]),
            (1, vec![span(0, "123456")]),
            (2, vec![span(0, "xyz")]),
        ]);
        let sel = Selection::new(CellPos::new(0, 2), CellPos::new(1, 3));
        assert_eq!(selected_text(&f, &sel), "cdef\n1234");
        assert!(sel.contains(0, 2));
        assert!(sel.contains(1, 3));
        assert!(!sel.contains(2, 0));

        // Reversed anchor/head normalizes to the same text.
        let reversed = Selection::new(CellPos::new(1, 3), CellPos::new(0, 2));
        assert_eq!(selected_text(&f, &reversed), "cdef\n1234");
        assert!(Selection::new(CellPos::new(0, 0), CellPos::new(0, 0)).is_empty());
    }

    #[test]
    fn selection_handles_wide_characters() {
        // "中" occupies columns 0..2, "a" column 2, "文" columns 3..5.
        let f = frame(&[(0, vec![span(0, "中a文")])]);
        // Starting mid-wide-char includes the whole character.
        let sel = Selection::new(CellPos::new(0, 1), CellPos::new(0, 3));
        assert_eq!(selected_text(&f, &sel), "中a文");
        let sel = Selection::new(CellPos::new(0, 2), CellPos::new(0, 3));
        assert_eq!(selected_text(&f, &sel), "a文");
        let single = Selection::new(CellPos::new(0, 0), CellPos::new(0, 0));
        assert_eq!(selected_text(&f, &single), "中");
    }

    #[test]
    fn search_is_case_insensitive_and_navigates_cyclically() {
        let f = frame(&[
            (0, vec![span(0, "Error: error and ERROR")]),
            (1, vec![span(0, "no match here")]),
            (2, vec![span(0, "one error")]),
        ]);
        let hits = search_frame(&f, "error", false);
        assert_eq!(hits.len(), 4);
        assert_eq!(hits[0], SearchMatch { row: 0, start_col: 0, end_col: 5 });
        assert_eq!(hits[1].start_col, 7);
        assert_eq!(hits[2].start_col, 17);
        assert_eq!(hits[3].row, 2);
        assert!(hits[0].contains(0, 4));
        assert!(!hits[0].contains(0, 5));

        let mut state = SearchState::default();
        state.open();
        state.set_query(&f, "error");
        assert_eq!(state.label(), "1/4");
        assert_eq!(state.next().unwrap().start_col, 7);
        assert_eq!(state.previous().unwrap().start_col, 0);
        assert_eq!(state.previous().unwrap().row, 2);
        state.set_query(&f, "missing");
        assert!(state.matches.is_empty());
        assert_eq!(state.next(), None);
        state.close();
        assert!(!state.open);
        assert!(state.matches.is_empty());
    }

    #[test]
    fn search_handles_wide_chars_and_empty_query() {
        let f = frame(&[(0, vec![span(0, "中文字中文")])]);
        // 中(0) 文(2) 字(4) 中(6) 文(8)
        let hits = search_frame(&f, "中文", false);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0], SearchMatch { row: 0, start_col: 0, end_col: 4 });
        assert_eq!(hits[1], SearchMatch { row: 0, start_col: 6, end_col: 10 });
        assert!(search_frame(&f, "", false).is_empty());
    }

    #[test]
    fn refresh_keeps_current_index_in_range() {
        let f = frame(&[(0, vec![span(0, "aa aa")])]);
        let mut state = SearchState { open: true, ..Default::default() };
        state.set_query(&f, "aa");
        state.next();
        assert_eq!(state.current, Some(1));
        let f2 = frame(&[(0, vec![span(0, "aa")])]);
        state.refresh(&f2);
        assert_eq!(state.current, Some(0));
        assert_eq!(state.matches.len(), 1);
    }

    #[test]
    fn selection_highlights_cover_rows_partial_and_wide_cells() {
        let f = frame(&[
            (0, vec![span(0, "abcdef")]),
            (1, vec![span(0, "中文ab")]), // 中(0..2) 文(2..4) a(4) b(5)
            (2, vec![]),                  // blank row
            (3, vec![span(0, "tail")]),
        ]);
        assert_eq!(line_width(&f.lines[0]), 6);
        assert_eq!(line_width(&f.lines[1]), 6);
        assert_eq!(line_width(&f.lines[2]), 0);

        let sel = Selection::new(CellPos::new(0, 2), CellPos::new(3, 1));
        let spans = selection_highlights(&f, &sel);
        assert_eq!(
            spans,
            vec![
                HighlightSpan { row: 0, start_col: 2, end_col: 6 },
                HighlightSpan { row: 1, start_col: 0, end_col: 6 },
                // row 2 is blank -> no span
                HighlightSpan { row: 3, start_col: 0, end_col: 2 },
            ]
        );

        // Reversed anchor/head normalizes identically.
        let reversed = Selection::new(CellPos::new(3, 1), CellPos::new(0, 2));
        assert_eq!(selection_highlights(&f, &reversed), spans);

        // Selection on a mid-row segment clips to the text width.
        let mid = Selection::new(CellPos::new(0, 4), CellPos::new(0, 99));
        assert_eq!(
            selection_highlights(&f, &mid),
            vec![HighlightSpan { row: 0, start_col: 4, end_col: 6 }]
        );
        // Empty selection at col 0 still covers one cell? `Selection::is_empty`
        // is filtered by callers; the pure helper computes the inclusive range.
        let empty = Selection::new(CellPos::new(0, 0), CellPos::new(0, 0));
        assert_eq!(
            selection_highlights(&f, &empty),
            vec![HighlightSpan { row: 0, start_col: 0, end_col: 1 }]
        );
    }

    #[test]
    fn search_highlights_split_current_and_skip_missing_rows() {
        let f = frame(&[
            (0, vec![span(0, "error error")]),
            (2, vec![span(0, "error")]),
        ]);
        let hits = search_frame(&f, "error", false);
        assert_eq!(hits.len(), 3);
        let current = hits[0];
        let (normal, active) = search_highlights(&f, &hits, Some(current));
        assert_eq!(active, vec![HighlightSpan { row: 0, start_col: 0, end_col: 5 }]);
        assert_eq!(
            normal,
            vec![
                HighlightSpan { row: 0, start_col: 6, end_col: 11 },
                HighlightSpan { row: 2, start_col: 0, end_col: 5 },
            ]
        );
        // Matches on rows not present in the frame are ignored.
        let ghost = SearchMatch { row: 9, start_col: 0, end_col: 3 };
        let (normal, active) = search_highlights(&f, &[ghost], Some(ghost));
        assert!(normal.is_empty() && active.is_empty());
        // Width-2 CJK hit maps to its full cell range.
        let cjk = frame(&[(0, vec![span(0, "中文")])]);
        let hits = search_frame(&cjk, "中文", false);
        let (normal, active) = search_highlights(&cjk, &hits, Some(hits[0]));
        assert!(normal.is_empty());
        assert_eq!(active, vec![HighlightSpan { row: 0, start_col: 0, end_col: 4 }]);
    }
}
