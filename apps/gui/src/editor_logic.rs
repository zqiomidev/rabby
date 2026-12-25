//! Pure Profile-editor logic (YAML only): tokenization (syntax highlight),
//! outline, folding, bracket matching, completion, hover docs, formatter,
//! diagnostics mapping, save-state and conflict merging.
//!
//! No GPUI types live here so every function is testable with
//! `cargo test -p dotterm-gui --no-default-features`.

use std::collections::HashSet;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use dotterm_protocol::Diagnostic;

// ---------------------------------------------------------------------------
// Syntax tokens
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Key,
    String,
    Number,
    Comment,
    Punctuation,
    Secret,
    Invalid,
}

impl TokenKind {
    /// Semantic style name consumed by the editor highlight resolver.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::String => "string",
            Self::Number => "number",
            Self::Comment => "comment",
            Self::Punctuation => "punctuation",
            Self::Secret => "secret",
            Self::Invalid => "invalid",
        }
    }
}

/// Byte range `[start, end)` with a semantic token kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

pub fn tokenize(text: &str) -> Vec<Token> {
    tokenize_yaml(text)
}

fn push_token(out: &mut Vec<Token>, start: usize, end: usize, kind: TokenKind) {
    if start < end {
        out.push(Token { start, end, kind });
    }
}

/// Split `range` into contiguous runs covered by tokens (gaps become `None`).
/// Tokens are assumed sorted and non-overlapping, as produced by [`tokenize`].
pub fn token_runs(tokens: &[Token], range: std::ops::Range<usize>) -> Vec<(std::ops::Range<usize>, Option<TokenKind>)> {
    let mut out = Vec::new();
    let mut cursor = range.start;
    let start_idx = tokens.partition_point(|t| t.end <= range.start);
    for token in &tokens[start_idx.min(tokens.len())..] {
        if token.start >= range.end {
            break;
        }
        let start = token.start.max(range.start);
        let end = token.end.min(range.end);
        if end <= cursor || start >= range.end {
            continue;
        }
        if start > cursor {
            out.push((cursor..start, None));
        }
        let from = start.max(cursor);
        if from < end {
            out.push((from..end, Some(token.kind)));
        }
        cursor = end;
    }
    if cursor < range.end {
        out.push((cursor..range.end, None));
    }
    out
}

fn is_number_or_bool(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if matches!(lower.as_str(), "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off") {
        return true;
    }
    let cleaned = s.replace('_', "");
    if cleaned.parse::<i64>().is_ok() || cleaned.parse::<f64>().is_ok() {
        return true;
    }
    if let Some(hex) = cleaned.strip_prefix("0x") {
        return i64::from_str_radix(hex, 16).is_ok();
    }
    false
}

fn classify_plain(raw: &str) -> TokenKind {
    let trimmed = raw.trim();
    if trimmed.starts_with("secret://") {
        TokenKind::Secret
    } else if trimmed.starts_with('&') || trimmed.starts_with('*') || trimmed.starts_with('!') {
        TokenKind::Punctuation
    } else if is_number_or_bool(trimmed) {
        TokenKind::Number
    } else {
        TokenKind::String
    }
}

/// Find a `#` comment start outside quotes. YAML comments require the `#` to
/// be at line start or preceded by whitespace.
fn comment_start(line: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut prev: Option<char> = None;
    let mut iter = line.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if let Some(q) = quote {
            if q == '"' && ch == '\\' {
                iter.next();
                prev = None;
                continue;
            }
            if ch == q {
                if q == '\'' && matches!(iter.peek(), Some((_, '\''))) {
                    iter.next();
                    continue;
                }
                quote = None;
            }
            prev = Some(ch);
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '#' => {
                if prev.is_none() || prev.is_some_and(|c| c.is_whitespace()) {
                    return Some(idx);
                }
            }
            _ => {}
        }
        prev = Some(ch);
    }
    None
}

fn tokenize_yaml(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut base = 0usize;
    for line in text.split_inclusive('\n') {
        let line_no_nl = line.strip_suffix('\n').unwrap_or(line);
        let line_no_nl = line_no_nl.strip_suffix('\r').unwrap_or(line_no_nl);
        yaml_line_tokens(line_no_nl, base, &mut out);
        base += line.len();
    }
    out
}

fn yaml_line_tokens(line: &str, base: usize, out: &mut Vec<Token>) {
    let comment = comment_start(line);
    let content_end = comment.unwrap_or(line.len());
    let content = &line[..content_end];

    let trimmed = content.trim_start();
    if trimmed.is_empty() {
        if let Some(c) = comment {
            push_token(out, base + c, base + line.len(), TokenKind::Comment);
        }
        return;
    }
    let leading = content.len() - trimmed.len();
    if trimmed == "---" || trimmed == "..." || trimmed.starts_with("--- ") || trimmed.starts_with("... ") {
        push_token(out, base + leading, base + leading + 3, TokenKind::Punctuation);
        for t in &mut *out {
            let _ = t;
        }
    } else {
        yaml_content(content, base, out);
    }

    if let Some(c) = comment {
        push_token(out, base + c, base + line.len(), TokenKind::Comment);
    }
}

fn yaml_content(content: &str, base: usize, out: &mut Vec<Token>) {
    let bytes = content.as_bytes();
    let mut pos = 0usize;
    let skip_ws = |pos: &mut usize, bytes: &[u8]| {
        while *pos < bytes.len() && (bytes[*pos] == b' ' || bytes[*pos] == b'\t') {
            *pos += 1;
        }
    };
    // Leading "- " sequence markers.
    loop {
        skip_ws(&mut pos, bytes);
        if pos < bytes.len() && bytes[pos] == b'-' && (pos + 1 == bytes.len() || bytes[pos + 1] == b' ') {
            push_token(out, base + pos, base + pos + 1, TokenKind::Punctuation);
            pos += 1;
            continue;
        }
        break;
    }
    skip_ws(&mut pos, bytes);
    if pos >= bytes.len() {
        return;
    }
    let rest = &content[pos..];
    if rest.starts_with('[') || rest.starts_with('{') {
        yaml_flow_value(rest, base + pos, out);
        return;
    }
    if let Some((key_len, colon_rel)) = detect_mapping_key(rest) {
        let key_text = rest[..key_len].trim_end();
        let key_start = base + pos;
        let key_end = key_start + key_text.len();
        push_token(out, key_start, key_end, TokenKind::Key);
        let colon = base + pos + colon_rel;
        push_token(out, colon, colon + 1, TokenKind::Punctuation);
        let value_start = pos + colon_rel + 1;
        yaml_plain_or_quoted(&content[value_start..], base + value_start, out);
        return;
    }
    yaml_plain_or_quoted(rest, base + pos, out);
}

/// Detect `key:` at the start of `s` (colon followed by space or EOL). Returns
/// `(key_len, colon_offset)`.
fn detect_mapping_key(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = 0usize;
    if bytes[0] == b'"' || bytes[0] == b'\'' {
        let q = bytes[0] as char;
        let mut i = 1usize;
        while i < bytes.len() {
            let ch = s[i..].chars().next()?;
            let len = ch.len_utf8();
            if q == '"' && ch == '\\' {
                i += 1 + s[i + 1..].chars().next().map(char::len_utf8).unwrap_or(0);
                continue;
            }
            if ch == q {
                if q == '\'' && bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                i += len;
                break;
            }
            i += len;
        }
        idx = i;
        // allow spaces before colon
        while idx < bytes.len() && (bytes[idx] == b' ' || bytes[idx] == b'\t') {
            idx += 1;
        }
        if idx < bytes.len() && bytes[idx] == b':' {
            let after = bytes.get(idx + 1);
            if after.is_none() || matches!(after, Some(b' ') | Some(b'\t')) {
                return Some((idx, idx));
            }
        }
        return None;
    }
    while idx < bytes.len() {
        let b = bytes[idx];
        if b == b':' {
            let after = bytes.get(idx + 1);
            if after.is_none() || matches!(after, Some(b' ') | Some(b'\t')) {
                if idx == 0 {
                    return None;
                }
                return Some((idx, idx));
            }
        }
        if matches!(b, b'[' | b']' | b'{' | b'}' | b',') {
            return None;
        }
        idx += 1;
    }
    None
}

/// Tokenize a quoted or plain YAML scalar (possibly with trailing flow junk).
fn yaml_plain_or_quoted(s: &str, base: usize, out: &mut Vec<Token>) {
    let trimmed_start = s.len() - s.trim_start().len();
    let body = &s[trimmed_start..];
    let start = base + trimmed_start;
    if body.is_empty() {
        return;
    }
    let first = body.chars().next().unwrap();
    if first == '"' || first == '\'' {
        if let Some(end_len) = quoted_len(body, first) {
            let inner = &body[1..end_len.saturating_sub(1)];
            let kind = if inner.trim().starts_with("secret://") {
                TokenKind::Secret
            } else {
                TokenKind::String
            };
            push_token(out, start, start + end_len, kind);
            // Anything after the closing quote (rare) is treated as plain.
            let rest = &body[end_len..];
            if !rest.trim().is_empty() {
                yaml_plain_or_quoted(rest, start + end_len, out);
            }
            return;
        }
        // Unterminated quote: mark as invalid string up to EOL.
        push_token(out, start, start + body.len(), TokenKind::Invalid);
        return;
    }
    if first == '|' || first == '>' {
        push_token(out, start, start + body.len(), TokenKind::String);
        return;
    }
    if first == '[' || first == '{' {
        yaml_flow_value(body, start, out);
        return;
    }
    let end = start + body.trim_end().len();
    push_token(out, start, end, classify_plain(body));
}

fn quoted_len(body: &str, quote: char) -> Option<usize> {
    let mut chars = body.char_indices();
    let (_, _) = chars.next()?;
    while let Some((idx, ch)) = chars.next() {
        if quote == '"' && ch == '\\' {
            chars.next();
            continue;
        }
        if ch == quote {
            if quote == '\'' {
                if let Some((_, '\'')) = chars.clone().next() {
                    chars.next();
                    continue;
                }
            }
            return Some(idx + ch.len_utf8());
        }
    }
    None
}

/// Tokenize a YAML flow collection (`[...]`, `{...}`) or scalar into tokens.
fn yaml_flow_value(s: &str, base: usize, out: &mut Vec<Token>) {
    #[derive(Clone, Copy)]
    struct Frame {
        is_map: bool,
        expect_key: bool,
    }
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let mut stack: Vec<Frame> = Vec::new();
    let finish_inline = |rest: &str, rest_base: usize, out: &mut Vec<Token>| {
        if !rest.trim().is_empty() {
            yaml_plain_or_quoted(rest, rest_base, out);
        }
    };
    while pos < bytes.len() {
        let ch = s[pos..].chars().next().unwrap();
        let clen = ch.len_utf8();
        if ch.is_whitespace() {
            pos += clen;
            continue;
        }
        let in_map = stack.last().is_some_and(|f| f.is_map);
        let expect_key = stack.last().is_some_and(|f| f.expect_key);
        match ch {
            '[' | '{' => {
                push_token(out, base + pos, base + pos + 1, TokenKind::Punctuation);
                stack.push(Frame { is_map: ch == '{', expect_key: ch == '{' });
                pos += 1;
            }
            ']' | '}' => {
                push_token(out, base + pos, base + pos + 1, TokenKind::Punctuation);
                stack.pop();
                pos += 1;
                if stack.is_empty() {
                    finish_inline(&s[pos..], base + pos, out);
                    return;
                }
            }
            ',' => {
                push_token(out, base + pos, base + pos + 1, TokenKind::Punctuation);
                if let Some(frame) = stack.last_mut() {
                    frame.expect_key = frame.is_map;
                }
                pos += 1;
            }
            ':' if in_map
                && (bytes.get(pos + 1).is_none()
                    || matches!(
                        bytes.get(pos + 1),
                        Some(b' ') | Some(b'\t') | Some(b',') | Some(b'}') | Some(b']')
                    )) =>
            {
                push_token(out, base + pos, base + pos + 1, TokenKind::Punctuation);
                if let Some(frame) = stack.last_mut() {
                    frame.expect_key = false;
                }
                pos += 1;
            }
            '"' | '\'' => {
                let Some(len) = quoted_len(&s[pos..], ch) else {
                    push_token(out, base + pos, base + s.len(), TokenKind::Invalid);
                    return;
                };
                let inner = &s[pos + 1..pos + len - 1];
                let kind = if expect_key && !inner.trim().is_empty() {
                    TokenKind::Key
                } else if inner.trim().starts_with("secret://") {
                    TokenKind::Secret
                } else {
                    TokenKind::String
                };
                push_token(out, base + pos, base + pos + len, kind);
                if let Some(frame) = stack.last_mut() {
                    if frame.expect_key {
                        frame.expect_key = false;
                    }
                }
                pos += len;
            }
            _ => {
                // Plain token until delimiter.
                let start = pos;
                let mut end = pos;
                while end < bytes.len() {
                    let c = s[end..].chars().next().unwrap();
                    if matches!(c, ',' | ']' | '}' | '[' | '{') {
                        break;
                    }
                    if c == ':' {
                        let next = s[end + 1..].chars().next();
                        if next.is_none()
                            || next.is_some_and(|n| n.is_whitespace() || matches!(n, ',' | '}' | ']'))
                        {
                            break;
                        }
                    }
                    end += c.len_utf8();
                }
                let raw = &s[start..end];
                let trimmed = raw.trim_end();
                if !trimmed.is_empty() {
                    let kind = if expect_key {
                        TokenKind::Key
                    } else {
                        classify_plain(trimmed)
                    };
                    push_token(out, base + start, base + start + trimmed.len(), kind);
                    if let Some(frame) = stack.last_mut() {
                        if frame.expect_key {
                            frame.expect_key = false;
                        }
                    }
                }
                if end == start {
                    end += clen;
                }
                pos = end;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Outline
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineKind {
    Map,
    List,
    Scalar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNode {
    pub label: String,
    pub value_preview: Option<String>,
    /// Zero-based line number.
    pub line: usize,
    pub kind: OutlineKind,
    pub children: Vec<OutlineNode>,
}

/// Flattened outline row for rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatOutline {
    pub depth: usize,
    pub label: String,
    pub preview: Option<String>,
    pub line: usize,
    pub kind: OutlineKind,
    pub has_children: bool,
}

pub fn flatten_outline(nodes: &[OutlineNode], depth: usize, out: &mut Vec<FlatOutline>) {
    for node in nodes {
        out.push(FlatOutline {
            depth,
            label: node.label.clone(),
            preview: node.value_preview.clone(),
            line: node.line,
            kind: node.kind,
            has_children: !node.children.is_empty(),
        });
        flatten_outline(&node.children, depth + 1, out);
    }
}

/// Flatten an outline tree into render rows.
pub fn flatten_outline_nodes(nodes: &[OutlineNode]) -> Vec<FlatOutline> {
    let mut out = Vec::new();
    flatten_outline(nodes, 0, &mut out);
    out
}

fn preview_of(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut out: String = trimmed.chars().take(36).collect();
    if trimmed.chars().count() > 36 {
        out.push('…');
    }
    out
}

fn indent_of(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

struct FlatEntry {
    indent: usize,
    node: OutlineNode,
}

fn build_tree(entries: Vec<FlatEntry>) -> Vec<OutlineNode> {
    let mut roots: Vec<OutlineNode> = Vec::new();
    let mut stack: Vec<(usize, OutlineNode)> = Vec::new();
    let attach = |node: OutlineNode, roots: &mut Vec<OutlineNode>, stack: &mut Vec<(usize, OutlineNode)>| {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(node);
            if parent.kind == OutlineKind::Scalar {
                parent.kind = OutlineKind::Map;
            }
        } else {
            roots.push(node);
        }
    };
    for entry in entries {
        while let Some((indent, _)) = stack.last() {
            if entry.indent <= *indent {
                let (_, node) = stack.pop().unwrap();
                attach(node, &mut roots, &mut stack);
            } else {
                break;
            }
        }
        stack.push((entry.indent, entry.node));
    }
    while let Some((_, node)) = stack.pop() {
        attach(node, &mut roots, &mut stack);
    }
    roots
}

pub fn outline(text: &str) -> Vec<OutlineNode> {
    yaml_outline(text)
}

fn yaml_outline(text: &str) -> Vec<OutlineNode> {
    let mut entries = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    for (idx, raw) in lines.iter().enumerate() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed == "---"
            || trimmed == "..."
        {
            continue;
        }
        let indent = indent_of(line);
        let mut rest = trimmed;
        let mut list_item = false;
        if rest == "-" || rest.starts_with("- ") {
            list_item = true;
            rest = rest[1..].trim_start();
        }
        let node = if let Some((key_len, colon)) = detect_mapping_key(rest) {
            let key = rest[..key_len].trim();
            let value = rest[colon + 1..].trim();
            let label = key.trim_matches(|c| c == '"' || c == '\'').to_string();
            if value.is_empty() {
                let next_is_list = lines
                    .iter()
                    .skip(idx + 1)
                    .map(|l| l.trim())
                    .find(|l| !l.is_empty() && !l.starts_with('#'))
                    .is_some_and(|l| l == "-" || l.starts_with("- "));
                OutlineNode {
                    label,
                    value_preview: None,
                    line: idx,
                    kind: if next_is_list { OutlineKind::List } else { OutlineKind::Map },
                    children: Vec::new(),
                }
            } else if value == "|" || value == ">" || value == "|-" || value == ">-" {
                OutlineNode {
                    label,
                    value_preview: Some("multiline".into()),
                    line: idx,
                    kind: OutlineKind::Scalar,
                    children: Vec::new(),
                }
            } else {
                OutlineNode {
                    label,
                    value_preview: Some(preview_of(value)),
                    line: idx,
                    kind: OutlineKind::Scalar,
                    children: Vec::new(),
                }
            }
        } else if list_item {
            let preview = preview_of(rest);
            OutlineNode {
                label: format!("- {}", preview),
                value_preview: None,
                line: idx,
                kind: OutlineKind::Scalar,
                children: Vec::new(),
            }
        } else {
            continue;
        };
        entries.push(FlatEntry { indent, node });
    }
    build_tree(entries)
}

// ---------------------------------------------------------------------------
// Folding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldLine {
    pub start_line: usize,
    pub end_line: usize,
}

pub fn fold_ranges(text: &str) -> Vec<FoldLine> {
    yaml_folds(text)
}

fn yaml_folds(text: &str) -> Vec<FoldLine> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (idx, raw) in lines.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = indent_of(raw);
        let mut end = idx;
        for (j, next) in lines.iter().enumerate().skip(idx + 1) {
            let nt = next.trim();
            if nt.is_empty() || nt.starts_with('#') {
                continue;
            }
            if indent_of(next) > indent {
                end = j;
            } else {
                break;
            }
        }
        if end > idx {
            out.push(FoldLine { start_line: idx, end_line: end });
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Bracket matching
// ---------------------------------------------------------------------------

fn bracket_open(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

fn bracket_close(ch: char) -> Option<char> {
    match ch {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

/// Find the matching bracket pair around `offset` (0-based byte offset). The
/// offset may point at the opening/closing bracket or immediately after it.
/// Brackets inside quotes and comments are ignored.
pub fn matching_bracket(text: &str, offset: usize) -> Option<(usize, usize)> {
    let offset = offset.min(text.len());
    // Build list of bracket positions outside strings/comments.
    let mut brackets: Vec<(usize, char)> = Vec::new();
    let mut quote: Option<char> = None;
    for (idx, ch) in text.char_indices() {
        if let Some(q) = quote {
            if q == '"' && ch == '\\' {
                quote = None; // crude escape skip: next char handled as code, re-enter cycle safely
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '#' => {
                // Skip to end of line for YAML comments.
                if let Some(nl) = text[idx..].find('\n') {
                    // Can't easily skip inside for loop; mark by checking line start below.
                    let _ = nl;
                }
            }
            _ => {}
        }
        if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}') {
            // Ignore commented brackets on the same line after '#'.
            let line_start = text[..idx].rfind('\n').map(|p| p + 1).unwrap_or(0);
            let line_prefix = &text[line_start..idx];
            let hash_pos = comment_start(&format!("{}{}", line_prefix, ch))
                .or_else(|| find_hash(line_prefix));
            if hash_pos.is_none() {
                brackets.push((idx, ch));
            }
        }
    }
    let mut stack: Vec<(usize, char)> = Vec::new();
    for (idx, ch) in &brackets {
        if let Some(close) = bracket_open(*ch) {
            stack.push((*idx, close));
        } else if let Some(_open) = bracket_close(*ch) {
            if let Some((open_idx, expected)) = stack.pop() {
                if expected == *ch {
                    if *idx == offset
                        || *idx + ch.len_utf8() == offset
                        || open_idx == offset
                        || open_idx + 1 == offset
                    {
                        return Some((open_idx, *idx));
                    }
                } else if let Some(pos) = stack.iter().rposition(|(_, e)| *e == *ch) {
                    let (open_idx, _) = stack[pos];
                    stack.truncate(pos);
                    if *idx == offset
                        || *idx + ch.len_utf8() == offset
                        || open_idx == offset
                        || open_idx + 1 == offset
                    {
                        return Some((open_idx, *idx));
                    }
                }
            }
        }
    }
    None
}

fn find_hash(prefix: &str) -> Option<usize> {
    prefix.find('#')
}

/// Indentation (in spaces) suggested for a new line after `line_before`.
pub fn indent_for_newline(line_before: &str) -> String {
    let indent = indent_of(line_before);
    let trimmed = line_before.trim_end();
    let trimmed_start = trimmed.trim_start();
    if let Some(rest) = trimmed_start.strip_prefix("- ") {
        if rest.trim_end().ends_with(':') {
            return " ".repeat(indent + 4);
        }
        return " ".repeat(indent + 2);
    }
    if trimmed_start.ends_with(':') {
        return " ".repeat(indent + 2);
    }
    " ".repeat(indent)
}

// ---------------------------------------------------------------------------
// Completion
// ---------------------------------------------------------------------------

/// Data the completion/hover providers know about the current workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownIds {
    pub profiles: Vec<String>,
    pub themes: Vec<String>,
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionEntry {
    /// Text inserted into the document.
    pub label: String,
    /// Short description shown next to the item.
    pub detail: String,
}

const ROOT_FIELDS: &[&str] = &[
    "schema_version",
    "id",
    "kind",
    "name",
    "description",
    "extends",
    "tags",
    "favorite",
    "icon",
    "icon_color",
    "icons",
    "metadata",
    "connection",
    "terminal",
    "appearance",
    "quick_commands",
    "runtime",
    "secrets",
    "mcp_server",
    "app",
    "workspace",
    "status_bar",
    "keymap",
    "logging",
];

const CONNECTION_FIELDS: &[&str] = &[
    "type",
    "host",
    "port",
    "username",
    "auth",
    "shell",
    "cwd",
    "env",
    "args",
    "command",
    "device",
    "baud_rate",
    "data_bits",
    "stop_bits",
    "parity",
    "flow_control",
    "distro",
    "user",
    "jump_hosts",
    "known_hosts",
    "keepalive",
    "forwards",
];

const TERMINAL_FIELDS: &[&str] = &[
    "cwd",
    "env",
    "scrollback_lines",
    "encoding",
    "local_echo",
    "line_ending",
    "cursor_shape",
    "cursor_blink",
    "bracketed_paste",
    "mouse_reporting",
    "bell",
    "copy_on_select",
];

const APPEARANCE_FIELDS: &[&str] = &["theme", "font_family", "font_size", "line_height", "opacity", "padding"];

const QUICK_COMMAND_FIELDS: &[&str] = &["id", "name", "description", "command", "parameters", "confirm", "target", "shortcut"];
const PARAMETER_FIELDS: &[&str] = &["name", "description", "required", "choices", "default"];
const RUNTIME_FIELDS: &[&str] = &["restart_on_profile_change", "reconnect", "restore", "logging"];
const RECONNECT_FIELDS: &[&str] = &["enabled", "max_retries", "initial_backoff_ms", "max_backoff_ms"];
const RESTORE_FIELDS: &[&str] = &["enabled", "include_scrollback", "max_scrollback_mb"];
const AUTH_FIELDS: &[&str] = &[
    "method",
    "password_secret",
    "private_key",
    "private_key_secret",
    "passphrase_secret",
    "key_secret",
    "agent",
];
const SHELL_FIELDS: &[&str] = &["preset", "args", "path", "env"];
const APP_FIELDS: &[&str] = &["locale", "theme", "editor", "font", "density", "reduce_motion"];
const FONT_FIELDS: &[&str] = &["ui", "mono", "cjk_fallback", "ui_size", "mono_size", "line_height", "ligatures"];
const WORKSPACE_FIELDS: &[&str] = &[
    "restore_layout",
    "sidebar_width",
    "sidebar_collapsed",
    "bottom_bar_height",
    "bottom_bar_hidden",
    "default_profile",
    "open_profiles",
];
const MCP_FIELDS: &[&str] = &["enabled", "transports", "http", "permissions"];
const KEYMAP_FIELDS: &[&str] = &["preset", "bindings"];
const LOGGING_FIELDS: &[&str] = &["level", "terminal_input", "environment"];

/// Field names valid directly under `path` (leaf-to-root search on the last key).
pub fn fields_for_path(path: &[String]) -> &'static [&'static str] {
    let last = path.last().map(String::as_str).unwrap_or("");
    let prev = path.iter().rev().nth(1).map(String::as_str).unwrap_or("");
    match last {
        "" => ROOT_FIELDS,
        "connection" => CONNECTION_FIELDS,
        "terminal" => TERMINAL_FIELDS,
        "appearance" => APPEARANCE_FIELDS,
        "quick_commands" => QUICK_COMMAND_FIELDS,
        "parameters" => PARAMETER_FIELDS,
        "runtime" => RUNTIME_FIELDS,
        "reconnect" => RECONNECT_FIELDS,
        "restore" => RESTORE_FIELDS,
        "auth" => AUTH_FIELDS,
        "shell" => SHELL_FIELDS,
        "app" => APP_FIELDS,
        "font" => FONT_FIELDS,
        "workspace" => WORKSPACE_FIELDS,
        "mcp_server" => MCP_FIELDS,
        "keymap" => KEYMAP_FIELDS,
        "logging" => LOGGING_FIELDS,
        "status_bar" => &["fields"],
        "http" | "permissions" => if prev == "mcp_server" { &["bind", "auth", "default", "tools"] } else { &[] },
        "metadata" | "env" | "secrets" | "tags" | "extends" | "keepalive" | "forwards" => &[],
        _ => ROOT_FIELDS,
    }
}

fn value_candidates(key: &str, path: &[String], known: &KnownIds) -> Vec<String> {
    let join = path.join(".");
    let mut out: Vec<String> = match key {
        "type" if path.iter().any(|p| p == "connection") => {
            vec!["local", "ssh", "wsl", "serial", "telnet"].into_iter().map(String::from).collect()
        }
        "theme" => {
            let mut themes = known.themes.clone();
            for builtin in ["graphite-dark", "paper-light"] {
                if !themes.iter().any(|t| t == builtin) {
                    themes.push(builtin.to_string());
                }
            }
            themes
        }
        "target" => vec!["active", "all-splits", "ask"].into_iter().map(String::from).collect(),
        "preset" if path.iter().any(|p| p == "shell") => vec![
            "auto", "pwsh", "powershell", "cmd", "bash", "zsh", "fish", "git-bash",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        "extends" => known.profiles.clone(),
        "encoding" => vec!["utf-8", "utf-16le", "utf-16be", "latin1"].into_iter().map(String::from).collect(),
        "method" => vec!["password", "private_key", "agent", "keyboard-interactive", "certificate"]
            .into_iter()
            .map(String::from)
            .collect(),
        "cursor_shape" => vec!["block", "beam", "underline"].into_iter().map(String::from).collect(),
        "line_ending" => vec!["auto", "lf", "crlf", "cr"].into_iter().map(String::from).collect(),
        "bell" => vec!["visual", "audible", "none"].into_iter().map(String::from).collect(),
        "mouse_reporting" => vec!["auto", "always", "never"].into_iter().map(String::from).collect(),
        "transports" => vec!["stdio", "streamable-http"].into_iter().map(String::from).collect(),
        "default" if join.contains("permissions") => vec!["allow", "deny"].into_iter().map(String::from).collect(),
        "density" => vec!["compact", "cozy", "comfortable"].into_iter().map(String::from).collect(),
        "restart_on_profile_change" => vec!["prompt", "restart", "ignore"].into_iter().map(String::from).collect(),
        "cursor_blink"
        | "confirm"
        | "favorite"
        | "enabled"
        | "required"
        | "local_echo"
        | "bracketed_paste"
        | "restore_layout"
        | "sidebar_collapsed"
        | "bottom_bar_hidden"
        | "reduce_motion"
        | "ligatures"
        | "include_scrollback"
        | "terminal_input"
        | "environment"
        | "copy_on_select" => vec!["true", "false"].into_iter().map(String::from).collect(),
        _ => Vec::new(),
    };
    if key == "id" && path.iter().any(|p| p == "quick_commands") {
        out = known.commands.clone();
    }
    out
}

/// Extract the word being typed ending at `cursor` and its start byte offset.
pub fn word_at_cursor(text: &str, cursor: usize) -> (usize, &str) {
    let cursor = cursor.min(text.len());
    let prefix = &text[..cursor];
    let start = prefix
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_word_char(*ch))
        .last()
        .map(|(idx, _)| idx)
        .unwrap_or(cursor);
    (start, &text[start..cursor])
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':')
}

/// Find the mapping key of a YAML line (`key:`).
fn line_key(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let rest = if trimmed == "-" || trimmed.starts_with("- ") {
        trimmed[1..].trim_start()
    } else {
        trimmed
    };
    detect_mapping_key(rest).map(|(len, _)| rest[..len].trim().trim_matches(|c| c == '"' || c == '\'').to_string())
}

/// Ancestor key path for the line at `line_idx`.
fn yaml_path_before(lines: &[&str], line_idx: usize) -> Vec<String> {
    let current_indent = lines.get(line_idx).map(|l| indent_of(l.trim_end())).unwrap_or(0);
    let mut stack: Vec<(usize, String)> = Vec::new();
    for raw in lines.iter().take(line_idx) {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" {
            continue;
        }
        let indent = indent_of(line);
        while let Some((ind, _)) = stack.last() {
            if indent <= *ind {
                stack.pop();
            } else {
                break;
            }
        }
        if let Some(key) = line_key(line) {
            stack.push((indent, key));
        }
    }
    // Siblings at the current line's indent are not ancestors.
    while let Some((ind, _)) = stack.last() {
        if *ind >= current_indent {
            stack.pop();
        } else {
            break;
        }
    }
    stack.into_iter().map(|(_, k)| k).collect()
}

/// Compute context-aware completions at `cursor` (byte offset).
///
/// Suggests mapping keys valid under the current path when the cursor is in
/// key position, and enum values / known Profile ids / theme ids in value
/// position. Returns entries already filtered by the typed prefix.
pub fn completion_entries(text: &str, cursor: usize, known: &KnownIds) -> Vec<CompletionEntry> {
    let cursor = cursor.min(text.len());
    let line_start = text[..cursor].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let line_prefix = &text[line_start..cursor];
    let lines: Vec<&str> = text.lines().collect();
    let line_idx = text[..line_start].matches('\n').count();

    // Comments never complete.
    if let Some(hash) = comment_start(line_prefix) {
        if hash < line_prefix.len() {
            return Vec::new();
        }
    }
    let (word_start, word) = word_at_cursor(text, cursor);
    let before_word = &line_prefix[..word_start.saturating_sub(line_start)];

    // Determine whether the cursor is in value position: a colon followed by
    // space (or end) before the word.
    let mut value_colon = None;
    let bytes = before_word.as_bytes();
    for (idx, b) in bytes.iter().enumerate() {
        if *b == b':' {
            let next = bytes.get(idx + 1);
            if next.is_none() || matches!(next, Some(b' ') | Some(b'\t')) {
                value_colon = Some(idx);
                break;
            }
        }
    }

    let mut path = yaml_path_before(&lines, line_idx);

    let lower = word.to_lowercase();
    let mut out: Vec<CompletionEntry> = Vec::new();
    match value_colon {
        Some(colon_idx) => {
            // Value position: the key is the text before the colon.
            let mut key_part = before_word[..colon_idx].trim();
            if let Some(stripped) = key_part.strip_prefix("- ") {
                key_part = stripped.trim();
            }
            let cleaned_key = key_part.trim_end_matches(':').trim().trim_matches(|c| c == '"' || c == '\'');
            // List item values (`- value`) inherit the parent key.
            let key = if cleaned_key.is_empty() {
                path.last().cloned().unwrap_or_default()
            } else {
                cleaned_key.to_string()
            };
            if !cleaned_key.is_empty() {
                path.push(cleaned_key.to_string());
            }
            for value in value_candidates(&key, &path, known) {
                if value.to_lowercase().starts_with(&lower) {
                    out.push(CompletionEntry {
                        label: value,
                        detail: crate::i18n::t_args(
                            "editor.value_suggestion",
                            &[("key", key.clone())],
                        ),
                    });
                }
            }
        }
        None => {
            // Key position: only when the line prefix is whitespace / list dash / partial word.
            let trimmed_before = before_word.trim();
            if trimmed_before == "-" {
                // List item value (`extends:\n  - <id>`): inherit the parent key.
                let key = path.last().cloned().unwrap_or_default();
                for value in value_candidates(&key, &path, known) {
                    if value.to_lowercase().starts_with(&lower) {
                        out.push(CompletionEntry {
                            label: value.clone(),
                            detail: crate::i18n::t_args(
                                "editor.value_suggestion",
                                &[("key", key.clone())],
                            ),
                        });
                    }
                }
                out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
                out.dedup_by(|a, b| a.label == b.label);
                return out;
            }
            if !trimmed_before.is_empty() {
                return Vec::new();
            }
            for field in fields_for_path(&path) {
                if field.to_lowercase().starts_with(&lower) {
                    let detail = lookup_doc(field, &path).map(localized_doc).unwrap_or_default();
                    out.push(CompletionEntry { label: field.to_string(), detail });
                }
            }
        }
    }
    out.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    out.dedup_by(|a, b| a.label == b.label);
    out
}

// ---------------------------------------------------------------------------
// Hover documentation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct FieldDoc {
    pub key: &'static str,
    pub doc: &'static str,
    pub default: Option<&'static str>,
    pub example: Option<&'static str>,
}

const FIELD_DOCS: &[FieldDoc] = &[
    FieldDoc { key: "schema_version", doc: "Profile 架构版本，当前为 1。", default: Some("1"), example: None },
    FieldDoc { key: "id", doc: "Profile 的唯一标识（同一 Registry 内不可重复）。", default: None, example: Some("dev-server") },
    FieldDoc { key: "kind", doc: "Profile 类型：global / terminal / theme。", default: None, example: Some("terminal") },
    FieldDoc { key: "name", doc: "显示名称。", default: None, example: Some("开发服务器") },
    FieldDoc { key: "description", doc: "Profile 说明文字。", default: None, example: None },
    FieldDoc { key: "extends", doc: "继承的父 Profile ID 列表，后面的字段覆盖父级。", default: None, example: Some("[base-ssh]") },
    FieldDoc { key: "tags", doc: "标签列表，用于分组与搜索。", default: None, example: Some("[work, linux]") },
    FieldDoc { key: "favorite", doc: "是否在侧栏收藏。", default: Some("false"), example: Some("true") },
    FieldDoc { key: "icon", doc: "内置语义图标名，覆盖自动识别的 Shell/Profile 徽标：git-bash / bash / cmd / powershell / pwsh / wsl / ubuntu / debian / ssh / serial / telnet / terminal / local / server；或 custom:<name> 引用 Profile 同目录 icons/<name>.svg（由 Core 安全校验，≤64 KiB，禁止脚本/外部引用）。未知名称回退自动识别。", default: None, example: Some("ubuntu") },
    FieldDoc { key: "icon_color", doc: "可选徽标颜色，覆盖主题 icons 调色板与内置默认色；格式 #RRGGBB 或 #RRGGBBAA。", default: None, example: Some("#E95420") },
    FieldDoc { key: "icons", doc: "主题图标调色板（kind: theme）：shell.git_bash / shell.bash / shell.cmd / shell.powershell / shell.pwsh / shell.local / shell.wsl / shell.ubuntu / shell.debian / shell.ssh / shell.serial / shell.telnet / icon.foreground；缺失项回退内置默认，按 extends 深合并。", default: None, example: Some("{ shell.ssh: \"#2F855A\" }") },
    FieldDoc { key: "metadata", doc: "自定义元数据键值。", default: None, example: None },
    FieldDoc { key: "connection", doc: "连接配置：local / ssh / wsl / serial / telnet。", default: None, example: None },
    FieldDoc { key: "type", doc: "连接类型：local、ssh、wsl、serial、telnet。", default: None, example: Some("ssh") },
    FieldDoc { key: "host", doc: "SSH / Telnet 目标主机名或 IP。", default: None, example: Some("example.com") },
    FieldDoc { key: "port", doc: "目标端口（1–65535）。SSH 默认 22，Telnet 默认 23。", default: Some("22"), example: None },
    FieldDoc { key: "username", doc: "SSH 登录用户名。", default: None, example: Some("deploy") },
    FieldDoc { key: "auth", doc: "SSH 认证配置；密码/token 只能使用 secret:// 引用。", default: None, example: None },
    FieldDoc { key: "method", doc: "认证方式：password / private_key / agent / keyboard-interactive / certificate。", default: None, example: Some("password") },
    FieldDoc { key: "password_secret", doc: "密码的 secret:// 引用，禁止明文。", default: None, example: Some("secret://ssh/dev-server/password") },
    FieldDoc { key: "private_key", doc: "私钥文件路径。", default: None, example: Some("~/.ssh/id_ed25519") },
    FieldDoc { key: "passphrase_secret", doc: "私钥口令的 secret:// 引用。", default: None, example: None },
    FieldDoc { key: "shell", doc: "本地/WSL Shell 配置（preset 与 args）。", default: None, example: None },
    FieldDoc { key: "preset", doc: "Shell 模板：auto / pwsh / powershell / cmd / bash / zsh / fish / git-bash。", default: Some("auto"), example: Some("pwsh") },
    FieldDoc { key: "args", doc: "启动参数列表。", default: None, example: Some("[\"-NoLogo\"]") },
    FieldDoc { key: "distro", doc: "WSL 发行版名称，省略时使用默认发行版。", default: None, example: Some("Ubuntu") },
    FieldDoc { key: "device", doc: "串口设备路径（如 COM3 或 /dev/ttyUSB0）。", default: None, example: Some("COM3") },
    FieldDoc { key: "baud_rate", doc: "串口波特率。", default: Some("115200"), example: None },
    FieldDoc { key: "terminal", doc: "终端公共配置。", default: None, example: None },
    FieldDoc { key: "cwd", doc: "初始工作目录。", default: Some("用户主目录"), example: Some("~/projects/app") },
    FieldDoc { key: "env", doc: "显式环境变量表。", default: Some("{}"), example: Some("{ EDITOR: nvim }") },
    FieldDoc { key: "scrollback_lines", doc: "滚动历史行数上限。", default: Some("10000"), example: None },
    FieldDoc { key: "encoding", doc: "终端编码。", default: Some("utf-8"), example: None },
    FieldDoc { key: "cursor_shape", doc: "光标形状：block / beam / underline。", default: Some("block"), example: None },
    FieldDoc { key: "cursor_blink", doc: "光标是否闪烁。", default: Some("true"), example: None },
    FieldDoc { key: "bracketed_paste", doc: "是否启用括号粘贴模式。", default: Some("true"), example: None },
    FieldDoc { key: "appearance", doc: "外观覆盖（主题、字体等）；未指定字段继承全局。", default: None, example: None },
    FieldDoc { key: "theme", doc: "主题 ID（引用 kind: theme 的 Profile）。", default: Some("graphite-dark"), example: Some("paper-light") },
    FieldDoc { key: "font_family", doc: "终端/编辑器等宽字体族。", default: Some("JetBrains Mono"), example: Some("Cascadia Code") },
    FieldDoc { key: "font_size", doc: "字体大小（逻辑像素）。", default: Some("13"), example: Some("14") },
    FieldDoc { key: "line_height", doc: "行高倍率。", default: Some("1.25"), example: Some("1.35") },
    FieldDoc { key: "opacity", doc: "终端表面背景透明度（0.5–1.0，默认 1.0）；文字与选区保持不透明。", default: Some("1.0"), example: Some("0.85") },
    FieldDoc { key: "padding", doc: "终端内边距（0–64 逻辑像素，默认 12）；影响终端网格尺寸。", default: Some("12"), example: Some("16") },
    FieldDoc { key: "quick_commands", doc: "快速命令列表；显示在底部命令栏的 chips 行。", default: None, example: None },
    FieldDoc { key: "command", doc: "命令模板，支持 ${name} 参数占位符。", default: None, example: Some("kubectl logs -f ${deployment}") },
    FieldDoc { key: "parameters", doc: "命令参数定义列表。", default: None, example: None },
    FieldDoc { key: "confirm", doc: "执行前是否需要二次确认。", default: Some("false"), example: Some("true") },
    FieldDoc { key: "target", doc: "发送目标：active / all-splits / ask。", default: Some("active"), example: Some("all-splits") },
    FieldDoc { key: "shortcut", doc: "可选快捷键。", default: None, example: Some("Ctrl+Alt+L") },
    FieldDoc { key: "runtime", doc: "运行时策略：重连、恢复与日志。", default: None, example: None },
    FieldDoc { key: "reconnect", doc: "断线重连策略。", default: None, example: None },
    FieldDoc { key: "enabled", doc: "是否启用该能力。", default: Some("false"), example: Some("true") },
    FieldDoc { key: "max_retries", doc: "最大重试次数。", default: Some("5"), example: None },
    FieldDoc { key: "initial_backoff_ms", doc: "首次重试退避（毫秒）。", default: Some("1000"), example: None },
    FieldDoc { key: "max_backoff_ms", doc: "最大重试退避（毫秒）。", default: Some("30000"), example: None },
    FieldDoc { key: "restore", doc: "会话恢复策略。", default: None, example: None },
    FieldDoc { key: "include_scrollback", doc: "恢复时是否包含滚动回放内容。", default: Some("true"), example: None },
    FieldDoc { key: "mcp_server", doc: "对外 MCP Server 配置（传输、认证、工具权限）。", default: None, example: None },
    FieldDoc { key: "transports", doc: "启用的传输：stdio / streamable-http。", default: None, example: None },
    FieldDoc { key: "permissions", doc: "工具权限策略：default / allow / deny。", default: None, example: None },
    FieldDoc { key: "app", doc: "全局应用配置（仅 global Profile）。", default: None, example: None },
    FieldDoc { key: "locale", doc: "界面语言。", default: Some("zh-CN"), example: None },
    FieldDoc { key: "editor", doc: "外部编辑器命令模板（支持 {path} 占位，缺省时在末尾追加文件路径）；缺省回退 DOTTERM_EDITOR / EDITOR / 系统默认打开方式。", default: None, example: Some("code -g {path}") },
    FieldDoc { key: "font", doc: "字体配置：ui / mono / cjk_fallback / ui_size / mono_size / line_height。", default: None, example: None },
    FieldDoc { key: "mono", doc: "等宽字体族（终端与编辑器）。", default: Some("JetBrains Mono"), example: Some("Consolas") },
    FieldDoc { key: "cjk_fallback", doc: "中文字体回退列表。", default: Some("Microsoft YaHei UI"), example: None },
    FieldDoc { key: "density", doc: "界面密度：compact / cozy / comfortable。", default: Some("compact"), example: None },
    FieldDoc { key: "workspace", doc: "GUI 布局持久化（侧栏宽度、折叠、底部命令栏高度、默认终端）。", default: None, example: None },
    FieldDoc { key: "sidebar_width", doc: "左侧 Profile 栏宽度，范围 180–480。", default: Some("240"), example: None },
    FieldDoc { key: "sidebar_collapsed", doc: "侧栏是否完全隐藏（宽度 0）；默认 true（默认收起）。", default: Some("true"), example: None },
    FieldDoc { key: "bottom_bar_height", doc: "底部命令栏高度，范围 96–320。", default: Some("108"), example: None },
    FieldDoc { key: "default_profile", doc: "默认终端 Profile ID：启动时自动打开，顶部 + / 新建终端也使用它。", default: None, example: Some("local-default") },
    FieldDoc { key: "open_profiles", doc: "当前打开的会话 Profile 列表；重启 GUI 后按此列表重连恢复。", default: Some("[]"), example: Some("[gui-local, gui-second]") },
    FieldDoc { key: "restore_layout", doc: "启动时是否恢复工作区布局。", default: Some("true"), example: None },
    FieldDoc { key: "status_bar", doc: "底部状态栏已移除；该配置段保留解析但不再渲染。", default: None, example: None },
    FieldDoc { key: "fields", doc: "状态栏显示的字段列表。", default: None, example: Some("[profile, session_state]") },
    FieldDoc { key: "keymap", doc: "快捷键配置；bindings 列表可覆盖默认键位。", default: None, example: None },
    FieldDoc { key: "logging", doc: "日志配置。", default: None, example: None },
];

pub fn all_field_docs() -> &'static [FieldDoc] {
    FIELD_DOCS
}

pub fn lookup_doc(key: &str, path: &[String]) -> Option<&'static FieldDoc> {
    // Disambiguate generic keys by parent path where the meaning differs.
    if key == "enabled" && path.iter().any(|p| p == "reconnect") {
        if let Some(doc) = FIELD_DOCS.iter().find(|d| d.key == "reconnect") {
            return FIELD_DOCS.iter().find(|d| d.key == "enabled").or(Some(doc));
        }
    }
    if key == "theme" {
        return FIELD_DOCS.iter().find(|d| d.key == "theme");
    }
    FIELD_DOCS.iter().find(|d| d.key == key)
}

/// Markdown hover text for the field at `cursor` (byte offset), if known.
pub fn hover_markdown(text: &str, cursor: usize) -> Option<String> {
    let cursor = cursor.min(text.len());
    let line_start = text[..cursor].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let line_end = text[cursor..].find('\n').map(|p| cursor + p).unwrap_or(text.len());
    let line = &text[line_start..line_end];
    let (_, word) = word_at_cursor(text, cursor);
    let word_trim = word.trim_matches(|c| c == '"' || c == '\'');
    let lines: Vec<&str> = text.lines().collect();
    let line_idx = text[..line_start].matches('\n').count();
    let mut path = yaml_path_before(&lines, line_idx);
    // Prefer the word under the cursor when it is a documented key; otherwise
    // fall back to the key of the current line (value hover).
    let key = if lookup_doc(word_trim, &path).is_some() {
        word_trim.to_string()
    } else {
        line_key(line)?
    };
    if key == "theme" {
        path.push("theme".into());
    }
    let doc = lookup_doc(&key, &path)?;
    let mut out = format!("**{}** — {}", doc.key, localized_doc(doc));
    if let Some(default) = doc.default {
        out.push_str(&format!("\n\n{}：`{}`", crate::i18n::t("editor.doc_default"), default));
    }
    if let Some(example) = doc.example {
        out.push_str(&format!("\n\n{}：`{}`", crate::i18n::t("editor.doc_example"), example));
    }
    Some(out)
}

/// Localized Profile editor field documentation via `editor.doc.<field>`
/// resources; the static Chinese registry text remains the fallback for keys
/// without a translation entry.
pub fn localized_doc(doc: &FieldDoc) -> String {
    let key = format!("editor.doc.{}", doc.key);
    let translated = crate::i18n::t(&key);
    if translated == key {
        doc.doc.to_string()
    } else {
        translated
    }
}

// ---------------------------------------------------------------------------
// Formatting (conservative)
// ---------------------------------------------------------------------------

fn format_yaml(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut stack: Vec<usize> = vec![0];
    let mut block_indent: Option<usize> = None;
    let mut last_nonblank_blank = false;

    for raw in text.lines() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(base) = block_indent {
            // Inside a literal/folded block scalar: keep content verbatim.
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                out.push(String::new());
                continue;
            }
            let indent = indent_of(raw);
            if indent > base {
                out.push(raw.trim_end().to_string());
                continue;
            }
            block_indent = None;
        }
        let trimmed_start = raw.trim_start();
        if trimmed_start.is_empty() {
            if !last_nonblank_blank {
                out.push(String::new());
                last_nonblank_blank = true;
            }
            continue;
        }
        last_nonblank_blank = false;
        let orig_indent = indent_of(raw);
        // Map original indentation columns onto 2-space levels.
        while stack.len() > 1 && *stack.last().unwrap() > orig_indent {
            stack.pop();
        }
        if orig_indent > *stack.last().unwrap() {
            stack.push(orig_indent);
        }
        let level = stack.len().saturating_sub(1);
        let mut content = trimmed_start.trim_end().to_string();
        // Normalize `key:value` to `key: value` for simple unquoted keys.
        if let Some(colon) = simple_colon(&content) {
            let (key, rest) = content.split_at(colon + 1);
            if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with(':') {
                content = format!("{} {}", key, rest);
            }
        }
        let normalized = format!("{}{}", "  ".repeat(level), content);
        // Track block scalar starts (`key: |` / `- |`, optional chomping).
        let trimmed_content = normalized.trim_start();
        let value_part = trimmed_content
            .split_once(": ")
            .map(|(_, v)| v)
            .unwrap_or(trimmed_content);
        let value_clean = value_part.trim();
        if value_clean == "|"
            || value_clean == ">"
            || value_clean == "|-"
            || value_clean == ">-"
            || value_clean == "|+"
            || value_clean == ">+"
        {
            block_indent = Some(orig_indent);
        }
        out.push(normalized);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    let mut result = out.join("\n");
    result.push('\n');
    result
}

/// Colon that separates a simple unquoted YAML key from its value (no space
/// after colon). Avoids URLs, comments, and quoted strings.
fn simple_colon(content: &str) -> Option<usize> {
    if content.starts_with('#') || content.starts_with('"') || content.starts_with('\'') {
        return None;
    }
    let body = content.strip_prefix("- ").unwrap_or(content);
    let offset = content.len() - body.len();
    if body.starts_with('[') || body.starts_with('{') {
        return None;
    }
    let idx = body.find(':')?;
    let next = body[idx + 1..].chars().next();
    if next.is_some() && !next.unwrap().is_whitespace() {
        // Avoid `://` inside values and `::` operators.
        if body[idx + 1..].starts_with('/') || next == Some(':') {
            return None;
        }
        // Only treat as key separator when the key looks like a plain key.
        let key = body[..idx].trim();
        if !key.is_empty()
            && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        {
            return Some(offset + idx);
        }
    }
    None
}

/// Format a YAML Profile document (never touches documents with syntax errors).
pub fn format_document(text: &str) -> Result<String, String> {
    // Never "format" documents with local syntax errors: it could corrupt them.
    let diagnostics = local_diagnostics(text);
    if diagnostics.iter().any(|d| d.severity == "error") {
        return Err(crate::i18n::t("editor.format_syntax_error"));
    }
    Ok(format_yaml(text))
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDiagnostic {
    pub severity: &'static str,
    pub code: &'static str,
    pub message: String,
    /// Zero-based line/column.
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

/// A normalized diagnostic row for the Problems panel and editor squiggles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticView {
    pub severity: String,
    pub code: String,
    pub message: String,
    pub source: String,
    /// Zero-based line/column.
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub pointer: String,
}

impl DiagnosticView {
    pub fn is_error(&self) -> bool {
        self.severity.eq_ignore_ascii_case("error")
    }

    pub fn location_label(&self) -> String {
        format!("L{}:{}", self.line + 1, self.column + 1)
    }
}

/// Map a Core `dotterm_protocol::Diagnostic` (1-based lines/columns) to a view model
/// with zero-based coordinates suitable for the editor.
pub fn diagnostic_view(d: &Diagnostic) -> DiagnosticView {
    DiagnosticView {
        severity: d.severity.to_ascii_lowercase(),
        code: d.code.clone(),
        message: d.message.clone(),
        source: d.source.clone(),
        line: d.start_line.saturating_sub(1),
        column: d.start_column.saturating_sub(1),
        end_line: d.end_line.saturating_sub(1).max(d.start_line.saturating_sub(1)),
        end_column: d.end_column.saturating_sub(1).max(d.start_column.saturating_sub(1)),
        pointer: d.pointer.clone(),
    }
}

pub fn local_to_view(d: &LocalDiagnostic) -> DiagnosticView {
    DiagnosticView {
        severity: d.severity.to_string(),
        code: d.code.to_string(),
        message: d.message.clone(),
        source: "editor".into(),
        line: d.line,
        column: d.column,
        end_line: d.end_line,
        end_column: d.end_column,
        pointer: String::new(),
    }
}

fn severity_rank(severity: &str) -> u8 {
    match severity.to_ascii_lowercase().as_str() {
        "error" => 0,
        "warning" => 1,
        "info" => 2,
        _ => 3,
    }
}

pub fn sort_diagnostics(views: &mut [DiagnosticView]) {
    views.sort_by(|a, b| {
        (severity_rank(&a.severity), a.line, a.column, a.message.as_str())
            .cmp(&(severity_rank(&b.severity), b.line, b.column, b.message.as_str()))
    });
}

/// Merge local syntax diagnostics with Core diagnostics (deduplicated).
pub fn merge_diagnostics(local: &[LocalDiagnostic], core: &[DiagnosticView]) -> Vec<DiagnosticView> {
    let mut out: Vec<DiagnosticView> = local.iter().map(local_to_view).collect();
    for view in core {
        if !out.iter().any(|existing| {
            existing.line == view.line
                && existing.column == view.column
                && existing.message == view.message
        }) {
            out.push(view.clone());
        }
    }
    sort_diagnostics(&mut out);
    out
}

/// Compute local YAML syntax diagnostics (mirrors the Core parser).
pub fn local_diagnostics(text: &str) -> Vec<LocalDiagnostic> {
    let mut out = Vec::new();
    match serde_yaml::from_str::<serde_yaml::Value>(text) {
        Ok(value) => {
            // Light semantic checks that do not require Core.
            if let Some(seq) = value.get("quick_commands").and_then(|v| v.as_sequence()) {
                let mut seen = HashSet::new();
                for item in seq {
                    if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                        if !seen.insert(id.to_string()) {
                            let line = find_line_containing(text, &format!("id: {id}")).unwrap_or(0);
                            out.push(LocalDiagnostic {
                                severity: "warning",
                                code: "duplicate_command_id",
                                message: crate::i18n::t_args(
                                    "editor.duplicate_quick_command",
                                    &[("id", id.to_string())],
                                ),
                                line: line as u32,
                                column: 0,
                                end_line: line as u32,
                                end_column: 1,
                            });
                        }
                    }
                }
            }
        }
        Err(err) => {
            let location = err.location();
            let (line, col) = match location {
                Some(loc) => (loc.line().saturating_sub(1) as u32, loc.column().saturating_sub(1) as u32),
                None => (0, 0),
            };
            out.push(LocalDiagnostic {
                severity: "error",
                code: "syntax",
                message: err.to_string(),
                line,
                column: col,
                end_line: line,
                end_column: col + 1,
            });
        }
    }
    out
}

fn find_line_containing(text: &str, needle: &str) -> Option<usize> {
    text.lines().position(|line| line.trim().starts_with(needle))
}

// ---------------------------------------------------------------------------
// Secret references
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRef {
    /// Zero-based line number.
    pub line: usize,
    /// Byte range in the whole document.
    pub start: usize,
    pub end: usize,
    pub uri: String,
    pub namespace: String,
}

fn is_uri_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/' | ':' | '@' | '%' | '+' | '~')
}

/// Find all `secret://` references in a Profile document.
pub fn secret_refs(text: &str) -> Vec<SecretRef> {
    let mut out = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find("secret://") {
        let start = search_from + rel;
        let mut end = start;
        for (offset, ch) in text[start..].char_indices() {
            if offset == 0 || is_uri_char(ch) {
                end = start + offset + ch.len_utf8();
            } else {
                break;
            }
        }
        // Trim trailing punctuation characters that are rarely part of a URI.
        let uri = text[start..end].trim_end_matches(['.', ',', ';', ')']).to_string();
        let end = start + uri.len();
        let line = text[..start].matches('\n').count();
        let namespace = uri
            .strip_prefix("secret://")
            .unwrap_or(&uri)
            .split('/')
            .next()
            .unwrap_or("")
            .to_string();
        out.push(SecretRef { line, start, end, uri, namespace });
        search_from = end.max(start + "secret://".len());
        if search_from >= text.len() {
            break;
        }
    }
    out
}

/// Remove a secret reference from the document. Quoted references become an
/// empty string (`""`); unquoted references are replaced with `""` as well so
/// the key remains valid YAML.
pub fn clear_secret_ref(text: &str, reference: &SecretRef) -> String {
    let mut out = String::with_capacity(text.len());
    let start = reference.start.min(text.len());
    let end = reference.end.min(text.len()).max(start);
    out.push_str(&text[..start]);
    let quoted = text[..start].ends_with('"')
        || text[..start].ends_with('\'')
        || text[end..].starts_with('"')
        || text[end..].starts_with('\'');
    if !quoted {
        out.push_str("\"\"");
    }
    out.push_str(&text[end..]);
    out
}

// ---------------------------------------------------------------------------
// Save state and conflict merging
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    Unsaved,
    Saving,
    Error(String),
    Conflict,
}

impl SaveState {
    pub fn label(&self) -> String {
        match self {
            Self::Saved => "Saved".into(),
            Self::Unsaved => "Unsaved".into(),
            Self::Saving => "Saving…".into(),
            Self::Error(message) => format!("Error: {message}"),
            Self::Conflict => "Conflict".into(),
        }
    }

    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    pub text: String,
    pub conflicts: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    base_start: usize,
    base_end: usize,
    lines: Vec<String>,
}

fn diff_hunks(base: &[String], other: &[String]) -> Vec<Hunk> {
    if base == other {
        return Vec::new();
    }
    // Guard against quadratic blow-up on huge files.
    if base.len().saturating_mul(other.len()) > 4_000_000 {
        return vec![Hunk {
            base_start: 0,
            base_end: base.len(),
            lines: other.to_vec(),
        }];
    }
    let n = base.len();
    let m = other.len();
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if base[i] == other[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    // Reconstruct matched pairs.
    let mut matches: Vec<(usize, usize)> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < n && j < m {
        if base[i] == other[j] {
            matches.push((i, j));
            i += 1;
            j += 1;
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let mut hunks = Vec::new();
    let (mut pi, mut pj) = (0usize, 0usize);
    for (mi, mj) in matches.into_iter().chain(std::iter::once((n, m))) {
        if mi > pi || mj > pj {
            hunks.push(Hunk {
                base_start: pi,
                base_end: mi,
                lines: other[pj..mj].to_vec(),
            });
        }
        pi = mi + 1;
        pj = mj + 1;
    }
    // A trailing insertion after the last base line.
    if pi <= n && pj < m {
        hunks.push(Hunk {
            base_start: n,
            base_end: n,
            lines: other[pj..].to_vec(),
        });
    }
    hunks.retain(|h| h.base_start < h.base_end || !h.lines.is_empty());
    hunks
}

fn overlaps(a: &Hunk, b: &Hunk) -> bool {
    if a.base_start == a.base_end && b.base_start == b.base_end {
        return a.base_start == b.base_start;
    }
    a.base_start < b.base_end.max(b.base_start + usize::from(b.base_start == b.base_end))
        && b.base_start < a.base_end.max(a.base_start + usize::from(a.base_start == a.base_end))
}

/// Line-based three-way merge (`base` = last loaded revision, `ours` = editor
/// buffer, `theirs` = disk). Non-overlapping edits merge cleanly; overlapping
/// edits are kept with standard conflict markers and counted.
pub fn three_way_merge(base: &str, ours: &str, theirs: &str) -> MergeOutcome {
    let base_lines: Vec<String> = base.lines().map(str::to_string).collect();
    let ours_lines: Vec<String> = ours.lines().map(str::to_string).collect();
    let theirs_lines: Vec<String> = theirs.lines().map(str::to_string).collect();
    let ours_hunks = diff_hunks(&base_lines, &ours_lines);
    let theirs_hunks = diff_hunks(&base_lines, &theirs_lines);

    let mut tagged: Vec<(u8, Hunk)> = Vec::new();
    tagged.extend(ours_hunks.into_iter().map(|h| (0u8, h)));
    tagged.extend(theirs_hunks.into_iter().map(|h| (1u8, h)));
    tagged.sort_by_key(|(tag, h)| (h.base_start, h.base_end, *tag));

    let mut out: Vec<String> = Vec::new();
    let mut pos = 0usize;
    let mut conflicts = 0usize;
    let mut idx = 0usize;
    while idx < tagged.len() {
        let (_, first) = &tagged[idx];
        let cluster_start = first.base_start;
        let mut cluster_end = first.base_end;
        let mut cluster: Vec<(u8, Hunk)> = vec![tagged[idx].clone()];
        idx += 1;
        while idx < tagged.len() && overlaps(&cluster[0].1, &tagged[idx].1) {
            cluster_end = cluster_end.max(tagged[idx].1.base_end);
            cluster.push(tagged[idx].clone());
            idx += 1;
        }
        // Emit unchanged base lines before the cluster.
        while pos < cluster_start && pos < base_lines.len() {
            out.push(base_lines[pos].clone());
            pos += 1;
        }
        let ours_cluster: Vec<&Hunk> = cluster.iter().filter(|(t, _)| *t == 0).map(|(_, h)| h).collect();
        let theirs_cluster: Vec<&Hunk> = cluster.iter().filter(|(t, _)| *t == 1).map(|(_, h)| h).collect();
        match (ours_cluster.first(), theirs_cluster.first()) {
            (Some(o), None) => out.extend(o.lines.iter().cloned()),
            (None, Some(t)) => out.extend(t.lines.iter().cloned()),
            (Some(o), Some(t)) => {
                if o.base_start == t.base_start && o.base_end == t.base_end && o.lines == t.lines {
                    out.extend(o.lines.iter().cloned());
                } else {
                    conflicts += 1;
                    out.push("<<<<<<< ours".into());
                    for h in &ours_cluster {
                        out.extend(h.lines.iter().cloned());
                    }
                    out.push("=======".into());
                    for h in &theirs_cluster {
                        out.extend(h.lines.iter().cloned());
                    }
                    out.push(">>>>>>> disk".into());
                }
            }
            (None, None) => {}
        }
        pos = pos.max(cluster_end);
        // A pure insertion at `cluster_start` does not consume base lines.
        if pos < cluster_start {
            pos = cluster_start;
        }
        let _ = &mut conflicts;
    }
    while pos < base_lines.len() {
        out.push(base_lines[pos].clone());
        pos += 1;
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    MergeOutcome { text, conflicts }
}

// ---------------------------------------------------------------------------
// New profile templates
// ---------------------------------------------------------------------------

pub fn validate_profile_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Replace the top-level `id` field of a Profile document (used by
/// "Duplicate" to produce a draft with a fresh id).
pub fn replace_profile_id(content: &str, new_id: &str) -> String {
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    for line in &mut lines {
        let trimmed = line.trim_start();
        if let Some((key_len, colon)) = detect_mapping_key(trimmed) {
            if trimmed[..key_len].trim() == "id" {
                let indent = &line[..line.len() - trimmed.len()];
                let after = trimmed[colon + 1..].trim();
                let comment = after.find(" #").map(|i| after[i..].to_string());
                let mut out = format!("{indent}id: {new_id}");
                if let Some(comment) = comment {
                    out.push_str(&comment);
                }
                *line = out;
                break;
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Built-in connection templates offered by the GUI connection selector.
/// Each entry is `(kind, label, icon)`; selecting one creates a user Profile draft.
pub const CONNECTION_TEMPLATES: &[(&str, &str, &str)] = &[
    ("local", "Local", "›_"),
    ("ssh", "SSH", "↔"),
    ("wsl", "WSL", "▣"),
    ("telnet", "Telnet", "⊕"),
    ("serial", "Serial", "⌁"),
];

/// Localized connection templates for rendering (docs/16-i18n.md).
pub fn connection_templates_localized() -> Vec<(&'static str, String, &'static str)> {
    vec![
        ("local", crate::i18n::t("common.local_terminal"), "›_"),
        ("ssh", "SSH".to_string(), "↔"),
        ("wsl", "WSL".to_string(), "▣"),
        ("telnet", "Telnet".to_string(), "⊕"),
        ("serial", crate::i18n::t("common.serial"), "⌁"),
    ]
}

/// Default YAML template for a brand-new terminal Profile (local shell).
pub fn new_profile_template(id: &str) -> String {
    new_connection_template(id, "local")
}

/// Shared man-style tail for generated terminal Profiles (sections every
/// terminal Profile supports, with commented optional blocks).
const PROFILE_COMMON_TAIL: &str = r#"
# ---------------------------------------------------------------------------
# terminal：终端公共配置
# ---------------------------------------------------------------------------
terminal:
  # 滚动历史行数上限（默认 10000；受单会话约 12 MiB 内存预算约束）
  scrollback_lines: 10000
  # 终端编码（默认 utf-8）
  encoding: utf-8
  # 其他常用项（均有默认值）：local_echo: false、line_ending: auto、
  # cursor_shape: block（block | beam | underline）、cursor_blink: true、
  # bracketed_paste: true、mouse_reporting: auto（auto | always | never）、
  # bell: visual（visual | audible | none）、copy_on_select: false

# ---------------------------------------------------------------------------
# appearance：本 Profile 的外观覆盖（可选；未写字段继承全局 global.yaml）
# ---------------------------------------------------------------------------
# appearance:
#   theme: graphite-dark        # 引用 kind: theme 的 Profile id
#   font_family: JetBrains Mono
#   font_size: 13
#   line_height: 1.25
#   opacity: 1.0                # 0.5–1.0；文字与选区保持不透明
#   padding: 12                 # 0–64 逻辑像素

# ---------------------------------------------------------------------------
# quick_commands：底部命令栏快速命令（可选；参数值按目标 Shell 语法转义）
# ---------------------------------------------------------------------------
# quick_commands:
#   - id: deploy
#     name: 部署服务
#     command: ./deploy.sh ${environment}
#     parameters:
#       - name: environment
#         description: 目标环境
#         required: true
#         choices: [staging, production]
#     confirm: true             # 仅防误触，不是安全边界
#     target: active            # active | all-splits | ask
#     # shortcut: Ctrl+Alt+D

# ---------------------------------------------------------------------------
# runtime：断线重连 / 会话恢复 / 会话日志（可选；默认关闭）
# ---------------------------------------------------------------------------
# runtime:
#   # 自动传输重连（仅 SSH / Serial / Telnet 生效；本地 PTY 与 WSL 无此概念）
#   reconnect:
#     enabled: false
#     max_retries: 5
#     initial_backoff_ms: 1000
#     max_backoff_ms: 30000
#   # 会话恢复（Core 使用 data/state/runtime-state.json；启动需 --restore-sessions）
#   restore:
#     enabled: false
#     include_scrollback: false  # 仅优雅退出时保存纯文本滚动内容，上限 16 MiB
#     max_scrollback_mb: 16
#   # 会话日志（可能包含敏感输出；默认关闭，开启时不要在输入中暴露密码）
#   logging:
#     output: false
#     format: text              # raw | text | jsonl
"#;

/// YAML skeleton for a new Profile of the given connection type.
///
/// Generated files use man-style comments (purpose, minimal required fields,
/// common examples, security notes, field defaults/choices and doc links) so a
/// fresh Profile is self-documenting; all active fields remain minimal and
/// validate cleanly with `dotterm_profile::validate_text`.
pub fn new_connection_template(id: &str, kind: &str) -> String {
    let head = match kind {
        "ssh" => format!(
            r#"# ============================================================================
# Dotterm Profile — SSH 远程连接（kind: terminal / connection.type: ssh）
# ============================================================================
# 用途：通过 SSH 连接远程主机，支持 agent / 私钥 / 密码 / keyboard-interactive 认证。
# 最小必填：schema_version、id、kind: terminal、connection.type: ssh、connection.host
# 常用示例：
#   - 私钥登录：auth.method: private_key + private_key: ~/.ssh/id_ed25519
#   - 密码登录：auth.method: password + password_secret: secret://ssh/{id}/password
#   - 加固主机校验：known_hosts.policy: strict
# 安全提醒：
#   - 密码、私钥口令只能写 secret://<namespace>/<id>/<field>，不要写明文；
#   - 私钥 passphrase 不保存在 Profile 中（仅用 passphrase_secret 引用）；
#   - known_hosts.policy 不允许 insecure；主机密钥变更必须确认。
# 文档：docs/04-profile-spec.md §6.3、docs/07-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: SSH

# ---------------------------------------------------------------------------
# connection：SSH 目标、认证与主机密钥校验
# ---------------------------------------------------------------------------
connection:
  type: ssh
  host: example.com
  # 目标端口（默认 22；范围 1–65535）
  port: 22
  # 登录用户名；省略时由 SSH 客户端决定
  username: user
  # 认证方式：agent（默认示例）| private_key | password | keyboard-interactive
  # 注意：password / keyboard-interactive 使用 password_secret: secret://...
  auth:
    method: agent
    # private_key: ~/.ssh/id_ed25519
    # passphrase_secret: secret://ssh/{id}/passphrase
    # password_secret: secret://ssh/{id}/password
  # 主机密钥策略：strict | accept-new（默认，首次记录、变更拒绝）| ask
  known_hosts:
    policy: accept-new
    # path: ~/.ssh/known_hosts
  # 连接超时（秒，可选）
  # connect_timeout_seconds: 15
  # 保活（可选；默认 interval_seconds: 30、count: 3）
  # keepalive:
  #   interval_seconds: 30
  #   count: 3
  # 跳板机（ProxyJump；引用另一个 SSH Profile，可选）
  # jump_hosts:
  #   - id: bastion
  # 端口转发（可选）：local / remote / dynamic(SOCKS5)
  # forwards:
  #   local:
  #     - bind: 127.0.0.1:8080
  #       destination: 127.0.0.1:3000
  # 远端初始工作目录（可选）与显式环境变量（不要写秘密）
  # cwd: ~
  # env:
  #   TERM: xterm-256color
"#
        ),
        "wsl" => format!(
            r#"# ============================================================================
# Dotterm Profile — WSL 发行版终端（kind: terminal / connection.type: wsl）
# ============================================================================
# 用途：在 Windows 上通过 wsl.exe + ConPTY 打开指定 WSL 发行版终端。
# 最小必填：schema_version、id、kind: terminal、connection.type: wsl
# 常用示例：
#   - 指定发行版：distro: Ubuntu-24.04
#   - 指定用户与 Shell：username: dev + shell.preset: zsh
# 注意：WSL 连接仅 Windows 可用；不参与自动传输重连（可手动重连）。
# 安全提醒：env 会传入 WSL 进程，不要在 Profile 中写密码或 Token 明文。
# 文档：docs/04-profile-spec.md §6.2、docs/07-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: WSL

# ---------------------------------------------------------------------------
# connection：WSL 发行版、用户与 Shell
# ---------------------------------------------------------------------------
connection:
  type: wsl
  # 发行版名称（如 Ubuntu / Ubuntu-24.04；省略时使用默认发行版）
  distro: Ubuntu
  # 登录用户（可选；省略时使用发行版默认用户）
  # username: dev
  shell:
    preset: auto
    # args: []
  # 初始工作目录（可选；默认用户主目录）
  # cwd: ~/projects
  # env:
  #   EDITOR: nvim
"#
        ),
        "telnet" => format!(
            r#"# ============================================================================
# Dotterm Profile — Telnet 连接（kind: terminal / connection.type: telnet）
# ============================================================================
# 用途：连接交换机、串口服务器、开发板等提供 Telnet 的 TCP 服务。
# 最小必填：schema_version、id、kind: terminal、connection.type: telnet、connection.host
# 常用示例：
#   - 本地测试服务：host: 127.0.0.1、port: 2323
#   - 缩短连接等待：connect_timeout_seconds: 5
# 安全提醒：Telnet 为明文协议，仅用于受信本地网络；不要在 Profile 中保存登录密码。
# 文档：docs/04-profile-spec.md §6.5、docs/07-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: Telnet

# ---------------------------------------------------------------------------
# connection：Telnet 目标地址与编码
# ---------------------------------------------------------------------------
connection:
  type: telnet
  host: 127.0.0.1
  # 目标端口（默认 23）
  port: 23
  # 连接超时（秒，可选）
  # connect_timeout_seconds: 10
  # 终端编码（默认 utf-8）
  # encoding: utf-8
"#
        ),
        "serial" => format!(
            r#"# ============================================================================
# Dotterm Profile — 串口连接（kind: terminal / connection.type: serial）
# ============================================================================
# 用途：连接串口设备 / USB 转串口（CH340、FTDI 等）或开发板 Console。
# 最小必填：schema_version、id、kind: terminal、connection.type: serial、
#           connection.device、connection.baud_rate
# 常用示例：
#   - Windows：device: COM3；Linux：device: /dev/ttyUSB0
#   - 常见参数：115200 8N1、无流控；按设备手册调整
# 注意：串口默认 local_echo: false；如设备不回显可在 terminal.local_echo 开启。
# 安全提醒：不要在此写设备口令；串口日志可能包含敏感输出，录制前确认。
# 文档：docs/04-profile-spec.md §6.4、docs/07-terminal-adapters.md
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: Serial

# ---------------------------------------------------------------------------
# connection：串口设备与帧格式
# ---------------------------------------------------------------------------
connection:
  type: serial
  # 设备路径（Windows 如 COM3；Linux 如 /dev/ttyUSB0）
  device: COM3
  # 波特率（必填；常用 9600 / 115200）
  baud_rate: 115200
  # 数据位（5–8，默认 8）
  data_bits: 8
  # 校验位：none | odd | even（默认 none）
  parity: none
  # 停止位：one | two（默认 one）
  stop_bits: one
  # 流控：none | software | hardware（默认 none）
  flow_control: none
  # 终端编码（默认 utf-8）
  encoding: utf-8
  # 行结束符：none | lf | crlf | cr（默认 crlf）
  line_ending: crlf
"#
        ),
        _ => format!(
            r#"# ============================================================================
# Dotterm Profile — 本地 Shell（kind: terminal / connection.type: local）
# ============================================================================
# 用途：在本机打开交互式 Shell（PowerShell / pwsh / cmd / Git Bash / bash / zsh / fish）。
# 最小必填：schema_version、id、kind: terminal、connection.type: local
# 常用示例：
#   - 指定 Shell 模板：connection.shell.preset: pwsh（或 git-bash / cmd / bash ...）
#   - 显式可执行文件：connection.shell.program + args
#   - 主题覆盖：appearance.theme: paper-light
# 安全提醒：connection.env 会传给 Shell 子进程，不要在其中写密码/Token 明文；
#           敏感值请使用 secret:// 引用或系统环境变量。
# 文档：docs/04-profile-spec.md §6.1、§7、§8、§9、§10
# ============================================================================
schema_version: 1
id: {id}
kind: terminal
name: New Profile

# ---------------------------------------------------------------------------
# connection：本地连接与 Shell 选择
# ---------------------------------------------------------------------------
connection:
  type: local
  # Shell 模板：auto（默认，系统默认 Shell）| powershell | pwsh | cmd |
  #             bash | zsh | fish | git-bash
  # 也可改用 program + args 显式指定可执行文件与启动参数。
  shell:
    preset: auto
    # args: ["-NoLogo"]
  # 初始工作目录（可选；默认用户主目录）
  # cwd: ~/projects
  # 显式环境变量（可选）；不要在此写密码/Token 等秘密
  # env:
  #   EDITOR: nvim
"#
        ),
    };
    format!("{head}{PROFILE_COMMON_TAIL}")
}

/// User Profile directory watched by Core (`<data-root>/profiles`, docs/14 §4).
///
/// Shared with Core/CLI through [`dotterm_paths::profiles_dir`]: respects
/// `DOTTERM_DATA_DIR`, portable `<install-root>/data/profiles`, or the per-user
/// data directory. The GUI "open profiles folder" action should use this
/// function (or `dotterm_paths::profiles_dir()` directly) so it opens exactly
/// the folder Core watches.
pub fn default_user_profiles_dir() -> Option<PathBuf> {
    Some(dotterm_paths::profiles_dir())
}

/// Write a brand-new Profile file (never overwrites existing files).
pub fn write_new_profile_file(dir: &Path, id: &str, content: &str) -> io::Result<PathBuf> {
    if !validate_profile_id(id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            crate::i18n::t("editor.invalid_profile_id"),
        ));
    }
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{id}.yaml"));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    Ok(path)
}

/// List Profile YAML file stems directly under `dir` (sorted, hidden files
/// excluded). The editor's file switcher uses this to browse
/// `<data-root>/profiles`; contents are still read and saved through Core.
pub fn list_profile_file_ids(dir: &Path) -> Vec<String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut ids = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
        if !extension.eq_ignore_ascii_case("yaml") && !extension.eq_ignore_ascii_case("yml") {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
            if !stem.is_empty() && !stem.starts_with('.') {
                ids.push(stem.to_string());
            }
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"schema_version: 1
id: dev-server
kind: terminal
name: 开发服务器
connection:
  type: ssh
  host: example.com
  port: 22
  auth:
    method: password
    password_secret: secret://ssh/dev-server/password
quick_commands:
  - id: logs
    name: 查看日志
    command: kubectl logs -f deployment/app
  - id: deploy
    name: 部署
    command: ./deploy.sh ${environment}
    parameters:
      - name: environment
        required: true
appearance:
  theme: paper-light
"#;

    #[test]
    fn yaml_tokens_cover_keys_strings_numbers_comments_secrets() {
        let tokens = tokenize_yaml(SAMPLE);
        let kind_of = |needle: &str| {
            let idx = SAMPLE.find(needle).unwrap();
            tokens
                .iter()
                .find(|t| t.start <= idx && idx < t.end)
                .map(|t| t.kind)
        };
        assert_eq!(kind_of("schema_version"), Some(TokenKind::Key));
        assert_eq!(kind_of("1\n"), Some(TokenKind::Number));
        assert_eq!(kind_of("dev-server"), Some(TokenKind::String));
        assert_eq!(kind_of("ssh"), Some(TokenKind::String));
        assert_eq!(kind_of("22"), Some(TokenKind::Number));
        assert_eq!(kind_of("secret://ssh"), Some(TokenKind::Secret));
        assert_eq!(kind_of("connection"), Some(TokenKind::Key));
        assert_eq!(kind_of("- id"), Some(TokenKind::Punctuation));

        let with_comment = "# header\nkey: value # trailing\nurl: http://example.com\n";
        let tokens = tokenize_yaml(with_comment);
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Comment && &with_comment[t.start..t.end] == "# header"));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Comment && &with_comment[t.start..t.end] == "# trailing"));
        // `http://` is not treated as a comment.
        let url_idx = with_comment.find("http://").unwrap();
        assert!(tokens.iter().any(|t| t.start <= url_idx && url_idx < t.end && t.kind != TokenKind::Comment));
    }

    #[test]
    fn yaml_flow_and_quoted_values() {        let text = "args: [\"-NoLogo\", 'x', 12, true, secret://a/b]\nmap: { a: 1, b: \"two\" }\n";
        let tokens = tokenize_yaml(text);
        let secret_idx = text.find("secret://a/b").unwrap();
        assert!(tokens.iter().any(|t| t.start <= secret_idx && secret_idx < t.end && t.kind == TokenKind::Secret));
        let num_idx = text.find("12").unwrap();
        assert!(tokens.iter().any(|t| t.start <= num_idx && num_idx < t.end && t.kind == TokenKind::Number));
        let key_b = text.rfind("b:").unwrap();
        assert!(tokens.iter().any(|t| t.start == key_b && t.kind == TokenKind::Key));
    }

    #[test]
    fn token_runs_cover_range_without_gaps_or_overlaps() {
        let tokens = tokenize_yaml(SAMPLE);
        let runs = token_runs(&tokens, 0..SAMPLE.len());
        let mut cursor = 0;
        for (range, _kind) in &runs {
            assert_eq!(range.start, cursor, "runs must be contiguous");
            assert!(range.start < range.end);
            cursor = range.end;
        }
        assert_eq!(cursor, SAMPLE.len());
        assert!(runs.iter().any(|(_, kind)| *kind == Some(TokenKind::Key)));
        assert!(runs.iter().any(|(_, kind)| *kind == Some(TokenKind::Secret)));
        // Sub-range slicing clamps to the requested range.
        let sub = token_runs(&tokens, 3..20);
        assert_eq!(sub.first().unwrap().0.start, 3);
        assert_eq!(sub.last().unwrap().0.end, 20);
        assert!(token_runs(&tokens, 5..5).is_empty());
        // Out-of-range request degrades to a single unstyled run.
        let empty = tokenize_yaml("");
        assert!(token_runs(&empty, 0..0).is_empty());
    }

    #[test]
    fn outline_builds_nested_tree_for_yaml() {
        let tree = yaml_outline(SAMPLE);
        let top: Vec<&str> = tree.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(
            top,
            vec![
                "schema_version", "id", "kind", "name", "connection", "quick_commands", "appearance"
            ]
        );
        let conn = tree.iter().find(|n| n.label == "connection").unwrap();
        assert_eq!(conn.kind, OutlineKind::Map);
        let conn_children: Vec<&str> = conn.children.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(conn_children, vec!["type", "host", "port", "auth"]);
        let auth = conn.children.iter().find(|n| n.label == "auth").unwrap();
        assert_eq!(auth.children.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), vec!["method", "password_secret"]);
        let qc = tree.iter().find(|n| n.label == "quick_commands").unwrap();
        assert_eq!(qc.children[0].label, "id");
        assert_eq!(qc.children[0].value_preview.as_deref(), Some("logs"));
        assert_eq!(qc.children[0].line, 12);

        let mut flat = Vec::new();
        flatten_outline(&tree, 0, &mut flat);
        assert!(flat.iter().any(|f| f.depth == 2 && f.label == "method" && f.has_children == false));

    }

    #[test]
    fn folds_and_bracket_matching() {
        let folds = fold_ranges(SAMPLE);
        let connection_fold = folds.iter().find(|f| f.start_line == 4).unwrap();
        assert_eq!(connection_fold.end_line, 10); // through password_secret line (0-based index 9? verified below)
        let qc = folds.iter().find(|f| f.start_line == 11).unwrap();
        assert!(qc.end_line >= 18);


        let text = "a: [1, {b: \"x]\"}]\n";
        let open = text.find('[').unwrap();
        let pair = matching_bracket(text, open).unwrap();
        assert_eq!(pair, (open, text.rfind(']').unwrap()));
        // Cursor right after the bracket also matches.
        assert_eq!(matching_bracket(text, open + 1), Some(pair));
        // Bracket inside quotes is ignored.
        assert!(matching_bracket("x: \"(\"\n", 4).is_none());
        assert_eq!(indent_for_newline("connection:"), "  ");
        assert_eq!(indent_for_newline("  - id: logs"), "    ");
        assert_eq!(indent_for_newline("key: value"), "");
    }

    #[test]
    fn completion_is_context_aware() {
        let known = KnownIds {
            profiles: vec!["local-default".into(), "wsl-ubuntu".into()],
            themes: vec!["graphite-dark".into(), "paper-light".into(), "custom".into()],
            commands: vec!["logs".into(), "deploy".into()],
        };

        // Key completion under connection.
        let text = "connection:\n  type: ssh\n  ho";
        let cursor = text.len();
        let entries = completion_entries(text, cursor, &known);
        let labels: Vec<&str> = entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, vec!["host"]);
        assert!(!entries[0].detail.is_empty());

        // Value completion for connection.type.
        let text = "connection:\n  type: s";
        let labels: Vec<String> = completion_entries(text, text.len(), &known)
            .into_iter()
            .map(|e| e.label)
            .collect();
        assert_eq!(labels, vec!["serial", "ssh"]);

        // Theme completion uses known theme ids.
        let text = "appearance:\n  theme: ";
        let labels: Vec<String> = completion_entries(text, text.len(), &known)
            .into_iter()
            .map(|e| e.label)
            .collect();
        assert_eq!(labels, vec!["custom", "graphite-dark", "paper-light"]);

        // quick_commands target enum.
        let text = "quick_commands:\n  - id: logs\n    target: a";
        let labels: Vec<String> = completion_entries(text, text.len(), &known)
            .into_iter()
            .map(|e| e.label)
            .collect();
        assert_eq!(labels, vec!["active", "all-splits", "ask"]);

        // extends: list item gets known profiles.
        let text = "extends:\n  - wsl";
        let labels: Vec<String> = completion_entries(text, text.len(), &known)
            .into_iter()
            .map(|e| e.label)
            .collect();
        assert_eq!(labels, vec!["wsl-ubuntu"]);

        // Top-level key completion respects the typed prefix.
        let text = "conn";
        let labels: Vec<String> = completion_entries(text, text.len(), &known)
            .into_iter()
            .map(|e| e.label)
            .collect();
        assert_eq!(labels, vec!["connection"]);

        // Comments never suggest.
        let text = "# conn";
        assert!(completion_entries(text, text.len(), &known).is_empty());

    }

    #[test]
    fn hover_docs_and_registry() {
        assert!(all_field_docs().len() > 40);
        assert!(lookup_doc("connection", &[]).is_some());
        assert!(lookup_doc("does-not-exist", &[]).is_none());

        let text = "connection:\n  host";
        let cursor = text.len();
        let md = hover_markdown(text, cursor).unwrap();
        assert!(md.contains("host"));
        assert!(md.contains("example.com"));

        // Hovering a value resolves its key documentation.
        let text = "connection:\n  port: 22\n";
        let cursor = text.find("22").unwrap();
        let md = hover_markdown(text, cursor).unwrap();
        assert!(md.contains("port"));
        assert!(md.contains("默认值") || md.contains("Default"));
    }

    #[test]
    fn format_yaml_is_conservative_and_preserves_comments_and_blocks() {
        let messy = "schema_version: 1\nid:dev   \n# keep me\nconnection:\n    type: ssh\n    host: example.com\n\n\n\nscript:\n  run: |\n      echo hi   \n      echo there\n";
        let formatted = format_yaml(messy);
        assert_eq!(
            formatted,
            "schema_version: 1\nid: dev\n# keep me\nconnection:\n  type: ssh\n  host: example.com\n\nscript:\n  run: |\n      echo hi\n      echo there\n"
        );
        // Idempotent.
        assert_eq!(format_yaml(&formatted), formatted);
    }

    #[test]
    fn format_document_skips_invalid_yaml() {
        assert!(format_document("a: [unclosed\n").is_err());
        assert!(format_document(SAMPLE).is_ok());
    }

    #[test]
    fn local_diagnostics_detect_syntax_errors_with_zero_based_positions() {
        assert!(local_diagnostics(SAMPLE).is_empty());

        let bad = "id: dev\nconnection:\n  type: ssh\n   host: broken\n";
        let diags = local_diagnostics(bad);
        assert!(!diags.is_empty());
        assert_eq!(diags[0].severity, "error");
        assert_eq!(diags[0].code, "syntax");
        assert!(diags[0].line >= 2);


        let dup = "quick_commands:\n  - id: logs\n    command: a\n  - id: logs\n    command: b\n";
        let diags = local_diagnostics(dup);
        assert!(diags.iter().any(|d| d.code == "duplicate_command_id" && d.severity == "warning"));
    }

    #[test]
    fn diagnostics_mapping_sorting_and_merge() {
        let core_diag = Diagnostic {
            severity: "warning".into(),
            code: "port_range".into(),
            message: "port must be 1..65535".into(),
            source: "schema".into(),
            file: "dev.yaml".into(),
            start_line: 8,
            start_column: 11,
            end_line: 8,
            end_column: 15,
            pointer: "/connection/port".into(),
        };
        let view = diagnostic_view(&core_diag);
        assert_eq!(view.line, 7);
        assert_eq!(view.column, 10);
        assert!(!view.is_error());
        assert_eq!(view.location_label(), "L8:11");

        let local = vec![LocalDiagnostic {
            severity: "error",
            code: "syntax",
            message: "bad".into(),
            line: 2,
            column: 0,
            end_line: 2,
            end_column: 1,
        }];
        let mut merged = merge_diagnostics(&local, &[view]);
        assert_eq!(merged[0].severity, "error");
        assert_eq!(merged[1].severity, "warning");
        sort_diagnostics(&mut merged);
        assert_eq!(merged[0].line, 2);

        let state = SaveState::Conflict;
        assert!(state.is_conflict());
        assert_eq!(state.label(), "Conflict");
        assert_eq!(SaveState::Error("boom".into()).label(), "Error: boom");
    }

    #[test]
    fn secret_refs_are_listed_and_clearable() {
        let refs = secret_refs(SAMPLE);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].uri, "secret://ssh/dev-server/password");
        assert_eq!(refs[0].namespace, "ssh");
        assert_eq!(refs[0].line, 10);
        let cleared = clear_secret_ref(SAMPLE, &refs[0]);
        assert!(secret_refs(&cleared).is_empty());
        assert!(cleared.contains("password_secret: \"\""));
        assert!(cleared.contains("id: dev-server"));
    }

    #[test]
    fn three_way_merge_handles_clean_and_conflicting_edits() {
        let base = "schema_version: 1\nid: dev\nport: 22\nname: Dev\n";
        let ours = "schema_version: 1\nid: dev\nport: 2222\nname: Dev\n";
        let theirs = "schema_version: 1\nid: dev\nport: 22\nname: Production\n";
        let outcome = three_way_merge(base, ours, theirs);
        assert_eq!(outcome.conflicts, 0);
        assert!(outcome.text.contains("port: 2222"));
        assert!(outcome.text.contains("name: Production"));

        let theirs_conflict = "schema_version: 1\nid: dev\nport: 2200\nname: Dev\n";
        let outcome = three_way_merge(base, ours, theirs_conflict);
        assert_eq!(outcome.conflicts, 1);
        assert!(outcome.text.contains("<<<<<<< ours"));
        assert!(outcome.text.contains("port: 2222"));
        assert!(outcome.text.contains("port: 2200"));
        assert!(outcome.text.contains(">>>>>>> disk"));

        // Identical edits on both sides are not a conflict.
        let outcome = three_way_merge(base, ours, ours);
        assert_eq!(outcome.conflicts, 0);
        assert_eq!(outcome.text.matches("port: 2222").count(), 1);

        // Both sides inserted different lines at the same place.
        let base2 = "a\nb\n";
        let ours2 = "a\nx\nb\n";
        let theirs2 = "a\ny\nb\n";
        let outcome = three_way_merge(base2, ours2, theirs2);
        assert_eq!(outcome.conflicts, 1);

        // One-sided change only.
        let outcome = three_way_merge(base, base, theirs);
        assert_eq!(outcome.conflicts, 0);
        assert_eq!(outcome.text, theirs);
    }

    #[test]
    fn new_profile_templates_and_file_creation() {
        assert!(validate_profile_id("my-profile_2"));
        assert!(!validate_profile_id(""));
        assert!(!validate_profile_id("-bad"));
        assert!(!validate_profile_id("has space"));
        assert!(!validate_profile_id("../escape"));

        let yaml = new_profile_template("my-profile");
        assert!(serde_yaml::from_str::<serde_yaml::Value>(&yaml).is_ok());
        assert!(local_diagnostics(&yaml).is_empty());
        assert!(yaml.contains("# Dotterm Profile"));
        assert!(yaml.contains("# 最小必填："));
        assert!(yaml.contains("# 安全提醒：") || yaml.contains("# 安全"));
        let report = dotterm_profile::validate_text(
            &yaml,
            dotterm_profile::Format::Yaml,
            "my-profile.yaml",
            &dotterm_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "template must validate: {:?}", report.diagnostics);
        assert!(completion_entries("connection:\n  ho", 20, &KnownIds::default()).iter().any(|e| e.label == "host"));
        for (kind, _, _) in CONNECTION_TEMPLATES {
            let template = new_connection_template("tpl", kind);
            let value: serde_yaml::Value = serde_yaml::from_str(&template).unwrap();
            assert_eq!(value["connection"]["type"].as_str(), Some(*kind), "template {kind}");
            assert!(local_diagnostics(&template).is_empty(), "template {kind} must parse cleanly");
            assert!(template.contains("# 用途："), "template {kind} must have a man-style header");
            assert!(template.contains("# 最小必填："), "template {kind} must list required fields");
            assert!(template.contains("# 文档："), "template {kind} must link docs");
            assert!(template.contains("# runtime："), "template {kind} must document runtime");
            assert!(template.contains("# appearance："), "template {kind} must document appearance");
            assert!(template.contains("# quick_commands："), "template {kind} must document quick commands");
            let report = dotterm_profile::validate_text(
                &template,
                dotterm_profile::Format::Yaml,
                "tpl.yaml",
                &dotterm_profile::SemanticContext::default(),
            );
            assert!(
                !report.has_errors(),
                "template {kind} failed dotterm_profile validation: {:?}",
                report.diagnostics
            );
        }
        // SSH template carries the security guidance for secret:// references.
        let ssh = new_connection_template("my-ssh", "ssh");
        assert!(ssh.contains("secret://"));
        assert!(ssh.contains("不要写明文"));
        assert!(ssh.contains("known_hosts.policy 不允许 insecure"));
        if let Some(dir) = default_user_profiles_dir() {
            assert!(dir.ends_with("dotterm/profiles") || dir.ends_with("dotterm\\profiles"), "unexpected dir: {}", dir.display());
        }

        let duplicated = replace_profile_id("schema_version: 1\nid: dev\nname: Dev\n", "dev-copy");
        assert!(duplicated.contains("id: dev-copy"));
        assert!(duplicated.contains("name: Dev"));
        let commented = "# header comment\nschema_version: 1\nid: dev # keep id comment\nkind: terminal\n# tail comment\n";
        let duplicated = replace_profile_id(commented, "dev-copy");
        assert!(duplicated.contains("# header comment"));
        assert!(duplicated.contains("id: dev-copy # keep id comment"));
        assert!(duplicated.contains("# tail comment"));

        let dir = std::env::temp_dir().join(format!("pt-gui-editor-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = write_new_profile_file(&dir, "my-profile", &yaml).unwrap();
        assert!(path.ends_with("my-profile.yaml"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), yaml);
        // Never overwrites an existing file.
        assert!(write_new_profile_file(&dir, "my-profile", &yaml).is_err());
        assert!(write_new_profile_file(&dir, "bad id", &yaml).is_err());
        std::fs::write(dir.join("alpha.yml"), "id: alpha\n").unwrap();
        std::fs::write(dir.join("README.txt"), "not yaml").unwrap();
        std::fs::write(dir.join(".hidden.yaml"), "id: hidden\n").unwrap();
        assert_eq!(
            list_profile_file_ids(&dir),
            vec!["alpha".to_string(), "my-profile".to_string()]
        );
        assert!(list_profile_file_ids(&dir.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 10k-line Profile document: measure local diagnostics, outline and YAML
    /// formatting cost (debug build, real numbers printed).
    #[test]
    #[ignore = "perf acceptance; run scripts/perf/run-ipc-p0.sh"]
    fn perf_editor_10k_lines() {
        let mut yaml = String::from(
            "schema_version: 1\nid: big-profile\nkind: terminal\nname: Big Profile\nconnection:\n  type: local\n  shell:\n    preset: auto\nquick_commands:\n",
        );
        let mut n = 0usize;
        while yaml.lines().count() < 10_000 {
            yaml.push_str(&format!(
                "  - id: cmd-{n:05}\n    name: Command {n}\n    command: echo hello-{n}\n    target: active\n"
            ));
            n += 1;
        }
        let lines = yaml.lines().count();
        assert!(lines >= 10_000, "fixture has {lines} lines");

        let t0 = std::time::Instant::now();
        let diags = local_diagnostics(&yaml);
        let diag_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = std::time::Instant::now();
        let nodes = outline(&yaml);
        let flat = flatten_outline_nodes(&nodes);
        let outline_ms = t1.elapsed().as_secs_f64() * 1000.0;

        let t2 = std::time::Instant::now();
        let formatted = format_document(&yaml).expect("valid YAML formats");
        let format_ms = t2.elapsed().as_secs_f64() * 1000.0;

        let t3 = std::time::Instant::now();
        let _entries = completion_entries(&yaml, yaml.len(), &KnownIds::default());
        let completion_ms = t3.elapsed().as_secs_f64() * 1000.0;

        println!(
            "PERF editor_10k: lines={lines} quick_commands={n} bytes={} diagnostics={} diagnostic_ms={diag_ms:.1} outline_nodes={} outline_ms={outline_ms:.1} format_ms={format_ms:.1} format_bytes={} completion_ms={completion_ms:.1}",
            yaml.len(),
            diags.len(),
            flat.len(),
            formatted.len()
        );
        assert!(diags.is_empty(), "valid fixture should have no local diagnostics: {diags:?}");
        assert!(flat.len() > 100, "outline includes quick command nodes");
        assert!(diag_ms < 3000.0, "diagnostics took {diag_ms:.1} ms");
        assert!(outline_ms < 3000.0, "outline took {outline_ms:.1} ms");
        assert!(format_ms < 5000.0, "format took {format_ms:.1} ms");
    }
}
