//! Editable modal input specs, InputState bridge and add-forward/password actions.

use std::collections::HashSet;

use gpui::{
    AnyElement, AppContext as _,
    Context, Entity, SharedString, Window,
};
use gpui_kit::base::input::{InputEvent as BaseInputEvent, InputState};

use super::super::widgets::*;
use super::super::util::Palette;
use super::super::GuiApp;
use crate::config_file_edit::{
    patch_yaml_fields, suggest_connection_id, FieldPatch,
};
use crate::i18n::t;
use crate::profile_parse::parse_global_profiles_ui;

use super::*;

pub(in crate::gpu_app) fn ui_modal_field_mut<'a>(modal: &'a mut UiModal, key: &str) -> Option<&'a mut String> {
    match key {
        "modal.name" => Some(&mut modal.name),
        "modal.icon" => Some(&mut modal.icon),
        "modal.color" => Some(&mut modal.color),
        "modal.host" => Some(&mut modal.host),
        "modal.port" => Some(&mut modal.port),
        "modal.username" => Some(&mut modal.username),
        "modal.proxy_command" => Some(&mut modal.proxy_command),
        "modal.socks_host" => Some(&mut modal.socks_host),
        "modal.socks_port" => Some(&mut modal.socks_port),
        "modal.http_host" => Some(&mut modal.http_host),
        "modal.http_port" => Some(&mut modal.http_port),
        "modal.term" => Some(&mut modal.term),
        "modal.keepalive_interval" => Some(&mut modal.keepalive_interval),
        "modal.keepalive_count" => Some(&mut modal.keepalive_count),
        "modal.ready_timeout" => Some(&mut modal.ready_timeout),
        "modal.device" => Some(&mut modal.device),
        "modal.baud" => Some(&mut modal.baud),
        "modal.data_bits" => Some(&mut modal.data_bits),
        "modal.stop_bits" => Some(&mut modal.stop_bits),
        "modal.local_command" => Some(&mut modal.local_command),
        "modal.local_program" => Some(&mut modal.local_program),
        "modal.cwd" => Some(&mut modal.cwd),
        "modal.wsl_distro" => Some(&mut modal.wsl_distro),
        "modal.wsl_user" => Some(&mut modal.wsl_user),
        "modal.wsl_program" => Some(&mut modal.wsl_program),
        "modal.wsl_args" => Some(&mut modal.wsl_args),
        _ => {
            if let Some(rest) = key.strip_prefix("modal.script.") {
                let (idx, field) = rest.split_once('.')?;
                let idx: usize = idx.parse().ok()?;
                let script = modal.scripts.get_mut(idx)?;
                return match field {
                    "expect" => Some(&mut script.expect),
                    "send" => Some(&mut script.send),
                    _ => None,
                };
            }
            if let Some(rest) = key.strip_prefix("modal.privkey.") {
                let idx: usize = rest.parse().ok()?;
                return modal.private_keys.get_mut(idx);
            }
            if let Some(rest) = key.strip_prefix("modal.forward.") {
                let (idx, field) = rest.split_once('.')?;
                let idx: usize = idx.parse().ok()?;
                let fwd = modal.forwards.get_mut(idx)?;
                return match field {
                    "host" => Some(&mut fwd.host),
                    "port" => Some(&mut fwd.port),
                    "target_host" => Some(&mut fwd.target_host),
                    "target_port" => Some(&mut fwd.target_port),
                    "description" => Some(&mut fwd.description),
                    _ => None,
                };
            }
            if let Some(field) = key.strip_prefix("modal.new_forward.") {
                return match field {
                    "host" => Some(&mut modal.new_forward.host),
                    "port" => Some(&mut modal.new_forward.port),
                    "target_host" => Some(&mut modal.new_forward.target_host),
                    "target_port" => Some(&mut modal.new_forward.target_port),
                    "description" => Some(&mut modal.new_forward.description),
                    _ => None,
                };
            }
            if let Some(rest) = key.strip_prefix("modal.local_arg.") {
                let idx: usize = rest.parse().ok()?;
                return modal.local_args.get_mut(idx);
            }
            if let Some(rest) = key.strip_prefix("modal.env.") {
                let (idx, field) = rest.split_once('.')?;
                let idx: usize = idx.parse().ok()?;
                let row = modal.env.get_mut(idx)?;
                return match field {
                    "key" => Some(&mut row.0),
                    "value" => Some(&mut row.1),
                    _ => None,
                };
            }
            None
        }
    }
}

impl GuiApp {
    pub(in crate::gpu_app) fn ui_input_specs(&self) -> Vec<(String, String, String, bool)> {
        let mut out: Vec<(String, String, String, bool)> = Vec::new();
        out.push((
            "page.filter".into(),
            self.connections_ui.filter.clone(),
            t("connections_ui.filter"),
            false,
        ));
        let global = self.ui_global_profiles_ui();
        if self.connections_ui.page_tab == UiPageTab::Advanced {
            out.push((
                "advanced.show_recent".into(),
                global.show_recent.to_string(),
                "3".into(),
                false,
            ));
        }
        if self.connections_ui.picker_open {
            out.push((
                "picker.search".into(),
                self.connections_ui.picker_query.clone(),
                t("connections_ui.picker_placeholder"),
                false,
            ));
        }
        if let Some(modal) = &self.connections_ui.modal {
            if !modal.defaults_mode {
                out.push(("modal.name".into(), modal.name.clone(), String::new(), false));
                out.push(("modal.icon".into(), modal.icon.clone(), String::new(), false));
                out.push((
                    "modal.color".into(),
                    modal.color.clone(),
                    DEFAULT_ICON_COLOR.into(),
                    false,
                ));
            }
            match modal.kind {
                UiKind::Ssh => {
                    out.push(("modal.host".into(), modal.host.clone(), String::new(), false));
                    out.push(("modal.port".into(), modal.port.clone(), "22".into(), false));
                    out.push((
                        "modal.proxy_command".into(),
                        modal.proxy_command.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.socks_host".into(),
                        modal.socks_host.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.socks_port".into(),
                        modal.socks_port.clone(),
                        "5000".into(),
                        false,
                    ));
                    out.push((
                        "modal.http_host".into(),
                        modal.http_host.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.http_port".into(),
                        modal.http_port.clone(),
                        "5000".into(),
                        false,
                    ));
                    out.push((
                        "modal.username".into(),
                        modal.username.clone(),
                        t("connections_ui.ssh_options.username_placeholder"),
                        false,
                    ));
                    if matches!(modal.auth, UiAuth::Auto | UiAuth::Password) {
                        if modal.password_editor_open {
                            out.push((
                                "modal.password".into(),
                                String::new(),
                                t("connection.password_placeholder"),
                                true,
                            ));
                        }
                    }
                    if matches!(modal.auth, UiAuth::Auto | UiAuth::Key) {
                        for (idx, key) in modal.private_keys.iter().enumerate() {
                            out.push((
                                format!("modal.privkey.{idx}"),
                                key.clone(),
                                "~/.ssh/id_ed25519".into(),
                                false,
                            ));
                        }
                    }
                    if modal.current_tab() == UiModalTab::Ports {
                        for (idx, fwd) in modal.forwards.iter().enumerate() {
                            for (field, value, placeholder) in [
                                ("host", &fwd.host, "127.0.0.1"),
                                ("port", &fwd.port, "8000"),
                                ("target_host", &fwd.target_host, "127.0.0.1"),
                                ("target_port", &fwd.target_port, "80"),
                                ("description", &fwd.description, "Description"),
                            ] {
                                out.push((
                                    format!("modal.forward.{idx}.{field}"),
                                    value.clone(),
                                    placeholder.into(),
                                    false,
                                ));
                            }
                        }
                        for (field, value, placeholder) in [
                            ("host", &modal.new_forward.host, "127.0.0.1"),
                            ("port", &modal.new_forward.port, "8000"),
                            ("target_host", &modal.new_forward.target_host, "127.0.0.1"),
                            ("target_port", &modal.new_forward.target_port, "80"),
                            (
                                "description",
                                &modal.new_forward.description,
                                "Description",
                            ),
                        ] {
                            out.push((
                                format!("modal.new_forward.{field}"),
                                value.clone(),
                                placeholder.into(),
                                false,
                            ));
                        }
                    }
                    if modal.current_tab() == UiModalTab::Advanced {
                        out.push((
                            "modal.term".into(),
                            modal.term.clone(),
                            "xterm-256color".into(),
                            false,
                        ));
                        out.push((
                            "modal.keepalive_interval".into(),
                            modal.keepalive_interval.clone(),
                            "0".into(),
                            false,
                        ));
                        out.push((
                            "modal.keepalive_count".into(),
                            modal.keepalive_count.clone(),
                            "3".into(),
                            false,
                        ));
                        out.push((
                            "modal.ready_timeout".into(),
                            modal.ready_timeout.clone(),
                            "20000".into(),
                            false,
                        ));
                    }
                }
                UiKind::Serial => {
                    out.push((
                        "modal.device".into(),
                        modal.device.clone(),
                        "COM3".into(),
                        false,
                    ));
                    out.push((
                        "modal.baud".into(),
                        modal.baud.clone(),
                        "115200".into(),
                        false,
                    ));
                    if modal.current_tab() == UiModalTab::Advanced {
                        out.push((
                            "modal.data_bits".into(),
                            modal.data_bits.clone(),
                            "8".into(),
                            false,
                        ));
                        out.push((
                            "modal.stop_bits".into(),
                            modal.stop_bits.clone(),
                            "1".into(),
                            false,
                        ));
                    }
                }
                UiKind::Local => {
                    if modal.local_argv_mode {
                        out.push((
                            "modal.local_program".into(),
                            modal.local_program.clone(),
                            String::new(),
                            false,
                        ));
                        for (idx, arg) in modal.local_args.iter().enumerate() {
                            out.push((
                                format!("modal.local_arg.{idx}"),
                                arg.clone(),
                                String::new(),
                                false,
                            ));
                        }
                    } else {
                        out.push((
                            "modal.local_command".into(),
                            modal.local_command.clone(),
                            String::new(),
                            false,
                        ));
                    }
                    out.push((
                        "modal.cwd".into(),
                        modal.cwd.clone(),
                        t("connections_ui.local.cwd_placeholder"),
                        false,
                    ));
                    for (idx, (key, value)) in modal.env.iter().enumerate() {
                        out.push((
                            format!("modal.env.{idx}.key"),
                            key.clone(),
                            t("connections_ui.local.var_name"),
                            false,
                        ));
                        out.push((
                            format!("modal.env.{idx}.value"),
                            value.clone(),
                            t("connections_ui.local.var_value"),
                            false,
                        ));
                    }
                }
                UiKind::Telnet => {
                    out.push(("modal.host".into(), modal.host.clone(), String::new(), false));
                    out.push(("modal.port".into(), modal.port.clone(), "23".into(), false));
                }
                UiKind::Wsl => {
                    out.push((
                        "modal.wsl_distro".into(),
                        modal.wsl_distro.clone(),
                        "Ubuntu-24.04".into(),
                        false,
                    ));
                    out.push((
                        "modal.wsl_user".into(),
                        modal.wsl_user.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.wsl_program".into(),
                        modal.wsl_program.clone(),
                        "/bin/bash".into(),
                        false,
                    ));
                    out.push((
                        "modal.wsl_args".into(),
                        modal.wsl_args.clone(),
                        String::new(),
                        false,
                    ));
                    out.push((
                        "modal.cwd".into(),
                        modal.cwd.clone(),
                        t("connections_ui.wsl.cwd_placeholder"),
                        false,
                    ));
                    for (idx, (key, value)) in modal.env.iter().enumerate() {
                        out.push((
                            format!("modal.env.{idx}.key"),
                            key.clone(),
                            t("connections_ui.local.var_name"),
                            false,
                        ));
                        out.push((
                            format!("modal.env.{idx}.value"),
                            value.clone(),
                            t("connections_ui.local.var_value"),
                            false,
                        ));
                    }
                }
            }
            if modal.current_tab() == UiModalTab::LoginScripts {
                for (idx, script) in modal.scripts.iter().enumerate() {
                    out.push((
                        format!("modal.script.{idx}.expect"),
                        script.expect.clone(),
                        t("connections_ui.scripts.expect"),
                        false,
                    ));
                    out.push((
                        format!("modal.script.{idx}.send"),
                        script.send.clone(),
                        t("connections_ui.scripts.send"),
                        false,
                    ));
                }
            }
        }
        if let Some(group) = &self.connections_ui.group_modal {
            out.push((
                "group.name".into(),
                group.name.clone(),
                String::new(),
                false,
            ));
            out.push((
                "group.icon".into(),
                group.icon.clone(),
                "far fa-folder".into(),
                false,
            ));
            out.push((
                "group.color".into(),
                group.color.clone(),
                DEFAULT_ICON_COLOR.into(),
                false,
            ));
        }
        out
    }

    pub(in crate::gpu_app) fn ui_inputs_prepare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_ui.is_open() || self.settings_ui.page != super::super::settings::SettingsPage::Connections {
            return;
        }
        let specs = self.ui_input_specs();
        let mut new_keys: Vec<String> = Vec::new();
        for (key, _value, placeholder, masked) in &specs {
            if !self.connections_ui.inputs.contains_key(key) {
                let placeholder = placeholder.clone();
                let masked = *masked;
                let entity = cx.new(|cx| {
                    let mut state = InputState::new(window, cx).placeholder(placeholder);
                    if masked {
                        state = state.masked(true);
                    }
                    state
                });
                let key_clone = key.clone();
                let sub = cx.subscribe_in(&entity, window, move |this, input, event, _window, cx| {
                    if matches!(event, BaseInputEvent::Change)
                        && !this.connections_ui.syncing_inputs
                    {
                        let value = input.read(cx).value().to_string();
                        this.on_ui_input_change(&key_clone, value, cx);
                    }
                });
                self.connections_ui.input_subs.push(sub);
                self.connections_ui.inputs.insert(key.clone(), entity);
                new_keys.push(key.clone());
            }
        }
        let sync_all = self.connections_ui.sync_inputs;
        self.connections_ui.sync_inputs = false;
        self.connections_ui.syncing_inputs = true;
        for (key, value, _placeholder, _masked) in specs {
            let should = sync_all || new_keys.iter().any(|k| k == &key);
            if !should {
                continue;
            }
            if let Some(entity) = self.connections_ui.inputs.get(&key) {
                if entity.read(cx).value() != value {
                    entity.update(cx, |state, cx| state.set_value(value, window, cx));
                }
            }
        }
        let global_content = self.ui_global_yaml();
        if let Some(doc) = &self.global_doc {
            if self.connections_ui.global_synced_rev != Some(doc.revision) {
                self.connections_ui.global_synced_rev = Some(doc.revision);
                let show_recent =
                    parse_global_profiles_ui(&global_content).show_recent.to_string();
                if let Some(entity) = self.connections_ui.inputs.get("advanced.show_recent") {
                    if entity.read(cx).value() != show_recent {
                        entity.update(cx, |state, cx| state.set_value(show_recent, window, cx));
                    }
                }
            }
        }
        self.connections_ui.syncing_inputs = false;
    }

    pub(in crate::gpu_app) fn on_ui_input_change(&mut self, key: &str, value: String, cx: &mut Context<Self>) {
        match key {
            "page.filter" => {
                self.connections_ui.filter = value;
            }
            "picker.search" => {
                self.connections_ui.picker_query = value;
                self.connections_ui.picker_selected = 0;
            }
            "advanced.show_recent" => {
                if let Ok(n) = value.trim().parse::<u32>() {
                    self.connections_ui.advanced_recent_error = None;
                    self.settings_apply_patch(cx, false, |base| {
                        patch_yaml_fields(
                            base,
                            &[FieldPatch::number("profiles.show_recent", n.to_string())],
                        )
                    });
                } else {
                    self.connections_ui.advanced_recent_error =
                        Some(t("connections.error.show_recent_invalid"));
                }
            }
            "modal.password" => {}
            k if k.starts_with("modal.") => {
                if let Some(modal) = self.connections_ui.modal.as_mut() {
                    if let Some(field) = ui_modal_field_mut(modal, k) {
                        *field = value;
                        modal.error = None;
                    }
                }
            }
            k if k.starts_with("group.") => {
                if let Some(group) = self.connections_ui.group_modal.as_mut() {
                    match k {
                        "group.name" => group.name = value,
                        "group.icon" => group.icon = value,
                        "group.color" => group.color = value,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_input(&self, key: &str) -> Option<Entity<InputState>> {
        self.connections_ui.inputs.get(key).cloned()
    }

    pub(in crate::gpu_app) fn ui_text_input(&self, p: &Palette, key: &str, mono: bool) -> AnyElement {
        input_box_styled(
            p,
            self.ui_input(key),
            InputBoxStyle {
                id: Some(SharedString::from(format!("cu-input:{key}"))),
                mono,
                ..Default::default()
            },
        )
    }

    pub(in crate::gpu_app) fn ui_collect_inputs_into_modal(&mut self, cx: &Context<Self>) {
        let active_keys: HashSet<String> = self
            .ui_input_specs()
            .into_iter()
            .map(|(key, _, _, _)| key)
            .filter(|k| k.starts_with("modal.") || k.starts_with("group."))
            .collect();
        let keys: Vec<String> = self
            .connections_ui
            .inputs
            .keys()
            .filter(|k| active_keys.contains(*k))
            .cloned()
            .collect();
        for key in keys {
            let Some(entity) = self.connections_ui.inputs.get(&key) else {
                continue;
            };
            let value = entity.read(cx).value().to_string();
            if let Some(modal) = self.connections_ui.modal.as_mut() {
                if let Some(field) = ui_modal_field_mut(modal, &key) {
                    *field = value.clone();
                }
            }
            if let Some(group) = self.connections_ui.group_modal.as_mut() {
                match key.as_str() {
                    "group.name" => group.name = value.clone(),
                    "group.icon" => group.icon = value.clone(),
                    "group.color" => group.color = value.clone(),
                    _ => {}
                }
            }
        }
    }

    pub(in crate::gpu_app) fn ui_add_forward(&mut self, cx: &mut Context<Self>) {
        self.ui_collect_inputs_into_modal(cx);
        let Some(modal) = self.connections_ui.modal.as_mut() else {
            return;
        };
        let kind = modal.new_forward_type;
        let draft = modal.new_forward.clone();
        if draft.host.trim().is_empty() || draft.port.trim().is_empty() {
            modal.error = Some(t("connections.error.forward_invalid"));
            return;
        }
        if draft.port.trim().parse::<u16>().ok().filter(|p| *p > 0).is_none() {
            modal.error = Some(t("connections.error.forward_invalid"));
            return;
        }
        if kind != UiForwardType::Dynamic
            && (draft.target_host.trim().is_empty()
                || draft.target_port.trim().is_empty()
                || draft
                    .target_port
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)
                    .is_none())
        {
            modal.error = Some(t("connections.error.forward_invalid"));
            return;
        }
        modal.forwards.push(UiForward {
            kind,
            host: draft.host.trim().to_string(),
            port: draft.port.trim().to_string(),
            target_host: draft.target_host.trim().to_string(),
            target_port: draft.target_port.trim().to_string(),
            description: draft.description.trim().to_string(),
        });
        modal.new_forward = NewForwardDraft {
            kind,
            ..NewForwardDraft::default()
        };
        modal.error = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_open_password_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.password_editor_open = true;
            modal.error = None;
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_set_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self
            .connections_ui
            .inputs
            .get("modal.password")
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let Some(current) = self.connections_ui.modal.clone() else {
            return;
        };
        if value.is_empty() {
            if let Some(m) = self.connections_ui.modal.as_mut() {
                m.error = Some(t("connection.password_required"));
            }
            cx.notify();
            return;
        }
        let id = if !current.profile_id.trim().is_empty() {
            current.profile_id.trim().to_string()
        } else {
            let existing: HashSet<String> = self
                .profile_summaries
                .iter()
                .map(|p| p.id.clone())
                .collect();
            suggest_connection_id(
                ui_kind_to_connection(current.kind),
                current.name.trim(),
                &self.ui_modal_endpoint_hint(&current),
                &existing,
            )
        };
        let secret_ref = if current.password_secret.trim().is_empty() {
            secret_ref_for(&id, "password")
        } else {
            current.password_secret.trim().to_string()
        };
        let result = rabby_secrets::SecretResolver::default().set(&secret_ref, &value);
        if let Some(entity) = self.connections_ui.inputs.get("modal.password") {
            entity.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        self.connections_ui.inputs.remove("modal.password");
        if let Some(modal) = self.connections_ui.modal.as_mut() {
            modal.password_editor_open = false;
            match result {
                Ok(()) => {
                    if modal.profile_id.trim().is_empty() {
                        // Pin the generated id so the saved Profile and the
                        // keychain reference stay aligned.
                        modal.profile_id = id;
                    }
                    modal.password_secret = secret_ref;
                    modal.has_saved_password = true;
                    modal.error = None;
                }
                Err(e) => {
                    modal.error = Some(format!("{}: {}", t("connection.password_store_failed"), e));
                }
            }
        }
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_forget_password(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.connections_ui.modal.as_mut() else {
            return;
        };
        let secret_ref = modal.password_secret.trim().to_string();
        if !secret_ref.is_empty() {
            let _ = rabby_secrets::SecretResolver::default().delete(&secret_ref);
        }
        modal.has_saved_password = false;
        modal.password_editor_open = false;
        modal.password_secret.clear();
        modal.error = None;
        self.connections_ui.inputs.remove("modal.password");
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

}
