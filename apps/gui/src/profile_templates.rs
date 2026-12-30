//! YAML templates for creating new Rabby configuration files (config files).

pub fn validate_profile_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Built-in connection templates offered by the GUI connection selector.
/// Each entry is `(kind, label, icon)`; selecting one creates a user Profile draft.
pub const CONNECTION_TEMPLATES: &[(&str, &str, &str)] = &[
    ("local", "Local", "›_"),
    ("ssh", "SSH", "↔"),
    ("wsl", "WSL", "▣"),
    ("telnet", "Telnet", "⊕"),
    ("serial", "Serial", "⌁"),
];

/// Localized connection templates for rendering (docs/11-i18n.md).
pub fn connection_templates_localized() -> Vec<(&'static str, String, &'static str)> {
    vec![
        ("local", crate::i18n::t("common.local_terminal"), "›_"),
        ("ssh", "SSH".to_string(), "↔"),
        ("wsl", "WSL".to_string(), "▣"),
        ("telnet", "Telnet".to_string(), "⊕"),
        ("serial", crate::i18n::t("common.serial"), "⌁"),
    ]
}

/// Default YAML template for a brand-new terminal Profile (local shell).
pub fn new_profile_template(id: &str) -> String {
    new_connection_template(id, "local")
}

/// Shared terminal section emitted for generated terminal Profiles.
const PROFILE_COMMON_TAIL: &str = r#"
terminal:
  encoding: utf-8
"#;

/// YAML skeleton for a new Profile of the given connection type.
///
/// Only active minimal fields are emitted (no comments); every template
/// validates cleanly with `rabby_profile::validate_text`.
pub fn new_connection_template(id: &str, kind: &str) -> String {
    let head = match kind {
        "ssh" => format!(
            r#"schema_version: 1
id: {id}
kind: terminal
name: SSH
connection:
  type: ssh
  host: example.com
  port: 22
  username: user
  auth:
    method: agent
  known_hosts:
    policy: accept-new
"#
        ),
        "wsl" => format!(
            r#"schema_version: 1
id: {id}
kind: terminal
name: WSL
connection:
  type: wsl
  distro: Ubuntu
  shell:
    preset: auto
"#
        ),
        "telnet" => format!(
            r#"schema_version: 1
id: {id}
kind: terminal
name: Telnet
connection:
  type: telnet
  host: 127.0.0.1
  port: 23
  input_mode: readline
  output_newlines: crlf
"#
        ),
        "serial" => format!(
            r#"schema_version: 1
id: {id}
kind: terminal
name: Serial
connection:
  type: serial
  device: COM3
  baud_rate: 115200
  data_bits: 8
  parity: none
  stop_bits: one
  flow_control: none
  encoding: utf-8
"#
        ),
        _ => format!(
            r#"schema_version: 1
id: {id}
kind: terminal
name: New Config
connection:
  type: local
  shell:
    preset: auto
"#
        ),
    };
    format!("{head}{PROFILE_COMMON_TAIL}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_template_has_no_duplicate_line_ending_fields() {
        let yaml = new_connection_template("serial-board", "serial");
        assert!(yaml.contains("type: serial"));
        assert!(yaml.contains("baud_rate: 115200"));
        assert!(!yaml.contains("line_ending"));
        assert!(!yaml.contains("local_echo"));
        let report = rabby_profile::validate_text(
            &yaml,
            rabby_profile::Format::Yaml,
            "serial-board.yaml",
            &rabby_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "invalid serial template: {:?}", report.diagnostics);
    }

    #[test]
    fn telnet_template_matches_tabby_defaults() {
        let yaml = new_connection_template("core-switch", "telnet");
        assert!(yaml.contains("type: telnet"));
        assert!(yaml.contains("input_mode: readline"));
        assert!(yaml.contains("output_newlines: crlf"));
        let report = rabby_profile::validate_text(
            &yaml,
            rabby_profile::Format::Yaml,
            "core-switch.yaml",
            &rabby_profile::SemanticContext::default(),
        );
        assert!(!report.has_errors(), "invalid telnet template: {:?}", report.diagnostics);
    }
}
