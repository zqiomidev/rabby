//! Main workspace surface (terminal / empty states), root Render impl with
//! overlays, drag-resize handler and terminal interaction overlays.

use gpui::{
    div, px, AnyElement, AppContext as _, Context, DragMoveEvent, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use std::rc::Rc;
use std::time::Instant;
use rabby_protocol::SessionState;
use rabby_theme::{MetricsKey, TokenKey};
use rabby_ui_kit::layout;

use super::icons::{ui_icon_inline, ui_icon_nav};
use super::settings::SettingsPage;
use super::widgets::*;
use super::util::{rp, to_gpui_alpha, DragGhost, Palette};
use super::{DragKind, GuiApp};
use crate::i18n::{t, t_args};
use crate::terminal_element::TerminalElement;

impl GuiApp {
    fn on_resize_drag_move(
        &mut self,
        event: &DragMoveEvent<DragKind>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = event.dragged_item().downcast_ref::<DragKind>().cloned() else {
            return;
        };
        let pos = event.event.position;
        match kind {
            DragKind::BottomBarResize => {
                let vh = self.viewport.1;
                let factor = self.ui_scale_factor().max(0.01);
                let p = self.palette();
                // Dock top = vh - status_bar - (button row + resizer + input height).
                let status_h = if self.status_bar_visible() {
                    p.metric(MetricsKey::StatusBarHeight) * factor
                } else {
                    0.0
                };
                let total = (vh - status_h - f32::from(pos.y)).max(0.0);
                let base = (total / factor).round().max(0.0) as u32;
                let fixed = layout::QUICK_COMMANDS_ROW_HEIGHT
                    + layout::BOTTOM_BAR_RESIZER_HEIGHT;
                let input_height = base.saturating_sub(fixed);
                let profile_id = self.quick_profile_id().unwrap_or_default();
                self.quick_commands_store
                    .set_input_height(&profile_id, input_height);
                self.schedule_quick_commands_ui_save(cx);
                self.notify_with_reason("drag_resize", cx);
            }
            DragKind::SftpSidebarResize => {
                let factor = self.ui_scale_factor().max(0.01);
                let p = self.palette();
                // Right dock grows leftwards from the window edge; left dock
                // grows rightwards from x = 0 (resizer sits on the panel's
                // inner edge in both cases).
                let width = match self.sftp_dock_side() {
                    rabby_profile::SftpSidebarSide::Left => f32::from(pos.x) / factor,
                    rabby_profile::SftpSidebarSide::Right => {
                        (self.viewport.0 - f32::from(pos.x)) / factor
                    }
                };
                self.sftp.width = Some(super::sftp::clamp_width(
                    width,
                    p.metric(MetricsKey::SftpSidebarMinWidth),
                    p.metric(MetricsKey::SftpSidebarMaxWidth),
                ));
                self.notify_with_reason("drag_resize", cx);
            }
            DragKind::TerminalScrollbar { session_id, track_top, track_height } => {
                self.seek_terminal_scrollbar(
                    &session_id,
                    f32::from(pos.y),
                    track_top,
                    track_height,
                    cx,
                );
            }
        }
    }

    fn render_terminal(&mut self, session_id: &str, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();
        let theme = self.theme.clone();
        let padding = self.active_terminal_padding();
        let opacity = self.active_terminal_opacity();
        let terminal_bg = if opacity >= 1.0 {
            p.bg_terminal
        } else {
            to_gpui_alpha(self.theme.token(TokenKey::BgTerminal), opacity)
        };
        let Some(session) = self.sessions.get(session_id) else {
            return div().into_any_element();
        };
        let reconnect_overlay = self.render_reconnect_overlay(&p, session);
        // Terminal output highlighting is injected as SGR sequences by Core's
        // SessionMiddleware highlight pipeline (issue #32 feature 3); the GUI
        // only renders the resulting terminal cells (no paint-time overlay).
        let state = session.info.state.clone();
        let frame = session.grid.frame();
        let selection = session.selection;
        let scroll_offset = session.grid.scroll_offset();
        // Core reports the authoritative retained scrollback count on every
        // delta; prefer it over the local heuristic capture so the scrollbar
        // thumb stays accurate in real time.
        let history_len = session.core_history_len.max(session.grid.history_len());
        let shape_cache = Rc::clone(&session.shape_cache);
        let row_versions = if scroll_offset == 0 {
            session.grid.row_versions().to_vec()
        } else {
            Vec::new()
        };
        let mut epoch_hasher = std::collections::hash_map::DefaultHasher::new();
        {
            use std::hash::Hash;
            theme.id.hash(&mut epoch_hasher);
            self.cached_metrics
                .as_ref()
                .map(|c| c.key.as_str())
                .hash(&mut epoch_hasher);
            session.shape_generation.hash(&mut epoch_hasher);
        }
        let shape_epoch = std::hash::Hasher::finish(&epoch_hasher);
        let session_name = if session.info.display_name.trim().is_empty() {
            session.name.clone()
        } else {
            session.info.display_name.clone()
        };
        let state_label = match state {
            SessionState::Connected => t("common.connected"),
            SessionState::Starting => t("common.connecting"),
            SessionState::Disconnected => t("common.disconnected"),
            SessionState::Reconnecting => t("common.reconnecting"),
            SessionState::Failed => t("common.failed"),
            SessionState::Closed => t("common.closed"),
        };
        let metrics = self
            .cached_metrics
            .as_ref()
            .map(|c| c.metrics.clone())
            .expect("terminal metrics measured before render");
        let preedit = self.terminal_ime.preedit().to_string();
        let input_focus = self.terminal_focus.clone();
        let (search_normal, search_current) = if self.term_search.open {
            session
                .grid
                .visible_search_highlights(&self.term_search.matches, self.term_search.current_match())
        } else {
            (Vec::new(), Vec::new())
        };
        let mut element = TerminalElement::new(frame, theme, metrics)
            .with_selection(selection)
            .with_search_highlights(search_normal, search_current)
            .with_background_opacity(opacity)
            .with_cursor(self.cursor_visible())
            .with_cursor_shape(self.terminal_ui.cursor_shape)
            .with_timing(Rc::clone(&self.frame_timing))
            .with_probe(std::sync::Arc::clone(&self.probe), session_id.to_string())
            .with_shape_cache(shape_cache, shape_epoch, row_versions)
            .with_a11y(
                format!("terminal-{session_id}"),
                t_args("main.terminal_label", &[("name", session_name.clone())]),
                t_args(
                    "main.terminal_state",
                    &[
                        ("state", state_label.clone()),
                        ("offset", scroll_offset.to_string()),
                        ("total", history_len.to_string()),
                    ],
                ),
            )
            .with_preedit(preedit);
        if let Some(focus) = input_focus {
            element = element.with_input_handler(cx.entity(), focus);
        }

        let terminal_focus = self.terminal_focus.clone();
        let mut container = div()
            .relative()
            .flex_1()
            .min_w(rp(0.0))
            .min_h(rp(0.0))
            .flex()
            .flex_col()
            .bg(terminal_bg)
            .on_mouse_down(MouseButton::Left, cx.listener(GuiApp::on_terminal_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(GuiApp::on_terminal_right_click))
            .on_mouse_down(MouseButton::Middle, cx.listener(GuiApp::on_terminal_middle_click))
            .on_mouse_move(cx.listener(GuiApp::on_terminal_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(GuiApp::on_terminal_mouse_up))
            .on_scroll(cx.listener(GuiApp::on_terminal_scroll_wheel))
            .on_key_down(cx.listener(GuiApp::on_terminal_key_down));
        if let Some(handle) = terminal_focus {
            container = container.track_focus(&handle);
        }

        // Match the vertical grid centering computed by sync_terminal_size so
        // top and bottom whitespace around the terminal are consistent.
        let pad_y = (self.term_geometry.origin_y - self.top_bar_height()).max(0.0);
        let content = div()
            .flex_1()
            .min_h(rp(0.0))
            .min_w(rp(0.0))
            .flex()
            .pt(px(pad_y))
            .pb(px(pad_y))
            .pl(px(padding))
            .pr(px(padding))
            .child(element);

        let mut overlays: Vec<AnyElement> = Vec::new();

        // Terminal search bar (VS Code-style find widget): floating rounded
        // bar inset left of the scrollbar track/hit area so they never overlap.
        if self.term_search.open {
            let query_empty = self.term_search.query.is_empty();
            let total = self.term_search.matches.len();
            let invalid_regex = self.term_search.invalid_regex;
            let loading = self.term_search.loading;
            let status_text = if invalid_regex {
                t("search.invalid_regex")
            } else if loading {
                t("search.searching")
            } else if total == 0 {
                t("search.no_results")
            } else {
                self.term_search.label()
            };
            let status_is_error = !query_empty && (invalid_regex || (!loading && total == 0));
            let can_navigate = !query_empty && !invalid_regex && !loading && total > 0;
            let options = self.term_search.options;
            let search_input = self.term_search_entity.clone();
            let search_width = p.metric(MetricsKey::ControlWidthNumeric);
            // Reserve the scrollbar track width plus its right inset and a gap
            // so the find bar never overlaps the floating scrollbar.
            let search_right = p.metric(MetricsKey::SpaceMd)
                + p.metric(MetricsKey::ScrollbarWidth)
                + p.metric(MetricsKey::SpaceSm);
            let case_tip = t("search.match_case");
            let word_tip = t("search.whole_word");
            let regex_tip = t("search.regex");
            let prev_tip = t("search.prev");
            let next_tip = t("search.next");
            let close_tip = t("search.close");
            overlays.push(
                div()
                    .absolute()
                    .top(p.metric_rem(MetricsKey::SpaceSm))
                    .right(rp(search_right))
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::SpaceXs))
                    .p(p.metric_rem(MetricsKey::SpaceXs))
                    .rounded(p.metric_rem(MetricsKey::RadiusLg))
                    .bg(p.bg_elevated)
                    .border(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_strong)
                    .shadow_md()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceXs))
                            .h(p.metric_rem(MetricsKey::ControlHeight))
                            .pl(p.metric_rem(MetricsKey::SpaceSm))
                            .pr(p.metric_rem(MetricsKey::SpaceXs))
                            .rounded(p.metric_rem(MetricsKey::RadiusMd))
                            .bg(p.bg_surface)
                            .border(p.metric_rem(MetricsKey::BorderWidth))
                            .border_color(p.border_default)
                            .child(ui_icon_inline("search", &p, p.text_muted))
                            .child(input_box_styled(
                                &p,
                                search_input,
                                InputBoxStyle {
                                    id: Some(SharedString::from("term-search-input")),
                                    width: Some(search_width),
                                    framed: false,
                                    aria_label: Some(t("search.placeholder")),
                                    ..Default::default()
                                },
                            ))
                            .child(compact_toggle_button(
                                &p,
                                "term-search-case",
                                "Aa",
                                case_tip.clone(),
                                options.case_sensitive,
                                Some(case_tip),
                                cx,
                                |this, window, cx| {
                                    this.term_search_toggle_case(cx);
                                    this.focus_term_search(window, cx);
                                },
                            ))
                            .child(compact_toggle_button(
                                &p,
                                "term-search-word",
                                "ab",
                                word_tip.clone(),
                                options.whole_word,
                                Some(word_tip),
                                cx,
                                |this, window, cx| {
                                    this.term_search_toggle_word(cx);
                                    this.focus_term_search(window, cx);
                                },
                            ))
                            .child(compact_toggle_button(
                                &p,
                                "term-search-regex",
                                ".*",
                                regex_tip.clone(),
                                options.regex,
                                Some(regex_tip),
                                cx,
                                |this, window, cx| {
                                    this.term_search_toggle_regex(cx);
                                    this.focus_term_search(window, cx);
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("term-search-status")
                            .accessibility_id("term-search-status")
                            .role(Role::Label)
                            .aria_label(status_text.clone())
                            .min_w(p.metric_rem(MetricsKey::SpaceXl))
                            .px(p.metric_rem(MetricsKey::SpaceXs))
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .text_color(if status_is_error { p.danger } else { p.text_muted })
                            .child(SharedString::from(status_text)),
                    )
                    .child(icon_button(
                        &p,
                        "term-search-prev",
                        "chevron-up",
                        IconButtonOptions {
                            tooltip: Some(prev_tip.clone()),
                            aria_label: Some(prev_tip),
                            disabled: !can_navigate,
                            ..Default::default()
                        },
                        cx,
                        |this, window, cx| {
                            this.term_search_prev(cx);
                            this.focus_term_search(window, cx);
                        },
                    ))
                    .child(icon_button(
                        &p,
                        "term-search-next",
                        "chevron-down",
                        IconButtonOptions {
                            tooltip: Some(next_tip.clone()),
                            aria_label: Some(next_tip),
                            disabled: !can_navigate,
                            ..Default::default()
                        },
                        cx,
                        |this, window, cx| {
                            this.term_search_next(cx);
                            this.focus_term_search(window, cx);
                        },
                    ))
                    .child(icon_button(
                        &p,
                        "term-search-close",
                        "close",
                        IconButtonOptions {
                            tooltip: Some(close_tip.clone()),
                            aria_label: Some(close_tip),
                            ..Default::default()
                        },
                        cx,
                        |this, window, cx| this.close_terminal_search(window, cx),
                    ))
                    .into_any_element(),
            );
        }

        // Lightweight vertical scrollbar floating over the terminal grid (only
        // when the session has retained scrollback), matching Tabby's ~10px
        // track width inset from the content-area right edge instead of flush
        // against it. Core's authoritative history line count keeps the thumb
        // size/position synced with output in real time; track/thumb colors,
        // radii and sizes come from theme tokens; click or drag seeks the
        // local scroll offset.
        let track_height = self.term_geometry.rows as f32 * self.term_geometry.line_height;
        // Wait until Core's initial scrollback snapshot is loaded before
        // showing the thumb; after that `history_len` is Core-authoritative so
        // it no longer jumps when a full history fetch completes.
        if session.history_loaded && history_len > 0 && track_height > 0.0 {
            let rows = session.grid.rows().max(1) as usize;
            let total = history_len.saturating_add(rows).max(1);
            let min_thumb = p.metric(MetricsKey::SpaceLg);
            let thumb_height = (track_height * rows as f32 / total as f32)
                .max(min_thumb)
                .min(track_height);
            let travel = (track_height - thumb_height).max(0.0);
            let progress = (scroll_offset as f32 / history_len as f32).clamp(0.0, 1.0);
            let thumb_top = travel * (1.0 - progress);
            let track_top_rel = (self.term_geometry.origin_y - self.top_bar_height()).max(0.0);
            let track_top_window = self.term_geometry.origin_y;
            let hit_width = p.metric(MetricsKey::SpaceMd);
            let track_width = p.metric(MetricsKey::ScrollbarWidth);
            let click_session = session_id.to_string();
            let drag_session = session_id.to_string();
            overlays.push(
                div()
                    .id("term-scrollbar")
                    .absolute()
                    .top(px(track_top_rel))
                    .right(p.metric_rem(MetricsKey::SpaceMd))
                    .w(px(hit_width))
                    .h(px(track_height))
                    .flex()
                    .justify_end()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.seek_terminal_scrollbar(
                                &click_session,
                                f32::from(event.position.y),
                                track_top_window,
                                track_height,
                                cx,
                            );
                        }),
                    )
                    .on_drag(
                        DragKind::TerminalScrollbar {
                            session_id: drag_session,
                            track_top: track_top_window,
                            track_height,
                        },
                        move |_drag, _offset, _window, cx| cx.new(|_| DragGhost::hidden(&p)),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(track_width))
                            .h(px(track_height))
                            .rounded(p.metric_rem(MetricsKey::RadiusFull))
                            .overflow_hidden()
                            .bg(p.border_subtle)
                            .child(
                                div()
                                    .id("term-scrollbar-thumb")
                                    .absolute()
                                    .top(px(thumb_top))
                                    .w_full()
                                    .h(px(thumb_height))
                                    .rounded(p.metric_rem(MetricsKey::RadiusFull))
                                    .bg(p.border_strong),
                            ),
                    )
                    .into_any_element(),
            );
        }

        if let Some(overlay) = reconnect_overlay {
            overlays.push(overlay);
        }
        container.child(content).children(overlays).into_any_element()
    }

    fn empty_icon(&self, p: &Palette, name: &str, color: gpui::Rgba, tint: gpui::Rgba) -> AnyElement {
        let box_size = p.metric(MetricsKey::IconButtonSizeLarge) + p.metric(MetricsKey::SpaceSm);
        div()
            .flex()
            .items_center()
            .justify_center()
            .w(rp(box_size))
            .h(rp(box_size))
            .rounded(p.metric_rem(MetricsKey::RadiusLg))
            .bg(tint)
            .border(p.metric_rem(MetricsKey::BorderWidth))
            .border_color(color)
            .child(ui_icon_nav(name, p, color))
            .into_any_element()
    }

    fn render_empty_state(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette();

        if let Some((profile_id, message)) = self.failed_open.clone() {
            let retry_id = profile_id.clone();
            let card = div()
                .flex()
                .flex_col()
                .items_center()
                .gap(p.metric_rem(MetricsKey::EmptyStateGap))
                .child(self.empty_icon(&p, "alert", p.danger, p.danger_tint))
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextHeading))
                        .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t("main.cannot_open_profile"))),
                )
                .child(
                    div()
                        .max_w(p.metric_rem(MetricsKey::EmptyStateMaxWidth))
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                        .text_color(p.text_secondary)
                        .child(SharedString::from(format!("{profile_id}：{message}"))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .mt(p.metric_rem(MetricsKey::SpaceSm))
                        .child(button(
                            &p,
                            "failed-retry",
                            t("common.retry"),
                            ButtonOptions {
                                variant: ButtonVariant::Primary,
                                ..Default::default()
                            },
                            cx,
                            move |this, _window, cx| {
                                this.open_session_for_profile(&retry_id.clone(), cx);
                            },
                        ))
                        .child(button(
                            &p,
                            "failed-open-connections",
                            t("settings.open_connections"),
                            ButtonOptions::default(),
                            cx,
                            move |this, window, cx| {
                                this.open_section(SettingsPage::Connections, window, cx);
                            },
                        )),
                );
            return center_card(p, card);
        }

        {
            {
                if self.profile_summaries.is_empty() {
                    let card = div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::EmptyStateGap))
                        .child(self.empty_icon(&p, "terminal", p.accent, p.accent_tint))
                        .child(
                            div()
                                .text_size(p.text_metric(MetricsKey::TextHeading))
                                .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("main.no_profiles"))),
                        )
                        .child(
                            div()
                                .mt(p.metric_rem(MetricsKey::SpaceSm))
                                .child(
                                    OpenFolderField::new(
                                        "first-folder",
                                        rabby_paths::profiles_dir().to_string_lossy().to_string(),
                                        "",
                                        t("main.open_folder"),
                                    )
                                    .width(p.metric(MetricsKey::ControlWidth))
                                    .render(&p, cx, |this, cx| {
                                        this.open_profiles_folder(cx);
                                    }),
                                ),
                        );
                    return center_card(p, card);
                }

                let card = div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(p.metric_rem(MetricsKey::EmptyStateGap))
                    .child(self.empty_icon(&p, "terminal", p.accent, p.accent_tint))
                    .child(
                        div()
                            .text_size(p.text_metric(MetricsKey::TextHeading))
                            .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t("main.no_open_sessions"))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(p.metric_rem(MetricsKey::SpaceSm))
                            .mt(p.metric_rem(MetricsKey::SpaceSm))
                            .child(button(
                                &p,
                                "empty-picker",
                                t("main.open_connection"),
                                ButtonOptions {
                                    variant: ButtonVariant::Primary,
                                    tooltip: Some(t("main.connect_or_new")),
                                    ..Default::default()
                                },
                                cx,
                                |this, window, cx| {
                                    this.open_profile_picker(window, cx);
                                },
                            ))
                            .child(button(
                                &p,
                                "empty-local",
                                t("main.new_terminal"),
                                ButtonOptions {
                                    tooltip: Some(t("main.new_local_terminal")),
                                    ..Default::default()
                                },
                                cx,
                                |this, window, cx| {
                                    this.open_default_terminal(window, cx);
                                },
                            )),
                    );
                center_card(p, card)
            }
        }
    }

    pub(super) fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.settings_ui.is_open() {
            return self.render_settings_view(window, cx);
        }
        if let Some(session_id) = self.active_session_id() {
            if let Some(session) = self.sessions.get(&session_id) {
                if session.pending_open {
                    return self.render_pending_session(&session_id, window, cx);
                }
                // No separate session toolbar row: identity/actions live in the
                // tmux-style status bar at the bottom.
                return self.render_terminal(&session_id, window, cx);
            }
        }
        // Wait for the initial Core bootstrap (settings/profiles/session list)
        // to decide whether a default/restored session should open before
        // rendering the no-session empty state; otherwise startup flashes the
        // "No open sessions" screen before auto-opening the default terminal.
        if !self.startup_open_checked && self.failed_open.is_none() {
            return self.render_startup_loading();
        }
        self.render_empty_state(cx)
    }

    fn render_startup_loading(&self) -> AnyElement {
        let p = self.palette();
        div()
            .flex_1()
            .min_w(rp(0.0))
            .min_h(rp(0.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .line_height(p.text_metric(MetricsKey::LineHeightBody))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("main.starting"))),
            )
            .into_any_element()
    }

    /// Connecting / failed placeholder tab content: a new session tab opens
    /// immediately and displays connection errors in place.
    fn render_pending_session(
        &mut self,
        session_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette();
        let Some(session) = self.sessions.get(session_id) else {
            return div().into_any_element();
        };
        let state = session.info.state.clone();
        let name = if session.info.display_name.trim().is_empty() {
            session.name.clone()
        } else {
            session.info.display_name.clone()
        };
        let error = session.last_error.clone();
        let card = if matches!(state, SessionState::Failed) {
            let retry_id = session_id.to_string();
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(p.metric_rem(MetricsKey::EmptyStateGap))
                .child(self.empty_icon(&p, "alert", p.danger, p.danger_tint))
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextHeading))
                        .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t_args(
                            "main.pending_failed_title",
                            &[("name", name)],
                        ))),
                )
                .child(
                    div()
                        .max_w(p.metric_rem(MetricsKey::EmptyStateMaxWidth))
                        .text_size(p.text_metric(MetricsKey::TextDesc))
                        .line_height(p.text_metric(MetricsKey::LineHeightBody))
                        .text_color(p.text_secondary)
                        .child(SharedString::from(
                            error.unwrap_or_else(|| t("common.failed")),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(p.metric_rem(MetricsKey::SpaceSm))
                        .mt(p.metric_rem(MetricsKey::SpaceSm))
                        .child(button(
                            &p,
                            "pending-retry",
                            t("common.retry"),
                            ButtonOptions {
                                variant: ButtonVariant::Primary,
                                ..Default::default()
                            },
                            cx,
                            move |this, _window, cx| {
                                this.retry_pending_session(&retry_id, cx);
                            },
                        ))
                        .child(button(
                            &p,
                            "pending-open-connections",
                            t("main.pending_open_connections"),
                            ButtonOptions::default(),
                            cx,
                            move |this, window, cx| {
                                this.open_section(SettingsPage::Connections, window, cx);
                            },
                        )),
                )
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(p.metric_rem(MetricsKey::EmptyStateGap))
                .child(self.empty_icon(&p, "terminal", p.accent, p.accent_tint))
                .child(
                    div()
                        .text_size(p.text_metric(MetricsKey::TextHeading))
                        .line_height(p.text_metric(MetricsKey::LineHeightHeading))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t_args(
                            "notices.connecting_profile",
                            &[("name", name)],
                        ))),
                )
        };
        center_card(p, card)
    }
}

fn center_card(p: Palette, card: gpui::Div) -> AnyElement {
    div()
        .flex_1()
        .min_w(rp(0.0))
        .min_h(rp(0.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .bg(p.bg_terminal)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .px(p.metric_rem(MetricsKey::SpaceXl))
                .py(p.metric_rem(MetricsKey::SpaceLg))
                .child(card),
        )
        .into_any_element()
}

impl Render for GuiApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_started = Instant::now();
        if self.show_fps {
            self.fps_meter.record_frame(render_started);
        }
        // Reconcile app-level focus layers before pending focus is applied so
        // newly opened layers capture the previous focus origin; the post
        // pass (after overlays create their input entities) lands focus.
        self.sync_focus_pre(window, cx);
        self.apply_pending(window, cx);
        // P0: declare the visible session before drawing; newly visible
        // sessions request a catch-up snapshot.
        self.sync_visible_sessions(cx);
        self.sftp_sync_session(cx);
        // Flush pending settings input/save state and follow OS light/dark mode.
        self.apply_pending_input_sync(window, cx);
        let system_dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        if self.system_dark != system_dark {
            self.system_dark = system_dark;
            self.theme_id.clear();
            self.refresh_theme(cx);
        }
        // Status bar I/O stats: poll the active session (~1s cadence).
        self.poll_active_session_stats();
        let metrics = self.measure_metrics(window);
        let vp = window.viewport_size();
        self.viewport = (f32::from(vp.width), f32::from(vp.height));
        self.flush_pending_settings(cx);
        let settings_open = self.settings_ui.is_open();
        if !self.profile_picker_open && !settings_open {
            self.sync_terminal_size(window, &metrics);
        }

        let p = self.palette();
        let ui_font = self.settings.ui_font.clone();
        // Layout/token rem base follows only `放大模式` (`app.ui_scale`); the
        // UI font size (`app.font.ui_size`) scales text through the palette
        // text metrics and never changes widget/icon/spacing/bar geometry.
        window.set_rem_size(px(13.0 * self.ui_scale_factor()));

        let top_bar = self.render_top_bar(cx);
        let main = self.render_main(window, cx);
        let bottom = if !settings_open && self.bottom_bar_visible() {
            Some(self.render_bottom_bar(cx))
        } else {
            None
        };
        let status_bar = if !settings_open && self.status_bar_visible() {
            Some(self.render_status_bar(cx))
        } else {
            None
        };
        let settings_overlay = self.render_settings_overlay(window, cx);
        let config_panel_overlay = self.render_config_panel_overlay(cx);
        let mcp_connections_overlay = self.render_mcp_connections_overlay(cx);
        let tab_overflow_overlay = self.render_tab_overflow_overlay(cx);
        let config_dialog = if self.has_config_panel_dialog() {
            let p = self.palette();
            Some(self.render_config_panel_dialog(&p, window, cx))
        } else {
            None
        };
        let trigger_preset_overlay = self.render_trigger_preset_overlay(cx);
        let picker = if self.profile_picker_open {
            Some(self.render_picker_overlay(cx))
        } else {
            None
        };
        let bottom_menu = self.render_bottom_menu(cx);
        let term_menu = self.render_term_menu(cx);
        let notice = self.render_notice_overlay(cx);
        let quick_dialog = self.render_quick_dialog_overlay(cx);
        let tab_rename = self.render_tab_rename_dialog(cx);
        let sftp_dialog = if self.sftp.dialog.is_some() {
            let p = self.palette();
            super::sftp::render_sftp_dialog(self, &p, window, cx)
        } else {
            None
        };
        let sftp_menus = super::sftp::render_sftp_menus(self, &p, window, cx);
        let connection_dialogs = self.render_connection_dialogs(cx);
        let connections_ui_overlays = self.render_connections_ui_overlays(window, cx);
        let paste_confirm_dialog = {
            let p = self.palette();
            self.render_paste_confirm_dialog(&p, cx)
        };
        self.sync_focus_post(window, cx);
        let root_focus = self.root_focus.clone();

        // Main row: terminal column + optional right-docked SFTP file sidebar;
        // the full-width tmux-style status bar stays below both (reconnect rightmost).
        let right = div()
            .flex()
            .flex_1()
            .min_h(rp(0.0))
            .min_w(rp(0.0))
            .flex_col()
            .child(main)
            .children(bottom);
        let sftp_dock = super::sftp::render_sftp_dock(self, window, cx);
        let sftp_left = self.sftp_dock_side() == rabby_profile::SftpSidebarSide::Left;
        let content_row = if sftp_left {
            div()
                .flex()
                .flex_1()
                .min_h(rp(0.0))
                .min_w(rp(0.0))
                .children(sftp_dock)
                .child(right)
        } else {
            div()
                .flex()
                .flex_1()
                .min_h(rp(0.0))
                .min_w(rp(0.0))
                .child(right)
                .children(sftp_dock)
        };
        let middle = div()
            .flex()
            .flex_1()
            .min_h(rp(0.0))
            .flex_col()
            .child(content_row)
            .children(status_bar);
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .child(top_bar)
            .child(middle);

        let mut root = div()
            .id("root")
            .relative()
            .size_full()
            .bg(p.bg_canvas)
            .text_size(p.text_metric(MetricsKey::TextBody))
            .text_color(p.text_primary);
        if !ui_font.is_empty() && ui_font != ".SystemUIFont" {
            root = root.font_family(ui_font);
        }
        let mut root = root
            .child(column)
            .on_drag_move::<DragKind>(cx.listener(GuiApp::on_resize_drag_move))
            .on_action(cx.listener(|this, _: &super::CommandBarHistoryPrevious, window, cx| {
                this.command_history_prev(window, cx);
            }))
            .on_action(cx.listener(|this, _: &super::CommandBarHistoryNext, window, cx| {
                this.command_history_next(window, cx);
            }))
            .on_action(cx.listener(|this, _: &super::CommandBarCloseBottom, window, cx| {
                this.hide_bottom_bar_from_input(window, cx);
            }));
        if let Some(handle) = root_focus {
            root = root
                .track_focus(&handle)
                .capture_key_down(cx.listener(GuiApp::on_focus_key_capture))
                .capture_key_down(cx.listener(GuiApp::on_root_key_down));
        }
        let rendered = root
            .children(picker)
            .children(bottom_menu)
            .children(term_menu)
            .children(notice)
            .children(settings_overlay)
            .children(config_panel_overlay)
            .children(tab_overflow_overlay)
            .children(config_dialog)
            .children(trigger_preset_overlay)
            .children(quick_dialog)
            .children(tab_rename)
            .children(sftp_menus)
            .children(sftp_dialog)
            .children(connection_dialogs)
            .children(connections_ui_overlays)
            .children(mcp_connections_overlay)
            .children(paste_confirm_dialog);
        if !self.probe.enabled() {
            return rendered;
        }
        let (view, detail) = self.probe_view();
        let active = self.active_session_id();
        let render_ms = render_started.elapsed().as_secs_f64() * 1000.0;
        self.probe.frame(
            view,
            &detail,
            active.as_deref(),
            render_ms,
            self.delta_coalescer.pending_deltas(),
        );
        rendered.child(crate::perf_probe::FramePaintMarker::new(
            std::sync::Arc::clone(&self.probe),
            view,
            render_started,
        ))
    }
}
