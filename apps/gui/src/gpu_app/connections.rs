//! Legacy "配置和连接" page / modal glue.
//!
//! The settings surface now renders the unified preview UI in
//! [`super::connections_ui`] (real Core-backed configs & connections page,
//! shared `Dialog` modals, picker and anchored dropdowns). This module keeps
//! only the small compatibility entry points that `gpu_app.rs` / `main_panel`
//! still call so the old page/modal implementation is not duplicated here.

use gpui::{AnyElement, Context, Window};

use super::GuiApp;
use crate::i18n::{t, t_args};

/// Legacy connections state. The old page/modal inputs and pending modal
/// fields were removed when the settings page moved to `connections_ui`.
#[derive(Default)]
pub(super) struct ConnectionsState {}

impl GuiApp {
    /// Legacy initializer kept for `GuiApp::new_in`; the live connections UI
    /// owns its own input entities and keeps this hook side-effect free.
    pub(super) fn init_connections_inputs(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Legacy modal keyboard handler. The live connections UI handles its own
    /// modal/picker/dropdown keys in `connections_ui_overlay_key`.
    pub(super) fn connections_overlay_key(
        &mut self,
        _key: &str,
        _ctrl: bool,
        _shift: bool,
        _alt: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<bool> {
        None
    }

    /// Compatibility delegate for the settings shell: the full centered page
    /// (including scrolling, `PageShell` and `TabStrip`) is rendered by
    /// [`Self::render_connections_ui_page`].
    pub(super) fn render_connections_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_connections_ui_page(window, cx)
    }

    /// Legacy window-root modal hook. All modals (edit config, group, delete
    /// confirm, picker) are rendered by `render_connections_ui_overlays` with
    /// the shared `Dialog` component; nothing remains to mount here.
    pub(super) fn render_connections_modals(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        None
    }

    /// Profile read failure surfaced as a short-lived toast.
    pub(super) fn on_connections_fetch_error(
        &mut self,
        duplicate: bool,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        let text = if duplicate {
            t_args("notices.duplicate_failed", &[("message", message.to_string())])
        } else if code == "builtin_read_only" {
            t("connections.read_only_hint")
        } else {
            t_args("notices.profile_read_failed", &[("message", message.to_string())])
        };
        self.notice_error(text, cx);
    }

    /// Validation diagnostics reported after a profile write.
    pub(super) fn on_connections_validated(
        &mut self,
        id: String,
        diagnostics: Vec<dotterm_protocol::Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        let _ = id;
        if let Some(diag) = diagnostics.iter().find(|d| d.severity == "error") {
            let detail = format!("{}: {}", diag.code, diag.message);
            self.notice_warning(
                t_args("connections.validation_warning", &[("message", detail)]),
                cx,
            );
        }
    }
}

