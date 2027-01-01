//! Theme resolution, persistence helpers, notices, terminal appearance and render metrics.

use super::super::*;
use std::time::Instant;

use gpui::Context;

use crate::ipc_client::ConnectionStatus;
use crate::workspace_config::{
    patch_global_workspace, patch_workspace_bottom_bar_visible_sessions,
};
use crate::settings_config::ThemeModePref;


impl GuiApp {
    /// Overall UI scale (`app.ui_scale`, default 1.0). Layout/chrome sizes are
    /// expressed in rems relative to the 13px layout baseline or multiplied by
    /// this factor; the UI font size (`app.font.ui_size`, default 14px) is
    /// decoupled and only scales text through [`util::Palette::text`].
    pub(crate) fn ui_scale_factor(&self) -> f32 {
        self.ui_scale.clamp(1.0, 1.5)
    }

    /// Text-only scale: `(ui_size / 14) * app.ui_scale`. Passed into
    /// [`util::Palette`] so `p.text(base_px)` scales UI text and line height without
    /// changing any rem layout size.
    pub(crate) fn ui_text_scale(&self) -> f32 {
        (self.settings.ui_size.clamp(8.0, 20.0) / 14.0) * self.ui_scale.clamp(1.0, 1.5)
    }

    /// Theme palette carrying the current UI text scale.
    pub(crate) fn palette(&self) -> util::Palette {
        let mut palette = util::Palette::from_theme(&self.theme);
        palette.text_scale = self.ui_text_scale();
        palette
    }

    /// Scaled top bar height (used for layout math and overlay anchoring).
    pub(crate) fn top_bar_height(&self) -> f32 {
        if self.fullscreen {
            return 0.0;
        }
        self.palette().metric(rabby_theme::MetricsKey::TopBarHeight) * self.ui_scale_factor()
    }

    /// tmux-style session status bar below the dock (main column bottom). Stays
    /// visible when the bottom command bar is hidden.
    pub(crate) fn status_bar_visible(&self) -> bool {
        !self.fullscreen && !self.focus_mode && self.active_session_id().is_some()
    }

    pub(crate) fn status_bar_height(&self) -> f32 {
        if self.status_bar_visible() {
            self.palette().metric(rabby_theme::MetricsKey::StatusBarHeight)
                * self.ui_scale_factor()
        } else {
            0.0
        }
    }

    pub(crate) fn bottom_chrome_height(&self) -> f32 {
        self.bottom_bar_outer_height() + self.status_bar_height()
    }

    pub(crate) fn resolve_base_theme_id(&self) -> String {
        let theme_exists = |id: &str| self.theme_registry.get(id).is_some();
        let theme_mode = |id: &str| self.theme_registry.get(id).map(|def| def.mode);
        let dark_theme = self
            .settings
            .theme
            .clone()
            .filter(|id| theme_exists(id) && theme_mode(id) == Some(rabby_theme::ThemeMode::Dark))
            .unwrap_or_else(|| "graphite-dark".to_string());
        let light_theme = self
            .theme_light
            .clone()
            .filter(|id| theme_exists(id) && theme_mode(id) == Some(rabby_theme::ThemeMode::Light))
            .unwrap_or_else(|| "paper-light".to_string());
        match self.theme_mode {
            ThemeModePref::Dark => dark_theme,
            ThemeModePref::Light => light_theme,
            ThemeModePref::Auto => {
                if self.system_dark {
                    dark_theme
                } else {
                    light_theme
                }
            }
        }
    }

    pub(crate) fn resolve_active_theme_id(&self) -> String {
        let base = self.resolve_base_theme_id();
        let override_id = self
            .active_profile_id()
            .and_then(|id| self.profile_meta.get(&id))
            .and_then(|m| m.theme.clone());
        match override_id {
            Some(id) if self.theme_registry.get(&id).is_some() => id,
            _ => base,
        }
    }

    pub(crate) fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let target = self.resolve_active_theme_id();
        if target == self.theme_id {
            return;
        }
        if let Ok(resolved) = self.theme_registry.resolve(&target) {
            self.theme = resolved;
            self.theme_id = target;
            self.cached_metrics = None;
            util::sync_gpui_base_theme(&self.theme, cx);
            self.notify_with_reason("theme", cx);
        }
    }

    pub(crate) fn mark_settings_dirty(&mut self) {
        self.settings_dirty = true;
        self.settings_save_at = Some(Instant::now());
    }

    pub(crate) fn save_settings_now(&mut self, cx: &mut Context<Self>) {
        if self.settings_save_in_flight {
            return;
        }
        if !self.settings_dirty && self.settings_ui.desired_content.is_none() {
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let Some(doc) = &self.global_doc else {
            return;
        };
        let base = self
            .settings_ui
            .desired_content
            .clone()
            .unwrap_or_else(|| doc.content.clone());
        let content = patch_global_workspace(&base, &self.settings.layout);
        let content = patch_workspace_bottom_bar_visible_sessions(
            &content,
            &self.settings.bottom_bar_visible_sessions,
        );
        if content == doc.content && self.settings_ui.desired_content.is_none() {
            self.settings_dirty = false;
            self.settings_save_at = None;
            self.settings_ui.save_status = settings::SaveStatus::Saved;
            cx.notify();
            return;
        }
        if self.settings_ui.desired_content.as_deref() != Some(content.as_str()) {
            self.settings_ui.desired_content = Some(content);
            self.settings_ui.save_seq = self.settings_ui.save_seq.wrapping_add(1);
        }
        self.settings_dirty = true;
        self.settings_ui.save_status = settings::SaveStatus::Dirty;
        self.flush_global_save(cx);
    }

    // ------------------------------------------------------------------
    // Notices
    // ------------------------------------------------------------------

    pub(crate) fn notice_info(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Info, text.into(), cx);
    }

    pub(crate) fn notice_success(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Success, text.into(), cx);
    }

    /// Copy confirmation toast: plain text, transparent background, no icon,
    /// auto-dismisses in ~1.6s (Tabby-style "Copied" feedback).
    pub(crate) fn notice_copied(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Copied, text.into(), cx);
    }

    pub(crate) fn notice_warning(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Warning, text.into(), cx);
    }

    pub(crate) fn notice_error(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.show_notice(NoticeKind::Error, text.into(), cx);
    }

    pub(crate) fn show_notice(&mut self, kind: NoticeKind, text: String, cx: &mut Context<Self>) {
        // A new generation id makes any older dismiss timer a no-op, so a
        // repeated message resets its timeout instead of being cleared early.
        let id = self.notice_seq.wrapping_add(1);
        self.notice_seq = id;
        self.notice = Some(Notice { id, text, kind });
        if let Some(delay) = kind.auto_dismiss() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |app, cx| {
                    if app.notice.as_ref().is_some_and(|notice| notice.id == id) {
                        app.notice = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn clear_notice(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
    }
}
