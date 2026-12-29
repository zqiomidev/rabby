//! Numeric design tokens (`kind: theme` → `metrics:`) from `docs/07-theme-design.md` §2.7.
//!
//! Every visible UI size (icons, spacing, radii, control/list/dialog/overlay
//! dimensions and typography) comes from these keys. Themes may override any
//! subset; missing keys fall back to [`MetricsKey::default_value`].

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::ThemeError;

/// Numeric size/typography token keys in documented order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MetricsKey {
    #[serde(rename = "icon.size.nav")]
    IconSizeNav,
    #[serde(rename = "icon.size.inline")]
    IconSizeInline,
    #[serde(rename = "icon.size.nav_item")]
    IconSizeNavItem,
    #[serde(rename = "space.xxs")]
    SpaceXxs,
    #[serde(rename = "space.xs")]
    SpaceXs,
    #[serde(rename = "space.sm")]
    SpaceSm,
    #[serde(rename = "space.md")]
    SpaceMd,
    #[serde(rename = "space.lg")]
    SpaceLg,
    #[serde(rename = "space.xl")]
    SpaceXl,
    #[serde(rename = "radius.sm")]
    RadiusSm,
    #[serde(rename = "radius.md")]
    RadiusMd,
    #[serde(rename = "radius.lg")]
    RadiusLg,
    #[serde(rename = "radius.full")]
    RadiusFull,
    #[serde(rename = "border.width")]
    BorderWidth,
    #[serde(rename = "scrollbar.width")]
    ScrollbarWidth,
    #[serde(rename = "content.max_width")]
    ContentMaxWidth,
    #[serde(rename = "nav.width")]
    NavWidth,
    #[serde(rename = "nav.item_height")]
    NavItemHeight,
    #[serde(rename = "nav.padding_x")]
    NavPaddingX,
    #[serde(rename = "nav.gap")]
    NavGap,
    #[serde(rename = "row.min_height")]
    RowMinHeight,
    #[serde(rename = "row.padding_y")]
    RowPaddingY,
    #[serde(rename = "card.padding_x")]
    CardPaddingX,
    #[serde(rename = "card.padding_y")]
    CardPaddingY,
    #[serde(rename = "card.gap")]
    CardGap,
    #[serde(rename = "control.height")]
    ControlHeight,
    #[serde(rename = "control.width")]
    ControlWidth,
    #[serde(rename = "control.width_wide")]
    ControlWidthWide,
    #[serde(rename = "control.width_numeric")]
    ControlWidthNumeric,
    #[serde(rename = "select.width")]
    SelectWidth,
    #[serde(rename = "input.padding_x")]
    InputPaddingX,
    #[serde(rename = "input.padding_y")]
    InputPaddingY,
    #[serde(rename = "input.gap")]
    InputGap,
    #[serde(rename = "textarea.min_height")]
    TextareaMinHeight,
    #[serde(rename = "button.padding_x")]
    ButtonPaddingX,
    #[serde(rename = "icon_button.size")]
    IconButtonSize,
    #[serde(rename = "icon_button.size_small")]
    IconButtonSizeSmall,
    #[serde(rename = "icon_button.size_large")]
    IconButtonSizeLarge,
    #[serde(rename = "toggle.width")]
    ToggleWidth,
    #[serde(rename = "toggle.height")]
    ToggleHeight,
    #[serde(rename = "toggle.knob")]
    ToggleKnob,
    #[serde(rename = "toggle.inset")]
    ToggleInset,
    #[serde(rename = "checkbox.size")]
    CheckboxSize,
    #[serde(rename = "checkbox.gap")]
    CheckboxGap,
    #[serde(rename = "checkbox.row_height")]
    CheckboxRowHeight,
    #[serde(rename = "dropdown.row_height")]
    DropdownRowHeight,
    #[serde(rename = "dropdown.row_height_description")]
    DropdownRowHeightDescription,
    #[serde(rename = "dropdown.row_padding_x")]
    DropdownRowPaddingX,
    #[serde(rename = "dropdown.row_padding_y")]
    DropdownRowPaddingY,
    #[serde(rename = "dropdown.padding")]
    DropdownPadding,
    #[serde(rename = "dropdown.offset_y")]
    DropdownOffsetY,
    #[serde(rename = "dropdown.max_height")]
    DropdownMaxHeight,
    #[serde(rename = "tab.height")]
    TabHeight,
    #[serde(rename = "tab.font_size")]
    TabFontSize,
    #[serde(rename = "tab.gap")]
    TabGap,
    #[serde(rename = "tab.padding_x")]
    TabPaddingX,
    #[serde(rename = "tab.underline_height")]
    TabUnderlineHeight,
    #[serde(rename = "tab.dot")]
    TabDot,
    #[serde(rename = "badge.height")]
    BadgeHeight,
    #[serde(rename = "badge.padding_x")]
    BadgePaddingX,
    #[serde(rename = "badge.font_size")]
    BadgeFontSize,
    #[serde(rename = "key_badge.height")]
    KeyBadgeHeight,
    #[serde(rename = "key_badge.padding_x")]
    KeyBadgePaddingX,
    #[serde(rename = "key_badge.gap")]
    KeyBadgeGap,
    #[serde(rename = "key_badge.font_size")]
    KeyBadgeFontSize,
    #[serde(rename = "chip.height")]
    ChipHeight,
    #[serde(rename = "chip.padding_x")]
    ChipPaddingX,
    #[serde(rename = "chip.gap")]
    ChipGap,
    #[serde(rename = "chip.font_size")]
    ChipFontSize,
    #[serde(rename = "list.row_height")]
    ListRowHeight,
    #[serde(rename = "list.group_height")]
    ListGroupHeight,
    #[serde(rename = "list.row_padding_x")]
    ListRowPaddingX,
    #[serde(rename = "list.card_padding")]
    ListCardPadding,
    #[serde(rename = "list.action_size")]
    ListActionSize,
    #[serde(rename = "list.action_gap")]
    ListActionGap,
    #[serde(rename = "dialog.width_small")]
    DialogWidthSmall,
    #[serde(rename = "dialog.width_medium")]
    DialogWidthMedium,
    #[serde(rename = "dialog.width_large")]
    DialogWidthLarge,
    #[serde(rename = "dialog.max_height")]
    DialogMaxHeight,
    #[serde(rename = "dialog.padding_x")]
    DialogPaddingX,
    #[serde(rename = "dialog.padding_y")]
    DialogPaddingY,
    #[serde(rename = "dialog.header_height")]
    DialogHeaderHeight,
    #[serde(rename = "dialog.footer_height")]
    DialogFooterHeight,
    #[serde(rename = "dialog.gap")]
    DialogGap,
    #[serde(rename = "dialog.title_size")]
    DialogTitleSize,
    #[serde(rename = "overlay.width")]
    OverlayWidth,
    #[serde(rename = "overlay.dim_alpha")]
    OverlayDimAlpha,
    #[serde(rename = "tooltip.padding_x")]
    TooltipPaddingX,
    #[serde(rename = "tooltip.padding_y")]
    TooltipPaddingY,
    #[serde(rename = "tooltip.font_size")]
    TooltipFontSize,
    #[serde(rename = "preview.height")]
    PreviewHeight,
    #[serde(rename = "sftp.sidebar_width")]
    SftpSidebarWidth,
    #[serde(rename = "sftp.sidebar_min_width")]
    SftpSidebarMinWidth,
    #[serde(rename = "sftp.sidebar_max_width")]
    SftpSidebarMaxWidth,
    #[serde(rename = "preview.padding")]
    PreviewPadding,
    #[serde(rename = "link_card.height")]
    LinkCardHeight,
    #[serde(rename = "link_card.padding_x")]
    LinkCardPaddingX,
    #[serde(rename = "link_card.gap")]
    LinkCardGap,
    #[serde(rename = "empty_state.max_width")]
    EmptyStateMaxWidth,
    #[serde(rename = "empty_state.padding_x")]
    EmptyStatePaddingX,
    #[serde(rename = "empty_state.padding_y")]
    EmptyStatePaddingY,
    #[serde(rename = "empty_state.gap")]
    EmptyStateGap,
    #[serde(rename = "text.body")]
    TextBody,
    #[serde(rename = "text.desc")]
    TextDesc,
    #[serde(rename = "text.title")]
    TextTitle,
    #[serde(rename = "text.section")]
    TextSection,
    #[serde(rename = "text.heading")]
    TextHeading,
    #[serde(rename = "text.small")]
    TextSmall,
    #[serde(rename = "line_height.body")]
    LineHeightBody,
    #[serde(rename = "line_height.desc")]
    LineHeightDesc,
    #[serde(rename = "line_height.title")]
    LineHeightTitle,
    #[serde(rename = "line_height.section")]
    LineHeightSection,
    #[serde(rename = "line_height.heading")]
    LineHeightHeading,
    #[serde(rename = "line_height.small")]
    LineHeightSmall,
    #[serde(rename = "top_bar.height")]
    TopBarHeight,
    #[serde(rename = "top_bar.action_width")]
    TopBarActionWidth,
    #[serde(rename = "top_bar.pill_height")]
    TopBarPillHeight,
    #[serde(rename = "top_bar.pill_picker_width")]
    TopBarPillPickerWidth,
    #[serde(rename = "top_bar.pill_settings_width")]
    TopBarPillSettingsWidth,
    #[serde(rename = "window_control.width")]
    WindowControlWidth,
    #[serde(rename = "status_bar.height")]
    StatusBarHeight,
    #[serde(rename = "menu.width")]
    MenuWidth,
    #[serde(rename = "menu.row_height")]
    MenuRowHeight,
    #[serde(rename = "menu.padding")]
    MenuPadding,
    #[serde(rename = "toast.height")]
    ToastHeight,
    #[serde(rename = "toast.max_width")]
    ToastMaxWidth,
    #[serde(rename = "progress.height")]
    ProgressHeight,
}

impl MetricsKey {
    /// Every metrics token, in documented order (must match enum declaration order).
    pub const ALL: [Self; 127] = [
        Self::IconSizeNav,
        Self::IconSizeInline,
        Self::IconSizeNavItem,
        Self::SpaceXxs,
        Self::SpaceXs,
        Self::SpaceSm,
        Self::SpaceMd,
        Self::SpaceLg,
        Self::SpaceXl,
        Self::RadiusSm,
        Self::RadiusMd,
        Self::RadiusLg,
        Self::RadiusFull,
        Self::BorderWidth,
        Self::ScrollbarWidth,
        Self::ContentMaxWidth,
        Self::NavWidth,
        Self::NavItemHeight,
        Self::NavPaddingX,
        Self::NavGap,
        Self::RowMinHeight,
        Self::RowPaddingY,
        Self::CardPaddingX,
        Self::CardPaddingY,
        Self::CardGap,
        Self::ControlHeight,
        Self::ControlWidth,
        Self::ControlWidthWide,
        Self::ControlWidthNumeric,
        Self::SelectWidth,
        Self::InputPaddingX,
        Self::InputPaddingY,
        Self::InputGap,
        Self::TextareaMinHeight,
        Self::ButtonPaddingX,
        Self::IconButtonSize,
        Self::IconButtonSizeSmall,
        Self::IconButtonSizeLarge,
        Self::ToggleWidth,
        Self::ToggleHeight,
        Self::ToggleKnob,
        Self::ToggleInset,
        Self::CheckboxSize,
        Self::CheckboxGap,
        Self::CheckboxRowHeight,
        Self::DropdownRowHeight,
        Self::DropdownRowHeightDescription,
        Self::DropdownRowPaddingX,
        Self::DropdownRowPaddingY,
        Self::DropdownPadding,
        Self::DropdownOffsetY,
        Self::DropdownMaxHeight,
        Self::TabHeight,
        Self::TabFontSize,
        Self::TabGap,
        Self::TabPaddingX,
        Self::TabUnderlineHeight,
        Self::TabDot,
        Self::BadgeHeight,
        Self::BadgePaddingX,
        Self::BadgeFontSize,
        Self::KeyBadgeHeight,
        Self::KeyBadgePaddingX,
        Self::KeyBadgeGap,
        Self::KeyBadgeFontSize,
        Self::ChipHeight,
        Self::ChipPaddingX,
        Self::ChipGap,
        Self::ChipFontSize,
        Self::ListRowHeight,
        Self::ListGroupHeight,
        Self::ListRowPaddingX,
        Self::ListCardPadding,
        Self::ListActionSize,
        Self::ListActionGap,
        Self::DialogWidthSmall,
        Self::DialogWidthMedium,
        Self::DialogWidthLarge,
        Self::DialogMaxHeight,
        Self::DialogPaddingX,
        Self::DialogPaddingY,
        Self::DialogHeaderHeight,
        Self::DialogFooterHeight,
        Self::DialogGap,
        Self::DialogTitleSize,
        Self::OverlayWidth,
        Self::OverlayDimAlpha,
        Self::TooltipPaddingX,
        Self::TooltipPaddingY,
        Self::TooltipFontSize,
        Self::PreviewHeight,
        Self::SftpSidebarWidth,
        Self::SftpSidebarMinWidth,
        Self::SftpSidebarMaxWidth,
        Self::PreviewPadding,
        Self::LinkCardHeight,
        Self::LinkCardPaddingX,
        Self::LinkCardGap,
        Self::EmptyStateMaxWidth,
        Self::EmptyStatePaddingX,
        Self::EmptyStatePaddingY,
        Self::EmptyStateGap,
        Self::TextBody,
        Self::TextDesc,
        Self::TextTitle,
        Self::TextSection,
        Self::TextHeading,
        Self::TextSmall,
        Self::LineHeightBody,
        Self::LineHeightDesc,
        Self::LineHeightTitle,
        Self::LineHeightSection,
        Self::LineHeightHeading,
        Self::LineHeightSmall,
        Self::TopBarHeight,
        Self::TopBarActionWidth,
        Self::TopBarPillHeight,
        Self::TopBarPillPickerWidth,
        Self::TopBarPillSettingsWidth,
        Self::WindowControlWidth,
        Self::StatusBarHeight,
        Self::MenuWidth,
        Self::MenuRowHeight,
        Self::MenuPadding,
        Self::ToastHeight,
        Self::ToastMaxWidth,
        Self::ProgressHeight,
    ];

    pub const COUNT: usize = Self::ALL.len();

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IconSizeNav => "icon.size.nav",
            Self::IconSizeInline => "icon.size.inline",
            Self::IconSizeNavItem => "icon.size.nav_item",
            Self::SpaceXxs => "space.xxs",
            Self::SpaceXs => "space.xs",
            Self::SpaceSm => "space.sm",
            Self::SpaceMd => "space.md",
            Self::SpaceLg => "space.lg",
            Self::SpaceXl => "space.xl",
            Self::RadiusSm => "radius.sm",
            Self::RadiusMd => "radius.md",
            Self::RadiusLg => "radius.lg",
            Self::RadiusFull => "radius.full",
            Self::BorderWidth => "border.width",
            Self::ScrollbarWidth => "scrollbar.width",
            Self::ContentMaxWidth => "content.max_width",
            Self::NavWidth => "nav.width",
            Self::NavItemHeight => "nav.item_height",
            Self::NavPaddingX => "nav.padding_x",
            Self::NavGap => "nav.gap",
            Self::RowMinHeight => "row.min_height",
            Self::RowPaddingY => "row.padding_y",
            Self::CardPaddingX => "card.padding_x",
            Self::CardPaddingY => "card.padding_y",
            Self::CardGap => "card.gap",
            Self::ControlHeight => "control.height",
            Self::ControlWidth => "control.width",
            Self::ControlWidthWide => "control.width_wide",
            Self::ControlWidthNumeric => "control.width_numeric",
            Self::SelectWidth => "select.width",
            Self::InputPaddingX => "input.padding_x",
            Self::InputPaddingY => "input.padding_y",
            Self::InputGap => "input.gap",
            Self::TextareaMinHeight => "textarea.min_height",
            Self::ButtonPaddingX => "button.padding_x",
            Self::IconButtonSize => "icon_button.size",
            Self::IconButtonSizeSmall => "icon_button.size_small",
            Self::IconButtonSizeLarge => "icon_button.size_large",
            Self::ToggleWidth => "toggle.width",
            Self::ToggleHeight => "toggle.height",
            Self::ToggleKnob => "toggle.knob",
            Self::ToggleInset => "toggle.inset",
            Self::CheckboxSize => "checkbox.size",
            Self::CheckboxGap => "checkbox.gap",
            Self::CheckboxRowHeight => "checkbox.row_height",
            Self::DropdownRowHeight => "dropdown.row_height",
            Self::DropdownRowHeightDescription => "dropdown.row_height_description",
            Self::DropdownRowPaddingX => "dropdown.row_padding_x",
            Self::DropdownRowPaddingY => "dropdown.row_padding_y",
            Self::DropdownPadding => "dropdown.padding",
            Self::DropdownOffsetY => "dropdown.offset_y",
            Self::DropdownMaxHeight => "dropdown.max_height",
            Self::TabHeight => "tab.height",
            Self::TabFontSize => "tab.font_size",
            Self::TabGap => "tab.gap",
            Self::TabPaddingX => "tab.padding_x",
            Self::TabUnderlineHeight => "tab.underline_height",
            Self::TabDot => "tab.dot",
            Self::BadgeHeight => "badge.height",
            Self::BadgePaddingX => "badge.padding_x",
            Self::BadgeFontSize => "badge.font_size",
            Self::KeyBadgeHeight => "key_badge.height",
            Self::KeyBadgePaddingX => "key_badge.padding_x",
            Self::KeyBadgeGap => "key_badge.gap",
            Self::KeyBadgeFontSize => "key_badge.font_size",
            Self::ChipHeight => "chip.height",
            Self::ChipPaddingX => "chip.padding_x",
            Self::ChipGap => "chip.gap",
            Self::ChipFontSize => "chip.font_size",
            Self::ListRowHeight => "list.row_height",
            Self::ListGroupHeight => "list.group_height",
            Self::ListRowPaddingX => "list.row_padding_x",
            Self::ListCardPadding => "list.card_padding",
            Self::ListActionSize => "list.action_size",
            Self::ListActionGap => "list.action_gap",
            Self::DialogWidthSmall => "dialog.width_small",
            Self::DialogWidthMedium => "dialog.width_medium",
            Self::DialogWidthLarge => "dialog.width_large",
            Self::DialogMaxHeight => "dialog.max_height",
            Self::DialogPaddingX => "dialog.padding_x",
            Self::DialogPaddingY => "dialog.padding_y",
            Self::DialogHeaderHeight => "dialog.header_height",
            Self::DialogFooterHeight => "dialog.footer_height",
            Self::DialogGap => "dialog.gap",
            Self::DialogTitleSize => "dialog.title_size",
            Self::OverlayWidth => "overlay.width",
            Self::OverlayDimAlpha => "overlay.dim_alpha",
            Self::TooltipPaddingX => "tooltip.padding_x",
            Self::TooltipPaddingY => "tooltip.padding_y",
            Self::TooltipFontSize => "tooltip.font_size",
            Self::PreviewHeight => "preview.height",
            Self::SftpSidebarWidth => "sftp.sidebar_width",
            Self::SftpSidebarMinWidth => "sftp.sidebar_min_width",
            Self::SftpSidebarMaxWidth => "sftp.sidebar_max_width",
            Self::PreviewPadding => "preview.padding",
            Self::LinkCardHeight => "link_card.height",
            Self::LinkCardPaddingX => "link_card.padding_x",
            Self::LinkCardGap => "link_card.gap",
            Self::EmptyStateMaxWidth => "empty_state.max_width",
            Self::EmptyStatePaddingX => "empty_state.padding_x",
            Self::EmptyStatePaddingY => "empty_state.padding_y",
            Self::EmptyStateGap => "empty_state.gap",
            Self::TextBody => "text.body",
            Self::TextDesc => "text.desc",
            Self::TextTitle => "text.title",
            Self::TextSection => "text.section",
            Self::TextHeading => "text.heading",
            Self::TextSmall => "text.small",
            Self::LineHeightBody => "line_height.body",
            Self::LineHeightDesc => "line_height.desc",
            Self::LineHeightTitle => "line_height.title",
            Self::LineHeightSection => "line_height.section",
            Self::LineHeightHeading => "line_height.heading",
            Self::LineHeightSmall => "line_height.small",
            Self::TopBarHeight => "top_bar.height",
            Self::TopBarActionWidth => "top_bar.action_width",
            Self::TopBarPillHeight => "top_bar.pill_height",
            Self::TopBarPillPickerWidth => "top_bar.pill_picker_width",
            Self::TopBarPillSettingsWidth => "top_bar.pill_settings_width",
            Self::WindowControlWidth => "window_control.width",
            Self::StatusBarHeight => "status_bar.height",
            Self::MenuWidth => "menu.width",
            Self::MenuRowHeight => "menu.row_height",
            Self::MenuPadding => "menu.padding",
            Self::ToastHeight => "toast.height",
            Self::ToastMaxWidth => "toast.max_width",
            Self::ProgressHeight => "progress.height",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.as_str() == name)
    }

    /// Dense index used by `Palette` (must match [`Self::ALL`] order).
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Documented default value; also used when a theme omits the key.
    pub const fn default_value(self) -> f32 {
        match self {
            Self::IconSizeNav => 24.0,
            Self::IconSizeInline => 16.0,
            Self::IconSizeNavItem => 20.0,
            Self::SpaceXxs => 2.0,
            Self::SpaceXs => 4.0,
            Self::SpaceSm => 8.0,
            Self::SpaceMd => 16.0,
            Self::SpaceLg => 24.0,
            Self::SpaceXl => 32.0,
            Self::RadiusSm => 6.0,
            Self::RadiusMd => 8.0,
            Self::RadiusLg => 12.0,
            Self::RadiusFull => 999.0,
            Self::BorderWidth => 1.0,
            Self::ScrollbarWidth => 10.0,
            Self::ContentMaxWidth => 680.0,
            Self::NavWidth => 200.0,
            Self::NavItemHeight => 42.0,
            Self::NavPaddingX => 12.0,
            Self::NavGap => 4.0,
            Self::RowMinHeight => 54.0,
            Self::RowPaddingY => 16.0,
            Self::CardPaddingX => 20.0,
            Self::CardPaddingY => 8.0,
            Self::CardGap => 20.0,
            Self::ControlHeight => 36.0,
            Self::ControlWidth => 320.0,
            Self::ControlWidthWide => 400.0,
            Self::ControlWidthNumeric => 160.0,
            Self::SelectWidth => 200.0,
            Self::InputPaddingX => 12.0,
            Self::InputPaddingY => 8.0,
            Self::InputGap => 8.0,
            Self::TextareaMinHeight => 120.0,
            Self::ButtonPaddingX => 12.0,
            Self::IconButtonSize => 36.0,
            Self::IconButtonSizeSmall => 32.0,
            Self::IconButtonSizeLarge => 42.0,
            Self::ToggleWidth => 44.0,
            Self::ToggleHeight => 26.0,
            Self::ToggleKnob => 20.0,
            Self::ToggleInset => 3.0,
            Self::CheckboxSize => 24.0,
            Self::CheckboxGap => 8.0,
            Self::CheckboxRowHeight => 32.0,
            Self::DropdownRowHeight => 36.0,
            Self::DropdownRowHeightDescription => 44.0,
            Self::DropdownRowPaddingX => 8.0,
            Self::DropdownRowPaddingY => 4.0,
            Self::DropdownPadding => 4.0,
            Self::DropdownOffsetY => 4.0,
            Self::DropdownMaxHeight => 240.0,
            Self::TabHeight => 40.0,
            Self::TabFontSize => 14.0,
            Self::TabGap => 20.0,
            Self::TabPaddingX => 4.0,
            Self::TabUnderlineHeight => 2.0,
            Self::TabDot => 6.0,
            Self::BadgeHeight => 20.0,
            Self::BadgePaddingX => 6.0,
            Self::BadgeFontSize => 12.0,
            Self::KeyBadgeHeight => 26.0,
            Self::KeyBadgePaddingX => 8.0,
            Self::KeyBadgeGap => 4.0,
            Self::KeyBadgeFontSize => 12.0,
            Self::ChipHeight => 28.0,
            Self::ChipPaddingX => 10.0,
            Self::ChipGap => 6.0,
            Self::ChipFontSize => 13.0,
            Self::ListRowHeight => 44.0,
            Self::ListGroupHeight => 44.0,
            Self::ListRowPaddingX => 12.0,
            Self::ListCardPadding => 10.0,
            Self::ListActionSize => 32.0,
            Self::ListActionGap => 4.0,
            Self::DialogWidthSmall => 420.0,
            Self::DialogWidthMedium => 640.0,
            Self::DialogWidthLarge => 800.0,
            Self::DialogMaxHeight => 720.0,
            Self::DialogPaddingX => 24.0,
            Self::DialogPaddingY => 20.0,
            Self::DialogHeaderHeight => 56.0,
            Self::DialogFooterHeight => 64.0,
            Self::DialogGap => 16.0,
            Self::DialogTitleSize => 18.0,
            Self::OverlayWidth => 520.0,
            Self::OverlayDimAlpha => 0.48,
            Self::TooltipPaddingX => 8.0,
            Self::TooltipPaddingY => 4.0,
            Self::TooltipFontSize => 13.0,
            Self::PreviewHeight => 180.0,
            Self::SftpSidebarWidth => 320.0,
            Self::SftpSidebarMinWidth => 240.0,
            Self::SftpSidebarMaxWidth => 560.0,
            Self::PreviewPadding => 16.0,
            Self::LinkCardHeight => 56.0,
            Self::LinkCardPaddingX => 12.0,
            Self::LinkCardGap => 12.0,
            Self::EmptyStateMaxWidth => 520.0,
            Self::EmptyStatePaddingX => 24.0,
            Self::EmptyStatePaddingY => 32.0,
            Self::EmptyStateGap => 10.0,
            Self::TextBody => 14.0,
            Self::TextDesc => 13.0,
            Self::TextTitle => 24.0,
            Self::TextSection => 16.0,
            Self::TextHeading => 18.0,
            Self::TextSmall => 12.0,
            Self::LineHeightBody => 20.0,
            Self::LineHeightDesc => 18.0,
            Self::LineHeightTitle => 32.0,
            Self::LineHeightSection => 22.0,
            Self::LineHeightHeading => 24.0,
            Self::LineHeightSmall => 16.0,
            Self::TopBarHeight => 38.0,
            Self::TopBarActionWidth => 38.0,
            Self::TopBarPillHeight => 32.0,
            Self::TopBarPillPickerWidth => 128.0,
            Self::TopBarPillSettingsWidth => 96.0,
            Self::WindowControlWidth => 46.0,
            Self::StatusBarHeight => 26.0,
            Self::MenuWidth => 236.0,
            Self::MenuRowHeight => 36.0,
            Self::MenuPadding => 4.0,
            Self::ToastHeight => 36.0,
            Self::ToastMaxWidth => 320.0,
            Self::ProgressHeight => 6.0,
        }
    }

    /// Lower bound for values that have a hard minimum (icons must stay ≥ 24).
    pub const fn min_value(self) -> Option<f32> {
        match self {
            Self::IconSizeNav => Some(24.0),
            Self::IconSizeInline => Some(16.0),
            Self::IconSizeNavItem => Some(16.0),
            _ => None,
        }
    }

    /// Upper bound for ratios that have a hard maximum (overlay scrim alpha ≤ 1).
    pub const fn max_value(self) -> Option<f32> {
        match self {
            Self::OverlayDimAlpha => Some(1.0),
            _ => None,
        }
    }

    /// Validate a user-supplied value: finite, positive and within key bounds.
    pub fn validate_value(self, value: f32) -> Result<(), ThemeError> {
        if !value.is_finite() || value <= 0.0 {
            return Err(ThemeError::InvalidMetricValue {
                key: self.as_str().to_owned(),
                value: format!("{value}"),
            });
        }
        if let Some(min) = self.min_value() {
            if value < min {
                return Err(ThemeError::MetricBelowMinimum {
                    key: self.as_str().to_owned(),
                    value,
                    min,
                });
            }
        }
        if let Some(max) = self.max_value() {
            if value > max {
                return Err(ThemeError::MetricAboveMaximum {
                    key: self.as_str().to_owned(),
                    value,
                    max,
                });
            }
        }
        Ok(())
    }
}

impl fmt::Display for MetricsKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_count_and_lookup() {
        assert_eq!(MetricsKey::ALL.len(), 127);
        for (idx, key) in MetricsKey::ALL.into_iter().enumerate() {
            assert_eq!(key.index(), idx, "{} index mismatch", key.as_str());
            assert_eq!(MetricsKey::from_name(key.as_str()), Some(key));
            assert!(key.default_value() > 0.0, "{} default must be positive", key.as_str());
            key.validate_value(key.default_value()).unwrap();
        }
        assert_eq!(MetricsKey::from_name("not.a.metric"), None);
    }

    #[test]
    fn defaults_match_docs_12_table() {
        let expected = [
            (MetricsKey::IconSizeNav, 24.0),
            (MetricsKey::IconSizeInline, 16.0),
            (MetricsKey::IconSizeNavItem, 20.0),
            (MetricsKey::NavItemHeight, 42.0),
            (MetricsKey::ControlHeight, 36.0),
            (MetricsKey::RowMinHeight, 54.0),
            (MetricsKey::ContentMaxWidth, 680.0),
            (MetricsKey::NavWidth, 200.0),
            (MetricsKey::CardPaddingX, 20.0),
            (MetricsKey::CardPaddingY, 8.0),
            (MetricsKey::CardGap, 20.0),
            (MetricsKey::RadiusSm, 6.0),
            (MetricsKey::RadiusMd, 8.0),
            (MetricsKey::RadiusLg, 12.0),
            (MetricsKey::SpaceSm, 8.0),
            (MetricsKey::SpaceMd, 16.0),
            (MetricsKey::SpaceLg, 24.0),
            (MetricsKey::SpaceXl, 32.0),
            (MetricsKey::ScrollbarWidth, 10.0),
            (MetricsKey::TextBody, 14.0),
            (MetricsKey::TextDesc, 13.0),
            (MetricsKey::TextTitle, 24.0),
            (MetricsKey::TopBarHeight, 38.0),
            (MetricsKey::TopBarActionWidth, 38.0),
            (MetricsKey::TopBarPillHeight, 32.0),
            (MetricsKey::TopBarPillPickerWidth, 128.0),
            (MetricsKey::TopBarPillSettingsWidth, 96.0),
            (MetricsKey::WindowControlWidth, 46.0),
            (MetricsKey::StatusBarHeight, 26.0),
            (MetricsKey::MenuWidth, 236.0),
            (MetricsKey::MenuRowHeight, 36.0),
            (MetricsKey::MenuPadding, 4.0),
            (MetricsKey::ToastHeight, 36.0),
            (MetricsKey::ToastMaxWidth, 320.0),
        ];
        for (key, value) in expected {
            assert_eq!(key.default_value(), value, "{}", key.as_str());
        }
        assert_eq!(MetricsKey::IconSizeNav.min_value(), Some(24.0));
        assert_eq!(MetricsKey::IconSizeInline.min_value(), Some(16.0));
        assert_eq!(MetricsKey::IconSizeNavItem.min_value(), Some(16.0));
        assert_eq!(MetricsKey::OverlayDimAlpha.max_value(), Some(1.0));
    }

    #[test]
    fn validate_rejects_non_positive_non_finite_and_out_of_range() {
        assert!(matches!(
            MetricsKey::ControlHeight.validate_value(0.0),
            Err(ThemeError::InvalidMetricValue { .. })
        ));
        assert!(matches!(
            MetricsKey::ControlHeight.validate_value(-4.0),
            Err(ThemeError::InvalidMetricValue { .. })
        ));
        assert!(matches!(
            MetricsKey::ControlHeight.validate_value(f32::NAN),
            Err(ThemeError::InvalidMetricValue { .. })
        ));
        assert!(matches!(
            MetricsKey::ControlHeight.validate_value(f32::INFINITY),
            Err(ThemeError::InvalidMetricValue { .. })
        ));
        assert!(matches!(
            MetricsKey::IconSizeNav.validate_value(20.0),
            Err(ThemeError::MetricBelowMinimum { .. })
        ));
        assert!(matches!(
            MetricsKey::IconSizeInline.validate_value(12.0),
            Err(ThemeError::MetricBelowMinimum { .. })
        ));
        assert!(matches!(
            MetricsKey::IconSizeNavItem.validate_value(12.0),
            Err(ThemeError::MetricBelowMinimum { .. })
        ));
        assert!(matches!(
            MetricsKey::OverlayDimAlpha.validate_value(1.5),
            Err(ThemeError::MetricAboveMaximum { .. })
        ));
        MetricsKey::IconSizeNav.validate_value(24.0).unwrap();
        MetricsKey::IconSizeInline.validate_value(16.0).unwrap();
        MetricsKey::IconSizeNavItem.validate_value(20.0).unwrap();
        MetricsKey::OverlayDimAlpha.validate_value(1.0).unwrap();
    }
}
