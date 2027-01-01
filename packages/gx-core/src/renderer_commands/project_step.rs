//! `ghostex move-project --direction up|down`: one step in this computer's sidebar project order.
//!
//! The step is expressed as the drag the sidebar already performs (`moveGroup` onto the neighbour,
//! before it or after it), so the order, the Project Group membership and the documents it writes
//! are exactly a drag's. The neighbour is the next project of the same kind: a main project steps
//! over main projects (its worktrees travel with it), a worktree over the other worktrees of its
//! own project, a chat project over chat projects, a bot over bots, and a GBot over GBots.

use serde_json::Value;

use super::errors::RendererCommandError;
use crate::core::Core;
use crate::keys::{MachineId, ProjectKey};
use crate::sidebar_drag::sidebar_project_group_order;
use crate::sidebar_view::text::js_trim;
use crate::sidebar_view::SidebarInputs;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectStepDirection {
    Up,
    Down,
}

/// The `moveGroup` drag a step is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectStep {
    pub group_id: String,
    pub target_group_id: String,
    /// `before` for up, `after` for down.
    pub position: &'static str,
}

impl ProjectStep {
    /// The sidebar command the drag posts.
    pub fn to_command(&self) -> Value {
        serde_json::json!({
            "type": "moveGroup",
            "groupId": self.group_id,
            "targetGroupId": self.target_group_id,
            "position": self.position,
        })
    }
}

/// `Ok(None)` when the project is already first or last among its peers; "No matching project"
/// when this computer's sidebar does not list it.
pub fn plan_project_step(
    core: &Core,
    inputs: &SidebarInputs,
    project_id: &str,
    direction: ProjectStepDirection,
) -> Result<Option<ProjectStep>, RendererCommandError> {
    let order =
        sidebar_project_group_order(core, inputs).ok_or(RendererCommandError::NoMatchingProject)?;
    let group_id = ProjectKey::local(project_id).to_sidebar_group_id();
    let Some(machine) = core.presentation().machine(&MachineId::Local) else {
        return Err(RendererCommandError::NoMatchingProject);
    };
    let kind = |project_id: &str| {
        let parent = machine
            .domain_project(project_id)
            .and_then(|row| row.get("worktree"))
            .and_then(|worktree| worktree.get("parentProjectId"))
            .and_then(Value::as_str)
            .map(js_trim)
            .filter(|parent| !parent.is_empty())
            .map(str::to_string);
        // The same test `build_project_meta` applies, so a bot's peers are the rows Bots mode draws.
        let row = machine
            .loaded()
            .and_then(|loaded| loaded.project(project_id));
        let is_bot = row.is_some_and(|project| project.bot_profile.is_some());
        // A GBot stands among the projects but often in another Space than the one that steps, where
        // a step over it would show nothing.
        let is_gbot = row.is_some_and(|project| project.gbots_bot.is_some());
        (is_bot, is_gbot, parent)
    };
    let own_kind = kind(project_id);
    let peers: Vec<&String> = order
        .iter()
        .filter(|candidate| {
            ProjectKey::parse_sidebar_group_id(candidate)
                .filter(|key| key.machine.is_local())
                .is_some_and(|key| kind(&key.project_id) == own_kind)
        })
        .collect();
    let index = peers
        .iter()
        .position(|candidate| **candidate == group_id)
        .ok_or(RendererCommandError::NoMatchingProject)?;
    let (neighbour, position) = match direction {
        ProjectStepDirection::Up => match index.checked_sub(1) {
            Some(previous) => (peers[previous], "before"),
            None => return Ok(None),
        },
        ProjectStepDirection::Down => match peers.get(index + 1) {
            Some(next) => (*next, "after"),
            None => return Ok(None),
        },
    };
    Ok(Some(ProjectStep {
        group_id,
        target_group_id: neighbour.clone(),
        position,
    }))
}
