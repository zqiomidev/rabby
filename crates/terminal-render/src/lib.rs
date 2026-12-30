//! Pure data pipeline turning `rabby_protocol::TerminalDelta` / `TerminalSnapshot` into
//! visible-row draw spans and glyph cache keys. No GPU, font or GUI types.
//!
//! The pipeline also mirrors the per-session extended style table
//! (`rabby_protocol::StyleTableUpdate`) so each `DrawSpan` carries a decoded
//! [`ResolvedStyle`] (foreground/background colors and attribute flags).

use rabby_protocol::{
    GlyphRun, LineDelta, StyleTableUpdate, TerminalDelta, TerminalHistory, TerminalModes,
    TerminalSnapshot, TerminalSnapshotSlice,
};
use std::cell::RefCell;
pub use rabby_protocol::{CellStyle, StyleColor};
use thiserror::Error;
use unicode_width::UnicodeWidthChar;

pub mod highlights;
pub mod selection;
pub use highlights::{
    apply_column_highlights, highlight_line_columns, highlighted_frame, highlighted_line,
    resolve_highlight_color, rule_overlays, ColumnHighlightSpan, HighlightOverlay,
};
pub use selection::{
    frame_text, line_text, line_width, search_frame, search_highlights, selected_text,
    selection_highlights, CellPos, HighlightSpan, SearchMatch, SearchState, Selection,
};

/// Bit 31 marks an extended style whose low 31 bits are a 1-based id into the
/// session style table (mirrors `terminal-model` style packing).
pub const EXTENDED_STYLE_FLAG: u32 = 1 << 31;

/// Returns true when `style` references the extended style table.
pub const fn is_extended_style(style: u32) -> bool {
    style & EXTENDED_STYLE_FLAG != 0
}

/// Extract the 1-based extended style id from a packed style, if any.
pub const fn extended_style_id(style: u32) -> Option<u32> {
    if is_extended_style(style) {
        Some(style & !EXTENDED_STYLE_FLAG)
    } else {
        None
    }
}

/// Cell display attribute bits, matching `rabby_protocol::CellStyle::flags` and the
/// terminal-model style flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StyleFlags(u8);

impl StyleFlags {
    pub const NONE: Self = Self(0);
    pub const INVERSE: Self = Self(1 << 0);
    pub const BOLD: Self = Self(1 << 1);
    pub const ITALIC: Self = Self(1 << 2);
    pub const UNDERLINE: Self = Self(1 << 3);
    pub const DIM: Self = Self(1 << 4);
    pub const HIDDEN: Self = Self(1 << 5);
    pub const STRIKEOUT: Self = Self(1 << 6);
    /// Underline variant bits: `UNDERLINE` alone = single, `ALL_UNDERLINES`
    /// alone = double, both = wavy/curly (dotted/dashed map to wavy).
    pub const ALL_UNDERLINES: Self = Self(1 << 7);

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// True when any underline variant is active.
    pub const fn has_underline(self) -> bool {
        self.contains(Self::UNDERLINE) || self.contains(Self::ALL_UNDERLINES)
    }
}

impl std::ops::BitOr for StyleFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

/// A packed `GlyphRun::style` fully decoded into colors and attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResolvedStyle {
    pub fg: StyleColor,
    pub bg: StyleColor,
    pub flags: StyleFlags,
}

impl Default for ResolvedStyle {
    fn default() -> Self {
        Self { fg: StyleColor::Default, bg: StyleColor::Default, flags: StyleFlags::NONE }
    }
}

impl ResolvedStyle {
    pub const fn new(fg: StyleColor, bg: StyleColor, flags: StyleFlags) -> Self {
        Self { fg, bg, flags }
    }
}

/// Client-side mirror of the per-session extended style table.
///
/// Ids are 1-based: `entries[i]` in a [`StyleTableUpdate`] has id
/// `start_id + i`, stored at slot `id - 1`. Gaps (ids never delivered) and
/// unknown ids resolve to [`ResolvedStyle::default`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleTable {
    entries: Vec<Option<CellStyle>>,
}

/// Upper bound on mirrored style ids; protects against malformed updates with
/// an absurd `start_id` triggering a huge allocation.
pub const MAX_STYLE_ID: u32 = 1 << 20;

impl StyleTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the table with a snapshot's table. Snapshots carry the full
    /// table with `start_id == 1`; an empty update resets the table.
    pub fn apply_snapshot(&mut self, update: &StyleTableUpdate) {
        self.entries.clear();
        self.write_entries(update);
    }

    /// Apply a delta's incremental table update. Empty `entries` means no
    /// change; overlapping ids are overwritten (idempotent) and older ids are
    /// kept so previously delivered runs stay resolvable.
    pub fn apply_delta(&mut self, update: &StyleTableUpdate) {
        if update.entries.is_empty() {
            return;
        }
        self.write_entries(update);
    }

    /// True when applying `update` would replace a different, already stored
    /// style entry (callers rebuilding cached draw lines must then re-resolve
    /// rows that referenced the old value).
    pub fn would_overwrite(&self, update: &StyleTableUpdate) -> bool {
        let start = update.start_id.max(1);
        for (i, style) in update.entries.iter().enumerate() {
            let Some(id) = start.checked_add(i as u32) else {
                break;
            };
            if id == 0 || id > MAX_STYLE_ID {
                break;
            }
            if let Some(existing) = self.get(id) {
                if existing != *style {
                    return true;
                }
            }
        }
        false
    }

    fn write_entries(&mut self, update: &StyleTableUpdate) {
        // `start_id == 0` is the serde default for a missing field; ids are
        // 1-based, so treat it as the first id rather than dropping the data.
        let start = update.start_id.max(1);
        for (i, style) in update.entries.iter().enumerate() {
            let Some(id) = start.checked_add(i as u32) else {
                break;
            };
            if id > MAX_STYLE_ID {
                break;
            }
            let index = (id - 1) as usize;
            if index >= self.entries.len() {
                self.entries.resize(index + 1, None);
            }
            self.entries[index] = Some(*style);
        }
    }

    /// Look up a 1-based style id.
    pub fn get(&self, id: u32) -> Option<CellStyle> {
        if id == 0 {
            return None;
        }
        self.entries.get((id - 1) as usize).copied().flatten()
    }

    /// Number of id slots ever assigned (highest id, gaps included).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no style has been stored.
    pub fn is_empty(&self) -> bool {
        self.entries.iter().all(Option::is_none)
    }

    /// Decode a packed style id: extended ids are looked up in the table,
    /// inline ids are decoded from their bit fields.
    pub fn resolve(&self, style: u32) -> ResolvedStyle {
        if let Some(id) = extended_style_id(style) {
            return match self.get(id) {
                Some(cell) => ResolvedStyle {
                    fg: cell.fg,
                    bg: cell.bg,
                    flags: StyleFlags::from_bits(cell.flags),
                },
                None => ResolvedStyle::default(),
            };
        }
        resolve_inline_style(style)
    }
}

/// Decode an inline packed style (bit 31 clear):
/// - bits 0..=4: foreground (`0` = default, `1..=16` = ANSI 0..15)
/// - bits 5..=9: background (`0` = default, `1..=16` = ANSI 0..15)
/// - bits 10..=17: attribute flags (see [`StyleFlags`])
pub fn resolve_inline_style(style: u32) -> ResolvedStyle {
    let fg_code = style & 0x1F;
    let bg_code = (style >> 5) & 0x1F;
    let flags = ((style >> 10) & 0xFF) as u8;
    ResolvedStyle {
        fg: inline_color(fg_code),
        bg: inline_color(bg_code),
        flags: StyleFlags::from_bits(flags),
    }
}

fn inline_color(code: u32) -> StyleColor {
    match code {
        0 => StyleColor::Default,
        1..=16 => StyleColor::Ansi((code - 1) as u8),
        _ => StyleColor::Default,
    }
}

/// Decode a packed style against an explicit style table.
pub fn resolve_style(style: u32, table: &StyleTable) -> ResolvedStyle {
    table.resolve(style)
}

/// sRGB triple (`0..=255`) produced by palette resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

const XTERM_ANSI_16: [Rgb8; 16] = [
    Rgb8 { r: 0x00, g: 0x00, b: 0x00 },
    Rgb8 { r: 0x80, g: 0x00, b: 0x00 },
    Rgb8 { r: 0x00, g: 0x80, b: 0x00 },
    Rgb8 { r: 0x80, g: 0x80, b: 0x00 },
    Rgb8 { r: 0x00, g: 0x00, b: 0x80 },
    Rgb8 { r: 0x80, g: 0x00, b: 0x80 },
    Rgb8 { r: 0x00, g: 0x80, b: 0x80 },
    Rgb8 { r: 0xc0, g: 0xc0, b: 0xc0 },
    Rgb8 { r: 0x80, g: 0x80, b: 0x80 },
    Rgb8 { r: 0xff, g: 0x00, b: 0x00 },
    Rgb8 { r: 0x00, g: 0xff, b: 0x00 },
    Rgb8 { r: 0xff, g: 0xff, b: 0x00 },
    Rgb8 { r: 0x00, g: 0x00, b: 0xff },
    Rgb8 { r: 0xff, g: 0x00, b: 0xff },
    Rgb8 { r: 0x00, g: 0xff, b: 0xff },
    Rgb8 { r: 0xff, g: 0xff, b: 0xff },
];

const XTERM_CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// Standard xterm 256-color palette entry: ANSI 0..=15, the 6x6x6 color cube
/// for 16..=231 and the 24-step grayscale ramp for 232..=255.
pub fn xterm_256_color(index: u8) -> Rgb8 {
    match index {
        0..=15 => XTERM_ANSI_16[index as usize],
        16..=231 => {
            let i = index - 16;
            Rgb8 {
                r: XTERM_CUBE_LEVELS[(i / 36) as usize],
                g: XTERM_CUBE_LEVELS[((i / 6) % 6) as usize],
                b: XTERM_CUBE_LEVELS[(i % 6) as usize],
            }
        }
        _ => {
            let level = 8 + (index - 232) * 10;
            Rgb8 { r: level, g: level, b: level }
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SnapshotAssemblyError {
    #[error("snapshot slice must start at row 0, got {0}")]
    MustStartAtZero(u16),
    #[error("snapshot slice seq changed from {expected} to {got}")]
    SeqChanged { expected: u64, got: u64 },
    #[error("snapshot slice dimensions changed from {expected:?} to {got:?}")]
    DimensionMismatch { expected: (u16, u16), got: (u16, u16) },
    #[error("snapshot slice row order is not contiguous: expected {expected}, got {got}")]
    RowOrder { expected: u16, got: u16 },
    #[error("snapshot slice arrived before a first slice")]
    MissingFirstSlice,
}

/// Reassembles paginated `session.snapshotSlice` responses into one
/// `TerminalSnapshot`. All slices must share `seq`/dimensions and arrive in
/// contiguous row order; any mismatch reports an error so the caller can
/// restart from row 0.
#[derive(Debug, Clone)]
pub struct SnapshotAssembler {
    session_id: String,
    seq: u64,
    revision: u64,
    cols: u16,
    rows: u16,
    total_rows: u16,
    lines: Vec<LineDelta>,
    cursor_row: u16,
    cursor_column: u16,
    modes: TerminalModes,
    styles: StyleTableUpdate,
    next_row: u16,
    done: bool,
}

impl SnapshotAssembler {
    pub fn new(first: &TerminalSnapshotSlice) -> Result<Self, SnapshotAssemblyError> {
        if first.start_row != 0 {
            return Err(SnapshotAssemblyError::MustStartAtZero(first.start_row));
        }
        let next_row = first
            .lines
            .iter()
            .map(|l| l.row.saturating_add(1))
            .max()
            .unwrap_or(first.start_row);
        Ok(Self {
            session_id: first.session_id.clone(),
            seq: first.seq,
            revision: first.revision,
            cols: first.cols,
            rows: first.rows,
            total_rows: first.total_rows,
            lines: first.lines.clone(),
            cursor_row: first.cursor_row,
            cursor_column: first.cursor_column,
            modes: first.modes,
            styles: first.styles.clone(),
            next_row,
            done: first.done,
        })
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    pub fn next_row(&self) -> u16 {
        self.next_row
    }

    /// Append another slice; returns `Ok` when consistent. Once `is_done()` is
    /// true, `finish` yields the stitched snapshot.
    pub fn push(&mut self, slice: &TerminalSnapshotSlice) -> Result<(), SnapshotAssemblyError> {
        if slice.seq != self.seq {
            return Err(SnapshotAssemblyError::SeqChanged { expected: self.seq, got: slice.seq });
        }
        if slice.cols != self.cols || slice.rows != self.rows || slice.total_rows != self.total_rows {
            return Err(SnapshotAssemblyError::DimensionMismatch {
                expected: (self.cols, self.rows),
                got: (slice.cols, slice.rows),
            });
        }
        if slice.start_row != self.next_row {
            return Err(SnapshotAssemblyError::RowOrder {
                expected: self.next_row,
                got: slice.start_row,
            });
        }
        self.lines.extend(slice.lines.iter().cloned());
        self.cursor_row = slice.cursor_row;
        self.cursor_column = slice.cursor_column;
        self.next_row = slice
            .lines
            .iter()
            .map(|l| l.row.saturating_add(1))
            .max()
            .unwrap_or(slice.start_row);
        self.done = slice.done;
        Ok(())
    }

    pub fn finish(self) -> TerminalSnapshot {
        TerminalSnapshot {
            session_id: self.session_id,
            seq: self.seq,
            revision: self.revision,
            cols: self.cols,
            rows: self.rows,
            lines: self.lines,
            cursor_row: self.cursor_row,
            cursor_column: self.cursor_column,
            modes: self.modes,
            styles: self.styles,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RenderError {
    #[error("delta seq {got} is not newer than last seq {last}")]
    SeqNotMonotonic { last: u64, got: u64 },
    #[error("row {0} is outside visible rows")]
    RowOutOfBounds(u16),
    #[error("column {0} is outside visible columns")]
    ColumnOutOfBounds(u16),
    #[error("snapshot dimensions {got:?} do not match grid {expected:?}")]
    DimensionMismatch { expected: (u16, u16), got: (u16, u16) },
}

/// Font bucket used to pick a face for a glyph (mono, CJK, emoji).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontSlot {
    Mono,
    Cjk,
    Emoji,
}

/// Cache key for a single rasterized glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub ch: char,
    pub style: u32,
    pub font: FontSlot,
}

/// Full cache key including the target cell geometry and DPI scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphCacheKey {
    pub glyph: GlyphKey,
    pub cell_width: u16,
    pub cell_height: u16,
    pub dpi: u32,
}

/// Choose the font bucket for a character.
pub fn font_slot(ch: char) -> FontSlot {
    let cp = ch as u32;
    if (0x1F300..=0x1FAFF).contains(&cp)
        || (0x2600..=0x27BF).contains(&cp)
        || cp == 0xFE0F
    {
        return FontSlot::Emoji;
    }
    if (0x2E80..=0x9FFF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFF00..=0xFF60).contains(&cp)
        || (0x3000..=0x303F).contains(&cp)
    {
        return FontSlot::Cjk;
    }
    FontSlot::Mono
}

pub fn glyph_key(ch: char, style: u32) -> GlyphKey {
    GlyphKey { ch, style, font: font_slot(ch) }
}

pub fn glyph_cache_key(
    ch: char,
    style: u32,
    cell_width: u16,
    cell_height: u16,
    dpi: u32,
) -> GlyphCacheKey {
    GlyphCacheKey {
        glyph: glyph_key(ch, style),
        cell_width,
        cell_height,
        dpi,
    }
}

/// A contiguous draw span of glyphs sharing one packed style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawSpan {
    pub column: u16,
    pub text: String,
    pub style: u32,
    /// Decoded foreground/background colors and attribute flags for `style`.
    pub resolved: ResolvedStyle,
    /// Per-character cache keys (excluding zero-width combining codepoints).
    pub glyph_keys: Vec<GlyphKey>,
}

impl DrawSpan {
    pub fn width(&self) -> u16 {
        self.text.chars().map(|c| c.width().unwrap_or(0) as u16).sum()
    }
}

/// Split text into display-cell clusters: one base character (width 1 or 2)
/// plus any trailing zero-width combining marks. Returns
/// `(offset_from_span_start, cell_width, cluster_text)`.
///
/// Renderers use this to place wide/CJK/emoji clusters at their true cell
/// column instead of shaping a mixed run by natural glyph advances, which
/// would drift from the terminal cursor on wide characters.
pub fn cell_clusters(text: &str) -> Vec<(u16, u16, String)> {
    let mut out: Vec<(u16, u16, String)> = Vec::new();
    let mut col: u16 = 0;
    for ch in text.chars() {
        let width = ch.width().unwrap_or(0) as u16;
        if width == 0 {
            if let Some(last) = out.last_mut() {
                last.2.push(ch);
            } else {
                out.push((0, 0, ch.to_string()));
            }
        } else {
            out.push((col, width, ch.to_string()));
            col = col.saturating_add(width);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawLine {
    pub row: u16,
    pub spans: Vec<DrawSpan>,
}

/// Renderable frame for the visible viewport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub seq: u64,
    pub revision: u64,
    pub cursor_row: u16,
    pub cursor_column: u16,
    pub lines: Vec<DrawLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CellSlot {
    ch: char,
    combining: String,
    style: u32,
    wide_spacer: bool,
}

impl Default for CellSlot {
    fn default() -> Self {
        Self { ch: ' ', combining: String::new(), style: 0, wide_spacer: false }
    }
}

/// Client-side visible grid cache. Applies deltas incrementally and produces draw data.
///
/// The grid also keeps a bounded local scrollback of viewport lines that were
/// pushed off the top by normal scrolling output (detected heuristically from
/// full-row deltas because the protocol only carries the visible viewport).
#[derive(Debug, Clone)]
struct FrameCache {
    versions: Vec<u64>,
    lines: Vec<DrawLine>,
    frames_built: u64,
    rows_rebuilt: u64,
    rows_reused: u64,
}

impl Default for FrameCache {
    fn default() -> Self {
        Self {
            versions: Vec::new(),
            lines: Vec::new(),
            frames_built: 0,
            rows_rebuilt: 0,
            rows_reused: 0,
        }
    }
}

/// Incremental frame-build counters (used by P0 benchmarks/tests).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameBuildStats {
    pub frames_built: u64,
    pub rows_rebuilt: u64,
    pub rows_reused: u64,
}

#[derive(Debug, Clone)]
pub struct TerminalGrid {
    cols: u16,
    rows: u16,
    seq: u64,
    revision: u64,
    cursor_row: u16,
    cursor_column: u16,
    modes: TerminalModes,
    cells: Vec<Vec<CellSlot>>,
    styles: StyleTable,
    history: std::collections::VecDeque<DrawLine>,
    max_history: usize,
    history_offset: usize,
    /// Per-row mutation versions: bumped only for damaged rows so renderers
    /// can skip reshaping clean rows (docs/02 §5.6 P0).
    row_versions: Vec<u64>,
    version_counter: u64,
    /// Cached per-row draw lines keyed by `row_versions` so `frame()` only
    /// rebuilds damaged rows instead of rescanning the whole viewport.
    frame_cache: RefCell<FrameCache>,
}

impl TerminalGrid {
    /// Default local scrollback capacity (matches the product default
    /// `terminal.scrollback_lines = 10000`; the GUI sets the effective value
    /// from configuration explicitly).
    pub const DEFAULT_MAX_HISTORY: usize = 10_000;

    pub fn new(cols: u16, rows: u16) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        Self {
            cols,
            rows,
            seq: 0,
            revision: 0,
            cursor_row: 0,
            cursor_column: 0,
            modes: TerminalModes::default(),
            cells: vec![vec![CellSlot::default(); cols as usize]; rows as usize],
            styles: StyleTable::default(),
            history: std::collections::VecDeque::new(),
            max_history: Self::DEFAULT_MAX_HISTORY,
            history_offset: 0,
            row_versions: vec![0; rows as usize],
            version_counter: 0,
            frame_cache: RefCell::new(FrameCache::default()),
        }
    }

    /// Frame-cache counters proving only damaged rows are rebuilt.
    pub fn frame_build_stats(&self) -> FrameBuildStats {
        let cache = self.frame_cache.borrow();
        FrameBuildStats {
            frames_built: cache.frames_built,
            rows_rebuilt: cache.rows_rebuilt,
            rows_reused: cache.rows_reused,
        }
    }

    /// Monotonic mutation version of a visible row (changes only when the row
    /// is damaged). Useful for dirty-row render caches.
    pub fn row_version(&self, row: u16) -> Option<u64> {
        self.row_versions.get(row as usize).copied()
    }

    pub fn row_versions(&self) -> &[u64] {
        &self.row_versions
    }

    /// Set the local scrollback capacity (lines). Existing history is trimmed.
    pub fn set_max_history(&mut self, max_lines: usize) {
        self.max_history = max_lines.max(1);
        while self.history.len() > self.max_history {
            self.history.pop_front();
        }
        self.history_offset = self.history_offset.min(self.history.len());
    }

    /// Lines captured in the local scrollback.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Take the local scrollback out of the grid (used when replacing the grid
    /// on a snapshot so history survives reconnect/resize).
    pub fn take_history(&mut self) -> Vec<DrawLine> {
        self.history_offset = 0;
        self.history.drain(..).collect()
    }

    /// Replace the local scrollback (trimmed to `max_history`), keeping the
    /// most recent lines.
    pub fn set_history(&mut self, lines: Vec<DrawLine>) {
        self.history = lines.into();
        while self.history.len() > self.max_history {
            self.history.pop_front();
        }
        self.history_offset = self.history_offset.min(self.history.len());
    }

    /// Seed the local scrollback from Core's `session.history` response
    /// (oldest-first rows). Used after a GUI/Core restart to recover scrollback
    /// content that the visible-viewport snapshot does not carry. Existing
    /// history is replaced; returns the number of lines loaded.
    pub fn seed_history(&mut self, history: &TerminalHistory) -> usize {
        let lines = self.history_draw_lines(history);
        let count = lines.len();
        self.set_history(lines);
        count
    }

    /// Insert Core history in front of locally accumulated scrollback lines
    /// (used when deltas kept arriving between the snapshot and the history
    /// response, so some rows were already captured locally). Trims the oldest
    /// rows to stay within `max_history`.
    pub fn prepend_history(&mut self, history: &TerminalHistory) -> usize {
        let lines = self.history_draw_lines(history);
        let count = lines.len();
        if count == 0 {
            return 0;
        }
        let existing = std::mem::take(&mut self.history);
        let mut combined = std::collections::VecDeque::with_capacity(count + existing.len());
        combined.extend(lines);
        combined.extend(existing);
        while combined.len() > self.max_history {
            combined.pop_front();
        }
        self.history = combined;
        self.history_offset = self.history_offset.min(self.history.len());
        count
    }

    fn history_draw_lines(&self, history: &TerminalHistory) -> Vec<DrawLine> {
        let mut styles = StyleTable::new();
        styles.apply_snapshot(&history.styles);
        let cols = self.cols as usize;
        let mut lines: Vec<DrawLine> = Vec::with_capacity(history.lines.len());
        for line in &history.lines {
            let mut slots = vec![CellSlot::default(); cols];
            for run in &line.runs {
                let _ = write_run(&mut slots, run);
            }
            // Trim trailing blank default cells so history lines stay compact.
            let mut end = slots.len();
            while end > 0
                && slots[end - 1].ch == ' '
                && slots[end - 1].style == 0
                && slots[end - 1].combining.is_empty()
            {
                end -= 1;
            }
            lines.push(DrawLine {
                row: line.row,
                spans: build_spans(&slots[..end], &styles),
            });
        }
        lines
    }

    /// Number of lines scrolled up from the live viewport (0 = bottom).
    pub fn scroll_offset(&self) -> usize {
        self.history_offset
    }

    /// Scroll the local viewport; positive `delta` moves back in history.
    /// Returns the resulting offset.
    pub fn scroll_lines(&mut self, delta: isize) -> usize {
        let max = self.history.len() as isize;
        let next = (self.history_offset as isize + delta).clamp(0, max);
        self.history_offset = next as usize;
        self.history_offset
    }

    /// Jump to an absolute history offset (0 = live bottom, `history_len()` =
    /// oldest retained line), clamped to the available history. Used by the
    /// scrollbar thumb/track interaction.
    pub fn set_scroll_offset(&mut self, offset: usize) -> usize {
        self.history_offset = offset.min(self.history.len());
        self.history_offset
    }

    pub fn scroll_to_bottom(&mut self) {
        self.history_offset = 0;
    }

    /// Clear the local viewport and local scrollback (terminal context-menu
    /// "清屏"). This is a client-side display reset only: it does not send
    /// input to Core and does not modify the Core terminal model/session, so
    /// output/scrollback recovery via a snapshot still works.
    pub fn clear_screen_local(&mut self) {
        self.clear();
        self.history.clear();
        self.history_offset = 0;
        self.version_counter = self.version_counter.wrapping_add(1);
        let counter = self.version_counter;
        self.row_versions.fill(counter);
        let mut cache = self.frame_cache.borrow_mut();
        cache.lines.clear();
        cache.versions.clear();
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Cursor cell position in the visible grid.
    pub fn cursor_position(&self) -> (u16, u16) {
        (self.cursor_row, self.cursor_column)
    }

    /// Terminal protocol modes mirrored from Core snapshots/deltas.
    pub fn modes(&self) -> TerminalModes {
        self.modes
    }

    /// Whether the application enabled DECSET 2004 bracketed paste.
    pub fn bracketed_paste(&self) -> bool {
        self.modes.bracketed_paste
    }

    /// Read-only view of the mirrored extended style table.
    pub fn styles(&self) -> &StyleTable {
        &self.styles
    }

    /// Decode a packed style id using this grid's extended style table.
    pub fn resolve_style(&self, style: u32) -> ResolvedStyle {
        self.styles.resolve(style)
    }

    /// Replace the grid with a full snapshot; its `seq` becomes the resume point.
    pub fn apply_snapshot(&mut self, snapshot: &TerminalSnapshot) -> Result<(), RenderError> {
        if snapshot.cols != self.cols || snapshot.rows != self.rows {
            return Err(RenderError::DimensionMismatch {
                expected: (self.cols, self.rows),
                got: (snapshot.cols, snapshot.rows),
            });
        }
        self.clear();
        // Snapshots carry the full extended style table (`start_id == 1`).
        self.styles.apply_snapshot(&snapshot.styles);
        for line in &snapshot.lines {
            self.apply_line(line)?;
        }
        self.seq = snapshot.seq;
        self.revision = snapshot.revision;
        self.cursor_row = snapshot.cursor_row;
        self.cursor_column = snapshot.cursor_column;
        self.modes = snapshot.modes;
        self.version_counter = self.version_counter.wrapping_add(1);
        self.row_versions.fill(self.version_counter);
        Ok(())
    }

    /// Apply a monotonic delta, updating only the damaged rows.
    pub fn apply_delta(&mut self, delta: &TerminalDelta) -> Result<(), RenderError> {
        if delta.seq <= self.seq {
            return Err(RenderError::SeqNotMonotonic { last: self.seq, got: delta.seq });
        }
        // Validate rows before mutating anything so an invalid delta leaves the
        // grid (and scrollback) untouched.
        for line in &delta.lines {
            if line.row >= self.rows {
                return Err(RenderError::RowOutOfBounds(line.row));
            }
        }
        // Scroll detection needs the previous row signatures; skip the cost for
        // ordinary partial updates that cannot represent a scroll.
        let old_signature = if delta.lines.len() * 2 >= self.rows as usize {
            Some(self.row_signature())
        } else {
            None
        };
        let mut touched: Vec<u16> = Vec::new();
        for line in &delta.lines {
            self.apply_line(line)?;
            touched.push(line.row);
        }
        // Styles are resolved when frames are built, so applying the table
        // increment after the runs is safe even though runs reference it.
        let styles_overwritten = self.styles.would_overwrite(&delta.styles);
        self.styles.apply_delta(&delta.styles);
        if styles_overwritten {
            // A previously delivered style id changed value: every cached row
            // that may reference extended styles must re-resolve.
            self.version_counter = self.version_counter.wrapping_add(1);
            self.row_versions.fill(self.version_counter);
        } else {
            for row in touched {
                self.version_counter = self.version_counter.wrapping_add(1);
                if let Some(slot) = self.row_versions.get_mut(row as usize) {
                    *slot = self.version_counter;
                }
            }
        }
        self.seq = delta.seq;
        self.revision = delta.revision;
        self.cursor_row = delta.cursor_row;
        self.cursor_column = delta.cursor_column;
        self.modes = delta.modes;
        if let Some(old_signature) = old_signature {
            self.capture_scrolled_lines(&old_signature, delta.lines.len());
        }
        Ok(())
    }

    pub fn frame(&self) -> Frame {
        if self.history_offset == 0 {
            let rows = self.rows as usize;
            let mut cache = self.frame_cache.borrow_mut();
            cache.frames_built += 1;
            if cache.lines.len() != rows || cache.versions.len() != rows {
                cache.lines.clear();
                cache.versions = vec![0; rows];
                cache.rows_rebuilt += rows as u64;
                for (row, slots) in self.cells.iter().enumerate() {
                    cache.lines.push(DrawLine {
                        row: row as u16,
                        spans: build_spans(slots, &self.styles),
                    });
                    cache.versions[row] = self.row_versions[row];
                }
            } else {
                for row in 0..rows {
                    if cache.versions[row] != self.row_versions[row] {
                        cache.lines[row] = DrawLine {
                            row: row as u16,
                            spans: build_spans(&self.cells[row], &self.styles),
                        };
                        cache.versions[row] = self.row_versions[row];
                        cache.rows_rebuilt += 1;
                    } else {
                        cache.rows_reused += 1;
                    }
                }
            }
            return Frame {
                seq: self.seq,
                revision: self.revision,
                cursor_row: self.cursor_row,
                cursor_column: self.cursor_column,
                lines: cache.lines.clone(),
            };
        }
        // Scrolled view: the retained history is a contiguous stream above the
        // live viewport. Offset `o` starts the window `o` lines above the
        // bottom, so offsets larger than the viewport height page through the
        // full history instead of staying pinned to the newest history rows.
        let rows = self.rows as usize;
        let hist_len = self.history.len();
        let offset = self.history_offset.min(hist_len);
        let hist_start = hist_len - offset;
        let hist_take = offset.min(rows);
        let mut lines: Vec<DrawLine> = Vec::with_capacity(rows);
        for (idx, line) in self.history.iter().skip(hist_start).take(hist_take).enumerate() {
            lines.push(DrawLine { row: idx as u16, spans: line.spans.clone() });
        }
        let live_take = rows.saturating_sub(hist_take);
        for (row, slots) in self.cells.iter().enumerate().take(live_take) {
            lines.push(DrawLine {
                row: (hist_take + row) as u16,
                spans: build_spans(slots, &self.styles),
            });
        }
        Frame {
            seq: self.seq,
            revision: self.revision,
            // Out-of-range cursor hides it while viewing history.
            cursor_row: self.rows,
            cursor_column: self.cursor_column,
            lines,
        }
    }

    fn row_signature(&self) -> Vec<Vec<(char, u32)>> {
        self.cells
            .iter()
            .map(|slots| {
                slots
                    .iter()
                    .filter(|slot| !slot.wide_spacer)
                    .map(|slot| (slot.ch, slot.style))
                    .collect()
            })
            .collect()
    }

    /// Detect a normal scroll (content shifted up by `k` rows) from consecutive
    /// row signatures and push the rows that left the viewport into history.
    fn capture_scrolled_lines(&mut self, old: &[Vec<(char, u32)>], updated_rows: usize) {
        let rows = self.rows as usize;
        if rows < 2 || updated_rows == 0 || self.max_history == 0 {
            return;
        }
        let new = self.row_signature();
        let is_blank = |row: &[(char, u32)]| row.iter().all(|(ch, style)| *ch == ' ' && *style == 0);
        let mut shift: Option<usize> = None;
        // Candidate k: at least one row moved and at least one non-blank old row
        // scrolled off. Only rows in `old[0..k]` need to be non-blank.
        for k in 1..rows {
            // A scroll touches (nearly) every row: rows - k surviving rows must
            // be covered by the delta plus the k new rows at the bottom.
            if updated_rows + k < rows {
                continue;
            }
            let overlap = rows - k;
            let matches = (0..overlap).all(|i| new[i] == old[i + k]);
            if !matches {
                continue;
            }
            // The surviving rows must contain real content: a single unchanged
            // blank row could otherwise match an absurd shift on a full-screen
            // repaint of a mostly blank grid (e.g. `help` output in a tall
            // terminal), polluting local scrollback. Legitimately scrolling a
            // blank top line off is fine because the remaining rows match.
            if !(0..overlap).any(|i| !is_blank(&old[i + k])) {
                continue;
            }
            shift = Some(k);
            break;
        }
        let Some(k) = shift else {
            return;
        };
        for (row, sig) in old.iter().take(k).enumerate() {
            let mut trimmed = sig.to_vec();
            while trimmed.last().is_some_and(|(ch, style)| *ch == ' ' && *style == 0) {
                trimmed.pop();
            }
            let line = DrawLine {
                row: row as u16,
                spans: spans_from_signature(&trimmed, &self.styles),
            };
            self.history.push_back(line);
        }
        while self.history.len() > self.max_history {
            self.history.pop_front();
        }
        if self.history_offset > 0 {
            self.history_offset = (self.history_offset + k).min(self.history.len());
        }
    }

    fn clear(&mut self) {
        for row in &mut self.cells {
            row.fill(CellSlot::default());
        }
    }

    fn apply_line(&mut self, line: &LineDelta) -> Result<(), RenderError> {
        if line.row >= self.rows {
            return Err(RenderError::RowOutOfBounds(line.row));
        }
        let slots = &mut self.cells[line.row as usize];
        for run in &line.runs {
            write_run(slots, run)?;
        }
        Ok(())
    }
}

fn spans_from_signature(sig: &[(char, u32)], styles: &StyleTable) -> Vec<DrawSpan> {
    let mut out: Vec<DrawSpan> = Vec::new();
    let mut col: u16 = 0;
    let mut idx = 0usize;
    while idx < sig.len() {
        let style = sig[idx].1;
        let start_col = col;
        let mut text = String::new();
        let mut keys = Vec::new();
        while idx < sig.len() && sig[idx].1 == style {
            let ch = sig[idx].0;
            let width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1) as u16;
            if ch != ' ' || width > 0 {
                text.push(ch);
                keys.push(glyph_key(ch, style));
            }
            col = col.saturating_add(width.max(1));
            idx += 1;
        }
        out.push(DrawSpan {
            column: start_col,
            text,
            style,
            resolved: styles.resolve(style),
            glyph_keys: keys,
        });
    }
    out
}

fn write_run(slots: &mut [CellSlot], run: &GlyphRun) -> Result<(), RenderError> {
    let cols = slots.len() as u16;
    let mut col = run.column;
    if col >= cols {
        return Err(RenderError::ColumnOutOfBounds(col));
    }

    let mut last_written: Option<usize> = None;
    for ch in run.text.chars() {
        let width = ch.width().unwrap_or(0);
        if width == 0 {
            if let Some(idx) = last_written {
                slots[idx].combining.push(ch);
            }
            continue;
        }
        if col >= cols {
            break;
        }
        let idx = col as usize;
        slots[idx] = CellSlot { ch, combining: String::new(), style: run.style, wide_spacer: false };
        slots[idx].style = run.style;
        last_written = Some(idx);
        if width >= 2 {
            let spacer_idx = idx + 1;
            if spacer_idx < slots.len() {
                slots[spacer_idx] = CellSlot {
                    ch: '\0',
                    combining: String::new(),
                    style: run.style,
                    wide_spacer: true,
                };
            }
            col = col.saturating_add(2);
        } else {
            col += 1;
        }
    }
    Ok(())
}

fn build_spans(slots: &[CellSlot], styles: &StyleTable) -> Vec<DrawSpan> {
    let mut spans: Vec<DrawSpan> = Vec::new();
    let mut col = 0usize;
    while col < slots.len() {
        let slot = &slots[col];
        if slot.wide_spacer {
            col += 1;
            continue;
        }
        let style = slot.style;
        let resolved = styles.resolve(style);
        let mut text = String::new();
        let mut keys = Vec::new();
        let start_col = col as u16;
        while col < slots.len() {
            let s = &slots[col];
            if s.wide_spacer {
                col += 1;
                continue;
            }
            if s.style != style {
                break;
            }
            text.push(s.ch);
            text.push_str(&s.combining);
            keys.push(glyph_key(s.ch, style));
            col += 1;
        }
        spans.push(DrawSpan { column: start_col, text, style, resolved, glyph_keys: keys });
    }
    spans
}

/// Merge adjacent spans on one line when they touch and share a style.
pub fn merge_spans(spans: &[DrawSpan]) -> Vec<DrawSpan> {
    let mut out: Vec<DrawSpan> = Vec::new();
    for span in spans {
        if let Some(prev) = out.last_mut() {
            if prev.style == span.style && prev.column.saturating_add(prev.width()) == span.column {
                prev.text.push_str(&span.text);
                prev.glyph_keys.extend(span.glyph_keys.iter().copied());
                continue;
            }
        }
        out.push(span.clone());
    }
    out
}

/// Clip draw lines to the visible `[0, rows)` range and merge spans per line.
pub fn clip_to_visible(lines: &[DrawLine], rows: u16) -> Vec<DrawLine> {
    lines
        .iter()
        .filter(|line| line.row < rows)
        .map(|line| DrawLine {
            row: line.row,
            spans: merge_spans(&line.spans),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_protocol::{LineDelta, TerminalDelta, TerminalSnapshot};

    fn run(column: u16, text: &str, style: u32) -> GlyphRun {
        GlyphRun { column, text: text.into(), style }
    }

    fn snapshot(lines: Vec<LineDelta>, cols: u16, rows: u16) -> TerminalSnapshot {
        TerminalSnapshot {
            session_id: "s1".into(),
            seq: 10,
            revision: 1,
            cols,
            rows,
            lines,
            cursor_row: 0,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        }
    }

    fn delta(seq: u64, lines: Vec<LineDelta>) -> TerminalDelta {
        TerminalDelta {
            session_id: "s1".into(),
            seq,
            revision: 1,
            lines,
            cursor_row: 0,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        }
    }

    #[test]
    fn glyph_keys_and_font_slots() {
        assert_eq!(font_slot('a'), FontSlot::Mono);
        assert_eq!(font_slot('中'), FontSlot::Cjk);
        assert_eq!(font_slot('🚀'), FontSlot::Emoji);
        assert_eq!(glyph_key('中', 7), GlyphKey { ch: '中', style: 7, font: FontSlot::Cjk });
        assert_eq!(
            glyph_cache_key('a', 3, 10, 20, 96),
            GlyphCacheKey {
                glyph: GlyphKey { ch: 'a', style: 3, font: FontSlot::Mono },
                cell_width: 10,
                cell_height: 20,
                dpi: 96,
            }
        );
    }

    #[test]
    fn merge_adjacent_same_style_spans() {
        let spans = vec![
            run(0, "hel", 1),
            run(3, "lo", 1),
            run(5, " ", 0),
            run(6, "world", 2),
        ]
        .into_iter()
        .map(|r| {
            let keys = r.text.chars().map(|c| glyph_key(c, r.style)).collect();
            DrawSpan {
                column: r.column,
                text: r.text,
                style: r.style,
                resolved: ResolvedStyle::default(),
                glyph_keys: keys,
            }
        })
        .collect::<Vec<_>>();
        let merged = merge_spans(&spans);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].text, "hello");
        assert_eq!(merged[0].glyph_keys.len(), 5);
        assert_eq!(merged[1].text, " ");
        assert_eq!(merged[2].text, "world");
    }

    #[test]
    fn snapshot_and_delta_produce_visible_frame() {
        let mut grid = TerminalGrid::new(10, 2);
        grid.apply_snapshot(&snapshot(
            vec![LineDelta { row: 0, runs: vec![run(0, "abc", 1), run(3, "def", 1)] }],
            10,
            2,
        ))
        .unwrap();
        assert_eq!(grid.seq(), 10);
        let frame = grid.frame();
        assert_eq!(frame.lines[0].spans.len(), 2); // "abcdef" (style 1) + blank fill (style 0)
        assert_eq!(frame.lines[0].spans[0].text, "abcdef");
        assert_eq!(frame.lines[0].spans[0].style, 1);

        // Partial delta updates only columns 0..2 of row 0.
        grid.apply_delta(&delta(11, vec![LineDelta { row: 0, runs: vec![run(0, "XY", 2)] }]))
            .unwrap();
        let frame = grid.frame();
        assert_eq!(frame.seq, 11);
        assert_eq!(frame.lines[0].spans[0].text, "XY");
        assert_eq!(frame.lines[0].spans[0].style, 2);
        assert_eq!(frame.lines[0].spans[1].text, "cdef");
        assert_eq!(frame.lines[0].spans[1].style, 1);
    }

    #[test]
    fn frame_rebuilds_only_damaged_rows_and_invalidates_on_style_overwrite() {
        let mut grid = TerminalGrid::new(16, 4);
        grid.apply_snapshot(&snapshot(
            vec![
                LineDelta { row: 0, runs: vec![run(0, "aaaa", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "bbbb", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "cccc", 0)] },
                LineDelta { row: 3, runs: vec![run(0, "dddd", 0)] },
            ],
            16,
            4,
        ))
        .unwrap();
        let first = grid.frame();
        assert_eq!(first.lines.len(), 4);
        let s1 = grid.frame_build_stats();
        assert_eq!(s1.rows_rebuilt, 4, "initial frame builds all rows");

        // A delta touching one row must rebuild exactly that row; the other 3
        // rows are reused from the per-row cache.
        grid.apply_delta(&delta(
            11,
            vec![LineDelta { row: 2, runs: vec![run(0, "ZZ", 0)] }],
        ))
        .unwrap();
        let second = grid.frame();
        let s2 = grid.frame_build_stats();
        assert_eq!(s2.frames_built, 2);
        assert_eq!(s2.rows_rebuilt - s1.rows_rebuilt, 1, "only damaged row rebuilt");
        assert_eq!(s2.rows_reused - s1.rows_reused, 3);
        assert_eq!(row_texts(&second), vec!["aaaa", "bbbb", "ZZcc", "dddd"]);

        // Cursor-only movement reuses every row.
        let mut cursor_only = delta(12, Vec::new());
        cursor_only.cursor_row = 1;
        cursor_only.cursor_column = 3;
        grid.apply_delta(&cursor_only).unwrap();
        let third = grid.frame();
        let s3 = grid.frame_build_stats();
        assert_eq!(s3.rows_rebuilt, s2.rows_rebuilt, "cursor-only frame rebuilds no rows");
        assert_eq!(third.cursor_row, 1);
        assert_eq!(third.cursor_column, 3);

        // Overwriting an existing extended style id re-resolves cached rows.
        let ext = EXTENDED_STYLE_FLAG | 1;
        let mut d = delta(13, vec![LineDelta { row: 0, runs: vec![run(0, "x", ext)] }]);
        d.styles = StyleTableUpdate {
            start_id: 1,
            entries: vec![cell_style(StyleColor::Ansi(1), StyleColor::Default, StyleFlags::NONE)],
        };
        grid.apply_delta(&d).unwrap();
        let _ = grid.frame();
        let s4 = grid.frame_build_stats();
        assert_eq!(s4.rows_rebuilt - s3.rows_rebuilt, 1);
        let mut d2 = delta(14, vec![LineDelta { row: 3, runs: vec![run(0, "y", 0)] }]);
        d2.styles = StyleTableUpdate {
            start_id: 1,
            entries: vec![cell_style(StyleColor::Ansi(2), StyleColor::Default, StyleFlags::NONE)],
        };
        grid.apply_delta(&d2).unwrap();
        let fifth = grid.frame();
        let s5 = grid.frame_build_stats();
        assert_eq!(s5.rows_rebuilt - s4.rows_rebuilt, 4, "overwritten style rebuilds all rows");
        assert_eq!(fifth.lines[0].spans[0].style, ext);
        assert_eq!(fifth.lines[0].spans[0].resolved.fg, StyleColor::Ansi(2));
    }

    #[test]
    fn delta_marks_only_damaged_rows_and_snapshot_marks_all() {
        let mut grid = TerminalGrid::new(10, 3);
        grid.apply_snapshot(&snapshot(
            vec![
                LineDelta { row: 0, runs: vec![run(0, "aaa", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "bbb", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "ccc", 0)] },
            ],
            10,
            3,
        ))
        .unwrap();
        let all_after_snapshot = grid.row_versions().to_vec();
        assert!(all_after_snapshot.iter().all(|v| *v == all_after_snapshot[0] && *v > 0));
        grid.apply_delta(&delta(11, vec![LineDelta { row: 1, runs: vec![run(0, "XX", 0)] }]))
            .unwrap();
        assert_eq!(grid.row_version(0), Some(all_after_snapshot[0]), "clean row version kept");
        assert_eq!(grid.row_version(2), Some(all_after_snapshot[2]), "clean row version kept");
        assert_ne!(grid.row_version(1), Some(all_after_snapshot[1]), "damaged row bumped");
        let v1 = grid.row_version(1).unwrap();
        grid.apply_delta(&delta(12, vec![LineDelta { row: 0, runs: vec![run(0, "Y", 0)] }]))
            .unwrap();
        assert_eq!(grid.row_version(1), Some(v1), "other delta does not bump row 1");
        assert_ne!(grid.row_version(0), Some(all_after_snapshot[0]));
    }

    fn slice(seq: u64, start: u16, rows: &[u16], done: bool, styles: StyleTableUpdate) -> TerminalSnapshotSlice {
        TerminalSnapshotSlice {
            session_id: "s1".into(),
            seq,
            revision: 2,
            cols: 10,
            rows: 4,
            start_row: start,
            total_rows: 4,
            lines: rows
                .iter()
                .map(|r| LineDelta { row: *r, runs: vec![run(0, &format!("r{r}"), 0)] })
                .collect(),
            cursor_row: 1,
            cursor_column: 1,
            modes: Default::default(),
            styles,
            done,
        }
    }

    #[test]
    fn grid_mirrors_modes_from_snapshot_and_mode_only_delta() {
        let mut grid = TerminalGrid::new(4, 2);
        let mut snap = snapshot(vec![], 4, 2);
        snap.modes = TerminalModes {
            bracketed_paste: true,
            application_cursor_keys: true,
        };
        grid.apply_snapshot(&snap).unwrap();
        assert!(grid.bracketed_paste());
        assert!(grid.modes().application_cursor_keys);

        // Mode-only delta (no damaged lines) still updates bracketed paste.
        let mut mode_delta = delta(11, vec![]);
        mode_delta.modes = TerminalModes::default();
        grid.apply_delta(&mode_delta).unwrap();
        assert!(!grid.bracketed_paste());
        assert!(!grid.modes().application_cursor_keys);
    }

    #[test]
    fn snapshot_assembler_stitches_pages_and_rejects_mismatches() {
        let style_update = StyleTableUpdate {
            start_id: 1,
            entries: vec![CellStyle { fg: StyleColor::Ansi(1), bg: StyleColor::Default, flags: 0 }],
        };
        let first = slice(9, 0, &[0, 1], false, style_update.clone());
        let second = slice(9, 2, &[2, 3], true, StyleTableUpdate::default());
        let mut asm = SnapshotAssembler::new(&first).unwrap();
        assert!(!asm.is_done());
        assert_eq!(asm.next_row(), 2);
        asm.push(&second).unwrap();
        assert!(asm.is_done());
        let snap = asm.finish();
        assert_eq!(snap.seq, 9);
        assert_eq!(snap.rows, 4);
        assert_eq!(snap.lines.len(), 4);
        assert_eq!(snap.styles, style_update);
        let mut grid = TerminalGrid::new(10, 4);
        grid.apply_snapshot(&snap).unwrap();
        assert_eq!(row_texts(&grid.frame()), vec!["r0", "r1", "r2", "r3"]);

        assert_eq!(
            SnapshotAssembler::new(&slice(9, 2, &[2], true, Default::default())).unwrap_err(),
            SnapshotAssemblyError::MustStartAtZero(2)
        );
        let mut asm = SnapshotAssembler::new(&first).unwrap();
        assert_eq!(
            asm.push(&slice(10, 2, &[2, 3], true, Default::default())).unwrap_err(),
            SnapshotAssemblyError::SeqChanged { expected: 9, got: 10 }
        );
        assert_eq!(
            asm.push(&slice(9, 1, &[1], false, Default::default())).unwrap_err(),
            SnapshotAssemblyError::RowOrder { expected: 2, got: 1 }
        );
    }

    #[test]
    fn wide_chars_and_combining_marks() {
        let mut grid = TerminalGrid::new(8, 1);
        grid.apply_snapshot(&snapshot(
            vec![LineDelta {
                row: 0,
                runs: vec![run(0, "中e\u{0301}", 4)], // 中 (2 cells) + e + combining acute
            }],
            8,
            1,
        ))
        .unwrap();
        let frame = grid.frame();
        let span = &frame.lines[0].spans[0];
        assert_eq!(span.text, "中e\u{0301}");
        assert_eq!(span.glyph_keys.len(), 2); // combining mark does not get its own glyph key
        assert_eq!(span.width(), 3);
        let clusters = cell_clusters(&span.text);
        assert_eq!(
            clusters,
            vec![
                (0, 2, "中".to_string()),
                (2, 1, "e\u{0301}".to_string()),
            ]
        );
        assert_eq!(cell_clusters("abc"), vec![
            (0, 1, "a".into()),
            (1, 1, "b".into()),
            (2, 1, "c".into()),
        ]);
        assert_eq!(cell_clusters("😀x"), vec![(0, 2, "😀".into()), (2, 1, "x".into())]);
    }

    #[test]
    fn clips_out_of_visible_rows_and_rejects_non_monotonic_seq() {
        let clipped = clip_to_visible(
            &[
                DrawLine { row: 0, spans: vec![] },
                DrawLine { row: 2, spans: vec![] },
                DrawLine { row: 5, spans: vec![] },
            ],
            3,
        );
        assert_eq!(clipped.len(), 2);
        assert_eq!(clipped[1].row, 2);

        let mut grid = TerminalGrid::new(10, 2);
        grid.apply_snapshot(&snapshot(vec![], 10, 2)).unwrap();
        assert_eq!(
            grid.apply_delta(&delta(10, vec![])),
            Err(RenderError::SeqNotMonotonic { last: 10, got: 10 })
        );
        assert_eq!(
            grid.apply_delta(&delta(11, vec![LineDelta { row: 3, runs: vec![] }])),
            Err(RenderError::RowOutOfBounds(3))
        );
        assert_eq!(
            grid.apply_snapshot(&snapshot(vec![], 20, 2)),
            Err(RenderError::DimensionMismatch { expected: (10, 2), got: (20, 2) })
        );
    }

    fn cell_style(fg: StyleColor, bg: StyleColor, flags: StyleFlags) -> CellStyle {
        CellStyle { fg, bg, flags: flags.bits() }
    }

    fn snapshot_with_styles(
        lines: Vec<LineDelta>,
        cols: u16,
        rows: u16,
        styles: StyleTableUpdate,
    ) -> TerminalSnapshot {
        let mut snap = snapshot(lines, cols, rows);
        snap.styles = styles;
        snap
    }

    fn delta_with_styles(seq: u64, styles: StyleTableUpdate) -> TerminalDelta {
        let mut d = delta(seq, vec![]);
        d.styles = styles;
        d
    }

    #[test]
    fn style_table_snapshot_delta_overlap_and_gaps() {
        let mut grid = TerminalGrid::new(4, 1);
        let first = cell_style(StyleColor::Ansi(1), StyleColor::Ansi(4), StyleFlags::BOLD);
        let second = cell_style(StyleColor::Rgb(1, 2, 3), StyleColor::Indexed(200), StyleFlags::UNDERLINE);

        // Snapshot carries the full table starting at id 1.
        grid.apply_snapshot(&snapshot_with_styles(
            vec![],
            4,
            1,
            StyleTableUpdate { start_id: 1, entries: vec![first, second] },
        ))
        .unwrap();
        assert_eq!(grid.styles().get(1), Some(first));
        assert_eq!(grid.styles().get(2), Some(second));
        assert_eq!(grid.styles().get(3), None);
        assert_eq!(grid.styles().get(0), None);
        assert!(!grid.styles().is_empty());

        // Delta appends newly interned entries; earlier ids stay resolvable.
        let third = cell_style(StyleColor::Ansi(10), StyleColor::Default, StyleFlags::DIM);
        grid.apply_delta(&delta_with_styles(
            11,
            StyleTableUpdate { start_id: 3, entries: vec![third] },
        ))
        .unwrap();
        assert_eq!(grid.styles().get(1), Some(first));
        assert_eq!(grid.styles().get(2), Some(second));
        assert_eq!(grid.styles().get(3), Some(third));

        // Empty delta table is a no-op.
        grid.apply_delta(&delta_with_styles(12, StyleTableUpdate::default()))
            .unwrap();
        assert_eq!(grid.styles().get(3), Some(third));

        // Overlapping delta overwrites the given id and keeps the others.
        let replacement = cell_style(StyleColor::Rgb(9, 9, 9), StyleColor::Default, StyleFlags::NONE);
        grid.apply_delta(&delta_with_styles(
            13,
            StyleTableUpdate { start_id: 2, entries: vec![replacement] },
        ))
        .unwrap();
        assert_eq!(grid.styles().get(1), Some(first));
        assert_eq!(grid.styles().get(2), Some(replacement));
        assert_eq!(grid.styles().get(3), Some(third));

        // Out-of-order gap: ids are written at their absolute position.
        let later = cell_style(StyleColor::Rgb(7, 7, 7), StyleColor::Default, StyleFlags::NONE);
        grid.apply_delta(&delta_with_styles(
            14,
            StyleTableUpdate { start_id: 5, entries: vec![later] },
        ))
        .unwrap();
        assert_eq!(grid.styles().get(4), None);
        assert_eq!(grid.styles().get(5), Some(later));
        assert_eq!(grid.styles().get(1), Some(first));

        // Snapshot with an empty table resets the mirrored table.
        let mut reset = snapshot_with_styles(vec![], 4, 1, StyleTableUpdate::default());
        reset.seq = 20;
        grid.apply_snapshot(&reset).unwrap();
        assert!(grid.styles().is_empty());
        assert_eq!(grid.styles().get(1), None);
        assert_eq!(grid.styles().len(), 0);
    }

    #[test]
    fn start_id_zero_is_treated_as_first_entry() {
        let entry = cell_style(StyleColor::Rgb(4, 5, 6), StyleColor::Default, StyleFlags::NONE);
        let mut table = StyleTable::new();
        table.apply_delta(&StyleTableUpdate { start_id: 0, entries: vec![entry] });
        assert_eq!(table.get(1), Some(entry));
        assert_eq!(table.len(), 1);
        assert!(!table.is_empty());
    }

    #[test]
    fn absurd_start_ids_are_ignored_instead_of_allocating() {
        let entry = cell_style(StyleColor::Rgb(1, 1, 1), StyleColor::Default, StyleFlags::NONE);
        let mut table = StyleTable::new();
        table.apply_delta(&StyleTableUpdate { start_id: u32::MAX, entries: vec![entry] });
        assert!(table.is_empty());
        assert_eq!(table.len(), 0);
        table.apply_delta(&StyleTableUpdate {
            start_id: MAX_STYLE_ID,
            entries: vec![entry, entry],
        });
        assert_eq!(table.get(MAX_STYLE_ID), Some(entry));
        assert_eq!(table.get(MAX_STYLE_ID + 1), None);
        assert_eq!(table.len(), MAX_STYLE_ID as usize);
    }

    #[test]
    fn inline_color_and_attribute_resolution() {
        let table = StyleTable::default();
        assert_eq!(table.resolve(0), ResolvedStyle::default());

        // fg code 2 -> ANSI 1 (red), bg code 5 -> ANSI 4 (blue),
        // flags = bold | italic | underline | dim | inverse | strikeout.
        let flags = StyleFlags::BOLD
            | StyleFlags::ITALIC
            | StyleFlags::UNDERLINE
            | StyleFlags::DIM
            | StyleFlags::INVERSE
            | StyleFlags::STRIKEOUT;
        let packed = 2u32 | (5u32 << 5) | ((flags.bits() as u32) << 10);
        let resolved = table.resolve(packed);
        assert_eq!(resolved.fg, StyleColor::Ansi(1));
        assert_eq!(resolved.bg, StyleColor::Ansi(4));
        assert_eq!(resolved.flags, flags);
        assert!(resolved.flags.has_underline());
        assert!(resolved.flags.contains(StyleFlags::BOLD));
        assert!(resolved.flags.contains(StyleFlags::ITALIC));
        assert!(resolved.flags.contains(StyleFlags::DIM));
        assert!(resolved.flags.contains(StyleFlags::INVERSE));
        assert!(resolved.flags.contains(StyleFlags::STRIKEOUT));
        assert!(!resolved.flags.contains(StyleFlags::HIDDEN));

        // Highest inline ANSI code 16 -> palette index 15 (bright white).
        assert_eq!(table.resolve(16).fg, StyleColor::Ansi(15));
        // Out-of-range inline color codes degrade to default.
        assert_eq!(table.resolve(17).fg, StyleColor::Default);
        assert_eq!(table.resolve(31 << 5).bg, StyleColor::Default);

        // Extended ids keep full ANSI / indexed / RGB colors and flags.
        let mut grid = TerminalGrid::new(4, 1);
        let entries = vec![
            cell_style(StyleColor::Rgb(10, 20, 30), StyleColor::Indexed(200), StyleFlags::DIM | StyleFlags::STRIKEOUT),
            cell_style(StyleColor::Ansi(15), StyleColor::Default, StyleFlags::INVERSE),
            cell_style(StyleColor::Indexed(196), StyleColor::Rgb(1, 2, 3), StyleFlags::ALL_UNDERLINES),
            cell_style(StyleColor::Default, StyleColor::Default, StyleFlags::HIDDEN),
        ];
        grid.apply_snapshot(&snapshot_with_styles(
            vec![],
            4,
            1,
            StyleTableUpdate { start_id: 1, entries },
        ))
        .unwrap();

        let r1 = grid.resolve_style(EXTENDED_STYLE_FLAG | 1);
        assert_eq!(
            r1,
            ResolvedStyle::new(
                StyleColor::Rgb(10, 20, 30),
                StyleColor::Indexed(200),
                StyleFlags::DIM | StyleFlags::STRIKEOUT
            )
        );
        let r2 = grid.resolve_style(EXTENDED_STYLE_FLAG | 2);
        assert_eq!(r2.fg, StyleColor::Ansi(15));
        assert_eq!(r2.bg, StyleColor::Default);
        assert!(r2.flags.contains(StyleFlags::INVERSE));
        let r3 = grid.resolve_style(EXTENDED_STYLE_FLAG | 3);
        assert_eq!(r3.fg, StyleColor::Indexed(196));
        assert_eq!(r3.bg, StyleColor::Rgb(1, 2, 3));
        assert!(r3.flags.has_underline());
        assert!(r3.flags.contains(StyleFlags::ALL_UNDERLINES));
        assert!(!r3.flags.contains(StyleFlags::UNDERLINE));
        let r4 = grid.resolve_style(EXTENDED_STYLE_FLAG | 4);
        assert!(r4.flags.contains(StyleFlags::HIDDEN));

        // Unknown extended id resolves to defaults instead of panicking.
        assert_eq!(grid.resolve_style(EXTENDED_STYLE_FLAG | 99), ResolvedStyle::default());
        assert_eq!(extended_style_id(EXTENDED_STYLE_FLAG | 7), Some(7));
        assert_eq!(extended_style_id(7), None);
        assert!(is_extended_style(EXTENDED_STYLE_FLAG | 7));
        assert!(!is_extended_style(7));
    }

    #[test]
    fn xterm_256_palette_entries() {
        assert_eq!(xterm_256_color(0), Rgb8 { r: 0, g: 0, b: 0 });
        assert_eq!(xterm_256_color(7), Rgb8 { r: 0xc0, g: 0xc0, b: 0xc0 });
        assert_eq!(xterm_256_color(9), Rgb8 { r: 0xff, g: 0, b: 0 });
        assert_eq!(xterm_256_color(15), Rgb8 { r: 0xff, g: 0xff, b: 0xff });
        assert_eq!(xterm_256_color(16), Rgb8 { r: 0, g: 0, b: 0 });
        assert_eq!(xterm_256_color(21), Rgb8 { r: 0, g: 0, b: 0xff });
        assert_eq!(xterm_256_color(196), Rgb8 { r: 0xff, g: 0, b: 0 });
        assert_eq!(xterm_256_color(231), Rgb8 { r: 0xff, g: 0xff, b: 0xff });
        assert_eq!(xterm_256_color(232), Rgb8 { r: 8, g: 8, b: 8 });
        assert_eq!(xterm_256_color(255), Rgb8 { r: 238, g: 238, b: 238 });
    }

    #[test]
    fn frame_spans_expose_resolved_styles() {
        let mut grid = TerminalGrid::new(8, 2);
        let ext = EXTENDED_STYLE_FLAG | 1;
        grid.apply_snapshot(&snapshot_with_styles(
            vec![LineDelta {
                row: 0,
                runs: vec![run(0, "hi", ext), run(2, "b", 2 << 5)],
            }],
            8,
            2,
            StyleTableUpdate {
                start_id: 1,
                entries: vec![cell_style(
                    StyleColor::Rgb(9, 8, 7),
                    StyleColor::Indexed(17),
                    StyleFlags::BOLD,
                )],
            },
        ))
        .unwrap();

        let frame = grid.frame();
        let ext_span = &frame.lines[0].spans[0];
        assert_eq!(ext_span.text, "hi");
        assert_eq!(ext_span.style, ext);
        assert_eq!(
            ext_span.resolved,
            ResolvedStyle::new(StyleColor::Rgb(9, 8, 7), StyleColor::Indexed(17), StyleFlags::BOLD)
        );
        let inline_span = &frame.lines[0].spans[1];
        assert_eq!(inline_span.text, "b");
        assert_eq!(inline_span.resolved.fg, StyleColor::Default);
        assert_eq!(inline_span.resolved.bg, StyleColor::Ansi(1));

        // Delta brings a new table entry in the same message that references it.
        let mut d = delta(
            11,
            vec![LineDelta { row: 1, runs: vec![run(0, "x", EXTENDED_STYLE_FLAG | 2)] }],
        );
        d.styles = StyleTableUpdate {
            start_id: 2,
            entries: vec![cell_style(StyleColor::Ansi(3), StyleColor::Default, StyleFlags::ITALIC)],
        };
        grid.apply_delta(&d).unwrap();
        let frame = grid.frame();
        let delta_span = &frame.lines[1].spans[0];
        assert_eq!(delta_span.text, "x");
        assert_eq!(
            delta_span.resolved,
            ResolvedStyle::new(StyleColor::Ansi(3), StyleColor::Default, StyleFlags::ITALIC)
        );
        // Earlier extended span still resolves after the table grew.
        assert_eq!(
            frame.lines[0].spans[0].resolved,
            ResolvedStyle::new(StyleColor::Rgb(9, 8, 7), StyleColor::Indexed(17), StyleFlags::BOLD)
        );
    }

    #[test]
    fn empty_style_tables_degrade_to_default_style() {
        let mut grid = TerminalGrid::new(4, 1);
        grid.apply_snapshot(&snapshot_with_styles(
            vec![LineDelta { row: 0, runs: vec![run(0, "ab", 2 | (3 << 5))] }],
            4,
            1,
            StyleTableUpdate::default(),
        ))
        .unwrap();
        assert!(grid.styles().is_empty());
        let frame = grid.frame();
        let span = &frame.lines[0].spans[0];
        assert_eq!(span.text, "ab");
        assert_eq!(span.resolved.fg, StyleColor::Ansi(1));
        assert_eq!(span.resolved.bg, StyleColor::Ansi(2));

        // Extended style ids with no table degrade to the default style.
        assert_eq!(resolve_style(EXTENDED_STYLE_FLAG | 1, grid.styles()), ResolvedStyle::default());
    }

    fn full_delta(seq: u64, rows: &[&str]) -> TerminalDelta {
        let lines = rows
            .iter()
            .enumerate()
            .map(|(row, text)| LineDelta {
                row: row as u16,
                runs: vec![run(0, text, 0)],
            })
            .collect();
        TerminalDelta {
            session_id: "s1".into(),
            seq,
            revision: 1,
            lines,
            cursor_row: 2,
            cursor_column: 0,
            modes: Default::default(),
            styles: Default::default(),
        }
    }

    fn row_texts(frame: &Frame) -> Vec<String> {
        frame.lines.iter().map(line_text_of).collect()
    }

    fn line_text_of(line: &DrawLine) -> String {
        line.spans.iter().map(|s| s.text.as_str()).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn scrollback_captures_lines_pushed_off_by_full_scroll_deltas() {
        let mut grid = TerminalGrid::new(4, 3);
        let mut snap = snapshot(vec![], 4, 3);
        snap.lines = vec![
            LineDelta { row: 0, runs: vec![run(0, "aaaa", 0)] },
            LineDelta { row: 1, runs: vec![run(0, "bbbb", 0)] },
            LineDelta { row: 2, runs: vec![run(0, "cccc", 0)] },
        ];
        grid.apply_snapshot(&snap).unwrap();
        assert_eq!(grid.history_len(), 0);

        // Scroll up by one line: rows shift up, a new row appears at the bottom.
        grid.apply_delta(&full_delta(11, &["bbbb", "cccc", "dddd"])).unwrap();
        assert_eq!(grid.history_len(), 1);
        assert_eq!(grid.scroll_offset(), 0);
        assert_eq!(row_texts(&grid.frame()), vec!["bbbb", "cccc", "dddd"]);

        // Scrolling back shows the captured line above the live viewport and hides the cursor.
        assert_eq!(grid.scroll_lines(1), 1);
        let frame = grid.frame();
        assert_eq!(row_texts(&frame), vec!["aaaa", "bbbb", "cccc"]);
        assert_eq!(frame.cursor_row, 3);

        // Partial updates (not covering the whole screen) never push history.
        grid.scroll_to_bottom();
        grid.apply_delta(&delta(
            12,
            vec![LineDelta { row: 1, runs: vec![run(0, "ZZZZ", 0)] }],
        ))
        .unwrap();
        assert_eq!(grid.history_len(), 1);

        // Scroll up by two lines at once captures two rows.
        grid.apply_delta(&full_delta(13, &["cccc", "eeee", "ffff"])).unwrap();
        // rows after: previous [bbbb, ZZZZ, cccc] -> new [cccc, eeee, ffff]:
        // old row 2 "cccc" moves to row 0 but old row 1 "ZZZZ" does not match, so k=1?
        // No shift matches (new row 0 == old row 2 is not a contiguous shift of all rows),
        // so nothing is captured for this non-linear change.
        assert_eq!(grid.history_len(), 1);

        // A clean two-line scroll captures both lines.
        let mut grid2 = TerminalGrid::new(4, 4);
        grid2
            .apply_snapshot(&TerminalSnapshot {
                session_id: "s1".into(),
                seq: 10,
                revision: 1,
                cols: 4,
                rows: 4,
                lines: vec![
                    LineDelta { row: 0, runs: vec![run(0, "1111", 0)] },
                    LineDelta { row: 1, runs: vec![run(0, "2222", 0)] },
                    LineDelta { row: 2, runs: vec![run(0, "3333", 0)] },
                    LineDelta { row: 3, runs: vec![run(0, "4444", 0)] },
                ],
                cursor_row: 3,
                cursor_column: 0,
                modes: Default::default(),
                styles: Default::default(),
            })
            .unwrap();
        grid2.apply_delta(&full_delta(11, &["3333", "4444", "5555", "6666"])).unwrap();
        assert_eq!(grid2.history_len(), 2);
        assert_eq!(grid2.scroll_lines(2), 2);
        assert_eq!(row_texts(&grid2.frame()), vec!["1111", "2222", "3333", "4444"]);
        assert_eq!(grid2.scroll_lines(10), 2); // clamped to history length
        // New scrolls while scrolled keep the viewed history anchored.
        grid2.apply_delta(&full_delta(12, &["4444", "5555", "6666", "7777"])).unwrap();
        assert_eq!(grid2.history_len(), 3);
        assert_eq!(grid2.scroll_offset(), 3);
        // Capacity trims oldest lines.
        grid2.set_max_history(2);
        assert_eq!(grid2.history_len(), 2);
        assert_eq!(grid2.scroll_offset(), 2);
        assert_eq!(row_texts(&grid2.frame()), vec!["2222", "3333", "4444", "5555"]);
        grid2.scroll_to_bottom();
        assert_eq!(grid2.scroll_offset(), 0);
        assert_eq!(row_texts(&grid2.frame()), vec!["4444", "5555", "6666", "7777"]);
    }

    #[test]
    fn scrollback_preserves_styles_of_scrolled_off_lines() {
        let mut grid = TerminalGrid::new(4, 2);
        grid.apply_snapshot(&snapshot_with_styles(
            vec![
                LineDelta { row: 0, runs: vec![run(0, "hi", EXTENDED_STYLE_FLAG | 1)] },
                LineDelta { row: 1, runs: vec![run(0, "ok", 0)] },
            ],
            4,
            2,
            StyleTableUpdate {
                start_id: 1,
                entries: vec![cell_style(
                    StyleColor::Ansi(2),
                    StyleColor::Default,
                    StyleFlags::BOLD,
                )],
            },
        ))
        .unwrap();
        grid.apply_delta(&delta(
            11,
            vec![
                LineDelta { row: 0, runs: vec![run(0, "ok", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "next", 0)] },
            ],
        ))
        .unwrap();
        assert_eq!(grid.history_len(), 1);
        grid.scroll_lines(1);
        let frame = grid.frame();
        let hist = &frame.lines[0];
        assert_eq!(hist.spans[0].text.trim_end(), "hi");
        assert_eq!(hist.spans[0].style, EXTENDED_STYLE_FLAG | 1);
        assert_eq!(hist.spans[0].resolved.fg, StyleColor::Ansi(2));
        assert!(hist.spans[0].resolved.flags.contains(StyleFlags::BOLD));
    }

    #[test]
    fn scrolled_frame_pages_beyond_viewport_rows_and_clamps() {
        let mut grid = TerminalGrid::new(8, 3);
        grid.apply_snapshot(&snapshot(
            vec![
                LineDelta { row: 0, runs: vec![run(0, "l000", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "l001", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "l002", 0)] },
            ],
            8,
            3,
        ))
        .unwrap();
        for step in 0..5u64 {
            let start = 1 + step as usize;
            let (a, b, c) = (
                format!("l{:03}", start),
                format!("l{:03}", start + 1),
                format!("l{:03}", start + 2),
            );
            grid.apply_delta(&full_delta(11 + step, &[&a, &b, &c])).unwrap();
        }
        assert_eq!(grid.history_len(), 5);
        assert_eq!(row_texts(&grid.frame()), vec!["l005", "l006", "l007"]);

        // One line back: newest history row + first two live rows.
        assert_eq!(grid.scroll_lines(1), 1);
        assert_eq!(row_texts(&grid.frame()), vec!["l004", "l005", "l006"]);

        // Beyond one viewport height the window keeps paging through history
        // (regression: it previously stayed pinned to the newest rows).
        assert_eq!(grid.scroll_lines(3), 4);
        assert_eq!(row_texts(&grid.frame()), vec!["l001", "l002", "l003"]);

        // Top clamp: large deltas cannot exceed the retained history.
        assert_eq!(grid.scroll_lines(99), 5);
        assert_eq!(grid.scroll_lines(1), 5);
        assert_eq!(row_texts(&grid.frame()), vec!["l000", "l001", "l002"]);

        // Bottom clamp and absolute setter clamp.
        assert_eq!(grid.scroll_lines(-99), 0);
        assert_eq!(row_texts(&grid.frame()), vec!["l005", "l006", "l007"]);
        assert_eq!(grid.set_scroll_offset(3), 3);
        assert_eq!(row_texts(&grid.frame()), vec!["l002", "l003", "l004"]);
        assert_eq!(grid.set_scroll_offset(usize::MAX), 5);
        assert_eq!(row_texts(&grid.frame()), vec!["l000", "l001", "l002"]);
        assert_eq!(grid.set_scroll_offset(0), 0);
        assert_eq!(row_texts(&grid.frame()), vec!["l005", "l006", "l007"]);
    }

    #[test]
    fn continuous_scroll_reaches_full_configured_history_capacity() {
        let mut grid = TerminalGrid::new(8, 4);
        grid.set_max_history(500);
        grid.apply_snapshot(&snapshot(
            (0..4)
                .map(|row| LineDelta {
                    row,
                    runs: vec![run(0, &format!("line-{row:03}"), 0)],
                })
                .collect(),
            8,
            4,
        ))
        .unwrap();
        for i in 4..304usize {
            let rows: Vec<String> = (i - 3..=i).map(|n| format!("line-{n:03}")).collect();
            let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
            grid.apply_delta(&full_delta(11 + (i - 4) as u64, &refs)).unwrap();
        }
        assert_eq!(grid.history_len(), 300, "all scrolled lines within capacity are kept");
        let history_len = grid.history_len();

        // Wheel/PageUp style repeated upward scrolling must keep moving until
        // the very top of the configured scrollback instead of stopping after
        // one viewport height.
        let mut steps = 0;
        loop {
            let before = grid.scroll_offset();
            let after = grid.scroll_lines(17);
            steps += 1;
            assert!(steps < 100, "scrolling failed to converge");
            if after == before {
                break;
            }
            assert!(after > before);
            let expected_first = format!("line-{:03}", history_len - after);
            assert_eq!(row_texts(&grid.frame())[0], expected_first);
        }
        assert_eq!(steps, ((history_len + 16) / 17) + 1);
        assert_eq!(grid.scroll_offset(), history_len);
        assert_eq!(
            row_texts(&grid.frame()),
            vec!["line-000", "line-001", "line-002", "line-003"]
        );

        // Mid-history window is arbitrary (not pinned to the newest rows).
        assert_eq!(grid.set_scroll_offset(150), 150);
        assert_eq!(
            row_texts(&grid.frame()),
            vec!["line-150", "line-151", "line-152", "line-153"]
        );
        // Bottom clamp restores live following.
        assert_eq!(grid.scroll_lines(-1000), 0);
        assert_eq!(grid.scroll_offset(), 0);
        assert_eq!(
            row_texts(&grid.frame()),
            vec!["line-300", "line-301", "line-302", "line-303"]
        );
    }

    #[test]
    fn clear_screen_local_clears_viewport_and_scrollback_without_blocking_deltas() {
        let mut grid = TerminalGrid::new(20, 3);
        let snap = snapshot(
            vec![
                LineDelta { row: 0, runs: vec![run(0, "aaaa", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "bbbb", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "cccc", 0)] },
            ],
            20,
            3,
        );
        grid.apply_snapshot(&snap).unwrap();
        // Create local scrollback via a full-screen scroll delta.
        grid.apply_delta(&delta(
            11,
            vec![
                LineDelta { row: 0, runs: vec![run(0, "bbbb", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "cccc", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "dddd", 0)] },
            ],
        ))
        .unwrap();
        assert!(grid.history_len() >= 1, "scrollback should be captured");
        let seq_before = grid.seq();
        grid.scroll_lines(1);
        grid.clear_screen_local();
        assert_eq!(grid.history_len(), 0);
        assert_eq!(grid.scroll_offset(), 0);
        assert_eq!(grid.seq(), seq_before, "local clear must not reset seq");
        let frame = grid.frame();
        assert!(frame.lines.iter().all(|line| line_text(line).trim().is_empty()), "{:?}", frame.lines);
        // Subsequent deltas still apply (same session/stream continues).
        grid.apply_delta(&delta(12, vec![LineDelta { row: 0, runs: vec![run(0, "after", 0)] }]))
            .unwrap();
        let frame = grid.frame();
        assert_eq!(line_text(&frame.lines[0]), "after");
    }

    #[test]
    fn seed_history_restores_scrollback_from_core_history_and_preserves_across_snapshot() {
        // Build a Core-style history response (oldest first, extended style).
        let history = TerminalHistory {
            session_id: "s".into(),
            seq: 7,
            revision: 0,
            cols: 20,
            lines: vec![
                LineDelta { row: 0, runs: vec![run(0, "oldest", 0)] },
                LineDelta {
                    row: 1,
                    runs: vec![run(0, "styled", EXTENDED_STYLE_FLAG | 1)],
                },
                LineDelta { row: 2, runs: vec![run(0, "newest", 0)] },
            ],
            styles: StyleTableUpdate {
                start_id: 1,
                entries: vec![CellStyle { fg: StyleColor::Ansi(2), bg: StyleColor::Default, flags: 0x01 }],
            },
            total_lines: 3,
            truncated: false,
        };
        let mut grid = TerminalGrid::new(20, 3);
        grid.set_max_history(10);
        assert_eq!(grid.seed_history(&history), 3);
        assert_eq!(grid.history_len(), 3);
        grid.scroll_lines(3);
        let frame = grid.frame();
        let texts: Vec<String> = frame.lines.iter().take(3).map(|l| line_text(l)).collect();
        assert_eq!(texts, vec!["oldest", "styled", "newest"]);
        assert_eq!(frame.lines[1].spans[0].resolved.fg, StyleColor::Ansi(2));

        // Snapshot replacement preserves local history (reconnect/resize).
        let mut live = TerminalGrid::new(20, 3);
        let snap = snapshot(
            vec![
                LineDelta { row: 0, runs: vec![run(0, "a", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "b", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "c", 0)] },
            ],
            20,
            3,
        );
        live.apply_snapshot(&snap).unwrap();
        live.apply_delta(&delta(
            11,
            vec![
                LineDelta { row: 0, runs: vec![run(0, "b", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "c", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "d", 0)] },
            ],
        ))
        .unwrap();
        assert!(live.history_len() >= 1);
        let carried = live.take_history();
        let mut next = TerminalGrid::new(20, 3);
        next.set_max_history(10);
        next.set_history(carried);
        assert!(next.history_len() >= 1);
        next.scroll_lines(1);
        let frame = next.frame();
        assert_eq!(line_text(&frame.lines[0]).trim_end(), "a");
    }

    #[test]
    fn prepend_history_keeps_core_rows_before_local_rows_and_trims_oldest() {
        let history_with = |rows: &[&str]| TerminalHistory {
            session_id: "s".into(),
            seq: 7,
            revision: 0,
            cols: 20,
            lines: rows
                .iter()
                .enumerate()
                .map(|(i, text)| LineDelta { row: i as u16, runs: vec![run(0, text, 0)] })
                .collect(),
            styles: StyleTableUpdate::default(),
            total_lines: rows.len(),
            truncated: false,
        };
        // Build a local grid (4 visible rows) with 2 locally captured rows.
        let mut live = TerminalGrid::new(20, 4);
        live.set_max_history(4);
        live.apply_snapshot(&snapshot(
            vec![
                LineDelta { row: 0, runs: vec![run(0, "l0", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "l1", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "l2", 0)] },
                LineDelta { row: 3, runs: vec![run(0, "l3", 0)] },
            ],
            20,
            4,
        ))
        .unwrap();
        live.apply_delta(&delta(
            11,
            vec![
                LineDelta { row: 0, runs: vec![run(0, "l1", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "l2", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "l3", 0)] },
                LineDelta { row: 3, runs: vec![run(0, "l4", 0)] },
            ],
        ))
        .unwrap();
        live.apply_delta(&delta(
            12,
            vec![
                LineDelta { row: 0, runs: vec![run(0, "l2", 0)] },
                LineDelta { row: 1, runs: vec![run(0, "l3", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "l4", 0)] },
                LineDelta { row: 3, runs: vec![run(0, "l5", 0)] },
            ],
        ))
        .unwrap();
        assert_eq!(live.history_len(), 2);

        let texts_of = |grid: &mut TerminalGrid, up: isize| -> Vec<String> {
            grid.scroll_lines(up);
            let frame = grid.frame();
            frame.lines.iter().take(up as usize).map(|l| line_text(l).trim_end().to_string()).collect()
        };

        // Core history ("c1", "c2") is older: prepend before local rows.
        assert_eq!(live.prepend_history(&history_with(&["c1", "c2"])), 2);
        assert_eq!(live.history_len(), 4);
        assert_eq!(texts_of(&mut live, 4), vec!["c1", "c2", "l0", "l1"]);

        // Capacity trims the oldest rows (Core rows dropped first).
        assert_eq!(live.prepend_history(&history_with(&["c0"])), 1);
        assert_eq!(live.history_len(), 4);
        assert_eq!(texts_of(&mut live, 4), vec!["c1", "c2", "l0", "l1"]);
    }

    #[test]
    fn scroll_capture_ignores_blank_overlap_repaint_and_keeps_blank_top_scroll() {
        let pad = |text: &str| format!("{text:<8}");
        let mut grid = TerminalGrid::new(8, 6);
        grid.apply_snapshot(&snapshot(
            vec![
                // Row 0 stays blank (as on a freshly cleared tall screen).
                LineDelta { row: 1, runs: vec![run(0, "prompt", 0)] },
                LineDelta { row: 2, runs: vec![run(0, "$", 0)] },
            ],
            8,
            6,
        ))
        .unwrap();

        // Full repaint while the top blank row and prompt stay put: the single
        // blank overlap row must not be mistaken for a 5-row scroll.
        let first = [
            pad(""),
            pad("prompt"),
            pad("$ help"),
            pad("GNU bash"),
            pad("These"),
            pad("Use"),
        ];
        let first_refs: Vec<&str> = first.iter().map(String::as_str).collect();
        grid.apply_delta(&full_delta(11, &first_refs)).unwrap();
        assert_eq!(grid.history_len(), 0, "blank overlap must not fake a scroll");

        // A real 1-line scroll that pushes the blank top row off is captured.
        let second = [
            pad("prompt"),
            pad("$ help"),
            pad("GNU bash"),
            pad("These"),
            pad("Use"),
            pad("Type"),
        ];
        let second_refs: Vec<&str> = second.iter().map(String::as_str).collect();
        grid.apply_delta(&full_delta(12, &second_refs)).unwrap();
        assert_eq!(grid.history_len(), 1);
        assert_eq!(grid.scroll_lines(1), 1);
        assert_eq!(row_texts(&grid.frame())[0], "");
        grid.scroll_to_bottom();
        assert_eq!(
            row_texts(&grid.frame()),
            vec!["prompt", "$ help", "GNU bash", "These", "Use", "Type"]
        );
    }
}
