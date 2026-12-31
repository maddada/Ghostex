//! What waits or is refused while a coordinator is on its way.

use std::collections::HashSet;

use rusqlite::Connection;
use serde_json::{Map, Value};

use super::ledger::{self, State};
use super::{leaving, refuse, Key, Result};
use crate::agent_hooks::probing::parse_global_session_ref;
use crate::domain::DomainStateError;
use crate::joined_chat::switch;
use crate::server::AppState;

/// The requests that change what a coordinator keeps, also when a worker sends them. A change after
/// it was packed would stay behind; the hand-over finds one that is missing here (parcel.rs
/// `seal`), but after it nothing does.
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
    "/api/keepCoordinatorThreadHere",
    "/api/linkRemoteCoordinatorThread",
    "/api/updateRemoteCoordinatorThread",
    "/api/repointRemoteCoordinatorThread",
    "/api/sendCoordinatorThreadNote",
    "/api/setMainCoordinator",
    "/api/promoteCoordinator",
    "/api/convertCoordinatorToV2",
    "/api/importCoordinatorWork",
    "/api/tellCoordinatorReread",
    "/api/sendBoardWorkToCoordinator",
    "/api/coordinatorControlPanel",
    "/api/setCoordinatorPlaybook",
    "/api/setCoordinatorSetup",
    "/api/sessionNeedsYou",
    "/api/createAgentSession",
    crate::coordinators::ROLE_HANDOFF_ENDPOINT,
];

/// The requests that change only the chat they are about. A worker's goes on being answered,
/// closed and rewound while its coordinator is away.
const CHAT_CHANGES: &[&str] = &[
    "/api/cancelAgentReminder",
    "/api/closeSessions",
    "/api/killSession",
    "/api/removeSession",
    "/api/transitionSession",
    "/api/switchChatAgent",
    "/api/switchSessionAgent",
    "/api/moveSessionToProject",
    "/api/packChatMove",
    "/api/answerSessionChatPrompt",
    "/api/updateSessionChatQueuedPrompt",
    "/api/removeSessionChatQueuedPrompt",
    "/api/reorderSessionChatQueue",
    "/api/takeBackSessionChatQueuedMessage",
    "/api/rewindSessionChat",
    "/api/clearSessionConversation",
    "/api/compactSessionConversation",
    "/api/restorePreviousSession",
];

/// The requests that give a coordinator one more worker.
const NEW_WORKERS: &[&str] = &[
    "/api/createAgentSession",
    "/api/createWorktreeSession",
    "/api/linkCoordinatorThread",
    "/api/linkRemoteCoordinatorThread",
];

/// What those that also read are asked with when they only do that.
const READS: &[&str] = &[
    "read", "list", "show", "status", "search", "history", "preview", "changes", "ruleList",
];

/// Whether a request with this `op` only reads.
fn only_reads(path: &str, op: Option<&str>) -> bool {
    match (path, op) {
        // Its "status" writes a card.
        ("/api/sessionNeedsYou", op) => op == Some("list"),
        (_, Some(op)) => READS.contains(&op),
        (
            "/api/coordinatorBoard" | "/api/coordinatorWork" | "/api/coordinatorControlPanel",
            None,
        ) => true,
        _ => false,
    }
}

/// Every chat a request names, under whatever name: the one it is about, the one it takes from
/// (`fromProjectId` with `fromSessionId`), the one it gives to, and one named by its whole ref.
fn named(body: &Value) -> Vec<Key> {
    let mut all = Vec::new();
    let params = &body["params"];
    let inside = params.as_object().into_iter().flat_map(Map::values);
    let session_items = params
        .get("sessions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for part in std::iter::once(params).chain(inside).chain(session_items) {
        for (name, value) in part.as_object().into_iter().flatten() {
            let Some(text) = value.as_str() else {
                continue;
            };
            let session = match name.strip_suffix("ProjectId") {
                Some(whose) => Some(format!("{whose}SessionId")),
                None => (name == "projectId").then(|| "sessionId".to_string()),
            };
            if let Some(session) = session {
                all.extend(
                    part[&session]
                        .as_str()
                        .map(|id| (text.to_string(), id.to_string())),
                );
            } else if let (Some(project), Some(session)) = parse_global_session_ref(text) {
                all.push((project, session));
            }
        }
    }
    all
}

/// Why this request doesn't go through now, when it would change a coordinator that is on its way,
/// or bring one back that left.
pub(crate) fn refused(state: &AppState, path: &str, body: &Value) -> Option<DomainStateError> {
    if !CHANGES.contains(&path) && !CHAT_CHANGES.contains(&path) && !NEW_WORKERS.contains(&path) {
        return None;
    }
    if only_reads(path, body["params"]["op"].as_str()) {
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
    if NEW_WORKERS.contains(&path) {
        for key in &named {
            // One started in the place of a worker that is on its way would do its task twice.
            if let Some(reason) = super::crew::waits_for_them(db, key)? {
                return Ok(Some(refuse(reason)));
            }
            super::crew::give_up(db, key)?;
        }
    }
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
        let leads = match CHANGES.contains(&path) {
            true => crate::coordinators::read_thread(db, &key.0, &key.1)?
                .map(|thread| thread.coordinator_key()),
            false => None,
        };
        for key in [Some(key), leads].into_iter().flatten() {
            // One that lost against another copy (afterwards.rs): what it was still changing or
            // starting would be nobody's. The other one may have the message already that is
            // edited here, and wouldn't get the new words.
            let nobodys = CHANGES.contains(&path) || path == "/api/updateSessionChatQueuedPrompt";
            let lost = ledger::not_here(db, &key)?.filter(|row| row.state == State::Overruled);
            if let Some(row) = lost.filter(|_| nobodys) {
                return Ok(Some(refuse(super::whereabouts(&row))));
            }
            if let Some(row) = ledger::open_move(db, &key)? {
                let (it, computer) = (row.called(), &row.other.computer);
                return Ok(Some(refuse(match row.state {
                    State::Released => format!(
                        "This {it} is on its way to {computer}. Do this there once it has arrived."
                    ),
                    State::Received => {
                        format!("This {it} is on its way here from {computer}.")
                    }
                    _ => format!("This {it} is moving to {computer}. Try again in a minute."),
                })));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Requests that name a coordinator and change nothing it keeps.
    const OTHERS: [(&str, &str); 8] = [
        ("/api/coordinatorMove", "the move itself"),
        ("/api/coordinatorThreadTitleReminder", "only answers a text"),
        ("/api/coordinatorWorkMenu", "the project's, which stays"),
        ("/api/copyCoordinatorSettings", "the project's, which stays"),
        ("/api/setCoordinatorSettings", "the project's, which stays"),
        ("/api/openCoordinatorThread", "only shows it"),
        ("/api/openCoordinatorsV2NumbersPage", "only shows a page"),
        ("/api/dismissCoordinatorsV2Notice", "only hides a notice"),
    ];

    #[test]
    fn every_request_about_coordinators_is_refused_or_says_why_not() {
        let known: HashSet<&str> = include_str!("../protocol.rs")
            .split('"')
            .filter(|text| text.starts_with("/api/"))
            .collect();
        for path in CHANGES.iter().chain(CHAT_CHANGES) {
            assert!(known.contains(path), "{path} doesn't exist");
        }
        for path in known {
            let reads = path.starts_with("/api/read") || path.starts_with("/api/list");
            let kept = CHANGES.contains(&path) || OTHERS.iter().any(|(other, _)| *other == path);
            assert!(
                !path.contains("oordinator") || reads || kept,
                "add {path} to CHANGES, or to OTHERS with the reason"
            );
        }
    }

    #[test]
    fn a_request_names_a_chat_in_many_ways() {
        let of = |params: Value| named(&serde_json::json!({ "params": params }));
        let key = |session: &str| ("P1".to_string(), session.to_string());
        let params = serde_json::json!({
            "projectId": "P1", "sessionId": "G1",
            "fromProjectId": "P1", "fromSessionId": "G2",
            "coordinator": { "projectId": "P1", "sessionId": "G3" },
            "to": "S1a:P1:G4",
            "text": "see: this",
        });
        let named = of(params);
        assert_eq!(named.len(), 4);
        for session in ["G1", "G2", "G3", "G4"] {
            assert!(named.contains(&key(session)), "{session}");
        }
        assert!(of(serde_json::json!({ "projectId": "P1" })).is_empty());
    }

    #[test]
    fn a_status_card_is_a_change_and_a_list_is_none() {
        assert!(!only_reads("/api/sessionNeedsYou", Some("status")));
        assert!(only_reads("/api/sessionNeedsYou", Some("list")));
        assert!(only_reads("/api/coordinatorWork", Some("list")));
        assert!(!only_reads("/api/coordinatorWork", Some("transfer")));
        assert!(!only_reads("/api/killSession", None));
    }
}
