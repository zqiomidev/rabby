//! Settings view rendering — configuration sync (folder / WebDAV).

use super::*;

impl GuiApp {
    pub(super) fn render_settings_config_sync(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let form = self.settings_ui.sync_form.clone();
        let status = self.settings_ui.sync_status.clone();
        let sync_in_flight = self.settings_ui.sync_in_flight;
        let password_in_flight = self.settings_ui.sync_password_in_flight;
        let field_err = |field: &'static str| self.settings_field_error(field);

        let master_card = feature_master_switch(
            p,
            "settings-sync-enabled",
            t("settings.config_sync.enabled"),
            t("settings.config_sync.enabled_desc"),
            form.enabled,
            Vec::new(),
            cx,
            move |this, cx| this.set_sync_enabled(!form.enabled, cx),
        );

        // ---- Card 1: general (mode + auto sync) ----
        let mode_open = self
            .settings_ui
            .dropdown
            .is_some_and(|dd| dd.kind == SettingsDropdownKind::SyncMode);
        let mode_select = self.select_dropdown(
            p,
            "settings-sync-mode",
            t(form.mode.label_key()),
            SettingsDropdownKind::SyncMode,
            mode_open,
            false,
            cx,
        );
        let mode_row = FormRow::new(t("settings.config_sync.mode"))
            .description(t("settings.config_sync.mode_desc"))
            .width(p.metric(MetricsKey::SelectWidth))
            .control(mode_select)
            .render(p);
        let auto_sync = form.auto_sync;
        let auto_row = FormRow::new(t("settings.config_sync.auto_sync"))
            .description(t("settings.config_sync.auto_sync_desc"))
            .control(toggle_switch(
                "settings-sync-auto",
                p,
                auto_sync,
                cx,
                move |this, cx| this.set_sync_auto_sync(!auto_sync, cx),
            ))
            .render(p);
        let general_card = section_card(
            p,
            Some(&t("settings.config_sync.section.general")),
            vec![mode_row, auto_row],
        );

        // ---- Card 2: transport (folder path or WebDAV fields) ----
        let mut transport_rows: Vec<AnyElement> = Vec::new();
        let mut webdav_password_card: Option<AnyElement> = None;
        match form.mode {
            SyncMethod::Folder => {
                let folder_err = field_err(SYNC_FIELD_FOLDER);
                let folder_invalid = folder_err.is_some();
                let folder_control = OpenFolderField::new(
                    "settings-config-sync-folder",
                    &form.folder,
                    t("settings.config_sync.folder_placeholder"),
                    t("settings.config_sync.folder_choose"),
                )
                .action(OpenFolderAction::Choose)
                .invalid(folder_invalid)
                .render(p, cx, |this, cx| this.choose_sync_folder(cx));
                let mut row = FormRow::new(t("settings.config_sync.folder"))
                    .description(t("settings.config_sync.folder_desc"))
                    .width(p.metric(MetricsKey::ControlWidth))
                    .control(folder_control)
                    .errors(folder_err.map(|msg| vec![(msg, true)]).unwrap_or_default());
                if folder_invalid {
                    row = row.align_start();
                }
                transport_rows.push(row.render(p));
            }
            SyncMethod::Webdav => {
                let url_err = field_err(SYNC_FIELD_WEBDAV_URL);
                let username_err = field_err(SYNC_FIELD_WEBDAV_USERNAME);
                let remote_err = field_err(SYNC_FIELD_WEBDAV_REMOTE_PATH);
                let password_err = field_err(SYNC_FIELD_WEBDAV_PASSWORD);

                let url_input = input_box(
                    p,
                    self.settings_input(SettingsField::SyncWebdavUrl),
                    p.metric(MetricsKey::ControlWidth),
                    url_err.is_some(),
                );
                let mut url_row = FormRow::new(t("settings.config_sync.url"))
                    .description(t("settings.config_sync.url_desc"))
                    .width(p.metric(MetricsKey::ControlWidth))
                    .control(url_input)
                    .errors(url_err.clone().map(|msg| vec![(msg, true)]).unwrap_or_default());
                if url_err.is_some() {
                    url_row = url_row.align_start();
                }
                transport_rows.push(url_row.render(p));

                let username_input = input_box(
                    p,
                    self.settings_input(SettingsField::SyncWebdavUsername),
                    p.metric(MetricsKey::ControlWidth),
                    username_err.is_some(),
                );
                let mut username_row = FormRow::new(t("settings.config_sync.username"))
                    .description(t("settings.config_sync.username_desc"))
                    .width(p.metric(MetricsKey::ControlWidth))
                    .control(username_input)
                    .errors(
                        username_err
                            .clone()
                            .map(|msg| vec![(msg, true)])
                            .unwrap_or_default(),
                    );
                if username_err.is_some() {
                    username_row = username_row.align_start();
                }
                transport_rows.push(username_row.render(p));

                let remote_input = input_box(
                    p,
                    self.settings_input(SettingsField::SyncWebdavRemotePath),
                    p.metric(MetricsKey::ControlWidth),
                    remote_err.is_some(),
                );
                let mut remote_row = FormRow::new(t("settings.config_sync.remote_path"))
                    .description(t("settings.config_sync.remote_path_desc"))
                    .width(p.metric(MetricsKey::ControlWidth))
                    .control(remote_input)
                    .errors(remote_err.clone().map(|msg| vec![(msg, true)]).unwrap_or_default());
                if remote_err.is_some() {
                    remote_row = remote_row.align_start();
                }
                transport_rows.push(remote_row.render(p));

                // Dedicated WebDAV password block: masked write-only input +
                // inline save button, keychain-only (never in YAML/logs).
                let password_entity =
                    self.settings_input(SettingsField::SyncWebdavPassword);
                let password_empty = match &password_entity {
                    Some(input) => input.read(cx).value().is_empty(),
                    None => true,
                };
                let password_input = input_box_styled(
                    p,
                    password_entity,
                    InputBoxStyle {
                        invalid: password_err.is_some(),
                        ..Default::default()
                    },
                );
                let password_save = button(
                    p,
                    "settings-sync-password-save",
                    t("settings.config_sync.password_save"),
                    ButtonOptions {
                        variant: ButtonVariant::Secondary,
                        enabled: !password_in_flight && !password_empty,
                        ..Default::default()
                    },
                    cx,
                    |this, window, cx| this.save_sync_password(window, cx),
                );
                let configured = status
                    .as_ref()
                    .map(|s| s.password_configured)
                    .unwrap_or(false);
                let (password_state, password_state_color) = if configured {
                    (t("settings.config_sync.password_configured"), p.success)
                } else {
                    (
                        t("settings.config_sync.password_not_configured"),
                        p.text_muted,
                    )
                };
                let password_hint = div()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .child(status_dot(password_state_color, p.metric(MetricsKey::SpaceSm)))
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(if configured {
                                p.text_primary
                            } else {
                                p.text_muted
                            })
                            .child(SharedString::from(password_state)),
                    )
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from("·")),
                    )
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(t("settings.config_sync.password_desc"))),
                    );
                let mut password_block = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(p.metric_rem(MetricsKey::SpaceSm))
                    .py(p.metric_rem(MetricsKey::RowPaddingY))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(rp(0.0))
                                    .child(password_input),
                            )
                            .child(password_save),
                    )
                    .child(password_hint);
                if let Some(err) = password_err.clone() {
                    password_block = password_block.child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.danger)
                            .child(SharedString::from(err)),
                    );
                }
                webdav_password_card = Some(section_card(
                    p,
                    Some(&t("settings.config_sync.section.password")),
                    vec![password_block.into_any_element()],
                ));
            }
        }
        let transport_title = match form.mode {
            SyncMethod::Folder => t("settings.config_sync.section.folder"),
            SyncMethod::Webdav => t("settings.config_sync.section.webdav"),
        };
        let transport_card = section_card(p, Some(&transport_title), transport_rows);

        // ---- Card 3: manual sync + status ----
        let mut status_rows: Vec<AnyElement> = Vec::new();
        let sync_enabled = form.enabled;
        let run_label = if sync_in_flight {
            t("settings.config_sync.running")
        } else {
            t("settings.config_sync.sync_now")
        };
        let run_row = FormRow::new(t("settings.config_sync.sync_now"))
            .description(t("settings.config_sync.sync_now_desc"))
            .width(p.metric(MetricsKey::ControlWidth))
            .control(primary_button(
                p,
                "settings-sync-now",
                run_label,
                Some("refresh"),
                sync_enabled && !sync_in_flight,
                cx,
                |this, _window, cx| this.sync_now(cx),
            ))
            .render(p);
        status_rows.push(run_row);

        let phase = status
            .as_ref()
            .map(|s| s.phase.clone())
            .unwrap_or_else(|| {
                if form.enabled {
                    "idle".to_string()
                } else {
                    "disabled".to_string()
                }
            });
        let phase_label = t(sync_phase_key(&phase));
        let phase_color = match phase.as_str() {
            "ok" => p.success,
            "conflict" => p.warning,
            "error" => p.danger,
            "syncing" => p.accent,
            _ => p.text_muted,
        };
        let phase_control = div()
            .flex()
            .items_center()
            .gap(p.metric_rem(MetricsKey::SpaceXs))
            .child(status_dot(phase_color, p.metric(MetricsKey::SpaceSm)))
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextBody))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.text_primary)
                    .child(SharedString::from(phase_label)),
            )
            .into_any_element();
        status_rows.push(
            FormRow::new(t("settings.config_sync.status"))
                .description(t("settings.config_sync.status_desc"))
                .width(p.metric(MetricsKey::ControlWidth))
                .control(phase_control)
                .render(p),
        );

        let last_sync = status
            .as_ref()
            .and_then(|s| s.last_sync_unix_secs)
            .map(crate::settings_config::format_sync_timestamp);
        let last_sync_text = last_sync
            .clone()
            .unwrap_or_else(|| t("settings.config_sync.never_synced"));
        status_rows.push(
            FormRow::new(t("settings.config_sync.last_sync"))
                .width(p.metric(MetricsKey::ControlWidth))
                .control(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextBody))
                        .line_height(p.text_metric(MetricsKey::LineHeightBody))
                        .text_color(if last_sync.is_some() {
                            p.text_primary
                        } else {
                            p.text_muted
                        })
                        .child(SharedString::from(last_sync_text)),
                )
                .render(p),
        );

        if let Some(st) = &status {
            let counts = t_args(
                "settings.config_sync.counts",
                &[
                    ("uploaded", st.uploaded.to_string()),
                    ("downloaded", st.downloaded.to_string()),
                    ("deleted_local", st.deleted_local.to_string()),
                    ("deleted_remote", st.deleted_remote.to_string()),
                ],
            );
            status_rows.push(
                FormRow::new(t("settings.config_sync.counts_title"))
                    .width(p.metric(MetricsKey::ControlWidthWide))
                    .control(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.text_muted)
                            .child(SharedString::from(counts)),
                    )
                    .render(p),
            );
            if let Some(message) = &st.error_message {
                let code = st.error_code.clone().unwrap_or_default();
                let mut error_row = FormRow::new(t("settings.config_sync.error"))
                    .description(message.clone())
                    .width(p.metric(MetricsKey::ControlWidthWide))
                    .control(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(p.danger)
                            .child(SharedString::from(code)),
                    );
                error_row = error_row.align_start();
                status_rows.push(error_row.render(p));
            }
        }
        let status_card = section_card(
            p,
            Some(&t("settings.config_sync.section.status")),
            status_rows,
        );

        // ---- Card 4: conflicts (explicit state, neither side overwritten) ----
        let conflicts: Vec<rabby_protocol::SyncConflict> = status
            .as_ref()
            .map(|s| s.conflicts.clone())
            .unwrap_or_default();
        let mut children: Vec<AnyElement> = vec![
            master_card,
            general_card,
            transport_card,
        ];
        if let Some(password_card) = webdav_password_card {
            children.push(password_card);
        }
        children.push(status_card);
        if !conflicts.is_empty() {
            let mut conflict_rows: Vec<AnyElement> = Vec::new();
            for conflict in conflicts {
                let kept = div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                    .text_color(p.warning)
                    .child(SharedString::from(t(
                        "settings.config_sync.conflict_kept",
                    )))
                    .into_any_element();
                let mut row = FormRow::new(conflict.file)
                    .description(t("settings.config_sync.conflict_hint"))
                    .width(p.metric(MetricsKey::ControlWidth))
                    .control(kept);
                row = row.align_start();
                conflict_rows.push(row.render(p));
            }
            let profiles_dir = rabby_paths::profiles_dir().to_string_lossy().to_string();
            let resolve_row = FormRow::new(t("settings.config_sync.conflict_resolve"))
                .description(t("settings.config_sync.conflict_resolve_desc"))
                .width(p.metric(MetricsKey::ControlWidth))
                .control(
                    OpenFolderField::new(
                        "settings-sync-open-profiles",
                        profiles_dir,
                        "",
                        t("settings.config_sync.open_profiles_folder"),
                    )
                    .render(p, cx, |this, cx| this.open_profiles_folder(cx)),
                )
                .render(p);
            conflict_rows.push(resolve_row);
            children.push(section_card(
                p,
                Some(&t("settings.config_sync.section.conflicts")),
                conflict_rows,
            ));
        }

        PageShell::new(t("settings.nav.config_sync"))
            .children(children)
            .render(p)
    }
}
