//! What Flow's own chat may not do, whatever it was asked: it changes the lanes, nothing else. Its
//! playbook says the same; this holds when it doesn't listen. Only this computer knows which chat
//! is Flow's, so what that chat wants to do on another computer is refused here, before it leaves.

use ghostex_gx_core::flow_lanes::FlowEdit;
use serde_json::Value;

use crate::domain::DomainRepository;
use crate::security::Principal;
use crate::server::AppState;

use super::chat::is_flow_chat;
use super::endpoint::FLOW_AGENT_ENDPOINT;
use super::store::open;

/// Requests that close, rename, put away or move a chat or a project, or change Classic's Spaces,
/// groups and workspaces.
const REFUSED: &[&str] = &[
    "/api/assignProjectToSidebarCollection",
    "/api/createWorkspace",
    "/api/deleteSyncedProjectGroup",
    "/api/deleteWorkspace",
    "/api/deleteWorktreeProject",
    "/api/closeSessions",
    "/api/killSession",
    "/api/moveMachineToWorkspace",
    "/api/moveProjectToWorkspace",
    "/api/moveRemoteProjectToWorkspace",
    "/api/moveSessionToProject",
    "/api/relocateProject",
    "/api/removeProject",
    "/api/removeRecentProject",
    "/api/removeSession",
    "/api/renameProject",
    "/api/renameRemoteSession",
    "/api/renameWorktreeProject",
    "/api/setProjectIcon",
    "/api/settleSession",
    "/api/sleepSession",
    "/api/snoozeSession",
    "/api/transitionSession",
    "/api/updateProject",
    "/api/updateSession",
    "/api/updateSidebarProjectCollections",
    "/api/updateSidebarSpaces",
    "/api/updateWorkspace",
    "/api/updateWorkspaceSessionGroups",
];

/// The [`REFUSED`] ones that act on the one chat their `projectId` and `sessionId` name, which
/// Flow's chat may make about itself.
const ON_ONE_CHAT: &[&str] = &[
    "/api/killSession",
    "/api/moveSessionToProject",
    "/api/removeSession",
    "/api/renameRemoteSession",
    "/api/settleSession",
    "/api/sleepSession",
    "/api/snoozeSession",
    "/api/transitionSession",
    "/api/updateSession",
];

/// The lanes are the same on every computer, and Flow changes them on its own.
const LANES: &[&str] = &["/api/updateFlowLanes", FLOW_AGENT_ENDPOINT];

const ONLY_LANES: &str = "Flow only changes the lanes. It doesn't close, rename or put away chats, and it doesn't change projects, groups or Spaces. The user can do that in the sidebar.";
const LANES_HERE: &str = "The lanes are the same on every computer, so Flow changes them on its own. Run it again without naming another computer.";

/// Why `caller` may not make this request here, when it is Flow's chat. What acts on that chat
/// itself passes: that it is Flow's stays as stored (acp/approval/session_params.rs `FLOW_RUNTIME_KEYS`).
pub(crate) fn refused_request(
    state: &AppState,
    caller: &Principal,
    path: &str,
    body: &Value,
) -> Option<&'static str> {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return None;
    };
    let names = |key: &str, own: &str| body["params"][key].as_str() == Some(own);
    let on_itself = ON_ONE_CHAT.contains(&path)
        && names("projectId", project_id)
        && names("sessionId", session_id);
    (!on_itself && REFUSED.contains(&path) && is_flow(state, caller)).then_some(ONLY_LANES)
}

/// Why `caller` may not make this request on another computer, when it is Flow's chat.
pub(crate) fn refused_elsewhere(
    state: &AppState,
    caller: &Principal,
    path: &str,
) -> Option<&'static str> {
    let refusal = match path {
        path if REFUSED.contains(&path) => ONLY_LANES,
        path if LANES.contains(&path) => LANES_HERE,
        _ => return None,
    };
    is_flow(state, caller).then_some(refusal)
}

/// Whether the answer of [`refused_elsewhere`] depends on who asks, so a caller that isn't Flow
/// needs no question for the rest.
pub(crate) fn is_limited_elsewhere(path: &str) -> bool {
    REFUSED.contains(&path) || LANES.contains(&path)
}

fn is_flow(state: &AppState, caller: &Principal) -> bool {
    let Principal::Session {
        project_id,
        session_id,
        ..
    } = caller
    else {
        return false;
    };
    open(state).is_ok_and(|db| {
        DomainRepository::new(&db, &state.metadata.server_id)
            .get_session(project_id, session_id)
            .is_ok_and(|session| session.as_ref().is_some_and(is_flow_chat))
    })
}

/// Why Flow's chat may not make these changes to the lanes.
pub(crate) fn refused_edit(edits: &[FlowEdit]) -> Option<&'static str> {
    edits
        .iter()
        .any(|edit| matches!(edit, FlowEdit::Delete { .. }))
        .then_some(
            "Flow doesn't delete lanes. The user can, with a right-click on the lane in Ghostex Flow.",
        )
}
