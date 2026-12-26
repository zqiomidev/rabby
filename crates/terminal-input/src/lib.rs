//! Keyboard, mouse and paste events -> ANSI/VT byte sequences (`docs/06-terminal-adapters.md` §9).
//!
//! Pure application glue: no VT parsing, no GUI types. GUI converts its key codes
//! into [`KeyEvent`] and sends the resulting bytes through `session.input`.

/// Host platform, kept separate for modifier semantics (`docs/06` §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Platform {
    #[default]
    Windows,
    MacOs,
    Linux,
}

/// Encoding options negotiated with the terminal application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodingConfig {
    pub platform: Platform,
    /// DECCKM: arrows emit `ESC O A` instead of `ESC [ A`.
    pub application_cursor_keys: bool,
    /// Whether bracketed paste wrapping is active (DECSET 2004).
    pub bracketed_paste: bool,
    /// Emit xterm `modifyOtherKeys`-style CSI sequences for modified keys
    /// that have no classic control-code representation.
    pub modify_other_keys: bool,
}

impl Default for EncodingConfig {
    fn default() -> Self {
        Self {
            platform: Platform::Windows,
            application_cursor_keys: false,
            bracketed_paste: false,
            modify_other_keys: true,
        }
    }
}

impl EncodingConfig {
    pub fn for_platform(platform: Platform) -> Self {
        Self { platform, ..Self::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

impl Modifiers {
    pub const NONE: Self = Self { ctrl: false, alt: false, shift: false, super_key: false };
    pub const CTRL: Self = Self { ctrl: true, alt: false, shift: false, super_key: false };
    pub const ALT: Self = Self { ctrl: false, alt: true, shift: false, super_key: false };
    pub const SHIFT: Self = Self { ctrl: false, alt: false, shift: true, super_key: false };

    pub const fn new(ctrl: bool, alt: bool, shift: bool, super_key: bool) -> Self {
        Self { ctrl, alt, shift, super_key }
    }

    pub const fn is_empty(self) -> bool {
        !self.ctrl && !self.alt && !self.shift && !self.super_key
    }

    /// xterm modifier parameter: `1 + shift*1 + alt*2 + ctrl*4 + super*8`.
    pub const fn xterm_param(self) -> u8 {
        1 + (self.shift as u8) + (self.alt as u8) * 2
            + (self.ctrl as u8) * 4 + (self.super_key as u8) * 8
    }

    /// SGR mouse modifier offset: `shift*4 + alt*8 + ctrl*16`.
    pub const fn mouse_param(self) -> u8 {
        (self.shift as u8) * 4 + (self.alt as u8) * 8 + (self.ctrl as u8) * 16
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    /// F1..F12 (extended up to F20).
    Function(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
}

impl KeyEvent {
    pub const fn new(key: Key, modifiers: Modifiers) -> Self {
        Self { key, modifiers }
    }

    pub const fn plain(key: Key) -> Self {
        Self { key, modifiers: Modifiers::NONE }
    }
}

/// SGR (1006) mouse reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    Press,
    Release,
    Drag,
    WheelUp,
    WheelDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub kind: MouseEventKind,
    pub button: MouseButton,
    /// 0-based column.
    pub x: u16,
    /// 0-based row.
    pub y: u16,
    pub modifiers: Modifiers,
}

const ESC: u8 = 0x1B;

/// `DECCKM` enable / disable.
pub const APPLICATION_CURSOR_ENABLE: &[u8] = b"\x1b[?1h";
pub const APPLICATION_CURSOR_DISABLE: &[u8] = b"\x1b[?1l";

/// `DECSET 2004` bracketed paste on / off.
pub const BRACKETED_PASTE_ENABLE: &[u8] = b"\x1b[?2004h";
pub const BRACKETED_PASTE_DISABLE: &[u8] = b"\x1b[?2004l";

/// `DECSET 1006` SGR mouse on / off.
pub const SGR_MOUSE_ENABLE: &[u8] = b"\x1b[?1006h";
pub const SGR_MOUSE_DISABLE: &[u8] = b"\x1b[?1006l";

/// Encode a key event with the default configuration.
pub fn encode_key(event: KeyEvent) -> Vec<u8> {
    encode_key_with(event, &EncodingConfig::default())
}

/// Encode a key event using `config`.
pub fn encode_key_with(event: KeyEvent, config: &EncodingConfig) -> Vec<u8> {
    let KeyEvent { key, modifiers } = event;

    // Alt modifier: classic terminal convention prefixes ESC to the base encoding.
    if modifiers.alt {
        let mut out = vec![ESC];
        out.extend(encode_key_with(
            KeyEvent { key, modifiers: Modifiers { alt: false, ..modifiers } },
            config,
        ));
        return out;
    }

    // Ctrl + printable ASCII -> control byte (0x00..0x1F).
    if modifiers.ctrl && !modifiers.shift && !modifiers.super_key {
        if let Key::Char(c) = key {
            if let Some(control) = ascii_control_byte(c) {
                return vec![control];
            }
        }
        if key == Key::Char(' ') {
            return vec![0x00];
        }
    }

    match key {
        Key::Char(c) => {
            // On macOS, Ctrl+I/J/M etc. still use control codes; handled above.
            let mut buf = [0u8; 4];
            c.encode_utf8(&mut buf).as_bytes().to_vec()
        }
        Key::Enter => {
            if modifiers.ctrl || modifiers.super_key {
                csi(&format!("13;{}u", modifiers.xterm_param())).into_bytes()
            } else {
                vec![b'\r']
            }
        }
        Key::Tab => {
            if modifiers.shift {
                b"\x1b[Z".to_vec()
            } else if modifiers.ctrl {
                csi(&format!("9;{}u", modifiers.xterm_param())).into_bytes()
            } else {
                vec![b'\t']
            }
        }
        Key::Backspace => {
            if modifiers.ctrl {
                vec![0x08]
            } else {
                vec![0x7F]
            }
        }
        Key::Escape => vec![ESC],
        Key::Up | Key::Down | Key::Left | Key::Right => {
            encode_cursor_key(key, modifiers, config)
        }
        Key::Home => encode_modified_nav('H', None, modifiers, config),
        Key::End => encode_modified_nav('F', None, modifiers, config),
        Key::Insert => encode_modified_nav('~', Some(2), modifiers, config),
        Key::Delete => encode_modified_nav('~', Some(3), modifiers, config),
        Key::PageUp => encode_modified_nav('~', Some(5), modifiers, config),
        Key::PageDown => encode_modified_nav('~', Some(6), modifiers, config),
        Key::Function(n) => encode_function_key(n, modifiers, config),
    }
}

/// ASCII Ctrl mapping: letters and `@ [ \ ] ^ _` map to 0x00..0x1F.
fn ascii_control_byte(c: char) -> Option<u8> {
    if !c.is_ascii() {
        return None;
    }
    let b = c as u8;
    match b {
        b'A'..=b'Z' => Some(b - b'A' + 1),
        b'a'..=b'z' => Some(b - b'a' + 1),
        b'@' => Some(0x00),
        b'[' => Some(0x1B),
        b'\\' => Some(0x1C),
        b']' => Some(0x1D),
        b'^' => Some(0x1E),
        b'_' => Some(0x1F),
        _ => None,
    }
}

fn csi(body: &str) -> String {
    let mut s = String::from("\x1b[");
    s.push_str(body);
    s
}

fn encode_cursor_key(key: Key, modifiers: Modifiers, config: &EncodingConfig) -> Vec<u8> {
    let final_byte = match key {
        Key::Up => 'A',
        Key::Down => 'B',
        Key::Right => 'C',
        Key::Left => 'D',
        _ => unreachable!(),
    };

    if modifiers.is_empty() {
        if config.application_cursor_keys {
            return format!("\x1bO{final_byte}").into_bytes();
        }
        return format!("\x1b[{final_byte}").into_bytes();
    }

    // With modifiers, DECCKM SS3 has no xterm standard; use CSI 1;<mod><letter>.
    csi(&format!("1;{}{final_byte}", modifiers.xterm_param())).into_bytes()
}

fn encode_modified_nav(
    final_byte: char,
    tilde_code: Option<u8>,
    modifiers: Modifiers,
    config: &EncodingConfig,
) -> Vec<u8> {
    match tilde_code {
        Some(code) if modifiers.is_empty() => csi(&format!("{code}~")).into_bytes(),
        Some(code) => csi(&format!("{code};{}~", modifiers.xterm_param())).into_bytes(),
        None if modifiers.is_empty() && config.application_cursor_keys => {
            format!("\x1bO{final_byte}").into_bytes()
        }
        None if modifiers.is_empty() => csi(&format!("{final_byte}")).into_bytes(),
        None => csi(&format!("1;{}{final_byte}", modifiers.xterm_param())).into_bytes(),
    }
}

fn encode_function_key(n: u8, modifiers: Modifiers, config: &EncodingConfig) -> Vec<u8> {
    let (prefix, code, ss3_final) = match n {
        1 => ("\x1bO", 0, Some('P')),
        2 => ("\x1bO", 0, Some('Q')),
        3 => ("\x1bO", 0, Some('R')),
        4 => ("\x1bO", 0, Some('S')),
        5 => ("", 15, None),
        6 => ("", 17, None),
        7 => ("", 18, None),
        8 => ("", 19, None),
        9 => ("", 20, None),
        10 => ("", 21, None),
        11 => ("", 23, None),
        12 => ("", 24, None),
        // xterm shifts F13..F20 by 13.
        13..=20 => ("", 25 + (n - 13) * 2, None),
        _ => return Vec::new(),
    };

    if modifiers.is_empty() {
        if let (Some(final_byte), true) = (ss3_final, config.platform != Platform::MacOs) {
            return format!("{prefix}{final_byte}").into_bytes();
        }
        // macOS terminals commonly emit CSI for F1..F4 as well.
        let code = if ss3_final.is_some() { 10 + n } else { code };
        return csi(&format!("{code}~")).into_bytes();
    }

    if let Some(final_byte) = ss3_final {
        // F1..F4 with modifiers: CSI 1;<mod><P..S>.
        return csi(&format!("1;{}{final_byte}", modifiers.xterm_param())).into_bytes();
    }
    csi(&format!("{code};{}~", modifiers.xterm_param())).into_bytes()
}

/// Encode pasted text. When `bracketed` is true, wrap in `ESC[200~` / `ESC[201~`
/// and neutralize any embedded paste terminator so it cannot break out of the frame.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if !bracketed {
        return text.as_bytes().to_vec();
    }
    let mut out = Vec::with_capacity(text.len() + 12);
    out.extend_from_slice(b"\x1b[200~");
    let sanitized = text.replace("\x1b[201~", "[201~");
    out.extend_from_slice(sanitized.as_bytes());
    out.extend_from_slice(b"\x1b[201~");
    out
}

/// Encode an SGR (1006) mouse report. Coordinates are 1-based on the wire.
pub fn encode_mouse(event: MouseEvent) -> Vec<u8> {
    let base = match event.kind {
        MouseEventKind::Press => match event.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            MouseButton::None => 3,
        },
        MouseEventKind::Release => 3,
        MouseEventKind::Drag => 32 + match event.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            MouseButton::None => 3,
        },
        MouseEventKind::WheelUp => 64,
        MouseEventKind::WheelDown => 65,
    };
    let cb = base + event.modifiers.mouse_param();
    let final_byte = if event.kind == MouseEventKind::Release { b'm' } else { b'M' };
    let x = event.x.saturating_add(1);
    let y = event.y.saturating_add(1);
    format!("\x1b[<{cb};{x};{y}{}", final_byte as char).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(event: KeyEvent) -> String {
        String::from_utf8(encode_key(event)).unwrap()
    }

    fn s_with(event: KeyEvent, config: &EncodingConfig) -> String {
        String::from_utf8(encode_key_with(event, config)).unwrap()
    }

    #[test]
    fn ascii_and_unicode() {
        assert_eq!(s(KeyEvent::plain(Key::Char('a'))), "a");
        assert_eq!(s(KeyEvent::plain(Key::Char('中'))), "中");
        assert_eq!(s(KeyEvent::plain(Key::Enter)), "\r");
        assert_eq!(s(KeyEvent::plain(Key::Tab)), "\t");
        assert_eq!(s(KeyEvent::plain(Key::Backspace)), "\x7f");
        assert_eq!(s(KeyEvent::new(Key::Tab, Modifiers::SHIFT)), "\x1b[Z");
    }

    #[test]
    fn ctrl_codes() {
        assert_eq!(encode_key(KeyEvent::new(Key::Char('c'), Modifiers::CTRL)), vec![0x03]);
        assert_eq!(encode_key(KeyEvent::new(Key::Char('C'), Modifiers::CTRL)), vec![0x03]);
        assert_eq!(encode_key(KeyEvent::new(Key::Char('a'), Modifiers::CTRL)), vec![0x01]);
        assert_eq!(encode_key(KeyEvent::new(Key::Char('z'), Modifiers::CTRL)), vec![0x1a]);
        assert_eq!(encode_key(KeyEvent::new(Key::Char('['), Modifiers::CTRL)), vec![0x1b]);
        assert_eq!(encode_key(KeyEvent::new(Key::Char(' '), Modifiers::CTRL)), vec![0x00]);
        assert_eq!(encode_key(KeyEvent::new(Key::Char('_'), Modifiers::CTRL)), vec![0x1f]);
    }

    #[test]
    fn navigation_keys() {
        assert_eq!(s(KeyEvent::plain(Key::Up)), "\x1b[A");
        assert_eq!(s(KeyEvent::plain(Key::Down)), "\x1b[B");
        assert_eq!(s(KeyEvent::plain(Key::Right)), "\x1b[C");
        assert_eq!(s(KeyEvent::plain(Key::Left)), "\x1b[D");
        assert_eq!(s(KeyEvent::plain(Key::Home)), "\x1b[H");
        assert_eq!(s(KeyEvent::plain(Key::End)), "\x1b[F");
        assert_eq!(s(KeyEvent::plain(Key::Insert)), "\x1b[2~");
        assert_eq!(s(KeyEvent::plain(Key::Delete)), "\x1b[3~");
        assert_eq!(s(KeyEvent::plain(Key::PageUp)), "\x1b[5~");
        assert_eq!(s(KeyEvent::plain(Key::PageDown)), "\x1b[6~");

        let app = EncodingConfig { application_cursor_keys: true, ..Default::default() };
        assert_eq!(s_with(KeyEvent::plain(Key::Up), &app), "\x1bOA");
        assert_eq!(s_with(KeyEvent::plain(Key::Home), &app), "\x1bOH");
        assert_eq!(s_with(KeyEvent::plain(Key::End), &app), "\x1bOF");
    }

    #[test]
    fn function_keys() {
        assert_eq!(s(KeyEvent::plain(Key::Function(1))), "\x1bOP");
        assert_eq!(s(KeyEvent::plain(Key::Function(4))), "\x1bOS");
        assert_eq!(s(KeyEvent::plain(Key::Function(5))), "\x1b[15~");
        assert_eq!(s(KeyEvent::plain(Key::Function(11))), "\x1b[23~");
        assert_eq!(s(KeyEvent::plain(Key::Function(12))), "\x1b[24~");
        assert_eq!(s(KeyEvent::new(Key::Function(5), Modifiers::SHIFT)), "\x1b[15;2~");
        assert_eq!(s(KeyEvent::new(Key::Function(1), Modifiers::CTRL)), "\x1b[1;5P");

        let mac = EncodingConfig::for_platform(Platform::MacOs);
        assert_eq!(s_with(KeyEvent::plain(Key::Function(1)), &mac), "\x1b[11~");
    }

    #[test]
    fn alt_and_modified_navigation() {
        assert_eq!(s(KeyEvent::new(Key::Char('b'), Modifiers::ALT)), "\x1bb");
        assert_eq!(s(KeyEvent::new(Key::Char('中'), Modifiers::ALT)), "\x1b中");
        assert_eq!(s(KeyEvent::new(Key::Up, Modifiers::SHIFT)), "\x1b[1;2A");
        assert_eq!(s(KeyEvent::new(Key::Up, Modifiers::CTRL)), "\x1b[1;5A");
        assert_eq!(s(KeyEvent::new(Key::Delete, Modifiers::CTRL)), "\x1b[3;5~");
        // Alt is emitted as an ESC prefix; xterm parameter covers ctrl+shift.
        assert_eq!(s(KeyEvent::new(Key::Up, Modifiers::new(true, true, true, false))), "\x1b\x1b[1;6A");
    }

    #[test]
    fn bracketed_paste_sanitizes_terminator() {
        assert_eq!(BRACKETED_PASTE_ENABLE, b"\x1b[?2004h");
        assert_eq!(BRACKETED_PASTE_DISABLE, b"\x1b[?2004l");
        assert_eq!(encode_paste("ls -la", false), b"ls -la");
        assert_eq!(
            String::from_utf8(encode_paste("echo hi", true)).unwrap(),
            "\x1b[200~echo hi\x1b[201~"
        );
        assert_eq!(
            String::from_utf8(encode_paste("a\x1b[201~b", true)).unwrap(),
            "\x1b[200~a[201~b\x1b[201~"
        );
    }

    #[test]
    fn sgr_mouse_reporting() {
        assert_eq!(
            String::from_utf8(encode_mouse(MouseEvent {
                kind: MouseEventKind::Press,
                button: MouseButton::Left,
                x: 0,
                y: 0,
                modifiers: Modifiers::NONE,
            })).unwrap(),
            "\x1b[<0;1;1M"
        );
        assert_eq!(
            String::from_utf8(encode_mouse(MouseEvent {
                kind: MouseEventKind::WheelUp,
                button: MouseButton::None,
                x: 9,
                y: 4,
                modifiers: Modifiers::SHIFT,
            })).unwrap(),
            "\x1b[<68;10;5M"
        );
        assert_eq!(
            String::from_utf8(encode_mouse(MouseEvent {
                kind: MouseEventKind::Release,
                button: MouseButton::Left,
                x: 2,
                y: 3,
                modifiers: Modifiers::NONE,
            })).unwrap(),
            "\x1b[<3;3;4m"
        );
    }
}
