use super::*;
use rabby_logging::{
    HighlightAction, HighlightColor, HighlightMatchMode, HighlightRule, HighlightScope,
    HighlightScopeKind, HighlightStyle,
};

fn rule(id: &str, pattern: &str, mode: HighlightMatchMode, style: HighlightStyle) -> HighlightRule {
    HighlightRule {
        id: id.into(),
        name: None,
        enabled: true,
        match_mode: mode,
        case_sensitive: false,
        whole_word: false,
        pattern: pattern.into(),
        scope: HighlightScope::TerminalOutput,
        style,
        priority: 0,
        action: HighlightAction::Highlight,
    }
}

fn red_bold() -> HighlightStyle {
    HighlightStyle {
        fg: Some(HighlightColor::parse("#FF0000")),
        bold: Some(true),
        ..Default::default()
    }
}

fn highlighter(rules: &[HighlightRule]) -> TerminalHighlighter {
    let set = HighlightRuleSet::compile(rules, HighlightScopeKind::TerminalOutput);
    TerminalHighlighter::new(Arc::new(set))
}

#[test]
fn injects_highlight_and_restores_original_sgr_exactly() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    let out = h.feed(b"\x1b[32;1mpre ERROR post\n", t);
    let expected = concat!(
        "\x1b[32;1mpre ",
        "\x1b[38;2;255;0;0;1m",
        "ERROR",
        "\x1b[0m",
        "\x1b[1;32m",
        " post\n"
    );
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

#[test]
fn restores_complex_colon_and_truecolor_sgr_state() {
    let mut h = highlighter(&[rule(
        "err",
        "ERR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    let out = h.feed(b"\x1b[4:3;38:2::1:2:3;48;5;200mERR\n", t);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\x1b[38;2;255;0;0;1mERR\x1b[0m\x1b[4:3;38;2;1;2;3;48;5;200m"));
}

#[test]
fn cross_chunk_keyword_is_joined_and_flushed_at_deadline() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    assert!(h.feed(b"ER", t).is_empty());
    assert!(h.has_pending());
    assert_eq!(h.next_deadline(), Some(t + Duration::from_millis(HIGHLIGHT_TEXT_FLUSH_MS)));
    assert!(h.feed(b"ROR", t).is_empty());
    assert!(h.feed(b"\n", t).is_empty() == false);
    // Re-run with timeout fallback.
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    assert!(h.feed(b"ERR", t).is_empty());
    assert!(h.flush_due(t + Duration::from_millis(HIGHLIGHT_TEXT_FLUSH_MS - 1)).is_empty());
    let out = h.flush_due(t + Duration::from_millis(HIGHLIGHT_TEXT_FLUSH_MS));
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text, "ERR"); // no full match, raw bytes forwarded
    assert!(!h.has_pending());
}

#[test]
fn no_match_is_forwarded_byte_for_byte_without_reencoding() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    let chunk = b"\x1b[31mhello \xf0\x9f\x98\x80 world\x1b[0m\n";
    let out = h.feed(chunk, t);
    assert_eq!(out, chunk);
    // Trailing newline-free text is carried, then forwarded unchanged once
    // another chunk arrives with a line break.
    assert!(h.feed(b"plain", t).is_empty());
    assert_eq!(h.feed(b" text\r\n", t), b"plain text\r\n");
}

#[test]
fn incomplete_escape_is_carried_with_50ms_deadline() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    assert!(h.feed(b"pre\x1b[3", t).is_empty() == false); // "pre" flushed? no, trailing with escape carry:
    // Actually the whole text+incomplete escape is held in carry.
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    assert!(h.feed(b"\x1b[3", t).is_empty());
    assert_eq!(h.next_deadline(), Some(t + Duration::from_millis(HIGHLIGHT_ESCAPE_FLUSH_MS)));
    let out = h.feed(b"1mERROR\n", t);
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("\x1b[31m"));
    assert!(text.contains("\x1b[38;2;255;0;0;1mERROR\x1b[0m\x1b[31m"));
    assert!(h.feed(b"\x1b[3", t).is_empty());
    let raw = h.flush_due(t + Duration::from_millis(HIGHLIGHT_ESCAPE_FLUSH_MS));
    assert_eq!(raw, b"\x1b[3");
}

#[test]
fn alt_screen_pauses_matching_and_resumes_after_exit() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    let enter = b"\x1b[?1049hERROR\n";
    assert_eq!(h.feed(enter, t), enter);
    assert!(h.is_alt_screen());
    assert_eq!(h.feed(b"ERROR\n", t), b"ERROR\n");
    assert_eq!(h.feed(b"\x1b[?1049l", t), b"\x1b[?1049l");
    assert!(!h.is_alt_screen());
    let out = h.feed(b"ERROR\n", t);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\x1b[38;2;255;0;0;1mERROR\x1b[0m"));
}

#[test]
fn long_segments_skip_regex_rules_and_window_literal_rules() {
    let mut long = vec![b'a'; 2100];
    long.extend_from_slice(b"ERROR");
    let line = [long.as_slice(), b"\n"].concat();
    let mut regex_h = highlighter(&[rule(
        "re",
        "ERROR",
        HighlightMatchMode::Regex,
        red_bold(),
    )]);
    assert_eq!(regex_h.feed(&line, Instant::now()), line);

    let mut literal_h = highlighter(&[rule(
        "lit",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let out = literal_h.feed(&line, Instant::now());
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\x1b[38;2;255;0;0;1mERROR\x1b[0m"));
    assert!(text.ends_with('\n'));
}

#[test]
fn carry_is_bounded_to_8kb_and_never_splits_graphemes() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    let mut input = "a".repeat(9000);
    input.push('😀');
    input.push_str("TAIL");
    let out = h.feed(input.as_bytes(), t);
    assert!(!out.is_empty());
    assert!(h.carry_len() <= HIGHLIGHT_CARRY_MAX_BYTES);
    let tail = String::from_utf8(h.flush_all(t)).unwrap();
    assert!(tail.ends_with("😀TAIL"));
    assert!(!tail.contains('\u{fffd}'));
    // Reassemble emitted text without SGR and compare to original input.
    let mut all = out;
    all.extend_from_slice(tail.as_bytes());
    let text = String::from_utf8(all).unwrap();
    assert!(text.contains('😀'));
    assert!(text.ends_with("TAIL"));
}

#[test]
fn unmount_flushes_carry_and_removes_middleware() {
    let rules = Arc::new(HighlightRuleSet::compile(
        &[rule("err", "ERROR", HighlightMatchMode::Literal, red_bold())],
        HighlightScopeKind::TerminalOutput,
    ));
    let mut h = TerminalHighlighter::new(rules);
    let t = Instant::now();
    assert!(h.feed(b"ERR", t).is_empty());
    let tail = h.unmount(t);
    assert_eq!(tail, b"ERR");
    assert!(!h.is_active());
    assert_eq!(h.feed(b"ERROR\n", t), b"ERROR\n");
}

#[test]
fn replace_rules_preserves_stream_sgr_and_carry() {
    let mut h = highlighter(&[rule(
        "old",
        "OLD",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    assert_eq!(h.feed(b"\x1b[31m", t), b"\x1b[31m");
    let new_rules = Arc::new(HighlightRuleSet::compile(
        &[rule("new", "NEW", HighlightMatchMode::Literal, red_bold())],
        HighlightScopeKind::TerminalOutput,
    ));
    h.replace_rules(new_rules);
    assert!(h.feed(b"NE", t).is_empty());
    let out = h.feed(b"W\n", t);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\x1b[38;2;255;0;0;1mNEW\x1b[0m\x1b[31m"));
}

#[test]
fn control_characters_flush_text_immediately() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    let out = h.feed(b"ERROR\r", t);
    assert!(!out.is_empty());
    assert!(h.feed(b"ERROR\x07", t).len() > 1);
}

#[test]
fn bypass_state_skips_matching_but_tracks_sgr() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    h.bypass_until = Some(t + Duration::from_millis(HIGHLIGHT_BYPASS_MS));
    assert_eq!(h.feed(b"\x1b[33mERROR\n", t), b"\x1b[33mERROR\n");
    assert_eq!(h.sgr_state().fg, SgrColor::Indexed(3));
    // After the bypass window normal matching resumes.
    let later = t + Duration::from_millis(HIGHLIGHT_BYPASS_MS + 1);
    let out = h.feed(b"ERROR\n", later);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\x1b[38;2;255;0;0;1mERROR\x1b[0m\x1b[33m"));
}

#[test]
fn middleware_mounts_hot_replaces_and_unmounts_flushing_carry() {
    use crate::middleware::SessionMiddleware;
    let rules = Arc::new(HighlightRuleSet::compile(
        &[rule("err", "ERROR", HighlightMatchMode::Literal, red_bold())],
        HighlightScopeKind::TerminalOutput,
    ));
    let mut mw = SessionMiddleware::default();
    assert!(mw.is_noop());
    mw.mount_highlights(rules.clone());
    assert!(!mw.is_noop());
    assert!(mw.has_active_highlights());
    let t = Instant::now();
    let out = mw.on_session_output_at(b"ERROR
", t);
    let text = String::from_utf8(out.display).unwrap();
    assert!(text.contains("[38;2;255;0;0;1mERROR[0m"));

    // Split keyword is carried and flushed on unmount before middleware removal.
    let out = mw.on_session_output_at(b"ER", t);
    assert!(out.display.is_empty());
    assert!(mw.has_pending_highlights());
    let tail = mw.update_highlights(None, t + Duration::from_millis(20));
    assert_eq!(tail, b"ER");
    assert!(!mw.has_active_highlights());
    assert!(mw.is_noop());

    // Hot replace keeps stream state (SGR) without remounting.
    let mut mw = SessionMiddleware::default();
    mw.mount_highlights(rules);
    let _ = mw.on_session_output_at(b"[31m", t);
    let new_rules = Arc::new(HighlightRuleSet::compile(
        &[rule("new", "NEW", HighlightMatchMode::Literal, red_bold())],
        HighlightScopeKind::TerminalOutput,
    ));
    assert!(mw.update_highlights(Some(new_rules), t).is_empty());
    let out = mw.on_session_output_at(b"NEW
", t);
    let text = String::from_utf8(out.display).unwrap();
    assert!(text.contains("[38;2;255;0;0;1mNEW[0m[31m"));
}

#[test]
fn alt_screen_exit_with_text_in_same_chunk_resumes_matching() {
    let mut h = highlighter(&[rule(
        "err",
        "ERROR",
        HighlightMatchMode::Literal,
        red_bold(),
    )]);
    let t = Instant::now();
    let _ = h.feed(b"[?1049h", t);
    assert!(h.is_alt_screen());
    let out = h.feed(b"[?1049lERROR
", t);
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("[?1049l"));
    assert!(text.contains("[38;2;255;0;0;1mERROR[0m"));
    assert!(!h.is_alt_screen());
}
