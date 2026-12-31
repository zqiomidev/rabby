//! Config panels — logging.

use super::*;

impl GuiApp {
    pub(in crate::gpu_app) fn render_config_logging(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let form = self.settings_ui.config_panels.logging.clone();
        let err_map = logging_field_errors(&form);
        let active_tab = self.settings_ui.config_panels.log_tab;
        let open_kind = self.settings_ui.config_panels.dropdown.clone();
        let binding_collapsed = self.settings_ui.config_panels.binding_collapsed.clone();
        let field_err = |key: &str| err_map.get(key).cloned();
        let numeric_width = p.metric(MetricsKey::ControlWidthNumeric);
        let select_width = p.metric(MetricsKey::SelectWidth);
        let enabled = form.sessions_feature_enabled;
        let master_card = feature_master_switch(
            p,
            "settings-logging-enabled",
            t("settings.logging.feature_enabled"),
            t("settings.logging.feature_enabled_desc"),
            enabled,
            Vec::new(),
            cx,
            |this, cx| this.toggle_logging_enabled(cx),
        );
        if !enabled {
            // Master switch off: show only the switch card (sub-config and
            // session-binding settings stay persisted and return on re-enable).
            return PageShell::new(t("settings.nav.logging"))
                .description(t("settings.logging.description"))
                .child(master_card)
                .render(p);
        }

        let tabs = panel_tabs(
            p,
            "log",
            active_tab.id(),
            LogTab::ALL
                .iter()
                .map(|tab| {
                    (
                        tab.id(),
                        t(tab.title_key()),
                        Box::new(move |this: &mut GuiApp, cx: &mut Context<GuiApp>| {
                            this.set_log_tab(*tab, cx);
                        }) as Box<dyn Fn(&mut GuiApp, &mut Context<GuiApp>)>,
                    )
                })
                .collect(),
            cx,
        );

        let mut body: Vec<AnyElement> = Vec::new();
        match active_tab {
            LogTab::Record => {
                let is_raw = form.sessions_format == "raw";
                let mut defaults_rows = vec![
                    FormRow::new(t("settings.logging.default_enabled"))
                        .description(t("settings.logging.default_enabled_desc"))
                        .control(toggle_switch(
                            "log-sess-enabled",
                            p,
                            form.sessions_enabled,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.sessions_enabled =
                                    !form.sessions_enabled;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                    FormRow::new(t("settings.logging.format"))
                        .width(select_width)
                        .control({
                            let kind = PanelDropdown::LogFormat;
                            self.panel_select(
                                p,
                                "log-sess-format",
                                t_o(&form.sessions_format),
                                kind.clone(),
                                open_kind.as_ref() == Some(&kind),
                                cx,
                            )
                        })
                        .render(p),
                    FormRow::new(t("settings.logging.timezone"))
                        .width(select_width)
                        .control({
                            let kind = PanelDropdown::LogTimezone;
                            self.panel_select(
                                p,
                                "log-tz",
                                t_o(&form.timezone),
                                kind.clone(),
                                open_kind.as_ref() == Some(&kind),
                                cx,
                            )
                        })
                        .render(p),
                ];
                // Raw keeps exact terminal bytes; timestamp controls only
                // apply to text/jsonl (hidden for raw so no dead control).
                if !is_raw {
                    defaults_rows.push(
                        FormRow::new(t("settings.logging.timestamps"))
                            .control(toggle_switch(
                                "log-sess-timestamps",
                                p,
                                form.sessions_timestamps,
                                cx,
                                move |this, cx| {
                                    this.settings_ui.config_panels.logging.sessions_timestamps =
                                        !form.sessions_timestamps;
                                    this.commit_logging(cx);
                                },
                            ))
                            .render(p),
                    );
                    if form.sessions_timestamps {
                        let ts_err = field_err("sessions_timestamp_template");
                        let ts_input = self.config_input(
                            "log-sess-ts-template",
                            &form.sessions_timestamp_template,
                            false,
                            window,
                            cx,
                        );
                        let ts_box = input_box(
                            p,
                            Some(ts_input),
                            p.metric(MetricsKey::ControlWidth),
                            ts_err.is_some(),
                        );
                        defaults_rows.push(
                            FormRow::new(t("settings.logging.timestamp_template"))
                                .description(t("settings.logging.timestamp_template_desc"))
                                .width(p.metric(MetricsKey::ControlWidth))
                                .control(ts_box)
                                .errors(
                                    ts_err
                                        .map(|msg| vec![(msg, true)])
                                        .unwrap_or_default(),
                                )
                                .render(p),
                        );
                    }
                }
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.defaults")),
                    defaults_rows,
                ));

                let mut content_rows = vec![FormRow::new(t("settings.logging.scope"))
                    .description(t("settings.logging.scope_desc"))
                    .width(select_width)
                    .control({
                        let kind = PanelDropdown::LogScope;
                        self.panel_select(
                            p,
                            "log-sess-scope",
                            t_o(&form.sessions_scope),
                            kind.clone(),
                            open_kind.as_ref() == Some(&kind),
                            cx,
                        )
                    })
                    .errors(
                        field_err("sessions_scope")
                            .map(|msg| vec![(msg, true)])
                            .unwrap_or_default(),
                    )
                    .render(p)];
                if !is_raw {
                    content_rows.push(
                        FormRow::new(t("settings.logging.skip_empty_lines"))
                            .description(t("settings.logging.skip_empty_lines_desc"))
                            .control(toggle_switch(
                                "log-sess-skip-empty",
                                p,
                                form.sessions_skip_empty_lines,
                                cx,
                                move |this, cx| {
                                    this.settings_ui
                                        .config_panels
                                        .logging
                                        .sessions_skip_empty_lines =
                                        !form.sessions_skip_empty_lines;
                                    this.commit_logging(cx);
                                },
                            ))
                            .render(p),
                    );
                    content_rows.push(
                        FormRow::new(t("settings.logging.strip_ansi"))
                            .description(t("settings.logging.strip_ansi_desc"))
                            .width(select_width)
                            .control({
                                let kind = PanelDropdown::LogStripAnsi;
                                self.panel_select(
                                    p,
                                    "log-sess-strip-ansi",
                                    if form.sessions_strip_ansi {
                                        t("settings.logging.opt.ansi_strip")
                                    } else {
                                        t("settings.logging.opt.ansi_keep")
                                    },
                                    kind.clone(),
                                    open_kind.as_ref() == Some(&kind),
                                    cx,
                                )
                            })
                            .render(p),
                    );
                }
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.content")),
                    content_rows,
                ));
                let default_dir = rabby_logging::default_log_root()
                    .join("sessions")
                    .to_string_lossy()
                    .to_string();
                let dir_value = form.sessions_dir.trim().to_string();
                let dir_error = field_err("dir");
                let dir_invalid = dir_error.is_some();
                let dir_control = OpenFolderField::new(
                    "log-sess-dir-choose",
                    &dir_value,
                    &default_dir,
                    t("settings.logging.dir_choose"),
                )
                .action(OpenFolderAction::Choose)
                .extra_action(
                    "log-sess-dir-open",
                    OpenFolderAction::Open,
                    t("settings.logging.dir_open"),
                    |this, cx| this.open_logging_dir(cx),
                )
                .invalid(dir_invalid)
                .render(p, cx, |this, cx| this.choose_logging_dir(cx));
                let filename_error = field_err("sessions_filename_template");
                let filename_input = self.config_input(
                    "log-sess-filename",
                    &form.sessions_filename_template,
                    false,
                    window,
                    cx,
                );
                let filename_box = input_box(
                    p,
                    Some(filename_input),
                    p.metric(MetricsKey::ControlWidth),
                    filename_error.is_some(),
                );
                let storage_rows = vec![
                    FormRow::new(t("settings.logging.dir"))
                        .description(t("settings.logging.dir_desc"))
                        .width(p.metric(MetricsKey::ControlWidth))
                        .control(dir_control)
                        .errors(dir_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.filename_template"))
                        .description(t("settings.logging.filename_template_desc"))
                        .width(p.metric(MetricsKey::ControlWidth))
                        .control(filename_box)
                        .errors(
                            filename_error
                                .map(|msg| vec![(msg, true)])
                                .unwrap_or_default(),
                        )
                        .render(p),
                    FormRow::new(t("settings.logging.group_dirs"))
                        .description(t("settings.logging.group_dirs_desc"))
                        .control(toggle_switch(
                            "log-sess-group-dirs",
                            p,
                            form.sessions_group_dirs,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.sessions_group_dirs =
                                    !form.sessions_group_dirs;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                ];
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.storage")),
                    storage_rows,
                ));

                let size_error = field_err("sessions_max_size_mb");
                let files_error = field_err("sessions_max_files");
                let age_error = field_err("sessions_max_age_days");
                let duration_error = field_err("sessions_max_duration_hours");
                let lines_error = field_err("sessions_max_lines");
                let size_input = {
                    let e = self.config_input(
                        "log-sess-size",
                        &form.sessions_max_size_mb,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, size_error.is_some())
                };
                let files_input = {
                    let e = self.config_input(
                        "log-sess-files",
                        &form.sessions_max_files,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, files_error.is_some())
                };
                let age_input = {
                    let e = self.config_input(
                        "log-sess-age",
                        &form.sessions_max_age_days,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, age_error.is_some())
                };
                let duration_input = {
                    let e = self.config_input(
                        "log-sess-duration",
                        &form.sessions_max_duration_hours,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, duration_error.is_some())
                };
                let lines_input = {
                    let e = self.config_input(
                        "log-sess-lines",
                        &form.sessions_max_lines,
                        false,
                        window,
                        cx,
                    );
                    input_box(p, Some(e), numeric_width, lines_error.is_some())
                };
                let rotation_rows = vec![
                    FormRow::new(t("settings.logging.rotation_schedule"))
                        .width(select_width)
                        .control({
                            let kind = PanelDropdown::LogSchedule;
                            self.panel_select(
                                p,
                                "log-sess-sched",
                                t_o(&form.sessions_schedule),
                                kind.clone(),
                                open_kind.as_ref() == Some(&kind),
                                cx,
                            )
                        })
                        .render(p),
                    FormRow::new(t("settings.logging.max_size_mb"))
                        .width(numeric_width)
                        .control(size_input)
                        .errors(size_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.max_files"))
                        .width(numeric_width)
                        .control(files_input)
                        .errors(files_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.max_age_days"))
                        .description(t("settings.logging.max_age_desc"))
                        .width(numeric_width)
                        .control(age_input)
                        .errors(age_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.max_duration_hours"))
                        .description(t("settings.logging.max_duration_desc"))
                        .width(numeric_width)
                        .control(duration_input)
                        .errors(
                            duration_error
                                .map(|msg| vec![(msg, true)])
                                .unwrap_or_default(),
                        )
                        .render(p),
                    FormRow::new(t("settings.logging.max_lines"))
                        .description(t("settings.logging.max_lines_desc"))
                        .width(numeric_width)
                        .control(lines_input)
                        .errors(lines_error.map(|msg| vec![(msg, true)]).unwrap_or_default())
                        .render(p),
                    FormRow::new(t("settings.logging.compress"))
                        .control(toggle_switch(
                            "log-sess-compress",
                            p,
                            form.sessions_compress,
                            cx,
                            move |this, cx| {
                                this.settings_ui.config_panels.logging.sessions_compress =
                                    !form.sessions_compress;
                                this.commit_logging(cx);
                            },
                        ))
                        .render(p),
                ];
                body.push(section_card(
                    p,
                    Some(&t("settings.logging.section.rotation")),
                    rotation_rows,
                ));
            }
            LogTab::Groups => {
                let groups = self.panel_profile_groups();
                let group_sessions: Vec<(PanelGroup, Vec<(String, String)>)> = groups
                    .into_iter()
                    .map(|group| {
                        let sessions = self.panel_group_sessions(Some(&group.id));
                        (group, sessions)
                    })
                    .collect();
                let ungrouped = self.panel_group_sessions(None);
                let mut binding_groups: Vec<PanelBindingGroup> = Vec::new();
                for (group, sessions) in group_sessions {
                    // Built-in / imported virtual groups stay off by default
                    // even when global default recording is enabled; only an
                    // explicit user toggle turns them on.
                    let group_enabled =
                        form.sessions_group_defaults
                            .get(&group.id)
                            .copied()
                            .unwrap_or_else(|| {
                                logging_binding_group_default(&form, &group.id)
                            });
                    let gid = group.id.clone();
                    let group_toggle = toggle_switch(
                        SharedString::from(format!("log-group-enabled-{}", group.id)),
                        p,
                        group_enabled,
                        cx,
                        move |this, cx| {
                            this.set_logging_group_default(&gid, !group_enabled, cx);
                        },
                    );
                    let mut children = Vec::new();
                    for (id, name) in sessions {
                        let enabled = logging_binding_profile_default(
                            &form,
                            Some(&group.id),
                            &id,
                        );
                        let pid = id.clone();
                        let toggle = toggle_switch(
                            SharedString::from(format!("log-profile-enabled-{id}")),
                            p,
                            enabled,
                            cx,
                            move |this, cx| {
                                this.set_logging_profile_default(&pid, !enabled, cx);
                            },
                        );
                        children.push(PanelBindingChild {
                            name,
                            control: toggle,
                        });
                    }
                    binding_groups.push(PanelBindingGroup {
                        key: group.id.clone(),
                        dot: Some(panel_group_dot(p, &group.color)),
                        name: group.name,
                        control: Some(group_toggle),
                        children,
                    });
                }
                let mut ungrouped_children = Vec::new();
                for (id, name) in ungrouped {
                    let enabled = logging_binding_profile_default(&form, None, &id);
                    let pid = id.clone();
                    let toggle = toggle_switch(
                        SharedString::from(format!("log-profile-enabled-{id}")),
                        p,
                        enabled,
                        cx,
                        move |this, cx| {
                            this.set_logging_profile_default(&pid, !enabled, cx);
                        },
                    );
                    ungrouped_children.push(PanelBindingChild {
                        name,
                        control: toggle,
                    });
                }
                if !ungrouped_children.is_empty() {
                    binding_groups.push(PanelBindingGroup {
                        key: "__ungrouped".to_string(),
                        dot: None,
                        name: t("settings.common.ungrouped"),
                        control: None,
                        children: ungrouped_children,
                    });
                }
                body.push(panel_binding_list(
                    p,
                    "log",
                    t("settings.logging.column.default_record"),
                    binding_groups,
                    &binding_collapsed,
                    None,
                    cx,
                ));
            }
        }

        PageShell::new(t("settings.nav.logging"))
            .description(t("settings.logging.description"))
            .child(master_card)
            .child(div().mb(p.metric_rem(MetricsKey::SpaceMd)).child(tabs))
            .children(body)
            .render(p)
    }

    pub(in crate::gpu_app) fn toggle_logging_enabled(&mut self, cx: &mut Context<Self>) {
        let current = self.settings_ui.config_panels.logging.sessions_feature_enabled;
        self.settings_ui.config_panels.logging.sessions_feature_enabled = !current;
        self.commit_logging(cx);
    }

    pub(in crate::gpu_app) fn commit_logging(&mut self, cx: &mut Context<Self>) {
        self.sync_logging_form_from_inputs();
        let form = self.settings_ui.config_panels.logging.clone();
        if !validate_logging_form(&form).is_empty() {
            cx.notify();
            return;
        }
        self.settings_apply_patch(cx, true, move |yaml| patch_logging_form(yaml, &form));
        self.notice_success(t("settings.logging.saved"), cx);
    }

    /// Numeric logging inputs apply immediately with a short debounce; invalid
    /// values stay inline and are not persisted.
    pub(in crate::gpu_app) fn on_logging_numeric_input(&mut self, _key: &str, cx: &mut Context<Self>) {
        self.sync_logging_form_from_inputs();
        let form = self.settings_ui.config_panels.logging.clone();
        if !validate_logging_form(&form).is_empty() {
            cx.notify();
            return;
        }
        self.settings_apply_patch(cx, false, move |yaml| patch_logging_form(yaml, &form));
        cx.notify();
    }

    pub(in crate::gpu_app) fn set_logging_group_default(
        &mut self,
        group_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui
            .config_panels
            .logging
            .sessions_group_defaults
            .insert(group_id.to_string(), enabled);
        self.commit_logging(cx);
    }

    pub(in crate::gpu_app) fn set_logging_profile_default(
        &mut self,
        profile_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui
            .config_panels
            .logging
            .sessions_profile_defaults
            .insert(profile_id.to_string(), enabled);
        self.commit_logging(cx);
    }

    /// Open the effective session-log directory (configured or default) in
    /// the OS file manager, creating it first when missing.
    pub(in crate::gpu_app) fn open_logging_dir(&mut self, cx: &mut Context<Self>) {
        let raw = self.settings_ui.config_panels.logging.sessions_dir.clone();
        let dir = logging_dir_target(&raw);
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

    pub(in crate::gpu_app) fn choose_logging_dir(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(t("settings.logging.dir_choose_prompt"))),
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
                this.settings_ui.config_panels.logging.sessions_dir = dir;
                this.commit_logging(cx);
            });
        })
        .detach();
    }

    pub(super) fn sync_logging_form_from_inputs(&mut self) {
        let v = &self.settings_ui.config_panels.values;
        let get = |k: &str, fallback: &str| {
            v.get(k)
                .cloned()
                .unwrap_or_else(|| fallback.to_string())
        };
        let f = &mut self.settings_ui.config_panels.logging;
        f.sessions_max_size_mb = get("log-sess-size", &f.sessions_max_size_mb);
        f.sessions_max_files = get("log-sess-files", &f.sessions_max_files);
        f.sessions_max_age_days = get("log-sess-age", &f.sessions_max_age_days);
        f.sessions_max_duration_hours = get("log-sess-duration", &f.sessions_max_duration_hours);
        f.sessions_max_lines = get("log-sess-lines", &f.sessions_max_lines);
        f.sessions_timestamp_template =
            get("log-sess-ts-template", &f.sessions_timestamp_template);
        f.sessions_filename_template =
            get("log-sess-filename", &f.sessions_filename_template);
    }
}

/// Panel input keys backed by numeric/template logging fields, paired with
/// the parsed form value that should be displayed for them.
fn logging_numeric_panel_fields(form: &LoggingForm) -> [(&'static str, &str); 7] {
    [
        ("log-sess-size", form.sessions_max_size_mb.as_str()),
        ("log-sess-files", form.sessions_max_files.as_str()),
        ("log-sess-age", form.sessions_max_age_days.as_str()),
        ("log-sess-duration", form.sessions_max_duration_hours.as_str()),
        ("log-sess-lines", form.sessions_max_lines.as_str()),
        ("log-sess-ts-template", form.sessions_timestamp_template.as_str()),
        ("log-sess-filename", form.sessions_filename_template.as_str()),
    ]
}

/// True when a panel input's current text must be replaced with the freshly
/// parsed value. Numerically equivalent text (e.g. an in-progress `01` vs
/// `1`) is kept so typing does not lose its caret; any other mismatch (an
/// external `global.yaml` reload) is replaced.
pub(super) fn panel_value_needs_sync(current: &str, target: &str) -> bool {
    if current == target {
        return false;
    }
    !matches!(
        (current.trim().parse::<u64>(), target.trim().parse::<u64>()),
        (Ok(a), Ok(b)) if a == b
    )
}

/// After `global.logging` is re-parsed from `global.yaml`, refresh the cached
/// values of the numeric logging inputs so a later render (or commit) does
/// not keep displaying stale text. Existing `InputState` entities are synced
/// from these values in [`GuiApp::config_input`].
pub(super) fn sync_logging_numeric_panel_values(panels: &mut ConfigPanelsUi) {
    let form = panels.logging.clone();
    for (key, parsed) in logging_numeric_panel_fields(&form) {
        if panels
            .values
            .get(key)
            .is_some_and(|current| !panel_value_needs_sync(current, parsed))
        {
            continue;
        }
        panels.values.insert(key.to_string(), parsed.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_value_needs_sync_only_replaces_non_equivalent_text() {
        assert!(!panel_value_needs_sync("50", "50"));
        assert!(!panel_value_needs_sync("05", "5"));
        assert!(!panel_value_needs_sync(" 10 ", "10"));
        assert!(panel_value_needs_sync("50", "100"));
        assert!(panel_value_needs_sync("abc", "50"));
        assert!(panel_value_needs_sync("", "50"));
        assert!(panel_value_needs_sync("50", ""));
    }

    #[test]
    fn sync_logging_numeric_panel_values_refreshes_cached_and_equivalent_text() {
        let mut panels = ConfigPanelsUi::new();
        panels.logging.sessions_max_size_mb = "100".into();
        panels.logging.sessions_max_files = "20".into();
        panels.logging.sessions_max_age_days = "0".into();
        panels.values.insert("log-sess-size".into(), "50".into());
        panels.values.insert("log-sess-files".into(), "020".into());
        panels.values.insert("log-sess-age".into(), "7".into());

        sync_logging_numeric_panel_values(&mut panels);

        assert_eq!(panels.values.get("log-sess-size").map(String::as_str), Some("100"));
        // Numerically equivalent in-progress text is preserved.
        assert_eq!(panels.values.get("log-sess-files").map(String::as_str), Some("020"));
        assert_eq!(panels.values.get("log-sess-age").map(String::as_str), Some("0"));
    }

    #[test]
    fn sync_logging_numeric_panel_values_seeds_missing_keys() {
        let mut panels = ConfigPanelsUi::new();
        panels.logging.sessions_max_size_mb = "4096".into();
        panels.logging.sessions_max_files = "10000".into();
        panels.logging.sessions_max_age_days = "3650".into();

        sync_logging_numeric_panel_values(&mut panels);

        assert_eq!(panels.values.get("log-sess-size").map(String::as_str), Some("4096"));
        assert_eq!(panels.values.get("log-sess-files").map(String::as_str), Some("10000"));
        assert_eq!(panels.values.get("log-sess-age").map(String::as_str), Some("3650"));
    }
}

