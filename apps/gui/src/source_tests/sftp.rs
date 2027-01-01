//! Source-assertion guards for the SFTP status-bar button and file sidebar
//! (docs/15 §6, docs/12 §4).

use super::{file, source};

#[test]
fn sftp_status_button_is_ssh_only_and_reconnect_stays_rightmost() {
    let status = source("gpu_app/status_bar.rs");
    assert!(status.contains("status-sftp"));
    assert!(status.contains("statusbar.sftp"));
    assert!(status.contains("statusbar.sftp_tip"));
    assert!(status.contains("statusbar.sftp_unsupported_tip"));
    assert!(status.contains("sftp_unsupported"));
    assert!(status.contains("sftp_toggle(cx)"));
    assert!(source("gpu_app/sftp/controller.rs").contains("sftp_unsupported"));
    assert!(source("gpu_app/sftp/controller.rs").contains("sftp.unsupported"));
    assert!(source("gpu_app/controller/ipc_events.rs").contains("view.sftp_unsupported = false"));
    assert!(status.contains("connection_type == ConnectionType::Ssh"));
    assert!(status.contains("panel-right"));
    assert!(status.contains("status_segment("));
    assert!(status.contains("StatusSegment::new("));
    // Guard the strict right action segment order.
    let more_at = status.find(".children(plugin_more)").expect("plugin_more");
    let segments_at = status.find(".children(plugin_segments)").expect("plugin_segments");
    let reconnect_at = status.find(".children(reconnect)").expect("reconnect");
    assert!(status.contains("connection_type_supports_reconnect"));
    assert!(more_at < segments_at && segments_at < reconnect_at);
    // SFTP button lives inside plugin_segments, before the command bar segment.
    let sftp_at = status.find("StatusSegment::new(\"status-sftp\"").expect("sftp segment");
    let cmd_at = status.find("render_command_bar_segment").expect("command bar segment");
    assert!(sftp_at < cmd_at);
}

#[test]
fn sftp_sidebar_uses_shared_controls_tokens_and_drag_apis() {
    let sftp = source("gpu_app/sftp");
    assert!(sftp.contains("sftp-sidebar"));
    assert!(sftp.contains("on_drop::<ExternalPaths>"));
    assert!(sftp.contains("external_drag_payload("));
    assert!(sftp.contains("ExternalDragPayload::Files(FileDragPaths::new"));
    assert!(sftp.contains("prompt_for_paths"));
    assert!(sftp.contains("Dialog::new("));
    assert!(sftp.contains("icon_button("));
    assert!(sftp.contains("button("));
    assert!(sftp.contains("MetricsKey::SftpSidebarWidth"));
    assert!(sftp.contains("MetricsKey::SftpSidebarMinWidth"));
    assert!(sftp.contains("MetricsKey::SftpSidebarMaxWidth"));
    for forbidden in ["rgb(", "rgba(", ".italic()", "RADIUS_SM"] {
        assert!(!sftp.contains(forbidden), "forbidden raw style: {forbidden}");
    }
    let main = source("gpu_app/main_panel.rs");
    assert!(main.contains("DragKind::SftpSidebarResize"));
    assert!(main.contains("render_sftp_dock"));
    assert!(main.contains("render_sftp_dialog"));
    let render = source("gpu_app/chrome/render.rs");
    assert!(render.contains("self.sftp_sidebar_width()"));
}

#[test]
fn sftp_locales_have_full_key_parity() {
    let zh = file("locales/zh-CN.yaml");
    let en = file("locales/en-US.yaml");
    let statusbar_zh = &zh[zh.find("statusbar:").unwrap()..zh.find("\nsftp:").unwrap()];
    let statusbar_en = &en[en.find("statusbar:").unwrap()..en.find("\nsftp:").unwrap()];
    for key in ["  sftp:", "  sftp_tip:", "  sftp_unsupported_tip:"] {
        assert!(statusbar_zh.contains(key), "missing zh-CN statusbar key: {key}");
        assert!(statusbar_en.contains(key), "missing en-US statusbar key: {key}");
    }
    let sftp_zh = &zh[zh.find("\nsftp:\n").unwrap()..zh.find("\nquick:\n").unwrap()];
    let sftp_en = &en[en.find("\nsftp:\n").unwrap()..en.find("\nquick:\n").unwrap()];
    for key in [
        "  upload_files:",
        "  upload_folder:",
        "  download:",
        "  dialog_delete:",
        "  dialog_overwrite:",
        "  drop_hint:",
        "  invalid_name:",
        "  unsupported:",
    ] {
        assert!(sftp_zh.contains(key), "missing zh-CN sftp key: {key}");
        assert!(sftp_en.contains(key), "missing en-US sftp key: {key}");
    }
}
