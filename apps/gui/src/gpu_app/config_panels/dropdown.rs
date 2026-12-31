//! Config panels — dropdown.

use super::*;
use rabby_profile::model::QuickCommandNewline;

impl GuiApp {
    pub(in crate::gpu_app) fn set_log_tab(&mut self, tab: LogTab, cx: &mut Context<Self>) {
        self.settings_ui.config_panels.log_tab = tab;
        self.settings_ui.config_panels.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn set_hl_tab(&mut self, tab: HighlightTab, cx: &mut Context<Self>) {
        self.settings_ui.config_panels.hl_tab = tab;
        self.settings_ui.config_panels.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn set_cmd_tab(&mut self, tab: CommandTab, cx: &mut Context<Self>) {
        self.settings_ui.config_panels.cmd_tab = tab;
        self.settings_ui.config_panels.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn toggle_panel_dropdown(&mut self, kind: PanelDropdown, cx: &mut Context<Self>) {
        let panels = &mut self.settings_ui.config_panels;
        panels.dropdown = if panels.dropdown.as_ref() == Some(&kind) {
            None
        } else {
            Some(kind)
        };
        cx.notify();
    }

    /// User profile groups from the current global document
    /// (`profiles.groups`) followed by the fixed virtual groups (`sshconfig`,
    /// `builtin`; omitted when they have no real sessions). Fixed groups are
    /// display/binding groups only (not editable or deletable).
    pub(in crate::gpu_app) fn panel_profile_groups(&self) -> Vec<PanelGroup> {
        let yaml = self.ui_global_yaml();
        let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(&yaml) else {
            return Vec::new();
        };
        let groups = value
            .get("profiles")
            .and_then(|profiles| profiles.get("groups"))
            .and_then(|groups| groups.as_mapping());
        let mut out: Vec<PanelGroup> = groups
            .map(|groups| {
                groups
                    .iter()
                    .filter_map(|(key, group)| {
                        let id = key.as_str()?.trim();
                        if id.is_empty() || rabby_profile::is_virtual_profile_group(id) {
                            return None;
                        }
                        let name = group
                            .get("name")
                            .and_then(|name| name.as_str())
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .unwrap_or(id)
                            .to_string();
                        let color = group
                            .get("color")
                            .and_then(|color| color.as_str())
                            .unwrap_or("")
                            .to_string();
                        Some(PanelGroup {
                            id: id.to_string(),
                            name,
                            color,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        for (key, label_key) in [
            (
                rabby_profile::VIRTUAL_PROFILE_GROUP_SSHCONFIG,
                "connections_ui.group_ssh_config",
            ),
            (
                rabby_profile::VIRTUAL_PROFILE_GROUP_BUILTIN,
                "connections_ui.group_builtin",
            ),
        ] {
            let has_sessions = self
                .bindable_sessions()
                .iter()
                .any(|(id, _)| self.profile_binding_group(id).as_deref() == Some(key));
            if has_sessions {
                out.push(PanelGroup {
                    id: key.to_string(),
                    name: t(label_key),
                    color: String::new(),
                });
            }
        }
        out
    }

    pub(in crate::gpu_app) fn panel_session_group(&self, profile_id: &str) -> Option<String> {
        self.profile_binding_group(profile_id)
    }

    /// Bindable sessions whose Profile belongs to `group_id` (`None` = ungrouped).
    pub(in crate::gpu_app) fn panel_group_sessions(&self, group_id: Option<&str>) -> Vec<(String, String)> {
        self.bindable_sessions()
            .into_iter()
            .filter(|(id, _)| self.profile_binding_group(id).as_deref() == group_id)
            .collect()
    }

    pub(super) fn panel_dropdown_options(&self, kind: &PanelDropdown) -> Vec<DropdownItem> {
        let item = |label: String, selected: bool| DropdownItem {
            label,
            description: None,
            selected,
            header: false,
        };
        match kind {
            PanelDropdown::LogFormat => {
                let current = self.settings_ui.config_panels.logging.sessions_format.as_str();
                ["raw", "text", "jsonl"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogTimezone => {
                let current = self.settings_ui.config_panels.logging.timezone.as_str();
                ["local", "utc"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogSchedule => {
                let current = self
                    .settings_ui
                    .config_panels
                    .logging
                    .sessions_schedule
                    .as_str();
                ["hourly", "daily", "weekly", "none"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogLevel => {
                let current = self.settings_ui.config_panels.logging.level.as_str();
                ["trace", "debug", "info", "warn", "error"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogScope => {
                let current = self.settings_ui.config_panels.logging.sessions_scope.as_str();
                ["output", "input", "both"]
                    .into_iter()
                    .map(|value| item(t_o(value), value == current))
                    .collect()
            }
            PanelDropdown::LogStripAnsi => {
                let current = self.settings_ui.config_panels.logging.sessions_strip_ansi;
                vec![
                    item(t("settings.logging.opt.ansi_strip"), current),
                    item(t("settings.logging.opt.ansi_keep"), !current),
                ]
            }
            PanelDropdown::CmdNewline => {
                let current = self.quick_commands_store.newline();
                [
                    (
                        QuickCommandNewline::Auto,
                        t("settings.quick_commands.newline_option.auto"),
                    ),
                    (
                        QuickCommandNewline::Cr,
                        t("settings.quick_commands.newline_option.cr"),
                    ),
                    (
                        QuickCommandNewline::Crlf,
                        t("settings.quick_commands.newline_option.crlf"),
                    ),
                    (
                        QuickCommandNewline::Lf,
                        t("settings.quick_commands.newline_option.lf"),
                    ),
                ]
                .into_iter()
                .map(|(value, label)| item(label, value == current))
                .collect()
            }
            PanelDropdown::HlGroup(group_key) => {
                let profile_ids: Vec<String> = self
                    .panel_group_sessions(if group_key == "__ungrouped" {
                        None
                    } else {
                        Some(group_key.as_str())
                    })
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                let common = highlight_common_binding_scheme(&self.settings, &profile_ids);
                let mut out = vec![item(self.highlight_default_group_name(), common.is_none())];
                for (id, group) in &self.settings.highlight_groups {
                    let name = if group.name.trim().is_empty() {
                        id.clone()
                    } else {
                        group.name.clone()
                    };
                    out.push(item(name, common.as_deref() == Some(id.as_str())));
                }
                out
            }
            PanelDropdown::HlSession(profile_id) => {
                let bound = self
                    .settings
                    .highlight_bindings
                    .get(profile_id)
                    .map(|id| id.trim().to_string())
                    .filter(|id| !id.is_empty() && id != rabby_logging::DEFAULT_HIGHLIGHT_GROUP);
                let default_label = self.highlight_default_group_name();
                let mut out = vec![item(default_label, bound.is_none())];
                for (id, group) in &self.settings.highlight_groups {
                    let name = if group.name.trim().is_empty() {
                        id.clone()
                    } else {
                        group.name.clone()
                    };
                    out.push(item(name, bound.as_deref() == Some(id.as_str())));
                }
                out
            }
            PanelDropdown::CmdGroup(group_id) => {
                let file = self.quick_commands_store.profile();
                let bound = file
                    .groups
                    .iter()
                    .find(|group| group.groups.iter().any(|id| id == group_id))
                    .map(|group| group.id.clone());
                let mut out = vec![item(
                    t("settings.common.default_group"),
                    bound.is_none() || bound.as_deref() == Some(file.default_group.as_str()),
                )];
                for group in &file.groups {
                    if group.id == file.default_group {
                        continue;
                    }
                    out.push(item(
                        group.name.clone(),
                        bound.as_deref() == Some(group.id.as_str()),
                    ));
                }
                out
            }
            PanelDropdown::CmdSession(profile_id) => {
                let file = self.quick_commands_store.profile();
                let bound = file
                    .groups
                    .iter()
                    .find(|group| group.sessions.iter().any(|id| id == profile_id))
                    .map(|group| group.id.clone());
                let fallback = if self.panel_session_group(profile_id).is_some() {
                    t("settings.common.follow_group")
                } else {
                    t("settings.common.default_group")
                };
                let mut out = vec![item(fallback, bound.is_none())];
                for group in &file.groups {
                    out.push(item(
                        group.name.clone(),
                        bound.as_deref() == Some(group.id.as_str()),
                    ));
                }
                out
            }
            PanelDropdown::TriggerMatchType => {
                let current = self
                    .settings_ui
                    .config_panels
                    .triggers
                    .rule_dialog
                    .as_ref()
                    .map(|d| d.match_type)
                    .unwrap_or(rabby_profile::model::TriggerMatchType::Text);
                vec![
                    item(
                        t("settings.triggers.match_type.text"),
                        current == rabby_profile::model::TriggerMatchType::Text,
                    ),
                    item(
                        t("settings.triggers.match_type.regex"),
                        current == rabby_profile::model::TriggerMatchType::Regex,
                    ),
                ]
            }
            PanelDropdown::TriggerMatchStart => {
                let current = self
                    .settings_ui
                    .config_panels
                    .triggers
                    .rule_dialog
                    .as_ref()
                    .map(|d| d.match_start)
                    .unwrap_or(rabby_profile::model::TriggerMatchStart::LineStart);
                vec![
                    item(
                        t("settings.triggers.match_start.line_start"),
                        current == rabby_profile::model::TriggerMatchStart::LineStart,
                    ),
                    item(
                        t("settings.triggers.match_start.anywhere"),
                        current == rabby_profile::model::TriggerMatchStart::Anywhere,
                    ),
                ]
            }
            PanelDropdown::TriggerPreset => {
                let selected = self
                    .settings_ui
                    .config_panels
                    .triggers
                    .rule_dialog
                    .as_ref()
                    .and_then(|dialog| dialog.selected_preset.clone());
                rabby_trigger::TRIGGER_PRESETS
                    .iter()
                    .map(|preset| {
                        item(preset_label(preset.id), selected.as_deref() == Some(preset.id))
                    })
                    .collect()
            }
        }
    }

    pub(super) fn apply_panel_dropdown_choice(
        &mut self,
        kind: &PanelDropdown,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.config_panels.dropdown = None;
        match kind {
            PanelDropdown::LogFormat => {
                const VALUES: [&str; 3] = ["raw", "text", "jsonl"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.sessions_format =
                        (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogTimezone => {
                const VALUES: [&str; 2] = ["local", "utc"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.timezone = (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogSchedule => {
                const VALUES: [&str; 4] = ["hourly", "daily", "weekly", "none"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.sessions_schedule =
                        (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogLevel => {
                const VALUES: [&str; 5] = ["trace", "debug", "info", "warn", "error"];
                if let Some(value) = VALUES.get(index) {
                    self.settings_ui.config_panels.logging.level = (*value).to_string();
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogScope => {
                const VALUES: [&str; 3] = ["output", "input", "both"];
                if let Some(value) = VALUES.get(index) {
                    let logging = &mut self.settings_ui.config_panels.logging;
                    logging.sessions_scope = (*value).to_string();
                    logging.terminal_input = matches!(*value, "input" | "both");
                }
                self.commit_logging(cx);
            }
            PanelDropdown::LogStripAnsi => {
                self.settings_ui.config_panels.logging.sessions_strip_ansi = index == 0;
                self.commit_logging(cx);
            }
            PanelDropdown::CmdNewline => {
                const VALUES: [QuickCommandNewline; 4] = [
                    QuickCommandNewline::Auto,
                    QuickCommandNewline::Cr,
                    QuickCommandNewline::Crlf,
                    QuickCommandNewline::Lf,
                ];
                if let Some(value) = VALUES.get(index).copied() {
                    let mut file = self.quick_commands_store.profile();
                    file.newline = value;
                    self.commit_quick_commands_profile(
                        file,
                        QuickCommandsSaveAction::UiState,
                        cx,
                    );
                }
            }
            PanelDropdown::HlGroup(group_key) => {
                let ids: Vec<String> = self.settings.highlight_groups.keys().cloned().collect();
                let target = if index == 0 {
                    rabby_logging::DEFAULT_HIGHLIGHT_GROUP.to_string()
                } else {
                    ids.get(index - 1).cloned().unwrap_or_default()
                };
                if !target.is_empty() {
                    let profile_ids: Vec<String> = self
                        .panel_group_sessions(if group_key == "__ungrouped" {
                            None
                        } else {
                            Some(group_key.as_str())
                        })
                        .into_iter()
                        .map(|(id, _)| id)
                        .collect();
                    let mut changed = false;
                    for id in &profile_ids {
                        changed |= set_highlight_profile_binding(&mut self.settings, id, &target);
                    }
                    if changed {
                        self.commit_highlights(cx);
                    }
                }
            }
            PanelDropdown::HlSession(profile_id) => {
                let ids: Vec<String> = self.settings.highlight_groups.keys().cloned().collect();
                let target = if index == 0 {
                    rabby_logging::DEFAULT_HIGHLIGHT_GROUP.to_string()
                } else {
                    ids.get(index - 1).cloned().unwrap_or_default()
                };
                if !target.is_empty() {
                    set_highlight_profile_binding(&mut self.settings, profile_id, &target);
                    self.commit_highlights(cx);
                }
            }
            PanelDropdown::CmdGroup(group_id) => {
                let mut file = self.quick_commands_store.profile();
                let ids: Vec<String> = file
                    .groups
                    .iter()
                    .filter(|group| group.id != file.default_group)
                    .map(|group| group.id.clone())
                    .collect();
                for group in &mut file.groups {
                    group.groups.retain(|id| id != group_id);
                }
                if index >= 1 && index <= ids.len() {
                    if let Some(group) = file.groups.iter_mut().find(|g| g.id == ids[index - 1]) {
                        group.groups.push(group_id.clone());
                    }
                }
                self.commit_command_groups(file, cx);
            }
            PanelDropdown::CmdSession(profile_id) => {
                let mut file = self.quick_commands_store.profile();
                let ids: Vec<String> = file.groups.iter().map(|group| group.id.clone()).collect();
                for group in &mut file.groups {
                    group.sessions.retain(|id| id != profile_id);
                }
                if index >= 1 && index <= ids.len() {
                    if let Some(group) = file.groups.iter_mut().find(|g| g.id == ids[index - 1]) {
                        group.sessions.push(profile_id.clone());
                    }
                }
                self.commit_command_groups(file, cx);
            }
            PanelDropdown::TriggerMatchType => {
                if let Some(d) = self
                    .settings_ui
                    .config_panels
                    .triggers
                    .rule_dialog
                    .as_mut()
                {
                    d.match_type = if index == 0 {
                        rabby_profile::model::TriggerMatchType::Text
                    } else {
                        rabby_profile::model::TriggerMatchType::Regex
                    };
                    d.error = None;
                }
            }
            PanelDropdown::TriggerMatchStart => {
                if let Some(d) = self
                    .settings_ui
                    .config_panels
                    .triggers
                    .rule_dialog
                    .as_mut()
                {
                    d.match_start = if index == 0 {
                        rabby_profile::model::TriggerMatchStart::LineStart
                    } else {
                        rabby_profile::model::TriggerMatchStart::Anywhere
                    };
                    d.error = None;
                }
            }
            PanelDropdown::TriggerPreset => {
                // Rendered by `render_trigger_preset_overlay` above the rule
                // editor dialog (this overlay sits below dialogs).
            }
        }
        cx.notify();
    }

    /// Anchored dropdown overlay for binding-table selects (rendered at root).
    pub(in crate::gpu_app) fn render_config_panel_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings_ui.is_open() {
            return None;
        }
        let kind = self.settings_ui.config_panels.dropdown.clone()?;
        if matches!(
            kind,
            PanelDropdown::TriggerPreset
                | PanelDropdown::TriggerMatchType
                | PanelDropdown::TriggerMatchStart
        ) {
            return None;
        }
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let options = self.panel_dropdown_options(&kind);
        let anchor = self
            .settings_ui
            .config_panels
            .dropdown_anchors
            .borrow()
            .get(&PanelAnchorKey::from_kind(&kind))
            .copied();
        let width = anchor
            .map(|bounds| f32::from(bounds.size.width))
            .unwrap_or(p.metric(MetricsKey::SelectWidth))
            .max(p.metric(MetricsKey::ControlWidthNumeric));
        let select_kind = kind.clone();
        let panel = dropdown_panel(
            &p,
            "config-panel-dropdown",
            "config-panel-dropdown-row",
            width,
            p.metric(MetricsKey::DropdownMaxHeight),
            options,
            None,
            cx,
            move |this, idx, _label, _window, cx| {
                this.apply_panel_dropdown_choice(&select_kind, idx, cx);
            },
        );
        let offset_y = p.metric(MetricsKey::DropdownOffsetY);
        let snap_margin = p.metric(MetricsKey::SpaceSm);
        let fallback_left = super::super::settings_view::settings_dropdown_fallback_left(&p);
        let fallback_top = self.top_bar_height() + p.metric(MetricsKey::SpaceMd);
        let menu = match anchor {
            Some(target) => deferred(
                anchored()
                    .attach(target, Anchor::BottomLeft)
                    .anchor(Anchor::TopLeft)
                    .offset(point(px(0.), px(offset_y)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(fallback_left), px(fallback_top)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(10)
            .into_any_element(),
        };
        let close_left = move |this: &mut GuiApp,
                               _event: &gpui::MouseDownEvent,
                               _window: &mut Window,
                               cx: &mut Context<GuiApp>| {
            // Single-toggle contract: triggers toggle on mouse-down and ignore
            // mouse-up clicks; while open this occluding backdrop owns every
            // press (including the trigger area) and only closes the panel, so
            // one press never closes and reopens the dropdown.
            this.settings_ui.config_panels.dropdown = None;
            cx.notify();
        };
        let close_right = |this: &mut GuiApp,
                           _event: &gpui::MouseDownEvent,
                           _window: &mut Window,
                           cx: &mut Context<GuiApp>| {
            this.settings_ui.config_panels.dropdown = None;
            cx.notify();
        };
        Some(
            div()
                .id("config-panel-dropdown-backdrop")
                .absolute()
                .left(rp(0.0))
                .top(rp(0.0))
                .w(px(vw))
                .h(px(vh))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(close_left))
                .on_mouse_down(MouseButton::Right, cx.listener(close_right))
                .child(menu)
                .into_any_element(),
        )
    }

    pub(in crate::gpu_app) fn panel_select(
        &self,
        p: &Palette,
        id: impl Into<SharedString>,
        label: String,
        kind: PanelDropdown,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.panel_select_state(p, id, label, kind, open, false, None, cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::gpu_app) fn panel_select_state(
        &self,
        p: &Palette,
        id: impl Into<SharedString>,
        label: String,
        kind: PanelDropdown,
        open: bool,
        disabled: bool,
        width: Option<f32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anchors = self.settings_ui.config_panels.dropdown_anchors.clone();
        let key = PanelAnchorKey::from_kind(&kind);
        anchored_select(
            p,
            id,
            label,
            Some(width.unwrap_or_else(|| p.metric(MetricsKey::SelectWidth))),
            open,
            disabled,
            false,
            key,
            anchors,
            cx,
            move |this, cx| {
                if !disabled {
                    this.toggle_panel_dropdown(kind.clone(), cx);
                }
            },
        )
    }
}

pub(super) fn panel_tabs(
    p: &Palette,
    prefix: &str,
    active: &str,
    entries: Vec<(
        &'static str,
        String,
        Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
    )>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let items = entries
        .into_iter()
        .map(|(id, label, on_click)| {
            TabStripItem::new(
                format!("config-tab-{prefix}-{id}"),
                label,
                id == active,
                move |this, _window, cx| on_click(this, cx),
            )
        })
        .collect();
    tab_strip(p, items, cx)
}

/// List row container (first row omits the top divider; rows carry their own
/// list padding).
pub(in crate::gpu_app) fn panel_row_container(p: &Palette, first: bool) -> gpui::Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full()
        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
        .py(p.metric_rem(MetricsKey::SpaceXs));
    if !first {
        row = row
            .border_t(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_default);
    }
    row
}

pub(super) fn panel_control_col(p: &Palette, control: AnyElement) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_end()
        .w(p.metric_rem(MetricsKey::SelectWidth))
        .flex_shrink_0()
        .child(control)
        .into_any_element()
}

pub(in crate::gpu_app) struct PanelBindingChild {
    pub name: String,
    pub control: AnyElement,
}

pub(in crate::gpu_app) struct PanelBindingGroup {
    /// Stable key within the panel (`profile group id` or `__ungrouped`).
    pub key: String,
    pub dot: Option<gpui::Rgba>,
    pub name: String,
    pub control: Option<AnyElement>,
    pub children: Vec<PanelBindingChild>,
}

/// Unified "scope → binding/permission" list used by session logging, highlight
/// binding, quick-command binding and MCP session access. A subtle right-hand
/// column label sits above one rounded card per profile group: tinted,
/// collapsible group header (chevron + color dot + semibold name + right
/// control), indented child session rows sharing the same control column, and a
/// separate card for ungrouped sessions. Stable row ids are required so GPUI
/// repaints hover feedback immediately when the pointer leaves a row.
pub(in crate::gpu_app) fn panel_binding_list(
    p: &Palette,
    panel_key: &'static str,
    right_header: String,
    groups: Vec<PanelBindingGroup>,
    collapsed: &HashSet<String>,
    empty_text: Option<String>,
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let dot_size = p.metric_rem(MetricsKey::SpaceSm);
    let child_pl = rp(
        p.metric(MetricsKey::ListRowPaddingX)
            + p.metric(MetricsKey::IconSizeInline)
            + p.metric(MetricsKey::SpaceSm) * 3.0,
    );
    let header = div()
        .flex()
        .items_center()
        .justify_end()
        .w_full()
        .h(p.metric_rem(MetricsKey::SpaceLg))
        .px(p.metric_rem(MetricsKey::SpaceXs))
        .text_size(p.text_metric(MetricsKey::TextDesc))
        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_muted)
        .child(
            div()
                .w(p.metric_rem(MetricsKey::SelectWidth))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .child(SharedString::from(right_header)),
        );

    let mut list = div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceSm))
        .w_full();
    if groups.is_empty() {
        if let Some(text) = empty_text {
            list = list.child(
                list_card(p).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::RowMinHeight))
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(text)),
                ),
            );
        }
    }
    for (group_idx, group) in groups.into_iter().enumerate() {
        let collapse_key = format!("{panel_key}:{}", group.key);
        let is_collapsed = collapsed.contains(&collapse_key);
        let key_for_click = collapse_key.clone();
        let toggle_click = cx.listener(move |this: &mut GuiApp, _: &ClickEvent, _window, cx| {
            let set = &mut this.settings_ui.config_panels.binding_collapsed;
            if !set.remove(&key_for_click) {
                set.insert(key_for_click.clone());
            }
            cx.notify();
        });
        let mut card = list_card(p);
        let dot = match group.dot {
            Some(color) => div()
                .w(dot_size)
                .h(dot_size)
                .rounded_full()
                .flex_shrink_0()
                .bg(color)
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_strong)
                .into_any_element(),
            None => div()
                .w(dot_size)
                .h(dot_size)
                .rounded_full()
                .flex_shrink_0()
                .bg(p.bg_active)
                .border(p.metric_rem(MetricsKey::BorderWidth))
                .border_color(p.border_default)
                .into_any_element(),
        };
        let group_name = group.name.clone();
        let mut head = div()
            .id(SharedString::from(format!(
                "binding-group-row-{panel_key}-{group_idx}"
            )))
            .flex()
            .items_center()
            .w_full()
            .h(p.metric_rem(MetricsKey::ListGroupHeight))
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .bg(p.bg_canvas)
            .hover(|style| style.bg(p.bg_hover))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "binding-group-toggle-{panel_key}-{group_idx}"
                    )))
                    .accessibility_id(format!(
                        "binding-group-toggle-{panel_key}-{group_idx}"
                    ))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(group_name)
                    .aria_expanded(!is_collapsed)
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .flex_1()
                    .min_w(rp(0.0))
                    .h_full()
                    .cursor_pointer()
                    .on_click(toggle_click)
                    .child(ui_icon_inline(
                        if is_collapsed { "chevron-right" } else { "chevron-down" },
                        p,
                        p.text_muted,
                    ))
                    .child(dot)
                    .child(
                        div()
                            .flex_1()
                            .min_w(rp(0.0))
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(group.name)),
                    ),
            );
        if let Some(control) = group.control {
            head = head.child(panel_control_col(p, control));
        } else {
            head = head.child(div().w(p.metric_rem(MetricsKey::SelectWidth)).flex_shrink_0());
        }
        card = card.child(head);
        if !is_collapsed {
            for (child_idx, child) in group.children.into_iter().enumerate() {
                card = card.child(
                    div()
                        .id(SharedString::from(format!(
                            "binding-child-{panel_key}-{group_idx}-{child_idx}"
                        )))
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                        .pl(child_pl)
                        .pr(p.metric_rem(MetricsKey::ListRowPaddingX))
                        .py(p.metric_rem(MetricsKey::SpaceXs))
                        .border_t(p.metric_rem(MetricsKey::BorderWidth))
                        .border_color(p.border_subtle)
                        .bg(p.bg_card)
                        .hover(|style| style.bg(p.bg_hover))
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.0))
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.text_primary)
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(SharedString::from(child.name)),
                        )
                        .child(panel_control_col(p, child.control)),
                );
            }
        }
        list = list.child(card.into_any_element());
    }
    div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .w_full()
        .child(header)
        .child(list)
        .into_any_element()
}

/// Standalone card row using the same control column as [`panel_binding_list`],
/// for global/binding-wide switches such as MCP ungrouped/temporary sessions.
pub(in crate::gpu_app) fn panel_binding_setting_row(
    p: &Palette,
    title: String,
    desc: Option<String>,
    control: AnyElement,
    errors: Vec<(String, bool)>,
) -> AnyElement {
    let mut left = div()
        .flex()
        .flex_col()
        .gap(p.metric_rem(MetricsKey::SpaceXxs))
        .flex_1()
        .min_w(rp(0.0))
        .child(
            div()
                .text_size(p.text_metric(MetricsKey::TextBody))
                .line_height(p.text_metric(MetricsKey::LineHeightBody))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(SharedString::from(title)),
        );
    if let Some(desc) = desc {
        left = left.child(
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.text_muted)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(desc)),
        );
    }
    for (message, is_error) in errors {
        left = left.child(
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(if is_error { p.danger } else { p.warning })
                .child(SharedString::from(message)),
        );
    }
    list_card(p)
        .mt(p.metric_rem(MetricsKey::SpaceSm))
        .child(
            div()
                .flex()
                .items_center()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                .py(p.metric_rem(MetricsKey::SpaceSm))
                .child(left)
                .child(panel_control_col(p, control)),
        )
        .into_any_element()
}

pub(in crate::gpu_app) fn panel_group_dot(p: &Palette, raw: &str) -> gpui::Rgba {
    let raw = raw.trim();
    if raw.is_empty() {
        return p.text_muted;
    }
    raw.parse::<rabby_theme::Color>()
        .map(to_gpui)
        .unwrap_or(p.text_muted)
}

