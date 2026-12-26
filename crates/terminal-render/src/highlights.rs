//! Pure display-layer log highlight rendering (docs/08 §5).
//!
//! Rules come from `dotterm_logging` (typed config + compiled `regex` matchers).
//! This module maps text match spans to terminal cell columns (handling wide
//! CJK/emoji cells and combining marks without splitting a cell) and overlays
//! the resulting style on [`ResolvedStyle`]. It never mutates the terminal
//! model or protocol data; the GUI simply paints the overlaid frame.

use dotterm_logging::{
    HighlightColor, HighlightRuleSet, HighlightStyle, ResolvedHighlightColor,
};
use unicode_width::UnicodeWidthChar;

use crate::{
    glyph_key, DrawLine, DrawSpan, Frame, ResolvedStyle, StyleColor, StyleFlags,
};

/// A highlighted column range on one visible row. `rule` indexes
/// [`HighlightRuleSet::rules`] (precedence order: higher priority first, ties
/// keep configuration order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColumnHighlightSpan {
    pub start_col: u16,
    /// Exclusive end column.
    pub end_col: u16,
    pub rule: usize,
}

/// Concrete style overlay derived from a rule's [`HighlightStyle`].
///
/// `None` keeps the underlying cell style; `Some(bool)` forces (`true`) or
/// clears (`false`) the attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HighlightOverlay {
    pub fg: Option<StyleColor>,
    pub bg: Option<StyleColor>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub invert: Option<bool>,
}

impl HighlightOverlay {
    /// Build an overlay from a configured style. `resolve_color` translates
    /// `#hex` / `token:<name>` into a concrete terminal color; unresolved
    /// colors are skipped (the remaining attributes still apply).
    pub fn from_style(
        style: &HighlightStyle,
        resolve_color: &mut dyn FnMut(&HighlightColor) -> Option<StyleColor>,
    ) -> Self {
        Self {
            fg: style.fg.as_ref().and_then(|c| resolve_color(c)),
            bg: style.bg.as_ref().and_then(|c| resolve_color(c)),
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strikethrough: style.strikethrough,
            invert: style.invert,
        }
    }

    /// Overlay this highlight on a base style.
    ///
    /// - Unspecified colors/attributes keep the base ANSI/theme style.
    /// - `Some(false)` explicitly clears a base attribute.
    /// - `invert: Some(true)` forces `INVERSE` on (OR with existing inverse);
    ///   `invert: Some(false)` clears it. This is the deterministic rule for
    ///   combining rule `invert` with existing reverse video.
    pub fn apply(&self, mut base: ResolvedStyle) -> ResolvedStyle {
        if let Some(fg) = self.fg {
            base.fg = fg;
        }
        if let Some(bg) = self.bg {
            base.bg = bg;
        }
        let mut flags = base.flags;
        flags = apply_flag(flags, StyleFlags::BOLD, self.bold);
        flags = apply_flag(flags, StyleFlags::ITALIC, self.italic);
        match self.underline {
            Some(true) => flags = flags.union(StyleFlags::UNDERLINE),
            Some(false) => {
                flags = StyleFlags::from_bits(
                    flags.bits() & !(StyleFlags::UNDERLINE | StyleFlags::ALL_UNDERLINES).bits(),
                );
            }
            None => {}
        }
        flags = apply_flag(flags, StyleFlags::STRIKEOUT, self.strikethrough);
        flags = apply_flag(flags, StyleFlags::INVERSE, self.invert);
        base.flags = flags;
        base
    }
}

fn apply_flag(flags: StyleFlags, flag: StyleFlags, setting: Option<bool>) -> StyleFlags {
    match setting {
        Some(true) => flags.union(flag),
        Some(false) => StyleFlags::from_bits(flags.bits() & !flag.bits()),
        None => flags,
    }
}

/// Resolve every rule's style into an overlay (aligned with
/// [`HighlightRuleSet::rules`]) once per frame/theme.
pub fn rule_overlays(
    rules: &HighlightRuleSet,
    resolve_color: &mut dyn FnMut(&HighlightColor) -> Option<StyleColor>,
) -> Vec<HighlightOverlay> {
    rules
        .rules()
        .iter()
        .map(|rule| HighlightOverlay::from_style(&rule.style, resolve_color))
        .collect()
}

/// Convert `#hex` / `token:<theme-token>` into a terminal `StyleColor` using a
/// caller-supplied theme token lookup (keeps this crate theme-independent;
/// the closure receives the token name, e.g. `status.danger`).
pub fn resolve_highlight_color(
    color: &HighlightColor,
    mut token_color: impl FnMut(&str) -> (u8, u8, u8),
) -> Option<StyleColor> {
    match color.resolve().ok()? {
        ResolvedHighlightColor::Rgb(r, g, b) => Some(StyleColor::Rgb(r, g, b)),
        ResolvedHighlightColor::Token(key) => {
            let (r, g, b) = token_color(key.as_str());
            Some(StyleColor::Rgb(r, g, b))
        }
    }
}

#[derive(Debug, Clone)]
struct CellInfo {
    col_start: u16,
    col_end: u16,
    /// Base character followed by any combining marks that belong to this cell.
    text: String,
    style: u32,
    resolved: ResolvedStyle,
}

/// One line's text plus the mapping from characters to display cells.
struct LineLayout {
    /// Full concatenated span text (includes combining marks and trailing blanks).
    text: String,
    /// Byte length of the logical line after trimming trailing whitespace.
    match_len: usize,
    /// Byte offset of each char in `text`, with a trailing sentinel `text.len()`.
    char_bytes: Vec<usize>,
    /// Cell index for each char (`usize::MAX` when a leading zero-width mark has
    /// no base cell).
    char_cell: Vec<usize>,
    cells: Vec<CellInfo>,
}

fn build_layout(line: &DrawLine) -> LineLayout {
    let mut cells: Vec<CellInfo> = Vec::new();
    let mut char_cell: Vec<usize> = Vec::new();
    let mut char_bytes: Vec<usize> = Vec::new();
    let mut text = String::new();
    let mut pending_text = String::new();
    let mut pending_chars: Vec<usize> = Vec::new();

    for span in &line.spans {
        let mut col = span.column;
        for ch in span.text.chars() {
            char_bytes.push(text.len());
            text.push(ch);
            let width = UnicodeWidthChar::width(ch).unwrap_or(0) as u16;
            if width == 0 {
                // Combining/zero-width mark: belongs to the preceding base cell.
                if let Some(&cell_idx) = char_cell.last() {
                    if cell_idx != usize::MAX {
                        cells[cell_idx].text.push(ch);
                        char_cell.push(cell_idx);
                        continue;
                    }
                }
                // Leading zero-width mark with no base yet: attach to next base.
                pending_text.push(ch);
                pending_chars.push(char_cell.len());
                char_cell.push(usize::MAX);
                continue;
            }
            let cell_idx = cells.len();
            cells.push(CellInfo {
                col_start: col,
                col_end: col.saturating_add(width),
                text: std::mem::take(&mut pending_text),
                style: span.style,
                resolved: span.resolved,
            });
            cells[cell_idx].text.push(ch);
            for pending in pending_chars.drain(..) {
                char_cell[pending] = cell_idx;
            }
            char_cell.push(cell_idx);
            col = col.saturating_add(width);
        }
    }
    char_bytes.push(text.len());
    let match_len = text.trim_end().len();
    LineLayout {
        text,
        match_len,
        char_bytes,
        char_cell,
        cells,
    }
}

fn char_index_for_byte(layout: &LineLayout, byte: usize) -> Option<usize> {
    layout.char_bytes.binary_search(&byte).ok()
}

/// Compute highlighted column spans for one visible line.
///
/// Matching runs on the logical line text (trailing whitespace trimmed).
/// Overlaps are resolved at character level by [`HighlightRuleSet::match_line`]
/// (first rule in precedence order wins), then mapped to display columns.
/// A wide character cell is always covered as a whole; matches that touch a
/// combining mark highlight the base character's cell.
pub fn highlight_line_columns(
    line: &DrawLine,
    rules: &HighlightRuleSet,
) -> Vec<ColumnHighlightSpan> {
    if rules.is_empty() {
        return Vec::new();
    }
    let layout = build_layout(line);
    columns_for_layout(&layout, rules)
}

/// Compute column spans from an already-built layout (shared by the public
/// single-line entry points so matching/rendering only builds the mapping once).
fn columns_for_layout(layout: &LineLayout, rules: &HighlightRuleSet) -> Vec<ColumnHighlightSpan> {
    if layout.match_len == 0 || layout.cells.is_empty() {
        return Vec::new();
    }
    let matched = rules.match_line(&layout.text[..layout.match_len]);
    if matched.is_empty() {
        return Vec::new();
    }
    let max_col = layout.cells.last().map(|c| c.col_end).unwrap_or(0) as usize;
    if max_col == 0 {
        return Vec::new();
    }
    // Candidates are gathered in text order, then applied in rule precedence
    // order so any cell-level overlap deterministically keeps the higher rule.
    let mut candidates: Vec<(usize, usize, usize)> = Vec::new();
    for span in matched {
        let Some(char_start) = char_index_for_byte(layout, span.start) else {
            continue;
        };
        let Some(char_end) = char_index_for_byte(layout, span.end) else {
            continue;
        };
        if char_start >= char_end || char_end > layout.char_cell.len() {
            continue;
        }
        let mut min_cell = usize::MAX;
        let mut max_cell = 0usize;
        for &cell_idx in &layout.char_cell[char_start..char_end] {
            if cell_idx == usize::MAX {
                continue;
            }
            min_cell = min_cell.min(cell_idx);
            max_cell = max_cell.max(cell_idx);
        }
        if min_cell == usize::MAX {
            continue;
        }
        let start_col = layout.cells[min_cell].col_start as usize;
        let end_col = layout.cells[max_cell].col_end as usize;
        if start_col < end_col {
            candidates.push((span.rule, start_col, end_col.min(max_col)));
        }
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    candidates.sort_by_key(|&(rule, start, end)| (rule, start, end));
    let mut owner: Vec<Option<usize>> = vec![None; max_col];
    for (rule, start, end) in candidates {
        for slot in owner.iter_mut().take(end).skip(start) {
            if slot.is_none() {
                *slot = Some(rule);
            }
        }
    }
    let mut spans = Vec::new();
    let mut col = 0usize;
    while col < max_col {
        let Some(rule) = owner[col] else {
            col += 1;
            continue;
        };
        let start = col;
        while col < max_col && owner[col] == Some(rule) {
            col += 1;
        }
        spans.push(ColumnHighlightSpan {
            start_col: start as u16,
            end_col: col as u16,
            rule,
        });
    }
    spans
}

/// Apply precomputed column spans to a line, returning a new `DrawLine` with
/// overlaid styles. Cells are never split: a wide character keeps its full
/// two-column cell and combining marks stay attached to their base character.
pub fn apply_column_highlights(
    line: &DrawLine,
    spans: &[ColumnHighlightSpan],
    overlays: &[HighlightOverlay],
) -> DrawLine {
    if spans.is_empty() || line.spans.is_empty() {
        return line.clone();
    }
    let layout = build_layout(line);
    apply_spans_with_layout(line, &layout, spans, overlays)
}

fn apply_spans_with_layout(
    line: &DrawLine,
    layout: &LineLayout,
    spans: &[ColumnHighlightSpan],
    overlays: &[HighlightOverlay],
) -> DrawLine {
    if spans.is_empty() || layout.cells.is_empty() {
        return line.clone();
    }
    let mut out: Vec<DrawSpan> = Vec::new();
    for cell in &layout.cells {
        let mut resolved = cell.resolved;
        for span in spans {
            if span.start_col < cell.col_end && span.end_col > cell.col_start {
                if let Some(overlay) = overlays.get(span.rule) {
                    resolved = overlay.apply(resolved);
                }
                break;
            }
        }
        let mut keys = Vec::new();
        if let Some(base) = cell
            .text
            .chars()
            .find(|ch| UnicodeWidthChar::width(*ch).unwrap_or(0) > 0)
        {
            keys.push(glyph_key(base, cell.style));
        }
        if let Some(prev) = out.last_mut() {
            if prev.style == cell.style
                && prev.resolved == resolved
                && prev.column.saturating_add(prev.width()) == cell.col_start
            {
                prev.text.push_str(&cell.text);
                prev.glyph_keys.extend(keys);
                continue;
            }
        }
        out.push(DrawSpan {
            column: cell.col_start,
            text: cell.text.clone(),
            style: cell.style,
            resolved,
            glyph_keys: keys,
        });
    }
    DrawLine { row: line.row, spans: out }
}

/// Convenience: match and apply highlights for one line. Builds the text/cell
/// layout once for both matching and style application.
pub fn highlighted_line(
    line: &DrawLine,
    rules: &HighlightRuleSet,
    overlays: &[HighlightOverlay],
) -> DrawLine {
    if rules.is_empty() || line.spans.is_empty() {
        return line.clone();
    }
    let layout = build_layout(line);
    let spans = columns_for_layout(&layout, rules);
    if spans.is_empty() {
        return line.clone();
    }
    apply_spans_with_layout(line, &layout, &spans, overlays)
}

/// Convenience: apply highlights to every line in a frame.
pub fn highlighted_frame(
    frame: &Frame,
    rules: &HighlightRuleSet,
    overlays: &[HighlightOverlay],
) -> Frame {
    if rules.is_empty() {
        return frame.clone();
    }
    Frame {
        seq: frame.seq,
        revision: frame.revision,
        cursor_row: frame.cursor_row,
        cursor_column: frame.cursor_column,
        lines: frame
            .lines
            .iter()
            .map(|line| highlighted_line(line, rules, overlays))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_logging::{
        HighlightAction, HighlightRule, HighlightScope, HighlightScopeKind,
    };

    fn base_style() -> ResolvedStyle {
        ResolvedStyle::default()
    }

    fn span(col: u16, text: &str, style: u32, resolved: ResolvedStyle) -> DrawSpan {
        let keys = text
            .chars()
            .filter(|c| UnicodeWidthChar::width(*c).unwrap_or(0) > 0)
            .map(|c| glyph_key(c, style))
            .collect();
        DrawSpan {
            column: col,
            text: text.into(),
            style,
            resolved,
            glyph_keys: keys,
        }
    }

    fn line(row: u16, spans: Vec<DrawSpan>) -> DrawLine {
        DrawLine { row, spans }
    }

    fn rule(id: &str, pattern: &str, priority: i64, style: HighlightStyle) -> HighlightRule {
        HighlightRule {
            id: id.into(),
            name: None,
            enabled: true,
            match_mode: Default::default(),
            pattern: pattern.into(),
            scope: HighlightScope::TerminalOutput,
            style,
            priority,
            action: HighlightAction::Highlight,
        }
    }

    fn set(rules: &[HighlightRule]) -> HighlightRuleSet {
        HighlightRuleSet::compile(rules, HighlightScopeKind::TerminalOutput)
    }

    fn solid_overlay(fg: Option<StyleColor>, bold: Option<bool>) -> HighlightOverlay {
        HighlightOverlay { fg, bold, ..Default::default() }
    }

    #[test]
    fn spans_map_to_columns_and_preserve_unspecified_style() {
        let base = ResolvedStyle::new(
            StyleColor::Ansi(2),
            StyleColor::Ansi(4),
            StyleFlags::ITALIC,
        );
        let l = line(0, vec![span(0, "hello error world", 1, base)]);
        let rules = set(&[rule(
            "err",
            "error",
            10,
            HighlightStyle {
                fg: Some(HighlightColor::parse("#FF0000")),
                bold: Some(true),
                ..Default::default()
            },
        )]);
        let overlays = vec![solid_overlay(Some(StyleColor::Rgb(255, 0, 0)), Some(true))];
        let out = highlighted_line(&l, &rules, &overlays);
        assert_eq!(out.spans.len(), 3);
        assert_eq!(out.spans[0].text, "hello ");
        assert_eq!(out.spans[1].text, "error");
        assert_eq!(out.spans[1].column, 6);
        assert_eq!(out.spans[1].width(), 5);
        assert_eq!(out.spans[2].text, " world");
        assert_eq!(out.spans[2].column, 11);

        let highlighted = out.spans[1].resolved;
        assert_eq!(highlighted.fg, StyleColor::Rgb(255, 0, 0));
        // Unspecified bg and italic stay from the original cell style.
        assert_eq!(highlighted.bg, StyleColor::Ansi(4));
        assert!(highlighted.flags.contains(StyleFlags::ITALIC));
        assert!(highlighted.flags.contains(StyleFlags::BOLD));

        // Unhighlighted spans keep the original resolved style untouched.
        assert_eq!(out.spans[0].resolved, base);
        assert_eq!(out.spans[2].resolved, base);
    }

    #[test]
    fn overlay_toggle_semantics_are_deterministic() {
        let base = ResolvedStyle::new(
            StyleColor::Default,
            StyleColor::Default,
            StyleFlags::BOLD | StyleFlags::UNDERLINE | StyleFlags::ALL_UNDERLINES | StyleFlags::INVERSE,
        );
        // invert: Some(true) keeps/forces inverse; none preserve; false clears.
        let ov = HighlightOverlay { invert: Some(true), ..Default::default() };
        assert!(ov.apply(base).flags.contains(StyleFlags::INVERSE));
        let cleared = HighlightOverlay {
            invert: Some(false),
            bold: Some(false),
            underline: Some(false),
            italic: Some(true),
            strikethrough: Some(true),
            ..Default::default()
        }
        .apply(base);
        assert!(!cleared.flags.contains(StyleFlags::INVERSE));
        assert!(!cleared.flags.contains(StyleFlags::BOLD));
        assert!(!cleared.flags.has_underline());
        assert!(!cleared.flags.contains(StyleFlags::ALL_UNDERLINES));
        assert!(cleared.flags.contains(StyleFlags::ITALIC));
        assert!(cleared.flags.contains(StyleFlags::STRIKEOUT));

        // Unspecified attributes keep the base style (including inverse).
        assert_eq!(HighlightOverlay::default().apply(base), base);
    }

    #[test]
    fn wide_cjk_emoji_and_combining_cells_are_never_split() {
        // "中"(cols 0..2) + "a"(2..3) + "文"(3..5)
        let l = line(0, vec![span(0, "中a文", 0, base_style())]);
        let rules = set(&[
            rule(
                "cjk",
                "中",
                10,
                HighlightStyle { bold: Some(true), ..Default::default() },
            ),
            rule(
                "wen",
                "文",
                10,
                HighlightStyle { underline: Some(true), ..Default::default() },
            ),
        ]);
        let spans = highlight_line_columns(&l, &rules);
        assert_eq!(
            spans,
            vec![
                ColumnHighlightSpan { start_col: 0, end_col: 2, rule: 0 },
                ColumnHighlightSpan { start_col: 3, end_col: 5, rule: 1 },
            ]
        );
        let overlays = rule_overlays(&rules, &mut |_| None);
        let out = highlighted_line(&l, &rules, &overlays);
        let texts: Vec<&str> = out.spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, vec!["中", "a", "文"]);
        assert_eq!(out.spans[0].width(), 2);
        assert_eq!(out.spans[1].width(), 1);
        assert_eq!(out.spans[2].width(), 2);
        assert!(out.spans[0].resolved.flags.contains(StyleFlags::BOLD));
        assert!(out.spans[1].resolved.flags.is_empty());
        assert!(out.spans[2].resolved.flags.contains(StyleFlags::UNDERLINE));

        // Combining mark stays attached to its base cell, whether the match
        // covers base+mark or only the mark.
        let combined = line(0, vec![span(0, "e\u{0301}x", 0, base_style())]);
        let base_plus_mark = set(&[rule(
            "accented",
            "e\u{0301}",
            0,
            HighlightStyle { bold: Some(true), ..Default::default() },
        )]);
        let spans = highlight_line_columns(&combined, &base_plus_mark);
        assert_eq!(
            spans,
            vec![ColumnHighlightSpan { start_col: 0, end_col: 1, rule: 0 }]
        );
        let overlays = rule_overlays(&base_plus_mark, &mut |_| None);
        let out = highlighted_line(&combined, &base_plus_mark, &overlays);
        assert_eq!(out.spans[0].text, "e\u{0301}");
        assert_eq!(out.spans[0].width(), 1);
        assert!(out.spans[0].resolved.flags.contains(StyleFlags::BOLD));

        let mark_only = set(&[rule(
            "mark",
            "\u{0301}",
            0,
            HighlightStyle { underline: Some(true), ..Default::default() },
        )]);
        let spans = highlight_line_columns(&combined, &mark_only);
        assert_eq!(
            spans,
            vec![ColumnHighlightSpan { start_col: 0, end_col: 1, rule: 0 }]
        );
        let overlays = rule_overlays(&mark_only, &mut |_| None);
        let out = highlighted_line(&combined, &mark_only, &overlays);
        assert_eq!(out.spans[0].text, "e\u{0301}");
        assert!(out.spans[0].resolved.flags.contains(StyleFlags::UNDERLINE));

        // Emoji occupies a two-column cell and is highlighted whole.
        let emoji_width = UnicodeWidthChar::width('😀').unwrap() as u16;
        let emoji_line = line(0, vec![span(0, "😀x", 0, base_style())]);
        let emoji_rules = set(&[rule(
            "emoji",
            "😀",
            0,
            HighlightStyle { bold: Some(true), ..Default::default() },
        )]);
        let spans = highlight_line_columns(&emoji_line, &emoji_rules);
        assert_eq!(
            spans,
            vec![ColumnHighlightSpan {
                start_col: 0,
                end_col: emoji_width,
                rule: 0,
            }]
        );
        let overlays = rule_overlays(&emoji_rules, &mut |_| None);
        let out = highlighted_line(&emoji_line, &emoji_rules, &overlays);
        assert_eq!(out.spans[0].text, "😀");
        assert_eq!(out.spans[0].width(), emoji_width);
        assert_eq!(out.spans[1].text, "x");
        assert_eq!(out.spans[1].column, emoji_width);
    }

    #[test]
    fn priority_conflicts_keep_higher_rule_and_scope_is_filtered() {
        let l = line(0, vec![span(0, "中a", 0, base_style())]);
        let rules = set(&[
            rule(
                "low",
                "中a",
                1,
                HighlightStyle { underline: Some(true), ..Default::default() },
            ),
            rule(
                "high",
                "a",
                100,
                HighlightStyle { bold: Some(true), ..Default::default() },
            ),
        ]);
        // Sorted: high then low; logging gives "a" to high and "中" to low.
        assert_eq!(rules.rules()[0].id, "high");
        let spans = highlight_line_columns(&l, &rules);
        assert_eq!(
            spans,
            vec![
                ColumnHighlightSpan { start_col: 0, end_col: 2, rule: 1 },
                ColumnHighlightSpan { start_col: 2, end_col: 3, rule: 0 },
            ]
        );
        let overlays = rule_overlays(&rules, &mut |_| None);
        let out = highlighted_line(&l, &rules, &overlays);
        assert_eq!(out.spans.len(), 2);
        assert_eq!(out.spans[0].text, "中");
        assert!(out.spans[0].resolved.flags.contains(StyleFlags::UNDERLINE));
        assert!(!out.spans[0].resolved.flags.contains(StyleFlags::BOLD));
        assert_eq!(out.spans[1].text, "a");
        assert!(out.spans[1].resolved.flags.contains(StyleFlags::BOLD));
        assert!(!out.spans[1].resolved.flags.contains(StyleFlags::UNDERLINE));

        // Scope filtering: app_log rules never reach terminal output.
        let mut app_only = rule("app", "a", 100, HighlightStyle { bold: Some(true), ..Default::default() });
        app_only.scope = HighlightScope::AppLog;
        let scoped = set(&[app_only]);
        assert!(scoped.is_empty());
        assert!(highlight_line_columns(&l, &scoped).is_empty());
        assert_eq!(highlighted_line(&l, &scoped, &[]), l);
    }

    #[test]
    fn color_resolution_resolves_hex_and_theme_tokens() {
        let rules = set(&[rule(
            "colors",
            "x",
            0,
            HighlightStyle {
                fg: Some(HighlightColor::parse("#010203")),
                bg: Some(HighlightColor::parse("token:status.danger")),
                ..Default::default()
            },
        )]);
        let overlays = rule_overlays(&rules, &mut |color| {
            resolve_highlight_color(color, |name| {
                assert_eq!(name, "status.danger");
                (9, 8, 7)
            })
        });
        assert_eq!(overlays[0].fg, Some(StyleColor::Rgb(1, 2, 3)));
        assert_eq!(overlays[0].bg, Some(StyleColor::Rgb(9, 8, 7)));

        // Unresolvable colors are skipped while attributes remain.
        let style = HighlightStyle {
            fg: Some(HighlightColor::parse("#010203")),
            bold: Some(true),
            ..Default::default()
        };
        let overlay = HighlightOverlay::from_style(&style, &mut |_| None);
        assert_eq!(overlay.fg, None);
        assert_eq!(overlay.bold, Some(true));
        // Invalid rules never compile (validation disables them).
        let bad = HighlightRuleSet::compile(
            &[rule(
                "badcolor",
                "x",
                0,
                HighlightStyle { fg: Some(HighlightColor::parse("bogus")), ..Default::default() },
            )],
            HighlightScopeKind::TerminalOutput,
        );
        assert!(bad.is_empty());
        assert_eq!(bad.skipped(), 1);
    }

    #[test]
    fn frame_highlighting_keeps_text_and_unmatched_rows_intact() {
        let f = Frame {
            seq: 5,
            revision: 2,
            cursor_row: 1,
            cursor_column: 0,
            lines: vec![
                line(0, vec![span(0, "ok ERR done", 0, base_style())]),
                line(1, vec![span(0, "plain", 0, base_style())]),
            ],
        };
        let rules = set(&[rule(
            "err",
            "ERR",
            0,
            HighlightStyle { bold: Some(true), ..Default::default() },
        )]);
        let overlays = rule_overlays(&rules, &mut |_| None);
        let out = highlighted_frame(&f, &rules, &overlays);
        assert_eq!(out.seq, f.seq);
        assert_eq!(out.cursor_row, f.cursor_row);
        assert_eq!(crate::selection::line_text(&out.lines[0]), "ok ERR done");
        assert_eq!(out.lines[0].spans.len(), 3);
        assert!(out.lines[0].spans[1].resolved.flags.contains(StyleFlags::BOLD));
        assert_eq!(crate::selection::line_text(&out.lines[1]), "plain");
        assert_eq!(out.lines[1].spans.len(), 1);
        assert_eq!(out.lines[1].spans[0].resolved, base_style());

        // Empty rule sets are a no-op and return the input unchanged.
        let empty = set(&[]);
        assert_eq!(highlighted_frame(&f, &empty, &[]), f);
    }

    #[test]
    fn trailing_blanks_are_not_matched_and_stay_preserved() {
        let l = line(0, vec![span(0, "ERR   ", 0, base_style())]);
        let rules = set(&[rule(
            "trail",
            "\\s+$",
            0,
            HighlightStyle { underline: Some(true), ..Default::default() },
        )]);
        // Trailing whitespace is trimmed from the logical line, so `\\s+$` has
        // nothing left to match and the original trailing blanks are preserved.
        let spans = highlight_line_columns(&l, &rules);
        assert!(spans.is_empty());
        let overlays = rule_overlays(&rules, &mut |_| None);
        let out = highlighted_line(&l, &rules, &overlays);
        assert_eq!(out, l);
        assert_eq!(out.spans[0].text, "ERR   ");
        assert_eq!(out.spans[0].width(), 6);
    }
}
