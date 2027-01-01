//! Shared host/port string helpers used by connection editors and the
//! quick-connect parser.
//!
//! Two flavors live here side by side so their boundary rules cannot drift
//! apart: the lenient splitter used to populate editor fields from YAML, and
//! the strict parser used to validate quick-connect input.

/// Lenient `host:port` / `[ipv6]:port` split for editor fields. Missing or
/// malformed ports are returned as an empty string instead of failing so a
/// user can fix the value in the form.
pub(in crate::gpu_app) fn split_host_port(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, port)) = rest.split_once("]:") {
            return (host.to_string(), port.to_string());
        }
    }
    if let Some((host, port)) = raw.rsplit_once(':') {
        if !host.contains(':') {
            return (host.to_string(), port.to_string());
        }
    }
    (raw.to_string(), String::new())
}

/// Format host/port back into `host:port`, bracketing bare IPv6 hosts.
pub(in crate::gpu_app) fn format_host_port(host: &str, port: &str) -> String {
    let host = host.trim();
    let port = port.trim();
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Strict host/port parser for quick connect: validates the host, requires a
/// port in `1..=65535` when present and falls back to `default_port`.
pub(in crate::gpu_app) fn parse_host_port(raw: &str, default_port: u16) -> Option<(String, u16)> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(after) = raw.strip_prefix('[') {
        let end = after.find(']')?;
        let host = &after[..end];
        let rest = &after[end + 1..];
        validate_host(host)?;
        let port = if rest.is_empty() {
            default_port
        } else if let Some(raw_port) = rest.strip_prefix(':') {
            parse_port(raw_port)?
        } else {
            return None;
        };
        return Some((host.to_string(), port));
    }
    // Unbracketed IPv6 literal without a port (`fe80::1`).
    if raw.matches(':').count() > 1 && raw.parse::<std::net::Ipv6Addr>().is_ok() {
        validate_host(raw)?;
        return Some((raw.to_string(), default_port));
    }
    match raw.rsplit_once(':') {
        Some((host, raw_port)) if !host.contains(':') => {
            validate_host(host)?;
            let port = parse_port(raw_port)?;
            Some((host.to_string(), port))
        }
        Some(_) => None,
        None => {
            validate_host(raw)?;
            Some((raw.to_string(), default_port))
        }
    }
}

fn validate_host(host: &str) -> Option<()> {
    if host.is_empty()
        || host.starts_with('-')
        || host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '/')
    {
        return None;
    }
    Some(())
}

fn parse_port(raw: &str) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let port: u32 = trimmed.parse().ok()?;
    if (1..=65535).contains(&port) {
        Some(port as u16)
    } else {
        None
    }
}
