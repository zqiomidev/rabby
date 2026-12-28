//! Settings view rendering — mcp.

use super::*;

impl GuiApp {
    pub(super) fn render_settings_mcp(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let form = self.settings_ui.mcp_form.clone();
        let active_tab = self.settings_ui.mcp_tab;
        let token_revealed = self.settings_ui.mcp_token_revealed;
        let binding_collapsed = self.settings_ui.config_panels.binding_collapsed.clone();
        let (inline_errors, unmapped_diagnostics) = mcp_inline_errors(
            &self.settings_ui.mcp_issues,
            &self.settings_ui.diagnostics,
        );
        let mut issue_tabs = [false; McpTab::ALL.len()];
        for field in inline_errors.keys() {
            let tab = McpTab::for_issue_field(field);
            if let Some(idx) = McpTab::ALL.iter().position(|candidate| *candidate == tab) {
                issue_tabs[idx] = true;
            }
        }

        let enabled = form.enabled;
        let mut enabled_errors = mcp_errors_for(&inline_errors, "enabled");
        enabled_errors.extend(mcp_errors_for(&inline_errors, "transports"));
        enabled_errors.extend(mcp_errors_for(&inline_errors, "auto_start"));
        let master_card = feature_master_switch(
            p,
            "settings-mcp-enabled",
            t("settings.mcp.enabled"),
            t("settings.mcp.enabled_desc"),
            enabled,
            enabled_errors,
            cx,
            move |this, cx| this.set_mcp_enabled(!enabled, cx),
        );
        if !enabled {
            // Master switch off: Core keeps the listener stopped/disabled and
            // the page shows only the switch card (tabs/cards hidden).
            return PageShell::new(t("settings.nav.mcp"))
                .description(t("settings.mcp.description"))
                .child(master_card)
                .render(p);
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        match active_tab {
            McpTab::Basic => {
                // ---- 卡片 1: MCP 服务（启用开关 + HTTP 服务状态） ----
                let mcp_status = self.settings_ui.mcp_status.clone();
                let state = mcp_status
                    .as_ref()
                    .map(|s| s.state)
                    .unwrap_or(dotterm_protocol::McpState::Stopped);
                let connected = state == dotterm_protocol::McpState::Connected;
                let disabled = state == dotterm_protocol::McpState::Disabled;
                let (state_label, state_dot) = match state {
                    dotterm_protocol::McpState::Connected => {
                        (t("settings.mcp.state.running"), p.success)
                    }
                    dotterm_protocol::McpState::Starting => {
                        (t("settings.mcp.state.starting"), p.warning)
                    }
                    dotterm_protocol::McpState::Failed => {
                        (t("settings.mcp.state.failed"), p.danger)
                    }
                    dotterm_protocol::McpState::Disabled => {
                        (t("settings.mcp.state.disabled"), p.text_muted)
                    }
                    _ => (t("settings.mcp.state.stopped"), p.text_muted),
                };
                let bind_display = mcp_status
                    .as_ref()
                    .and_then(|s| s.bind.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        if form.bind.trim().is_empty() {
                            "127.0.0.1:8787".to_string()
                        } else {
                            form.bind.clone()
                        }
                    });
                let endpoint = format!("http://{bind_display}/mcp");
                let conn_count = mcp_status
                    .as_ref()
                    .map(|s| s.connections.len())
                    .unwrap_or(0);
                let connections_button = button(
                    p,
                    "settings-mcp-connections",
                    t_args(
                        "settings.mcp.connections.button",
                        &[("count", conn_count.to_string())],
                    ),
                    ButtonOptions {
                        variant: ButtonVariant::Secondary,
                        icon: Some("list"),
                        ..Default::default()
                    },
                    cx,
                    |this, _window, cx| {
                        this.settings_ui.mcp_connections_open = true;
                        this.request_mcp_status();
                        cx.notify();
                    },
                );
                let status_head = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.metric_rem(MetricsKey::SpaceMd))
                    .w_full()
                    .py(p.metric_rem(MetricsKey::SpaceSm))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .child(status_dot(state_dot, p.metric(MetricsKey::SpaceSm)))
                            .child(
                                div()
                                    .text_size(p.text_metric(MetricsKey::TextBody))
                                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(state_label)),
                            ),
                    )
                    .child(connections_button);
                let busy = self.settings_ui.mcp_control_in_flight;
                let mut action_row = div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .flex_shrink_0();
                if connected {
                    action_row = action_row
                        .child(button(
                            p,
                            "settings-mcp-service-stop",
                            t("settings.mcp.control.stop"),
                            ButtonOptions {
                                variant: ButtonVariant::Secondary,
                                icon: Some("pause"),
                                enabled: !busy,
                                ..Default::default()
                            },
                            cx,
                            |this, _window, cx| this.control_mcp_service("stop", cx),
                        ))
                        .child(button(
                            p,
                            "settings-mcp-service-restart",
                            t("settings.mcp.control.restart"),
                            ButtonOptions {
                                variant: ButtonVariant::Secondary,
                                icon: Some("refresh"),
                                enabled: !busy,
                                ..Default::default()
                            },
                            cx,
                            |this, _window, cx| this.control_mcp_service("restart", cx),
                        ));
                } else {
                    action_row = action_row.child(button(
                        p,
                        "settings-mcp-service-start",
                        t("settings.mcp.control.start"),
                        ButtonOptions {
                            variant: ButtonVariant::Primary,
                            icon: Some("play"),
                            enabled: !busy && !disabled && form.enabled,
                            ..Default::default()
                        },
                        cx,
                        |this, _window, cx| this.control_mcp_service("start", cx),
                    ));
                }
                let endpoint_row = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.metric_rem(MetricsKey::SpaceLg))
                    .w_full()
                    .pt(p.metric_rem(MetricsKey::SpaceSm))
                    .pb(p.metric_rem(MetricsKey::SpaceMd))
                    .border_t(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .flex_1()
                            .min_w(rp(0.0))
                            .truncate()
                            .font_family(mono_font())
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_secondary)
                            .child(SharedString::from(endpoint)),
                    )
                    .child(action_row);
                let mut status_block = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .child(status_head)
                    .child(endpoint_row);
                if let Some(raw) = mcp_status
                    .as_ref()
                    .and_then(|s| s.error.clone())
                    .filter(|raw| !raw.trim().is_empty())
                {
                    status_block = status_block.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .w_full()
                            .pb(p.metric_rem(MetricsKey::SpaceMd))
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.danger)
                            .child(ui_icon_inline("alert", p, p.danger))
                            .child(SharedString::from(mcp_service_error_text(&raw))),
                    );
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.service")),
                    vec![status_block.into_any_element()],
                ));

                // ---- 卡片 2: 监听与认证（HTTP 专属，即时生效） ----
                let bind_errors = mcp_errors_for(&inline_errors, "bind");
                let bind_invalid = mcp_has_error(&bind_errors);
                let (bind_ip_value, bind_port_value) = split_mcp_bind(&form.bind);
                let ip_ok = bind_ip_value
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<std::net::IpAddr>()
                    .is_ok();
                let port_ok = bind_port_value
                    .trim()
                    .parse::<u16>()
                    .ok()
                    .is_some_and(|port| port != 0);
                let ip_invalid = bind_invalid && (!ip_ok || port_ok);
                let port_invalid = bind_invalid && !port_ok;
                let allow_non_loopback = form.allow_non_loopback;
                let token_errors = mcp_errors_for(&inline_errors, "token_secret");
                let token_invalid = mcp_has_error(&token_errors);

                let token_eye = icon_button(
                    p,
                    "settings-mcp-token-eye",
                    if token_revealed { "eye-off" } else { "eye" },
                    IconButtonOptions {
                        tooltip: Some(t("settings.mcp.token.eye")),
                        aria_label: Some(t("settings.mcp.token.eye")),
                        ..Default::default()
                    },
                    cx,
                    |this, _window, cx| this.toggle_mcp_token_reveal(cx),
                );
                let token_field: AnyElement = if token_revealed {
                    input_box_styled(
                        p,
                        self.settings_input(SettingsField::McpTokenSecret),
                        InputBoxStyle {
                            invalid: token_invalid,
                            mono: true,
                            end_slot: Some(token_eye),
                            ..Default::default()
                        },
                    )
                } else {
                    readonly_field_with_slot(
                        p,
                        &masked_mcp_token(&form.token_secret),
                        "",
                        None,
                        0.0,
                        token_invalid,
                        true,
                        Some(token_eye),
                    )
                };
                let token_generate = secondary_button(
                    p,
                    "settings-mcp-token-generate",
                    t("settings.mcp.token.generate"),
                    Some("refresh"),
                    cx,
                    |this, window, cx| this.generate_mcp_token(window, cx),
                );
                let token_control = div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .w_full()
                    .child(div().flex_1().min_w(rp(0.0)).child(token_field))
                    .child(token_generate)
                    .into_any_element();
                let listen_rows = vec![
                    FormRow::new(t("settings.mcp.bind_ip"))
                        .description(t("settings.mcp.bind_ip_desc"))
                        .width(p.metric(MetricsKey::ControlWidth))
                        .control(input_box(
                            p,
                            self.settings_input(SettingsField::McpBind),
                            p.metric(MetricsKey::ControlWidth),
                            ip_invalid,
                        ))
                        .errors(bind_errors)
                        .render(p),
                    FormRow::new(t("settings.mcp.bind_port"))
                        .description(t("settings.mcp.bind_port_desc"))
                        .width(p.metric(MetricsKey::ControlWidth))
                        .control(input_box(
                            p,
                            self.settings_input(SettingsField::McpBindPort),
                            p.metric(MetricsKey::ControlWidth),
                            port_invalid,
                        ))
                        .render(p),
                    mcp_form_row(
                        p,
                        t("settings.mcp.allow_non_loopback"),
                        Some(t("settings.mcp.allow_non_loopback_desc")),
                        toggle_switch(
                            "settings-mcp-allow-non-loopback",
                            p,
                            allow_non_loopback,
                            cx,
                            move |this, cx| {
                                this.set_mcp_allow_non_loopback(!allow_non_loopback, cx)
                            },
                        ),
                        Vec::new(),
                    ),
                    mcp_form_row(
                        p,
                        t("settings.mcp.token_secret"),
                        Some(t("settings.mcp.token.desc")),
                        token_control,
                        token_errors,
                    ),
                ];
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.listen_auth")),
                    listen_rows,
                ));

                // ---- 卡片 3: 客户端接入（HTTP / stdio 分离呈现） ----
                let client_access = self.settings_ui.mcp_client_access;
                let client_segmented = div()
                    .w(p.metric_rem(MetricsKey::ControlWidth))
                    .child(segmented_control_with_ids(
                        p,
                        vec![
                            "settings-mcp-client-http".to_string(),
                            "settings-mcp-client-stdio".to_string(),
                        ],
                        vec![
                            (
                                t("settings.mcp.client.http"),
                                client_access == McpClientAccess::Http,
                            ),
                            (
                                t("settings.mcp.client.stdio"),
                                client_access == McpClientAccess::Stdio,
                            ),
                        ],
                        cx,
                        |this, idx, cx| {
                            let mode = if idx == 0 {
                                McpClientAccess::Http
                            } else {
                                McpClientAccess::Stdio
                            };
                            this.set_mcp_client_access(mode, cx);
                        },
                    ));
                let preview = match client_access {
                    McpClientAccess::Http => self.mcp_install_preview(),
                    McpClientAccess::Stdio => mcp_stdio_config_json(),
                };
                let mut preview_lines = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .font_family(mono_font())
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .overflow_hidden();
                for line in preview.lines() {
                    preview_lines = preview_lines.child(
                        div()
                            .whitespace_nowrap()
                            .child(SharedString::from(line.to_string())),
                    );
                }
                let preview_box = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .p(p.metric_rem(MetricsKey::SpaceMd))
                    .rounded(p.metric_rem(MetricsKey::RadiusMd))
                    .bg(p.bg_canvas)
                    .border(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_subtle)
                    .child(preview_lines);
                let copy_button = secondary_button(
                    p,
                    "settings-mcp-install-prompt",
                    t("settings.mcp.install_prompt_button"),
                    Some("copy"),
                    cx,
                    |this, _window, cx| this.copy_mcp_install_prompt(cx),
                );
                let client_hint = match client_access {
                    McpClientAccess::Http => t("settings.mcp.client.http_hint"),
                    McpClientAccess::Stdio => t("settings.mcp.client.stdio_hint"),
                };
                let client_foot = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(p.metric_rem(MetricsKey::SpaceMd))
                    .w_full()
                    .mt(p.metric_rem(MetricsKey::SpaceSm))
                    .child(
                        div()
                            .flex_1()
                            .min_w(rp(0.0))
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(client_hint)),
                    )
                    .child(copy_button);
                let client_body = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .py(p.metric_rem(MetricsKey::SpaceMd))
                    .child(client_segmented)
                    .child(
                        div()
                            .mt(p.metric_rem(MetricsKey::SpaceMd))
                            .w_full()
                            .child(preview_box),
                    )
                    .child(client_foot)
                    .into_any_element();
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.client_access")),
                    vec![client_body],
                ));
            }
            McpTab::Access => {
                let mut access_rows = Vec::new();
                for (field, settings_field, title_key, desc_key) in [
                    (
                        "access.allow",
                        SettingsField::McpAccessAllow,
                        "settings.mcp.access.allow",
                        "settings.mcp.access.allow_desc",
                    ),
                    (
                        "access.deny",
                        SettingsField::McpAccessDeny,
                        "settings.mcp.access.deny",
                        "settings.mcp.access.deny_desc",
                    ),
                    (
                        "access.allowed_hosts",
                        SettingsField::McpAllowedHosts,
                        "settings.mcp.access.allowed_hosts",
                        "settings.mcp.access.allowed_hosts_desc",
                    ),
                    (
                        "access.allowed_origins",
                        SettingsField::McpAllowedOrigins,
                        "settings.mcp.access.allowed_origins",
                        "settings.mcp.access.allowed_origins_desc",
                    ),
                    (
                        "access.trusted_proxies",
                        SettingsField::McpTrustedProxies,
                        "settings.mcp.access.trusted_proxies",
                        "settings.mcp.access.trusted_proxies_desc",
                    ),
                ] {
                    let errors = mcp_errors_for(&inline_errors, field);
                    let invalid = mcp_has_error(&errors);
                    access_rows.push(mcp_form_row(
                        p,
                        t(title_key),
                        Some(t(desc_key)),
                        input_box(
                            p,
                            self.settings_input(settings_field),
                            p.metric(MetricsKey::ControlWidth),
                            invalid,
                        ),
                        errors,
                    ));
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.access")),
                    access_rows,
                ));

                let mut tool_rows = Vec::new();
                for (idx, group) in crate::settings_config::MCP_TOOL_GROUPS
                    .iter()
                    .enumerate()
                {
                    let on = form.tool_groups.get(idx).copied().unwrap_or(true);
                    let toggle = toggle_switch(
                        SharedString::from(format!("settings-mcp-group-{}", group.id)),
                        p,
                        on,
                        cx,
                        move |this, cx| this.set_mcp_tool_group(idx, cx),
                    );
                    tool_rows.push(mcp_form_row(
                        p,
                        t(group.label_key),
                        Some(t(group.desc_key)),
                        toggle,
                        Vec::new(),
                    ));
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.tools")),
                    tool_rows,
                ));

                let mut limit_rows = Vec::new();
                for (field, settings_field, title_key, desc_key) in [
                    (
                        "limits.max_body_bytes",
                        SettingsField::McpMaxBodyBytes,
                        "settings.mcp.limits.max_body_bytes",
                        "settings.mcp.limits.max_body_bytes_desc",
                    ),
                    (
                        "limits.max_concurrent_requests",
                        SettingsField::McpMaxConcurrent,
                        "settings.mcp.limits.max_concurrent",
                        "settings.mcp.limits.max_concurrent_desc",
                    ),
                    (
                        "limits.request_timeout_ms",
                        SettingsField::McpRequestTimeout,
                        "settings.mcp.limits.request_timeout",
                        "settings.mcp.limits.request_timeout_desc",
                    ),
                    (
                        "limits.rate_limit_per_minute",
                        SettingsField::McpRateLimit,
                        "settings.mcp.limits.rate_limit",
                        "settings.mcp.limits.rate_limit_desc",
                    ),
                ] {
                    let errors = mcp_errors_for(&inline_errors, field);
                    let invalid = mcp_has_error(&errors);
                    let input = input_box(
                        p,
                        self.settings_input(settings_field),
                        p.metric(MetricsKey::ControlWidthNumeric),
                        invalid,
                    );
                    limit_rows.push(mcp_form_row(
                        p,
                        t(title_key),
                        Some(t(desc_key)),
                        input,
                        errors,
                    ));
                }
                rows.push(section_card(
                    p,
                    Some(&t("settings.mcp.section.limits")),
                    limit_rows,
                ));
            }
            McpTab::Sessions => {
                let groups = self.panel_profile_groups();
                let ungrouped = self.panel_group_sessions(None);
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for group in groups {
                    let group_allowed = form.session_groups.get(&group.id).copied().unwrap_or(true);
                    let group_id = group.id.clone();
                    let group_toggle = toggle_switch(
                        SharedString::from(format!("settings-mcp-session-group-{}", group.id)),
                        p,
                        group_allowed,
                        cx,
                        move |this, cx| {
                            this.set_mcp_session_group(group_id.clone(), !group_allowed, cx);
                        },
                    );
                    let mut children = Vec::new();
                    let sessions = self.panel_group_sessions(Some(&group.id));
                    for (id, name) in sessions {
                        let inherited = form
                            .session_groups
                            .get(&group.id)
                            .copied()
                            .unwrap_or(true);
                        let allowed = form
                            .session_profiles
                            .get(&id)
                            .copied()
                            .unwrap_or(inherited);
                        let profile_id = id.clone();
                        let toggle = toggle_switch(
                            SharedString::from(format!("settings-mcp-session-profile-{id}")),
                            p,
                            allowed,
                            cx,
                            move |this, cx| {
                                this.set_mcp_session_profile(profile_id.clone(), !allowed, cx);
                            },
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: toggle,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name.clone(),
                        control: Some(group_toggle),
                        children,
                    });
                }
                if !ungrouped.is_empty() {
                    let mut children = Vec::new();
                    for (id, name) in ungrouped {
                        let allowed = form
                            .session_profiles
                            .get(&id)
                            .copied()
                            .unwrap_or(form.allow_temporary_sessions);
                        let profile_id = id.clone();
                        let toggle = toggle_switch(
                            SharedString::from(format!("settings-mcp-session-profile-{id}")),
                            p,
                            allowed,
                            cx,
                            move |this, cx| {
                                this.set_mcp_session_profile(profile_id.clone(), !allowed, cx);
                            },
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: toggle,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: "__ungrouped".to_string(),
                        dot: None,
                        name: t("settings.common.ungrouped"),
                        control: None,
                        children,
                    });
                }
                rows.push(panel_binding_list(
                    p,
                    "mcp",
                    t("settings.mcp.column.access"),
                    binding_groups,
                    &binding_collapsed,
                    Some(t("settings.mcp.empty_sessions")),
                    cx,
                ));
                let allow_temp = form.allow_temporary_sessions;
                rows.push(panel_binding_setting_row(
                    p,
                    t("settings.mcp.allow_temporary_sessions"),
                    Some(t("settings.mcp.allow_temporary_sessions_desc")),
                    toggle_switch(
                        "settings-mcp-allow-temporary",
                        p,
                        allow_temp,
                        cx,
                        move |this, cx| {
                            this.set_mcp_allow_temporary_sessions(!allow_temp, cx)
                        },
                    ),
                    mcp_errors_for(&inline_errors, "session_access.allow_temporary"),
                ));
            }
        }

        let mut diagnostic_rows: Vec<AnyElement> = Vec::new();
        for (message, is_error) in unmapped_diagnostics {
            diagnostic_rows.push(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(if is_error { p.danger } else { p.warning })
                    .child(SharedString::from(message))
                    .into_any_element(),
            );
        }

        let mut shell = PageShell::new(t("settings.nav.mcp"))
            .description(t("settings.mcp.description"))
            .child(master_card)
            .child(
                div()
                    .mb(p.metric_rem(MetricsKey::SpaceMd))
                    .w_full()
                    .child(mcp_tab_strip(p, active_tab, issue_tabs, cx)),
            )
            .children(rows);
        if !diagnostic_rows.is_empty() {
            shell = shell.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .w_full()
                    .mb(p.metric_rem(MetricsKey::SpaceMd))
                    .children(diagnostic_rows),
            );
        }
        shell.render(p)
    }

    // ------------------------------------------------------------------
    // Plugins
    // ------------------------------------------------------------------

}

