//! Group modal layer, group/defaults/template actions and group persistence handlers.

use std::collections::{BTreeMap, HashSet};

use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, ClickEvent,
    Context, FontWeight, IntoElement,
    ParentElement, Role, SharedString,
    Styled as _, Window,
};
use gpui_kit::TestSupportExt as _;
use serde_yaml::Value as YamlValue;

use super::super::icons::ui_icon_inline;
use super::super::widgets::*;
use super::super::util::Palette;
use super::super::{GuiApp, Pending};
use crate::config_file_edit::{
    patch_yaml_fields, FieldPatch,
};
use crate::i18n::t;
use crate::profile_parse::parse_global_profiles_ui;

use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn render_ui_group_modal_layer(
        &mut self,
        group: &UiGroupModal,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = if group.name.trim().is_empty() {
            t("connections_ui.group.new_title")
        } else {
            group.name.clone()
        };

        let name_field = modal_field(
            p,
            t("connections_ui.group.name"),
            self.ui_text_input(p, "group.name", false),
        );

        let parent_display = self
            .ui_groups_map()
            .get(&group.parent)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let parent_empty = parent_display.is_empty();
        let parent_label = if parent_empty {
            t("connections.group_ungrouped")
        } else {
            parent_display
        };
        let parent_control = self.ui_select_control(
            p,
            "ui-select-ParentGroup",
            parent_label,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::ParentGroup,
            parent_empty,
            cx,
        );
        let parent_field = modal_field(
            p,
            t("connections_ui.group.parent_group"),
            parent_control,
        );

        let color_swatch = hex_color_str(&group.color).unwrap_or(p.bg_canvas);
        let icon_color = hex_color_str(&group.color).unwrap_or(p.text_secondary);
        let icon_input = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .child(self.ui_text_input(p, "group.icon", false)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(p.metric_rem(MetricsKey::ControlHeight))
                    .h(p.metric_rem(MetricsKey::ControlHeight))
                    .flex_shrink_0()
                    .rounded(p.metric_rem(MetricsKey::RadiusMd))
                    .bg(p.bg_canvas)
                    .border(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_default)
                    .child(ui_icon_inline("folder-open", p, icon_color)),
            );
        let icon_field = modal_field(p, t("connections_ui.group.icon"), icon_input);

        let color_input = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .w(p.metric_rem(MetricsKey::ControlHeight))
                    .h(p.metric_rem(MetricsKey::ControlHeight))
                    .flex_shrink_0()
                    .rounded(p.metric_rem(MetricsKey::RadiusMd))
                    .bg(color_swatch)
                    .border(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_default),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .child(self.ui_text_input(p, "group.color", true)),
            );
        let color_field = modal_field(p, t("connections_ui.group.color"), color_input);

        let left_col = div()
            .id("group-modal-left")
            .w(p.metric_rem(MetricsKey::SelectWidth))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceMd))
            .min_h(gpui::rems(0.0))
            .child(name_field)
            .child(parent_field)
            .child(icon_field)
            .child(color_field)
            .into_any_element();

        let providers = [
            (UiKind::Local, "conn-grp-def-local", "connections_ui.provider_local"),
            (UiKind::Ssh, "conn-grp-def-ssh", "connections_ui.provider_ssh"),
            (
                UiKind::Serial,
                "conn-grp-def-serial",
                "connections_ui.provider_serial",
            ),
            (
                UiKind::Telnet,
                "conn-grp-def-telnet",
                "connections_ui.provider_telnet",
            ),
            (UiKind::Wsl, "conn-grp-def-wsl", "connections_ui.provider_wsl"),
        ];
        let mut provider_rows: Vec<AnyElement> = Vec::new();
        for (kind, group_name, key) in providers.into_iter().take(if group.is_new { 0 } else { 5 }) {
            let label = t(key);
            let gd_id = SharedString::from(format!("ui-group-default-{}", kind.id()));
            provider_rows.push(
                div()
                    .id(gd_id.clone())
                    .accessibility_id(gd_id)
                    .test_support()
                    .group(group_name)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .h(p.metric_rem(MetricsKey::ListRowHeight))
                    .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                    .rounded(p.metric_rem(MetricsKey::RadiusMd))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        let (gid, is_new) = this
                            .connections_ui
                            .group_modal
                            .as_ref()
                            .map(|g| (g.editing_id.clone().unwrap_or_default(), g.is_new))
                            .unwrap_or_default();
                        if is_new || gid.trim().is_empty() {
                            this.notice_warning(t("connections_ui.group.save_first"), cx);
                            return;
                        }
                        this.ui_open_defaults_modal(kind, DefaultsTarget::Group(gid), cx);
                    }))
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                            .text_color(p.text_primary)
                            .child(SharedString::from(label)),
                    )
                    .child(icon_button(
                        p,
                        SharedString::from(format!(
                            "ui-group-default-restore-{}",
                            kind.id()
                        )),
                        "trash",
                        IconButtonOptions {
                            tooltip: Some(t("connections_ui.restore_defaults")),
                            aria_label: Some(t("connections_ui.restore_defaults")),
                            group_hover: Some(group_name),
                            ..Default::default()
                        },
                        cx,
                        move |this, _window, cx| {
                            cx.stop_propagation();
                            let (gid, is_new) = this
                                .connections_ui
                                .group_modal
                                .as_ref()
                                .map(|g| (g.editing_id.clone().unwrap_or_default(), g.is_new))
                                .unwrap_or_default();
                            if is_new || gid.trim().is_empty() {
                                return;
                            }
                            this.ui_patch_global(
                                cx,
                                vec![FieldPatch::remove(format!(
                                    "profiles.groups.{gid}.defaults.{}",
                                    kind.id()
                                ))],
                                true,
                            );
                        },
                    ))
                    .into_any_element(),
            );
        }
        let right_col = div()
            .id("group-modal-right")
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .flex_1()
            .min_w(gpui::rems(0.0))
            .min_h(gpui::rems(0.0))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("connections_ui.group.defaults_title"))),
            )
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.group.defaults_desc"))),
            )
            .child(if group.is_new {
                div()
                    .mt(p.metric_rem(MetricsKey::SpaceSm))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("connections_ui.group.save_first")))
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .child(section_card(p, None, provider_rows))
                    .into_any_element()
            })
            .into_any_element();

        let body = div()
            .id("group-modal-body")
            .flex()
            .w_full()
            .min_h(gpui::rems(0.0))
            .gap(p.metric_rem(MetricsKey::SpaceLg))
            .items_start()
            .child(left_col)
            .child(right_col);

        let max_height = (vh - p.metric(MetricsKey::SpaceLg) * 2.0)
            .min(p.metric(MetricsKey::DialogMaxHeight));
        Dialog::new("group-edit-modal")
            .title(title)
            .width(DialogWidth::Large)
            .max_height(max_height)
            .body(body)
            .footer_items(vec![
                secondary_button(
                    p,
                    "group-modal-cancel",
                    t("connections_ui.group.cancel"),
                    None,
                    cx,
                    |this, _window, cx| {
                        this.ui_cancel_group_modal(cx);
                    },
                ),
                primary_button(
                    p,
                    "group-modal-save",
                    t("connections_ui.group.save"),
                    None,
                    true,
                    cx,
                    |this, _window, cx| {
                        this.ui_collect_inputs_into_modal(cx);
                        this.ui_save_group_modal(cx);
                    },
                ),
            ])
            .on_close(|this, _window, cx| {
                this.ui_cancel_group_modal(cx);
            })
            .render(p, vw, vh, cx)
    }

    pub(in crate::gpu_app) fn ui_global_yaml(&self) -> String {
        self.settings_ui
            .desired_content
            .clone()
            .or_else(|| self.global_doc.as_ref().map(|d| d.content.clone()))
            .unwrap_or_default()
    }

    pub(in crate::gpu_app) fn ui_global_profiles_ui(&self) -> crate::profile_parse::GlobalProfilesUi {
        parse_global_profiles_ui(&self.ui_global_yaml())
    }

    pub(in crate::gpu_app) fn ui_groups_map(&self) -> BTreeMap<String, UiGroupDef> {
        let Ok(value) = serde_yaml::from_str::<YamlValue>(&self.ui_global_yaml()) else {
            return BTreeMap::new();
        };
        let Some(groups) = value
            .get("profiles")
            .and_then(|p| p.get("groups"))
            .and_then(YamlValue::as_mapping)
        else {
            return BTreeMap::new();
        };
        let mut out = BTreeMap::new();
        for (key, group) in groups {
            let Some(id) = key.as_str() else { continue };
            let name = yaml_str(group, "name").unwrap_or("").to_string();
            if name.trim().is_empty() {
                continue;
            }
            out.insert(
                id.to_string(),
                UiGroupDef {
                    id: id.to_string(),
                    name,
                    parent: yaml_str(group, "parent").unwrap_or("").to_string(),
                    icon: yaml_str(group, "icon")
                        .unwrap_or("far fa-folder")
                        .to_string(),
                    color: yaml_str(group, "color").unwrap_or("").to_string(),
                },
            );
        }
        out
    }

    /// Resolve a user group id to its full display path ("Parent / Child").
    pub(in crate::gpu_app) fn profile_group_path(&self, group_id: &str) -> Option<String> {
        let groups = self.ui_groups_map();
        let mut parts: Vec<String> = Vec::new();
        let mut current = group_id.trim().to_string();
        let mut seen: HashSet<String> = HashSet::new();
        while !current.is_empty() && seen.insert(current.clone()) {
            let group = groups.get(&current)?;
            let name = group.name.trim();
            if !name.is_empty() {
                parts.push(name.to_string());
            }
            current = group.parent.trim().to_string();
        }
        if parts.is_empty() {
            None
        } else {
            parts.reverse();
            Some(parts.join(" / "))
        }
    }

    pub(in crate::gpu_app) fn ui_group_has_cycle(&self, groups: &BTreeMap<String, UiGroupDef>, id: &str, parent: &str) -> bool {
        let mut current = parent.to_string();
        let mut seen = HashSet::new();
        while !current.is_empty() {
            if current == id {
                return true;
            }
            if !seen.insert(current.clone()) {
                return true;
            }
            current = groups
                .get(&current)
                .map(|g| g.parent.clone())
                .unwrap_or_default();
        }
        false
    }

    pub(in crate::gpu_app) fn ui_patch_global(&mut self, cx: &mut Context<Self>, patches: Vec<FieldPatch>, immediate: bool) {
        if patches.is_empty() {
            return;
        }
        self.settings_apply_patch(cx, immediate, |base| patch_yaml_fields(base, &patches));
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_defaults_value(&self, target: &DefaultsTarget, kind: UiKind) -> YamlValue {
        let Ok(value) = serde_yaml::from_str::<YamlValue>(&self.ui_global_yaml()) else {
            return YamlValue::Null;
        };
        let kind_key = kind.id();
        let defaults = match target {
            DefaultsTarget::Global => value.get("profiles").and_then(|p| p.get("defaults")),
            DefaultsTarget::Group(id) => value
                .get("profiles")
                .and_then(|p| p.get("groups"))
                .and_then(|g| g.get(id))
                .and_then(|g| g.get("defaults")),
        };
        defaults
            .and_then(|d| d.get(kind_key))
            .cloned()
            .unwrap_or(YamlValue::Null)
    }

    pub(in crate::gpu_app) fn ui_open_defaults_modal(&mut self, kind: UiKind, target: DefaultsTarget, cx: &mut Context<Self>) {
        let defaults = self.ui_defaults_value(&target, kind);
        let mut root = serde_yaml::Mapping::new();
        root.insert("schema_version".into(), YamlValue::Number(1.into()));
        root.insert("id".into(), YamlValue::String("defaults".into()));
        root.insert("kind".into(), YamlValue::String("terminal".into()));
        let mut conn = serde_yaml::Mapping::new();
        conn.insert("type".into(), YamlValue::String(kind.id().into()));
        if let Some(map) = defaults.as_mapping() {
            for (k, v) in map {
                if k.as_str() == Some("connection") {
                    if let Some(c) = v.as_mapping() {
                        for (ck, cv) in c {
                            if ck.as_str() != Some("type") {
                                conn.insert(ck.clone(), cv.clone());
                            }
                        }
                    }
                } else {
                    root.insert(k.clone(), v.clone());
                }
            }
        }
        root.insert("connection".into(), YamlValue::Mapping(conn));
        let yaml = serde_yaml::to_string(&YamlValue::Mapping(root)).unwrap_or_default();
        let mut modal = modal_from_yaml(kind, &yaml, true, "", 0);
        modal.defaults_mode = true;
        modal.defaults_from_group = matches!(target, DefaultsTarget::Group(_));
        modal.defaults_target = target;
        modal.name.clear();
        modal.group.clear();
        modal.icon.clear();
        modal.color.clear();
        modal.error = None;
        modal.busy = false;
        self.connections_ui.modal = Some(modal);
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    /// Open the "New config" modal from a built-in template row (Configs page
    /// or profile selector). Host stays empty so the user must fill it in;
    /// conventional ports stay pre-selected (22/23/1234).

    pub(in crate::gpu_app) fn open_builtin_template_by_id(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(template) = builtin_template_by_id(id) else {
            return;
        };
        self.open_section(super::super::settings::SettingsPage::Connections, window, cx);
        self.connections_ui.page_tab = UiPageTab::Configs;
        self.connections_ui.filter.clear();
        self.connections_ui.picker_open = false;
        self.connections_ui.new_menu_open = false;
        self.ui_open_template_opts(template.kind, Some(template), cx);
    }

    /// Backwards-compatible entry for the built-in Telnet template row.
    pub(in crate::gpu_app) fn open_builtin_telnet_template(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_builtin_template_by_id(BUILTIN_TELNET_TEMPLATE_ID, window, cx);
    }

    pub(in crate::gpu_app) fn ui_open_template(&mut self, kind: UiKind, cx: &mut Context<Self>) {
        self.ui_open_template_opts(kind, None, cx);
    }

    pub(in crate::gpu_app) fn ui_open_template_opts(
        &mut self,
        kind: UiKind,
        template: Option<&'static BuiltinTemplate>,
        cx: &mut Context<Self>,
    ) {
        let template_str = crate::profile_templates::new_connection_template(
            "new-config",
            ui_kind_to_connection(kind).as_str(),
        );
        let mut modal = modal_from_yaml(kind, &template_str, true, "", 0);
        modal.name.clear();
        modal.original_content.clear();
        modal.connection_mode = UiConnMode::Direct;
        // The bundled templates carry commented sample values; start a new
        // config modal with empty endpoints so placeholders guide the user.
        match kind {
            UiKind::Ssh => {
                modal.host.clear();
                modal.username = "root".to_string();
                modal.port = "22".to_string();
                modal.auth = UiAuth::Auto;
            }
            UiKind::Serial => {
                modal.device.clear();
            }
            UiKind::Telnet => {
                modal.host.clear();
                let raw = template.is_some_and(|t| t.raw_socket);
                modal.port = template
                    .and_then(|t| t.port)
                    .unwrap_or("23")
                    .to_string();
                modal.input_mode = if raw {
                    UiInputMode::LocalEcho
                } else {
                    UiInputMode::Readline
                };
                modal.output_mode = UiOutputMode::Normal;
                modal.output_newlines = UiNewline::Crlf;
            }
            UiKind::Wsl => {
                modal.wsl_distro.clear();
            }
            UiKind::Local => {}
        }
        if matches!(kind, UiKind::Ssh | UiKind::Serial | UiKind::Telnet) {
            modal.clear_terminal = matches!(kind, UiKind::Ssh);
        }
        self.connections_ui.modal = Some(modal);
        self.connections_ui.picker_open = false;
        self.connections_ui.new_menu_open = false;
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_open_group_modal(&mut self, group_id: Option<String>, cx: &mut Context<Self>) {
        let groups = self.ui_groups_map();
        let modal = match group_id {
            Some(id) => {
                let g = groups.get(&id);
                UiGroupModal {
                    editing_id: Some(id.clone()),
                    is_new: false,
                    name: g.map(|g| g.name.clone()).unwrap_or_default(),
                    parent: g.map(|g| g.parent.clone()).unwrap_or_default(),
                    icon: g
                        .map(|g| g.icon.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "far fa-folder".to_string()),
                    color: g
                        .map(|g| g.color.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "#000000".to_string()),
                }
            }
            None => {
                let base = format!("group-{}", groups.len() + 1);
                let mut id = base.clone();
                let mut n = 2;
                while groups.contains_key(&id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                UiGroupModal {
                    editing_id: Some(id),
                    is_new: true,
                    name: String::new(),
                    parent: String::new(),
                    icon: "far fa-folder".to_string(),
                    color: "#000000".to_string(),
                }
            }
        };
        self.connections_ui.group_modal = Some(modal);
        self.connections_ui.delete_group = None;
        self.connections_ui.dropdown = None;
        self.connections_ui.sync_inputs = true;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_save_group_modal(&mut self, cx: &mut Context<Self>) {
        self.ui_collect_inputs_into_modal(cx);
        let Some(group) = self.connections_ui.group_modal.clone() else {
            return;
        };
        let Some(id) = group.editing_id.clone() else {
            return;
        };
        let Some(name) = Some(group.name.trim()).filter(|n| !n.is_empty()) else {
            if let Some(g) = self.connections_ui.group_modal.as_mut() {
                g.name = group.name;
            }
            self.notice_warning(t("connections.error.name_required"), cx);
            return;
        };
        let groups = self.ui_groups_map();
        if !group.parent.trim().is_empty() && self.ui_group_has_cycle(&groups, &id, group.parent.trim()) {
            self.notice_warning(t("connections.error.group_parent_cycle"), cx);
            return;
        }
        let icon = group.icon.trim();
        if !icon.is_empty() && !is_valid_group_icon_name(icon) {
            self.notice_warning(t("connections.error.icon_invalid"), cx);
            return;
        }
        let color = group.color.trim();
        if !color.is_empty() && !crate::config_file_edit::is_valid_hex_color(color) {
            self.notice_warning(t("connections.error.color_invalid"), cx);
            return;
        }
        let prefix = format!("profiles.groups.{id}");
        let mut patches = vec![FieldPatch::scalar(format!("{prefix}.name"), name)];
        if group.parent.trim().is_empty() {
            patches.push(FieldPatch::remove(format!("{prefix}.parent")));
        } else {
            patches.push(FieldPatch::scalar(format!("{prefix}.parent"), group.parent.trim()));
        }
        if icon.is_empty() {
            patches.push(FieldPatch::remove(format!("{prefix}.icon")));
        } else {
            patches.push(FieldPatch::scalar(format!("{prefix}.icon"), icon));
        }
        if color.is_empty() {
            patches.push(FieldPatch::remove(format!("{prefix}.color")));
        } else {
            patches.push(FieldPatch::scalar(format!("{prefix}.color"), color));
        }
        self.connections_ui.group_modal = None;
        self.connections_ui.dropdown = None;
        self.ui_patch_global(cx, patches, true);
    }

    pub(in crate::gpu_app) fn ui_cancel_group_modal(&mut self, cx: &mut Context<Self>) {
        if self.connections_ui.group_modal.take().is_none() {
            return;
        }
        self.connections_ui.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn ui_confirm_delete_group(&mut self, move_profiles: bool, cx: &mut Context<Self>) {
        let Some(confirm) = self.connections_ui.delete_group.take() else {
            return;
        };
        let mut patches: Vec<FieldPatch> = if confirm.group_ids.is_empty() {
            vec![FieldPatch::remove(format!("profiles.groups.{}", confirm.id))]
        } else {
            confirm
                .group_ids
                .iter()
                .map(|gid| FieldPatch::remove(format!("profiles.groups.{gid}")))
                .collect()
        };
        let ui = self.ui_global_profiles_ui();
        if ui.blacklist.iter().any(|x| confirm.profile_ids.contains(x)) {
            let remaining: Vec<String> = ui
                .blacklist
                .iter()
                .filter(|x| !confirm.profile_ids.contains(x))
                .cloned()
                .collect();
            patches.push(FieldPatch::list("profiles.blacklist", remaining));
        }
        self.ui_patch_global(cx, patches, true);
        if matches!(self.connection, crate::ipc_client::ConnectionStatus::Online { .. }) {
            for profile_id in confirm.profile_ids {
                if move_profiles {
                    let rid = self.ipc.profile_read(&profile_id);
                    self.track(rid, Pending::ConnectionsGroupMoveFetch { id: profile_id });
                } else {
                    let rid = self.ipc.profile_delete(&profile_id);
                    self.track(rid, Pending::ConnectionsDelete { id: profile_id });
                }
            }
        }
        self.connections_ui.group_modal = None;
        cx.notify();
    }

}
