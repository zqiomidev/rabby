use super::*;

#[test]
fn platform_duplicate_bash_hides_duplicate_shell() {
    if cfg!(windows) {
        assert!(!is_platform_duplicate_bash("git-bash"));
        assert!(is_platform_duplicate_bash("local-bash"));
    } else {
        assert!(is_platform_duplicate_bash("git-bash"));
        assert!(!is_platform_duplicate_bash("local-bash"));
    }
    assert!(!is_platform_duplicate_bash("auto-shell-powershell"));
    assert!(!is_platform_duplicate_bash("auto-shell-pwsh"));
    assert_eq!(
        is_platform_duplicate_bash("windows-pwsh"),
        cfg!(windows),
        "static windows-pwsh is replaced by auto-shell-pwsh on Windows"
    );
    assert!(!is_platform_duplicate_bash("my-profile"));
}

#[test]
fn ui_scale_defaults_to_100_and_is_decoupled_from_ui_font_size() {
    let mut app = GuiApp::new();
    // Default zoom 100%, default UI font size 14px.
    assert!((app.ui_scale - 1.0).abs() < 1e-6);
    assert_eq!(app.settings.ui_size, 14.0);
    assert!((app.ui_scale_factor() - 1.0).abs() < 1e-6);
    assert!((app.ui_text_scale() - 1.0).abs() < 1e-6);
    // Text helper = base px * ui_size/14 * ui_scale.
    let base_text = f32::from(app.palette().text(14.0));
    assert!((base_text - 14.0).abs() < 1e-3, "{base_text}");

    // Changing the UI font size changes text only; the layout factor stays
    // pinned to `app.ui_scale` (no bubble zoom / double scaling).
    app.settings.ui_size = 18.0;
    assert!((app.ui_scale_factor() - 1.0).abs() < 1e-6);
    assert!((app.ui_text_scale() - (18.0 / 14.0)).abs() < 1e-4);
    let larger_text = f32::from(app.palette().text(14.0));
    assert!((larger_text - 18.0).abs() < 1e-3, "{larger_text}");
    let larger_line = f32::from(app.palette().text(20.0));
    assert!((larger_line - 20.0 * (18.0 / 14.0)).abs() < 1e-3);

    // Changing zoom scales both layout and text; values clamp to 1.0..=1.5.
    app.settings.ui_size = 14.0;
    app.ui_scale = 1.5;
    assert!((app.ui_scale_factor() - 1.5).abs() < 1e-6);
    assert!((f32::from(app.palette().text(14.0)) - 21.0).abs() < 1e-3);
    app.ui_scale = 9.0;
    assert!((app.ui_scale_factor() - 1.5).abs() < 1e-6);
    app.ui_scale = 0.2;
    assert!((app.ui_scale_factor() - 1.0).abs() < 1e-6);
}
