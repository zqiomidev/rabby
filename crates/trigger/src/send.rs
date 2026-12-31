//! Send-template parsing and expansion.
//!
//! Escapes are parsed into byte/delay/variable tokens first, then capture
//! variables are substituted as opaque bytes. This guarantees capture text is
//! never re-interpreted as `\r`/`\xNN` escapes.

use crate::scanner::TriggerCaptures;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendToken {
    Bytes(Vec<u8>),
    Delay(u64),
    Var(String),
}

/// A send template split into text/delay steps. Adjacent text is merged into
/// a single `Text` step so devices never observe artificial write boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendStep {
    Text(Vec<u8>),
    Delay(u64),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SendTemplate {
    tokens: Vec<SendToken>,
}

impl SendTemplate {
    pub fn parse(input: &str) -> Self {
        let tokens = parse_tokens(input);
        Self { tokens }
    }

    pub fn tokens(&self) -> &[SendToken] {
        &self.tokens
    }

    /// Capture variables referenced by this template, in first-seen order.
    pub fn variable_refs(&self) -> Vec<String> {
        let mut out = Vec::new();
        for token in &self.tokens {
            if let SendToken::Var(name) = token {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
        }
        out
    }

    /// Expand variables (after escapes were parsed) into merged send steps.
    pub fn expand(&self, captures: &TriggerCaptures) -> Vec<SendStep> {
        let mut steps = Vec::new();
        let mut current = Vec::new();
        for token in &self.tokens {
            match token {
                SendToken::Bytes(bytes) => current.extend_from_slice(bytes),
                SendToken::Var(name) => {
                    let value = captures.value(name);
                    current.extend_from_slice(value.as_bytes());
                }
                SendToken::Delay(ms) => {
                    if !current.is_empty() {
                        steps.push(SendStep::Text(std::mem::take(&mut current)));
                    }
                    steps.push(SendStep::Delay(*ms));
                }
            }
        }
        if !current.is_empty() {
            steps.push(SendStep::Text(current));
        }
        steps
    }
}

pub fn parse_send(input: &str) -> SendTemplate {
    SendTemplate::parse(input)
}

fn parse_tokens(input: &str) -> Vec<SendToken> {
    let mut tokens: Vec<SendToken> = Vec::new();
    let mut bytes: Vec<u8> = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut i = 0usize;

    fn flush_bytes(tokens: &mut Vec<SendToken>, bytes: &mut Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let taken = std::mem::take(bytes);
        match tokens.last_mut() {
            Some(SendToken::Bytes(last)) => last.extend_from_slice(&taken),
            _ => tokens.push(SendToken::Bytes(taken)),
        }
    }

    fn push_char(bytes: &mut Vec<u8>, ch: char) {
        let mut buf = [0u8; 4];
        bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
    }

    while i < len {
        let ch = chars[i];
        if ch == '\\' {
            if i + 1 >= len {
                bytes.push(b'\\');
                i += 1;
                continue;
            }
            let esc = chars[i + 1];
            match esc {
                'r' => {
                    bytes.push(b'\r');
                    i += 2;
                }
                'n' => {
                    bytes.push(b'\n');
                    i += 2;
                }
                't' => {
                    bytes.push(b'\t');
                    i += 2;
                }
                '\\' => {
                    bytes.push(b'\\');
                    i += 2;
                }
                'x' => {
                    if i + 3 < len {
                        if let (Some(hi), Some(lo)) =
                            (chars[i + 2].to_digit(16), chars[i + 3].to_digit(16))
                        {
                            bytes.push(((hi << 4) | lo) as u8);
                            i += 4;
                            continue;
                        }
                    }
                    bytes.push(b'\\');
                    bytes.push(b'x');
                    i += 2;
                }
                's' => {
                    let mut j = i + 2;
                    while j < len && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > i + 2 {
                        let digits: String = chars[i + 2..j].iter().collect();
                        if let Ok(ms) = digits.parse::<u64>() {
                            flush_bytes(&mut tokens, &mut bytes);
                            tokens.push(SendToken::Delay(ms));
                            i = j;
                            continue;
                        }
                    }
                    bytes.push(b'\\');
                    bytes.push(b's');
                    i += 2;
                }
                'c' => {
                    if i + 2 < len {
                        let key = chars[i + 2];
                        if key.is_ascii() {
                            let upper = (key as u8).to_ascii_uppercase();
                            let control = if upper == b'?' {
                                0x7f
                            } else if (b'@'..=b'_').contains(&upper) {
                                upper & 0x1f
                            } else {
                                key as u8 & 0x1f
                            };
                            bytes.push(control);
                            i += 3;
                            continue;
                        }
                    }
                    bytes.push(b'\\');
                    bytes.push(b'c');
                    i += 2;
                }
                other => {
                    // Unknown escape: preserve it verbatim.
                    bytes.push(b'\\');
                    push_char(&mut bytes, other);
                    i += 2;
                }
            }
            continue;
        }

        if ch == '$' && i + 1 < len && chars[i + 1] == '{' {
            if let Some(rel) = chars[i + 2..].iter().position(|&c| c == '}') {
                let name_end = i + 2 + rel;
                let name: String = chars[i + 2..name_end].iter().collect();
                if !name.is_empty() {
                    flush_bytes(&mut tokens, &mut bytes);
                    tokens.push(SendToken::Var(name));
                    i = name_end + 1;
                    continue;
                }
            }
            bytes.push(b'$');
            i += 1;
            continue;
        }

        push_char(&mut bytes, ch);
        i += 1;
    }
    flush_bytes(&mut tokens, &mut bytes);
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn captures() -> TriggerCaptures {
        use crate::scanner::CaptureEntry;
        TriggerCaptures::from_entries(vec![
            CaptureEntry { variable: "0".into(), value: "full\\r".into() },
            CaptureEntry { variable: "1".into(), value: "one\\x41".into() },
            CaptureEntry { variable: "file".into(), value: "a.txt".into() },
        ])
    }

    #[test]
    fn parses_basic_and_byte_delays_control_escapes() {
        let t = SendTemplate::parse(r"cmd\r\n\t\x41\s500\cC\cD\cZ\c\\c]\x1b\x7f");
        assert_eq!(
            t.tokens(),
            &[
                SendToken::Bytes(
                    b"cmd\r\n\tA".to_vec()
                ),
                SendToken::Delay(500),
                SendToken::Bytes(vec![0x03, 0x04, 0x1a, 0x1c, 0x1d, 0x1b, 0x7f]),
            ]
        );
    }

    #[test]
    fn control_keys_match_expected_bytes() {
        let t = SendTemplate::parse("\\cC");
        assert_eq!(t.tokens(), &[SendToken::Bytes(vec![0x03])]);
        let t = SendTemplate::parse("\\c\\");
        assert_eq!(t.tokens(), &[SendToken::Bytes(vec![0x1c])]);
        let t = SendTemplate::parse("\\c]");
        assert_eq!(t.tokens(), &[SendToken::Bytes(vec![0x1d])]);
    }

    #[test]
    fn expands_variables_after_escape_parsing() {
        let t = SendTemplate::parse("${file}\\r\\s100cat ${1}\\r");
        let caps = captures();
        let steps = t.expand(&caps);
        assert_eq!(
            steps,
            vec![
                SendStep::Text(b"a.txt\r".to_vec()),
                SendStep::Delay(100),
                SendStep::Text(b"cat one\\x41\r".to_vec()),
            ]
        );
    }

    #[test]
    fn captured_escape_text_is_not_reinterpreted() {
        let t = SendTemplate::parse("${0}");
        let steps = t.expand(&captures());
        assert_eq!(steps, vec![SendStep::Text(b"full\\r".to_vec())]);
        // An escaped dollar byte is literal and never starts a variable.
        let literal = SendTemplate::parse("\\x24{file}");
        assert!(literal.variable_refs().is_empty());
        assert_eq!(
            literal.expand(&captures()),
            vec![SendStep::Text(b"${file}".to_vec())]
        );
    }

    #[test]
    fn unknown_variable_expands_to_empty() {
        let t = SendTemplate::parse("a${missing}b");
        assert_eq!(
            t.expand(&captures()),
            vec![SendStep::Text(b"ab".to_vec())]
        );
        assert_eq!(t.variable_refs(), vec!["missing".to_string()]);
    }

    #[test]
    fn adjacent_text_merges_across_variables_and_escapes() {
        let t = SendTemplate::parse("a${file}b\\r");
        assert_eq!(
            t.expand(&captures()),
            vec![SendStep::Text(b"aa.txtb\r".to_vec())]
        );
    }

    #[test]
    fn malformed_escapes_and_variables_are_preserved() {
        let t = SendTemplate::parse("\\q \\xZZ ${} $ {0}");
        let steps = t.expand(&TriggerCaptures::default());
        assert_eq!(steps, vec![SendStep::Text(b"\\q \\xZZ ${} $ {0}".to_vec())]);
    }

    #[test]
    fn empty_send_yields_no_steps() {
        let t = SendTemplate::parse("");
        assert!(t.tokens().is_empty());
        assert!(t.expand(&TriggerCaptures::default()).is_empty());
    }
}
