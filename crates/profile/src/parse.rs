//! L1 syntax parsing: YAML text -> `serde_json::Value` with source spans.

use crate::diagnostic::{diagnostic, Format, SpanMap, SourceRange, Diagnostic};

#[derive(Debug, Clone)]
pub struct ParsedDocument {
    pub value: serde_json::Value,
    pub format: Format,
    pub spans: SpanMap,
    pub file: String,
}

/// Parse a Profile document into a generic JSON value, preserving a
/// `JSON Pointer -> SourceRange` table for downstream diagnostics.
///
/// Profiles are YAML-only; `Format::Yaml` is the single supported format.
pub fn parse(text: &str, format: Format, file: &str) -> Result<ParsedDocument, Vec<Diagnostic>> {
    // Windows editors (Notepad etc.) commonly save UTF-8 with a BOM; it is not
    // part of the document and must not break the YAML parser or column math.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let spans = SpanMap::build(text, format);
    let result = match format {
        Format::Yaml => serde_yaml::from_str::<serde_json::Value>(text).map_err(|e| {
            let (line, col) = e
                .location()
                .map(|l| (l.line() as u32, l.column() as u32))
                .unwrap_or((1, 1));
            let range = SourceRange {
                start_line: line,
                start_column: col,
                end_line: line,
                end_column: col + 1,
            };
            diagnostic(
                "error",
                "profile.syntax.yaml",
                e.to_string(),
                "l1-syntax",
                file,
                range,
                "",
            )
        }),
    };
    match result {
        Ok(value) => Ok(ParsedDocument {
            value,
            format,
            spans,
            file: file.to_string(),
        }),
        Err(d) => Err(vec![d]),
    }
}

/// Detect format from a file path. Profiles are YAML-only: `.yaml`/`.yml`
/// (case-insensitive) map to YAML, and unknown extensions fall back to YAML.
/// Callers that must reject non-YAML extensions validate the extension first.
pub fn format_from_path(path: &std::path::Path) -> Format {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(Format::from_extension)
        .unwrap_or(Format::Yaml)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_bom_is_ignored_and_spans_stay_aligned() {
        let plain = "schema_version: 1\nid: demo\nkind: terminal\n";
        let with_bom = format!("\u{feff}{plain}");
        let a = parse(plain, Format::Yaml, "demo.yaml").unwrap();
        let b = parse(&with_bom, Format::Yaml, "demo.yaml").unwrap();
        assert_eq!(a.value, b.value);
        let id_range = b.spans.range_for("/id");
        let plain_range = a.spans.range_for("/id");
        assert_eq!(id_range.start_line, 2);
        assert_eq!(id_range.start_column, plain_range.start_column);
        assert_eq!(id_range.end_column, plain_range.end_column);
    }
}
