//! Tabby-style connection selector dropdown (reference screenshot
//! `ScreenShot_2026-12-26_112252_654.png` + `selectorModal.component.*`):
//! large search box on top, grouped list (最近 / PC / SSH / 远程 / 内置 / 其他), selected-row blue highlight with `BACKSPACE` / `ENTER →` badges,
//! `清除最近使用的配置` row, and quick-connect rows
//! (`连接到 "<输入>"...`) appended while the query is non-empty. No context menu.
//!
//! The panel floats below the top bar without a dark full-screen scrim (the
//! page stays visible), matching Tabby; clicking outside or Esc closes it.
//! There is no "open config folder" action in the selector (folder entries
//! live in Settings → About & Help / Config File).

use gpui::{
    div, px, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use rabby_theme::{Color, MetricsKey};
use rabby_ui_kit::{PickerGroup, PickerItem, PickerRow};

use super::icons::ui_icon_inline;
use super::profile_icons::{badge as shell_badge, kind_for, parse_icon_color, ShellIconKind};
use super::widgets::*;
use super::util::rp;
use super::GuiApp;
use crate::i18n::t;

enum RenderRow {
    Header { label: String },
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
        let p = self.palette();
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
        let mut last_group: Option<(PickerGroup, String)> = None;
        for raw in &raw_rows {
            match raw {
                OwnedRow::Profile(index, item) => {
                    let group_label = if item.group_label.trim().is_empty() {
                        t(item.group.locale_key()).to_string()
                    } else {
                        item.group_label.clone()
                    };
                    if last_group.as_ref() != Some(&(item.group, group_label.clone())) {
                        last_group = Some((item.group, group_label.clone()));
                        render_rows.push(RenderRow::Header { label: group_label });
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

        let row_height = p.metric_rem(MetricsKey::ListRowHeight);
        let row_padding_x = p.metric_rem(MetricsKey::ListRowPaddingX);
        let row_gap = p.metric_rem(MetricsKey::SpaceSm);

        let mut list: Vec<AnyElement> = Vec::new();
        for row in render_rows {
            match row {
                RenderRow::Header { label } => {
                    list.push(
                        div()
                            .px(row_padding_x)
                            .pt(p.metric_rem(MetricsKey::SpaceSm))
                            .pb(p.metric_rem(MetricsKey::SpaceXs))
                            .text_size(p.text_metric(MetricsKey::TextDesc))
                            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child(SharedString::from(label))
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
                    let name_color = if is_selected { p.text_inverse } else { p.text_primary };
                    let desc_color = if is_selected { p.text_inverse } else { p.text_muted };
                    let mut el = div()
                        .id(SharedString::from(format!("picker-{}-{}", index, item.id)))
                        .flex()
                        .items_center()
                        .gap(row_gap)
                        .w_full()
                        .h(row_height)
                        .px(row_padding_x)
                        .rounded(p.metric_rem(MetricsKey::RadiusMd))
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
                            this.open_picked_profile(click_id.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(p.metric_rem(MetricsKey::IconSizeNav))
                                .h(p.metric_rem(MetricsKey::IconSizeNav))
                                .flex_shrink_0()
                                .child(shell_badge(icon_kind, Some(&self.theme),
                                    icon_color,
                                    custom_svg.as_deref(),
                                )),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(p.metric_rem(MetricsKey::SelectWidth))
                                .truncate()
                                .text_size(p.text_metric(MetricsKey::TextBody))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(name_color)
                                .child(SharedString::from(item.name.clone())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .truncate()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(desc_color)
                                .child(SharedString::from(item.description.clone())),
                        );
                    if is_selected && editable {
                        el = el.child(key_badge(&p, "BACKSPACE", Some("edit")));
                    }
                    if is_selected {
                        el = el.child(key_badge(&p, "ENTER →", None));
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
                        .gap(row_gap)
                        .w_full()
                        .h(row_height)
                        .px(row_padding_x)
                        .rounded(p.metric_rem(MetricsKey::RadiusMd))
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
                                .w(p.metric_rem(MetricsKey::IconSizeNav))
                                .h(p.metric_rem(MetricsKey::IconSizeNav))
                                .flex_shrink_0()
                                .child(ui_icon_inline("arrow-right", &p, name_color)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w(p.metric_rem(MetricsKey::ControlWidth))
                                .truncate()
                                .text_size(p.text_metric(MetricsKey::TextBody))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(name_color)
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(gpui::rems(0.0))
                                .truncate()
                                .text_size(p.text_metric(MetricsKey::TextDesc))
                                .text_color(desc_color)
                                .child(SharedString::from(description)),
                        );
                    if is_selected {
                        el = el.child(key_badge(&p, "ENTER →", None));
                    }
                    list.push(el.into_any_element());
                }
                RenderRow::ClearRecent => {
                    list.push(
                        div()
                            .id("picker-clear-recent")
                            .flex()
                            .items_center()
                            .gap(row_gap)
                            .w_full()
                            .h(row_height)
                            .px(row_padding_x)
                            .rounded(p.metric_rem(MetricsKey::RadiusMd))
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
                                    .w(p.metric_rem(MetricsKey::IconSizeInline))
                                    .h(p.metric_rem(MetricsKey::IconSizeInline))
                                    .flex_shrink_0()
                                    .child(ui_icon_inline("rotate", &p, p.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(gpui::rems(0.0))
                                    .truncate()
                                    .text_size(p.text_metric(MetricsKey::TextDesc))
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
                    .px(row_padding_x)
                    .py(p.metric_rem(MetricsKey::SpaceLg))
                    .text_size(p.text_metric(MetricsKey::TextDesc))
                    .text_color(p.text_muted)
                    .child(SharedString::from(t("picker.no_matching")))
                    .into_any_element(),
            );
        }

        let search_input = self.picker_input.clone();
        let search_panel = input_box_styled(
            &p,
            search_input,
            InputBoxStyle {
                accent: true,
                ..Default::default()
            },
        );
        let list_max_height = Dialog::body_max_height(
            &p,
            false,
            p.metric(MetricsKey::ControlHeight) + p.metric(MetricsKey::SpaceSm),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(p.metric_rem(MetricsKey::SpaceSm))
            .w_full()
            .child(div().flex_shrink_0().child(search_panel))
            .child(
                div()
                    .id("picker-list")
                    .max_h(rp(list_max_height))
                    .overflow_y_scroll()
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_shrink_0()
                            .w_full()
                            .children(list),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .pt(p.metric_rem(MetricsKey::SpaceXs))
                    .border_t(p.metric_rem(MetricsKey::BorderWidth))
                    .border_color(p.border_subtle)
                    .child(
                        div()
                            .id("picker-manage-config")
                            .flex()
                            .items_center()
                            .gap(row_gap)
                            .w_full()
                            .h(row_height)
                            .px(row_padding_x)
                            .rounded(p.metric_rem(MetricsKey::RadiusMd))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.bg_hover))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_profile_picker(window, cx);
                                this.open_section(super::settings::SettingsPage::Connections, window, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(p.metric_rem(MetricsKey::IconSizeInline))
                                    .h(p.metric_rem(MetricsKey::IconSizeInline))
                                    .flex_shrink_0()
                                    .child(ui_icon_inline("copy", &p, p.text_secondary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(gpui::rems(0.0))
                                    .truncate()
                                    .text_size(p.text_metric(MetricsKey::TextDesc))
                                    .text_color(p.text_primary)
                                    .child(SharedString::from(t("picker.manage_config"))),
                            ),
                    ),
            );
        let top_bar_h = self.top_bar_height();
        let max_height = (vh - top_bar_h - p.metric(MetricsKey::SpaceSm) * 2.0)
            .min(p.metric(MetricsKey::DialogMaxHeight));
        Dialog::new("picker-panel")
            .top(top_bar_h)
            .width(DialogWidth::Overlay)
            .max_height(max_height)
            .body(body)
            .on_close(|this, window, cx| {
                this.close_profile_picker(window, cx);
            })
            .on_backdrop(|this, event, window, cx| {
                // The backdrop occludes (`BlockMouse`) the top-bar selector
                // button, so clicking it while the picker is open reaches this
                // handler instead of the button's own click listener. Close in
                // every case (including `on_trigger`), otherwise repeat clicks
                // leave the picker open instead of collapsing it.
                let (x, y, w, h) = this.picker_button_rect();
                let pos = event.position;
                let on_trigger = pos.x >= px(x)
                    && pos.x <= px(x + w)
                    && pos.y >= px(y)
                    && pos.y <= px(y + h);
                let _ = on_trigger;
                this.close_profile_picker(window, cx);
            })
            .render(&p, vw, vh, cx)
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

