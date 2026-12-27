//! Profile metadata extraction, quick-string conversion and password prompt decisions.

use dotterm_secrets::SecretRef;

use super::model::*;
use super::parse::is_com_port;

/// Convert a profile back into its Tabby-style quick-connect string (used by
/// BACKSPACE on a selected convertible row).
pub fn quick_connect_string(conn: &ProfileConnection) -> Option<String> {
    match conn.kind? {
        QuickKind::Ssh => {
            let host = conn
                .host
                .as_deref()
                .map(str::trim)
                .filter(|host| !host.is_empty())?;
            let mut out = String::new();
            if let Some(user) = conn
                .user
                .as_deref()
                .map(str::trim)
                .filter(|user| !user.is_empty() && *user != "root")
            {
                out.push_str(user);
                out.push('@');
            }
            push_host(&mut out, host);
            let port = conn.port.unwrap_or(DEFAULT_SSH_PORT);
            if port != DEFAULT_SSH_PORT {
                out.push(':');
                out.push_str(&port.to_string());
            }
            Some(out)
        }
        QuickKind::Telnet => {
            let host = conn
                .host
                .as_deref()
                .map(str::trim)
                .filter(|host| !host.is_empty())?;
            let mut out = String::new();
            push_host(&mut out, host);
            let port = conn.port.unwrap_or(DEFAULT_TELNET_PORT);
            if port != DEFAULT_TELNET_PORT {
                out.push(':');
                out.push_str(&port.to_string());
            }
            Some(out)
        }
        QuickKind::Serial => {
            let device = conn
                .device
                .as_deref()
                .map(str::trim)
                .filter(|device| !device.is_empty())?;
            match conn.baud_rate {
                Some(rate) if rate != DEFAULT_BAUD_RATE => Some(format!("{device}@{rate}")),
                _ => Some(device.to_string()),
            }
        }
    }
}

/// Extract connection metadata from a raw Profile YAML document.
pub fn parse_profile_connection(yaml: &str) -> ProfileConnection {
    let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(yaml) else {
        return ProfileConnection::default();
    };
    let connection = value.get("connection");
    let kind = connection
        .and_then(|c| c.get("type"))
        .and_then(|v| v.as_str())
        .and_then(QuickKind::from_str);
    let host = connection
        .and_then(|c| c.get("host"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let port = connection
        .and_then(|c| c.get("port"))
        .and_then(|v| v.as_u64())
        .and_then(|p| u16::try_from(p).ok());
    let user = connection
        .and_then(|c| c.get("username"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let device = connection
        .and_then(|c| c.get("device"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let baud_rate = connection
        .and_then(|c| c.get("baud_rate"))
        .and_then(|v| v.as_u64())
        .and_then(|b| u32::try_from(b).ok())
        .filter(|b| *b > 0);
    let auth = connection.and_then(|c| c.get("auth"));
    let auth_method = auth
        .and_then(|a| a.get("method"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_ascii_lowercase());
    let password_secret = auth
        .and_then(|a| a.get("password_secret"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let name = value
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    ProfileConnection {
        kind,
        host,
        port,
        user,
        device,
        baud_rate,
        name,
        auth_method,
        password_secret,
    }
}

/// Whether an existing Profile matches a parsed quick-connect target and can
/// be reused instead of creating a new user Profile.
pub fn matches_quick(conn: &ProfileConnection, quick: &QuickConnect) -> bool {
    if conn.kind != Some(quick.kind) {
        return false;
    }
    match quick.kind {
        QuickKind::Ssh => {
            let conn_host = conn.host.as_deref().unwrap_or("").trim();
            let quick_host = quick.host.as_deref().unwrap_or("").trim();
            if conn_host.is_empty() || !conn_host.eq_ignore_ascii_case(quick_host) {
                return false;
            }
            if conn.port.unwrap_or(DEFAULT_SSH_PORT)
                != quick.port.unwrap_or(DEFAULT_SSH_PORT)
            {
                return false;
            }
            let conn_user = conn
                .user
                .as_deref()
                .map(str::trim)
                .filter(|user| !user.is_empty());
            let quick_user = quick
                .user
                .as_deref()
                .map(str::trim)
                .filter(|user| !user.is_empty());
            conn_user == quick_user
        }
        QuickKind::Telnet => {
            let conn_host = conn.host.as_deref().unwrap_or("").trim();
            let quick_host = quick.host.as_deref().unwrap_or("").trim();
            if conn_host.is_empty() || !conn_host.eq_ignore_ascii_case(quick_host) {
                return false;
            }
            conn.port.unwrap_or(DEFAULT_TELNET_PORT)
                == quick.port.unwrap_or(DEFAULT_TELNET_PORT)
        }
        QuickKind::Serial => {
            let conn_device = conn.device.as_deref().unwrap_or("").trim();
            let quick_device = quick.device.as_deref().unwrap_or("").trim();
            if conn_device.is_empty() || !device_eq(conn_device, quick_device) {
                return false;
            }
            conn.baud_rate == quick.baud_rate
        }
    }
}

fn device_eq(a: &str, b: &str) -> bool {
    if is_com_port(a) && is_com_port(b) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Find the first `secret://...` URI embedded in an error message.
pub fn extract_secret_ref(message: &str) -> Option<String> {
    let mut search = message;
    while let Some(idx) = search.find("secret://") {
        let candidate_start = &search[idx..];
        let end = candidate_start
            .char_indices()
            .find(|(_, ch)| {
                !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/' | ':'))
            })
            .map(|(i, _)| i)
            .unwrap_or(candidate_start.len());
        let candidate = &candidate_start[..end];
        if SecretRef::parse(candidate).is_ok() {
            return Some(candidate.to_string());
        }
        search = &candidate_start["secret://".len()..];
    }
    None
}

/// Decide whether a failed `session.open` should open the SSH password prompt.
///
/// - `ssh_secret_error`: the Core error carries the missing `secret://` ref;
///   only prompt when it matches this profile's `password_secret` (or is a
///   password field for a password / keyboard-interactive profile when the
///   message is not about a jump host).
/// - `ssh_auth_failed`: the server rejected an already-supplied password; only
///   prompt again for password-based auth with a configured `password_secret`.
pub fn password_prompt_for_error(
    conn: &ProfileConnection,
    default_user: &str,
    code: &str,
    message: &str,
) -> Option<PasswordPromptInfo> {
    if conn.kind != Some(QuickKind::Ssh) {
        return None;
    }
    let method = conn.auth_method.as_deref().unwrap_or("");
    let expected = conn.password_secret.clone()?;
    let user = conn
        .user
        .clone()
        .filter(|user| !user.trim().is_empty())
        .unwrap_or_else(|| default_user.to_string());
    let host = conn.host.clone()?;
    match code {
        "ssh_secret_error" => {
            if method != "password" && method != "keyboard-interactive" {
                return None;
            }
            let referenced = extract_secret_ref(message)?;
            if message.contains("jump host") && referenced != expected {
                return None;
            }
            let referenced_is_password = SecretRef::parse(&referenced)
                .ok()
                .is_some_and(|reference| reference.field == "password");
            let matches_expected = referenced == expected;
            if !matches_expected && !referenced_is_password {
                return None;
            }
            Some(PasswordPromptInfo {
                secret_ref: if matches_expected { expected } else { referenced },
                user,
                host,
                wrong_password: false,
            })
        }
        "ssh_auth_failed" => {
            if method != "password" && method != "keyboard-interactive" {
                return None;
            }
            if !message.contains("(password)") && !message.contains("(keyboard-interactive)") {
                return None;
            }
            Some(PasswordPromptInfo {
                secret_ref: expected,
                user,
                host,
                wrong_password: true,
            })
        }
        _ => None,
    }
}
