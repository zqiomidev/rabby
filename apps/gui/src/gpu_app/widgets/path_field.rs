//! Shared "open folder" path field (`docs/12-ui-design.md` §3.3).
//!
//! Every "open folder" entry in the GUI uses this one control: a read-only
//! single-line path (truncated, full path on hover tooltip) followed by a
//! single trailing folder icon button. Logging directory, About log/config
//! folders, the config-file page and the Plugins page all reuse it so layout,
//! typography, the folder icon and accessible naming stay identical.

use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::TestSupportExt as _;

use super::super::util::{rp, tip, Palette};
use super::super::GuiApp;
use super::{icon_button, readonly_field, IconButtonOptions};

/// Read-only truncated path readout + trailing "open folder" icon button.
///
/// UIA ids: `id` stays on the trailing icon button (existing ids such as
/// `log-sess-dir-choose`, `settings-plugins-folder`, `settings-about-config-folder`
/// keep working), while the path readout is exposed as `<id>-path` with the
/// complete effective path in its hover tooltip.
pub(in crate::gpu_app) struct OpenFolderField {
    id: SharedString,
    path: String,
    placeholder: String,
    label: String,
    width: Option<f32>,
    invalid: bool,
    disabled: bool,
}

impl OpenFolderField {
    /// `path` is the real resolved folder (may be empty, in which case
    /// `placeholder` is shown muted, e.g. the default log directory).
    /// `button_label` is the trailing icon button's tooltip and aria label.
    pub fn new(
        id: impl Into<SharedString>,
        path: impl Into<String>,
        placeholder: impl Into<String>,
        button_label: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            path: path.into(),
            placeholder: placeholder.into(),
            label: button_label.into(),
            width: None,
            invalid: false,
            disabled: false,
        }
    }

    /// Total control width (path box + trailing button). `None` fills the
    /// parent column / form control column.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Error state: danger border on the path box (e.g. invalid log directory).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Disables the trailing open-folder button (path readout stays visible).
    #[allow(dead_code)]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn render(
        self,
        p: &Palette,
        cx: &mut Context<GuiApp>,
        on_open: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
    ) -> AnyElement {
        let OpenFolderField {
            id,
            path,
            placeholder,
            label,
            width,
            invalid,
            disabled,
        } = self;
        let display = if path.trim().is_empty() {
            placeholder.clone()
        } else {
            path.clone()
        };
        let path_id = SharedString::from(format!("{id}-path"));
        let mut path_wrap = div()
            .id(path_id.clone())
            .accessibility_id(path_id)
            .test_support()
            .flex_1()
            .min_w(rp(0.0))
            .child(readonly_field(
                p,
                &path,
                &placeholder,
                None,
                0.0,
                invalid,
                false,
            ));
        if !display.trim().is_empty() {
            path_wrap = tip(path_wrap, display, p);
        }
        let mut row = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .min_w(rp(0.0));
        row = match width {
            Some(width) => row.w(rp(width)),
            None => row.w_full(),
        };
        row.child(path_wrap)
            .child(icon_button(
                p,
                id,
                "folder",
                IconButtonOptions {
                    tooltip: Some(label.clone()),
                    aria_label: Some(label),
                    disabled,
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| on_open(this, cx),
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn open_folder_field_composes_readonly_field_and_icon_button() {
        let source = include_str!("path_field.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        // Shared primitives only: no page-specific path markup, no raw icons
        // or hard-coded dimensions/colors.
        assert!(prod.contains("readonly_field("));
        assert!(prod.contains("icon_button("));
        assert!(prod.contains("        row.child(path_wrap)"));
        assert!(prod.contains("icon_button(\n                p,\n                id,\n                \"folder\","));
        assert!(prod.contains("IconButtonOptions"));
        assert!(prod.contains("tooltip: Some(label.clone())"));
        assert!(prod.contains("aria_label: Some(label)"));
        // The path readout gets a stable `<id>-path` id and the full effective
        // path (real path, or default placeholder when empty) as tooltip.
        assert!(prod.contains("format!(\"{id}-path\")"));
        assert!(prod.contains("path_wrap = tip(path_wrap, display, p)"));
        assert!(!prod.contains("px("));
        assert!(!prod.contains("rgb("));
        assert!(!prod.contains("italic"));
    }
}
