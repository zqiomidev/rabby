//! Settings view rendering — hotkeys.

use super::*;

impl GuiApp {
    pub(super) fn render_settings_hotkeys(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let search_entity = self.settings_input(SettingsField::HotkeySearch);
        let search_box = search_input_box_with_id(p, "settings-hotkeys-search", search_entity);
        let filter = self.settings_ui.hotkey_filter.trim().to_ascii_lowercase();
        let capture_action = self.settings_ui.hotkey_capture.clone();
        let capture_error = self.settings_ui.hotkey_capture_error.clone();

        let mut rows: Vec<AnyElement> = Vec::new();
        for spec in HOTKEY_ACTIONS {
            let label = hotkey_action_label(spec);
            let configured = self.configured_bindings_for(spec.action);
            let defaults = spec.default_keys;
            if !filter.is_empty() {
                let mut haystack = format!("{} {} {}", label, spec.action, configured.join(" "));
                haystack.push(' ');
                haystack.push_str(&defaults.join(" "));
                if !haystack.to_ascii_lowercase().contains(&filter) {
                    continue;
                }
            }
            let mut chips: Vec<AnyElement> = Vec::new();
            for keys in &configured {
                let action = spec.action.to_string();
                let keys_value = keys.clone();
                let remove_id = SharedString::from(format!(
                    "hotkey-remove-{}-{}",
                    spec.action, keys
                ));
                let remove = row_icon_button(
                    p,
                    remove_id,
                    "close",
                    t("settings.hotkeys.remove"),
                    true,
                    cx,
                    move |this, _window, cx| {
                        this.remove_hotkey_binding(&action, &keys_value, cx);
                    },
                );
                chips.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .child(key_badge(p, keys.clone(), None))
                        .child(remove)
                        .into_any_element(),
                );
            }
            for (idx, default_key) in defaults.iter().enumerate() {
                let configured_has_same = configured.iter().any(|keys| {
                    parse_key_combo(keys).is_some()
                        && parse_key_combo(keys) == parse_key_combo(default_key)
                });
                if configured_has_same
                    || self.default_binding_disabled_for(spec.action, default_key)
                {
                    continue;
                }
                let default_action = spec.action.to_string();
                let default_keys = (*default_key).to_string();
                let default_id = SharedString::from(format!(
                    "hotkey-remove-default-{}-{}",
                    spec.action, idx
                ));
                let remove = row_icon_button(
                    p,
                    default_id,
                    "close",
                    t("settings.hotkeys.remove"),
                    true,
                    cx,
                    move |this, _window, cx| {
                        this.disable_default_hotkey(&default_action, &default_keys, cx);
                    },
                );
                let badge = div()
                    .id(SharedString::from(format!(
                        "hotkey-default-{}-{idx}",
                        spec.action
                    )))
                    .accessibility_id(format!("hotkey-default-{}-{idx}", spec.action))
                    .flex()
                    .items_center()
                    .child(key_badge(p, (*default_key).to_string(), None));
                chips.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXxs))
                        .child(tip(badge, t("settings.hotkeys.default_hint"), p))
                        .child(remove)
                        .into_any_element(),
                );
            }
            if capture_action.as_deref() == Some(spec.action) {
                chips.push(button(
                    p,
                    format!("hotkey-capture-{}", spec.action),
                    t("settings.hotkeys.capture_hint"),
                    ButtonOptions {
                        variant: ButtonVariant::Secondary,
                        tooltip: Some(t("settings.hotkeys.capture_hint")),
                        ..Default::default()
                    },
                    cx,
                    |this, _window, cx| {
                        this.cancel_hotkey_capture(cx);
                    },
                ));
            } else {
                let action = spec.action.to_string();
                chips.push(button(
                    p,
                    format!("hotkey-add-{}", spec.action),
                    t("settings.hotkeys.add"),
                    ButtonOptions {
                        variant: ButtonVariant::Secondary,
                        ..Default::default()
                    },
                    cx,
                    move |this, _window, cx| {
                        this.begin_hotkey_capture(&action, cx);
                    },
                ));
            }
            let chips_box = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .children(chips);
            rows.push(
                FormRow::new(label)
                    .width(p.metric(MetricsKey::ControlWidthWide))
                    .control(chips_box)
                    .render(p),
            );
        }
        let list = if rows.is_empty() {
            section_card(
                p,
                None,
                vec![div()
                    .py(p.metric_rem(MetricsKey::SpaceMd))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.hotkeys.no_matches")))
                    .into_any_element()],
            )
        } else {
            section_card(p, None, rows)
        };

        let mut shell = PageShell::new(t("settings.nav.hotkeys"));
        shell = shell.child(
            div()
                .mb(p.metric_rem(MetricsKey::SpaceMd))
                .w_full()
                .child(search_box),
        );
        if let Some(message) = capture_error {
            shell = shell.child(
                div()
                    .mb(p.metric_rem(MetricsKey::SpaceSm))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(message)),
            );
        }
        shell.child(list).render(p)
    }

    // ------------------------------------------------------------------
    // MCP Server
    // ------------------------------------------------------------------

}

