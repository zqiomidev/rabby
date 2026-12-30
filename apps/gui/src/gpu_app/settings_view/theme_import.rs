//! Settings view — theme import conflict dialog.

use super::*;

use gpui::{div, AnyElement, Context, FontWeight, ParentElement, SharedString, Styled as _};

impl GuiApp {
    pub(in crate::gpu_app) fn render_theme_import_dialog(
        &mut self,
        window: &mut Window,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(dialog) = self.settings_ui.theme_import.clone() else {
            return div().into_any_element();
        };
        let (vw, vh) = self.viewport;
        let cursor_shape = self.terminal_ui.cursor_shape;
        let font_spec = self.terminal_font_spec();
        let font_metrics = crate::terminal_element::TerminalMetrics::measure(window, &font_spec);
        let preview =
            render_theme_preview(&font_metrics, &dialog.theme.resolved, cursor_shape, p);
        let conflict_name = dialog
            .conflict_name
            .clone()
            .unwrap_or_else(|| dialog.theme.name.clone());
        let conflict_text = if dialog.can_overwrite {
            t_args(
                "settings.appearance.theme_import.conflict_desc",
                &[("name", conflict_name)],
            )
        } else {
            t_args(
                "settings.appearance.theme_import.conflict_builtin_desc",
                &[("name", conflict_name)],
            )
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text_primary)
                    .child(SharedString::from(dialog.theme.name.clone())),
            )
            .child(preview)
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(conflict_text)),
            );
        if let Some(error) = &dialog.error {
            body = body.child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.danger)
                    .child(SharedString::from(error.clone())),
            );
        }

        let cancel = secondary_button(
            p,
            "theme-import-cancel",
            t("common.cancel"),
            None,
            cx,
            |this, _window, cx| this.cancel_theme_import(cx),
        );
        let rename = button(
            p,
            "theme-import-rename",
            t("settings.appearance.theme_import.rename"),
            ButtonOptions {
                enabled: !dialog.busy,
                ..Default::default()
            },
            cx,
            |this, _window, cx| this.rename_theme_import(cx),
        );
        let overwrite = primary_button(
            p,
            "theme-import-overwrite",
            t("settings.appearance.theme_import.overwrite"),
            Some("check"),
            dialog.can_overwrite && !dialog.busy,
            cx,
            |this, _window, cx| this.confirm_theme_import_overwrite(cx),
        );
        Dialog::new("theme-import-dialog")
            .title(t("settings.appearance.theme_import.conflict_title"))
            .width(DialogWidth::Medium)
            .body(body)
            .footer_items([cancel, rename, overwrite])
            .on_close(|this, _window, cx| this.cancel_theme_import(cx))
            .render(p, vw, vh, cx)
    }
}
