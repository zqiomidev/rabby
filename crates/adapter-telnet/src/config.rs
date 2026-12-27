//! Profile → Telnet connection parameters (pure, no network access).

use std::{
    str::FromStr,
    time::Duration,
};

use dotterm_profile::{ConnectionConfig, Profile};

use crate::AdapterError;

pub const DEFAULT_TELNET_PORT: u16 = 23;
/// Default timeout covering TCP connect + initial negotiation.
pub const DEFAULT_CONNECT_TIMEOUT_SECONDS: u32 = 10;
pub const DEFAULT_TERMINAL_TYPE: &str = "xterm-256color";
pub const DEFAULT_ENCODING: &str = "utf-8";

/// Text-mode encoding; docs/05 §7.3 / phase-2 convention: non-UTF-8 bytes use
/// the `lossy` replacement strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelnetEncoding {
    Utf8,
}

impl FromStr for TelnetEncoding {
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
                "unsupported encoding '{}': telnet phase-2 text mode only supports utf-8",
                raw.trim()
            )),
        }
    }
}

impl TelnetEncoding {
    pub fn decode_lossy<'a>(self, bytes: &'a [u8]) -> std::borrow::Cow<'a, str> {
        match self {
            Self::Utf8 => String::from_utf8_lossy(bytes),
        }
    }
}

/// Resolved parameters for opening a Telnet terminal session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelnetSpawnSpec {
    pub host: String,
    pub port: u16,
    pub connect_timeout: Duration,
    pub encoding: TelnetEncoding,
    /// Terminal type reported through TTYPE when the server asks.
    pub terminal_type: String,
    /// Advertise and honour NAWS window size negotiation.
    pub naws: bool,
    /// Request binary mode (default false: NVT line ending handling).
    pub binary: bool,
    pub cols: u16,
    pub rows: u16,
}

impl TelnetSpawnSpec {
    /// Derive telnet parameters from a resolved `kind: terminal` Telnet Profile.
    pub fn from_profile(profile: &Profile, cols: u16, rows: u16) -> Result<Self, AdapterError> {
        let Some(ConnectionConfig::Telnet {
            host,
            port,
            connect_timeout_seconds,
            encoding,
            ..
        }) = &profile.connection
        else {
            return Err(AdapterError::NotTelnet);
        };

        let host = host.trim();
        // Accept bracketed IPv6 literals such as "[::1]".
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(AdapterError::Config(
                "telnet host must be a non-empty hostname or address".into(),
            ));
        }
        let port = port.unwrap_or(DEFAULT_TELNET_PORT);
        if port == 0 {
            return Err(AdapterError::Config(
                "telnet port must be between 1 and 65535".into(),
            ));
        }
        let connect_timeout_seconds = match connect_timeout_seconds {
            Some(0) => {
                return Err(AdapterError::Config(
                    "connect_timeout_seconds must be at least 1".into(),
                ))
            }
            Some(secs) => *secs,
            None => DEFAULT_CONNECT_TIMEOUT_SECONDS,
        };

        let terminal = profile.terminal.clone().unwrap_or_default();
        let encoding_raw = encoding
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(terminal.encoding);
        let encoding: TelnetEncoding = encoding_raw
            .trim()
            .parse()
            .map_err(|e: String| AdapterError::Config(format!("encoding: {e}")))?;

        Ok(Self {
            host: host.to_string(),
            port,
            connect_timeout: Duration::from_secs(u64::from(connect_timeout_seconds)),
            encoding,
            terminal_type: DEFAULT_TERMINAL_TYPE.to_string(),
            naws: true,
            binary: false,
            cols: cols.max(1),
            rows: rows.max(1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_profile::Profile;

    fn telnet_profile(connection_yaml: &str) -> Profile {
        let yaml = format!(
            "schema_version: 1\nid: core-switch\nkind: terminal\nconnection:\n  type: telnet\n{connection_yaml}"
        );
        let parsed = dotterm_profile::parse::parse(&yaml, dotterm_profile::Format::Yaml, "core-switch.yaml").unwrap();
        dotterm_profile::from_value(parsed.value).unwrap()
    }

    #[test]
    fn parses_telnet_profile_with_defaults() {
        let profile = telnet_profile("  host: 10.0.0.2\n");
        let spec = TelnetSpawnSpec::from_profile(&profile, 100, 30).unwrap();
        assert_eq!(spec.host, "10.0.0.2");
        assert_eq!(spec.port, 23);
        assert_eq!(
            spec.connect_timeout,
            Duration::from_secs(u64::from(DEFAULT_CONNECT_TIMEOUT_SECONDS))
        );
        assert_eq!(spec.encoding, TelnetEncoding::Utf8);
        assert_eq!(spec.terminal_type, DEFAULT_TERMINAL_TYPE);
        assert!(spec.naws);
        assert!(!spec.binary);
        assert_eq!(spec.cols, 100);
        assert_eq!(spec.rows, 30);
    }

    #[test]
    fn parses_explicit_port_timeout_and_ipv6_brackets() {
        let profile = telnet_profile(
            "  host: '[::1]'\n  port: 2323\n  connect_timeout_seconds: 5\n  encoding: UTF-8\n",
        );
        let spec = TelnetSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        assert_eq!(spec.host, "::1");
        assert_eq!(spec.port, 2323);
        assert_eq!(spec.connect_timeout, Duration::from_secs(5));
    }

    #[test]
    fn falls_back_to_terminal_encoding() {
        let yaml = "schema_version: 1\nid: sw\nkind: terminal\nconnection:\n  type: telnet\n  host: sw.local\nterminal:\n  encoding: utf8\n";
        let parsed = dotterm_profile::parse::parse(yaml, dotterm_profile::Format::Yaml, "sw.yaml").unwrap();
        let profile = dotterm_profile::from_value(parsed.value).unwrap();
        let spec = TelnetSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        assert_eq!(spec.encoding, TelnetEncoding::Utf8);
    }

    #[test]
    fn config_errors_are_explicit() {
        let cases = [
            "  host: \"  \"\n",
            "  host: \"bad host\"\n",
            "  host: example.com\n  port: 0\n",
            "  host: example.com\n  connect_timeout_seconds: 0\n",
            "  host: example.com\n  encoding: latin1\n",
        ];
        for case in cases {
            let err = TelnetSpawnSpec::from_profile(&telnet_profile(case), 80, 24).unwrap_err();
            assert_eq!(err.code(), "telnet_config_error", "case: {case:?}");
            assert!(matches!(err, AdapterError::Config(_)), "case: {case:?}");
        }
    }

    #[test]
    fn non_telnet_profile_is_rejected() {
        let yaml = "schema_version: 1\nid: local\nkind: terminal\nconnection:\n  type: local\n";
        let parsed = dotterm_profile::parse::parse(yaml, dotterm_profile::Format::Yaml, "local.yaml").unwrap();
        let profile = dotterm_profile::from_value(parsed.value).unwrap();
        assert!(matches!(
            TelnetSpawnSpec::from_profile(&profile, 80, 24),
            Err(AdapterError::NotTelnet)
        ));
        assert_eq!(AdapterError::NotTelnet.code(), "telnet_config_error");
    }

    #[test]
    fn lossy_decode_replaces_invalid_utf8() {
        assert_eq!(TelnetEncoding::Utf8.decode_lossy(&[b'a', 0xff]), "a\u{fffd}");
    }
}
