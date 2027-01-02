//! Everything the sidebar view model reads besides the store: the sidebar's own UI state, the
//! settings it depends on, and the facts only the host knows (browser tabs, git diff stats, the
//! close-after-done and delayed-send timers it owns).

use ghostex_settings_catalog::built_in_extensions;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::tags::{TagCatalog, TagListItem};
use super::view::SessionView;
use crate::keys::{ProjectKey, SessionKey};

/// The machine tab id of this computer's daemon.
pub const LOCAL_MACHINE_ID: &str = "local";

/// The connection state word of a machine the host can build a list for.
pub const MACHINE_STATE_CONNECTED: &str = "connected";

/// One machine tab, as the host knows it.
///
/// The machine tabs are the host's list, not the store's: which machines are saved, whether they
/// are enabled in the sidebar, what the user named them, and how their SSH tunnel is doing are all
/// facts of the remote transport. The store only holds their rows, and only for the ones the host
/// says it feeds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineTabInput {
    /// [`LOCAL_MACHINE_ID`], or the saved remote machine's settings id.
    pub machine_id: String,
    pub label: String,
    /// Its short name for the sidebar's pills (`machine_short_names.rs`); the label's when empty.
    pub short_name: String,
    /// The short name picked for it, kept by its gxserver (`computer_short_names.rs`), which its
    /// Ghostex AI and Autopilot rows read; `None` when none is picked or not read yet.
    pub picked_short_name: Option<String>,
    /// The host's connection state word (`connected`, `connecting`, `disconnected`, `sshFailed`,
    /// and the rest of the connect ladder). Always `connected` for this computer.
    pub state: String,
    /// The already-sanitized failure summary, when the host has one.
    pub message: Option<String>,
    /// The host subscribes to this machine's presentation and feeds it into the store, so a list
    /// can be built for it. A machine the host does not feed keeps whatever the caller drew.
    pub fed: bool,
    /// The machine's gxserver is the one this computer runs (a saved machine that points back at
    /// this computer), which its list says (`machine_connection::machine_notice`).
    pub this_computer: bool,
}

impl MachineTabInput {
    pub fn is_local(&self) -> bool {
        self.machine_id == LOCAL_MACHINE_ID
    }

    pub fn is_connected(&self) -> bool {
        self.state == MACHINE_STATE_CONNECTED
    }
}

/// Which sessions a project's list shows first, and in which order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionSortMode {
    /// Pinned first, then by activity and recency.
    #[default]
    LastActivity,
    /// Pinned first, then the saved order.
    Manual,
}

/// The section headings of a project's session list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SectionId {
    Browser,
    /// The threads of the chat a lane's header stands for (`lanes.rs`).
    Threads,
    Pinned,
    /// Autopilot supervisor sessions lifted into Main Hub (`chief.rs`, `merged.rs`).
    Autopilot,
    Drafts,
    /// Sessions whose agent is working, while Group working sessions is on (ordering.rs
    /// `is_grouped_working`).
    Working,
    Sessions,
    /// Plain terminals, without an agent (ordering.rs `is_plain_terminal`).
    Terminals,
    Parked,
    Snoozed,
}

impl SectionId {
    /// Render order of the headings.
    pub const ORDER: [SectionId; 10] = [
        SectionId::Browser,
        SectionId::Threads,
        SectionId::Pinned,
        SectionId::Autopilot,
        SectionId::Drafts,
        SectionId::Working,
        SectionId::Sessions,
        SectionId::Terminals,
        SectionId::Parked,
        SectionId::Snoozed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SectionId::Browser => "browser",
            SectionId::Threads => "threads",
            SectionId::Pinned => "pinned",
            SectionId::Autopilot => "autopilot",
            SectionId::Drafts => "drafts",
            SectionId::Working => "working",
            SectionId::Sessions => "sessions",
            SectionId::Terminals => "terminals",
            SectionId::Parked => "parked",
            SectionId::Snoozed => "snoozed",
        }
    }

    /// The section a renderer's command names.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ORDER
            .into_iter()
            .find(|section| section.as_str() == id)
    }
}

/// Which of a project's section headings are collapsed. Drafts, Working, Parked, Snoozed and
/// Autopilot start collapsed; Pinned, Autopilot (when open), Sessions and Terminals are persisted.
///
/// CDXC:Chief 2026-11-27 DECISION:
/// User (Q5289 A): Autopilot's supervisor keeps its own Autopilot section under the Ghostex AI rows,
/// and "always collapse autopilot section by default".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionCollapse {
    pub browser: bool,
    pub pinned: bool,
    pub autopilot: bool,
    pub drafts: bool,
    pub working: bool,
    pub sessions: bool,
    pub terminals: bool,
    pub parked: bool,
    pub snoozed: bool,
    /// Not stored: the fold of the coordinator whose threads they are
    /// (`SidebarCollapseState::expanded_coordinators`).
    pub threads: bool,
}

impl Default for SectionCollapse {
    fn default() -> Self {
        Self {
            browser: false,
            pinned: false,
            autopilot: true,
            drafts: true,
            working: true,
            sessions: false,
            terminals: false,
            parked: true,
            snoozed: true,
            threads: true,
        }
    }
}

impl SectionCollapse {
    pub fn get(&self, section: SectionId) -> bool {
        match section {
            SectionId::Browser => self.browser,
            SectionId::Pinned => self.pinned,
            SectionId::Autopilot => self.autopilot,
            SectionId::Drafts => self.drafts,
            SectionId::Working => self.working,
            SectionId::Sessions => self.sessions,
            SectionId::Terminals => self.terminals,
            SectionId::Parked => self.parked,
            SectionId::Snoozed => self.snoozed,
            SectionId::Threads => self.threads,
        }
    }

    pub fn set(&mut self, section: SectionId, collapsed: bool) {
        match section {
            SectionId::Browser => self.browser = collapsed,
            SectionId::Pinned => self.pinned = collapsed,
            SectionId::Autopilot => self.autopilot = collapsed,
            SectionId::Drafts => self.drafts = collapsed,
            SectionId::Working => self.working = collapsed,
            SectionId::Sessions => self.sessions = collapsed,
            SectionId::Terminals => self.terminals = collapsed,
            SectionId::Parked => self.parked = collapsed,
            SectionId::Snoozed => self.snoozed = collapsed,
            SectionId::Threads => self.threads = collapsed,
        }
    }
}

/// Which projects the sidebar lists: the user's projects, or one row per Hermes profile.
///
/// CDXC:Bots 2026-09-26 DECISION:
/// User: Bots is a sidebar mode, entered from a Hermes-logo button, off by default.
/// Projects mode never lists a bot project and Bots mode lists only bot projects, ignoring the Space filter.
/// The mode is remembered across restarts beside the selected Space.
///
/// CDXC:Extensions 2026-11-14 DECISION:
/// Q24, user: a sidebar extension gets its own sidebar mode, like Bots. `Extension(id)` swaps the whole list for that extension's panel (`extension_panel.rs`); underneath, the list is built as Projects, so leaving the mode shows exactly what was there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SidebarMode {
    #[default]
    Projects,
    Bots,
    /// Only the Autopilot rows, one per computer (`chief.rs` `split_autopilot_rows`).
    Autopilot,
    /// Only the GBots, the rail's GBots space (`gbots.rs`).
    Gbots,
    Extension(String),
}

impl SidebarMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "projects" => Some(SidebarMode::Projects),
            "bots" => Some(SidebarMode::Bots),
            "autopilot" => Some(SidebarMode::Autopilot),
            "gbots" => Some(SidebarMode::Gbots),
            other => other
                .strip_prefix(EXTENSION_MODE_PREFIX)
                .filter(|id| !id.is_empty())
                .map(|id| SidebarMode::Extension(id.to_string())),
        }
    }

    /// The saved and command form: `projects`, `bots`, `extension:<id>`.
    pub fn as_wire(&self) -> String {
        match self {
            SidebarMode::Projects => "projects".to_string(),
            SidebarMode::Bots => "bots".to_string(),
            SidebarMode::Autopilot => "autopilot".to_string(),
            SidebarMode::Gbots => "gbots".to_string(),
            SidebarMode::Extension(id) => format!("{EXTENSION_MODE_PREFIX}{id}"),
        }
    }

    /// The sidebar extension whose mode this is.
    pub fn extension_id(&self) -> Option<&str> {
        match self {
            SidebarMode::Extension(id) => Some(id),
            _ => None,
        }
    }
}

const EXTENSION_MODE_PREFIX: &str = "extension:";

/// What the user collapsed and expanded. Group ids key the project rows; the storage id (a
/// project's own id, or the group id for a user-made group) keys everything below a project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarCollapseState {
    pub collapsed_groups: BTreeSet<String>,
    /// Keyed by `<section key>:<collection id>`.
    pub collapsed_collections: BTreeSet<String>,
    pub expanded_hover_actions: BTreeSet<String>,
    /// Projects whose folder rows the user unfolded with the folder count chip, by storage id.
    pub expanded_project_folders: BTreeSet<String>,
    /// Coordinators whose threads the user unfolded during this run, by the coordinator's sidebar
    /// row id. Every other coordinator is folded.
    ///
    /// CDXC:Coordinators 2026-11-20 DECISION:
    /// User: "when I connect or whenever we open the app, the coordinators need to be collapsed,
    /// not expanded." A coordinator starts folded on launch and when a computer's sessions first
    /// appear, so this is the set of the ones the user opened since, and it is never stored. It
    /// replaces the stored `collapsedCoordinatorsById` set (left in old envelopes, unread).
    pub expanded_coordinators: BTreeSet<String>,
    /// Coordinators whose older threads (idle for two hours) the user listed, by sidebar row id.
    pub expanded_coordinator_older_threads: BTreeSet<String>,
    /// Main Hub's per-computer folds the user unfolded during this run. Never stored. Nothing folds
    /// since 2026-11-29: every computer's Ghostex AI and Autopilot row shows on its own
    /// (`chief.rs` `order_home_machine_rows`).
    pub expanded_machine_folds: BTreeSet<String>,
    /// The computers whose sessions a merged project hides, keyed by [`project_machine_key`]
    /// (CDXC:RemoteMachines 2026-11-15 in `merged.rs`).
    pub hidden_project_machines: BTreeSet<String>,
    /// The computers left out of the whole sidebar, by machine id (`computers.rs`).
    pub hidden_machines: BTreeSet<String>,
    pub section_collapse: BTreeMap<String, SectionCollapse>,
    /// Keyed by section key (`local`, `remote:<machine>`).
    pub selected_space_by_section: BTreeMap<String, String>,
    /// The Spaces of each section in the order they were last chosen, newest first, capped at
    /// [`MAX_RECENT_SPACE_IDS`]: which ones the Spaces row holds when they don't all fit. Keyed by
    /// section key.
    pub recent_spaces_by_section: BTreeMap<String, Vec<String>>,
    /// The sessions each Space of each section was last focused into, newest first, capped at
    /// [`MAX_RECENT_SPACE_SESSION_IDS`]. Keyed by section key, then by Space id.
    ///
    /// This is what a Space switch restores the focus to when `sidebarSpaceSwitchBehavior` is
    /// `restore`. It is written on every focus change, which is why it is a plain list and not
    /// something richer: a value the sidebar writes that often has to be cheap to compare.
    pub recent_sessions_by_space: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// The mode the user left the sidebar in. Read through [`effective_sidebar_mode`], which falls
    /// back to Projects while Bots is switched off.
    pub sidebar_mode: SidebarMode,
    /// The sidebar extensions the user moved below the Projects list.
    pub extension_dock: ExtensionDock,
}

/// The split sidebar's lower part: the sidebar extensions whose mode the user moved below the
/// Projects list, the one it shows, and its height and fold.
///
/// CDXC:Extensions 2026-12-18 DECISION:
/// Issue #1809, the user's picks Q1881 (A, split sidebar: Projects above, the extension's panel below, each with its own scroll, a line to drag between them, the panel folding to its title and keeping its height and fold) and Q1882 (one extension at a time, a button for each in the panel's title). The user moves an extension there by right-clicking its button at the top and back from the panel's title, so it works with extensions people already have; it is this computer's sidebar state, never a new `where` value in the extension's manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionDock {
    /// Extension ids, in the order they were moved down.
    pub docked: Vec<String>,
    /// The one the panel shows; the first docked one when unset or gone.
    pub active: Option<String>,
    /// The panel's height in points before zoom, title included; a default when unset.
    pub height: Option<u32>,
    pub folded: bool,
}

impl ExtensionDock {
    pub fn contains(&self, extension_id: &str) -> bool {
        self.docked.iter().any(|docked| docked == extension_id)
    }
}

/// The key [`SidebarCollapseState::hidden_project_machines`] holds for one computer of one project
/// row: the project row's group id and the computer's id (`MachineChip::machine_id`). Only ever
/// compared whole, never split.
pub fn project_machine_key(group_id: &str, machine_id: &str) -> String {
    format!("{group_id}|{machine_id}")
}

/// `MAX_RECENT_SIDEBAR_SPACE_SESSION_IDS`.
pub const MAX_RECENT_SPACE_SESSION_IDS: usize = 20;

/// How many of a section's last chosen Spaces are remembered: more than a row can hold.
pub const MAX_RECENT_SPACE_IDS: usize = 24;

/// Projects and collections the user hid from the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarHiddenItems {
    pub group_ids: Vec<String>,
    /// `<section key>:<collection id>`.
    pub collection_keys: Vec<String>,
    /// Projects Ghostex hid once on its own (Autopilot's project, `SidebarUiStore::hide_once`), so
    /// one the user shows again is never hidden again.
    pub auto_hidden_group_ids: Vec<String>,
    /// The hidden projects and collections (their ids above) that are in the list anyway, because a
    /// chat of them was put on screen. Never saved, like Show Hidden: a restart hides them again.
    ///
    /// CDXC:Sidebar 2026-12-25 WHY:
    /// A new session in a hidden project turned Show Hidden on for its row to be seen, so every hidden project came back with it and stayed until a restart. Now only the hidden thing the row is in comes back. It is not unhidden for good, because a notification or Autopilot opening a chat is not the user's Unhide.
    pub shown_again: Vec<String>,
}

impl SidebarHiddenItems {
    /// Whether the list leaves this project out while Show Hidden is off.
    pub fn hides_group(&self, group_id: &str) -> bool {
        self.hides(&self.group_ids, group_id)
    }

    /// Whether the list leaves this collection out while Show Hidden is off, by its
    /// `<section key>:<collection id>`.
    pub fn hides_collection(&self, storage_id: &str) -> bool {
        self.hides(&self.collection_keys, storage_id)
    }

    fn hides(&self, hidden: &[String], id: &str) -> bool {
        let has = |list: &[String]| list.iter().any(|held| held == id);
        has(hidden) && !has(&self.shown_again)
    }
}

/// What the list keeps in place for the user being there, however long nothing went on in it.
///
/// CDXC:Islands 2026-12-28 WHY:
/// In Ghostex Flow a swipe changes what is on screen, and the list grew and shrank with every lane: an old project came into Active projects with all its chats and went again, and an open coordinator listed its idle thread and tucked it away. There the list goes by what the user opened last, also once they swiped on. A project they only swiped to is one folded header (`Stay::Passing`); a thread they only swiped to stays behind "N older threads", and the drawn row above it has the highlight.
/// SEE-ALSO: the user's decision in apps/desktop/src/app/islands/switch.rs (`Islands::opened`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OpenedLast {
    /// Not in Flow: what is on screen.
    #[default]
    OnScreen,
    Flow {
        session: Option<SessionKey>,
        /// The project they unfolded or went to since, by its sidebar group id.
        group: Option<String>,
    },
}

/// Whether a project that the list would leave out stays in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stay {
    No,
    /// Only while a swipe is there, as its folded header.
    Passing,
    Yes,
}

impl OpenedLast {
    /// Whether an open coordinator lists this thread although it is idle.
    pub(crate) fn lists(&self, thread: &SessionView) -> bool {
        match self {
            Self::OnScreen => thread.is_focused || thread.is_visible,
            Self::Flow { session, .. } => session.is_some() && *session == thread.row.key,
        }
    }

    /// Whether the user is in a project whose session is `focused` or that is `active`: a strip of
    /// Flow is a project's also with nothing open in it.
    pub(crate) fn here(&self, focused: bool, active: bool) -> bool {
        focused || (active && *self != Self::OnScreen)
    }

    /// `here`: the user is in the project of group `owner`, which has these `rows`.
    pub(crate) fn stay(&self, owner: &str, rows: &[SessionView], here: bool) -> Stay {
        let opened = match self {
            Self::OnScreen => here,
            Self::Flow { session, group } => {
                // The project of a session that ended since is still the one the user opened.
                let project = session.as_ref().map(|session| session.project_key());
                let is_owner = group.as_deref() == Some(owner)
                    || (project.as_ref()).is_some_and(|it| it.to_sidebar_group_id() == owner);
                // A project on several computers has an id of its own in the list.
                let went = group
                    .as_deref()
                    .and_then(ProjectKey::parse_sidebar_group_id);
                let copy = |row: &SessionView| {
                    let mut opened = project.iter().chain(&went);
                    row.row.key.as_ref().is_some_and(|key| {
                        opened
                            .any(|it| it.machine == key.machine && it.project_id == key.project_id)
                    })
                };
                is_owner || rows.iter().any(|row| self.lists(row) || copy(row))
            }
        };
        match (opened, here) {
            (true, _) => Stay::Yes,
            (false, true) => Stay::Passing,
            (false, false) => Stay::No,
        }
    }
}

/// The sidebar's own state: what is collapsed, hidden, filtered, and selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarUiState {
    pub selected_machine_id: String,
    pub collapse: SidebarCollapseState,
    pub hidden_items: SidebarHiddenItems,
    pub show_hidden: bool,
    /// The Show all projects row is on: `hide_projects_without_sessions` draws every project.
    pub show_all_projects: bool,
    /// Tag filters the user ticked, already pruned to the enabled and visible ones.
    pub selected_tag_filters: Vec<String>,
    /// Sidebar row ids of a multi-selection.
    pub selected_session_ids: Vec<String>,
    /// Per remote machine, the failure state word whose notice the user shrank to a pill. Never
    /// persisted (`machine_connection::machine_notice`).
    pub collapsed_machine_notices: BTreeMap<String, String>,
    /// Set by the host for the list it draws. Never persisted.
    pub opened_last: OpenedLast,
    /// The order the last build left each unfolded coordinator's workers in, handed back by the
    /// host (`worker_order.rs`). Never persisted.
    pub worker_order: super::worker_order::WorkerOrder,
}

impl Default for SidebarUiState {
    fn default() -> Self {
        Self {
            selected_machine_id: LOCAL_MACHINE_ID.to_string(),
            collapse: SidebarCollapseState::default(),
            hidden_items: SidebarHiddenItems::default(),
            show_hidden: false,
            show_all_projects: false,
            selected_tag_filters: Vec::new(),
            selected_session_ids: Vec::new(),
            collapsed_machine_notices: BTreeMap::new(),
            opened_last: OpenedLast::default(),
            worker_order: Default::default(),
        }
    }
}

impl SidebarUiState {
    /// The key a section's Space selection and collection storage ids are built from.
    pub fn section_key(&self) -> String {
        if self.selected_machine_id == LOCAL_MACHINE_ID {
            LOCAL_MACHINE_ID.to_string()
        } else {
            format!("remote:{}", self.selected_machine_id)
        }
    }
}

/// The setting behind the Sort & Filter page's Group Working Sessions row and its Settings switch.
pub const GROUP_WORKING_SESSIONS_SETTING_KEY: &str = "groupWorkingSessions";

/// The setting behind Worktree sessions show in their project (CDXC:Worktrees 2026-11-06 in
/// `worktree_fold.rs`).
pub const WORKTREE_SESSIONS_IN_PROJECT_SETTING_KEY: &str = "worktreeSessionsInProject";

/// The setting behind Merge copies of the same repository (CDXC:RemoteMachines 2026-11-09 in
/// `merged.rs`).
pub const MERGE_REPOSITORY_COPIES_SETTING_KEY: &str = "sidebarMergeRepositoryCopies";

/// The setting behind Hide sessions and projects from computers that aren't connected
/// (CDXC:RemoteMachines 2026-11-15 in `merged.rs`).
pub const HIDE_DISCONNECTED_MACHINES_SETTING_KEY: &str = "sidebarHideDisconnectedMachines";

/// The setting behind Settings > Sessions > Advanced's Pinned order.
pub const PINNED_SESSION_ORDER_SETTING_KEY: &str = "pinnedSessionOrder";
/// CDXC:Sidebar 2026-12-07 DECISION:
/// User: "add a setting called "Allow subproject session groups" in sidebar settings (with preview) ... only show this setting if this was enabled / make this setting under Power User Flags / please make this disabled by default". While it is off the session menu has no Move to New Group or Move to Group page; a session already in a group keeps its group, can be dragged out, and its menu offers Remove from Group so there is still a way back.
pub const SUBPROJECT_SESSION_GROUPS_SETTING_KEY: &str = "allowSubprojectSessionGroups";

/// The setting behind Settings > Sidebar's Session order, shown while the Unified sidebar is on.
pub const UNIFIED_SESSION_ORDER_SETTING_KEY: &str = "unifiedSessionOrder";

/// The setting behind Settings > Sidebar's Session order, shown while the Project sidebar is on.
pub const PROJECT_SESSION_ORDER_SETTING_KEY: &str = "projectSessionOrder";

/// How pinned sessions are ordered, in the Project sidebar's Pinned and among the Unified
/// sidebar's pinned cards.
///
/// CDXC:Sidebar 2026-11-07 DECISION:
/// User: "im not able to rearrange pinned sessions in the sidebar anymore. pls also add toggle to either allow rearranging them or make the pinned sessions in the sidebar sort by most recently updated one (under advanced)". Settings > Sessions > Advanced has Pinned order (`pinnedSessionOrder`): Manual, the default, keeps the order the user drags pinned sessions into (gxserver's `sidebarOrder`, one order for both sidebars); Most recently updated (`recent`) orders them by when each last came back to the user (`unified_sidebar::came_back_ms`, the Unified list's own clock), newest first, and a pinned session can no longer be dragged among the pinned ones. The phone follows the computer's choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PinnedSessionOrder {
    #[default]
    Manual,
    Recent,
}

/// How the Unified sidebar orders its cards (its list, Moving and Parked shelves, and the cards
/// inside each project group); see `unified_sidebar::build` for the rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnifiedSessionOrder {
    /// When each session last came back to you (`unified_sidebar::came_back_ms`).
    #[default]
    Recent,
    /// By title, A to Z.
    Alphabetical,
    /// Newest session first, by when it was created.
    Created,
}

/// How the Project sidebar orders the sessions of its Working and Sessions sections; see
/// `ordering::order_kind` for the rule.
///
/// CDXC:Sidebar 2026-12-22 DECISION:
/// User: "let's please make the default for session order and pinned order manual but if i create a new session and send a message in it in a project it should be top of the sessions manual sort ok?". Manual is the default (an unsaved value reads as Manual); someone who picked Recent, Alphabetical or Created keeps it. Moving to Manual, by choice or because the default changed, starts from the order the list showed: every project's rows are numbered in that order first (`plan_manual_order_seed`: at gxserver's first start while nothing is saved, server/src/session_order_start.rs, otherwise by the app, gx_store/manual_order_seed.rs), so nobody gets a shuffled or old hidden order. A new session's first message lifts it to the top (server/src/domain/repository/session_manual_order.rs). The Unified sidebar's order has no Manual and keeps Recent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectSessionOrder {
    /// Needs you first, then the working stint, then the last interaction (`sort_by_activity`).
    Recent,
    /// By title, A to Z.
    Alphabetical,
    /// Newest session first, by when it was created.
    Created,
    /// The order the user drags the sessions into (`sidebarOrder`); nothing moves a row on its
    /// own, and a new session goes to the top when its first message is sent.
    #[default]
    Manual,
}

impl ProjectSessionOrder {
    /// The saved value: `recent`, `alphabetical` or `created`; anything else, and nothing saved, is
    /// Manual.
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("recent") => Self::Recent,
            Some("alphabetical") => Self::Alphabetical,
            Some("created") => Self::Created,
            _ => Self::Manual,
        }
    }

    /// The saved value this order is written as.
    pub fn setting_value(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Alphabetical => "alphabetical",
            Self::Created => "created",
            Self::Manual => "manual",
        }
    }
}

impl UnifiedSessionOrder {
    /// The saved value: `alphabetical` or `created`; anything else is Recent.
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("alphabetical") => Self::Alphabetical,
            Some("created") => Self::Created,
            _ => Self::Recent,
        }
    }
}

impl PinnedSessionOrder {
    /// The saved value: `recent` is Most recently updated; anything else is Manual.
    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("recent") => Self::Recent,
            _ => Self::Manual,
        }
    }
}

/// The settings the rows and the list depend on, with the defaults and clamps of
/// `normalizeghostexSettings`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarSettings {
    pub enable_session_parking: bool,
    /// THIS computer's Spaces switch. A remote machine's section follows that machine's own switch
    /// instead (`machine_spaces::spaces_enabled_on`).
    pub sidebar_spaces_enabled: bool,
    /// The section follows the active session into its Space.
    pub sidebar_space_follow_active_session: bool,
    /// A session card draws the relative time of its last interaction.
    pub show_last_active_time: bool,
    pub show_short_session_ids: bool,
    pub debugging_mode: bool,
    /// The user's tag filter list, raw as it sits in settings; normalized where it is read.
    pub tag_list_items: Value,
    /// The sort mode the sidebar HUD publishes.
    pub sort_mode: SessionSortMode,
    /// The hover button strip, raw as it sits in settings; normalized where it is read.
    pub session_card_hover_buttons: Value,
    /// Park and Snooze offer the tag submenu.
    pub show_tag_menu_when_parking: bool,
    /// The hover strip's actions are repeated at the top of the row's context menu.
    pub show_session_card_hover_buttons_in_context_menu: bool,
    pub hide_keep_awake_titlebar_control: bool,
    /// The project header offers New Browser Tab.
    pub browser_view_tab_hidden: bool,
    /// The New session button with its menu (`sidebarShowNewSessionButton`).
    pub show_new_session_button: bool,
    /// A project slot hotkey (cmd+ctrl+1..9 by default) expands the project it jumps to.
    pub expand_collapsed_projects_on_jump: bool,
    /// Rows whose agent is working sit in each project's Working section (`groupWorkingSessions`).
    pub group_working_sessions: bool,
    /// Session menus offer Move to New Group and Move to Group (`allowSubprojectSessionGroups`,
    /// a Power User Flag, off by default; sidebar_menu/session.rs `move_to_group_item`).
    pub subproject_session_groups: bool,
    pub show_coordinator_links: bool,
    /// Rows show nothing of their links (`sidebarSessionLinks` Off), so the row's menu has them.
    pub session_links_off: bool,
    /// The Bots extension (`botsHidden` false) is on, so the sidebar offers its Bots mode.
    pub bots_enabled: bool,
    /// The Bot automations extension is on (`botAutomationsHidden` is false). It needs Bots too.
    pub bot_automations_enabled: bool,
    /// The GBots extension is on, so the rail offers the GBots space (gbots.rs).
    pub gbots_enabled: bool,
    /// The Actions extension is on: project headers show pinned Actions.
    pub actions_enabled: bool,
    /// The Open In extension is on: menus offer Open In.
    pub open_in_enabled: bool,
    /// The Session notes extension is on: rows offer Note and draw their note dot and tooltip line.
    pub session_notes_enabled: bool,
    /// The Session Tags extension is on: Tag As, the ☰ menu's tag filters, a tag's icon on a card
    /// and Quick Access's All tags. Favorite stays while it is off (sidebar_menu/session.rs).
    pub session_tags_enabled: bool,
    /// The Delayed Send Staff pick is on: menus offer Delayed Send. A delayed send already
    /// scheduled keeps its countdown and its Postpone By / Disable rows while it is off.
    pub delayed_send_enabled: bool,
    /// The Close After Done Staff pick is on: menus and the hover strip offer it. A session
    /// already armed keeps its countdown and its row, to turn it off, while it is off.
    pub close_after_done_enabled: bool,
    /// Settings › Sidebar is Unified sidebar (`sidebarView: unified`); the Project sidebar is
    /// the default (unified_sidebar/).
    pub unified_sidebar: bool,
    /// The Unified sidebar folds working sessions into its Working shelf
    /// (`unifiedWorkingSection`, on by default).
    pub unified_working_section: bool,
    /// The Unified sidebar's Session order (`unifiedSessionOrder`, Recent by default).
    pub unified_session_order: UnifiedSessionOrder,
    /// Whether `projectSessionOrder` is saved at all. Unsaved reads as Manual, the default since
    /// 2026-12-22, on a computer whose rows are numbered for it (`manual_order_ready`); the app
    /// then saves it.
    pub project_session_order_saved: bool,
    /// The Project sidebar's Session order (`projectSessionOrder`, Manual by default); Manual also
    /// sets `sort_mode` to Manual.
    pub project_session_order: ProjectSessionOrder,
    /// The Unified sidebar's own hover strip (`unifiedSessionCardHoverButtons`); `session_card_hover_buttons`
    /// stays the Project sidebar's.
    pub unified_card_hover_buttons: Value,
    /// Unified cards sit under project headers (`unifiedGroupByProject`).
    pub unified_group_by_project: bool,
    /// Unified cards stand in groups by the Session Tags order (`groupSessionsByTags`, off by
    /// default; unified_sidebar/status_groups.rs).
    pub group_sessions_by_tags: bool,
    /// The project groups' saved order, by repository key (`unifiedProjectOrder`).
    pub unified_project_order: Vec<String>,
    /// The Project sidebar leaves out projects with no sessions (`sidebarHideProjectsWithoutSessions`).
    pub hide_projects_without_sessions: bool,
    /// Ghostex AI shows at the top of every Space (`chiefShowOnAllSpaces`); off, only at Home.
    pub chief_show_on_all_spaces: bool,
    /// The Spaces row leads with the Active projects star (`sidebarActiveProjects`, on by
    /// default; `active_projects.rs`).
    pub active_projects: bool,
    /// Settings › Sidebar's Separate by machine (`sidebarSeparateByMachine`): machine tabs and one
    /// machine's list at a time, as before. Off by default: one list for every machine
    /// (`sidebar_view/merged.rs`).
    pub separate_by_machine: bool,
    /// Settings › Sidebar's Merge copies of the same repository (`sidebarMergeRepositoryCopies`,
    /// on by default): two folders on one computer that are copies of one repository are one
    /// entry of the one list. Off, each is its own (`merged.rs`).
    pub merge_repository_copies: bool,
    /// Settings › Sidebar › Advanced's Hide sessions and projects from computers that aren't
    /// connected (`sidebarHideDisconnectedMachines`, off by default): the one list leaves out a
    /// computer whose stream is down (`merged.rs`).
    pub hide_disconnected_machines: bool,
    /// Settings › Sessions › Advanced's Worktree sessions show in their project
    /// (`worktreeSessionsInProject`, on by default): the Project sidebar lists a worktree
    /// project's sessions under its parent project (`worktree_fold.rs`).
    pub worktree_sessions_in_project: bool,
    /// Settings › Sessions › Advanced's Pinned order (`pinnedSessionOrder`).
    pub pinned_session_order: PinnedSessionOrder,
}

impl Default for SidebarSettings {
    fn default() -> Self {
        Self {
            enable_session_parking: true,
            sidebar_spaces_enabled: true,
            sidebar_space_follow_active_session: true,
            show_last_active_time: true,
            show_short_session_ids: false,
            debugging_mode: false,
            tag_list_items: Value::Null,
            sort_mode: SessionSortMode::LastActivity,
            session_card_hover_buttons: Value::Null,
            show_tag_menu_when_parking: false,
            show_session_card_hover_buttons_in_context_menu: true,
            hide_keep_awake_titlebar_control: false,
            browser_view_tab_hidden: false,
            show_new_session_button: true,
            expand_collapsed_projects_on_jump: true,
            group_working_sessions: false,
            subproject_session_groups: false,
            show_coordinator_links: false,
            session_links_off: false,
            bots_enabled: false,
            bot_automations_enabled: false,
            gbots_enabled: false,
            actions_enabled: false,
            open_in_enabled: true,
            session_notes_enabled: false,
            session_tags_enabled: false,
            delayed_send_enabled: false,
            close_after_done_enabled: false,
            unified_sidebar: false,
            unified_working_section: true,
            unified_session_order: UnifiedSessionOrder::Recent,
            project_session_order: ProjectSessionOrder::Manual,
            project_session_order_saved: false,
            unified_card_hover_buttons: Value::Null,
            unified_group_by_project: false,
            group_sessions_by_tags: false,
            unified_project_order: Vec::new(),
            hide_projects_without_sessions: false,
            chief_show_on_all_spaces: false,
            active_projects: true,
            separate_by_machine: false,
            merge_repository_copies: true,
            hide_disconnected_machines: false,
            worktree_sessions_in_project: true,
            pinned_session_order: PinnedSessionOrder::Manual,
        }
    }
}

impl SidebarSettings {
    /// Reads the saved settings object with the TypeScript defaults and clamps.
    pub fn from_settings_json(settings: &Value, sort_mode: SessionSortMode) -> Self {
        let defaults = Self::default();
        let boolean = |key: &str, fallback: bool| {
            settings
                .get(key)
                .and_then(Value::as_bool)
                .unwrap_or(fallback)
        };
        let project_session_order = ProjectSessionOrder::from_setting(
            settings
                .get(PROJECT_SESSION_ORDER_SETTING_KEY)
                .and_then(Value::as_str),
        );
        Self {
            enable_session_parking: boolean(
                "enableSessionParking",
                defaults.enable_session_parking,
            ),
            sidebar_spaces_enabled: ghostex_settings_catalog::spaces::enabled_in_value(Some(
                settings,
            )),
            sidebar_space_follow_active_session: boolean(
                "sidebarSpaceFollowActiveSession",
                defaults.sidebar_space_follow_active_session,
            ),
            show_last_active_time: !boolean("hideLastActiveTimeOnSessionCards", false),
            show_short_session_ids: boolean("showShortSessionIds", false),
            debugging_mode: boolean("debuggingMode", defaults.debugging_mode),
            tag_list_items: settings
                .get("sidebarSessionTagListItems")
                .cloned()
                .unwrap_or(Value::Null),
            // CDXC:Sidebar 2026-12-03 WHY: Manual order is the one thing that makes the drag
            // pipeline (`sidebar_drag/session_move.rs`) accept an in-section move of an unpinned row.
            sort_mode: if project_session_order == ProjectSessionOrder::Manual {
                SessionSortMode::Manual
            } else {
                sort_mode
            },
            session_card_hover_buttons: settings
                .get("sessionCardHoverButtons")
                .cloned()
                .unwrap_or(Value::Null),
            show_tag_menu_when_parking: boolean(
                "showTagMenuWhenParking",
                defaults.show_tag_menu_when_parking,
            ),
            show_session_card_hover_buttons_in_context_menu: boolean(
                "showSessionCardHoverButtonsInContextMenu",
                defaults.show_session_card_hover_buttons_in_context_menu,
            ),
            hide_keep_awake_titlebar_control: boolean(
                "hideKeepAwakeTitlebarControl",
                defaults.hide_keep_awake_titlebar_control,
            ),
            browser_view_tab_hidden: boolean(
                "browserViewTabHidden",
                defaults.browser_view_tab_hidden,
            ),
            show_new_session_button: boolean(
                "sidebarShowNewSessionButton",
                defaults.show_new_session_button,
            ),
            expand_collapsed_projects_on_jump: boolean(
                "expandCollapsedProjectsOnJump",
                defaults.expand_collapsed_projects_on_jump,
            ),
            group_working_sessions: boolean(
                GROUP_WORKING_SESSIONS_SETTING_KEY,
                defaults.group_working_sessions,
            ),
            unified_sidebar: settings.get("sidebarView").and_then(Value::as_str) == Some("unified"),
            unified_working_section: boolean(
                "unifiedWorkingSection",
                defaults.unified_working_section,
            ),
            unified_session_order: UnifiedSessionOrder::from_setting(
                settings
                    .get(UNIFIED_SESSION_ORDER_SETTING_KEY)
                    .and_then(Value::as_str),
            ),
            project_session_order,
            project_session_order_saved: settings
                .get(PROJECT_SESSION_ORDER_SETTING_KEY)
                .and_then(Value::as_str)
                .is_some(),
            unified_card_hover_buttons: settings
                .get("unifiedSessionCardHoverButtons")
                .cloned()
                .unwrap_or(Value::Null),
            unified_group_by_project: boolean(
                "unifiedGroupByProject",
                defaults.unified_group_by_project,
            ),
            group_sessions_by_tags: boolean("groupSessionsByTags", defaults.group_sessions_by_tags),
            unified_project_order: settings
                .get("unifiedProjectOrder")
                .and_then(Value::as_array)
                .map(|order| {
                    order
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            hide_projects_without_sessions: boolean(
                "sidebarHideProjectsWithoutSessions",
                defaults.hide_projects_without_sessions,
            ),
            chief_show_on_all_spaces: boolean(
                "chiefShowOnAllSpaces",
                defaults.chief_show_on_all_spaces,
            ),
            active_projects: boolean(
                ghostex_settings_catalog::spaces::ACTIVE_PROJECTS_KEY,
                defaults.active_projects,
            ),
            separate_by_machine: boolean("sidebarSeparateByMachine", defaults.separate_by_machine),
            merge_repository_copies: boolean(
                MERGE_REPOSITORY_COPIES_SETTING_KEY,
                defaults.merge_repository_copies,
            ),
            hide_disconnected_machines: boolean(
                HIDE_DISCONNECTED_MACHINES_SETTING_KEY,
                defaults.hide_disconnected_machines,
            ),
            worktree_sessions_in_project: boolean(
                WORKTREE_SESSIONS_IN_PROJECT_SETTING_KEY,
                defaults.worktree_sessions_in_project,
            ),
            show_coordinator_links: boolean(
                super::links::SessionLinksDisplay::COORDINATOR_KEY,
                false,
            ),
            session_links_off: super::links::SessionLinksDisplay::from_settings_json(settings)
                == super::links::SessionLinksDisplay::Off,
            subproject_session_groups: boolean(SUBPROJECT_SESSION_GROUPS_SETTING_KEY, false),
            pinned_session_order: PinnedSessionOrder::from_setting(
                settings
                    .get(PINNED_SESSION_ORDER_SETTING_KEY)
                    .and_then(Value::as_str),
            ),
            // An inverted key like every Official extension switch, hidden unless set to false.
            bots_enabled: !boolean("botsHidden", !defaults.bots_enabled),
            bot_automations_enabled: !boolean(
                "botAutomationsHidden",
                !defaults.bot_automations_enabled,
            ),
            actions_enabled: built_in_extensions::enabled_in_value(
                Some(settings),
                built_in_extensions::ACTIONS,
            ),
            gbots_enabled: built_in_extensions::enabled_in_value(
                Some(settings),
                built_in_extensions::GBOTS,
            ),
            open_in_enabled: built_in_extensions::enabled_in_value(
                Some(settings),
                built_in_extensions::OPEN_IN,
            ),
            session_notes_enabled: built_in_extensions::enabled_in_value(
                Some(settings),
                built_in_extensions::SESSION_NOTES,
            ),
            session_tags_enabled: built_in_extensions::enabled_in_value(
                Some(settings),
                built_in_extensions::SESSION_TAGS,
            ),
            delayed_send_enabled: built_in_extensions::enabled_in_value(
                Some(settings),
                built_in_extensions::DELAYED_SEND,
            ),
            close_after_done_enabled: built_in_extensions::enabled_in_value(
                Some(settings),
                built_in_extensions::CLOSE_AFTER_DONE,
            ),
        }
    }

    /// The tag filters the Sort & Filter menu offers: none while Session Tags is off, so a host
    /// prunes a filter ticked before it was turned off.
    pub(crate) fn enabled_tag_filters(&self, catalog: &TagCatalog) -> Vec<String> {
        if !self.session_tags_enabled {
            return Vec::new();
        }
        super::tags::enabled_visible_tag_filters(&self.tag_list_items, catalog)
    }

    /// The filters the Sort & Filter menu offers, for a host that has to prune a ticked one the
    /// settings or the daemon's catalog took away.
    pub fn offered_tag_filters(
        &self,
        catalog_state: Option<&ghostex_gx_protocol::CustomSessionTagsState>,
    ) -> Vec<String> {
        self.enabled_tag_filters(&TagCatalog::from_state(catalog_state))
    }

    /// The tag filter list itself, for a menu builder.
    pub fn tag_list(
        &self,
        catalog_state: Option<&ghostex_gx_protocol::CustomSessionTagsState>,
    ) -> Vec<TagListItem> {
        let catalog = TagCatalog::from_state(catalog_state);
        super::tags::normalize_tag_list_items(&self.tag_list_items, Some(&catalog))
    }
}

/// The git numbers a project header draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProjectDiffStats {
    pub additions: i64,
    pub deletions: i64,
    pub files: i64,
    pub is_loading: bool,
    pub is_repo: bool,
}

/// A session's Close After Done timer, owned by the host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloseAfterDoneInput {
    pub armed: bool,
    pub deadline_at: Option<String>,
    pub remaining_label: Option<String>,
    pub remaining_ms: Option<i64>,
}

/// A session's Delayed Send, from the host's own timers. The daemon's own delayed send, when it
/// has one, wins over this.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DelayedSendInput {
    pub deadline_at: Option<String>,
    pub remaining_label: Option<String>,
    pub remaining_ms: Option<i64>,
    pub send_when_all_project_sessions_stop_active: bool,
    pub send_when_agent_stops_active: bool,
}

/// Whether the daemon is reachable, and since when, for the empty-state copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnavailableState {
    /// Host time the machine was first seen unavailable, while it still is.
    pub since_ms: Option<u64>,
    /// The machine was loaded with rows at least once since the app started.
    pub observed_available: bool,
}

/// Facts the host owns and the store does not hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarHostInputs {
    /// The sidebar's own copy of the project collections, as client storage holds it. Read only
    /// while the daemon has published none: the sidebar shows this copy until its first adoption.
    pub stored_project_collections: Option<Value>,
    /// The machine tabs, this computer first, in the order the sidebar draws them.
    pub machines: Vec<MachineTabInput>,
    /// Projects the daemon parked as Recent Projects, by their own id. The daemon keeps them out
    /// of the presentation, so this list only matters while a project is being parked or
    /// restored, but it is the authoritative one and the list hides them either way.
    ///
    /// This computer's only; a remote machine's parked projects are in
    /// [`Self::remote_recent_project_ids`], because a project id is unique per daemon and two
    /// machines can hand out the same one.
    pub recent_project_ids: BTreeSet<String>,
    /// The same list per REMOTE machine, keyed by machine id.
    pub remote_recent_project_ids: BTreeMap<String, BTreeSet<String>>,
    /// By project id.
    pub project_diff_stats: BTreeMap<String, ProjectDiffStats>,
    /// By sidebar session id.
    pub local_delayed_sends: BTreeMap<String, DelayedSendInput>,
    /// How many Recent Projects the host knows of, this machine's and every remote machine's.
    /// The empty state reads it to tell a first run from a list the user emptied.
    pub recent_project_count: usize,
    pub unavailable: UnavailableState,
    /// Why this computer's Ghostex service could not start, in plain words, once the app knows
    /// (the port is taken, it stopped right after starting). The empty sidebar says it in place of
    /// "Loading sessions…" while this computer has not loaded.
    pub start_failure: Option<String>,
    /// The workspace this window shows on this computer (saved with the window). `None` = the
    /// default workspace. Remote machines' sections are not filtered by workspace.
    pub window_workspace_id: Option<String>,
    /// The workspaces this window showed before the current one, newest first (saved with the
    /// window). The workspace tile's one-click switch goes back to the first that still exists.
    pub window_recent_workspace_ids: Vec<String>,
    /// This list is the Project sidebar's own and draws every machine's projects in one list
    /// (`sidebar_view/merged.rs`): set by the host for that list only, while
    /// [`SidebarSettings::separate_by_machine`] is off. A list built for one machine (the status
    /// indicators, the Unified sidebar's lanes, Quick Access, capture targets) leaves it off, or
    /// it would list the other machines' sessions twice.
    pub merge_machines: bool,
    /// This computer's home folder, which the project tooltip writes as `~`.
    pub home_folder: Option<String>,
    /// Where the user put chats (`placed_chats.rs`), for the list the sidebar draws. A list built
    /// from this one (`neutral_indicator_inputs`) has every chat with its project.
    pub chat_places: Option<std::sync::Arc<crate::flow_lanes::FlowDocument>>,
}

impl SidebarHostInputs {
    /// The machine tab with this id.
    pub fn machine(&self, machine_id: &str) -> Option<&MachineTabInput> {
        self.machines
            .iter()
            .find(|machine| machine.machine_id == machine_id)
    }

    /// Whether the host feeds this machine's presentation into the store. This computer always is;
    /// a remote machine is only while its client runs, and an empty machine list is the moment
    /// before the host has published one.
    pub fn feeds(&self, machine_id: &str) -> bool {
        machine_id == LOCAL_MACHINE_ID
            || self.machine(machine_id).is_some_and(|machine| machine.fed)
    }

    /// The projects a machine has parked as Recent Projects.
    pub(crate) fn parked_project_ids(&self, machine: &crate::keys::MachineId) -> &BTreeSet<String> {
        static EMPTY: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
        match machine.remote_id() {
            None => &self.recent_project_ids,
            Some(machine_id) => self
                .remote_recent_project_ids
                .get(machine_id)
                .unwrap_or_else(|| EMPTY.get_or_init(BTreeSet::new)),
        }
    }
}

/// Everything besides the store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarInputs {
    pub ui: SidebarUiState,
    pub settings: SidebarSettings,
    pub host: SidebarHostInputs,
    /// A probe that draws every group: Spaces read as off on every machine
    /// (`machine_spaces::spaces_enabled_on`).
    pub(crate) spaces_lifted: bool,
}

/// The mode the list is drawn in: the remembered one while Bots is on, Projects otherwise, so
/// switching Bots off puts the sidebar back to exactly what it was.
pub(crate) fn effective_sidebar_mode(
    settings: &SidebarSettings,
    ui: &SidebarUiState,
) -> SidebarMode {
    match &ui.collapse.sidebar_mode {
        SidebarMode::Bots if settings.bots_enabled => SidebarMode::Bots,
        // Autopilot's list is the projects' with only the Autopilot rows kept (`chief.rs`
        // `split_autopilot_rows`), which knows whether any computer has one.
        SidebarMode::Autopilot => SidebarMode::Autopilot,
        SidebarMode::Gbots if settings.gbots_enabled => SidebarMode::Gbots,
        // The list under an extension's mode is the projects (`extension_panel.rs` draws the mode).
        _ => SidebarMode::Projects,
    }
}
