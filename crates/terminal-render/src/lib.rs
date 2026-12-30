//! Pure data pipeline turning `rabby_protocol::TerminalDelta` / `TerminalSnapshot` into
//! visible-row draw spans. No GPU, font or GUI types.
//!
//! The pipeline also mirrors the per-session extended style table
//! (`rabby_protocol::StyleTableUpdate`) so each `DrawSpan` carries a decoded
//! [`ResolvedStyle`] (foreground/background colors and attribute flags).

use rabby_protocol::{
    GlyphRun, LineDelta, StyleTableUpdate, TerminalDelta, TerminalHistory, TerminalModes,
    TerminalSnapshot, TerminalSnapshotSlice,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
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
/// `start_id + i`. Gaps (ids never delivered) and unknown ids resolve to
/// [`ResolvedStyle::default`]. Storage is sparse (`BTreeMap`) so sparse or
/// high ids never allocate a dense slot range, and the live entry count is
/// bounded by [`MAX_STYLE_ENTRIES`] with oldest unprotected entries evicted
/// first (PERF-08).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleTable {
    entries: BTreeMap<u32, CellStyle>,
    max_id: u32,
    evicted: u64,
}

/// Upper bound on mirrored style ids; protects against malformed updates with
/// an absurd `start_id` triggering a huge allocation.
pub const MAX_STYLE_ID: u32 = 1 << 20;

/// Maximum stored extended style entries in one client-side table. Entries
/// still referenced by the visible grid are never evicted; older unreferenced
/// entries are dropped first and counted in [`StyleTable::evicted_entries`].
pub const MAX_STYLE_ENTRIES: usize = 16_384;

impl StyleTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the table with a snapshot's table. Snapshots carry the full
    /// table with `start_id == 1`; an empty update resets the table.
    pub fn apply_snapshot(&mut self, update: &StyleTableUpdate) {
        self.apply_snapshot_keeping(update, &HashSet::new());
    }

    /// Replace the table with a snapshot while protecting style ids that the
    /// snapshot's rows reference. Unreferenced overflow entries are evicted.
    pub fn apply_snapshot_keeping(&mut self, update: &StyleTableUpdate, protected: &HashSet<u32>) {
        self.entries.clear();
        self.max_id = 0;
        self.write_entries(update);
        self.enforce_limit(Some(protected));
    }

    /// Apply a delta's incremental table update. Empty `entries` means no
    /// change; overlapping ids are overwritten (idempotent) and older ids are
    /// kept so previously delivered runs stay resolvable.
    pub fn apply_delta(&mut self, update: &StyleTableUpdate) {
        self.apply_delta_keeping(update, &HashSet::new());
    }

    /// Apply a delta update while protecting style ids referenced by the grid.
    pub fn apply_delta_keeping(&mut self, update: &StyleTableUpdate, protected: &HashSet<u32>) {
        if update.entries.is_empty() {
            return;
        }
        self.write_entries(update);
        self.enforce_limit(Some(protected));
    }

    /// Number of entries evicted so far to enforce [`MAX_STYLE_ENTRIES`].
    pub fn evicted_entries(&self) -> u64 {
        self.evicted
    }

    /// Number of stored (non-gap) entries currently retained.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    fn enforce_limit(&mut self, protected: Option<&HashSet<u32>>) {
        let overflow = self.entries.len().saturating_sub(MAX_STYLE_ENTRIES);
        if overflow == 0 {
            return;
        }
        // BTreeMap keys are sorted by id: evict the oldest (smallest) entries
        // that are not referenced by the current grid.
        let victims: Vec<u32> = self
            .entries
            .keys()
            .copied()
            .filter(|id| !protected.is_some_and(|keep| keep.contains(id)))
            .take(overflow)
            .collect();
        for id in &victims {
            self.entries.remove(id);
        }
        self.evicted = self.evicted.saturating_add(victims.len() as u64);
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
            self.entries.insert(id, *style);
            self.max_id = self.max_id.max(id);
        }
    }

    /// Look up a 1-based style id.
    pub fn get(&self, id: u32) -> Option<CellStyle> {
        if id == 0 {
            return None;
        }
        self.entries.get(&id).copied()
    }

    /// Number of id slots ever assigned (highest id, gaps included).
    pub fn len(&self) -> usize {
        self.max_id as usize
    }

    /// True when no style has been stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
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
    /// Spans are reference-counted so unchanged lines can be shared across
    /// frames without copying their text (PERF-03).
    pub spans: Rc<[DrawSpan]>,
}

/// Estimated memory footprint of one draw line (descriptor, span slice and
/// owned span text buffers). Used to enforce the scrollback byte budget.
pub fn draw_line_bytes(line: &DrawLine) -> usize {
    let spans = line.spans.as_ref();
    let overhead = if spans.is_empty() {
        0
    } else {
        std::mem::size_of::<usize>() * 2
    };
    std::mem::size_of::<DrawLine>()
        + overhead
        + spans.len() * std::mem::size_of::<DrawSpan>()
        + spans.iter().map(|span| span.text.capacity()).sum::<usize>()
}

/// Renderable frame for the visible viewport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub seq: u64,
    pub revision: u64,
    pub cursor_row: u16,
    pub cursor_column: u16,
    /// Shared, immutable visible lines; `TerminalGrid::frame()` clones this
    /// handle (O(1)) and only rebuilds new slices when rows are damaged.
    pub lines: Rc<[DrawLine]>,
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
    /// Shared frame view matching `lines`/`versions`; invalidated only when a
    /// row is rebuilt so unchanged frames clone one `Rc`.
    frame_lines: Option<Rc<[DrawLine]>>,
    frames_built: u64,
    rows_rebuilt: u64,
    rows_reused: u64,
}

impl Default for FrameCache {
    fn default() -> Self {
        Self {
            versions: Vec::new(),
            lines: Vec::new(),
            frame_lines: None,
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
    history_bytes: usize,
    max_history: usize,
    max_history_bytes: usize,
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

    /// Per-session byte budget for locally retained scrollback, aligned with
    /// Core's `MAX_SCROLLBACK_BYTES` (12 MiB, docs/02 §5.6). The configured
    /// `terminal.scrollback_lines` still caps the line count, and the byte
    /// budget trims the oldest lines first when estimated draw-line memory
    /// would exceed this limit.
    pub const MAX_HISTORY_BYTES: usize = 12 * 1024 * 1024;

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
            history_bytes: 0,
            max_history: Self::DEFAULT_MAX_HISTORY,
            max_history_bytes: Self::MAX_HISTORY_BYTES,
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

    /// Set the local scrollback capacity (lines). Existing history is trimmed
    /// to the line cap and the per-session byte budget.
    pub fn set_max_history(&mut self, max_lines: usize) {
        self.max_history = max_lines.max(1);
        self.trim_history();
        self.history_offset = self.history_offset.min(self.history.len());
    }

    /// Lines captured in the local scrollback.
    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Estimated bytes retained in the local scrollback (line descriptors +
    /// span text; see `draw_line_bytes`).
    pub fn history_bytes(&self) -> usize {
        self.history_bytes
    }

    /// Take the local scrollback out of the grid (used when replacing the grid
    /// on a snapshot so history survives reconnect/resize).
    pub fn take_history(&mut self) -> Vec<DrawLine> {
        self.history_offset = 0;
        self.history_bytes = 0;
        self.history.drain(..).collect()
    }

    /// Drop the local scrollback immediately (used before replacing it with a
    /// Core history snapshot so old lines are freed before new ones allocate).
    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_bytes = 0;
        self.history_offset = 0;
    }

    /// Replace the local scrollback (trimmed to `max_history` and the byte
    /// budget), keeping the most recent lines.
    pub fn set_history(&mut self, lines: Vec<DrawLine>) {
        self.history = lines.into();
        self.history_bytes = self.history.iter().map(draw_line_bytes).sum();
        self.trim_history();
        self.history_offset = self.history_offset.min(self.history.len());
    }

    fn trim_history(&mut self) {
        while self.history.len() > self.max_history {
            if let Some(front) = self.history.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(draw_line_bytes(&front));
            }
        }
        // Keep at least the newest retained line even in a pathological case
        // where one line alone exceeds the budget; otherwise drop oldest lines
        // until the estimated footprint fits.
        while self.history.len() > 1 && self.history_bytes > self.max_history_bytes {
            if let Some(front) = self.history.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(draw_line_bytes(&front));
            }
        }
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
        let existing_bytes = self.history_bytes;
        let existing = std::mem::take(&mut self.history);
        let new_bytes: usize = lines.iter().map(draw_line_bytes).sum();
        let mut combined = std::collections::VecDeque::with_capacity(count + existing.len());
        combined.extend(lines);
        combined.extend(existing);
        self.history = combined;
        self.history_bytes = existing_bytes.saturating_add(new_bytes);
        self.trim_history();
        self.history_offset = self.history_offset.min(self.history.len());
        count
    }

    fn history_draw_lines(&self, history: &TerminalHistory) -> Vec<DrawLine> {
        let mut styles = StyleTable::new();
        let mut protected: HashSet<u32> = HashSet::new();
        for line in &history.lines {
            for run in &line.runs {
                if let Some(id) = extended_style_id(run.style) {
                    protected.insert(id);
                }
            }
        }
        styles.apply_snapshot_keeping(&history.styles, &protected);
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
                spans: build_spans(&slots[..end], &styles).into(),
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
        self.clear_history();
        self.version_counter = self.version_counter.wrapping_add(1);
        let counter = self.version_counter;
        self.row_versions.fill(counter);
        let mut cache = self.frame_cache.borrow_mut();
        cache.lines.clear();
        cache.versions.clear();
        cache.frame_lines = None;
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
        // Protect ids referenced by snapshot runs from compaction.
        let mut protected: HashSet<u32> = HashSet::new();
        for line in &snapshot.lines {
            for run in &line.runs {
                if let Some(id) = extended_style_id(run.style) {
                    protected.insert(id);
                }
            }
        }
        self.styles.apply_snapshot_keeping(&snapshot.styles, &protected);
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
        let protected = self.referenced_style_ids();
        self.styles.apply_delta_keeping(&delta.styles, &protected);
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
                        spans: build_spans(slots, &self.styles).into(),
                    });
                    cache.versions[row] = self.row_versions[row];
                }
                cache.frame_lines = None;
            } else {
                let mut dirty = false;
                for row in 0..rows {
                    if cache.versions[row] != self.row_versions[row] {
                        cache.lines[row] = DrawLine {
                            row: row as u16,
                            spans: build_spans(&self.cells[row], &self.styles).into(),
                        };
                        cache.versions[row] = self.row_versions[row];
                        cache.rows_rebuilt += 1;
                        dirty = true;
                    } else {
                        cache.rows_reused += 1;
                    }
                }
                if dirty {
                    cache.frame_lines = None;
                }
            }
            let lines = match &cache.frame_lines {
                Some(lines) => lines.clone(),
                None => {
                    let lines: Rc<[DrawLine]> = Rc::from(cache.lines.clone());
                    cache.frame_lines = Some(lines.clone());
                    lines
                }
            };
            return Frame {
                seq: self.seq,
                revision: self.revision,
                cursor_row: self.cursor_row,
                cursor_column: self.cursor_column,
                lines,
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
                spans: build_spans(slots, &self.styles).into(),
            });
        }
        Frame {
            seq: self.seq,
            revision: self.revision,
            // Out-of-range cursor hides it while viewing history.
            cursor_row: self.rows,
            cursor_column: self.cursor_column,
            lines: Rc::from(lines),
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
                spans: spans_from_signature(&trimmed, &self.styles).into(),
            };
            self.history_bytes = self.history_bytes.saturating_add(draw_line_bytes(&line));
            self.history.push_back(line);
        }
        self.trim_history();
        if self.history_offset > 0 {
            self.history_offset = (self.history_offset + k).min(self.history.len());
        }
    }

    fn clear(&mut self) {
        for row in &mut self.cells {
            row.fill(CellSlot::default());
        }
    }

    /// Extended style ids referenced by the current visible cells.
    fn referenced_style_ids(&self) -> HashSet<u32> {
        let mut ids = HashSet::new();
        for row in &self.cells {
            for slot in row {
                if let Some(id) = extended_style_id(slot.style) {
                    ids.insert(id);
                }
            }
        }
        ids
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
        while idx < sig.len() && sig[idx].1 == style {
            let ch = sig[idx].0;
            let width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1) as u16;
            if ch != ' ' || width > 0 {
                text.push(ch);
            }
            col = col.saturating_add(width.max(1));
            idx += 1;
        }
        out.push(DrawSpan {
            column: start_col,
            text,
            style,
            resolved: styles.resolve(style),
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
            col += 1;
        }
        spans.push(DrawSpan { column: start_col, text, style, resolved });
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
            spans: merge_spans(&line.spans).into(),
        })
        .collect()
}

#[cfg(test)]
mod render_perf_tests;
#[cfg(test)]
mod tests;
