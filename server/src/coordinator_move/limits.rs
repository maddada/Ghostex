//! What waits or is refused while a coordinator is on its way.

use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::Value;

use super::ledger::{self, State};
use super::{leaving, refuse, Key, Result};
use crate::domain::DomainStateError;
use crate::joined_chat::switch;
use crate::server::AppState;

/// The requests that change a coordinator, its workers or its chat. A change after it was packed
/// would stay behind; the hand-over finds one that is missing here (parcel.rs `seal`), but after it
/// nothing does.
const CHANGES: &[&str] = &[
    "/api/coordinatorBoard",
    "/api/coordinatorWork",
    "/api/updateCoordinator",
    "/api/linkCoordinatorThread",
    "/api/unlinkCoordinatorThread",
    "/api/setCoordinatorThreadResolved",
    "/api/resolveCoordinatorThread",
    "/api/acknowledgeCoordinatorThreads",
    "/api/renameCoordinatorThread",
    "/api/linkRemoteCoordinatorThread",
    "/api/updateRemoteCoordinatorThread",
    "/api/sendCoordinatorThreadNote",
    "/api/setMainCoordinator",
    "/api/promoteCoordinator",
    "/api/importCoordinatorWork",
    "/api/tellCoordinatorReread",
    "/api/sendBoardWorkToCoordinator",
    "/api/coordinatorControlPanel",
    "/api/setCoordinatorPlaybook",
    "/api/setCoordinatorSetup",
    "/api/sessionNeedsYou",
    "/api/agentReminders",
    "/api/cancelAgentReminder",
    "/api/createAgentSession",
    "/api/killSession",
    "/api/removeSession",
    "/api/transitionSession",
    "/api/switchChatAgent",
    "/api/switchSessionAgent",
    "/api/moveSessionToProject",
    "/api/packChatMove",
    "/api/rewindSessionChat",
    "/api/clearSessionConversation",
    "/api/compactSessionConversation",
    "/api/restorePreviousSession",
    crate::coordinators::ROLE_HANDOFF_ENDPOINT,
];

/// What those that also read are asked with when they only do that.
const READS: &[&str] = &[
    "read", "list", "show", "status", "search", "history", "preview", "changes", "ruleList",
];

/// The chats a request is about: the one it names, and the coordinator it names.
fn named(body: &Value) -> Vec<Key> {
    let params = &body["params"];
    [
        (&params["projectId"], &params["sessionId"]),
        (
            &params["coordinatorProjectId"],
            &params["coordinatorSessionId"],
        ),
        (
            &params["coordinator"]["projectId"],
            &params["coordinator"]["sessionId"],
        ),
        (&params["threadProjectId"], &params["threadSessionId"]),
    ]
    .into_iter()
    .filter_map(|(project, session)| {
        Some((project.as_str()?.to_string(), session.as_str()?.to_string()))
    })
    .collect()
}

/// Why this request doesn't go through now, when it would change a coordinator that is on its way,
/// or bring one back that left.
pub(crate) fn refused(state: &AppState, path: &str, body: &Value) -> Option<DomainStateError> {
    if !CHANGES.contains(&path) {
        return None;
    }
    let op = body["params"]["op"].as_str();
    let has_op = matches!(
        path,
        "/api/coordinatorBoard" | "/api/coordinatorWork" | "/api/coordinatorControlPanel"
    );
    if op.map_or(has_op, |op| READS.contains(&op)) {
        return None;
    }
    let named = named(body);
    if named.is_empty() {
        return None;
    }
    let why = switch::open(state).and_then(|db| why_not(&db, path, named));
    why.unwrap_or_else(Some)
}

fn why_not(db: &Connection, path: &str, named: Vec<Key>) -> Result<Option<DomainStateError>> {
    // Almost always there is none.
    let any: bool = db
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM coordinator_moves)",
            [],
            |row| row.get(0),
        )
        .map_err(super::internal)?;
    if !any {
        return Ok(None);
    }
    for key in named {
        if leaving::is_closing(&key) {
            continue;
        }
        // Its chat is closed for good here, and its records would come back with it.
        if path == "/api/restorePreviousSession" {
            if let Some(reason) = super::start_refusal(db, &key)? {
                return Ok(Some(refuse(reason)));
            }
        }
        // A worker's request changes its coordinator.
        let leads = crate::coordinators::read_thread(db, &key.0, &key.1)?
            .map(|thread| thread.coordinator_key());
        for key in [Some(key), leads].into_iter().flatten() {
            if let Some(row) = ledger::open_move(db, &key)? {
                return Ok(Some(refuse(format!(
                    "This coordinator is moving to {}. Try again in a minute.",
                    row.other.computer
                ))));
            }
        }
    }
    Ok(None)
}

/// The coordinators the supervisor and the sweeps leave alone now.
pub(crate) fn on_their_way(db: &Connection) -> Result<HashSet<Key>> {
    let moves = ledger::open_moves(db)?;
    Ok(moves.into_iter().map(|row| row.key).collect())
}

/// Whether messages for this chat still wait here: its key is out, but its row isn't closed.
pub(crate) fn still_takes_messages(state: &AppState, project_id: &str, session_id: &str) -> bool {
    let key = (project_id.to_string(), session_id.to_string());
    switch::open(state)
        .and_then(|db| ledger::open_move(&db, &key))
        .is_ok_and(|row| row.is_some_and(|row| row.state == State::Released))
}
