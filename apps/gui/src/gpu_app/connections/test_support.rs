//! Headless test probes for the connections UI (`gpu-test` feature).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use dotterm_theme::{Color, MetricsKey, ResolvedTheme};
use gpui::{
    anchored, deferred, div, point, px, Anchor, AnyElement, Bounds, ClickEvent,
    Context, Entity, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement, PathPromptOptions, Pixels, Rgba, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState};
use gpui_kit::TestSupportExt as _;
use serde_yaml::Value as YamlValue;

use super::super::icons::ui_icon_inline;
use super::super::profile_icons::{badge as shell_badge, kind_for, ShellIconKind};
use super::super::widgets::*;
use super::super::util::{rp, to_gpui, Palette};
use super::super::{GuiApp, Pending};
use crate::config_file_edit::{
    connection_kind_from_meta, describe_connection, patch_yaml_fields, profile_origin,
    replace_top_level_id, suggest_connection_id, validate_profile_id_full, ConnectionKind,
    ConnectionOrigin, FieldPatch,
};
use crate::i18n::{t, t_args};
use crate::profile_parse::parse_global_profiles_ui;

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn test_connections_picker_open(&self) -> bool {
        self.connections_ui.picker_open
    }

    pub(in crate::gpu_app) fn test_connections_new_menu_open(&self) -> bool {
        self.connections_ui.new_menu_open
    }

    pub(in crate::gpu_app) fn test_connections_dropdown(&self) -> Option<String> {
        self.connections_ui.dropdown.map(|d| format!("{d:?}"))
    }

    pub(in crate::gpu_app) fn test_connections_filter(&self) -> &str {
        &self.connections_ui.filter
    }

    pub(in crate::gpu_app) fn test_connections_advanced_recent_error(&self) -> Option<String> {
        self.connections_ui.advanced_recent_error.clone()
    }

    pub(in crate::gpu_app) fn test_connections_picker_profile_ids(&self) -> Vec<String> {
        self.ui_picker_entries()
            .into_iter()
            .filter_map(|entry| entry.profile_id)
            .collect()
    }

    pub(in crate::gpu_app) fn test_connections_default_profile_option_ids(&self) -> (Vec<String>, Vec<String>) {
        let custom = self
            .profile_summaries
            .iter()
            .filter(|s| !s.auto && !super::super::is_platform_duplicate_bash(&s.id))
            .map(|s| s.id.clone())
            .collect();
        let builtin = self
            .profile_summaries
            .iter()
            .filter(|s| s.auto && !super::super::is_platform_duplicate_bash(&s.id))
            .map(|s| s.id.clone())
            .collect();
        (custom, builtin)
    }

    pub(in crate::gpu_app) fn test_connections_picker_query(&self) -> &str {
        &self.connections_ui.picker_query
    }

    pub(in crate::gpu_app) fn test_connections_modal_present(&self) -> bool {
        self.connections_ui.modal.is_some()
    }

    pub(in crate::gpu_app) fn test_connections_modal_kind(&self) -> Option<&'static str> {
        self.connections_ui.modal.as_ref().map(|m| m.kind.id())
    }

    pub(in crate::gpu_app) fn test_connections_modal_tab(&self) -> Option<&'static str> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.current_tab().id())
    }

    pub(in crate::gpu_app) fn test_connections_modal_defaults_mode(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.defaults_mode)
    }

    pub(in crate::gpu_app) fn test_connections_modal_error(&self) -> Option<String> {
        self.connections_ui
            .modal
            .as_ref()
            .and_then(|m| m.error.clone())
    }

    pub(in crate::gpu_app) fn test_connections_modal_password_editor(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.password_editor_open)
    }

    pub(in crate::gpu_app) fn test_connections_modal_has_saved_password(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.has_saved_password)
    }

    pub(in crate::gpu_app) fn test_connections_modal_auth(&self) -> Option<&'static str> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| ui_auth_str(m.auth))
    }

    pub(in crate::gpu_app) fn test_connections_modal_session_end(&self) -> Option<&'static str> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| ui_session_end_str(m.session_end))
    }

    pub(in crate::gpu_app) fn test_connections_modal_connection_mode(&self) -> Option<&'static str> {
        self.connections_ui.modal.as_ref().map(|m| match m.connection_mode {
            UiConnMode::Direct => "direct",
            UiConnMode::JumpHost => "jump_host",
            UiConnMode::ProxyCommand => "proxy_command",
            UiConnMode::Socks => "socks",
            UiConnMode::Http => "http",
        })
    }

    pub(in crate::gpu_app) fn test_connections_modal_forwards(&self) -> Vec<(String, String, String, String)> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| {
                m.forwards
                    .iter()
                    .map(|f| {
                        let kind = match f.kind {
                            UiForwardType::Local => "local",
                            UiForwardType::Remote => "remote",
                            UiForwardType::Dynamic => "dynamic",
                        };
                        (
                            kind.to_string(),
                            f.host.clone(),
                            f.port.clone(),
                            format!("{}:{}", f.target_host, f.target_port),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(in crate::gpu_app) fn test_connections_modal_scripts(&self) -> Vec<(String, String, bool, bool)> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| {
                m.scripts
                    .iter()
                    .map(|s| (s.expect.clone(), s.send.clone(), s.is_regex, s.optional))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(in crate::gpu_app) fn test_connections_modal_private_keys(&self) -> Vec<String> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.private_keys.clone())
            .unwrap_or_default()
    }

    pub(in crate::gpu_app) fn test_connections_modal_env(&self) -> Vec<(String, String)> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.env.clone())
            .unwrap_or_default()
    }

    pub(in crate::gpu_app) fn test_connections_modal_local_argv_mode(&self) -> bool {
        self.connections_ui
            .modal
            .as_ref()
            .is_some_and(|m| m.local_argv_mode)
    }

    pub(in crate::gpu_app) fn test_connections_modal_clear_terminal(&self) -> Option<bool> {
        self.connections_ui.modal.as_ref().map(|m| m.clear_terminal)
    }

    pub(in crate::gpu_app) fn test_connections_modal_disable_dynamic_title(&self) -> Option<bool> {
        self.connections_ui
            .modal
            .as_ref()
            .map(|m| m.disable_dynamic_title)
    }

    pub(in crate::gpu_app) fn test_connections_modal_field(&self, key: &str) -> Option<String> {
        let modal = self.connections_ui.modal.as_ref()?;
        match key {
            "name" => Some(modal.name.clone()),
            "group" => Some(modal.group.clone()),
            "icon" => Some(modal.icon.clone()),
            "color" => Some(modal.color.clone()),
            "host" => Some(modal.host.clone()),
            "port" => Some(modal.port.clone()),
            "username" => Some(modal.username.clone()),
            "jump_host_id" => Some(modal.jump_host_id.clone()),
            "term" => Some(modal.term.clone()),
            "keepalive_interval" => Some(modal.keepalive_interval.clone()),
            "keepalive_count" => Some(modal.keepalive_count.clone()),
            "ready_timeout" => Some(modal.ready_timeout.clone()),
            "device" => Some(modal.device.clone()),
            "baud" => Some(modal.baud.clone()),
            "data_bits" => Some(modal.data_bits.clone()),
            "stop_bits" => Some(modal.stop_bits.clone()),
            "local_command" => Some(modal.local_command.clone()),
            "local_program" => Some(modal.local_program.clone()),
            "cwd" => Some(modal.cwd.clone()),
            "wsl_distro" => Some(modal.wsl_distro.clone()),
            "wsl_user" => Some(modal.wsl_user.clone()),
            "wsl_shell" => Some(modal.wsl_shell.clone()),
            "wsl_program" => Some(modal.wsl_program.clone()),
            "wsl_args" => Some(modal.wsl_args.clone()),
            "password_secret" => Some(modal.password_secret.clone()),
            "passphrase_secret" => Some(modal.passphrase_secret.clone()),
            "parity" => Some(ui_parity_str(modal.parity).to_string()),
            "flow_control" => Some(ui_flow_control_value(modal.rtscts, modal.xon).to_string()),
            "slow_send" => Some(modal.slow_feed.to_string()),
            "proxy_command" => Some(modal.proxy_command.clone()),
            "socks_host" => Some(modal.socks_host.clone()),
            "socks_port" => Some(modal.socks_port.clone()),
            "http_host" => Some(modal.http_host.clone()),
            "http_port" => Some(modal.http_port.clone()),
            "theme" => Some(modal.theme.clone()),
            "input_mode" => Some(match modal.input_mode {
                UiInputMode::Normal => "normal",
                UiInputMode::LocalEcho => "local-echo",
                UiInputMode::Readline => "readline",
                UiInputMode::Hex => "readline-hex",
            }
            .to_string()),
            "output_mode" => Some(match modal.output_mode {
                UiOutputMode::Normal => "normal",
                UiOutputMode::Hex => "hex",
            }
            .to_string()),
            "input_newlines" => Some(
                ui_newline_str(modal.input_newlines)
                    .unwrap_or("keep")
                    .to_string(),
            ),
            "output_newlines" => Some(
                ui_newline_str(modal.output_newlines)
                    .unwrap_or("keep")
                    .to_string(),
            ),
            "backspace" => Some(ui_backspace_str(modal.backspace).to_string()),
            "x11" => Some(modal.x11.to_string()),
            "agent_forward" => Some(modal.agent_forward.to_string()),
            "skip_banner" => Some(modal.skip_banner.to_string()),
            "reuse_session" => Some(modal.reuse_session.to_string()),
            "remember_cwd" => Some(modal.remember_cwd.to_string()),
            "xoff" => Some(modal.xoff.to_string()),
            "xany" => Some(modal.xany.to_string()),
            "run_as_admin" => Some(modal.run_as_admin.to_string()),
            "scripts" => Some(format!(
                "{}:{}:{}:{}",
                modal.scripts.len(),
                modal
                    .scripts
                    .iter()
                    .map(|s| format!(
                        "{}|{}|{}|{}",
                        s.expect, s.send, s.is_regex, s.optional
                    ))
                    .collect::<Vec<_>>()
                    .join(";"),
                modal
                    .scripts
                    .iter()
                    .map(|s| s.expect.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
                modal
                    .scripts
                    .iter()
                    .map(|s| s.send.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            )),
            _ => None,
        }
    }

    pub(in crate::gpu_app) fn test_connections_input_value(&self, key: &str, app: &gpui::App) -> Option<String> {
        self.connections_ui
            .inputs
            .get(key)
            .map(|entity| entity.read(app).value().to_string())
    }

    pub(in crate::gpu_app) fn test_connections_group_modal(&self) -> Option<(String, String, String, String, bool)> {
        self.connections_ui.group_modal.as_ref().map(|g| {
            (
                g.name.clone(),
                g.parent.clone(),
                g.icon.clone(),
                g.color.clone(),
                g.is_new,
            )
        })
    }

    pub(in crate::gpu_app) fn test_connections_delete_profile(&self) -> Option<(String, String)> {
        self.connections_ui
            .delete_profile
            .as_ref()
            .map(|d| (d.id.clone(), d.name.clone()))
    }

    pub(in crate::gpu_app) fn test_connections_delete_group(&self) -> Option<(String, String, bool)> {
        self.connections_ui
            .delete_group
            .as_ref()
            .map(|d| (d.id.clone(), d.name.clone(), d.has_profiles))
    }
}

