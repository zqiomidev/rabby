//! Source assertion tests: connections.

use super::*;

#[test]
fn platform_duplicate_bash_hidden_and_default_uses_concrete_shell() {
    let app = source("gpu_app");
    let connections = source("gpu_app/connections");
    let core = file("../../apps/core/src/rpc.rs");
    assert!(app.contains("pub(super) fn is_platform_duplicate_bash"));
    assert!(app.contains("preferred_concrete_shell_profile"));
    assert!(app.contains("\"auto-shell-powershell\""));
    assert!(connections.contains("is_platform_duplicate_bash(&summary.id)"));
    assert!(connections.contains("is_platform_duplicate_bash(&s.id)"));
    assert!(core.contains("\"auto-shell-powershell\""));
    // `local-default` and its hidden compat profile are gone entirely.
    assert!(!app.contains("hidden_compat_profile"));
    assert!(!core.contains("local-default"));
    // Bash / Git Bash resolve to the same shell per platform: keep one
    // visible (Windows: git-bash; POSIX: local-bash), hide the duplicate.
    assert!(app.contains("\"local-bash\" => cfg!(windows)"));
    assert!(app.contains("\"git-bash\" => !cfg!(windows)"));
    // PowerShell 7 on Windows is shown by auto-detection only when pwsh.exe
    // exists; the static built-in is hidden from lists to avoid duplicates.
    assert!(app.contains("\"windows-pwsh\" => cfg!(windows)"));
    assert!(app.contains("auto-shell-pwsh"));
    assert!(core.contains("auto-shell-pwsh"));
}

#[test]
fn connections_management_page_and_modal_are_wired_to_core() {
    let app = source("gpu_app");
    let connections = source("gpu_app/connections");
    let config_edit = source("config_file_edit");
    let icons = source("gpu_app/icons.rs");

    // Self-contained module declaration + state field + pending responses.
    assert!(app.contains("mod connections;"));
    assert!(app.contains("connections::ConnectionsUi"));
    assert!(connections.contains("fn ui_inputs_prepare("));
    assert!(connections.contains("fn connections_ui_overlay_key("));
    for pending in [
        "ConnectionsEditFetch",
        "ConnectionsDuplicateFetch",
        "ConnectionsCreate",
        "ConnectionsSave",
        "ConnectionsDelete",
        "ConnectionsValidate",
    ] {
        assert!(app.contains(pending), "missing Pending variant: {pending}");
    }

    // Entry points for the settings shell + modals at window root.
    assert!(connections.contains("fn render_connections_ui_page("));
    assert!(connections.contains("fn render_connections_ui_overlays("));
    for id in [
        "connections-new",
        "connections-list",
        "connections-filter-box",
        "connections-default-profile",
        "connections-tab-configs",
        "connections-tab-advanced",
        "conn-ui-group-",
        "conn-row-",
        "conn-play-",
        "conn-dup-",
        "conn-eye-",
        "conn-del-",
        "connection-modal",
        "connection-modal-base",
        "connection-modal-save",
        "connection-modal-cancel",
        "connection-modal-tab-content",
        "connection-tab-",
        "connection-delete-confirm",
        "connections-picker",
        "connections-picker-row-",
        "connections-new-menu",
        "ui-select-ProfileGroup",
    ] {
        assert!(connections.contains(id), "missing connections UI id: {id}");
    }
    assert!(connections.contains("Dialog::new(\"connection-modal\")"));
    // The legacy single-page/monolith modal ids stay removed.
    for removed in [
        "render_connections_page(",
        "render_connections_modals",
        "connection-kind-row",
        "connection-tabs",
        "connection-modal-close",
        "conn-choice-",
        "conn-field-",
        "conn-icon-preset-",
    ] {
        assert!(
            !connections.contains(removed),
            "retired connections UI id still present: {removed}"
        );
    }
    // Tab split + per-field validation location wiring.
    assert!(connections.contains("tabs_for_kind"));
    assert!(connections.contains("ui_modal_tabs"));
    assert!(connections.contains("current_tab"));
    assert!(connections.contains("active_tab"));
    assert!(connections.contains("modal.error = None"));
    assert!(config_edit.contains("tab_for_field"));
    // Retired monolithic form helpers are gone (replaced by tabbed form rows
    // and 2-column choice grids).
    for removed in [
        "fn pair_fields",
        "fn kind_choice_field(",
        "fn choice_field(",
    ] {
        assert!(
            !connections.contains(removed),
            "retired helper still present: {removed}"
        );
    }
    assert!(connections.contains("set_default_profile"));

    // All Core profile operations go through IPC (never direct file writes).
    for op in [
        "profile_list",
        "profile_read",
        "profile_validate",
        "profile_save",
        "profile_create",
        "profile_delete",
    ] {
        assert!(
            connections.contains(&format!("ipc.{op}")),
            "missing Core IPC op: {op}"
        );
    }
    assert!(!connections.contains("std::fs::write"));
    assert!(!connections.contains("fs::write"));
    assert!(connections.contains("open_session_for_profile"));
    // Read-only built-in/auto rows only expose launch/duplicate; user rows
    // additionally expose edit/delete.
    assert!(connections.contains("read_only: origin != ConnectionOrigin::User"));
    assert!(connections.contains("if !profile.read_only {"));

    // Pure YAML patching / id generation / grouping / form validation.
    for item in [
        "pub fn patch_yaml_fields",
        "pub fn replace_top_level_id",
        "pub fn suggest_connection_id",
        "pub fn duplicate_profile_id",
        "pub fn build_connection_groups",
        "pub fn from_template",
        "pub fn validate(&self)",
        "new_connection_template",
    ] {
        assert!(config_edit.contains(item), "missing pure logic: {item}");
    }
    assert!(icons.contains("\"trash\""));

    // Locale terminology: no user-facing "Profile" wording and no leftover
    // built-in-editor section/keys.
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");
    assert!(
        !zh.contains("\neditor:"),
        "old editor locale section still present (zh)"
    );
    assert!(
        !en.contains("\neditor:"),
        "old editor locale section still present (en)"
    );
    assert!(!zh.contains("内置编辑器"));
    assert!(!en.to_lowercase().contains("built-in editor"));
    for key in [
        "notices.format_done",
        "notices.format_already",
        "notices.secret_cleared",
        "notices.merged_conflicts",
        "notices.no_editable_profile",
        "notices.validate_failed_code",
        "notices.new_profile_written",
        "notices.unsaved_cancel_reload",
    ] {
        assert!(!zh.contains(key), "editor leftover in zh-CN: {key}");
        assert!(!en.contains(key), "editor leftover in en-US: {key}");
    }
    for text in [zh, en] {
        for key in [
            "title",
            "filter_placeholder",
            "group_ungrouped",
            "group_ssh_config",
            "group_builtin",
            "read_only_hint",
            "copy_name",
            "delete_confirm",
            "modal_new_title",
            "modal_edit_title",
            "validation_warning",
        ] {
            assert!(text.contains(key), "missing connections locale key: {key}");
        }
    }
    for line in zh.lines().chain(en.lines()) {
        if let Some((_, value)) = line.split_once(": \"") {
            let visible = value.replace("{profile}", "");
            assert!(
                !visible.contains("Profile") && !visible.contains("profile"),
                "user-facing Profile wording left: {line}"
            );
        }
    }
    assert!(zh.contains("显示配置文件"));
    assert!(en.contains("Show config file"));
    assert!(!zh.contains("编辑 Profile"));
    assert!(!en.contains("Edit Profile"));
    assert!(!zh.contains("\nsidebar:"));
    assert!(!en.contains("\nsidebar:"));
    assert!(!zh.contains("edit_file:"));
    assert!(!en.contains("edit_file:"));
    assert!(!zh.contains("hide_sidebar"));
    assert!(!en.contains("hide_sidebar"));
    assert!(!zh.contains("edit_profile:"));
    assert!(!en.contains("edit_profile:"));

    // Removed built-in editor UI and selector/gear right-click editing stay removed.
    let main_panel = source("gpu_app/main_panel.rs");
    assert!(!main_panel.contains("editor_window"));
    assert!(!main_panel.contains("editor_view"));
    assert!(!main_panel.contains("open_profile_in_editor"));
    assert!(!main_panel.contains("render_picker_menu"));
    assert!(main_panel.contains("failed-open-connections"));
    assert!(main_panel.contains("SettingsPage::Connections"));
    assert!(!app.contains("picker_menu"));
    assert!(!app.contains("PickerMenu"));
    assert!(!app.contains("open_profile_in_editor"));
    assert!(!connections.contains("editor_view"));
    assert!(!connections.contains("editor_window"));
}

#[test]
fn connections_ui_overlays_keep_dialogs_visible_under_dropdowns() {
    let ui = source("gpu_app/connections");
    let main_panel = source("gpu_app/main_panel.rs");
    let settings_view = source("gpu_app/settings_view");

    let start = ui
        .find("fn render_connections_ui_overlays(")
        .expect("connections overlay entry point");
    let end = ui[start..]
        .find("\n    pub(in crate::gpu_app) fn render_ui_new_menu_layer(")
        .map(|offset| start + offset)
        .expect("overlay function end");
    let body = &ui[start..end];

    // The overlay entry returns stacked layers instead of one exclusive
    // Option: a dropdown is painted above the modal/picker/menu underneath
    // so opening a select inside a dialog never hides the dialog.
    assert!(body.contains("-> Vec<AnyElement>"));
    assert!(!body.contains("return Some(self.render_ui_dropdown_layer"));
    for needle in [
        "layers.push(self.render_ui_group_modal_layer(",
        "layers.push(self.render_ui_edit_modal_layer(",
        "layers.push(self.render_ui_delete_group_layer(",
        "layers.push(self.render_ui_delete_profile_layer(",
        "layers.push(self.render_ui_picker_layer_real(",
        "layers.push(self.render_ui_new_menu_layer(",
        "layers.push(self.render_ui_dropdown_layer(",
    ] {
        assert!(body.contains(needle), "overlay layer missing: {needle}");
    }
    let modal_at = body.find("render_ui_edit_modal_layer").unwrap();
    let group_at = body.find("render_ui_group_modal_layer").unwrap();
    let picker_at = body.find("render_ui_picker_layer_real").unwrap();
    let dropdown_at = body.find("render_ui_dropdown_layer").unwrap();
    assert!(
        modal_at < dropdown_at,
        "dropdown must paint above edit modal"
    );
    assert!(
        group_at < dropdown_at,
        "dropdown must paint above group modal"
    );
    assert!(picker_at < dropdown_at, "dropdown must paint above picker");
    // Both modal layers stay rendered while a dropdown is open.
    assert!(body.contains("if let Some(modal) = self.connections_ui.modal.clone()"));
    assert!(body.contains("if let Some(group) = self.connections_ui.group_modal.clone()"));
    assert!(body.contains("if self.connections_ui.dropdown.is_some()"));

    // Root composes all connection-UI layers as root children in order.
    assert!(main_panel.contains(".children(connections_ui_overlays)"));
    assert!(main_panel.contains(
        "let connections_ui_overlays = self.render_connections_ui_overlays(window, cx);"
    ));
    // Settings anchored dropdown is a separate root overlay after the
    // settings page, never replacing the page.
    assert!(settings_view.contains("fn render_settings_overlay"));
    assert!(settings_view.contains("select_dropdown_panel("));
    assert!(main_panel.contains(".children(settings_overlay)"));

    // Dropdown triggers record prepaint bounds and panels have an
    // explicit elevated surface (never click-coordinate menus).
    let widgets = source("gpu_app/widgets");
    assert!(widgets.contains("on_children_prepainted"));
    assert!(widgets.contains("fn dropdown_panel"));
    assert!(widgets.contains("fn anchored_select"));
    assert!(!ui.contains("dd.x"));
    assert!(!ui.contains("dd.y"));
}
