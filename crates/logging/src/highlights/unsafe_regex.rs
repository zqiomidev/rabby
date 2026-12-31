//! Catastrophic-backtracking regex shape detection (issue #32 feature 3).
//!
//! The Rust `regex` engine is linear-time, but rule configuration is also
//! consumed by external tooling and the product spec requires rejecting
//! unsafe regex shapes such as nested quantifiers `(a+)+`, `(\w+)*`, `(a?)+`
//! and quantified alternations `(a|aa)+` before they enter matching.

/// Detect catastrophic-backtracking regex shapes such as nested quantifiers
/// `(a+)+`, `(\w+)*`, `(a?)+` (issue #32 feature 3 "unsafe regex").
/// Returns a short reason when the pattern is rejected.
pub fn unsafe_regex_reason(pattern: &str) -> Option<&'static str> {
    #[derive(Default, Clone, Copy)]
    struct GroupStats {
        has_quantifier: bool,
        has_unbounded: bool,
        has_alternation: bool,
    }
    let chars: Vec<char> = pattern.chars().collect();
    let len = chars.len();
    let mut stack: Vec<GroupStats> = vec![GroupStats::default()];
    let mut last_closed: Option<GroupStats> = None;
    let mut i = 0usize;
    while i < len {
        let c = chars[i];
        match c {
            '\\' => {
                i = (i + 2).min(len);
                last_closed = None;
            }
            '[' => {
                i += 1;
                while i < len && chars[i] != ']' {
                    if chars[i] == '\\' {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                i = (i + 1).min(len);
                last_closed = None;
            }
            '(' => {
                i += 1;
                if i < len && chars[i] == '?' {
                    i += 1;
                    if i < len && matches!(chars[i], ':' | '=' | '!') {
                        i += 1;
                    } else if i < len && chars[i] == '<' {
                        if i + 1 < len && matches!(chars[i + 1], '=' | '!') {
                            i += 2;
                        } else {
                            i += 1;
                            while i < len && chars[i] != '>' {
                                i += 1;
                            }
                            i = (i + 1).min(len);
                        }
                    } else if i + 1 < len && chars[i] == 'P' && chars[i + 1] == '<' {
                        i += 2;
                        while i < len && chars[i] != '>' {
                            i += 1;
                        }
                        i = (i + 1).min(len);
                    } else {
                        while i < len && chars[i] != ':' && chars[i] != ')' {
                            i += 1;
                        }
                        if i < len && chars[i] == ':' {
                            i += 1;
                        } else if i < len && chars[i] == ')' {
                            i += 1;
                            last_closed = Some(GroupStats::default());
                            continue;
                        }
                    }
                }
                stack.push(GroupStats::default());
                last_closed = None;
            }
            ')' => {
                if stack.len() > 1 {
                    let closed = stack.pop().unwrap_or_default();
                    // Propagate inner quantifier/alternation info into the
                    // enclosing group so `((a+))+` is detected as unsafe too.
                    if let Some(parent) = stack.last_mut() {
                        parent.has_quantifier |= closed.has_quantifier;
                        parent.has_unbounded |= closed.has_unbounded;
                        parent.has_alternation |= closed.has_alternation;
                    }
                    last_closed = Some(closed);
                } else {
                    last_closed = None;
                }
                i += 1;
            }
            '|' => {
                if let Some(top) = stack.last_mut() {
                    top.has_alternation = true;
                }
                last_closed = None;
                i += 1;
            }
            '*' | '+' | '?' | '{' => {
                let Some((next_i, unbounded, repeats)) = parse_quantifier(&chars, i) else {
                    last_closed = None;
                    i += 1;
                    continue;
                };
                let mut end = next_i;
                if c != '?' && end < len && chars[end] == '?' {
                    end += 1; // lazy modifier
                }
                if repeats {
                    if let Some(closed) = last_closed.take() {
                        if unbounded && (closed.has_quantifier || closed.has_alternation) {
                            return Some(
                                "nested quantifier can cause catastrophic backtracking \
                                 (e.g. `(a+)+`); rewrite without repeating a quantified group",
                            );
                        }
                        if !unbounded && closed.has_unbounded {
                            return Some(
                                "repeated quantified group can cause catastrophic backtracking \
                                 (e.g. `(a+){2,}`); rewrite without repeating a quantified group",
                            );
                        }
                    }
                }
                if let Some(top) = stack.last_mut() {
                    top.has_quantifier = true;
                    if unbounded {
                        top.has_unbounded = true;
                    }
                }
                last_closed = None;
                i = end;
            }
            _ => {
                last_closed = None;
                i += 1;
            }
        }
    }
    None
}

fn parse_quantifier(chars: &[char], i: usize) -> Option<(usize, bool, bool)> {
    match chars[i] {
        '*' => Some((i + 1, true, true)),
        '+' => Some((i + 1, true, true)),
        '?' => Some((i + 1, false, false)),
        '{' => {
            let mut j = i + 1;
            let mut digits = String::new();
            while j < chars.len() && chars[j].is_ascii_digit() {
                digits.push(chars[j]);
                j += 1;
            }
            if digits.is_empty() {
                return None;
            }
            let min = digits.parse::<u64>().ok()?;
            if j >= chars.len() {
                return None;
            }
            if chars[j] == '}' {
                return Some((j + 1, false, min > 1));
            }
            if chars[j] != ',' {
                return None;
            }
            j += 1;
            let mut upper_digits = String::new();
            while j < chars.len() && chars[j].is_ascii_digit() {
                upper_digits.push(chars[j]);
                j += 1;
            }
            if j >= chars.len() || chars[j] != '}' {
                return None;
            }
            let unbounded = upper_digits.is_empty();
            let max = if upper_digits.is_empty() {
                u64::MAX
            } else {
                upper_digits.parse::<u64>().ok()?
            };
            Some((j + 1, unbounded, max > 1 && max > min))
        }
        _ => None,
    }
}
