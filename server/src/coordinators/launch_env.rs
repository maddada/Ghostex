//! The variables that tell a session's agent, at launch, that it is a coordinator or one of its
//! threads (`GHOSTEX_COORDINATOR_ROLE`, `GHOSTEX_COORDINATOR_SESSION`).
//!
//! CDXC:Coordinators 2026-11-07 WHY:
//! Issue #463: a reporter runs every agent through a launch wrapper that starts coordinator threads
//! with fewer add-ons (MCP servers, plugins) and leaves the sessions they start themselves alone. At
//! launch nothing told the wrapper which one it was: the thread link reaches the session list about
//! 250 ms after the agent starts, and a thread's environment matched a hand-started session's. The
//! user's condition was "only implement this if it's safe and is unlikely to cause regressions for
//! other users", so this only adds two variables to the agent's environment and changes nothing about
//! how threads are linked, reported or listed.
//! They are worked out from the coordinator records each time the session's terminal starts (a fresh
//! launch, a wake, a restart), never stored on the session, so an unlinked thread loses them at its
//! next start and a resolved thread that is reopened gets them again. gxserver strips both from what
//! its own sessions inherit (zmx/env.rs), so a gxserver started from a thread passes neither on.
//! CDXC:Coordinators 2026-11-09 FIX: GitHub #523: a thread a coordinator started on another
//! computer (`start-thread --computer`) got neither variable, so the same launch wrapper could not
//! tell it from that computer's own sessions. That computer keeps no record of the link, but
//! `start-thread --computer` already names the coordinator on the create
//! (`REMOTE_COORDINATOR_THREAD_OF_PARAM`, now for a plain session as well as a worktree one) and the
//! session keeps it (`REMOTE_COORDINATOR_THREAD_KEY`), so each start there reads it from the session
//! and exports `GHOSTEX_COORDINATOR_ROLE=thread` plus `GHOSTEX_COORDINATOR_SESSION=<the
//! coordinator's global ref on the computer that started it>`, the same value a local thread gets
//! (it names the coordinator, not a session on that computer). No new remote API: both fields ride
//! on the existing create calls, and a gxserver that predates this simply never sets them.
//! SEE-ALSO: server/src/zmx/provider.rs (`start_session_provider`, the one place an agent's terminal
//! starts), server/src/zmx/scripts.rs and scripts_windows.rs (the exports),
//! server/src/ghostex_cli/coordinator/threads.rs (`start_thread`, which names the coordinator for a
//! worktree thread whose terminal starts before its link is written).

use rusqlite::Connection;

use super::records::{read_coordinator, read_thread};

/// `coordinator` for a coordinator's own agent, `thread` for a thread's.
pub const COORDINATOR_ROLE_ENV: &str = "GHOSTEX_COORDINATOR_ROLE";
/// `v2` for a Coordinator v2 session's own agent, omitted for v1 coordinators and non-coordinators.
pub const COORDINATOR_GENERATION_ENV: &str = "GHOSTEX_COORDINATOR_GENERATION";
/// A thread's coordinator, as its global session ref (`S1:P1abc:G1abc`).
pub const COORDINATOR_SESSION_ENV: &str = "GHOSTEX_COORDINATOR_SESSION";

/// Marks a worker outside the coordinator's direct thread links, such as a lead's worker or a subworker.
pub(crate) const WORKER_SESSION_ENV: &str = "GHOSTEX_WORKER_SESSION";
/// A worktree subworker can start before its link exists. Its create route sets this for that launch.
pub(crate) const WORKER_SESSION_PARAM: &str = "launchAsSubworker";

pub(crate) fn launched_as_worker() -> bool {
    std::env::var(COORDINATOR_ROLE_ENV).as_deref() == Ok("thread")
        || std::env::var(WORKER_SESSION_ENV).as_deref() == Ok("1")
}

pub(crate) fn is_worker_session(db: &Connection, session: &serde_json::Value) -> bool {
    let (Some(project), Some(id)) = (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return false;
    };
    super::started_as_thread(session)
        || session["runtimeSettings"][crate::agents::codex_lean::LEAD_WORKER_KEY] == true
        || read_thread(db, project, id).is_ok_and(|thread| thread.is_some())
        || crate::agents::subworker_links::read_subworker_link(db, "", project, id).is_some()
}

/// The request param naming the coordinator (its global ref) of a thread whose terminal starts in
/// the same request that creates it, before `start-thread` links it (`createWorktreeSession`). It
/// counts for that one start only and is never stored.
pub const COORDINATOR_THREAD_OF_PARAM: &str = "coordinatorThreadOf";

/// The `createWorktreeSession` param naming the coordinator (its global ref) on another computer
/// that started this thread (a worktree thread through this param, a plain one through the same key
/// in the create's `runtimeSettings`). Unlike `COORDINATOR_THREAD_OF_PARAM` it is not for one start
/// only (that computer keeps no record of the link, issue #463): it is kept on the session as
/// `REMOTE_COORDINATOR_THREAD_KEY`, which gives every start of its agent the thread markers
/// (`remote_coordinator_of_session`, #523) and its folder-trust question the answer a local
/// thread's gets (`coordinator_thread_folder_trusted`).
pub const REMOTE_COORDINATOR_THREAD_OF_PARAM: &str = "remoteCoordinatorThreadOf";
/// The session's runtime setting holding `REMOTE_COORDINATOR_THREAD_OF_PARAM`.
pub const REMOTE_COORDINATOR_THREAD_KEY: &str = "remoteCoordinatorThreadOf";

/// The coordinator (its global ref on the computer that started it) a thread on THIS computer was
/// started by from another computer, as the session keeps it (`REMOTE_COORDINATOR_THREAD_KEY`).
/// `None` for every other session, and for a thread started by a gxserver that predates the key.
pub fn remote_coordinator_of_session(session: &serde_json::Value) -> Option<String> {
    session
        .pointer(&format!("/runtimeSettings/{REMOTE_COORDINATOR_THREAD_KEY}"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|reference| !reference.is_empty())
        .map(str::to_string)
}

/// The endpoints that create a session and may name the coordinator on another computer that
/// started it (`REMOTE_COORDINATOR_THREAD_OF_PARAM`, or `REMOTE_COORDINATOR_THREAD_KEY` in its
/// `runtimeSettings`).
pub const SESSION_CREATE_ENDPOINTS: &[&str] = &[
    "/api/createSession",
    "/api/createAgentSession",
    "/api/createWorktreeSession",
];

/// Every coordinator ref a create request names as the one that started the new session, wherever
/// in the request it sits.
pub fn named_remote_coordinators(body: &serde_json::Value) -> Vec<String> {
    fn walk(value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    if key == REMOTE_COORDINATOR_THREAD_KEY
                        || key == REMOTE_COORDINATOR_THREAD_OF_PARAM
                    {
                        found.push(value.as_str().unwrap_or("?").trim().to_string());
                    } else {
                        walk(value, found);
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(body, &mut found);
    found.retain(|reference| !reference.is_empty());
    found
}

/*
CDXC:Coordinators 2026-12-01 FIX:
Security review of #996, finding 4: a connected computer could create a session here that names a coordinator on a third computer as the one that started it, and this computer would then send that session's notes to the third computer as its own. A create from a connected computer may name only a coordinator on that very computer (its server id from its token); the relay there lets a session name only itself (connected_computers/thread_scope.rs `create_marker_refusal`).
*/
/// Why a create from the connected computer `peer_server_id` may not name the coordinators it
/// names, or `None`.
pub fn peer_create_refusal(peer_server_id: &str, body: &serde_json::Value) -> Option<&'static str> {
    let its_own = |reference: &String| {
        let parts: Vec<&str> = reference.split(':').collect();
        matches!(parts.as_slice(), [server, project, session]
            if *server == peer_server_id && !project.is_empty() && !session.is_empty())
    };
    (!named_remote_coordinators(body).iter().all(its_own))
        .then_some("A connected computer can only start threads here for its own coordinators.")
}

/// The coordinator variables for the agent of session `project_id`/`session_id`, from the
/// coordinator records as they are now. `resolve_global_ref` answers a coordinator session's global
/// ref; `thread_of` is a just-created thread's coordinator ref (`COORDINATOR_THREAD_OF_PARAM`).
/// Empty for every other session, and whenever the records cannot be read: a launch never fails
/// over these.
pub fn coordinator_launch_environment(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    thread_of: Option<&str>,
    resolve_global_ref: impl Fn(&str, &str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    if matches!(read_coordinator(db, project_id, session_id), Ok(Some(_))) {
        let mut environment = vec![(COORDINATOR_ROLE_ENV, "coordinator".to_string())];
        let key = (project_id.to_string(), session_id.to_string());
        if super::v2_rollout::is_coordinator_v2(db, &key) {
            environment.push((COORDINATOR_GENERATION_ENV, "v2".to_string()));
        }
        return environment;
    }
    let coordinator_ref = match read_thread(db, project_id, session_id) {
        Ok(Some(thread)) => Some(resolve_global_ref(
            &thread.coordinator_project_id,
            &thread.coordinator_session_id,
        )),
        _ => thread_of
            .map(str::trim)
            .filter(|reference| !reference.is_empty())
            .map(|reference| Some(reference.to_string())),
    };
    let Some(coordinator_ref) = coordinator_ref else {
        return Vec::new();
    };
    let mut environment = vec![(COORDINATOR_ROLE_ENV, "thread".to_string())];
    if let Some(reference) = coordinator_ref.filter(|reference| !reference.is_empty()) {
        environment.push((COORDINATOR_SESSION_ENV, reference));
    }
    environment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::{
        insert_coordinator, link_thread, set_thread_resolved, unlink_thread,
    };

    fn db() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        insert_coordinator(&db, "P1", "C1", "", "").unwrap();
        db
    }

    fn env(
        db: &Connection,
        session_id: &str,
        thread_of: Option<&str>,
    ) -> Vec<(&'static str, String)> {
        coordinator_launch_environment(db, "P1", session_id, thread_of, |project, session| {
            Some(format!("S1:{project}:{session}"))
        })
    }

    #[test]
    fn a_coordinator_is_told_it_is_one() {
        assert_eq!(
            env(&db(), "C1", None),
            vec![(COORDINATOR_ROLE_ENV, "coordinator".to_string())]
        );
    }

    #[test]
    fn a_thread_names_its_coordinator_until_it_is_unlinked() {
        let db = db();
        link_thread(&db, "P1", "T1", "P1", "C1", "task").unwrap();
        let thread = vec![
            (COORDINATOR_ROLE_ENV, "thread".to_string()),
            (COORDINATOR_SESSION_ENV, "S1:P1:C1".to_string()),
        ];
        assert_eq!(env(&db, "T1", None), thread);
        // Resolved and reopened: still its coordinator's thread.
        set_thread_resolved(&db, "P1", "T1", true).unwrap();
        assert_eq!(env(&db, "T1", None), thread);
        // Unlinked: its next start is an ordinary session's.
        assert!(unlink_thread(&db, "P1", "T1").unwrap());
        assert!(env(&db, "T1", None).is_empty());
    }

    #[test]
    fn a_session_a_person_starts_gets_neither() {
        assert!(env(&db(), "S9", None).is_empty());
    }

    #[test]
    fn a_worktree_thread_started_before_its_link_takes_the_named_coordinator() {
        assert_eq!(
            env(&db(), "T2", Some("S1:P1:C1")),
            vec![
                (COORDINATOR_ROLE_ENV, "thread".to_string()),
                (COORDINATOR_SESSION_ENV, "S1:P1:C1".to_string()),
            ]
        );
        assert!(env(&db(), "T2", Some(" ")).is_empty());
    }

    #[test]
    fn a_thread_whose_coordinator_ref_is_unknown_still_has_its_role() {
        let db = db();
        link_thread(&db, "P1", "T1", "P1", "C1", "task").unwrap();
        assert_eq!(
            coordinator_launch_environment(&db, "P1", "T1", None, |_, _| None),
            vec![(COORDINATOR_ROLE_ENV, "thread".to_string())]
        );
    }
}
