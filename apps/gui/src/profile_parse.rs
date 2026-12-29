//! Minimal GUI-side extraction of Profile metadata from raw YAML returned
//! by Core `profile.read`.
//!
//! Core remains the source of truth for validation; the GUI only reads display
//! fields (name, connection type, quick commands, theme, shell/encoding,
//! appearance, groups) without depending on the `profile` crate.

use std::collections::HashMap;

use rabby_protocol::Target;
use serde_yaml::Value;
use rabby_ui_kit::QuickChip;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileMeta {
    pub name: Option<String>,
    /// Absolute path reported by Core (`ProfileDocument.path`), when loaded.
    pub path: Option<String>,
    pub kind: Option<String>,
    pub favorite: bool,
    pub tags: Vec<String>,
    /// Explicit semantic icon name from the Profile root (`icon: ubuntu`).
    pub icon: Option<String>,
    /// Explicit `#RRGGBB` / `#RRGGBBAA` badge color from the Profile root.
    pub icon_color: Option<String>,
    /// Root `color` (profile/tab color) from the Profile root.
    pub color: Option<String>,
    /// Parent user group id (`profiles.groups.<id>` in `global`).
    pub group: Option<String>,
    pub disable_dynamic_title: bool,
    /// `behavior_on_session_end`: auto | keep | reconnect | close.
    pub behavior_on_session_end: String,
    pub clear_service_messages_on_connect: bool,
    /// Validated custom SVG delivered by Core for `icon: custom:<name>`
    /// (loaded from `<profile_dir>/icons/<name>.svg`). Empty for semantic icons.
    pub custom_icon_svg: Option<String>,
    pub connection_type: Option<String>,
    pub description: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    /// WSL distribution (`connection.distro`).
    pub distro: Option<String>,
    /// Serial device path (`connection.device`).
    pub device: Option<String>,
    /// Serial baud rate (`connection.baud_rate`).
    pub baud_rate: Option<u32>,
    pub shell: Option<String>,
    /// Local/WSL shell executable from `connection.shell.program` (e.g.
    /// `cmd.exe`, `powershell.exe`, `/bin/bash`) used for icons and details.
    pub shell_program: Option<String>,
    /// Local/WSL explicit `connection.shell.args` startup arguments.
    pub shell_args: Vec<String>,
    pub encoding: Option<String>,
    pub cwd: Option<String>,
    /// Explicit `terminal.scrollback_lines` override (Profile > global).
    pub scrollback_lines: Option<u32>,
    pub theme: Option<String>,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub line_height: Option<f32>,
    /// `appearance.opacity` (0.5–1.0): terminal surface background opacity.
    pub opacity: Option<f32>,
    /// `appearance.padding` (0–64 logical px): terminal inner padding.
    pub padding: Option<f32>,
    pub quick_commands: Vec<QuickChip>,
    /// Declared `${arg}` parameter names per quick command id.
    pub quick_params: HashMap<String, Vec<String>>,
    /// `mcp_server` section present in this Profile (global only).
    pub has_mcp_server: bool,
    /// Normalized Serial transport/middleware settings for open sessions.
    pub serial_transport: Option<SerialTransportConfig>,
}

/// Normalized Serial connection fields that determine an open serial session's
/// adapter and stream-middleware behavior. Comparing snapshots detects Profile
/// edits (e.g. baud rate) that require reopening an active serial session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialTransportConfig {
    pub device: String,
    pub baud_rate: Option<u32>,
    pub data_bits: String,
    pub parity: String,
    pub stop_bits: String,
    pub flow_control: String,
    pub encoding: String,
    pub line_ending: String,
    pub slow_send: bool,
    pub input_mode: String,
    pub input_newlines: String,
    pub output_mode: String,
    pub output_newlines: String,
    pub xoff: bool,
    pub xany: bool,
    pub local_echo: bool,
}

impl ProfileMeta {
    pub fn badge(&self) -> Option<&'static str> {
        match self.connection_type.as_deref()? {
            "ssh" => Some("SSH"),
            "wsl" => Some("WSL"),
            "serial" => Some("SERIAL"),
            "telnet" => Some("TELNET"),
            "local" => Some("LOCAL"),
            _ => None,
        }
    }

    /// Declared parameter names for a quick command id.
    pub fn params_for(&self, command_id: &str) -> &[String] {
        self.quick_params.get(command_id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Whether the Profile is a terminal-like Profile (as opposed to theme /
    /// global / mcp).
    pub fn is_terminal(&self) -> bool {
        match self.kind.as_deref() {
            Some("terminal") | Some("local") | Some("ssh") | Some("wsl") | Some("serial")
            | Some("telnet") => true,
            None => self.connection_type.is_some(),
            _ => false,
        }
    }
}

/// Profile kinds surfaced as sessions in the picker/tab UI.
pub fn is_terminal_kind(kind: &str) -> bool {
    matches!(kind, "terminal" | "local" | "ssh" | "wsl" | "serial" | "telnet" | "powershell" | "pwsh")
}

pub fn parse_profile_meta(yaml: &str) -> ProfileMeta {
    let Some(value) = serde_yaml::from_str::<Value>(yaml).ok() else {
        return ProfileMeta::default();
    };
    let get_str = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);

    let connection = value.get("connection");
    let connection_type = connection
        .and_then(|c| c.get("type"))
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let host = connection.and_then(|c| c.get("host")).and_then(Value::as_str).map(str::to_string);
    let port = connection
        .and_then(|c| c.get("port"))
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok());
    let username = connection
        .and_then(|c| c.get("username"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let distro = connection
        .and_then(|c| c.get("distro"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let device = connection
        .and_then(|c| c.get("device"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let baud_rate = connection
        .and_then(|c| c.get("baud_rate"))
        .and_then(Value::as_u64)
        .and_then(|b| u32::try_from(b).ok());
    let shell = connection
        .and_then(|c| c.get("shell"))
        .and_then(|s| s.get("preset"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| connection.and_then(|c| c.get("shell")).and_then(Value::as_str).map(str::to_string));
    let shell_program = connection
        .and_then(|c| c.get("shell"))
        .and_then(|s| s.get("program"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let shell_args = connection
        .and_then(|c| c.get("shell"))
        .and_then(|s| s.get("args"))
        .and_then(Value::as_sequence)
        .map(|seq| seq.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let terminal = value.get("terminal");
    let encoding = terminal
        .and_then(|t| t.get("encoding"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let cwd = terminal
        .and_then(|t| t.get("cwd"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| connection.and_then(|c| c.get("cwd")).and_then(Value::as_str).map(str::to_string));
    let scrollback_lines = terminal
        .and_then(|t| t.get("scrollback_lines"))
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    let appearance = value.get("appearance");
    let theme = value
        .get("appearance")
        .and_then(|a| a.get("theme"))
        .and_then(Value::as_str)
        .or_else(|| value.get("app").and_then(|a| a.get("theme")).and_then(Value::as_str))
        .map(str::to_string);
    let font_family = appearance.and_then(|a| a.get("font_family")).and_then(Value::as_str).map(str::to_string);
    let font_size = appearance.and_then(|a| a.get("font_size")).and_then(Value::as_f64).map(|v| v as f32);
    let line_height = appearance.and_then(|a| a.get("line_height")).and_then(Value::as_f64).map(|v| v as f32);
    let opacity = appearance.and_then(|a| a.get("opacity")).and_then(Value::as_f64).map(|v| v as f32);
    let padding = appearance
        .and_then(|a| a.get("padding"))
        .and_then(Value::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .map(f32::from);
    let tags = value
        .get("tags")
        .and_then(Value::as_sequence)
        .map(|seq| seq.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();

    ProfileMeta {
        name: get_str("name"),
        path: None,
        kind: get_str("kind"),
        description: get_str("description"),
        favorite: value.get("favorite").and_then(Value::as_bool).unwrap_or(false),
        tags,
        icon: get_str("icon"),
        icon_color: get_str("icon_color"),
        color: get_str("color"),
        group: get_str("group"),
        disable_dynamic_title: value
            .get("disable_dynamic_title")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        behavior_on_session_end: get_str("behavior_on_session_end")
            .unwrap_or_else(|| "auto".to_string()),
        clear_service_messages_on_connect: value
            .get("clear_service_messages_on_connect")
            .and_then(Value::as_bool)
            .unwrap_or(connection_type.as_deref() == Some("ssh")),
        custom_icon_svg: None,
        connection_type,
        host,
        port,
        username,
        distro,
        device,
        baud_rate,
        shell,
        shell_program,
        shell_args,
        encoding,
        cwd,
        scrollback_lines,
        theme,
        font_family,
        font_size,
        line_height,
        opacity,
        padding,
        quick_commands: parse_quick_chips(&value),
        quick_params: parse_quick_params(&value),
        has_mcp_server: value.get("mcp_server").is_some(),
        serial_transport: parse_serial_transport_config_from_value(&value),
    }
}

fn yaml_scalar_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn yaml_enum_text(value: Option<&Value>) -> Option<String> {
    yaml_scalar_text(value).map(|s| s.to_ascii_lowercase())
}

/// Extract normalized Serial transport/middleware settings from a parsed
/// Profile YAML value; returns `None` for non-serial Profiles.
pub fn parse_serial_transport_config_from_value(value: &Value) -> Option<SerialTransportConfig> {
    let connection = value.get("connection")?;
    let kind = yaml_enum_text(connection.get("type"))?;
    if kind != "serial" {
        return None;
    }
    let terminal = value.get("terminal");
    let device = yaml_scalar_text(connection.get("device"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let baud_rate = connection
        .get("baud_rate")
        .and_then(Value::as_u64)
        .and_then(|b| u32::try_from(b).ok())
        .filter(|b| *b > 0);
    let data_bits = yaml_enum_text(connection.get("data_bits"))
        .unwrap_or_else(|| "8".to_string());
    let parity = yaml_enum_text(connection.get("parity"))
        .unwrap_or_else(|| "none".to_string());
    let stop_bits = yaml_enum_text(connection.get("stop_bits"))
        .unwrap_or_else(|| "one".to_string());
    let flow_control = yaml_enum_text(connection.get("flow_control"))
        .unwrap_or_else(|| "none".to_string());
    let encoding = yaml_enum_text(connection.get("encoding"))
        .or_else(|| yaml_enum_text(terminal.and_then(|t| t.get("encoding"))))
        .unwrap_or_else(|| "utf-8".to_string());
    let line_ending = yaml_enum_text(connection.get("line_ending"))
        .or_else(|| yaml_enum_text(terminal.and_then(|t| t.get("line_ending"))))
        .unwrap_or_else(|| "auto".to_string());
    let slow_send = connection
        .get("slow_send")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let input_mode = yaml_enum_text(connection.get("input_mode"))
        .unwrap_or_else(|| "normal".to_string());
    let input_newlines = yaml_enum_text(connection.get("input_newlines"))
        .unwrap_or_else(|| "keep".to_string());
    let output_mode = yaml_enum_text(connection.get("output_mode"))
        .unwrap_or_else(|| "normal".to_string());
    let output_newlines = yaml_enum_text(connection.get("output_newlines"))
        .unwrap_or_else(|| "keep".to_string());
    let xoff = connection.get("xoff").and_then(Value::as_bool).unwrap_or(false);
    let xany = connection.get("xany").and_then(Value::as_bool).unwrap_or(false);
    let local_echo = terminal
        .and_then(|t| t.get("local_echo"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(SerialTransportConfig {
        device,
        baud_rate,
        data_bits,
        parity,
        stop_bits,
        flow_control,
        encoding,
        line_ending,
        slow_send,
        input_mode,
        input_newlines,
        output_mode,
        output_newlines,
        xoff,
        xany,
        local_echo,
    })
}

/// Parse normalized Serial transport settings directly from Profile YAML.
pub fn parse_serial_transport_config(yaml: &str) -> Option<SerialTransportConfig> {
    let value = serde_yaml::from_str::<Value>(yaml).ok()?;
    parse_serial_transport_config_from_value(&value)
}

/// Whether a refreshed Serial Profile requires reopening an active session.
///
/// Uses the transport settings captured when the session opened; when that
/// baseline is unavailable, falls back to comparing Core's session
/// `profile_revision` against the refreshed document revision.
pub fn serial_session_transport_changed(
    opened: Option<&SerialTransportConfig>,
    refreshed: Option<&SerialTransportConfig>,
    session_profile_revision: u64,
    document_revision: u64,
) -> bool {
    match (opened, refreshed) {
        (Some(opened), Some(refreshed)) => opened != refreshed,
        (None, Some(_)) => {
            session_profile_revision != 0 && session_profile_revision != document_revision
        }
        _ => false,
    }
}

/// GUI view of `kind: global` `profiles` settings (selector preferences,
/// blacklist). Group definitions/defaults are read from raw YAML by the
/// connections page.
#[derive(Debug, Clone, PartialEq)]
pub struct GlobalProfilesUi {
    pub blacklist: Vec<String>,
    pub show_recent: u32,
    pub show_builtin: bool,
    pub default_quick_connect: Option<String>,
    pub terminal_identification: Option<String>,
}

impl Default for GlobalProfilesUi {
    fn default() -> Self {
        Self {
            blacklist: Vec::new(),
            show_recent: 3,
            show_builtin: true,
            default_quick_connect: None,
            terminal_identification: None,
        }
    }
}

pub fn parse_global_profiles_ui(yaml: &str) -> GlobalProfilesUi {
    let Ok(value) = serde_yaml::from_str::<Value>(yaml) else {
        return GlobalProfilesUi::default();
    };
    let Some(profiles) = value.get("profiles") else {
        return GlobalProfilesUi::default();
    };
    GlobalProfilesUi {
        blacklist: profiles
            .get("blacklist")
            .and_then(Value::as_sequence)
            .map(|seq| {
                seq.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        show_recent: profiles
            .get("show_recent")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or(3),
        show_builtin: profiles
            .get("show_builtin")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        default_quick_connect: profiles
            .get("default_quick_connect")
            .and_then(Value::as_str)
            .map(str::to_string),
        terminal_identification: profiles
            .get("terminal_identification")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

fn parse_quick_chips(value: &Value) -> Vec<QuickChip> {
    let Some(seq) = value.get("quick_commands").and_then(Value::as_sequence) else {
        return Vec::new();
    };
    seq.iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let template = item.get("command")?.as_str()?.to_string();
            let label = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let has_parameters = item.get("parameters").and_then(Value::as_sequence).is_some_and(|p| !p.is_empty());
            let needs_args = has_parameters || template.contains("${");
            let confirm = item.get("confirm").and_then(Value::as_bool).unwrap_or(false);
            let target = item
                .get("target")
                .and_then(Value::as_str)
                .and_then(|t| match t {
                    "active" => Some(Target::Active),
                    "all-splits" => Some(Target::AllSplits),
                    _ => None,
                });
            Some(QuickChip { id, label, template, needs_args, confirm, target })
        })
        .collect()
}

fn parse_quick_params(value: &Value) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    let Some(seq) = value.get("quick_commands").and_then(Value::as_sequence) else {
        return out;
    };
    for item in seq {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut names: Vec<String> = item
            .get("parameters")
            .and_then(Value::as_sequence)
            .map(|params| {
                params
                    .iter()
                    .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            if let Some(template) = item.get("command").and_then(Value::as_str) {
                names = crate::quickbar_logic::template_placeholders(template)
                    .into_iter()
                    .map(|p| p.name)
                    .collect();
            }
        }
        out.insert(id.to_string(), names);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = r#"
schema_version: 1
id: dev
kind: terminal
name: Dev Server
favorite: true
tags: [work, linux]
connection:
  type: ssh
  host: example.com
  port: 2222
  shell:
    preset: zsh
terminal:
  cwd: ~/app
  encoding: utf-8
  scrollback_lines: 20000
appearance:
  theme: paper-light
  font_family: Consolas
  font_size: 14
  line_height: 1.3
quick_commands:
  - id: logs
    name: 查看日志
    command: kubectl logs -f deployment/app
  - id: deploy
    name: 部署
    command: ./deploy.sh ${environment}
    parameters:
      - name: environment
        required: true
    confirm: true
    target: all-splits
"#;

    #[test]
    fn extracts_meta_theme_and_quick_commands() {
        let meta = parse_profile_meta(YAML);
        assert_eq!(meta.name.as_deref(), Some("Dev Server"));
        assert_eq!(meta.kind.as_deref(), Some("terminal"));
        assert!(meta.favorite);
        assert_eq!(meta.tags, vec!["work".to_string(), "linux".to_string()]);
        assert_eq!(meta.connection_type.as_deref(), Some("ssh"));
        assert_eq!(meta.badge(), Some("SSH"));
        assert_eq!(meta.host.as_deref(), Some("example.com"));
        assert_eq!(meta.port, Some(2222));
        assert_eq!(meta.shell.as_deref(), Some("zsh"));
        assert_eq!(meta.encoding.as_deref(), Some("utf-8"));
        assert_eq!(meta.cwd.as_deref(), Some("~/app"));
        assert_eq!(meta.scrollback_lines, Some(20_000));
        assert_eq!(
            rabby_profile::effective_scrollback_lines(Some(10_000), meta.scrollback_lines),
            20_000
        );
        assert_eq!(
            rabby_profile::effective_scrollback_lines(Some(10_000), Some(50)),
            10_000,
            "out-of-range Profile overrides fall back to the global value"
        );
        assert_eq!(meta.theme.as_deref(), Some("paper-light"));
        assert_eq!(meta.font_family.as_deref(), Some("Consolas"));
        assert_eq!(meta.font_size, Some(14.0));
        assert_eq!(meta.line_height, Some(1.3));
        assert_eq!(meta.quick_commands.len(), 2);
        assert_eq!(meta.quick_commands[0].label, "查看日志");
        assert!(!meta.quick_commands[0].needs_args);
        assert!(meta.quick_commands[1].needs_args);
        assert!(meta.quick_commands[1].confirm);
        assert_eq!(meta.quick_commands[1].target, Some(Target::AllSplits));
        assert_eq!(meta.params_for("deploy"), &["environment".to_string()]);
        assert_eq!(meta.params_for("logs"), &[] as &[String]);
        assert!(meta.is_terminal());
        assert!(!meta.has_mcp_server);
    }

    #[test]
    fn serial_transport_signature_detects_baud_change_but_not_name() {
        let base = "schema_version: 1\nid: serial-com3\nkind: terminal\nname: Board\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n";
        let cfg = parse_serial_transport_config(base).unwrap();
        assert_eq!(cfg.device, "COM3");
        assert_eq!(cfg.baud_rate, Some(115_200));
        assert_eq!(cfg.data_bits, "8");
        assert_eq!(cfg.parity, "none");
        assert_eq!(cfg.stop_bits, "one");
        assert_eq!(cfg.flow_control, "none");
        assert_eq!(cfg.encoding, "utf-8");
        assert_eq!(cfg.line_ending, "auto");
        assert_eq!(cfg.input_mode, "normal");
        assert_eq!(cfg.input_newlines, "keep");
        assert_eq!(cfg.output_mode, "normal");
        assert_eq!(cfg.output_newlines, "keep");
        assert!(!cfg.slow_send && !cfg.xoff && !cfg.xany && !cfg.local_echo);

        let renamed = base.replace("name: Board", "name: Renamed");
        assert_eq!(parse_serial_transport_config(&renamed), Some(cfg.clone()));
        let explicit = format!(
            "{base}  data_bits: 8\n  parity: none\n  stop_bits: one\n  flow_control: none\n  encoding: utf-8\n  line_ending: auto\n  input_newlines: keep\n  slow_send: false\n"
        );
        assert_eq!(parse_serial_transport_config(&explicit), Some(cfg.clone()));
        let changed = base.replace("115200", "9600");
        assert_ne!(parse_serial_transport_config(&changed), Some(cfg));
        assert!(parse_serial_transport_config("connection:\n  type: ssh\n  host: x\n").is_none());
        assert!(parse_profile_meta(base).serial_transport.is_some());

        // Reconnect decision: changed transport -> reopen; rename-only ->
        // in-place reconnect; missing baseline falls back to revision compare.
        let cfg = parse_serial_transport_config(base).unwrap();
        let changed = parse_serial_transport_config(&base.replace("115200", "9600")).unwrap();
        assert!(serial_session_transport_changed(Some(&cfg), Some(&changed), 2, 3));
        assert!(!serial_session_transport_changed(Some(&cfg), Some(&cfg), 2, 3));
        assert!(!serial_session_transport_changed(None, Some(&cfg), 3, 3));
        assert!(serial_session_transport_changed(None, Some(&cfg), 2, 3));
        assert!(!serial_session_transport_changed(None, Some(&cfg), 0, 3));
        assert!(!serial_session_transport_changed(Some(&cfg), None, 2, 3));
    }

    #[test]
    fn malformed_content_yields_empty_meta() {
        assert_eq!(parse_profile_meta(": not yaml : ["), ProfileMeta::default());
        assert_eq!(parse_profile_meta("id: global\nkind: global\n").badge(), None);
        assert!(!parse_profile_meta("id: global\nkind: global\n").is_terminal());
        assert!(is_terminal_kind("terminal"));
        assert!(!is_terminal_kind("theme"));
        assert!(!is_terminal_kind("global"));
    }
}
