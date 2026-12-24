//! Left Profile sidebar: compact list only (no header/search/columns).
//! Single click connects, double click edits; hover reveals connect/edit/duplicate
//! actions; right-click keeps the context menu; drag-resizable 180–480 px and
//! fully hideable from the top bar.

use std::collections::BTreeMap;

use gpui::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement as _,
    Styled as _,
};
use dotterm_ui_kit::layout;

use super::icons::icon;
use super::profile_icons::{badge, kind_for, ShellIconKind};
use super::util::{status_dot, tip, type_label, DragGhost, Palette};
use super::{DragKind, GuiApp, ProfileDrag};

#[derive(Clone)]
struct RowData {
    id: String,
    name: String,
    badge: String,
    icon_kind: ShellIconKind,
    status: String,
    favorite: bool,
    errors: usize,
    warnings: usize,
    group: Option<String>,
}

impl RowData {
    fn status_label(&self) -> String {
        if self.errors > 0 {
            format!("{} 个错误", self.errors)
        } else if self.warnings > 0 {
            format!("{} 个警告", self.warnings)
        } else {
            "正常".to_string()
        }
    }
}

impl GuiApp {
    fn sidebar_rows(&self) -> Vec<RowData> {
        self.profiles
            .filtered()
            .into_iter()
            .map(|entry| {
                let id = entry.summary.id.clone();
                let meta = self.profile_meta.get(&id);
                let badge_text = meta
                    .and_then(|m| m.badge())
                    .map(str::to_string)
                    .unwrap_or_else(|| match entry.summary.kind.as_str() {
                        "ssh" => "SSH".into(),
                        "wsl" => "WSL".into(),
                        "serial" => "SERIAL".into(),
                        "telnet" => "TELNET".into(),
                        "powershell" | "pwsh" => "PWSH".into(),
                        _ => "LOCAL".into(),
                    });
                let icon_kind = kind_for(
                    &id,
                    &entry.summary.name,
                    &badge_text,
                    meta,
                    Some(&entry.summary.kind),
                );
                RowData {
                    id,
                    name: entry.summary.name.clone(),
                    badge: badge_text,
                    icon_kind,
                    status: entry.status().to_string(),
                    favorite: entry.summary.favorite || self.profiles.favorites.contains(&entry.summary.id),
                    errors: entry.summary.diagnostic_error_count,
                    warnings: entry.summary.diagnostic_warning_count,
                    group: entry.group.clone(),
                }
            })
            .collect()
    }

    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.settings.layout.sidebar_collapsed {
            return div().into_any_element();
        }
        let p = Palette::from_theme(&self.theme);
        let width = self.settings.layout.effective_sidebar_width() as f32;
        let rows = self.sidebar_rows();
        let selected = self.profiles.selected.clone();
        let total = self.profiles.profiles.len();

        let mut list: Vec<AnyElement> = Vec::new();
        if rows.is_empty() {
            let message = if total == 0 {
                "还没有 Profile"
            } else {
                "没有匹配的 Profile"
            };
            list.push(
                div()
                    .px(px(14.))
                    .py(px(12.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(message))
                    .into_any_element(),
            );
        }

        let favorites: Vec<RowData> = rows.iter().filter(|r| r.favorite).cloned().collect();
        if !favorites.is_empty() {
            list.push(
                div()
                    .id("group-favorites")
                    .flex()
                    .items_center()
                    .h(px(layout::SIDEBAR_GROUP_HEADER_HEIGHT as f32))
                    .px(px(14.))
                    .mt(px(2.))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_muted)
                    .on_drop::<ProfileDrag>(cx.listener(|this, drag: &ProfileDrag, _window, cx| {
                        let fav = this
                            .profile_summaries
                            .iter()
                            .find(|p| p.id == drag.profile_id)
                            .map(|p| p.favorite)
                            .unwrap_or(false)
                            || this.profiles.favorites.contains(&drag.profile_id);
                        if !fav {
                            this.toggle_favorite(&drag.profile_id);
                        }
                        cx.notify();
                    }))
                    .child(SharedString::from("收藏"))
                    .into_any_element(),
            );
            for row in favorites {
                list.push(self.profile_row_element(row, selected.as_deref(), &p, cx));
            }
        }

        // Named groups show a header; ungrouped ("All") rows render without a
        // redundant "未分组" label (docs/03 §5.1).
        let mut groups: BTreeMap<String, Vec<RowData>> = BTreeMap::new();
        for row in rows.iter().filter(|r| !r.favorite) {
            let key = row.group.clone().unwrap_or_else(|| "All".into());
            groups.entry(key).or_default().push(row.clone());
        }
        for (group, group_rows) in groups {
            let named = group != "All";
            if named {
                let collapsed_group = self.collapsed_groups.contains(&group);
                let group_for_toggle = group.clone();
                let group_for_drop = Some(group.clone());
                list.push(
                    div()
                        .id(SharedString::from(format!("group-{group}")))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .h(px(layout::SIDEBAR_GROUP_HEADER_HEIGHT as f32))
                        .px(px(14.))
                        .mt(px(4.))
                        .rounded(px(5.))
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.text_color(p.text_secondary))
                        .on_drop::<ProfileDrag>(cx.listener(
                            move |this, drag: &ProfileDrag, _window, cx| {
                                this.assign_group(&drag.profile_id, group_for_drop.clone());
                                cx.notify();
                            },
                        ))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            if !this.collapsed_groups.remove(&group_for_toggle) {
                                this.collapsed_groups.insert(group_for_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(SharedString::from(if collapsed_group { "▸" } else { "▾" }))
                        .child(SharedString::from(group.clone()))
                        .into_any_element(),
                );
                if collapsed_group {
                    continue;
                }
            }
            for row in group_rows {
                list.push(self.profile_row_element(row, selected.as_deref(), &p, cx));
            }
        }

        let mut container = div()
            .relative()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(p.bg_canvas)
            .border_r_1()
            .border_color(p.border_subtle)
            .child(
                div()
                    .id("profile-list")
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .py(px(6.))
                    .children(list),
            );

        // Resize handle on the right border (drag 180–480, double click resets).
        container = container.child(
            div()
                .id("sidebar-resizer")
                .absolute()
                .top(px(0.))
                .right(px(-2.))
                .w(px(6.))
                .h_full()
                .cursor_col_resize()
                .hover(|s| s.bg(p.accent))
                .on_drag(DragKind::SidebarResize, |_drag, _offset, _window, cx| {
                    cx.new(|_| DragGhost::resize())
                })
                .on_click(cx.listener(|this, ev: &ClickEvent, _window, cx| {
                    if ev.click_count() >= 2 {
                        this.settings.layout.set_sidebar_width(layout::SIDEBAR_WIDTH);
                        this.mark_settings_dirty();
                        this.save_settings_now(cx);
                        cx.notify();
                    }
                })),
        );
        container.into_any_element()
    }

    fn profile_row_element(
        &mut self,
        row: RowData,
        selected: Option<&str>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_selected = selected == Some(row.id.as_str());
        let status_color = match row.status.as_str() {
            "error" => p.danger,
            "warning" => p.warning,
            _ => p.success,
        };
        let click_id = row.id.clone();
        let right_id = row.id.clone();
        let drag_id = row.id.clone();
        let drag_label = row.name.clone();
        let connect_id = row.id.clone();
        let edit_id = row.id.clone();
        let duplicate_id = row.id.clone();
        let row_tip = format!(
            "{} · {} · {}",
            row.name,
            type_label(&row.badge),
            row.status_label()
        );
        let element = div()
            .id(SharedString::from(format!("profile-{}", row.id)))
            .group("profile-row")
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .mx(px(4.))
            .my(px(1.))
            .px(px(10.))
            .h(px(34.))
            .rounded(px(4.))
            .bg(if is_selected { p.bg_active } else { p.bg_canvas })
            .hover(|s| s.bg(p.bg_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                let count = ev.click_count();
                this.on_profile_row_click(click_id.clone(), count, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.on_profile_right_click(right_id.clone(), ev, window, cx);
                }),
            )
            .on_drag(ProfileDrag { profile_id: drag_id }, move |_drag, _offset, _window, cx| {
                cx.new(|_| DragGhost::new(drag_label.clone()))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(20.))
                    .h(px(20.))
                    .flex_shrink_0()
                    .child(badge(row.icon_kind, 19.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .pr(px(16.))
                    .text_size(px(13.))
                    .text_color(if is_selected { p.text_primary } else { p.text_secondary })
                    .child(SharedString::from(row.name.clone())),
            )
            .child(
                div()
                    .absolute()
                    .right(px(10.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .flex()
                    .items_center()
                    .child(status_dot(status_color, 7.0)),
            )
            // Hover actions overlay the right edge so names keep full width.
            .child(
                div()
                    .absolute()
                    .right(px(5.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .px(px(4.))
                    .rounded(px(6.))
                    .bg(p.bg_hover)
                    .opacity(0.0)
                    .group_hover("profile-row", |s| s.opacity(1.0))
                    .child(tip(
                        div()
                            .id(SharedString::from(format!("profile-connect-{}", row.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_active))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                                this.cancel_pending_profile_click();
                                this.profiles.select(Some(&connect_id));
                                this.open_session_for_profile(&connect_id, cx);
                                cx.notify();
                            }))
                            .child(icon("play", 16.0, p.text_secondary)),
                        "连接",
                        &p,
                    ))
                    .child(tip(
                        div()
                            .id(SharedString::from(format!("profile-edit-{}", row.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_active))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                                this.cancel_pending_profile_click();
                                this.profiles.select(Some(&edit_id));
                                this.open_profile_editor(&edit_id, cx);
                                cx.notify();
                            }))
                            .child(icon("edit", 16.0, p.text_secondary)),
                        "编辑",
                        &p,
                    ))
                    .child(tip(
                        div()
                            .id(SharedString::from(format!("profile-duplicate-{}", row.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_active))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                cx.stop_propagation();
                                this.cancel_pending_profile_click();
                                this.profiles.select(Some(&duplicate_id));
                                this.duplicate_profile(&duplicate_id, cx);
                                cx.notify();
                            }))
                            .child(icon("copy", 16.0, p.text_secondary)),
                        "复制",
                        &p,
                    )),
            );
        tip(element, row_tip, p).into_any_element()
    }
}

/// Build the sidebar context menu overlay (rendered at root level).
impl GuiApp {
    pub(super) fn render_sidebar_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.sidebar_menu.as_ref()?;
        let profile_id = menu.profile_id.clone();
        let x = menu.x;
        let y = menu.y;
        let p = Palette::from_theme(&self.theme);
        let name = self.profile_display_name(&profile_id);
        let favorite = self
            .profile_summaries
            .iter()
            .find(|p| p.id == profile_id)
            .map(|p| p.favorite)
            .unwrap_or(false)
            || self.profiles.favorites.contains(&profile_id);
        let mut rows: Vec<AnyElement> = Vec::new();
        for action in dotterm_ui_kit::ProfileMenuAction::ALL {
            let is_default = self.settings.layout.default_profile.as_deref() == Some(profile_id.as_str());
            let label: String = if action == dotterm_ui_kit::ProfileMenuAction::ToggleFavorite {
                if favorite { "取消收藏" } else { "收藏" }.to_string()
            } else if action == dotterm_ui_kit::ProfileMenuAction::SetDefault && is_default {
                "默认终端".to_string()
            } else {
                match action {
                    dotterm_ui_kit::ProfileMenuAction::Connect => "连接".to_string(),
                    dotterm_ui_kit::ProfileMenuAction::Edit => "编辑".to_string(),
                    dotterm_ui_kit::ProfileMenuAction::Duplicate => "复制".to_string(),
                    dotterm_ui_kit::ProfileMenuAction::ToggleFavorite => String::new(),
                    dotterm_ui_kit::ProfileMenuAction::SetDefault => "设为默认终端".to_string(),
                }
            };
            let id = profile_id.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("menu-{action:?}-{id}")))
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .text_color(p.text_primary)
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.cancel_pending_profile_click();
                        this.on_profile_menu_action(action, id.clone(), window, cx);
                    }))
                    .child(SharedString::from(label))
                    .into_any_element(),
            );
        }
        let vw = self.viewport.0;
        let vh = self.viewport.1;
        let left = x.min(vw - 190.0).max(4.0);
        let top = y.min(vh - 190.0).max(4.0);
        Some(
            div()
                .id("sidebar-menu-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.sidebar_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.sidebar_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(176.))
                        .p(px(5.))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .rounded(px(9.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_default)
                        .shadow_md()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(5.))
                                .text_size(px(13.))
                                .text_color(p.text_muted)
                                .truncate()
                                .child(SharedString::from(name)),
                        )
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}
