//! Config panels — model.

use super::*;

/// Tabs on the session-logging page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum LogTab {
    #[default]
    Record,
    Groups,
}

impl LogTab {
    pub const ALL: [LogTab; 2] = [LogTab::Record, LogTab::Groups];
    pub fn id(self) -> &'static str {
        match self {
            Self::Record => "record",
            Self::Groups => "groups",
        }
    }
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Record => "settings.logging.tab.record",
            Self::Groups => "settings.logging.tab.groups",
        }
    }
}

/// Tabs on the highlights page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum HighlightTab {
    #[default]
    Groups,
    Binding,
}

impl HighlightTab {
    pub const ALL: [HighlightTab; 2] = [HighlightTab::Groups, HighlightTab::Binding];
    pub fn id(self) -> &'static str {
        match self {
            Self::Groups => "groups",
            Self::Binding => "binding",
        }
    }
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Groups => "settings.highlights.tab.groups",
            Self::Binding => "settings.highlights.tab.binding",
        }
    }
}

/// Tabs on the quick-commands page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gpu_app) enum CommandTab {
    #[default]
    Groups,
    Binding,
}

impl CommandTab {
    pub const ALL: [CommandTab; 2] = [CommandTab::Groups, CommandTab::Binding];
    pub fn id(self) -> &'static str {
        match self {
            Self::Groups => "groups",
            Self::Binding => "binding",
        }
    }
    pub fn title_key(self) -> &'static str {
        match self {
            Self::Groups => "settings.quick_commands.tab.groups",
            Self::Binding => "settings.quick_commands.tab.binding",
        }
    }
}

/// A destructive config-panel delete waiting for the shared `Dialog` confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::gpu_app) enum PendingPanelDelete {
    HighlightRule {
        group: String,
        rule_id: String,
        name: String,
    },
    HighlightGroup {
        group_id: String,
        name: String,
    },
    QuickCommand {
        group: String,
        command_id: String,
        name: String,
    },
    CommandGroup {
        group_id: String,
        name: String,
    },
    TriggerRule {
        rule_id: String,
        name: String,
    },
}

/// Dropdown key for config-panel selects (binding tables / logging fields).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in crate::gpu_app) enum PanelDropdown {
    LogFormat,
    LogTimezone,
    LogSchedule,
    LogLevel,
    LogScope,
    CmdNewline,
    LogStripAnsi,
    HlGroup(String),
    HlSession(String),
    CmdGroup(String),
    CmdSession(String),
    TriggerPreset,
    TriggerMatchType,
    TriggerMatchStart,
}

/// Copy anchor key for panel dropdown triggers (the shared `anchored_select`
/// requires `K: Copy`; `PanelDropdown` carries row ids).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::gpu_app) struct PanelAnchorKey(u64);

impl PanelAnchorKey {
    pub(super) fn from_kind(kind: &PanelDropdown) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        kind.hash(&mut hasher);
        Self(hasher.finish())
    }
}

/// One user profile group shown in the binding tables.
#[derive(Debug, Clone)]
pub(in crate::gpu_app) struct PanelGroup {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// State for the three config panels, stored inside `SettingsUi`.
#[derive(Default)]
pub(in crate::gpu_app) struct ConfigPanelsUi {
    /// Single-line inputs keyed by a stable field id.
    pub inputs: std::collections::HashMap<String, gpui::Entity<InputState>>,
    /// Latest text values keyed the same way.
    pub values: std::collections::HashMap<String, String>,
    /// Working copy of `global.logging`.
    pub logging: LoggingForm,
    /// Highlight group being viewed (`""` = default group).
    pub hl_group: String,
    /// Highlight group (or `""` for the built-in default scheme) currently
    /// being renamed inline in its list row (`None` = not editing).
    pub hl_rename_group: Option<String>,
    /// Dialog for adding/editing a highlight rule (None = closed).
    pub hl_rule_dialog: Option<HlRuleDialog>,
    /// Dialog for adding a new highlight group.
    pub hl_group_dialog: Option<GroupDialog>,
    /// Command group being viewed.
    pub cmd_group: String,
    /// Command group currently being renamed inline (`None` = not editing).
    pub cmd_rename_group: Option<String>,
    /// Dialog for adding a new command group.
    pub cmd_group_dialog: Option<GroupDialog>,
    /// Delete action waiting for explicit confirmation (None = no confirm).
    pub pending_delete: Option<PendingPanelDelete>,
    pub log_tab: LogTab,
    pub hl_tab: HighlightTab,
    pub cmd_tab: CommandTab,
    pub dropdown: Option<PanelDropdown>,
    pub dropdown_anchors: Rc<RefCell<HashMap<PanelAnchorKey, Bounds<Pixels>>>>,
    /// Collapsed profile-group cards in the shared session-binding lists,
    /// keyed by `"<panel>:<profile-group-id>"`.
    pub binding_collapsed: HashSet<String>,
    /// Standalone triggers page state (tabs, editor dialog, filter, inputs).
    pub triggers: super::triggers::TriggerPanelUi,
}

#[derive(Default, Clone)]
pub(in crate::gpu_app) struct HlRuleDialog {
    pub edit_id: Option<String>,
    pub name: String,
    pub pattern: String,
    pub match_mode: HighlightMatchMode,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub scope: String,
    pub priority: String,
    pub fg: String,
    pub bg: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub enabled: bool,
    pub error: Option<String>,
}

#[derive(Default, Clone)]
pub(in crate::gpu_app) struct GroupDialog {
    pub edit_id: Option<String>,
    pub name: String,
    pub error: Option<String>,
}

impl ConfigPanelsUi {
    pub fn new() -> Self {
        Self {
            logging: LoggingForm::default(),
            hl_group: String::new(),
            hl_rename_group: None,
            cmd_group: DEFAULT_GROUP_ID.to_string(),
            cmd_rename_group: None,
            log_tab: LogTab::Record,
            hl_tab: HighlightTab::Groups,
            cmd_tab: CommandTab::Groups,
            dropdown: None,
            dropdown_anchors: Rc::new(RefCell::new(HashMap::new())),
            ..Default::default()
        }
    }

}

// ---------------------------------------------------------------------------
// Input entity management
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(super) enum GroupDialogKind {
    Highlight,
    Command,
}

// ---------------------------------------------------------------------------
// Command group / command handlers
// ---------------------------------------------------------------------------

