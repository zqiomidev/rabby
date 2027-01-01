//! Focused PERF-03/06/08 rendering tests split from tests.rs to respect the
//! 1200-line file guard.

use super::*;
use rabby_protocol::{GlyphRun, LineDelta, TerminalDelta, TerminalSnapshot};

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
        history_len: 0,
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

fn row_texts(frame: &Frame) -> Vec<String> {
    frame.lines.iter().map(line_text_of).collect()
}

fn line_text_of(line: &DrawLine) -> String {
    line.spans.iter().map(|s| s.text.as_str()).collect::<String>().trim_end().to_string()
}

#[test]
fn frame_shares_unchanged_lines_and_spans_without_deep_copy() {
    let mut grid = TerminalGrid::new(8, 3);
    grid.apply_snapshot(&snapshot(
        vec![
            LineDelta { row: 0, runs: vec![run(0, "aaaa", 0)] },
            LineDelta { row: 1, runs: vec![run(0, "bbbb", 0)] },
            LineDelta { row: 2, runs: vec![run(0, "cccc", 0)] },
        ],
        8,
        3,
    ))
    .unwrap();

    // Identical frames share the same line slice allocation (O(1) clone).
    let first = grid.frame();
    let second = grid.frame();
    assert!(Rc::ptr_eq(&first.lines, &second.lines), "clean frame reuses shared lines");
    let before_dirty = grid.frame_build_stats();

    // Dirtying one row rebuilds only that row; untouched rows keep their
    // reference-counted span allocation.
    grid.apply_delta(&delta(11, vec![LineDelta { row: 1, runs: vec![run(0, "ZZ", 0)] }]))
        .unwrap();
    let third = grid.frame();
    assert!(!Rc::ptr_eq(&first.lines, &third.lines), "dirty frame gets a new line slice");
    assert!(Rc::ptr_eq(&first.lines[0].spans, &third.lines[0].spans));
    assert!(Rc::ptr_eq(&first.lines[2].spans, &third.lines[2].spans));
    assert!(!Rc::ptr_eq(&first.lines[1].spans, &third.lines[1].spans));
    assert_eq!(row_texts(&third), vec!["aaaa", "ZZbb", "cccc"]);
    let build = grid.frame_build_stats();
    assert_eq!(build.rows_rebuilt, 4, "3 initial rows + 1 damaged row");
    assert_eq!(
        build.rows_reused - before_dirty.rows_reused,
        2,
        "two clean rows reused on the dirty frame"
    );

    // Cursor-only updates reuse the exact shared lines handle.
    let mut cursor_only = delta(12, Vec::new());
    cursor_only.cursor_row = 2;
    grid.apply_delta(&cursor_only).unwrap();
    let fourth = grid.frame();
    assert!(Rc::ptr_eq(&third.lines, &fourth.lines), "cursor-only frame shares lines");
    assert_eq!(third.cursor_row, 0);
    assert_eq!(fourth.cursor_row, 2);
}

#[test]
fn style_table_is_sparse_and_bounded_keeping_protected_ids() {
    let style = |i: usize| {
        cell_style(
            StyleColor::Rgb(i as u8, (i >> 8) as u8, 17),
            StyleColor::Default,
            StyleFlags::NONE,
        )
    };
    // Sparse high id stores one entry (no dense slot range allocation).
    let mut sparse = StyleTable::new();
    let high = MAX_STYLE_ID / 2;
    sparse.apply_delta(&StyleTableUpdate { start_id: high, entries: vec![style(0)] });
    assert_eq!(sparse.entry_count(), 1);
    assert_eq!(sparse.get(high), Some(style(0)));
    assert_eq!(sparse.len(), high as usize);

    // Without protected ids the oldest entries are evicted at the cap.
    let count = MAX_STYLE_ENTRIES + 3;
    let entries: Vec<CellStyle> = (0..count).map(style).collect();
    let mut table = StyleTable::new();
    table.apply_delta(&StyleTableUpdate { start_id: 1, entries: entries.clone() });
    assert_eq!(table.entry_count(), MAX_STYLE_ENTRIES);
    assert_eq!(table.evicted_entries(), 3);
    assert_eq!(table.get(1), None);
    assert_eq!(table.get(3), None);
    assert_eq!(table.get(4), Some(entries[3]));
    assert_eq!(table.get(count as u32), Some(entries[count - 1]));

    // Protected ids (currently referenced by the grid) survive compaction;
    // the next-oldest unprotected entries are evicted instead.
    let protected: std::collections::HashSet<u32> = [1u32].into_iter().collect();
    let mut table = StyleTable::new();
    table.apply_delta_keeping(
        &StyleTableUpdate { start_id: 1, entries },
        &protected,
    );
    assert_eq!(table.entry_count(), MAX_STYLE_ENTRIES);
    assert_eq!(table.evicted_entries(), 3);
    assert_eq!(table.get(1), Some(style(0)));
    assert_eq!(table.get(2), None);
    assert_eq!(table.get(4), None);
    assert_eq!(table.get(5), Some(style(4)));
}

#[test]
fn grid_style_compaction_preserves_styles_referenced_by_visible_cells() {
    let mut grid = TerminalGrid::new(4, 1);
    let ext = |id: u32| EXTENDED_STYLE_FLAG | id;
    grid.apply_snapshot(&snapshot_with_styles(
        vec![LineDelta { row: 0, runs: vec![run(0, "hi", ext(1))] }],
        4,
        1,
        StyleTableUpdate { start_id: 1, entries: vec![style_for(0)] },
    ))
    .unwrap();
    // Overflow the table with fresh ids; visible style id 1 must remain.
    let count = MAX_STYLE_ENTRIES + 2;
    let entries: Vec<CellStyle> = (1..=count).map(style_for).collect();
    grid.apply_delta(&delta_with_styles(
        11,
        StyleTableUpdate { start_id: 2, entries },
    ))
    .unwrap();
    assert_eq!(grid.styles().get(1), Some(style_for(0)));
    assert!(grid.styles().evicted_entries() >= 2);
    let frame = grid.frame();
    assert_eq!(frame.lines[0].spans[0].style, ext(1));
    assert_eq!(frame.lines[0].spans[0].resolved.fg, StyleColor::Rgb(0, 0, 17));
}

fn style_for(i: usize) -> CellStyle {
    cell_style(
        StyleColor::Rgb(i as u8, (i >> 8) as u8, 17),
        StyleColor::Default,
        StyleFlags::NONE,
    )
}

fn history_line(row: u16, text: &str) -> DrawLine {
    DrawLine {
        row,
        spans: vec![DrawSpan {
            column: 0,
            text: text.to_string(),
            style: 0,
            resolved: ResolvedStyle::default(),
        }]
        .into(),
    }
}

#[test]
fn scrollback_byte_budget_evicts_oldest_lines_before_line_cap() {
    assert_eq!(TerminalGrid::MAX_HISTORY_BYTES, 12 * 1024 * 1024);
    let mut grid = TerminalGrid::new(4, 3);
    grid.set_max_history(10_000);
    // Tighten the per-grid budget to make eviction deterministic in a test.
    let one = history_line(0, &"x".repeat(120));
    let per_line = draw_line_bytes(&one);
    assert!(per_line > 120);
    grid.max_history_bytes = per_line * 3 + per_line / 2;

    let lines: Vec<DrawLine> = (0..5)
        .map(|i| history_line(i, &format!("line-{i}-{}", "x".repeat(100))))
        .collect();
    grid.set_history(lines);
    assert_eq!(grid.history_len(), 3, "oldest lines trimmed to fit byte budget");
    assert!(grid.history_bytes() <= grid.max_history_bytes);
    assert_eq!(grid.history_bytes(), grid.history.iter().map(draw_line_bytes).sum::<usize>());
    // The newest lines are retained in order.
    grid.scroll_to_bottom();
    assert_eq!(grid.set_scroll_offset(grid.history_len()), 3);
    assert!(row_texts(&grid.frame())[0].starts_with("line-2-"));
    assert!(row_texts(&grid.frame())[1].starts_with("line-3-"));
    assert!(row_texts(&grid.frame())[2].starts_with("line-4-"));

    // clear_history resets counters immediately.
    grid.clear_history();
    assert_eq!(grid.history_len(), 0);
    assert_eq!(grid.history_bytes(), 0);
    assert_eq!(grid.scroll_offset(), 0);
}

