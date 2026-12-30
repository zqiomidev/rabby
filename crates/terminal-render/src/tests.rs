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
