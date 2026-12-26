//! Pure-Rust state models for GUI components (`docs/03-ui-design.md`).
//!
//! No GPUI or font types live here: the GUI binds these states to widgets.

use std::collections::BTreeMap;

use dotterm_protocol::{ConnectionType, ProfileSummary, SessionState, Target};
use serde::{Deserialize, Serialize};

/// Logical pixel layout constants from `docs/03` §3.
pub mod layout {
    pub const MIN_WINDOW_WIDTH: u32 = 960;
    pub const MIN_WINDOW_HEIGHT: u32 = 600;
    pub const DEFAULT_WINDOW_WIDTH: u32 = 1440;
    pub const DEFAULT_WINDOW_HEIGHT: u32 = 900;
    pub const TAB_BAR_HEIGHT: u32 = 38;
    pub const SIDEBAR_WIDTH: u32 = 240;
    pub const SIDEBAR_COLLAPSED_WIDTH: u32 = 48;
    pub const SIDEBAR_MIN_WIDTH: u32 = 180;
    pub const SIDEBAR_MAX_WIDTH: u32 = 480;
    /// Bottom command bar is a single panel with two stacked regions: the quick
    /// commands area on top and the borderless command input below.
    pub const QUICK_COMMANDS_ROW_HEIGHT: u32 = 32;
    pub const COMMAND_INPUT_HEIGHT: u32 = 84;
    pub const COMMAND_INPUT_MAX_HEIGHT: u32 = 150;
    pub const QUICK_BAR_HEIGHT: u32 = QUICK_COMMANDS_ROW_HEIGHT + COMMAND_INPUT_HEIGHT;
    pub const BOTTOM_BAR_MIN_HEIGHT: u32 = 96;
    pub const BOTTOM_BAR_MAX_HEIGHT: u32 = 320;
    pub const BOTTOM_BAR_DEFAULT_HEIGHT: u32 = 108;
    pub const STATUS_BAR_HEIGHT: u32 = 26;
    pub const SIDEBAR_ITEM_HEIGHT: u32 = 32;
    pub const SIDEBAR_GROUP_HEADER_HEIGHT: u32 = 24;
    pub const TERMINAL_PADDING: u32 = 12;
    /// Nominal width of one session tab used by overflow estimation.
    pub const TAB_WIDTH: u32 = 190;
}

/// Draggable, persisted workspace layout (`global.yaml` `workspace` section).
///
/// Sidebar width is clamped to 180–480 logical px and starts collapsed
/// (hidden; 0 px) by default, expandable/legacy `sidebar_collapsed` persisted;
/// bottom command bar height is clamped to 96–320 px and can be hidden via
/// `bottom_bar_hidden` (persisted as `global.workspace.bottom_bar_hidden`).
/// `default_profile` selects the terminal opened on startup and by the `+` /
/// new-terminal action. All setters clamp so out-of-range values (from disk or
/// drags) can never leak into layout math.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    pub sidebar_width: u32,
    /// Whether the sidebar is collapsed/hidden. Defaults to `true` (new users
    /// start with a clean terminal surface; the top-bar toggle expands it).
    #[serde(default = "default_sidebar_collapsed")]
    pub sidebar_collapsed: bool,
    pub bottom_bar_height: u32,
    #[serde(default)]
    pub bottom_bar_hidden: bool,
    /// Profile id opened on GUI startup and by the top-bar `+` button.
    #[serde(default)]
    pub default_profile: Option<String>,
    /// Profile ids of the sessions currently open in the GUI (tab order),
    /// restored/reconnected on the next GUI start.
    #[serde(default)]
    pub open_profiles: Vec<String>,
}

fn default_sidebar_collapsed() -> bool {
    true
}

impl Default for WorkspaceLayout {
    fn default() -> Self {
        Self {
            sidebar_width: layout::SIDEBAR_WIDTH,
            sidebar_collapsed: true,
            bottom_bar_height: layout::BOTTOM_BAR_DEFAULT_HEIGHT,
            bottom_bar_hidden: false,
            default_profile: None,
            open_profiles: Vec::new(),
        }
    }
}

impl WorkspaceLayout {
    pub fn clamp_sidebar(width: u32) -> u32 {
        width.clamp(layout::SIDEBAR_MIN_WIDTH, layout::SIDEBAR_MAX_WIDTH)
    }

    pub fn clamp_bottom_bar(height: u32) -> u32 {
        height.clamp(layout::BOTTOM_BAR_MIN_HEIGHT, layout::BOTTOM_BAR_MAX_HEIGHT)
    }

    /// Return a copy with every dimension inside its allowed range.
    pub fn normalized(mut self) -> Self {
        self.sidebar_width = Self::clamp_sidebar(self.sidebar_width);
        self.bottom_bar_height = Self::clamp_bottom_bar(self.bottom_bar_height);
        self
    }

    pub fn set_sidebar_width(&mut self, width: u32) {
        self.sidebar_width = Self::clamp_sidebar(width);
    }

    pub fn set_bottom_bar_height(&mut self, height: u32) {
        self.bottom_bar_height = Self::clamp_bottom_bar(height);
    }

    pub fn toggle_collapsed(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
    }

    pub fn set_bottom_bar_hidden(&mut self, hidden: bool) {
        self.bottom_bar_hidden = hidden;
    }

    pub fn toggle_bottom_bar_hidden(&mut self) {
        self.bottom_bar_hidden = !self.bottom_bar_hidden;
    }

    /// Height actually occupied by the bottom command bar (0 when hidden).
    pub fn effective_bottom_bar_height(&self) -> u32 {
        if self.bottom_bar_hidden {
            0
        } else {
            Self::clamp_bottom_bar(self.bottom_bar_height)
        }
    }

    /// Width actually occupied by the sidebar (0 when hidden).
    pub fn effective_sidebar_width(&self) -> u32 {
        if self.sidebar_collapsed {
            0
        } else {
            Self::clamp_sidebar(self.sidebar_width)
        }
    }

    /// Height of the command input region: the bar minus the resizer, the quick
    /// commands row and the thin divider between the two regions.
    pub fn input_block_height(&self) -> u32 {
        Self::clamp_bottom_bar(self.bottom_bar_height)
            .saturating_sub(layout::QUICK_COMMANDS_ROW_HEIGHT + 6)
            .max(48)
    }
}

/// Visual + semantic status of a session tab (`docs/03` §4.3, §12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusDot {
    Connected,
    Pending,
    Failed,
    Closed,
}

impl StatusDot {
    /// Text label paired with the dot so status is never color-only.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::Pending => "Connecting",
            Self::Failed => "Failed",
            Self::Closed => "Closed",
        }
    }
}

impl From<SessionState> for StatusDot {
    fn from(state: SessionState) -> Self {
        match state {
            SessionState::Connected => Self::Connected,
            SessionState::Starting | SessionState::Disconnected | SessionState::Reconnecting => {
                Self::Pending
            }
            SessionState::Failed => Self::Failed,
            SessionState::Closed => Self::Closed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabItem {
    pub session_id: String,
    pub name: String,
    pub state: SessionState,
    pub connection_type: ConnectionType,
}

impl TabItem {
    pub fn new(
        session_id: impl Into<String>,
        name: impl Into<String>,
        state: SessionState,
        connection_type: ConnectionType,
    ) -> Self {
        Self { session_id: session_id.into(), name: name.into(), state, connection_type }
    }

    pub fn status_dot(&self) -> StatusDot {
        StatusDot::from(self.state.clone())
    }

    pub fn connection_badge(&self) -> &'static str {
        match self.connection_type {
            ConnectionType::Local => "LOCAL",
            ConnectionType::Ssh => "SSH",
            ConnectionType::Wsl => "WSL",
            ConnectionType::Serial => "SERIAL",
            ConnectionType::Telnet => "TELNET",
        }
    }
}

/// Top session tab bar state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabBarState {
    pub tabs: Vec<TabItem>,
    pub active_index: Option<usize>,
    pub workspace_name: String,
}

impl TabBarState {
    pub fn active_tab(&self) -> Option<&TabItem> {
        self.active_index.and_then(|i| self.tabs.get(i))
    }

    pub fn open(&mut self, tab: TabItem) {
        if let Some(existing) = self.tabs.iter().position(|t| t.session_id == tab.session_id) {
            self.active_index = Some(existing);
            return;
        }
        self.tabs.push(tab);
        self.active_index = Some(self.tabs.len() - 1);
    }

    pub fn activate(&mut self, session_id: &str) -> bool {
        if let Some(idx) = self.tabs.iter().position(|t| t.session_id == session_id) {
            self.active_index = Some(idx);
            true
        } else {
            false
        }
    }

    pub fn close(&mut self, session_id: &str) -> Option<TabItem> {
        let idx = self.tabs.iter().position(|t| t.session_id == session_id)?;
        let removed = self.tabs.remove(idx);
        self.active_index = match self.active_index {
            Some(active) if active == idx => {
                if self.tabs.is_empty() { None } else { Some(active.min(self.tabs.len() - 1)) }
            }
            Some(active) if active > idx => Some(active - 1),
            other => other,
        };
        Some(removed)
    }

    /// Drag-to-reorder by moving `session_id` to `target_index`.
    pub fn reorder(&mut self, session_id: &str, target_index: usize) -> bool {
        let from = match self.tabs.iter().position(|t| t.session_id == session_id) {
            Some(i) => i,
            None => return false,
        };
        let target = target_index.min(self.tabs.len().saturating_sub(1));
        let active_id = self.active_tab().map(|t| t.session_id.clone());
        let tab = self.tabs.remove(from);
        self.tabs.insert(target, tab);
        if let Some(id) = active_id {
            self.activate(&id);
        }
        true
    }

    /// Drag-to-reorder: place `dragged` immediately before `target`.
    pub fn reorder_before(&mut self, dragged: &str, target: &str) -> bool {
        if dragged == target {
            return false;
        }
        let Some(from) = self.tabs.iter().position(|t| t.session_id == dragged) else {
            return false;
        };
        let Some(target_idx) = self.tabs.iter().position(|t| t.session_id == target) else {
            return false;
        };
        let active_id = self.active_tab().map(|t| t.session_id.clone());
        let tab = self.tabs.remove(from);
        let insert_at = if from < target_idx { target_idx - 1 } else { target_idx };
        self.tabs.insert(insert_at, tab);
        if let Some(id) = active_id {
            self.activate(&id);
        }
        true
    }

    /// Split tab indices into visible and overflow-hidden given how many tabs fit.
    /// When tabs overflow, one slot is reserved for the overflow dropdown button.
    pub fn overflow_split(&self, max_visible: usize) -> (Vec<usize>, Vec<usize>) {
        let total = self.tabs.len();
        let max_visible = max_visible.max(1);
        if total <= max_visible {
            return ((0..total).collect(), Vec::new());
        }
        let visible_count = max_visible.saturating_sub(1).max(1);
        ((0..visible_count).collect(), (visible_count..total).collect())
    }

    /// How many tabs fit into `available_width` (reserving room for fixed controls).
    pub fn max_visible_tabs(available_width: f32, tab_width: f32) -> usize {
        let tab_width = tab_width.max(1.0);
        ((available_width.max(0.0) / tab_width).floor() as usize).max(1)
    }

    pub fn set_state(&mut self, session_id: &str, state: SessionState) -> bool {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.session_id == session_id) {
            tab.state = state;
            true
        } else {
            false
        }
    }
}

/// A single profile entry in the left sidebar (`docs/03` §5.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileEntry {
    pub summary: ProfileSummary,
    pub group: Option<String>,
}

impl ProfileEntry {
    pub fn badge(&self) -> &'static str {
        match self.summary.kind.as_str() {
            "ssh" => "SSH",
            "wsl" => "WSL",
            "powershell" | "pwsh" => "PWSH",
            "serial" => "SERIAL",
            "telnet" => "TELNET",
            _ => "LOCAL",
        }
    }

    pub fn status(&self) -> &'static str {
        if self.summary.diagnostic_error_count > 0 {
            "error"
        } else if self.summary.diagnostic_warning_count > 0 {
            "warning"
        } else {
            "ok"
        }
    }
}

/// Left sidebar state: search, favorites, groups, selection and collapse.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfileListState {
    pub profiles: Vec<ProfileEntry>,
    pub query: String,
    pub favorites: Vec<String>,
    pub groups: Vec<String>,
    pub selected: Option<String>,
    pub collapsed: bool,
}

impl ProfileListState {
    pub fn set_profiles(&mut self, summaries: Vec<ProfileSummary>) {
        self.profiles = summaries
            .into_iter()
            .map(|summary| {
                let favorite = self.favorites.contains(&summary.id);
                let mut summary = summary;
                summary.favorite = summary.favorite || favorite;
                ProfileEntry { summary, group: None }
            })
            .collect();
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }

    /// Case-insensitive substring match on profile name or id.
    pub fn filtered(&self) -> Vec<&ProfileEntry> {
        let q = self.query.trim().to_lowercase();
        self.profiles
            .iter()
            .filter(|entry| {
                q.is_empty()
                    || entry.summary.name.to_lowercase().contains(&q)
                    || entry.summary.id.to_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn select(&mut self, id: Option<&str>) {
        self.selected = id.map(str::to_owned);
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        if let Some(entry) = self.profiles.iter_mut().find(|e| e.summary.id == id) {
            entry.summary.favorite = !entry.summary.favorite;
            return entry.summary.favorite;
        }
        false
    }

    pub fn toggle_collapsed(&mut self) {
        self.collapsed = !self.collapsed;
    }

    pub fn assign_group(&mut self, id: &str, group: Option<String>) {
        if let Some(entry) = self.profiles.iter_mut().find(|e| e.summary.id == id) {
            entry.group = group;
        }
    }

    /// Grouped view of filtered entries, preserving group order.
    pub fn grouped(&self) -> BTreeMap<String, Vec<&ProfileEntry>> {
        let mut out: BTreeMap<String, Vec<&ProfileEntry>> = BTreeMap::new();
        for entry in self.filtered() {
            let key = entry.group.clone().unwrap_or_else(|| "All".to_owned());
            out.entry(key).or_default().push(entry);
        }
        out
    }

    pub fn counts(&self) -> (usize, usize) {
        let total = self.profiles.len();
        let errors = self
            .profiles
            .iter()
            .map(|e| e.summary.diagnostic_error_count)
            .sum();
        (total, errors)
    }
}

/// A quick command chip from the active Profile's `quick_commands` (`docs/03` §8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickChip {
    pub id: String,
    pub label: String,
    pub template: String,
    pub needs_args: bool,
    pub confirm: bool,
    pub target: Option<Target>,
}

/// Target selector on the right of the QuickBar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetSelector {
    Active,
    AllSplits,
    Session(String),
}

impl From<TargetSelector> for Target {
    fn from(selector: TargetSelector) -> Self {
        match selector {
            TargetSelector::Active => Target::Active,
            TargetSelector::AllSplits => Target::AllSplits,
            TargetSelector::Session(id) => Target::Session(id),
        }
    }
}

/// Bottom command bar (vertical): a single panel with the quick-command chips
/// area on top and the borderless multi-line command input below (`docs/03` §8).
///
/// The draft belongs to the GUI only; it is never written back to a Profile
/// unless the user explicitly saves it as a quick command.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickBarState {
    pub chips: Vec<QuickChip>,
    pub target: Option<TargetSelector>,
    /// Free-text multi-line draft in the bottom command input box.
    pub draft: String,
    /// Whether the multi-line input block is expanded toward its max height.
    pub expanded: bool,
}

impl QuickBarState {
    pub fn set_chips(&mut self, chips: Vec<QuickChip>) {
        self.chips = chips;
    }

    pub fn chip(&self, id: &str) -> Option<&QuickChip> {
        self.chips.iter().find(|c| c.id == id)
    }

    /// Clicking a chip fills the command input box with its template; it does
    /// not execute immediately (`docs/03` §8.2).
    pub fn apply_chip_template(&mut self, id: &str) -> bool {
        if let Some(chip) = self.chip(id) {
            self.draft = chip.template.clone();
            true
        } else {
            false
        }
    }

    /// Clears the draft after a successful send.
    pub fn take_draft(&mut self) -> String {
        std::mem::take(&mut self.draft)
    }

    /// Whether Shift+Enter can insert a newline (always true for the block input).
    pub fn is_multiline(&self) -> bool {
        true
    }

    pub fn effective_target(&self, chip: &QuickChip) -> Target {
        chip.target
            .clone()
            .or_else(|| self.target.clone().map(Target::from))
            .unwrap_or(Target::Active)
    }

    /// Resolves whether invoking a chip requires a minimal arg/confirm popup.
    pub fn needs_prompt(&self, id: &str) -> bool {
        self.chip(id).is_some_and(|c| c.needs_args || c.confirm)
    }
}

/// Grouping used by the centered Profile picker overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PickerGroup {
    Recent,
    Favorites,
    Local,
    Ssh,
    Remote,
    Builtin,
    Other,
}

impl PickerGroup {
    pub const ORDER: [Self; 7] = [
        Self::Recent,
        Self::Favorites,
        Self::Local,
        Self::Ssh,
        Self::Remote,
        Self::Builtin,
        Self::Other,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Recent => "最近",
            Self::Favorites => "收藏",
            Self::Local => "PC",
            Self::Ssh => "SSH",
            Self::Remote => "远程",
            Self::Builtin => "Built-in",
            Self::Other => "其他",
        }
    }

    /// Locale key used by the GUI to render the localized group header.
    pub const fn locale_key(self) -> &'static str {
        match self {
            Self::Recent => "picker.group_recent",
            Self::Favorites => "picker.group_favorites",
            Self::Local => "picker.group_pc",
            Self::Ssh => "picker.group_ssh",
            Self::Remote => "picker.group_remote",
            Self::Builtin => "picker.group_builtin",
            Self::Other => "picker.group_other",
        }
    }

    /// English group label (also matched by case-insensitive filtering so
    /// both zh-CN and en-US group names can be searched).
    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Favorites => "Favorites",
            Self::Local => "PC",
            Self::Ssh => "SSH",
            Self::Remote => "Remote",
            Self::Builtin => "Built-in",
            Self::Other => "Other",
        }
    }
}

/// One selectable row in the Profile picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerItem {
    pub id: String,
    pub name: String,
    pub badge: String,
    pub group: PickerGroup,
    pub favorite: bool,
    pub status: String,
    /// Secondary description shown next to the name (host / device / shell).
    #[serde(default)]
    pub description: String,
    /// Free-input equivalent used by the Tabby-style BACKSPACE action (e.g.
    /// `user@host` for SSH / `COM3` for serial). `None` for non-convertible
    /// connections (local shell, WSL).
    #[serde(default)]
    pub free_input: Option<String>,
    /// Explicit ordering weight within a group (recent order, etc.).
    #[serde(default)]
    pub weight: i32,
}

/// Quick-connect row appended after profile matches while the query is non-empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerQuickItem {
    /// Stable id (`quick:ssh`, `quick:serial`, `quick:telnet`).
    pub id: String,
    /// Title pattern; `%s` is replaced with the current query.
    pub title_pattern: String,
    pub description: String,
    /// Connection kind (`ssh` / `telnet` / `serial`) selected when chosen.
    pub kind: String,
}

impl PickerQuickItem {
    pub fn title_for(&self, query: &str) -> String {
        self.title_pattern.replace("%s", query.trim())
    }
}

/// One visible picker row (profile group item or quick-connect item).
#[derive(Debug, Clone, Copy)]
pub enum PickerRow<'a> {
    Profile(&'a PickerItem),
    Quick(&'a PickerQuickItem),
}

/// Profile picker overlay state: search query, flat ordering and keyboard cursor.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProfilePickerState {
    pub open: bool,
    pub query: String,
    pub items: Vec<PickerItem>,
    /// Quick-connect rows appended when the query is non-empty.
    #[serde(default)]
    pub quick_items: Vec<PickerQuickItem>,
    /// Index into `rows()` order.
    pub selected: usize,
}

impl ProfilePickerState {
    pub fn set_items(&mut self, mut items: Vec<PickerItem>) {
        items.sort_by_key(|item| (
            item.group,
            item.weight,
            item.name.to_lowercase(),
        ));
        self.items = items;
        self.clamp_selection();
    }

    pub fn set_quick_items(&mut self, items: Vec<PickerQuickItem>) {
        self.quick_items = items;
        self.clamp_selection();
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.selected = 0;
    }

    pub fn open(&mut self) {
        self.open = true;
        self.selected = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }

    /// Profiles whose name / group / description / id / badge match every
    /// whitespace-separated term of the query (case-insensitive).
    pub fn filtered(&self) -> Vec<&PickerItem> {
        let q = self.query.trim().to_lowercase();
        let terms: Vec<&str> = q.split_whitespace().collect();
        self.items
            .iter()
            .filter(|item| {
                if terms.is_empty() {
                    return true;
                }
                let content = format!(
                    "{} {} {} {} {} {} {}",
                    item.name,
                    item.id,
                    item.badge,
                    item.description,
                    item.group.label(),
                    item.group.label_en(),
                    item.group.locale_key(),
                )
                .to_lowercase();
                terms.iter().all(|term| content.contains(term))
            })
            .collect()
    }

    /// Filtered items grouped in `PickerGroup::ORDER`, omitting empty groups.
    pub fn grouped(&self) -> Vec<(PickerGroup, Vec<&PickerItem>)> {
        let filtered = self.filtered();
        PickerGroup::ORDER
            .iter()
            .filter_map(|group| {
                let rows: Vec<&PickerItem> =
                    filtered.iter().copied().filter(|item| item.group == *group).collect();
                (!rows.is_empty()).then_some((*group, rows))
            })
            .collect()
    }

    /// All visible rows in order: filtered profiles, then quick-connect rows
    /// (only when the query is non-empty, matching Tabby).
    pub fn rows(&self) -> Vec<PickerRow<'_>> {
        let mut out: Vec<PickerRow<'_>> = self
            .filtered()
            .into_iter()
            .map(PickerRow::Profile)
            .collect();
        if !self.query.trim().is_empty() {
            out.extend(self.quick_items.iter().map(PickerRow::Quick));
        }
        out
    }

    fn clamp_selection(&mut self) {
        let len = self.rows().len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.rows().len();
        if len == 0 {
            self.selected = 0;
            return;
        }
        let current = self.selected.min(len - 1) as isize;
        let next = (current + delta).rem_euclid(len as isize) as usize;
        self.selected = next;
    }

    pub fn selected_row(&self) -> Option<PickerRow<'_>> {
        let rows = self.rows();
        rows.get(self.selected.min(rows.len().saturating_sub(1))).copied()
    }

    pub fn selected_item(&self) -> Option<&PickerItem> {
        match self.selected_row() {
            Some(PickerRow::Profile(item)) => Some(item),
            _ => None,
        }
    }

    pub fn selected_quick(&self) -> Option<&PickerQuickItem> {
        match self.selected_row() {
            Some(PickerRow::Quick(item)) => Some(item),
            _ => None,
        }
    }

    pub fn selected_id(&self) -> Option<String> {
        self.selected_item().map(|item| item.id.clone())
    }

    /// Tabby's `canEditSelected`: empty query, a selected convertible profile,
    /// and quick-connect providers present.
    pub fn can_edit_selection(&self) -> bool {
        self.query.trim().is_empty()
            && !self.quick_items.is_empty()
            && self.selected_item().is_some_and(|item| item.free_input.is_some())
    }

    /// Flat index of an item id in filtered order (for highlighting in grouped lists).
    pub fn filtered_index_of(&self, id: &str) -> Option<usize> {
        self.filtered().iter().position(|item| item.id == id)
    }
}

/// Profile sidebar context-menu actions (`docs/03` §5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileMenuAction {
    Connect,
    Edit,
    Duplicate,
    ToggleFavorite,
    SetDefault,
}

impl ProfileMenuAction {
    pub const ALL: [Self; 5] = [
        Self::Connect,
        Self::Edit,
        Self::Duplicate,
        Self::ToggleFavorite,
        Self::SetDefault,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Connect => "Connect",
            Self::Edit => "Edit",
            Self::Duplicate => "Duplicate",
            Self::ToggleFavorite => "Add to Favorites",
            Self::SetDefault => "Set as Default",
        }
    }
}

/// Configurable read-only status bar fields (`docs/03` §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusBarField {
    Profile,
    SessionState,
    Transport,
    Shell,
    Encoding,
    Cwd,
    Latency,
    Mcp,
    CoreVersion,
}

impl StatusBarField {
    pub const ALL: [Self; 9] = [
        Self::Profile,
        Self::SessionState,
        Self::Transport,
        Self::Shell,
        Self::Encoding,
        Self::Cwd,
        Self::Latency,
        Self::Mcp,
        Self::CoreVersion,
    ];
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusBarState {
    pub fields: BTreeMap<StatusBarField, String>,
    pub visible: Vec<StatusBarField>,
}

impl StatusBarState {
    pub fn set(&mut self, field: StatusBarField, value: impl Into<String>) {
        self.fields.insert(field, value.into());
    }

    pub fn get(&self, field: StatusBarField) -> Option<&str> {
        self.fields.get(&field).map(String::as_str)
    }

    pub fn render_line(&self) -> String {
        let order: &[StatusBarField] = if self.visible.is_empty() {
            &StatusBarField::ALL
        } else {
            &self.visible
        };
        order
            .iter()
            .filter_map(|f| self.fields.get(f).map(|v| format!("{v}")))
            .collect::<Vec<_>>()
            .join(" │ ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(id: &str, errors: usize) -> ProfileSummary {
        ProfileSummary {
            id: id.into(),
            name: format!("Profile {id}"),
            kind: "ssh".into(),
            favorite: false,
            diagnostic_error_count: errors,
            diagnostic_warning_count: 0,
            auto: false,
        }
    }

    #[test]
    fn tab_bar_lifecycle_and_reorder() {
        let mut tabs = TabBarState::default();
        tabs.workspace_name = "Workspace".into();
        tabs.open(TabItem::new("s1", "dev", SessionState::Connected, ConnectionType::Local));
        tabs.open(TabItem::new("s2", "ubuntu", SessionState::Reconnecting, ConnectionType::Ssh));
        assert_eq!(tabs.active_tab().unwrap().session_id, "s2");
        assert_eq!(tabs.tabs[1].status_dot(), StatusDot::Pending);
        assert_eq!(tabs.tabs[1].connection_badge(), "SSH");
        assert_eq!(StatusDot::from(SessionState::Failed), StatusDot::Failed);
        assert_eq!(StatusDot::Failed.label(), "Failed");

        assert!(tabs.reorder("s1", 1));
        assert_eq!(tabs.tabs[0].session_id, "s2");
        assert_eq!(tabs.active_tab().unwrap().session_id, "s2"); // active tab preserved

        assert!(tabs.set_state("s1", SessionState::Connected));
        assert!(tabs.close("s1").is_some());
        assert_eq!(tabs.active_tab().unwrap().session_id, "s2");
        assert!(tabs.close("s2").is_some());
        assert_eq!(tabs.active_index, None);
    }

    #[test]
    fn profile_list_search_favorites_groups_counts() {
        let mut list = ProfileListState::default();
        list.set_profiles(vec![summary("dev-server", 0), summary("wsl-ubuntu", 2)]);
        list.assign_group("dev-server", Some("Work".into()));
        assert_eq!(list.counts(), (2, 2));
        assert_eq!(list.profiles[1].status(), "error");
        assert_eq!(list.profiles[0].badge(), "SSH");

        list.set_query("WSL");
        assert_eq!(list.filtered().len(), 1);
        assert_eq!(list.filtered()[0].summary.id, "wsl-ubuntu");
        list.set_query("");
        assert_eq!(list.grouped().get("Work").unwrap().len(), 1);

        assert!(list.toggle_favorite("wsl-ubuntu"));
        assert!(list.profiles[1].summary.favorite);
        list.select(Some("dev-server"));
        assert_eq!(list.selected.as_deref(), Some("dev-server"));
        list.toggle_collapsed();
        assert!(list.collapsed);
    }

    #[test]
    fn quick_bar_is_vertical_with_chips_row_and_command_input_block() {
        let mut bar = QuickBarState::default();
        bar.set_chips(vec![
            QuickChip {
                id: "logs".into(),
                label: "logs".into(),
                template: "tail -f app.log".into(),
                needs_args: false,
                confirm: false,
                target: None,
            },
            QuickChip {
                id: "restart".into(),
                label: "restart".into(),
                template: "systemctl restart ${service}".into(),
                needs_args: true,
                confirm: true,
                target: Some(Target::AllSplits),
            },
        ]);
        bar.target = Some(TargetSelector::Active);

        // Bottom bar is stacked vertically: row height + full-width input block.
        assert_eq!(
            layout::QUICK_BAR_HEIGHT,
            layout::QUICK_COMMANDS_ROW_HEIGHT + layout::COMMAND_INPUT_HEIGHT
        );
        assert!(bar.is_multiline());

        // Clicking a chip fills the bottom input box instead of executing immediately.
        assert!(bar.apply_chip_template("logs"));
        assert_eq!(bar.draft, "tail -f app.log");
        assert!(bar.apply_chip_template("restart"));
        assert_eq!(bar.draft, "systemctl restart ${service}");
        assert!(!bar.apply_chip_template("missing"));

        // Sending consumes the draft; the input block starts empty again.
        assert_eq!(bar.take_draft(), "systemctl restart ${service}");
        assert!(bar.draft.is_empty());

        assert_eq!(bar.effective_target(bar.chip("logs").unwrap()), Target::Active);
        assert_eq!(bar.effective_target(bar.chip("restart").unwrap()), Target::AllSplits);
        assert!(!bar.needs_prompt("logs"));
        assert!(bar.needs_prompt("restart"));
    }

    #[test]
    fn status_bar_renders_configured_fields() {
        let mut bar = StatusBarState::default();
        bar.set(StatusBarField::Profile, "dev-server.yaml");
        bar.set(StatusBarField::SessionState, "SSH Connected");
        bar.set(StatusBarField::CoreVersion, "Core v0.1");
        assert_eq!(
            bar.render_line(),
            "dev-server.yaml │ SSH Connected │ Core v0.1"
        );
        bar.visible = vec![StatusBarField::Profile];
        assert_eq!(bar.render_line(), "dev-server.yaml");
    }

    #[test]
    fn workspace_layout_clamps_and_computes_effective_dimensions() {
        let mut layout = WorkspaceLayout::default();
        assert_eq!(layout.sidebar_width, 240);
        assert!(layout.sidebar_collapsed, "sidebar is collapsed by default");
        assert_eq!(layout.effective_sidebar_width(), 0);
        layout.toggle_collapsed();
        assert!(!layout.sidebar_collapsed);
        assert_eq!(layout.effective_sidebar_width(), 240);
        assert_eq!(layout.bottom_bar_height, 108);
        assert_eq!(layout.input_block_height(), 70);
        assert!(!layout.bottom_bar_hidden);
        assert_eq!(layout.effective_bottom_bar_height(), 108);

        layout.set_sidebar_width(10);
        assert_eq!(layout.sidebar_width, 180);
        layout.set_sidebar_width(9999);
        assert_eq!(layout.sidebar_width, 480);
        layout.set_bottom_bar_height(10);
        assert_eq!(layout.bottom_bar_height, 96);
        layout.set_bottom_bar_height(500);
        assert_eq!(layout.bottom_bar_height, 320);
        assert_eq!(layout.input_block_height(), 282);

        layout.toggle_collapsed();
        assert!(layout.sidebar_collapsed);
        assert_eq!(layout.effective_sidebar_width(), 0);

        layout.toggle_bottom_bar_hidden();
        assert!(layout.bottom_bar_hidden);
        assert_eq!(layout.effective_bottom_bar_height(), 0);
        layout.set_bottom_bar_hidden(false);
        assert_eq!(layout.effective_bottom_bar_height(), 320);
        layout.set_bottom_bar_height(108);
        assert_eq!(layout.effective_bottom_bar_height(), 108);

        let normalized = WorkspaceLayout {
            sidebar_width: 5,
            sidebar_collapsed: false,
            bottom_bar_height: u32::MAX,
            bottom_bar_hidden: true,
            default_profile: None,
            open_profiles: vec!["a".into()],
        }
        .normalized();
        assert_eq!(normalized.sidebar_width, 180);
        assert_eq!(normalized.bottom_bar_height, 320);
        assert!(normalized.bottom_bar_hidden);
    }

    #[test]
    fn tab_overflow_split_reserves_overview_slot() {
        let mut tabs = TabBarState::default();
        for i in 0..6 {
            tabs.open(TabItem::new(
                format!("s{i}"),
                format!("tab{i}"),
                SessionState::Connected,
                ConnectionType::Local,
            ));
        }
        let (visible, hidden) = tabs.overflow_split(4);
        assert_eq!(visible, vec![0, 1, 2]);
        assert_eq!(hidden, vec![3, 4, 5]);
        let (visible, hidden) = tabs.overflow_split(10);
        assert_eq!(visible.len(), 6);
        assert!(hidden.is_empty());
        assert_eq!(TabBarState::max_visible_tabs(700.0, 176.0), 3);
        assert_eq!(TabBarState::max_visible_tabs(10.0, 176.0), 1);

        // reorder_before moves a tab in front of the target while preserving active tab.
        tabs.activate("s2");
        assert!(tabs.reorder_before("s5", "s1"));
        let order: Vec<&str> = tabs.tabs.iter().map(|t| t.session_id.as_str()).collect();
        assert_eq!(order, vec!["s0", "s5", "s1", "s2", "s3", "s4"]);
        assert_eq!(tabs.active_tab().unwrap().session_id, "s2");
        assert!(!tabs.reorder_before("s5", "s5"));
    }

    #[test]
    fn picker_groups_filters_and_moves_selection() {
        let mut picker = ProfilePickerState::default();
        picker.set_items(vec![
            PickerItem {
                id: "local-default".into(),
                name: "Local Shell".into(),
                badge: "LOCAL".into(),
                group: PickerGroup::Local,
                favorite: false,
                status: "ok".into(),
                description: String::new(),
                free_input: None,
                weight: 0,
            },
            PickerItem {
                id: "dev".into(),
                name: "Dev Server".into(),
                badge: "SSH".into(),
                group: PickerGroup::Ssh,
                favorite: true,
                status: "ok".into(),
                description: "example.com".into(),
                free_input: Some("dev@example.com".into()),
                weight: 0,
            },
            PickerItem {
                id: "recent1".into(),
                name: "Recent".into(),
                badge: "WSL".into(),
                group: PickerGroup::Recent,
                favorite: false,
                status: "warning".into(),
                description: String::new(),
                free_input: None,
                weight: 0,
            },
        ]);
        picker.open();
        let groups = picker.grouped();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].0, PickerGroup::Recent);
        assert_eq!(picker.selected_item().unwrap().id, "recent1");
        picker.move_selection(1);
        assert_eq!(picker.selected_item().unwrap().id, "local-default");
        picker.move_selection(-1);
        assert_eq!(picker.selected_id().as_deref(), Some("recent1"));
        picker.move_selection(-1);
        assert_eq!(picker.selected_id().as_deref(), Some("dev"));
        picker.set_query("ssh");
        assert_eq!(picker.filtered().len(), 1);
        assert_eq!(picker.selected_id().as_deref(), Some("dev"));
        picker.set_query("zzz");
        assert!(picker.selected_item().is_none());
        assert!(picker.grouped().is_empty());
        picker.close();
        assert!(!picker.open);
    }

    #[test]
    fn picker_appends_quick_rows_only_when_query_non_empty() {
        let mut picker = ProfilePickerState::default();
        picker.set_items(vec![PickerItem {
            id: "ubuntu".into(),
            name: "ubuntu".into(),
            badge: "SSH".into(),
            group: PickerGroup::Local,
            favorite: false,
            status: "ok".into(),
            description: "115.159.92.210".into(),
            free_input: Some("root@115.159.92.210".into()),
            weight: 0,
        }]);
        picker.set_quick_items(vec![
            PickerQuickItem {
                id: "quick:ssh".into(),
                title_pattern: "Connect to \"%s\"...".into(),
                description: "(SSH)".into(),
                kind: "ssh".into(),
            },
            PickerQuickItem {
                id: "quick:serial".into(),
                title_pattern: "Connect to \"%s\"...".into(),
                description: "(SERIAL)".into(),
                kind: "serial".into(),
            },
        ]);
        picker.open();
        // Empty query: only profiles, no quick rows; free-input conversion allowed.
        assert_eq!(picker.rows().len(), 1);
        assert!(picker.can_edit_selection());
        assert_eq!(picker.selected_id().as_deref(), Some("ubuntu"));
        // Description/group matching is case-insensitive.
        picker.set_query("115.159");
        assert_eq!(picker.filtered().len(), 1);
        picker.set_query("pc");
        assert_eq!(picker.filtered().len(), 1);
        picker.set_query("com");
        assert_eq!(picker.selected_row().map(|r| match r {
            PickerRow::Quick(item) => item.id.as_str(),
            PickerRow::Profile(item) => item.id.as_str(),
        }), Some("quick:ssh"));
        assert!(!picker.can_edit_selection());
        picker.move_selection(1);
        assert_eq!(picker.selected_quick().unwrap().kind, "serial");
        assert_eq!(picker.quick_items[0].title_for("  com3 "), "Connect to \"com3\"...");
        picker.set_query("  ");
        assert_eq!(picker.rows().len(), 1);
    }
}
