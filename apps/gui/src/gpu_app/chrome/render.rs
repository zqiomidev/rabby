//! Render-support helpers for the main terminal surface: font spec, cursor
//! blink state, metrics measurement, terminal resize sync and pending focus.

use super::super::*;
use std::time::Duration;

use gpui::{px, Context, Window};
use rabby_theme::MetricsKey;

use crate::terminal_element::TerminalMetrics;
use crate::terminal_layout::{pixel_size, TerminalFontSpec};
use crate::workspace_config::{
    effective_terminal_opacity, effective_terminal_padding, Appearance,
};

impl GuiApp {
    pub(crate) fn terminal_font_spec(&self) -> TerminalFontSpec {
        let appearance = self.active_appearance();
        crate::terminal_layout::terminal_font_spec(&self.settings, appearance.as_ref())
    }

    /// Effective cursor visibility (respects `terminal.cursor_blink`).
    pub(crate) fn cursor_visible(&self) -> bool {
        !self.terminal_ui.cursor_blink || self.cursor_blink_visible
    }

    /// Whether the 530ms cursor blink timer should toggle and request a
    /// repaint. Skips surfaces where no blinking cursor is shown (no active
    /// session, pending-open placeholder, settings pages without the terminal
    /// preview) so hidden/idle states do not schedule full-window renders.
    /// The Appearance → Terminal font preview keeps animating its cursor.
    pub(crate) fn cursor_blink_should_animate(&self) -> bool {
        if self.settings_ui.is_open() {
            return self.settings_ui.page == crate::gpu_app::settings::SettingsPage::Appearance
                && self.settings_ui.appearance_tab
                    == crate::gpu_app::settings::AppearanceTab::Terminal;
        }
        self.active_session_id()
            .and_then(|id| self.sessions.get(&id))
            .is_some_and(|session| !session.pending_open)
    }

    /// Coarse view classification + detail label for the opt-in frame probe.
    pub(crate) fn probe_view(&self) -> (&'static str, String) {
        if self.settings_ui.is_open() {
            ("settings", format!("{:?}", self.settings_ui.page))
        } else if let Some(id) = self.active_session_id() {
            match self.sessions.get(&id) {
                Some(session) if session.pending_open => ("pending_session", id),
                Some(_) => ("terminal", id),
                None => ("empty", id),
            }
        } else if !self.startup_open_checked && self.failed_open.is_none() {
            ("startup_loading", String::new())
        } else {
            ("empty", String::new())
        }
    }

    /// Notify GPUI to repaint and record the reason in the opt-in probe
    /// (`notify` JSONL event, zero cost when the probe is disabled).
    pub(crate) fn notify_with_reason(&self, reason: &str, cx: &mut Context<Self>) {
        self.probe.notify(reason);
        cx.notify();
    }

    pub(crate) fn active_appearance(&self) -> Option<Appearance> {
        let profile_id = self.active_profile_id()?;
        let meta = self.profile_meta.get(&profile_id)?;
        if meta.theme.is_none()
            && meta.font_family.is_none()
            && meta.font_size.is_none()
            && meta.line_height.is_none()
            && meta.opacity.is_none()
            && meta.padding.is_none()
        {
            return None;
        }
        Some(Appearance {
            theme: meta.theme.clone(),
            font_family: meta.font_family.clone(),
            font_size: meta.font_size,
            line_height: meta.line_height,
            opacity: meta.opacity,
            padding: meta.padding,
        })
    }

    /// Terminal inner padding for the active Profile (`appearance.padding`, 0–64 px);
    /// falls back to the `app.density` preset when the Profile sets none.
    pub(crate) fn active_terminal_padding(&self) -> f32 {
        let appearance = self.active_appearance();
        if appearance.as_ref().and_then(|a| a.padding).is_some() {
            effective_terminal_padding(appearance.as_ref())
        } else {
            self.density.terminal_padding()
        }
    }

    /// Terminal surface background opacity for the active Profile (0.5–1.0).
    pub(crate) fn active_terminal_opacity(&self) -> f32 {
        effective_terminal_opacity(self.active_appearance().as_ref())
    }

    pub(crate) fn measure_metrics(&mut self, window: &mut Window) -> TerminalMetrics {
        let spec = self.terminal_font_spec();
        let scale = window.scale_factor();
        let key = crate::terminal_layout::font_spec_cache_key(&spec, scale);
        if let Some(cached) = &self.cached_metrics {
            if cached.key == key {
                return cached.metrics.clone();
            }
        }
        let metrics = TerminalMetrics::measure(window, &spec);
        self.cached_metrics = Some(CachedMetrics { key, metrics: metrics.clone() });
        metrics
    }

    pub(crate) fn sync_command_rows(&mut self, cx: &mut Context<Self>) {
        let cmd_height = self.bottom_input_height();
        let rows = (((cmd_height.saturating_sub(14)) as f32 / 18.0).floor() as usize).clamp(2, 32);
        if rows != self.command_max_rows {
            self.command_max_rows = rows;
            if let Some(input) = &self.command_input {
                input.update(cx, |state, cx| state.set_auto_grow(1, rows, cx));
            }
        }
    }

    pub(crate) fn sync_terminal_size(&mut self, _window: &mut Window, metrics: &TerminalMetrics) {
        let (vw, vh) = self.viewport;
        // Reserve the docked SFTP sidebar (left or right) + resizer when
        // visible so the terminal grid and PTY cols never extend underneath it.
        let bottom = self.bottom_chrome_height();
        let top_bar_h = self.top_bar_height();
        let factor = self.ui_scale_factor().max(0.01);
        let sftp_w = if self.sftp_visible() {
            (self.sftp_sidebar_width() + self.palette().metric(MetricsKey::SpaceXs)) * factor
        } else {
            0.0
        };
        let main_w = (vw - sftp_w).max(1.0);
        let main_h = (vh - top_bar_h - bottom).max(1.0);
        let pad = self.active_terminal_padding();
        let content_w = (main_w - pad * 2.0).max(1.0);
        // Top/bottom padding is half of the horizontal padding to keep the
        // terminal compact; the rounded grid is centered inside it.
        let vpad = pad * 0.5;
        let content_h = (main_h - vpad * 2.0).max(1.0);
        let (cols, rows) = metrics.grid_size_for(px(content_w), px(content_h));
        let rendered_h = rows as f32 * f32::from(metrics.line_height);
        let vertical_slack = (content_h - rendered_h).max(0.0);
        self.term_geometry = TermGeometry {
            origin_x: pad,
            // Center the rounded grid vertically so the top and bottom margins
            // around the terminal content stay equal.
            origin_y: top_bar_h + vpad + vertical_slack * 0.5,
            cols,
            rows,
            cell_width: f32::from(metrics.cell_width),
            line_height: f32::from(metrics.line_height),
        };
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let (pw, ph) = pixel_size(cols, rows, f32::from(metrics.cell_width), f32::from(metrics.line_height));
        let to_resize: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, session)| {
                !session.pending_open && session.sent_size != Some((cols, rows))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in to_resize {
            if let Some(session) = self.sessions.get_mut(&id) {
                session.sent_size = Some((cols, rows));
                session.selection = None;
                session.selecting = false;
            }
            let rid = self.ipc.session_resize(&id, cols, rows, pw, ph);
            self.track(rid, Pending::SessionResize { session_id: id.clone() });
            self.request_snapshot(&id);
        }
    }

    pub(crate) fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_clear_pending {
            self.password_clear_pending = false;
            if let Some(input) = self.password_input.clone() {
                input.update(cx, |state, cx| state.set_value("", window, cx));
            }
        }
        if let Some(target) = self.pending_focus.take() {
            if matches!(target, FocusTarget::Terminal) {
                if self.terminal_focus.is_some() {
                    self.focus_terminal(window, cx);
                }
            } else if !matches!(target, FocusTarget::None) {
                self.set_focus(target, window, cx);
            }
        }
    }

    pub(crate) fn flush_pending_settings(&mut self, cx: &mut Context<Self>) {
        self.flush_settings_ui_debounce(cx);
        let Some(at) = self.settings_save_at else {
            return;
        };
        let debounce = Duration::from_millis(350);
        if at.elapsed() >= debounce {
            self.settings_save_at = None;
            self.save_settings_now(cx);
            return;
        }
        // An idle window (e.g. after finishing a drag resize) may never render
        // again on its own; arm a timer so the debounced layout save still runs.
        let remaining = debounce.saturating_sub(at.elapsed());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(remaining).await;
            let _ = this.update(cx, |this, cx| {
                if this.settings_save_at == Some(at) {
                    this.settings_save_at = None;
                    this.save_settings_now(cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_app::settings::{AppearanceTab, SettingsPage};

    #[test]
    fn cursor_blink_only_animates_when_a_terminal_cursor_is_visible() {
        let mut app = GuiApp::new();
        assert!(!app.cursor_blink_should_animate(), "no active session: no blink repaint");

        app.settings_ui.show();
        app.settings_ui.page = SettingsPage::General;
        assert!(!app.cursor_blink_should_animate(), "settings without preview skips blink");
        app.settings_ui.page = SettingsPage::Appearance;
        app.settings_ui.appearance_tab = AppearanceTab::Interface;
        assert!(!app.cursor_blink_should_animate());
        app.settings_ui.appearance_tab = AppearanceTab::Terminal;
        assert!(app.cursor_blink_should_animate(), "font preview cursor keeps blinking");
    }
}
