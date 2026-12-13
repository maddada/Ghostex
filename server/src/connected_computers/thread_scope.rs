//! Which remote threads a caller here may add and remove links on: the relay's rule for the two
//! endpoints that act on one session of another computer by its ids (`ghostex link add|remove
//! --session <ref>`), and the same rule for a standing role and `ghostex coordinator rename`.

use rusqlite::Connection;
use serde_json::Value;

use crate::security::{Capability, Principal};

/// The endpoints [`refusal`] judges. Both are peer endpoints (scope.rs).
pub(crate) const THREAD_LINK_ENDPOINTS: &[&str] =
    &["/api/addSessionLink", "/api/removeSessionLink"];

/*
CDXC:SessionLinks 2026-11-08 FIX:
GitHub #497: the coordinator playbook has a coordinator link each thread to its PR, and for a thread on another computer the relay refused it. The other computer cannot tell whose thread a session is (a coordinator's threads there are linked on the coordinator's own computer, `coordinator_remote_threads`), and a peer token names only the computer. So the check is made here, before the request leaves: a coordinator session may link or unlink only the remote threads linked to it; the token file (the CLI in the user's terminal) keeps thread management of any coordinator's threads (decision 3A of #495); the owner's own session may do either on any session; any other session, an agent that is no coordinator included, nothing.
SEE-ALSO: server/src/server/security_gates.rs (`coordinator_refusal`, the same rule for threads on this computer).
*/
/// Why `caller` may not call `endpoint` on the session in `body` on computer `server_id`, or
/// `None` when it may.
pub(crate) fn refusal(
    db: Option<&Connection>,
    caller: &Principal,
    server_id: &str,
    endpoint: &str,
    body: &[u8],
) -> Option<&'static str> {
    if endpoint == crate::agents::standing_role::SESSION_STANDING_ROLE_ENDPOINT {
        return standing_role_refusal(db, caller, server_id, body);
    }
    if endpoint == crate::coordinators::RENAME_THREAD_ENDPOINT {
        return rename_refusal(db, caller, server_id, body);
    }
    if endpoint == crate::coordinators::RENAME_REMOTE_SESSION_ENDPOINT {
        return remote_session_rename_refusal(db, caller, server_id, body);
    }
    if !THREAD_LINK_ENDPOINTS.contains(&endpoint) {
        return None;
    }
    if caller.is_owner_device() {
        return None;
    }
    let ids = session_ids(body);
    let thread = db.and_then(|db| {
        let (project_id, session_id) = ids?;
        crate::coordinators::read_remote_thread(
            db,
            &(server_id.to_string(), project_id, session_id),
        )
        .ok()
        .flatten()
    });
    let Some(thread) = thread else {
        return Some(
            "Links can only be changed on a thread that a coordinator here started on that computer.",
        );
    };
    match caller {
        // Its coordinator by the thread's own record, not by the token's role: a session promoted
        // to coordinator (Make Coordinator) keeps the role it started with until it restarts, and
        // was refused here on its own threads (GitHub #554).
        Principal::Session {
            project_id,
            session_id,
            ..
        } if thread.coordinator_key() == (project_id.clone(), session_id.clone()) => None,
        Principal::Session { .. } => Some("A session can only manage its own threads."),
        other if other.has(Capability::ManageAnyThreads) => None,
        _ => Some("Only a coordinator can change the links of its own threads."),
    }
}

/// The project and session a request names (`params.projectId`, `params.sessionId`).
pub(super) fn session_ids(body: &[u8]) -> Option<(String, String)> {
    let body: Value = serde_json::from_slice(body).ok()?;
    let params = body.get("params")?;
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some((text("projectId")?, text("sessionId")?))
}

/// Why `caller` may not send a create to another computer that names, as the coordinator that
/// started the new session, the coordinators it names (security review of #996, finding 4): a
/// session names only itself (`start-thread --computer` from its own session), the user's own doors
/// any coordinator on this computer, anyone else none.
pub(crate) fn create_marker_refusal(
    caller: &Principal,
    server_id_here: &str,
    endpoint: &str,
    body: &[u8],
) -> Option<&'static str> {
    if !crate::coordinators::SESSION_CREATE_ENDPOINTS.contains(&endpoint) {
        return None;
    }
    // Read as the other computer reads it (`read_json_body` trims it first), and a body that
    // cannot be read here is not passed on at all.
    let Some(body) = std::str::from_utf8(body)
        .ok()
        .and_then(|body| serde_json::from_str::<Value>(body.trim()).ok())
    else {
        return Some("That request could not be read, so it was not sent.");
    };
    let named = crate::coordinators::named_remote_coordinators(&body);
    let allowed = |reference: &String| match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            *reference
                == crate::ids::create_global_session_ref(server_id_here, project_id, session_id)
        }
        other => {
            other.has(Capability::ManageAnyThreads)
                && reference.split(':').next() == Some(server_id_here)
        }
    };
    (!named.iter().all(allowed))
        .then_some("A session can only start threads on another computer for itself.")
}

/// `ghostex coordinator rename <thread on that computer>` (GitHub #965): passed on only for a
/// thread a coordinator here started there, from that coordinator's own session (or the user's own
/// doors), naming that coordinator. A thread renames itself on its own computer (`rename-self`),
/// so a self rename never leaves.
fn rename_refusal(
    db: Option<&Connection>,
    caller: &Principal,
    server_id: &str,
    body: &[u8],
) -> Option<&'static str> {
    let params = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| body.get("params").cloned())
        .unwrap_or_default();
    if params.get("selfRename").and_then(Value::as_bool) == Some(true) {
        return Some(
            "A thread renames itself on its own computer: ghostex coordinator rename-self.",
        );
    }
    let named = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let named_coordinator = (named("coordinatorProjectId"), named("coordinatorSessionId"));
    let thread = db.and_then(|db| {
        let (project_id, session_id) = session_ids(body)?;
        crate::coordinators::read_remote_thread(
            db,
            &(server_id.to_string(), project_id, session_id),
        )
        .ok()
        .flatten()
    });
    let Some(thread) = thread.filter(|thread| thread.coordinator_key() == named_coordinator) else {
        return Some("That session is not a thread of this coordinator, so it was not renamed.");
    };
    match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } if thread.coordinator_key() == (project_id.clone(), session_id.clone()) => None,
        Principal::Session { .. } => Some("A session can only rename its own threads."),
        other if other.has(Capability::ManageAnyThreads) => None,
        _ => Some("Only a coordinator can rename its own threads."),
    }
}

/// Explicit remote session rename (`/api/renameRemoteSession`, GitHub #1604): allowed for the
/// owner (`is_users_own_caller`), Chief (`SessionRole::Head`), or the coordinator that owns the
/// remote thread on `server_id`. Ordinary agents and worker threads are refused.
fn remote_session_rename_refusal(
    db: Option<&Connection>,
    caller: &Principal,
    server_id: &str,
    body: &[u8],
) -> Option<&'static str> {
    if caller.is_users_own_caller()
        || matches!(
            caller,
            Principal::Session {
                role: crate::security::SessionRole::Head,
                ..
            }
        )
    {
        return None;
    }
    rename_refusal(db, caller, server_id, body)
}

/// Standing role relay rule: owner devices and the user's own terminal (`LocalAgent`) may reach
/// ordinary remote sessions (the receiving gxserver still blocks coordinators, Chief and GBot API
/// chats from peers). A local agent session (`Principal::Session`) may read (`show`) across
/// computers, but may `set` or `clear` only on its own remote coordinator threads.
fn standing_role_refusal(
    db: Option<&Connection>,
    caller: &Principal,
    server_id: &str,
    body: &[u8],
) -> Option<&'static str> {
    if matches!(
        caller,
        Principal::Owner { .. } | Principal::Device { .. } | Principal::LocalAgent
    ) {
        return None;
    }
    let op = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| {
            body.pointer("/params/op")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let Principal::Session {
        project_id: caller_project,
        session_id: caller_session,
        ..
    } = caller
    else {
        return Some("Only the user or an agent session can read or change a standing role.");
    };
    if op == "show" {
        return None;
    }
    let ids = session_ids(body);
    let thread = db.and_then(|db| {
        let (project_id, session_id) = ids?;
        crate::coordinators::read_remote_thread(
            db,
            &(server_id.to_string(), project_id, session_id),
        )
        .ok()
        .flatten()
    });
    match thread {
        Some(thread)
            if thread.coordinator_key() == (caller_project.clone(), caller_session.clone()) =>
        {
            None
        }
        _ => Some(
            "A session can only change the standing role of its own remote threads on another computer.",
        ),
    }
}
