//! Tabby-style connection selector dropdown: search box on top, grouped
//! Profile list (最近 / PC / SSH / 远程) with selected blue row + keyboard hint
//! badges, `清除最近使用的配置`, and a Built-in section with connection templates.

use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use dotterm_ui_kit::PickerGroup;

use super::icons::icon;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color};
use super::util::{tip, Palette};
use super::{GuiApp, TOP_BAR_HEIGHT};
use crate::editor_logic::connection_templates_localized;
use crate::i18n::{t, t_args};

const PICKER_WIDTH: f32 = 500.0;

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
                let meta = self.profile_meta.get(&item.id);
                let icon_kind = kind_for(&item.id, &item.name, &item.badge, meta, None);
                let icon_color = parse_icon_color(meta);
                let custom_svg = meta.and_then(|m| m.custom_icon_svg.clone());
                let description = self.picker_description(&item.id);
                let row_tip = format!("{} · {}", item.name, item.badge);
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
                list.push(tip(row, row_tip, &p).into_any_element());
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

        // Built-in connection templates (copyable YAML skeletons).
        let q = self.picker.query.trim().to_lowercase();
        let templates: Vec<(&str, String, &str)> = connection_templates_localized()
            .into_iter()
            .filter(|(kind, label, _)| {
                q.is_empty()
                    || label.to_lowercase().contains(&q)
                    || kind.contains(&q)
                    || "built-in".contains(&q)
            })
            .collect();
        if !templates.is_empty() {
            list.push(
                div()
                    .px(px(20.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(SharedString::from("Built-in"))
                    .into_any_element(),
            );
            for (kind, label, _glyph) in templates {
                let kind_owned = kind.to_string();
                let template_badge = match kind {
                    "ssh" => "SSH",
                    "wsl" => "WSL",
                    "telnet" => "TELNET",
                    "serial" => "SERIAL",
                    _ => "LOCAL",
                };
                let icon_kind = kind_for(kind, &label, template_badge, None, Some(kind));
                let row = div()
                    .id(SharedString::from(format!("new-connection-{kind}")))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .w_full()
                    .h(px(36.))
                    .px(px(20.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.close_profile_picker(window, cx);
                        this.open_new_connection_editor(&kind_owned, window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(20.))
                            .h(px(20.))
                            .flex_shrink_0()
                            .child(shell_badge(icon_kind, 19.0, Some(&self.theme), None, None)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(SharedString::from(label.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(13.))
                            .text_color(p.text_muted)
                            .child(SharedString::from(kind.to_string())),
                    );
                list.push(
                    tip(row, t_args("picker.new_profile", &[("label", label.to_string())]), &p)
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
                    ),
            )
            .into_any_element()
    }
}
