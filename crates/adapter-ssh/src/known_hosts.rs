//! Pure `known_hosts` parsing, host matching and host key policy evaluation.
//!
//! Implements the OpenSSH `known_hosts` format subset required by docs/06 §6.4:
//! plain entries, `[host]:port` entries, comma-separated patterns with `*` / `?`
//! wildcards and `!` negation, hashed entries (`|1|salt|hash`, HMAC-SHA1),
//! `@revoked` and `@cert-authority` markers, comments and blank lines.
//!
//! Verification is a separate layer from russh's client handler: the handler
//! only forwards the presented host key and applies the decision returned here,
//! so the policy can be unit-tested without a network connection.

use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::Path,
};

use data_encoding::BASE64;
use hmac::{Hmac, KeyInit, Mac};
use dotterm_profile::KnownHostsPolicy;
use russh::keys::{
    ssh_key::certificate::CertType,
    ssh_key::{Fingerprint, HashAlg},
    Certificate, PublicKey,
};
use sha1::Sha1;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KnownHostsError {
    #[error("known_hosts line {line}: malformed entry")]
    MalformedLine { line: usize },
    #[error("known_hosts line {line}: unknown marker '@{marker}'")]
    UnknownMarker { line: usize, marker: String },
    #[error("known_hosts line {line}: invalid host pattern '{pattern}'")]
    InvalidPattern { line: usize, pattern: String },
    #[error("known_hosts line {line}: invalid hashed host entry")]
    InvalidHashedHost { line: usize },
    #[error("known_hosts line {line}: invalid public key: {detail}")]
    InvalidKey { line: usize, detail: String },
    #[error("cannot read known_hosts '{path}': {detail}")]
    Read { path: String, detail: String },
    #[error("cannot update known_hosts '{path}': {detail}")]
    Write { path: String, detail: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Revoked,
    CertAuthority,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HostPattern {
    /// Glob pattern (`*` / `?`) over the lookup string, optionally negated.
    Glob { negated: bool, glob: String },
    /// Hashed host name: `|1|<base64 salt>|<base64 HMAC-SHA1>`.
    Hashed { salt: Vec<u8>, hash: [u8; 20] },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEntry {
    pub line: usize,
    pub marker: Option<Marker>,
    patterns: Vec<HostPattern>,
    pub key_type: String,
    pub key_base64: String,
}

/// Result of looking up the presented key for a host in a parsed known_hosts set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyStatus {
    /// A non-revoked entry for this host records the same key.
    Match,
    /// No usable entry for this host / key algorithm.
    NotFound,
    /// The host is known with a different key of the same algorithm.
    Changed,
    /// The presented key is explicitly listed as `@revoked`.
    Revoked,
}

/// Policy decision for a host key lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyDecision {
    Accept,
    AcceptAndLearn,
    Reject(HostKeyRejection),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyRejection {
    Mismatch,
    Revoked,
    UnknownStrict,
    ConfirmationRequired,
}

/// The string OpenSSH looks up in known_hosts: bare host on the default port,
/// `[host]:port` on any other port. Patterns are glob-matched against this
/// string, which makes `[*.example.com]:2222` and negation behave like OpenSSH.
pub fn lookup_host(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

/// Decode all entries of a known_hosts document. Readable errors are returned
/// for structurally invalid lines instead of silently skipping them, so a
/// corrupted file cannot hide a host key mismatch.
pub fn parse(text: &str) -> Result<Vec<HostEntry>, KnownHostsError> {
    let mut entries = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut tokens = trimmed.split_whitespace();
        let first = tokens.next().ok_or(KnownHostsError::MalformedLine { line })?;
        let (marker, host_field) = if let Some(marker) = first.strip_prefix('@') {
            let marker = match marker {
                "revoked" => Marker::Revoked,
                "cert-authority" => Marker::CertAuthority,
                other => {
                    return Err(KnownHostsError::UnknownMarker {
                        line,
                        marker: other.to_string(),
                    })
                }
            };
            let host_field = tokens.next().ok_or(KnownHostsError::MalformedLine { line })?;
            (Some(marker), host_field)
        } else {
            (None, first)
        };
        let key_type = tokens.next().ok_or(KnownHostsError::MalformedLine { line })?;
        let key_base64 = tokens.next().ok_or(KnownHostsError::MalformedLine { line })?;
        let patterns = parse_host_patterns(host_field, line)?;
        entries.push(HostEntry {
            line,
            marker,
            patterns,
            key_type: key_type.to_string(),
            key_base64: key_base64.to_string(),
        });
    }
    Ok(entries)
}

/// Load and parse a known_hosts file. A missing file is treated as empty so
/// that policies (`strict` → unknown, `accept-new` → learn) decide the outcome.
pub fn load(path: &Path) -> Result<Vec<HostEntry>, KnownHostsError> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(KnownHostsError::Read {
            path: path.display().to_string(),
            detail: e.to_string(),
        }),
    }
}

fn parse_host_patterns(field: &str, line: usize) -> Result<Vec<HostPattern>, KnownHostsError> {
    let mut patterns = Vec::new();
    for part in field.split(',') {
        if part.is_empty() {
            return Err(KnownHostsError::InvalidPattern {
                line,
                pattern: field.to_string(),
            });
        }
        if let Some(rest) = part.strip_prefix("|1|") {
            let mut halves = rest.split('|');
            let salt_b64 = halves.next().unwrap_or_default();
            let hash_b64 = halves.next().unwrap_or_default();
            if halves.next().is_some() {
                return Err(KnownHostsError::InvalidHashedHost { line });
            }
            let salt = BASE64
                .decode(salt_b64.as_bytes())
                .map_err(|_| KnownHostsError::InvalidHashedHost { line })?;
            let hash = BASE64
                .decode(hash_b64.as_bytes())
                .map_err(|_| KnownHostsError::InvalidHashedHost { line })?;
            let hash: [u8; 20] = hash
                .try_into()
                .map_err(|_| KnownHostsError::InvalidHashedHost { line })?;
            patterns.push(HostPattern::Hashed { salt, hash });
        } else {
            let (negated, glob) = match part.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, part),
            };
            if glob.is_empty() {
                return Err(KnownHostsError::InvalidPattern {
                    line,
                    pattern: part.to_string(),
                });
            }
            patterns.push(HostPattern::Glob {
                negated,
                glob: glob.to_string(),
            });
        }
    }
    if patterns.is_empty() {
        return Err(KnownHostsError::InvalidPattern {
            line,
            pattern: field.to_string(),
        });
    }
    Ok(patterns)
}

/// Case-insensitive glob match with `*` (any sequence) and `?` (one character).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().map(|c| c.to_ascii_lowercase()).collect();
    let t: Vec<char> = text.chars().map(|c| c.to_ascii_lowercase()).collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn hmac_sha1(salt: &[u8], data: &[u8]) -> [u8; 20] {
    // HMAC-SHA1(salt, lookup): the salt is the HMAC key.
    let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(salt).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

impl HostEntry {
    fn matches_host(&self, lookup: &str) -> bool {
        let mut positive = false;
        for pattern in &self.patterns {
            match pattern {
                HostPattern::Glob { negated, glob } => {
                    if glob_match(glob, lookup) {
                        if *negated {
                            return false;
                        }
                        positive = true;
                    }
                }
                HostPattern::Hashed { salt, hash } => {
                    if &hmac_sha1(salt, lookup.as_bytes()) == hash {
                        positive = true;
                    }
                }
            }
        }
        positive
    }

    fn public_key(&self) -> Result<PublicKey, KnownHostsError> {
        let text = format!("{} {}", self.key_type, self.key_base64);
        PublicKey::from_openssh(&text).map_err(|e| KnownHostsError::InvalidKey {
            line: self.line,
            detail: e.to_string(),
        })
    }
}

/// Evaluate a presented host key against parsed known_hosts entries.
///
/// Keys of a different algorithm stored for the same host are ignored (a server
/// commonly publishes several host key types); only a same-algorithm key that
/// differs counts as [`HostKeyStatus::Changed`]. `@cert-authority` entries are
/// skipped because host certificates are not verified in this MVP.
pub fn evaluate(
    entries: &[HostEntry],
    host: &str,
    port: u16,
    presented: &PublicKey,
) -> Result<HostKeyStatus, KnownHostsError> {
    let lookup = lookup_host(host, port);
    let mut status = HostKeyStatus::NotFound;
    for entry in entries {
        if entry.marker == Some(Marker::CertAuthority) {
            continue;
        }
        if !entry.matches_host(&lookup) {
            continue;
        }
        let recorded = entry.public_key()?;
        if entry.marker == Some(Marker::Revoked) {
            if recorded.key_data() == presented.key_data() {
                return Ok(HostKeyStatus::Revoked);
            }
            continue;
        }
        if recorded.key_data() == presented.key_data() {
            status = HostKeyStatus::Match;
        } else if recorded.algorithm() == presented.algorithm() && status != HostKeyStatus::Match {
            status = HostKeyStatus::Changed;
        }
    }
    Ok(status)
}

/// Result of validating a presented OpenSSH host certificate against
/// `@cert-authority` / `@revoked` entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCertificateStatus {
    /// Signed by a trusted `@cert-authority` entry matching the host, valid
    /// now, host-type, and its principals include the requested host.
    Trusted,
    /// The certificate's public key is listed as `@revoked`.
    Revoked,
    /// No `@cert-authority` entry matches the host.
    NoCertAuthority,
    /// A CA entry matched but validation failed (reason is safe to display).
    Invalid(String),
}

/// Whether known_hosts contains a `@cert-authority` entry matching the host,
/// which tells the client to advertise host certificate algorithms to the
/// server (russh only presents a certificate if the client advertises it).
pub fn has_cert_authority_for(entries: &[HostEntry], host: &str, port: u16) -> bool {
    let lookup = lookup_host(host, port);
    entries
        .iter()
        .any(|e| e.marker == Some(Marker::CertAuthority) && e.matches_host(&lookup))
}

/// Evaluate a presented host certificate against parsed known_hosts entries.
///
/// Validation covers the checks required by PROTOCOL.certkeys (and russh's
/// `Certificate::validate` security notes):
/// - the certified key is not `@revoked`;
/// - at least one `@cert-authority` entry matches the host;
/// - the certificate signature verifies against one of those CA keys;
/// - the current time is within `valid_after..valid_before`;
/// - the certificate is a host certificate with no critical options;
/// - `valid_principals` matches the host (case-insensitive, `*`/`?` globs).
pub fn evaluate_certificate(
    entries: &[HostEntry],
    host: &str,
    port: u16,
    cert: &Certificate,
) -> Result<HostCertificateStatus, KnownHostsError> {
    let lookup = lookup_host(host, port);
    let certified_key = PublicKey::new(cert.public_key().clone(), "");

    for entry in entries {
        if entry.marker == Some(Marker::Revoked)
            && entry.matches_host(&lookup)
            && entry.public_key()?.key_data() == certified_key.key_data()
        {
            return Ok(HostCertificateStatus::Revoked);
        }
    }

    let mut ca_fingerprints: Vec<Fingerprint> = Vec::new();
    for entry in entries {
        if entry.marker != Some(Marker::CertAuthority) || !entry.matches_host(&lookup) {
            continue;
        }
        let ca = entry.public_key()?;
        ca_fingerprints.push(ca.fingerprint(HashAlg::Sha256));
    }
    if ca_fingerprints.is_empty() {
        return Ok(HostCertificateStatus::NoCertAuthority);
    }

    if cert.cert_type() != CertType::Host {
        return Ok(HostCertificateStatus::Invalid(
            "certificate is not a host certificate".into(),
        ));
    }
    if !cert.critical_options().is_empty() {
        return Ok(HostCertificateStatus::Invalid(
            "certificate has unsupported critical options".into(),
        ));
    }
    let principals = cert.valid_principals();
    if principals.is_empty()
        || !principals.iter().any(|p| {
            p.eq_ignore_ascii_case(host)
                || ((p.contains('*') || p.contains('?')) && glob_match(p, host))
        })
    {
        return Ok(HostCertificateStatus::Invalid(format!(
            "certificate principals do not include host '{host}'"
        )));
    }
    if let Err(e) = cert.validate(ca_fingerprints.iter()) {
        return Ok(HostCertificateStatus::Invalid(format!(
            "certificate signature, validity window or CA mismatch ({e})"
        )));
    }
    Ok(HostCertificateStatus::Trusted)
}

/// Apply the profile's known_hosts policy to a lookup result.
///
/// `ask` has no interactive confirmation channel in Core: an unknown host is
/// rejected explicitly instead of being trusted automatically.
pub fn decide(policy: KnownHostsPolicy, status: HostKeyStatus) -> HostKeyDecision {
    match status {
        HostKeyStatus::Match => HostKeyDecision::Accept,
        HostKeyStatus::Revoked => HostKeyDecision::Reject(HostKeyRejection::Revoked),
        HostKeyStatus::Changed => HostKeyDecision::Reject(HostKeyRejection::Mismatch),
        HostKeyStatus::NotFound => match policy {
            KnownHostsPolicy::Strict => HostKeyDecision::Reject(HostKeyRejection::UnknownStrict),
            KnownHostsPolicy::AcceptNew => HostKeyDecision::AcceptAndLearn,
            KnownHostsPolicy::Ask => HostKeyDecision::Reject(HostKeyRejection::ConfirmationRequired),
        },
    }
}

/// Append a newly confirmed host key to `known_hosts`.
///
/// Only called after the policy accepted an unknown key (or after the user
/// explicitly confirmed an `ask` prompt), so existing entries are never
/// overwritten; changes remain rejected by [`evaluate`].
pub fn learn_host_key(
    path: &Path,
    host: &str,
    port: u16,
    key_type: &str,
    key_base64: &str,
) -> Result<(), KnownHostsError> {
    // Re-encode through PublicKey so malformed fields can never be written.
    let text = format!("{key_type} {key_base64}");
    let key = PublicKey::from_openssh(&text).map_err(|e| KnownHostsError::InvalidKey {
        line: 0,
        detail: e.to_string(),
    })?;
    learn(path, host, port, &key)
}

/// Append a newly accepted host key (`accept-new` policy) to `known_hosts`.
pub fn learn(path: &Path, host: &str, port: u16, key: &PublicKey) -> Result<(), KnownHostsError> {
    let openssh = key.to_openssh().map_err(|e| KnownHostsError::InvalidKey {
        line: 0,
        detail: e.to_string(),
    })?;
    let mut fields = openssh.split_whitespace();
    let key_type = fields.next().unwrap_or_default();
    let key_b64 = fields.next().unwrap_or_default();
    let host_field = lookup_host(host, port);
    let line = format!("{host_field} {key_type} {key_b64}\n");

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| KnownHostsError::Write {
                path: path.display().to_string(),
                detail: e.to_string(),
            })?;
        }
    }
    let needs_newline = match fs::read(path) {
        Ok(bytes) => !bytes.is_empty() && bytes.last() != Some(&b'\n'),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => {
            return Err(KnownHostsError::Write {
                path: path.display().to_string(),
                detail: e.to_string(),
            })
        }
    };
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| KnownHostsError::Write {
        path: path.display().to_string(),
        detail: e.to_string(),
    })?;
    let write_result = (|| -> io::Result<()> {
        if needs_newline {
            file.write_all(b"\n")?;
        }
        file.write_all(line.as_bytes())?;
        file.flush()
    })();
    write_result.map_err(|e| KnownHostsError::Write {
        path: path.display().to_string(),
        detail: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two valid ed25519 host keys (the first is the OpenSSH test vector used by
    // russh's own hashed known_hosts test: host example.com, port 22).
    const KEY_A_LINE: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";
    const KEY_B_LINE: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const KEY_A_B64: &str = "AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";
    const SHA256_KEY_A: &str = "SHA256:ogco5uzOZUBEcxTLMd4p6GnpvFvExJOxW6ui4kpIK0Q";

    fn key_a() -> PublicKey {
        PublicKey::from_openssh(KEY_A_LINE).unwrap()
    }
    fn key_b() -> PublicKey {
        PublicKey::from_openssh(KEY_B_LINE).unwrap()
    }

    #[test]
    fn parses_comments_blank_lines_markers_and_ports() {
        let text = format!(
            "# a comment\n\n   \n{host} {key}\nexample.com,other {key}\n[example.com]:2222 {key}\n@revoked * {key}\n@cert-authority *.example.com {key}\n"
            , host = "example.com", key = KEY_A_LINE
        );
        let entries = parse(&text).unwrap();
        assert_eq!(entries.len(), 5);
        assert_eq!(entries[0].line, 4);
        assert_eq!(entries[0].marker, None);
        assert_eq!(entries[3].marker, Some(Marker::Revoked));
        assert_eq!(entries[4].marker, Some(Marker::CertAuthority));
    }

    #[test]
    fn rejects_malformed_entries() {
        assert_eq!(
            parse("only-two-fields example.com\n").unwrap_err(),
            KnownHostsError::MalformedLine { line: 1 }
        );
        assert!(matches!(
            parse("@unknown example.com ssh-ed25519 AAAA\n").unwrap_err(),
            KnownHostsError::UnknownMarker { line: 1, .. }
        ));
        assert!(matches!(
            parse("|1|notbase64|notbase64 ssh-ed25519 AAAA\n").unwrap_err(),
            KnownHostsError::InvalidHashedHost { line: 1 }
        ));
        assert!(matches!(
            parse("a,,b ssh-ed25519 AAAA\n").unwrap_err(),
            KnownHostsError::InvalidPattern { line: 1, .. }
        ));
        // Invalid key data only fails when the entry matches the queried host.
        let entries = parse("other.example ssh-ed25519 !!!notbase64\n").unwrap();
        assert_eq!(evaluate(&entries, "example.com", 22, &key_a()).unwrap(), HostKeyStatus::NotFound);
        assert!(matches!(
            evaluate(&entries, "other.example", 22, &key_a()).unwrap_err(),
            KnownHostsError::InvalidKey { line: 1, .. }
        ));
    }

    #[test]
    fn plain_and_port_specific_entries() {
        let text = format!("example.com {}\n[example.com]:2222 {}\n", KEY_A_LINE, KEY_B_LINE);
        let entries = parse(&text).unwrap();
        assert_eq!(
            evaluate(&entries, "example.com", 22, &key_a()).unwrap(),
            HostKeyStatus::Match
        );
        assert_eq!(
            evaluate(&entries, "example.com", 22, &key_b()).unwrap(),
            HostKeyStatus::Changed
        );
        // Port 2222 has its own entry.
        assert_eq!(
            evaluate(&entries, "example.com", 2222, &key_b()).unwrap(),
            HostKeyStatus::Match
        );
        // A plain entry does not match a non-default port, and vice versa.
        assert_eq!(
            evaluate(&entries, "example.com", 2200, &key_a()).unwrap(),
            HostKeyStatus::NotFound
        );
        let only_port = parse(&format!("[example.com]:2222 {}\n", KEY_A_LINE)).unwrap();
        assert_eq!(
            evaluate(&only_port, "example.com", 22, &key_a()).unwrap(),
            HostKeyStatus::NotFound
        );
    }

    #[test]
    fn wildcards_and_negation() {
        let text = format!(
            "*.example.com,!bad.example.com {}\nweb? {}\n[*.internal]:2200 {}\n",
            KEY_A_LINE, KEY_A_LINE, KEY_A_LINE
        );
        let entries = parse(&text).unwrap();
        assert_eq!(evaluate(&entries, "a.example.com", 22, &key_a()).unwrap(), HostKeyStatus::Match);
        assert_eq!(evaluate(&entries, "A.EXAMPLE.COM", 22, &key_a()).unwrap(), HostKeyStatus::Match);
        assert_eq!(evaluate(&entries, "bad.example.com", 22, &key_a()).unwrap(), HostKeyStatus::NotFound);
        assert_eq!(evaluate(&entries, "example.com", 22, &key_a()).unwrap(), HostKeyStatus::NotFound);
        assert_eq!(evaluate(&entries, "web1", 22, &key_a()).unwrap(), HostKeyStatus::Match);
        assert_eq!(evaluate(&entries, "web10", 22, &key_a()).unwrap(), HostKeyStatus::NotFound);
        assert_eq!(evaluate(&entries, "db.internal", 2200, &key_a()).unwrap(), HostKeyStatus::Match);
        assert_eq!(evaluate(&entries, "db.internal", 22, &key_a()).unwrap(), HostKeyStatus::NotFound);
    }

    #[test]
    fn hashed_entries_match_openssh_vectors() {
        let text = format!(
            "|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= ssh-ed25519 {}\n",
            KEY_A_B64
        );
        let entries = parse(&text).unwrap();
        assert_eq!(evaluate(&entries, "example.com", 22, &key_a()).unwrap(), HostKeyStatus::Match);
        assert_eq!(evaluate(&entries, "example.org", 22, &key_a()).unwrap(), HostKeyStatus::NotFound);
        assert_eq!(evaluate(&entries, "example.com", 2222, &key_a()).unwrap(), HostKeyStatus::NotFound);
        assert_eq!(evaluate(&entries, "example.com", 22, &key_b()).unwrap(), HostKeyStatus::Changed);
    }

    #[test]
    fn revoked_and_cert_authority_markers() {
        let revoke_all = parse(&format!("@revoked * {}\n", KEY_A_LINE)).unwrap();
        assert_eq!(
            evaluate(&revoke_all, "any.host", 22, &key_a()).unwrap(),
            HostKeyStatus::Revoked
        );
        // A revoked entry for another key does not revoke this key.
        assert_eq!(
            evaluate(&revoke_all, "any.host", 22, &key_b()).unwrap(),
            HostKeyStatus::NotFound
        );
        let mixed = parse(&format!(
            "example.com {}\n@revoked example.com {}\n",
            KEY_A_LINE, KEY_B_LINE
        ))
        .unwrap();
        assert_eq!(evaluate(&mixed, "example.com", 22, &key_a()).unwrap(), HostKeyStatus::Match);
        assert_eq!(evaluate(&mixed, "example.com", 22, &key_b()).unwrap(), HostKeyStatus::Revoked);
        // @cert-authority lines are not treated as plain host keys.
        let ca = parse(&format!("@cert-authority *.example.com {}\n", KEY_A_LINE)).unwrap();
        assert_eq!(evaluate(&ca, "a.example.com", 22, &key_a()).unwrap(), HostKeyStatus::NotFound);
    }

    #[test]
    fn policy_decisions() {
        use HostKeyDecision::*;
        use HostKeyRejection::*;
        for policy in [KnownHostsPolicy::Strict, KnownHostsPolicy::AcceptNew, KnownHostsPolicy::Ask] {
            assert_eq!(decide(policy, HostKeyStatus::Match), Accept);
            assert_eq!(decide(policy, HostKeyStatus::Changed), Reject(Mismatch));
            assert_eq!(decide(policy, HostKeyStatus::Revoked), Reject(Revoked));
        }
        assert_eq!(decide(KnownHostsPolicy::Strict, HostKeyStatus::NotFound), Reject(UnknownStrict));
        assert_eq!(decide(KnownHostsPolicy::AcceptNew, HostKeyStatus::NotFound), AcceptAndLearn);
        assert_eq!(decide(KnownHostsPolicy::Ask, HostKeyStatus::NotFound), Reject(ConfirmationRequired));
    }

    #[test]
    fn learn_appends_without_overwriting_existing_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ssh").join("known_hosts");
        learn(&path, "example.com", 22, &key_a()).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("example.com {KEY_A_LINE}\n")
        );
        learn(&path, "example.com", 2222, &key_b()).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            format!("example.com {KEY_A_LINE}\n[example.com]:2222 {KEY_B_LINE}\n")
        );
        // A file without a trailing newline still gets a fresh line.
        let no_newline = dir.path().join("no_newline");
        fs::write(&no_newline, "existing entry").unwrap();
        learn(&no_newline, "example.com", 22, &key_a()).unwrap();
        assert_eq!(
            fs::read_to_string(&no_newline).unwrap(),
            format!("existing entry\nexample.com {KEY_A_LINE}\n")
        );
        let entries = parse(&text).unwrap();
        assert_eq!(evaluate(&entries, "example.com", 22, &key_a()).unwrap(), HostKeyStatus::Match);
        assert_eq!(evaluate(&entries, "example.com", 2222, &key_b()).unwrap(), HostKeyStatus::Match);
    }

    #[test]
    fn load_missing_file_is_empty_and_invalid_file_errors() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(&dir.path().join("missing")).unwrap().is_empty());
        let bad = dir.path().join("bad_known_hosts");
        fs::write(&bad, "garbage\n").unwrap();
        assert!(matches!(load(&bad).unwrap_err(), KnownHostsError::MalformedLine { line: 1 }));
    }

    #[test]
    fn fingerprint_sha256_matches_openssh_format() {
        // Guards the fingerprint strings used in error messages.
        let fp = key_a().fingerprint(russh::keys::HashAlg::Sha256).to_string();
        assert!(fp.starts_with("SHA256:"));
        assert_eq!(fp, SHA256_KEY_A);
    }
}
