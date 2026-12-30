//! Profile → serial connection parameters and text-mode encoding helpers.
//!
//! Pure logic only: no device is opened here, so all validation and encoding
//! rules can be unit-tested without serial hardware.
//!
//! The serial transport is byte-transparent: raw device bytes are forwarded to
//! the terminal model and client input bytes are written unchanged (no UTF-8
//! lossy round-trip, no adapter-level line-ending rewriting). Newline policy is
//! applied exactly once by the session stream middleware (`input_newlines` /
//! `output_newlines`), so hex/binary modes and arbitrary 0xFF bytes survive.

use std::{fmt, str::FromStr};

use rabby_profile::{ConnectionConfig, Profile};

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

/// Text-mode encoding declaration (docs/05 §7.3). The adapter never re-encodes
/// bytes; only `utf-8` is accepted for text-mode Profiles and the terminal
/// model handles display decoding. Hex/binary stream modes stay byte-exact.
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

        Ok(Self {
            device: device.to_string(),
            baud_rate: *baud_rate,
            data_bits,
            parity,
            stop_bits,
            flow_control,
            encoding,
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

/// Serial transport is byte-transparent: input bytes are written unchanged.
///
/// Text encoding validation lives in [`SerialEncoding`]; newline translation is
/// performed once by the session stream middleware (`input_newlines` /
/// `output_newlines`), never here. This preserves binary/hex bytes (including
/// `0xFF`) and avoids double newline conversion.
pub fn encode_outgoing(data: &[u8]) -> Vec<u8> {
    data.to_vec()
}

impl fmt::Display for DataBits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_u8())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rabby_profile::Profile;

    fn serial_profile(connection_yaml: &str) -> Profile {
        let yaml = format!(
            "schema_version: 1\nid: serial-board\nkind: terminal\nconnection:\n  type: serial\n{connection_yaml}"
        );
        let parsed = rabby_profile::parse::parse(&yaml, rabby_profile::Format::Yaml, "serial-board.yaml").unwrap();
        rabby_profile::from_value(parsed.value).unwrap()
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
    }

    #[test]
    fn parses_explicit_framing() {
        let profile = serial_profile(
            "  device: COM3\n  baud_rate: 9600\n  data_bits: 7\n  parity: even\n  stop_bits: two\n  flow_control: hardware\n  encoding: UTF-8\n",
        );
        let spec = SerialSpawnSpec::from_profile(&profile).unwrap();
        assert_eq!(spec.device, "COM3");
        assert_eq!(spec.baud_rate, 9600);
        assert_eq!(spec.data_bits, DataBits::Seven);
        assert_eq!(spec.parity, Parity::Even);
        assert_eq!(spec.stop_bits, StopBits::Two);
        assert_eq!(spec.flow_control, FlowControl::Hardware);
        assert_eq!(spec.encoding, SerialEncoding::Utf8);
    }

    #[test]
    fn falls_back_to_terminal_encoding() {
        let yaml = "schema_version: 1\nid: serial-board\nkind: terminal\nconnection:\n  type: serial\n  device: /dev/ttyS0\n  baud_rate: 115200\nterminal:\n  encoding: utf8\n";
        let parsed = rabby_profile::parse::parse(yaml, rabby_profile::Format::Yaml, "s.yaml").unwrap();
        let profile = rabby_profile::from_value(parsed.value).unwrap();
        let spec = SerialSpawnSpec::from_profile(&profile).unwrap();
        assert_eq!(spec.encoding, SerialEncoding::Utf8);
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
        let parsed = rabby_profile::parse::parse(yaml, rabby_profile::Format::Yaml, "local.yaml").unwrap();
        let profile = rabby_profile::from_value(parsed.value).unwrap();
        assert!(matches!(
            SerialSpawnSpec::from_profile(&profile),
            Err(AdapterError::NotSerial)
        ));
        assert_eq!(AdapterError::NotSerial.code(), "serial_config_error");
    }

    #[test]
    fn encode_outgoing_is_byte_transparent_preserving_binary_and_newlines() {
        // Serial adapter writes bytes unchanged: no lossy UTF-8 round-trip,
        // no adapter-level newline rewriting (middleware handles it once).
        for input in [
            &b"help\r"[..],
            &b"help\r\n"[..],
            &b"a\rb"[..],
            &b"a\nb"[..],
            &b"\xff\x00\xfeok"[..],
            "温度=25℃\r\n".as_bytes(),
        ] {
            assert_eq!(encode_outgoing(input), input.to_vec());
        }
        assert_eq!(
            encode_outgoing(&[0xff, b'o', b'k']),
            vec![0xff, b'o', b'k']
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
    }
}
