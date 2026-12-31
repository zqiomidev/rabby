//! Settings state, persistence & interactions — model.

use super::*;

/// Left navigation categories, in Tabby's settings order.
///
/// Twelve categories backed by real configuration/controls. The former
/// Application + Window pages are merged into General; About & Help is a tab
/// inside General; Color Scheme is a tab inside Appearance; Vault / Shell / SSH
/// placeholders were removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gpu_app) enum SettingsPage {
    General,
    Appearance,
    Connections,
    Terminal,
    ConfigSync,
    Hotkeys,
    Plugins,
    ConfigFile,
    Logging,
    Highlights,
    QuickCommands,
    Triggers,
    Mcp,
}

impl SettingsPage {
    /// Navigation order: regular settings first, then the bottom group
    /// (日志 / 高亮 / 快速命令 / 触发器 / MCP) separated by a blank gap.
    pub const ALL: [SettingsPage; 13] = [
        SettingsPage::General,
        SettingsPage::Appearance,
        SettingsPage::Connections,
        SettingsPage::Terminal,
        SettingsPage::ConfigSync,
        SettingsPage::Hotkeys,
        SettingsPage::Plugins,
        SettingsPage::ConfigFile,
        SettingsPage::Logging,
        SettingsPage::Highlights,
        SettingsPage::QuickCommands,
        SettingsPage::Triggers,
        SettingsPage::Mcp,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Connections => "connections",
            Self::Terminal => "terminal",
            Self::ConfigSync => "config-sync",
            Self::Hotkeys => "hotkeys",
            Self::Plugins => "plugins",
            Self::ConfigFile => "config-file",
            Self::Logging => "logging",
            Self::Highlights => "highlights",
            Self::QuickCommands => "quick-commands",
            Self::Triggers => "triggers",
            Self::Mcp => "mcp",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::General => "settings.nav.general",
            Self::Appearance => "settings.nav.appearance",
            Self::Connections => "settings.nav.connections",
            Self::Terminal => "settings.nav.terminal",
            Self::ConfigSync => "settings.nav.config_sync",
            Self::Hotkeys => "settings.nav.hotkeys",
            Self::Plugins => "settings.nav.plugins",
            Self::ConfigFile => "settings.nav.config_file",
            Self::Logging => "settings.nav.logging",
            Self::Highlights => "settings.nav.highlights",
            Self::QuickCommands => "settings.nav.quick_commands",
            Self::Triggers => "settings.nav.triggers",
            Self::Mcp => "settings.nav.mcp",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::General => "window",
            Self::Appearance => "palette",
            Self::Connections => "plug",
            Self::Terminal => "terminal",
            Self::ConfigSync => "cloud",
            Self::Hotkeys => "keyboard",
            Self::Plugins => "puzzle",
            Self::ConfigFile => "code",
            Self::Logging => "file-text",
            Self::Highlights => "highlighter",
            Self::QuickCommands => "lightbulb",
            Self::Triggers => "zap",
            Self::Mcp => "list",
        }
    }
}

/// Top-level tabs of the General settings page: basic startup/restore/system
/// settings and the former About & Help navigation page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum GeneralTab {
    #[default]
    Basic,
    About,
}

impl GeneralTab {
    pub const ALL: [GeneralTab; 2] = [GeneralTab::Basic, GeneralTab::About];

    pub fn id(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::About => "about",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Basic => "settings.general.tab.basic",
            Self::About => "settings.nav.about",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gpu_app) enum ColorSchemeTab {
    Dark,
    Light,
}

/// Top-level tabs of the Appearance settings page (docs/12 §4): window/UI
/// chrome settings (`Interface`), terminal font/cursor settings (`Terminal`)
/// and color schemes (`Colors`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum AppearanceTab {
    #[default]
    Interface,
    Terminal,
    Colors,
}

impl AppearanceTab {
    pub const ALL: [AppearanceTab; 3] = [
        AppearanceTab::Interface,
        AppearanceTab::Terminal,
        AppearanceTab::Colors,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Interface => "interface",
            Self::Terminal => "terminal",
            Self::Colors => "colors",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            // `settings.appearance.tab.font` is retained as the Terminal tab's
            // locale key (existing tooling/e2e references it by name).
            Self::Interface => "settings.appearance.tab.interface",
            Self::Terminal => "settings.appearance.tab.font",
            Self::Colors => "settings.appearance.tab.colors",
        }
    }
}

/// Top-level tabs of the MCP settings page (3 tabs: basic / access control /
/// session binding). The former connect tab is merged into Basic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum McpTab {
    #[default]
    Basic,
    Access,
    Sessions,
}

impl McpTab {
    pub const ALL: [McpTab; 3] = [McpTab::Basic, McpTab::Access, McpTab::Sessions];

    pub fn id(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Access => "access",
            Self::Sessions => "sessions",
        }
    }

    pub fn title_key(self) -> &'static str {
        match self {
            Self::Basic => "settings.mcp.tab.basic",
            Self::Access => "settings.mcp.tab.access",
            Self::Sessions => "settings.mcp.tab.sessions",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id {
            "access" | "connect" | "listen-auth" | "limits" | "permissions" | "tools"
            | "tool-permissions" => Self::Access,
            "sessions" | "session-access" | "session_access" | "session-permissions" => {
                Self::Sessions
            }
            _ => Self::Basic,
        }
    }

    pub fn for_issue_field(field: &str) -> Self {
        Self::from_id(mcp_tab_for_issue_field(field))
    }
}

/// Client access presentation mode in the MCP page: the embedded Streamable
/// HTTP listener (default) or the external-host-launched stdio child process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum McpClientAccess {
    #[default]
    Http,
    Stdio,
}

/// Shared save state shown by the MCP / config-file pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::gpu_app) enum SaveStatus {
    Idle,
    Dirty,
    Saving,
    Saved,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::gpu_app) enum SettingsDropdownKind {
    Language,
    RightClick,
    FontFamily,
    FontSize,
    LineHeight,
    FontWeight,
    FontWeightBold,
    CursorShape,
    Density,
    UiFont,
    UiSize,
    UiScale,
    CloseBehavior,
    SyncMode,
}

