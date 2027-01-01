use super::{AppearanceTab, McpTab};
use crate::i18n::t;
use crate::settings_config::CursorShapePref;

#[test]
fn main_view_starts_on_terminal_and_toggles_without_tab_state() {
    let mut ui = super::SettingsUi::new();
    assert_eq!(ui.main_view, super::MainView::Terminal);
    assert!(!ui.is_open());
    // Opening settings flips only the main view; there is no settings tab flag.
    ui.show();
    assert_eq!(ui.main_view, super::MainView::Settings);
    assert!(ui.is_open());
    ui.hide();
    assert_eq!(ui.main_view, super::MainView::Terminal);
    assert!(!ui.is_open());
}

#[test]
fn appearance_tab_ids_and_titles_are_complete() {
    assert_eq!(AppearanceTab::ALL.len(), 3);
    assert_eq!(AppearanceTab::default(), AppearanceTab::Interface);
    let mut ids: Vec<&str> = AppearanceTab::ALL.iter().map(|tab| tab.id()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids, vec!["colors", "interface", "terminal"]);
    for tab in AppearanceTab::ALL {
        assert!(!tab.title_key().is_empty());
    }
    assert_eq!(AppearanceTab::Terminal.title_key(), "settings.appearance.tab.font");
}

#[test]
fn mcp_tab_ids_titles_and_issue_mapping_are_complete() {
    assert_eq!(McpTab::ALL.len(), 3);
    let mut ids: Vec<&str> = McpTab::ALL.iter().map(|tab| tab.id()).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    let mut titles: Vec<&str> = McpTab::ALL.iter().map(|tab| tab.title_key()).collect();
    titles.sort();
    titles.dedup();
    assert_eq!(titles.len(), 3);
    for tab in McpTab::ALL {
        assert_eq!(McpTab::from_id(tab.id()), tab);
    }
    assert_eq!(McpTab::for_issue_field("transports"), McpTab::Basic);
    assert_eq!(McpTab::for_issue_field("auto_start"), McpTab::Basic);
    assert_eq!(McpTab::for_issue_field("bind"), McpTab::Basic);
    assert_eq!(McpTab::for_issue_field("token_secret"), McpTab::Basic);
    assert_eq!(McpTab::for_issue_field("access.allow"), McpTab::Access);
    assert_eq!(McpTab::for_issue_field("access.allowed_origins"), McpTab::Access);
    assert_eq!(McpTab::for_issue_field("limits.rate_limit_per_minute"), McpTab::Access);
    assert_eq!(McpTab::for_issue_field("session_access.groups"), McpTab::Sessions);
    assert_eq!(McpTab::for_issue_field("session_access.profiles"), McpTab::Sessions);
    assert_eq!(McpTab::for_issue_field("session_access.allow_temporary"), McpTab::Sessions);
    assert_eq!(
        McpTab::for_issue_field("permissions.tools_allow"),
        McpTab::Access
    );
}

#[test]
fn font_size_choices_include_px_unit_and_accept_px_input() {
    assert_eq!(super::pixel_label(18.0), "18 px");
    assert_eq!(super::pixel_label(13.0), "13 px");
    let choices = super::pixel_choices(super::FONT_SIZE_CHOICES, 18.0);
    assert_eq!(choices[0], "18 px");
    assert!(choices.contains(&"13 px".to_string()));
    let ui_choices = super::pixel_choices(super::UI_SIZE_CHOICES, 13.0);
    assert_eq!(ui_choices[0], "13 px");
    assert!(ui_choices.contains(&"15 px".to_string()));
    // Zoom levels keep 100/110/115/125/150 with 100% as the default.
    assert_eq!(
        super::UI_SCALE_CHOICES,
        &[1.0, 1.1, 1.15, 1.25, 1.5]
    );
    let scale_choices = super::ui_scale_choices();
    assert!(scale_choices.iter().any(|(label, scale)| {
        label == "115%" && (*scale - 1.15).abs() < 1e-6
    }));
    assert!(scale_choices.iter().any(|(_, scale)| (*scale - 1.0).abs() < 1e-6));
    assert!((crate::settings_config::DEFAULT_UI_SCALE - 1.0).abs() < 1e-6);

    assert_eq!(super::parse_px_f32("18 px", 6.0, 48.0), Some(18.0));
    assert_eq!(super::parse_px_f32("18px", 6.0, 48.0), Some(18.0));
    assert_eq!(super::parse_px_f32(" 18 PX ", 6.0, 48.0), Some(18.0));
    assert_eq!(super::parse_px_f32("18", 6.0, 48.0), Some(18.0));
    assert_eq!(super::parse_px_f32("18 px", 8.0, 20.0), Some(18.0));
    assert_eq!(super::parse_px_f32("5 px", 6.0, 48.0), None);
    assert_eq!(super::parse_px_f32("汉字", 6.0, 48.0), None);
    assert_eq!(super::parse_px_f32("px", 6.0, 48.0), None);
}

#[test]
fn font_dropdowns_keep_current_value_and_system_default_consistent_with_indexes() {
    let mono = super::font_family_choices("JetBrains Mono");
    assert_eq!(mono.first().map(String::as_str), Some("JetBrains Mono"));
    assert_eq!(
        mono.iter().filter(|choice| choice.as_str() == "JetBrains Mono").count(),
        1
    );
    // The index used by the dropdown panel and the apply callback resolve to
    // the same option list.
    let apply_index = mono
        .iter()
        .position(|choice| choice == "Cascadia Code")
        .expect("curated Cascadia Code present");
    assert_eq!(mono[apply_index], "Cascadia Code");

    let ui = super::ui_font_choices("Noto Sans");
    assert_eq!(ui[0], (t("settings.window.ui_font_system"), String::new()));
    assert_eq!(ui[1], ("Noto Sans".to_string(), "Noto Sans".to_string()));
    let ui_choices = super::ui_font_choices("");
    assert_eq!(ui_choices[0].1, "");
    let index = ui_choices
        .iter()
        .position(|(_, value)| value == "Inter")
        .expect("curated Inter present");
    assert_eq!(ui_choices[index].1, "Inter");
}

#[test]
fn cursor_shape_choices_cover_all_shapes_in_order() {
    let shapes: Vec<CursorShapePref> = super::cursor_shape_choices()
        .into_iter()
        .map(|(_, shape)| shape)
        .collect();
    assert_eq!(
        shapes,
        vec![
            CursorShapePref::Block,
            CursorShapePref::Beam,
            CursorShapePref::Underline
        ]
    );
}

#[test]
fn mcp_service_toggle_and_immediate_listen_auth_round_trip() {
    use crate::settings_config::{
        mcp_field_candidate, mcp_service_toggle_candidate, mcp_stdio_config_json,
        parse_mcp_settings, patch_mcp_allow_non_loopback, patch_mcp_bind, patch_mcp_limit,
        patch_mcp_service_toggle, patch_mcp_token_secret, McpForm,
    };
    use super::McpClientAccess;
    let base = "# doc\nschema_version: 1\nid: global\nkind: global\nmcp_server:\n  enabled: false\n  transports: [stdio]\n  http:\n    auto_start: false\n    bind: 127.0.0.1:8787\n";
    let token = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
    let mut form = McpForm::from_data(&parse_mcp_settings(base));
    form.token_secret = token.into();
    // Enabling persists enabled + stdio/streamable-http + auto_start + token.
    let (_candidate, generated, parsed) =
        mcp_service_toggle_candidate(base, &form, true, "fresh");
    assert!(generated.is_none());
    let data = parsed.expect("enable candidate valid");
    let next = patch_mcp_service_toggle(base, true, data.token_secret.as_deref());
    assert!(next.contains("# doc"));
    let after = parse_mcp_settings(&next);
    assert!(after.enabled && after.stdio && after.streamable_http && after.auto_start);
    assert_eq!(after.token_secret.as_deref(), Some(token));
    // A missing token is generated so enabling never fails validation.
    let mut missing = form.clone();
    missing.token_secret = String::new();
    let (_candidate, generated, parsed) =
        mcp_service_toggle_candidate(&next, &missing, true, token);
    assert_eq!(generated.as_deref(), Some(token));
    assert!(parsed.is_ok());
    // Disabling stops the listener (enabled false + auto_start false) while
    // keeping transports and token untouched.
    let disabled = patch_mcp_service_toggle(&next, false, None);
    let after = parse_mcp_settings(&disabled);
    assert!(!after.enabled && !after.auto_start);
    assert!(after.stdio && after.streamable_http);
    assert_eq!(after.token_secret.as_deref(), Some(token));
    // Single-field listen/auth patches compose immediately and keep comments.
    let mut updated = patch_mcp_bind(&next, "0.0.0.0:9000");
    updated = patch_mcp_allow_non_loopback(&updated, true);
    updated = patch_mcp_token_secret(&updated, Some(token));
    updated = patch_mcp_limit(&updated, "limits.max_body_bytes", 4096);
    assert!(updated.contains("# doc"));
    let after = parse_mcp_settings(&updated);
    assert_eq!(after.bind, "0.0.0.0:9000");
    assert!(after.allow_non_loopback);
    assert_eq!(after.limits.max_body_bytes, 4096);
    // Invalid bind edits are rejected locally before any patch is written.
    let (_data, issues) = mcp_field_candidate(&next, |f| {
        f.bind = "0.0.0.0:9000".into();
        f.allow_non_loopback = false;
    });
    assert!(issues.iter().any(|issue| issue.field == "bind"), "{issues:?}");
    // Client access defaults to HTTP; stdio preset stays complete.
    assert_eq!(McpClientAccess::default(), McpClientAccess::Http);
    let stdio: serde_json::Value =
        serde_json::from_str(&mcp_stdio_config_json()).expect("stdio json");
    assert_eq!(stdio["mcpServers"]["rabby"]["command"], "rabby");
    assert_eq!(stdio["mcpServers"]["rabby"]["args"], serde_json::json!(["mcp", "--json"]));
}

#[test]
fn mcp_client_preview_and_copy_match_http_and_stdio_modes() {
    use super::{mcp_client_preview_text, mcp_http_copy_config, McpClientAccess};
    use crate::settings_config::McpForm;
    let token = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
    let mut form = McpForm::default();
    form.bind = "127.0.0.1:8787".into();
    form.token_secret = token.into();
    // HTTP preview masks the token by default and reveals it when asked.
    let masked = mcp_client_preview_text(McpClientAccess::Http, &form, false);
    assert!(masked.contains("http://127.0.0.1:8787/mcp"), "{masked}");
    assert!(masked.contains("Bearer q8Z2••••••••9pQ2"), "{masked}");
    assert!(
        !masked.contains(token),
        "masked preview must not leak the full token"
    );
    let revealed = mcp_client_preview_text(McpClientAccess::Http, &form, true);
    assert!(revealed.contains(&format!("Bearer {token}")), "{revealed}");
    // Copy always uses the full HTTP token (matching the revealed preview).
    assert_eq!(mcp_http_copy_config(&form).expect("http copy"), revealed);
    // stdio preview/copy never involve a token, bind address or listener.
    let stdio = mcp_client_preview_text(McpClientAccess::Stdio, &form, false);
    assert!(stdio.contains("\"command\": \"rabby\""), "{stdio}");
    assert!(stdio.contains("\"mcp\""), "{stdio}");
    assert!(stdio.contains("\"--json\""), "{stdio}");
    assert!(!stdio.contains("Authorization"), "{stdio}");
    assert!(!stdio.contains("8787"), "{stdio}");
    // secret:// refs and bind without port cannot be copied as HTTP config.
    form.token_secret = "secret://mcp/server/token".into();
    assert_eq!(
        mcp_http_copy_config(&form),
        Err("settings.mcp.install_prompt_need_token")
    );
    form.token_secret = token.into();
    form.bind = "127.0.0.1".into();
    assert_eq!(
        mcp_http_copy_config(&form),
        Err("settings.mcp.install_prompt_need_bind")
    );
}

#[test]
fn mcp_start_prepares_default_global_config_before_starting() {
    use crate::settings_config::{
        mcp_service_toggle_candidate, parse_mcp_settings, patch_mcp_service_toggle, McpForm,
    };
    let base = "schema_version: 1\nid: global\nkind: global\napp:\n  locale: zh-CN\n";
    let token = "q8Z2mN5pL1xR7vT9wY3bC6dF0hJ4kM8nP2qS5uV8xZ1aB4cE7gI0jK3lM6nO9pQ2";
    // Default UI form: MCP master switch reads enabled=false (schema default)
    // while persisted global.yaml has no mcp_server section at all.
    let default_data = parse_mcp_settings(base);
    assert!(!default_data.enabled);
    assert!(!default_data.streamable_http);
    assert!(!default_data.auto_start);
    let form = McpForm::from_data(&default_data);
    let (candidate, generated, parsed) =
        mcp_service_toggle_candidate(base, &form, true, token);
    let data = parsed.expect("default start preparation is valid");
    assert_eq!(generated.as_deref(), Some(token));
    assert!(candidate.enabled && candidate.stdio && candidate.streamable_http && candidate.auto_start);
    let next = patch_mcp_service_toggle(base, true, data.token_secret.as_deref());
    assert_ne!(next, base, "start must persist missing HTTP transport/token");
    let after = parse_mcp_settings(&next);
    assert!(after.enabled && after.stdio && after.streamable_http && after.auto_start);
    assert_eq!(after.token_secret.as_deref(), Some(token));
    // The patched document satisfies Core's strict MCP settings parser.
    let value: serde_json::Value = serde_yaml::from_str(&next).expect("patched yaml json");
    let strict = rabby_profile::parse_mcp_server_strict(&value)
        .expect("strict parse")
        .expect("mcp_server present");
    assert!(strict.enabled && strict.http_enabled() && strict.auto_start());
    assert_eq!(strict.token_secret(), Some(token));
}

#[test]
fn mcp_redesign_removes_legacy_switches_and_keeps_every_field() {
    let view = [
        include_str!("../settings_view/appearance.rs"),
        include_str!("../settings_view/config.rs"),
        include_str!("../settings_view/general.rs"),
        include_str!("../settings_view/hotkeys.rs"),
        include_str!("../settings_view/mcp.rs"),
        include_str!("../settings_view/mcp_overlay.rs"),
        include_str!("../settings_view/overlay.rs"),
        include_str!("../settings_view/page.rs"),
        include_str!("../settings_view/plugins.rs"),
        include_str!("../settings_view/preview.rs"),
        include_str!("../settings_view/terminal.rs"),
    ]
    .concat();
    let zh = include_str!("../../../locales/zh-CN.yaml");
    let en = include_str!("../../../locales/en-US.yaml");
    for removed in [
        concat!("settings-mcp-", "save"),
        concat!("settings-mcp-", "stdio"),
        concat!("settings-mcp-", "http"),
        concat!("settings-mcp-", "auto-start"),
        concat!("set_mcp_", "bool_field"),
        concat!("save_mcp_", "form"),
    ] {
        assert!(
            !view.contains(removed),
            "legacy MCP control still rendered: {removed}"
        );
    }
    for needle in [
        "settings-mcp-enabled",
        "settings-mcp-connections",
        "settings-mcp-service-start",
        "settings-mcp-service-stop",
        "settings-mcp-service-restart",
        "start_mcp_service",
        "settings-mcp-allow-non-loopback",
        "settings-mcp-token-eye",
        "settings-mcp-token-generate",
        "settings-mcp-client-http",
        "settings-mcp-client-stdio",
        "settings-mcp-install-prompt",
        "settings-mcp-allow-temporary",
        "settings-mcp-group-",
        "settings-mcp-session-group-",
        "settings-mcp-session-profile-",
        "McpAccessAllow",
        "McpAllowedHosts",
        "McpAllowedOrigins",
        "McpTrustedProxies",
        "McpMaxBodyBytes",
        "McpMaxConcurrent",
        "McpRequestTimeout",
        "McpRateLimit",
        "MCP_TOOL_GROUPS",
        "panel_binding_list",
        "panel_binding_setting_row",
        "segmented_control_with_ids",
        "readonly_field_with_slot",
    ] {
        assert!(view.contains(needle), "MCP view missing control/field {needle}");
    }
    for removed in [
        concat!("stdio ", "传输"),
        concat!("Streamable HTTP ", "传输"),
        concat!("请先启用 Streamable HTTP ", "传输"),
        concat!("MCP 设置", "已保存"),
        concat!("MCP settings ", "saved"),
        concat!("transport_", "disabled:"),
        concat!("server_", "disabled:"),
        concat!("saved_", "toast:"),
    ] {
        assert!(!zh.contains(removed), "stale zh MCP copy/key: {removed}");
        assert!(!en.contains(removed), "stale en MCP copy/key: {removed}");
    }
    for needle in ["启用 MCP 服务", "HTTP（常驻服务）", "stdio（子进程）", "复制配置"] {
        assert!(zh.contains(needle), "zh MCP copy missing {needle}");
    }
    for needle in [
        "Enable MCP service",
        "HTTP (embedded service)",
        "stdio (child process)",
        "Copy config",
    ] {
        assert!(en.contains(needle), "en MCP copy missing {needle}");
    }
}

#[test]
fn settings_scheme_b_shell_offset_and_nav_width_are_decoupled_from_tab_width() {
    let registry = rabby_theme::ThemeRegistry::with_builtins();
    let theme = registry.resolve("graphite-dark").unwrap();
    let p = crate::gpu_app::util::Palette::from_theme(&theme);
    let nav_w = p.metric(rabby_theme::MetricsKey::NavWidth);
    let space_sm = p.metric(rabby_theme::MetricsKey::SpaceSm);
    assert_eq!(nav_w, 200.0);
    assert_ne!(nav_w, rabby_ui_kit::layout::TAB_WIDTH as f32);
    // Outer gutter + embedded nav card + gap + fallback inset.
    assert_eq!(
        crate::gpu_app::settings_view::settings_dropdown_fallback_left(&p),
        space_sm * 3.0 + nav_w
    );
    // At the 960px minimum window width the content column still has ample
    // room (content.max_width is 680; PageShell outer padding is 2 * space.xl).
    let min_window = rabby_ui_kit::layout::MIN_WINDOW_WIDTH as f32;
    let content_w = min_window - space_sm * 2.0 - nav_w - space_sm;
    let max_w = p.metric(rabby_theme::MetricsKey::ContentMaxWidth);
    assert!(
        content_w >= max_w,
        "960px window leaves {content_w}px for a {max_w}px content column"
    );
    assert!(content_w - p.metric(rabby_theme::MetricsKey::SpaceXl) * 2.0 > 0.0);
}

#[test]
fn sync_phase_keys_cover_every_status_phase() {
    for (phase, key) in [
        ("disabled", "settings.config_sync.phase.disabled"),
        ("idle", "settings.config_sync.phase.idle"),
        ("syncing", "settings.config_sync.phase.syncing"),
        ("ok", "settings.config_sync.phase.ok"),
        ("conflict", "settings.config_sync.phase.conflict"),
        ("error", "settings.config_sync.phase.error"),
    ] {
        assert_eq!(super::sync_phase_key(phase), key, "phase={phase}");
        assert!(!t(key).is_empty());
    }
    assert_eq!(
        super::sync_phase_key("unexpected"),
        "settings.config_sync.phase.disabled"
    );
}
