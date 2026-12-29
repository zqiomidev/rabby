//! Core data types, constants and default helpers for the quick-connect flow.

use super::ids::{slug, truncate_id};
use super::{build_profile_yaml, patch_serial_baud_and_id};

/// Tabby's serial baud-rate list (`tabby-serial/src/api.ts`).
pub const BAUD_RATES: &[u32] = &[
    110, 150, 300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
    1500000,
];

/// Default baud rate highlighted in the baud-rate selector.
pub const DEFAULT_BAUD_RATE: u32 = 115200;
pub const DEFAULT_SSH_PORT: u16 = 22;
pub const DEFAULT_TELNET_PORT: u16 = 23;

pub fn default_baud_index() -> usize {
    BAUD_RATES
        .iter()
        .position(|rate| *rate == DEFAULT_BAUD_RATE)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickKind {
    Ssh,
    Telnet,
    Serial,
}

impl QuickKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Telnet => "telnet",
            Self::Serial => "serial",
        }
    }

    pub fn from_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ssh" => Some(Self::Ssh),
            "telnet" => Some(Self::Telnet),
            "serial" => Some(Self::Serial),
            _ => None,
        }
    }
}

/// One parsed quick-connect target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickConnect {
    pub kind: QuickKind,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub device: Option<String>,
    pub baud_rate: Option<u32>,
}

impl QuickConnect {
    pub fn serial(device: impl Into<String>, baud_rate: u32) -> Self {
        Self {
            kind: QuickKind::Serial,
            host: None,
            port: None,
            user: None,
            device: Some(device.into()),
            baud_rate: Some(baud_rate),
        }
    }

    pub(super) fn effective_user(&self) -> String {
        self.user
            .as_deref()
            .map(str::trim)
            .filter(|user| !user.is_empty())
            .map(str::to_string)
            .unwrap_or_else(default_os_user)
    }

    /// Suggested display name (Tabby-style `user@host[:port]` / `host[:port]` /
    /// device name).
    pub fn display_name(&self) -> String {
        match self.kind {
            QuickKind::Ssh => {
                let host = self.host.as_deref().unwrap_or("").trim();
                let mut out = String::new();
                let user = self.effective_user();
                if !user.is_empty() {
                    out.push_str(&user);
                    out.push('@');
                }
                push_host(&mut out, host);
                let port = self.port.unwrap_or(DEFAULT_SSH_PORT);
                if port != DEFAULT_SSH_PORT {
                    out.push(':');
                    out.push_str(&port.to_string());
                }
                out
            }
            QuickKind::Telnet => {
                let host = self.host.as_deref().unwrap_or("").trim();
                let mut out = String::new();
                push_host(&mut out, host);
                let port = self.port.unwrap_or(DEFAULT_TELNET_PORT);
                if port != DEFAULT_TELNET_PORT {
                    out.push(':');
                    out.push_str(&port.to_string());
                }
                out
            }
            QuickKind::Serial => self.device.clone().unwrap_or_default(),
        }
    }

    /// Base profile id (`ssh-<user>-<host>` / `telnet-<host>` / `serial-<port>`).
    pub fn base_id(&self) -> String {
        let raw = match self.kind {
            QuickKind::Ssh => format!(
                "ssh-{}-{}",
                slug(&self.effective_user()),
                slug(self.host.as_deref().unwrap_or(""))
            ),
            QuickKind::Telnet => format!("telnet-{}", slug(self.host.as_deref().unwrap_or(""))),
            QuickKind::Serial => format!("serial-{}", slug(self.device.as_deref().unwrap_or(""))),
        };
        truncate_id(&raw)
    }
}

pub(super) fn push_host(out: &mut String, host: &str) {
    if host.contains(':') {
        out.push('[');
        out.push_str(host);
        out.push(']');
    } else {
        out.push_str(host);
    }
}

/// Connection fields extracted from a Profile document (GUI-side metadata).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileConnection {
    pub kind: Option<QuickKind>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub device: Option<String>,
    pub baud_rate: Option<u32>,
    pub name: Option<String>,
    pub auth_method: Option<String>,
    pub password_secret: Option<String>,
}

/// A user Profile that still needs to be created through Core `profile.create`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileDraft {
    /// SSH / Telnet / Serial quick connect.
    Quick(QuickConnect),
    /// Auto-detected serial Profile patched with the chosen baud rate; the id is
    /// materialized into a new writable user Profile.
    SerialFromAuto {
        base_content: String,
        device: String,
        name: String,
        baud_rate: u32,
    },
}

impl ProfileDraft {
    pub fn base_id(&self) -> String {
        match self {
            Self::Quick(quick) => quick.base_id(),
            Self::SerialFromAuto { device, .. } => {
                truncate_id(&format!("serial-{}", slug(device)))
            }
        }
    }

    pub fn yaml_for_id(&self, id: &str) -> String {
        match self {
            Self::Quick(quick) => build_profile_yaml(quick, id),
            Self::SerialFromAuto {
                base_content,
                baud_rate,
                ..
            } => patch_serial_baud_and_id(base_content, id, *baud_rate),
        }
    }
}

/// Decision returned by [`password_prompt_for_error`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordPromptInfo {
    pub secret_ref: String,
    pub user: String,
    pub host: String,
    /// True when the password was already supplied and rejected by the server.
    pub wrong_password: bool,
}

/// Default local username, matching `adapter-ssh`'s fallback (`USER` /
/// `USERNAME`, else `root`).
pub fn default_os_user() -> String {
    for key in ["USER", "USERNAME", "LOGNAME"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "root".to_string()
}
