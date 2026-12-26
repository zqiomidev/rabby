//! Tabby-style connection selector dropdown (reference screenshot
//! `ScreenShot_2026-12-26_112252_654.png` + `selectorModal.component.*`):
//! large search box on top, grouped list (最近 / PC / SSH / 远程 / 内置 / 其他), selected-row blue highlight with `BACKSPACE` / `ENTER →` badges,
//! `清除最近使用的配置` row, open-folder footer action, right-click menu for
//! external editing / default terminal, and quick-connect rows
//! (`连接到 "<输入>"...`) appended while the query is non-empty.
//!
//! The panel floats below the top bar without a dark full-screen scrim (the
//! page stays visible), matching Tabby; clicking outside or Esc closes it.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement as _,
    Styled as _,
};
use dotterm_theme::Color;
use dotterm_ui_kit::{PickerGroup, PickerItem, PickerRow};

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color, ShellIconKind};
use super::util::Palette;
use super::{GuiApp, PickerMenu, TOP_BAR_HEIGHT};
use crate::i18n::t;

const PICKER_WIDTH: f32 = 500.0;
const PICKER_SEARCH_HEIGHT: f32 = 44.0;
const PICKER_ROW_HEIGHT: f32 = 38.0;
const PICKER_FOOTER_HEIGHT: f32 = 34.0;
const PICKER_MENU_WIDTH: f32 = 190.0;
const PICKER_MENU_ROW_HEIGHT: f32 = 30.0;

enum RenderRow {
    Header(PickerGroup),
    Profile {
        index: usize,
        item: PickerItem,
        icon_kind: ShellIconKind,
        icon_color: Option<Color>,
        custom_svg: Option<String>,
        editable: bool,
    },
    Quick {
        index: usize,
        id: String,
        kind: String,
        title: String,
        description: String,
    },
    ClearRecent,
}

impl GuiApp {
    fn picker_description(&self, item: &PickerItem) -> String {
        if !item.description.is_empty() {
            return item.description.clone();
        }
        let id = &item.id;
        if let Some(meta) = self.profile_meta.get(id) {
            if let Some(host) = &meta.host {
                if let Some(port) = meta.port {
                    return format!("{host}:{port}");
                }
                return host.clone();
            }
            if let Some(shell) = &meta.shell {
                return shell.clone();
            }
        }
        if let Some(conn) = self.connection_info.get(id) {
            if let Some(host) = &conn.host {
                if let Some(port) = conn.port {
                    return format!("{host}:{port}");
                }
                return host.clone();
            }
            if let Some(device) = &conn.device {
                return device.clone();
            }
        }
        id.to_string()
    }

    pub(super) fn render_picker_overlay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let selected = self.picker.selected;
        let query_empty = self.picker.query.trim().is_empty();
        let has_recent = !self.recent_profiles.is_empty();
        let query = self.picker.query.clone();

        // Snapshot visible rows before building elements so listeners can
        // borrow `self` mutably.
        let raw_rows: Vec<OwnedRow> = self
            .picker
            .rows()
            .into_iter()
            .enumerate()
            .map(|(index, row)| match row {
                PickerRow::Profile(item) => OwnedRow::Profile(index, item.clone()),
                PickerRow::Quick(item) => OwnedRow::Quick {
                    index,
                    id: item.id.clone(),
                    kind: item.kind.clone(),
                    title: item.title_for(&query),
                    description: item.description.clone(),
                },
            })
            .collect();

        let mut render_rows: Vec<RenderRow> = Vec::new();
        let mut last_group: Option<PickerGroup> = None;
        for raw in &raw_rows {
            match raw {
                OwnedRow::Profile(index, item) => {
                    if last_group != Some(item.group) {
                        last_group = Some(item.group);
                        render_rows.push(RenderRow::Header(item.group));
                    }
                    let meta = self.profile_meta.get(&item.id);
                    let icon_kind = kind_for(&item.id, &item.name, &item.badge, meta, None);
                    let icon_color = parse_icon_color(meta);
                    let custom_svg = meta.and_then(|m| m.custom_icon_svg.clone());
                    let editable = *index == selected && self.picker.can_edit_selection();
                    let mut item = item.clone();
                    item.description = self.picker_description(&item);
                    render_rows.push(RenderRow::Profile {
                        index: *index,
                        item,
                        icon_kind,
                        icon_color,
                        custom_svg,
                        editable,
                    });
                }
                OwnedRow::Quick {
                    index,
                    id,
                    kind,
                    title,
                    description,
                } => {
                    render_rows.push(RenderRow::Quick {
                        index: *index,
                        id: id.clone(),
                        kind: kind.clone(),
                        title: title.clone(),
                        description: description.clone(),
                    });
                }
            }
        }
        // Tabby shows "清除最近使用的配置" right after the 最近 group.
        if query_empty && has_recent {
            if let Some(pos) = render_rows.iter().rposition(|row| {
                matches!(
                    row,
                    RenderRow::Profile { item, .. } if item.group == PickerGroup::Recent
                )
            }) {
                render_rows.insert(pos + 1, RenderRow::ClearRecent);
            }
        }

        let mut list: Vec<AnyElement> = Vec::new();
        for row in render_rows {
            match row {
                RenderRow::Header(group) => {
                    list.push(
                        div()
                            .px(px(18.))
                            .pt(px(12.))
                            .pb(px(6.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text_secondary)
                            .child(SharedString::from(t(group.locale_key())))
                            .into_any_element(),
                    );
                }
                RenderRow::Profile {
                    index,
                    item,
                    icon_kind,
                    icon_color,
                    custom_svg,
                    editable,
                } => {
                    let is_selected = index == selected;
                    let click_id = item.id.clone();
                    let right_id = item.id.clone();
                    let name_color = if is_selected { p.text_inverse } else { p.text_primary };
                    let desc_color = if is_selected { p.text_inverse } else { p.text_muted };
                    let mut el = div()
                        .id(SharedString::from(format!("picker-{}-{}", index, item.id)))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .w_full()
                        .h(px(PICKER_ROW_HEIGHT))
                        .px(px(16.))
                        .bg(if is_selected { p.bg_selection } else { p.bg_elevated })
                        .hover(move |s| {
                            if is_selected {
                                s.bg(p.bg_selection)
                            } else {
                                s.bg(p.bg_hover)
                            }
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_profile_picker(window, cx);
                            this.open_picked_profile(click_id.clone(), cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                                this.picker_menu = Some(PickerMenu {
                                    profile_id: right_id.clone(),
                                    x: f32::from(ev.position.x),
                                    y: f32::from(ev.position.y),
                                });
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(20.))
                                .h(px(20.))
                                .flex_shrink_0()
                                .child(shell_badge(
                                    icon_kind,
                                    19.0,
                                    Some(&self.theme),
                                    icon_color,
                                    custom_svg.as_deref(),
                                )),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(190.))
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(name_color)
                                .child(SharedString::from(item.name.clone())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(13.))
                                .text_color(desc_color)
                                .child(SharedString::from(item.description.clone())),
                        );
                    if is_selected && editable {
                        el = el.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .px(px(6.))
                                .h(px(22.))
                                .rounded(px(3.))
                                .bg(p.bg_canvas)
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from("BACKSPACE"))
                                .child(icon("edit", 11.0, p.text_primary)),
                        );
                    }
                    if is_selected {
                        el = el.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .px(px(6.))
                                .h(px(22.))
                                .rounded(px(3.))
                                .bg(p.bg_canvas)
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from("ENTER →")),
                        );
                    }
                    list.push(el.into_any_element());
                }
                RenderRow::Quick {
                    index,
                    id,
                    kind,
                    title,
                    description,
                } => {
                    let is_selected = index == selected;
                    let name_color = if is_selected { p.text_inverse } else { p.text_primary };
                    let desc_color = if is_selected { p.text_inverse } else { p.text_muted };
                    let click_kind = kind.clone();
                    let click_query = query.clone();
                    let mut el = div()
                        .id(SharedString::from(format!("picker-{index}-{id}")))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .w_full()
                        .h(px(PICKER_ROW_HEIGHT))
                        .px(px(16.))
                        .bg(if is_selected { p.bg_selection } else { p.bg_elevated })
                        .hover(move |s| {
                            if is_selected {
                                s.bg(p.bg_selection)
                            } else {
                                s.bg(p.bg_hover)
                            }
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_profile_picker(window, cx);
                            this.quick_connect_from_picker(click_kind.clone(), click_query.clone(), cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(20.))
                                .h(px(20.))
                                .flex_shrink_0()
                                .child(icon("arrow-right", 15.0, name_color)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(240.))
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(name_color)
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(13.))
                                .text_color(desc_color)
                                .child(SharedString::from(description)),
                        );
                    if is_selected {
                        el = el.child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .px(px(6.))
                                .h(px(22.))
                                .rounded(px(3.))
                                .bg(p.bg_canvas)
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from("ENTER →")),
                        );
                    }
                    list.push(el.into_any_element());
                }
                RenderRow::ClearRecent => {
                    list.push(
                        div()
                            .id("picker-clear-recent")
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .w_full()
                            .h(px(PICKER_ROW_HEIGHT))
                            .px(px(16.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover))
                            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                this.clear_recent_profiles();
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(18.))
                                    .h(px(18.))
                                    .flex_shrink_0()
                                    .child(icon("rotate", 16.0, p.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(t("picker.clear_recent"))),
                            )
                            .into_any_element(),
                    );
                }
            }
        }

        if list.is_empty() {
            list.push(
                div()
                    .px(px(18.))
                    .py(px(18.))
                    .text_size(px(13.))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("picker.no_matching")))
                    .into_any_element(),
            );
        }

        let folder_button = div()
            .id("picker-open-folder")
            .flex()
            .items_center()
            .gap(px(7.))
            .flex_1()
            .h_full()
            .px(px(14.))
            .cursor_pointer()
            .hover(|s| s.bg(p.bg_hover))
            .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                this.open_profiles_folder(cx);
            }))
            .child(icon("folder", 15.0, p.text_secondary))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child(SharedString::from(t("picker.open_folder"))),
            );
        let footer = div()
            .flex()
            .items_center()
            .h(px(PICKER_FOOTER_HEIGHT))
            .flex_shrink_0()
            .border_t_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(folder_button);

        let width = PICKER_WIDTH.min((vw - 16.0).max(240.0));
        let left = ((vw - width) / 2.0).clamp(8.0, (vw - width - 8.0).max(8.0));
        let max_h = (vh - TOP_BAR_HEIGHT - 10.0).clamp(220.0, 700.0);
        let search_input = self.picker_input.clone();

        div()
            .id("picker-backdrop")
            .absolute()
            .left(px(0.))
            .top(px(0.))
            .w(px(vw))
            .h(px(vh))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                    this.close_profile_picker(window, cx);
                }),
            )
            .child(
                div()
                    .id("picker-panel")
                    .absolute()
                    .top(px(TOP_BAR_HEIGHT))
                    .left(px(left))
                    .w(px(width))
                    .max_h(px(max_h))
                    .flex()
                    .flex_col()
                    .rounded(px(4.))
                    .bg(p.bg_elevated)
                    .border_1()
                    .border_color(p.border_default)
                    .shadow_md()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // Large search input with the blue focus border like Tabby.
                    .child(
                        div()
                            .h(px(PICKER_SEARCH_HEIGHT))
                            .w_full()
                            .flex()
                            .items_center()
                            .px(px(14.))
                            .flex_shrink_0()
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.accent)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(16.))
                                    .text_color(p.text_primary)
                                    .children(search_input.map(|input| super::util::input_widget(&input))),
                            ),
                    )
                    .child(
                        div()
                            .id("picker-list")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .pb(px(8.))
                            .children(list),
                    )
                    .child(footer),
            )
            .into_any_element()
    }

    /// Right-click context menu for a Profile row in the selector.
    pub(super) fn render_picker_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.picker_menu.clone()?;
        if !self.profile_picker_open {
            return None;
        }
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let edit_id = menu.profile_id.clone();
        let default_id = menu.profile_id.clone();
        let height = PICKER_MENU_ROW_HEIGHT * 2.0 + 10.0;
        let left = menu.x.min(vw - PICKER_MENU_WIDTH - 4.0).max(4.0);
        let top = menu.y.min(vh - height - 4.0).max(4.0);
        let row = |id: &'static str, icon_name: &'static str, label: String, p: Palette| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(PICKER_MENU_ROW_HEIGHT))
                .px(px(10.))
                .rounded(px(5.))
                .text_size(px(13.))
                .text_color(p.text_primary)
                .cursor_pointer()
                .hover(|s| s.bg(p.bg_hover))
                .child(icon(icon_name, 15.0, p.text_secondary))
                .child(SharedString::from(label))
        };
        Some(
            div()
                .id("picker-menu-backdrop")
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(vw))
                .h(px(vh))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.picker_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &gpui::MouseDownEvent, _window, cx| {
                        this.picker_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(PICKER_MENU_WIDTH))
                        .p(px(5.))
                        .flex()
                        .flex_col()
                        .rounded(px(8.))
                        .bg(p.bg_elevated)
                        .border_1()
                        .border_color(p.border_default)
                        .shadow_md()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .child(
                            row(
                                "picker-menu-edit",
                                "edit",
                                t("picker.edit_file"),
                                p,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_profile_picker(window, cx);
                                this.open_profile_in_editor(&edit_id.clone(), cx);
                            })),
                        )
                        .child(
                            row(
                                "picker-menu-set-default",
                                "terminal",
                                t("picker.set_default"),
                                p,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_profile_picker(window, cx);
                                this.set_default_profile(&default_id.clone(), cx);
                                this.focus_terminal(window, cx);
                            })),
                        ),
                )
                .into_any_element(),
        )
    }
}

enum OwnedRow {
    Profile(usize, PickerItem),
    Quick {
        index: usize,
        id: String,
        kind: String,
        title: String,
        description: String,
    },
}
