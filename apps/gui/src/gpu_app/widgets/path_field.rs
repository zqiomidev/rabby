//! Shared "open / choose folder" path field (`docs/12-ui-design.md` §3.3).
//!
//! Every folder path entry in the GUI uses this one control: a read-only
//! single-line path (truncated, full path on hover tooltip) followed by the
//! shared icon button(s). Logging directory, About log/config folders, the
//! config-file page, Plugins page and config sync all reuse it so layout,
//! typography, icons and accessible naming stay identical.
//!
//! Icon semantics (existing inline SVG icons, docs/12 §2.3):
//! - [`OpenFolderAction::Open`] opens an existing folder in the system file
//!   manager and uses the `folder-open` icon;
//! - [`OpenFolderAction::Choose`] opens the native directory picker to select a
//!   new folder and uses the `folder` icon.
//!
//! Import actions elsewhere (e.g. theme import) consistently use the `upload`
//! inline icon (`icons::IMPORT_ICON`).

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::TestSupportExt as _;

use super::super::icons::{FOLDER_CHOOSE_ICON, FOLDER_OPEN_ICON};
use super::super::util::{rp, tip, Palette};
use super::super::GuiApp;
use super::{icon_button, readonly_field, IconButtonOptions};

/// Semantic action of a folder-path icon button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpu_app) enum OpenFolderAction {
    /// Open an existing folder in the OS file manager.
    Open,
    /// Choose/select a folder with the native directory picker.
    Choose,
}

impl OpenFolderAction {
    fn icon(self) -> &'static str {
        match self {
            Self::Open => FOLDER_OPEN_ICON,
            Self::Choose => FOLDER_CHOOSE_ICON,
        }
    }
}

struct OpenFolderExtraAction {
    id: SharedString,
    label: String,
    action: OpenFolderAction,
    on_click: Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
}

/// Read-only truncated path readout + trailing folder icon button(s).
///
/// UIA ids: `id` stays on the primary trailing icon button (existing ids such
/// as `log-sess-dir-choose`, `settings-plugins-folder`,
/// `settings-about-config-folder` keep working), while the path readout is
/// exposed as `<id>-path` with the complete effective path in its hover
/// tooltip. Additional actions (e.g. choose + open on the logging directory)
/// are rendered before the primary button using stable ids.
pub(in crate::gpu_app) struct OpenFolderField {
    id: SharedString,
    path: String,
    placeholder: String,
    label: String,
    width: Option<f32>,
    invalid: bool,
    disabled: bool,
    action: OpenFolderAction,
    extras: Vec<OpenFolderExtraAction>,
}

impl OpenFolderField {
    /// `path` is the real resolved folder (may be empty, in which case
    /// `placeholder` is shown muted, e.g. the default log directory).
    /// `button_label` is the primary icon button's tooltip and aria label.
    /// Defaults to [`OpenFolderAction::Open`] (`folder-open` icon).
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
            action: OpenFolderAction::Open,
            extras: Vec::new(),
        }
    }

    /// Choose the semantic icon/action of the primary button.
    pub fn action(mut self, action: OpenFolderAction) -> Self {
        self.action = action;
        self
    }

    /// Add an extra icon button before the primary action (e.g. choose button
    /// when the primary action opens the folder).
    pub fn extra_action(
        mut self,
        id: impl Into<SharedString>,
        action: OpenFolderAction,
        label: impl Into<String>,
        on_click: impl Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static,
    ) -> Self {
        self.extras.push(OpenFolderExtraAction {
            id: id.into(),
            label: label.into(),
            action,
            on_click: Box::new(on_click),
        });
        self
    }

    /// Total control width (path box + trailing buttons). `None` fills the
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

    /// Disables the trailing buttons (path readout stays visible).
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
            action,
            extras,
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
        row = row.child(path_wrap);
        for extra in extras {
            let extra_id = extra.id;
            let extra_label = extra.label;
            let extra_icon = extra.action.icon();
            let handler = extra.on_click;
            row = row.child(icon_button(
                p,
                extra_id,
                extra_icon,
                IconButtonOptions {
                    tooltip: Some(extra_label.clone()),
                    aria_label: Some(extra_label),
                    disabled,
                    ..Default::default()
                },
                cx,
                move |this, _window, cx| handler(this, cx),
            ));
        }
        row.child(icon_button(
            p,
            id,
            action.icon(),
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
        assert!(prod.contains("row = row.child(path_wrap);"));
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

    #[test]
    fn folder_actions_use_the_shared_semantic_icons() {
        let source = include_str!("path_field.rs");
        let prod = source.split("#[cfg(test)]").next().unwrap_or(source);
        // Open folder -> folder-open; choose folder -> folder; import actions
        // live on the shared `icons::IMPORT_ICON` ("upload").
        assert!(prod.contains("use super::super::icons::{FOLDER_CHOOSE_ICON, FOLDER_OPEN_ICON};"));
        assert!(prod.contains("Self::Open => FOLDER_OPEN_ICON"));
        assert!(prod.contains("Self::Choose => FOLDER_CHOOSE_ICON"));
        assert!(prod.contains("pub(in crate::gpu_app) enum OpenFolderAction"));
        assert!(prod.contains("pub fn extra_action("));
    }
}
