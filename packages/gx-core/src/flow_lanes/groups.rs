//! The lanes the sidebar lists as groups of the one sidebar list (`sidebar_view/lanes.rs`), which
//! orders, folds and draws their chats as it does a project's sessions.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::sidebar_view::LOCAL_MACHINE_ID;
use crate::sidebar_view::{LaneGroup, LaneGroups, LanePage, LanePlan, SessionRow};

use super::list::{FlowChat, FlowLane, FlowList};
use super::sidebar::{FlowMark, FlowScope};
use super::{FlowFold, FlowSidebarState};

const LANE_GROUP: &str = "flow-lane:";

/// The group of the chats without a lane.
pub const FLOW_UNGROUPED_GROUP: &str = "flow-ungrouped";

/// The sidebar group a lane is listed as.
pub fn flow_lane_group_id(lane: &str) -> String {
    format!("{LANE_GROUP}{lane}")
}

/// The lane a sidebar group is; `None` for the chats without one, and for a project.
pub fn flow_lane_of_group(group_id: &str) -> Option<&str> {
    group_id.strip_prefix(LANE_GROUP)
}

/// The lanes of the picked Space that show, then the chats without a lane, and `pages` with them.
/// `computers` are the ones there are: a picked one that is gone narrows nothing.
#[allow(clippy::too_many_arguments)]
pub fn flow_groups(
    list: &FlowList,
    pages: Vec<LanePage>,
    mark: Option<&FlowMark>,
    scope: &FlowScope,
    state: &FlowSidebarState,
    computers: &[String],
    now_ms: u64,
) -> LaneGroups {
    let mut groups: Vec<LaneGroup> = scope
        .lanes(list, now_ms)
        .map(|lane| lane_group(lane, state))
        .collect();
    let loose = || list.recent.iter().chain(&list.more);
    // Also with nothing in it: a drag never changes the list, so it is there to be dropped on.
    if !groups.is_empty() || loose().next().is_some() || !pages.is_empty() {
        let recent = list.recent.iter().filter_map(row_id).collect();
        groups.push(LaneGroup {
            group_id: FLOW_UNGROUPED_GROUP.to_string(),
            title: "Ungrouped".to_string(),
            rows: rows(loose()),
            plan: LanePlan {
                recent: Some(recent),
                pages,
                ..LanePlan::default()
            },
            open: state.is_open(&FlowFold::Ungrouped),
        });
    }
    if computers.iter().any(|id| state.computers.contains(id)) {
        for group in &mut groups {
            only_computers(group, &state.computers);
        }
        groups.retain(|group| !group.rows.is_empty() || group.plan.recent.is_some());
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
            ..LanePlan::default()
        },
        open: state.is_open(&FlowFold::Lane(lane.id.clone())),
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
