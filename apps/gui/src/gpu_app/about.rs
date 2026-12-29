//! About & Help settings page: version, update check/download/install flow,
//! diagnostic app-log controls (fixed 5 × 1 MiB rotation), GitHub links and
//! local config folder.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement,
    SharedString, Styled as _,
};

use super::config_panels::{t_o, PanelDropdown};
use super::icons::{ui_icon_inline, ui_icon_nav};
use super::widgets::*;
use super::util::Palette;
use super::GuiApp;
use crate::i18n::{t, t_args};
use crate::settings_config::PatchValue;
use crate::update::{
    self, ArtifactKind, CheckResult, DownloadError, DownloadNotice, DownloadTarget,
    DownloadedArtifact, InstallHelperRequest, TargetError, UpdateInfo,
};

fn current_version() -> &'static str {
    update::current_version()
}

/// Latest progress sample for an in-flight download.
#[derive(Debug, Clone, Default)]
pub(super) struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

impl DownloadProgress {
    pub fn fraction(&self) -> f32 {
        match self.total {
            Some(total) if total > 0 => (self.downloaded as f32 / total as f32).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    pub fn percent(&self) -> u32 {
        (self.fraction() * 100.0).round() as u32
    }
}

/// Update discovered by a check, plus its resolved download target (if the
/// release contains the artifact/checksum required by this installation type).
#[derive(Debug, Clone)]
pub(super) struct AvailableUpdate {
    pub info: UpdateInfo,
    pub target: Result<DownloadTarget, TargetError>,
}

/// Verified artifact ready to install.
#[derive(Debug, Clone)]
pub(super) struct DownloadedUpdate {
    pub available: AvailableUpdate,
    pub target: DownloadTarget,
    pub path: PathBuf,
    pub expected_sha256: String,
}

/// Retry action shown in the failed state.
#[derive(Debug, Clone)]
pub(super) enum FailedRetry {
    None,
    Download(AvailableUpdate),
    Install(DownloadedUpdate),
}

/// Update UI state machine (mirrors the background worker lifecycle).
#[derive(Debug, Clone, Default)]
pub(super) enum UpdatePhase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(AvailableUpdate),
    Downloading {
        available: AvailableUpdate,
        target: DownloadTarget,
        progress: DownloadProgress,
    },
    Verifying {
        available: AvailableUpdate,
        target: DownloadTarget,
    },
    Downloaded(DownloadedUpdate),
    Installing(DownloadedUpdate),
    Failed {
        message: String,
        retry: FailedRetry,
    },
}

impl UpdatePhase {
    fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking
                | Self::Downloading { .. }
                | Self::Verifying { .. }
                | Self::Downloaded(_)
                | Self::Installing(_)
        )
    }

    fn is_installing(&self) -> bool {
        matches!(self, Self::Installing(_))
    }
}

/// Events emitted by background update workers.
enum UpdateEvent {
    Check(CheckResult),
    Progress { downloaded: u64, total: Option<u64> },
    Verifying,
    Downloaded { artifact: DownloadedArtifact },
    DownloadFailed(DownloadError),
    InstallFailed { retry_download: bool },
    InstallReady,
}

/// State for the About page (background update check/download/install).
#[derive(Default)]
pub(super) struct AboutUi {
    pub phase: UpdatePhase,
    rx: Option<Receiver<UpdateEvent>>,
    cancel: Option<Arc<AtomicBool>>,
    /// Generation counter so only the newest poll loop consumes events.
    poll_gen: u64,
    /// Whether a delayed automatic check timer is already pending.
    auto_check_scheduled: bool,
}

impl AboutUi {
    pub(super) fn is_installing(&self) -> bool {
        self.phase.is_installing()
    }
}

impl GuiApp {
    fn open_app_logs_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if let Err(err) = std::fs::create_dir_all(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err.to_string())]),
                cx,
            );
            return;
        }
        if let Err(err) = crate::external_open::open_folder(&dir) {
            self.notice_error(
                t_args("notices.open_folder_failed", &[("message", err)]),
                cx,
            );
        }
    }

    pub(super) fn toggle_auto_update(&mut self, cx: &mut Context<Self>) {
        let next = !self.settings.auto_update;
        self.settings.auto_update = next;
        self.settings_apply_patch(cx, true, move |yaml| {
            crate::settings_config::patch_yaml_path(
                yaml,
                &["app", "auto_update"],
                PatchValue::Bool(next),
            )
        });
        if next {
            self.schedule_auto_update_check(cx);
        }
        cx.notify();
    }

    /// Delay the first automatic check so startup (window/session restore)
    /// is never blocked or slowed down.
    pub(super) fn schedule_auto_update_check(&mut self, cx: &mut Context<Self>) {
        if !self.auto_update_wiring || self.settings_ui.about.auto_check_scheduled {
            return;
        }
        self.settings_ui.about.auto_check_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(update::AUTO_CHECK_DELAY)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.settings_ui.about.auto_check_scheduled = false;
                this.run_auto_update_check(cx);
            });
        })
        .detach();
    }

    fn run_auto_update_check(&mut self, cx: &mut Context<Self>) {
        if !self.settings.auto_update {
            return;
        }
        if matches!(
            self.settings_ui.about.phase,
            UpdatePhase::Idle | UpdatePhase::UpToDate
        ) {
            self.start_update_check_inner(cx, false);
        }
    }

    /// Manual "Check for updates" (bypasses the automatic throttle).
    pub(super) fn start_update_check(&mut self, cx: &mut Context<Self>) {
        self.start_update_check_inner(cx, true);
    }

    fn start_update_check_inner(&mut self, cx: &mut Context<Self>, force: bool) {
        if self.settings_ui.about.phase.is_busy() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.settings_ui.about.rx = Some(rx);
        self.settings_ui.about.cancel = None;
        self.settings_ui.about.phase = UpdatePhase::Checking;
        let repo = update::repo_slug();
        let current = current_version().to_string();
        let state_dir = rabby_paths::state_dir();
        let state_path = update::state_file_in(&state_dir);
        let temp_dir = update::updates_dir_in(&state_dir);
        let spawned = std::thread::Builder::new()
            .name("rabby-update-check".into())
            .spawn(move || {
                let _ = std::fs::create_dir_all(&temp_dir);
                let result = update::run_check(
                    &repo,
                    &current,
                    &state_path,
                    &temp_dir,
                    update::now_ms(),
                    force,
                    update::AUTO_CHECK_INTERVAL,
                );
                let _ = tx.send(UpdateEvent::Check(result));
            });
        if spawned.is_err() {
            self.settings_ui.about.rx = None;
            self.settings_ui.about.phase = UpdatePhase::Failed {
                message: t("settings.about.update_failed"),
                retry: FailedRetry::None,
            };
        } else {
            self.start_update_poll(cx);
        }
        cx.notify();
    }

    fn start_update_poll(&mut self, cx: &mut Context<Self>) {
        let generation = {
            let about = &mut self.settings_ui.about;
            about.poll_gen = about.poll_gen.wrapping_add(1);
            about.poll_gen
        };
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let keep = match this.update(cx, |this, cx| {
                    if this.settings_ui.about.poll_gen != generation {
                        return false;
                    }
                    this.poll_update_events(cx)
                }) {
                    Ok(keep) => keep,
                    Err(_) => break,
                };
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// Drain worker events; returns `true` while the current worker channel is
    /// still active (poll loop continues).
    fn poll_update_events(&mut self, cx: &mut Context<Self>) -> bool {
        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.settings_ui.about.rx {
            loop {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let mut terminal = false;
        for event in events {
            if self.handle_update_event(event, cx) {
                terminal = true;
            }
        }
        if disconnected && !terminal && self.settings_ui.about.rx.is_some() {
            self.settings_ui.about.rx = None;
            self.fail_current_update_phase();
        }
        if self.settings_ui.about.rx.is_none() {
            self.settings_ui.about.cancel = None;
        }
        let active = self.settings_ui.about.rx.is_some();
        if !active {
            cx.notify();
        }
        active
    }

    /// Handle channel loss without a final event.
    fn fail_current_update_phase(&mut self) {
        let phase = std::mem::take(&mut self.settings_ui.about.phase);
        self.settings_ui.about.phase = match phase {
            UpdatePhase::Checking => UpdatePhase::Failed {
                message: t("settings.about.update_failed"),
                retry: FailedRetry::None,
            },
            UpdatePhase::Downloading { available, .. }
            | UpdatePhase::Verifying { available, .. } => UpdatePhase::Failed {
                message: t("settings.about.download_failed"),
                retry: FailedRetry::Download(available),
            },
            UpdatePhase::Installing(downloaded) => UpdatePhase::Failed {
                message: t("settings.about.install_failed"),
                retry: FailedRetry::Install(downloaded),
            },
            other => other,
        };
    }

    /// Returns `true` when the event is terminal for the current worker.
    fn handle_update_event(&mut self, event: UpdateEvent, cx: &mut Context<Self>) -> bool {
        match event {
            UpdateEvent::Check(result) => {
                self.settings_ui.about.rx = None;
                self.apply_check_result(result);
                true
            }
            UpdateEvent::Progress { downloaded, total } => {
                if let UpdatePhase::Downloading { progress, .. } =
                    &mut self.settings_ui.about.phase
                {
                    progress.downloaded = downloaded;
                    progress.total = total;
                }
                false
            }
            UpdateEvent::Verifying => {
                let phase = std::mem::take(&mut self.settings_ui.about.phase);
                if let UpdatePhase::Downloading {
                    available, target, ..
                } = phase
                {
                    self.settings_ui.about.phase = UpdatePhase::Verifying { available, target };
                } else {
                    self.settings_ui.about.phase = phase;
                }
                false
            }
            UpdateEvent::Downloaded { artifact } => {
                self.settings_ui.about.rx = None;
                let phase = std::mem::take(&mut self.settings_ui.about.phase);
                match phase {
                    UpdatePhase::Downloading {
                        available, target, ..
                    }
                    | UpdatePhase::Verifying { available, target } => {
                        self.settings_ui.about.phase = UpdatePhase::Downloaded(DownloadedUpdate {
                            available,
                            target,
                            path: artifact.path,
                            expected_sha256: artifact.sha256,
                        });
                    }
                    other => self.settings_ui.about.phase = other,
                }
                true
            }
            UpdateEvent::DownloadFailed(error) => {
                self.settings_ui.about.rx = None;
                let phase = std::mem::take(&mut self.settings_ui.about.phase);
                let available = match phase {
                    UpdatePhase::Downloading { available, .. }
                    | UpdatePhase::Verifying { available, .. } => Some(available),
                    other => {
                        self.settings_ui.about.phase = other;
                        None
                    }
                };
                if let Some(available) = available {
                    if error.is_cancelled() {
                        self.settings_ui.about.phase = UpdatePhase::Available(available);
                    } else {
                        tracing::debug!(error = %error, "update download failed");
                        let key = match error {
                            DownloadError::ChecksumMismatch { .. } => {
                                "settings.about.verify_failed"
                            }
                            DownloadError::ChecksumMissing => {
                                "settings.about.checksum_missing"
                            }
                            _ => "settings.about.download_failed",
                        };
                        self.settings_ui.about.phase = UpdatePhase::Failed {
                            message: t(key),
                            retry: FailedRetry::Download(available),
                        };
                    }
                }
                true
            }
            UpdateEvent::InstallFailed { retry_download } => {
                self.settings_ui.about.rx = None;
                let phase = std::mem::take(&mut self.settings_ui.about.phase);
                if let UpdatePhase::Installing(downloaded) = phase {
                    self.settings_ui.about.phase = if retry_download {
                        UpdatePhase::Failed {
                            message: t("settings.about.verify_failed"),
                            retry: FailedRetry::Download(downloaded.available),
                        }
                    } else {
                        UpdatePhase::Failed {
                            message: t("settings.about.install_failed"),
                            retry: FailedRetry::Install(downloaded),
                        }
                    };
                } else {
                    self.settings_ui.about.phase = phase;
                }
                true
            }
            UpdateEvent::InstallReady => {
                self.settings_ui.about.rx = None;
                self.shutdown_tray();
                cx.quit();
                true
            }
        }
    }

    fn apply_check_result(&mut self, result: CheckResult) {
        self.settings_ui.about.cancel = None;
        self.settings_ui.about.phase = match result {
            CheckResult::UpToDate { .. } => UpdatePhase::UpToDate,
            CheckResult::Available { info, .. } => {
                let layout = update::current_install_layout().ok();
                let portable = layout.as_ref().is_some_and(|layout| layout.portable);
                let target = update::select_download_target(&info, portable);
                UpdatePhase::Available(AvailableUpdate { info, target })
            }
            CheckResult::Failed { message } => {
                tracing::debug!(%message, "update check failed");
                UpdatePhase::Failed {
                    message: t("settings.about.update_failed"),
                    retry: FailedRetry::None,
                }
            }
        };
    }

    /// Download the update currently shown as available (or retry a failed
    /// download). Runs entirely on a background thread.
    pub(super) fn start_download_from_current(&mut self, cx: &mut Context<Self>) {
        let available = match self.settings_ui.about.phase.clone() {
            UpdatePhase::Available(available) => available,
            UpdatePhase::Failed {
                retry: FailedRetry::Download(available),
                ..
            } => available,
            _ => return,
        };
        let target = match &available.target {
            Ok(target) => target.clone(),
            Err(err) => {
                self.settings_ui.about.phase = UpdatePhase::Failed {
                    message: t(err.message_code()),
                    retry: FailedRetry::None,
                };
                cx.notify();
                return;
            }
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.settings_ui.about.rx = Some(rx);
        self.settings_ui.about.cancel = Some(Arc::clone(&cancel));
        self.settings_ui.about.phase = UpdatePhase::Downloading {
            available,
            target: target.clone(),
            progress: DownloadProgress::default(),
        };
        let updates_dir = update::updates_dir();
        let spawned = std::thread::Builder::new()
            .name("rabby-update-download".into())
            .spawn(move || {
                let result = update::download_and_verify(&target, &updates_dir, &cancel, |notice| {
                    let event = match notice {
                        DownloadNotice::Progress { downloaded, total } => {
                            UpdateEvent::Progress { downloaded, total }
                        }
                        DownloadNotice::Verifying => UpdateEvent::Verifying,
                    };
                    let _ = tx.send(event);
                });
                match result {
                    Ok(artifact) => {
                        let _ = tx.send(UpdateEvent::Downloaded { artifact });
                    }
                    Err(error) => {
                        let _ = tx.send(UpdateEvent::DownloadFailed(error));
                    }
                }
            });
        if spawned.is_err() {
            self.settings_ui.about.rx = None;
            self.settings_ui.about.cancel = None;
            self.settings_ui.about.phase = UpdatePhase::Failed {
                message: t("settings.about.download_failed"),
                retry: FailedRetry::None,
            };
        } else {
            self.start_update_poll(cx);
        }
        cx.notify();
    }

    /// Request cancellation of the active download; the worker kills curl and
    /// removes partial files before emitting a cancelled result.
    pub(super) fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.settings_ui.about.cancel {
            cancel.store(true, Ordering::SeqCst);
        }
        cx.notify();
    }

    /// Discard a verified download (removes the cached artifact) and return to
    /// the available state so it can be downloaded again later.
    pub(super) fn discard_downloaded_update(&mut self, cx: &mut Context<Self>) {
        if let UpdatePhase::Downloaded(downloaded) = self.settings_ui.about.phase.clone() {
            let _ = std::fs::remove_file(&downloaded.path);
            self.settings_ui.about.phase = UpdatePhase::Available(downloaded.available);
            cx.notify();
        }
    }

    /// Confirm installation: re-verify the artifact, spawn the detached
    /// PowerShell helper, ask Core to shut down gracefully, then quit the GUI
    /// so the helper can replace files and relaunch.
    pub(super) fn start_install_from_current(&mut self, cx: &mut Context<Self>) {
        let downloaded = match self.settings_ui.about.phase.clone() {
            UpdatePhase::Downloaded(downloaded) => downloaded,
            UpdatePhase::Failed {
                retry: FailedRetry::Install(downloaded),
                ..
            } => downloaded,
            _ => return,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.settings_ui.about.rx = Some(rx);
        self.settings_ui.about.cancel = None;
        self.settings_ui.about.phase = UpdatePhase::Installing(downloaded.clone());
        let socket = self.ipc.socket_name.clone();
        let state_dir = rabby_paths::state_dir();
        let retry_after_spawn_error = downloaded.clone();
        let spawned = std::thread::Builder::new()
            .name("rabby-update-install".into())
            .spawn(move || {
                if let Err(error) =
                    update::verify_sha256_file(&downloaded.path, &downloaded.expected_sha256)
                {
                    tracing::warn!(%error, "update artifact re-verification failed");
                    let _ = std::fs::remove_file(&downloaded.path);
                    let _ = tx.send(UpdateEvent::InstallFailed {
                        retry_download: true,
                    });
                    return;
                }
                let layout = match update::current_install_layout() {
                    Ok(layout) => layout,
                    Err(error) => {
                        tracing::warn!(%error, "cannot resolve install layout for update");
                        let _ = tx.send(UpdateEvent::InstallFailed {
                            retry_download: false,
                        });
                        return;
                    }
                };
                let target_kind = downloaded.target.kind;
                if (target_kind == ArtifactKind::PortableZip) != layout.portable {
                    tracing::warn!(
                        kind = target_kind.as_str(),
                        portable = layout.portable,
                        "update artifact does not match current installation layout"
                    );
                    let _ = tx.send(UpdateEvent::InstallFailed {
                        retry_download: true,
                    });
                    return;
                }
                let request = InstallHelperRequest::new(
                    target_kind,
                    downloaded.path.clone(),
                    downloaded.available.info.version.clone(),
                    layout,
                    &state_dir,
                );
                if let Err(error) = update::spawn_update_helper(&request) {
                    tracing::warn!(%error, "failed to spawn update helper");
                    let _ = tx.send(UpdateEvent::InstallFailed {
                        retry_download: false,
                    });
                    return;
                }
                if let Err(error) = update::shutdown_core_gracefully(&socket) {
                    tracing::warn!(%error, "Core graceful shutdown for update failed");
                    let _ = update::write_abort_file(&request.abort_file);
                    let _ = tx.send(UpdateEvent::InstallFailed {
                        retry_download: false,
                    });
                    return;
                }
                let _ = tx.send(UpdateEvent::InstallReady);
            });
        if spawned.is_err() {
            self.settings_ui.about.rx = None;
            self.settings_ui.about.phase = UpdatePhase::Failed {
                message: t("settings.about.install_failed"),
                retry: FailedRetry::Install(retry_after_spawn_error),
            };
        } else {
            self.start_update_poll(cx);
        }
        cx.notify();
    }

    /// On production GUI startup: clean stale update cache files and report a
    /// failed install recorded by the helper on the previous run.
    pub(super) fn handle_update_startup(&mut self, cx: &mut Context<Self>) {
        update::cleanup_after_startup();
        let state_dir = rabby_paths::state_dir();
        if let Some(result) = update::take_result(&update::result_file_in(&state_dir)) {
            if result.status == "failed" {
                tracing::warn!(
                    version = result.version.as_deref().unwrap_or(""),
                    detail = result.message.as_deref().unwrap_or(""),
                    "previous update installation failed"
                );
                let message = t("settings.about.install_failed");
                self.settings_ui.about.phase = UpdatePhase::Failed {
                    message: message.clone(),
                    retry: FailedRetry::None,
                };
                self.notice_error(message, cx);
            }
        }
    }

    fn render_update_status(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let phase = self.settings_ui.about.phase.clone();
        if matches!(phase, UpdatePhase::Idle) {
            return None;
        }
        let text_desc = |text: String, color: gpui::Rgba| {
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(color)
                .child(SharedString::from(text))
        };
        let mut content = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full();
        let mut action_row: Vec<AnyElement> = Vec::new();
        match phase {
            UpdatePhase::Idle | UpdatePhase::Checking => {
                content = content.child(text_desc(t("settings.about.checking"), p.text_muted));
            }
            UpdatePhase::UpToDate => {
                content = content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXs))
                        .child(ui_icon_inline("check", p, p.success))
                        .child(text_desc(t("settings.about.up_to_date"), p.success)),
                );
            }
            UpdatePhase::Available(available) => {
                let version = available.info.tag.clone();
                content = content.child(text_desc(
                    t_args("settings.about.update_available", &[("version", version)]),
                    p.accent,
                ));
                match &available.target {
                    Ok(_) => {
                        action_row.push(secondary_button(
                            p,
                            "settings-about-open-release",
                            t("settings.about.open_release"),
                            Some("external-link"),
                            cx,
                            {
                                let url = available.info.html_url.clone();
                                move |this, _window, cx| {
                                    let url = url.clone();
                                    this.open_external_url(&url, cx);
                                }
                            },
                        ));
                        action_row.push(primary_button(
                            p,
                            "settings-about-download-update",
                            t("settings.about.download_update"),
                            None,
                            true,
                            cx,
                            |this, _window, cx| this.start_download_from_current(cx),
                        ));
                    }
                    Err(error) => {
                        content = content.child(text_desc(t(error.message_code()), p.warning));
                        action_row.push(secondary_button(
                            p,
                            "settings-about-open-release",
                            t("settings.about.open_release"),
                            Some("external-link"),
                            cx,
                            {
                                let url = available.info.html_url.clone();
                                move |this, _window, cx| {
                                    let url = url.clone();
                                    this.open_external_url(&url, cx);
                                }
                            },
                        ));
                    }
                }
            }
            UpdatePhase::Downloading {
                available,
                progress,
                ..
            } => {
                let percent = format!("{}%", progress.percent());
                content = content.child(text_desc(
                    t_args(
                        "settings.about.downloading",
                        &[
                            ("version", available.info.tag.clone()),
                            ("percent", percent),
                        ],
                    ),
                    p.text_secondary,
                ));
                content = content.child(progress_bar(
                    p,
                    "settings-about-progress",
                    progress.fraction(),
                ));
                action_row.push(secondary_button(
                    p,
                    "settings-about-cancel-download",
                    t("common.cancel"),
                    None,
                    cx,
                    |this, _window, cx| this.cancel_update_download(cx),
                ));
            }
            UpdatePhase::Verifying { .. } => {
                content = content.child(text_desc(t("settings.about.verifying"), p.text_secondary));
                content = content.child(progress_bar(p, "settings-about-progress", 1.0));
            }
            UpdatePhase::Downloaded(downloaded) => {
                content = content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXs))
                        .child(ui_icon_inline("check", p, p.success))
                        .child(text_desc(
                            t_args(
                                "settings.about.downloaded",
                                &[("version", downloaded.available.info.tag.clone())],
                            ),
                            p.success,
                        )),
                );
                action_row.push(primary_button(
                    p,
                    "settings-about-install-update",
                    t("settings.about.install_restart"),
                    None,
                    true,
                    cx,
                    |this, _window, cx| this.start_install_from_current(cx),
                ));
                action_row.push(secondary_button(
                    p,
                    "settings-about-discard-update",
                    t("common.cancel"),
                    None,
                    cx,
                    |this, _window, cx| this.discard_downloaded_update(cx),
                ));
            }
            UpdatePhase::Installing(_) => {
                content = content.child(text_desc(t("settings.about.installing"), p.accent));
            }
            UpdatePhase::Failed { message, retry } => {
                content = content.child(text_desc(message, p.danger));
                match retry {
                    FailedRetry::Download(_) => {
                        action_row.push(primary_button(
                            p,
                            "settings-about-retry-download",
                            t("settings.about.retry_download"),
                            None,
                            true,
                            cx,
                            |this, _window, cx| this.start_download_from_current(cx),
                        ));
                    }
                    FailedRetry::Install(_) => {
                        action_row.push(primary_button(
                            p,
                            "settings-about-retry-install",
                            t("settings.about.retry_install"),
                            None,
                            true,
                            cx,
                            |this, _window, cx| this.start_install_from_current(cx),
                        ));
                    }
                    FailedRetry::None => {}
                }
            }
        }
        if !action_row.is_empty() {
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .children(action_row),
            );
        }
        Some(
            div()
                .id("settings-about-update-status")
                .w_full()
                .py(p.metric_rem(MetricsKey::RowPaddingY))
                .child(content)
                .into_any_element(),
        )
    }

    pub(super) fn render_settings_about(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let logging = self.settings_ui.config_panels.logging.clone();
        let auto_update = self.settings.auto_update;
        let checking_or_busy = self.settings_ui.about.phase.is_busy();
        let update_status = self.render_update_status(p, cx);
        let log_dir = rabby_logging::resolve_app_dir(&rabby_logging::LoggingConfig::default());
        let log_dir_text = log_dir.to_string_lossy().to_string();
        let version = current_version();
        let repo_url = env!("CARGO_PKG_REPOSITORY");
        let issues_url = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");
        let releases_url = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");

        // ---- hero / update card ------------------------------------------
        let check_button = primary_button(
            p,
            "settings-about-check-update",
            t("settings.about.check_update"),
            Some("refresh"),
            !checking_or_busy,
            cx,
            |this, _window, cx| this.start_update_check(cx),
        );
        let hero_row = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceMd))
            .w_full()
            .py(p.metric_rem(MetricsKey::RowPaddingY))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(p.metric_rem(MetricsKey::IconButtonSizeLarge))
                    .h(p.metric_rem(MetricsKey::IconButtonSizeLarge))
                    .rounded(p.metric_rem(MetricsKey::RadiusLg))
                    .bg(p.accent)
                    .flex_shrink_0()
                    .child(ui_icon_nav("terminal", p, p.text_inverse)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(p.metric_rem(MetricsKey::SpaceXxs))
                    .gap(p.metric_rem(MetricsKey::SpaceXxs))
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextHeading))
                            .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(rabby_brand::DISPLAY_NAME)),
                    )
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t_args(
                                "settings.about.version_value",
                                &[("version", version.to_string())],
                            ))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .flex_shrink_0()
                    .child(check_button),
            );
        let auto_update_row = FormRow::new(t("settings.about.auto_update"))
            .description(t("settings.about.auto_update_desc"))
            .control(toggle_switch(
                "settings-about-auto-update",
                p,
                auto_update,
                cx,
                |this, cx| this.toggle_auto_update(cx),
            ))
            .render(p);
        let mut hero_rows = vec![hero_row.into_any_element()];
        if let Some(status) = update_status {
            hero_rows.push(status);
        }
        hero_rows.push(auto_update_row);
        let hero_card = section_card(p, None, hero_rows);

        // ---- diagnostic logs ---------------------------------------------
        let app_enabled = logging.app_enabled;
        let log_enabled_toggle = toggle_switch(
            "settings-about-app-log-enabled",
            p,
            app_enabled,
            cx,
            |this, cx| {
                this.settings_ui.config_panels.logging.app_enabled =
                    !this.settings_ui.config_panels.logging.app_enabled;
                this.commit_logging(cx);
            },
        );
        let level_kind = PanelDropdown::LogLevel;
        let level_control = self.panel_select(
            p,
            "about-log-level",
            t_o(&logging.level),
            level_kind.clone(),
            self.settings_ui
                .config_panels
                .dropdown
                .as_ref()
                .is_some_and(|open| open == &level_kind),
            cx,
        );
        let log_path_control = OpenFolderField::new(
            "settings-about-open-log-folder",
            &log_dir_text,
            "",
            t("settings.about.open_log_folder"),
        )
        .render(p, cx, {
            let dir = log_dir.clone();
            move |this, cx| {
                this.open_app_logs_folder(dir.clone(), cx);
            }
        });
        let diag_rows = vec![
            FormRow::new(t("settings.about.diagnostic_log"))
                .control(log_enabled_toggle)
                .render(p),
            FormRow::new(t("settings.logging.level"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(level_control)
                .render(p),
            FormRow::new(t("settings.about.log_path"))
                .width(p.metric(MetricsKey::ControlWidthWide))
                .control(log_path_control)
                .render(p),
        ];
        let diag_card = section_card(
            p,
            Some(&t("settings.about.diagnostic_section")),
            diag_rows,
        );

        // ---- links --------------------------------------------------------
        let github = link_card(
            p,
            "settings-about-github",
            "github",
            t("settings.about.github"),
            repo_url.to_string(),
            cx,
            |this, cx| this.open_external_url(repo_url, cx),
        );
        let issues = link_card(
            p,
            "settings-about-issues",
            "bug",
            t("settings.about.issues"),
            t("settings.about.issues_desc"),
            cx,
            |this, cx| this.open_external_url(issues_url, cx),
        );
        let releases = link_card(
            p,
            "settings-about-releases",
            "book",
            t("settings.about.releases"),
            releases_url.to_string(),
            cx,
            |this, cx| this.open_external_url(releases_url, cx),
        );
        let project_card = section_card(
            p,
            Some(&t("settings.about.project_section")),
            vec![github, issues, releases],
        );
        let config_folder = FormRow::new(t("settings.about.open_config_folder"))
            .description(t("settings.about.open_config_folder_desc"))
            .width(p.metric(MetricsKey::ControlWidthWide))
            .control(
                OpenFolderField::new(
                    "settings-about-config-folder",
                    rabby_paths::profiles_dir().to_string_lossy().to_string(),
                    "",
                    t("settings.about.open_config_folder"),
                )
                .render(p, cx, |this, cx| this.open_profiles_folder(cx)),
            )
            .render(p);
        let local_card = section_card(
            p,
            Some(&t("settings.about.local_section")),
            vec![config_folder],
        );

        div()
            .flex()
            .flex_col()
            .w_full()
            .child(hero_card)
            .child(diag_card)
            .child(project_card)
            .child(local_card)
            .into_any_element()
    }

    /// Entering the General → About & Help tab: trigger a throttled automatic
    /// check when enabled and still idle, and keep diagnostic log state synced.
    pub(super) fn sync_about_tab_on_enter(&mut self, cx: &mut Context<Self>) {
        if self.settings.auto_update
            && matches!(self.settings_ui.about.phase, UpdatePhase::Idle)
            && self.settings_ui.about.rx.is_none()
        {
            self.start_update_check_inner(cx, false);
        }
    }
}
