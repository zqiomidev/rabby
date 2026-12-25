//! `~/.ssh/config` parser and auto Profile generator.
//!
//! Only connectable `Host` aliases are turned into Profiles: patterns
//! containing `*`, `?`, `!` (or `[`/`]`) are never listed as Profiles, though
//! matching wildcard blocks (for example `Host *`) still contribute fallback
//! options. `HostName`, `User`, `Port`, `IdentityFile` and `ProxyJump` are
//! supported; unknown directives and malformed lines are ignored.
//!
//! Security: the ssh config never contains passwords, but `IdentityFile` points
//! at private keys. This module only calls `metadata()` on the path to check
//! whether the key file exists; it never opens, reads or logs key contents or
//! passphrases. Config file contents are never logged (only profile counts).
//!
//! `Include` is supported recursively (simple `*`/`?` filename globs in the
//! pattern's final component, relative paths resolved against `~/.ssh`) with a
//! depth limit of 8, at most 64 files and cyclic includes ignored. `Match`
//! blocks are ignored until the next `Host` (conditional directives are not
//! evaluated).

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use crate::{clean_name, slug, unique_id, yaml_str, AutoOrigin, AutoProfile};

const MAX_INCLUDE_DEPTH: usize = 8;
const MAX_INCLUDE_FILES: usize = 64;
const MAX_SSH_FILE_BYTES: u64 = 512 * 1024;

/// Resolved SSH host from `~/.ssh/config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshHost {
    /// The connectable alias from the `Host` directive.
    pub alias: String,
    /// `HostName` if given, otherwise the alias (`%h` expanded to the alias).
    pub hostname: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// First `IdentityFile` path that exists on disk (path only, never read).
    pub identity_file: Option<String>,
    /// Raw `ProxyJump` value (mapped to Profile ids during rendering).
    pub proxy_jump: Option<String>,
}

/// Backwards-friendly alias for the parsed host type.
pub type SshConfigHost = SshHost;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SshHostOptions {
    hostname: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    identity_files: Vec<String>,
    proxy_jump: Option<String>,
}

impl SshHostOptions {
    fn is_empty(&self) -> bool {
        self.hostname.is_none()
            && self.user.is_none()
            && self.port.is_none()
            && self.identity_files.is_empty()
            && self.proxy_jump.is_none()
    }
}

struct HostBlock {
    /// Concrete aliases (no wildcard / negation characters).
    aliases: Vec<String>,
    /// All tokens from the `Host` directive, used for wildcard matching.
    patterns: Vec<String>,
    opts: SshHostOptions,
}

struct SshParser {
    blocks: Vec<HostBlock>,
    global: SshHostOptions,
    current: Option<usize>,
    in_match: bool,
    total_files: usize,
    active: Vec<PathBuf>,
}

impl SshParser {
    fn new() -> Self {
        Self {
            blocks: Vec::new(),
            global: SshHostOptions::default(),
            current: None,
            in_match: false,
            total_files: 0,
            active: Vec::new(),
        }
    }

    fn parse_file(&mut self, path: &Path, home: Option<&Path>, depth: usize) {
        if depth > MAX_INCLUDE_DEPTH || self.total_files >= MAX_INCLUDE_FILES {
            return;
        }
        let Ok(meta) = fs::metadata(path) else {
            return;
        };
        if !meta.is_file() || meta.len() > MAX_SSH_FILE_BYTES {
            return;
        }
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if self.active.iter().any(|p| p == &canonical) {
            return; // cyclic Include
        }
        let Ok(bytes) = fs::read(path) else {
            return;
        };
        self.total_files += 1;
        self.active.push(canonical);
        let text = String::from_utf8_lossy(&bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        for raw_line in text.lines() {
            let tokens = tokenize_line(raw_line);
            if tokens.is_empty() {
                continue;
            }
            let keyword = tokens[0].trim().to_ascii_lowercase();
            let args: Vec<String> = if tokens.len() >= 2 && tokens[1] == "=" {
                tokens[2..].to_vec()
            } else {
                tokens[1..].to_vec()
            };
            match keyword.as_str() {
                "include" => {
                    if !self.in_match {
                        self.process_include(&args, home, depth + 1, path);
                    }
                }
                "match" => {
                    // Conditional blocks are out of scope: ignore directives
                    // until the next Host/Include boundary.
                    self.in_match = true;
                    self.current = None;
                }
                "host" => {
                    self.in_match = false;
                    let patterns: Vec<String> = args.into_iter().filter(|a| !a.trim().is_empty()).collect();
                    let aliases: Vec<String> =
                        patterns.iter().filter(|a| is_concrete_alias(a)).cloned().collect();
                    if patterns.is_empty() {
                        self.current = None;
                    } else {
                        self.blocks.push(HostBlock {
                            aliases,
                            patterns,
                            opts: SshHostOptions::default(),
                        });
                        self.current = Some(self.blocks.len() - 1);
                    }
                }
                _ => {
                    if self.in_match {
                        continue;
                    }
                    self.apply_option(&keyword, &args);
                }
            }
        }
        self.active.pop();
    }

    fn apply_option(&mut self, keyword: &str, args: &[String]) {
        let opts = match self.current {
            Some(idx) => &mut self.blocks[idx].opts,
            None => &mut self.global,
        };
        let first = args.iter().find(|a| !a.trim().is_empty()).map(|s| s.trim().to_string());
        match keyword {
            "hostname" => {
                if let Some(value) = first {
                    if opts.hostname.is_none() {
                        opts.hostname = Some(value);
                    }
                }
            }
            "user" => {
                if let Some(value) = first {
                    if opts.user.is_none() {
                        opts.user = Some(value);
                    }
                }
            }
            "port" => {
                if let Some(value) = first {
                    if opts.port.is_none() {
                        if let Ok(port) = value.parse::<u16>() {
                            if port > 0 {
                                opts.port = Some(port);
                            }
                        }
                    }
                }
            }
            "identityfile" => {
                for value in args {
                    let value = value.trim();
                    if !value.is_empty() {
                        opts.identity_files.push(value.to_string());
                    }
                }
            }
            "proxyjump" => {
                if let Some(value) = first {
                    if opts.proxy_jump.is_none() {
                        opts.proxy_jump = Some(value);
                    }
                }
            }
            _ => {}
        }
    }

    fn process_include(&mut self, args: &[String], home: Option<&Path>, depth: usize, current_file: &Path) {
        if depth > MAX_INCLUDE_DEPTH || self.total_files >= MAX_INCLUDE_FILES {
            return;
        }
        let base = match home {
            Some(home) => home.join(".ssh"),
            None => current_file
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
        };
        for arg in args {
            let arg = arg.trim();
            if arg.is_empty() {
                continue;
            }
            let Some(expanded) = expand_include_path(arg, home, &base) else {
                continue;
            };
            let file_name = expanded
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if has_wildcard(&file_name) {
                let Some(parent) = expanded.parent() else {
                    continue;
                };
                let Ok(entries) = fs::read_dir(parent) else {
                    continue;
                };
                let mut matches: Vec<PathBuf> = entries
                    .filter_map(|entry| entry.ok())
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.file_name()
                            .and_then(|n| n.to_str())
                            .map(|name| wildcard_match(&file_name, name))
                            .unwrap_or(false)
                    })
                    .collect();
                matches.sort();
                for path in matches {
                    if self.total_files >= MAX_INCLUDE_FILES {
                        return;
                    }
                    self.parse_file(&path, home, depth);
                }
            } else if has_wildcard(arg) {
                // Wildcards in directory components are not supported.
                continue;
            } else {
                self.parse_file(&expanded, home, depth);
            }
        }
    }
}

/// Tokenize one ssh config line. Supports `Keyword value`, `Keyword=value`,
/// `Keyword = value`, single/double quotes and `#` comments (outside quotes).
fn tokenize_line(line: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut has_token = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                    has_token = true;
                } else if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                        has_token = true;
                    }
                } else {
                    cur.push(ch);
                    has_token = true;
                }
            }
            None => {
                if ch == '#' && !has_token {
                    break;
                }
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    has_token = true;
                } else if ch.is_whitespace() {
                    if has_token {
                        tokens.push(std::mem::take(&mut cur));
                        has_token = false;
                    }
                } else if ch == '=' && tokens.is_empty() {
                    if has_token {
                        tokens.push(std::mem::take(&mut cur));
                        has_token = false;
                    }
                    tokens.push("=".to_string());
                } else {
                    cur.push(ch);
                    has_token = true;
                }
            }
        }
    }
    if has_token || !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn has_wildcard(raw: &str) -> bool {
    raw.contains('*') || raw.contains('?')
}

fn is_concrete_alias(alias: &str) -> bool {
    let alias = alias.trim();
    !alias.is_empty() && !alias.chars().any(|c| matches!(c, '*' | '?' | '!' | '[' | ']'))
}

fn expand_tilde(raw: &str, home: Option<&Path>) -> Option<PathBuf> {
    if raw == "~" {
        return home.map(Path::to_path_buf);
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return home.map(|h| h.join(rest));
    }
    if raw.starts_with('~') {
        return None;
    }
    Some(PathBuf::from(raw))
}

fn expand_include_path(raw: &str, home: Option<&Path>, base: &Path) -> Option<PathBuf> {
    let expanded = expand_tilde(raw, home)?;
    if expanded.is_absolute() || raw.starts_with("~/") || raw.starts_with("~\\") {
        Some(expanded)
    } else {
        Some(base.join(expanded))
    }
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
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

fn block_matches_alias(patterns: &[String], alias: &str) -> bool {
    let mut positive = false;
    for raw in patterns {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (negated, pattern) = match raw.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        if pattern.is_empty() {
            continue;
        }
        if negated {
            if has_wildcard(pattern) {
                if wildcard_match(pattern, alias) {
                    return false;
                }
            } else if pattern.eq_ignore_ascii_case(alias) {
                return false;
            }
        } else if has_wildcard(pattern) && wildcard_match(pattern, alias) {
            positive = true;
        }
    }
    positive
}

/// Fill fields that are still unset in `dst` from `src` (first value wins).
fn merge_first(dst: &mut SshHostOptions, src: &SshHostOptions) {
    if dst.hostname.is_none() {
        dst.hostname = src.hostname.clone();
    }
    if dst.user.is_none() {
        dst.user = src.user.clone();
    }
    if dst.port.is_none() {
        dst.port = src.port;
    }
    if src.identity_files.is_empty() {
        // nothing
    } else if dst.identity_files.is_empty() {
        dst.identity_files = src.identity_files.clone();
    } else {
        for file in &src.identity_files {
            if !dst.identity_files.contains(file) {
                dst.identity_files.push(file.clone());
            }
        }
    }
    if dst.proxy_jump.is_none() {
        dst.proxy_jump = src.proxy_jump.clone();
    }
}

fn push_unique(list: &mut Vec<String>, value: String) {
    if !list.contains(&value) {
        list.push(value);
    }
}

fn join_native(base: &Path, tail: &str) -> PathBuf {
    let normalized_base: PathBuf = base.components().collect();
    tail.split(['/', '\\'])
        .filter(|segment| !segment.is_empty())
        .fold(normalized_base, |acc, segment| acc.join(segment))
}

fn resolve_identity(raw: &str, home: Option<&Path>) -> Option<(PathBuf, String)> {
    let expanded = if let Some(home) = home {
        raw.replace("%d", &home.to_string_lossy())
    } else {
        raw.to_string()
    };
    let raw = expanded.trim();
    if raw.is_empty() {
        return None;
    }
    if raw == "~" || raw.starts_with("~/") || raw.starts_with("~\\") {
        let home = home?;
        let rest = raw.trim_start_matches('~').trim_start_matches(['/', '\\']);
        let resolved = join_native(home, rest);
        let stored = resolved.to_string_lossy().into_owned();
        return Some((resolved, stored));
    }
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        let normalized: PathBuf = path.components().collect();
        let stored = normalized.to_string_lossy().into_owned();
        return Some((normalized, stored));
    }
    let home = home?;
    let resolved = join_native(home, raw);
    let stored = resolved.to_string_lossy().into_owned();
    Some((resolved, stored))
}

fn valid_token(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn finalize_hosts(parser: SshParser, home: Option<&Path>) -> Vec<SshHost> {
    struct Accum {
        alias: String,
        own: SshHostOptions,
    }
    let mut order: Vec<String> = Vec::new();
    let mut acc: HashMap<String, Accum> = HashMap::new();
    for block in &parser.blocks {
        for alias in &block.aliases {
            let key = alias.to_ascii_lowercase();
            let entry = acc.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                Accum {
                    alias: alias.clone(),
                    own: SshHostOptions::default(),
                }
            });
            merge_first(&mut entry.own, &block.opts);
        }
    }
    let mut hosts = Vec::new();
    for key in order {
        let Some(Accum { alias, mut own }) = acc.remove(&key) else {
            continue;
        };
        let mut wild = SshHostOptions::default();
        for block in &parser.blocks {
            if !block.opts.is_empty() && block_matches_alias(&block.patterns, &alias) {
                merge_first(&mut wild, &block.opts);
            }
        }
        // Precedence: specific Host block > matching wildcard block > global.
        merge_first(&mut own, &wild);
        merge_first(&mut own, &parser.global);

        let alias = alias.trim().to_string();
        if alias.is_empty() {
            continue;
        }
        let hostname = match own.hostname.as_deref() {
            Some(raw) => {
                let expanded = raw.replace("%h", &alias);
                valid_token(&expanded).unwrap_or_else(|| alias.clone())
            }
            None => alias.clone(),
        };
        let user = own.user.as_deref().and_then(valid_token);
        let identity_file = own.identity_files.iter().find_map(|raw| {
            resolve_identity(raw, home)
                .filter(|(resolved, _)| resolved.is_file())
                .map(|(_, stored)| stored)
        });
        let proxy_jump = own.proxy_jump.as_deref().and_then(valid_token);
        hosts.push(SshHost {
            alias,
            hostname,
            user,
            port: own.port,
            identity_file,
            proxy_jump,
        });
    }
    hosts
}

/// Parse ssh config text without filesystem Includes (pure; used by tests and
/// by `load_ssh_hosts_from_path` for a single file).
pub fn parse_ssh_config_text(text: &str, home: Option<&Path>) -> Vec<SshHost> {
    let mut parser = SshParser::new();
    // Feed the text directly (same rules as a file, but without Include IO).
    for raw_line in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        let tokens = tokenize_line(raw_line);
        if tokens.is_empty() {
            continue;
        }
        let keyword = tokens[0].trim().to_ascii_lowercase();
        let args: Vec<String> = if tokens.len() >= 2 && tokens[1] == "=" {
            tokens[2..].to_vec()
        } else {
            tokens[1..].to_vec()
        };
        match keyword.as_str() {
            "include" => {}
            "match" => {
                parser.in_match = true;
                parser.current = None;
            }
            "host" => {
                parser.in_match = false;
                let patterns: Vec<String> = args.into_iter().filter(|a| !a.trim().is_empty()).collect();
                let aliases: Vec<String> =
                    patterns.iter().filter(|a| is_concrete_alias(a)).cloned().collect();
                if patterns.is_empty() {
                    parser.current = None;
                } else {
                    parser.blocks.push(HostBlock {
                        aliases,
                        patterns,
                        opts: SshHostOptions::default(),
                    });
                    parser.current = Some(parser.blocks.len() - 1);
                }
            }
            _ => {
                if !parser.in_match {
                    parser.apply_option(&keyword, &args);
                }
            }
        }
    }
    finalize_hosts(parser, home)
}

/// Load and parse an ssh config file, following `Include` directives.
/// Missing/unreadable files return an empty list.
pub fn load_ssh_hosts_from_path(path: &Path, home: Option<&Path>) -> Vec<SshHost> {
    let mut parser = SshParser::new();
    parser.parse_file(path, home, 0);
    finalize_hosts(parser, home)
}

/// Resolve the ssh config path: `DOTTERM_SSH_CONFIG` override, then
/// `<home>/.ssh/config`.
pub fn ssh_config_path() -> Option<PathBuf> {
    if let Some(override_path) = std::env::var_os("DOTTERM_SSH_CONFIG") {
        if !override_path.is_empty() {
            return Some(PathBuf::from(override_path));
        }
    }
    crate::home_dir().map(|home| home.join(".ssh").join("config"))
}

/// Tiny helper used by tests to inspect generated Profiles by alias.
pub fn ssh_profiles_from_config_text(text: &str, home: Option<&Path>) -> Vec<AutoProfile> {
    let hosts = parse_ssh_config_text(text, home);
    ssh_profiles_from_hosts(&hosts)
}

fn proxy_jump_host_key(token: &str) -> Option<String> {
    let token = token.trim();
    if token.is_empty() || token.eq_ignore_ascii_case("none") {
        return None;
    }
    let token = token.strip_prefix("ssh://").unwrap_or(token);
    let without_user = token.rsplit_once('@').map(|(_, host)| host).unwrap_or(token);
    let host = if let Some(rest) = without_user.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else if let Some((host, port)) = without_user.rsplit_once(':') {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) && !host.contains(':') {
            host
        } else {
            without_user
        }
    } else {
        without_user
    };
    let host = host.trim();
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

fn would_cycle(edges: &HashMap<String, Vec<String>>, from: &str, to: &str) -> bool {
    if from == to {
        return true;
    }
    let mut stack = vec![to.to_string()];
    let mut seen = HashSet::new();
    while let Some(cur) = stack.pop() {
        if cur == from {
            return true;
        }
        if !seen.insert(cur.clone()) {
            continue;
        }
        if let Some(next) = edges.get(&cur) {
            stack.extend(next.iter().cloned());
        }
    }
    false
}

/// Generate auto Profiles from parsed hosts. IDs are `auto-ssh-<slug>` (unique
/// suffixes on collision), `ProxyJump` values naming another parsed alias are
/// mapped to that Profile's id (`jump_hosts`), and cycles are dropped.
pub fn ssh_profiles_from_hosts(hosts: &[SshHost]) -> Vec<AutoProfile> {
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut ids: Vec<String> = Vec::with_capacity(hosts.len());
    let mut alias_to_id: HashMap<String, String> = HashMap::new();
    for host in hosts {
        let base = format!("auto-ssh-{}", slug(&host.alias));
        let id = unique_id(base, &mut used_ids);
        alias_to_id
            .entry(host.alias.to_ascii_lowercase())
            .or_insert_with(|| id.clone());
        ids.push(id);
    }

    // Resolve ProxyJump -> jump_hosts ids without creating cycles.
    let mut edges: HashMap<String, Vec<String>> = HashMap::new();
    let mut jumps: Vec<Vec<String>> = Vec::with_capacity(hosts.len());
    for (idx, host) in hosts.iter().enumerate() {
        let id = &ids[idx];
        let candidates = host
            .proxy_jump
            .as_deref()
            .map(|raw| {
                raw.split(',')
                    .filter_map(|token| proxy_jump_host_key(token))
                    .filter_map(|key| alias_to_id.get(&key).cloned())
                    .filter(|target| target != id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut selected = Vec::new();
        for target in candidates {
            if selected.contains(&target) {
                continue;
            }
            if !would_cycle(&edges, id, &target) {
                push_unique(&mut selected, target);
            }
        }
        if !selected.is_empty() {
            edges.insert(id.clone(), selected.clone());
        }
        jumps.push(selected);
    }

    let mut profiles = Vec::with_capacity(hosts.len());
    for (idx, host) in hosts.iter().enumerate() {
        let id = ids[idx].clone();
        let mut detail = String::new();
        if let Some(user) = &host.user {
            detail.push_str(user);
            detail.push('@');
        }
        detail.push_str(&host.hostname);
        let name = if detail.eq_ignore_ascii_case(&host.alias) {
            host.alias.clone()
        } else {
            format!("{} ({})", host.alias, detail)
        };
        let name = clean_name(&name, 120);
        let mut yaml = String::new();
        yaml.push_str("schema_version: 1\n");
        yaml.push_str(&format!("id: {}\n", yaml_str(&id)));
        yaml.push_str("kind: terminal\n");
        yaml.push_str(&format!("name: {}\n", yaml_str(&name)));
        yaml.push_str("icon: \"ssh\"\n");
        yaml.push_str("connection:\n  type: ssh\n");
        yaml.push_str(&format!("  host: {}\n", yaml_str(&host.hostname)));
        if let Some(port) = host.port {
            yaml.push_str(&format!("  port: {port}\n"));
        }
        if let Some(user) = &host.user {
            yaml.push_str(&format!("  username: {}\n", yaml_str(user)));
        }
        yaml.push_str("  auth:\n");
        if let Some(key) = &host.identity_file {
            yaml.push_str("    method: private_key\n");
            yaml.push_str(&format!("    private_key: {}\n", yaml_str(key)));
        } else {
            yaml.push_str("    method: agent\n");
        }
        yaml.push_str("  known_hosts:\n    policy: accept-new\n");
        if !jumps[idx].is_empty() {
            yaml.push_str("  jump_hosts:\n");
            for target in &jumps[idx] {
                yaml.push_str(&format!("    - id: {}\n", yaml_str(target)));
            }
        }
        yaml.push_str("terminal:\n  scrollback_lines: 10000\n  encoding: utf-8\n");
        profiles.push(AutoProfile {
            id,
            name,
            origin: AutoOrigin::SshConfig,
            content: yaml,
        });
    }
    profiles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn validate(profile: &AutoProfile) {
        let report = dotterm_profile::validate_text(
            &profile.content,
            dotterm_profile::Format::Yaml,
            &format!("auto://{}", profile.id),
            &dotterm_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "invalid {}: {:?}\n{}", profile.id, report.diagnostics, profile.content);
    }

    #[test]
    fn parses_comments_multiple_aliases_defaults_quotes_and_case() {
        let text = r#"
# leading comment
HOST dev prod
  HostName "Dev.Example.COM"   # inline comment
  USER = "deploy"
  Port = 2222
  IdentityFile "~/.ssh/id_dev"
  ProxyJump bastion
Host dev
  HostName ignored-because-first-wins.example
  Port 2200
Host *
  User defaultuser
  Port 22
  IdentityFile ~/.ssh/id_global
"#;
        let home = temp_home();
        let ssh_dir = home.path().join(".ssh");
        fs::create_dir_all(&ssh_dir).unwrap();
        fs::write(ssh_dir.join("id_dev"), "SECRET-KEY-MATERIAL").unwrap();
        fs::write(ssh_dir.join("id_global"), "OTHER-SECRET").unwrap();
        let hosts = parse_ssh_config_text(text, Some(home.path()));
        let names: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(names, vec!["dev", "prod"]);
        let dev = &hosts[0];
        assert_eq!(dev.hostname, "Dev.Example.COM");
        assert_eq!(dev.user.as_deref(), Some("deploy"));
        assert_eq!(dev.port, Some(2222));
        let expected_key = home.path().join(".ssh").join("id_dev").to_string_lossy().into_owned();
        assert_eq!(dev.identity_file.as_deref(), Some(expected_key.as_str()));
        assert_eq!(dev.proxy_jump.as_deref(), Some("bastion"));
        // Second block for the same alias does not override first values.
        assert_eq!(hosts[1].hostname, "Dev.Example.COM");
        assert_eq!(hosts[1].port, Some(2222));

        let profiles = ssh_profiles_from_hosts(&hosts);
        assert_eq!(profiles.len(), 2);
        for p in &profiles {
            validate(p);
            assert!(!p.content.contains("SECRET-KEY-MATERIAL"));
            assert!(!p.content.contains("OTHER-SECRET"));
        }
        assert_eq!(profiles[0].id, "auto-ssh-dev");
        assert_eq!(profiles[0].name, "dev (deploy@Dev.Example.COM)");
        assert!(profiles[0].content.contains("method: private_key"));
        assert!(profiles[0].content.contains("id_dev"));
        assert!(profiles[0].content.contains("policy: accept-new"));
        // ProxyJump target 'bastion' is not a concrete alias -> omitted.
        assert!(!profiles[0].content.contains("jump_hosts"));
    }

    #[test]
    fn host_star_provides_fallback_defaults_for_aliases() {
        let text = r#"
Host alpha
  HostName alpha.example.com
Host beta
  HostName beta.example.com
  User explicit
Host *
  User fallback
  Port 2022
  IdentityFile ~/.ssh/missing_key
"#;
        let home = temp_home();
        fs::create_dir_all(home.path().join(".ssh")).unwrap();
        let hosts = parse_ssh_config_text(text, Some(home.path()));
        assert_eq!(hosts.len(), 2);
        // Alpha inherits User/Port from Host * but has no existing key -> agent.
        assert_eq!(hosts[0].user.as_deref(), Some("fallback"));
        assert_eq!(hosts[0].port, Some(2022));
        assert_eq!(hosts[0].identity_file, None);
        // Beta's explicit User wins over Host *.
        assert_eq!(hosts[1].user.as_deref(), Some("explicit"));
        let profiles = ssh_profiles_from_hosts(&hosts);
        assert!(profiles[0].content.contains("method: agent"));
        assert!(profiles[0].content.contains("port: 2022"));
        validate(&profiles[0]);
        validate(&profiles[1]);
    }

    #[test]
    fn wildcard_negation_and_match_blocks_are_not_profiles() {
        let text = r#"
Host web-* *.internal !web-admin
  User ops
Host db? primary
  HostName 10.0.0.5
Match host special
  User should-not-leak
Host after-match
  HostName after.example
"#;
        let hosts = parse_ssh_config_text(text, None);
        let aliases: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, vec!["primary", "after-match"]);
        let primary = &hosts[0];
        assert_eq!(primary.hostname, "10.0.0.5");
        // `Host web-* ... !web-admin` does not match `primary`.
        assert_eq!(primary.user, None);
        let after = &hosts[1];
        assert_eq!(after.user, None, "Match block option must not apply");
        assert_eq!(after.hostname, "after.example");
    }

    #[test]
    fn malformed_lines_and_missing_file_are_ignored() {
        let text = "\nHost\nPort 99999\nHost good\n  Port 65536\n  HostName = \n  IdentityFile \"unterminated\nHost second\n  HostName host2\n";
        let hosts = parse_ssh_config_text(text, None);
        let aliases: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, vec!["good", "second"]);
        assert_eq!(hosts[0].hostname, "good");
        assert_eq!(hosts[0].port, None);
        assert_eq!(hosts[1].hostname, "host2");

        let missing = load_ssh_hosts_from_path(Path::new("/definitely/not/here/config"), None);
        assert!(missing.is_empty());
    }

    #[test]
    fn identity_file_requires_existing_file_and_never_reads_contents() {
        let home = temp_home();
        let ssh_dir = home.path().join(".ssh");
        fs::create_dir_all(&ssh_dir).unwrap();
        fs::write(ssh_dir.join("key"), "TOP-SECRET-PRIVATE-KEY").unwrap();
        let hosts = parse_ssh_config_text(
            "Host withkey\n  HostName a\n  IdentityFile ~/.ssh/missing\n  IdentityFile ~/.ssh/key\nHost nokey\n  HostName b\n  IdentityFile ~/.ssh/missing\n",
            Some(home.path()),
        );
        let expected = home.path().join(".ssh").join("key").to_string_lossy().into_owned();
        assert_eq!(hosts[0].identity_file.as_deref(), Some(expected.as_str()));
        assert_eq!(hosts[1].identity_file, None);
        let profiles = ssh_profiles_from_hosts(&hosts);
        assert!(profiles[0].content.contains("method: private_key"));
        assert!(profiles[1].content.contains("method: agent"));
        for p in &profiles {
            assert!(!p.content.contains("TOP-SECRET-PRIVATE-KEY"));
        }
    }

    #[test]
    fn include_resolves_relative_glob_and_ignores_cycles() {
        let home = temp_home();
        let ssh_dir = home.path().join(".ssh");
        let conf_dir = ssh_dir.join("conf.d");
        fs::create_dir_all(&conf_dir).unwrap();
        fs::write(ssh_dir.join("config"), "Include conf.d/*.conf\nInclude ~/.ssh/config\nHost main\n  HostName main.example\n").unwrap();
        fs::write(conf_dir.join("10-a.conf"), "Host alpha\n  HostName alpha.example\n").unwrap();
        fs::write(conf_dir.join("20-b.conf"), "Host beta\n  HostName beta.example\n").unwrap();
        fs::write(conf_dir.join("ignored.txt"), "Host nope\n").unwrap();
        let hosts = load_ssh_hosts_from_path(&ssh_dir.join("config"), Some(home.path()));
        let aliases: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, vec!["alpha", "beta", "main"]);
        assert_eq!(hosts[0].hostname, "alpha.example");
        assert_eq!(hosts[2].hostname, "main.example");
    }

    #[test]
    fn include_inside_host_context_continues_block() {
        let home = temp_home();
        let ssh_dir = home.path().join(".ssh");
        fs::create_dir_all(&ssh_dir).unwrap();
        fs::write(ssh_dir.join("extra"), "  HostName extra.example\n  User shared\n").unwrap();
        fs::write(ssh_dir.join("config"), "Host inline\nInclude extra\n  Port 2201\n").unwrap();
        let hosts = load_ssh_hosts_from_path(&ssh_dir.join("config"), Some(home.path()));
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].hostname, "extra.example");
        assert_eq!(hosts[0].user.as_deref(), Some("shared"));
        assert_eq!(hosts[0].port, Some(2201));
    }

    #[test]
    fn proxy_jump_maps_to_auto_profile_and_breaks_cycles() {
        let text = r#"
Host bastion
  HostName jump.example
  User jump
Host target
  HostName app.example
  ProxyJump jump@bastion:2200,unknown-host
Host loop-a
  HostName a.example
  ProxyJump loop-b
Host loop-b
  HostName b.example
  ProxyJump loop-a
Host selfloop
  HostName self.example
  ProxyJump selfloop
"#;
        let hosts = parse_ssh_config_text(text, None);
        let profiles = ssh_profiles_from_hosts(&hosts);
        for p in &profiles {
            validate(p);
        }
        let by_id = |id: &str| profiles.iter().find(|p| p.id == id).unwrap();
        assert_eq!(by_id("auto-ssh-bastion").name, "bastion (jump@jump.example)");
        let target = by_id("auto-ssh-target");
        assert!(target.content.contains("jump_hosts:\n    - id: \"auto-ssh-bastion\""));
        assert!(!target.content.contains("unknown-host"));
        // loop-a -> loop-b is accepted first; loop-b -> loop-a would close the
        // cycle and is therefore dropped; self references are dropped too.
        assert!(by_id("auto-ssh-loop-a").content.contains("auto-ssh-loop-b"));
        assert!(!by_id("auto-ssh-loop-b").content.contains("jump_hosts"));
        assert!(!by_id("auto-ssh-selfloop").content.contains("jump_hosts"));
    }

    #[test]
    fn duplicate_slug_aliases_get_unique_ids_and_no_config_yields_nothing() {
        let hosts = parse_ssh_config_text("Host a.b\n  HostName one\nHost a-b\n  HostName two\n", None);
        let profiles = ssh_profiles_from_hosts(&hosts);
        let ids: Vec<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["auto-ssh-a-b", "auto-ssh-a-b-2"]);
        assert!(parse_ssh_config_text("# only comments\n\n", None).is_empty());
    }
}
