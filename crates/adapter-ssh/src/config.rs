//! Profile → SSH connection parameters (pure, no network or keychain access).
//!
//! `secret://` references are only validated and canonicalised here; they are
//! resolved at connect time by [`crate::SshAdapter`] through `secrets`.

use std::{
    collections::{BTreeMap, HashSet},
    env as std_env,
    path::PathBuf,
    time::Duration,
};

use dotterm_profile::{AuthMethod, ConnectionConfig, KnownHostsPolicy, Profile};
use dotterm_secrets::SecretRef;

use crate::AdapterError;

pub const DEFAULT_SSH_PORT: u16 = 22;
/// Default connection setup timeout when the Profile leaves it unset. Covers
/// auth resolution, TCP connect, SSH handshake, authentication and session/PTY
/// setup as one end-to-end budget.
pub const DEFAULT_CONNECT_TIMEOUT_SECONDS: u32 = 15;
/// Terminal type requested from the remote sshd.
pub const DEFAULT_TERM: &str = "xterm-256color";
/// Default keepalive interval (docs/03 §6.3 example uses 30s).
pub const DEFAULT_KEEPALIVE_INTERVAL_SECONDS: u32 = 30;
/// Default number of missed keepalives before the transport is failed.
pub const DEFAULT_KEEPALIVE_COUNT: u32 = 3;
/// Maximum ProxyJump chain depth (guards against cycles and runaway configs).
pub const MAX_JUMP_DEPTH: usize = 5;
/// Logical host used for known_hosts and error messages when `proxy_command`
/// is configured without a destination `host`.
pub const PROXY_COMMAND_FALLBACK_HOST: &str = "proxy-command";

/// Authentication method with `secret://` references validated but unresolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshAuthSpec {
    Agent,
    Password {
        /// Canonical `secret://<namespace>/<id>/<field>` URI.
        password_secret: String,
    },
    PrivateKey {
        /// Local paths (already `~`-expanded), tried in order.
        paths: Vec<PathBuf>,
        /// Optional canonical `secret://` URI holding the key passphrase.
        passphrase_secret: Option<String>,
    },
    KeyboardInteractive {
        /// Optional canonical `secret://` URI used to answer prompts.
        password_secret: Option<String>,
    },
}

impl SshAuthSpec {
    /// Human-readable method name for error messages (never a secret value).
    pub fn method_name(&self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Password { .. } => "password",
            Self::PrivateKey { .. } => "private_key",
            Self::KeyboardInteractive { .. } => "keyboard-interactive",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownHostsSpec {
    pub policy: KnownHostsPolicy,
    pub path: PathBuf,
}

/// Keepalive settings for the SSH transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepaliveSpec {
    /// `None` disables keepalives.
    pub interval: Option<Duration>,
    /// Missed keepalives before the connection is considered dead.
    pub max_missed: usize,
}

impl Default for KeepaliveSpec {
    fn default() -> Self {
        Self {
            interval: Some(Duration::from_secs(u64::from(DEFAULT_KEEPALIVE_INTERVAL_SECONDS))),
            max_missed: DEFAULT_KEEPALIVE_COUNT as usize,
        }
    }
}

/// One endpoint plus the parameters needed to open an SSH connection to it.
/// Used both for the target host and for each ProxyJump bastion.
#[derive(Debug, Clone)]
pub struct SshEndpointSpec {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuthSpec,
    pub known_hosts: KnownHostsSpec,
    pub connect_timeout: Duration,
    pub keepalive: KeepaliveSpec,
}

/// A resolved ProxyJump hop (`jump_hosts[].id` references another SSH Profile).
#[derive(Debug, Clone)]
pub struct SshJumpSpec {
    pub id: String,
    pub endpoint: SshEndpointSpec,
}

/// A resolved TCP forward: `bind` on the local (local/dynamic) or remote
/// (remote) side and `destination` (for local/remote forwards).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortForwardSpec {
    pub bind_host: String,
    pub bind_port: u16,
    pub destination_host: String,
    pub destination_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicForwardSpec {
    pub bind_host: String,
    pub bind_port: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshForwardsSpec {
    pub local: Vec<PortForwardSpec>,
    pub remote: Vec<PortForwardSpec>,
    pub dynamic: Vec<DynamicForwardSpec>,
}

/// Transport reconnect policy (`runtime.reconnect`, docs/03 §10). Only SSH
/// has a transport layer to reconnect; scrollback retention is owned by the
/// session actor, not this adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectPolicy {
    pub enabled: bool,
    pub max_retries: u32,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl ReconnectPolicy {
    /// Exponential backoff before retry `attempt` (0-based), capped at
    /// `max_backoff`; `2^attempt` is clamped to avoid overflow.
    pub fn backoff(&self, attempt: u32) -> Duration {
        let factor = 1u32.checked_shl(attempt.min(30)).unwrap_or(u32::MAX);
        let millis = (self.initial_backoff.as_millis() as u64)
            .saturating_mul(u64::from(factor))
            .min(self.max_backoff.as_millis() as u64);
        Duration::from_millis(millis)
    }
}

fn parse_reconnect(profile: &Profile) -> Option<ReconnectPolicy> {
    let cfg = profile.runtime.as_ref()?.reconnect.as_ref()?;
    let initial_backoff = Duration::from_millis(cfg.initial_backoff_ms);
    let max_backoff = Duration::from_millis(cfg.max_backoff_ms.max(cfg.initial_backoff_ms));
    Some(ReconnectPolicy {
        enabled: cfg.enabled,
        max_retries: cfg.max_retries,
        initial_backoff,
        max_backoff,
    })
}

/// Transport proxy used to reach the SSH endpoint (mutually exclusive with
/// ProxyJump/other proxy modes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshProxySpec {
    /// Run a local command through a shell and speak SSH over its stdin/stdout.
    Command { command: String },
    /// SOCKS5 proxy (no authentication) with a CONNECT request to `host:port`.
    Socks5 { host: String, port: u16 },
    /// HTTP proxy using a `CONNECT host:port HTTP/1.1` tunnel.
    Http { host: String, port: u16 },
}

/// Validated SSH algorithm preferences. Empty lists leave russh defaults
/// untouched; non-empty lists replace that algorithm family in the given order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshAlgorithmsSpec {
    pub ciphers: Vec<String>,
    pub kex: Vec<String>,
    pub hmac: Vec<String>,
    pub host_keys: Vec<String>,
    pub compression: Vec<String>,
}

impl SshAlgorithmsSpec {
    fn is_empty(&self) -> bool {
        self.ciphers.is_empty()
            && self.kex.is_empty()
            && self.hmac.is_empty()
            && self.host_keys.is_empty()
            && self.compression.is_empty()
    }
}

/// Resolved parameters for opening an SSH terminal session.
#[derive(Debug, Clone)]
pub struct SshSpawnSpec {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: SshAuthSpec,
    pub known_hosts: KnownHostsSpec,
    /// Remote working directory (`cd` command after the shell starts).
    pub cwd: Option<String>,
    /// Environment variables requested with `env` channel requests.
    pub env: BTreeMap<String, String>,
    pub connect_timeout: Duration,
    pub term: String,
    pub cols: u16,
    pub rows: u16,
    pub keepalive: KeepaliveSpec,
    pub jump_hosts: Vec<SshJumpSpec>,
    pub forwards: SshForwardsSpec,
    pub reconnect: Option<ReconnectPolicy>,
    /// Proxy transport for the first hop (`proxy_command` / SOCKS5 / HTTP).
    pub proxy: Option<SshProxySpec>,
    /// Request X11 forwarding (`x11-req` + local X server relay).
    pub x11: bool,
    /// Forward the local ssh-agent to the remote host.
    pub agent_forward: bool,
    /// Suppress the server's authentication banner (handled by consumers).
    pub skip_banner: bool,
    /// Prefer reusing an existing transport (handled by callers/session layer).
    pub reuse_session: bool,
    /// Remember the remote cwd across reconnects (handled by callers/session layer).
    pub remember_cwd: bool,
    /// Login script entries (executed by consumers after the shell starts).
    pub scripts: Vec<dotterm_profile::model::LoginScriptConfig>,
    /// Input processing options (backspace translation; applied by consumers).
    pub input: Option<dotterm_profile::model::InputProcessingConfig>,
    /// Preferred SSH algorithms; `None` keeps russh defaults.
    pub algorithms: Option<SshAlgorithmsSpec>,
}

/// Source of Profiles for resolving `jump_hosts[].id` references.
///
/// Implemented as a closure so `adapter-ssh` stays independent of
/// `profile-store`; Core passes a resolver backed by its Profile store.
pub trait ProfileResolver {
    fn resolve_profile(&self, id: &str) -> Result<Profile, String>;
}

impl<F> ProfileResolver for F
where
    F: Fn(&str) -> Result<Profile, String>,
{
    fn resolve_profile(&self, id: &str) -> Result<Profile, String> {
        self(id)
    }
}

struct RejectJumps;

impl ProfileResolver for RejectJumps {
    fn resolve_profile(&self, id: &str) -> Result<Profile, String> {
        Err(format!(
            "jump host '{id}' cannot be resolved without a Profile store"
        ))
    }
}

impl SshSpawnSpec {
    /// Derive connection parameters from a resolved `kind: terminal` SSH Profile.
    ///
    /// Profiles without `jump_hosts` work without a resolver; Profiles that
    /// reference jump hosts should use [`Self::from_profile_with_resolver`].
    pub fn from_profile(profile: &Profile, cols: u16, rows: u16) -> Result<Self, AdapterError> {
        Self::from_profile_with_resolver(profile, cols, rows, &RejectJumps)
    }

    /// Derive connection parameters and resolve `jump_hosts[].id` through
    /// `resolver` (recursively following each bastion's own `jump_hosts`).
    pub fn from_profile_with_resolver<R: ProfileResolver + ?Sized>(
        profile: &Profile,
        cols: u16,
        rows: u16,
        resolver: &R,
    ) -> Result<Self, AdapterError> {
        let Some(ConnectionConfig::Ssh {
            host,
            port,
            username,
            auth,
            known_hosts,
            jump_hosts,
            keepalive,
            forwards,
            cwd,
            env,
            connect_timeout_seconds,
            term,
            proxy_command,
            socks_proxy_host,
            socks_proxy_port,
            http_proxy_host,
            http_proxy_port,
            x11,
            agent_forward,
            skip_banner,
            reuse_session,
            remember_cwd,
            scripts,
            input,
            algorithms,
        }) = &profile.connection
        else {
            return Err(AdapterError::NotSsh);
        };

        let proxy = parse_proxy(
            proxy_command.as_deref(),
            socks_proxy_host.as_deref(),
            *socks_proxy_port,
            http_proxy_host.as_deref(),
            *http_proxy_port,
        )?;
        if proxy.is_some() && !jump_hosts.is_empty() {
            return Err(AdapterError::Config(
                "SSH proxy (proxy_command/socks_proxy/http_proxy) cannot be combined with jump_hosts (ProxyJump); configure only one".into(),
            ));
        }
        let proxy_command_mode = matches!(proxy, Some(SshProxySpec::Command { .. }));

        let endpoint = parse_endpoint(
            host,
            *port,
            username.as_deref(),
            auth.as_ref(),
            known_hosts.as_ref(),
            *connect_timeout_seconds,
            keepalive.as_ref(),
            proxy_command_mode,
        )?;

        let mut jumps = Vec::new();
        let mut visited = HashSet::new();
        if !jump_hosts.is_empty() {
            visited.insert(profile.id.clone());
            resolve_jump_hosts(jump_hosts, resolver, &mut visited, 0, &mut jumps)?;
        }

        let terminal = profile.terminal.clone().unwrap_or_default();
        let cwd = cwd
            .clone()
            .or(terminal.cwd)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let mut merged_env = terminal.env;
        if !env.is_empty() {
            merged_env.extend(env.iter().map(|(k, v)| (k.clone(), v.clone())));
        }

        let forwards = parse_forwards(forwards.as_ref())?;
        let algorithms = parse_algorithms(algorithms.as_ref())?;

        Ok(Self {
            host: endpoint.host,
            port: endpoint.port,
            username: endpoint.username,
            auth: endpoint.auth,
            known_hosts: endpoint.known_hosts,
            cwd,
            env: merged_env,
            connect_timeout: endpoint.connect_timeout,
            term: term
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_TERM)
                .to_string(),
            cols: cols.max(1),
            rows: rows.max(1),
            keepalive: endpoint.keepalive,
            jump_hosts: jumps,
            forwards,
            reconnect: parse_reconnect(profile),
            proxy,
            x11: *x11,
            agent_forward: *agent_forward,
            skip_banner: *skip_banner,
            reuse_session: *reuse_session,
            remember_cwd: *remember_cwd,
            scripts: scripts.clone(),
            input: input.clone(),
            algorithms,
        })
    }
}

fn resolve_jump_hosts<R: ProfileResolver + ?Sized>(
    jump_hosts: &[dotterm_profile::JumpHostConfig],
    resolver: &R,
    visited: &mut HashSet<String>,
    depth: usize,
    out: &mut Vec<SshJumpSpec>,
) -> Result<(), AdapterError> {
    if depth >= MAX_JUMP_DEPTH {
        return Err(AdapterError::Config(format!(
            "ProxyJump chain exceeds the maximum depth of {MAX_JUMP_DEPTH}"
        )));
    }
    for jump in jump_hosts {
        let id = jump.id.trim();
        if id.is_empty() || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(AdapterError::Config(
                "jump_hosts entries require a non-empty Profile id without whitespace".into(),
            ));
        }
        if !visited.insert(id.to_string()) {
            return Err(AdapterError::Config(format!(
                "ProxyJump cycle detected at jump host '{id}'"
            )));
        }
        let jump_profile = resolver.resolve_profile(id).map_err(|detail| {
            AdapterError::Config(format!("cannot resolve jump host Profile '{id}': {detail}"))
        })?;
        let Some(ConnectionConfig::Ssh {
            host,
            port,
            username,
            auth,
            known_hosts,
            jump_hosts: nested_jumps,
            keepalive,
            connect_timeout_seconds,
            ..
        }) = &jump_profile.connection
        else {
            return Err(AdapterError::Config(format!(
                "jump host Profile '{id}' must have a `type: ssh` connection"
            )));
        };
        let endpoint = parse_endpoint(
            host,
            *port,
            username.as_deref(),
            auth.as_ref(),
            known_hosts.as_ref(),
            *connect_timeout_seconds,
            keepalive.as_ref(),
            false,
        )
        .map_err(|e| {
            AdapterError::Config(format!("invalid jump host Profile '{id}': {e}"))
        })?;
        // A bastion's own jump hosts are hopped through first.
        if !nested_jumps.is_empty() {
            resolve_jump_hosts(nested_jumps, resolver, visited, depth + 1, out)?;
        }
        out.push(SshJumpSpec {
            id: id.to_string(),
            endpoint,
        });
    }
    Ok(())
}

fn parse_endpoint(
    host: &str,
    port: Option<u16>,
    username: Option<&str>,
    auth: Option<&dotterm_profile::model::SshAuthConfig>,
    known_hosts: Option<&dotterm_profile::KnownHostsConfig>,
    connect_timeout_seconds: Option<u32>,
    keepalive: Option<&dotterm_profile::model::KeepaliveConfig>,
    allow_empty_host: bool,
) -> Result<SshEndpointSpec, AdapterError> {
    let host = host.trim();
    if host.is_empty() && !allow_empty_host {
        return Err(AdapterError::Config(
            "SSH host must be a non-empty hostname or address".into(),
        ));
    }
    if !host.is_empty() && host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AdapterError::Config(
            "SSH host must be a non-empty hostname or address".into(),
        ));
    }
    if host.starts_with('-') {
        return Err(AdapterError::Config(
            "SSH host must not start with '-'".into(),
        ));
    }
    let port = port.unwrap_or(DEFAULT_SSH_PORT);
    if port == 0 {
        return Err(AdapterError::Config(
            "SSH port must be between 1 and 65535".into(),
        ));
    }
    let username = match username.map(str::trim) {
        Some(u) if !u.is_empty() => {
            if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(AdapterError::Config(
                    "SSH username must not contain whitespace or control characters".into(),
                ));
            }
            u.to_string()
        }
        Some(_) => {
            return Err(AdapterError::Config(
                "SSH username must not be empty".into(),
            ))
        }
        None => default_username().ok_or_else(|| {
            AdapterError::Config(
                "SSH username is not set and no local username could be determined".into(),
            )
        })?,
    };

    let auth = parse_auth(auth)?;
    let known_hosts = parse_known_hosts(known_hosts)?;

    let connect_timeout_seconds = match connect_timeout_seconds {
        Some(0) => {
            return Err(AdapterError::Config(
                "connect_timeout_seconds must be at least 1".into(),
            ))
        }
        Some(secs) => secs,
        None => DEFAULT_CONNECT_TIMEOUT_SECONDS,
    };

    let keepalive = match keepalive {
        None => KeepaliveSpec::default(),
        Some(k) => {
            if k.interval_seconds == 0 {
                return Err(AdapterError::Config(
                    "keepalive.interval_seconds must be at least 1".into(),
                ));
            }
            if k.count == 0 {
                return Err(AdapterError::Config(
                    "keepalive.count must be at least 1".into(),
                ));
            }
            KeepaliveSpec {
                interval: Some(Duration::from_secs(u64::from(k.interval_seconds))),
                max_missed: k.count as usize,
            }
        }
    };

    Ok(SshEndpointSpec {
        host: host.to_string(),
        port,
        username,
        auth,
        known_hosts,
        connect_timeout: Duration::from_secs(u64::from(connect_timeout_seconds)),
        keepalive,
    })
}

fn parse_proxy(
    proxy_command: Option<&str>,
    socks_host: Option<&str>,
    socks_port: Option<u16>,
    http_host: Option<&str>,
    http_port: Option<u16>,
) -> Result<Option<SshProxySpec>, AdapterError> {
    let command = match proxy_command.map(str::trim) {
        Some("") | None => None,
        Some(cmd) => {
            if cmd.contains('\0') {
                return Err(AdapterError::Config(
                    "proxy_command must not contain NUL characters".into(),
                ));
            }
            Some(SshProxySpec::Command {
                command: cmd.to_string(),
            })
        }
    };
    let socks = parse_proxy_host_port("socks", socks_host, socks_port)?;
    let http = parse_proxy_host_port("http", http_host, http_port)?;

    let mut configured: Vec<&str> = Vec::new();
    if command.is_some() {
        configured.push("proxy_command");
    }
    if socks.is_some() {
        configured.push("socks_proxy");
    }
    if http.is_some() {
        configured.push("http_proxy");
    }
    if configured.len() > 1 {
        return Err(AdapterError::Config(format!(
            "{} are mutually exclusive; configure only one SSH proxy",
            configured.join(", ")
        )));
    }
    Ok(command.or(socks).or(http))
}

fn parse_proxy_host_port(
    kind: &str,
    host: Option<&str>,
    port: Option<u16>,
) -> Result<Option<SshProxySpec>, AdapterError> {
    let (host, port) = match (host, port) {
        (None, None) => return Ok(None),
        (Some(_), None) => {
            return Err(AdapterError::Config(format!(
                "{kind}_proxy_host requires {kind}_proxy_port"
            )))
        }
        (None, Some(_)) => {
            return Err(AdapterError::Config(format!(
                "{kind}_proxy_port requires {kind}_proxy_host"
            )))
        }
        (Some(host), Some(port)) => (host.trim(), port),
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AdapterError::Config(format!(
            "{kind}_proxy_host must be a non-empty hostname or address"
        )));
    }
    if host.len() > 255 || host.starts_with('-') {
        return Err(AdapterError::Config(format!(
            "{kind}_proxy_host is not a valid hostname or address"
        )));
    }
    if port == 0 {
        return Err(AdapterError::Config(format!(
            "{kind}_proxy_port must be between 1 and 65535"
        )));
    }
    let spec = if kind == "socks" {
        SshProxySpec::Socks5 {
            host: host.to_string(),
            port,
        }
    } else {
        SshProxySpec::Http {
            host: host.to_string(),
            port,
        }
    };
    Ok(Some(spec))
}

fn parse_algorithms(
    config: Option<&dotterm_profile::model::SshAlgorithmsConfig>,
) -> Result<Option<SshAlgorithmsSpec>, AdapterError> {
    let Some(config) = config else {
        return Ok(None);
    };
    let spec = SshAlgorithmsSpec {
        ciphers: validate_algorithm_list("ciphers", &config.ciphers, |name| {
            russh::cipher::Name::try_from(name).is_ok()
        })?,
        kex: validate_algorithm_list("kex", &config.kex, |name| {
            russh::kex::Name::try_from(name).is_ok()
        })?,
        hmac: validate_algorithm_list("hmac", &config.hmac, |name| {
            russh::mac::Name::try_from(name).is_ok()
        })?,
        host_keys: validate_algorithm_list("host_keys", &config.host_keys, |name| {
            name.parse::<russh::keys::Algorithm>().is_ok_and(|algo| {
                russh::Preferred::DEFAULT
                    .key
                    .iter()
                    .any(|supported| *supported == algo)
            })
        })?,
        compression: validate_algorithm_list("compression", &config.compression, |name| {
            russh::compression::Name::try_from(name).is_ok()
        })?,
    };
    if spec.is_empty() {
        Ok(None)
    } else {
        Ok(Some(spec))
    }
}

fn validate_algorithm_list(
    kind: &str,
    list: &[String],
    supported: impl Fn(&str) -> bool,
) -> Result<Vec<String>, AdapterError> {
    let mut out = Vec::with_capacity(list.len());
    for raw in list {
        let name = raw.trim();
        if name.is_empty() {
            return Err(AdapterError::Config(format!(
                "algorithms.{kind} contains an empty algorithm name"
            )));
        }
        if !supported(name) {
            return Err(AdapterError::Config(format!(
                "unsupported SSH {kind} algorithm '{name}'"
            )));
        }
        out.push(name.to_string());
    }
    Ok(out)
}

fn parse_forwards(
    forwards: Option<&dotterm_profile::SshForwardsConfig>,
) -> Result<SshForwardsSpec, AdapterError> {
    let Some(forwards) = forwards else {
        return Ok(SshForwardsSpec::default());
    };
    let parse_port_forward = |kind: &str, index: usize, fwd: &dotterm_profile::PortForwardConfig| {
        let (bind_host, bind_port) = parse_host_port(&fwd.bind).map_err(|e| {
            AdapterError::Config(format!(
                "forwards.{kind}[{index}].bind '{}' is invalid: {e}",
                fwd.bind
            ))
        })?;
        let (destination_host, destination_port) =
            parse_host_port(&fwd.destination).map_err(|e| {
                AdapterError::Config(format!(
                    "forwards.{kind}[{index}].destination '{}' is invalid: {e}",
                    fwd.destination
                ))
            })?;
        Ok::<PortForwardSpec, AdapterError>(PortForwardSpec {
            bind_host,
            bind_port,
            destination_host,
            destination_port,
        })
    };
    let mut local = Vec::new();
    for (i, fwd) in forwards.local.iter().enumerate() {
        local.push(parse_port_forward("local", i, fwd)?);
    }
    let mut remote = Vec::new();
    for (i, fwd) in forwards.remote.iter().enumerate() {
        remote.push(parse_port_forward("remote", i, fwd)?);
    }
    let mut dynamic = Vec::new();
    for (i, fwd) in forwards.dynamic.iter().enumerate() {
        let (bind_host, bind_port) = parse_host_port(&fwd.bind).map_err(|e| {
            AdapterError::Config(format!(
                "forwards.dynamic[{i}].bind '{}' is invalid: {e}",
                fwd.bind
            ))
        })?;
        dynamic.push(DynamicForwardSpec {
            bind_host,
            bind_port,
        });
    }
    Ok(SshForwardsSpec {
        local,
        remote,
        dynamic,
    })
}

/// Parse a `host:port` or `[ipv6]:port` endpoint string.
pub fn parse_host_port(raw: &str) -> Result<(String, u16), String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("must not be empty".into());
    }
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("must not contain whitespace or control characters".into());
    }
    let (host, port_str) = if let Some(rest) = raw.strip_prefix('[') {
        let Some((host, tail)) = rest.split_once(']') else {
            return Err("has an unterminated '[' bracket".into());
        };
        let Some(port) = tail.strip_prefix(':') else {
            return Err("missing ':port' after ']'".into());
        };
        (host, port)
    } else {
        let Some((host, port)) = raw.rsplit_once(':') else {
            return Err("must be host:port".into());
        };
        if host.contains(':') {
            return Err("IPv6 addresses must be enclosed in brackets".into());
        }
        (host, port)
    };
    if host.is_empty() {
        return Err("host must not be empty".into());
    }
    if host.len() > 255 || host.starts_with('-') {
        return Err("host is not valid".into());
    }
    let port: u32 = port_str
        .parse()
        .map_err(|_| format!("invalid port '{port_str}'"))?;
    if !(1..=65535).contains(&port) {
        return Err("port must be between 1 and 65535".into());
    }
    Ok((host.to_string(), port as u16))
}

fn parse_auth(auth: Option<&dotterm_profile::model::SshAuthConfig>) -> Result<SshAuthSpec, AdapterError> {
    let auth = auth.ok_or_else(|| {
        AdapterError::Config(
            "SSH connection requires an auth section (agent, private_key, password, or keyboard-interactive)".into(),
        )
    })?;
    match auth.method {
        // Auto picks the most specific configured credential (private key, then
        // saved password) and falls back to the local SSH agent, mirroring
        // Tabby's automatic auth mode.
        AuthMethod::Auto => {
            if has_private_key(auth) {
                parse_private_key_auth(auth)
            } else if auth
                .password_secret
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                let secret = require_secret_uri(
                    auth.password_secret.as_deref(),
                    "password auth requires password_secret: secret://...",
                )?;
                Ok(SshAuthSpec::Password { password_secret: secret })
            } else {
                Ok(SshAuthSpec::Agent)
            }
        }
        AuthMethod::Agent => Ok(SshAuthSpec::Agent),
        AuthMethod::Password => {
            let secret = require_secret_uri(auth.password_secret.as_deref(), "password auth requires password_secret: secret://...")?;
            Ok(SshAuthSpec::Password { password_secret: secret })
        }
        AuthMethod::PrivateKey => parse_private_key_auth(auth),
        AuthMethod::KeyboardInteractive => {
            let password_secret = match auth.password_secret.as_deref() {
                Some(raw) if !raw.trim().is_empty() => Some(validate_secret_uri(raw.trim())?),
                _ => None,
            };
            Ok(SshAuthSpec::KeyboardInteractive { password_secret })
        }
    }
}

fn has_private_key(auth: &dotterm_profile::model::SshAuthConfig) -> bool {
    auth.private_key
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        || auth.private_keys.iter().any(|s| !s.trim().is_empty())
}

fn parse_private_key_auth(
    auth: &dotterm_profile::model::SshAuthConfig,
) -> Result<SshAuthSpec, AdapterError> {
    let mut raw_paths: Vec<&str> = Vec::new();
    if let Some(raw) = auth.private_key.as_deref() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            raw_paths.push(trimmed);
        }
    }
    for raw in &auth.private_keys {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !raw_paths.contains(&trimmed) {
            raw_paths.push(trimmed);
        }
    }
    if raw_paths.is_empty() {
        return Err(AdapterError::Config(
            "private_key auth requires private_key or private_keys path".into(),
        ));
    }
    let mut paths = Vec::with_capacity(raw_paths.len());
    for raw in raw_paths {
        let path = expand_local_path(raw).ok_or_else(|| {
            AdapterError::Config(format!(
                "cannot expand private_keys path '{raw}': home directory is unknown"
            ))
        })?;
        paths.push(path);
    }
    // Prefer the dedicated passphrase_secret field; keep the legacy generic
    // password_secret field working for private_key auth.
    let passphrase_raw = auth
        .passphrase_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            auth.password_secret
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let passphrase_secret = match passphrase_raw {
        Some(raw) => Some(validate_secret_uri(raw)?),
        None => None,
    };
    Ok(SshAuthSpec::PrivateKey {
        paths,
        passphrase_secret,
    })
}

fn require_secret_uri(raw: Option<&str>, missing_msg: &str) -> Result<String, AdapterError> {
    let raw = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AdapterError::Config(missing_msg.to_string()))?;
    validate_secret_uri(raw)
}

fn validate_secret_uri(raw: &str) -> Result<String, AdapterError> {
    let reference = SecretRef::parse(raw).map_err(|_| {
        // Never echo the raw value: a misconfigured field may hold a plaintext
        // password which must not end up in an error message or log.
        AdapterError::Config(
            "invalid secret reference: expected secret://<namespace>/<id>/<field>".into(),
        )
    })?;
    Ok(reference.uri())
}

fn parse_known_hosts(config: Option<&dotterm_profile::KnownHostsConfig>) -> Result<KnownHostsSpec, AdapterError> {
    // Default: record first-seen keys, reject any change (docs/02 §8, docs/05 §6.4).
    let policy = config.map(|c| c.policy).unwrap_or(KnownHostsPolicy::AcceptNew);
    let path = match config.and_then(|c| c.path.as_deref()).map(str::trim) {
        Some(raw) if !raw.is_empty() => expand_local_path(raw).ok_or_else(|| {
            AdapterError::Config(format!(
                "cannot expand known_hosts path '{raw}': home directory is unknown"
            ))
        })?,
        _ => default_known_hosts_path().ok_or_else(|| {
            AdapterError::Config(
                "known_hosts path is not set and the user home directory could not be determined".into(),
            )
        })?,
    };
    Ok(KnownHostsSpec { policy, path })
}

/// User home directory from `HOME` (Unix) or `USERPROFILE` (Windows).
pub fn home_dir() -> Option<PathBuf> {
    std_env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std_env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// Default known_hosts location: `~/.ssh/known_hosts`.
pub fn default_known_hosts_path() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".ssh").join("known_hosts"))
}

fn default_username() -> Option<String> {
    for key in ["USER", "USERNAME"] {
        if let Ok(value) = std_env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Expand a leading `~`, `~/...` or `~\...` against the local home directory.
pub fn expand_local_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return home_dir().map(|home| home.join(rest));
    }
    Some(PathBuf::from(raw))
}

/// Build the initial command that changes the remote shell's directory.
///
/// The remote shell is unknown, so a POSIX-compatible `cd` is sent after the
/// shell starts: `~` prefixes are kept unquoted so the remote shell expands
/// them, the rest is single-quoted to prevent injection. Returns `None` when
/// there is no cwd to send.
///
/// Note: this command is echoed by the remote PTY and recorded in the remote
/// shell history. There is no portable way to pre-set the cwd of an
/// interactive SSH shell (OpenSSH `exec` is non-interactive, `SetEnv` only
/// accepts server-allowed variables, and disabling PTY echo risks leaving the
/// terminal echo-less on non-POSIX remote shells), so this remains the
/// documented behaviour.
pub fn remote_cd_command(cwd: Option<&str>) -> Option<String> {
    let cwd = cwd?.trim();
    if cwd.is_empty() {
        return None;
    }
    if cwd == "~" {
        return Some("cd -- ~\r".to_string());
    }
    let command = if let Some(rest) = cwd.strip_prefix("~/") {
        format!("cd -- ~/{}", single_quote(rest))
    } else if let Some(rest) = cwd.strip_prefix("~\\") {
        format!("cd -- ~/{}", single_quote(&rest.replace('\\', "/")))
    } else {
        format!("cd -- {}", single_quote(cwd))
    };
    Some(format!("{command}\r"))
}

fn single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotterm_profile::Profile;

    fn ssh_profile(connection_yaml: &str) -> Profile {
        let yaml = format!(
            "schema_version: 1\nid: dev-server\nkind: terminal\nconnection:\n  type: ssh\n{connection_yaml}"
        );
        let parsed = dotterm_profile::parse::parse(&yaml, dotterm_profile::Format::Yaml, "dev-server.yaml").unwrap();
        dotterm_profile::from_value(parsed.value).unwrap()
    }

    #[test]
    fn auto_auth_prefers_configured_credentials_then_agent() {
        let plain = ssh_profile("  host: example.com
  auth:
    method: auto
");
        let spec = SshSpawnSpec::from_profile(&plain, 80, 24).unwrap();
        assert_eq!(spec.auth, SshAuthSpec::Agent);

        let with_password = ssh_profile(
            "  host: example.com
  auth:
    method: auto
    password_secret: secret://ssh/auto/password
",
        );
        let spec = SshSpawnSpec::from_profile(&with_password, 80, 24).unwrap();
        let SshAuthSpec::Password { password_secret } = spec.auth else {
            panic!("expected password auth from auto");
        };
        assert_eq!(password_secret, "secret://ssh/auto/password");

        let with_key = ssh_profile(
            "  host: example.com
  auth:
    method: auto
    private_keys: [~/.ssh/id_ed25519]
",
        );
        let spec = SshSpawnSpec::from_profile(&with_key, 80, 24).unwrap();
        let SshAuthSpec::PrivateKey { paths, .. } = spec.auth else {
            panic!("expected private key auth from auto");
        };
        assert_eq!(paths.len(), 1);
        assert!(paths[0].ends_with("id_ed25519"));
    }

    #[test]
    fn parses_password_profile_with_defaults() {
        let profile = ssh_profile(
            "  host: example.com\n  username: deploy\n  auth:\n    method: password\n    password_secret: secret://ssh/dev-server/password\n",
        );
        let spec = SshSpawnSpec::from_profile(&profile, 100, 30).unwrap();
        assert_eq!(spec.host, "example.com");
        assert_eq!(spec.port, 22);
        assert_eq!(spec.username, "deploy");
        assert_eq!(spec.term, DEFAULT_TERM);
        assert_eq!(spec.cols, 100);
        assert_eq!(spec.rows, 30);
        assert_eq!(
            spec.connect_timeout,
            Duration::from_secs(u64::from(DEFAULT_CONNECT_TIMEOUT_SECONDS))
        );
        assert_eq!(spec.known_hosts.policy, KnownHostsPolicy::AcceptNew);
        assert_eq!(spec.known_hosts.path, default_known_hosts_path().unwrap());
        assert_eq!(
            spec.auth,
            SshAuthSpec::Password {
                password_secret: "secret://ssh/dev-server/password".into()
            }
        );
        assert!(spec.cwd.is_none());
        assert_eq!(spec.keepalive, KeepaliveSpec::default());
        assert_eq!(spec.keepalive.max_missed, 3);
        assert_eq!(
            spec.keepalive.interval,
            Some(Duration::from_secs(30))
        );
        assert!(spec.jump_hosts.is_empty());
        assert_eq!(spec.forwards, SshForwardsSpec::default());
    }

    #[test]
    fn parses_private_key_with_passphrase_generic_fields() {
        // NOTE: dotterm_profile::AuthMethod derives canonical `private_key` and keeps
        // the legacy `privatekey` alias; both parse through the model.
        let profile = ssh_profile(
            "  host: 10.0.0.5\n  port: 2222\n  username: root\n  cwd: \"~/projects/app\"\n  env:\n    EDITOR: nvim\n  connect_timeout_seconds: 5\n  auth:\n    method: privatekey\n    private_key: ~/.ssh/id_ed25519\n    password_secret: secret://ssh/dev-server/passphrase\n  known_hosts:\n    policy: strict\n    path: ~/.ssh/known_hosts_custom\n",
        );
        let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        assert_eq!(spec.host, "10.0.0.5");
        assert_eq!(spec.port, 2222);
        assert_eq!(spec.cwd.as_deref(), Some("~/projects/app"));
        assert_eq!(spec.env.get("EDITOR").map(String::as_str), Some("nvim"));
        assert_eq!(spec.connect_timeout, Duration::from_secs(5));
        assert_eq!(spec.known_hosts.policy, KnownHostsPolicy::Strict);
        assert_eq!(spec.known_hosts.path, home_dir().unwrap().join(".ssh/known_hosts_custom"));
        let SshAuthSpec::PrivateKey { paths, passphrase_secret } = spec.auth else {
            panic!("expected private key auth");
        };
        assert_eq!(paths.len(), 1);
        assert!(paths[0].ends_with("id_ed25519"));
        assert_eq!(
            passphrase_secret.as_deref(),
            Some("secret://ssh/dev-server/passphrase")
        );

        // Dedicated passphrase_secret takes precedence.
        let dedicated = ssh_profile(
            "  host: 10.0.0.5\n  username: root\n  auth:\n    method: private_key\n    private_key: ~/.ssh/id_ed25519\n    passphrase_secret: secret://ssh/dev-server/new-passphrase\n",
        );
        let spec = SshSpawnSpec::from_profile(&dedicated, 80, 24).unwrap();
        let SshAuthSpec::PrivateKey { passphrase_secret, .. } = spec.auth else {
            panic!("expected private key auth");
        };
        assert_eq!(
            passphrase_secret.as_deref(),
            Some("secret://ssh/dev-server/new-passphrase")
        );
    }

    #[test]
    fn parses_keepalive_and_forwards() {
        let profile = ssh_profile(
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  keepalive:\n    interval_seconds: 10\n    count: 5\n  forwards:\n    local:\n      - bind: 127.0.0.1:8080\n        destination: 127.0.0.1:3000\n      - bind: \"[::1]:8443\"\n        destination: \"[::1]:443\"\n    remote:\n      - bind: 127.0.0.1:9000\n        destination: 127.0.0.1:3000\n    dynamic:\n      - bind: 127.0.0.1:1080\n",
        );
        let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        assert_eq!(spec.keepalive.interval, Some(Duration::from_secs(10)));
        assert_eq!(spec.keepalive.max_missed, 5);
        assert_eq!(
            spec.forwards.local,
            vec![
                PortForwardSpec {
                    bind_host: "127.0.0.1".into(),
                    bind_port: 8080,
                    destination_host: "127.0.0.1".into(),
                    destination_port: 3000,
                },
                PortForwardSpec {
                    bind_host: "::1".into(),
                    bind_port: 8443,
                    destination_host: "::1".into(),
                    destination_port: 443,
                },
            ]
        );
        assert_eq!(spec.forwards.remote.len(), 1);
        assert_eq!(
            spec.forwards.dynamic,
            vec![DynamicForwardSpec {
                bind_host: "127.0.0.1".into(),
                bind_port: 1080,
            }]
        );
    }

    #[test]
    fn resolves_jump_hosts_through_profile_resolver() {
        let bastion = ssh_profile(
            "  host: bastion.example.com\n  port: 2200\n  username: jumpuser\n  auth:\n    method: private_key\n    private_key: ~/.ssh/id_bastion\n  known_hosts:\n    policy: strict\n    path: ~/.ssh/known_hosts_bastion\n",
        );
        let target = ssh_profile(
            "  host: target.internal\n  port: 22\n  username: dev\n  auth:\n    method: agent\n  jump_hosts:\n    - id: bastion\n  forwards:\n    local:\n      - bind: 127.0.0.1:8080\n        destination: 127.0.0.1:3000\n",
        );
        let resolver = |id: &str| -> Result<Profile, String> {
            if id == "bastion" {
                Ok(bastion.clone())
            } else {
                Err(format!("profile '{id}' not found"))
            }
        };
        let spec =
            SshSpawnSpec::from_profile_with_resolver(&target, 80, 24, &resolver).unwrap();
        assert_eq!(spec.jump_hosts.len(), 1);
        assert_eq!(spec.jump_hosts[0].id, "bastion");
        assert_eq!(spec.jump_hosts[0].endpoint.host, "bastion.example.com");
        assert_eq!(spec.jump_hosts[0].endpoint.port, 2200);
        assert_eq!(spec.jump_hosts[0].endpoint.username, "jumpuser");
        assert_eq!(spec.jump_hosts[0].endpoint.known_hosts.policy, KnownHostsPolicy::Strict);

        // Without a resolver the same profile fails clearly.
        let err = SshSpawnSpec::from_profile(&target, 80, 24).unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");
        assert!(err.to_string().contains("bastion"));

        // Missing jump host profile.
        let missing = ssh_profile(
            "  host: target.internal\n  username: dev\n  auth:\n    method: agent\n  jump_hosts:\n    - id: nope\n",
        );
        let err =
            SshSpawnSpec::from_profile_with_resolver(&missing, 80, 24, &resolver).unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");
        assert!(err.to_string().contains("nope"));
    }

    #[test]
    fn jump_host_cycle_and_depth_are_rejected() {
        // Self-reference.
        let self_ref = ssh_profile(
            "  host: loop\n  username: dev\n  auth:\n    method: agent\n  jump_hosts:\n    - id: dev-server\n",
        );
        let resolver = |_: &str| Ok(self_ref.clone());
        let err =
            SshSpawnSpec::from_profile_with_resolver(&self_ref, 80, 24, &resolver).unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");
        assert!(err.to_string().contains("cycle"));

        // Chain deeper than MAX_JUMP_DEPTH.
        let mut profiles: Vec<Profile> = Vec::new();
        for i in 0..=(MAX_JUMP_DEPTH + 1) {
            let yaml = format!(
                "schema_version: 1\nid: hop{i}\nkind: terminal\nconnection:\n  type: ssh\n  host: h{i}\n  username: dev\n  auth:\n    method: agent\n  jump_hosts:\n    - id: hop{}\n",
                i + 1
            );
            profiles.push(dotterm_profile::from_value(
                dotterm_profile::parse::parse(&yaml, dotterm_profile::Format::Yaml, "hop.yaml").unwrap().value,
            ).unwrap());
        }
        let resolver_fn = |id: &str| -> Result<Profile, String> {
            let idx: usize = id.strip_prefix("hop").unwrap().parse().unwrap();
            if idx < profiles.len() {
                Ok(profiles[idx].clone())
            } else {
                Err("out of range".into())
            }
        };
        let err = SshSpawnSpec::from_profile_with_resolver(
            &profiles[0],
            80,
            24,
            &resolver_fn,
        );
        assert!(err.is_err());
    }

    #[test]
    fn parses_agent_and_keyboard_interactive() {
        let agent = SshSpawnSpec::from_profile(
            &ssh_profile("  host: example.com\n  username: dev\n  auth:\n    method: agent\n"),
            80,
            24,
        )
        .unwrap();
        assert_eq!(agent.auth, SshAuthSpec::Agent);

        let ki = SshSpawnSpec::from_profile(
            &ssh_profile(
                "  host: example.com\n  username: dev\n  auth:\n    method: keyboardinteractive\n    password_secret: secret://ssh/dev-server/password\n",
            ),
            80,
            24,
        )
        .unwrap();
        assert_eq!(
            ki.auth,
            SshAuthSpec::KeyboardInteractive {
                password_secret: Some("secret://ssh/dev-server/password".into())
            }
        );
    }

    #[test]
    fn config_errors_are_explicit_and_do_not_leak_secrets() {
        // Missing auth section.
        let err = SshSpawnSpec::from_profile(
            &ssh_profile("  host: example.com\n  username: dev\n"),
            80,
            24,
        )
        .unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");

        // Password auth without a secret reference.
        let err = SshSpawnSpec::from_profile(
            &ssh_profile("  host: example.com\n  username: dev\n  auth:\n    method: password\n"),
            80,
            24,
        )
        .unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");

        // Plaintext password is not a valid secret:// reference.
        let err = SshSpawnSpec::from_profile(
            &ssh_profile(
                "  host: example.com\n  username: dev\n  auth:\n    method: password\n    password_secret: hunter2\n",
            ),
            80,
            24,
        )
        .unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");
        assert!(!err.to_string().contains("hunter2"));

        // Empty host, invalid port, zero timeout.
        assert_eq!(
            SshSpawnSpec::from_profile(&ssh_profile("  host: \" \"\n  username: dev\n  auth:\n    method: agent\n"), 80, 24)
                .unwrap_err()
                .code(),
            "ssh_config_error"
        );
        assert_eq!(
            SshSpawnSpec::from_profile(&ssh_profile("  host: example.com\n  port: 0\n  username: dev\n  auth:\n    method: agent\n"), 80, 24)
                .unwrap_err()
                .code(),
            "ssh_config_error"
        );
        assert_eq!(
            SshSpawnSpec::from_profile(
                &ssh_profile("  host: example.com\n  username: dev\n  connect_timeout_seconds: 0\n  auth:\n    method: agent\n"),
                80,
                24
            )
            .unwrap_err()
            .code(),
            "ssh_config_error"
        );

        // private_key without a key path.
        let err = SshSpawnSpec::from_profile(
            &ssh_profile("  host: example.com\n  username: dev\n  auth:\n    method: privatekey\n"),
            80,
            24,
        )
        .unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");

        // Keepalive and forward validation errors.
        for bad in [
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  keepalive:\n    interval_seconds: 0\n    count: 1\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  keepalive:\n    interval_seconds: 10\n    count: 0\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  forwards:\n    local:\n      - bind: 127.0.0.1\n        destination: 127.0.0.1:80\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  forwards:\n    remote:\n      - bind: 127.0.0.1:90\n        destination: 127.0.0.1:70000\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  forwards:\n    dynamic:\n      - bind: \"[::1:1080\"\n",
        ] {
            let err = SshSpawnSpec::from_profile(&ssh_profile(bad), 80, 24).unwrap_err();
            assert_eq!(err.code(), "ssh_config_error", "input: {bad}");
        }

        // Passphrase secret must be secret:// and is never echoed.
        let err = SshSpawnSpec::from_profile(
            &ssh_profile(
                "  host: example.com\n  username: dev\n  auth:\n    method: private_key\n    private_key: ~/.ssh/id_ed25519\n    passphrase_secret: correct-horse\n",
            ),
            80,
            24,
        )
        .unwrap_err();
        assert_eq!(err.code(), "ssh_config_error");
        assert!(!err.to_string().contains("correct-horse"));
    }

    #[test]
    fn non_ssh_profile_is_rejected() {
        let yaml = "schema_version: 1\nid: local\nkind: terminal\nconnection:\n  type: local\n";
        let parsed = dotterm_profile::parse::parse(yaml, dotterm_profile::Format::Yaml, "local.yaml").unwrap();
        let profile = dotterm_profile::from_value(parsed.value).unwrap();
        assert!(matches!(
            SshSpawnSpec::from_profile(&profile, 80, 24),
            Err(AdapterError::NotSsh)
        ));
    }

    #[test]
    fn remote_cd_command_quotes_safely() {
        assert_eq!(remote_cd_command(None), None);
        assert_eq!(remote_cd_command(Some("  ")), None);
        assert_eq!(remote_cd_command(Some("~")).as_deref(), Some("cd -- ~\r"));
        assert_eq!(
            remote_cd_command(Some("~/my dir")).as_deref(),
            Some("cd -- ~/'my dir'\r")
        );
        assert_eq!(
            remote_cd_command(Some("/srv/app")).as_deref(),
            Some("cd -- '/srv/app'\r")
        );
        assert_eq!(
            remote_cd_command(Some("/srv/it's; rm -rf /")).as_deref(),
            Some("cd -- '/srv/it'\\''s; rm -rf /'\r")
        );
    }

    #[test]
    fn path_expansion() {
        let home = home_dir().unwrap();
        assert_eq!(expand_local_path("~").unwrap(), home);
        assert_eq!(expand_local_path("~/x/y").unwrap(), home.join("x/y"));
        assert_eq!(expand_local_path("/etc/ssh/known_hosts").unwrap(), PathBuf::from("/etc/ssh/known_hosts"));
    }

    #[test]
    fn host_port_parsing() {
        assert_eq!(parse_host_port("127.0.0.1:8080").unwrap(), ("127.0.0.1".into(), 8080));
        assert_eq!(parse_host_port("[::1]:1080").unwrap(), ("::1".into(), 1080));
        assert_eq!(parse_host_port("example.com:443").unwrap(), ("example.com".into(), 443));
        assert!(parse_host_port("127.0.0.1").is_err());
        assert!(parse_host_port("::1:1080").is_err());
        assert!(parse_host_port("host:0").is_err());
        assert!(parse_host_port("host:65536").is_err());
        assert!(parse_host_port("[::1]").is_err());
        assert!(parse_host_port("").is_err());
    }

    #[test]
    fn parses_proxy_command_with_empty_host_and_proxy_modes() {
        // proxy_command permits an empty host.
        let profile = ssh_profile(
            "  host: \"\"\n  username: dev\n  auth:\n    method: agent\n  proxy_command: \"ssh -W target:22 bastion\"\n",
        );
        let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        assert_eq!(spec.host, "");
        assert_eq!(
            spec.proxy,
            Some(SshProxySpec::Command {
                command: "ssh -W target:22 bastion".into()
            })
        );

        // proxy_command with a host keeps the host for known_hosts.
        let with_host = ssh_profile(
            "  host: target.internal\n  username: dev\n  auth:\n    method: agent\n  proxy_command: \"nc target.internal 22\"\n",
        );
        let spec = SshSpawnSpec::from_profile(&with_host, 80, 24).unwrap();
        assert_eq!(spec.host, "target.internal");
        assert!(matches!(spec.proxy, Some(SshProxySpec::Command { .. })));

        // SOCKS5 proxy mode.
        let socks = ssh_profile(
            "  host: target.internal\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_host: 127.0.0.1\n  socks_proxy_port: 1080\n",
        );
        let spec = SshSpawnSpec::from_profile(&socks, 80, 24).unwrap();
        assert_eq!(
            spec.proxy,
            Some(SshProxySpec::Socks5 {
                host: "127.0.0.1".into(),
                port: 1080,
            })
        );

        // HTTP proxy mode.
        let http = ssh_profile(
            "  host: target.internal\n  username: dev\n  auth:\n    method: agent\n  http_proxy_host: proxy.local\n  http_proxy_port: 3128\n",
        );
        let spec = SshSpawnSpec::from_profile(&http, 80, 24).unwrap();
        assert_eq!(
            spec.proxy,
            Some(SshProxySpec::Http {
                host: "proxy.local".into(),
                port: 3128,
            })
        );

        // Blank proxy_command is treated as unset.
        let blank = ssh_profile(
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  proxy_command: \"   \"\n",
        );
        let spec = SshSpawnSpec::from_profile(&blank, 80, 24).unwrap();
        assert_eq!(spec.proxy, None);
    }

    #[test]
    fn proxy_validation_rejects_invalid_combinations() {
        let cases = [
            // empty host without proxy_command
            "  host: \"\"\n  username: dev\n  auth:\n    method: agent\n",
            // proxy host/port must be paired
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_host: 127.0.0.1\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_port: 1080\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  http_proxy_host: proxy.local\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  http_proxy_port: 8080\n",
            // port 0
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_host: 127.0.0.1\n  socks_proxy_port: 0\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  http_proxy_host: 127.0.0.1\n  http_proxy_port: 0\n",
            // blank/invalid proxy host
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_host: \"  \"\n  socks_proxy_port: 1080\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  http_proxy_host: \"bad host\"\n  http_proxy_port: 8080\n",
            // empty host with socks/http is still rejected
            "  host: \"\"\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_host: 127.0.0.1\n  socks_proxy_port: 1080\n",
            // mutually exclusive proxies
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  proxy_command: \"cat\"\n  socks_proxy_host: 127.0.0.1\n  socks_proxy_port: 1080\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_host: 127.0.0.1\n  socks_proxy_port: 1080\n  http_proxy_host: 127.0.0.1\n  http_proxy_port: 8080\n",
            // proxy cannot be combined with ProxyJump
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  proxy_command: \"cat\"\n  jump_hosts:\n    - id: bastion\n",
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  socks_proxy_host: 127.0.0.1\n  socks_proxy_port: 1080\n  jump_hosts:\n    - id: bastion\n",
            // NUL in proxy command
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  proxy_command: \"cat\\u0000x\"\n",
        ];
        for bad in cases {
            let err = SshSpawnSpec::from_profile(&ssh_profile(bad), 80, 24).unwrap_err();
            assert_eq!(err.code(), "ssh_config_error", "input: {bad}");
        }
    }

    #[test]
    fn parses_algorithms_in_order_and_rejects_unknown_names() {
        let profile = ssh_profile(
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  algorithms:\n    ciphers: [aes256-gcm@openssh.com, aes128-ctr]\n    kex: [curve25519-sha256, ecdh-sha2-nistp256]\n    hmac: [hmac-sha2-512, hmac-sha2-256]\n    host_keys: [ssh-ed25519, rsa-sha2-512]\n    compression: [zlib, none]\n",
        );
        let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        assert_eq!(
            spec.algorithms,
            Some(SshAlgorithmsSpec {
                ciphers: vec!["aes256-gcm@openssh.com".into(), "aes128-ctr".into()],
                kex: vec!["curve25519-sha256".into(), "ecdh-sha2-nistp256".into()],
                hmac: vec!["hmac-sha2-512".into(), "hmac-sha2-256".into()],
                host_keys: vec!["ssh-ed25519".into(), "rsa-sha2-512".into()],
                compression: vec!["zlib".into(), "none".into()],
            })
        );

        // Empty lists keep defaults (normalized to None).
        let empty = ssh_profile(
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  algorithms:\n    ciphers: []\n    kex: []\n    hmac: []\n    host_keys: []\n    compression: []\n",
        );
        let spec = SshSpawnSpec::from_profile(&empty, 80, 24).unwrap();
        assert_eq!(spec.algorithms, None);

        // Unknown algorithm names are configuration errors, never silently ignored.
        for (field, value) in [
            ("ciphers", "bogus-cipher"),
            ("kex", "bogus-kex"),
            ("hmac", "bogus-hmac"),
            ("host_keys", "ssh-dss"),
            ("compression", "bogus-compression"),
        ] {
            let bad = format!(
                "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  algorithms:\n    {field}: [{value}]\n"
            );
            let err = SshSpawnSpec::from_profile(&ssh_profile(&bad), 80, 24).unwrap_err();
            assert_eq!(err.code(), "ssh_config_error", "field: {field}");
            assert!(
                err.to_string().contains(value),
                "error should name the unsupported algorithm: {err}"
            );
        }

        // Unknown name alongside known names also fails.
        let mixed = ssh_profile(
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  algorithms:\n    ciphers: [aes128-ctr, nope]\n",
        );
        assert_eq!(
            SshSpawnSpec::from_profile(&mixed, 80, 24).unwrap_err().code(),
            "ssh_config_error"
        );
    }

    #[test]
    fn parses_advanced_ssh_fields_and_defaults() {
        let defaults = SshSpawnSpec::from_profile(
            &ssh_profile("  host: example.com\n  username: dev\n  auth:\n    method: agent\n"),
            80,
            24,
        )
        .unwrap();
        assert!(!defaults.x11);
        assert!(!defaults.agent_forward);
        assert!(!defaults.skip_banner);
        assert!(defaults.reuse_session);
        assert!(!defaults.remember_cwd);
        assert!(defaults.scripts.is_empty());
        assert!(defaults.input.is_none());

        let profile = ssh_profile(
            "  host: example.com\n  username: dev\n  auth:\n    method: agent\n  x11: true\n  agent_forward: true\n  skip_banner: true\n  reuse_session: false\n  remember_cwd: true\n  scripts:\n    - expect: \"$ \"\n      send: \"cd /srv\\n\"\n      is_regex: false\n      optional: true\n  input:\n    backspace: ctrl-h\n",
        );
        let spec = SshSpawnSpec::from_profile(&profile, 80, 24).unwrap();
        assert!(spec.x11);
        assert!(spec.agent_forward);
        assert!(spec.skip_banner);
        assert!(!spec.reuse_session);
        assert!(spec.remember_cwd);
        assert_eq!(spec.scripts.len(), 1);
        assert_eq!(spec.scripts[0].expect, "$ ");
        assert_eq!(spec.scripts[0].send, "cd /srv\n");
        assert!(spec.scripts[0].optional);
        assert_eq!(
            spec.input,
            Some(dotterm_profile::model::InputProcessingConfig {
                backspace: dotterm_profile::model::BackspaceMode::CtrlH,
            })
        );
    }
}
