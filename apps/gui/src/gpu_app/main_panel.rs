//! Main workspace surface (terminal / editor / empty states), root Render impl
//! with overlays, drag-resize handler and terminal interaction overlays.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, DragMoveEvent, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
};
use std::rc::Rc;
use dotterm_protocol::SessionState;
use dotterm_theme::TokenKey;

use super::util::{tip, to_gpui_alpha, Palette};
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
            DragKind::SidebarResize => {
                let width = f32::from(pos.x).round().max(0.0) as u32;
                self.settings.layout.sidebar_collapsed = false;
                self.settings.layout.set_sidebar_width(width);
                self.mark_settings_dirty();
                cx.notify();
            }
            DragKind::BottomBarResize => {
                let vh = self.viewport.1;
                // Card top = vh - status_bar - bottom_gap - card_height.
                let status_h = if self.status_bar_visible() {
                    dotterm_ui_kit::layout::STATUS_BAR_HEIGHT as f32
                } else {
                    0.0
                };
                let height = (vh - status_h - super::BOTTOM_CARD_GAP - f32::from(pos.y))
                    .round()
                    .max(0.0) as u32;
                self.settings.layout.set_bottom_bar_height(height);
                self.sync_command_rows(cx);
                self.mark_settings_dirty();
                cx.notify();
            }
        }
    }

    fn render_terminal(&mut self, session_id: &str, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let theme = self.theme.clone();
        let padding = self.active_terminal_padding();
        let opacity = self.active_terminal_opacity();
        let terminal_bg = if opacity >= 1.0 {
            p.bg_terminal
        } else {
            to_gpui_alpha(self.theme.token(TokenKey::BgTerminal), opacity)
        };
        // Compiled rules are cached by configuration fingerprint and only
        // recompiled when `logging.highlights` changes in the global Profile.
        let highlight_rules = self
            .highlight_cache
            .get(&self.settings.highlights, dotterm_logging::HighlightScopeKind::TerminalOutput);
        let Some(session) = self.sessions.get(session_id) else {
            return div().into_any_element();
        };
        let state = session.info.state.clone();
        let frame = session.grid.frame();
        let selection = session.selection;
        let scroll_offset = session.grid.scroll_offset();
        let history_len = session.grid.history_len();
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
            (std::sync::Arc::as_ptr(&highlight_rules) as usize).hash(&mut epoch_hasher);
        }
        let shape_epoch = std::hash::Hasher::finish(&epoch_hasher);
        let session_name = session
            .title
            .clone()
            .unwrap_or_else(|| session.name.clone());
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
        let mut element = TerminalElement::new(frame, theme, metrics)
            .with_selection(selection)
            .with_search(
                if self.term_search.matches.is_empty() {
                    Vec::new()
                } else {
                    self.term_search.matches.clone()
                },
                self.term_search.current_match(),
            )
            .with_highlights(highlight_rules)
            .with_background_opacity(opacity)
            .with_cursor(true)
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
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .bg(terminal_bg)
            .on_mouse_down(MouseButton::Left, cx.listener(GuiApp::on_terminal_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(GuiApp::on_terminal_right_click))
            .on_mouse_move(cx.listener(GuiApp::on_terminal_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(GuiApp::on_terminal_mouse_up))
            .on_scroll(cx.listener(GuiApp::on_terminal_scroll_wheel))
            .on_key_down(cx.listener(GuiApp::on_terminal_key_down));
        if let Some(handle) = terminal_focus {
            container = container.track_focus(&handle);
        }

        let content = div()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex()
            .p(px(padding))
            .child(element);

        let mut overlays: Vec<AnyElement> = Vec::new();

        // Terminal search bar.
        if self.term_search.open {
            let matches_label = self.term_search.label();
            let total = self.term_search.matches.len();
            let query_empty = self.term_search.query.is_empty();
            let search_input = self.term_search_entity.clone();
            overlays.push(
                div()
                    .absolute()
                    .top(px(8.))
                    .right(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(9.))
                    .bg(p.bg_elevated)
                    .border_1()
                    .border_color(p.border_strong)
                    .shadow_md()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(super::icons::icon("search", 16.0, p.text_muted))
                    .child(
                        div()
                            .w(px(180.))
                            .text_size(px(13.))
                            .text_color(p.text_primary)
                            .children(search_input.map(|input| super::util::input_widget(&input))),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(if total == 0 && !query_empty { p.danger } else { p.text_muted })
                            .child(SharedString::from(matches_label)),
                    )
                    .child(
                        div()
                            .id("term-search-prev")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(5.))
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover))
                            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                this.term_search_prev(cx);
                            }))
                            .child(super::icons::icon("chevron-up", 15.0, p.text_secondary)),
                    )
                    .child(
                        div()
                            .id("term-search-next")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(5.))
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.border_subtle)
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover))
                            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                this.term_search_next(cx);
                            }))
                            .child(super::icons::icon("chevron-down", 15.0, p.text_secondary)),
                    )
                    .child(
                        div()
                            .id("term-search-close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(24.))
                            .h(px(24.))
                            .rounded(px(5.))
                            .text_size(px(15.))
                            .text_color(p.text_muted)
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover).text_color(p.text_primary))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_terminal_search(window, cx);
                            }))
                            .child(super::icons::icon("close", 13.0, p.text_muted)),
                    )
                    .into_any_element(),
            );
        }

        // Local scrollback indicator.
        if scroll_offset > 0 {
            let session_owned = session_id.to_string();
            overlays.push(
                div()
                    .absolute()
                    .bottom(px(10.))
                    .right(px(18.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded_full()
                    .bg(p.bg_elevated)
                    .border_1()
                    .border_color(p.accent)
                    .shadow_md()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("scrollback-indicator")
                            .text_size(px(13.))
                            .text_color(p.accent)
                            .child(SharedString::from(t_args(
                                "main.rolled_back",
                                &[("lines", scroll_offset.to_string())],
                            ))),
                    )
                    .child(
                        div()
                            .id("scroll-to-bottom")
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(5.))
                            .bg(p.accent)
                            .text_color(p.text_inverse)
                            .text_size(px(13.))
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                if let Some(session) = this.sessions.get_mut(&session_owned) {
                                    session.grid.scroll_to_bottom();
                                }
                                this.refresh_term_search_keep_query();
                                cx.notify();
                            }))
                            .child(SharedString::from(t("main.back_to_bottom"))),
                    )
                    .into_any_element(),
            );
            let _ = history_len;
        }

        container.child(content).children(overlays).into_any_element()
    }

    fn action_button(
        &self,
        p: &Palette,
        id: &'static str,
        label: &str,
        tooltip: &str,
        primary: bool,
        cx: &mut Context<Self>,
        handler: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let button = div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .h(px(34.))
            .px(px(16.))
            .rounded(px(8.))
            .bg(if primary { p.accent } else { p.bg_elevated })
            .border_1()
            .border_color(if primary { p.accent } else { p.border_default })
            .text_size(px(13.))
            .font_weight(if primary { gpui::FontWeight::MEDIUM } else { gpui::FontWeight::NORMAL })
            .text_color(if primary { p.text_inverse } else { p.text_primary })
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| handler(this, ev, window, cx)))
            .child(SharedString::from(label.to_string()));
        if tooltip.is_empty() {
            button.into_any_element()
        } else {
            tip(button, tooltip.to_string(), p).into_any_element()
        }
    }

    fn empty_icon(&self, name: &str, color: gpui::Rgba, tint: gpui::Rgba, size: f32) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(size))
            .h(px(size))
            .rounded(px(size * 0.26))
            .bg(tint)
            .border_1()
            .border_color(color)
            .child(super::icons::icon(name, size * 0.48, color))
            .into_any_element()
    }

    fn render_empty_state(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);

        if let Some((profile_id, message)) = self.failed_open.clone() {
            let retry_id = profile_id.clone();
            let edit_id = profile_id.clone();
            let card = div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(self.empty_icon("alert", p.danger, p.danger_tint, 44.0))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(SharedString::from(t("main.cannot_open_profile"))),
                )
                .child(
                    div()
                        .max_w(px(520.))
                        .text_size(px(13.))
                        .text_color(p.text_secondary)
                        .child(SharedString::from(format!("{profile_id}：{message}"))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mt(px(6.))
                        .child(self.action_button(&p, "failed-retry", &t("common.retry"), "", true, cx, move |this, _, _, cx| {
                            this.open_session_for_profile(&retry_id.clone(), cx);
                        }))
                        .child(self.action_button(&p, "failed-edit", &t("main.edit_profile"), "", false, cx, move |this, _, _, cx| {
                            this.open_profile_editor(&edit_id.clone(), cx);
                        })),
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
                        .gap(px(10.))
                        .child(self.empty_icon("terminal", p.accent, p.accent_tint, 56.0))
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from(t("main.no_profiles"))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .mt(px(6.))
                                .child(self.action_button(&p, "first-new", &t("main.new_profile"), "", true, cx, |this, _, window, cx| {
                                    this.open_new_profile_editor(window, cx);
                                }))
                                .child(self.action_button(&p, "first-local", &t("main.open_local_terminal"), "", false, cx, |this, _, window, cx| {
                                    this.open_default_terminal(window, cx);
                                })),
                        );
                    return center_card(p, card);
                }

                let card = div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .child(self.empty_icon("terminal", p.accent, p.accent_tint, 56.0))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(t("main.no_open_sessions"))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .mt(px(6.))
                            .child(self.action_button(
                                &p,
                                "empty-picker",
                                &t("main.open_connection"),
                                &t("main.connect_or_new"),
                                true,
                                cx,
                                |this, _, window, cx| {
                                    this.open_profile_picker(window, cx);
                                },
                            ))
                            .child(self.action_button(
                                &p,
                                "empty-local",
                                &t("main.new_terminal"),
                                &t("main.new_local_terminal"),
                                false,
                                cx,
                                |this, _, window, cx| {
                                    this.open_default_terminal(window, cx);
                                },
                            )),
                    );
                center_card(p, card)
            }
        }
    }

    pub(super) fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.show_editor {
            return self.render_editor(cx);
        }
        if let Some(session_id) = self.active_session_id() {
            if self.sessions.contains_key(&session_id) {
                let toolbar = self.render_session_toolbar(&session_id, cx);
                let terminal = self.render_terminal(&session_id, window, cx);
                return div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .child(toolbar)
                    .child(terminal)
                    .into_any_element();
            }
        }
        self.render_empty_state(cx)
    }
}

fn center_card(p: Palette, card: gpui::Div) -> AnyElement {
    div()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .bg(p.bg_terminal)
        .child(div().flex().flex_col().items_center().px(px(28.)).py(px(24.)).child(card))
        .into_any_element()
}

impl Render for GuiApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_pending(window, cx);
        // P0: declare the visible session before drawing; newly visible
        // sessions request a catch-up snapshot.
        self.sync_visible_sessions(cx);
        // Status bar I/O stats: poll the active session (~1s cadence).
        self.poll_active_session_stats();
        let metrics = self.measure_metrics(window);
        let vp = window.viewport_size();
        self.viewport = (f32::from(vp.width), f32::from(vp.height));
        self.flush_pending_settings(cx);
        if !self.show_editor && !self.profile_picker_open {
            self.sync_terminal_size(window, &metrics);
        }

        let p = Palette::from_theme(&self.theme);
        let ui_font = self.settings.ui_font.clone();
        let focus_mode = self.focus_mode;

        let top_bar = self.render_top_bar(cx);
        let sidebar = if focus_mode || self.settings.layout.sidebar_collapsed {
            None
        } else {
            Some(self.render_sidebar(cx))
        };
        let main = self.render_main(window, cx);
        let bottom = if self.bottom_bar_visible() {
            Some(self.render_bottom_bar(cx))
        } else {
            None
        };
        let status_bar = if self.status_bar_visible() {
            Some(self.render_status_bar(cx))
        } else {
            None
        };
        let picker = if self.profile_picker_open {
            Some(self.render_picker_overlay(cx))
        } else {
            None
        };
        let menu = self.render_sidebar_menu(cx);
        let bottom_menu = self.render_bottom_menu(cx);
        let term_menu = self.render_term_menu(cx);
        let notice = self.render_notice_overlay(cx);
        let quick_dialog = self.render_quick_dialog_overlay(cx);
        let root_focus = self.root_focus.clone();

        // Right main column: terminal body + floating command-bar card +
        // bottom session status bar (status bar stays when the bar is hidden).
        // Sidebar spans the full content height and is never covered.
        let right = div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .flex_col()
            .child(main)
            .children(bottom)
            .children(status_bar);
        let middle = div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .children(sidebar)
            .child(right);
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
                .capture_key_down(cx.listener(GuiApp::on_global_key_down));
        }
        root.children(picker).children(menu).children(bottom_menu).children(term_menu).children(notice).children(quick_dialog)
    }
}
