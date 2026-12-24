//! `alacritty_terminal` + `vte` wrapper producing `dotterm_protocol::TerminalDelta` / `TerminalSnapshot`.
//!
//! The model owns one `Term` per session (actor-per-session ownership per `docs/02` §4.2)
//! and never touches PTYs, I/O or GPU.

pub mod style;

use std::sync::{Arc, Mutex};

use alacritty_terminal::{
    event::{Event, EventListener},
    grid::Dimensions,
    term::{point_to_viewport, Config, LineDamageBounds, Term, TermDamage},
    vte::ansi::Processor,
};
use dotterm_protocol::{GlyphRun, LineDelta, StyleTableUpdate, TerminalDelta, TerminalSnapshot};

pub use style::{pack_cell_style, CellStyle, StyleColor, StyleTable};

/// Default maximum scrollback history lines.
pub const DEFAULT_HISTORY_LINES: usize = 10_000;

/// Per-session scrollback memory budget (docs/11 §8: single session <= 16 MiB).
/// Requested line counts are capped so the alacritty grid cannot exceed it;
/// 12 MiB leaves headroom for row metadata and allocator overhead.
pub const MAX_SCROLLBACK_BYTES: usize = 12 * 1024 * 1024;

/// Effective scrollback line capacity for `(requested, columns)`.
pub fn effective_history_lines(requested: usize, cols: usize) -> usize {
    let cell_bytes = std::mem::size_of::<alacritty_terminal::term::cell::Cell>();
    let per_line = cols.max(2) * cell_bytes + 128;
    let budget_lines = (MAX_SCROLLBACK_BYTES / per_line.max(1)).max(100);
    requested.min(budget_lines)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalNotice {
    Title(String),
    ResetTitle,
    Bell,
    PtyWrite(String),
    Exit,
    ChildExit(i32),
}

#[derive(Debug, Clone, Default)]
struct NoticeCollector {
    notices: Arc<Mutex<Vec<TerminalNotice>>>,
}

impl EventListener for NoticeCollector {
    fn send_event(&self, event: Event) {
        let notice = match event {
            Event::Title(title) => Some(TerminalNotice::Title(title)),
            Event::ResetTitle => Some(TerminalNotice::ResetTitle),
            Event::Bell => Some(TerminalNotice::Bell),
            Event::PtyWrite(data) => Some(TerminalNotice::PtyWrite(data)),
            Event::Exit => Some(TerminalNotice::Exit),
            Event::ChildExit(code) => Some(TerminalNotice::ChildExit(code)),
            _ => None,
        };
        if let Some(notice) = notice {
            self.notices.lock().expect("notice lock poisoned").push(notice);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Size {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// A terminal grid model producing monotonic deltas and full snapshots.
pub struct Terminal {
    session_id: String,
    term: Term<NoticeCollector>,
    parser: Processor,
    notices: Arc<Mutex<Vec<TerminalNotice>>>,
    seq: u64,
    revision: u64,
    styles: StyleTable,
    /// Number of style table entries already delivered to clients.
    delivered_styles: usize,
    /// Effective scrollback capacity actually configured on the terminal.
    history_lines: usize,
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal")
            .field("session_id", &self.session_id)
            .field("cols", &self.cols())
            .field("rows", &self.rows())
            .field("seq", &self.seq)
            .field("revision", &self.revision)
            .finish()
    }
}

impl Terminal {
    pub fn new(session_id: impl Into<String>, cols: u16, rows: u16) -> Self {
        Self::with_history(session_id, cols, rows, DEFAULT_HISTORY_LINES)
    }

    pub fn with_history(
        session_id: impl Into<String>,
        cols: u16,
        rows: u16,
        history_lines: usize,
    ) -> Self {
        let cols = cols.max(2) as usize;
        let rows = rows.max(1) as usize;
        let history_lines = effective_history_lines(history_lines, cols);
        let config = Config { scrolling_history: history_lines, ..Config::default() };
        let notices = Arc::new(Mutex::new(Vec::new()));
        let term = Term::new(
            config,
            &Size { columns: cols, screen_lines: rows },
            NoticeCollector { notices: Arc::clone(&notices) },
        );
        Self {
            session_id: session_id.into(),
            term,
            parser: Processor::new(),
            notices,
            seq: 0,
            revision: 0,
            styles: StyleTable::default(),
            delivered_styles: 0,
            history_lines,
        }
    }

    /// Effective scrollback capacity (after the per-session memory budget cap).
    pub fn history_lines(&self) -> usize {
        self.history_lines
    }

    /// Feed raw PTY bytes into the ANSI parser and update the grid.
    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.parser.advance(&mut self.term, byte);
        }
    }

    /// Resize the grid to `cols` x `rows`. Marks the whole viewport damaged.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.term.resize(Size { columns: cols.max(2) as usize, screen_lines: rows.max(1) as usize });
    }

    /// Scroll the viewport through scrollback history (`+` = up, `-` = down).
    pub fn scroll_display(&mut self, lines: isize) {
        if lines != 0 {
            self.term.scroll_display(alacritty_terminal::grid::Scroll::Delta(lines as i32));
        }
    }

    /// Consume accumulated grid damage and emit a `TerminalDelta` with a new `seq`.
    /// Returns `None` when neither the grid nor the cursor changed.
    pub fn delta(&mut self) -> Option<TerminalDelta> {
        let damage = self.term.damage();
        let lines = match damage {
            TermDamage::Full => self.visible_lines(0..self.rows() as usize),
            TermDamage::Partial(iter) => {
                let bounds: Vec<LineDamageBounds> = iter.collect();
                if bounds.is_empty() {
                    self.term.reset_damage();
                    return None;
                }
                bounds
                    .into_iter()
                    .flat_map(|b| self.damaged_line(b))
                    .collect()
            }
        };
        self.term.reset_damage();
        self.seq += 1;
        let (cursor_row, cursor_column) = self.cursor();
        let styles = self.take_style_update();
        Some(TerminalDelta {
            session_id: self.session_id.clone(),
            seq: self.seq,
            revision: self.revision,
            lines,
            cursor_row,
            cursor_column,
            styles,
        })
    }

    /// Full visible grid including its current `seq` for atomic snapshot/delta resume.
    pub fn snapshot(&mut self) -> TerminalSnapshot {
        self.seq += 1;
        let (cursor_row, cursor_column) = self.cursor();
        let lines = self.visible_lines(0..self.rows() as usize);
        let styles = self.full_style_update();
        TerminalSnapshot {
            session_id: self.session_id.clone(),
            seq: self.seq,
            revision: self.revision,
            cols: self.cols(),
            rows: self.rows(),
            lines,
            cursor_row,
            cursor_column,
            styles,
        }
    }

    /// Extended styles interned since the last delta.
    fn take_style_update(&mut self) -> StyleTableUpdate {
        let start = self.delivered_styles.min(self.styles.len());
        let entries: Vec<CellStyle> = self
            .styles
            .entries()
            .skip(start)
            .map(|(_, style)| style)
            .collect();
        self.delivered_styles = self.styles.len();
        if entries.is_empty() {
            StyleTableUpdate::default()
        } else {
            StyleTableUpdate {
                start_id: start as u32 + 1,
                entries,
            }
        }
    }

    /// Full style table for a snapshot (resets incremental delivery cursor).
    fn full_style_update(&mut self) -> StyleTableUpdate {
        let entries: Vec<CellStyle> = self.styles.entries().map(|(_, style)| style).collect();
        self.delivered_styles = self.styles.len();
        if entries.is_empty() {
            StyleTableUpdate::default()
        } else {
            StyleTableUpdate {
                start_id: 1,
                entries,
            }
        }
    }

    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn set_revision(&mut self, revision: u64) {
        self.revision = revision;
    }

    pub fn cols(&self) -> u16 {
        self.term.columns().min(u16::MAX as usize) as u16
    }

    pub fn rows(&self) -> u16 {
        self.term.screen_lines().min(u16::MAX as usize) as u16
    }

    /// Viewport-relative cursor position `(row, column)`.
    pub fn cursor(&self) -> (u16, u16) {
        let offset = self.term.grid().display_offset();
        match point_to_viewport(offset, self.term.grid().cursor.point) {
            Some(point) => (
                point.line.min(u16::MAX as usize) as u16,
                point.column.0.min(u16::MAX as usize) as u16,
            ),
            None => (0, 0),
        }
    }

    pub fn style_table(&self) -> &StyleTable {
        &self.styles
    }

    /// Drain OSC title / bell / exit notices captured while feeding bytes.
    pub fn drain_notices(&self) -> Vec<TerminalNotice> {
        std::mem::take(&mut *self.notices.lock().expect("notice lock poisoned"))
    }

    fn visible_lines(&mut self, rows: std::ops::Range<usize>) -> Vec<LineDelta> {
        let cols = self.cols() as usize;
        rows.map(|row| LineDelta {
            row: row.min(u16::MAX as usize) as u16,
            runs: self.runs_for_row(row, 0, cols),
        })
        .collect()
    }

    fn damaged_line(&mut self, bounds: LineDamageBounds) -> Option<LineDelta> {
        let cols = self.cols() as usize;
        if bounds.line >= self.rows() as usize || bounds.left > bounds.right {
            return None;
        }
        let right = bounds.right.min(cols.saturating_sub(1));
        Some(LineDelta {
            row: bounds.line.min(u16::MAX as usize) as u16,
            runs: self.runs_for_row(bounds.line, bounds.left.min(cols), right + 1),
        })
    }

    /// Merge consecutive cells with identical packed styles into [`GlyphRun`]s.
    /// Wide-character spacer cells are skipped; combining characters are appended to their base.
    fn runs_for_row(&mut self, row: usize, from_col: usize, to_col: usize) -> Vec<GlyphRun> {
        use alacritty_terminal::index::{Column, Point};
        use alacritty_terminal::term::cell::Flags;
        use alacritty_terminal::term::viewport_to_point;

        let offset = self.term.grid().display_offset();
        let line = viewport_to_point(offset, Point::new(row, Column(0))).line;
        let cols = self.cols() as usize;
        let mut runs: Vec<GlyphRun> = Vec::new();
        let mut col = from_col.min(cols);

        while col < to_col.min(cols) {
            let cell = &self.term.grid()[line][Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                col += 1;
                continue;
            }
            let style = pack_cell_style(cell, &mut self.styles);
            let mut text = String::new();
            text.push(cell.c);
            if let Some(zerowidth) = cell.zerowidth() {
                text.extend(zerowidth.iter());
            }

            let start_col = col as u16;
            col += 1;
            while col < to_col.min(cols) {
                let next = &self.term.grid()[line][Column(col)];
                if next.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    col += 1;
                    continue;
                }
                let next_style = pack_cell_style(next, &mut self.styles);
                if next_style != style {
                    break;
                }
                text.push(next.c);
                if let Some(zerowidth) = next.zerowidth() {
                    text.extend(zerowidth.iter());
                }
                col += 1;
            }
            runs.push(GlyphRun { column: start_col, text, style });
        }
        runs
    }
}

/// Helper to concatenate all glyph runs of a line (ignoring gap columns).
/// Trailing blank cells are trimmed for convenient text inspection.
pub fn line_text(line: &LineDelta) -> String {
    let text: String = line.runs.iter().map(|r| r.text.as_str()).collect();
    text.trim_end_matches(' ').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(t: &mut Terminal) -> Vec<String> {
        t.snapshot().lines.iter().map(line_text).collect()
    }

    #[test]
    fn plain_text_and_monotonic_seq() {
        let mut t = Terminal::new("s1", 20, 4);
        let d1 = t.delta().expect("initial full damage");
        assert_eq!(d1.seq, 1);
        assert_eq!(d1.session_id, "s1");
        assert_eq!(d1.cursor_row, 0);
        assert_eq!(d1.cursor_column, 0);

        t.feed(b"hello world");
        let d2 = t.delta().unwrap();
        assert_eq!(d2.seq, 2);
        assert_eq!(d2.lines.len(), 1);
        assert_eq!(d2.lines[0].row, 0);
        assert_eq!(d2.lines[0].runs.len(), 1); // consecutive same-style cells merged
        assert_eq!(d2.lines[0].runs[0].column, 0);
        assert_eq!(line_text(&d2.lines[0]), "hello world");
        assert_eq!(d2.cursor_column, 11);

        let snap = t.snapshot();
        assert_eq!(snap.seq, 3);
        assert_eq!(snap.cols, 20);
        assert_eq!(snap.rows, 4);
        assert_eq!(render(&mut t)[0], "hello world");
    }

    #[test]
    fn wide_cjk_characters_occupy_two_cells() {
        let mut t = Terminal::new("s1", 10, 2);
        t.feed("中文abc".as_bytes());
        let snap = t.snapshot();
        assert_eq!(line_text(&snap.lines[0]), "中文abc");
        // "中"=2 cells, "文"=2 cells, "a","b","c"=3 cells -> column 7.
        assert_eq!(snap.cursor_column, 7);
        assert_eq!(snap.lines[0].runs.len(), 1);
    }

    #[test]
    fn sgr_colors_split_runs() {
        let mut t = Terminal::new("s1", 20, 2);
        t.feed(b"\x1b[31mred\x1b[32mgreen\x1b[0mplain");
        let snap = t.snapshot();
        let runs = &snap.lines[0].runs;
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].text, "red");
        assert_eq!(runs[1].text, "green");
        assert_eq!(runs[2].text.trim_end_matches(' '), "plain");
        assert_ne!(runs[0].style, runs[1].style);
        assert_ne!(runs[1].style, runs[2].style);
        assert_eq!(runs[0].column, 0);
        assert_eq!(runs[1].column, 3);
        assert_eq!(runs[2].column, 8);
    }

    #[test]
    fn clear_screen_and_cursor_move() {
        let mut t = Terminal::new("s1", 20, 3);
        t.feed(b"\x1b[2;1Hfirst\x1b[3;1Hsecond");
        assert_eq!(line_text(&t.snapshot().lines[1]), "first");
        assert_eq!(line_text(&t.snapshot().lines[2]), "second");
        assert_eq!(t.cursor(), (2, 6));

        t.feed(b"\x1b[2J\x1b[H");
        let snap = t.snapshot();
        assert_eq!(render(&mut t), vec!["", "", ""]);
        assert_eq!((snap.cursor_row, snap.cursor_column), (0, 0));
    }

    #[test]
    fn resize_reflows_and_damages() {
        let mut t = Terminal::new("s1", 10, 2);
        t.feed(b"abcdefghij");
        t.resize(5, 5);
        let snap = t.snapshot();
        assert_eq!((snap.cols, snap.rows), (5, 5));
        assert_eq!(line_text(&snap.lines[0]), "fghij");
        assert_eq!(snap.lines.len(), 5);
    }

    #[test]
    fn scrollback_uses_viewport_relative_lines() {
        let mut t = Terminal::new("s1", 10, 2);
        t.feed(b"line1\r\nline2\r\nline3\r\nline4");
        let bottom = t.snapshot();
        assert_eq!(line_text(&bottom.lines[0]), "line3");
        assert_eq!(line_text(&bottom.lines[1]), "line4");

        t.scroll_display(2);
        let scrolled = t.snapshot();
        assert_eq!(line_text(&scrolled.lines[0]), "line1");
        assert_eq!(line_text(&scrolled.lines[1]), "line2");
        assert_eq!(scrolled.cursor_row, 3); // cursor is below the visible viewport
    }

    #[test]
    fn vim_tmux_sequences_do_not_panic() {
        let mut t = Terminal::new("s1", 80, 24);
        let fixtures: &[&[u8]] = &[
            // Alternate screen + smcup/rmcup + clear + status line (vim/tmux)
            b"\x1b[?1049h\x1b[2J\x1b[H\x1b[7mVIM -- INSERT --\x1b[0m\x1b[24;1H",
            b"\x1b[?25l\x1b[1;1H\x1b[0K\x1b[1;80H\x1b[?25h",
            // tmux pane borders, SGR 38;5;256 & 38;2;truecolor, OSC title
            b"\x1b]0;tmux: 0:bash\x07\x1b[38;5;208m3048\x1b[38;2;10;20;30mRGB\x1b[0m",
            // bracketing, SGR mouse, DECCKM, report
            b"\x1b[?2004h\x1b[?1006h\x1b[?1h\x1b[?1000h",
            // UTF-8 + combining + emoji + scroll region
            b"\x1b[1;10r\x1b[1;1He\xcc\x81\xe4\xb8\xad\xf0\x9f\x9a\x80\x1b[r",
            // Reverse index, insert/delete lines, tab
            b"\x1bM\x1b[2L\x1b[1P\x1b[4I\x1b[?1049l",
        ];
        for bytes in fixtures {
            t.feed(bytes);
            let _ = t.delta();
        }
        let snap = t.snapshot();
        assert_eq!((snap.cols, snap.rows), (80, 24));
        assert!(snap.lines.len() == 24);
        assert!(t.drain_notices().iter().any(|n| matches!(n, TerminalNotice::Title(_))));
        assert!(!t.style_table().is_empty());
    }

    #[test]
    fn osc_title_and_bell_notices() {
        let mut t = Terminal::new("s1", 40, 10);
        t.feed(b"\x1b]0;my-title\x07\x07");
        let notices = t.drain_notices();
        assert!(notices.contains(&TerminalNotice::Title("my-title".into())));
        assert!(notices.contains(&TerminalNotice::Bell));
    }

    #[test]
    fn delta_only_carries_damaged_rows_and_columns() {
        let mut t = Terminal::new("s1", 12, 5);
        t.feed(b"row0\r\nrow1\r\nrow2\r\nrow3\r\nrow4");
        let initial = t.delta().unwrap();
        assert!(!initial.lines.is_empty());
        // Change two characters in row 2 only.
        t.feed(b"\x1b[3;1HZZ");
        let d = t.delta().unwrap();
        assert_eq!(d.seq, initial.seq + 1);
        assert!(d.lines.len() <= 2, "only damaged rows/columns should be sent, got {:?}", d.lines);
        let row2 = d.lines.iter().find(|l| l.row == 2).expect("row 2 damaged");
        assert!(row2.runs.iter().any(|r| r.text.contains("ZZ")), "{row2:?}");
        assert!(!d.lines.iter().any(|l| l.row == 0), "untouched row 0 must not be sent");
    }

    #[test]
    fn snapshot_is_visible_viewport_only_even_with_long_scrollback() {
        let mut t = Terminal::with_history("s1", 20, 4, 500);
        for i in 0..300 {
            t.feed(format!("line-{i}\r\n").as_bytes());
        }
        t.feed(b"tail-line");
        let snap = t.snapshot();
        assert_eq!(snap.rows, 4);
        assert_eq!(snap.lines.len(), 4, "snapshot must not include scrollback history");
        let text: Vec<String> = snap.lines.iter().map(line_text).collect();
        assert!(text.iter().any(|l| l.contains("tail-line")), "{text:?}");
        assert!(!text.iter().any(|l| l.contains("line-0")), "old scrollback must not be sent");
    }

    #[test]
    fn extended_styles_are_delivered_incrementally_and_in_snapshots() {
        let mut t = Terminal::new("s1", 20, 2);
        t.feed(b"\x1b[38;2;1;2;3mA");
        let d1 = t.delta().unwrap();
        assert_eq!(d1.styles.start_id, 1);
        assert_eq!(d1.styles.entries.len(), 1);
        assert_eq!(d1.styles.entries[0].fg, StyleColor::Rgb(1, 2, 3));

        t.feed(b"\x1b[38;2;4;5;6mB");
        let d2 = t.delta().unwrap();
        assert_eq!(d2.styles.start_id, 2);
        assert_eq!(d2.styles.entries.len(), 1);
        assert_eq!(d2.styles.entries[0].fg, StyleColor::Rgb(4, 5, 6));

        let snap = t.snapshot();
        assert_eq!(snap.styles.start_id, 1);
        assert_eq!(snap.styles.entries.len(), 2);
        assert_eq!(snap.styles.entries[0].fg, StyleColor::Rgb(1, 2, 3));
        assert_eq!(snap.styles.entries[1].fg, StyleColor::Rgb(4, 5, 6));

        t.feed(b"\x1b[38;2;7;8;9mC");
        let d3 = t.delta().unwrap();
        assert_eq!(d3.styles.start_id, 3);
        assert_eq!(d3.styles.entries.len(), 1);
        assert_eq!(d3.styles.entries[0].fg, StyleColor::Rgb(7, 8, 9));
    }

    fn process_rss_mib() -> f64 {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
            };
            use windows_sys::Win32::System::Threading::GetCurrentProcess;
            let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
            counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let ok = unsafe {
                GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb)
            };
            if ok != 0 {
                return counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
            }
            0.0
        }
        #[cfg(target_os = "linux")]
        {
            let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
            let pages: f64 = statm
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);
            pages * 4096.0 / (1024.0 * 1024.0)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            0.0
        }
    }

    /// Bounded scrollback memory: 1M lines of continuous output must not grow
    /// RSS past the configured history cap (docs/11 §8: <= 16 MiB).
    #[test]
    #[ignore = "perf acceptance; run scripts/perf/run-ipc-p0.sh"]
    fn perf_scrollback_memory_1m_lines_bounded() {
        let cols = 80u16;
        let rows = 24u16;
        // Default profile `terminal.scrollback_lines` is 10000.
        let history = 10_000usize;
        let rss_before_terminal = process_rss_mib();
        let mut terminal = Terminal::with_history("perf", cols, rows, history);
        let block: String = (0..1000)
            .map(|i| format!("perf-line-{i:07}-abcdefghijklmnopqrstuvwxyz0123456789\r\n"))
            .collect();
        // Warm up 200k lines so allocator/scrollback reach steady state.
        for _ in 0..200 {
            terminal.feed(block.as_bytes());
        }
        let _ = terminal.delta();
        let rss_warm = process_rss_mib();
        let started = std::time::Instant::now();
        // 800k more lines -> 1M total.
        for _ in 0..800 {
            terminal.feed(block.as_bytes());
        }
        let _ = terminal.delta();
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let rss_end = process_rss_mib();
        let growth = (rss_end - rss_warm).max(0.0);
        let session_mem = (rss_end - rss_before_terminal).max(0.0);
        let snap = terminal.snapshot();
        assert_eq!(snap.rows, rows);
        assert_eq!(snap.lines.len(), rows as usize, "snapshot stays viewport-only");
        let text: Vec<String> = snap.lines.iter().map(line_text).collect();
        assert!(text.iter().any(|l| l.contains("perf-line-0000999")), "{text:?}");
        println!(
            "PERF scrollback_1m: rss_warm={rss_warm:.1}MiB rss_end={rss_end:.1}MiB growth={growth:.1}MiB session_mem={session_mem:.1}MiB history_requested={history} history_effective={} feed_800k_ms={elapsed_ms:.1} snapshot_lines={}",
            terminal.history_lines(),
            snap.lines.len()
        );
        assert!(
            growth <= 16.0,
            "scrollback RSS grew {growth:.1} MiB for 800k additional lines (cap {history}, target <= 16 MiB)"
        );
        assert!(
            session_mem <= 16.0,
            "one session with {history} history lines used {session_mem:.1} MiB (target <= 16 MiB)"
        );
    }

    #[test]
    fn history_capacity_is_capped_by_memory_budget() {
        let small = Terminal::with_history("s", 80, 24, 2_000);
        assert_eq!(small.history_lines(), 2_000, "below budget keeps requested cap");
        let default = Terminal::with_history("s", 80, 24, DEFAULT_HISTORY_LINES);
        assert!(
            default.history_lines() < DEFAULT_HISTORY_LINES,
            "80x24 default request is capped to fit 16 MiB, got {}",
            default.history_lines()
        );
        assert!(default.history_lines() >= 4_000, "cap should still keep substantial history");
        // Narrow terminals can keep the full requested lines.
        let narrow = Terminal::with_history("s", 20, 4, 2_000);
        assert_eq!(narrow.history_lines(), 2_000);
    }
}
