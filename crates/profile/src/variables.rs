//! Controlled variable expansion (docs/03 §15, docs/04 §7).
//!
//! Supported in configuration fields:
//! - `${HOME}`, `${USER}`
//! - `${env:NAME}`
//! - `${secret://namespace/id/field}` -> kept verbatim for the connection layer
//!
//! Undefined variables produce an error instead of silently expanding to empty.
//! Quick command templates (`${parameter}`) are intentionally NOT processed here.

use crate::{model::ConnectionConfig, validate::is_valid_secret_ref};

#[derive(Debug, thiserror::Error)]
pub enum VariableError {
    #[error("undefined variable '${{{0}}}'")]
    Undefined(String),
    #[error("invalid secret reference in variable: {0}")]
    InvalidSecret(String),
}

/// Lookup helper signature for controlled environment reads.
pub type EnvLookup = dyn Fn(&str) -> Option<String>;

/// Default environment lookup backed by `std::env`.
pub fn std_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn controlled(name: &str, env: &EnvLookup) -> Option<String> {
    match name {
        "HOME" => env("HOME").or_else(|| env("USERPROFILE")),
        "USER" => env("USER").or_else(|| env("USERNAME")),
        _ => env(name),
    }
}

/// Expand `${...}` occurrences in a configuration value.
pub fn expand_variables(input: &str, env: &EnvLookup) -> Result<String, VariableError> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return Ok(out);
        };
        let expr = &after[..end];
        if let Some(secret_ref) = expr.strip_prefix("secret://") {
            let full = format!("secret://{secret_ref}");
            if !is_valid_secret_ref(&full) {
                return Err(VariableError::InvalidSecret(full));
            }
            out.push_str(&format!("${{{expr}}}"));
        } else if let Some(var) = expr.strip_prefix("env:") {
            let value = env(var).ok_or_else(|| VariableError::Undefined(expr.to_string()))?;
            out.push_str(&value);
        } else {
            let value = controlled(expr, env)
                .ok_or_else(|| VariableError::Undefined(expr.to_string()))?;
            out.push_str(&value);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Extract `${name}` user parameter references from a quick command template.
pub fn template_parameters(template: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        let name = &after[..end];
        if !name.starts_with("env:") && !name.starts_with("secret://") && !found.iter().any(|x| x == name) {
            found.push(name.to_string());
        }
        rest = &after[end + 1..];
    }
    found
}

/// Expand controlled variables in the configuration-bearing fields of a [`crate::model::Profile`].
pub fn expand_profile(profile: &mut crate::model::Profile, env: &EnvLookup) -> Result<(), VariableError> {
    if let Some(terminal) = profile.terminal.as_mut() {
        if let Some(cwd) = &terminal.cwd {
            terminal.cwd = Some(expand_variables(cwd, env)?);
        }
        for value in terminal.env.values_mut() {
            *value = expand_variables(value, env)?;
        }
    }
    if let Some(conn) = profile.connection.as_mut() {
        match conn {
            ConnectionConfig::Local { cwd, env: vars, shell, .. } => {
                if let Some(c) = cwd {
                    *c = expand_variables(c, env)?;
                }
                for v in vars.values_mut() {
                    *v = expand_variables(v, env)?;
                }
                if let Some(s) = shell {
                    if let Some(p) = &s.program {
                        s.program = Some(expand_variables(p, env)?);
                    }
                    for a in &mut s.args {
                        *a = expand_variables(a, env)?;
                    }
                }
            }
            ConnectionConfig::Ssh { cwd, env: vars, .. } | ConnectionConfig::Wsl { cwd, env: vars, .. } => {
                if let Some(c) = cwd {
                    *c = expand_variables(c, env)?;
                }
                for v in vars.values_mut() {
                    *v = expand_variables(v, env)?;
                }
            }
            _ => {}
        }
    }
    if let Some(mcp) = profile.mcp.as_mut() {
        for server in &mut mcp.servers {
            match server {
                crate::model::McpServerRef::Server(crate::model::McpServerConfig::Stdio {
                    args, cwd, env: vars, ..
                }) => {
                    for a in args {
                        *a = expand_variables(a, env)?;
                    }
                    if let Some(c) = cwd {
                        *c = expand_variables(c, env)?;
                    }
                    for v in vars.values_mut() {
                        *v = expand_variables(v, env)?;
                    }
                }
                crate::model::McpServerRef::Server(crate::model::McpServerConfig::StreamableHttp {
                    url, headers, ..
                }) => {
                    *url = expand_variables(url, env)?;
                    for v in headers.values_mut() {
                        *v = expand_variables(v, env)?;
                    }
                }
                crate::model::McpServerRef::Id(_) => {}
            }
        }
    }
    Ok(())
}
