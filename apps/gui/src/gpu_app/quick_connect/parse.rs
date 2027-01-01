//! Parsing quick-connect queries and default provider detection.

use super::model::*;
use super::super::host_port::parse_host_port;

/// Parse a quick-connect query using the active OS user as the SSH fallback.
#[allow(dead_code)]
pub fn parse_quick_connect(query: &str) -> Option<QuickConnect> {
    parse_quick_connect_with_default_user(query, None, &default_os_user())
}

/// Parse a quick-connect query forcing a specific provider (the selector's
/// `连接到 "<输入>"...` rows carry their own connection kind).
pub fn parse_quick_connect_as(query: &str, kind: QuickKind) -> Option<QuickConnect> {
    parse_quick_connect_with_default_user(query, Some(kind), &default_os_user())
}

/// Deterministic variant used by tests and reusable pure logic.
pub fn parse_quick_connect_with_default_user(
    query: &str,
    forced: Option<QuickKind>,
    default_user: &str,
) -> Option<QuickConnect> {
    let trimmed = query.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("ssh")
        || trimmed.eq_ignore_ascii_case("telnet")
        || trimmed.eq_ignore_ascii_case("serial")
    {
        return None;
    }
    let kind = forced
        .or_else(|| detect_prefix_kind(trimmed))
        .unwrap_or_else(|| default_kind_for(trimmed));
    match kind {
        QuickKind::Ssh => parse_ssh(trimmed, default_user),
        QuickKind::Telnet => parse_telnet(trimmed),
        QuickKind::Serial => parse_serial(trimmed),
    }
}

/// Default provider for a query without an explicit `ssh `/`telnet `/`serial `
/// prefix: serial-looking devices (`COM3`, `/dev/ttyUSB0`) default to serial,
/// everything else (`user@host`, `host:port`, `host`) defaults to SSH.
pub fn default_quick_kind(query: &str) -> QuickKind {
    let trimmed = query.trim();
    detect_prefix_kind(trimmed).unwrap_or_else(|| default_kind_for(trimmed))
}

fn detect_prefix_kind(raw: &str) -> Option<QuickKind> {
    if starts_with_ci(raw, "ssh ") || starts_with_ci(raw, "ssh://") {
        Some(QuickKind::Ssh)
    } else if starts_with_ci(raw, "telnet ") || starts_with_ci(raw, "telnet://") {
        Some(QuickKind::Telnet)
    } else if starts_with_ci(raw, "serial ") || starts_with_ci(raw, "serial://") {
        Some(QuickKind::Serial)
    } else {
        None
    }
}

fn default_kind_for(raw: &str) -> QuickKind {
    if looks_like_serial(raw) {
        QuickKind::Serial
    } else {
        QuickKind::Ssh
    }
}

fn looks_like_serial(raw: &str) -> bool {
    let base = raw
        .split(['@', ':'])
        .next()
        .unwrap_or(raw)
        .trim();
    is_com_port(base) || base.starts_with("/dev/")
}

fn parse_ssh(raw: &str, default_user: &str) -> Option<QuickConnect> {
    let rest = strip_keyword(raw, "ssh").trim();
    if rest.is_empty() {
        return None;
    }
    let (user_part, host_part) = match rest.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, rest),
    };
    let user = match user_part {
        Some(raw_user) => {
            let trimmed = raw_user.trim();
            if trimmed.is_empty() {
                None
            } else {
                validate_user(trimmed)?;
                Some(trimmed.to_string())
            }
        }
        None => None,
    };
    let (host, port) = parse_host_port(host_part, DEFAULT_SSH_PORT)?;
    Some(QuickConnect {
        kind: QuickKind::Ssh,
        host: Some(host),
        port: Some(port),
        user: Some(user.unwrap_or_else(|| default_user.to_string())),
        device: None,
        baud_rate: None,
    })
}

fn parse_telnet(raw: &str) -> Option<QuickConnect> {
    let rest = strip_keyword(raw, "telnet").trim();
    if rest.is_empty() {
        return None;
    }
    let (user_part, host_part) = match rest.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, rest),
    };
    let user = match user_part {
        Some(raw_user) => {
            let trimmed = raw_user.trim();
            if trimmed.is_empty() {
                None
            } else {
                validate_user(trimmed)?;
                Some(trimmed.to_string())
            }
        }
        None => None,
    };
    let (host, port) = parse_host_port(host_part, DEFAULT_TELNET_PORT)?;
    Some(QuickConnect {
        kind: QuickKind::Telnet,
        host: Some(host),
        port: Some(port),
        user,
        device: None,
        baud_rate: None,
    })
}

fn parse_serial(raw: &str) -> Option<QuickConnect> {
    let rest = strip_keyword(raw, "serial").trim();
    if rest.is_empty() {
        return None;
    }
    let (device_part, baud_part) = if let Some((device, baud)) = rest.rsplit_once('@') {
        (device, Some(baud))
    } else if let Some((device, baud)) = rest.rsplit_once(':') {
        (device, Some(baud))
    } else {
        (rest, None)
    };
    let device = device_part.trim();
    if device.is_empty()
        || device
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let device = if is_com_port(device) {
        device.to_ascii_uppercase()
    } else {
        device.to_string()
    };
    let baud_rate = match baud_part {
        Some(raw_baud) => {
            let raw_baud = raw_baud.trim();
            if raw_baud.is_empty() || !raw_baud.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let rate: u32 = raw_baud.parse().ok()?;
            if rate == 0 {
                return None;
            }
            Some(rate)
        }
        None => None,
    };
    Some(QuickConnect {
        kind: QuickKind::Serial,
        host: None,
        port: None,
        user: None,
        device: Some(device),
        baud_rate,
    })
}

pub(super) fn is_com_port(value: &str) -> bool {
    let Some(rest) = value.get(..3).filter(|p| p.eq_ignore_ascii_case("com")) else {
        return false;
    };
    let _ = rest;
    let digits = &value[3..];
    !digits.is_empty() && digits.len() <= 6 && digits.chars().all(|c| c.is_ascii_digit())
}

fn validate_user(user: &str) -> Option<()> {
    if user.is_empty() || user.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(())
}

fn starts_with_ci(raw: &str, prefix: &str) -> bool {
    raw.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn strip_ci<'a>(raw: &'a str, prefix: &str) -> Option<&'a str> {
    raw.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &raw[prefix.len()..])
}

/// Strip an optional `ssh ` / `ssh://` style prefix for the given keyword.
fn strip_keyword<'a>(raw: &'a str, keyword: &str) -> &'a str {
    let scheme = format!("{keyword}://");
    if let Some(rest) = strip_ci(raw, &scheme) {
        return rest;
    }
    let spaced = format!("{keyword} ");
    if let Some(rest) = strip_ci(raw, &spaced) {
        return rest.trim_start();
    }
    raw
}
