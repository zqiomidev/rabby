//! Controlled Telnet codec covering the subset required by the adapter
//! (docs/05 §8.3): IAC command parsing, WILL/WONT/DO/DONT negotiation,
//! NAWS window size subnegotiation, TTYPE terminal type reply, NVT line
//! endings (CRLF / CR NUL) and 0xFF escaping.
//!
//! The codec is a pure state machine: `feed` maps raw server bytes to
//! application data + wire replies, and malformed or hostile sequences never
//! panic or buffer unboundedly. Unknown options are politely refused with
//! WONT/DONT.

pub const IAC: u8 = 255;
pub const DONT: u8 = 254;
pub const DO: u8 = 253;
pub const WONT: u8 = 252;
pub const WILL: u8 = 251;
pub const SB: u8 = 250;
pub const SE: u8 = 240;

pub const OPT_BINARY: u8 = 0;
pub const OPT_ECHO: u8 = 1;
pub const OPT_SGA: u8 = 3;
pub const OPT_TTYPE: u8 = 24;
pub const OPT_NAWS: u8 = 31;

pub const TTYPE_IS: u8 = 0;
pub const TTYPE_SEND: u8 = 1;

/// Upper bound for a subnegotiation payload before it is discarded.
pub const MAX_SUBNEG_LEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum OptionState {
    #[default]
    Unknown,
    /// We offered to enable the option and are waiting for the peer.
    WantYes,
    Yes,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ParseState {
    #[default]
    Data,
    Iac,
    Will,
    Wont,
    Do,
    Dont,
    SbOption,
    SbData,
    SbIac,
}

/// Result of feeding raw server bytes into the codec.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TelnetOutput {
    /// Application data to hand to the terminal model.
    pub data: Vec<u8>,
    /// Negotiation / subnegotiation bytes to send back to the server.
    pub wire: Vec<u8>,
}

pub struct TelnetCodec {
    state: ParseState,
    local: [OptionState; 256],
    remote: [OptionState; 256],
    binary_local: bool,
    binary_remote: bool,
    naws_enabled: bool,
    naws_agreed: bool,
    naws_size: (u16, u16),
    terminal_type: String,
    pending_cr: bool,
    subneg_option: u8,
    subneg_buf: Vec<u8>,
    subneg_overflow: bool,
}

impl TelnetCodec {
    pub fn new(cols: u16, rows: u16, terminal_type: impl Into<String>) -> Self {
        Self {
            state: ParseState::Data,
            local: [OptionState::Unknown; 256],
            remote: [OptionState::Unknown; 256],
            binary_local: false,
            binary_remote: false,
            naws_enabled: true,
            naws_agreed: false,
            naws_size: (cols.max(1), rows.max(1)),
            terminal_type: terminal_type.into(),
            pending_cr: false,
            subneg_option: 0,
            subneg_buf: Vec::new(),
            subneg_overflow: false,
        }
    }

    /// Disable NAWS advertising (kept configurable for tests/Profiles).
    pub fn set_naws_enabled(&mut self, enabled: bool) {
        self.naws_enabled = enabled;
    }

    pub fn is_naws_agreed(&self) -> bool {
        self.naws_agreed
    }

    pub fn is_binary_local(&self) -> bool {
        self.binary_local
    }

    pub fn is_binary_remote(&self) -> bool {
        self.binary_remote
    }

    /// Initial client negotiation: offer WILL NAWS when enabled.
    pub fn initial_wire(&mut self) -> Vec<u8> {
        let mut wire = Vec::new();
        if self.naws_enabled && self.local[OPT_NAWS as usize] == OptionState::Unknown {
            self.local[OPT_NAWS as usize] = OptionState::WantYes;
            wire.extend_from_slice(&[IAC, WILL, OPT_NAWS]);
        }
        wire
    }

    /// Feed raw bytes read from the TCP stream. Returns application data and
    /// any negotiation replies that must be written back.
    pub fn feed(&mut self, input: &[u8]) -> TelnetOutput {
        let mut out = TelnetOutput::default();
        for &byte in input {
            self.feed_byte(byte, &mut out);
        }
        out
    }

    /// Encode terminal input for the server: strict NVT line endings (bare CR
    /// and bare LF both become CRLF; existing CRLF is not doubled) unless
    /// BINARY was negotiated with the peer, then escape 0xFF as IAC IAC.
    /// All other bytes pass through unchanged (no lossy UTF-8 conversion).
    pub fn encode_outgoing(&self, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len() + 8);
        if self.binary_local {
            for &b in data {
                push_escaped(&mut out, b);
            }
            return out;
        }
        for b in nvt_outgoing_bytes(data) {
            push_escaped(&mut out, b);
        }
        out
    }

    /// Update the window size. Returns an NAWS subnegotiation only after the
    /// server has agreed (DO NAWS); otherwise it is remembered for later.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Vec<u8> {
        self.naws_size = (cols.max(1), rows.max(1));
        if self.naws_agreed {
            self.encode_naws()
        } else {
            Vec::new()
        }
    }

    fn encode_naws(&self) -> Vec<u8> {
        let (cols, rows) = self.naws_size;
        let mut wire = vec![IAC, SB, OPT_NAWS];
        for byte in cols.to_be_bytes().into_iter().chain(rows.to_be_bytes()) {
            push_escaped(&mut wire, byte);
        }
        wire.extend_from_slice(&[IAC, SE]);
        wire
    }

    fn feed_byte(&mut self, byte: u8, out: &mut TelnetOutput) {
        match self.state {
            ParseState::Data => {
                if byte == IAC {
                    self.state = ParseState::Iac;
                } else {
                    self.push_app_byte(byte, &mut out.data);
                }
            }
            ParseState::Iac => self.after_iac(byte, out),
            ParseState::Will => {
                self.state = ParseState::Data;
                self.handle_will(byte, &mut out.wire);
            }
            ParseState::Wont => {
                self.state = ParseState::Data;
                self.handle_wont(byte);
            }
            ParseState::Do => {
                self.state = ParseState::Data;
                self.handle_do(byte, &mut out.wire);
            }
            ParseState::Dont => {
                self.state = ParseState::Data;
                self.handle_dont(byte, &mut out.wire);
            }
            ParseState::SbOption => {
                self.subneg_option = byte;
                self.subneg_buf.clear();
                self.subneg_overflow = false;
                self.state = ParseState::SbData;
            }
            ParseState::SbData => {
                if byte == IAC {
                    self.state = ParseState::SbIac;
                } else {
                    self.push_subneg_byte(byte);
                }
            }
            ParseState::SbIac => {
                if byte == IAC {
                    // Escaped 0xFF inside subnegotiation data.
                    self.push_subneg_byte(0xFF);
                    self.state = ParseState::SbData;
                } else if byte == SE {
                    self.handle_subnegotiation(&mut out.wire);
                    self.state = ParseState::Data;
                } else {
                    // Malformed (IAC <other> inside SB): drop the subnegotiation
                    // and treat this byte as what follows an IAC command.
                    self.subneg_buf.clear();
                    self.subneg_overflow = false;
                    self.state = ParseState::Data;
                    self.after_iac(byte, out);
                }
            }
        }
    }

    fn after_iac(&mut self, byte: u8, out: &mut TelnetOutput) {
        match byte {
            IAC => {
                // Escaped 0xFF data byte.
                self.state = ParseState::Data;
                self.push_app_byte(0xFF, &mut out.data);
            }
            WILL => self.state = ParseState::Will,
            WONT => self.state = ParseState::Wont,
            DO => self.state = ParseState::Do,
            DONT => self.state = ParseState::Dont,
            SB => {
                self.subneg_option = 0;
                self.subneg_buf.clear();
                self.subneg_overflow = false;
                self.state = ParseState::SbOption;
            }
            // SE outside SB, NOP, DM, BRK, IP, AO, AYT, EC, EL, GA and any
            // unknown command byte are ignored without error.
            _ => self.state = ParseState::Data,
        }
    }

    fn push_app_byte(&mut self, byte: u8, out: &mut Vec<u8>) {
        if self.binary_remote {
            out.push(byte);
            self.pending_cr = false;
            return;
        }
        if self.pending_cr {
            self.pending_cr = false;
            if byte == 0 {
                // NVT CR NUL is a literal CR; the CR was already emitted.
                return;
            }
        }
        if byte == b'\r' {
            out.push(b'\r');
            self.pending_cr = true;
        } else {
            out.push(byte);
        }
    }

    fn push_subneg_byte(&mut self, byte: u8) {
        if self.subneg_overflow {
            return;
        }
        if self.subneg_buf.len() >= MAX_SUBNEG_LEN {
            self.subneg_overflow = true;
            self.subneg_buf.clear();
            return;
        }
        self.subneg_buf.push(byte);
    }

    fn handle_do(&mut self, option: u8, wire: &mut Vec<u8>) {
        let idx = option as usize;
        match option {
            OPT_NAWS if self.naws_enabled => match self.local[idx] {
                OptionState::Yes => {}
                OptionState::WantYes => {
                    self.local[idx] = OptionState::Yes;
                    self.naws_agreed = true;
                    wire.extend_from_slice(&self.encode_naws());
                }
                _ => {
                    self.local[idx] = OptionState::Yes;
                    self.naws_agreed = true;
                    wire.extend_from_slice(&[IAC, WILL, option]);
                    wire.extend_from_slice(&self.encode_naws());
                }
            },
            OPT_TTYPE => {
                if self.local[idx] != OptionState::Yes {
                    self.local[idx] = OptionState::Yes;
                    wire.extend_from_slice(&[IAC, WILL, option]);
                }
            }
            OPT_BINARY => {
                if self.local[idx] != OptionState::Yes {
                    self.local[idx] = OptionState::Yes;
                    self.binary_local = true;
                    wire.extend_from_slice(&[IAC, WILL, option]);
                }
            }
            _ => {
                if self.local[idx] != OptionState::No {
                    self.local[idx] = OptionState::No;
                    wire.extend_from_slice(&[IAC, WONT, option]);
                }
            }
        }
    }

    fn handle_will(&mut self, option: u8, wire: &mut Vec<u8>) {
        let idx = option as usize;
        match option {
            OPT_ECHO | OPT_SGA | OPT_BINARY => {
                if self.remote[idx] != OptionState::Yes {
                    self.remote[idx] = OptionState::Yes;
                    if option == OPT_BINARY {
                        self.binary_remote = true;
                    }
                    wire.extend_from_slice(&[IAC, DO, option]);
                }
            }
            _ => {
                if self.remote[idx] != OptionState::No {
                    self.remote[idx] = OptionState::No;
                    wire.extend_from_slice(&[IAC, DONT, option]);
                }
            }
        }
    }

    fn handle_wont(&mut self, option: u8) {
        let idx = option as usize;
        if self.remote[idx] != OptionState::No {
            self.remote[idx] = OptionState::No;
            if option == OPT_BINARY {
                self.binary_remote = false;
            }
        }
    }

    fn handle_dont(&mut self, option: u8, wire: &mut Vec<u8>) {
        let idx = option as usize;
        if self.local[idx] == OptionState::Yes {
            self.local[idx] = OptionState::No;
            if option == OPT_NAWS {
                self.naws_agreed = false;
            }
            if option == OPT_BINARY {
                self.binary_local = false;
            }
            wire.extend_from_slice(&[IAC, WONT, option]);
        } else if self.local[idx] == OptionState::WantYes {
            self.local[idx] = OptionState::No;
        }
    }

    fn handle_subnegotiation(&mut self, wire: &mut Vec<u8>) {
        if self.subneg_overflow {
            self.subneg_buf.clear();
            self.subneg_overflow = false;
            return;
        }
        match self.subneg_option {
            OPT_TTYPE
                if self.local[OPT_TTYPE as usize] == OptionState::Yes
                    && self.subneg_buf.as_slice() == [TTYPE_SEND] =>
            {
                wire.extend_from_slice(&[IAC, SB, OPT_TTYPE, TTYPE_IS]);
                for b in self.terminal_type.bytes() {
                    push_escaped(wire, b);
                }
                wire.extend_from_slice(&[IAC, SE]);
            }
            _ => {
                // NAWS from the server and unknown options are ignored safely.
            }
        }
        self.subneg_buf.clear();
    }
}

fn push_escaped(out: &mut Vec<u8>, byte: u8) {
    if byte == IAC {
        out.push(IAC);
        out.push(IAC);
    } else {
        out.push(byte);
    }
}

/// Strict NVT outgoing line endings over raw bytes (RFC 854): CR LF is kept
/// as CR LF, while a bare CR or bare LF becomes CR LF. Every other byte
/// (including 0xFF, which the caller escapes as IAC IAC) passes through.
fn nvt_outgoing_bytes(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 8);
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'\r' => {
                if i + 1 < data.len() && data[i + 1] == b'\n' {
                    i += 2;
                } else {
                    i += 1;
                }
                out.extend_from_slice(b"\r\n");
            }
            b'\n' => {
                out.extend_from_slice(b"\r\n");
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codec() -> TelnetCodec {
        TelnetCodec::new(80, 24, "xterm-256color")
    }

    #[test]
    fn plain_data_and_escaped_ff() {
        let mut c = codec();
        let out = c.feed(b"hello\r\n");
        assert_eq!(out.data, b"hello\r\n");
        assert!(out.wire.is_empty());

        let out = c.feed(&[b'a', IAC, IAC, b'b']);
        assert_eq!(out.data, vec![b'a', 0xFF, b'b']);
        assert!(out.wire.is_empty());
    }

    #[test]
    fn initial_wire_offers_naws_and_do_naws_sends_size() {
        let mut c = TelnetCodec::new(300, 80, "xterm-256color");
        assert_eq!(c.initial_wire(), vec![IAC, WILL, OPT_NAWS]);
        assert_eq!(c.initial_wire(), Vec::<u8>::new(), "offered once");
        assert!(!c.is_naws_agreed());
        // resize before agreement is remembered but emits nothing.
        assert!(c.resize(200, 60).is_empty());

        let out = c.feed(&[IAC, DO, OPT_NAWS]);
        assert!(out.data.is_empty());
        assert!(c.is_naws_agreed());
        // DO in response to our WILL: no second WILL, just SB NAWS with the
        // latest size (200 x 60 = 0x00C8, 0x003C).
        assert_eq!(
            out.wire,
            vec![IAC, SB, OPT_NAWS, 0x00, 0xC8, 0x00, 0x3C, IAC, SE]
        );

        // Subsequent resize sends a fresh subnegotiation.
        let wire = c.resize(80, 24);
        assert_eq!(wire, vec![IAC, SB, OPT_NAWS, 0x00, 0x50, 0x00, 0x18, IAC, SE]);
    }

    #[test]
    fn do_naws_without_prior_offer_replies_will_and_size() {
        let mut c = TelnetCodec::new(80, 24, "xterm");
        let out = c.feed(&[IAC, DO, OPT_NAWS]);
        assert_eq!(
            out.wire,
            vec![
                IAC, WILL, OPT_NAWS, IAC, SB, OPT_NAWS, 0x00, 0x50, 0x00, 0x18, IAC, SE
            ]
        );
        // Repeated DO is ignored.
        assert!(c.feed(&[IAC, DO, OPT_NAWS]).wire.is_empty());
        // Server DONT NAWS disables and confirms with WONT; resize becomes a no-op.
        let out = c.feed(&[IAC, DONT, OPT_NAWS]);
        assert_eq!(out.wire, vec![IAC, WONT, OPT_NAWS]);
        assert!(!c.is_naws_agreed());
        assert!(c.resize(100, 30).is_empty());
    }

    #[test]
    fn naws_escapes_0xff_in_dimensions() {
        let mut c = TelnetCodec::new(255, 0xFF, "xterm");
        let out = c.feed(&[IAC, DO, OPT_NAWS]);
        assert_eq!(
            out.wire,
            vec![
                IAC, WILL, OPT_NAWS, IAC, SB, OPT_NAWS, 0x00, 0xFF, 0xFF, 0x00, 0xFF, 0xFF,
                IAC, SE
            ]
        );
    }

    #[test]
    fn negotiation_accepts_known_and_refuses_unknown_options() {
        let mut c = codec();
        // Server WILL ECHO -> DO ECHO; WILL SGA -> DO SGA.
        assert_eq!(c.feed(&[IAC, WILL, OPT_ECHO]).wire, vec![IAC, DO, OPT_ECHO]);
        assert_eq!(c.feed(&[IAC, WILL, OPT_SGA]).wire, vec![IAC, DO, OPT_SGA]);
        // Duplicate WILL is ignored.
        assert!(c.feed(&[IAC, WILL, OPT_ECHO]).wire.is_empty());
        // Unknown server WILL -> DONT once.
        assert_eq!(c.feed(&[IAC, WILL, 99]).wire, vec![IAC, DONT, 99]);
        assert!(c.feed(&[IAC, WILL, 99]).wire.is_empty());
        // Unknown DO -> WONT once.
        assert_eq!(c.feed(&[IAC, DO, 42]).wire, vec![IAC, WONT, 42]);
        assert!(c.feed(&[IAC, DO, 42]).wire.is_empty());
        // Server WONT ECHO: acknowledged silently.
        assert!(c.feed(&[IAC, WONT, OPT_ECHO]).wire.is_empty());
    }

    #[test]
    fn ttype_reply_to_send_subnegotiation() {
        let mut c = TelnetCodec::new(80, 24, "xterm-256color");
        // Without WILL TTYPE negotiated we do not reply to TTYPE.
        let out = c.feed(&[IAC, SB, OPT_TTYPE, TTYPE_SEND, IAC, SE]);
        assert!(out.wire.is_empty());
        // Negotiate DO TTYPE -> WILL TTYPE, then answer SEND with IS.
        assert_eq!(c.feed(&[IAC, DO, OPT_TTYPE]).wire, vec![IAC, WILL, OPT_TTYPE]);
        let out = c.feed(&[IAC, SB, OPT_TTYPE, TTYPE_SEND, IAC, SE]);
        let mut expected = vec![IAC, SB, OPT_TTYPE, TTYPE_IS];
        expected.extend_from_slice(b"xterm-256color");
        expected.extend_from_slice(&[IAC, SE]);
        assert_eq!(out.wire, expected);
        // SB data split across feeds and escaped 0xFF inside subneg.
        let part1 = [IAC, SB, OPT_TTYPE, TTYPE_SEND, IAC];
        let part2 = [SE];
        assert!(c.feed(&part1).wire.is_empty());
        let out = c.feed(&part2);
        assert_eq!(out.wire, expected);
        let out = c.feed(&[IAC, SB, 99, b'x', IAC, IAC, b'y', IAC, SE]);
        assert!(out.wire.is_empty());
    }

    #[test]
    fn nvt_incoming_line_endings_and_chunk_split() {
        let mut c = codec();
        // CR NUL -> literal CR.
        assert_eq!(c.feed(b"a\r\0b").data, b"a\rb");
        // CR LF stays CR LF.
        assert_eq!(c.feed(b"a\r\nb").data, b"a\r\nb");
        // CR at end of chunk followed by NUL in the next chunk.
        assert_eq!(c.feed(b"x\r").data, b"x\r");
        assert_eq!(c.feed(b"\0y").data, b"y");
        // Bare LF passes through.
        assert_eq!(c.feed(b"l\n").data, b"l\n");
    }

    #[test]
    fn outgoing_nvt_and_escaping() {
        let c = codec();
        // Strict NVT: CR, LF and CRLF all become CRLF without doubling.
        assert_eq!(c.encode_outgoing(b"cmd\r"), b"cmd\r\n".to_vec());
        assert_eq!(c.encode_outgoing(b"cmd\n"), b"cmd\r\n".to_vec());
        assert_eq!(c.encode_outgoing(b"cmd\r\n"), b"cmd\r\n".to_vec());
        assert_eq!(c.encode_outgoing(b"a\rb\nc\r\nd"), b"a\r\nb\r\nc\r\nd".to_vec());
        assert_eq!(c.encode_outgoing(b"plain"), b"plain".to_vec());
        // Non-UTF-8 / binary bytes are preserved and 0xFF is escaped as IAC IAC.
        assert_eq!(c.encode_outgoing(&[0xFF]), vec![IAC, IAC]);
        assert_eq!(
            c.encode_outgoing(&[0xFF, 0x00, 0xFE, b'\n']),
            vec![IAC, IAC, 0x00, 0xFE, b'\r', b'\n']
        );

        // After DO BINARY the client switches to binary local mode: raw bytes,
        // no CR LF expansion, 0xFF escaped as IAC IAC.
        let mut c = codec();
        assert_eq!(c.feed(&[IAC, DO, OPT_BINARY]).wire, vec![IAC, WILL, OPT_BINARY]);
        assert!(c.is_binary_local());
        assert_eq!(
            c.encode_outgoing(&[0xFF, b'\r', b'\n', 0x01]),
            vec![IAC, IAC, b'\r', b'\n', 0x01]
        );
        // BINARY from server disables NVT translation on incoming data.
        assert_eq!(c.feed(&[IAC, WILL, OPT_BINARY]).wire, vec![IAC, DO, OPT_BINARY]);
        assert!(c.is_binary_remote());
        assert_eq!(c.feed(b"a\r\0b").data, b"a\r\0b");
    }

    #[test]
    fn malformed_and_hostile_sequences_do_not_panic_or_blow_up() {
        let mut c = codec();
        // Truncated IAC sequences at EOF of a chunk resume on the next chunk.
        assert!(c.feed(&[IAC]).data.is_empty());
        assert_eq!(c.feed(&[WILL]).wire, Vec::<u8>::new());
        assert_eq!(c.feed(&[OPT_ECHO]).wire, vec![IAC, DO, OPT_ECHO]);
        assert!(c.feed(&[b'o', b'k']).data == b"ok");

        // Stray SE, NOP, unknown command bytes and IAC WILL IAC (option 255).
        let out = c.feed(&[IAC, SE, IAC, 241, IAC, 200, b'z']);
        assert_eq!(out.data, b"z");
        let out = c.feed(&[IAC, WILL, IAC]);
        assert_eq!(out.wire, vec![IAC, DONT, IAC]);

        // Unterminated / huge subnegotiation is bounded and does not panic.
        let mut flood = vec![IAC, SB, OPT_NAWS];
        flood.extend(std::iter::repeat(b'A').take(MAX_SUBNEG_LEN * 2));
        flood.extend_from_slice(&[IAC, SE, b'q']);
        let out = c.feed(&flood);
        assert_eq!(out.data, b"q");

        // Malformed IAC inside SB falls back to command parsing.
        let mut c = codec();
        let out = c.feed(&[IAC, SB, 99, b'x', IAC, WILL, OPT_ECHO]);
        assert_eq!(out.wire, vec![IAC, DO, OPT_ECHO]);
        assert_eq!(c.feed(b"z").data, b"z");

        // Empty input and 0xFF flood do not panic.
        assert_eq!(c.feed(&[]), TelnetOutput::default());
        let all_iac = vec![IAC; 64];
        let _ = c.feed(&all_iac);
    }

    #[test]
    fn naws_can_be_disabled() {
        let mut c = codec();
        c.set_naws_enabled(false);
        assert!(c.initial_wire().is_empty());
        // DO NAWS while disabled is refused with WONT.
        let out = c.feed(&[IAC, DO, OPT_NAWS]);
        assert_eq!(out.wire, vec![IAC, WONT, OPT_NAWS]);
        assert!(!c.is_naws_agreed());
        assert!(c.resize(120, 40).is_empty());
    }
}
