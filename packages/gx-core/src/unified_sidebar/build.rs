//! The Unified sidebar list: every session of every machine, Space and project, in one list.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::sidebar_view::active_projects::{active_projects, ActiveFacts, ActiveGroup};
use crate::sidebar_view::ordering::session_is_snoozed;
use crate::sidebar_view::spaces::space_of_project;
use crate::sidebar_view::{
    GroupView, OpenedLast, RowNesting, SessionRow, SessionView, SidebarView, SpacesState, Stay,
    HOME_SPACE_ID, LOCAL_MACHINE_ID, OTHER_SPACE_ID,
};

use super::repo::{
    merge_repo_identities, origin_keys_of, repo_identity, resolve_repo_identity, RepoIdentity,
};
use super::spaces::UnifiedSpaceScope;

/// One machine's rows as the Unified sidebar reads them.
pub struct UnifiedMachineInput<'a> {
    pub machine: MachineId,
    /// The machine's name as its tab spells it.
    pub label: String,
    /// That machine's list with no Space, tag filter, collapse or hide applied
    /// (`indicators::neutral_indicator_inputs`), so every session is in it.
    pub view: &'a SidebarView,
    /// The machine's Spaces as this window sees them, when its Spaces are on.
    pub spaces: Option<SpacesState>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnifiedSettings {
    /// `unifiedWorkingSection`: working rows fold into the Working shelf.
    pub working_section: bool,
    /// `enableSessionParking`: parked rows sit in the Parked shelf.
    pub enable_session_parking: bool,
    /// `pinnedSessionOrder`: pinned cards in the dragged order, or by when they came back
    /// (CDXC:Sidebar 2026-11-07 DECISION in sidebar_view/inputs.rs).
    pub pinned_session_order: crate::sidebar_view::PinnedSessionOrder,
    /// `unifiedSessionOrder`: how the list, Moving and Parked shelves order their cards
    /// ([`unified_session_cmp`]).
    pub session_order: crate::sidebar_view::UnifiedSessionOrder,
    /// Show Hidden: the Space filter offers hidden Spaces too (CDXC:Spaces 2026-11-21 in
    /// sidebar_view/spaces.rs `Space::shown`).
    pub show_hidden: bool,
    pub show_short_session_ids: bool,
}

/// What the header's filter keeps. An empty set keeps everything of its kind; the kinds narrow
/// together (a row must pass every non-empty one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedFilter {
    /// [`RepoIdentity::key`]s.
    pub repos: BTreeSet<String>,
    /// Machine ids (`local` for this computer).
    pub machines: BTreeSet<String>,
    /// [`space_filter_key`]s.
    pub spaces: BTreeSet<String>,
    /// The session text search, the filter bar's text chip. It narrows with the rest but is no pick
    /// of the filter menu, and it is not kept across restarts.
    pub query: String,
}

impl UnifiedFilter {
    /// No pick of the filter menu is set; the text search is separate.
    pub fn is_empty(&self) -> bool {
        self.repos.is_empty() && self.machines.is_empty() && self.spaces.is_empty()
    }

    /// Nothing narrows the list at all.
    pub fn keeps_everything(&self) -> bool {
        self.is_empty() && self.query.trim().is_empty()
    }

    /// The picks that still name a choice. A restored filter can name a project that is hidden now
    /// or a machine that is away, which would leave an empty list with nothing ticked to clear; it
    /// stays saved, so it is back when they are.
    pub fn within(&self, options: &UnifiedFilterOptions) -> Self {
        let kept = |picks: &BTreeSet<String>, options: &[UnifiedFilterOption]| {
            picks
                .iter()
                .filter(|pick| options.iter().any(|option| option.key == **pick))
                .cloned()
                .collect()
        };
        Self {
            repos: kept(&self.repos, &options.repos),
            machines: kept(&self.machines, &options.machines),
            spaces: kept(&self.spaces, &options.spaces),
            query: self.query.clone(),
        }
    }

    pub(super) fn keeps(&self, row: &UnifiedRow) -> bool {
        self.keeps_repo(row)
            && self.keeps_machine(row)
            && self.keeps_space(row)
            && query_matches(&self.query, row)
    }

    pub(super) fn keeps_repo(&self, row: &UnifiedRow) -> bool {
        self.repos.is_empty() || self.repos.contains(&row.repo.key)
    }

    pub(super) fn keeps_machine(&self, row: &UnifiedRow) -> bool {
        self.machines.is_empty() || self.machines.contains(machine_key(&row.machine))
    }

    pub(super) fn keeps_space(&self, row: &UnifiedRow) -> bool {
        self.spaces.is_empty()
            || row
                .space_key
                .as_ref()
                .is_some_and(|key| self.spaces.contains(key))
    }
}

/// Each word must match the title, project, branch, machine or an enabled short ID.
///
/// CDXC:Sidebar 2026-10-31 DECISION:
/// User (Q854; where you type it moved with Q880, see native_sidebar/unified/filter_bar.rs): searching looks in the list itself: the title, the project and the branch, for a reporter with a hundred projects who could not find one in the filter menu. Each word has to match somewhere, in any order and any case, so "acme fix" finds the acme session whose title says fix. The machine's name counts too, so "studio" narrows to that computer. Searching runs after the filter menu's picks and over every shelf, so a snoozed session is findable.
fn query_matches(query: &str, row: &UnifiedRow) -> bool {
    let session = &row.session.row;
    let branch = session.menu_facts.branch.as_deref().unwrap_or_default();
    let machine = row.machine_label.as_deref().unwrap_or_default();
    let haystack = [
        session.display_title.as_str(),
        row.repo.label.as_str(),
        branch,
        machine,
    ]
    .join("\n")
    .to_lowercase();
    query.split_whitespace().all(|word| {
        haystack.contains(&word.to_lowercase())
            || (row.show_short_session_ids
                && session
                    .key
                    .as_ref()
                    .is_some_and(|key| key.matches_short_id_word(word)))
    })
}

/// Where a row sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnifiedShelf {
    /// Sessions nobody has sent a message to yet ([`is_unified_draft`]).
    Drafts,
    Pinned,
    Active,
    Working,
    Snoozed,
    Parked,
}

/// The status word a card shows in its top right corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnifiedStatus {
    Approval,
    Question,
    Failed,
    Working,
    /// The turn ended but a background shell or monitor the agent started still runs.
    Waiting,
    /// A finished turn the user has not looked at.
    Done,
}

impl UnifiedStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Approval => "Approval",
            Self::Question => "Question",
            Self::Failed => "Failed",
            Self::Working => "Working",
            Self::Waiting => "Waiting",
            Self::Done => "Done",
        }
    }
}

/// The status a Unified row shows and a folded header counts: [`unified_status`], but a worker's
/// only while it waits on the user alone, as its red dot (CDXC:Coordinators 2026-12-07 in
/// sidebar_view/view.rs `SessionRow::is_worker`). It holds for a worker drawn as its own card too
/// (its coordinator in another Space or filtered out). Unlike a Project sidebar worker row it draws
/// no yellow working dot: a card's status is also what its folded header's dot shows, and headers
/// don't count workers.
pub(crate) fn unified_row_status(row: &SessionRow) -> Option<UnifiedStatus> {
    if row.muted {
        return None;
    }
    if !row.is_worker() {
        return unified_status(row);
    }
    row.needs_user_only.then_some(if row.awaiting_approval {
        UnifiedStatus::Approval
    } else {
        UnifiedStatus::Failed
    })
}

/// The status a row shows, most urgent first, in the order the classic row's dots use.
pub fn unified_status(row: &SessionRow) -> Option<UnifiedStatus> {
    if row.muted {
        None
    } else if row.awaiting_approval {
        Some(UnifiedStatus::Approval)
    } else if row.has_question() {
        Some(UnifiedStatus::Question)
    } else if row.model_selection_failed || row.program_status_failed || row.stuck {
        Some(UnifiedStatus::Failed)
    } else if row.quota_wait_state.as_deref() == Some("waiting") {
        Some(UnifiedStatus::Waiting)
    } else if row.activity == "working" {
        Some(UnifiedStatus::Working)
    } else if row.activity == "attention" {
        Some(UnifiedStatus::Done)
    } else if row.has_background_work {
        Some(UnifiedStatus::Waiting)
    } else {
        None
    }
}

/// Whether a card says its session works outside git: it has no branch and its project's folder is
/// in no git work tree.
///
/// CDXC:Sidebar 2026-11-04 DECISION:
/// User: "for threads on madda folder which doesn't have github it just shows 2 rows (it shouldn't do this, should say something that indicates that it's without source control for that thread, with an icon there too to indicate this (no need for different color tho)". The card's third line reads "Untracked" for such a session (User, Q1239: "'No source control' is way too long man"). The project's git probe (`gitRemoteOriginUrl`, `gitRepositoryRootPath`) decides, not the session's own `gitStatus`: gxserver probes a session's branch only while it is live, so a sleeping session in a repository has none. A session with a branch never says it, so a live session in a project the probe has not reached yet (the first minutes after its gxserver starts) shows its branch rather than the claim.
pub fn no_source_control(group: &GroupView, session: &SessionView) -> bool {
    session.row.menu_facts.branch.is_none()
        && group
            .core
            .project_context
            .as_ref()
            .is_some_and(|project| !project.git_work_tree)
}

/// One drawn row: a card, or a thread under one (`threads`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedRow {
    /// The machine that runs the session.
    pub machine: MachineId,
    /// The machine whose list holds the drawn row: `machine`, except for a thread on another
    /// computer, drawn from the copy its coordinator's computer borrows (`is_borrowed_thread`).
    pub lane: MachineId,
    /// The machine's name, for a row of another machine; `None` for this computer.
    pub machine_label: Option<String>,
    /// The project group of the session on `machine`, which its menus, hover buttons and icon are
    /// built against (a borrowed thread's own computer's project, not its coordinator's).
    pub group: GroupView,
    pub session: SessionView,
    pub repo: RepoIdentity,
    /// [`space_filter_key`] of the Space that shows the row's project; `None` when its machine
    /// has Spaces off.
    pub space_key: Option<String>,
    pub shelf: UnifiedShelf,
    pub status: Option<UnifiedStatus>,
    /// When the session last came back to the user ([`came_back_ms`]).
    pub came_back_ms: i64,
    /// [`no_source_control`]: the card says its folder is not under git.
    pub no_source_control: bool,
    /// The threads nested under it (`tree.rs`), busy first; empty for every other row.
    pub threads: Vec<UnifiedRow>,
    /// On a thread: drawn while its coordinator is open (listed, its older threads shown, or on
    /// the way to a search match). Always set on a card.
    pub shown: bool,
    /// The row itself passes the filter and search.
    pub matched: bool,
    /// A reveal tests the same row again after lifting unrelated filter picks.
    pub show_short_session_ids: bool,
    /// A row under it, or itself, passes the filter and search.
    pub subtree_matched: bool,
    /// Set on a row with threads under it.
    pub crew: Option<super::tree::UnifiedCrew>,
    /// On a thread: its coordinator's banner answers its merged-PR offer
    /// (`RowNesting::cleanup_in_banner`).
    pub cleanup_in_banner: bool,
}

impl UnifiedRow {
    /// The threads drawn under it now, in order, each with its place in the tree as the Project
    /// sidebar lays it out (`lay_out_tree`); a row whose older threads wait behind their row is
    /// followed by [`UnifiedTreeLine::Older`].
    pub fn drawn_lines(&self) -> Vec<UnifiedTreeLine<'_>> {
        use crate::sidebar_view::{lay_out_tree, TreeChildren, TreeSpot, TreeStep};
        fn threads_of(row: &UnifiedRow) -> TreeChildren<&UnifiedRow> {
            let open = row.crew.as_ref().is_some_and(|crew| crew.open);
            let list: Vec<&UnifiedRow> = if open {
                row.threads.iter().filter(|child| child.shown).collect()
            } else {
                Vec::new()
            };
            TreeChildren {
                drawn: list.len(),
                list,
                open,
            }
        }
        let mut lines = Vec::new();
        lay_out_tree(
            self,
            TreeSpot::default(),
            &threads_of,
            &mut |step| match step {
                TreeStep::Row(row, spot) if !std::ptr::eq(row, self) => {
                    lines.push(UnifiedTreeLine::Thread {
                        row,
                        nesting: row.nesting_at(spot),
                    });
                }
                // The coordinator's end-of-threads line: its older-threads row.
                TreeStep::Done(row, spot)
                    if row.crew.as_ref().is_some_and(|crew| crew.older_row) =>
                {
                    lines.push(UnifiedTreeLine::Older {
                        coordinator: row,
                        nesting: row.nesting_at(spot),
                    });
                }
                _ => {}
            },
        );
        lines
    }

    /// The `RowNesting` a Project sidebar row in this place carries: its tree place and, for a row
    /// with threads, its crew.
    fn nesting_at(&self, spot: crate::sidebar_view::TreeSpot) -> RowNesting {
        let mut nesting = self
            .crew
            .as_ref()
            .map(super::tree::UnifiedCrew::nesting)
            .unwrap_or_default();
        nesting.depth = spot.depth;
        nesting.last_child = spot.depth > 0 && spot.last;
        nesting.passing_lines = spot.passing_lines;
        nesting.lines_below = spot.lines_below;
        nesting.cleanup_in_banner = self.cleanup_in_banner;
        nesting
    }

    /// The card's own `RowNesting` (a top-level row): what its fold control and crew count read.
    pub fn card_nesting(&self) -> RowNesting {
        self.nesting_at(crate::sidebar_view::TreeSpot::default())
    }

    /// The row and every row under it, depth first.
    pub fn rows_in_tree(&self) -> Vec<&UnifiedRow> {
        let mut out = Vec::new();
        super::tree::walk_tree(self, &mut out);
        out
    }
}

/// One line under a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnifiedTreeLine<'a> {
    /// A thread, with the `RowNesting` the Project sidebar's row draws its tree line and fold from.
    Thread {
        row: &'a UnifiedRow,
        nesting: RowNesting,
    },
    /// The "N older threads" (or "Hide older threads") row at the end of `coordinator`'s threads;
    /// `nesting` is the coordinator's own, whose `passing_lines_below` the row draws.
    Older {
        coordinator: &'a UnifiedRow,
        nesting: RowNesting,
    },
}

/// One choice of the filter menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedFilterOption {
    pub key: String,
    pub label: String,
    /// What the menu prints after the label: the machines a repository is on, or a Space's machine.
    pub detail: Option<String>,
    /// A repository's projects, one per machine and worktree, as sidebar group ids: what the
    /// row's Remove button takes out. Empty for a machine, a Space, and a user-made group with no
    /// project behind it.
    pub project_group_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedFilterOptions {
    pub repos: Vec<UnifiedFilterOption>,
    pub machines: Vec<UnifiedFilterOption>,
    pub spaces: Vec<UnifiedFilterOption>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedSidebarView {
    /// The order each unfolded coordinator's threads are drawn in, for the host to put in
    /// `UnifiedFolds::worker_order` so the next builds keep it.
    pub worker_order: crate::sidebar_view::WorkerOrder,
    pub drafts: Vec<UnifiedRow>,
    pub pinned: Vec<UnifiedRow>,
    pub active: Vec<UnifiedRow>,
    pub working: Vec<UnifiedRow>,
    pub snoozed: Vec<UnifiedRow>,
    pub parked: Vec<UnifiedRow>,
    pub options: UnifiedFilterOptions,
    /// The project group whose icon each repository's cards and chip draw, by repository key.
    pub repo_icons: BTreeMap<String, (MachineId, String)>,
    /// Rows before the filter, so an empty list can tell "nothing here" from "nothing left"; inside
    /// the active Space while one scopes the list.
    pub total: usize,
    /// When a nested thread stops being recent or a snoozed one wakes, so the list is built again
    /// then (`tree.rs`).
    pub deadline_ms: Option<i64>,
    /// The projects that are in Active projects only while the user swipes past in Ghostex Flow
    /// (`OpenedLast`), by repository key. Their cards are left out; grouped by project, each has its
    /// folded header.
    pub passing: BTreeSet<String>,
}

impl UnifiedSidebarView {
    pub fn is_empty(&self) -> bool {
        self.drafts.is_empty()
            && self.pinned.is_empty()
            && self.active.is_empty()
            && self.working.is_empty()
            && self.snoozed.is_empty()
            && self.parked.is_empty()
    }

    /// The labels of the repositories the filter keeps, for the empty-list sentence.
    pub fn filtered_repo_labels(&self, filter: &UnifiedFilter) -> Vec<String> {
        self.options
            .repos
            .iter()
            .filter(|option| filter.repos.contains(&option.key))
            .map(|option| option.label.clone())
            .collect()
    }
}

/// The filter key of a Space: Space ids are unique per machine only.
pub fn space_filter_key(machine: &MachineId, space_id: &str) -> String {
    format!("{}|{space_id}", machine_key(machine))
}

pub(super) fn machine_key(machine: &MachineId) -> &str {
    machine.remote_id().unwrap_or(LOCAL_MACHINE_ID)
}

/// When a session last came back to the user: started, a turn begun, or a turn ended.
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User (Q790): the Unified list is ordered by when a session last came back to you, so output while an agent works never moves a row. While the agent works that moment is the stint's start (`workingStartedAt`); once it stops it is the session's meaningful-activity clock, which gxserver last advanced when the turn ended or asked for the user (server/src/session_status/model.rs). Either way the creation time is the floor.
pub fn came_back_ms(row: &SessionRow) -> i64 {
    let created = row.timing.created_ms.unwrap_or(0);
    let moment = if row.activity == "working" {
        row.timing
            .working_started_ms
            .or(row.timing.last_interaction_ms)
    } else {
        row.timing.last_interaction_ms
    };
    created.max(moment.unwrap_or(0))
}

/// Whether a row is a draft card: a session nobody has sent a message to yet (gxserver's
/// `draftStatus`, the pencil on its row), whether or not its chat box holds text.
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User: "when a session is like this one in the unified sidebar then it should be placed in a new area at the top of the sidebar called "Drafts"", pointing at an empty pencil card ("Claude Session"; a draft holding text is retitled from that text, so that card had none). Every never-sent session is a draft card, typed into or not, as in the Project sidebar's Drafts section since CDXC:Drafts 2026-11-02 (sidebar_view/ordering.rs). The Drafts shelf sits at the very top, above Pinned, open, newest first, and is left out when empty. A pinned, snoozed or parked draft stays in its own place, as in the Project sidebar. The first message sent clears the marker and the session joins the list by the usual order; typing alone never moves a card.
pub fn is_unified_draft(row: &SessionRow) -> bool {
    row.is_draft
}

/// The shelf of a row.
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User (Q791, Q792): working sessions fold into a Working shelf at the bottom only while Group working sessions is on, and parking stays manual: the Parked shelf is the classic Parked section, so it follows Enable session parking. Updated 2026-11-14: the Parked shelf stays below the status groups while Group sessions by tags is on (status_groups.rs).
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User: "i often see the sidebar scroll by itself when i activate another session", asking that the cards under the pointer never jump. Which session is open no longer decides a shelf: the Project sidebar keeps the open working session in Sessions, but here that pulled the newly opened card out of the Working shelf and dropped the previously open one into it, reshuffling the list on every activation. A working card stays in the Working shelf while it is open. This supersedes the open-session exception of the Q791 note above.
///
/// CDXC:Sidebar 2026-10-30 DECISION:
/// User: the Unified sidebar gets its own "Working section" switch in Settings › Sessions › Sidebar, shown while it is selected and on by default, instead of following Group working sessions: "Fold sessions whose agent is working or still running something in the background into a Working section at the bottom of the list. They return to the top of the list when they need you." A session is on the shelf while its status is Working, or Waiting (its turn ended but a shell or monitor it started still runs); the moment it asks a question, needs an approval, fails or finishes, that status outranks Working (`unified_status`) and it leaves the shelf for the list, which orders it by that return. This supersedes Q791's link to Group working sessions. Updated 2026-11-14, User: while Group sessions by tags is on there is no Moving section; its sessions stand in the Working group, its Sort & Filter row is not offered, and this switch keeps its stored value in Settings and works as before once grouping is off. The list is built then with `working_section` off (status_groups.rs `unified_grouping_settings`).
pub fn unified_shelf(
    row: &SessionView,
    settings: UnifiedSettings,
    draft: bool,
    now_ms: u64,
) -> UnifiedShelf {
    let session = &row.row;
    if session_is_snoozed(session.timing.snoozed_until_ms, now_ms) {
        UnifiedShelf::Snoozed
    } else if settings.enable_session_parking && session.is_parked {
        UnifiedShelf::Parked
    } else if session.is_pinned {
        UnifiedShelf::Pinned
    } else if draft {
        UnifiedShelf::Drafts
    } else if settings.working_section
        && matches!(
            unified_status(session),
            Some(UnifiedStatus::Working | UnifiedStatus::Waiting)
        )
    {
        UnifiedShelf::Working
    } else {
        UnifiedShelf::Active
    }
}

/// The Space that shows a group's project on its machine: Home, the first Space in order that
/// claims it, else Other.
pub(crate) fn space_of_group(state: &SpacesState, group: &GroupView) -> String {
    space_of_project(state, group.space_project.as_ref())
}

/// The Space that shows `project_id` in `view`, its machine's list ([`space_of_group`]); `None`
/// when no group of that list is the project.
pub fn unified_space_of_project(
    view: &SidebarView,
    spaces: &SpacesState,
    project_id: &str,
) -> Option<String> {
    view.groups
        .iter()
        .find(|group| {
            group
                .space_project
                .as_ref()
                .map(|project| project.project_id.as_str())
                .or_else(|| {
                    group
                        .core
                        .project_context
                        .as_ref()
                        .map(|context| context.project_id.as_str())
                })
                == Some(project_id)
        })
        .map(|group| space_of_group(spaces, group))
}

/// Every group's repository, a user-made session group taking its project's.
fn repos_of(view: &SidebarView) -> BTreeMap<String, RepoIdentity> {
    let mut by_project: BTreeMap<String, RepoIdentity> = BTreeMap::new();
    for group in &view.groups {
        let Some(context) = &group.core.project_context else {
            continue;
        };
        let mut identity = repo_identity(
            context.git_remote_origin_url.as_deref(),
            &context.path,
            context
                .worktree
                .as_ref()
                .map(|worktree| worktree.parent_project_path.as_str()),
            &group.core.title,
        );
        // A bot's folder is named by the bot's id.
        if let Some(bot) = &context.gbot {
            identity.label.clone_from(&bot.name);
        }
        by_project.insert(context.project_id.clone(), identity);
    }
    by_project
}

/// Every machine's project repositories, merged across the machines (`merge_repo_identities`),
/// in the order of `views`.
fn merged_repos_of(views: &[&SidebarView]) -> Vec<BTreeMap<String, RepoIdentity>> {
    let raw: Vec<BTreeMap<String, RepoIdentity>> =
        views.iter().map(|view| repos_of(view)).collect();
    let merged = merge_repo_identities(raw.iter().flat_map(|repos| repos.values()));
    raw.into_iter()
        .map(|repos| {
            let origin_keys_here = origin_keys_of(repos.values(), &merged);
            repos
                .into_iter()
                .map(|(project_id, identity)| {
                    let resolved = resolve_repo_identity(&identity, &merged, &origin_keys_here);
                    (project_id, resolved)
                })
                .collect()
        })
        .collect()
}

/// The repository of a project, as the list groups it across `views`, for setting the filter to
/// it from elsewhere (a Quick Access project pick).
pub fn repo_of_project(views: &[&SidebarView], project_id: &str) -> Option<RepoIdentity> {
    merged_repos_of(views)
        .into_iter()
        .find_map(|mut repos| repos.remove(project_id))
}

/// A repository while the filter's options are gathered, across every machine.
#[derive(Default)]
struct RepoOption {
    label: String,
    machine_labels: BTreeSet<String>,
    project_group_ids: BTreeSet<String>,
}

/// Builds the list.
pub fn build_unified_sidebar(
    machines: &[UnifiedMachineInput<'_>],
    settings: UnifiedSettings,
    filter: &UnifiedFilter,
    now_ms: u64,
) -> UnifiedSidebarView {
    build_unified_sidebar_scoped(machines, settings, filter, None, now_ms)
}

/// [`build_unified_sidebar_scoped`] with every coordinator folded and no older threads listed.
pub fn build_unified_sidebar_scoped(
    machines: &[UnifiedMachineInput<'_>],
    settings: UnifiedSettings,
    filter: &UnifiedFilter,
    scope: Option<&UnifiedSpaceScope>,
    now_ms: u64,
) -> UnifiedSidebarView {
    build_unified_sidebar_folded(
        machines,
        settings,
        filter,
        scope,
        &super::tree::UnifiedFolds::default(),
        now_ms,
    )
}

/// [`build_unified_sidebar`] with the list scoped to the active Space (`unified_space_scope`).
///
/// CDXC:Spaces 2026-11-05 DECISION:
/// The active Space scopes the list and the header's filter narrows inside it. Only the scope's machine is scoped: its projects outside the Space leave the list, the filter's Projects and Remove, the shelves, Drafts and the total, as if that machine had only the Space's projects, so an empty Space says so instead of "nothing matches". That machine's Spaces leave the filter menu, because the Space row above the list is how one is picked now and a second Space pick could only empty the list; a saved pick of one stays saved and narrows again once Spaces is off. Other machines are not scoped: their Spaces are theirs, no row on screen shows which one they are on, and hiding their sessions would leave the Unified sidebar no way to reach them, so they stay in every Space with their machine's name on the card, and their Spaces stay in the filter menu to narrow them. That is a list of one computer only: in the one list (the sidebar's own, CDXC:RemoteMachines 2027-01-02 in sidebar_view/merged.rs) the Spaces are shared by every machine (`settings_sync`), so every machine's cards are scoped by the one active Space, and no machine's Spaces stay in the filter menu. Drafts are scoped like any card: a draft is a session of a project, and it shows in its project's Space.
///
/// `folds` are the coordinators the user unfolded and whose older threads they listed.
pub fn build_unified_sidebar_folded(
    machines: &[UnifiedMachineInput<'_>],
    settings: UnifiedSettings,
    filter: &UnifiedFilter,
    scope: Option<&UnifiedSpaceScope>,
    folds: &super::tree::UnifiedFolds,
    now_ms: u64,
) -> UnifiedSidebarView {
    let mut rows: Vec<UnifiedRow> = Vec::new();
    let mut repo_machines: BTreeMap<String, RepoOption> = BTreeMap::new();
    let mut options = UnifiedFilterOptions::default();
    let views: Vec<&SidebarView> = machines.iter().map(|machine| machine.view).collect();
    let mut merged_repos = merged_repos_of(&views).into_iter();
    // A thread on another computer is drawn from the copy its coordinator's computer borrows
    // (CDXC:Sidebar 2026-11-09 in tree.rs); its own computer's copy only lends it its project.
    let borrowed: HashSet<SessionKey> = machines
        .iter()
        .flat_map(|machine| machine.view.groups.iter())
        .flat_map(|group| group.core.sessions.iter())
        .filter(|session| session.row.is_borrowed_thread() && !session.row.is_browser)
        .filter_map(|session| session.row.key.clone())
        .collect();
    let mut borrowed_rows: Vec<(MachineId, SessionView)> = Vec::new();
    let mut passing: BTreeSet<String> = BTreeSet::new();
    let mut own_copies: HashMap<SessionKey, usize> = HashMap::new();
    // Those of a project that is not active, which go again unless their coordinator is listed.
    let mut lent: HashSet<usize> = HashSet::new();
    let mut repo_icons = super::repo_icon::RepoIcons::default();
    let active_facts = scope
        .filter(|scope| scope.is_active_projects())
        .map(|_| ActiveFacts::of_all(views.iter().map(|view| view.active_facts.as_ref())))
        .unwrap_or_default();
    for machine in machines {
        options.machines.push(UnifiedFilterOption {
            key: machine_key(&machine.machine).to_string(),
            label: machine.label.clone(),
            detail: None,
            ..UnifiedFilterOption::default()
        });
        // Active projects scopes every machine, Spaces or none (CDXC:Spaces 2026-11-12 in
        // sidebar_view/active_projects.rs).
        let scoped = scope.filter(|scope| {
            scope.is_active_projects()
                || ((scope.every_machine || scope.machine == machine.machine)
                    && machine.spaces.is_some())
        });
        let active_owners = scoped.filter(|scope| scope.is_active_projects()).map(|_| {
            active_project_groups(machine.view, &active_facts, &folds.opened_last, now_ms)
        });
        // A thread whose own project is not active still nests under its coordinator's card.
        let led_here = |key: &SessionKey| {
            borrowed.contains(key)
                || active_owners.as_ref().is_some_and(|(owners, led_from)| {
                    led_from
                        .get(key)
                        .is_some_and(|leader| owners.get(leader) == Some(&Stay::Yes))
                })
        };
        if let Some(spaces) = machine.spaces.as_ref().filter(|_| scoped.is_none()) {
            let remote = (!machine.machine.is_local()).then(|| machine.label.clone());
            for space in spaces
                .ordered()
                .into_iter()
                .filter(|space| space.shown(settings.show_hidden))
            {
                options.spaces.push(UnifiedFilterOption {
                    key: space_filter_key(&machine.machine, &space.space_id),
                    label: space.name.clone(),
                    detail: remote.clone(),
                    ..UnifiedFilterOption::default()
                });
            }
            options.spaces.push(UnifiedFilterOption {
                key: space_filter_key(&machine.machine, OTHER_SPACE_ID),
                label: "Other".to_string(),
                detail: remote,
                ..UnifiedFilterOption::default()
            });
        }
        let repos = merged_repos.next().unwrap_or_default();
        repo_icons.add(&machine.machine, machine.view, &repos);
        let machine_label = (!machine.machine.is_local()).then(|| machine.label.clone());
        for group in &machine.view.groups {
            // A hidden collection's projects are still in `groups`; a hidden project is not.
            if machine
                .view
                .hidden_collection_group_ids
                .contains(&group.core.group_id)
            {
                continue;
            }
            let space_id = machine
                .spaces
                .as_ref()
                .map(|spaces| space_of_group(spaces, group));
            let mut only_header = false;
            let mut only_threads = false;
            if let Some((owners, _)) = &active_owners {
                let owner = crate::sidebar_view::owner_project_group_id(&group.core.group_id)
                    .unwrap_or_else(|| group.core.group_id.clone());
                match owners.get(&owner) {
                    None => only_threads = true,
                    Some(stay) => only_header = *stay == Stay::Passing,
                }
            } else if let Some(scope) = scoped {
                // Another machine's copy of a shared Space is the same Space by id, else by name
                // before the shared pass has given it the same id (`project_docs::shared`).
                let same_space = |space_id: &str| {
                    space_id == scope.space_id
                        || (scope.every_machine
                            && scope.space_id != OTHER_SPACE_ID
                            && scope.space_id != HOME_SPACE_ID
                            && machine.spaces.as_ref().is_some_and(|spaces| {
                                spaces.spaces.get(space_id).is_some_and(|space| {
                                    space.name.trim().eq_ignore_ascii_case(scope.label.trim())
                                })
                            }))
                };
                if !space_id.as_deref().is_some_and(same_space) {
                    continue;
                }
            }
            let led = |session: &SessionView| {
                !session.row.is_borrowed_thread() && session.row.key.as_ref().is_some_and(led_here)
            };
            if only_threads && !group.core.sessions.iter().any(led) {
                continue;
            }
            let project_id = group
                .space_project
                .as_ref()
                .map(|project| project.project_id.as_str())
                .or_else(|| {
                    group
                        .core
                        .project_context
                        .as_ref()
                        .map(|context| context.project_id.as_str())
                });
            let repo = project_id
                .and_then(|project_id| repos.get(project_id).cloned())
                .unwrap_or_else(|| repo_identity(None, "", None, &group.core.title));
            let entry = repo_machines
                .entry(repo.key.clone())
                .or_insert_with(|| RepoOption {
                    label: repo.label.clone(),
                    ..RepoOption::default()
                });
            entry.machine_labels.insert(machine.label.clone());
            if let Some(project_id) = project_id.filter(|_| !only_threads) {
                entry.project_group_ids.insert(
                    ProjectKey {
                        machine: machine.machine.clone(),
                        project_id: project_id.to_string(),
                    }
                    .to_sidebar_group_id(),
                );
            }
            if only_header {
                passing.insert(repo.key.clone());
                continue;
            }
            let space_key = space_id
                .as_ref()
                .map(|space_id| space_filter_key(&machine.machine, space_id));
            for session in &group.core.sessions {
                let Some(key) = session.row.key.as_ref() else {
                    continue;
                };
                if session.row.is_browser {
                    continue;
                }
                if only_threads && !led(session) {
                    continue;
                }
                if session.row.is_borrowed_thread() {
                    borrowed_rows.push((machine.machine.clone(), session.clone()));
                    continue;
                }
                if borrowed.contains(key) {
                    own_copies.insert(key.clone(), rows.len());
                    if only_threads {
                        lent.insert(rows.len());
                    }
                }
                rows.push(UnifiedRow {
                    machine: machine.machine.clone(),
                    lane: machine.machine.clone(),
                    machine_label: machine_label.clone(),
                    group: group.clone(),
                    session: session.clone(),
                    repo: repo.clone(),
                    space_key: space_key.clone(),
                    shelf: unified_shelf(session, settings, is_unified_draft(&session.row), now_ms),
                    status: unified_row_status(&session.row),
                    came_back_ms: came_back_ms(&session.row),
                    no_source_control: no_source_control(group, session),
                    threads: Vec::new(),
                    shown: true,
                    matched: false,
                    show_short_session_ids: settings.show_short_session_ids,
                    subtree_matched: false,
                    crew: None,
                    cleanup_in_banner: false,
                });
            }
        }
    }
    // Each borrowed thread takes its own computer's row's place, with that row's project, Space
    // and branch; one whose own row is out of the list (another Space, hidden) is not drawn.
    for (lane, session) in borrowed_rows {
        let Some(index) = session
            .row
            .key
            .as_ref()
            .and_then(|key| own_copies.get(key).copied())
        else {
            continue;
        };
        lent.remove(&index);
        let own = &mut rows[index];
        own.lane = lane;
        own.shelf = unified_shelf(&session, settings, is_unified_draft(&session.row), now_ms);
        own.status = unified_row_status(&session.row);
        own.came_back_ms = came_back_ms(&session.row);
        // The group stays its own computer's project (its icon, its worktree): only the drawn row
        // comes from the coordinator's lane.
        own.session = session;
    }
    if !lent.is_empty() {
        let mut index = 0;
        rows.retain(|_| {
            index += 1;
            !lent.contains(&(index - 1))
        });
    }
    options.repos = repo_machines
        .into_iter()
        .map(|(key, repo)| UnifiedFilterOption {
            key,
            label: repo.label,
            detail: (repo.machine_labels.len() > 1).then(|| {
                repo.machine_labels
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(", ")
            }),
            project_group_ids: repo.project_group_ids.into_iter().collect(),
        })
        .collect();
    options
        .repos
        .sort_by(|left, right| left.label.to_lowercase().cmp(&right.label.to_lowercase()));
    // Two different repositories with the same name (a fork, another owner's, a folder with no
    // remote) say which is which.
    let names: Vec<String> = options
        .repos
        .iter()
        .map(|option| option.label.to_lowercase())
        .collect();
    for (index, option) in options.repos.iter_mut().enumerate() {
        let shared = names
            .iter()
            .enumerate()
            .any(|(other, name)| other != index && *name == names[index]);
        if !shared {
            continue;
        }
        let which = repo_disambiguator(&option.key);
        option.detail = Some(match option.detail.take() {
            Some(machines) => format!("{which} · {machines}"),
            None => which,
        });
    }

    // One repository reads the same on every machine: the label this computer spells it with,
    // else the first machine's.
    for row in &mut rows {
        if let Some(option) = options
            .repos
            .iter()
            .find(|option| option.key == row.repo.key)
        {
            row.repo.label.clone_from(&option.label);
        }
    }
    let rows = super::tree::nest_unified_rows(rows, folds, filter, settings, now_ms);
    let total = rows.len();
    let mut view = UnifiedSidebarView {
        worker_order: super::tree::orders_of(&rows),
        passing,
        options,
        repo_icons: repo_icons.picked(),
        total,
        deadline_ms: (views.iter().filter_map(|view| view.rows_wait_until_ms))
            .map(|at| at as i64)
            .chain(super::tree::tree_deadline_ms(&rows, now_ms))
            .min(),
        ..Default::default()
    };
    for row in rows.into_iter().filter(|row| row.subtree_matched) {
        match row.shelf {
            UnifiedShelf::Drafts => view.drafts.push(row),
            UnifiedShelf::Pinned => view.pinned.push(row),
            UnifiedShelf::Active => view.active.push(row),
            UnifiedShelf::Working => view.working.push(row),
            UnifiedShelf::Snoozed => view.snoozed.push(row),
            UnifiedShelf::Parked => view.parked.push(row),
        }
    }
    let by_came_back = |left: &UnifiedRow, right: &UnifiedRow| {
        right
            .came_back_ms
            .cmp(&left.came_back_ms)
            .then_with(|| tie_break(left, right))
    };
    // The newest draft first.
    view.drafts.sort_by(|left, right| {
        let created = |row: &UnifiedRow| row.session.row.timing.created_ms.unwrap_or(0);
        created(right)
            .cmp(&created(left))
            .then_with(|| tie_break(left, right))
    });
    /*
    CDXC:Sidebar 2026-11-06 DECISION:
    User: "these sessions are pinned in the unified sidebar, please allow me to drag to rearrange them". Pinned cards follow the order the Project sidebar keeps for Pinned, gxserver's `sidebarOrder`, instead of when they came back, so dragging a pinned card (native_sidebar/unified/pinned_drag.rs) moves it for good, and one order serves both views: within a project the Unified cards and the Project sidebar's Pinned rows read the same. A drop numbers every pinned card of the dragged-in list 1000, 2000, ... on its own machine through the pin call, so cards of different projects and computers interleave as dropped. A card with no saved order sorts after the numbered ones, by when it came back.
    */
    // Most recently updated (CDXC:Sidebar 2026-11-07 DECISION in sidebar_view/inputs.rs) orders
    // them as the rest of the list is ordered.
    match settings.pinned_session_order {
        crate::sidebar_view::PinnedSessionOrder::Manual => view.pinned.sort_by(|left, right| {
            let order = |row: &UnifiedRow| row.session.row.sidebar_order.unwrap_or(i64::MAX);
            order(left)
                .cmp(&order(right))
                .then_with(|| by_came_back(left, right))
        }),
        crate::sidebar_view::PinnedSessionOrder::Recent => view.pinned.sort_by(by_came_back),
    }
    let order = settings.session_order;
    view.active
        .sort_by(|left, right| unified_session_cmp(order, left, right, by_came_back));
    // The Working shelf lists the session you last sent work to first.
    view.working.sort_by(|left, right| {
        unified_session_cmp(order, left, right, |left, right| {
            let started = |row: &UnifiedRow| row.session.row.timing.working_started_ms.unwrap_or(0);
            started(right)
                .cmp(&started(left))
                .then_with(|| tie_break(left, right))
        })
    });
    // The soonest to wake first.
    view.snoozed.sort_by(|left, right| {
        let wake = |row: &UnifiedRow| row.session.row.timing.snoozed_until_ms.unwrap_or(i64::MAX);
        wake(left)
            .cmp(&wake(right))
            .then_with(|| tie_break(left, right))
    });
    // Parked rows read latest active first, as everywhere else (CDXC:Sessions 2026-09-12 in
    // sidebar_view/ordering.rs).
    view.parked.sort_by(|left, right| {
        unified_session_cmp(order, left, right, |left, right| {
            let active = |row: &UnifiedRow| row.session.row.timing.last_interaction_ms.unwrap_or(0);
            active(right)
                .cmp(&active(left))
                .then_with(|| tie_break(left, right))
        })
    });
    view
}

/// How two cards of the list, the Moving shelf or the Parked shelf compare: by the shelf's own
/// clock (`recent`) under Recent, else by the picked order. Ties fall to [`stable_identity_cmp`],
/// and text compares by Unicode code point (Rust's `str` order), so the phone's port
/// (`unifiedSessionCompare` in apps/mobile/app/src/contract/unified/build.ts) gives the same order.
///
/// CDXC:Sidebar 2026-11-17 DECISION:
/// Sebastian: the Unified sidebar keeps moving sessions around because it sorts by last updated, and he hates it. Settings › Sidebar gets Session order (`unifiedSessionOrder`): Recent activity, the default and Q790's order (`came_back_ms`), Alphabetical (the title A to Z, then the project, then the id) and Created (newest first). It orders the list, the Moving and Parked shelves and the cards inside each project group; Pinned keeps Pinned order, Drafts stay newest first and Snoozed soonest to wake. Under Alphabetical and Created a card never moves on a send, a turn that ends, asks or fails, or a thread that needs you (the coordinator lift only raises `came_back_ms`, which they ignore); a rename may move it once. The Moving section stays its own switch and still moves working cards to its shelf and back.
pub fn unified_session_cmp(
    order: crate::sidebar_view::UnifiedSessionOrder,
    left: &UnifiedRow,
    right: &UnifiedRow,
    recent: impl Fn(&UnifiedRow, &UnifiedRow) -> std::cmp::Ordering,
) -> std::cmp::Ordering {
    use crate::sidebar_view::UnifiedSessionOrder;
    match order {
        UnifiedSessionOrder::Recent => recent(left, right),
        UnifiedSessionOrder::Alphabetical => {
            let title = |row: &UnifiedRow| row.session.row.display_title.to_lowercase();
            title(left)
                .cmp(&title(right))
                .then_with(|| {
                    left.repo
                        .label
                        .to_lowercase()
                        .cmp(&right.repo.label.to_lowercase())
                })
                .then_with(|| stable_identity_cmp(left, right))
        }
        UnifiedSessionOrder::Created => {
            let created = |row: &UnifiedRow| row.session.row.timing.created_ms.unwrap_or(0);
            created(right)
                .cmp(&created(left))
                .then_with(|| stable_identity_cmp(left, right))
        }
    }
}

/// The tie-break of the stable orders: the project id, then the session id, which every client
/// reads the same (the routed `sidebar_session_id` is `combined-session:…` here but the bare id or
/// `machine:project:session` on the phone, and this computer is `local` here but its own id there).
/// Only two computers holding the same project and session id fall through to the routed id.
fn stable_identity_cmp(left: &UnifiedRow, right: &UnifiedRow) -> std::cmp::Ordering {
    let identity = |row: &UnifiedRow| {
        row.session
            .row
            .key
            .as_ref()
            .map(|key| (key.project_id.clone(), key.session_id.clone()))
            .unwrap_or_default()
    };
    identity(left)
        .cmp(&identity(right))
        .then_with(|| tie_break(left, right))
}

/// `owner/repo` for a repository with a remote, `no remote` for a folder.
pub(super) fn repo_disambiguator(key: &str) -> String {
    if key.starts_with("dir:") {
        return "no remote".to_string();
    }
    let parts: Vec<&str> = key.split('/').collect();
    match parts.as_slice() {
        [.., owner, repo] => format!("{owner}/{repo}"),
        _ => key.to_string(),
    }
}

fn tie_break(left: &UnifiedRow, right: &UnifiedRow) -> std::cmp::Ordering {
    left.session
        .row
        .sidebar_session_id
        .cmp(&right.session.row.sidebar_session_id)
}

/// The project groups of `view` that are active now (sidebar_view/active_projects.rs), a project
/// with one of its session groups, with what the user opened last (`OpenedLast`); and the threads
/// listed in another project than their coordinator's, each with the coordinator's group.
fn active_project_groups(
    view: &SidebarView,
    facts: &ActiveFacts,
    opened: &OpenedLast,
    now_ms: u64,
) -> (HashMap<String, Stay>, HashMap<SessionKey, String>) {
    let mut owners = HashMap::new();
    let mut groups = Vec::new();
    for group in &view.groups {
        let sessions = &group.core.sessions;
        let owner = crate::sidebar_view::owner_project_group_id(&group.core.group_id)
            .unwrap_or_else(|| group.core.group_id.clone());
        let focused = sessions.iter().any(|session| session.is_focused);
        let here = opened.here(focused, group.core.is_active);
        let stay = opened.stay(&owner, sessions, here);
        if stay != Stay::No {
            let known = owners.entry(owner.clone()).or_insert(stay);
            if stay == Stay::Yes {
                *known = stay;
            }
        }
        groups.push(ActiveGroup {
            owner,
            rows: sessions.iter().map(|it| it.row.as_ref()).collect(),
            gbot: (group.core.project_context.as_ref()).and_then(|project| project.gbot.as_ref()),
        });
    }
    let group_of = |project: &ProjectKey| project.to_sidebar_group_id();
    let found = active_projects(&groups, facts, &group_of, now_ms);
    owners.extend(found.until.into_keys().map(|owner| (owner, Stay::Yes)));
    (owners, found.led_from)
}
