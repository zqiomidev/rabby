//! Connections page rendering: configs list, group headers, profile rows and advanced tab.

use std::collections::{BTreeMap, HashMap, HashSet};

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, ClickEvent,
    Context, FontWeight, IntoElement,
    ParentElement, Role, SharedString,
    Styled as _, Window,
};
use gpui_kit::TestSupportExt as _;

use super::super::icons::ui_icon_inline;
use super::super::profile_icons::{badge as shell_badge, kind_for, ShellIconKind};
use super::super::widgets::*;
use super::super::util::{rp, Palette};
use super::super::GuiApp;
use crate::config_file_edit::{
    connection_kind_from_meta, describe_connection, profile_origin, ConnectionKind,
    ConnectionOrigin, FieldPatch,
};
use crate::i18n::t;

use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
use super::*;

#[derive(Clone)]
pub(in crate::gpu_app) struct UiProfileRender {
    pub(in crate::gpu_app) id: String,
    pub(in crate::gpu_app) name: String,
    /// Precomputed lowercase sort key (avoids `to_ascii_lowercase` per comparison).
    pub(in crate::gpu_app) sort_key: String,
    pub(in crate::gpu_app) description: String,
    pub(in crate::gpu_app) icon: ShellIconKind,
    pub(in crate::gpu_app) badge: Option<UiBadge>,
    pub(in crate::gpu_app) read_only: bool,
    pub(in crate::gpu_app) hidden: bool,
    pub(in crate::gpu_app) error_count: usize,
    pub(in crate::gpu_app) warning_count: usize,
    /// Some(template) for synthetic built-in template rows: clicking opens the
    /// New config modal instead of connecting/editing a Profile.
    pub(in crate::gpu_app) template: Option<&'static BuiltinTemplate>,
}

#[derive(Clone)]
pub(in crate::gpu_app) struct UiGroupRender {
    pub(in crate::gpu_app) id: String,
    pub(in crate::gpu_app) name: String,
    pub(in crate::gpu_app) editable: bool,
    pub(in crate::gpu_app) depth: f32,
    pub(in crate::gpu_app) icon: String,
    pub(in crate::gpu_app) color: String,
    pub(in crate::gpu_app) profiles: Vec<UiProfileRender>,
}

pub(in crate::gpu_app) fn push_fixed_group(
    id: &str,
    buckets: &mut HashMap<String, Vec<UiProfileRender>>,
    query: &str,
    out: &mut Vec<UiGroupRender>,
) {
    let profiles = buckets.remove(id).unwrap_or_default();
    if !query.is_empty() && profiles.is_empty() {
        return;
    }
    let name = match id {
        "ungrouped" => t("connections.group_ungrouped"),
        "sshconfig" => t("connections_ui.group_ssh_config"),
        _ => t("connections_ui.group_builtin"),
    };
    out.push(UiGroupRender {
        id: id.to_string(),
        name,
        editable: false,
        depth: 0.0,
        icon: "far fa-folder".to_string(),
        color: String::new(),
        profiles,
    });
}

impl GuiApp {
    pub(in crate::gpu_app) fn ui_build_group_renders(&self) -> Vec<UiGroupRender> {
        let global = self.ui_global_profiles_ui();
        let groups = self.ui_groups_map();
        let query = self.connections_ui.filter.trim().to_ascii_lowercase();
        let blacklist: HashSet<String> = global.blacklist.into_iter().collect();
        let mut buckets: HashMap<String, Vec<UiProfileRender>> = HashMap::new();
        for summary in &self.profile_summaries {
            if super::super::is_platform_duplicate_bash(&summary.id) {
                continue;
            }
            let meta = self.profile_meta.get(&summary.id);
            let kind = connection_kind_from_meta(meta);
            let origin = profile_origin(
                &summary.id,
                summary.auto,
                meta.and_then(|m| m.path.as_deref()),
            );
            let mut description = describe_connection(meta, kind, &summary.id);
            if description.is_empty() {
                description = meta.and_then(|m| m.description.clone()).unwrap_or_default();
            }
            let badge = match kind {
                Some(ConnectionKind::Ssh) => Some(UiBadge::Ssh),
                Some(ConnectionKind::Serial) => Some(UiBadge::Serial),
                Some(ConnectionKind::Telnet) => Some(UiBadge::Telnet),
                _ => None,
            };
            let badge_str = match badge {
                Some(UiBadge::Ssh) => "SSH",
                Some(UiBadge::Serial) => "SERIAL",
                Some(UiBadge::Telnet) => "TELNET",
                None => "",
            };
            let icon = kind_for(&summary.id, &summary.name, badge_str, meta, None);
            if !query.is_empty() {
                let mut haystack =
                    format!("{} {} {}", summary.name, description, summary.id).to_ascii_lowercase();
                if let Some(kind) = kind {
                    haystack.push(' ');
                    haystack.push_str(kind.as_str());
                    for kw in kind.filter_keywords() {
                        haystack.push(' ');
                        haystack.push_str(kw);
                    }
                }
                if !haystack.contains(&query) {
                    continue;
                }
            }
            let group_id = if origin == ConnectionOrigin::User {
                meta.and_then(|m| m.group.as_deref())
                    .filter(|g| groups.contains_key(*g))
                    .map(str::to_string)
                    .unwrap_or_else(|| "ungrouped".to_string())
            } else if origin == ConnectionOrigin::AutoSsh {
                "sshconfig".to_string()
            } else {
                "builtin".to_string()
            };
            buckets.entry(group_id).or_default().push(UiProfileRender {
                id: summary.id.clone(),
                sort_key: summary.name.to_ascii_lowercase(),
                name: summary.name.clone(),
                description,
                icon,
                badge,
                read_only: origin != ConnectionOrigin::User,
                hidden: blacklist.contains(&summary.id),
                error_count: summary.diagnostic_error_count,
                warning_count: summary.diagnostic_warning_count,
                template: None,
            });
        }
        // Built-in template entries (SSH / Telnet / Serial / Raw socket): visible,
        // read-only rows in the built-in group mirroring Tabby templates.
        for template in BUILTIN_TEMPLATES {
            let name = t(template.name_key);
            let mut haystack = format!("{name} {} {}", template.id, template.badge).to_ascii_lowercase();
            let conn_kind = ui_kind_to_connection(template.kind);
            for kw in conn_kind.filter_keywords() {
                haystack.push(' ');
                haystack.push_str(kw);
            }
            if template.raw_socket {
                haystack.push_str(" raw socket 原始套接字");
            }
            if query.is_empty() || haystack.contains(&query) {
                buckets
                    .entry("builtin".to_string())
                    .or_default()
                    .push(UiProfileRender {
                        id: template.id.to_string(),
                        sort_key: name.to_ascii_lowercase(),
                        name,
                        description: String::new(),
                        icon: template.icon,
                        badge: Some(template.badge_kind),
                        read_only: true,
                        hidden: false,
                        error_count: 0,
                        warning_count: 0,
                        template: Some(template),
                    });
            }
        }
        for list in buckets.values_mut() {
            list.sort_by(|a, b| a.sort_key.cmp(&b.sort_key).then_with(|| a.id.cmp(&b.id)));
        }
        let mut out = Vec::new();
        push_fixed_group("ungrouped", &mut buckets, &query, &mut out);
        // User groups: precompute the parent -> children index and lowercase
        // sort keys once (O(G log G)) instead of scanning every group per node.
        let mut roots: Vec<(&UiGroupDef, String)> = Vec::new();
        let mut children_by_parent: HashMap<&str, Vec<(&UiGroupDef, String)>> = HashMap::new();
        for group in groups.values() {
            let key = group.name.to_ascii_lowercase();
            let parent = group.parent.trim();
            if parent.is_empty() || !groups.contains_key(parent) {
                roots.push((group, key));
            } else if let Some(children) = children_by_parent.get_mut(parent) {
                children.push((group, key));
            } else {
                children_by_parent.insert(parent, vec![(group, key)]);
            }
        }
        roots.sort_by(|a, b| a.1.cmp(&b.1));
        for list in children_by_parent.values_mut() {
            list.sort_by(|a, b| a.1.cmp(&b.1));
        }
        let mut visited: HashSet<String> = HashSet::new();
        fn push_group(
            group: &UiGroupDef,
            depth: f32,
            children_by_parent: &HashMap<&str, Vec<(&UiGroupDef, String)>>,
            buckets: &mut HashMap<String, Vec<UiProfileRender>>,
            query: &str,
            visited: &mut HashSet<String>,
            out: &mut Vec<UiGroupRender>,
        ) {
            if !visited.insert(group.id.clone()) || depth > 8.0 {
                return;
            }
            let profiles = buckets.remove(&group.id).unwrap_or_default();
            let children: &[(&UiGroupDef, String)] =
                children_by_parent.get(group.id.as_str()).map(Vec::as_slice).unwrap_or(&[]);
            if !query.is_empty() && profiles.is_empty() && children.is_empty() {
                return;
            }
            out.push(UiGroupRender {
                id: group.id.clone(),
                name: group.name.clone(),
                editable: true,
                depth,
                icon: if group.icon.trim().is_empty() {
                    "far fa-folder".to_string()
                } else {
                    group.icon.clone()
                },
                color: group.color.clone(),
                profiles,
            });
            for (child, _) in children {
                push_group(child, depth + 1.0, children_by_parent, buckets, query, visited, out);
            }
        }
        for (root, _) in roots {
            push_group(
                root,
                0.0,
                &children_by_parent,
                &mut buckets,
                &query,
                &mut visited,
                &mut out,
            );
        }
        push_fixed_group("sshconfig", &mut buckets, &query, &mut out);
        push_fixed_group("builtin", &mut buckets, &query, &mut out);
        out
    }

    pub(in crate::gpu_app) fn render_ui_configs_tab_real(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let default_id = self
            .settings
            .layout
            .default_profile
            .clone()
            .filter(|id| !super::super::is_platform_duplicate_bash(id))
            .or_else(|| self.resolve_default_profile());
        let default_name = default_id
            .as_deref()
            .and_then(|id| {
                self.profile_summaries
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.name.clone())
            })
            .unwrap_or_else(|| t("connections_ui.default_profile_unset"));
        let default_select = self.ui_select_control(
            p,
            "connections-default-profile",
            default_name,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::DefaultProfile,
            false,
            cx,
        );
        let default_row = FormRow::new(t("connections_ui.default_profile"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(default_select)
            .render(p);

        let filter_entity = self.ui_input("page.filter");
        let search = div()
            .flex_1()
            .min_w(gpui::rems(0.0))
            .child(search_input_box_with_id(
                p,
                "connections-filter-box",
                filter_entity,
            ));

        let new_bounds = self.connections_ui.new_button_bounds.clone();
        let open_new_menu = self.connections_ui.new_menu_open;
        let new_button = button(
            p,
            "connections-new",
            t("connections_ui.new"),
            ButtonOptions {
                variant: ButtonVariant::Primary,
                icon: Some("plus"),
                trailing_icon: Some("caret-down"),
                expanded: Some(open_new_menu),
                toggle_on_press: true,
                ..Default::default()
            },
            cx,
            |this, _window, cx| {
                this.connections_ui.dropdown = None;
                this.connections_ui.new_menu_open = !this.connections_ui.new_menu_open;
                cx.notify();
            },
        );
        let new_wrap = div()
            .flex_shrink_0()
            .child(new_button)
            .on_children_prepainted(move |bounds, _window, _cx| {
                if let Some(b) = bounds.first() {
                    *new_bounds.borrow_mut() = Some(*b);
                }
            });

        // `section_card` inserts the row divider directly above this row; match
        // FormRow vertical padding so the divider keeps breathing room above
        // the filter input and New button instead of touching them.
        let filter_row = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceMd))
            .w_full()
            .py(p.metric_rem(MetricsKey::RowPaddingY))
            .child(search)
            .child(new_wrap);
        let top_card = section_card(p, None, vec![default_row, filter_row.into_any_element()]);

        let groups = self.ui_build_group_renders();
        let mut list_children: Vec<AnyElement> = Vec::new();
        for group in groups {
            list_children.push(self.render_ui_group_header_real(&group, p, cx));
            if self.connections_ui.collapsed.contains(&group.id) {
                continue;
            }
            for profile in &group.profiles {
                list_children.push(self.render_ui_profile_row_real(
                    profile,
                    group.depth,
                    p,
                    cx,
                ));
            }
        }
        let list = if list_children.is_empty() {
            let title = if self.connections_ui.filter.trim().is_empty() {
                t("connections.empty")
            } else {
                t("connections.no_matching")
            };
            div()
                .id("connections-list")
                .w_full()
                .child(info_card(p, "terminal", title, String::new(), None))
                .into_any_element()
        } else {
            div()
                .id("connections-list")
                .w_full()
                .child(section_card(p, None, list_children))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(top_card)
            .child(list)
            .into_any_element()
    }

    pub(in crate::gpu_app) fn render_ui_group_header_real(
        &mut self,
        group: &UiGroupRender,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let collapsed = self.connections_ui.collapsed.contains(&group.id);
        let group_name = group.name.clone();
        let group_id = group.id.clone();
        let indent =
            p.metric(MetricsKey::ListRowPaddingX) + group.depth * p.metric(MetricsKey::SpaceMd);
        let group_row_id = SharedString::from(format!("conn-ui-group-{}", group.id));
        let mut row = div()
            .id(group_row_id.clone())
            .accessibility_id(group_row_id)
            .test_support()
            .group("conn-group-hover")
            .role(Role::Button)
            .aria_label(group.name.clone())
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .h(p.metric_rem(MetricsKey::ListGroupHeight))
            .pl(rp(indent))
            .pr(p.metric_rem(MetricsKey::ListRowPaddingX))
            .rounded(p.metric_rem(MetricsKey::RadiusMd))
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                if !this.connections_ui.collapsed.remove(&group_id) {
                    this.connections_ui.collapsed.insert(group_id.clone());
                }
                cx.notify();
            }))
            .child(ui_icon_inline(
                if collapsed { "folder" } else { "folder-open" },
                p,
                p.text_muted,
            ))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(group.name.clone())),
            )
            .child(div().flex_1());
        if group.editable {
            let edit_id = group.id.clone();
            row = row.child(icon_button(
                p,
                SharedString::from(format!("conn-edit-group-{}", group.id)),
                "pencil",
                IconButtonOptions {
                    tooltip: Some(t("connections.edit")),
                    aria_label: Some(t("connections.edit")),
                    group_hover: Some("conn-group-hover"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_open_group_modal(Some(edit_id.clone()), cx);
                },
            ));
            let del_id = group.id.clone();
            let del_name = group_name.clone();
            row = row.child(icon_button(
                p,
                SharedString::from(format!("conn-del-group-{}", group.id)),
                "trash",
                IconButtonOptions {
                    tooltip: Some(t("connections_ui.delete")),
                    aria_label: Some(t("connections_ui.delete")),
                    group_hover: Some("conn-group-hover"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    let groups = this.ui_groups_map();
                    let mut target_ids: HashSet<String> = HashSet::new();
                    target_ids.insert(del_id.clone());
                    loop {
                        let before = target_ids.len();
                        for g in groups.values() {
                            if target_ids.contains(g.parent.trim()) {
                                target_ids.insert(g.id.clone());
                            }
                        }
                        if target_ids.len() == before {
                            break;
                        }
                    }
                    let profile_ids: Vec<String> = this
                        .ui_build_group_renders()
                        .into_iter()
                        .filter(|g| target_ids.contains(&g.id))
                        .flat_map(|g| g.profiles.into_iter().map(|p| p.id))
                        .collect();
                    let mut group_ids: Vec<String> = target_ids.into_iter().collect();
                    group_ids.sort();
                    this.connections_ui.delete_group = Some(UiDeleteGroup {
                        id: del_id.clone(),
                        name: del_name.clone(),
                        has_profiles: !profile_ids.is_empty(),
                        profile_ids,
                        group_ids,
                    });
                    cx.notify();
                },
            ));
        }
        row.into_any_element()
    }

    pub(in crate::gpu_app) fn render_ui_profile_row_real(
        &mut self,
        profile: &UiProfileRender,
        depth: f32,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.clone();
        let name = profile.name.clone();
        let id = profile.id.clone();
        let profile_row_id = SharedString::from(format!("conn-row-{}", profile.id));
        let indent = p.metric(MetricsKey::ListRowPaddingX)
            + p.metric(MetricsKey::SpaceMd)
            + depth * p.metric(MetricsKey::SpaceMd);
        let mut row = div()
            .id(profile_row_id.clone())
            .accessibility_id(profile_row_id)
            .test_support()
            .group("conn-row")
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .h(p.metric_rem(MetricsKey::ListRowHeight))
            .flex_shrink_0()
            .pl(rp(indent))
            .pr(p.metric_rem(MetricsKey::ListRowPaddingX))
            .rounded(p.metric_rem(MetricsKey::RadiusMd))
            .opacity(if profile.hidden { 0.55 } else { 1.0 })
            .hover(|s| s.bg(p.bg_hover));
        let template = profile.template;
        if let Some(tpl) = template {
            row = row.cursor_pointer().on_click(cx.listener(
                move |this, _: &ClickEvent, _window, cx| {
                    this.ui_open_template_opts(tpl.kind, Some(tpl), cx);
                },
            ));
        } else if !profile.read_only {
            let edit_id = id.clone();
            row = row.cursor_pointer().on_click(cx.listener(
                move |this, _: &ClickEvent, _window, cx| {
                    this.ui_open_edit_profile(&edit_id.clone(), cx);
                },
            ));
        }
        row = row
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(p.metric_rem(MetricsKey::IconSizeNav))
                    .h(p.metric_rem(MetricsKey::IconSizeNav))
                    .flex_shrink_0()
                    .child(shell_badge(profile.icon, Some(&theme),
                        None,
                        None,
                    )),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(p.metric_rem(MetricsKey::ControlWidth))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(name.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .truncate()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(profile.description.clone())),
            );
        let mut actions = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::ListActionGap))
            .flex_shrink_0();
        let play_id = id.clone();
        let launch_label = if template.is_some() {
            t("connections_ui.new_config")
        } else {
            t("connections_ui.launch")
        };
        actions = actions.child(icon_button(
            p,
            SharedString::from(format!("conn-play-{}", profile.id)),
            "play",
            IconButtonOptions {
                tooltip: Some(launch_label.clone()),
                aria_label: Some(launch_label),
                group_hover: Some("conn-row"),
                ..Default::default()
            },
            cx,
            move |this, _window, cx| {
                cx.stop_propagation();
                if let Some(tpl) = template {
                    this.ui_open_template_opts(tpl.kind, Some(tpl), cx);
                } else {
                    this.open_session_for_profile(&play_id.clone(), cx);
                }
            },
        ));
        let dup_id = id.clone();
        let dup_label = t("connections_ui.duplicate");
        actions = actions.child(icon_button(
            p,
            SharedString::from(format!("conn-dup-{}", profile.id)),
            "copy",
            IconButtonOptions {
                tooltip: Some(dup_label.clone()),
                aria_label: Some(dup_label),
                group_hover: Some("conn-row"),
                ..Default::default()
            },
            cx,
            move |this, _window, cx| {
                cx.stop_propagation();
                if let Some(tpl) = template {
                    this.ui_open_template_opts(tpl.kind, Some(tpl), cx);
                } else {
                    this.ui_open_duplicate_profile(&dup_id.clone(), cx);
                }
            },
        ));
        if template.is_none() {
            let eye_id = id.clone();
            let eye_label = if profile.hidden {
                t("connections_ui.show")
            } else {
                t("connections_ui.hide")
            };
            actions = actions.child(icon_button(
                p,
                SharedString::from(format!("conn-eye-{}", profile.id)),
                if profile.hidden { "eye" } else { "eye-slash" },
                IconButtonOptions {
                    tooltip: Some(eye_label.clone()),
                    aria_label: Some(eye_label),
                    group_hover: Some("conn-row"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_toggle_blacklist(&eye_id.clone(), cx);
                },
            ));
        }
        if !profile.read_only {
            let del_id = id.clone();
            let del_name = name.clone();
            let del_label = t("connections_ui.delete");
            actions = actions.child(icon_button(
                p,
                SharedString::from(format!("conn-del-{}", profile.id)),
                "trash",
                IconButtonOptions {
                    tooltip: Some(del_label.clone()),
                    aria_label: Some(del_label),
                    group_hover: Some("conn-row"),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_ask_delete_profile(&del_id.clone(), del_name.clone(), cx);
                },
            ));
        }
        row = row.child(actions);
        if profile.error_count > 0 || profile.warning_count > 0 {
            let color = if profile.error_count > 0 {
                p.danger
            } else {
                p.warning
            };
            row = row.child(ui_icon_inline("alert", p, color));
        }
        if let Some(profile_badge) = profile.badge {
            row = row.child(profile_badge.render(p));
        }
        row.into_any_element()
    }

    pub(in crate::gpu_app) fn render_ui_advanced_tab_real(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let global = self.ui_global_profiles_ui();
        let control_width = p.metric(MetricsKey::SelectWidth);
        let recent_input = self.ui_text_input(p, "advanced.show_recent", false);
        let mut row_recent = FormRow::new(t("connections_ui.advanced_recent"))
            .description(t("connections_ui.advanced_recent_desc"))
            .width(control_width)
            .control(div().w(p.metric_rem(MetricsKey::SelectWidth)).child(recent_input));
        if let Some(error) = self.connections_ui.advanced_recent_error.clone() {
            row_recent = row_recent.errors(vec![(error, true)]);
        }
        let row_recent = row_recent.render(p);

        let show_builtin = global.show_builtin;
        let builtin_toggle = toggle_switch(
            "ui-advanced-builtin",
            p,
            show_builtin,
            cx,
            |this, cx| {
                let next = !this.ui_global_profiles_ui().show_builtin;
                this.ui_patch_global(
                    cx,
                    vec![FieldPatch::bool("profiles.show_builtin", next)],
                    true,
                );
                this.rebuild_picker_items();
            },
        );
        let row_builtin = FormRow::new(t("connections_ui.advanced_builtin"))
            .description(t("connections_ui.advanced_builtin_desc"))
            .width(control_width)
            .control(builtin_toggle)
            .render(p);

        let ident_value = match global.terminal_identification.as_deref() {
            Some("cygwin") => t("connections_ui.ident_cygwin"),
            _ => t("connections_ui.ident_wt"),
        };
        let ident = self.ui_select_control(
            p,
            "ui-select-TerminalId",
            ident_value,
            control_width,
            DropdownKind::TerminalId,
            false,
            cx,
        );
        let row_ident = if cfg!(target_os = "windows") {
            FormRow::new(t("connections_ui.advanced_ident"))
                .description(t("connections_ui.advanced_ident_desc"))
                .width(control_width)
                .control(ident)
                .render(p)
        } else {
            div().into_any_element()
        };

        let quick_value = match global.default_quick_connect.as_deref() {
            Some("telnet") => t("connections.badge.telnet"),
            Some("serial") => t("connections.badge.serial"),
            _ => t("connections.badge.ssh"),
        };
        let quick = self.ui_select_control(
            p,
            "ui-select-QuickConnect",
            quick_value,
            control_width,
            DropdownKind::QuickConnect,
            false,
            cx,
        );
        let row_quick = FormRow::new(t("connections_ui.advanced_quick"))
            .description(t("connections_ui.advanced_quick_desc"))
            .width(control_width)
            .control(quick)
            .render(p);

        let general_card = section_card(p, None, vec![row_recent, row_builtin, row_ident, row_quick]);

        let providers = [
            (UiKind::Local, "conn-def-local", "connections_ui.provider_local"),
            (UiKind::Ssh, "conn-def-ssh", "connections_ui.provider_ssh"),
            (
                UiKind::Serial,
                "conn-def-serial",
                "connections_ui.provider_serial",
            ),
            (
                UiKind::Telnet,
                "conn-def-telnet",
                "connections_ui.provider_telnet",
            ),
            (UiKind::Wsl, "conn-def-wsl", "connections_ui.provider_wsl"),
        ];
        let mut rows: Vec<AnyElement> = Vec::new();
        for (kind, group_name, key) in providers {
            let label = t(key);
            let kind_id = kind.id();
            let restore_label = t("connections_ui.restore_defaults");
            let restore = icon_button(
                p,
                SharedString::from(format!("ui-default-restore-{}", kind_id)),
                "trash",
                IconButtonOptions {
                    tooltip: Some(restore_label.clone()),
                    aria_label: Some(restore_label),
                    group_hover: Some(group_name),
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| {
                    cx.stop_propagation();
                    this.ui_patch_global(
                        cx,
                        vec![FieldPatch::remove(format!("profiles.defaults.{kind_id}"))],
                        true,
                    );
                },
            );
            let def_row_id = SharedString::from(format!("ui-default-row-{}", kind_id));
            rows.push(
                div()
                    .id(def_row_id.clone())
                    .accessibility_id(def_row_id)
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
                        this.connections_ui.group_modal = None;
                        this.ui_open_defaults_modal(kind, DefaultsTarget::Global, cx);
                    }))
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                            .text_color(p.text_primary)
                            .child(SharedString::from(label)),
                    )
                    .child(restore)
                    .into_any_element(),
            );
        }
        let desc_row = div()
            .pb(p.metric_rem(MetricsKey::SpaceXs))
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .text_color(p.text_muted)
            .child(SharedString::from(t("connections_ui.defaults_desc")));
        rows.insert(0, desc_row.into_any_element());
        let defaults_title = t("connections_ui.defaults_title");
        let defaults_card = section_card(p, Some(defaults_title.as_str()), rows);

        div()
            .id("connections-advanced-scroll")
            .flex()
            .flex_col()
            .w_full()
            .child(general_card)
            .child(defaults_card)
            .into_any_element()

    }
    pub(in crate::gpu_app) fn render_connections_ui_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ui_inputs_prepare(window, cx);
        let p = self.palette();
        let page_tab = self.connections_ui.page_tab;

        let tabs = tab_strip(
            &p,
            vec![
                TabStripItem::new(
                    "connections-tab-configs",
                    t("connections_ui.tab_profiles"),
                    page_tab == UiPageTab::Configs,
                    |this, _window, cx| {
                        this.connections_ui.page_tab = UiPageTab::Configs;
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.dropdown = None;
                        this.connections_ui.advanced_recent_error = None;
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ),
                TabStripItem::new(
                    "connections-tab-advanced",
                    t("connections_ui.tab_advanced"),
                    page_tab == UiPageTab::Advanced,
                    |this, _window, cx| {
                        this.connections_ui.page_tab = UiPageTab::Advanced;
                        this.connections_ui.new_menu_open = false;
                        this.connections_ui.dropdown = None;
                        this.connections_ui.advanced_recent_error = None;
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                ),
            ],
            cx,
        );

        let body = match page_tab {
            UiPageTab::Configs => self.render_ui_configs_tab_real(&p, cx),
            UiPageTab::Advanced => self.render_ui_advanced_tab_real(&p, cx),
        };

        PageShell::new(t("connections.title"))
            .child(div().mb(p.metric_rem(MetricsKey::SpaceLg)).child(tabs))
            .child(body)
            .render(&p)
    }
}
