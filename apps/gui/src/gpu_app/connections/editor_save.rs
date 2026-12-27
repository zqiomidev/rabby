//! Connection modal field patching, validation and save dispatch.

use std::collections::{BTreeMap, HashSet};

use gpui::{
    Context,
};
use serde_yaml::Value as YamlValue;

use super::super::{GuiApp, Pending};
use crate::config_file_edit::{
    patch_yaml_fields,
    replace_top_level_id, suggest_connection_id, validate_profile_id_full, FieldPatch,
};
use crate::i18n::t;

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn ui_suggest_modal_name(&self, modal: &UiModal) -> String {
        match modal.kind {
            UiKind::Ssh => {
                let host = modal.host.trim();
                if host.is_empty() {
                    return "SSH".into();
                }
                let user = modal.username.trim();
                let port = modal.port.trim();
                match (user.is_empty(), port.is_empty(), port == "22") {
                    (false, false, false) => format!("{user}@{host}:{port}"),
                    (false, _, _) => format!("{user}@{host}"),
                    (true, false, false) => format!("{host}:{port}"),
                    _ => host.to_string(),
                }
            }
            UiKind::Serial => {
                let device = modal.device.trim();
                if device.is_empty() {
                    "Serial".into()
                } else {
                    device.to_string()
                }
            }
            UiKind::Telnet => {
                let host = modal.host.trim();
                if host.is_empty() {
                    "Telnet".into()
                } else {
                    host.to_string()
                }
            }
            UiKind::Wsl => {
                let distro = modal.wsl_distro.trim();
                if distro.is_empty() {
                    "WSL".into()
                } else {
                    format!("WSL / {distro}")
                }
            }
            UiKind::Local => {
                let program = if modal.local_argv_mode {
                    modal.local_program.trim()
                } else {
                    modal.local_command.split_whitespace().next().unwrap_or("")
                };
                if program.is_empty() {
                    "Local".into()
                } else {
                    program.to_string()
                }
            }
        }
    }

    pub(in crate::gpu_app) fn ui_modal_endpoint_hint(&self, modal: &UiModal) -> String {
        match modal.kind {
            UiKind::Ssh | UiKind::Telnet => modal.host.clone(),
            UiKind::Serial => modal.device.clone(),
            UiKind::Wsl => modal.wsl_distro.clone(),
            UiKind::Local => {
                if modal.local_argv_mode {
                    modal.local_program.clone()
                } else {
                    modal.local_command.clone()
                }
            }
        }
    }

    pub(in crate::gpu_app) fn ui_modal_patches(
        &self,
        modal: &UiModal,
    ) -> Result<Vec<FieldPatch>, String> {
        let connection_kind = ui_kind_to_connection(modal.kind);
        let prefix = if modal.defaults_mode {
            match &modal.defaults_target {
                DefaultsTarget::Global => format!("profiles.defaults.{}", modal.kind.id()),
                DefaultsTarget::Group(id) => {
                    format!("profiles.groups.{id}.defaults.{}", modal.kind.id())
                }
            }
        } else {
            String::new()
        };
        let path = |p: &str| -> String {
            if prefix.is_empty() {
                p.to_string()
            } else {
                format!("{prefix}.{p}")
            }
        };
        let push_scalar = |out: &mut Vec<FieldPatch>, field: &str, value: &str| {
            let field = path(field);
            if value.trim().is_empty() {
                out.push(FieldPatch::remove(field));
            } else {
                out.push(FieldPatch::scalar(field, value.trim()));
            }
        };
        let push_number = |out: &mut Vec<FieldPatch>, field: &str, value: &str| {
            let field = path(field);
            if value.trim().is_empty() {
                out.push(FieldPatch::remove(field));
            } else {
                out.push(FieldPatch::number(field, value.trim()));
            }
        };
        let mut out = Vec::new();
        let push_stream_fields = |out: &mut Vec<FieldPatch>, modal: &UiModal| {
            for (field, value) in [
                ("connection.input_mode", ui_input_mode_str(modal.input_mode)),
                (
                    "connection.input_newlines",
                    ui_newline_str(modal.input_newlines),
                ),
                (
                    "connection.output_mode",
                    ui_output_mode_str(modal.output_mode),
                ),
                (
                    "connection.output_newlines",
                    ui_newline_str(modal.output_newlines),
                ),
            ] {
                match value {
                    Some(value) => out.push(FieldPatch::scalar(path(field), value)),
                    None => out.push(FieldPatch::remove(path(field))),
                }
            }
        };
        if !modal.defaults_mode {
            if modal.name.trim().is_empty() {
                return Err(t("connections.error.name_required"));
            }
            out.push(FieldPatch::scalar("name", modal.name.trim()));
            if modal.group.trim().is_empty() {
                out.push(FieldPatch::remove("group"));
            } else {
                out.push(FieldPatch::scalar("group", modal.group.trim()));
            }
            if modal.icon.trim().is_empty() {
                out.push(FieldPatch::remove("icon"));
            } else if !crate::config_file_edit::is_valid_icon_name(modal.icon.trim()) {
                return Err(t("connections.error.icon_invalid"));
            } else {
                out.push(FieldPatch::scalar("icon", modal.icon.trim()));
            }
            if modal.color.trim().is_empty() {
                out.push(FieldPatch::remove("color"));
            } else if !crate::config_file_edit::is_valid_hex_color(modal.color.trim()) {
                return Err(t("connections.error.color_invalid"));
            } else {
                out.push(FieldPatch::scalar("color", modal.color.trim()));
            }
            out.push(FieldPatch::bool(
                "disable_dynamic_title",
                modal.disable_dynamic_title,
            ));
            out.push(FieldPatch::scalar(
                "behavior_on_session_end",
                ui_session_end_str(modal.session_end),
            ));
            if modal.connectable {
                out.push(FieldPatch::bool(
                    "clear_service_messages_on_connect",
                    modal.clear_terminal,
                ));
            }
        }
        if modal.theme.trim().is_empty() {
            out.push(FieldPatch::remove(path("appearance.theme")));
        } else {
            if !modal.defaults_mode && self.theme_registry.get(modal.theme.trim()).is_none() {
                return Err(t("connections.error.theme_invalid"));
            }
            out.push(FieldPatch::scalar(
                path("appearance.theme"),
                modal.theme.trim(),
            ));
        }
        match modal.kind {
            UiKind::Ssh => {
                let mode = modal.connection_mode;
                let host = modal.host.trim();
                if mode == UiConnMode::ProxyCommand {
                    let proxy = modal.proxy_command.trim();
                    if proxy.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.proxy_command_required"));
                    }
                    push_scalar(&mut out, "connection.proxy_command", proxy);
                } else {
                    if host.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.host_required"));
                    }
                    push_scalar(&mut out, "connection.host", host);
                    if !modal.port.trim().is_empty() {
                        let port: u16 = modal
                            .port
                            .trim()
                            .parse()
                            .ok()
                            .filter(|p| *p > 0)
                            .ok_or_else(|| t("connections.error.port_invalid"))?;
                        push_number(&mut out, "connection.port", &port.to_string());
                    } else {
                        push_number(&mut out, "connection.port", "");
                    }
                    out.push(FieldPatch::remove(path("connection.proxy_command")));
                }
                if mode == UiConnMode::Socks {
                    let proxy_host = modal.socks_host.trim();
                    if proxy_host.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.proxy_host_required"));
                    }
                    push_scalar(&mut out, "connection.socks_proxy_host", proxy_host);
                    let raw_port = if modal.socks_port.trim().is_empty() {
                        "5000"
                    } else {
                        modal.socks_port.trim()
                    };
                    let port: u16 = raw_port
                        .parse()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.proxy_port_invalid"))?;
                    out.push(FieldPatch::number(
                        path("connection.socks_proxy_port"),
                        port.to_string(),
                    ));
                } else {
                    out.push(FieldPatch::remove(path("connection.socks_proxy_host")));
                    out.push(FieldPatch::remove(path("connection.socks_proxy_port")));
                }
                if mode == UiConnMode::Http {
                    let proxy_host = modal.http_host.trim();
                    if proxy_host.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.proxy_host_required"));
                    }
                    push_scalar(&mut out, "connection.http_proxy_host", proxy_host);
                    let raw_port = if modal.http_port.trim().is_empty() {
                        "5000"
                    } else {
                        modal.http_port.trim()
                    };
                    let port: u16 = raw_port
                        .parse()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.proxy_port_invalid"))?;
                    out.push(FieldPatch::number(
                        path("connection.http_proxy_port"),
                        port.to_string(),
                    ));
                } else {
                    out.push(FieldPatch::remove(path("connection.http_proxy_host")));
                    out.push(FieldPatch::remove(path("connection.http_proxy_port")));
                }
                push_scalar(&mut out, "connection.username", &modal.username);
                // Auth: in defaults mode skip the untouched Auto default to avoid
                // forcing every profile to auto; explicit choices are saved.
                let auth_fields_touched = modal.auth != UiAuth::Auto
                    || !modal.private_keys.is_empty()
                    || !modal.password_secret.trim().is_empty();
                if !modal.defaults_mode || auth_fields_touched {
                    out.push(FieldPatch::scalar(
                        path("connection.auth.method"),
                        ui_auth_str(modal.auth),
                    ));
                    let keys: Vec<String> = modal
                        .private_keys
                        .iter()
                        .map(|k| k.trim().to_string())
                        .filter(|k| !k.is_empty())
                        .collect();
                    if modal.auth == UiAuth::Key && keys.is_empty() {
                        return Err(t("connections.error.private_key_required"));
                    }
                    if keys.is_empty() {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.private_key",
                        )));
                        out.push(FieldPatch::remove(path(
                            "connection.auth.private_keys",
                        )));
                    } else {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.private_key",
                        )));
                        out.push(FieldPatch::list(
                            path("connection.auth.private_keys"),
                            keys,
                        ));
                    }
                    if modal.auth == UiAuth::Key
                        && !modal.passphrase_secret.trim().is_empty()
                    {
                        out.push(FieldPatch::scalar(
                            path("connection.auth.passphrase_secret"),
                            modal.passphrase_secret.trim(),
                        ));
                    } else {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.passphrase_secret",
                        )));
                    }
                    let password_secret = modal.password_secret.trim();
                    if modal.auth == UiAuth::Password && password_secret.is_empty() {
                        return Err(t("connections.error.password_secret_required"));
                    }
                    if !password_secret.is_empty()
                        && !crate::config_file_edit::is_valid_secret_ref(password_secret)
                    {
                        return Err(t("connections.error.secret_invalid"));
                    }
                    if password_secret.is_empty() {
                        out.push(FieldPatch::remove(path(
                            "connection.auth.password_secret",
                        )));
                    } else {
                        out.push(FieldPatch::scalar(
                            path("connection.auth.password_secret"),
                            password_secret,
                        ));
                    }
                }
                if modal.connection_mode == UiConnMode::JumpHost {
                    let jump = modal.jump_host_id.trim();
                    if jump.is_empty() && !modal.defaults_mode {
                        return Err(t("connections.error.host_required"));
                    }
                    if jump.is_empty() {
                        out.push(FieldPatch::remove(path("connection.jump_hosts")));
                    } else {
                        let mut item = serde_yaml::Mapping::new();
                        item.insert("id".into(), YamlValue::String(jump.to_string()));
                        out.push(FieldPatch::yaml(
                            path("connection.jump_hosts"),
                            YamlValue::Sequence(vec![YamlValue::Mapping(item)]),
                        ));
                    }
                } else {
                    out.push(FieldPatch::remove(path("connection.jump_hosts")));
                }
                // Port forwards
                let mut local = Vec::new();
                let mut remote = Vec::new();
                let mut dynamic = Vec::new();
                for fwd in &modal.forwards {
                    let host = fwd.host.trim();
                    let port = fwd.port.trim();
                    if host.is_empty() || port.is_empty() {
                        return Err(t("connections.error.forward_invalid"));
                    }
                    port.parse::<u16>()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.forward_invalid"))?;
                    let mut m = serde_yaml::Mapping::new();
                    m.insert(
                        "bind".into(),
                        YamlValue::String(format_host_port(host, port)),
                    );
                    if !fwd.description.trim().is_empty() {
                        m.insert(
                            "description".into(),
                            YamlValue::String(fwd.description.trim().to_string()),
                        );
                    }
                    match fwd.kind {
                        UiForwardType::Local | UiForwardType::Remote => {
                            let th = fwd.target_host.trim();
                            let tp = fwd.target_port.trim();
                            if th.is_empty() || tp.is_empty() {
                                return Err(t("connections.error.forward_invalid"));
                            }
                            tp.parse::<u16>()
                                .ok()
                                .filter(|p| *p > 0)
                                .ok_or_else(|| t("connections.error.forward_invalid"))?;
                            m.insert(
                                "destination".into(),
                                YamlValue::String(format_host_port(th, tp)),
                            );
                            if fwd.kind == UiForwardType::Local {
                                local.push(YamlValue::Mapping(m));
                            } else {
                                remote.push(YamlValue::Mapping(m));
                            }
                        }
                        UiForwardType::Dynamic => dynamic.push(YamlValue::Mapping(m)),
                    }
                }
                if local.is_empty() && remote.is_empty() && dynamic.is_empty() {
                    out.push(FieldPatch::remove(path("connection.forwards")));
                } else {
                    let mut fwds = serde_yaml::Mapping::new();
                    if !local.is_empty() {
                        fwds.insert("local".into(), YamlValue::Sequence(local));
                    }
                    if !remote.is_empty() {
                        fwds.insert("remote".into(), YamlValue::Sequence(remote));
                    }
                    if !dynamic.is_empty() {
                        fwds.insert("dynamic".into(), YamlValue::Sequence(dynamic));
                    }
                    out.push(FieldPatch::yaml(
                        path("connection.forwards"),
                        YamlValue::Mapping(fwds),
                    ));
                }
                push_scalar(&mut out, "connection.term", &modal.term);
                let interval_ms: Option<u64> = if modal.keepalive_interval.trim().is_empty() {
                    None
                } else {
                    Some(
                        modal
                            .keepalive_interval
                            .trim()
                            .parse::<u64>()
                            .ok()
                            .filter(|v| *v > 0)
                            .ok_or_else(|| t("connections.error.port_invalid"))?,
                    )
                };
                let count: Option<u32> = if modal.keepalive_count.trim().is_empty() {
                    None
                } else {
                    Some(
                        modal
                            .keepalive_count
                            .trim()
                            .parse::<u32>()
                            .ok()
                            .filter(|v| *v > 0)
                            .ok_or_else(|| t("connections.error.port_invalid"))?,
                    )
                };
                if interval_ms.is_none() && count.is_none() {
                    out.push(FieldPatch::remove(path("connection.keepalive")));
                } else {
                    if let Some(ms) = interval_ms {
                        let seconds = ((ms + 999) / 1000).max(1);
                        out.push(FieldPatch::number(
                            path("connection.keepalive.interval_seconds"),
                            seconds.to_string(),
                        ));
                    } else {
                        out.push(FieldPatch::remove(path(
                            "connection.keepalive.interval_seconds",
                        )));
                    }
                    if let Some(count) = count {
                        out.push(FieldPatch::number(
                            path("connection.keepalive.count"),
                            count.to_string(),
                        ));
                    } else {
                        out.push(FieldPatch::remove(path("connection.keepalive.count")));
                    }
                }
                if modal.ready_timeout.trim().is_empty() {
                    out.push(FieldPatch::remove(path("connection.connect_timeout_seconds")));
                } else {
                    let ms: u64 = modal
                        .ready_timeout
                        .trim()
                        .parse()
                        .ok()
                        .filter(|v| *v > 0)
                        .ok_or_else(|| t("connections.error.port_invalid"))?;
                    let seconds = ((ms + 999) / 1000).max(1);
                    out.push(FieldPatch::number(
                        path("connection.connect_timeout_seconds"),
                        seconds.to_string(),
                    ));
                }
                for (field, value) in [
                    ("connection.x11", modal.x11),
                    ("connection.agent_forward", modal.agent_forward),
                    ("connection.skip_banner", modal.skip_banner),
                    ("connection.reuse_session", modal.reuse_session),
                    ("connection.remember_cwd", modal.remember_cwd),
                ] {
                    out.push(FieldPatch::bool(path(field), value));
                }
                if modal.checked_algs == default_checked_algs() {
                    out.push(FieldPatch::remove(path("connection.algorithms")));
                } else {
                    let mut alg_map = serde_yaml::Mapping::new();
                    for (key, all) in [
                        ("ciphers", CIPHERS),
                        ("kex", KEX_ALGS),
                        ("hmac", HMAC_ALGS),
                        ("host_keys", HOSTKEY_ALGS),
                        ("compression", COMPRESSION_ALGS),
                    ] {
                        let selected: Vec<YamlValue> = all
                            .iter()
                            .filter(|alg| modal.checked_algs.contains(**alg))
                            .map(|alg| YamlValue::String((*alg).to_string()))
                            .collect();
                        alg_map.insert(key.into(), YamlValue::Sequence(selected));
                    }
                    out.push(FieldPatch::yaml(
                        path("connection.algorithms"),
                        YamlValue::Mapping(alg_map),
                    ));
                }
            }
            UiKind::Serial => {
                let device = modal.device.trim();
                if device.is_empty() && !modal.defaults_mode {
                    return Err(t("connections.error.device_required"));
                }
                push_scalar(&mut out, "connection.device", device);
                let baud_raw = if modal.baud.trim().is_empty() {
                    "115200"
                } else {
                    modal.baud.trim()
                };
                let baud: u32 = baud_raw
                    .parse()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or_else(|| t("connections.error.baud_invalid"))?;
                out.push(FieldPatch::number(path("connection.baud_rate"), baud.to_string()));
                let data_bits_raw = modal.data_bits.trim();
                if data_bits_raw.is_empty() {
                    out.push(FieldPatch::remove(path("connection.data_bits")));
                } else {
                    let bits: u8 = data_bits_raw
                        .parse()
                        .ok()
                        .filter(|v| (5..=8).contains(v))
                        .ok_or_else(|| t("connections.error.data_bits_invalid"))?;
                    out.push(FieldPatch::number(
                        path("connection.data_bits"),
                        bits.to_string(),
                    ));
                }
                let stop_bits = match modal.stop_bits.trim().to_ascii_lowercase().as_str() {
                    "" => None,
                    "one" | "1" => Some("one"),
                    "two" | "2" => Some("two"),
                    _ => return Err(t("connections.error.stop_bits_invalid")),
                };
                if let Some(stop_bits) = stop_bits {
                    out.push(FieldPatch::scalar(path("connection.stop_bits"), stop_bits));
                } else {
                    out.push(FieldPatch::remove(path("connection.stop_bits")));
                }
                let parity = ui_parity_str(modal.parity);
                out.push(FieldPatch::scalar(path("connection.parity"), parity));
                out.push(FieldPatch::scalar(
                    path("connection.flow_control"),
                    ui_flow_control_value(modal.rtscts, modal.xon),
                ));
                out.push(FieldPatch::bool(
                    path("connection.slow_send"),
                    modal.slow_feed,
                ));
                out.push(FieldPatch::bool(path("connection.xoff"), modal.xoff));
                out.push(FieldPatch::bool(path("connection.xany"), modal.xany));
                push_stream_fields(&mut out, modal);
            }
            UiKind::Local => {
                let (program, args) = if modal.local_argv_mode {
                    (
                        modal.local_program.trim().to_string(),
                        modal
                            .local_args
                            .iter()
                            .map(|a| a.trim().to_string())
                            .filter(|a| !a.is_empty())
                            .collect::<Vec<_>>(),
                    )
                } else {
                    let tokens = split_command_line(modal.local_command.trim());
                    if tokens.is_empty() {
                        (String::new(), Vec::new())
                    } else {
                        (tokens[0].clone(), tokens[1..].to_vec())
                    }
                };
                if program.is_empty() {
                    if modal.local_preset.trim().is_empty() {
                        out.push(FieldPatch::remove(path("connection.shell.program")));
                        out.push(FieldPatch::remove(path("connection.shell.args")));
                    } else if modal.defaults_mode {
                        out.push(FieldPatch::scalar(
                            path("connection.shell.preset"),
                            modal.local_preset.trim(),
                        ));
                    }
                    // Editing a preset-only profile without entering a command
                    // keeps the existing shell.preset and args untouched.
                } else {
                    out.push(FieldPatch::scalar(path("connection.shell.program"), &program));
                    out.push(FieldPatch::remove(path("connection.shell.preset")));
                    if args.is_empty() {
                        out.push(FieldPatch::remove(path("connection.shell.args")));
                    } else {
                        out.push(FieldPatch::list(path("connection.shell.args"), args));
                    }
                }
                push_scalar(&mut out, "connection.cwd", &modal.cwd);
                let env: BTreeMap<String, String> = modal
                    .env
                    .iter()
                    .filter(|(k, _)| !k.trim().is_empty())
                    .map(|(k, v)| (k.trim().to_string(), v.clone()))
                    .collect();
                if env.is_empty() {
                    out.push(FieldPatch::remove(path("connection.env")));
                } else {
                    out.push(FieldPatch::map(
                        path("connection.env"),
                        env.into_iter().collect(),
                    ));
                }
                out.push(FieldPatch::bool(
                    path("connection.run_as_administrator"),
                    modal.run_as_admin,
                ));
            }
            UiKind::Telnet => {
                let host = modal.host.trim();
                if host.is_empty() && !modal.defaults_mode {
                    return Err(t("connections.error.host_required"));
                }
                push_scalar(&mut out, "connection.host", host);
                if !modal.port.trim().is_empty() {
                    let port: u16 = modal
                        .port
                        .trim()
                        .parse()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or_else(|| t("connections.error.port_invalid"))?;
                    push_number(&mut out, "connection.port", &port.to_string());
                } else {
                    push_number(&mut out, "connection.port", "");
                }
                push_stream_fields(&mut out, modal);
            }
            UiKind::Wsl => {
                push_scalar(&mut out, "connection.distro", &modal.wsl_distro);
                push_scalar(&mut out, "connection.username", &modal.wsl_user);
                push_scalar(&mut out, "connection.shell.preset", &modal.wsl_shell);
                push_scalar(&mut out, "connection.shell.program", &modal.wsl_program);
                let args = split_command_line(modal.wsl_args.trim());
                if args.is_empty() {
                    out.push(FieldPatch::remove(path("connection.shell.args")));
                } else {
                    out.push(FieldPatch::list(path("connection.shell.args"), args));
                }
                push_scalar(&mut out, "connection.cwd", &modal.cwd);
                let env: BTreeMap<String, String> = modal
                    .env
                    .iter()
                    .filter(|(k, _)| !k.trim().is_empty())
                    .map(|(k, v)| (k.trim().to_string(), v.clone()))
                    .collect();
                if env.is_empty() {
                    out.push(FieldPatch::remove(path("connection.env")));
                } else {
                    out.push(FieldPatch::map(
                        path("connection.env"),
                        env.into_iter().collect(),
                    ));
                }
            }
        }
        if matches!(modal.kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet) {
            let scripts: Vec<YamlValue> = modal
                .scripts
                .iter()
                .filter(|script| !script.expect.is_empty() || !script.send.is_empty())
                .map(|script| {
                    let mut item = serde_yaml::Mapping::new();
                    item.insert("expect".into(), YamlValue::String(script.expect.clone()));
                    item.insert("send".into(), YamlValue::String(script.send.clone()));
                    if script.is_regex {
                        item.insert("is_regex".into(), YamlValue::Bool(true));
                    }
                    if script.optional {
                        item.insert("optional".into(), YamlValue::Bool(true));
                    }
                    YamlValue::Mapping(item)
                })
                .collect();
            if scripts.is_empty() {
                out.push(FieldPatch::remove(path("connection.scripts")));
            } else {
                out.push(FieldPatch::yaml(
                    path("connection.scripts"),
                    YamlValue::Sequence(scripts),
                ));
            }
            if modal.backspace == UiBackspace::PassThrough {
                out.push(FieldPatch::remove(path("connection.input")));
            } else {
                let mut input_map = serde_yaml::Mapping::new();
                input_map.insert(
                    "backspace".into(),
                    YamlValue::String(ui_backspace_str(modal.backspace).to_string()),
                );
                out.push(FieldPatch::yaml(
                    path("connection.input"),
                    YamlValue::Mapping(input_map),
                ));
            }
        }
        let _ = connection_kind;
        Ok(out)
    }

    pub(in crate::gpu_app) fn ui_save_modal(&mut self, cx: &mut Context<Self>) {
        if self.connections_ui.modal.as_ref().is_none_or(|m| m.busy) {
            return;
        }
        self.ui_collect_inputs_into_modal(cx);
        let Some(mut modal) = self.connections_ui.modal.clone() else {
            return;
        };
        if modal.defaults_mode {
            let patches = match self.ui_modal_patches(&modal) {
                Ok(p) => p,
                Err(message) => {
                    if let Some(m) = self.connections_ui.modal.as_mut() {
                        m.error = Some(message);
                    }
                    cx.notify();
                    return;
                }
            };
            self.connections_ui.modal = None;
            self.connections_ui.dropdown = None;
            self.ui_patch_global(cx, patches, true);
            cx.notify();
            return;
        }
        if modal.name.trim().is_empty() {
            if modal.is_new {
                modal.name = self.ui_suggest_modal_name(&modal);
            }
            if modal.name.trim().is_empty() {
                if let Some(m) = self.connections_ui.modal.as_mut() {
                    m.error = Some(t("connections.error.name_required"));
                }
                cx.notify();
                return;
            }
        }
        let patches = match self.ui_modal_patches(&modal) {
            Ok(p) => p,
            Err(message) => {
                if let Some(m) = self.connections_ui.modal.as_mut() {
                    m.error = Some(message);
                }
                cx.notify();
                return;
            }
        };
        let offline = !matches!(
            self.connection,
            crate::ipc_client::ConnectionStatus::Online { .. }
        );
        if offline {
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.error = Some(t("connections.error.core_offline"));
            }
            cx.notify();
            return;
        }
        if modal.is_new {
            let existing: HashSet<String> = self
                .profile_summaries
                .iter()
                .map(|p| p.id.clone())
                .collect();
            let id = if validate_profile_id_full(modal.profile_id.trim()) {
                modal.profile_id.trim().to_string()
            } else {
                suggest_connection_id(
                    ui_kind_to_connection(modal.kind),
                    modal.name.trim(),
                    self.ui_modal_endpoint_hint(&modal).as_str(),
                    &existing,
                )
            };
            if existing.contains(&id) {
                if let Some(m) = self.connections_ui.modal.as_mut() {
                    m.error = Some(t("connections.error.already_exists"));
                }
                cx.notify();
                return;
            }
            let mut content = if modal.original_content.trim().is_empty() {
                crate::profile_templates::new_connection_template(
                    &id,
                    ui_kind_to_connection(modal.kind).as_str(),
                )
            } else {
                replace_top_level_id(&modal.original_content, &id)
                    .unwrap_or_else(|| modal.original_content.clone())
            };
            content = patch_yaml_fields(&content, &patches);
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.profile_id = id.clone();
                m.busy = true;
                m.error = None;
            }
            let rid = self.ipc.profile_create(&id, &content);
            self.track(rid, Pending::ConnectionsCreate { id, duplicate: false });
            cx.notify();
        } else {
            let content = patch_yaml_fields(&modal.original_content, &patches);
            if content == modal.original_content {
                self.connections_ui.modal = None;
                self.connections_ui.dropdown = None;
                cx.notify();
                return;
            }
            let id = modal.profile_id.clone();
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.busy = true;
                m.error = None;
            }
            let rid = self.ipc.profile_save(&id, modal.revision, &content);
            self.track(rid, Pending::ConnectionsSave { id });
            cx.notify();
        }
    }
}
