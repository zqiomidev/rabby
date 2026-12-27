//! Profile → serial connection parameters and text-mode encoding helpers.
//!
//! Pure logic only: no device is opened here, so all validation, line-ending
//! and encoding rules can be unit-tested without serial hardware.

use std::{fmt, str::FromStr};

use dotterm_profile::{ConnectionConfig, LineEnding, Profile};

use crate::AdapterError;

/// Default serial framing parameters (docs/03 §6.4).
pub const DEFAULT_DATA_BITS: u8 = 8;
pub const DEFAULT_PARITY: &str = "none";
pub const DEFAULT_STOP_BITS: &str = "one";
pub const DEFAULT_FLOW_CONTROL: &str = "none";
pub const DEFAULT_ENCODING: &str = "utf-8";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataBits {
    Five,
    Six,
    Seven,
    Eight,
}

impl DataBits {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Five => 5,
            Self::Six => 6,
            Self::Seven => 7,
            Self::Eight => 8,
        }
    }
}

impl FromStr for DataBits {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "5" | "five" => Ok(Self::Five),
            "6" | "six" => Ok(Self::Six),
            "7" | "seven" => Ok(Self::Seven),
            "8" | "eight" => Ok(Self::Eight),
            other => Err(format!(
                "invalid data_bits '{other}': expected 5, 6, 7 or 8"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Odd,
    Even,
    Mark,
    Space,
}

impl FromStr for Parity {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "n" => Ok(Self::None),
            "odd" | "o" => Ok(Self::Odd),
            "even" | "e" => Ok(Self::Even),
            "mark" | "m" => Ok(Self::Mark),
            "space" | "s" => Ok(Self::Space),
            other => Err(format!(
                "invalid parity '{other}': expected none, odd, even, mark or space"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopBits {
    One,
    Two,
}

impl FromStr for StopBits {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "one" | "1" => Ok(Self::One),
            "two" | "2" => Ok(Self::Two),
            other => Err(format!(
                "invalid stop_bits '{other}': expected one or two"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowControl {
    None,
    Software,
    Hardware,
}

impl FromStr for FlowControl {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Ok(Self::None),
            "software" | "xonxoff" | "xon/xoff" => Ok(Self::Software),
            "hardware" | "rtscts" | "rts/cts" => Ok(Self::Hardware),
            other => Err(format!(
                "invalid flow_control '{other}': expected none, software or hardware"
            )),
        }
    }
}

/// Text-mode encoding. docs/05 §7.3: the phase-2 serial MVP only supports
/// printable text; non-UTF-8 bytes are replaced lossily.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SerialEncoding {
    Utf8,
}

impl FromStr for SerialEncoding {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let normalized: String = raw
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|c| *c != '-' && *c != '_')
            .collect();
        match normalized.as_str() {
            "utf8" => Ok(Self::Utf8),
            _ => Err(format!(
                "unsupported encoding '{}': serial phase-2 text mode only supports utf-8",
                raw.trim()
            )),
        }
    }
}

impl SerialEncoding {
    /// Decode raw device bytes for display/logging using the configured
    /// encoding's replacement policy (`lossy` for UTF-8).
    pub fn decode_lossy<'a>(self, bytes: &'a [u8]) -> std::borrow::Cow<'a, str> {
        match self {
            Self::Utf8 => String::from_utf8_lossy(bytes),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LineEndingPolicy {
    /// Pass bytes through unchanged.
    #[default]
    Auto,
    /// Normalise every line break to LF (`\n`).
    Lf,
    /// Normalise every line break to CRLF (`\r\n`).
    Crlf,
    /// Normalise every line break to CR (`\r`).
    Cr,
}

impl FromStr for LineEndingPolicy {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "lf" => Ok(Self::Lf),
            "crlf" => Ok(Self::Crlf),
            "cr" => Ok(Self::Cr),
            other => Err(format!(
                "invalid line_ending '{other}': expected auto, lf, crlf or cr"
            )),
        }
    }
}

impl From<LineEnding> for LineEndingPolicy {
    fn from(value: LineEnding) -> Self {
        match value {
            LineEnding::Auto => Self::Auto,
            LineEnding::Lf => Self::Lf,
            LineEnding::Crlf => Self::Crlf,
            LineEnding::Cr => Self::Cr,
        }
    }
}

/// Resolved parameters for opening a serial terminal session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialSpawnSpec {
    pub device: String,
    pub baud_rate: u32,
    pub data_bits: DataBits,
    pub parity: Parity,
    pub stop_bits: StopBits,
    pub flow_control: FlowControl,
    pub encoding: SerialEncoding,
    pub line_ending: LineEndingPolicy,
    pub slow_send: bool,
    pub xon: bool,
    pub xoff: bool,
    pub xany: bool,
}

impl SerialSpawnSpec {
    /// Derive serial parameters from a resolved `kind: terminal` Serial Profile.
    pub fn from_profile(profile: &Profile) -> Result<Self, AdapterError> {
        let Some(ConnectionConfig::Serial {
            device,
            baud_rate,
            data_bits,
            parity,
            stop_bits,
            flow_control,
            encoding,
            line_ending,
            slow_send,
            xoff,
            xany,
            ..
        }) = &profile.connection
        else {
            return Err(AdapterError::NotSerial);
        };

        let device = device.trim();
        if device.is_empty() {
            return Err(AdapterError::Config(
                "serial device must be a non-empty path or COM port name".into(),
            ));
        }
        if device.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(AdapterError::Config(
                "serial device must not contain whitespace or control characters".into(),
            ));
        }
        if *baud_rate == 0 {
            return Err(AdapterError::Config(
                "baud_rate must be greater than 0".into(),
            ));
        }

        let data_bits = parse_optional(data_bits.map(|v| v.to_string()), DEFAULT_DATA_BITS.to_string(), "data_bits")?;
        let parity = parse_optional(parity.clone(), DEFAULT_PARITY.to_string(), "parity")?;
        let stop_bits = parse_optional(stop_bits.clone(), DEFAULT_STOP_BITS.to_string(), "stop_bits")?;
        let flow_control = parse_optional(
            flow_control.clone(),
            DEFAULT_FLOW_CONTROL.to_string(),
            "flow_control",
        )?;

        let terminal = profile.terminal.clone().unwrap_or_default();
        let encoding_raw = encoding
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(terminal.encoding);
        let encoding: SerialEncoding = parse_field(&encoding_raw, "encoding")?;
        let line_ending: LineEndingPolicy = match line_ending.as_deref().map(str::trim) {
            Some(raw) if !raw.is_empty() => parse_field(raw, "line_ending")?,
            _ => LineEndingPolicy::from(terminal.line_ending),
        };

        Ok(Self {
            device: device.to_string(),
            baud_rate: *baud_rate,
            data_bits,
            parity,
            stop_bits,
            flow_control,
            encoding,
            line_ending,
            slow_send: slow_send.unwrap_or(false),
            xon: matches!(flow_control, FlowControl::Software),
            xoff: *xoff,
            xany: *xany,
        })
    }
}

fn parse_optional<T>(raw: Option<String>, default: String, field: &str) -> Result<T, AdapterError>
where
    T: FromStr<Err = String>,
{
    let value = raw
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default);
    parse_field(&value, field)
}

fn parse_field<T: FromStr<Err = String>>(raw: &str, field: &str) -> Result<T, AdapterError> {
    raw.parse::<T>()
        .map_err(|e| AdapterError::Config(format!("{field}: {e}")))
}

/// Transform outgoing terminal input into device bytes.
///
/// Text mode: input is decoded as UTF-8 with replacement (`lossy`) and
/// re-encoded, then line breaks are normalised according to `line_ending`.
pub fn encode_outgoing(
    data: &[u8],
    encoding: SerialEncoding,
    line_ending: LineEndingPolicy,
) -> Vec<u8> {
    let text = encoding.decode_lossy(data);
    apply_line_ending(&text, line_ending).into_bytes()
}

/// Normalise CR, LF and CRLF line breaks in `text` to the requested policy.
pub fn apply_line_ending(text: &str, line_ending: LineEndingPolicy) -> String {
    if line_ending == LineEndingPolicy::Auto || !text.contains(['\r', '\n']) {
        return text.to_string();
    }
    let target = match line_ending {
        LineEndingPolicy::Auto => unreachable!(),
        LineEndingPolicy::Lf => "\n",
        LineEndingPolicy::Crlf => "\r\n",
        LineEndingPolicy::Cr => "\r",
    };
    let mut out = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(target);
            }
            '\n' => out.push_str(target),
            other => out.push(other),
        }
    }
    out
}

impl fmt::Display for DataBits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_u8())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_profile::Profile;

    fn serial_profile(connection_yaml: &str) -> Profile {
        let yaml = format!(
            "schema_version: 1\nid: serial-board\nkind: terminal\nconnection:\n  type: serial\n{connection_yaml}"
        );
        let parsed = dotterm_profile::parse::parse(&yaml, dotterm_profile::Format::Yaml, "serial-board.yaml").unwrap();
        dotterm_profile::from_value(parsed.value).unwrap()
    }

    #[test]
    fn parses_serial_profile_with_documented_defaults() {
        let profile = serial_profile("  device: /dev/ttyUSB0\n  baud_rate: 115200\n");
        let spec = SerialSpawnSpec::from_profile(&profile).unwrap();
        assert_eq!(spec.device, "/dev/ttyUSB0");
        assert_eq!(spec.baud_rate, 115_200);
        assert_eq!(spec.data_bits, DataBits::Eight);
        assert_eq!(spec.parity, Parity::None);
        assert_eq!(spec.stop_bits, StopBits::One);
        assert_eq!(spec.flow_control, FlowControl::None);
        assert_eq!(spec.encoding, SerialEncoding::Utf8);
        assert_eq!(spec.line_ending, LineEndingPolicy::Auto);
    }

    #[test]
    fn parses_explicit_framing_and_line_ending() {
        let profile = serial_profile(
            "  device: COM3\n  baud_rate: 9600\n  data_bits: 7\n  parity: even\n  stop_bits: two\n  flow_control: hardware\n  encoding: UTF-8\n  line_ending: crlf\n",
        );
        let spec = SerialSpawnSpec::from_profile(&profile).unwrap();
        assert_eq!(spec.device, "COM3");
        assert_eq!(spec.baud_rate, 9600);
        assert_eq!(spec.data_bits, DataBits::Seven);
        assert_eq!(spec.parity, Parity::Even);
        assert_eq!(spec.stop_bits, StopBits::Two);
        assert_eq!(spec.flow_control, FlowControl::Hardware);
        assert_eq!(spec.encoding, SerialEncoding::Utf8);
        assert_eq!(spec.line_ending, LineEndingPolicy::Crlf);
    }

    #[test]
    fn falls_back_to_terminal_encoding_and_line_ending() {
        let yaml = "schema_version: 1\nid: serial-board\nkind: terminal\nconnection:\n  type: serial\n  device: /dev/ttyS0\n  baud_rate: 115200\nterminal:\n  encoding: utf8\n  line_ending: lf\n";
        let parsed = dotterm_profile::parse::parse(yaml, dotterm_profile::Format::Yaml, "s.yaml").unwrap();
        let profile = dotterm_profile::from_value(parsed.value).unwrap();
        let spec = SerialSpawnSpec::from_profile(&profile).unwrap();
        assert_eq!(spec.encoding, SerialEncoding::Utf8);
        assert_eq!(spec.line_ending, LineEndingPolicy::Lf);
    }

    #[test]
    fn config_errors_are_explicit() {
        let cases = [
            "  device: \"  \"\n  baud_rate: 115200\n",
            "  device: \"/dev/tty USB0\"\n  baud_rate: 115200\n",
            "  device: /dev/ttyUSB0\n  baud_rate: 0\n",
            "  device: /dev/ttyUSB0\n  baud_rate: 115200\n  data_bits: 9\n",
            "  device: /dev/ttyUSB0\n  baud_rate: 115200\n  parity: weird\n",
            "  device: /dev/ttyUSB0\n  baud_rate: 115200\n  stop_bits: onepointfive\n",
            "  device: /dev/ttyUSB0\n  baud_rate: 115200\n  flow_control: magic\n",
            "  device: /dev/ttyUSB0\n  baud_rate: 115200\n  encoding: latin1\n",
            "  device: /dev/ttyUSB0\n  baud_rate: 115200\n  line_ending: weird\n",
        ];
        for case in cases {
            let err = SerialSpawnSpec::from_profile(&serial_profile(case)).unwrap_err();
            assert_eq!(err.code(), "serial_config_error", "case: {case:?}");
            assert!(matches!(err, AdapterError::Config(_)), "case: {case:?}");
        }
    }

    #[test]
    fn non_serial_profile_is_rejected() {
        let yaml = "schema_version: 1\nid: local\nkind: terminal\nconnection:\n  type: local\n";
        let parsed = dotterm_profile::parse::parse(yaml, dotterm_profile::Format::Yaml, "local.yaml").unwrap();
        let profile = dotterm_profile::from_value(parsed.value).unwrap();
        assert!(matches!(
            SerialSpawnSpec::from_profile(&profile),
            Err(AdapterError::NotSerial)
        ));
        assert_eq!(AdapterError::NotSerial.code(), "serial_config_error");
    }

    #[test]
    fn line_ending_policies_normalise_cr_lf_crlf() {
        let input = "a\r\nb\nc\rd";
        assert_eq!(apply_line_ending(input, LineEndingPolicy::Auto), input);
        assert_eq!(apply_line_ending(input, LineEndingPolicy::Lf), "a\nb\nc\nd");
        assert_eq!(apply_line_ending(input, LineEndingPolicy::Crlf), "a\r\nb\r\nc\r\nd");
        assert_eq!(apply_line_ending(input, LineEndingPolicy::Cr), "a\rb\rc\rd");
        // Lone CR at end and consecutive breaks.
        assert_eq!(apply_line_ending("x\r", LineEndingPolicy::Crlf), "x\r\n");
        assert_eq!(apply_line_ending("x\r\r\n", LineEndingPolicy::Lf), "x\n\n");
        assert_eq!(apply_line_ending("plain", LineEndingPolicy::Crlf), "plain");
    }

    #[test]
    fn encode_outgoing_is_lossy_utf8_and_policy_aware() {
        // Enter from the terminal arrives as CR; CRLF policy expands it.
        assert_eq!(
            encode_outgoing(b"help\r", SerialEncoding::Utf8, LineEndingPolicy::Crlf),
            b"help\r\n".to_vec()
        );
        assert_eq!(
            encode_outgoing(b"help\r\n", SerialEncoding::Utf8, LineEndingPolicy::Crlf),
            b"help\r\n".to_vec()
        );
        assert_eq!(
            encode_outgoing(b"a\rb", SerialEncoding::Utf8, LineEndingPolicy::Lf),
            b"a\nb".to_vec()
        );
        assert_eq!(
            encode_outgoing(b"a\rb", SerialEncoding::Utf8, LineEndingPolicy::Auto),
            b"a\rb".to_vec()
        );
        // Valid UTF-8 passes through unchanged with Auto.
        let text = "温度=25℃\r\n".as_bytes();
        assert_eq!(
            encode_outgoing(text, SerialEncoding::Utf8, LineEndingPolicy::Auto),
            text.to_vec()
        );
        // Invalid UTF-8 is replaced lossily (phase-2 printable text mode).
        let lossy = encode_outgoing(&[0xff, b'o', b'k'], SerialEncoding::Utf8, LineEndingPolicy::Auto);
        assert_eq!(String::from_utf8(lossy).unwrap(), "\u{fffd}ok");
        assert_eq!(
            SerialEncoding::Utf8.decode_lossy(&[b'a', 0xff]),
            "a\u{fffd}"
        );
    }

    #[test]
    fn framing_token_parsers_accept_aliases() {
        assert_eq!("8".parse::<DataBits>().unwrap(), DataBits::Eight);
        assert_eq!("5".parse::<DataBits>().unwrap(), DataBits::Five);
        assert_eq!("N".parse::<Parity>().unwrap(), Parity::None);
        assert_eq!("o".parse::<Parity>().unwrap(), Parity::Odd);
        assert_eq!("1".parse::<StopBits>().unwrap(), StopBits::One);
        assert_eq!("2".parse::<StopBits>().unwrap(), StopBits::Two);
        assert_eq!("xonxoff".parse::<FlowControl>().unwrap(), FlowControl::Software);
        assert_eq!("rtscts".parse::<FlowControl>().unwrap(), FlowControl::Hardware);
        assert_eq!("utf8".parse::<SerialEncoding>().unwrap(), SerialEncoding::Utf8);
        assert_eq!("CRLF".parse::<LineEndingPolicy>().unwrap(), LineEndingPolicy::Crlf);
    }
}
