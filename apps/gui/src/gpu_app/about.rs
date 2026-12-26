//! About & Help settings page: version, update check, diagnostic app-log
//! controls (fixed 5 × 1 MiB rotation), GitHub links and local config folder.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    div, px, AnyElement, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _,
};

use super::config_panels::{panel_card, panel_card_form_row, panel_section_header};
use super::icons::icon;
use super::settings_widgets::{
    icon_button, primary_button, secondary_button, segmented_control, toggle_switch,
    IconButtonOptions,
};
use super::util::{mono_font, Palette, RADIUS_LG, RADIUS_MD, RADIUS_SM};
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
                    .text_size(gpui::rems(1.0))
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
                        .gap(gpui::rems(5.0 / 13.0))
                        .text_size(gpui::rems(1.0))
                        .text_color(p.success)
                        .child(icon("check", 13.0, p.success))
                        .child(SharedString::from(t("settings.about.up_to_date")))
                        .into_any_element(),
                ),
                UpdateStatus::Available { latest, url } => {
                    checks.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(gpui::rems(8.0 / 13.0))
                            .child(
                                div()
                                    .text_size(gpui::rems(1.0))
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
                        .text_size(gpui::rems(1.0))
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
        let hero = div()
            .flex()
            .flex_col()
            .w_full()
            .rounded(gpui::rems(RADIUS_LG / 13.0))
            .bg(p.bg_surface)
            .border_1()
            .border_color(p.border_subtle)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(gpui::rems(14.0 / 13.0))
                    .w_full()
                    .px(gpui::rems(18.0 / 13.0))
                    .py(gpui::rems(16.0 / 13.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(gpui::rems(52.0 / 13.0))
                            .h(gpui::rems(52.0 / 13.0))
                            .rounded(gpui::rems(RADIUS_LG / 13.0))
                            .bg(p.accent)
                            .flex_shrink_0()
                            .child(icon("terminal", 26.0, p.text_inverse)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(gpui::rems(1.0 / 13.0))
                            .child(
                                div()
                                    .text_size(gpui::rems(20.0 / 13.0))
                                    .line_height(gpui::rems(26.0 / 13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(SharedString::from("Dotterm")),
                            )
                            .child(
                                div()
                                    .text_size(gpui::rems(1.0))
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
                            .gap(gpui::rems(5.0 / 13.0))
                            .flex_shrink_0()
                            .child(check_button)
                            .children(checks),
                    ),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(p.border_subtle)
                    .w_full()
                    .child(panel_card_form_row(
                        p,
                        true,
                        t("settings.about.auto_update"),
                        Some(t("settings.about.auto_update_desc")),
                        toggle_switch(
                            "settings-about-auto-update",
                            p,
                            auto_update,
                            cx,
                            |this, cx| this.toggle_auto_update(cx),
                        ),
                    )),
            );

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
        let levels = ["trace", "debug", "info", "warn", "error"];
        let level_control = segmented_control(
            p,
            "about-log-level",
            levels
                .iter()
                .map(|level| (level.to_ascii_lowercase(), *level == logging.level.as_str()))
                .collect(),
            cx,
            |this, idx, cx| {
                const V: [&str; 5] = ["trace", "debug", "info", "warn", "error"];
                this.settings_ui.config_panels.logging.level = V[idx].into();
                this.commit_logging(cx);
            },
        );
        let mut diag_card = panel_card(p);
        diag_card = diag_card
            .child(panel_card_form_row(
                p,
                true,
                t("settings.about.diagnostic_log"),
                None,
                log_enabled_toggle,
            ))
            .child(panel_card_form_row(
                p,
                false,
                t("settings.logging.level"),
                None,
                level_control,
            ));
        let copy_path = icon_button(
            p,
            "settings-about-copy-log-path",
            "copy",
            IconButtonOptions {
                width: 34.0,
                height: 34.0,
                icon_size: 15.0,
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
        diag_card = diag_card.child(
            div()
                .flex()
                .flex_col()
                .gap(gpui::rems(8.0 / 13.0))
                .w_full()
                .px(gpui::rems(14.0 / 13.0))
                .py(gpui::rems(12.0 / 13.0))
                .border_t_1()
                .border_color(p.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(gpui::rems(2.0 / 13.0))
                        .child(
                            div()
                                .text_size(gpui::rems(14.0 / 13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("settings.about.log_path"))),
                        )
                        .child(
                            div()
                                .text_size(gpui::rems(1.0))
                                .text_color(p.text_muted)
                                .child(SharedString::from(t("settings.about.log_path_desc"))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(gpui::rems(8.0 / 13.0))
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .flex_1()
                                .min_w(px(0.))
                                .h(gpui::rems(34.0 / 13.0))
                                .px(gpui::rems(10.0 / 13.0))
                                .rounded(gpui::rems(RADIUS_SM / 13.0))
                                .bg(p.bg_canvas)
                                .border_1()
                                .border_color(p.border_default)
                                .font_family(mono_font())
                                .text_size(gpui::rems(12.0 / 13.0))
                                .text_color(p.text_secondary)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(log_dir_text)),
                        )
                        .child(copy_path)
                        .child(open_folder),
                ),
        );

        // ---- links --------------------------------------------------------
        let link_row = |p: &Palette,
                        id: &'static str,
                        icon_name: &'static str,
                        title: String,
                        desc: String,
                        trail: &'static str,
                        cx: &mut Context<Self>,
                        on_click: Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>) + 'static>| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(title.clone())
                .flex()
                .items_center()
                .gap(gpui::rems(10.0 / 13.0))
                .w_full()
                .min_h(gpui::rems(48.0 / 13.0))
                .px(gpui::rems(14.0 / 13.0))
                .border_t_1()
                .border_color(p.border_subtle)
                .cursor_pointer()
                .hover(|style| style.bg(p.bg_hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    on_click(this, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(gpui::rems(30.0 / 13.0))
                        .h(gpui::rems(30.0 / 13.0))
                        .rounded(gpui::rems(RADIUS_MD / 13.0))
                        .bg(p.bg_active)
                        .flex_shrink_0()
                        .child(icon(icon_name, 15.0, p.text_secondary)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(gpui::rems(1.0 / 13.0))
                        .child(
                            div()
                                .text_size(gpui::rems(1.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .text_size(gpui::rems(1.0))
                                .text_color(p.text_muted)
                                .child(SharedString::from(desc)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(gpui::rems(26.0 / 13.0))
                        .flex_shrink_0()
                        .child(icon(trail, 14.0, p.text_muted)),
                )
                .into_any_element()
        };

        let mut project_card = panel_card(p);
        project_card = project_card
            .child(link_row(
                p,
                "settings-about-github",
                "github",
                t("settings.about.github"),
                repo_url.to_string(),
                "external-link",
                cx,
                Box::new(|this, cx| this.open_external_url(repo_url, cx)),
            ))
            .child(link_row(
                p,
                "settings-about-issues",
                "bug",
                t("settings.about.issues"),
                t("settings.about.issues_desc"),
                "external-link",
                cx,
                Box::new(|this, cx| this.open_external_url(issues_url, cx)),
            ))
            .child(link_row(
                p,
                "settings-about-releases",
                "book",
                t("settings.about.releases"),
                releases_url.to_string(),
                "external-link",
                cx,
                Box::new(|this, cx| this.open_external_url(releases_url, cx)),
            ));
        let mut local_card = panel_card(p);
        local_card = local_card.child(link_row(
            p,
            "settings-about-config-folder",
            "folder",
            t("settings.about.open_config_folder"),
            t("settings.about.open_config_folder_desc"),
            "chevron-down",
            cx,
            Box::new(|this, cx| this.open_profiles_folder(cx)),
        ));

        let mut column = div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                div()
                    .mb(gpui::rems(12.0 / 13.0))
                    .text_size(gpui::rems(24.0 / 13.0))
                    .line_height(gpui::rems(30.0 / 13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(t("settings.nav.about"))),
            )
            .child(hero)
            .child(panel_section_header(
                p,
                t("settings.about.diagnostic_section"),
                None,
                false,
            ))
            .child(diag_card)
            .child(panel_section_header(
                p,
                t("settings.about.project_section"),
                None,
                false,
            ))
            .child(project_card)
            .child(panel_section_header(
                p,
                t("settings.about.local_section"),
                None,
                false,
            ))
            .child(local_card);
        let _ = &mut column;
        column.into_any_element()
    }
}
