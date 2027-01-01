//! Shared input controls (`docs/12-ui-design.md` §3): framed single-line
//! inputs, multi-line textareas, read-only fields and search inputs.

use rabby_theme::MetricsKey;
use gpui::{
    div, AnyElement, Entity, InteractiveElement as _, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use gpui_kit::base::input::{InputState, TextareaState};
use gpui_kit::TestSupportExt as _;

use super::super::icons::ui_icon_inline;
use super::super::util::{mono_font, rp, Palette};
use super::border_w;

/// Shared single-line input styling. `width: None` fills the parent; `height`
/// uses `0.0` as "use the metrics default" (`control.height`). Typography
/// always comes from `metrics.text.body`.
pub(in crate::gpu_app) struct InputBoxStyle {
    pub id: Option<SharedString>,
    pub width: Option<f32>,
    pub height: f32,
    pub invalid: bool,
    pub accent: bool,
    pub mono: bool,
    /// `false` renders a borderless inline input embedded in a framed bar.
    pub framed: bool,
    /// Optional accessible name for the input (`aria-label`).
    pub aria_label: Option<String>,
    /// Optional widget rendered inside the framed control on the right
    /// (e.g. reveal/regenerate icons for token inputs).
    pub end_slot: Option<AnyElement>,
}

impl Default for InputBoxStyle {
    fn default() -> Self {
        Self {
            id: None,
            width: None,
            height: 0.0,
            invalid: false,
            accent: false,
            mono: false,
            framed: true,
            aria_label: None,
            end_slot: None,
        }
    }
}

pub(in crate::gpu_app) fn input_box_styled(
    p: &Palette,
    entity: Option<Entity<InputState>>,
    style: InputBoxStyle,
) -> AnyElement {
    let InputBoxStyle {
        id,
        width,
        height,
        invalid,
        accent,
        mono,
        framed,
        aria_label,
        end_slot,
    } = style;
    let height = if height > 0.0 {
        height
    } else {
        p.metric(MetricsKey::ControlHeight)
    };
    let mut el = div().flex().items_center().min_w(rp(0.0));
    el = match width {
        Some(width) => el.w(rp(width)),
        None => el.w_full(),
    };
    el = el.h(rp(height));
    if framed {
        el = el
            .px(p.metric_rem(MetricsKey::InputPaddingX))
            .rounded(p.metric_rem(MetricsKey::RadiusSm))
            .bg(p.bg_surface)
            .border(border_w(p))
            .border_color(if invalid {
                p.danger
            } else if accent {
                p.accent
            } else {
                p.border_default
            });
    }
    el = el
        .text_size(p.text_metric(MetricsKey::TextBody))
        .text_color(p.text_primary);
    if mono {
        el = el.font_family(mono_font());
    }
    let accessibility_id = id.clone().or_else(|| {
        entity.as_ref().map(|input| {
            SharedString::from(format!("input-{}", input.entity_id()))
        })
    });
    let content = div()
        .flex_1()
        .min_w(rp(0.0))
        .overflow_hidden()
        .children(entity.map(|input| super::super::util::input_widget(&input)));
    let mut base = el.child(content);
    if let Some(slot) = end_slot {
        base = base.child(slot);
    }
    match accessibility_id {
        Some(id) => {
            let node = base
                .id(id.clone())
                .accessibility_id(id)
                .role(Role::TextInput)
                .test_support();
            match aria_label {
                Some(label) => node.aria_label(label).into_any_element(),
                None => node.into_any_element(),
            }
        }
        None => base.into_any_element(),
    }
}

pub(in crate::gpu_app) fn input_box(
    p: &Palette,
    entity: Option<Entity<InputState>>,
    width: f32,
    invalid: bool,
) -> AnyElement {
    input_box_styled(
        p,
        entity,
        InputBoxStyle {
            width: Some(width),
            invalid,
            ..Default::default()
        },
    )
}

/// Multi-line textarea with the same frame/typography as [`input_box_styled`].
pub(in crate::gpu_app) fn textarea_box(
    p: &Palette,
    entity: Option<Entity<TextareaState>>,
    style: InputBoxStyle,
) -> AnyElement {
    let InputBoxStyle {
        id,
        width,
        height,
        invalid,
        accent,
        mono,
        framed,
        aria_label: _,
        end_slot: _,
    } = style;
    let height = if height > 0.0 {
        height
    } else {
        p.metric(MetricsKey::TextareaMinHeight)
    };
    let mut el = div()
        .flex()
        .flex_col()
        .items_start()
        .min_w(rp(0.0));
    el = match width {
        Some(width) => el.w(rp(width)),
        None => el.w_full(),
    };
    el = el.h(rp(height));
    if framed {
        el = el
            .px(p.metric_rem(MetricsKey::InputPaddingX))
            .py(p.metric_rem(MetricsKey::InputPaddingY))
            .rounded(p.metric_rem(MetricsKey::RadiusSm))
            .bg(p.bg_surface)
            .border(border_w(p))
            .border_color(if invalid {
                p.danger
            } else if accent {
                p.accent
            } else {
                p.border_default
            });
    }
    el = el
        .text_size(p.text_metric(MetricsKey::TextBody))
        .text_color(p.text_primary)
        .overflow_hidden();
    if mono {
        el = el.font_family(mono_font());
    }
    let accessibility_id = id.clone().or_else(|| {
        entity.as_ref().map(|input| {
            SharedString::from(format!("textarea-{}", input.entity_id()))
        })
    });
    let content = div()
        .flex()
        .flex_1()
        .w_full()
        .min_w(rp(0.0))
        .min_h(rp(0.0))
        .items_start()
        .children(entity.map(|input| super::super::util::textarea_widget(&input)));
    match accessibility_id {
        Some(id) => el.id(id.clone()).accessibility_id(id).role(Role::TextInput).test_support().child(content).into_any_element(),
        None => el.child(content).into_any_element(),
    }
}

/// Read-only styled field (select trigger placeholders, masked tokens).
#[allow(dead_code)]
pub(in crate::gpu_app) fn readonly_field(
    p: &Palette,
    value: &str,
    placeholder: &str,
    width: Option<f32>,
    height: f32,
    invalid: bool,
    mono: bool,
) -> AnyElement {
    readonly_field_with_slot(p, value, placeholder, width, height, invalid, mono, None)
}

/// Read-only styled field with an optional trailing widget embedded inside the
/// frame (e.g. the reveal icon button affix of a masked secret field).
#[allow(dead_code)]
pub(in crate::gpu_app) fn readonly_field_with_slot(
    p: &Palette,
    value: &str,
    placeholder: &str,
    width: Option<f32>,
    height: f32,
    invalid: bool,
    mono: bool,
    end_slot: Option<AnyElement>,
) -> AnyElement {
    let height = if height > 0.0 {
        height
    } else {
        p.metric(MetricsKey::ControlHeight)
    };
    let (text, color) = if value.is_empty() {
        (placeholder.to_string(), p.text_muted)
    } else {
        (value.to_string(), p.text_primary)
    };
    let has_slot = end_slot.is_some();
    let mut el = div().flex().items_center().min_w(rp(0.0));
    el = match width {
        Some(width) => el.w(rp(width)),
        None => el.w_full(),
    };
    el = el.h(rp(height));
    el = if has_slot {
        el.pl(p.metric_rem(MetricsKey::InputPaddingX))
            .pr(p.metric_rem(MetricsKey::SpaceXs))
    } else {
        el.px(p.metric_rem(MetricsKey::InputPaddingX))
    };
    el = el
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(p.bg_surface)
        .border(border_w(p))
        .border_color(if invalid { p.danger } else { p.border_default })
        .overflow_hidden();
    if mono {
        el = el.font_family(mono_font());
    }
    el = el.child(
        div()
            .flex_1()
            .min_w(rp(0.0))
            .truncate()
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .line_height(p.text_metric(MetricsKey::LineHeightDesc))
            .text_color(color)
            .child(SharedString::from(text)),
    );
    if let Some(slot) = end_slot {
        el = el.child(slot);
    }
    el.into_any_element()
}

/// Input + optional 13px danger error message below it.
#[allow(dead_code)]
pub(in crate::gpu_app) fn text_input_control(
    p: &Palette,
    entity: Option<Entity<InputState>>,
    width: f32,
    error: Option<String>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(p.metric_rem(MetricsKey::SpaceXs))
        .w_full()
        .child(input_box(p, entity, width, error.is_some()))
        .children(error.map(|msg| {
            div()
                .text_size(p.text_metric(MetricsKey::TextDesc))
                .line_height(p.text_metric(MetricsKey::LineHeightDesc))
                .text_color(p.danger)
                .child(SharedString::from(msg))
        }))
        .into_any_element()
}

fn search_input_box_inner(
    p: &Palette,
    id: Option<SharedString>,
    entity: Option<Entity<InputState>>,
) -> AnyElement {
    let el = div()
        .flex()
        .items_center()
        .gap(p.metric_rem(MetricsKey::InputGap))
        .w_full()
        .h(p.metric_rem(MetricsKey::ControlHeight))
        .px(p.metric_rem(MetricsKey::InputPaddingX))
        .rounded(p.metric_rem(MetricsKey::RadiusSm))
        .bg(p.bg_surface)
        .border(border_w(p))
        .border_color(p.border_default);
    let content = (
        ui_icon_inline("search", p, p.text_secondary),
        div()
            .flex_1()
            .min_w(rp(0.0))
            .text_size(p.text_metric(MetricsKey::TextDesc))
            .text_color(p.text_primary)
            .children(entity.map(|input| super::super::util::input_widget(&input))),
    );
    match id {
        Some(id) => el.id(id.clone()).accessibility_id(id).role(Role::TextInput).test_support().child(content.0).child(content.1).into_any_element(),
        None => el.child(content.0).child(content.1).into_any_element(),
    }
}

pub(in crate::gpu_app) fn search_input_box_with_id(
    p: &Palette,
    id: impl Into<SharedString>,
    entity: Option<Entity<InputState>>,
) -> AnyElement {
    search_input_box_inner(p, Some(id.into()), entity)
}
