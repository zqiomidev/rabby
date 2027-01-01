//! Source assertion tests: widgets.

use super::*;

#[cfg(feature = "gpu")]
#[test]
fn gpu_app_encodes_ctrl_c_and_uses_builtin_theme() {
    let app = rabby_gui::gpu_app::GuiApp::new();
    assert_eq!(app.ctrl_c_bytes(), vec![0x03]);
    assert_eq!(
        app.ipc().protocol_version,
        rabby_protocol::PROTOCOL_VERSION
    );
}

#[test]
fn gui_controls_use_shared_widgets_without_duplicate_definitions() {
    let widgets = source("gpu_app/widgets");
    let conn = source("gpu_app/connections");
    let dialogs = source("gpu_app/connection_dialogs.rs");
    let picker = source("gpu_app/picker.rs");
    let topbar = source("gpu_app/topbar.rs");
    let main_panel = source("gpu_app/main_panel.rs");
    let settings_view = source("gpu_app/settings_view");
    let bottom = source("gpu_app/bottom.rs");

    for needle in [
        "struct FormRow",
        "struct TabStripItem",
        "fn tab_strip",
        "fn input_box_styled",
        "fn textarea_box",
        "fn readonly_field",
        "fn toggle_switch",
        "fn checkbox",
        "fn segmented_control",
        "fn button(",
        "fn primary_button",
        "fn secondary_button",
        "fn danger_button",
        "fn icon_button",
        "struct DropdownItem",
        "fn dropdown_panel",
        "fn anchored_select",
        "fn badge(",
        "fn key_badge",
        "fn elevated_panel",
        "fn overlay_backdrop",
    ] {
        assert!(widgets.contains(needle), "shared widget missing: {needle}");
    }
    // Multi-line inputs must stretch the inner textarea across the framed
    // box; a column wrapper with items_start otherwise collapses its width
    // and clicks fall through without focusing the field.
    assert!(
        widgets.contains("fn textarea_box")
            && widgets.contains(
                "let content = div()
        .flex()
        .flex_1()
        .w_full()"
            ),
        "textarea_box must give its inner textarea full width"
    );

    // connections_ui must reuse the shared base widgets instead of
    // re-implementing its own button/input/toggle/select/row clones.
    for duplicate in [
        "fn static_input(",
        "fn select_box(",
        "fn toggle_switch_action(",
        "fn toggle_switch_ui(",
        "fn primary_button(",
        "fn danger_button(",
        "fn secondary_button(",
        "fn badge_element(",
        "fn form_row(",
        "fn required_checkbox(",
        "fn anchored_select_control(",
        "fn anchored_input_control(",
        "fn clickable_anchored(",
        "fn anchor_wrap(",
        "fn compact_select_control(",
        "struct DropOption",
    ] {
        assert!(
            !conn.contains(duplicate),
            "duplicate local control definition left in connections_ui: {duplicate}"
        );
    }
    for needle in [
        "super::super::widgets",
        "input_box_styled(",
        "toggle_switch(",
        "FormRow::new(",
        "tab_strip(",
        "anchored_select(",
        "dropdown_panel(",
        "icon_button(",
        "button(",
        "primary_button(",
        "secondary_button(",
        "danger_button(",
        "badge(",
        "key_badge(",
        "Dialog::new(",
        "overlay_backdrop(",
    ] {
        assert!(
            conn.contains(needle),
            "connections_ui missing shared widget {needle}"
        );
    }

    for (name, source, needles) in [
        (
            "connection_dialogs",
            dialogs,
            &[
                "super::widgets",
                "checkbox(",
                "input_box_styled(",
                "key_badge(",
                "primary_button(",
                "secondary_button(",
                "Dialog::new(",
            ] as &[&str],
        ),
        (
            "picker",
            picker,
            &["input_box_styled(", "key_badge(", "Dialog::new("],
        ),
        ("topbar", topbar, &["icon_button(", "IconButtonOptions"]),
        (
            "main_panel",
            main_panel,
            &[
                "icon_button(",
                "input_box_styled(",
                "button(",
                "ButtonOptions",
            ],
        ),
        (
            "bottom",
            bottom,
            &[
                "Dialog::new(",
                "input_box_styled(",
                "textarea_box(",
                "primary_button(",
                "secondary_button(",
            ],
        ),
        (
            "settings_view",
            settings_view,
            &[
                "FormRow::new",
                "tab_strip(",
                "select_dropdown(",
                "icon_button(",
                "input_box_styled(",
                "text_input_control(",
            ],
        ),
    ] {
        for needle in needles {
            assert!(
                source.contains(needle),
                "{name} missing shared widget usage: {needle}"
            );
        }
    }
    // No duplicated select-with-error wrapper or hand-rolled MCP row/tab
    // markup remains in settings_view.
    assert!(!settings_view.contains("select_with_error"));
    assert!(settings_view.contains("mcp_tab_strip"));
    assert!(settings_view.contains("mcp_form_row"));
    // Local topbar button factories are gone.
    assert!(!topbar.contains("fn action_button("));
    assert!(!topbar.contains("fn tab_action_button("));
    assert!(!topbar.contains("fn window_control_button("));
    // Picker/dialog inputs no longer reach into raw input widgets directly.
    assert!(!picker.contains("input_widget("));
    assert!(!dialogs.contains("input_widget("));
}

#[test]
fn gui_corner_radius_uses_unified_tokens() {
    let util = source("gpu_app/util.rs");
    assert!(util.contains("MetricsKey::RadiusMd"));
    assert!(!util.contains("RADIUS_SM"));
    assert!(!util.contains("RADIUS_MD"));
    assert!(!util.contains("RADIUS_LG"));
    let widgets = source("gpu_app/widgets");
    assert!(widgets.contains("fn elevated_panel(p: &Palette)"));
    assert!(widgets.contains("MetricsKey::RadiusLg"));
    assert!(widgets.contains("MetricsKey::RadiusMd"));
    assert!(!widgets.contains("pub radius: f32"));
    let sources = [
        util,
        widgets,
        source("gpu_app/bottom.rs"),
        source("gpu_app/config_panels"),
        source("gpu_app/connections"),
        source("gpu_app/connections"),
        source("gpu_app/connection_dialogs.rs"),
        source("gpu_app/about.rs"),
        source("gpu_app/main_panel.rs"),
        source("gpu_app/picker.rs"),
        source("gpu_app/plugin_actions.rs"),
        source("gpu_app/profile_icons.rs"),
        source("gpu_app/settings_view"),
        source("gpu_app/term_menu.rs"),
        source("gpu_app/topbar.rs"),
    ];
    for source in sources {
        for marker in [".rounded(px(", ".rounded(gpui::rems("] {
            let mut rest = source;
            while let Some(pos) = rest.find(marker) {
                let after = &rest[pos + marker.len()..];
                assert!(
                    !after.chars().next().is_some_and(|c| c.is_ascii_digit()),
                    "hard-coded corner radius literal found after {marker}"
                );
                rest = after;
            }
        }
        for forbidden in [".rounded_sm()", ".rounded_lg()", "pub radius: f32"] {
            assert!(
                !source.contains(forbidden),
                "non-token radius usage: {forbidden}"
            );
        }
        // `MenuRow::rounded_md()` is the shared tokenized menu-row builder
        // (sets `MetricsKey::RadiusMd`); it must never come from raw gpui.
        if source.contains(".rounded_md()") {
            assert!(
                source.contains("MenuRow::new")
                    && widgets.contains("fn rounded_md")
                    && widgets.contains("self.radius = Some(MetricsKey::RadiusMd)"),
                "non-token rounded_md usage outside the shared MenuRow builder"
            );
        }
    }
    // Shared dialogs/overlays route through the elevated surface/Dialog
    // helpers in widgets; callers never pass raw palette arguments.
    for source in [
        widgets,
        source("gpu_app/picker.rs"),
        source("gpu_app/connection_dialogs.rs"),
        source("gpu_app/topbar.rs"),
        source("gpu_app/bottom.rs"),
        source("gpu_app/connections"),
    ] {
        assert!(!source.contains("elevated_panel(&p,"));
        assert!(!source.contains("elevated_panel(p,"));
    }
    for source in [
        source("gpu_app/picker.rs"),
        source("gpu_app/connection_dialogs.rs"),
        source("gpu_app/connections"),
    ] {
        assert!(source.contains("Dialog::new("));
    }
}

#[test]
fn config_panels_use_dropdowns_switches_default_highlights_and_scope_bindings() {
    let panels = source("gpu_app/config_panels");
    let widgets = source("gpu_app/widgets");
    let settings_view = source("gpu_app/settings_view");
    let about = source("gpu_app/about.rs");
    let config = source("settings_config");
    let defaults = file("../../crates/logging/src/highlights/defaults.rs");
    let workspace = source("workspace_config.rs");
    let profile = file("../../crates/profile/src/model.rs");
    let mcp_server = file("../../crates/mcp-server/src/server.rs");

    // Logging: format/timezone/schedule are anchored dropdowns, path uses
    // the native folder picker (read-only field), and session/group
    // defaults are switches.
    assert!(panels.contains("PanelDropdown::LogFormat"));
    assert!(panels.contains("PanelDropdown::LogTimezone"));
    assert!(panels.contains("PanelDropdown::LogSchedule"));
    assert!(!panels.contains("log-sess-sched\",\n                            &[\"hourly\""));
    assert!(about.contains("PanelDropdown::LogLevel"));
    assert!(!about.contains("segmented_control("));
    // All four session binding/permission pages share one card-style list.
    assert!(panels.contains("panel_binding_list("));
    assert!(settings_view.contains("panel_binding_list("));
    assert!(!panels.contains("panel_table_group_row"));
    assert!(!panels.contains("panel_table_child_row"));
    // Binding cards have stable row ids (immediate hover repaint) and
    // collapsible profile groups.
    assert!(panels.contains("binding-group-row-"));
    assert!(panels.contains("binding-group-toggle-"));
    assert!(panels.contains("binding-child-"));
    assert!(panels.contains("binding_collapsed"));
    assert!(panels.contains("\"chevron-right\""));
    // Highlight group rows no longer duplicate the global/binding off
    // controls with a per-group switch; every group uses the same marker.
    assert!(!panels.contains("toggle_highlight_group_enabled"));
    assert!(!panels.contains("hl-group-enabled-"));
    // Quick-command default group uses an explicit badge + star action
    // instead of raw "★" / checkmark iconography.
    assert!(panels.contains("settings.quick_commands.default_badge"));
    assert!(panels.contains("cmd-group-default-"));
    assert!(panels.contains("\"star\""));
    assert!(!panels.contains("SharedString::from(\"★\")"));
    assert!(!panels.contains("SharedString::from(format!(\"cmd-group-default-{idx}\")),\n                                \"check\""));
    // Row action hit areas use the shared tokenized icon button helper
    // (metrics.list.action_size + 16px inline icons) with accessible ids.
    assert!(panels.contains("row_icon_button("));
    assert!(widgets.contains("fn row_icon_button("));
    assert!(widgets.contains("MetricsKey::ListActionSize"));
    assert!(!panels.contains("icon(icon_name, 15.0,"));
    // Quick-command rows show name + command on one line.
    assert!(panels.contains("cmd-edit-"));
    assert!(!panels.contains(".flex_col()\n                                    .flex_1\n                                    .min_w(rp(0.))\n                                    .gap(gpui::rems(1.0 / 13.0))"));
    assert!(panels.contains("choose_logging_dir"));
    assert!(!panels.contains("reset_logging_dir"));
    assert!(!panels.contains("log-sess-dir-reset"));
    assert!(panels.contains("prompt_for_paths"));
    assert!(panels.contains("directories: true"));
    assert!(panels.contains("OpenFolderField::new("));
    assert!(panels.contains("set_logging_group_default"));
    assert!(panels.contains("set_logging_profile_default"));
    assert!(panels.contains("log-group-enabled-"));
    assert!(panels.contains("log-profile-enabled-"));
    assert!(!panels.contains("PanelDropdown::LogGroup"));
    assert!(!panels.contains("PanelDropdown::LogProfile"));

    // Highlights: common rules live directly in the default group; no
    // separate "built-in" templates layer or user-facing ID fields.
    assert!(defaults.contains("pub fn default_highlight_rules"));
    assert!(defaults.contains("\"timestamp\""));
    assert!(defaults.contains("\"ipv4\""));
    assert!(defaults.contains("\"version\""));
    assert!(defaults.contains("\"hex\""));
    assert!(defaults.contains("\"info\""));
    assert!(defaults.contains("\"error\""));
    assert!(workspace.contains("highlights: default_highlight_rules()"));
    assert!(workspace.contains("None => default_highlight_rules()"));
    assert!(!panels.contains("builtin_templates"));
    assert!(!panels.contains("highlight_templates"));
    assert!(!panels.contains("add_highlight_template"));
    // Highlight, quick-command and trigger lists share one table/header
    // component with fixed/ellipsis columns and no up/down reorder actions.
    assert!(panels.contains("panel_table_header("));
    assert!(panels.contains("panel_table_row("));
    assert!(panels.contains("settings.common.column.name"));
    assert!(!panels.contains("hl-scheme-name"));
    assert!(!panels.contains("hl-bind-search"));
    assert!(!panels.contains("move_highlight_rule"));
    assert!(!panels.contains("move_quick_command"));
    assert!(!panels.contains("move_trigger_rule"));
    assert!(panels.contains("settings.highlights.enabled"));
    assert!(config.contains("pub fn unique_id_from_name"));
    for removed in ["hl-d-id", "hl-g-id", "cmd-d-id", "cmd-g-id"] {
        assert!(
            !panels.contains(removed),
            "user-facing id field still present: {removed}"
        );
    }

    // Quick commands: name + command only; the same shared dialog window
    // is reused by the bottom command dock and Settings -> Quick commands.
    let bottom_source = source("gpu_app/bottom.rs");
    assert!(bottom_source.contains("settings.quick_commands.field.name"));
    assert!(bottom_source.contains("settings.quick_commands.field.command"));
    assert!(panels.contains("open_settings_quick_command_dialog"));
    assert!(!panels.contains("CmdDialog"));
    assert!(!panels.contains("settings.quick_commands.field.id"));
    assert!(panels.contains("PanelDropdown::CmdGroup"));
    assert!(panels.contains("PanelDropdown::CmdSession"));

    // MCP: session access has per-group and per-session switches enforced
    // by the server; tool permissions stay separate.
    assert!(settings_view.contains("set_mcp_session_group"));
    assert!(settings_view.contains("set_mcp_session_profile"));
    assert!(settings_view.contains("settings-mcp-session-profile-"));
    assert!(config.contains("session_profiles"));
    assert!(config.contains("session_access.profiles"));
    assert!(profile.contains("pub fn allows_session("));
    assert!(mcp_server.contains("allows_session(&info.profile_id"));
    assert!(mcp_server.contains("allows_session(&params.profile_id"));
}
