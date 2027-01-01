//! Text matching helpers shared by the async and blocking `session_wait`
//! implementations (visible screen + recent scrollback fallback).

/// A matched line plus up to `context_lines` surrounding lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    /// The matched line (trailing padding trimmed).
    pub matched_line: String,
    /// Lines before the match, then lines after it (matched line excluded).
    pub context: Vec<String>,
}

/// Find `query` in `lines`.
///
/// `newest = false` returns the first match (screen reading order);
/// `newest = true` returns the last match (most recent scrollback output).
pub fn find_line_match(
    lines: &[String],
    query: &str,
    context_lines: usize,
    newest: bool,
) -> Option<TextMatch> {
    if query.is_empty() {
        return None;
    }
    let index = if newest {
        lines.iter().rposition(|line| line.contains(query))?
    } else {
        lines.iter().position(|line| line.contains(query))?
    };
    let before_start = index.saturating_sub(context_lines);
    let after_end = lines.len().min(index + 1 + context_lines);
    let mut context: Vec<String> = Vec::with_capacity(after_end - before_start - 1);
    context.extend(lines[before_start..index].iter().cloned());
    context.extend(lines[index + 1..after_end].iter().cloned());
    Some(TextMatch {
        matched_line: lines[index].clone(),
        context,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<String> {
        ["one", "two ERROR here", "three", "four", "five ERROR last"]
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn first_match_includes_before_and_after_context() {
        let hit = find_line_match(&lines(), "ERROR", 1, false).unwrap();
        assert_eq!(hit.matched_line, "two ERROR here");
        assert_eq!(hit.context, vec!["one", "three"]);
    }

    #[test]
    fn newest_match_and_context_bounds() {
        let hit = find_line_match(&lines(), "ERROR", 2, true).unwrap();
        assert_eq!(hit.matched_line, "five ERROR last");
        assert_eq!(hit.context, vec!["three", "four"]);
        assert!(find_line_match(&lines(), "missing", 2, false).is_none());
        assert!(find_line_match(&lines(), "", 2, false).is_none());
    }
}
