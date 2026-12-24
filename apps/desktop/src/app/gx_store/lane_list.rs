//! Ghostex Flow's lanes as the list the sidebar draws: gx-core lays them out like projects
//! (`sidebar_view/lanes.rs`), and this gives each its rows as the per-computer lists have them, its
//! header's buttons and its sections' menus. native_sidebar/ draws, folds, drags and selects them
//! as it does a project's.

use std::collections::HashMap;
use std::sync::Arc;

use ghostex_gx_core::flow_lanes::{FlowLane, flow_lane_of_group, flow_lane_projects};
use ghostex_gx_core::{
    GroupCore, GroupView, LaneGroups, RowNesting, SessionView, SidebarInputs, SidebarMenus,
    menu_to_json,
};
use serde_json::{Value, json};

use super::host::now_ms;
use super::sidebar_snapshot::group_element;
use super::unified_sidebar::{UnifiedSidebarHost, with_own_nesting};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::flow::lane_header_actions;
use crate::app::native_sidebar::model::{
    NativeSidebarGroup, NativeSidebarOrderItem, NativeSidebarSession, NativeSidebarSnapshot,
};
use crate::app::native_sidebar::unified::threads::with_live_labels;

/// The rows and lanes as they were drawn last, so a change to one leaves the others as they are.
#[derive(Default)]
pub(super) struct LaneListHost {
    rows: HashMap<String, DrawnRow>,
    lanes: HashMap<String, DrawnLane>,
    /// The sidebar's menu, and what it was made from.
    more_menu: Option<(SidebarInputs, Value)>,
}

struct DrawnRow {
    /// The row in its computer's list, which this one was made from.
    base: Arc<NativeSidebarSession>,
    nesting: RowNesting,
    marks: Marks,
    /// The project it names.
    project: Option<String>,
    session: Arc<NativeSidebarSession>,
}

/// What a row says about this list rather than about its session.
#[derive(Clone, Copy, PartialEq)]
struct Marks {
    selected: bool,
    focused: bool,
    visible: bool,
    /// Its computer is out of reach.
    stale: bool,
    /// It is in a lane, rather than one of the chats without one.
    in_lane: bool,
}

struct DrawnLane {
    core: Arc<GroupCore>,
    /// The buttons of its project's header, which its own start with.
    project: Option<Arc<Vec<Value>>>,
    can_start: bool,
    group: NativeSidebarGroup,
}

impl LaneListHost {
    /// A chat as a session's row in this list.
    ///
    /// CDXC:Islands 2026-12-23 DECISION: User (Q6): folders and git branches are not shown in Ghostex Flow, "agent should manage it for the user automatically". So a row drops the worktree's branch and the project of a thread that works in another one. Since 2026-12-24 (Q68) a chat the user put in the lane of another project names its own project, because nothing else says where it works; that is the `thread_project` the lanes give it (gx-core `flow_lanes/groups.rs`).
    fn row(
        &mut self,
        lists: &UnifiedSidebarHost,
        chat: &SessionView,
        in_lane: bool,
    ) -> Option<Arc<NativeSidebarSession>> {
        let row = &chat.row;
        let (base, project) = lists.drawn_row(row)?;
        let marks = Marks {
            selected: chat.is_multi_selected,
            focused: chat.is_focused,
            visible: chat.is_visible,
            stale: project.is_stale,
            in_lane,
        };
        if let Some(known) = self.rows.get_mut(&row.sidebar_session_id)
            && Arc::ptr_eq(&known.base, &base)
            && known.nesting == chat.nesting
            && known.marks == marks
            && known.project == row.thread_project
        {
            known.session = with_live_labels(&known.session, row);
            return Some(known.session.clone());
        }
        let mut session = (*with_own_nesting(&base, row, &chat.nesting, None)).clone();
        for folder in ["worktree", "threadProject", "machineFold", "threadOf"] {
            session.details.remove(folder);
        }
        // CDXC:Coordinators 2026-12-24 DECISION: User ticked "Two gold crowns in one lane": a coordinator listed in a lane has the white crown, also when it is the main one of its project, since the coordinator that counts there is the one the lane's own row stands for. Ghostex Classic keeps the gold of 2026-11-12 (native_sidebar/threads.rs).
        if in_lane {
            session.details.remove("isMainCoordinator");
        }
        if let Some(project) = &row.thread_project {
            session
                .details
                .insert("threadProject".to_string(), json!(project));
        }
        for (mark, is) in [("isMultiSelected", marks.selected), ("stale", marks.stale)] {
            session.details.insert(mark.to_string(), Value::Bool(is));
        }
        session.is_focused = marks.focused;
        session.is_visible = marks.visible;
        let session = with_live_labels(&Arc::new(session), row);
        let drawn = DrawnRow {
            base,
            nesting: chat.nesting,
            marks,
            project: row.thread_project.clone(),
            session: session.clone(),
        };
        self.rows.insert(row.sidebar_session_id.clone(), drawn);
        Some(session)
    }
}

impl GhostexGpuiApp {
    /// Lists `lanes` in the sidebar.
    pub(super) fn gx_store_list_lanes(&mut self, lanes: LaneGroups, cx: &mut gpui::Context<Self>) {
        let list = &mut self.gx_store.sidebar_list;
        list.update_lanes(Some(lanes), now_ms());
        self.gx_store_draw_lanes(cx);
        self.gx_store_update_narrow_column(&Default::default(), cx);
    }

    /// Brings what the sidebar draws of the lanes up to date, and returns how many of them changed.
    pub(super) fn gx_store_draw_lanes(&mut self, cx: &mut gpui::Context<Self>) -> usize {
        let Some(hud) = self.gx_store_sidebar_hud() else {
            return 0;
        };
        let menu_host = self.gx_store_menu_host();
        if self.gx_store.sidebar_list.model().lanes_view().is_none() {
            return 0;
        }
        let mut host = std::mem::take(&mut self.gx_store.flow_lanes.drawn);
        let store = &self.gx_store;
        let Some(view) = store.sidebar_list.model().lanes_view() else {
            return 0;
        };
        let inputs = &store.sidebar_list.last_inputs;
        let list = store.flow_lanes.list.as_deref();
        let mut menus = None;
        let mut changed = 0;
        let mut groups = Vec::with_capacity(view.groups.len());
        let mut known_lanes = std::mem::take(&mut host.lanes);
        for group in &view.groups {
            let core = &group.core;
            let lane = flow_lane_of_group(&core.group_id);
            let chats = core.sessions.iter();
            let sessions: Vec<_> = chats
                .filter_map(|chat| host.row(&store.unified_sidebar, chat, lane.is_some()))
                .collect();
            let lane = lane.and_then(|lane| list?.lane(lane));
            let can_start = lane.is_none_or(FlowLane::can_start_chat);
            let project = lane
                .and_then(|lane| {
                    let projects = flow_lane_projects(store.core.presentation(), lane);
                    projects.into_iter().next()
                })
                .and_then(|project| {
                    let group = project.to_sidebar_group_id();
                    Some(store.unified_sidebar.group(&group)?.header_actions.clone())
                });
            let known = known_lanes.remove(&core.group_id);
            let known = known.filter(|known| {
                known.can_start == can_start && known.is(group, &sessions, project.as_ref())
            });
            let drawn = known.unwrap_or_else(|| {
                changed += 1;
                let menus = menus.get_or_insert_with(|| {
                    SidebarMenus::new(&store.core, view, inputs, &menu_host, now_ms())
                });
                let project_actions = project.as_deref().map(Vec::as_slice);
                let actions = lane_header_actions(
                    &core.group_id,
                    project_actions.unwrap_or_default(),
                    can_start,
                );
                // The menu is made as it opens: it says what the lane can do at that moment.
                let menu = Arc::new(Value::Null);
                DrawnLane {
                    core: core.clone(),
                    project,
                    can_start,
                    group: group_element(group, menus, sessions, (menu, Arc::new(actions))),
                }
            });
            groups.push(drawn.group.clone());
            host.lanes.insert(core.group_id.clone(), drawn);
        }
        changed += known_lanes.len();
        let more = host.more_menu.take();
        let more = more.filter(|(made_from, _)| changed == 0 && made_from == inputs);
        let same_menu = more.is_some();
        let (_, more_menu) = host.more_menu.insert(more.unwrap_or_else(|| {
            let menus = menus.get_or_insert_with(|| {
                SidebarMenus::new(&store.core, view, inputs, &menu_host, now_ms())
            });
            (inputs.clone(), menu_to_json(&menus.lanes_more_menu()))
        }));
        let shown = self.native_sidebar.lanes.as_ref();
        let ids = || groups.iter().map(|group| group.group_id.as_str());
        let is_shown = shown.is_some_and(|shown| {
            shown.scroll_scope == view.scroll_scope
                && Arc::ptr_eq(&shown.hud, &hud)
                && shown.groups.iter().map(|g| g.group_id.as_str()).eq(ids())
                && shown.empty_state["loading"] == json!(list.is_none())
        });
        let order: Vec<_> = ids()
            .map(|id| NativeSidebarOrderItem {
                kind: "project".to_string(),
                id: id.to_string(),
            })
            .collect();
        let snapshot = (changed > 0 || !same_menu || !is_shown).then(|| NativeSidebarSnapshot {
            lists_lanes: true,
            scroll_scope: view.scroll_scope.clone(),
            empty_state: json!({ "loading": list.is_none() }),
            hud,
            order,
            more_menu: more_menu.clone(),
            selected_machine_id: view.selected_machine_id.clone(),
            groups,
            ..NativeSidebarSnapshot::default()
        });
        let rows: usize = view
            .groups
            .iter()
            .map(|lane| lane.core.sessions.len())
            .sum();
        if host.rows.len() > rows * 2 + 200 {
            let listed: std::collections::HashSet<_> = view
                .groups
                .iter()
                .flat_map(|lane| &lane.core.sessions)
                .map(|chat| chat.row.sidebar_session_id.as_str())
                .collect();
            host.rows.retain(|id, _| listed.contains(id.as_str()));
        }
        self.gx_store.flow_lanes.drawn = host;
        if let Some(snapshot) = snapshot {
            self.list_native_lanes(Some(Arc::new(snapshot)), cx);
        }
        changed
    }

    /// The sidebar goes back to the projects.
    pub(super) fn gx_store_unlist_lanes(&mut self, cx: &mut gpui::Context<Self>) {
        self.gx_store.sidebar_list.update_lanes(None, now_ms());
        self.gx_store.flow_lanes.drawn = LaneListHost::default();
        self.list_native_lanes(None, cx);
    }
}

impl DrawnLane {
    /// Whether it is drawn as `group`, with these rows, still.
    fn is(
        &self,
        group: &GroupView,
        sessions: &[Arc<NativeSidebarSession>],
        project: Option<&Arc<Vec<Value>>>,
    ) -> bool {
        let same_project = match (&self.project, project) {
            (Some(own), Some(project)) => Arc::ptr_eq(own, project),
            (own, project) => own.is_none() && project.is_none(),
        };
        let own = &self.group.sessions;
        same_project
            && Arc::ptr_eq(&self.core, &group.core)
            && own.len() == sessions.len()
            && own
                .iter()
                .zip(sessions)
                .all(|(own, row)| Arc::ptr_eq(own, row))
    }
}
