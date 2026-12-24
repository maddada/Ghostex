//! The lanes the sidebar lists as groups of the one sidebar list (`sidebar_view/lanes.rs`), which
//! orders, folds and draws their chats as it does a project's sessions.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::sidebar_view::{LaneGroup, LaneGroups, LanePage, LanePlan, SessionRow};
use crate::sidebar_view::{CHIEF_TITLE, LOCAL_MACHINE_ID};

use super::keys::label_of_project_key;
use super::lane_tile::{lane_tiles, LaneTile};
use super::list::{FlowChat, FlowLane, FlowList};
use super::sidebar::{chat_is_active, FlowMark, FlowScope};
use super::{FlowFold, FlowSidebarState};

const LANE_GROUP: &str = "flow-lane:";
/// What Ghostex Classic calls the project these chats are in.
const NO_PROJECT_TITLE: &str = "No project";

/// The group of the chats without a lane.
pub const FLOW_UNGROUPED_GROUP: &str = "flow-ungrouped";
/// The group of each computer's Ghostex AI, over that one.
pub const FLOW_GHOSTEX_AI_GROUP: &str = "flow-ghostex-ai";

/// The sidebar group a lane is listed as.
pub fn flow_lane_group_id(lane: &str) -> String {
    format!("{LANE_GROUP}{lane}")
}

/// The lane a sidebar group is; `None` for the chats without one, and for a project.
pub fn flow_lane_of_group(group_id: &str) -> Option<&str> {
    group_id.strip_prefix(LANE_GROUP)
}

/// What Home has when that shows (`sidebar_view/home_space.rs`), Ghostex AI and then the chats
/// without a lane with `pages`, and under it the lanes of the picked Space that show.
/// `computers` are the ones there are: a picked one that is gone narrows nothing. `starts_ai`: there
/// is a Ghostex AI, so it is listed before its first chat too, with the row that starts it.
#[allow(clippy::too_many_arguments)]
pub fn flow_groups(
    list: &FlowList,
    pages: Vec<LanePage>,
    mark: Option<&FlowMark>,
    scope: &FlowScope,
    state: &FlowSidebarState,
    computers: &[String],
    starts_ai: bool,
    now_ms: u64,
) -> LaneGroups {
    let mut groups: Vec<LaneGroup> = Vec::new();
    let ghostex_ai = list.ghostex_ai.iter();
    let ghostex_ai: Vec<&FlowChat> = ghostex_ai
        .filter(|_| scope.has_home())
        .filter(|chat| !scope.only_active() || chat_is_active(chat, now_ms))
        .collect();
    let starts_ai = starts_ai && scope.has_home() && !scope.only_active();
    if !ghostex_ai.is_empty() || starts_ai {
        groups.push(LaneGroup {
            group_id: FLOW_GHOSTEX_AI_GROUP.to_string(),
            title: CHIEF_TITLE.to_string(),
            rows: rows(ghostex_ai.into_iter()),
            plan: LanePlan {
                home: true,
                ..LanePlan::default()
            },
            open: state.is_open(&FlowFold::GhostexAi),
        });
    }
    let loose = || list.recent.iter().chain(&list.more);
    let is_listed = match scope.only_active() {
        true => loose().any(|chat| chat_is_active(chat, now_ms)),
        // Also with nothing in it: a drag never changes the list, so it is there to be dropped on.
        false => {
            scope.has_home()
                && (scope.is_home() || list.lanes().next().is_some() || loose().next().is_some())
        }
    };
    if is_listed || scope.has_home() && !pages.is_empty() {
        groups.push(LaneGroup {
            group_id: FLOW_UNGROUPED_GROUP.to_string(),
            title: NO_PROJECT_TITLE.to_string(),
            rows: rows(loose()),
            plan: LanePlan {
                no_lane: true,
                pages,
                ..LanePlan::default()
            },
            open: state.is_open(&FlowFold::Ungrouped),
        });
    }
    let spaces = list.spaces.iter();
    let mut tiles: BTreeMap<&str, LaneTile> =
        spaces.flat_map(|space| lane_tiles(&space.lanes)).collect();
    let lanes = scope.lanes(list, now_ms);
    groups.extend(lanes.map(|lane| {
        let mut group = lane_group(lane, state);
        group.plan.tile = tiles.remove(lane.id.as_str());
        name_projects(&mut group.rows, lane, list);
        let joins = lane.joins.as_deref().and_then(|into| list.lane(into));
        group.plan.joins = joins.map(|into| into.name.clone());
        group
    }));
    if computers.iter().any(|id| state.computers.contains(id)) {
        for group in &mut groups {
            only_computers(group, &state.computers);
        }
        groups.retain(|group| !group.rows.is_empty() || group.plan.no_lane);
    }
    let of_row = |id: &str| {
        let mut groups = groups.iter();
        groups.find(|group| group.rows.iter().any(|row| row.sidebar_session_id == id))
    };
    let (active_group, focused) = match mark {
        Some(FlowMark::Page) => (Some(FLOW_UNGROUPED_GROUP.to_string()), None),
        Some(FlowMark::Lane(lane)) => (Some(flow_lane_group_id(lane)), None),
        on_chat => {
            let focused = match on_chat {
                Some(FlowMark::Chat(id)) => Some(id.clone()),
                _ => list
                    .chats()
                    .into_iter()
                    .find(|(_, chat)| chat.focused)
                    .and_then(|(_, chat)| row_id(chat)),
            };
            let group = focused.as_deref().and_then(of_row);
            (group.map(|group| group.group_id.clone()), focused)
        }
    };
    LaneGroups {
        active_group,
        focused,
        scroll_scope: scope.key(),
        groups,
    }
}

/// Leaves out the chats of other computers. A lane with some left keeps its coordinator, which is
/// its header.
fn only_computers(group: &mut LaneGroup, computers: &BTreeSet<String>) {
    let on_one = |row: &SessionRow| {
        let machine = row.key.as_ref().map(|key| &key.machine);
        machine.is_some_and(|machine| {
            computers.contains(machine.remote_id().unwrap_or(LOCAL_MACHINE_ID))
        })
    };
    if !group.rows.iter().any(|row| on_one(row)) {
        group.rows.clear();
        return;
    }
    let lead = group.plan.lead.as_deref();
    group
        .rows
        .retain(|row| on_one(row) || lead == Some(&row.sidebar_session_id));
}

fn lane_group(lane: &FlowLane, state: &FlowSidebarState) -> LaneGroup {
    LaneGroup {
        group_id: flow_lane_group_id(&lane.id),
        title: lane.name.clone(),
        rows: rows(lane.coordinator.iter().chain(&lane.chats)),
        plan: LanePlan {
            lead: lane.coordinator.as_ref().and_then(row_id),
            hidden: lane.hidden,
            out_of_reach: lane.is_out_of_reach(),
            ..LanePlan::default()
        },
        open: state.is_open(&FlowFold::Lane(lane.id.clone())),
    }
}

/// A chat put in the lane of another project says which one it works in.
fn name_projects(rows: &mut [Arc<SessionRow>], lane: &FlowLane, list: &FlowList) {
    let lead = lane.coordinator.as_ref().filter(|_| lane.own);
    let own = lead.and_then(|lead| lead.project_key.as_deref());
    if own.is_none() && lane.projects.is_empty() {
        return;
    }
    let is_here = |key: &str| own == Some(key) || lane.projects.iter().any(|at| at.key == key);
    let label = |key: &str| {
        let mut projects = list.lanes().flat_map(|lane| &lane.projects);
        let known = projects.find(|project| project.key == key);
        known.map_or_else(|| label_of_project_key(key), |known| known.label.clone())
    };
    let chats = lane.chats.iter().filter(|chat| chat.by_hand);
    for (id, key) in chats.filter_map(|chat| Some((row_id(chat)?, chat.project_key.as_deref()?))) {
        let row = rows.iter_mut().find(|row| row.sidebar_session_id == id);
        if let Some(row) = row.filter(|_| !is_here(key)) {
            Arc::make_mut(row).thread_project = Some(label(key));
        }
    }
}

fn row_id(chat: &FlowChat) -> Option<String> {
    Some(chat.row.as_deref()?.sidebar_session_id.clone())
}

/// The rows of `chats` and their threads, in the order Ghostex Classic lists them.
fn rows<'a>(chats: impl Iterator<Item = &'a FlowChat>) -> Vec<Arc<SessionRow>> {
    fn add<'a>(chat: &'a FlowChat, out: &mut Vec<&'a FlowChat>) {
        out.push(chat);
        for thread in &chat.threads {
            add(thread, out);
        }
    }
    let mut all = Vec::new();
    for chat in chats {
        add(chat, &mut all);
    }
    all.sort_by_key(|chat| chat.place);
    all.into_iter()
        .filter_map(|chat| chat.row.clone())
        .collect()
}
