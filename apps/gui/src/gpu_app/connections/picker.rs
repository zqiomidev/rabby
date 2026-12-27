//! Connections picker entries, keyboard confirmation and modal picker layer.


use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, ClickEvent,
    Context, FontWeight, IntoElement,
    ParentElement, Role, SharedString,
    Styled as _,
};
use gpui_kit::TestSupportExt as _;

use super::super::profile_icons::{badge as shell_badge, kind_for, ShellIconKind};
use super::super::widgets::*;
use super::super::util::{rp, Palette};
use super::super::GuiApp;
use crate::config_file_edit::{
    connection_kind_from_meta, describe_connection, profile_origin, ConnectionKind,
    ConnectionOrigin,
};
use crate::i18n::t;

use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::gpu_app) enum PickerSection {
    Template,
    Existing,
}

#[derive(Clone)]
pub(in crate::gpu_app) struct UiPickerEntry {
    pub(in crate::gpu_app) section: PickerSection,
    pub(in crate::gpu_app) template: Option<&'static BuiltinTemplate>,
    pub(in crate::gpu_app) profile_id: Option<String>,
    pub(in crate::gpu_app) title: String,
    pub(in crate::gpu_app) description: String,
    pub(in crate::gpu_app) icon: ShellIconKind,
    pub(in crate::gpu_app) badge: Option<UiBadge>,
}

// ---------------------------------------------------------------------------
// Real page rendering
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub(in crate::gpu_app) struct UiProfileRender {
    pub(in crate::gpu_app) id: String,
    pub(in crate::gpu_app) name: String,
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

impl GuiApp {
    pub(in crate::gpu_app) fn ui_picker_entries(&self) -> Vec<UiPickerEntry> {
        let mut out = Vec::new();
        for template in BUILTIN_TEMPLATES {
            out.push(UiPickerEntry {
                section: PickerSection::Template,
                template: Some(template),
                profile_id: None,
                title: t(template.name_key),
                description: String::new(),
                icon: template.icon,
                badge: Some(template.badge_kind),
            });
        }
        let global = self.ui_global_profiles_ui();
        let show_builtin = global.show_builtin;
        let groups = self.ui_groups_map();
        for summary in &self.profile_summaries {
            if super::super::is_platform_duplicate_bash(&summary.id)
                || global.blacklist.iter().any(|id| id == &summary.id)
            {
                continue;
            }
            let meta = self.profile_meta.get(&summary.id);
            let origin = profile_origin(
                &summary.id,
                summary.auto,
                meta.and_then(|m| m.path.as_deref()),
            );
            let is_builtin = summary.auto
                || meta
                    .and_then(|m| m.path.as_deref())
                    .is_some_and(|path| {
                        path.starts_with("builtin://") || path.starts_with("auto://")
                    });
            if !show_builtin && is_builtin {
                continue;
            }
            let kind = connection_kind_from_meta(meta);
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
            let mut title = summary.name.clone();
            if let Some(group_id) = meta.and_then(|m| m.group.as_deref()) {
                if let Some(group) = groups.get(group_id) {
                    title = format!("{} / {}", group.name, summary.name);
                }
            } else if origin == ConnectionOrigin::AutoSsh {
                title = format!(
                    "{} / {}",
                    t("connections_ui.group_ssh_config"),
                    summary.name
                );
            }
            let description = describe_connection(meta, kind, &summary.id);
            let description = if description.is_empty() {
                meta.and_then(|m| m.description.clone()).unwrap_or_default()
            } else {
                description
            };
            out.push(UiPickerEntry {
                section: PickerSection::Existing,
                template: None,
                profile_id: Some(summary.id.clone()),
                title,
                description,
                icon,
                badge,
            });
        }
        out
    }

    pub(in crate::gpu_app) fn ui_picker_filtered_entries(&self) -> Vec<UiPickerEntry> {
        let query = self.connections_ui.picker_query.trim().to_ascii_lowercase();
        self.ui_picker_entries()
            .into_iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.title.to_ascii_lowercase().contains(&query)
                    || entry.description.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    pub(in crate::gpu_app) fn ui_picker_confirm(&mut self, idx: usize, cx: &mut Context<Self>) {
        let entries = self.ui_picker_filtered_entries();
        let Some(entry) = entries.get(idx) else {
            return;
        };
        let entry = entry.clone();
        self.connections_ui.picker_open = false;
        self.connections_ui.picker_selected = 0;
        match entry.section {
            PickerSection::Template => {
                if let Some(template) = entry.template {
                    self.ui_open_template_opts(template.kind, Some(template), cx);
                }
            }
            PickerSection::Existing => {
                if let Some(id) = entry.profile_id {
                    self.ui_open_duplicate_profile(&id, cx);
                }
            }
        }
    }

    pub(in crate::gpu_app) fn render_ui_picker_layer_real(
        &mut self,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entries = self.ui_picker_filtered_entries();
        let selected = self
            .connections_ui
            .picker_selected
            .min(entries.len().saturating_sub(1));
        let theme = self.theme.clone();
        let search_input = self.ui_input("picker.search");
        let search = input_box_styled(
            p,
            search_input,
            InputBoxStyle {
                id: Some(SharedString::from("cu-input:picker.search")),
                accent: true,
                ..Default::default()
            },
        );

        let mut list_children: Vec<AnyElement> = Vec::new();
        let mut last_section: Option<PickerSection> = None;
        let mut rendered_any = false;
        for (idx, entry) in entries.iter().enumerate() {
            if last_section != Some(entry.section) {
                last_section = Some(entry.section);
                let header_key = match entry.section {
                    PickerSection::Template => "connections_ui.picker_template",
                    PickerSection::Existing => "connections_ui.picker_duplicate",
                };
                list_children.push(
                    div()
                        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                        .pt(p.metric_rem(MetricsKey::SpaceSm))
                        .pb(p.metric_rem(MetricsKey::SpaceXs))
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_secondary)
                        .child(SharedString::from(t(header_key)))
                        .into_any_element(),
                );
            }
            rendered_any = true;
            let is_selected = idx == selected;
            let text_color = if is_selected {
                p.text_inverse
            } else {
                p.text_primary
            };
            let desc_color = if is_selected {
                p.text_inverse
            } else {
                p.text_muted
            };
            let picker_row_id = SharedString::from(format!("connections-picker-row-{idx}"));
            let mut row = div()
                .id(picker_row_id.clone())
                .accessibility_id(picker_row_id)
                .test_support()
                .role(Role::Button)
                .aria_label(entry.title.clone())
                .aria_selected(is_selected)
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .h(p.metric_rem(MetricsKey::ListRowHeight))
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .rounded(p.metric_rem(MetricsKey::RadiusMd))
                .cursor_pointer()
                .bg(if is_selected {
                    p.bg_selection
                } else {
                    p.bg_elevated
                })
                .hover(move |s| {
                    if is_selected {
                        s
                    } else {
                        s.bg(p.bg_hover)
                    }
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.connections_ui.picker_selected = idx;
                    this.ui_picker_confirm(idx, cx);
                }))
                .child(shell_badge(entry.icon, Some(&theme),
                    None,
                    None,
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(p.metric_rem(MetricsKey::ControlWidth))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TextBody))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_color)
                        .child(SharedString::from(entry.title.clone())),
                );
            if !entry.description.is_empty() {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(gpui::rems(0.0))
                        .truncate()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(desc_color)
                        .child(SharedString::from(entry.description.clone())),
                );
            } else {
                row = row.child(div().flex_1());
            }
            if let Some(entry_badge) = entry.badge {
                if !is_selected {
                    row = row.child(entry_badge.render(p));
                }
            }
            if is_selected {
                row = row.child(key_badge(p, "ENTER", Some("arrow-right")));
            }
            list_children.push(row.into_any_element());
        }
        if !rendered_any {
            list_children.push(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .py(p.metric_rem(MetricsKey::SpaceXl))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("picker.no_matching")))
                    .into_any_element(),
            );
        }

        let list_max_height = Dialog::body_max_height(
            p,
            false,
            p.metric(MetricsKey::ControlHeight) + p.metric(MetricsKey::SpaceSm),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(div().flex_shrink_0().child(search))
            .child(
                div()
                    .id("connections-picker-list")
                    .max_h(rp(list_max_height))
                    .overflow_y_scroll()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_shrink_0()
                            .w_full()
                            .children(list_children),
                    ),
            );
        let max_height = (vh - p.metric(MetricsKey::SpaceLg) * 2.0)
            .min(p.metric(MetricsKey::DialogMaxHeight));
        Dialog::new("connections-picker")
            .title(t("connections_ui.new_config"))
            .width(DialogWidth::Overlay)
            .max_height(max_height)
            .body(body)
            .on_close(|this, _window, cx| {
                this.connections_ui.picker_open = false;
                this.connections_ui.picker_selected = 0;
                this.connections_ui.sync_inputs = true;
                cx.notify();
            })
            .render(p, vw, vh, cx)
    }
}
