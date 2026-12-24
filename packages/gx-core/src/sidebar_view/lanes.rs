//! Ghostex Flow's lanes as groups of the one sidebar list: the rows of a lane go through the same
//! order, tag filter, coordinator trees and headings as a project's (`groups.rs`), and what draws,
//! drags, selects and folds a project's rows does it for a lane's.
//!
//! CDXC:Islands 2026-12-24 DECISION:
//! User, of the list Flow had of its own: "why we doing a separate sidebar in this case? they both look 99% alike i don't see the point to copy features 1 by 1 like this can't we reuse the classic sidebar just improve on it (most imnprovements useful for both cases I guess) just have conditoinatlis for when to show certain ghostex flow or classic layout stuff". So a lane has no rows, headings or order of its own: what differs is in this file, in `LaneView` and where the renderer asks for it.
//!
//! The lanes are a second list beside the projects', because the rest of the app looks projects up
//! in that one ([`SidebarViewModel::view`]) whichever layout the window shows.
//!
//! SEE-ALSO: packages/gx-core/src/flow_lanes/groups.rs (which lanes and chats), apps/desktop/src/app/gx_store/flow_sidebar.rs (the host).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::groups::{build_group, FocusKey, GroupBuild, GroupKind, GroupPlan, RowRef};
use super::inputs::{SectionId, SidebarInputs};
use super::model::{group_key, CachedGroup, SidebarViewModel};
use super::ordering::is_snoozed;
use super::threads::{coordinator_titles, tally_threads};
use super::view::{
    FoldedStatus, GroupView, LanePage, LaneView, OrderItem, OrderKind, SessionRow, SessionView,
    SidebarView,
};

/// The lanes to list, from top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneGroups {
    pub groups: Vec<LaneGroup>,
    /// The group the user is in, and the row (a sidebar session id), when they are in a chat.
    pub active_group: Option<String>,
    pub focused: Option<String>,
    /// What a scroll position belongs to.
    pub scroll_scope: String,
}

/// One lane, or the chats without one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneGroup {
    /// Also what its folds are kept under.
    pub group_id: String,
    pub title: String,
    /// Its chats and their threads in the order the projects' list has them, the lead among them.
    pub rows: Vec<Arc<SessionRow>>,
    pub plan: LanePlan,
    pub open: bool,
}

/// What a lane's layout needs beyond its rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LanePlan {
    /// The chat its header stands for (a sidebar session id).
    pub lead: Option<String>,
    /// For the chats without a lane: the ones listed under Recent chats. The others are More chats.
    pub recent: Option<BTreeSet<String>>,
    /// Web pages without a lane, which come after the chats.
    pub pages: Vec<LanePage>,
    /// The user hid it, and it is listed because Show Hidden is on.
    pub hidden: bool,
    /// What its header stands for is on a computer that is not connected.
    pub out_of_reach: bool,
    /// The name of the lane it can be put in with Join (`flow_lanes/open_project.rs`).
    pub joins: Option<String>,
    /// Ghostex AI, with a row for each computer.
    pub home: bool,
    /// A chat on a line of its own among Ghostex Classic's projects (`placed_chats.rs`).
    pub among_projects: bool,
}

/// The lanes as they were built last.
#[derive(Default)]
pub(super) struct LaneList {
    inputs: SidebarInputs,
    lanes: LaneGroups,
    groups: BTreeMap<String, CachedGroup>,
    view: SidebarView,
    deadline_ms: Option<u64>,
}

impl SidebarViewModel {
    /// Lists `lanes` beside the projects, or lets them go. Returns whether that list changed.
    pub fn update_lanes(
        &mut self,
        lanes: Option<LaneGroups>,
        inputs: &SidebarInputs,
        now_ms: u64,
    ) -> bool {
        let Some(lanes) = lanes else {
            return self.lanes.take().is_some();
        };
        let mut previous = self.lanes.take();
        if let Some(known) = previous.take_if(|known| {
            known.lanes == lanes
                && known.inputs == *inputs
                && known.deadline_ms.is_none_or(|deadline| now_ms < deadline)
        }) {
            self.lanes = Some(known);
            return false;
        }
        let list = LaneList::build(previous.as_mut(), lanes, inputs, now_ms);
        let changed = previous.is_none_or(|previous| previous.view != list.view);
        self.lanes = Some(list);
        changed
    }

    /// The lanes, while the window lists them.
    pub fn lanes_view(&self) -> Option<&SidebarView> {
        Some(&self.lanes.as_ref()?.view)
    }

    /// The list on screen: the lanes while the window lists them and no list of the rail has their
    /// place, the projects otherwise. What looks up a project reads [`Self::view`].
    pub fn drawn_view(&self) -> &SidebarView {
        let projects = self.view();
        let rails = projects.bots_mode || projects.gbots_mode || projects.autopilot_mode;
        let lanes = self.lanes_view().filter(|_| !rails);
        lanes.unwrap_or(projects)
    }

    /// A group of either list; a lane and a project never have the same id.
    pub fn drawn_group(&self, group_id: &str) -> Option<&GroupView> {
        let lane = self.lanes_view().and_then(|lanes| lanes.group(group_id));
        lane.or_else(|| self.view().group(group_id))
    }

    /// The lanes and what they were built from.
    pub(super) fn listed_lanes(&self) -> Option<(&SidebarView, &SidebarInputs)> {
        let list = self.lanes.as_ref()?;
        Some((&list.view, &list.inputs))
    }

    /// Whether a lane has this row, drawn or not.
    pub fn lists_in_a_lane(&self, sidebar_session_id: &str) -> bool {
        let lanes = self.lanes.iter().flat_map(|list| &list.lanes.groups);
        let mut rows = lanes.flat_map(|lane| &lane.rows);
        rows.any(|row| row.sidebar_session_id == sidebar_session_id)
    }

    /// When the lanes change with the clock alone.
    pub fn lanes_deadline_ms(&self) -> Option<u64> {
        self.lanes.as_ref()?.deadline_ms
    }

    pub(super) fn cached_lane(&self, group_id: &str) -> Option<(&GroupBuild, &SidebarInputs)> {
        let list = self.lanes.as_ref()?;
        Some((&list.groups.get(group_id)?.build, &list.inputs))
    }

    pub(super) fn cached_lanes(&self) -> impl Iterator<Item = &GroupBuild> {
        self.lanes
            .iter()
            .flat_map(|list| list.groups.values().map(|cached| &cached.build))
    }
}

impl LaneList {
    fn build(
        mut previous: Option<&mut Self>,
        lanes: LaneGroups,
        inputs: &SidebarInputs,
        now_ms: u64,
    ) -> Self {
        let rows = || lanes.groups.iter().flat_map(|group| &group.rows);
        let tallies = tally_threads(rows(), now_ms);
        let titles = coordinator_titles(rows());
        let focused = lanes.focused.as_ref().and_then(|focused| {
            let row = rows().find(|row| row.sidebar_session_id == *focused)?;
            Some(row.key.as_ref()?.session_id.clone())
        });
        let focus = FocusKey {
            active_group_id: lanes.active_group.clone(),
            active_project_id: None,
            visible_session_ids: focused.clone().into_iter().collect(),
            focused_session_id: focused,
        };
        let mut list = Self {
            inputs: inputs.clone(),
            view: SidebarView {
                ready: true,
                supported: true,
                selected_machine_id: inputs.ui.selected_machine_id.clone(),
                scroll_scope: lanes.scroll_scope.clone(),
                ..SidebarView::default()
            },
            ..Self::default()
        };
        for group in &lanes.groups {
            let plan = plan(group);
            let key = group_key(&plan, &focus, inputs, &tallies, &titles);
            let known = previous
                .as_mut()
                .and_then(|previous| previous.groups.remove(&plan.group_id))
                .filter(|cached| cached.key == key)
                .filter(|cached| {
                    let deadline = cached.build.deadline_ms;
                    deadline.is_none_or(|deadline| now_ms < deadline)
                });
            let build = match known {
                Some(cached) => cached.build,
                None => build_group(
                    &plan,
                    &focus,
                    &inputs.ui,
                    &inputs.settings,
                    &tallies,
                    &titles,
                    None,
                    now_ms,
                ),
            };
            list.deadline_ms = [list.deadline_ms, build.deadline_ms]
                .into_iter()
                .flatten()
                .min();
            if !build.tag_filtered_out {
                list.view.order.push(OrderItem {
                    kind: OrderKind::Project,
                    id: plan.group_id.clone(),
                });
                list.view.groups.push(GroupView {
                    core: build.core.clone(),
                    collection_color: None,
                    collection_id: None,
                    space_project: None,
                    holds_active_session_group: false,
                });
            }
            list.groups
                .insert(plan.group_id.clone(), CachedGroup { key, build });
        }
        list.lanes = lanes;
        list
    }
}

/// A lane as the plan of a group. Its rows are numbered by their address: the group built from them
/// holds on to them, so an address stands for one row for as long as the number is compared.
fn plan(group: &LaneGroup) -> GroupPlan {
    let row = |row: &Arc<SessionRow>| RowRef {
        id: Arc::as_ptr(row) as u64,
        row: row.clone(),
    };
    GroupPlan {
        group_id: group.group_id.clone(),
        storage_id: group.group_id.clone(),
        title: group.title.clone(),
        kind: GroupKind::Lane,
        rows: group.rows.iter().map(row).collect(),
        project: None,
        remote_machine: None,
        is_stale: group.plan.out_of_reach,
        machine_names: Vec::new(),
        action_target: None,
        folded_worktrees: Vec::new(),
        lane: Some((group.plan.clone(), group.open)),
    }
}

impl LanePlan {
    /// Takes the lead and its threads out of the laid out rows: the header is the lead's row, and
    /// its threads come first in the lane, a level up, under a heading of their own. Returns the
    /// lead as it was laid out.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User, of a lane that listed the pinned chats first with a pin on each row and nothing else to tell them apart: "why did we lose the pinned and sessions separation in my ghostex folder that got converted to a lane basically?" So a lane has the headings a project has in Ghostex Classic, and like there one is left out while it would be the only one.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User, of a lane whose coordinator had 501 finished or resting threads, all counted as the lane's own chats: "why the f do i see 500+ older chats in the ghostex lane???? this doesn't make sense i had way lower when i was in the classic layout". So the threads of the coordinator a lane's row stands for are not mixed with its chats: they have a fold of their own that starts closed, like a coordinator's in Classic (CDXC:Coordinators 2026-11-20 in inputs.rs).
    pub(super) fn place_rows(
        &self,
        sessions: &mut Vec<SessionView>,
        sections: &mut Vec<SectionId>,
    ) -> Option<SessionView> {
        if let Some(recent) = &self.recent {
            // A thread goes with the chat it is under.
            let mut under = SectionId::More;
            for (session, section) in sessions.iter().zip(sections.iter_mut()) {
                if !matches!(
                    section,
                    SectionId::Drafts | SectionId::Working | SectionId::Sessions
                ) {
                    continue;
                }
                if session.nesting.depth == 0 {
                    under = match recent.contains(&session.row.sidebar_session_id) {
                        true => SectionId::Recent,
                        false => SectionId::More,
                    };
                }
                *section = under;
            }
        }
        let lead = self.lead.as_deref()?;
        let at = sessions
            .iter()
            .position(|session| session.row.sidebar_session_id == lead)?;
        let depth = sessions[at].nesting.depth;
        let end = sessions[at + 1..]
            .iter()
            .position(|session| session.nesting.depth <= depth)
            .map_or(sessions.len(), |threads| at + 1 + threads);
        let mut threads: Vec<SessionView> = sessions.drain(at..end).collect();
        sections.drain(at..end);
        let lead = threads.remove(0);
        for thread in &mut threads {
            thread.nesting.lift(depth + 1);
        }
        let count = threads.len();
        sessions.splice(0..0, threads);
        sections.splice(0..0, std::iter::repeat_n(SectionId::Threads, count));
        Some(lead)
    }

    /// What the lane's header shows of `rows`, every chat in it before any filter.
    pub(super) fn view(
        &self,
        lead: Option<SessionView>,
        open: bool,
        rows: &[SessionView],
        is_active: bool,
        now_ms: u64,
    ) -> LaneView {
        // A tag filter can leave the lead out of the rows; it is the header all the same.
        let lead = lead.or_else(|| {
            let id = self.lead.as_deref()?;
            let mut rows = rows.iter();
            rows.find(|row| row.row.sidebar_session_id == id).cloned()
        });
        let lead = lead.map(|mut lead| {
            let nesting = &mut lead.nesting;
            nesting.lift(nesting.depth);
            nesting.contains_active_session = false;
            if nesting.collapsed {
                nesting.folded_status = nesting.team_status;
            }
            lead
        });
        let up = |row: &&SessionView| !(row.row.is_parked || is_snoozed(&row.row, now_ms));
        let own_draft = lead
            .as_ref()
            .is_some_and(|lead| lead.row.has_composer_draft);
        let status = match (&lead, open) {
            (_, false) => status_of(rows.iter().filter(up)),
            (Some(lead), true) if lead.nesting.team_status.any() => lead.nesting.team_status,
            (Some(lead), true) => {
                let mut own = FoldedStatus::default();
                own.add(&lead.row);
                own
            }
            (None, true) => FoldedStatus::default(),
        };
        // A web page of the lane has no row, so then the header says that the user is in it.
        let on_a_row =
            rows.iter().any(|row| row.is_focused) || self.pages.iter().any(|page| page.focused);
        LaneView {
            status,
            draft: own_draft
                || !open && rows.iter().filter(up).any(|row| row.row.has_composer_draft),
            holds_focus: is_active
                && !(open && on_a_row)
                && !lead.as_ref().is_some_and(|lead| lead.is_focused),
            lead,
            plan: self.clone(),
        }
    }
}

/// The dots of a folded lane, one at most: what waits for the user first, then what runs.
pub(super) fn status_of<'a>(rows: impl Iterator<Item = &'a SessionView>) -> FoldedStatus {
    let mut all = FoldedStatus::default();
    for row in rows.map(|session| &session.row) {
        let mut own = FoldedStatus::default();
        if row.is_worker() {
            own.approval = row.needs_user_only;
            own.working = row.worker_is_working();
        } else {
            own.add(row);
        }
        all.approval |= own.approval;
        all.question |= own.question;
        all.attention |= own.attention;
        all.working |= own.working;
        all.background_work |= own.background_work;
    }
    all.most_urgent()
}
