//! Settings state, persistence & interactions — mcp.

use super::*;

impl GuiApp {
    pub(super) fn clear_mcp_diagnostics(&mut self) {
        self.settings_ui.diagnostics.retain(|d| {
            !(d.pointer.starts_with("/mcp_server")
                || d.code.contains("mcp")
                || d.message.contains("mcp_server"))
        });
    }

}
impl GuiApp {
    pub(super) fn mcp_base_yaml(&self) -> String {
        self.settings_ui
            .desired_content
            .clone()
            .or_else(|| self.doc_content())
            .unwrap_or_default()
    }

}
impl GuiApp {
    pub(super) fn mcp_live_base(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.daemon_offline"));
            self.notice_warning(t("settings.daemon_offline"), cx);
            cx.notify();
            return None;
        }
        if self.global_doc.is_none() {
            if !self.pending.values().any(|p| matches!(p, Pending::GlobalRead)) {
                let rid = self.ipc.profile_read("global");
                self.track(rid, Pending::GlobalRead);
            }
            self.settings_ui.save_status = SaveStatus::Error;
            self.settings_ui.save_error = Some(t("settings.daemon_offline_read"));
            self.notice_warning(t("settings.daemon_offline_read"), cx);
            self.settings_ui.pending_input_sync = true;
            cx.notify();
            return None;
        }
        Some(self.mcp_base_yaml())
    }

}
impl GuiApp {
    pub(super) fn remove_mcp_issues(&mut self, fields: &[&'static str]) {
        self.settings_ui
            .mcp_issues
            .retain(|issue| !fields.contains(&issue.field));
    }

}
impl GuiApp {
    /// Apply the "启用 MCP 服务" switch linkage immediately.
    ///
    /// Enabling writes `enabled: true`, guarantees `transports` contains both
    /// `stdio` and `streamable-http`, turns on `http.auto_start` and persists a
    /// valid 64-char token (reusing the form token or generating a fresh one so
    /// enabling never fails token validation). Disabling writes
    /// `enabled: false` + `auto_start: false` and lets Core's reload stop the
    /// listener. Invalid state shows inline errors and is not persisted.
    pub(in crate::gpu_app) fn set_mcp_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        if !enabled {
            // Disabling must never be blocked by unrelated invalid drafts or a
            // manually broken document: always write enabled=false +
            // auto_start=false and let Core's reload stop the listener.
            self.settings_ui.mcp_form.enabled = false;
            self.settings_ui.mcp_form.auto_start = false;
            self.remove_mcp_issues(&["enabled", "transports", "auto_start"]);
            self.clear_mcp_diagnostics();
            self.settings_ui.mcp_start_after_save = false;
            self.settings_ui.save_error = None;
            self.settings_apply_patch(cx, true, move |yaml| {
                patch_mcp_service_toggle(yaml, false, None)
            });
            self.notice_success(t("settings.mcp.disabled_toast"), cx);
            self.schedule_mcp_status_refresh(700, cx);
            cx.notify();
            return;
        }
        let form = self.settings_ui.mcp_form.clone();
        let fresh_token = Self::fresh_mcp_token();
        let (candidate, generated_token, parsed) =
            mcp_service_toggle_candidate(&base, &form, true, &fresh_token);
        match parsed {
            Ok(data) => {
                // The enable linkage carries a valid token (possibly freshly
                // generated) so stale token errors no longer apply.
                self.remove_mcp_issues(&[
                    "enabled",
                    "transports",
                    "auto_start",
                    "token_secret",
                ]);
                self.clear_mcp_diagnostics();
                self.settings_ui.mcp_form.enabled = candidate.enabled;
                self.settings_ui.mcp_form.stdio = candidate.stdio;
                self.settings_ui.mcp_form.streamable_http = candidate.streamable_http;
                self.settings_ui.mcp_form.auto_start = candidate.auto_start;
                self.settings_ui.mcp_form.token_secret =
                    candidate.token_secret.trim().to_string();
                if generated_token.is_some() {
                    // Keep the revealed token input in sync with the generated
                    // value on the next render (no input change event).
                    self.settings_ui.pending_input_sync = true;
                }
                self.settings_ui.mcp_start_after_save = true;
                self.settings_ui.save_error = None;
                let token_secret = data.token_secret.clone();
                self.settings_apply_patch(cx, true, move |yaml| {
                    patch_mcp_service_toggle(yaml, true, token_secret.as_deref())
                });
                self.notice_success(t("settings.mcp.enabled_toast"), cx);
                self.schedule_mcp_status_refresh(700, cx);
                cx.notify();
            }
            Err(issues) => {
                self.remove_mcp_issues(&[
                    "enabled",
                    "transports",
                    "auto_start",
                    "bind",
                    "token_secret",
                ]);
                self.settings_ui.mcp_issues.extend(issues);
                self.settings_ui.save_error = None;
                self.settings_ui.mcp_start_after_save = false;
                cx.notify();
            }
        }
    }

}
impl GuiApp {
    /// Show a coalesced "MCP settings updated" toast after the last accepted
    /// immediate write (keyed by the monotonic save sequence).
    pub(super) fn schedule_mcp_applied_toast(&mut self, cx: &mut Context<Self>) {
        let seq = self.settings_ui.save_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.settings_ui.save_seq == seq {
                    this.notice_success(t("settings.mcp.applied_toast"), cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

}
impl GuiApp {
    /// Apply an immediate single-field listen/auth, access-list or limits edit
    /// (debounced while typing). Invalid values show inline errors and are not
    /// persisted; valid values patch only the edited field in `global.yaml`.
    pub(super) fn apply_mcp_immediate_text_field(
        &mut self,
        field: SettingsField,
        cx: &mut Context<Self>,
    ) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        let form = self.settings_ui.mcp_form.clone();
        let mut listen_auth = false;
        let (target, data, issues): (_, _, Vec<McpIssue>) = match field {
            SettingsField::McpBind | SettingsField::McpBindPort => {
                listen_auth = true;
                let (data, issues) = mcp_field_candidate(&base, |f| f.bind = form.bind.clone());
                ("bind", data, issues)
            }
            SettingsField::McpTokenSecret => {
                listen_auth = true;
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.token_secret = form.token_secret.clone()
                });
                ("token_secret", data, issues)
            }
            SettingsField::McpAccessAllow => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.access_allow = form.access_allow.clone()
                });
                ("access.allow", data, issues)
            }
            SettingsField::McpAccessDeny => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.access_deny = form.access_deny.clone()
                });
                ("access.deny", data, issues)
            }
            SettingsField::McpAllowedHosts => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.allowed_hosts = form.allowed_hosts.clone()
                });
                ("access.allowed_hosts", data, issues)
            }
            SettingsField::McpAllowedOrigins => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.allowed_origins = form.allowed_origins.clone()
                });
                ("access.allowed_origins", data, issues)
            }
            SettingsField::McpTrustedProxies => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.trusted_proxies = form.trusted_proxies.clone()
                });
                ("access.trusted_proxies", data, issues)
            }
            SettingsField::McpMaxBodyBytes => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.max_body_bytes = form.max_body_bytes.clone()
                });
                ("limits.max_body_bytes", data, issues)
            }
            SettingsField::McpMaxConcurrent => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.max_concurrent_requests = form.max_concurrent_requests.clone()
                });
                ("limits.max_concurrent_requests", data, issues)
            }
            SettingsField::McpRequestTimeout => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.request_timeout_ms = form.request_timeout_ms.clone()
                });
                ("limits.request_timeout_ms", data, issues)
            }
            SettingsField::McpRateLimit => {
                let (data, issues) = mcp_field_candidate(&base, |f| {
                    f.rate_limit_per_minute = form.rate_limit_per_minute.clone()
                });
                ("limits.rate_limit_per_minute", data, issues)
            }
            _ => return,
        };
        let relevant: Vec<McpIssue> = issues
            .into_iter()
            .filter(|issue| issue.field == target)
            .collect();
        self.remove_mcp_issues(&[target]);
        if !relevant.is_empty() {
            self.settings_ui.mcp_issues.extend(relevant);
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        match field {
            SettingsField::McpBind | SettingsField::McpBindPort => {
                let bind = data.bind.clone();
                self.settings_apply_patch(cx, false, move |yaml| patch_mcp_bind(yaml, &bind));
            }
            SettingsField::McpTokenSecret => {
                let token = data.token_secret.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_token_secret(yaml, token.as_deref())
                });
            }
            SettingsField::McpAccessAllow => {
                let items = data.access.allow.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpAccessDeny => {
                let items = data.access.deny.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpAllowedHosts => {
                let items = data.access.allowed_hosts.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpAllowedOrigins => {
                let items = data.access.allowed_origins.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpTrustedProxies => {
                let items = data.access.trusted_proxies.clone();
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_access_list(yaml, target, &items)
                });
            }
            SettingsField::McpMaxBodyBytes => {
                let value = data.limits.max_body_bytes as i64;
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            SettingsField::McpMaxConcurrent => {
                let value = i64::from(data.limits.max_concurrent_requests);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            SettingsField::McpRequestTimeout => {
                let value = data.limits.request_timeout_ms as i64;
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            SettingsField::McpRateLimit => {
                let value = i64::from(data.limits.rate_limit_per_minute);
                self.settings_apply_patch(cx, false, move |yaml| {
                    patch_mcp_limit(yaml, target, value)
                });
            }
            _ => {}
        }
        if listen_auth {
            // Listen/auth edits feed Core's embedded HTTP reload path.
            self.schedule_mcp_status_refresh(700, cx);
            self.schedule_mcp_applied_toast(cx);
        }
        cx.notify();
    }

}
impl GuiApp {
    /// Generate a fresh 384-bit CSPRNG bearer token encoded as 64 base64 chars.
    pub(in crate::gpu_app) fn fresh_mcp_token() -> String {
        use base64::Engine as _;
        use rand::RngCore;
        let mut bytes = [0u8; 48];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let token = base64::engine::general_purpose::STANDARD.encode(bytes);
        debug_assert_eq!(token.len(), 64);
        token
    }

}
impl GuiApp {
    /// Fill a generated default token when the document has none, keeping an
    /// already generated in-memory token stable across form resyncs.
    pub(super) fn with_default_mcp_token(&self, mut form: McpForm) -> McpForm {
        if form.token_secret.trim().is_empty() {
            let previous = self.settings_ui.mcp_form.token_secret.trim();
            form.token_secret = if previous.is_empty() {
                Self::fresh_mcp_token()
            } else {
                previous.to_string()
            };
        }
        form
    }

}
impl GuiApp {
    /// Generate a fresh 384-bit CSPRNG bearer token and persist it immediately
    /// (validated first; a token validation failure never echoes the value).
    pub(in crate::gpu_app) fn generate_mcp_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        let token = Self::fresh_mcp_token();
        let field = self
            .settings_ui
            .inputs
            .get(&SettingsField::McpTokenSecret)
            .cloned();
        if let Some(entity) = field {
            entity.update(cx, |state, cx| state.set_value(token.clone(), window, cx));
        }
        self.settings_ui.mcp_form.token_secret = token.clone();
        self.settings_ui.mcp_token_revealed = true;
        let (data, issues) =
            mcp_field_candidate(&base, |f| f.token_secret = token.clone());
        let relevant: Vec<McpIssue> = issues
            .into_iter()
            .filter(|issue| issue.field == "token_secret")
            .collect();
        self.remove_mcp_issues(&["token_secret"]);
        if !relevant.is_empty() {
            self.settings_ui.mcp_issues.extend(relevant);
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        let token_secret = data.token_secret.clone();
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_token_secret(yaml, token_secret.as_deref())
        });
        self.notice_success(t("settings.mcp.token.regenerated"), cx);
        self.schedule_mcp_status_refresh(700, cx);
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn toggle_mcp_token_reveal(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.mcp_token_revealed = !self.settings_ui.mcp_token_revealed;
        cx.notify();
    }

}
impl GuiApp {
    /// Apply the `allow_non_loopback` switch immediately. Invalid bind/token
    /// combinations show inline errors and are not persisted.
    pub(in crate::gpu_app) fn set_mcp_allow_non_loopback(&mut self, value: bool, cx: &mut Context<Self>) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        let (data, issues) = mcp_field_candidate(&base, |f| f.allow_non_loopback = value);
        let relevant: Vec<McpIssue> = issues
            .into_iter()
            .filter(|issue| issue.field == "bind")
            .collect();
        self.remove_mcp_issues(&["bind"]);
        if !relevant.is_empty() {
            self.settings_ui.mcp_issues.extend(relevant);
            self.settings_ui.save_error = None;
            cx.notify();
            return;
        }
        self.settings_ui.mcp_form.allow_non_loopback = data.allow_non_loopback;
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_allow_non_loopback(yaml, value)
        });
        self.schedule_mcp_status_refresh(700, cx);
        self.schedule_mcp_applied_toast(cx);
        cx.notify();
    }

}
impl GuiApp {
    /// Tool-group switches write `permissions.tools.deny` immediately.
    pub(in crate::gpu_app) fn set_mcp_tool_group(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        let Some(on) = self.settings_ui.mcp_form.tool_groups.get_mut(index) else {
            return;
        };
        *on = !*on;
        let groups = self.settings_ui.mcp_form.tool_groups.clone();
        self.remove_mcp_issues(&[
            "permissions",
            "permissions.default",
            "permissions.tools_allow",
            "permissions.tools_deny",
        ]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_tool_groups(yaml, &groups)
        });
        cx.notify();
    }

}
impl GuiApp {
    /// Per-group session permission overrides apply immediately.
    pub(in crate::gpu_app) fn set_mcp_session_group(
        &mut self,
        group_id: String,
        allowed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        self.settings_ui
            .mcp_form
            .session_groups
            .insert(group_id, allowed);
        let groups = self.settings_ui.mcp_form.session_groups.clone();
        self.remove_mcp_issues(&["session_access.groups"]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_session_groups(yaml, &groups)
        });
        cx.notify();
    }

}
impl GuiApp {
    /// Per-session permission overrides apply immediately.
    pub(in crate::gpu_app) fn set_mcp_session_profile(
        &mut self,
        profile_id: String,
        allowed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        self.settings_ui
            .mcp_form
            .session_profiles
            .insert(profile_id, allowed);
        let profiles = self.settings_ui.mcp_form.session_profiles.clone();
        self.remove_mcp_issues(&["session_access.profiles"]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_session_profiles(yaml, &profiles)
        });
        cx.notify();
    }

}
impl GuiApp {
    /// Un-grouped / temporary session permission applies immediately.
    pub(in crate::gpu_app) fn set_mcp_allow_temporary_sessions(
        &mut self,
        allowed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.mcp_live_base(cx).is_none() {
            return;
        }
        self.settings_ui.mcp_form.allow_temporary_sessions = allowed;
        self.remove_mcp_issues(&["session_access.allow_temporary"]);
        self.clear_mcp_diagnostics();
        self.settings_ui.save_error = None;
        self.settings_apply_patch(cx, true, move |yaml| {
            patch_mcp_allow_temporary_sessions(yaml, allowed)
        });
        cx.notify();
    }

}
impl GuiApp {
    /// Select the client access mode (HTTP embedded service vs stdio child
    /// process) shown in the MCP Basic tab.
    pub(in crate::gpu_app) fn set_mcp_client_access(
        &mut self,
        mode: McpClientAccess,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.mcp_client_access != mode {
            self.settings_ui.mcp_client_access = mode;
            cx.notify();
        }
    }

}
impl GuiApp {
    /// Build a one-click install prompt (URL + Bearer token) that can be pasted
    /// straight to an AI Agent to register this MCP Server. In stdio mode the
    /// copy-ready child-process preset is copied instead.
    pub(in crate::gpu_app) fn copy_mcp_install_prompt(&mut self, cx: &mut Context<Self>) {
        if self.settings_ui.mcp_client_access == McpClientAccess::Stdio {
            let config = mcp_stdio_config_json();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(config));
            self.notice_success(t("settings.mcp.client.stdio_copied"), cx);
            return;
        }
        let form = self.settings_ui.mcp_form.clone();
        match mcp_http_copy_config(&form) {
            Ok(config) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(config));
                self.notice_success(t("settings.mcp.install_prompt_copied"), cx);
            }
            Err(key) => self.notice_warning(t(key), cx),
        }
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn mcp_install_preview(&self) -> String {
        mcp_client_preview_text(
            McpClientAccess::Http,
            &self.settings_ui.mcp_form,
            self.settings_ui.mcp_token_revealed,
        )
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn request_mcp_status(&mut self) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            return;
        }
        let rid = self.ipc.mcp_http_status();
        self.track(rid, Pending::McpHttpStatus);
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn schedule_mcp_status_refresh(
        &mut self,
        delay_ms: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.request_mcp_status();
                cx.notify();
            });
        })
        .detach();
    }

}
impl GuiApp {
    /// Prepare and persist the embedded HTTP listener configuration if needed,
    /// then start it. Clicking "start" with a default `global.yaml` (no
    /// `mcp_server` section) used to send `mcp.httpControl start` while the
    /// persisted config still had no `streamable-http` transport/token, so
    /// Core rejected it with `mcp_transport_disabled` even though the GUI
    /// showed MCP as enabled by default. This reuses the same enable linkage
    /// (enabled + stdio/streamable-http + auto_start + token) before starting.
    pub(in crate::gpu_app) fn start_mcp_service(&mut self, cx: &mut Context<Self>) {
        let Some(base) = self.mcp_live_base(cx) else {
            return;
        };
        let form = self.settings_ui.mcp_form.clone();
        let fresh_token = Self::fresh_mcp_token();
        let (candidate, generated_token, parsed) =
            mcp_service_toggle_candidate(&base, &form, true, &fresh_token);
        match parsed {
            Ok(data) => {
                self.remove_mcp_issues(&[
                    "enabled",
                    "transports",
                    "auto_start",
                    "token_secret",
                ]);
                self.clear_mcp_diagnostics();
                self.settings_ui.mcp_form.enabled = candidate.enabled;
                self.settings_ui.mcp_form.stdio = candidate.stdio;
                self.settings_ui.mcp_form.streamable_http = candidate.streamable_http;
                self.settings_ui.mcp_form.auto_start = candidate.auto_start;
                self.settings_ui.mcp_form.token_secret =
                    candidate.token_secret.trim().to_string();
                if generated_token.is_some() {
                    self.settings_ui.pending_input_sync = true;
                }
                self.settings_ui.save_error = None;
                let token_secret = data.token_secret.clone();
                let next = patch_mcp_service_toggle(&base, true, token_secret.as_deref());
                if next != base {
                    // Persist transports/auto_start/token first; the settings
                    // save response triggers mcp.httpControl start afterwards.
                    self.settings_ui.mcp_start_after_save = true;
                    self.settings_apply_patch(cx, true, move |yaml| {
                        patch_mcp_service_toggle(yaml, true, token_secret.as_deref())
                    });
                    self.schedule_mcp_status_refresh(700, cx);
                } else {
                    self.settings_ui.mcp_start_after_save = false;
                    self.control_mcp_service("start", cx);
                }
                cx.notify();
            }
            Err(issues) => {
                self.remove_mcp_issues(&[
                    "enabled",
                    "transports",
                    "auto_start",
                    "bind",
                    "token_secret",
                ]);
                self.settings_ui.mcp_issues.extend(issues);
                self.settings_ui.save_error = None;
                self.settings_ui.mcp_start_after_save = false;
                cx.notify();
            }
        }
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn control_mcp_service(
        &mut self,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.connection, ConnectionStatus::Online { .. }) {
            self.notice_warning(t("settings.daemon_offline"), cx);
            return;
        }
        if self.settings_ui.mcp_control_in_flight {
            return;
        }
        self.settings_ui.mcp_control_in_flight = true;
        let rid = self.ipc.mcp_http_control(action);
        self.track(
            rid,
            Pending::McpHttpControl {
                action: action.to_string(),
            },
        );
        cx.notify();
    }

}
impl GuiApp {
    pub(in crate::gpu_app) fn apply_mcp_status_response(
        &mut self,
        mut servers: Vec<rabby_protocol::McpServerStatus>,
        pending: Pending,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.mcp_control_in_flight = false;
        let Some(status) = servers.pop() else {
            return;
        };
        let failed = status.state == rabby_protocol::McpState::Failed
            || status.error.is_some();
        let error = status.error.clone();
        self.settings_ui.mcp_status = Some(status);
        match pending {
            Pending::McpHttpControl { action } => {
                if failed {
                    let text = error
                        .map(|raw| super::super::settings_view::mcp_service_error_text(&raw))
                        .unwrap_or_else(|| t("settings.mcp.control.failed"));
                    self.notice_error(text, cx);
                } else {
                    let key = match action.as_str() {
                        "stop" => "settings.mcp.control.stopped",
                        "restart" => "settings.mcp.control.restarted",
                        _ => "settings.mcp.control.started",
                    };
                    self.notice_success(t(key), cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Raw config file page
    // ------------------------------------------------------------------

}
/// Copy payload for the HTTP client access mode: requires a printable bearer
/// token (never copied for a keychain-only `secret://` reference) and a bind
/// with an explicit port.
pub(super) fn mcp_http_copy_config(form: &McpForm) -> Result<String, &'static str> {
    let token = form.token_secret.trim();
    if token.is_empty() || token.starts_with("secret://") {
        return Err("settings.mcp.install_prompt_need_token");
    }
    let bind = form.bind.trim();
    let (_, port) = split_mcp_bind(bind);
    if bind.is_empty() || port.trim().is_empty() {
        return Err("settings.mcp.install_prompt_need_bind");
    }
    Ok(mcp_install_config_json(bind, token))
}

/// Client access preview text for the selected mode. HTTP masks the bearer
/// token unless revealed; stdio never needs a token or listener.
pub(super) fn mcp_client_preview_text(mode: McpClientAccess, form: &McpForm, revealed: bool) -> String {
    match mode {
        McpClientAccess::Http => {
            let token = if revealed {
                form.token_secret.trim().to_string()
            } else {
                masked_mcp_token(&form.token_secret)
            };
            mcp_install_config_json(&form.bind, &token)
        }
        McpClientAccess::Stdio => mcp_stdio_config_json(),
    }
}

