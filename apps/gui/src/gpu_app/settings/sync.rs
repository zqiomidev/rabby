//! Settings state, persistence & interactions — configuration sync.
//!
//! Core owns all sync IO and secrets. The GUI only edits `global.sync`, asks
//! Core for status, triggers a manual run, and sends a WebDAV password through
//! `sync.setPassword` (stored in the OS keychain; never echoed or logged).

use super::*;
use gpui::{PathPromptOptions, SharedString};

impl GuiApp {
    pub(super) fn clear_sync_field_errors(&mut self) {
        for field in [
            SYNC_FIELD_FOLDER,
            SYNC_FIELD_WEBDAV_URL,
            SYNC_FIELD_WEBDAV_USERNAME,
            SYNC_FIELD_WEBDAV_REMOTE_PATH,
            SYNC_FIELD_WEBDAV_PASSWORD,
        ] {
            self.set_field_error(field, None);
        }
    }
}

impl GuiApp {
    pub(super) fn set_sync_field_issue(&mut self, field: &'static str, issue: Option<SyncIssue>) {
        self.set_field_error(field, issue.map(|issue| t(issue.key())));
    }

    pub(super) fn apply_sync_issues(&mut self, issues: &[SyncIssue]) {
        self.clear_sync_field_errors();
        for issue in issues {
            self.set_field_error(issue.field, Some(t(issue.key())));
        }
    }

    pub(super) fn sync_base_yaml(&self) -> String {
        self.settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default()
    }
}

impl GuiApp {
    /// Re-read the sync form from the latest local/core document. The WebDAV
    /// password is never part of the form and is cleared by input sync.
    pub(super) fn sync_sync_form_from_doc(&mut self) {
        let content = self
            .settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default();
        self.settings_ui.sync_form = parse_sync_settings(&content);
        self.clear_sync_field_errors();
        self.settings_ui.pending_input_sync = true;
    }
}

impl GuiApp {
    pub(in crate::gpu_app) fn set_sync_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let mut candidate = self.settings_ui.sync_form.clone();
        candidate.enabled = enabled;
        if enabled {
            let issues = validate_sync_form(&candidate);
            if !issues.is_empty() {
                self.apply_sync_issues(&issues);
                self.settings_ui.save_error = None;
                cx.notify();
                return;
            }
        }
        self.clear_sync_field_errors();
        self.settings_ui.sync_form.enabled = enabled;
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| patch_sync_enabled(yaml, enabled));
        self.schedule_sync_status_refresh(700, cx);
        cx.notify();
    }

    pub(in crate::gpu_app) fn set_sync_auto_sync(
        &mut self,
        auto_sync: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.sync_form.auto_sync = auto_sync;
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| patch_sync_auto_sync(yaml, auto_sync));
        self.schedule_sync_status_refresh(700, cx);
        cx.notify();
    }

    pub(in crate::gpu_app) fn set_sync_mode(
        &mut self,
        mode: SyncMethod,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.sync_form.mode == mode {
            return;
        }
        // Switch immediately, then surface any missing field of the target
        // mode inline (e.g. WebDAV URL) so the user can complete it without
        // having to disable sync first.
        self.clear_sync_field_errors();
        self.settings_ui.sync_form.mode = mode;
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| patch_sync_mode(yaml, mode));
        if self.settings_ui.sync_form.enabled {
            let form = self.settings_ui.sync_form.clone();
            let issues = validate_sync_form(&form);
            if !issues.is_empty() {
                self.apply_sync_issues(&issues);
            }
        }
        self.schedule_sync_status_refresh(700, cx);
        cx.notify();
    }
}

impl GuiApp {
    pub(in crate::gpu_app) fn choose_sync_folder(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(t("settings.config_sync.folder_prompt"))),
        };
        let receiver = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let dir = dir.to_string_lossy().to_string();
            let _ = this.update(cx, |this, cx| {
                this.settings_ui.sync_form.folder = dir.clone();
                let issue = sync_field_issue(
                    &this.settings_ui.sync_form,
                    SYNC_FIELD_FOLDER,
                );
                if issue.is_some() {
                    this.set_sync_field_issue(SYNC_FIELD_FOLDER, issue);
                    this.settings_ui.save_error = None;
                    cx.notify();
                    return;
                }
                this.set_sync_field_issue(SYNC_FIELD_FOLDER, None);
                this.settings_ui.save_error = None;
                let folder = dir;
                this.settings_apply_patch(cx, true, move |yaml| {
                    patch_sync_folder(yaml, Some(&folder))
                });
                this.schedule_sync_status_refresh(700, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

impl GuiApp {
    /// Apply an immediate/debounced WebDAV text field edit. Invalid values show
    /// inline errors and are never persisted; the password field is write-only
    /// and handled by `save_sync_password`.
    pub(super) fn apply_sync_text_field(
        &mut self,
        field: SettingsField,
        value: String,
        cx: &mut Context<Self>,
    ) {
        match field {
            SettingsField::SyncWebdavUrl => {
                self.settings_ui.sync_form.webdav_url = value;
            }
            SettingsField::SyncWebdavUsername => {
                self.settings_ui.sync_form.webdav_username = value;
            }
            SettingsField::SyncWebdavRemotePath => {
                self.settings_ui.sync_form.webdav_remote_path = value;
            }
            SettingsField::SyncWebdavPassword => {
                // The save button's enabled state tracks whether the masked
                // input is empty; repaint the parent page on every edit.
                cx.notify();
                return;
            }
            _ => return,
        }
        self.settings_ui.save_error = None;
        if field == SettingsField::SyncWebdavUrl {
            let form = self.settings_ui.sync_form.clone();
            let url = form.webdav_url.trim().to_string();
            if url.is_empty() {
                // Never write `sync.webdav.url: null`: the WebDAV block requires
                // a valid URL while it exists.
                self.set_sync_field_issue(
                    SYNC_FIELD_WEBDAV_URL,
                    Some(SyncIssue {
                        field: SYNC_FIELD_WEBDAV_URL,
                        code: "webdav_url_required",
                    }),
                );
                cx.notify();
                return;
            }
            if let Some(issue) = sync_field_issue(&form, SYNC_FIELD_WEBDAV_URL) {
                self.set_sync_field_issue(SYNC_FIELD_WEBDAV_URL, Some(issue));
                cx.notify();
                return;
            }
            let remote_issue = sync_field_issue(&form, SYNC_FIELD_WEBDAV_REMOTE_PATH);
            self.set_sync_field_issue(SYNC_FIELD_WEBDAV_URL, None);
            self.set_sync_field_issue(SYNC_FIELD_WEBDAV_USERNAME, None);
            self.set_sync_field_issue(SYNC_FIELD_WEBDAV_REMOTE_PATH, remote_issue);
            let username = form.webdav_username.clone();
            let remote = form.webdav_remote_path.clone();
            let patch_remote = remote_issue.is_none();
            self.settings_apply_patch(cx, false, move |yaml| {
                let yaml = patch_sync_webdav_url(yaml, &url);
                let yaml = patch_sync_webdav_username(&yaml, &username);
                if patch_remote {
                    patch_sync_webdav_remote_path(&yaml, &remote)
                } else {
                    yaml
                }
            });
            cx.notify();
            return;
        }
        let form = self.settings_ui.sync_form.clone();
        let issue = sync_field_issue(&form, match field {
            SettingsField::SyncWebdavUsername => SYNC_FIELD_WEBDAV_USERNAME,
            _ => SYNC_FIELD_WEBDAV_REMOTE_PATH,
        });
        if let Some(issue) = issue {
            self.set_sync_field_issue(issue.field, Some(issue));
            cx.notify();
            return;
        }
        // The WebDAV block requires a valid persisted URL; never write
        // username/remote_path into a URL-less or invalid block.
        let base = self.sync_base_yaml();
        if !webdav_url_persisted(&base) {
            self.set_sync_field_issue(
                SYNC_FIELD_WEBDAV_URL,
                Some(SyncIssue {
                    field: SYNC_FIELD_WEBDAV_URL,
                    code: "webdav_url_required",
                }),
            );
            cx.notify();
            return;
        }
        self.set_sync_field_issue(SYNC_FIELD_WEBDAV_URL, None);
        match field {
            SettingsField::SyncWebdavUsername => {
                self.set_sync_field_issue(SYNC_FIELD_WEBDAV_USERNAME, None);
                let username = form.webdav_username.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_sync_webdav_username(yaml, &username)
                });
            }
            SettingsField::SyncWebdavRemotePath => {
                self.set_sync_field_issue(SYNC_FIELD_WEBDAV_REMOTE_PATH, None);
                let remote = form.webdav_remote_path.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_sync_webdav_remote_path(yaml, &remote)
                });
            }
            _ => {}
        }
        cx.notify();
    }
}

impl GuiApp {
    /// Send the write-only WebDAV password to Core so it lands in the OS
    /// keychain. The value is never stored in GUI state, YAML, notices or
    /// diagnostics.
    pub(in crate::gpu_app) fn save_sync_password(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.sync_password_in_flight {
            return;
        }
        let Some(input) = self.input_entity(SettingsField::SyncWebdavPassword) else {
            return;
        };
        let password = input.read(cx).value().to_string();
        if password.is_empty() {
            self.set_field_error(
                SYNC_FIELD_WEBDAV_PASSWORD,
                Some(t("settings.config_sync.errors.password_required")),
            );
            cx.notify();
            return;
        }
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_warning(t("settings.daemon_offline"), cx);
            cx.notify();
            return;
        }
        self.set_sync_field_issue(SYNC_FIELD_WEBDAV_PASSWORD, None);
        self.settings_ui.sync_password_in_flight = true;
        let rid = self.ipc.sync_set_password(&password);
        self.track(rid, Pending::SyncSetPassword);
        cx.notify();
    }
}

impl GuiApp {
    pub(in crate::gpu_app) fn request_sync_status(&mut self) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        if self
            .pending
            .values()
            .any(|pending| matches!(pending, Pending::SyncStatus))
        {
            return;
        }
        let rid = self.ipc.sync_status();
        self.track(rid, Pending::SyncStatus);
    }

    pub(in crate::gpu_app) fn schedule_sync_status_refresh(
        &mut self,
        delay_ms: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.request_sync_status();
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::gpu_app) fn sync_now(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_warning(t("settings.daemon_offline"), cx);
            return;
        }
        if self.settings_ui.sync_in_flight {
            return;
        }
        let form = self.settings_ui.sync_form.clone();
        if !form.enabled {
            return;
        }
        let issues = validate_sync_form(&form);
        if !issues.is_empty() {
            self.apply_sync_issues(&issues);
            cx.notify();
            return;
        }
        self.settings_ui.sync_in_flight = true;
        let rid = self.ipc.sync_run();
        self.track(rid, Pending::SyncRun);
        cx.notify();
    }
}

impl GuiApp {
    pub(in crate::gpu_app) fn apply_sync_status_response(
        &mut self,
        status: rabby_protocol::SyncStatus,
        pending: Pending,
        cx: &mut Context<Self>,
    ) {
        let phase = status.phase.clone();
        self.settings_ui.sync_status = Some(status.clone());
        if phase != "syncing" {
            self.settings_ui.sync_in_flight = false;
        }
        match pending {
            Pending::SyncSetPassword => {
                self.settings_ui.sync_password_in_flight = false;
                self.set_field_error(SYNC_FIELD_WEBDAV_PASSWORD, None);
                // Clear the masked password input on the next render; the
                // value is never kept in form state.
                self.settings_ui.pending_input_sync = true;
                self.notice_success(t("settings.config_sync.password_saved_notice"), cx);
            }
            Pending::SyncRun => match phase.as_str() {
                "ok" => {
                    self.notice_success(
                        t_args(
                            "settings.config_sync.sync_ok_toast",
                            &[
                                ("uploaded", status.uploaded.to_string()),
                                ("downloaded", status.downloaded.to_string()),
                                ("deleted_local", status.deleted_local.to_string()),
                                ("deleted_remote", status.deleted_remote.to_string()),
                            ],
                        ),
                        cx,
                    );
                }
                "conflict" => {
                    self.notice_warning(t("settings.config_sync.sync_conflict_toast"), cx);
                }
                "error" => {
                    let detail = status
                        .error_message
                        .clone()
                        .unwrap_or_else(|| t("settings.config_sync.sync_failed_unknown"));
                    self.notice_error(
                        t_args(
                            "settings.config_sync.sync_failed_toast",
                            &[("message", detail)],
                        ),
                        cx,
                    );
                }
                _ => {}
            },
            _ => {}
        }
        cx.notify();
    }
}

/// Format a sync status phase as a locale key (`settings.config_sync.phase.*`).
pub(in crate::gpu_app) fn sync_phase_key(phase: &str) -> &'static str {
    match phase {
        "syncing" => "settings.config_sync.phase.syncing",
        "ok" => "settings.config_sync.phase.ok",
        "conflict" => "settings.config_sync.phase.conflict",
        "error" => "settings.config_sync.phase.error",
        "idle" => "settings.config_sync.phase.idle",
        _ => "settings.config_sync.phase.disabled",
    }
}
