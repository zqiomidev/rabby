//! About & Help settings page: version, update check, diagnostic app-log
//! controls (fixed 5 × 1 MiB rotation), GitHub links and local config folder.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use dotterm_theme::MetricsKey;
use gpui::{
    div, AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled as _,
};

use super::config_panels::{t_o, PanelDropdown};
use super::icons::{ui_icon_inline, ui_icon_nav};
use super::settings_widgets::{
    icon_button, link_card, primary_button, readonly_field, secondary_button, section_card,
    toggle_switch, FormRow, IconButtonOptions, PageShell,
};
use super::util::Palette;
use super::GuiApp;
use crate::i18n::{t, t_args};
use crate::settings_config::PatchValue;

/// Result of a background GitHub Releases check.
#[derive(Debug, Clone)]
pub(super) enum UpdateStatus {
    UpToDate { latest: String },
    Available { latest: String, url: String },
    Failed { message: String },
}

/// State for the About page (background update check).
#[derive(Default)]
pub(super) struct AboutUi {
    pub checking: bool,
    pub status: Option<UpdateStatus>,
    pub rx: Option<Receiver<UpdateStatus>>,
}

fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn repo_slug() -> String {
    let repo = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    let mut parts: Vec<&str> = repo.rsplit('/').take(2).collect();
    parts.reverse();
    parts.join("/")
}

fn version_parts(raw: &str) -> (u64, u64, u64) {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split(['-', '+']).next().unwrap_or(cleaned);
    let mut nums = core.split('.').map(|part| part.parse::<u64>().unwrap_or(0));
    (
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
    )
}

fn fetch_latest_release() -> UpdateStatus {
    let api = format!(
        "https://api.github.com/repos/{}/releases/latest",
        repo_slug()
    );
    let candidates: &[&str] = if cfg!(target_os = "windows") {
        &["curl.exe", "curl"]
    } else {
        &["curl"]
    };
    let mut last_error = String::new();
    for program in candidates {
        let output = std::process::Command::new(program)
            .args([
                "-fsSL",
                "--max-time",
                "8",
                "-H",
                "User-Agent: dotterm",
                "-H",
                "Accept: application/vnd.github+json",
                &api,
            ])
            .output();
        match output {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                    return UpdateStatus::Failed {
                        message: t("settings.about.update_failed"),
                    };
                };
                let Some(tag) = value.get("tag_name").and_then(|v| v.as_str()) else {
                    return UpdateStatus::Failed {
                        message: t("settings.about.update_failed"),
                    };
                };
                let url = value
                    .get("html_url")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{}/releases/latest", env!("CARGO_PKG_REPOSITORY").trim_end_matches('/')));
                if version_parts(tag) > version_parts(current_version()) {
                    return UpdateStatus::Available {
                        latest: tag.to_string(),
                        url,
                    };
                }
                return UpdateStatus::UpToDate {
                    latest: tag.to_string(),
                };
            }
            Ok(output) => {
                last_error = format!("exit {}", output.status.code().unwrap_or(-1));
            }
            Err(error) => {
                last_error = error.to_string();
            }
        }
    }
    let _ = last_error;
    UpdateStatus::Failed {
        message: t("settings.about.update_failed"),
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
        cx.notify();
    }

    pub(super) fn start_update_check(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.about.checking {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.settings_ui.about.checking = true;
        self.settings_ui.about.status = None;
        self.settings_ui.about.rx = Some(rx);
        std::thread::Builder::new()
            .name("dotterm-update-check".into())
            .spawn(move || {
                let _ = tx.send(fetch_latest_release());
            })
            .ok();
        self.poll_update_check(cx);
        cx.notify();
    }

    pub(super) fn poll_update_check(&mut self, cx: &mut Context<Self>) {
        let mut done: Option<UpdateStatus> = None;
        if let Some(rx) = &self.settings_ui.about.rx {
            match rx.try_recv() {
                Ok(status) => done = Some(status),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    done = Some(UpdateStatus::Failed {
                        message: t("settings.about.update_failed"),
                    });
                }
            }
        }
        if let Some(status) = done {
            self.settings_ui.about.rx = None;
            self.settings_ui.about.checking = false;
            self.settings_ui.about.status = Some(status);
            cx.notify();
            return;
        }
        if self.settings_ui.about.checking {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(180)).await;
                let _ = this.update(cx, |this, cx| this.poll_update_check(cx));
            })
            .detach();
        }
    }

    pub(super) fn render_settings_about(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let logging = self.settings_ui.config_panels.logging.clone();
        let auto_update = self.settings.auto_update;
        let checking = self.settings_ui.about.checking;
        let update_status = self.settings_ui.about.status.clone();
        let log_dir = dotterm_logging::resolve_app_dir(&dotterm_logging::LoggingConfig::default());
        let log_dir_text = log_dir.to_string_lossy().to_string();
        let version = current_version();
        let repo_url = env!("CARGO_PKG_REPOSITORY");
        let issues_url = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");
        let releases_url = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");

        // ---- hero / update card ------------------------------------------
        let mut checks: Vec<AnyElement> = Vec::new();
        if checking {
            checks.push(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("settings.about.checking")))
                    .into_any_element(),
            );
        } else if let Some(status) = &update_status {
            match status {
                UpdateStatus::UpToDate { .. } => checks.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceXs))
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.success)
                        .child(ui_icon_inline("check", p, p.success))
                        .child(SharedString::from(t("settings.about.up_to_date")))
                        .into_any_element(),
                ),
                UpdateStatus::Available { latest, url } => {
                    checks.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .child(
                                div()
                                    .text_size(p.text_metric(MetricsKey::TextDesc))
                                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                                    .text_color(p.accent)
                                    .child(SharedString::from(t_args(
                                        "settings.about.update_available",
                                        &[("version", latest.clone())],
                                    ))),
                            )
                            .child(secondary_button(
                                p,
                                "settings-about-open-release",
                                t("settings.about.open_release"),
                                Some("external-link"),
                                cx,
                                {
                                    let url = url.clone();
                                    move |this, _window, cx| {
                                        let url = url.clone();
                                        this.open_external_url(&url, cx);
                                    }
                                },
                            ))
                            .into_any_element(),
                    );
                }
                UpdateStatus::Failed { message } => checks.push(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.danger)
                        .child(SharedString::from(message.clone()))
                        .into_any_element(),
                ),
            }
        }
        let check_button = primary_button(
            p,
            "settings-about-check-update",
            t("settings.about.check_update"),
            Some("refresh"),
            !checking,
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
                            .child(SharedString::from("Dotterm")),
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
                    .child(check_button)
                    .children(checks),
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
        let hero_card = section_card(p, None, vec![hero_row.into_any_element(), auto_update_row]);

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
        let copy_path = icon_button(
            p,
            "settings-about-copy-log-path",
            "copy",
            IconButtonOptions {
                outlined: true,
                tooltip: Some(t("settings.about.copy_log_path")),
                aria_label: Some(t("settings.about.copy_log_path")),
                ..Default::default()
            },
            cx,
            {
                let text = log_dir_text.clone();
                move |this, _window, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                    this.notice_success(t("settings.about.log_path_copied"), cx);
                }
            },
        );
        let open_folder = secondary_button(
            p,
            "settings-about-open-log-folder",
            t("settings.about.open_log_folder"),
            Some("folder"),
            cx,
            {
                let dir = log_dir.clone();
                move |this, _window, cx| {
                    this.open_app_logs_folder(dir.clone(), cx);
                }
            },
        );
        let log_path_control = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(p.metric_rem(MetricsKey::SpaceXxs))
                    .child(readonly_field(
                        p,
                        &log_dir_text,
                        "",
                        None,
                        0.0,
                        false,
                        true,
                    )),
            )
            .child(copy_path)
            .child(open_folder)
            .into_any_element();
        let diag_rows = vec![
            FormRow::new(t("settings.about.diagnostic_log"))
                .control(log_enabled_toggle)
                .render(p),
            FormRow::new(t("settings.logging.level"))
                .width(p.metric(MetricsKey::SelectWidth))
                .control(level_control)
                .render(p),
            FormRow::new(t("settings.about.log_path"))
                .description(t("settings.about.log_path_desc"))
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
        let config_folder = link_card(
            p,
            "settings-about-config-folder",
            "folder",
            t("settings.about.open_config_folder"),
            t("settings.about.open_config_folder_desc"),
            cx,
            |this, cx| this.open_profiles_folder(cx),
        );
        let local_card = section_card(
            p,
            Some(&t("settings.about.local_section")),
            vec![config_folder],
        );

        PageShell::new(t("settings.nav.about"))
            .child(hero_card)
            .child(diag_card)
            .child(project_card)
            .child(local_card)
            .render(p)
    }
}
