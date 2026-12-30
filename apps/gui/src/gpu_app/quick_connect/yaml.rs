//! Minimal, comment-friendly Profile YAML generation and patching.

use super::model::*;

/// Build a minimal, valid user Profile document for a quick connect.
pub fn build_profile_yaml(quick: &QuickConnect, id: &str) -> String {
    match quick.kind {
        QuickKind::Ssh => {
            let host = quick.host.as_deref().unwrap_or("");
            let port = quick.port.unwrap_or(DEFAULT_SSH_PORT);
            let user = quick.effective_user();
            let name = quick.display_name();
            let secret = format!("secret://ssh/{id}/password");
            format!(
                "# Rabby 快速连接配置（SSH）\n\
schema_version: 1\n\
id: {id_yaml}\n\
kind: terminal\n\
name: {name_yaml}\n\
icon: \"ssh\"\n\
connection:\n\
\x20 type: ssh\n\
\x20 host: {host_yaml}\n\
\x20 port: {port}\n\
\x20 username: {user_yaml}\n\
\x20 auth:\n\
\x20   method: password\n\
\x20   password_secret: {secret_yaml}\n\
\x20 known_hosts:\n\
\x20   policy: accept-new\n",
                id_yaml = yaml_quote(id),
                name_yaml = yaml_quote(&name),
                host_yaml = yaml_quote(host),
                user_yaml = yaml_quote(&user),
                secret_yaml = yaml_quote(&secret),
            )
        }
        QuickKind::Telnet => {
            let host = quick.host.as_deref().unwrap_or("");
            let port = quick.port.unwrap_or(DEFAULT_TELNET_PORT);
            let name = quick.display_name();
            format!(
                "# Rabby 快速连接配置（Telnet）\n\
schema_version: 1\n\
id: {id_yaml}\n\
kind: terminal\n\
name: {name_yaml}\n\
icon: \"telnet\"\n\
connection:\n\
\x20 type: telnet\n\
\x20 host: {host_yaml}\n\
\x20 port: {port}\n\
\x20 input_mode: readline\n\
\x20 output_newlines: crlf\n",
                id_yaml = yaml_quote(id),
                name_yaml = yaml_quote(&name),
                host_yaml = yaml_quote(host),
            )
        }
        QuickKind::Serial => {
            let device = quick.device.as_deref().unwrap_or("");
            let baud_rate = quick.baud_rate.unwrap_or(DEFAULT_BAUD_RATE);
            let name = quick.display_name();
            format!(
                "# Rabby 快速连接配置（串口）\n\
schema_version: 1\n\
id: {id_yaml}\n\
kind: terminal\n\
name: {name_yaml}\n\
icon: \"serial\"\n\
connection:\n\
\x20 type: serial\n\
\x20 device: {device_yaml}\n\
\x20 baud_rate: {baud_rate}\n\
\x20 data_bits: 8\n\
\x20 parity: none\n\
\x20 stop_bits: one\n\
\x20 flow_control: none\n\
\x20 encoding: utf-8\n",
                id_yaml = yaml_quote(id),
                name_yaml = yaml_quote(&name),
                device_yaml = yaml_quote(device),
            )
        }
    }
}

fn yaml_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Replace the root `id:` line and the `baud_rate:` line of a serial Profile
/// YAML, preserving comments and every other field. If `baud_rate` is missing
/// it is inserted under `type: serial`.
pub fn patch_serial_baud_and_id(yaml: &str, new_id: &str, baud_rate: u32) -> String {
    let mut lines: Vec<String> = yaml.lines().map(str::to_string).collect();
    let mut replaced_id = false;
    let mut replaced_baud = false;
    for line in &mut lines {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        let indent_len = line.len() - trimmed.len();
        let indent = &line[..indent_len];
        if indent_len == 0 && has_key(trimmed, "id") && !replaced_id {
            *line = format!("id: {}", yaml_quote(new_id));
            replaced_id = true;
        } else if has_key(trimmed, "baud_rate") && !replaced_baud {
            *line = format!("{}baud_rate: {}", indent, baud_rate);
            replaced_baud = true;
        }
    }
    if !replaced_baud {
        if let Some(pos) = lines
            .iter()
            .position(|line| line.trim_start().starts_with("type: serial"))
        {
            let trimmed = lines[pos].trim_start();
            let indent = &lines[pos][..lines[pos].len() - trimmed.len()];
            lines.insert(pos + 1, format!("{}baud_rate: {}", indent, baud_rate));
        }
    }
    if !replaced_id {
        lines.insert(0, format!("id: {}", yaml_quote(new_id)));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn has_key(trimmed: &str, key: &str) -> bool {
    trimmed
        .strip_prefix(key)
        .is_some_and(|rest| rest.trim_start().starts_with(':'))
}
