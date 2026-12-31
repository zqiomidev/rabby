//! Full SGR state tracking and exact restore sequence generation for the
//! terminal output highlighter (issue #32 feature 3 §6).
//!
//! Tracks every SGR attribute the highlighter must restore after injecting
//! `highlight SGR -> text -> 0m -> restore original SGR`: bold, dim, italic,
//! underline / double underline / styled underlines, blink, rapid blink,
//! overline, superscript / subscript, inverse, hidden, strikethrough,
//! foreground, background and underline color (16/256/truecolor, both
//! semicolon and colon sub-parameter forms).

/// 16/256/24-bit color tracked by the SGR state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SgrColor {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnderlineStyle {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SgrState {
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: UnderlineStyle,
    pub blink: bool,
    pub rapid_blink: bool,
    pub overline: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub inverse: bool,
    pub hidden: bool,
    pub strikethrough: bool,
    pub fg: SgrColor,
    pub bg: SgrColor,
    pub underline_color: SgrColor,
}

impl Default for SgrState {
    fn default() -> Self {
        Self {
            bold: false,
            dim: false,
            italic: false,
            underline: UnderlineStyle::None,
            blink: false,
            rapid_blink: false,
            overline: false,
            superscript: false,
            subscript: false,
            inverse: false,
            hidden: false,
            strikethrough: false,
            fg: SgrColor::Default,
            bg: SgrColor::Default,
            underline_color: SgrColor::Default,
        }
    }
}

impl SgrState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Apply SGR parameters from a CSI `...m` sequence (bytes between `CSI`
    /// and the final `m`; empty means reset).
    pub fn apply_sgr_params(&mut self, params: &[u8]) {
        let text = String::from_utf8_lossy(params);
        if text.is_empty() {
            self.reset();
            return;
        }
        let tokens: Vec<&str> = text.split(';').collect();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = tokens[i];
            if token.is_empty() {
                self.reset();
                i += 1;
                continue;
            }
            if token.contains(':') {
                self.apply_colon_token(token);
                i += 1;
                continue;
            }
            let Ok(code) = token.parse::<u16>() else {
                i += 1;
                continue;
            };
            match code {
                38 | 48 | 58 => {
                    let (color, consumed) = parse_extended_semicolon(&tokens[i + 1..]);
                    if let Some(color) = color {
                        self.set_color(code, color);
                    }
                    i += 1 + consumed;
                }
                _ => {
                    self.apply_simple_code(code);
                    i += 1;
                }
            }
        }
    }

    fn set_color(&mut self, code: u16, color: SgrColor) {
        match code {
            38 => self.fg = color,
            48 => self.bg = color,
            58 => self.underline_color = color,
            _ => {}
        }
    }

    fn apply_colon_token(&mut self, token: &str) {
        let parts: Vec<&str> = token.split(':').collect();
        let Some(code) = parts
            .first()
            .and_then(|p| p.parse::<u16>().ok())
        else {
            return;
        };
        match code {
            4 => {
                let style = parts
                    .get(1)
                    .and_then(|p| p.parse::<u8>().ok())
                    .unwrap_or(1);
                self.underline = match style {
                    0 => UnderlineStyle::None,
                    1 => UnderlineStyle::Single,
                    2 => UnderlineStyle::Double,
                    3 => UnderlineStyle::Curly,
                    4 => UnderlineStyle::Dotted,
                    5 => UnderlineStyle::Dashed,
                    _ => UnderlineStyle::Single,
                };
            }
            38 | 48 | 58 => {
                let Some(mode) = parts.get(1).and_then(|p| p.parse::<u8>().ok()) else {
                    return;
                };
                let color = match mode {
                    5 => parts
                        .get(2)
                        .and_then(|p| p.parse::<u8>().ok())
                        .map(SgrColor::Indexed),
                    2 => {
                        let values: Vec<u8> = parts[2..]
                            .iter()
                            .filter(|p| !p.is_empty())
                            .filter_map(|p| p.parse::<u8>().ok())
                            .collect();
                        if values.len() >= 3 {
                            Some(SgrColor::Rgb(values[0], values[1], values[2]))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(color) = color {
                    self.set_color(code, color);
                }
            }
            _ => self.apply_simple_code(code),
        }
    }

    fn apply_simple_code(&mut self, code: u16) {
        match code {
            0 => self.reset(),
            1 => self.bold = true,
            2 => self.dim = true,
            3 => self.italic = true,
            4 => self.underline = UnderlineStyle::Single,
            5 => self.blink = true,
            6 => self.rapid_blink = true,
            7 => self.inverse = true,
            8 => self.hidden = true,
            9 => self.strikethrough = true,
            21 => self.underline = UnderlineStyle::Double,
            22 => {
                self.bold = false;
                self.dim = false;
            }
            23 => self.italic = false,
            24 => self.underline = UnderlineStyle::None,
            25 => {
                self.blink = false;
                self.rapid_blink = false;
            }
            27 => self.inverse = false,
            28 => self.hidden = false,
            29 => self.strikethrough = false,
            30..=37 => self.fg = SgrColor::Indexed((code - 30) as u8),
            39 => self.fg = SgrColor::Default,
            40..=47 => self.bg = SgrColor::Indexed((code - 40) as u8),
            49 => self.bg = SgrColor::Default,
            53 => self.overline = true,
            55 => self.overline = false,
            59 => self.underline_color = SgrColor::Default,
            73 => {
                self.superscript = true;
                self.subscript = false;
            }
            74 => {
                self.subscript = true;
                self.superscript = false;
            }
            75 => {
                self.superscript = false;
                self.subscript = false;
            }
            90..=97 => self.fg = SgrColor::Indexed((code - 90 + 8) as u8),
            100..=107 => self.bg = SgrColor::Indexed((code - 100 + 8) as u8),
            _ => {}
        }
    }

    /// Exact SGR sequence restoring this state from the default state (used
    /// after `ESC[0m` following a highlighted match). Empty when default.
    pub fn restore_sequence(&self) -> Vec<u8> {
        let mut params: Vec<String> = Vec::new();
        if self.bold {
            params.push("1".into());
        }
        if self.dim {
            params.push("2".into());
        }
        if self.italic {
            params.push("3".into());
        }
        match self.underline {
            UnderlineStyle::None => {}
            UnderlineStyle::Single => params.push("4".into()),
            UnderlineStyle::Double => params.push("21".into()),
            UnderlineStyle::Curly => params.push("4:3".into()),
            UnderlineStyle::Dotted => params.push("4:4".into()),
            UnderlineStyle::Dashed => params.push("4:5".into()),
        }
        if self.blink {
            params.push("5".into());
        }
        if self.rapid_blink {
            params.push("6".into());
        }
        if self.inverse {
            params.push("7".into());
        }
        if self.hidden {
            params.push("8".into());
        }
        if self.strikethrough {
            params.push("9".into());
        }
        if self.overline {
            params.push("53".into());
        }
        if self.superscript {
            params.push("73".into());
        }
        if self.subscript {
            params.push("74".into());
        }
        push_color(&mut params, self.fg, true, 38);
        push_color(&mut params, self.bg, false, 48);
        push_color(&mut params, self.underline_color, false, 58);
        if params.is_empty() {
            return Vec::new();
        }
        format!("\x1b[{}m", params.join(";")).into_bytes()
    }
}

fn push_color(params: &mut Vec<String>, color: SgrColor, foreground: bool, extended: u16) {
    match color {
        SgrColor::Default => {}
        SgrColor::Indexed(index) if index < 8 => {
            params.push((if foreground { 30 } else { 40 } + index as u16).to_string());
        }
        SgrColor::Indexed(index) if index < 16 => {
            params.push((if foreground { 90 } else { 100 } + (index - 8) as u16).to_string());
        }
        SgrColor::Indexed(index) => {
            params.push(format!("{extended};5;{index}"));
        }
        SgrColor::Rgb(r, g, b) => {
            params.push(format!("{extended};2;{r};{g};{b}"));
        }
    }
}

fn parse_extended_semicolon(tokens: &[&str]) -> (Option<SgrColor>, usize) {
    let Some(mode) = tokens.first().and_then(|t| t.parse::<u8>().ok()) else {
        return (None, 0);
    };
    match mode {
        5 => {
            let Some(index) = tokens.get(1).and_then(|t| t.parse::<u8>().ok()) else {
                return (None, 1);
            };
            (Some(SgrColor::Indexed(index)), 2)
        }
        2 => {
            let r = tokens.get(1).and_then(|t| t.parse::<u8>().ok());
            let g = tokens.get(2).and_then(|t| t.parse::<u8>().ok());
            let b = tokens.get(3).and_then(|t| t.parse::<u8>().ok());
            match (r, g, b) {
                (Some(r), Some(g), Some(b)) => (Some(SgrColor::Rgb(r, g, b)), 4),
                _ => (None, 1),
            }
        }
        _ => (None, 1),
    }
}

/// Apply one complete ANSI control sequence to the SGR / alternate-screen
/// state machine. Non-CSI sequences and non-SGR CSI sequences are ignored.
pub fn apply_control_sequence(seq: &[u8], sgr: &mut SgrState, alt_screen: &mut bool) {
    if seq.len() < 3 || seq[0] != 0x1b || seq[1] != b'[' {
        return;
    }
    let Some(&final_byte) = seq.last() else {
        return;
    };
    let body = &seq[2..seq.len() - 1];
    match final_byte {
        b'm' => sgr.apply_sgr_params(body),
        b'h' | b'l' => {
            let Some(rest) = body.strip_prefix(b"?") else {
                return;
            };
            if rest
                .split(|&b| b == b';')
                .any(|mode| matches!(mode, b"1049" | b"47" | b"1047"))
            {
                *alt_screen = final_byte == b'h';
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sgr(params: &str) -> SgrState {
        let mut state = SgrState::default();
        state.apply_sgr_params(params.as_bytes());
        state
    }

    #[test]
    fn tracks_all_attributes_and_restores_exactly() {
        let state = sgr("1;2;3;4;5;6;7;8;9;53;73;31;104;4:3");
        // Later 4:3 overrides underline style; colors: fg red indexed 1, bg
        // bright blue indexed 12.
        assert!(state.bold && state.dim && state.italic);
        assert_eq!(state.underline, UnderlineStyle::Curly);
        assert!(state.blink && state.rapid_blink && state.inverse);
        assert!(state.hidden && state.strikethrough && state.overline);
        assert!(state.superscript && !state.subscript);
        assert_eq!(state.fg, SgrColor::Indexed(1));
        assert_eq!(state.bg, SgrColor::Indexed(12));
        let restore = String::from_utf8(state.restore_sequence()).unwrap();
        assert_eq!(restore, "\x1b[1;2;3;4:3;5;6;7;8;9;53;73;31;104m");

        // Double underline and colon/semicolon truecolor forms.
        let state = sgr("21;38:2::1:2:3;48;5;200;58:2:4:5:6");
        assert_eq!(state.underline, UnderlineStyle::Double);
        assert_eq!(state.fg, SgrColor::Rgb(1, 2, 3));
        assert_eq!(state.bg, SgrColor::Indexed(200));
        assert_eq!(state.underline_color, SgrColor::Rgb(4, 5, 6));
        let restore = String::from_utf8(state.restore_sequence()).unwrap();
        assert_eq!(restore, "\x1b[21;38;2;1;2;3;48;5;200;58;2;4;5;6m");

        // Reset clears everything; reset/off codes clear individual attrs.
        let mut state = state;
        state.apply_sgr_params(b"0");
        assert!(state.is_default());
        assert!(state.restore_sequence().is_empty());
        let mut state = sgr("1;3;4;7;31;48;5;9");
        state.apply_sgr_params(b"22;23;24;27;39;49");
        assert!(state.is_default());
    }

    #[test]
    fn colon_underline_and_bright_colors() {
        assert_eq!(sgr("4:2").underline, UnderlineStyle::Double);
        assert_eq!(sgr("4:0").underline, UnderlineStyle::None);
        assert_eq!(sgr("93;103").fg, SgrColor::Indexed(11));
        assert_eq!(sgr("93;103").bg, SgrColor::Indexed(11));
        assert_eq!(sgr("38:5:42").fg, SgrColor::Indexed(42));
        assert_eq!(sgr("38:2:9:8:7").fg, SgrColor::Rgb(9, 8, 7));
        assert_eq!(sgr("73;74").superscript, false);
        assert_eq!(sgr("73;74").subscript, true);
    }

    #[test]
    fn alt_screen_sequences_set_and_clear_flag() {
        let mut sgr = SgrState::default();
        let mut alt = false;
        apply_control_sequence(b"\x1b[?1049h", &mut sgr, &mut alt);
        assert!(alt);
        apply_control_sequence(b"\x1b[?1049l", &mut sgr, &mut alt);
        assert!(!alt);
        apply_control_sequence(b"\x1b[?47h", &mut sgr, &mut alt);
        assert!(alt);
        apply_control_sequence(b"\x1b[?1047l", &mut sgr, &mut alt);
        assert!(!alt);
        // Non-private mode does not toggle alternate screen.
        apply_control_sequence(b"\x1b[1049h", &mut sgr, &mut alt);
        assert!(!alt);
        // SGR sequence updates state through the same dispatcher.
        apply_control_sequence(b"\x1b[31m", &mut sgr, &mut alt);
        assert_eq!(sgr.fg, SgrColor::Indexed(1));
    }
}
