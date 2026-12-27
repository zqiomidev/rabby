//! Connection form model: tabs, fields, YAML ⇄ form conversion and validation.

use std::collections::BTreeMap;

use serde_yaml::Value;

use crate::profile_templates::new_connection_template;

use super::model::*;
use super::yaml_patch::{patch_yaml_fields, replace_top_level_id, FieldPatch};

// ---------------------------------------------------------------------------
// Connection form
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormField {
    Id,
    Name,
    Tags,
    Icon,
    IconColor,
    Host,
    Port,
    Username,
    AuthMethod,
    PrivateKey,
    PassphraseSecret,
    PasswordSecret,
    KnownHostsPolicy,
    KnownHostsPath,
    Device,
    BaudRate,
    DataBits,
    Parity,
    StopBits,
    FlowControl,
    Encoding,
    LineEnding,
    ShellPreset,
    ShellProgram,
    ShellArgs,
    Cwd,
    Env,
    Distro,
}

impl FormField {
    /// Every form field rendered by the connection modal.
    pub const ALL: &'static [FormField] = &[
        FormField::Id,
        FormField::Name,
        FormField::Tags,
        FormField::Icon,
        FormField::IconColor,
        FormField::Host,
        FormField::Port,
        FormField::Username,
        FormField::AuthMethod,
        FormField::PrivateKey,
        FormField::PassphraseSecret,
        FormField::PasswordSecret,
        FormField::KnownHostsPolicy,
        FormField::KnownHostsPath,
        FormField::Device,
        FormField::BaudRate,
        FormField::DataBits,
        FormField::Parity,
        FormField::StopBits,
        FormField::FlowControl,
        FormField::Encoding,
        FormField::LineEnding,
        FormField::ShellPreset,
        FormField::ShellProgram,
        FormField::ShellArgs,
        FormField::Cwd,
        FormField::Env,
        FormField::Distro,
    ];

    /// Every field that has a text input or textarea (choice chips set the
    /// same form fields directly without an input entity).
    pub const INPUT_FIELDS: &'static [FormField] = &[
        FormField::Id,
        FormField::Name,
        FormField::Tags,
        FormField::Icon,
        FormField::IconColor,
        FormField::Host,
        FormField::Port,
        FormField::Username,
        FormField::PrivateKey,
        FormField::PassphraseSecret,
        FormField::PasswordSecret,
        FormField::KnownHostsPath,
        FormField::Device,
        FormField::BaudRate,
        FormField::DataBits,
        FormField::Encoding,
        FormField::ShellProgram,
        FormField::ShellArgs,
        FormField::Cwd,
        FormField::Env,
        FormField::Distro,
    ];

    pub fn is_choice(self) -> bool {
        matches!(
            self,
            FormField::AuthMethod
                | FormField::KnownHostsPolicy
                | FormField::Parity
                | FormField::StopBits
                | FormField::FlowControl
                | FormField::LineEnding
                | FormField::ShellPreset
        )
    }

    pub fn is_multiline(self) -> bool {
        matches!(self, FormField::ShellArgs | FormField::Env)
    }

    pub fn label_key(self) -> &'static str {
        match self {
            FormField::Id => "connections.field.id",
            FormField::Name => "connections.field.name",
            FormField::Tags => "connections.field.tags",
            FormField::Icon => "connections.field.icon",
            FormField::IconColor => "connections.field.icon_color",
            FormField::Host => "connections.field.host",
            FormField::Port => "connections.field.port",
            FormField::Username => "connections.field.username",
            FormField::AuthMethod => "connections.field.auth_method",
            FormField::PrivateKey => "connections.field.private_key",
            FormField::PassphraseSecret => "connections.field.passphrase_secret",
            FormField::PasswordSecret => "connections.field.password_secret",
            FormField::KnownHostsPolicy => "connections.field.known_hosts_policy",
            FormField::KnownHostsPath => "connections.field.known_hosts_path",
            FormField::Device => "connections.field.device",
            FormField::BaudRate => "connections.field.baud_rate",
            FormField::DataBits => "connections.field.data_bits",
            FormField::Parity => "connections.field.parity",
            FormField::StopBits => "connections.field.stop_bits",
            FormField::FlowControl => "connections.field.flow_control",
            FormField::Encoding => "connections.field.encoding",
            FormField::LineEnding => "connections.field.line_ending",
            FormField::ShellPreset => "connections.field.shell_preset",
            FormField::ShellProgram => "connections.field.shell_program",
            FormField::ShellArgs => "connections.field.shell_args",
            FormField::Cwd => "connections.field.cwd",
            FormField::Env => "connections.field.env",
            FormField::Distro => "connections.field.distro",
        }
    }

    pub fn hint_key(self) -> &'static str {
        match self {
            FormField::Id => "connections.hint.id",
            FormField::Name => "connections.hint.name",
            FormField::Tags => "connections.hint.tags",
            FormField::Icon => "connections.hint.icon",
            FormField::IconColor => "connections.hint.icon_color",
            FormField::Port => "connections.hint.port",
            FormField::Username => "connections.hint.username",
            FormField::PrivateKey => "connections.hint.private_key",
            FormField::PassphraseSecret => "connections.hint.secret",
            FormField::PasswordSecret => "connections.hint.password_secret",
            FormField::KnownHostsPath => "connections.hint.known_hosts_path",
            FormField::Device => "connections.hint.device",
            FormField::BaudRate => "connections.hint.baud_rate",
            FormField::Encoding => "connections.hint.encoding",
            FormField::ShellProgram => "connections.hint.shell_program",
            FormField::ShellArgs => "connections.hint.shell_args",
            FormField::Cwd => "connections.hint.cwd",
            FormField::Env => "connections.hint.env",
            FormField::Distro => "connections.hint.distro",
            _ => "",
        }
    }
}

/// Tabs of the Tabby-style edit modal. Only tabs with real Dotterm fields
/// exist; unsupported Tabby tabs (ports, login scripts, colors, input) are
/// intentionally absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectionTab {
    General,
    Auth,
    Security,
    Environment,
    SerialParams,
    Connection,
}

impl ConnectionTab {
    pub const ALL: [ConnectionTab; 6] = [
        ConnectionTab::General,
        ConnectionTab::Auth,
        ConnectionTab::Security,
        ConnectionTab::Environment,
        ConnectionTab::SerialParams,
        ConnectionTab::Connection,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Auth => "auth",
            Self::Security => "security",
            Self::Environment => "environment",
            Self::SerialParams => "serial-params",
            Self::Connection => "connection",
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::General => "connections.tab.general",
            Self::Auth => "connections.tab.auth",
            Self::Security => "connections.tab.security",
            Self::Environment => "connections.tab.environment",
            Self::SerialParams => "connections.tab.serial_params",
            Self::Connection => "connections.tab.connection",
        }
    }
}

/// Fields pinned in the modal's left base-information column.
pub const BASE_FIELDS: &[FormField] = &[
    FormField::Id,
    FormField::Name,
    FormField::Tags,
    FormField::Icon,
    FormField::IconColor,
];

/// Ordered tabs shown for a connection type.
pub fn tabs_for_kind(kind: ConnectionKind) -> &'static [ConnectionTab] {
    match kind {
        ConnectionKind::Local => &[ConnectionTab::General],
        ConnectionKind::Ssh => &[
            ConnectionTab::General,
            ConnectionTab::Auth,
            ConnectionTab::Security,
        ],
        ConnectionKind::Wsl => &[ConnectionTab::General, ConnectionTab::Environment],
        ConnectionKind::Serial => &[ConnectionTab::General, ConnectionTab::SerialParams],
        ConnectionKind::Telnet => &[ConnectionTab::General, ConnectionTab::Connection],
    }
}

/// Right-panel fields rendered inside each tab for a connection type.
pub fn fields_for_tab(kind: ConnectionKind, tab: ConnectionTab) -> &'static [FormField] {
    use ConnectionTab::*;
    match (kind, tab) {
        (ConnectionKind::Ssh, General) => &[FormField::Host, FormField::Port, FormField::Username],
        (ConnectionKind::Ssh, Auth) => &[
            FormField::AuthMethod,
            FormField::PrivateKey,
            FormField::PassphraseSecret,
            FormField::PasswordSecret,
        ],
        (ConnectionKind::Ssh, Security) => {
            &[FormField::KnownHostsPolicy, FormField::KnownHostsPath]
        }
        (ConnectionKind::Local, General) => &[
            FormField::ShellPreset,
            FormField::ShellProgram,
            FormField::ShellArgs,
            FormField::Cwd,
            FormField::Env,
        ],
        (ConnectionKind::Wsl, General) => &[FormField::Distro, FormField::Username],
        (ConnectionKind::Wsl, Environment) => &[
            FormField::ShellPreset,
            FormField::ShellProgram,
            FormField::ShellArgs,
            FormField::Cwd,
            FormField::Env,
        ],
        (ConnectionKind::Serial, General) => &[FormField::Device],
        (ConnectionKind::Serial, SerialParams) => &[
            FormField::BaudRate,
            FormField::DataBits,
            FormField::Parity,
            FormField::StopBits,
            FormField::FlowControl,
            FormField::Encoding,
            FormField::LineEnding,
        ],
        (ConnectionKind::Telnet, General) => &[FormField::Host, FormField::Port],
        (ConnectionKind::Telnet, Connection) => &[FormField::Encoding],
        _ => &[],
    }
}

/// Every field valid for a connection type (base column + all right tabs).
pub fn fields_for_kind(kind: ConnectionKind) -> Vec<FormField> {
    let mut out = BASE_FIELDS.to_vec();
    for tab in tabs_for_kind(kind) {
        out.extend_from_slice(fields_for_tab(kind, *tab));
    }
    out
}

/// Tab that owns a field so validation can focus the right tab. Base-column
/// fields belong to `General`; fields not valid for `kind` return `None`.
pub fn tab_for_field(kind: ConnectionKind, field: FormField) -> Option<ConnectionTab> {
    if BASE_FIELDS.contains(&field) {
        return Some(ConnectionTab::General);
    }
    tabs_for_kind(kind)
        .iter()
        .copied()
        .find(|tab| fields_for_tab(kind, *tab).contains(&field))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormError {
    pub field: FormField,
    pub key: &'static str,
}

impl FormError {
    fn new(field: FormField, key: &'static str) -> Self {
        Self { field, key }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConnectionForm {
    pub kind: ConnectionKind,
    pub id: String,
    pub name: String,
    pub tags: String,
    pub icon: String,
    pub icon_color: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub auth_method: String,
    pub private_key: String,
    pub passphrase_secret: String,
    pub password_secret: String,
    pub known_hosts_policy: String,
    pub known_hosts_path: String,
    pub device: String,
    pub baud_rate: String,
    pub data_bits: String,
    pub parity: String,
    pub stop_bits: String,
    pub flow_control: String,
    pub encoding: String,
    pub line_ending: String,
    pub shell_preset: String,
    pub shell_program: String,
    pub shell_args: String,
    pub cwd: String,
    pub env: String,
    pub distro: String,
}

impl ConnectionForm {
    /// Form initialized from the self-documenting template for a new config.
    pub fn from_template(kind: ConnectionKind) -> Self {
        let template = new_connection_template("new-config", kind.as_str());
        let mut form = Self::from_yaml(kind, &template);
        form.id.clear();
        form
    }

    /// Read-only extraction of form fields from an existing Profile YAML.
    pub fn from_yaml(kind: ConnectionKind, yaml: &str) -> Self {
        let value = serde_yaml::from_str::<Value>(yaml).unwrap_or(Value::Null);
        let root_str = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        let conn = value.get("connection");
        let conn_str = |key: &str| {
            conn.and_then(|c| c.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let conn_u64 = |key: &str| {
            conn.and_then(|c| c.get(key))
                .and_then(Value::as_u64)
                .map(|v| v.to_string())
        };
        let shell = conn.and_then(|c| c.get("shell"));
        let shell_str = |key: &str| {
            shell
                .and_then(|s| s.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let shell_program = shell_str("program").unwrap_or_default();
        let shell_preset = shell_str("preset")
            .unwrap_or_else(|| {
                // An explicit program overrides the preset; do not inject a
                // default `preset: auto` into a program-based config on save.
                if shell_program.trim().is_empty() {
                    "auto".to_string()
                } else {
                    String::new()
                }
            });
        let shell_args = shell
            .and_then(|s| s.get("args"))
            .and_then(Value::as_sequence)
            .map(|seq| {
                seq.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let env = conn
            .and_then(|c| c.get("env"))
            .and_then(Value::as_mapping)
            .map(|map| {
                let mut entries: BTreeMap<String, String> = BTreeMap::new();
                for (k, v) in map {
                    let Some(k) = k.as_str() else { continue };
                    let v = match v {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => serde_yaml::to_string(other)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    };
                    entries.insert(k.to_string(), v);
                }
                entries
                    .into_iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let auth = conn.and_then(|c| c.get("auth"));
        let auth_str = |key: &str| {
            auth.and_then(|a| a.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let known_hosts = conn.and_then(|c| c.get("known_hosts"));
        let known_hosts_str = |key: &str| {
            known_hosts
                .and_then(|k| k.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let tags = value
            .get("tags")
            .and_then(Value::as_sequence)
            .map(|seq| {
                seq.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();

        let default_text = |val: Option<String>, fallback: &str| {
            val.filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| fallback.to_string())
        };

        Self {
            kind,
            id: root_str("id").unwrap_or_default(),
            name: root_str("name").unwrap_or_default(),
            tags,
            icon: root_str("icon").unwrap_or_default(),
            icon_color: root_str("icon_color").unwrap_or_default(),
            host: conn_str("host").unwrap_or_default(),
            port: conn_u64("port").unwrap_or_default(),
            username: conn_str("username").unwrap_or_default(),
            auth_method: default_text(auth_str("method"), "agent"),
            private_key: auth
                .and_then(|a| a.get("private_keys"))
                .and_then(Value::as_sequence)
                .and_then(|seq| seq.first())
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            passphrase_secret: auth_str("passphrase_secret").unwrap_or_default(),
            password_secret: auth_str("password_secret").unwrap_or_default(),
            known_hosts_policy: default_text(known_hosts_str("policy"), "accept-new"),
            known_hosts_path: known_hosts_str("path").unwrap_or_default(),
            device: conn_str("device").unwrap_or_default(),
            baud_rate: default_text(conn_u64("baud_rate"), "115200"),
            data_bits: default_text(conn_u64("data_bits"), "8"),
            parity: default_text(conn_str("parity"), "none"),
            stop_bits: default_text(conn_str("stop_bits"), "one"),
            flow_control: default_text(conn_str("flow_control"), "none"),
            encoding: default_text(conn_str("encoding"), "utf-8"),
            line_ending: default_text(conn_str("line_ending"), "auto"),
            shell_preset,
            shell_program,
            shell_args,
            cwd: conn_str("cwd").unwrap_or_default(),
            env,
            distro: conn_str("distro").unwrap_or_default(),
        }
    }

    /// Detect `connection.type` from raw YAML.
    pub fn detect_kind(yaml: &str) -> Option<ConnectionKind> {
        let value = serde_yaml::from_str::<Value>(yaml).ok()?;
        let ty = value
            .get("connection")
            .and_then(|c| c.get("type"))
            .and_then(Value::as_str)?;
        ConnectionKind::from_connection_type(ty)
    }

    pub fn field_text(&self, field: FormField) -> String {
        match field {
            FormField::Id => self.id.clone(),
            FormField::Name => self.name.clone(),
            FormField::Tags => self.tags.clone(),
            FormField::Icon => self.icon.clone(),
            FormField::IconColor => self.icon_color.clone(),
            FormField::Host => self.host.clone(),
            FormField::Port => self.port.clone(),
            FormField::Username => self.username.clone(),
            FormField::AuthMethod => self.auth_method.clone(),
            FormField::PrivateKey => self.private_key.clone(),
            FormField::PassphraseSecret => self.passphrase_secret.clone(),
            FormField::PasswordSecret => self.password_secret.clone(),
            FormField::KnownHostsPolicy => self.known_hosts_policy.clone(),
            FormField::KnownHostsPath => self.known_hosts_path.clone(),
            FormField::Device => self.device.clone(),
            FormField::BaudRate => self.baud_rate.clone(),
            FormField::DataBits => self.data_bits.clone(),
            FormField::Parity => self.parity.clone(),
            FormField::StopBits => self.stop_bits.clone(),
            FormField::FlowControl => self.flow_control.clone(),
            FormField::Encoding => self.encoding.clone(),
            FormField::LineEnding => self.line_ending.clone(),
            FormField::ShellPreset => self.shell_preset.clone(),
            FormField::ShellProgram => self.shell_program.clone(),
            FormField::ShellArgs => self.shell_args.clone(),
            FormField::Cwd => self.cwd.clone(),
            FormField::Env => self.env.clone(),
            FormField::Distro => self.distro.clone(),
        }
    }

    pub fn set_field_text(&mut self, field: FormField, value: String) {
        match field {
            FormField::Id => self.id = value,
            FormField::Name => self.name = value,
            FormField::Tags => self.tags = value,
            FormField::Icon => self.icon = value,
            FormField::IconColor => self.icon_color = value,
            FormField::Host => self.host = value,
            FormField::Port => self.port = value,
            FormField::Username => self.username = value,
            FormField::AuthMethod => self.auth_method = value,
            FormField::PrivateKey => self.private_key = value,
            FormField::PassphraseSecret => self.passphrase_secret = value,
            FormField::PasswordSecret => self.password_secret = value,
            FormField::KnownHostsPolicy => self.known_hosts_policy = value,
            FormField::KnownHostsPath => self.known_hosts_path = value,
            FormField::Device => self.device = value,
            FormField::BaudRate => self.baud_rate = value,
            FormField::DataBits => self.data_bits = value,
            FormField::Parity => self.parity = value,
            FormField::StopBits => self.stop_bits = value,
            FormField::FlowControl => self.flow_control = value,
            FormField::Encoding => self.encoding = value,
            FormField::LineEnding => self.line_ending = value,
            FormField::ShellPreset => self.shell_preset = value,
            FormField::ShellProgram => self.shell_program = value,
            FormField::ShellArgs => self.shell_args = value,
            FormField::Cwd => self.cwd = value,
            FormField::Env => self.env = value,
            FormField::Distro => self.distro = value,
        }
    }

    /// Effective endpoint used when auto-suggesting a new id.
    pub fn id_hint_endpoint(&self) -> &str {
        match self.kind {
            ConnectionKind::Ssh | ConnectionKind::Telnet => &self.host,
            ConnectionKind::Serial => &self.device,
            ConnectionKind::Wsl => &self.distro,
            ConnectionKind::Local => &self.shell_program,
        }
    }

    /// Field patches derived from the form (schema-valid fields only).
    pub fn patches(&self) -> Vec<FieldPatch> {
        let mut out = Vec::new();
        let name = self.name.trim();
        out.push(FieldPatch::scalar("name", name));
        for (path, raw) in [("icon", &self.icon), ("icon_color", &self.icon_color)] {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                out.push(FieldPatch::remove(path));
            } else {
                out.push(FieldPatch::scalar(path, trimmed));
            }
        }
        let tags = parse_tags(&self.tags);
        if tags.is_empty() {
            out.push(FieldPatch::remove("tags"));
        } else {
            out.push(FieldPatch::list("tags", tags));
        }

        match self.kind {
            ConnectionKind::Ssh => {
                out.push(FieldPatch::scalar("connection.host", self.host.trim()));
                push_optional_number(&mut out, "connection.port", &self.port);
                push_optional_scalar(&mut out, "connection.username", &self.username);
                let method = if self.auth_method.trim().is_empty() {
                    "agent"
                } else {
                    self.auth_method.trim()
                };
                out.push(FieldPatch::scalar("connection.auth.method", method));
                if self.private_key.trim().is_empty() {
                    out.push(FieldPatch::remove("connection.auth.private_keys"));
                } else {
                    out.push(FieldPatch::list(
                        "connection.auth.private_keys",
                        vec![self.private_key.trim().to_string()],
                    ));
                }
                if method == "private_key" {
                    push_optional_scalar(
                        &mut out,
                        "connection.auth.passphrase_secret",
                        &self.passphrase_secret,
                    );
                } else {
                    // Core rejects passphrase_secret for non-private-key auth.
                    out.push(FieldPatch::remove("connection.auth.passphrase_secret"));
                }
                push_optional_scalar(&mut out, "connection.auth.password_secret", &self.password_secret);
                push_optional_scalar(
                    &mut out,
                    "connection.known_hosts.policy",
                    &self.known_hosts_policy,
                );
                push_optional_scalar(&mut out, "connection.known_hosts.path", &self.known_hosts_path);
            }
            ConnectionKind::Serial => {
                out.push(FieldPatch::scalar("connection.device", self.device.trim()));
                let baud = self.effective_baud_rate();
                out.push(FieldPatch::number("connection.baud_rate", baud));
                push_optional_number(&mut out, "connection.data_bits", &self.data_bits);
                push_optional_scalar(&mut out, "connection.parity", &self.parity);
                push_optional_scalar(&mut out, "connection.stop_bits", &self.stop_bits);
                push_optional_scalar(&mut out, "connection.flow_control", &self.flow_control);
                push_optional_scalar(&mut out, "connection.encoding", &self.encoding);
                push_optional_scalar(&mut out, "connection.line_ending", &self.line_ending);
            }
            ConnectionKind::Telnet => {
                out.push(FieldPatch::scalar("connection.host", self.host.trim()));
                push_optional_number(&mut out, "connection.port", &self.port);
                push_optional_scalar(&mut out, "connection.encoding", &self.encoding);
            }
            ConnectionKind::Local => {
                self.push_shell_patches(&mut out);
                push_optional_scalar(&mut out, "connection.cwd", &self.cwd);
                push_env_patch(&mut out, &self.env);
            }
            ConnectionKind::Wsl => {
                push_optional_scalar(&mut out, "connection.distro", &self.distro);
                push_optional_scalar(&mut out, "connection.username", &self.username);
                self.push_shell_patches(&mut out);
                push_optional_scalar(&mut out, "connection.cwd", &self.cwd);
                push_env_patch(&mut out, &self.env);
            }
        }
        out
    }

    fn push_shell_patches(&self, out: &mut Vec<FieldPatch>) {
        push_optional_scalar(out, "connection.shell.preset", &self.shell_preset);
        push_optional_scalar(out, "connection.shell.program", &self.shell_program);
        let args = parse_args_lines(&self.shell_args);
        if args.is_empty() {
            out.push(FieldPatch::remove("connection.shell.args"));
        } else {
            out.push(FieldPatch::list("connection.shell.args", args));
        }
    }

    /// Empty baud rate falls back to 115200 because Core's schema requires
    /// `connection.baud_rate > 0`.
    pub fn effective_baud_rate(&self) -> String {
        let trimmed = self.baud_rate.trim();
        if trimmed.is_empty() {
            "115200".to_string()
        } else {
            trimmed.to_string()
        }
    }

    /// Generate a new config from the man-style template + field patches so
    /// comments survive creation.
    pub fn to_yaml_new(&self, id: &str) -> String {
        let template = new_connection_template(id, self.kind.as_str());
        let mut content = patch_yaml_fields(&template, &self.patches());
        // Ensure the id matches even if a template ever omitted it.
        if let Some(replaced) = replace_top_level_id(&content, id) {
            content = replaced;
        }
        content
    }

    /// Apply the form to an existing Profile document preserving comments.
    pub fn apply_to_existing(&self, existing: &str) -> String {
        patch_yaml_fields(existing, &self.patches())
    }

    /// Local form validation; Core remains the final schema validator.
    pub fn validate(&self) -> Result<(), FormError> {
        if self.name.trim().is_empty() {
            return Err(FormError::new(FormField::Name, "connections.error.name_required"));
        }
        let icon = self.icon.trim();
        if !icon.is_empty() && !is_valid_icon_name(icon) {
            return Err(FormError::new(FormField::Icon, "connections.error.icon_invalid"));
        }
        let color = self.icon_color.trim();
        if !color.is_empty() && !is_valid_hex_color(color) {
            return Err(FormError::new(FormField::IconColor, "connections.error.color_invalid"));
        }
        match self.kind {
            ConnectionKind::Ssh => self.validate_ssh(),
            ConnectionKind::Serial => self.validate_serial(),
            ConnectionKind::Telnet => self.validate_telnet(),
            ConnectionKind::Local => self.validate_local(),
            ConnectionKind::Wsl => self.validate_wsl(),
        }
    }

    fn validate_ssh(&self) -> Result<(), FormError> {
        if self.host.trim().is_empty() {
            return Err(FormError::new(FormField::Host, "connections.error.host_required"));
        }
        let port = self.port.trim();
        if !port.is_empty() && parse_port(port).is_none() {
            return Err(FormError::new(FormField::Port, "connections.error.port_invalid"));
        }
        let method = if self.auth_method.trim().is_empty() {
            "agent"
        } else {
            self.auth_method.trim()
        };
        if !AUTH_METHODS.contains(&method) {
            return Err(FormError::new(FormField::AuthMethod, "connections.error.auth_invalid"));
        }
        if method == "private_key" && self.private_key.trim().is_empty() {
            return Err(FormError::new(
                FormField::PrivateKey,
                "connections.error.private_key_required",
            ));
        }
        if method == "password" && self.password_secret.trim().is_empty() {
            return Err(FormError::new(
                FormField::PasswordSecret,
                "connections.error.password_secret_required",
            ));
        }
        for (field, raw) in [
            (FormField::PasswordSecret, &self.password_secret),
            (FormField::PassphraseSecret, &self.passphrase_secret),
        ] {
            let raw = raw.trim();
            if !raw.is_empty() && !is_valid_secret_ref(raw) {
                return Err(FormError::new(field, "connections.error.secret_invalid"));
            }
        }
        let policy = self.known_hosts_policy.trim();
        if !policy.is_empty() && !KNOWN_HOSTS_POLICIES.contains(&policy) {
            return Err(FormError::new(
                FormField::KnownHostsPolicy,
                "connections.error.known_hosts_policy_invalid",
            ));
        }
        Ok(())
    }

    fn validate_serial(&self) -> Result<(), FormError> {
        if self.device.trim().is_empty() {
            return Err(FormError::new(FormField::Device, "connections.error.device_required"));
        }
        let baud = self.baud_rate.trim();
        if !baud.is_empty() && !baud.parse::<u32>().is_ok_and(|v| v > 0) {
            return Err(FormError::new(FormField::BaudRate, "connections.error.baud_invalid"));
        }
        let bits = self.data_bits.trim();
        if !bits.is_empty() && !bits.parse::<u8>().is_ok_and(|v| (5..=8).contains(&v)) {
            return Err(FormError::new(FormField::DataBits, "connections.error.data_bits_invalid"));
        }
        for (field, raw, allowed, key) in [
            (FormField::Parity, &self.parity, PARITIES, "connections.error.parity_invalid"),
            (FormField::StopBits, &self.stop_bits, STOP_BITS, "connections.error.stop_bits_invalid"),
            (
                FormField::FlowControl,
                &self.flow_control,
                FLOW_CONTROLS,
                "connections.error.flow_control_invalid",
            ),
            (
                FormField::LineEnding,
                &self.line_ending,
                LINE_ENDINGS,
                "connections.error.line_ending_invalid",
            ),
        ] {
            let raw = raw.trim();
            if !raw.is_empty() && !allowed.contains(&raw) {
                return Err(FormError::new(field, key));
            }
        }
        let encoding = self.encoding.trim();
        if !encoding.is_empty() && !is_utf8_encoding(encoding) {
            return Err(FormError::new(FormField::Encoding, "connections.error.encoding_invalid"));
        }
        Ok(())
    }

    fn validate_telnet(&self) -> Result<(), FormError> {
        if self.host.trim().is_empty() {
            return Err(FormError::new(FormField::Host, "connections.error.host_required"));
        }
        let port = self.port.trim();
        if !port.is_empty() && parse_port(port).is_none() {
            return Err(FormError::new(FormField::Port, "connections.error.port_invalid"));
        }
        let encoding = self.encoding.trim();
        if !encoding.is_empty() && !is_utf8_encoding(encoding) {
            return Err(FormError::new(FormField::Encoding, "connections.error.encoding_invalid"));
        }
        Ok(())
    }

    fn validate_local(&self) -> Result<(), FormError> {
        let preset = self.shell_preset.trim();
        if !preset.is_empty() && !LOCAL_SHELL_PRESETS.contains(&preset) {
            return Err(FormError::new(
                FormField::ShellPreset,
                "connections.error.shell_preset_invalid",
            ));
        }
        if preset.is_empty() && self.shell_program.trim().is_empty() {
            return Err(FormError::new(FormField::ShellProgram, "connections.error.shell_required"));
        }
        parse_env_lines(&self.env)
            .map_err(|_| FormError::new(FormField::Env, "connections.error.env_invalid"))?;
        Ok(())
    }

    fn validate_wsl(&self) -> Result<(), FormError> {
        let preset = self.shell_preset.trim();
        if self.shell_program.trim().is_empty() && !preset.is_empty() && !WSL_SHELL_PRESETS.contains(&preset) {
            return Err(FormError::new(
                FormField::ShellPreset,
                "connections.error.shell_preset_invalid",
            ));
        }
        if self.shell_program.trim().is_empty()
            && (preset.is_empty() || preset == "auto")
            && !parse_args_lines(&self.shell_args).is_empty()
        {
            return Err(FormError::new(
                FormField::ShellArgs,
                "connections.error.shell_args_require_shell",
            ));
        }
        parse_env_lines(&self.env)
            .map_err(|_| FormError::new(FormField::Env, "connections.error.env_invalid"))?;
        Ok(())
    }
}

fn push_optional_scalar(out: &mut Vec<FieldPatch>, path: &'static str, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        out.push(FieldPatch::remove(path));
    } else {
        out.push(FieldPatch::scalar(path, trimmed));
    }
}

fn push_optional_number(out: &mut Vec<FieldPatch>, path: &'static str, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        out.push(FieldPatch::remove(path));
    } else {
        out.push(FieldPatch::number(path, trimmed));
    }
}

fn push_env_patch(out: &mut Vec<FieldPatch>, raw: &str) {
    // `patches()` cannot fail: invalid env is rejected by `validate()` before
    // saving, so an unparsable leftover simply maps to an empty removal.
    let entries = parse_env_lines(raw).unwrap_or_default();
    if entries.is_empty() {
        out.push(FieldPatch::remove("connection.env"));
    } else {
        out.push(FieldPatch::map("connection.env", entries));
    }
}

pub fn parse_tags(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', '，']) {
        let tag = part.trim();
        if !tag.is_empty() && !out.iter().any(|t| t == tag) {
            out.push(tag.to_string());
        }
    }
    out
}

/// One argument per line; blank lines are ignored.
pub fn parse_args_lines(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// One `KEY=VALUE` pair per line; blank lines and `#` comments are ignored.
pub fn parse_env_lines(raw: &str) -> Result<Vec<(String, String)>, ()> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            return Err(());
        };
        let key = key.trim();
        if key.is_empty()
            || key.chars().any(|c| c.is_whitespace() || c.is_control() || c == '=')
        {
            return Err(());
        }
        let value = value.trim().to_string();
        if out.iter().any(|(k, _)| k == key) {
            if let Some(entry) = out.iter_mut().find(|(k, _)| k == key) {
                entry.1 = value;
            }
        } else {
            out.push((key.to_string(), value));
        }
    }
    Ok(out)
}

pub fn is_valid_secret_ref(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("secret://") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 128
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
}

pub fn is_valid_hex_color(raw: &str) -> bool {
    let Some(hex) = raw.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn is_valid_icon_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    if let Some(name) = trimmed.strip_prefix("custom:") {
        return !name.is_empty()
            && name.len() <= 64
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    }
    let lower = trimmed.to_ascii_lowercase();
    SEMANTIC_ICONS.iter().any(|icon| *icon == lower)
}

fn parse_port(raw: &str) -> Option<u16> {
    raw.parse::<u16>().ok().filter(|p| *p > 0)
}

fn is_utf8_encoding(raw: &str) -> bool {
    let normalized: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .collect();
    normalized == "utf8"
}

