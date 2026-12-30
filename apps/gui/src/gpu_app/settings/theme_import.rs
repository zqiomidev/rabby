//! Theme import GUI flow: native file picker, validation, Core save and
//! conflict resolution (overwrite / rename / cancel).

use super::*;

use std::collections::HashSet;
use std::path::PathBuf;

#[cfg(not(windows))]
use gpui::{PathPromptOptions, SharedString};
use gpui::{Context, Window};

use crate::ipc_client::ConnectionStatus;
use crate::settings_config::{PreparedTheme, ThemeImportError};

/// Which Core save operation a theme import dialog action performs (drives
/// error handling for `already_exists` / `revision_conflict`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThemeImportSaveAction {
    Create,
    Rename,
    OverwriteCreate,
    OverwriteSave,
}

/// Shared conflict dialog state for theme import.
#[derive(Debug, Clone)]
pub(in crate::gpu_app) struct ThemeImportDialog {
    pub theme: PreparedTheme,
    /// Display name of the conflicting existing profile/theme, when known.
    pub conflict_name: Option<String>,
    pub can_overwrite: bool,
    /// Existing profile id replaced when overwriting.
    pub overwrite_id: Option<String>,
    /// Latest Core revision for `profile_save` on an existing user profile.
    pub overwrite_revision: Option<u64>,
    /// Overwriting a built-in theme materialises a user theme override via
    /// `profile_create` (built-in files themselves are read-only).
    pub overwrite_via_create: bool,
    pub attempted_ids: Vec<String>,
    pub attempted_names: Vec<String>,
    pub error: Option<String>,
    pub busy: bool,
}

/// Map a validation/import error to a localized, user-facing message.
pub(in crate::gpu_app) fn theme_import_error_message(err: &ThemeImportError) -> String {
    match err {
        ThemeImportError::TooLarge { size, max } => t_args(
            "settings.appearance.theme_import.error.too_large",
            &[("size", size.to_string()), ("max", max.to_string())],
        ),
        ThemeImportError::NotRegularFile => {
            t("settings.appearance.theme_import.error.not_regular_file")
        }
        ThemeImportError::InvalidUtf8 => t("settings.appearance.theme_import.error.invalid_utf8"),
        ThemeImportError::Io(detail) => t_args(
            "settings.appearance.theme_import.error.io",
            &[("detail", detail.clone())],
        ),
        ThemeImportError::MissingExtension => {
            t("settings.appearance.theme_import.error.missing_extension")
        }
        ThemeImportError::UnsupportedExtension(ext) => t_args(
            "settings.appearance.theme_import.error.unsupported_extension",
            &[("ext", ext.clone())],
        ),
        ThemeImportError::InvalidYaml(detail) => t_args(
            "settings.appearance.theme_import.error.invalid_yaml",
            &[("detail", detail.clone())],
        ),
        ThemeImportError::InvalidJson(detail) => t_args(
            "settings.appearance.theme_import.error.invalid_json",
            &[("detail", detail.clone())],
        ),
        ThemeImportError::UnsupportedFormat(detail) => t_args(
            "settings.appearance.theme_import.error.unsupported_format",
            &[("detail", detail.clone())],
        ),
        ThemeImportError::MissingKind => t("settings.appearance.theme_import.error.missing_kind"),
        ThemeImportError::MissingField(field) => t_args(
            "settings.appearance.theme_import.error.missing_field",
            &[("field", field.clone())],
        ),
        ThemeImportError::UnknownField(field) => t_args(
            "settings.appearance.theme_import.error.unknown_field",
            &[("field", field.clone())],
        ),
        ThemeImportError::UnsupportedSchemaVersion(version) => t_args(
            "settings.appearance.theme_import.error.unsupported_schema",
            &[("version", version.to_string())],
        ),
        ThemeImportError::InvalidKind(kind) => t_args(
            "settings.appearance.theme_import.error.invalid_kind",
            &[("kind", kind.clone())],
        ),
        ThemeImportError::InvalidMode(mode) => t_args(
            "settings.appearance.theme_import.error.invalid_mode",
            &[("mode", mode.clone())],
        ),
        ThemeImportError::InvalidId(detail) => t_args(
            "settings.appearance.theme_import.error.invalid_id",
            &[("detail", detail.clone())],
        ),
        ThemeImportError::InvalidColor(detail) => t_args(
            "settings.appearance.theme_import.error.invalid_color",
            &[("detail", detail.clone())],
        ),
        ThemeImportError::MissingToken(token) => t_args(
            "settings.appearance.theme_import.error.missing_token",
            &[("name", token.clone())],
        ),
        ThemeImportError::MissingAnsi(color) => t_args(
            "settings.appearance.theme_import.error.missing_ansi",
            &[("name", color.clone())],
        ),
        ThemeImportError::MissingMetric(metric) => t_args(
            "settings.appearance.theme_import.error.missing_metric",
            &[("name", metric.clone())],
        ),
        ThemeImportError::UnknownToken(token) => t_args(
            "settings.appearance.theme_import.error.unknown_token",
            &[("name", token.clone())],
        ),
        ThemeImportError::UnknownAnsi(color) => t_args(
            "settings.appearance.theme_import.error.unknown_ansi",
            &[("name", color.clone())],
        ),
        ThemeImportError::UnknownIcon(icon) => t_args(
            "settings.appearance.theme_import.error.unknown_icon",
            &[("name", icon.clone())],
        ),
        ThemeImportError::UnknownMetric(metric) => t_args(
            "settings.appearance.theme_import.error.unknown_metric",
            &[("name", metric.clone())],
        ),
        ThemeImportError::InvalidMetric(detail) => t_args(
            "settings.appearance.theme_import.error.invalid_metric",
            &[("detail", detail.clone())],
        ),
        ThemeImportError::MissingParent(parent) => t_args(
            "settings.appearance.theme_import.error.missing_parent",
            &[("name", parent.clone())],
        ),
        ThemeImportError::InheritanceCycle(cycle) => t_args(
            "settings.appearance.theme_import.error.inheritance_cycle",
            &[("name", cycle.clone())],
        ),
        ThemeImportError::InheritanceTooDeep(depth) => t_args(
            "settings.appearance.theme_import.error.inheritance_too_deep",
            &[("depth", depth.to_string())],
        ),
        ThemeImportError::InvalidTheme(detail) => t_args(
            "settings.appearance.theme_import.error.invalid_theme",
            &[("detail", detail.clone())],
        ),
    }
}

fn profile_kind_and_name(content: &str) -> (Option<String>, Option<String>) {
    let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(content) else {
        return (None, None);
    };
    let kind = value
        .get("kind")
        .and_then(|kind| kind.as_str())
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
        .map(str::to_string);
    let name = value
        .get("name")
        .and_then(|name| name.as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    (kind, name)
}

impl GuiApp {
    /// Open the native single-file picker and start importing the chosen
    /// theme file. Cancelling the dialog returns silently.
    pub(in crate::gpu_app) fn choose_theme_import_file(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = t("settings.appearance.theme_import.prompt");
        // Windows: call the native dialog directly with a precise
        // `.yaml / .yml / .json` filter (gpui-pre 0.3.12's shared prompt has no
        // extension filter API and falls back to a generic file-type list).
        #[cfg(windows)]
        {
            let parent = crate::tray::native_window_id(window);
            let (tx, rx) = tokio::sync::oneshot::channel();
            let thread_title = title.clone();
            if std::thread::Builder::new()
                .name("rabby-theme-file-dialog".into())
                .spawn(move || {
                    let result = crate::file_dialog::pick_theme_file(parent, &thread_title);
                    let _ = tx.send(result);
                })
                .is_ok()
            {
                cx.spawn(async move |this, cx| {
                    let Ok(result) = rx.await else {
                        return;
                    };
                    match result {
                        Ok(Some(path)) => {
                            let _ = this.update(cx, |this, cx| {
                                this.start_theme_import_from_path(path, cx);
                            });
                        }
                        Ok(None) => {}
                        Err(err) => {
                            let _ = this.update(cx, |this, cx| {
                                this.notice_error(
                                    theme_import_error_message(&ThemeImportError::Io(err)),
                                    cx,
                                );
                            });
                        }
                    }
                })
                .detach();
            }
        }
        // Non-Windows: the shared picker is used and the selected extension is
        // validated before reading. The prompt text names the accepted formats.
        #[cfg(not(windows))]
        {
            let _ = window;
            let options = PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(SharedString::from(title)),
            };
            let receiver = cx.prompt_for_paths(options);
            cx.spawn(async move |this, cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    this.start_theme_import_from_path(path, cx);
                });
            })
            .detach();
        }
    }

    pub(in crate::gpu_app) fn start_theme_import_from_path(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_warning(t("settings.daemon_offline"), cx);
            return;
        }
        // Selection-boundary extension check (before any file read): the native
        // picker is not filtered, so reject unsupported names with a clear
        // localized toast. `read_theme_import` re-checks before reading bytes.
        if let Err(err) = crate::settings_config::ThemeImportFormat::from_path(&path) {
            self.notice_error(theme_import_error_message(&err), cx);
            cx.notify();
            return;
        }
        let prepared = match crate::settings_config::read_theme_import(&path, &self.theme_registry) {
            Ok(prepared) => prepared,
            Err(err) => {
                self.notice_error(theme_import_error_message(&err), cx);
                cx.notify();
                return;
            }
        };
        self.settings_ui.dropdown = None;
        if let Some(target_id) = self.theme_import_conflict_target(&prepared) {
            let rid = self.ipc.profile_read(&target_id);
            self.track(
                rid,
                Pending::ThemeImportConflictFetch {
                    theme: prepared,
                    target_id,
                },
            );
        } else {
            self.send_theme_import_save(prepared, ThemeImportSaveAction::Create, None, cx);
        }
        cx.notify();
    }

    fn theme_import_conflict_target(&self, theme: &PreparedTheme) -> Option<String> {
        let id = theme.id.as_str();
        let id_known = matches!(id, "graphite-dark" | "paper-light" | "global")
            || self.theme_registry.get(id).is_some()
            || self.profile_summaries.iter().any(|p| p.id == id)
            || self.profile_meta.contains_key(id);
        if id_known {
            return Some(id.to_string());
        }
        let name = theme.name.trim();
        if let Some(theme_id) = self.theme_registry.ids().into_iter().find(|theme_id| {
            self.theme_registry
                .get(theme_id)
                .is_some_and(|def| def.name.trim().eq_ignore_ascii_case(name))
        }) {
            return Some(theme_id.to_string());
        }
        self.profile_summaries
            .iter()
            .find(|profile| profile.name.trim().eq_ignore_ascii_case(name))
            .map(|profile| profile.id.clone())
    }

    fn send_theme_import_save(
        &mut self,
        theme: PreparedTheme,
        action: ThemeImportSaveAction,
        revision: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            let message = t("settings.daemon_offline");
            if let Some(dialog) = self.settings_ui.theme_import.as_mut() {
                dialog.busy = false;
                dialog.error = Some(message);
            } else {
                self.notice_warning(message, cx);
            }
            cx.notify();
            return;
        }
        let yaml = theme.yaml();
        let id = theme.id.clone();
        let created = matches!(
            action,
            ThemeImportSaveAction::Create
                | ThemeImportSaveAction::Rename
                | ThemeImportSaveAction::OverwriteCreate
        );
        let rid = if created {
            self.ipc.profile_create(&id, &yaml)
        } else {
            self.ipc.profile_save(&id, revision.unwrap_or(0), &yaml)
        };
        self.track(rid, Pending::ThemeImportSave { theme, action });
        cx.notify();
    }

    fn theme_import_existing_sets(
        &self,
        dialog: &ThemeImportDialog,
    ) -> (HashSet<String>, Vec<String>) {
        let mut ids: HashSet<String> = HashSet::new();
        let mut names: Vec<String> = Vec::new();
        ids.insert("global".into());
        ids.insert("graphite-dark".into());
        ids.insert("paper-light".into());
        names.push("Graphite Dark".into());
        names.push("Paper Light".into());
        for id in self.theme_registry.ids() {
            ids.insert(id.to_string());
            if let Some(def) = self.theme_registry.get(id) {
                names.push(def.name.clone());
            }
        }
        for profile in &self.profile_summaries {
            ids.insert(profile.id.clone());
            names.push(profile.name.clone());
        }
        for id in self.profile_meta.keys() {
            ids.insert(id.clone());
        }
        for id in &dialog.attempted_ids {
            ids.insert(id.clone());
        }
        for name in &dialog.attempted_names {
            names.push(name.clone());
        }
        if let Some(id) = &dialog.overwrite_id {
            ids.insert(id.clone());
        }
        (ids, names)
    }

    pub(in crate::gpu_app) fn cancel_theme_import(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.theme_import.take().is_some() {
            cx.notify();
        }
    }

    pub(in crate::gpu_app) fn confirm_theme_import_overwrite(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.settings_ui.theme_import.clone() else {
            return;
        };
        if dialog.busy || !dialog.can_overwrite {
            return;
        }
        let Some(target_id) = dialog.overwrite_id.clone() else {
            return;
        };
        let theme = if dialog.theme.id == target_id {
            dialog.theme.clone()
        } else {
            match dialog.theme.with_identity(
                target_id.clone(),
                dialog.theme.name.clone(),
                &self.theme_registry,
            ) {
                Ok(theme) => theme,
                Err(err) => {
                    if let Some(current) = self.settings_ui.theme_import.as_mut() {
                        current.error = Some(theme_import_error_message(&err));
                    }
                    cx.notify();
                    return;
                }
            }
        };
        let action = if dialog.overwrite_via_create {
            ThemeImportSaveAction::OverwriteCreate
        } else {
            ThemeImportSaveAction::OverwriteSave
        };
        if let Some(current) = self.settings_ui.theme_import.as_mut() {
            current.theme = theme.clone();
            current.busy = true;
            current.error = None;
        }
        self.send_theme_import_save(theme, action, dialog.overwrite_revision, cx);
    }

    pub(in crate::gpu_app) fn rename_theme_import(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.settings_ui.theme_import.clone() else {
            return;
        };
        if dialog.busy {
            return;
        }
        let (existing_ids, existing_names) = self.theme_import_existing_sets(&dialog);
        let (new_id, new_name) = crate::settings_config::unique_theme_identity(
            &dialog.theme.id,
            &dialog.theme.name,
            &existing_ids,
            &existing_names,
        );
        let renamed = match dialog
            .theme
            .with_identity(new_id.clone(), new_name.clone(), &self.theme_registry)
        {
            Ok(theme) => theme,
            Err(err) => {
                if let Some(current) = self.settings_ui.theme_import.as_mut() {
                    current.error = Some(theme_import_error_message(&err));
                }
                cx.notify();
                return;
            }
        };
        if let Some(current) = self.settings_ui.theme_import.as_mut() {
            current.attempted_ids.push(new_id);
            current.attempted_names.push(new_name);
            current.theme = renamed.clone();
            current.busy = true;
            current.error = None;
        }
        self.send_theme_import_save(renamed, ThemeImportSaveAction::Rename, None, cx);
    }

    /// Core returned the conflicting profile document; build/refresh the
    /// conflict dialog (overwrite availability depends on the profile kind).
    pub(in crate::gpu_app) fn on_theme_import_conflict_document(
        &mut self,
        theme: PreparedTheme,
        target_id: String,
        doc: rabby_protocol::ProfileDocument,
        cx: &mut Context<Self>,
    ) {
        let (kind, display_name) = profile_kind_and_name(&doc.content);
        let display_name = display_name.unwrap_or_else(|| target_id.clone());
        let readonly = doc.path.starts_with("builtin://") || doc.path.starts_with("auto://");
        let (can_overwrite, overwrite_via_create, overwrite_revision) =
            if kind.as_deref() == Some("theme") {
                if readonly {
                    (true, true, None)
                } else {
                    (true, false, Some(doc.revision))
                }
            } else {
                (false, false, None)
            };
        let (attempted_ids, attempted_names, error) = self
            .settings_ui
            .theme_import
            .as_ref()
            .map(|dialog| {
                (
                    dialog.attempted_ids.clone(),
                    dialog.attempted_names.clone(),
                    dialog.error.clone(),
                )
            })
            .unwrap_or_default();
        self.settings_ui.theme_import = Some(ThemeImportDialog {
            theme,
            conflict_name: Some(display_name),
            can_overwrite,
            overwrite_id: can_overwrite.then_some(target_id),
            overwrite_revision,
            overwrite_via_create,
            attempted_ids,
            attempted_names,
            error,
            busy: false,
        });
        self.settings_ui.dropdown = None;
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_theme_import_saved(
        &mut self,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.theme_import = None;
        let rid = self.ipc.profile_list();
        self.track(rid, Pending::Profiles);
        let rid = self.ipc.profile_read(&id);
        self.track(rid, Pending::ThemeDoc { id });
        self.notice_success(
            t_args(
                "settings.appearance.theme_import.success",
                &[("name", name)],
            ),
            cx,
        );
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_theme_import_error(
        &mut self,
        pending: Pending,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        match pending {
            Pending::ThemeImportConflictFetch { .. } => {
                let msg = t_args(
                    "settings.appearance.theme_import.error.conflict_lookup_failed",
                    &[("message", message.to_string())],
                );
                if let Some(dialog) = self.settings_ui.theme_import.as_mut() {
                    dialog.busy = false;
                    dialog.error = Some(msg);
                } else {
                    self.notice_error(msg, cx);
                }
            }
            Pending::ThemeImportSave { theme, action } => match code {
                "already_exists" => {
                    if let Some(dialog) = self.settings_ui.theme_import.as_mut() {
                        dialog.busy = false;
                        dialog.error = Some(t("settings.appearance.theme_import.error.already_exists"));
                    }
                    let target_id = theme.id.clone();
                    let rid = self.ipc.profile_read(&target_id);
                    self.track(
                        rid,
                        Pending::ThemeImportConflictFetch { theme, target_id },
                    );
                }
                "revision_conflict" => {
                    let message = t("settings.appearance.theme_import.error.revision_conflict");
                    if let Some(dialog) = self.settings_ui.theme_import.as_mut() {
                        dialog.busy = false;
                        dialog.error = Some(message);
                    } else {
                        self.notice_warning(message, cx);
                    }
                    if matches!(action, ThemeImportSaveAction::OverwriteSave) {
                        let target_id = theme.id.clone();
                        let rid = self.ipc.profile_read(&target_id);
                        self.track(
                            rid,
                            Pending::ThemeImportConflictFetch { theme, target_id },
                        );
                    }
                }
                _ => {
                    let msg = t_args(
                        "settings.appearance.theme_import.error.save_failed",
                        &[("detail", format!("{code}: {message}"))],
                    );
                    if let Some(dialog) = self.settings_ui.theme_import.as_mut() {
                        dialog.busy = false;
                        dialog.error = Some(msg);
                    } else {
                        self.notice_error(msg, cx);
                    }
                }
            },
            _ => {}
        }
        cx.notify();
    }

    pub(in crate::gpu_app) fn on_theme_import_request_error(
        &mut self,
        pending: Pending,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let msg = match pending {
            Pending::ThemeImportConflictFetch { .. } => t_args(
                "settings.appearance.theme_import.error.conflict_lookup_failed",
                &[("message", message)],
            ),
            Pending::ThemeImportSave { .. } => t_args(
                "settings.appearance.theme_import.error.save_failed",
                &[("detail", message)],
            ),
            _ => return,
        };
        if let Some(dialog) = self.settings_ui.theme_import.as_mut() {
            dialog.busy = false;
            dialog.error = Some(msg);
        } else {
            self.notice_error(msg, cx);
        }
        cx.notify();
    }
}
