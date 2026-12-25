//! Tabby-style Profile selector dropdown: search box on top, grouped
//! connectable terminal Profile list (最近 / 收藏 / PC / SSH / 远程 / 其他) with
//! selected row highlight + keyboard hints, `清除最近使用的配置`, open-folder
//! footer action, and a small right-click menu per row (edit YAML externally /
//! set default terminal). Connection templates are gone — the selector only
//! lists real connectable Profiles.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use dotterm_ui_kit::PickerGroup;

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color};
use super::util::Palette;
use super::{GuiApp, PickerMenu, TOP_BAR_HEIGHT};
use crate::i18n::t;

const PICKER_WIDTH: f32 = 500.0;
const PICKER_FOOTER_HEIGHT: f32 = 34.0;
const PICKER_MENU_WIDTH: f32 = 190.0;
const PICKER_MENU_ROW_HEIGHT: f32 = 30.0;

impl GuiApp {
    fn picker_description(&self, id: &str) -> String {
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
        id.to_string()
    }

    pub(super) fn render_picker_overlay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::from_theme(&self.theme);
        let (vw, vh) = self.viewport;
        let grouped = self
            .picker
            .grouped()
            .into_iter()
            .map(|(group, items)| {
                (
                    group,
                    items
                        .into_iter()
                        .map(|item| (item.clone(), self.picker.filtered_index_of(&item.id)))
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        let selected = self.picker.selected;
        let query_empty = self.picker.query.trim().is_empty();
        let has_recent = !self.recent_profiles.is_empty();

        let mut list: Vec<AnyElement> = Vec::new();
        for (group, items) in grouped {
            list.push(
                div()
                    .px(px(20.))
                    .pt(px(10.))
                    .pb(px(4.))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from(group.label()))
                    .into_any_element(),
            );
            for (item, index) in items {
                let is_selected = index == Some(selected);
                let click_id = item.id.clone();
                let right_id = item.id.clone();
                let meta = self.profile_meta.get(&item.id);
                let icon_kind = kind_for(&item.id, &item.name, &item.badge, meta, None);
                let icon_color = parse_icon_color(meta);
                let custom_svg = meta.and_then(|m| m.custom_icon_svg.clone());
                let description = self.picker_description(&item.id);
                let mut row = div()
                    .id(SharedString::from(format!("picker-{}", item.id)))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .w_full()
                    .h(px(36.))
                    .px(px(20.))
                    .bg(if is_selected { p.bg_selection } else { p.bg_elevated })
                    .hover(|s| s.bg(if is_selected { p.bg_selection } else { p.bg_hover }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.close_profile_picker(window, cx);
                        this.open_session_for_profile(&click_id.clone(), cx);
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
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(item.name.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(13.))
                            .text_color(if is_selected { p.text_secondary } else { p.text_muted })
                            .child(SharedString::from(description)),
                    );
                if is_selected {
                    row = row
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .px(px(6.))
                                .h(px(22.))
                                .rounded(px(3.))
                                .bg(p.bg_canvas)
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from("BACKSPACE")),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .px(px(6.))
                                .h(px(22.))
                                .rounded(px(3.))
                                .bg(p.bg_canvas)
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(SharedString::from("ENTER →")),
                        );
                }
                list.push(row.into_any_element());
            }
            // Tabby shows a "clear recent" row at the end of the 最近 group.
            if group == PickerGroup::Recent && query_empty && has_recent {
                list.push(
                    div()
                        .id("picker-clear-recent")
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .w_full()
                        .h(px(36.))
                        .px(px(20.))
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

        if list.is_empty() {
            list.push(
                div()
                    .px(px(20.))
                    .py(px(16.))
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
                    // Search box (blue focus border like Tabby).
                    .child(
                        div()
                            .h(px(38.))
                            .w_full()
                            .flex()
                            .items_center()
                            .px(px(10.))
                            .flex_shrink_0()
                            .bg(p.bg_surface)
                            .border_1()
                            .border_color(p.accent)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(13.))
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
        let external_id = menu.profile_id.clone();
        let default_id = menu.profile_id.clone();
        let external_configured =
            crate::external_open::external_editor_configured(self.settings.editor.as_deref());
        let row_count = if external_configured { 3.0 } else { 2.0 };
        let height = PICKER_MENU_ROW_HEIGHT * row_count + 10.0;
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
                                this.open_profile_in_editor(&edit_id.clone(), window, cx);
                            })),
                        )
                        .children(external_configured.then(|| {
                            row(
                                "picker-menu-edit-external",
                                "external",
                                t("picker.edit_external"),
                                p,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_profile_picker(window, cx);
                                this.open_profile_in_external_editor(&external_id.clone(), cx);
                            }))
                        }))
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
