//! Connections modal interaction helpers, layout and conversion helpers.


use dotterm_theme::{MetricsKey, ResolvedTheme};
use gpui::{
    div, AnyElement, Context, FontWeight, IntoElement,
    ParentElement, SharedString,
    Styled as _,
};
use gpui_kit::TestSupportExt as _;
use serde_yaml::Value as YamlValue;

use super::super::icons::ui_icon_inline;
use super::super::profile_icons::{badge as shell_badge, ShellIconKind};
use super::super::widgets::*;
use super::super::util::{rp, Palette};
use super::super::GuiApp;
use crate::config_file_edit::ConnectionKind;
use crate::i18n::t;

use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
use super::*;

pub(in crate::gpu_app) fn newline_by_index(idx: usize) -> UiNewline {
    match idx {
        0 => UiNewline::Keep,
        1 => UiNewline::Strip,
        2 => UiNewline::Cr,
        3 => UiNewline::Lf,
        4 => UiNewline::Crlf,
        5 => UiNewline::ImplicitCr,
        _ => UiNewline::ImplicitLf,
    }
}

// ---------------------------------------------------------------------------
// Small shared widget helpers
// ---------------------------------------------------------------------------

pub(in crate::gpu_app) fn ui_tight_rows(rows: Vec<AnyElement>) -> Vec<AnyElement> {
    vec![div()
        .flex()
        .flex_col()
        .gap(gpui::rems(0.0))
        .w_full()
        .children(rows)
        .into_any_element()]
}

pub(in crate::gpu_app) fn ui_toggle_modal(
    p: &Palette,
    id: &'static str,
    checked: bool,
    toggle: fn(&mut UiModal),
    cx: &mut Context<GuiApp>,
) -> AnyElement {
    div()
        .flex()
        .justify_end()
        .w_full()
        .child(toggle_switch(
            id,
            p,
            checked,
            cx,
            move |this, _cx| {
                if let Some(m) = this.connections_ui.modal.as_mut() {
                    toggle(m);
                }
            },
        ))
        .into_any_element()
}

pub(in crate::gpu_app) fn modal_icon_preview(
    icon_text: &str,
    kind: UiKind,
    theme: &ResolvedTheme,
    p: &Palette,
) -> AnyElement {
    let lower = icon_text.to_ascii_lowercase();
    let shell_kind = if lower.contains("linux") || lower.contains("ubuntu") {
        ShellIconKind::Ubuntu
    } else if lower.contains("microchip") {
        ShellIconKind::Serial
    } else if lower.contains("network") {
        ShellIconKind::Telnet
    } else if lower.contains("git") {
        ShellIconKind::GitBash
    } else if lower.contains("windows") || lower.contains("powershell") {
        ShellIconKind::PowerShell
    } else {
        match kind {
            UiKind::Ssh => ShellIconKind::Ssh,
            UiKind::Serial => ShellIconKind::Serial,
            UiKind::Telnet => ShellIconKind::Telnet,
            UiKind::Wsl => ShellIconKind::Wsl,
            UiKind::Local => ShellIconKind::Local,
        }
    };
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
        .child(shell_badge(shell_kind, Some(theme),
            None,
            None,
        ))
        .into_any_element()
}

impl GuiApp {
    /// Shared anchored select trigger bound to the connections-UI dropdown
    /// state (`DropdownKind`). Renders the trigger with bounds capture so the
    /// dropdown layer can attach below it.
    pub(in crate::gpu_app) fn ui_select_control(
        &self,
        p: &Palette,
        id: impl Into<SharedString>,
        label: impl Into<String>,
        width: f32,
        kind: DropdownKind,
        muted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.connections_ui.dropdown == Some(kind);
        let anchors = self.connections_ui.anchors.clone();
        anchored_select(
            p,
            id,
            label,
            Some(width),
            open,
            false,
            muted,
            kind,
            anchors,
            cx,
            move |this, cx| {
                this.connections_ui.new_menu_open = false;
                this.connections_ui.dropdown = if this.connections_ui.dropdown == Some(kind) {
                    None
                } else {
                    Some(kind)
                };
                cx.notify();
            },
        )
    }

    pub(in crate::gpu_app) fn ui_modal_tabs(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = modal.current_tab();
        let items = tabs_for_kind(modal.kind)
            .iter()
            .map(|tab| {
                let tab = *tab;
                TabStripItem::new(
                    format!("connection-tab-{}", tab.id()),
                    t(tab.label_key()),
                    tab == active,
                    move |this, _window, cx| {
                        if let Some(modal) = this.connections_ui.modal.as_mut() {
                            modal.active_tab = tab;
                        }
                        this.connections_ui.dropdown = None;
                        this.connections_ui.sync_inputs = true;
                        cx.notify();
                    },
                )
            })
            .collect();
        div().child(tab_strip(p, items, cx)).into_any_element()
    }

    pub(in crate::gpu_app) fn ui_modal_left_column(
        &mut self,
        modal: &UiModal,
        theme: &ResolvedTheme,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name_field = modal_field(
            p,
            t("connections_ui.modal.name"),
            self.ui_text_input(p, "modal.name", false),
        );

        let group_display = self
            .ui_groups_map()
            .get(&modal.group)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let group_empty = group_display.is_empty();
        let group_label = if group_empty {
            t("connections.group_ungrouped")
        } else {
            group_display
        };
        let group_control = self.ui_select_control(
            p,
            "ui-select-ProfileGroup",
            group_label,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::ProfileGroup,
            group_empty,
            cx,
        );
        let group_field = modal_field(p, t("connections_ui.modal.group"), group_control);

        let icon_input = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .child(self.ui_text_input(p, "modal.icon", false)),
            )
            .child(modal_icon_preview(&modal.icon, modal.kind, theme, p));
        let icon_field = modal_field(p, t("connections_ui.modal.icon"), icon_input);

        let color_field = modal_field(
            p,
            t("connections_ui.modal.color"),
            self.ui_text_input(p, "modal.color", true),
        );

        let disable_row = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(p.metric_rem(MetricsKey::SpaceXxs))
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextBody))
                            .line_height(p.text_metric(MetricsKey::LineHeightBody))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t(
                                "connections_ui.modal.disable_dynamic_title",
                            ))),
                    )
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t(
                                "connections_ui.modal.disable_dynamic_title_desc",
                            ))),
                    ),
            )
            .child(toggle_switch(
                "ui-modal-disable-dynamic",
                p,
                modal.disable_dynamic_title,
                cx,
                |this, _cx| {
                    if let Some(modal) = this.connections_ui.modal.as_mut() {
                        modal.disable_dynamic_title = !modal.disable_dynamic_title;
                    }
                },
            ));

        let session_desc = if modal.session_end == UiSessionEnd::Auto {
            Some(t("connections_ui.modal.session_end_auto_desc"))
        } else {
            None
        };
        let session_label = t(modal.session_end.label_key());
        let session_select = self.ui_select_control(
            p,
            "ui-select-SessionEnd",
            session_label,
            p.metric(MetricsKey::SelectWidth),
            DropdownKind::SessionEnd,
            false,
            cx,
        );
        let mut session_field = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w_full()
            .child(field_label(t("connections_ui.modal.session_end"), p))
            .child(session_select);
        if let Some(desc) = session_desc {
            session_field = session_field.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(desc)),
            );
        }

        let clear_row = if modal.connectable {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(p.metric_rem(MetricsKey::SpaceSm))
                .w_full()
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextBody))
                        .line_height(p.text_metric(MetricsKey::LineHeightBody))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t("connections_ui.modal.clear_terminal"))),
                )
                .child(toggle_switch(
                    "ui-modal-clear-terminal",
                    p,
                    modal.clear_terminal,
                    cx,
                    |this, _cx| {
                        if let Some(modal) = this.connections_ui.modal.as_mut() {
                            modal.clear_terminal = !modal.clear_terminal;
                        }
                    },
                ))
                .into_any_element()
        } else {
            div().into_any_element()
        };

        div()
            .id("connection-modal-base")
            .w(p.metric_rem(MetricsKey::SelectWidth))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceMd))
            .min_h(gpui::rems(0.0))
            .child(name_field)
            .child(group_field)
            .child(icon_field)
            .child(color_field)
            .child(disable_row)
            .child(session_field)
            .child(clear_row)
            .into_any_element()
    }

    pub(in crate::gpu_app) fn render_ui_edit_modal_layer(
        &mut self,
        modal: &UiModal,
        p: &Palette,
        vw: f32,
        vh: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.clone();
        let title = modal.title();
        let tab_content_max =
            Dialog::body_max_height(p, true, p.metric(MetricsKey::TabHeight));

        let mut right_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(gpui::rems(0.0))
            .min_h(gpui::rems(0.0));
        right_col = right_col.child(self.ui_modal_tabs(modal, p, cx));
        let rows = self.ui_modal_content(modal, &theme, p, cx);
        right_col = right_col.child(
            div()
                .id("connection-modal-tab-content")
                .test_support()
                .flex()
                .flex_col()
                .w_full()
                .max_h(rp(tab_content_max))
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .w_full()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .children(rows),
                ),
        );

        let mut body = div()
            .flex()
            .w_full()
            .flex_shrink_0()
            .min_h(gpui::rems(0.0))
            .gap(p.metric_rem(MetricsKey::SpaceLg))
            .items_start();
        if !modal.defaults_mode {
            body = body.child(self.ui_modal_left_column(modal, &theme, p, cx));
        }
        body = body.child(right_col);

        let save_label = if modal.busy {
            t("connections.saving")
        } else {
            t("connections_ui.modal.save")
        };
        let cancel_label = t("connections_ui.modal.cancel");
        let mut footer = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full();
        if let Some(message) = modal.error.clone() {
            footer = footer.child(
                div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .flex_1()
                    .min_w(gpui::rems(0.0))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(ui_icon_inline("alert", p, p.danger))
                    .child(
                        div()
                            .min_w(gpui::rems(0.0))
                            .truncate()
                            .child(SharedString::from(message)),
                    ),
            );
        } else {
            footer = footer.child(div().flex_1());
        }
        footer = footer
            .child(secondary_button(
                p,
                "connection-modal-cancel",
                cancel_label,
                None,
                cx,
                |this, _window, cx| {
                    this.ui_close_modal(cx);
                },
            ))
            .child(primary_button(
                p,
                "connection-modal-save",
                save_label,
                None,
                true,
                cx,
                |this, _window, cx| {
                    this.ui_save_modal(cx);
                },
            ));
        let max_height = (vh - p.metric(MetricsKey::SpaceLg) * 2.0)
            .min(p.metric(MetricsKey::DialogMaxHeight));
        Dialog::new("connection-modal")
            .title(title)
            .width(DialogWidth::Large)
            .max_height(max_height)
            .body(body)
            .footer(footer)
            .on_close(|this, _window, cx| {
                this.ui_close_modal(cx);
            })
            .render(p, vw, vh, cx)
    }
}

pub(in crate::gpu_app) struct UiGroupDef {
    pub(in crate::gpu_app) id: String,
    pub(in crate::gpu_app) name: String,
    pub(in crate::gpu_app) parent: String,
    pub(in crate::gpu_app) icon: String,
    pub(in crate::gpu_app) color: String,
}

pub(in crate::gpu_app) fn ui_kind_to_connection(kind: UiKind) -> ConnectionKind {
    match kind {
        UiKind::Local => ConnectionKind::Local,
        UiKind::Ssh => ConnectionKind::Ssh,
        UiKind::Serial => ConnectionKind::Serial,
        UiKind::Telnet => ConnectionKind::Telnet,
        UiKind::Wsl => ConnectionKind::Wsl,
    }
}

pub(in crate::gpu_app) fn ui_kind_from_connection(kind: ConnectionKind) -> UiKind {
    match kind {
        ConnectionKind::Local => UiKind::Local,
        ConnectionKind::Ssh => UiKind::Ssh,
        ConnectionKind::Serial => UiKind::Serial,
        ConnectionKind::Telnet => UiKind::Telnet,
        ConnectionKind::Wsl => UiKind::Wsl,
    }
}

pub(in crate::gpu_app) fn yaml_str<'a>(value: &'a YamlValue, key: &str) -> Option<&'a str> {
    value.get(key).and_then(YamlValue::as_str)
}

pub(in crate::gpu_app) fn yaml_bool(value: &YamlValue, key: &str) -> Option<bool> {
    value.get(key).and_then(YamlValue::as_bool)
}

pub(in crate::gpu_app) fn yaml_u64(value: &YamlValue, key: &str) -> Option<u64> {
    value.get(key).and_then(YamlValue::as_u64)
}

pub(in crate::gpu_app) fn yaml_env_rows(value: &YamlValue) -> Vec<(String, String)> {
    value
        .as_mapping()
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| {
                    let key = k.as_str()?.to_string();
                    let val = match v {
                        YamlValue::String(s) => s.clone(),
                        YamlValue::Null => String::new(),
                        other => serde_yaml::to_string(other)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    };
                    Some((key, val))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(in crate::gpu_app) fn ui_flow_toggles(flow_control: &str) -> (bool, bool) {
    match flow_control.trim().to_ascii_lowercase().as_str() {
        "hardware" | "rtscts" => (true, false),
        "software" | "xonxoff" => (false, true),
        _ => (false, false),
    }
}

pub(in crate::gpu_app) fn ui_flow_control_value(rtscts: bool, xon: bool) -> &'static str {
    if rtscts {
        "hardware"
    } else if xon {
        "software"
    } else {
        "none"
    }
}

pub(in crate::gpu_app) fn ui_parity_from_str(raw: &str) -> UiParity {
    match raw.trim().to_ascii_lowercase().as_str() {
        "even" => UiParity::Even,
        "odd" => UiParity::Odd,
        "mark" => UiParity::Mark,
        "space" => UiParity::Space,
        _ => UiParity::None,
    }
}

pub(in crate::gpu_app) fn ui_parity_str(parity: UiParity) -> &'static str {
    match parity {
        UiParity::None => "none",
        UiParity::Even => "even",
        UiParity::Odd => "odd",
        UiParity::Mark => "mark",
        UiParity::Space => "space",
    }
}

pub(in crate::gpu_app) fn parity_values() -> Vec<UiParity> {
    let mut values = vec![UiParity::None, UiParity::Even, UiParity::Odd];
    if cfg!(windows) {
        values.push(UiParity::Mark);
        values.push(UiParity::Space);
    }
    values
}

pub(in crate::gpu_app) fn ui_session_end_from_str(raw: &str) -> UiSessionEnd {
    match raw.trim() {
        "keep" => UiSessionEnd::Keep,
        "reconnect" => UiSessionEnd::Reconnect,
        "close" => UiSessionEnd::Close,
        _ => UiSessionEnd::Auto,
    }
}

pub(in crate::gpu_app) fn ui_session_end_str(end: UiSessionEnd) -> &'static str {
    match end {
        UiSessionEnd::Auto => "auto",
        UiSessionEnd::Keep => "keep",
        UiSessionEnd::Reconnect => "reconnect",
        UiSessionEnd::Close => "close",
    }
}

pub(in crate::gpu_app) fn ui_auth_from_str(raw: Option<&str>) -> UiAuth {
    match raw.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "password" => UiAuth::Password,
        "private_key" | "privatekey" | "private-key" | "key" => UiAuth::Key,
        "agent" => UiAuth::Agent,
        "keyboard-interactive" | "keyboardinteractive" | "keyboard_interactive" | "interactive" => {
            UiAuth::Interactive
        }
        _ => UiAuth::Auto,
    }
}

pub(in crate::gpu_app) fn ui_auth_str(auth: UiAuth) -> &'static str {
    match auth {
        UiAuth::Auto => "auto",
        UiAuth::Password => "password",
        UiAuth::Key => "private_key",
        UiAuth::Agent => "agent",
        UiAuth::Interactive => "keyboard-interactive",
    }
}

pub(in crate::gpu_app) fn secret_ref_for(profile_id: &str, field: &str) -> String {
    let id = profile_id.trim();
    let id = if id.is_empty() { "profile" } else { id };
    format!("secret://ssh/{id}/{field}")
}

pub(in crate::gpu_app) fn secret_is_configured(uri: &str) -> bool {
    let uri = uri.trim();
    if uri.is_empty() {
        return false;
    }
    dotterm_secrets::SecretResolver::default().is_configured(uri)
}

pub(in crate::gpu_app) fn split_command_line(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut has = false;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
                continue;
            }
            if q == '"' && ch == '\\' && chars.peek() == Some(&'"') {
                chars.next();
                cur.push('"');
                has = true;
                continue;
            }
            cur.push(ch);
            has = true;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                has = true;
            }
            '\\' => {
                if let Some(&next) = chars.peek() {
                    if next.is_whitespace() || matches!(next, '"' | '\'' | '\\') {
                        chars.next();
                        cur.push(next);
                        has = true;
                        continue;
                    }
                }
                cur.push('\\');
                has = true;
            }
            c if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

pub(in crate::gpu_app) fn is_valid_group_icon_name(raw: &str) -> bool {
    matches!(raw.trim(), "far fa-folder" | "fas fa-folder")
        || crate::config_file_edit::is_valid_icon_name(raw.trim())
}

pub(in crate::gpu_app) fn quote_command_token(token: &str) -> String {    if token.is_empty() {
        return "\"\"".to_string();
    }
    if token.chars().any(|c| c.is_whitespace() || matches!(c, '"' | '\'')) {
        format!("\"{}\"", token.replace('"', "\\\""))
    } else {
        token.to_string()
    }
}

pub(in crate::gpu_app) fn join_command_line(program: &str, args: &[String]) -> String {
    let mut tokens = Vec::new();
    if !program.trim().is_empty() {
        tokens.push(quote_command_token(program.trim()));
    }
    for arg in args {
        tokens.push(quote_command_token(arg));
    }
    tokens.join(" ")
}

pub(in crate::gpu_app) fn split_host_port(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, port)) = rest.split_once("]:") {
            return (host.to_string(), port.to_string());
        }
    }
    if let Some((host, port)) = raw.rsplit_once(':') {
        if !host.contains(':') {
            return (host.to_string(), port.to_string());
        }
    }
    (raw.to_string(), String::new())
}

pub(in crate::gpu_app) fn format_host_port(host: &str, port: &str) -> String {
    let host = host.trim();
    let port = port.trim();
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub(in crate::gpu_app) fn yaml_scripts(conn: &YamlValue) -> Vec<UiScript> {
    conn.get("scripts")
        .and_then(YamlValue::as_sequence)
        .map(|seq| {
            seq.iter()
                .map(|item| UiScript {
                    expect: yaml_str(item, "expect").unwrap_or("").to_string(),
                    send: yaml_str(item, "send").unwrap_or("").to_string(),
                    is_regex: yaml_bool(item, "is_regex")
                        .or_else(|| yaml_bool(item, "isRegex"))
                        .unwrap_or(false),
                    optional: yaml_bool(item, "optional").unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(in crate::gpu_app) fn yaml_backspace(conn: &YamlValue) -> UiBackspace {
    conn.get("input")
        .and_then(|input| yaml_str(input, "backspace"))
        .map(ui_backspace_from_str)
        .unwrap_or(UiBackspace::PassThrough)
}

pub(in crate::gpu_app) fn yaml_stream_fields(conn: &YamlValue) -> (UiInputMode, UiNewline, UiOutputMode, UiNewline) {
    (
        yaml_str(conn, "input_mode")
            .map(ui_input_mode_from_str)
            .unwrap_or(UiInputMode::Normal),
        yaml_str(conn, "input_newlines")
            .map(|v| ui_newline_from_str(Some(v)))
            .unwrap_or(UiNewline::Keep),
        yaml_str(conn, "output_mode")
            .map(ui_output_mode_from_str)
            .unwrap_or(UiOutputMode::Normal),
        yaml_str(conn, "output_newlines")
            .map(|v| ui_newline_from_str(Some(v)))
            .unwrap_or(UiNewline::Keep),
    )
}
