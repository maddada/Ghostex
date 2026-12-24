//! What resting the pointer on a lane says, as rows like those of Ghostex Classic's projects
//! (`sidebar_view/project_tooltip.rs`): the folders it stands for and how many chats it has.

use crate::keys::MachineId;
use crate::presentation_store::PresentationStore;
use crate::sidebar_view::{
    ProjectTooltip, ProjectTooltipPart, ProjectTooltipRow, ProjectTooltipTone, SidebarView,
};

use super::list::{FlowChat, FlowLane, FlowLaneProject, FlowList};

const FOLDER: &str = "Folder";

/// The tooltip of `lane` and the computers its projects are on, this one first.
///
/// CDXC:Islands 2026-12-24 WHY:
/// A lane's row shows no folder (Q6, "agent should manage it for the user automatically"), so two projects with one name made two rows nobody could tell apart. The folder is said only here, on resting the pointer, and only for lanes that share their name; worktrees and branches stay out here too. A long path is cut in its middle, which can be the part two lanes of one name differ in, so theirs begins there.
pub fn flow_lane_tooltip<'a>(
    store: &PresentationStore,
    views: impl IntoIterator<Item = (&'a MachineId, &'a SidebarView)>,
    list: &FlowList,
    lane: &FlowLane,
) -> (ProjectTooltip, Vec<MachineId>) {
    let views: Vec<(&MachineId, &str, &SidebarView)> = views
        .into_iter()
        .filter_map(|(machine, view)| {
            Some((machine, store.loaded(machine)?.server_id.as_str(), view))
        })
        .collect();
    let folder = |project: &FlowLaneProject| -> Option<ProjectTooltipRow> {
        views.iter().find_map(|(_, server_id, view)| {
            let copies = || {
                project
                    .copies
                    .iter()
                    .filter(|copy| copy.server_id == *server_id)
            };
            let tooltip = view.groups.iter().find_map(|group| {
                let context = group.core.project_context.as_ref()?;
                let own = context.worktree.is_none()
                    && copies().any(|copy| copy.project_id == context.project_id);
                group.core.title_tooltip.as_ref().filter(|_| own)
            })?;
            let mut rows = tooltip.groups.iter().flatten();
            rows.find(|row| row.label == FOLDER).cloned()
        })
    };
    let namesakes: Vec<&FlowLane> = list
        .lanes()
        .filter(|other| other.name == lane.name && other.id != lane.id)
        .collect();
    let mut folders: Vec<ProjectTooltipRow> = if namesakes.is_empty() {
        Vec::new()
    } else {
        lane.projects.iter().filter_map(folder).collect()
    };
    let namesakes: Vec<ProjectTooltipRow> = namesakes
        .into_iter()
        .flat_map(|other| other.projects.iter().filter_map(folder))
        .collect();
    for part in folders.iter_mut().flat_map(|row| &mut row.parts) {
        let theirs = namesakes.iter().flat_map(|row| &row.parts);
        part.text = from_where_they_differ(&part.text, theirs.map(|part| part.text.as_str()));
    }
    if folders.len() > 1 {
        for (index, row) in folders.iter_mut().enumerate() {
            row.label = if index == 0 { "Folders" } else { "" }.to_string();
        }
    }
    let chats = ProjectTooltipRow {
        label: "Chats".to_string(),
        parts: vec![ProjectTooltipPart {
            text: count(lane.coordinator.iter().chain(&lane.chats)).to_string(),
            tone: ProjectTooltipTone::Number,
        }],
        path: false,
    };
    let machines = views
        .iter()
        .filter(|(_, server_id, _)| {
            let mut copies = lane.projects.iter().flat_map(|project| &project.copies);
            copies.any(|copy| copy.server_id == *server_id)
        })
        .map(|(machine, ..)| (*machine).clone())
        .collect();
    let tooltip = ProjectTooltip {
        title: lane.name.clone(),
        kind: None,
        groups: vec![folders, vec![chats]],
    };
    (tooltip, machines)
}

fn count<'a>(chats: impl Iterator<Item = &'a FlowChat>) -> usize {
    chats.map(|chat| 1 + count(chat.threads.iter())).sum()
}

/// The end of `folder` that none of `others` has: "…/umbrella/api" beside "…/acme/api".
fn from_where_they_differ<'a>(folder: &str, others: impl Iterator<Item = &'a str>) -> String {
    const BETWEEN: [char; 2] = ['/', '\\'];
    let same = others.map(|other| {
        let both = folder.rsplit(BETWEEN).zip(other.rsplit(BETWEEN));
        both.take_while(|(mine, theirs)| mine == theirs).count()
    });
    let differs = same.max().and_then(|same| {
        let mut ends = folder.rmatch_indices(BETWEEN).map(|(at, _)| at);
        ends.nth(same).filter(|at| *at > 0)
    });
    match differs {
        Some(at) => format!("…{}", &folder[at..]),
        None => folder.to_string(),
    }
}
