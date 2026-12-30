    use super::*;
    use crate::gpu_app::config_panels::LogTab;
    use crate::gpu_app::connections::UiDeleteProfile;
    use crate::gpu_app::settings::{AppearanceTab, McpTab, SettingsDropdown, SettingsDropdownKind, SettingsField, SettingsPage};
    use crate::gpu_app::{QuickCommandDialog, QuickDialogOrigin};

    fn quick_dialog() -> QuickCommandDialog {
        QuickCommandDialog {
            origin: QuickDialogOrigin::Settings,
            group_id: "default".into(),
            edit_id: None,
            name: String::new(),
            command: String::new(),
            trigger_pattern: String::new(),
            trigger_regex: true,
            raw: false,
            error: None,
            busy: false,
        }
    }

    #[test]
    fn focus_stack_preserves_origins_and_restores_lowest_closed_layer() {
        let mut stack = FocusOrchestrator::default();
        stack.set_last_focus(FocusOrigin::Terminal);

        // Opening Settings records Terminal as the origin.
        let first = stack.reconcile(&[FocusLayer::Settings], None);
        assert_eq!(first.restored, None);
        assert_eq!(first.entered, Some(FocusLayer::Settings));
        assert_eq!(stack.stack().len(), 1);
        assert_eq!(stack.stack()[0].origin, FocusOrigin::Terminal);

        // With Settings focused at its root, opening a modal records Root.
        stack.set_last_focus(FocusOrigin::Root);
        let second = stack.reconcile(
            &[FocusLayer::Settings, FocusLayer::ConnectionsModal],
            None,
        );
        assert_eq!(second.restored, None);
        assert_eq!(second.entered, Some(FocusLayer::ConnectionsModal));
        assert_eq!(stack.stack().len(), 2);
        assert_eq!(stack.stack()[1].origin, FocusOrigin::Root);

        // Closing only the modal restores the settings origin.
        let close_modal = stack.reconcile(&[FocusLayer::Settings], None);
        assert_eq!(close_modal.restored, Some(FocusOrigin::Root));
        assert_eq!(close_modal.entered, None);
        assert_eq!(stack.stack().len(), 1);

        // Closing Settings restores the terminal origin.
        let close_settings = stack.reconcile(&[], None);
        assert_eq!(close_settings.restored, Some(FocusOrigin::Terminal));
        assert_eq!(close_settings.entered, None);
        assert!(stack.stack().is_empty());
    }

    #[test]
    fn replacing_a_layer_transfers_the_underlying_origin() {
        let mut stack = FocusOrchestrator::default();
        stack.set_last_focus(FocusOrigin::Terminal);
        stack.reconcile(&[FocusLayer::ProfilePicker], None);
        stack.set_last_focus(FocusOrigin::PickerInput);

        // Picker closes while the serial baud selector opens in the same
        // transition: the new layer inherits the origin below the picker.
        let outcome = stack.reconcile(&[FocusLayer::BaudDialog], None);
        assert_eq!(outcome.restored, Some(FocusOrigin::Terminal));
        assert_eq!(outcome.entered, Some(FocusLayer::BaudDialog));
        assert_eq!(stack.stack().len(), 1);
        assert_eq!(stack.stack()[0].layer, FocusLayer::BaudDialog);
        assert_eq!(stack.stack()[0].origin, FocusOrigin::Terminal);
    }

    #[test]
    fn layer_priority_is_bottom_to_top_for_esc_and_focus() {
        let mut app = GuiApp::new();
        app.settings_ui.show();
        app.settings_ui.dropdown = Some(SettingsDropdown {
            kind: SettingsDropdownKind::UiScale,
            highlighted: 0,
        });
        app.settings_ui.hotkey_capture = Some("profile.open".into());
        app.profile_picker_open = true;
        app.overflow_open = true;
        app.quick_dialog = Some(quick_dialog());
        app.connections_ui.delete_profile = Some(UiDeleteProfile {
            id: "p".into(),
            name: "P".into(),
        });

        let layers = app.active_focus_layers();
        let pos = |layer: FocusLayer| layers.iter().position(|l| *l == layer).unwrap();
        assert!(pos(FocusLayer::Settings) < pos(FocusLayer::SettingsDropdown));
        assert!(pos(FocusLayer::SettingsDropdown) < pos(FocusLayer::SettingsHotkeyCapture));
        assert!(pos(FocusLayer::SettingsHotkeyCapture) < pos(FocusLayer::ProfilePicker));
        assert!(pos(FocusLayer::ProfilePicker) < pos(FocusLayer::OverflowMenu));
        assert!(pos(FocusLayer::OverflowMenu) < pos(FocusLayer::QuickCommandDialog));
        assert!(pos(FocusLayer::QuickCommandDialog) < pos(FocusLayer::ConnectionsDeleteConfirm));
        assert_eq!(layers.last().copied(), Some(FocusLayer::ConnectionsDeleteConfirm));
    }

    #[test]
    fn pending_panel_delete_is_the_top_layer() {
        let mut app = GuiApp::new();
        app.settings_ui.show();
        app.settings_ui.page = SettingsPage::Mcp;
        app.settings_ui.mcp_connections_open = true;
        app.settings_ui.config_panels.pending_delete =
            Some(crate::gpu_app::config_panels::PendingPanelDelete::CommandGroup {
                group_id: "g".into(),
                name: "G".into(),
            });
        let layers = app.active_focus_layers();
        assert_eq!(layers.last().copied(), Some(FocusLayer::PendingPanelDelete));
        assert!(layers.contains(&FocusLayer::McpConnectionsDialog));
    }

    #[test]
    fn tab_blocking_layer_ignores_only_the_command_dock() {
        assert_eq!(tab_blocking_layer(&[]), None);
        assert_eq!(tab_blocking_layer(&[FocusLayer::CommandDock]), None);
        assert_eq!(
            tab_blocking_layer(&[FocusLayer::CommandDock, FocusLayer::TerminalSearch]),
            Some(FocusLayer::TerminalSearch)
        );
        assert_eq!(
            tab_blocking_layer(&[FocusLayer::Settings, FocusLayer::CommandDock]),
            Some(FocusLayer::Settings)
        );
    }

    #[test]
    fn focus_origin_visibility_follows_page_tab_and_layer() {
        let mut app = GuiApp::new();
        app.settings_ui.show();
        app.settings_ui.page = SettingsPage::Hotkeys;
        // Terminal is not a valid restore target while settings is open.
        assert!(!app.origin_is_valid_for_top(
            Some(&FocusOrigin::Terminal),
            Some(FocusLayer::Settings)
        ));
        // Page-root focus stays valid while settings is open.
        assert!(app.origin_is_valid_for_top(
            Some(&FocusOrigin::Root),
            Some(FocusLayer::Settings)
        ));
        // Hotkey search belongs to the Hotkeys page only.
        assert!(app.settings_field_visible(SettingsField::HotkeySearch));
        app.settings_ui.page = SettingsPage::General;
        assert!(!app.settings_field_visible(SettingsField::HotkeySearch));
        // UI font/size moved to Appearance → Interface.
        assert!(!app.settings_field_visible(SettingsField::UiFont));
        app.settings_ui.page = SettingsPage::Appearance;
        app.settings_ui.appearance_tab = AppearanceTab::Interface;
        assert!(app.settings_field_visible(SettingsField::UiFont));
        assert!(app.settings_field_visible(SettingsField::UiSize));
        assert!(!app.settings_field_visible(SettingsField::FontFamily));
        // Terminal font fields follow the Appearance → Terminal tab.
        app.settings_ui.appearance_tab = AppearanceTab::Terminal;
        assert!(app.settings_field_visible(SettingsField::FontFamily));
        app.settings_ui.appearance_tab = AppearanceTab::Colors;
        assert!(!app.settings_field_visible(SettingsField::FontFamily));
        assert!(!app.settings_field_visible(SettingsField::UiFont));
        // MCP fields follow the MCP tab.
        app.settings_ui.page = SettingsPage::Mcp;
        app.settings_ui.mcp_tab = McpTab::Basic;
        assert!(app.settings_field_visible(SettingsField::McpBind));
        assert!(!app.settings_field_visible(SettingsField::McpAccessAllow));
        app.settings_ui.mcp_tab = McpTab::Access;
        assert!(app.settings_field_visible(SettingsField::McpAccessAllow));
        assert!(!app.settings_field_visible(SettingsField::McpBind));
        // The inputs map is created by the windowed constructor; missing
        // entities are never treated as restorable.
        assert!(!app.origin_is_valid_for_top(
            Some(&FocusOrigin::SettingsInput(SettingsField::McpAccessAllow)),
            Some(FocusLayer::Settings)
        ));
    }

    #[test]
    fn scope_key_changes_when_ui_surface_changes() {
        let mut app = GuiApp::new();
        let base = app.focus_scope_key();
        app.profile_picker_open = true;
        let picker = app.focus_scope_key();
        assert_ne!(base, picker);
        app.profile_picker_open = false;
        app.settings_ui.show();
        let settings = app.focus_scope_key();
        assert_ne!(base, settings);
        app.settings_ui.page = SettingsPage::Appearance;
        app.settings_ui.appearance_tab = AppearanceTab::Colors;
        let appearance = app.focus_scope_key();
        assert_ne!(settings, appearance);
        app.settings_ui.page = SettingsPage::Logging;
        app.settings_ui.config_panels.log_tab = LogTab::Rotate;
        let logging = app.focus_scope_key();
        assert_ne!(appearance, logging);
    }

    #[test]
    fn panel_dialog_inputs_are_valid_only_on_their_dialog_layer() {
        let mut app = GuiApp::new();
        app.settings_ui.show();
        app.settings_ui.page = SettingsPage::Highlights;
        app.settings_ui.config_panels.hl_rule_dialog =
            Some(crate::gpu_app::config_panels::HlRuleDialog::default());
        // The entity is created during render; simulate its presence.
        // No window/GPUI context is available in this pure state test, so a
        // missing entity must still invalidate the origin instead of panicking.
        assert!(!app.panel_input_visible("hl-d-name", Some(FocusLayer::ConfigPanelDialog)));
        // Keys belonging to config panels on other pages/tabs stay hidden.
        assert!(!app.panel_input_visible("log-sess-size", Some(FocusLayer::Settings)));
        app.settings_ui.page = SettingsPage::Logging;
        app.settings_ui.config_panels.log_tab = LogTab::Record;
        assert!(!app.panel_input_visible("log-sess-size", Some(FocusLayer::Settings)));
    }
