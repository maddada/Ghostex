//! What the sidebar draws: the same content the native renderer once read from the TypeScript
//! snapshot, minus menus, hover actions and header actions (`sidebar_menu/` builds those).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::keys::SessionKey;

use super::inputs::{CloseAfterDoneInput, ProjectDiffStats, SectionId};
use super::session_text::{last_interaction_label, next_label_deadline, timer_trailing_label};
use super::tags::TagPresentation;

/// The whole list for one machine tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarView {
    /// A first snapshot of THIS COMPUTER's daemon has been applied, or the host has seen it
    /// unavailable. It is the local machine's fact on every tab, exactly as the old projection's
    /// `state.hasReceivedSnapshot` is.
    pub ready: bool,
    /// The selected machine is one this view model can build: this computer, or a remote machine
    /// the host feeds into the store. A host that selects a machine tab this says `false` for must
    /// keep drawing whatever it had.
    pub supported: bool,
    pub selected_machine_id: String,
    /// `<machine>|<space or all>`: the scope a scroll position belongs to.
    pub scroll_scope: String,
    /// The selected machine's counts.
    pub machine: MachineSummary,
    /// Every machine tab, this computer first, with the counts its badge draws.
    pub machines: Vec<MachineTabView>,
    pub spaces_enabled: bool,
    pub spaces: Vec<SpaceView>,
    /// The list is a Space's whose tile shows its first project's icon, so its project headers
    /// draw no icons (CDXC:Spaces 2026-12-22 in gx-protocol space_icon.rs).
    pub hide_project_icons: bool,
    /// The Bots extension is on, so the renderer draws the Hermes button.
    pub bots_enabled: bool,
    /// The list shows the Hermes bots rather than the projects.
    pub bots_mode: bool,
    /// Some computer has an Autopilot row, so the rail draws the Autopilot button
    /// (`chief.rs` `split_autopilot_rows`).
    pub autopilot_available: bool,
    /// The list shows only the Autopilot rows (`SidebarMode::Autopilot`).
    pub autopilot_mode: bool,
    /// The list shows only the GBots: All GBots (`SidebarMode::Gbots`).
    pub gbots_mode: bool,
    /// How the Autopilot rows count, for the Autopilot button's dot.
    pub autopilot_counts: MachineSummary,
    /// The Bots list starts with the pinned Automations row: Bots and Bot automations are both on.
    pub automations_row: bool,
    /// The runs every bot delivered today, which the Automations row shows.
    pub automations_today: u64,
    /// Every group of the machine that is drawn, in order.
    pub groups: Vec<GroupView>,
    pub collections: Vec<CollectionView>,
    /// The top-level row sequence: a project group or a collection of them.
    pub order: Vec<OrderItem>,
    /// The row that brings the projects with no sessions back; `None` while nothing is left out
    /// or `sidebarHideProjectsWithoutSessions` is off.
    pub show_all_projects_row: Option<ShowAllProjectsRow>,
    /// Groups of the collections the user hid: still in `groups`, because a collection's rows are
    /// reached through `order`, but not drawn. The Unified sidebar, which reads `groups`, leaves
    /// them out too.
    pub hidden_collection_group_ids: BTreeSet<String>,
    pub empty_state: EmptyState,
    /// The selected remote machine is not connected, so the list says why above whatever it still
    /// holds (`machines::machine_notice`). Absent for this computer and a connected machine.
    pub machine_notice: Option<MachineNotice>,
    /// The GBots space's list (`gbots.rs`): one section while `gbots_mode`, else none.
    pub gbots: Vec<super::gbots::GbotsSectionView>,
    /// Chief's rows (`chief.rs`): the selected machine's, or with computers combined this
    /// computer's first and then each other computer's. Drawn under the Spaces bar whether or
    /// not the Chief extension is on; the host leaves them out while it is off.
    pub chiefs: Vec<super::chief::ChiefRowView>,
    /// The home groups' headers (`chief.rs`), in list order: each is drawn as Main Hub's row
    /// for that computer instead of a project header.
    pub home_headers: Vec<super::chief::HomeHeaderView>,
    /// The machines of `chiefs` that have a home project (drawn in this Space or not): their Chief
    /// is a home header, never the row under the Spaces bar.
    pub machines_with_home: Vec<String>,
    /// Every copy of a project the one list merged from more than one copy, keyed by each copy's
    /// group id (`merged.rs`), whether or not the entry is drawn. Read through
    /// [`SidebarView::project_copies`].
    pub project_copies: BTreeMap<String, Arc<Vec<ProjectCopy>>>,
    /// Every group of the one list in its order, drawn or not (`merged_order.rs`); empty unless
    /// the list merges every computer's projects. A project drag there is computed against it.
    pub merged_project_rows: Vec<super::merged_order::MergedProjectRow>,
    /// The computers Sort & Filter › Computers offers (`computers.rs`); empty where there is no
    /// choice to make.
    pub computers: Vec<super::computers::ListedComputer>,
    /// What Active projects reads of every computer's store, for the Unified sidebar, which has only
    /// the views (`active_projects.rs`). Empty while Active projects is off.
    pub active_facts: Arc<super::active_projects::ActiveFacts>,
    /// When a row that waits outside the list is back at the latest (presentation_store/waiting_rows.rs).
    pub rows_wait_until_ms: Option<u64>,
}

/// One copy of a merged project: another computer's, or a second clone here
/// (`SidebarView::project_copies`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectCopy {
    /// That copy's own sidebar group id, which names its machine and project.
    pub group_id: String,
    /// Its computer's name, and the end of its folder's path when that computer has two copies
    /// ("This computer · customer-a/repo").
    pub label: String,
    /// Its computer's name alone.
    pub computer: String,
    /// [`super::inputs::LOCAL_MACHINE_ID`] or the remote machine's id.
    pub machine_id: String,
    /// The raw project id in that machine's daemon.
    pub project_id: String,
    /// Its computer's stream is live.
    pub connected: bool,
}

/// What the list of a remote machine that is not connected says about its connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineNotice {
    pub machine_id: String,
    pub title: String,
    pub detail: Option<String>,
    /// A connect attempt is running: the notice is a one-line pill floating over the top of the
    /// list, with no buttons. Otherwise it is a card floating there with Reconnect (Connect
    /// when the machine never failed) and Remote Settings.
    pub busy: bool,
    /// The last attempt failed, so the notice draws in the error colour and offers Reconnect.
    pub failed: bool,
    /// The machine's connection state word, which a shrink is remembered against.
    pub state: String,
    /// The user shrank this failure to a one-line pill (the mark and the title); a press on the
    /// pill opens the card again.
    pub collapsed: bool,
}

impl SidebarView {
    /// Every copy of the merged project `group_id` is one copy of, in the entry's order (this
    /// computer's first); `None` for a project with one copy, and in Separate by machine.
    ///
    /// CDXC:RemoteMachines 2026-11-09 WHY:
    /// A merged entry's New Coordinator went to the copy a session last started in with no way to choose or see it. The New Coordinator dialog lists these copies so the user picks the computer (or the clone) it runs on. They are recorded by the merge itself, before hiding, Spaces and filters, so a project the list does not draw (opened from the New thread picker) still has them; worktrees and bots are never copies.
    pub fn project_copies(&self, group_id: &str) -> Option<&[ProjectCopy]> {
        self.project_copies
            .get(group_id)
            .map(|copies| copies.as_slice())
    }

    pub fn group(&self, group_id: &str) -> Option<&GroupView> {
        self.groups
            .iter()
            .find(|group| group.core.group_id == group_id)
    }

    /// The group drawn last in the list, which the empty space under the list takes a dropped
    /// session into: an open project's last session group, or else the project itself. `None`
    /// when the list ends with a collection.
    ///
    /// That is the last entry of `order`: an open project's session groups follow it there, and
    /// a collapsed project's are left out (assemble.rs).
    pub fn last_drawn_group_id(&self) -> Option<&str> {
        self.order
            .last()
            .filter(|item| item.kind == OrderKind::Project)
            .map(|item| item.id.as_str())
    }
}

/// The counts behind a machine tab's status dot and its tooltip: each session in one count, its
/// [`TileStatus`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MachineSummary {
    pub working_count: usize,
    pub attention_count: usize,
    /// Rows drawn with the grey dot: idle, with a background shell or monitor still running.
    pub background_work_count: usize,
    /// Rows with an unanswered question card (the pink dot); they are not counted as attention.
    pub question_count: usize,
    /// Rows waiting for approval (the red dot); counted here only, not as questions or attention.
    pub approval_count: usize,
    /// Rows with the red failed dot (a failed model change or send, a program error, blocked or
    /// stuck) that are not waiting for approval.
    pub failed_count: usize,
}

impl MachineSummary {
    /// Counts one session under its tile status.
    pub(crate) fn count(&mut self, status: Option<TileStatus>) {
        match status {
            Some(TileStatus::Approval) => self.approval_count += 1,
            Some(TileStatus::Failed) => self.failed_count += 1,
            Some(TileStatus::Question) => self.question_count += 1,
            Some(TileStatus::Attention) => self.attention_count += 1,
            Some(TileStatus::Working) => self.working_count += 1,
            Some(TileStatus::BackgroundWork) => self.background_work_count += 1,
            None => {}
        }
    }

    /// Counts a row, and what the Ghostex AI of the other computers wants, which has no row of its own.
    pub(crate) fn count_row(&mut self, session: &SessionView) {
        self.count(session.counted_tile_status());
        for status in session.row.elsewhere() {
            self.count(Some(*status));
        }
    }
}

/// The one count a session falls in on a Space or computer tile, the most urgent first: what blocks
/// it (an approval, then a failure), then what waits on the user (a question, then an unseen
/// finished turn), then work in progress (working, then a background shell).
///
/// CDXC:Spaces 2026-11-20 DECISION:
/// User picked A of the one-dot page (Q4264): a Space tile, and a computer tile, shows at most one
/// status dot, in the colour of its most urgent state, with the counts on hover (on the phone, in
/// the long-press menu). "blocker is higher than needs you": a session waiting for approval, and
/// one whose row draws the red failed dot (a failed model change or send, a program error, blocked
/// or stuck), outrank a question and an unseen finished turn, which outrank working and the grey
/// shell dot. Each session counts once, under its most urgent state, so the hover counts add up to
/// the sessions behind the dot. This supersedes the overlapping stack of 2026-10-20 on these tiles
/// only; a folded coordinator row and the chat's pills keep their stacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TileStatus {
    Approval,
    Failed,
    Question,
    Attention,
    Working,
    BackgroundWork,
}

/// [`TileStatus`] from a session's facts; `failed` is the row's red failed dot, `question` its pink
/// one (after any side-chat rollup).
pub(crate) fn tile_status(
    approval: bool,
    failed: bool,
    question: bool,
    activity: &str,
    background_work: bool,
) -> Option<TileStatus> {
    if approval {
        Some(TileStatus::Approval)
    } else if failed {
        Some(TileStatus::Failed)
    } else if question {
        Some(TileStatus::Question)
    } else if activity == "attention" {
        Some(TileStatus::Attention)
    } else if activity == "working" {
        Some(TileStatus::Working)
    } else if background_work {
        Some(TileStatus::BackgroundWork)
    } else {
        None
    }
}

/// One machine tab: what the host said about it, plus the counts its badge draws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineTabView {
    pub id: String,
    pub label: String,
    /// The host's connection state word; always `connected` for this computer.
    pub state: String,
    pub message: Option<String>,
    pub working_count: usize,
    pub attention_count: usize,
    pub background_work_count: usize,
    pub question_count: usize,
    /// Rows waiting for approval (the red dot); counted here only, not as questions or attention.
    pub approval_count: usize,
    /// Rows with the red failed dot, not waiting for approval ([`TileStatus::Failed`]).
    pub failed_count: usize,
}

/// The machine a drawn group belongs to; absent for this computer's groups.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteMachineView {
    pub machine_id: String,
    pub machine_name: String,
    /// The raw project id in that machine's daemon.
    pub project_id: Option<String>,
}

/// A drawn group: a project, or a user-made session group inside one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupView {
    pub core: Arc<GroupCore>,
    /// The colour of the collection the group is in, when it is drawn inside one.
    pub collection_color: Option<String>,
    /// The collection the group belongs to, from the collections document rather than from the
    /// drawn list: a collection the user hid still owns its projects, and the Space rules are
    /// written against ownership, not against what is on screen.
    pub collection_id: Option<String>,
    /// The project whose Space shows this group: its own for a project group, the project it was
    /// made in for a user-made session group.
    pub space_project: Option<SpaceProject>,
    /// One of this project's session groups holds the focused session, so the project draws as
    /// active while it is collapsed and hides them.
    pub holds_active_session_group: bool,
    /// The project's coordinator while it is the only chat the unfolded project would list, which a
    /// click on the header then opens (`assemble.rs` `mark_only_coordinators`).
    pub only_coordinator: Option<String>,
    /// Unfolding the project would show nothing but its `only_coordinator`, so it stays folded and
    /// its chevron is dimmed.
    pub nothing_to_unfold: bool,
}

impl GroupView {
    /// Whether the list draws the group folded. `core.collapsed` stays what the user left it at, so
    /// the project is as they had it once it holds a second chat.
    pub fn is_folded(&self) -> bool {
        self.core.collapsed || self.nothing_to_unfold
    }

    /// Whether the group folds and unfolds, so Collapse All and Expand Previous can act on it.
    ///
    /// CDXC:Sidebar 2026-12-30 WHY:
    /// Ghostex AI's group is in every list and never folds. Counted, it read as open for ever: with
    /// every project folded by hand the button still said Collapse All and never opened them, and a
    /// Space holding only Ghostex AI had a lit button that did nothing. The menu's cache asks this
    /// too (gx_store/sidebar_snapshot.rs), or it would keep a row with the old icon.
    pub fn can_fold(&self) -> bool {
        let is_home = (self.core.project_context.as_ref()).is_some_and(|project| project.is_home);
        !self.nothing_to_unfold && !is_home
    }
}

/// The facts a Space decides a group's visibility from (`space_claims_project`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceProject {
    pub project_id: String,
    /// A worktree's parent project, whose Space the worktree follows.
    pub parent_project_id: Option<String>,
    /// The project's collection, which a grouped project takes its Space from.
    pub collection_id: Option<String>,
    /// Home has it, whatever Space's file says it is a member (`home_space.rs`).
    pub at_home: bool,
    /// The Space a chat's own line was taken to, or Other, whatever the project's is
    /// (`placed_chats.rs`).
    pub moved_to: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupCore {
    pub group_id: String,
    /// The id every per-project UI state is keyed by: the project id, or the group id for a
    /// user-made group.
    pub storage_id: String,
    pub title: String,
    /// The project header's tooltip (project_tooltip.rs); absent for a user-made group.
    pub title_tooltip: Option<super::project_tooltip::ProjectTooltip>,
    pub is_active: bool,
    pub project_context: Option<ProjectContextView>,
    pub summary: GroupSummary,
    pub collapsed: bool,
    pub hover_actions_expanded: bool,
    /// The project's folder rows are unfolded under its header (the folder count chip).
    pub folders_expanded: bool,
    pub sections: Vec<SectionView>,
    /// Every row of the group that passes the tag filter, in display order.
    pub sessions: Vec<SessionView>,
    /// The machine this group belongs to; absent for this computer's groups.
    pub remote_machine: Option<RemoteMachineView>,
    /// The machine's stream is down while its rows are still held, so the group draws faded and
    /// its terminal rows are not interactive. Never set for this computer's groups. A project of
    /// several machines is only while none of them is live; a row says it of its own machine
    /// (`SessionRow::is_out_of_reach`).
    pub is_stale: bool,
    /// The machines that have this project, for a project the one-list sidebar merged from more
    /// than one machine or took from another machine (`merged.rs`); empty for a project only this
    /// computer has, and in Separate by machine.
    pub machine_names: Vec<MachineChip>,
    /// Where New Terminal, Create Agent and the header's ⋯ actions run when that is not this
    /// group's own project: the project on the machine a session of this repository last
    /// started on (`merged.rs`).
    pub action_target: Option<GroupActionTarget>,
    /// The worktree projects whose sessions this project lists as its own, while Worktree
    /// sessions show in their project is on (`worktree_fold.rs`): the header's Delete Worktree
    /// submenu lists them, and a folded row's menus act on its worktree's project.
    /// Shared behind an `Arc` so session-only updates to a parent project with hundreds of folded
    /// worktrees never re-clone every worktree's `ProjectContextView` and icon strings.
    pub folded_worktrees: Arc<Vec<FoldedWorktree>>,
    /// The group is a chat on a line of its own (`lanes.rs`).
    pub lane: Option<LaneView>,
    /// The one most urgent dot of all its chats, also of those a tag filter leaves out
    /// (`narrow_column.rs`).
    pub all: FoldedStatus,
}

/// What a lane's header draws, where a project's has its icon and its folder's facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneView {
    /// The chat the header stands for, which is not among the group's rows.
    ///
    /// CDXC:Islands 2026-12-23 DECISION: User (Q11): a lane's row is its coordinator, so clicking the lane opens the coordinator and it is not listed again among the lane's chats.
    pub lead: Option<SessionView>,
    /// The lead's dots; folded, the one most urgent dot of all the lane's chats.
    pub status: FoldedStatus,
    /// Something typed and not sent is in the lead, or in one of the chats and the lane is folded.
    pub draft: bool,
    /// The user is in one of its chats and the lane is folded.
    pub holds_focus: bool,
    pub plan: super::lanes::LanePlan,
}

/// A worktree project drawn inside its parent project's group (`GroupCore::folded_worktrees`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldedWorktree {
    /// The worktree project's own sidebar group id, which its menus and dialogs are keyed by.
    pub group_id: String,
    pub project_context: ProjectContextView,
    /// Its machine, when that is not this computer.
    pub remote_machine: Option<RemoteMachineView>,
}

impl FoldedWorktree {
    /// What the worktree is called in a menu: its folder's name, else its branch.
    pub fn label(&self) -> &str {
        self.project_context
            .worktree
            .as_ref()
            .map(|worktree| {
                if worktree.name.is_empty() {
                    worktree.branch.as_str()
                } else {
                    worktree.name.as_str()
                }
            })
            .unwrap_or_default()
    }
}

/// The worktree a row's session runs in, on a row its parent project's group lists
/// (`worktree_fold.rs`). The row draws it so a worktree session stays recognisable there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowWorktree {
    /// The worktree project's sidebar group id ([`FoldedWorktree::group_id`]).
    pub group_id: String,
    /// The worktree's folder name.
    pub name: String,
    /// Its branch; empty when the daemon has none.
    pub branch: String,
    /// The repos in it when it holds several (a session folder), each on `branch`.
    pub repos: Vec<String>,
}

impl RowWorktree {
    /// The row's branch line: the label, then the repos of a session folder
    /// (`add-order-refunds · api, web`).
    pub fn line(&self) -> String {
        if self.repos.is_empty() {
            self.label().to_string()
        } else {
            format!("{} · {}", self.label(), self.repos.join(", "))
        }
    }

    /// What the row draws: the branch, else the folder's name.
    pub fn label(&self) -> &str {
        if self.branch.is_empty() {
            &self.name
        } else {
            &self.branch
        }
    }
}

/// The project a merged group's creating actions go to (`GroupCore::action_target`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupActionTarget {
    /// That project's own sidebar group id.
    pub group_id: String,
    pub project_context: ProjectContextView,
    /// Its machine, when that is not this computer.
    pub remote_machine: Option<RemoteMachineView>,
}

/// What a project row draws besides its sessions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectContextView {
    pub project_id: String,
    pub path: String,
    pub icon_data_url: Option<Arc<str>>,
    /// The letter or icon chosen for it, which its row draws in place of that picture.
    pub icon_tile: Option<ghostex_gx_protocol::ProjectIconTile>,
    /// The colour chosen for its ghost in Gx Air, which nothing of Gx Max draws.
    pub ghost_color: Option<String>,
    pub discovered_icon_data_url: Option<Arc<str>>,
    pub diff_stats: ProjectDiffStats,
    pub worktree: Option<WorktreeView>,
    /// The names of the repos the project's folder covers when it covers several (a folder of
    /// repos, a `.code-workspace`, a repo with submodules); empty for a single repo.
    pub repos: Vec<String>,
    /// The project's extra folders beside its main folder `path`, in order
    /// (server/src/domain/project_folders.rs); empty for a one-folder project.
    pub extra_folders: Vec<String>,
    /// The extra folders its gxserver found gone (server/src/project_folder_problem.rs).
    pub missing_extra_folders: Vec<String>,
    /// The project's git origin, when the daemon has probed one. Absent and an explicit `null`
    /// read the same here, because the one reader (the project menu's Copy Remote URL) tests it
    /// for truthiness.
    pub git_remote_origin_url: Option<String>,
    /// The repository's root folder, which tells a subfolder of a repository from the repository.
    pub git_repository_root_path: Option<String>,
    /// The hosting provider the project's gxserver resolved for its origin (`gitProvider`);
    /// `None` with no origin or from an older gxserver.
    pub git_provider: Option<ghostex_gx_protocol::git_provider::GitHostProvider>,
    /// The daemon's project probe found the project's folder in a git work tree (it published an
    /// origin, `null` for none, or a repository root). `false` for a plain folder, and also for a
    /// project the probe has not reached yet (the first minutes after its gxserver starts).
    pub git_work_tree: bool,
    /// The Hermes profile this project is the bot of; absent for every ordinary project.
    pub bot_profile: Option<String>,
    /// Whether that bot's Hermes gateway runs (the row's dot); false for every ordinary project.
    pub bot_gateway_running: bool,
    /// Issues Workflow is on for this project (server/src/work_mode/project.rs): its sessions get
    /// Link to.
    pub work_mode: bool,
    /// Autopilot covers this project (`PresentationProject::autopilot`); `None` hides the menu's
    /// Advanced > Autopilot row.
    pub autopilot: Option<bool>,
    /// The project is muted by itself (`PresentationProject::muted`).
    pub muted: bool,
    /// The project is quiet because its Space is muted.
    pub muted_by_space: bool,
    /// Issues Workflow's Linear parts are on (a Linear key applies), so a project whose tracker is
    /// Linear offers Create Linear ticket and Link to offers Linear issues and projects.
    pub work_linear: bool,
    /// Create Linear Ticket is offered: the workspace picked Linear, or a project or workspace
    /// Linear key applies (not only the shared key).
    pub work_linear_create: bool,
    /// Issues Workflow's GitHub parts are on (`gh` is signed in), so Link to offers pull requests.
    pub work_pull_requests: bool,
    /// The GitHub parts are on and the workspace's primary tracker is GitHub (issues and GitHub
    /// Projects), so its menu offers Create GitHub issue and Link to offers GitHub issues and
    /// projects.
    pub work_github: bool,
    /// The workspace's primary tracker is GitHub, so the Linear parts stay hidden even with a key.
    pub work_tracker_github: bool,
    /// The workspace's primary tracker is Jira and it is signed in: Jira's own Create issue page,
    /// which the menu's Create Jira Issue opens.
    pub work_jira_create_url: Option<String>,
    /// The home project: its header is Main Hub's row (`SidebarView::home_headers`).
    pub is_home: bool,
    /// The No project project (server/src/no_project/): every chat without a project.
    pub is_no_project: bool,
    /// The GBot whose folder this project is: the group is drawn as that bot's row in Main Hub's
    /// GBots section (`SidebarView::gbots`), never as a project.
    pub gbot: Option<ghostex_gx_protocol::presentation::PresentationGbotsBot>,
    /// The project's folder is missing: the slashed computer on its header and the popover it
    /// opens (folder_problem.rs). `None` while the folder is there.
    pub folder_problem: Option<super::folder_problem::FolderProblemView>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeView {
    pub branch: String,
    pub name: String,
    pub parent_project_id: String,
    pub parent_project_name: String,
    pub parent_project_path: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GroupSummary {
    pub working_count: usize,
    pub attention_count: usize,
    pub background_work_count: usize,
    /// Rows with an unanswered question card (the pink dot); they are not counted as attention.
    pub question_count: usize,
    /// Rows waiting for approval (the red dot); counted here only, not as questions or attention.
    pub approval_count: usize,
    /// Rows of a muted project that wait on the user (`SessionRow::waits_muted`).
    pub muted_waiting: usize,
    pub awake_count: usize,
    /// Rows of any kind whose session is running (not asleep, closed or errored).
    pub running_count: usize,
    /// A project with nothing running, working or waiting on the user, its session groups
    /// included; a project with no sessions at all is inactive. Set by `assemble`
    /// (`mark_inactive_projects`) for project groups only.
    pub inactive: bool,
}

impl GroupSummary {
    /// No row works, runs or waits on the user.
    pub(crate) fn is_quiet(&self) -> bool {
        self.working_count == 0
            && self.attention_count == 0
            && self.background_work_count == 0
            && self.question_count == 0
            && self.approval_count == 0
            && self.running_count == 0
    }
}

/// One heading of a project's session list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionView {
    pub id: SectionId,
    pub collapsed: bool,
    /// The rows that stand on their own (`own_row_count`); its status counts have their own rule.
    pub count: usize,
    pub contains_active_session: bool,
    pub working_count: usize,
    pub attention_count: usize,
    pub background_work_count: usize,
    pub question_count: usize,
    /// Rows waiting for approval (the red dot); counted here only, not as questions or attention.
    pub approval_count: usize,
    /// The rows this heading draws: its sessions, minus the ones a collapsed heading or a folded
    /// coordinator hides.
    pub session_ids: Vec<String>,
    /// Every row of the heading, a collapsed heading's hidden ones too. Only
    /// the Parked heading fills it, for its Sleep All and Close All; empty for every other one.
    pub member_ids: Vec<String>,
}

/// Per-computer folding on Main Hub's repeated rows (Ask Ghostex AI and Autopilot supervisor):
/// with computers combined, this computer's row carries a neutral `+N` chip that unfolds the other
/// computers' rows under it, each showing its computer icon and name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineFold {
    /// The lead row (this computer's) with `other_count` other computers' rows folded under it.
    Lead {
        /// Key passed to [`crate::SidebarUiIntent::ToggleMachineFold`].
        key: String,
        /// Number of other computers' rows under this lead (`>= 1`).
        other_count: usize,
        /// Whether those other computers' rows are currently unfolded below this row.
        expanded: bool,
        /// Whether a folded (currently hidden) child row holds the focused session.
        contains_active: bool,
    },
    /// One of the other computers' rows under a [`MachineFold::Lead`].
    /// While the lead is folded, `SessionView::nesting.folded` is also `true` so `sections.rs`
    /// hides it while keeping it in the section and group status counts.
    Child {
        /// The lead's fold key, for revealing a folded child row.
        fold_key: String,
        /// The computer's display name (e.g. "Windows", "Arch").
        machine_label: String,
        /// The computer's tab id, for looking up its icon.
        machine_id: String,
    },
}

/// A row in a group: the session's own values plus what this list says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionView {
    pub row: Arc<SessionRow>,
    pub is_focused: bool,
    pub is_visible: bool,
    pub is_multi_selected: bool,
    /// Where the row sits in its coordinator's tree; default for every other row.
    pub nesting: RowNesting,
    /// Per-computer fold role for Main Hub's Ask Ghostex AI and Autopilot supervisor rows.
    pub machine_fold: Option<MachineFold>,
    /// A coordinator's thread drawn outside its coordinator's tree (parked, snoozed, its
    /// coordinator closed, or in a worktree project listed on its own): the coordinator's title, which the row's thread
    /// mark names (`sidebar_view/threads.rs` `threads_drawn_apart`). `None` on every other row.
    pub thread_of: Option<String>,
    /// A coordinator (or Ghostex AI) with a worker under it, at any depth and wherever it is drawn,
    /// that works: Spaces, computer tabs and folded headers count the row as working then.
    pub crew_working: bool,
}

impl SessionView {
    /// The tile count this row adds: [`SessionRow::counted_tile_status`], or working while only a
    /// worker under it works.
    ///
    /// CDXC:Coordinators 2026-12-28 DECISION:
    /// User, on issue #3128 (a coordinator had handed out the work and waited, so its row showed the working dot and its Space showed none): one working dot per coordinator on Spaces, computer tabs and folded projects. A coordinator counts as working while any thread under it works, once however many do; its workers still count nothing themselves. What needs the user keeps coming first: red and pink win over it.
    /// User, on the page that showed it with blue first too (2026-12-30): "when coordinator finishes it's own turn and it has workers working then no need for blue dot on it's space or session blue on coordinator only when it's turn finished AND all it's workers become not working after finishing their work", "ALWAYS no blue on coordinator except as i said above". So its finished turn waits (`SessionRow::hold_finished_turn`) and shows once no worker under it works.
    /// SEE-ALSO: machines.rs `machine_tab_summary` (the same count for the computers whose list is not built), apps/mobile/app/src/contract/grouping.ts (the phone's twin).
    pub fn counted_tile_status(&self) -> Option<TileStatus> {
        with_crew(self.row.counted_tile_status(), self.crew_working)
    }

    /// Whether a header counts this row as working: its own turn, or a worker under it while the row
    /// itself wants nothing of the user (`counted_tile_status`).
    pub fn counted_working(&self) -> bool {
        self.row.counted_working() || self.works_through_crew()
    }

    /// Whether a header counts this row's grey dot, which its working one replaces.
    pub fn counted_background_work(&self) -> bool {
        self.row.counted_background_work() && !self.works_through_crew()
    }

    fn works_through_crew(&self) -> bool {
        self.crew_working && self.row.counted_needs_you().is_none()
    }
}

/// `own`, or working in place of nothing and of the grey dot while a worker under the row works.
pub(crate) fn with_crew(own: Option<TileStatus>, crew_working: bool) -> Option<TileStatus> {
    match own {
        None | Some(TileStatus::BackgroundWork) if crew_working => Some(TileStatus::Working),
        own => own,
    }
}

/// A coordinator's tree in the list: its open threads drawn right under it, indented.
///
/// CDXC:Coordinators 2026-09-30 WHY:
/// The sidebar is where Ghostex users already scan status, so it is the always-visible overview of a coordinator's work: the coordinator row, then its threads with their own status dots. A thread follows its coordinator's section (a pinned coordinator takes its threads to Pinned) unless the user parked or snoozed it. Which threads are listed and which wait behind the "N older threads" row is `sidebar_view/threads.rs`. This is a group-level value because it reads other rows, which a cached row must never do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowNesting {
    /// How deep under a coordinator the row is drawn; 0 for a top-level row.
    pub depth: u8,
    /// The last thread directly under its coordinator, where the tree line ends. Not set on a last
    /// thread at the depth limit whose own threads are drawn flat under it: its line runs on to them.
    pub last_child: bool,
    /// The tree lines that run on past this row: bit `k` is set when the row's ancestor drawn at
    /// depth `k` has a sibling drawn further down, so the line of that level goes on beside this row
    /// to reach it. Past the depth limit a row is drawn at its parent's depth, so a bit can be the
    /// row's own depth.
    pub passing_lines: u8,
    /// The `passing_lines` this row hands to its threads and to its "N older threads" row
    /// (`passing_lines_below`).
    pub(crate) lines_below: u8,
    /// On a coordinator row: the threads nested under it, its older ones included.
    pub thread_count: u16,
    /// On a coordinator row: every thread of it in the list, wherever it is drawn (a worktree
    /// thread sits in its worktree's project).
    pub threads: ThreadTally,
    /// On a coordinator row with threads under it: the user folded them away.
    pub collapsed: bool,
    /// On a thread row: a coordinator above it is folded, or the row waits behind its
    /// coordinator's "N older threads" row, so it is not drawn.
    pub folded: bool,
    /// On a coordinator row: its threads that are older (neither working, waiting nor active in the
    /// last two hours), which its "N older threads" row lists.
    pub older_threads: u16,
    /// On a coordinator row: the user listed its older threads.
    pub older_threads_shown: bool,
    /// On a coordinator row: how many of its older threads are finished (`is_finished_thread`);
    /// when they all are, its older-threads row reads "N finished threads".
    pub finished_threads: u16,
    /// Every one of its older threads is a subworker, so that row says subworkers.
    pub older_are_subworkers: bool,
    /// On a coordinator row: its threads whose merged-PR Clean up / Keep offer its banner answers
    /// for all of them at once (server/src/server/work_cleanup_threads.rs).
    pub cleanup_offers: u16,
    /// On a coordinator row: its threads gxserver cleaned up by itself that the banner reports,
    /// and how many of them Undo can put back.
    pub auto_cleaned: u16,
    pub auto_cleaned_undo: u16,
    /// On a coordinator row: its threads in the banner that the pass kept, and every reason why
    /// (`CleanupKept::bit`).
    pub auto_kept: u16,
    pub auto_kept_reasons: u8,
    /// On a thread row: its merged-PR offer is answered in its coordinator's banner, so the row
    /// draws none of its own.
    pub cleanup_in_banner: bool,
    /// On a thread row: it is one of its coordinator's older threads and they are not listed.
    pub older_hidden: bool,
    /// On a coordinator row: the focused session is one of its threads that a fold hides, so this
    /// row carries the active highlight for it.
    ///
    /// CDXC:Coordinators 2026-10-22 DECISION:
    /// User: "when i'm on a thread that's under a coordinator and the coordinator is collapsed then we need to show the 'active' highlight on that orchestrator but somehow indicate that the thread is under it, not it. just show the circle with empty center we already use to indicate this". The nearest drawn coordinator above the hidden focused thread gets the active fill and the hollow circle a collapsed section heading uses, in its crown's spot while the card is not hovered; an expanded coordinator leaves the highlight on the thread row.
    pub contains_active_session: bool,
    /// On a coordinator row: the focused session is one of its threads, at any depth, folded or
    /// not. Folding the threads while this holds makes the coordinator the focused session.
    ///
    /// CDXC:Coordinators 2026-11-19 DECISION:
    /// User: "when i select a worker thread under a certain coordinator then i collapse the coordinator sub threads in the sidebar then please switch to the coordinator thread". The fold control reads this to open the coordinator before it folds (native_sidebar/threads.rs `select_coordinator_before_fold`).
    pub holds_active_below: bool,
    /// On a row with threads whose threads are folded: `team_status`; empty while open.
    pub folded_status: FoldedStatus,
    /// On a row with threads, folded or not: the dots it draws in its status slot in place of its
    /// own. For a coordinator only the red dot, while a worker under it (any depth) waits on
    /// something only the user can fix; its workers' other dots are never drawn or counted
    /// (CDXC:Coordinators 2026-12-07 DECISION in `SessionRow::is_worker`, which replaces the
    /// 2026-10-24 folded stack and the 2026-11-15 team dots; a worker's own row draws its yellow
    /// working dot itself). For a lead, the overlapping stack of
    /// its linked sessions' dots with its own, which are not workers. Empty when neither applies,
    /// so the row draws its own dot. The phone draws the same (apps/mobile/app
    /// src/contract/coordinatorTree.ts `teamStatus`).
    pub team_status: FoldedStatus,
}

impl RowNesting {
    /// Nothing is drawn above the row that it belongs to, so it is one of the sessions a number in
    /// the sidebar names (`own_rows.rs`).
    pub fn is_own_row(&self) -> bool {
        self.depth == 0
    }

    /// Draws the row `levels` higher: the rows above it that made those levels are gone.
    pub(super) fn lift(&mut self, levels: u8) {
        if levels == 0 {
            return;
        }
        // Level 0 has no line.
        let up = |lines: u8| (lines >> levels) & !1;
        self.depth = self.depth.saturating_sub(levels);
        self.passing_lines = up(self.passing_lines);
        self.lines_below = up(self.lines_below);
        self.last_child &= self.depth > 0;
    }
}

/// Which status dots a folded coordinator's stack draws, counted as the computer tabs count them
/// (`group_summary`): a row with a pending question, or a thread waiting on the user, is pink, not
/// blue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FoldedStatus {
    pub working: bool,
    pub attention: bool,
    pub background_work: bool,
    pub question: bool,
    /// A row stuck on an approval only the user can grant: the red dot, drawn in place of the
    /// row's other needs-you dots.
    pub approval: bool,
}

impl FoldedStatus {
    pub(crate) fn add(&mut self, row: &SessionRow) {
        if row.muted {
            return;
        }
        // A thread that is not moving, or failed, is the same red: it needs someone to look (a
        // failed card's own status is that red too, `UnifiedStatus::Failed`).
        if row.awaiting_approval
            || row.stuck
            || row.model_selection_failed
            || row.program_status_failed
        {
            self.approval = true;
            return;
        }
        self.working |= row.activity == "working";
        // A row waiting on the user (a thread in gxserver's `waiting` state, or any row whose
        // attention kind is `needsInput` such as a terminal bell or prompt) is the pink needs-you
        // dot; only a finished turn is the stack's blue, so working threads hide blue finished
        // dots without hiding the coordinator's own `needsInput` alert.
        let waiting = row.activity == "attention"
            && (row.thread_state.as_deref() == Some("waiting") || row.attention_needs_input);
        self.question |= row.has_question() || waiting;
        self.attention |= !row.has_question() && row.activity == "attention" && !waiting;
        if self.working {
            self.attention = false;
        }
        self.background_work |= row.shows_background_work();
        for status in row.elsewhere() {
            match status {
                TileStatus::Approval | TileStatus::Failed => self.approval = true,
                TileStatus::Question => self.question = true,
                _ => self.attention = true,
            }
        }
    }

    /// The one dot of both.
    pub(crate) fn and(self, other: Self) -> Self {
        Self {
            working: self.working || other.working,
            attention: self.attention || other.attention,
            background_work: self.background_work || other.background_work,
            question: self.question || other.question,
            approval: self.approval || other.approval,
        }
        .most_urgent()
    }

    /// One dot at most: what waits for the user first, then what runs.
    pub(crate) fn most_urgent(self) -> Self {
        let mut one = Self::default();
        if self.approval {
            one.approval = true;
        } else if self.question {
            one.question = true;
        } else if self.attention {
            one.attention = true;
        } else if self.working {
            one.working = true;
        } else {
            one.background_work = self.background_work;
        }
        one
    }

    /// Whether the stack draws any dot.
    pub fn any(&self) -> bool {
        self.working || self.attention || self.background_work || self.question || self.approval
    }
}

/// A coordinator's threads in the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadTally {
    /// The thread sessions the expanded coordinator lists by default: working, waiting, or active
    /// in the last two hours.
    pub total: u16,
    pub working: u16,
    /// Sessions under the coordinator, at any depth, stuck on an approval only the user can grant.
    pub approval: u16,
    /// A worker directly under it waits on something only the user can fix (`worker_needs_you`).
    pub needs_you: bool,
    /// A worker under it, at any depth, works (`worker_is_working`).
    pub crew_working: bool,
}

/// What a coordinator row's badge shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoordinatorBadge {
    /// The number beside the crew icon: the sessions waiting for approval, else the working ones,
    /// else the coordinator's recent threads. `0` draws no number.
    pub count: u16,
    pub tone: CoordinatorBadgeTone,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoordinatorBadgeTone {
    #[default]
    Idle,
    Working,
    /// A thread under it (at any depth) waits for approval: red, ahead of every other tone.
    Approval,
}

impl RowNesting {
    /// The `passing_lines` this row hands to its threads and to its "N older threads" row; a deeper
    /// row adds the lines of its own ancestors below this one.
    pub fn passing_lines_below(&self) -> u8 {
        self.lines_below
    }

    /// The coordinator row's badge.
    ///
    /// CDXC:Coordinators 2026-10-27 DECISION:
    /// User (2026-10-27): "Please for permissions let's show a new red dot so user knows stuff is stuck and waiting on him to approve ... This sub thread for outdated dependeincies audit was stuck on this for a long time and i didn't know!!", which added the red approval count on top.
    /// CDXC:Coordinators 2026-10-29 SEE-ALSO: the sidebars draw no badge while it is `Idle` (the user's "remove this icon when no workers are active pls" in apps/desktop/src/app/native_sidebar/threads.rs `coordinator_badge`).
    /// CDXC:Coordinators 2026-12-02 DECISION:
    /// User (Q5654): "we shouldn't show blue worker icon ever ... workers show their status by sending it to the coordinator they are under". Drops the light blue `Waiting` tone everywhere (Project and Unified sidebars on desktop, web and phone): the badge shows red (`Approval`) while a thread at any depth waits for user approval, else orange (`Working`) while threads work, else neutral `Idle` (drawn only on Unified cards). Supersedes the light blue `Waiting` tier of 2026-10-27.
    pub fn coordinator_badge(&self) -> CoordinatorBadge {
        let threads = self.threads;
        if threads.approval > 0 {
            return CoordinatorBadge {
                count: threads.approval,
                tone: CoordinatorBadgeTone::Approval,
            };
        }
        if threads.working > 0 {
            return CoordinatorBadge {
                count: threads.working,
                tone: CoordinatorBadgeTone::Working,
            };
        }
        CoordinatorBadge {
            count: threads.total,
            tone: CoordinatorBadgeTone::Idle,
        }
    }
}

/// How long after gxserver gives up on a rename its title still starts the shake, so a row drawn
/// for the first time later (an app start, a scroll, an expanded section) does not shake for an
/// old failure.
pub const RENAME_SHAKE_FRESH_MS: i64 = 3_000;

/// CDXC:SessionTitles 2026-10-12 DECISION:
/// User: "if you don't get confirmation then show the name shake". The title shakes once when gxserver publishes a new `renameFailedAt` (the 8 seconds ran out and the row went back to the name the agent reports); this is the failure the renderer keys the shake on, or `None` once it is too old to shake for.
pub fn rename_shake_key(rename_failed_at: Option<&str>, now_ms: i64) -> Option<&str> {
    let failed_at = rename_failed_at?;
    let age = now_ms - super::text::parse_iso_ms(failed_at)?;
    (-RENAME_SHAKE_FRESH_MS..RENAME_SHAKE_FRESH_MS)
        .contains(&age)
        .then_some(failed_at)
}

impl SessionRow {
    /// A row whose threads nest under it and fold with the coordinator's control, remembered the
    /// coordinator's way, with the coordinator's crew badge: a coordinator, or a lead.
    ///
    /// CDXC:LeadLinks 2026-11-22 DECISION:
    /// User: a lead session "can be collapsed/expanded in the sidebar, exactly like a coordinator's threads collapse (same control, same remembered state behaviour)", and "its child-count indicator uses exactly the coordinator's icon and style"; "The link icon is reserved for links (PRs, issues, Linear tickets), never for linked sessions." A lead folds from the coordinator's chevron, starts folded on each launch like a coordinator, and shows the crew badge with the coordinator's tones; its row keeps its agent's logo, and it still lists every linked session (no "N older threads" row). This supersedes the 2026-11-20 link-icon badge and always-open tree.
    ///
    /// Ghostex AI folds none (CDXC:Chief 2026-12-28 in chief.rs `one_ghostex_ai_row`).
    pub fn folds_threads(&self) -> bool {
        !self.is_chief && (self.is_coordinator || self.is_lead)
    }

    /// Whether the row only reports to `coordinator_parent`, which neither started it nor owns it: it
    /// stands with its own project wherever that one is put (`thread_fold.rs`, `placed_chats.rs`).
    pub(crate) fn is_only_linked(&self) -> bool {
        self.lead_linked && !self.is_subworker
    }

    /// A coordinator's own thread (not a session linked to a lead): it always shows under its
    /// coordinator, so it offers no Park, Pin or Snooze and no drop into Pinned or Parked
    /// (CDXC:Coordinators 2026-11-25 in server/src/coordinators/thread_shelves.rs).
    pub fn stays_under_coordinator(&self) -> bool {
        self.coordinator_parent.is_some() && !self.lead_linked && !self.is_browser
    }

    /// A coordinator's worker (its thread, at any depth): its row draws only the yellow working dot
    /// (`shows_worker_working_dot`), and headers, Spaces and computer tabs count it only while it
    /// waits on something only the user can fix (`needs_user_only`), which its coordinator's row
    /// shows as the red dot instead.
    ///
    /// CDXC:Coordinators 2026-12-07 DECISION:
    /// User, of a coordinator's worker rows: "pls show yellow (working) dot for the workers that are running here in the sidebar". A worker row now draws the yellow working dot while its thread works (`worker_is_working`), and only that dot: its idle, done, white, grey, red and pink dots stay hidden. This replaces the "worker rows draw no dot" part (QA "none") of the 2026-12-04 decision; the rest of it stands. That decision: User: "the status dots of the worker threads don't matter and shouldn't be ever surfaced to the user in the sidebar". On the dots page they picked: while a worker waits on something only the user can fix (an approval, a sign-in that stopped working, every account out of usage: what still notifies, `needs_user_only`) its coordinator's row draws the red dot (QB); computer tabs, Spaces and folded headers stop counting workers (QC), working ones included (since 2026-12-28 their coordinator counts as working instead, `SessionView::counted_tile_status`); the phone does the same (QD, apps/mobile/app src/contract/coordinatorTree.ts and grouping.ts), though it does not draw a worker's yellow working dot yet. It replaces the 2026-10-24 folded stack and the 2026-11-15 team dots (issue #618, Q3275) on coordinators; a lead's linked sessions are not workers and keep their stack. The red approval dot (CDXC:SessionStatus 2026-10-27) stays on every row that is not a worker. On the built page (2026-12-05, Q477) they dropped the coordinator's red dot while its red crew badge shows, since the badge already says a thread waits for approval; the dot stays for the other waits (sign-in, used-up accounts), which leave the badge orange or neutral. Of a coordinator idle for 56 minutes with a thread working, which drew no dot or a white one (2026-12-05): "this one should also show yellow dot not white one when it has workers working". So a coordinator's row draws the yellow working dot while it or any worker under it (any depth) works (`crew_working_dot`): it beats the coordinator's own idle, grey, white and done dots, while the red dot (its own, or a worker waiting on the user alone) and its own pink question still win, and a red crew badge keeps the row's own dot.
    pub fn is_worker(&self) -> bool {
        self.stays_under_coordinator()
    }

    /// The user started it themselves: not a coordinator's thread on any computer, and not a session
    /// that an agent opened. Lists the user picks a chat from show only these.
    ///
    /// CDXC:Coordinators 2026-12-05 DECISION: User (Q575): "we need to make sure that workers aren't shown in "closed sessions" list or when searching for a session they need to be fully ignored since they aren't launched by the user themselves". On 2026-12-26: "Only top-level coordinators and sessions". So a coordinator is the user's own unless it stands under another one. `started_by_coordinator` says nothing about it: a handover starts the new top-level coordinator that way.
    /// SEE-ALSO: server/src/coordinators/user_lists.rs (`ThreadSessions`, the same rule for the lists gxserver makes).
    pub fn is_users_own(&self) -> bool {
        !self.is_borrowed_thread()
            && !self.stays_under_coordinator()
            && (self.is_coordinator || !(self.started_by_coordinator || self.is_subworker))
    }

    /// A worker that counts as working for its coordinator's yellow dot (`crew_working_dot`): its
    /// thread is working, as on the crew badge, or its agent is busy.
    pub(crate) fn worker_is_working(&self) -> bool {
        !self.muted
            && (self.thread_state.as_deref() == Some("working") || self.activity == "working")
    }

    /// A worker that waits on something only the user can fix, for its coordinator's red dot.
    pub(crate) fn worker_needs_you(&self) -> bool {
        !self.muted && self.needs_user_only
    }

    /// The dots a coordinator row draws in place of its own while a worker under it works
    /// (`workers_working`) and none waits on the user (`workers_need_you`): the yellow working dot,
    /// unless its own dot is red or pink, or it is an Autopilot supervisor, which never shows
    /// working (CDXC:Autopilot 2026-11-26). `None` leaves the row's own dot (`is_worker`).
    pub(crate) fn crew_working_dot(
        &self,
        workers_working: bool,
        workers_need_you: bool,
    ) -> Option<FoldedStatus> {
        if !workers_working || workers_need_you || self.is_autopilot_supervisor {
            return None;
        }
        let mut own = FoldedStatus::default();
        own.add(self);
        (!own.approval && !own.question).then_some(FoldedStatus {
            working: true,
            ..FoldedStatus::default()
        })
    }

    /// Whether a worker under this row can make it count as working (`SessionView::crew_working`):
    /// a row that folds threads, or Ghostex AI, and no worker itself. An Autopilot supervisor never
    /// shows working (CDXC:Autopilot 2026-11-26).
    pub(crate) fn counts_its_crew(&self) -> bool {
        (self.folds_threads() || self.is_chief)
            && !self.is_worker()
            && !self.muted
            && !self.is_autopilot_supervisor
    }

    /// Leaves out the blue of the row's finished turn, on the row and in every count, while a worker
    /// under it works (CDXC:Coordinators 2026-12-28 at `SessionView::counted_tile_status`). A turn
    /// that stopped to ask the user something keeps its mark, unless a question or an approval
    /// draws its own dot, which the blue would only stand behind.
    pub(crate) fn hold_finished_turn(&mut self) {
        if self.has_unseen_finished_turn() {
            self.activity = "idle".to_string();
            self.finished_turn_held = true;
        }
    }

    pub(crate) fn has_unseen_finished_turn(&self) -> bool {
        self.activity == "attention"
            && (!self.attention_needs_input || self.has_question() || self.awaiting_approval)
    }

    /// Whether the row draws its own status dot: every row but a worker's (`is_worker`), which
    /// draws only the yellow working dot (`shows_worker_working_dot`).
    pub fn shows_status_dot(&self) -> bool {
        !self.muted && !self.is_worker()
    }

    /// Whether a worker's row draws the yellow working dot: while its thread works, as on its
    /// coordinator's crew badge (CDXC:Coordinators 2026-12-07 in `is_worker`).
    pub fn shows_worker_working_dot(&self) -> bool {
        !self.muted && self.is_worker() && self.worker_is_working()
    }

    /// The header count this row adds (section, project, Space and computer headers): its own
    /// `needs_you`, but a worker only its red dot while it waits on the user alone.
    pub fn counted_needs_you(&self) -> Option<NeedsYou> {
        if self.muted {
            return None;
        }
        if self.is_worker() {
            return self.needs_user_only.then_some(NeedsYou::Approval);
        }
        self.needs_you()
    }

    /// The tile count this row adds (Space and computer tiles): its own `tile_status`, but a
    /// worker only its red one while it waits on the user alone.
    pub fn counted_tile_status(&self) -> Option<TileStatus> {
        if self.muted {
            return None;
        }
        if self.is_worker() {
            return self.needs_user_only.then(|| {
                if self.awaiting_approval {
                    TileStatus::Approval
                } else {
                    TileStatus::Failed
                }
            });
        }
        self.tile_status()
    }

    /// [`Self::ghostex_ai_elsewhere`], which a muted row leaves out like its own dot.
    pub fn elsewhere(&self) -> &[TileStatus] {
        if self.muted {
            &[]
        } else {
            &self.ghostex_ai_elsewhere
        }
    }

    /// The dot the row draws in place of its own: what the Ghostex AI of another computer wants,
    /// while that is more urgent than anything this row draws by itself. `team` is what its workers
    /// need (`RowNesting::team_status`), whose red dot is not in the row's own status.
    pub fn elsewhere_dot(&self, team: FoldedStatus) -> Option<TileStatus> {
        let most = *self.elsewhere().first()?;
        let team = if team.approval {
            Some(TileStatus::Approval)
        } else if team.question {
            Some(TileStatus::Question)
        } else {
            team.attention.then_some(TileStatus::Attention)
        };
        self.tile_status()
            .into_iter()
            .chain(team)
            .all(|own| most < own)
            .then_some(most)
    }

    /// Whether a header counts this row as working; never a worker.
    pub fn counted_working(&self) -> bool {
        !self.muted && !self.is_worker() && self.activity == "working"
    }

    /// Whether a header counts this row's grey dot; never a worker's.
    pub fn counted_background_work(&self) -> bool {
        !self.muted && !self.is_worker() && self.shows_background_work()
    }

    /// A muted row that waits on the user, which no dot says.
    pub fn waits_muted(&self) -> bool {
        self.muted
            && !self.is_worker()
            && (self.awaiting_approval
                || self.has_question()
                || self.has_failed()
                || (self.activity == "attention" && self.attention_needs_input))
    }

    pub fn has_question(&self) -> bool {
        ghostex_gx_protocol::session_has_question(self.pending_question_count, self.awaiting_answer)
    }

    /// Marks the row as an Autopilot supervisor's and drops its working, attention and grey
    /// background-work dots, so only its red (approval, failed, stuck, blocked) and pink (question)
    /// dots show, and it adds no working or attention dot to any header.
    ///
    /// CDXC:Autopilot 2026-11-26 DECISION:
    /// User: "the autopilot thread should never show working or attention in the sidebar dots please, only should show pink or red dots (blocked or ping). ex this guy was showing blue dot, this isn't wanted". The supervisor wakes and finishes turns on its own all day, so its orange and blue dots were noise; a red or pink dot still means it needs the user.
    pub(crate) fn mark_autopilot_supervisor(&mut self, is_autopilot: bool) {
        self.is_autopilot_supervisor = is_autopilot;
        if !is_autopilot {
            return;
        }
        if matches!(self.activity.as_str(), "working" | "attention") {
            self.activity = "idle".to_string();
        }
        self.attention_needs_input = false;
        self.has_background_work = false;
    }

    /// CDXC:SessionStatus 2026-09-24 DECISION:
    /// User: a section, project, collection, Space or machine header shows the grey dot when it has no working session but has a grey-dot session, so the headers count exactly the rows that draw the grey dot: idle rows with a background shell or monitor still running.
    pub fn shows_background_work(&self) -> bool {
        self.has_background_work
            && self.activity != "working"
            && self.activity != "attention"
            && !self.awaiting_approval
    }

    /// The row draws the red failed dot: a failed model change or send, blocked, a program error
    /// or stuck (apps/desktop/src/app/native_sidebar/sessions.rs).
    pub fn has_failed(&self) -> bool {
        self.model_selection_failed || self.program_status_failed || self.stuck
    }

    /// The one count this row falls in on a Space or computer tile.
    pub fn tile_status(&self) -> Option<TileStatus> {
        tile_status(
            self.awaiting_approval,
            self.has_failed(),
            self.has_question(),
            &self.activity,
            self.has_background_work,
        )
    }

    /// Which needs-you dot a header counts this row under, the most urgent first: the red approval
    /// dot, the pink question dot, then the blue attention dot.
    ///
    /// CDXC:SessionStatus 2026-10-27 DECISION:
    /// User (Q2): section, project, Space and machine headers get "a red dot" for sessions waiting for approval, separate from the blue needs-you count. A row waiting for approval counts there only, never also as a question or as attention.
    pub fn needs_you(&self) -> Option<NeedsYou> {
        if self.awaiting_approval {
            Some(NeedsYou::Approval)
        } else if self.has_question() {
            Some(NeedsYou::Question)
        } else if self.activity == "attention" {
            Some(NeedsYou::Attention)
        } else {
            None
        }
    }
}

/// The header count a row that waits on the user falls in (`SessionRow::needs_you`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeedsYou {
    Approval,
    Question,
    Attention,
}

impl NeedsYou {
    /// As the renderer's JSON names it.
    pub fn as_str(self) -> &'static str {
        match self {
            NeedsYou::Approval => "approval",
            NeedsYou::Question => "question",
            NeedsYou::Attention => "attention",
        }
    }
}

/// One computer's pill: its short name, with its full name for the tooltip
/// (`machine_short_names.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineChip {
    pub name: String,
    pub short_name: String,
    /// [`super::inputs::LOCAL_MACHINE_ID`] or the saved remote machine's id: the project menu's
    /// Clone on… offers the machines whose chips a project lacks.
    pub machine_id: String,
    /// The user hid this computer's sessions in this project (its ⋯ menu's Computers,
    /// CDXC:RemoteMachines 2026-11-15 in `merged.rs`).
    pub hidden: bool,
    /// While hidden, the most urgent wait among the rows it hides.
    pub hidden_needs_you: Option<NeedsYou>,
    /// The whole sidebar leaves this computer out (`computers.rs`).
    pub left_out: bool,
}

/// One session (or browser tab) as a sidebar row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRow {
    /// `combined-session:<project>:<session>` for a session, `gpui-browser:<project>:<tab>` for a
    /// browser tab.
    pub sidebar_session_id: String,
    /// The store key; absent for a browser tab, which is host state and not a session.
    pub key: Option<SessionKey>,
    pub is_browser: bool,
    /// A browser tab the host reports as the focused one of its project.
    pub browser_is_active: bool,
    /// A browser tab the host reports as on screen.
    pub browser_is_visible: bool,
    /// The stored title, before the display rules.
    pub alias: String,
    /// The one line the row draws.
    pub display_title: String,
    /// The hover tooltip, already assembled.
    pub title_tooltip: String,
    pub activity: String,
    /// gxserver's `attention.kind == "needsInput"`: the attention waits on the user (e.g. a
    /// terminal bell or prompt) rather than being a finished turn.
    pub attention_needs_input: bool,
    /// The user has not seen its finished turn, which no dot says while a worker under it works
    /// (`hold_finished_turn`): what leaves sessions with news alone leaves this one alone too.
    pub finished_turn_held: bool,
    /// A background shell or monitor is still running after the agent's turn; drawn as a grey dot
    /// when the row is otherwise idle.
    pub has_background_work: bool,
    /// A coordinator's chat has news the user has not seen; a quiet blue ring on the row alone, when
    /// nothing else is there (server/src/coordinators/unseen_news.rs). No header counts it.
    pub has_unseen_news: bool,
    /// The model change the user picked failed and the messages behind it are held; drawn as a red
    /// dot ahead of every other status.
    pub model_selection_failed: bool,
    /// The session's own program reported `error` over OSC 7501 and the session's status comes
    /// from those reports; drawn as the same red dot until the user has seen it.
    pub program_status_failed: bool,
    pub pending_question_count: u64,
    /// A hook-stored question card is waiting for an answer, independently of the question count.
    pub awaiting_answer: bool,
    /// gxserver's `awaitingApproval`: the session is stuck on a permission prompt or approval card
    /// only the user can grant; drawn as the red approval dot ahead of every other status
    /// (CDXC:SessionStatus 2026-10-27 in server/src/session_approval.rs).
    pub awaiting_approval: bool,
    /// gxserver's `waitSnoozed`: its agent is paused on something the user snoozed. The row's dots
    /// are quiet already; what may sleep a session asks this too.
    pub wait_snoozed: bool,
    /// gxserver's `stuckSince`: working with no output for long enough to count as stuck; drawn as
    /// the red dot until it moves again (CDXC:Coordinators 2026-11-05 in
    /// server/src/coordinators/stall.rs).
    pub stuck: bool,
    /// Waits on something only the user can fix, which notifies them even for a worker: an
    /// approval, or a red dot (blocked or stuck) that alerts (alert_rule.rs `blocked_alerts`,
    /// `stuck_alerts`). A worker's coordinator draws it as its red dot (`is_worker`).
    pub needs_user_only: bool,
    /// gxserver's `quotaResetsAt`: RFC3339 timestamp when an active usage/quota limit resets (Q4460/Q4461, Q4472).
    pub quota_resets_at: Option<String>,
    /// gxserver's `quotaWaitState`: `"blocked"` (red dot + countdown) or `"waiting"` (calm amber
    /// clock + countdown after clicking Wait / Wait for reset or Dismiss).
    pub quota_wait_state: Option<String>,
    /// While `activity` is `attention`: whether it is a finished turn or waits on the user's answer
    /// (gxserver's `attention.kind`). `None` on a row without one and from a daemon too old to send
    /// it. Read only by the Unified sidebar's groups (unified_sidebar/status_groups.rs).
    pub attention_kind: Option<ghostex_gx_protocol::presentation::AttentionKind>,
    /// The finished turn's handover has a Blocked or Needs you section (`attention.handoverNeedsYou`).
    pub attention_handover_needs_you: bool,
    pub agent_icon: Option<String>,
    /// `terminal`, `browser`, or whatever else a newer daemon publishes.
    pub session_kind: Option<String>,
    /// A terminal with no agent in it (`ordering.rs` `section_of`).
    pub is_plain_terminal: bool,
    /// The sidebar's own lifecycle vocabulary: `running`, `sleeping`, `error`, `done`.
    pub lifecycle_state: String,
    /// A Native chat (gxserver's `nonCliMode`). Ghostex stops its idle agent by itself
    /// (server/src/session_native_release.rs), so its row offers no Sleep or Wake, bulk sleeps
    /// pass it by, and it never looks asleep even while `lifecycle_state` says `sleeping`.
    pub is_native_chat: bool,
    /// Pinned by the user, or this is a computer's Chief of Staff, which is always pinned
    /// (`is_chief`).
    pub is_pinned: bool,
    /// A computer's Chief of Staff (gxserver's `isChief`): pinned first in its group, ahead of
    /// every other pinned row (ordering.rs `sort_pinned`).
    pub is_chief: bool,
    /// A chat Ghostex AI had before its current one, listed in Earlier Chats while it sleeps.
    pub is_earlier_chief: bool,
    /// A session in an Autopilot supervisor system project (`autopilotSupervisorProject`), listed
    /// under Main Hub's Autopilot section (`SectionId::Autopilot`).
    pub is_autopilot_supervisor: bool,
    /// Its project is muted (`PresentationProject::muted`): the row draws no dot and no header,
    /// Space or computer counts it. What sleeps or closes a chat reads its real state, never this.
    pub muted: bool,
    /// The one Ghostex AI or Autopilot supervisor row of its computer that reads the computer's
    /// name and draws its icon (chief.rs `name_home_chief_rows`).
    pub named_by_computer: bool,
    /// A chat of a GBot (`gbotsChat`): its row wears its agent's logo, not a coordinator's crown
    /// (apps/desktop/src/app/native_sidebar/icons.rs).
    pub is_gbots_chat: bool,
    /// A GBot chat Ghostex AI opened (gxserver's `gbotsChat.openedBy`): its row wears Ghostex AI's
    /// flower and its tooltip says so.
    pub opened_by_chief: bool,
    /// A GBot chat the user opened, not Ghostex AI, a routine or another bot: only these can stand
    /// in for a main chat no computer marked.
    pub gbots_opened_by_user: bool,
    /// Its GBot's main chat (`gbotsChat.main`), the one the bot's row opens (gbots.rs).
    pub gbots_main: bool,
    /// What its GBot said last in it (`gbotsChat.lastMessage`): the text and, when known, when.
    pub gbots_last_message: Option<(String, Option<i64>)>,
    /// gxserver's `sidebarOrder`: the manual place the Project sidebar gives the row among its
    /// project's rows (and the order of its Pinned), which the Unified sidebar's pinned cards
    /// follow too (unified_sidebar/build.rs). `None` when the row has none.
    pub sidebar_order: Option<i64>,
    pub is_parked: bool,
    pub is_draft: bool,
    pub is_favorite: bool,
    pub session_tag: Option<String>,
    pub effective_tag: Option<String>,
    pub tag_presentation: Option<TagPresentation>,
    pub last_interaction_at: Option<String>,
    /// When the user last wrote to it (gxserver's `lastUserMessageAt`).
    pub last_user_message_at: Option<String>,
    pub session_note: Option<String>,
    pub favicon_data_url: Option<String>,
    pub has_composer_draft: bool,
    pub queued_prompt_count: Option<u64>,
    pub queued_prompt_failed_count: Option<u64>,
    pub delayed_send: Option<DelayedSendView>,
    pub close_after_done: Option<CloseAfterDoneInput>,
    pub is_generating_first_prompt_title: bool,
    /// The name of the user's last rename the agent never confirmed (gxserver gives up after 8
    /// seconds): the next Rename opens with it. See `rename_seed_title`.
    pub rename_failed_title: Option<String>,
    /// When that rename was given up on; a new value is a failure the title shakes for.
    pub rename_failed_at: Option<String>,
    /// What is being done to it right now, in place of its time.
    pub work_in_progress: Option<crate::RowWork>,
    /// Inputs of the time-based values), which the renderer formats against its own clock.
    pub timing: SessionTiming,
    /// The session facts only the row's menus and its Copy Details text read.
    pub menu_facts: SessionMenuFacts,
    /// The session is a coordinator (it starts and supervises thread sessions).
    pub is_coordinator: bool,
    /// The coordinator is its project's main one on its computer (gxserver's
    /// `isMainCoordinator`): its row shows the quiet "Main" tag, and its menu offers no
    /// "Make main coordinator".
    pub is_main_coordinator: bool,
    /// The main coordinator its own computer picked, also when the project it is drawn in has its
    /// one main coordinator elsewhere: for a list that draws each computer's projects apart.
    pub is_computers_main: bool,
    /// What this coordinator said last (`lastMessage`), and when if known; Gx Air's sidebar shows it.
    pub last_message: Option<(String, Option<i64>)>,
    /// The coordinator this session is a thread of: on the same machine, or (for a thread a
    /// coordinator started on another computer) the coordinator's machine. A session linked to a
    /// lead (`lead_linked`) carries its lead here, so it nests the same way.
    pub coordinator_parent: Option<SessionKey>,
    /// gxserver `startedByCoordinator`: a coordinator started it as a thread, also one on another
    /// computer (which leaves `coordinator_parent` empty on this computer's own row).
    pub started_by_coordinator: bool,
    /// It stays when its coordinator moves to another computer (gxserver `staysOnThisComputer`).
    pub stays_on_this_computer: bool,
    /// The session leads others through lead links (gxserver `isLead`, server/src/agents/lead_links):
    /// its linked sessions nest under it, folding and counted like a coordinator's threads
    /// (`folds_threads`).
    pub is_lead: bool,
    /// `coordinator_parent` is a lead, not a coordinator: the row is an ordinary session (no Mark
    /// Thread Done) whose menu offers Unlink from its lead.
    pub lead_linked: bool,
    /// An agent in another session opened it (gxserver `isSubworker`): `coordinator_parent` is that
    /// session, and it leaves its opener's list once finished (threads.rs `is_finished_thread`).
    /// Under a coordinator it is a worker (`is_worker`), else an ordinary row (`lead_linked`).
    ///
    /// CDXC:SubworkerSessions 2026-12-24 SEE-ALSO: the user's decision in server/src/agents/subworker_links/mod.rs; apps/mobile/app/src/contract/coordinatorTree.ts (the phone's twin).
    pub is_subworker: bool,
    /// A thread's state: `waiting`, `working`, `finished`, `sleeping`, `closed` or `done`.
    pub thread_state: Option<String>,
    /// A coordinator's threads on other computers, which the list nests under it from those
    /// computers' own rows.
    pub coordinator_remote_threads:
        Vec<ghostex_gx_protocol::presentation::PresentationRemoteThread>,
    /// The name of the computer a coordinator's thread runs on, for a thread drawn under a
    /// coordinator on another computer (`remote_thread_rows`): the row's badge.
    pub computer_name: Option<String>,
    /// The machine a session of a project the one-list sidebar merged runs on, when that is not
    /// this computer (`merged.rs`): the row's machine badge. Unlike `computer_name` it says
    /// nothing about coordinators.
    pub machine_name: Option<String>,
    /// That machine's short name (`machine_short_names.rs`), which the badge draws.
    pub machine_short_name: Option<String>,
    /// The project a coordinator's thread runs in, when the list draws it under a coordinator of
    /// another project (`thread_fold.rs`): the row's project line.
    pub thread_project: Option<String>,
    /// Whether the session's computer is out of reach, on a row whose group may say otherwise: a
    /// project on several computers (`merged.rs`), a row the user put in another project's group
    /// (`placed_chats.rs`). `None` when the group's `is_stale` says it.
    pub is_out_of_reach: Option<bool>,
    /// On Ghostex AI's one row: what the Ghostex AI of each other computer wants, the most urgent
    /// first (chief.rs `one_ghostex_ai_row`).
    pub ghostex_ai_elsewhere: Vec<TileStatus>,
    /// The worktree the session runs in, when its parent project's group lists it
    /// (`worktree_fold.rs`); `None` everywhere else, a worktree's own group included.
    pub worktree: Option<RowWorktree>,
    /// The agentbox box the session's agent runs in, when it does not run on its machine.
    pub agentbox: Option<crate::agentbox::SessionAgentbox>,
    /// The Cloud Box the session runs on (its ☁ badge and state dot), or the box a draft's tray
    /// picked; the registry's state wins over what the box last published (`cloud_boxes.rs`).
    pub cloud_box: Option<crate::cloud_boxes::SessionCloudBoxBadge>,
    /// The Claude cloud session this row stands for, when its agent runs on claude.ai.
    pub claude_cloud: Option<ghostex_gx_protocol::presentation::PresentationClaudeCloud>,
    /// What the session is linked to; present only for a session of a project with work mode on
    /// (server/src/work_mode/).
    pub work: Option<super::work::SessionWork>,
    /// Every PR, GitHub issue and Linear ticket the session is linked to, in every project
    /// (server/src/session_links/); `None` when it has none and nothing to suggest.
    pub links: Option<super::links::SessionLinks>,
}

/// What a row's context menu, hover actions and Copy Details need beyond what it draws.
///
/// CDXC:ContextMenus 2026-09-20 WHY:
/// These are on the row rather than looked up per menu because a menu is built for a row the list
/// is already holding, and reaching back into the store for the session would make the menu
/// answer from a different moment than the row it belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionMenuFacts {
    /// `agentName ?? agentId`, which is what the transcript-agent lookup reads.
    pub agent_name: Option<String>,
    pub agent_session_id: Option<String>,
    pub session_persistence_provider: Option<String>,
    pub session_persistence_name: Option<String>,
    /// `<project>:<session>`, the id a pane is routed by.
    pub session_routing_id: Option<String>,
    /// The daemon's own `displayTitle`, before the heading rules.
    pub raw_display_title: Option<String>,
    pub primary_title: Option<String>,
    pub terminal_title: Option<String>,
    /// The session's subtitle.
    pub detail: Option<String>,
    /// The saved first prompt, which Generate Title and View 1st Message need. The presentation
    /// stream does not carry it, so on this client it is always absent and both items are hidden,
    /// exactly as they are in the TypeScript projection.
    pub first_user_message: Option<String>,
    /// The checkout's branch, for Copy Branch: the work-mode branch, else the git probe's.
    pub branch: Option<String>,
    /// A remote row publishes whether its machine can do these; a local daemon row always can.
    pub can_schedule_delayed_send: bool,
    pub can_toggle_close_after_done: bool,
    /// Its main session's Side chats pill lists it; the session lists do not.
    pub is_side_chat: bool,
}

/// The daemon's or the host's Delayed Send, as the row shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DelayedSendView {
    pub deadline_at: Option<String>,
    pub remaining_label: Option<String>,
    pub remaining_ms: Option<i64>,
    pub send_when_all_project_sessions_stop_active: bool,
    pub send_when_agent_stops_active: bool,
    /// The daemon's `sendWhenSpecificAgentFinishes`, kept as the daemon sent it. Only the daemon's
    /// own Delayed Send carries one: the host's timers never do, so a row whose Delayed Send came
    /// from the host has none, which is what the TypeScript projection's fallback leaves too. The
    /// row draws nothing from it; the Delayed Send dialog is seeded with it.
    pub send_when_specific_agent_finishes: Option<serde_json::Value>,
}

/// The timestamps the row's labels, sections and order are derived from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionTiming {
    pub created_at: Option<String>,
    pub created_ms: Option<i64>,
    /// When gxserver lifted the row to the top of the Manual order on its first message
    /// (`sidebarOrderAt`); the Manual order's tie-break among rows at the same `sidebarOrder`, with
    /// `created_ms` standing in when absent.
    pub sidebar_order_at_ms: Option<i64>,
    pub last_interaction_ms: Option<i64>,
    /// When its attention began, or the newest activity of a side chat that waits; `None` while
    /// neither is known. What Active projects counts a wait from (`active_projects.rs`).
    pub waiting_since_ms: Option<i64>,
    pub working_started_ms: Option<i64>,
    pub snoozed_until_ms: Option<i64>,
    pub quota_resets_at_ms: Option<i64>,
}

impl SessionRow {
    /// A coordinator's thread on another computer, drawn in the coordinator's computer's list
    /// under it (`remote_thread_rows`).
    ///
    /// CDXC:RemoteMachines 2026-11-04 WHY:
    /// The thread's own computer lists it too, so a reader that takes each computer's list as that computer's sessions (the Running Agents panel, the Unified sidebar, Quick Access) leaves this copy out. Without that the Running Agents panel listed a thread running on Windows under the Mac's project, with Windows at "No running agents", and the Unified sidebar drew it twice, once without its computer's name.
    pub fn is_borrowed_thread(&self) -> bool {
        matches!(
            (&self.key, &self.coordinator_parent),
            (Some(key), Some(parent)) if key.machine != parent.machine
        )
    }

    /// When the user last wrote to it, in milliseconds.
    pub fn user_wrote_ms(&self) -> Option<i64> {
        self.last_user_message_at
            .as_deref()
            .and_then(super::text::parse_iso_ms)
    }

    /// The compact countdown a row draws instead of its relative time, at the host's clock.
    pub fn timer_label(&self, now_ms: u64) -> Option<String> {
        timer_trailing_label(self, now_ms)
    }

    /// The relative time a row draws (`5m`), at the host's clock.
    pub fn last_interaction_label(&self, now_ms: u64) -> Option<String> {
        self.last_interaction_at
            .as_deref()
            .map(|at| last_interaction_label(at, now_ms))
    }

    /// The next host time at which the time this row draws reads differently, or `None` when it
    /// draws none or draws one that never moves. `show_relative_time` is the card setting: with it
    /// off, only a countdown is drawn. A host that draws these wakes then and no more often;
    /// nothing in the store reports it, because they are formatted against the host's clock.
    pub fn next_label_deadline(
        &self,
        now_ms: u64,
        show_relative_time: bool,
    ) -> Option<LabelDeadline> {
        next_label_deadline(self, now_ms, show_relative_time)
    }
}

/// The next moment a row's time reads differently, and which of the two times it is. The kind is
/// what tells a host whether a wake once a second is a countdown doing its job or a relative time
/// booked for a row that does not draw one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelDeadline {
    /// A Delayed Send or Close After Done counting down; it moves every second until it ends.
    Countdown(u64),
    /// The relative time of the last interaction; it moves by the second only in the first minute.
    Relative(u64),
}

impl LabelDeadline {
    pub fn at_ms(self) -> u64 {
        match self {
            LabelDeadline::Countdown(at) | LabelDeadline::Relative(at) => at,
        }
    }
}

/// A Space button.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceView {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
    pub selected: bool,
    pub contains_active_session: bool,
    pub working_count: usize,
    pub attention_count: usize,
    pub background_work_count: usize,
    pub question_count: usize,
    /// Rows waiting for approval (the red dot); counted here only, not as questions or attention.
    pub approval_count: usize,
    /// Rows with the red failed dot, not waiting for approval ([`TileStatus::Failed`]).
    pub failed_count: usize,
    /// Every project in it is muted: no dots, and a crossed bell.
    pub muted: bool,
    /// How many of a muted Space's chats wait on the user, said only on its hover card.
    pub muted_waiting: usize,
    /// A hidden Space, in the row only while Show hidden is on, and drawn dimmed there.
    pub hidden: bool,
    /// For a Space of another workspace this window shows too (Settings > Workspaces > Show
    /// Work's Spaces): that workspace's id and name. Its hover card names the workspace; `None`
    /// for the window's own Spaces.
    pub joined_workspace: Option<(String, String)>,
    /// The picture the tile draws in place of `icon`: the uploaded logo (gx-protocol
    /// `is_space_logo`), or the first project's icon as a data URL of any image type.
    pub logo: Option<String>,
    /// The project the tile follows, while its icon is the first project's (`space_project_icon.rs`).
    pub first_project: Option<SpaceFirstProject>,
    /// The Space's saved icon fields, which the Space editor opens with.
    pub saved_icon: SpaceSavedIcon,
}

/// The first project of a Space whose tile shows that project's icon.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceFirstProject {
    pub group_id: String,
    /// The group of projects it is in, if any.
    pub collection_id: Option<String>,
    pub machine_id: String,
    /// `None` for a project without an icon: the tile draws the Space's own look.
    pub icon_data_url: Option<String>,
}

/// A Space's `icon`, `logo` and `iconSource` as they are stored (gx-protocol `SpaceIconChoice`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceSavedIcon {
    pub icon: String,
    pub logo: Option<String>,
    pub icon_source: Option<String>,
}

/// A collection (a colored folder of projects).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollectionView {
    pub collection_id: String,
    /// `<section key>:<collection id>`, the key its UI state is stored under.
    pub storage_id: String,
    pub title: String,
    pub color: String,
    pub group_ids: Vec<String>,
    pub collapsed: bool,
    pub contains_active_session: bool,
    pub working_count: usize,
    pub attention_count: usize,
    pub background_work_count: usize,
    pub question_count: usize,
    /// Rows waiting for approval (the red dot); counted here only, not as questions or attention.
    pub approval_count: usize,
    pub awake_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderKind {
    Project,
    Collection,
}

/// One row of the top-level sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderItem {
    pub kind: OrderKind,
    pub id: String,
}

/// What the list says when it draws nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmptyState {
    pub loading: bool,
    /// This computer's Ghostex service is not answering yet; `copy` and `detail` say so and the
    /// button reads `action_label` (it retries now).
    pub error: bool,
    pub can_add_project: bool,
    pub copy: String,
    /// The line under `copy`, empty when there is none.
    pub detail: String,
    /// The retry button's label while `error` is set.
    pub action_label: String,
    /// The ticked tag filters that left the list empty: the button reads Clear filter and unticks
    /// them. Empty otherwise.
    pub clear_tag_filters: Vec<String>,
}

/// The row at the end of the Project sidebar while `sidebarHideProjectsWithoutSessions` has
/// projects to leave out: Show all projects, then the way back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowAllProjectsRow {
    /// Projects with no sessions, in the list this view draws.
    pub empty_projects: usize,
    /// They are on screen now.
    pub showing: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn badge(approval: u16, working: u16, total: u16) -> CoordinatorBadge {
        RowNesting {
            threads: ThreadTally {
                total,
                working,
                approval,
                needs_you: false,
                crew_working: working > 0,
            },
            ..RowNesting::default()
        }
        .coordinator_badge()
    }

    /// Red (approval) wins over orange (working), which wins over neutral idle; the number follows
    /// the tone.
    #[test]
    fn coordinator_badge_tone_priority() {
        assert_eq!(
            badge(2, 3, 6),
            CoordinatorBadge {
                count: 2,
                tone: CoordinatorBadgeTone::Approval
            }
        );
        assert_eq!(
            badge(0, 3, 6),
            CoordinatorBadge {
                count: 3,
                tone: CoordinatorBadgeTone::Working
            }
        );
        assert_eq!(
            badge(0, 0, 6),
            CoordinatorBadge {
                count: 6,
                tone: CoordinatorBadgeTone::Idle
            }
        );
    }

    /// An approval row is the red dot alone in a folded stack, counts as needing the user, and is
    /// never the grey background-work dot.
    #[test]
    fn approval_row_status() {
        let row = SessionRow {
            activity: "idle".to_string(),
            has_background_work: true,
            pending_question_count: 1,
            awaiting_approval: true,
            ..SessionRow::default()
        };
        assert_eq!(row.needs_you(), Some(NeedsYou::Approval));
        assert!(!row.shows_background_work());
        let mut status = FoldedStatus::default();
        status.add(&row);
        assert_eq!(
            status,
            FoldedStatus {
                approval: true,
                ..FoldedStatus::default()
            }
        );
    }

    #[test]
    fn open_question_card_uses_question_dot_without_async_questions() {
        let row = SessionRow {
            activity: "attention".to_string(),
            awaiting_answer: true,
            pending_question_count: 0,
            ..SessionRow::default()
        };
        assert_eq!(row.needs_you(), Some(NeedsYou::Question));
        let mut status = FoldedStatus::default();
        status.add(&row);
        assert!(status.question);
        assert!(!status.attention);
    }

    /// The Autopilot supervisor's row never draws or counts the orange working, blue attention or
    /// grey dots, keeps its pink and red ones, and other rows keep all of theirs.
    #[test]
    fn autopilot_supervisor_row_shows_only_red_and_pink_dots() {
        for activity in ["working", "attention"] {
            let mut row = SessionRow {
                activity: activity.to_string(),
                attention_needs_input: true,
                has_background_work: true,
                ..SessionRow::default()
            };
            row.mark_autopilot_supervisor(true);
            assert!(row.is_autopilot_supervisor);
            assert_eq!(row.tile_status(), None);
            assert_eq!(row.needs_you(), None);
            assert!(!row.shows_background_work());
            let mut status = FoldedStatus::default();
            status.add(&row);
            assert_eq!(status, FoldedStatus::default());
        }

        let mut asking = SessionRow {
            activity: "attention".to_string(),
            awaiting_answer: true,
            ..SessionRow::default()
        };
        asking.mark_autopilot_supervisor(true);
        assert_eq!(asking.tile_status(), Some(TileStatus::Question));
        assert_eq!(asking.needs_you(), Some(NeedsYou::Question));

        let mut blocked = SessionRow {
            activity: "working".to_string(),
            stuck: true,
            ..SessionRow::default()
        };
        blocked.mark_autopilot_supervisor(true);
        assert_eq!(blocked.tile_status(), Some(TileStatus::Failed));

        let mut approval = SessionRow {
            activity: "working".to_string(),
            awaiting_approval: true,
            ..SessionRow::default()
        };
        approval.mark_autopilot_supervisor(true);
        assert_eq!(approval.tile_status(), Some(TileStatus::Approval));

        let mut other = SessionRow {
            activity: "attention".to_string(),
            ..SessionRow::default()
        };
        other.mark_autopilot_supervisor(false);
        assert_eq!(other.activity, "attention");
        assert_eq!(other.tile_status(), Some(TileStatus::Attention));
    }
}
