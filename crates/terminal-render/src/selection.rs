//! Pure text extraction, selection and full-buffer search over terminal draw
//! lines.
//!
//! Selection and copy operate on the visible [`Frame`]; search runs over the
//! complete retained buffer of a [`TerminalGrid`] (scrollback history oldest
//! first followed by the live visible rows). Everything here is GPU-independent
//! and unit-tested.

use regex::Regex;
use unicode_width::UnicodeWidthChar;

use crate::{DrawLine, Frame, TerminalGrid};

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

/// A single search hit on one terminal row (columns are cell coordinates).
///
/// `line` is an absolute buffer line index: scrollback history lines occupy
/// `0..history_len` (oldest first) and the live visible rows follow at
/// `history_len..history_len + rows`. Matches are ordered by `(line,
/// start_col)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SearchMatch {
    pub line: u32,
    pub start_col: u16,
    /// Exclusive end column.
    pub end_col: u16,
}

impl SearchMatch {
    pub fn contains(&self, line: u32, col: u16) -> bool {
        self.line == line && col >= self.start_col && col < self.end_col
    }

    pub fn label(&self) -> String {
        format!("L{}:{}", self.line + 1, self.start_col + 1)
    }
}

/// VS Code-style find options: case sensitivity, whole-word matching and
/// regular-expression mode. Case-insensitive is the default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

/// Search failure (invalid user-supplied regular expression). Never panics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchError {
    InvalidRegex(String),
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidRegex(message) => write!(f, "invalid regular expression: {message}"),
        }
    }
}

impl std::error::Error for SearchError {}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// One display-cell cluster (base character plus trailing zero-width marks)
/// with its byte range in the flattened search text and cell columns.
struct LineUnit {
    byte_start: usize,
    byte_end: usize,
    start_col: u16,
    end_col: u16,
    ch: char,
}

/// Reusable scratch buffers for searching one line at a time.
#[derive(Default)]
struct LineScratch {
    text: String,
    units: Vec<LineUnit>,
}

impl LineScratch {
    fn build(&mut self, line: &DrawLine) {
        self.text.clear();
        self.units.clear();
        for span in line.spans.iter() {
            let mut col = span.column;
            for ch in span.text.chars() {
                let width = ch.width().unwrap_or(0) as u16;
                if width == 0 {
                    if let Some(last) = self.units.last_mut() {
                        self.text.push(ch);
                        last.byte_end = self.text.len();
                    }
                    continue;
                }
                let byte_start = self.text.len();
                self.text.push(ch);
                let byte_end = self.text.len();
                self.units.push(LineUnit {
                    byte_start,
                    byte_end,
                    start_col: col,
                    end_col: col.saturating_add(width),
                    ch,
                });
                col = col.saturating_add(width);
            }
        }
    }
}

/// Compiled matcher shared across every line of one buffer search. Literal
/// queries are escaped and run through the same linear-time regex engine so
/// Unicode case folding and regex mode behave consistently.
struct CompiledSearch {
    regex: Regex,
}

impl CompiledSearch {
    fn compile(query: &str, options: SearchOptions) -> Result<Self, SearchError> {
        let pattern = if options.regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        let regex = regex::RegexBuilder::new(&pattern)
            .case_insensitive(!options.case_sensitive)
            .build()
            .map_err(|err| SearchError::InvalidRegex(err.to_string()))?;
        Ok(Self { regex })
    }

    fn search_line(
        &self,
        line_index: u32,
        line: &DrawLine,
        options: SearchOptions,
        scratch: &mut LineScratch,
        out: &mut Vec<SearchMatch>,
    ) {
        scratch.build(line);
        if scratch.text.is_empty() || scratch.units.is_empty() {
            return;
        }
        for found in self.regex.find_iter(&scratch.text) {
            if found.start() >= found.end() {
                // Zero-length matches (e.g. `^`, `a*`) are skipped.
                continue;
            }
            let first = scratch
                .units
                .partition_point(|unit| unit.byte_end <= found.start());
            if first >= scratch.units.len() {
                continue;
            }
            let last_exclusive = scratch
                .units
                .partition_point(|unit| unit.byte_start < found.end());
            if last_exclusive == 0 {
                continue;
            }
            let last = last_exclusive - 1;
            if last < first {
                continue;
            }
            if options.whole_word {
                let before_is_word = first > 0 && is_word_char(scratch.units[first - 1].ch);
                let after_is_word =
                    last + 1 < scratch.units.len() && is_word_char(scratch.units[last + 1].ch);
                if before_is_word || after_is_word {
                    continue;
                }
            }
            let start_col = scratch.units[first].start_col;
            let end_col = scratch.units[last].end_col;
            if end_col <= start_col {
                continue;
            }
            out.push(SearchMatch {
                line: line_index,
                start_col,
                end_col,
            });
        }
    }
}

/// Search explicit history and live rows. History lines must be oldest-first;
/// live rows are numbered starting at `history_len`. Returns matches ordered
/// by buffer line and column.
pub fn search_history_and_live<'a, H, L>(
    history: H,
    live: L,
    query: &str,
    options: SearchOptions,
) -> Result<Vec<SearchMatch>, SearchError>
where
    H: Iterator<Item = &'a DrawLine>,
    L: Iterator<Item = &'a DrawLine>,
{
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let compiled = CompiledSearch::compile(query, options)?;
    let mut matches = Vec::new();
    let mut scratch = LineScratch::default();
    let mut history_len: u32 = 0;
    for line in history {
        compiled.search_line(history_len, line, options, &mut scratch, &mut matches);
        history_len = history_len.saturating_add(1);
    }
    for (row, line) in live.enumerate() {
        let line_index = history_len.saturating_add(row as u32);
        compiled.search_line(line_index, line, options, &mut scratch, &mut matches);
    }
    Ok(matches)
}

impl TerminalGrid {
    /// Search the complete retained buffer: scrollback history (oldest first)
    /// followed by the live visible rows, independent of the current scroll
    /// offset. Results use absolute buffer line indices.
    pub fn search_buffer(
        &self,
        query: &str,
        options: SearchOptions,
    ) -> Result<Vec<SearchMatch>, SearchError> {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let live: Vec<DrawLine> = (0..self.rows()).map(|row| self.live_row_line(row)).collect();
        search_history_and_live(self.history_iter(), live.iter(), query, options)
    }

    /// Map an absolute buffer line to a visible frame row at the current
    /// scroll offset (`None` when the line is outside the viewport).
    pub fn visible_row_for_line(&self, line: u32) -> Option<u16> {
        let history_len = self.history_len();
        let offset = self.scroll_offset().min(history_len);
        let visible_start = history_len - offset;
        let rows = self.rows() as usize;
        let line = line as usize;
        if line >= visible_start && line < visible_start.saturating_add(rows) {
            Some((line - visible_start) as u16)
        } else {
            None
        }
    }

    /// Scroll offset (`0` = live bottom) that brings `line` into the viewport,
    /// centered where possible. Used by search navigation to reveal matches in
    /// scrollback history or on the live screen.
    pub fn scroll_offset_for_line(&self, line: u32) -> usize {
        let rows = self.rows() as usize;
        if rows == 0 {
            return 0;
        }
        let history_len = self.history_len();
        let prefer_row = rows / 2;
        let visible_start = (line as usize).saturating_sub(prefer_row).min(history_len);
        history_len.saturating_sub(visible_start)
    }

    /// Visible-row highlight spans for all matches and the current match,
    /// mapped through the current scroll offset.
    pub fn visible_search_highlights(
        &self,
        matches: &[SearchMatch],
        current: Option<SearchMatch>,
    ) -> (Vec<HighlightSpan>, Vec<HighlightSpan>) {
        let rows = self.rows() as usize;
        if rows == 0 || matches.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let history_len = self.history_len();
        let offset = self.scroll_offset().min(history_len);
        let visible_start = history_len - offset;
        let visible_end = visible_start.saturating_add(rows);
        let start = matches.partition_point(|m| (m.line as usize) < visible_start);
        let mut normal = Vec::new();
        let mut current_hits = Vec::new();
        for m in &matches[start..] {
            let line = m.line as usize;
            if line >= visible_end {
                break;
            }
            let span = HighlightSpan {
                row: (line - visible_start) as u16,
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
}

/// Extract one visible row as text with trailing spaces trimmed.
pub fn line_text(line: &DrawLine) -> String {
    let mut out = String::new();
    for span in line.spans.iter() {
        out.push_str(&span.text);
    }
    out.trim_end().to_string()
}

/// Extract the full visible frame as plain text (rows joined by `\n`).
pub fn frame_text(frame: &Frame) -> String {
    let mut rows: Vec<String> = vec![String::new(); frame.lines.len()];
    for line in frame.lines.iter() {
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
    for span in line.spans.iter() {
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
    for line in frame.lines.iter() {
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
/// default). Matches use the frame row as `SearchMatch::line`; zero-length
/// queries return no matches.
pub fn search_frame(frame: &Frame, query: &str, case_sensitive: bool) -> Vec<SearchMatch> {
    if query.is_empty() {
        return Vec::new();
    }
    let options = SearchOptions {
        case_sensitive,
        ..Default::default()
    };
    let Ok(compiled) = CompiledSearch::compile(query, options) else {
        return Vec::new();
    };
    let mut matches = Vec::new();
    let mut scratch = LineScratch::default();
    for line in frame.lines.iter() {
        compiled.search_line(line.row as u32, line, options, &mut scratch, &mut matches);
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
    for line in frame.lines.iter() {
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

/// Split frame-relative search highlights into (normal hits, current hit).
/// `matches` use the frame row as [`SearchMatch::line`] (see [`search_frame`]).
pub fn search_highlights(
    frame: &Frame,
    matches: &[SearchMatch],
    current: Option<SearchMatch>,
) -> (Vec<HighlightSpan>, Vec<HighlightSpan>) {
    // Build a visible-row set once (O(rows)) instead of scanning all rows for
    // every match (O(matches * rows)).
    let visible: std::collections::HashSet<u32> =
        frame.lines.iter().map(|line| line.row as u32).collect();
    let mut normal = Vec::new();
    let mut current_hits = Vec::new();
    for m in matches {
        if !visible.contains(&m.line) || m.line > u32::from(u16::MAX) {
            continue;
        }
        let span = HighlightSpan {
            row: m.line as u16,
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

/// Search session state: query, options, result list, active match index and
/// status flags (invalid regex / complete-history loading).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchState {
    pub open: bool,
    pub query: String,
    pub options: SearchOptions,
    pub matches: Vec<SearchMatch>,
    pub current: Option<usize>,
    /// The active query is not a valid regular expression.
    pub invalid_regex: bool,
    /// Complete Core scrollback for the active query is still loading.
    pub loading: bool,
    /// A delayed full-history retry is already scheduled.
    pub history_retry_armed: bool,
    /// Reveal/re-select near the viewport once the initial history load ends.
    pub reveal_on_load: bool,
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
        self.invalid_regex = false;
        self.loading = false;
        self.history_retry_armed = false;
        self.reveal_on_load = false;
    }

    /// Replace results after a successful search. With `pick_near_viewport`
    /// selects the first match at/after `top_visible` (or the newest match when
    /// all hits are older); otherwise keeps the previous current hit while it
    /// still exists.
    pub fn apply_matches(
        &mut self,
        matches: Vec<SearchMatch>,
        pick_near_viewport: bool,
        top_visible: usize,
    ) {
        let previous = self.current_match();
        let previous_index = self.current;
        self.invalid_regex = false;
        self.matches = matches;
        if self.query.is_empty() || self.matches.is_empty() {
            self.current = None;
            return;
        }
        self.current = if pick_near_viewport {
            let idx = self
                .matches
                .partition_point(|m| (m.line as usize) < top_visible);
            Some(if idx >= self.matches.len() {
                self.matches.len() - 1
            } else {
                idx
            })
        } else if let Some(prev) = previous {
            Some(match self.matches.binary_search(&prev) {
                Ok(idx) => idx,
                Err(_) => previous_index.unwrap_or(0).min(self.matches.len() - 1),
            })
        } else {
            Some(previous_index.unwrap_or(0).min(self.matches.len() - 1))
        };
    }

    /// Mark the query as an invalid regular expression and clear results.
    pub fn mark_invalid_regex(&mut self) {
        self.matches.clear();
        self.current = None;
        self.invalid_regex = true;
        self.loading = false;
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
    use rabby_protocol::{GlyphRun, LineDelta, TerminalSnapshot};

    fn span(column: u16, text: &str) -> DrawSpan {
        DrawSpan { column, text: text.into(), style: 0, resolved: ResolvedStyle::default() }
    }

    fn frame(rows: &[(u16, Vec<DrawSpan>)]) -> Frame {
        Frame {
            seq: 1,
            revision: 1,
            cursor_row: 0,
            cursor_column: 0,
            lines: rows
                .iter()
                .map(|(row, spans)| DrawLine { row: *row, spans: spans.clone().into() })
                .collect::<Vec<_>>()
                .into(),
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
        assert_eq!(hits[0], SearchMatch { line: 0, start_col: 0, end_col: 5 });
        assert_eq!(hits[1].start_col, 7);
        assert_eq!(hits[2].start_col, 17);
        assert_eq!(hits[3].line, 2);
        assert!(hits[0].contains(0, 4));
        assert!(!hits[0].contains(0, 5));

        let mut state = SearchState::default();
        state.open();
        state.query = "error".into();
        state.apply_matches(search_frame(&f, "error", false), true, 0);
        assert_eq!(state.label(), "1/4");
        assert_eq!(state.next().unwrap().start_col, 7);
        assert_eq!(state.previous().unwrap().start_col, 0);
        assert_eq!(state.previous().unwrap().line, 2);
        state.query = "missing".into();
        state.apply_matches(search_frame(&f, "missing", false), true, 0);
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
        assert_eq!(hits[0], SearchMatch { line: 0, start_col: 0, end_col: 4 });
        assert_eq!(hits[1], SearchMatch { line: 0, start_col: 6, end_col: 10 });
        assert!(search_frame(&f, "", false).is_empty());
    }

    #[test]
    fn refresh_keeps_current_index_in_range() {
        let f = frame(&[(0, vec![span(0, "aa aa")])]);
        let mut state = SearchState { open: true, ..Default::default() };
        state.query = "aa".into();
        state.apply_matches(search_frame(&f, "aa", false), true, 0);
        state.next();
        assert_eq!(state.current, Some(1));
        let f2 = frame(&[(0, vec![span(0, "aa")])]);
        state.apply_matches(search_frame(&f2, "aa", false), false, 0);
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
        let ghost = SearchMatch { line: 9, start_col: 0, end_col: 3 };
        let (normal, active) = search_highlights(&f, &[ghost], Some(ghost));
        assert!(normal.is_empty() && active.is_empty());
        // Width-2 CJK hit maps to its full cell range.
        let cjk = frame(&[(0, vec![span(0, "中文")])]);
        let hits = search_frame(&cjk, "中文", false);
        let (normal, active) = search_highlights(&cjk, &hits, Some(hits[0]));
        assert!(normal.is_empty());
        assert_eq!(active, vec![HighlightSpan { row: 0, start_col: 0, end_col: 4 }]);
    }

    fn search_all_lines(
        f: &Frame,
        query: &str,
        options: SearchOptions,
    ) -> Vec<SearchMatch> {
        search_history_and_live(
            std::iter::empty::<&DrawLine>(),
            f.lines.iter(),
            query,
            options,
        )
        .expect("valid query")
    }

    #[test]
    fn search_options_cover_case_whole_word_and_regex() {
        let f = frame(&[(0, vec![span(0, "foo Foo foobar barfoo foo_bar")])]);
        let insensitive = search_all_lines(&f, "foo", SearchOptions::default());
        assert_eq!(insensitive.len(), 5);
        let sensitive = search_all_lines(
            &f,
            "foo",
            SearchOptions { case_sensitive: true, ..Default::default() },
        );
        assert_eq!(sensitive.len(), 4);
        let whole = search_all_lines(
            &f,
            "foo",
            SearchOptions { whole_word: true, ..Default::default() },
        );
        assert_eq!(whole.len(), 2);
        assert_eq!(whole[0].start_col, 0);
        assert_eq!(whole[1].start_col, 4);
        let regex = search_all_lines(
            &f,
            r"f.o\b",
            SearchOptions { regex: true, ..Default::default() },
        );
        assert_eq!(regex.len(), 3);

        let err = search_history_and_live(
            std::iter::empty::<&DrawLine>(),
            f.lines.iter(),
            "[",
            SearchOptions { regex: true, ..Default::default() },
        )
        .unwrap_err();
        assert!(matches!(err, SearchError::InvalidRegex(_)));

        let mut state = SearchState { open: true, ..Default::default() };
        state.query = "[".into();
        state.mark_invalid_regex();
        assert!(state.invalid_regex);
        assert!(state.matches.is_empty());
    }

    #[test]
    fn buffer_search_covers_history_and_live_rows_with_highlight_mapping() {
        let mut grid = TerminalGrid::new(20, 2);
        let snapshot = TerminalSnapshot {
            session_id: "s1".into(),
            seq: 1,
            revision: 1,
            cols: 20,
            rows: 2,
            lines: vec![
                LineDelta {
                    row: 0,
                    runs: vec![GlyphRun { column: 0, text: "live error".into(), style: 0 }],
                },
                LineDelta {
                    row: 1,
                    runs: vec![GlyphRun { column: 0, text: "plain".into(), style: 0 }],
                },
            ],
            cursor_row: 0,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        };
        grid.apply_snapshot(&snapshot).unwrap();
        grid.set_history(vec![
            DrawLine { row: 0, spans: vec![span(0, "older")].into() },
            DrawLine { row: 1, spans: vec![span(0, "old error")].into() },
        ]);

        let hits = grid.search_buffer("error", SearchOptions::default()).unwrap();
        assert_eq!(
            hits,
            vec![
                SearchMatch { line: 1, start_col: 4, end_col: 9 },
                SearchMatch { line: 2, start_col: 5, end_col: 10 },
            ]
        );

        // At the live bottom only the live match is visible (frame row 0).
        let (normal, active) = grid.visible_search_highlights(&hits, Some(hits[1]));
        assert!(normal.is_empty());
        assert_eq!(active, vec![HighlightSpan { row: 0, start_col: 5, end_col: 10 }]);
        assert_eq!(grid.visible_row_for_line(1), None);
        assert_eq!(grid.visible_row_for_line(2), Some(0));

        // Scrolled into history the match maps to its history row.
        grid.set_scroll_offset(2);
        let (normal, active) = grid.visible_search_highlights(&hits, Some(hits[1]));
        assert_eq!(normal, vec![HighlightSpan { row: 1, start_col: 4, end_col: 9 }]);
        assert!(active.is_empty());
        assert_eq!(grid.visible_row_for_line(1), Some(1));
        assert_eq!(grid.visible_row_for_line(2), None);
        // Jumping to a match scrolls it into view at the current rows.
        let offset = grid.scroll_offset_for_line(1);
        grid.set_scroll_offset(offset);
        assert!(grid.visible_row_for_line(1).is_some());
        grid.set_scroll_offset(0);
        let offset = grid.scroll_offset_for_line(2);
        grid.set_scroll_offset(offset);
        assert!(grid.visible_row_for_line(2).is_some());
    }
}
