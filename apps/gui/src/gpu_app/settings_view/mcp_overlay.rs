//! Settings view rendering — mcp_overlay.

use super::*;

impl GuiApp {
    /// Modal popup listing authenticated MCP clients from Core's embedded
    /// Streamable HTTP listener (never contains tokens or request bodies).
    pub(in crate::gpu_app) fn render_mcp_connections_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.settings_ui.is_open() || !self.settings_ui.mcp_connections_open {
            return None;
        }
        let p = self.palette();
        let (vw, vh) = self.viewport;
        let status = self.settings_ui.mcp_status.clone();
        let connections = status
            .as_ref()
            .map(|s| s.connections.clone())
            .unwrap_or_default();

        let refresh = icon_button(
            &p,
            "settings-mcp-connections-refresh",
            "refresh",
            IconButtonOptions {
                tooltip: Some(t("settings.mcp.connections.refresh")),
                aria_label: Some(t("settings.mcp.connections.refresh")),
                ..Default::default()
            },
            cx,
            |this, _window, cx| {
                this.request_mcp_status();
                cx.notify();
            },
        );

        let remote_w = p.metric(MetricsKey::ControlWidthNumeric);
        let duration_w =
            p.metric(MetricsKey::SpaceXl) + p.metric(MetricsKey::SpaceXl) + p.metric(MetricsKey::SpaceMd);
        let activity_w = duration_w;
        let requests_w = p.metric(MetricsKey::SpaceXl) + p.metric(MetricsKey::SpaceSm);

        let col_header = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .h(p.metric_rem(MetricsKey::ListGroupHeight))
            .px(p.metric_rem(MetricsKey::ListRowPaddingX))
            .bg(p.bg_canvas)
            .border_b(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_muted)
            .child(div().flex_1().child(SharedString::from(t("settings.mcp.connections.client"))))
            .child(
                div()
                    .w(rp(remote_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.remote"))),
            )
            .child(
                div()
                    .w(rp(duration_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.duration"))),
            )
            .child(
                div()
                    .w(rp(activity_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.last_activity"))),
            )
            .child(
                div()
                    .w(rp(requests_w))
                    .flex_shrink_0()
                    .child(SharedString::from(t("settings.mcp.connections.requests"))),
            );

        let mut body = div()
            .id("mcp-connections-list")
            .flex()
            .flex_col()
            .w_full();
        if connections.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .py(p.metric_rem(MetricsKey::EmptyStatePaddingY))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.mcp.connections.empty"))),
            );
        } else {
            for conn in connections {
                let client = if conn.user_agent.trim().is_empty() {
                    t("settings.mcp.connections.unknown_client")
                } else {
                    conn.user_agent.clone()
                };
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .w_full()
                        .min_h(p.metric_rem(MetricsKey::ListRowHeight))
                        .px(p.metric_rem(MetricsKey::ListRowPaddingX))
                        .border_b(p.metric_rem(MetricsKey::BorderWidth))
                        .border_color(p.border_subtle)
                        .child(
                            div()
                                .flex_1()
                                .min_w(rp(0.0))
                                .truncate()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.text_primary)
                                .child(SharedString::from(client)),
                        )
                        .child(
                            div()
                                .w(rp(remote_w))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(conn.remote_addr)),
                        )
                        .child(
                            div()
                                .w(rp(duration_w))
                                .flex_shrink_0()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(format_mcp_duration(
                                    conn.duration_seconds,
                                ))),
                        )
                        .child(
                            div()
                                .w(rp(activity_w))
                                .flex_shrink_0()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(format_mcp_idle(conn.idle_seconds))),
                        )
                        .child(
                            div()
                                .w(rp(requests_w))
                                .flex_shrink_0()
                                .font_family(mono_font())
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(p.text_secondary)
                                .child(SharedString::from(conn.requests.to_string())),
                        ),
                );
            }
        }
        let table = div()
            .flex()
            .flex_col()
            .w_full()
            .rounded(p.metric_rem(MetricsKey::RadiusMd))
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(p.border_subtle)
            .overflow_hidden()
            .child(col_header)
            .child(body);

        Some(
            Dialog::new("mcp-connections-dialog")
                .title(t("settings.mcp.connections.title"))
                .width(DialogWidth::Large)
                .body(table)
                .footer_items([refresh])
                .on_close(|this, _window, cx| {
                    this.settings_ui.mcp_connections_open = false;
                    cx.notify();
                })
                .render(&p, vw, vh, cx),
        )
    }

}
// ---------------------------------------------------------------------------
// Shared widget helpers
// ---------------------------------------------------------------------------

pub(super) fn mcp_issue_message(issue: &McpIssue) -> String {
    let key = format!("settings.mcp.error.{}", issue.code);
    if issue.detail.is_empty() {
        t(&key)
    } else {
        t_args(&key, &[("detail", issue.detail.clone())])
    }
}

pub(super) fn mcp_errors_for(
    map: &HashMap<&'static str, Vec<(String, bool)>>,
    field: &'static str,
) -> Vec<(String, bool)> {
    map.get(field).cloned().unwrap_or_default()
}

pub(super) fn mcp_has_error(errors: &[(String, bool)]) -> bool {
    errors.iter().any(|(_, is_error)| *is_error)
}

pub(super) fn mcp_inline_errors(
    issues: &[McpIssue],
    diagnostics: &[rabby_protocol::Diagnostic],
) -> (
    HashMap<&'static str, Vec<(String, bool)>>,
    Vec<(String, bool)>,
) {
    let mut map: HashMap<&'static str, Vec<(String, bool)>> = HashMap::new();
    for issue in issues {
        map.entry(issue.field)
            .or_default()
            .push((mcp_issue_message(issue), true));
    }
    let mut unmapped: Vec<(String, bool)> = Vec::new();
    for diag in diagnostics {
        let is_mcp = diag.pointer.starts_with("/mcp_server")
            || diag.code.contains("mcp")
            || diag.message.contains("mcp_server");
        if !is_mcp || (diag.severity != "error" && diag.severity != "warning") {
            continue;
        }
        let is_error = diag.severity == "error";
        match crate::settings_config::mcp_issue_field_for_pointer(&diag.pointer) {
            Some(field) => map
                .entry(field)
                .or_default()
                .push((diag.message.clone(), is_error)),
            None => unmapped.push((diag.message.clone(), is_error)),
        }
    }
    (map, unmapped)
}

pub(super) fn mcp_tab_strip(
    p: &Palette,
    active: McpTab,
    issue_tabs: [bool; McpTab::ALL.len()],
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    let items = McpTab::ALL
        .into_iter()
        .enumerate()
        .map(|(idx, tab)| {
            TabStripItem::new(
                format!("settings-mcp-tab-{}", tab.id()),
                t(tab.title_key()),
                tab == active,
                move |this, window, cx| {
                    this.set_mcp_tab(tab, window, cx);
                },
            )
            .error(issue_tabs[idx])
        })
        .collect();
    tab_strip(p, items, cx)
}

/// Form row for the MCP form: fixed control column aligned across all tabs,
/// with inline validation messages under the control.
pub(super) fn mcp_form_row(
    p: &Palette,
    title: String,
    description: Option<String>,
    control: AnyElement,
    errors: Vec<(String, bool)>,
) -> AnyElement {
    let align_start = !errors.is_empty();
    let mut row = FormRow::new(title)
        .description(description.unwrap_or_default())
        .width(p.metric(MetricsKey::ControlWidth))
        .control(control)
        .errors(errors);
    if align_start {
        row = row.align_start();
    }
    row.render(p)
}

/// Translate raw Core MCP listener errors into concise, actionable UI text.
/// The "enable MCP service" switch keeps transports/token valid, so there is
/// no longer a contradictory "enable Streamable HTTP transport first" hint.
pub(in crate::gpu_app) fn mcp_service_error_text(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if raw.contains("http_bind_failed") && (lower.contains("in use") || lower.contains("10048")) {
        return t("settings.mcp.error.port_in_use");
    }
    if raw.contains("mcp_http_token_unavailable") {
        return t("settings.mcp.error.token_unavailable");
    }
    if raw.contains("mcp_http_non_loopback_not_allowed") {
        return t("settings.mcp.error.non_loopback");
    }
    raw.strip_prefix("http_bind_failed: ")
        .unwrap_or(raw)
        .to_string()
}

pub(super) fn format_mcp_duration(seconds: u64) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub(super) fn format_mcp_idle(seconds: u64) -> String {
    if seconds < 5 {
        t("settings.mcp.connections.just_now")
    } else if seconds < 60 {
        t_args(
            "settings.mcp.connections.seconds_ago",
            &[("n", seconds.to_string())],
        )
    } else if seconds < 3600 {
        t_args(
            "settings.mcp.connections.minutes_ago",
            &[("n", (seconds / 60).to_string())],
        )
    } else {
        t_args(
            "settings.mcp.connections.hours_ago",
            &[("n", (seconds / 3600).to_string())],
        )
    }
}

// ---------------------------------------------------------------------------

