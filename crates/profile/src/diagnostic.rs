//! Source ranges and structured diagnostics (L1 / L2 / L3).
//!
//! `dotterm_protocol::Diagnostic` carries 1-based line/column ranges. A lightweight
//! line scanner builds a `JSON Pointer -> SourceRange` table from the original
//! YAML text so that `jsonschema` pointer errors can be mapped back to
//! precise source locations without adding a CST parser dependency.

use std::collections::BTreeMap;

pub use dotterm_protocol::Diagnostic;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Yaml,
}

impl Format {
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceRange {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

impl SourceRange {
    pub fn at(line: u32, column: u32) -> Self {
        Self {
            start_line: line,
            start_column: column,
            end_line: line,
            end_column: column.max(1),
        }
    }

    pub fn whole_line(line: u32, len: usize) -> Self {
        Self {
            start_line: line,
            start_column: 1,
            end_line: line,
            end_column: (len + 1) as u32,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpanMap {
    ranges: BTreeMap<String, SourceRange>,
    root: SourceRange,
}

impl SpanMap {
    pub fn empty() -> Self {
        Self {
            ranges: BTreeMap::new(),
            root: SourceRange::at(1, 1),
        }
    }

    /// Resolve a JSON Pointer to the most specific known source range.
    pub fn range_for(&self, pointer: &str) -> SourceRange {
        if let Some(r) = self.ranges.get(pointer) {
            return *r;
        }
        let mut candidate = pointer;
        while let Some(idx) = candidate.rfind('/') {
            candidate = &candidate[..idx];
            if let Some(r) = self.ranges.get(candidate) {
                return *r;
            }
            if candidate.is_empty() {
                break;
            }
        }
        self.root
    }

    pub fn insert(&mut self, pointer: String, range: SourceRange) {
        self.ranges.insert(pointer, range);
    }

    pub fn build(text: &str, format: Format) -> Self {
        match format {
            Format::Yaml => build_yaml_spans(text),
        }
    }
}

/// Convert a byte offset in `text` into a 1-based (line, column) pair.
pub fn offset_to_line_col(text: &str, offset: usize) -> (u32, u32) {
    let mut line = 1u32;
    let mut col = 1u32;
    for (i, ch) in text.char_indices() {
        if i >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn pointer(segments: &[String]) -> String {
    if segments.is_empty() {
        String::new()
    } else {
        format!("/{}", segments.join("/"))
    }
}

/// Strip a trailing `# comment` from an inline value while respecting quotes.
fn strip_inline_comment(raw: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_ws = true;
    for (i, ch) in raw.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double && prev_ws => return &raw[..i],
            _ => {}
        }
        prev_ws = ch.is_whitespace();
    }
    raw
}

/// Build a single-line range. `key_col` / `key_len` are 1-based columns and
/// character counts (not bytes) so CJK values report accurate columns.
fn make_range(line: u32, key_col: usize, key_len: usize, value_text: Option<&str>) -> SourceRange {
    let key_end = key_col + key_len;
    let (sc, ec) = match value_text {
        Some(v) => {
            let raw = v.trim();
            if raw.is_empty() {
                (key_col, key_end)
            } else {
                let leading = v.chars().take_while(|c| c.is_whitespace()).count();
                let cleaned = strip_inline_comment(raw).trim();
                let value_chars = cleaned.chars().count();
                let start = key_end + 1 + leading;
                (start, start + value_chars)
            }
        }
        None => (key_col, key_end),
    };
    SourceRange {
        start_line: line,
        start_column: sc.max(1) as u32,
        end_line: line,
        end_column: ec.max(sc + 1) as u32,
    }
}

#[derive(Clone)]
struct YamlFrame {
    indent: usize,
    segment: String,
    is_seq: bool,
}

fn build_yaml_spans(text: &str) -> SpanMap {
    let mut map = SpanMap::empty();
    let mut stack: Vec<YamlFrame> = Vec::new();
    let mut seq_counts: BTreeMap<(String, usize), usize> = BTreeMap::new();

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let trimmed = raw_line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" || trimmed == "..." {
            continue;
        }
        let indent = raw_line.len() - trimmed.len();

        if let Some(rest) = trimmed.strip_prefix("- ") {
            while let Some(top) = stack.last() {
                if (top.is_seq && top.indent >= indent) || (!top.is_seq && top.indent > indent) {
                    stack.pop();
                } else {
                    break;
                }
            }
            let parent = pointer(&stack.iter().map(|f| f.segment.clone()).collect::<Vec<_>>());
            let count = seq_counts.entry((parent.clone(), indent)).or_insert(0);
            let item_index = *count;
            *count += 1;
            stack.push(YamlFrame {
                indent,
                segment: item_index.to_string(),
                is_seq: true,
            });

            let segs: Vec<String> = stack.iter().map(|f| f.segment.clone()).collect();
            let item_pointer = pointer(&segs);
            let item_col = indent + 2;
            if let Some(colon) = rest.find(':') {
                let key = rest[..colon].trim().trim_matches('"').trim_matches('\'');
                let key_col = item_col;
                if !key.is_empty() && (colon + 1 == rest.len() || rest[colon + 1..].starts_with(' ')) {
                    stack.push(YamlFrame {
                        indent: item_col,
                        segment: key.to_string(),
                        is_seq: false,
                    });
                    let key_pointer = pointer(&stack.iter().map(|f| f.segment.clone()).collect::<Vec<_>>());
                    let value_part = &rest[colon + 1..];
                    map.insert(
                        key_pointer,
                        make_range(line_no, key_col, key.chars().count(), Some(value_part)),
                    );
                    continue;
                }
            }
            map.insert(
                item_pointer,
                make_range(line_no, item_col, rest.chars().count(), Some(rest)),
            );
            continue;
        }

        // Mapping line: "key: value" or "key:"
        let Some(colon) = find_mapping_colon(trimmed) else {
            continue;
        };
        let key_raw = trimmed[..colon].trim();
        let key = key_raw.trim_matches('"').trim_matches('\'');
        if key.is_empty() {
            continue;
        }
        while let Some(top) = stack.last() {
            if top.indent >= indent {
                stack.pop();
            } else {
                break;
            }
        }
        stack.push(YamlFrame {
            indent,
            segment: key.to_string(),
            is_seq: false,
        });
        let ptr = pointer(&stack.iter().map(|f| f.segment.clone()).collect::<Vec<_>>());
        let value_part = &trimmed[colon + 1..];
        map.insert(
            ptr,
            make_range(line_no, indent + 1, key_raw.chars().count(), Some(value_part)),
        );
    }
    map
}

fn find_mapping_colon(line: &str) -> Option<usize> {
    let mut in_single = false;
    let mut in_double = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            ':' if !in_single && !in_double => {
                if i + 1 == line.len() || line[i + 1..].starts_with(' ') {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Construct a [`Diagnostic`] with a stable error code and source range.
pub fn diagnostic(
    severity: &str,
    code: impl Into<String>,
    message: impl Into<String>,
    source: &str,
    file: &str,
    range: SourceRange,
    pointer: &str,
) -> Diagnostic {
    Diagnostic {
        severity: severity.to_string(),
        code: code.into(),
        message: message.into(),
        source: source.to_string(),
        file: file.to_string(),
        start_line: range.start_line,
        start_column: range.start_column,
        end_line: range.end_line,
        end_column: range.end_column,
        pointer: pointer.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_to_line_col_maps_offsets_to_line_and_column() {
        let text = "name: ok
connection:
  port: 1
";
        let (line, col) = offset_to_line_col(text, text.find("port").unwrap());
        assert_eq!((line, col), (3, 3));
        let (line, col) = offset_to_line_col(text, 0);
        assert_eq!((line, col), (1, 1));
    }

    #[test]
    fn yaml_spans_ignore_comments_inside_quotes_and_strip_trailing_comments() {
        let text = "name: \"a # b\" # trailing\nport: 22 # comment\n";
        let spans = SpanMap::build(text, Format::Yaml);
        let name = spans.range_for("/name");
        assert_eq!(name.start_column, 7);
        assert_eq!(name.end_column, 14);
        let port = spans.range_for("/port");
        assert_eq!(port.start_column, 7);
        assert_eq!(port.end_column, 9);
    }
}
