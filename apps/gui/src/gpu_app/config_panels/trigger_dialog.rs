//! Config panel — trigger rule editor dialog, test-match panel and preset
//! dropdown overlay.

use super::*;

use gpui::App;
use gpui_kit::base::input::{InputEvent as BaseInputEvent, TextareaState};
use rabby_profile::model::{
    TriggerMatchStart, TriggerMatchType, TriggerRule, MAX_TRIGGER_NAME_CHARS,
    MAX_TRIGGER_PATTERN_CHARS, MAX_TRIGGER_SEND_CHARS,
};
use rabby_trigger::{TestMatch, TRIGGER_PRESETS};

use crate::triggers::{
    apply_preset, derive_rule_name, pattern_info_rule, pattern_length_ok, test_match_rule,
    undeclared_variables, validate_rule, CONTROL_KEY_BUTTONS,
};

impl GuiApp {
    pub(super) fn ensure_trigger_filter_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.config_panels.triggers.filter_input.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("settings.triggers.search_placeholder"))
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event, _window, cx| {
                if matches!(event, BaseInputEvent::Change) {
                    this.settings_ui.config_panels.triggers.binding_filter =
                        input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        self.subscriptions.push(subscription);
        self.settings_ui.config_panels.triggers.filter_input = Some(input);
    }

    fn ensure_trigger_dialog_textareas(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.config_panels.triggers.pattern_input.is_none() {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder(t("settings.triggers.pattern_placeholder"))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this, input, event, _window, cx| {
                    if matches!(event, BaseInputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        if let Some(d) = this
                            .settings_ui
                            .config_panels
                            .triggers
                            .rule_dialog
                            .as_mut()
                        {
                            d.pattern = value;
                            d.selected_preset = None;
                            d.error = None;
                        }
                        cx.notify();
                    }
                },
            );
            self.subscriptions.push(subscription);
            self.settings_ui.config_panels.triggers.pattern_input = Some(input);
        }
        if self.settings_ui.config_panels.triggers.send_input.is_none() {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder(t("settings.triggers.send_placeholder"))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this, input, event, _window, cx| {
                    if matches!(event, BaseInputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        if let Some(d) = this
                            .settings_ui
                            .config_panels
                            .triggers
                            .rule_dialog
                            .as_mut()
                        {
                            d.send = value;
                            d.error = None;
                        }
                        cx.notify();
                    }
                },
            );
            self.subscriptions.push(subscription);
            self.settings_ui.config_panels.triggers.send_input = Some(input);
        }
        if self.settings_ui.config_panels.triggers.test_input.is_none() {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 5)
                    .placeholder(t("settings.triggers.test_placeholder"))
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                |this, input, event, _window, cx| {
                    if matches!(event, BaseInputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        if let Some(d) = this
                            .settings_ui
                            .config_panels
                            .triggers
                            .rule_dialog
                            .as_mut()
                        {
                            d.test_input = value;
                        }
                        cx.notify();
                    }
                },
            );
            self.subscriptions.push(subscription);
            self.settings_ui.config_panels.triggers.test_input = Some(input);
        }
    }

    pub(in crate::gpu_app) fn open_trigger_rule_dialog(
        &mut self,
        edit_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = edit_id.and_then(|id| {
            self.triggers_store
                .profile()
                .rules
                .into_iter()
                .find(|rule| rule.id == id)
        });
        let dialog = match existing {
            Some(rule) => TriggerRuleDialog::from_rule(&rule),
            None => TriggerRuleDialog::default(),
        };
        self.ensure_trigger_dialog_textareas(window, cx);
        let pattern_input = self.settings_ui.config_panels.triggers.pattern_input.clone();
        let send_input = self.settings_ui.config_panels.triggers.send_input.clone();
        let test_input = self.settings_ui.config_panels.triggers.test_input.clone();
        if let Some(input) = &pattern_input {
            input.update(cx, |state, cx| {
                state.set_value(dialog.pattern.clone(), window, cx)
            });
        }
        if let Some(input) = &send_input {
            input.update(cx, |state, cx| {
                state.set_value(dialog.send.clone(), window, cx)
            });
        }
        if let Some(input) = &test_input {
            input.update(cx, |state, cx| {
                state.set_value(dialog.test_input.clone(), window, cx)
            });
        }
        self.clear_config_panel_inputs(&["trg-d-name", "trg-d-delay"]);
        self.settings_ui
            .config_panels
            .values
            .insert("trg-d-name".into(), dialog.name.clone());
        self.settings_ui
            .config_panels
            .values
            .insert("trg-d-delay".into(), dialog.delay_secs.clone());
        self.settings_ui.config_panels.dropdown = None;
        self.settings_ui.config_panels.triggers.rule_dialog = Some(dialog);
        cx.notify();
    }

    pub(in crate::gpu_app) fn close_trigger_rule_dialog(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.config_panels.triggers.rule_dialog = None;
        self.settings_ui.config_panels.dropdown = None;
        self.clear_config_panel_inputs(&["trg-d-name", "trg-d-delay"]);
        cx.notify();
    }

    fn current_trigger_dialog(&self) -> Option<TriggerRuleDialog> {
        let mut d = self
            .settings_ui
            .config_panels
            .triggers
            .rule_dialog
            .clone()?;
        if let Some(v) = self
            .settings_ui
            .config_panels
            .values
            .get("trg-d-name")
        {
            d.name = v.clone();
        }
        if let Some(v) = self
            .settings_ui
            .config_panels
            .values
            .get("trg-d-delay")
        {
            d.delay_secs = v.clone();
        }
        Some(d)
    }

    fn read_dialog_textareas(&self, mut d: TriggerRuleDialog, cx: &App) -> TriggerRuleDialog {
        if let Some(input) = &self.settings_ui.config_panels.triggers.pattern_input {
            d.pattern = input.read(cx).value().to_string();
        }
        if let Some(input) = &self.settings_ui.config_panels.triggers.send_input {
            d.send = input.read(cx).value().to_string();
        }
        if let Some(input) = &self.settings_ui.config_panels.triggers.test_input {
            d.test_input = input.read(cx).value().to_string();
        }
        d
    }

    pub(in crate::gpu_app) fn submit_trigger_rule_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(base) = self.current_trigger_dialog() else {
            return;
        };
        if base.busy {
            return;
        }
        let mut d = self.read_dialog_textareas(base.clone(), cx);
        let existing = self.triggers_store.profile().rules;
        let pattern = d.pattern.clone();
        if !pattern_length_ok(&pattern) {
            d.error = Some(t_args(
                "settings.triggers.invalid_pattern",
                &[("max", MAX_TRIGGER_PATTERN_CHARS.to_string())],
            ));
            self.settings_ui.config_panels.triggers.rule_dialog = Some(d);
            cx.notify();
            return;
        }
        let delay_ms = match parse_delay_secs(&d.delay_secs) {
            Ok(ms) => ms,
            Err(message) => {
                d.error = Some(message);
                self.settings_ui.config_panels.triggers.rule_dialog = Some(d);
                cx.notify();
                return;
            }
        };
        if d.send.chars().count() > MAX_TRIGGER_SEND_CHARS {
            d.error = Some(t_args(
                "settings.triggers.send_too_long",
                &[("max", MAX_TRIGGER_SEND_CHARS.to_string())],
            ));
            self.settings_ui.config_panels.triggers.rule_dialog = Some(d);
            cx.notify();
            return;
        }
        let mut name = d.name.trim().to_string();
        if name.is_empty() {
            let derived = derive_rule_name(&pattern);
            name = if derived.is_empty() {
                "trigger".to_string()
            } else {
                derived
            };
        }
        if name.chars().count() > MAX_TRIGGER_NAME_CHARS {
            name = name.chars().take(MAX_TRIGGER_NAME_CHARS).collect();
        }
        let id = d.edit_id.clone().unwrap_or_else(|| {
            unique_id_from_name(&name, "trigger", |candidate| {
                existing.iter().any(|rule| rule.id == candidate)
            })
        });
        let rule = TriggerRule {
            id: id.clone(),
            name: name.clone(),
            enabled: existing
                .iter()
                .find(|item| item.id == id)
                .map(|item| item.enabled)
                .unwrap_or(true),
            match_type: d.match_type,
            pattern: pattern.clone(),
            match_start: d.match_start,
            case_sensitive: d.case_sensitive,
            whole_line: d.whole_line,
            once_per_session: d.once_per_session,
            delay_ms,
            send: d.send.clone(),
        };
        if let Err(err) = validate_rule(&rule) {
            d.error = Some(compile_error_text(&err));
            self.settings_ui.config_panels.triggers.rule_dialog = Some(d);
            cx.notify();
            return;
        }
        let mut profile = self.triggers_store.profile();
        if let Some(position) = profile.rules.iter().position(|item| item.id == id) {
            profile.rules[position] = rule;
        } else {
            profile.rules.push(rule);
        }
        self.settings_ui.config_panels.triggers.rule_dialog = Some(d);
        if let Some(active) = self
            .settings_ui
            .config_panels
            .triggers
            .rule_dialog
            .as_mut()
        {
            active.busy = true;
            active.error = None;
        }
        let _ = window;
        self.commit_triggers_profile(
            profile,
            TriggersSaveAction::Dialog { rule_id: id },
            cx,
        );
        cx.notify();
    }

    pub(in crate::gpu_app) fn insert_trigger_send_token(
        &mut self,
        token: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self.settings_ui.config_panels.triggers.send_input.clone() else {
            return;
        };
        input.update(cx, |state, cx| state.insert(token.to_string(), window, cx));
        let value = input.read(cx).value().to_string();
        if let Some(d) = self
            .settings_ui
            .config_panels
            .triggers
            .rule_dialog
            .as_mut()
        {
            d.send = value;
            d.error = None;
        }
        cx.notify();
    }

    fn apply_trigger_preset(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(preset) = TRIGGER_PRESETS.get(index).copied() else {
            return;
        };
        self.settings_ui.config_panels.dropdown = None;
        if let Some(d) = self
            .settings_ui
            .config_panels
            .triggers
            .rule_dialog
            .as_mut()
        {
            let mut temp = TriggerRule {
                id: "preview".into(),
                name: d.name.clone(),
                enabled: true,
                match_type: d.match_type,
                pattern: d.pattern.clone(),
                match_start: d.match_start,
                case_sensitive: d.case_sensitive,
                whole_line: d.whole_line,
                once_per_session: d.once_per_session,
                delay_ms: 0,
                send: d.send.clone(),
            };
            if apply_preset(&mut temp, preset.id) {
                d.pattern = temp.pattern;
                d.match_type = temp.match_type;
                d.selected_preset = Some(preset.id.to_string());
                d.error = None;
            }
        }
        let pattern = self
            .settings_ui
            .config_panels
            .triggers
            .rule_dialog
            .as_ref()
            .map(|d| d.pattern.clone())
            .unwrap_or_default();
        if let Some(input) = self.settings_ui.config_panels.triggers.pattern_input.clone() {
            input.update(cx, |state, cx| state.set_value(pattern, window, cx));
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn render_trigger_preset_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings_ui.is_open() {
            return None;
        }
        if self
            .settings_ui
            .config_panels
            .triggers
            .rule_dialog
            .is_none()
        {
            return None;
        }
        let kind = PanelDropdown::TriggerPreset;
        if self.settings_ui.config_panels.dropdown.as_ref() != Some(&kind) {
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
        let panel = dropdown_panel(
            &p,
            "trigger-preset-dropdown",
            "trigger-preset-row",
            width,
            p.metric(MetricsKey::DropdownMaxHeight),
            options,
            None,
            cx,
            move |this, idx, _label, window, cx| {
                this.apply_trigger_preset(idx, window, cx);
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
            .with_priority(11)
            .into_any_element(),
            None => deferred(
                anchored()
                    .position(point(px(fallback_left), px(fallback_top)))
                    .snap_to_window_with_margin(px(snap_margin))
                    .child(panel),
            )
            .with_priority(11)
            .into_any_element(),
        };
        let close_left = |this: &mut GuiApp,
                          _event: &gpui::MouseDownEvent,
                          _window: &mut Window,
                          cx: &mut Context<GuiApp>| {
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
                .id("trigger-preset-dropdown-backdrop")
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

    pub(in crate::gpu_app) fn render_trigger_rule_dialog(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(base) = self.current_trigger_dialog() else {
            return div().into_any_element();
        };
        let d = self.read_dialog_textareas(base, cx);
        let delay_ok = parse_delay_secs(&d.delay_secs).ok();
        let rule = d.as_rule();
        let pattern_info = pattern_info_rule(&rule);
        let live_error = if !pattern_length_ok(&d.pattern) {
            Some(t_args(
                "settings.triggers.invalid_pattern",
                &[("max", MAX_TRIGGER_PATTERN_CHARS.to_string())],
            ))
        } else if let Err(err) = validate_rule(&rule) {
            Some(compile_error_text(&err))
        } else if delay_ok.is_none() {
            Some(t("settings.triggers.invalid_delay"))
        } else if d.send.chars().count() > MAX_TRIGGER_SEND_CHARS {
            Some(t_args(
                "settings.triggers.send_too_long",
                &[("max", MAX_TRIGGER_SEND_CHARS.to_string())],
            ))
        } else if d.name.chars().count() > MAX_TRIGGER_NAME_CHARS {
            Some(t_args(
                "settings.triggers.name_too_long",
                &[("max", MAX_TRIGGER_NAME_CHARS.to_string())],
            ))
        } else {
            None
        };
        let error_text = live_error.clone().or_else(|| d.error.clone());
        let pattern_invalid = live_error.is_some();
        let undeclared = undeclared_variables(&rule);

        let name_field = self.config_field_box("trg-d-name", &d.name, false, p, window, cx);
        let delay_field =
            self.config_field_box("trg-d-delay", &d.delay_secs, false, p, window, cx);
        let pattern_input = self.settings_ui.config_panels.triggers.pattern_input.clone();
        let send_input = self.settings_ui.config_panels.triggers.send_input.clone();
        let test_input = self.settings_ui.config_panels.triggers.test_input.clone();
        let pattern_box = textarea_box(
            p,
            pattern_input,
            InputBoxStyle {
                id: Some("trg-d-pattern".into()),
                mono: true,
                invalid: pattern_invalid,
                ..Default::default()
            },
        );
        let send_box = textarea_box(
            p,
            send_input,
            InputBoxStyle {
                id: Some("trg-d-send".into()),
                mono: true,
                ..Default::default()
            },
        );
        let test_box = textarea_box(
            p,
            test_input,
            InputBoxStyle {
                id: Some("trg-d-test".into()),
                mono: true,
                ..Default::default()
            },
        );

        let match_type = segmented_control(
            p,
            "trg-d-match-type",
            vec![
                (
                    t("settings.triggers.match_type.text"),
                    d.match_type == TriggerMatchType::Text,
                ),
                (
                    t("settings.triggers.match_type.regex"),
                    d.match_type == TriggerMatchType::Regex,
                ),
            ],
            cx,
            |this, idx, cx| {
                if let Some(d) = this
                    .settings_ui
                    .config_panels
                    .triggers
                    .rule_dialog
                    .as_mut()
                {
                    d.match_type = if idx == 0 {
                        TriggerMatchType::Text
                    } else {
                        TriggerMatchType::Regex
                    };
                    d.error = None;
                }
                cx.notify();
            },
        );
        let match_start = segmented_control(
            p,
            "trg-d-match-start",
            vec![
                (
                    t("settings.triggers.match_start.line_start"),
                    d.match_start == TriggerMatchStart::LineStart,
                ),
                (
                    t("settings.triggers.match_start.anywhere"),
                    d.match_start == TriggerMatchStart::Anywhere,
                ),
            ],
            cx,
            |this, idx, cx| {
                if let Some(d) = this
                    .settings_ui
                    .config_panels
                    .triggers
                    .rule_dialog
                    .as_mut()
                {
                    d.match_start = if idx == 0 {
                        TriggerMatchStart::LineStart
                    } else {
                        TriggerMatchStart::Anywhere
                    };
                    d.error = None;
                }
                cx.notify();
            },
        );
        let case_sensitive = d.case_sensitive;
        let whole_line = d.whole_line;
        let once = d.once_per_session;
        let checks = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(checkbox(
                p,
                "trg-d-case",
                t("settings.triggers.case_sensitive"),
                case_sensitive,
                cx,
                |this, _window, cx| {
                    if let Some(d) = this
                        .settings_ui
                        .config_panels
                        .triggers
                        .rule_dialog
                        .as_mut()
                    {
                        d.case_sensitive = !d.case_sensitive;
                    }
                    cx.notify();
                },
            ))
            .child(checkbox(
                p,
                "trg-d-whole-line",
                t("settings.triggers.whole_line"),
                whole_line,
                cx,
                |this, _window, cx| {
                    if let Some(d) = this
                        .settings_ui
                        .config_panels
                        .triggers
                        .rule_dialog
                        .as_mut()
                    {
                        d.whole_line = !d.whole_line;
                    }
                    cx.notify();
                },
            ))
            .child(checkbox(
                p,
                "trg-d-once",
                t("settings.triggers.once_per_session"),
                once,
                cx,
                |this, _window, cx| {
                    if let Some(d) = this
                        .settings_ui
                        .config_panels
                        .triggers
                        .rule_dialog
                        .as_mut()
                    {
                        d.once_per_session = !d.once_per_session;
                    }
                    cx.notify();
                },
            ));

        let preset_kind = PanelDropdown::TriggerPreset;
        let open_kind = self.settings_ui.config_panels.dropdown.clone();
        let preset_text = d
            .selected_preset
            .as_deref()
            .map(preset_label)
            .unwrap_or_else(|| t("settings.triggers.preset_placeholder"));
        let preset_select = self.panel_select(
            p,
            "trg-d-preset",
            preset_text,
            preset_kind.clone(),
            open_kind.as_ref() == Some(&preset_kind),
            cx,
        );

        let mut key_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w_full();
        for (key_id, token) in CONTROL_KEY_BUTTONS {
            let token = *token;
            key_row = key_row.child(secondary_button(
                p,
                SharedString::from(format!("trg-key-{key_id}")),
                control_key_label(key_id),
                None,
                cx,
                move |this, window, cx| {
                    this.insert_trigger_send_token(token, window, cx);
                },
            ));
        }

        let mut vars_row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w_full();
        let named_groups: Vec<String> = match &pattern_info {
            Ok(info) => info.named_groups.clone(),
            Err(_) => Vec::new(),
        };
        if named_groups.is_empty() {
            vars_row = vars_row.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.triggers.no_capture_groups"))),
            );
        } else {
            for (index, name) in named_groups.iter().enumerate() {
                let token = format!("${{{name}}}");
                vars_row = vars_row.child(secondary_button(
                    p,
                    SharedString::from(format!("trg-var-{index}")),
                    token.clone(),
                    None,
                    cx,
                    move |this, window, cx| {
                        this.insert_trigger_send_token(&token, window, cx);
                    },
                ));
            }
        }

        let test_result = if live_error.is_none() {
            Some(test_match_rule(&rule, &d.test_input))
        } else {
            None
        };
        let mut test_body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w_full()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("settings.triggers.test_title"))),
            )
            .child(test_box);
        match test_result {
            None => {}
            Some(Err(err)) => {
                test_body = test_body.child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.danger)
                        .child(SharedString::from(compile_error_text(&err))),
                );
            }
            Some(Ok(None)) => {
                test_body = test_body.child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.text_muted)
                        .child(SharedString::from(t("settings.triggers.test_no_match"))),
                );
            }
            Some(Ok(Some(TestMatch { matched, captures }))) => {
                test_body = test_body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .w_full()
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.accent)
                                .child(SharedString::from(t("settings.triggers.test_matched"))),
                        )
                        .child(
                            div()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.text_primary)
                                .child(SharedString::from(matched)),
                        ),
                );
                let mut capture_rows = Vec::new();
                for entry in captures {
                    let value = if entry.value.is_empty() {
                        t("settings.triggers.test_empty_value")
                    } else {
                        entry.value.clone()
                    };
                    capture_rows.push(
                        div()
                            .font_family(mono_font())
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_secondary)
                            .child(SharedString::from(format!(
                                "${{{}}} = {value}",
                                entry.variable
                            )))
                            .into_any_element(),
                    );
                }
                test_body = test_body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .w_full()
                        .children(capture_rows),
                );
            }
        }

        let mut content = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(rp(0.0))
                            .gap(p.metric_rem(MetricsKey::SpaceXxs))
                            .child(field_label(t("settings.triggers.field.name"), p))
                            .child(name_field),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(p.metric_rem(MetricsKey::ControlWidthNumeric))
                            .flex_shrink_0()
                            .gap(p.metric_rem(MetricsKey::SpaceXxs))
                            .child(field_label(t("settings.triggers.field.delay"), p))
                            .child(delay_field),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .child(field_label(t("settings.triggers.field.match_type"), p))
                    .child(div().w(p.metric_rem(MetricsKey::SelectWidth)).child(match_type))
                    .child(field_label(t("settings.triggers.field.match_start"), p))
                    .child(div().w(p.metric_rem(MetricsKey::SelectWidth)).child(match_start)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceXxs))
                    .w_full()
                    .child(field_label(t("settings.triggers.field.pattern"), p))
                    .child(pattern_box),
            )
            .child(checks)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .child(field_label(t("settings.triggers.field.preset"), p))
                    .child(preset_select),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceXxs))
                    .w_full()
                    .child(field_label(t("settings.triggers.field.send"), p))
                    .child(send_box),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceXxs))
                    .w_full()
                    .child(field_label(t("settings.triggers.field.control_keys"), p))
                    .child(key_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceXxs))
                    .w_full()
                    .child(field_label(t("settings.triggers.field.variables"), p))
                    .child(vars_row),
            );
        if !undeclared.is_empty() {
            let vars = undeclared
                .iter()
                .map(|name| format!("${{{name}}}"))
                .collect::<Vec<_>>()
                .join(", ");
            content = content.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(t_args(
                        "settings.triggers.undeclared_vars",
                        &[("vars", vars)],
                    ))),
            );
        }
        if let Some(message) = error_text {
            content = content.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        content = content.child(test_body);

        let title = if d.edit_id.is_some() {
            t("settings.triggers.edit_rule")
        } else {
            t("settings.triggers.add_rule")
        };
        let cancel = secondary_button(
            p,
            "config-dialog-cancel",
            t("common.cancel"),
            Some("close"),
            cx,
            |this, _window, cx| this.close_trigger_rule_dialog(cx),
        );
        let save = primary_button(
            p,
            "config-dialog-ok",
            t("common.save"),
            Some("check"),
            !d.busy,
            cx,
            |this, window, cx| this.submit_trigger_rule_dialog(window, cx),
        );
        let (vw, vh) = self.viewport;
        Dialog::new("config-panel-dialog")
            .title(title)
            .width(DialogWidth::Large)
            .body(content)
            .footer_items([cancel, save])
            .on_close(|this, _window, cx| this.close_trigger_rule_dialog(cx))
            .render(p, vw, vh, cx)
    }
}
