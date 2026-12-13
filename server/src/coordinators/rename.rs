//! `/api/renameCoordinatorThread`: a thread renames itself (`ghostex orchestrator rename-self`),
//! or its orchestrator renames it (`ghostex orchestrator rename`).

use serde_json::{json, Map, Value};

use super::records::{read_coordinator, read_thread, ThreadRecord};
use crate::domain::{DomainRepository, DomainStateError};

/// Explicit cross-computer session rename endpoint (title-only, never mutates cwd/agent/approval).
pub const RENAME_REMOTE_SESSION_ENDPOINT: &str = "/api/renameRemoteSession";
pub(crate) const RELAYED_MANAGEMENT_HEADER: &str = "x-ghostex-role-management-owner";
pub(crate) const RELAYED_RENAME_OWNER_HEADER: &str = "x-ghostex-relayed-rename-owner";
pub(crate) const RELAYED_RENAME_CHIEF_HEADER: &str = "x-ghostex-relayed-rename-chief";
pub(crate) const RELAYED_RENAME_OWNER_PARAM: &str = "_relayedRenameOwner";
pub(crate) const RELAYED_RENAME_CHIEF_PARAM: &str = "_relayedRenameChief";

/// Strips any client-supplied relayed rename markers and re-stamps them ONLY when a connected
/// `owner_issued` peer sent the matching relay header (route_http/dispatch.rs).
pub(crate) fn mark_relayed_rename_authority(
    caller: &crate::security::Principal,
    endpoint_path: &str,
    headers: &axum::http::HeaderMap,
    body: &mut Value,
) {
    if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
        params.remove(RELAYED_RENAME_OWNER_PARAM);
        params.remove(RELAYED_RENAME_CHIEF_PARAM);
    }
    if endpoint_path != RENAME_REMOTE_SESSION_ENDPOINT {
        return;
    }
    let crate::security::Principal::Peer { server_id, .. } = caller else {
        return;
    };
    if !crate::connected_computers::owner_issued(server_id) {
        return;
    }
    let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) else {
        return;
    };
    if headers
        .get(RELAYED_RENAME_OWNER_HEADER)
        .is_some_and(|v| v.as_bytes() == b"1")
    {
        params.insert(RELAYED_RENAME_OWNER_PARAM.into(), json!(true));
    } else if headers
        .get(RELAYED_RENAME_CHIEF_HEADER)
        .is_some_and(|v| v.as_bytes() == b"1")
    {
        params.insert(RELAYED_RENAME_CHIEF_PARAM.into(), json!(true));
    }
}

/// Metadata identifying which host handled a rename operation.
fn handled_by_host(server_id: &str) -> Value {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| server_id.to_string());
    json!({
        "serverId": server_id,
        "computerName": host,
    })
}

/// The longest thread title an orchestrator may give.
const THREAD_TITLE_MAX_CHARS: usize = 120;

/// CDXC:Coordinators 2026-10-24 DECISION:
/// User: "sub-threads under you should rename themselves to match the latest work they're doing ... make it actually work ... so the names stay current." Supersedes the 2026-10-14 wording (the user had picked "Let each thread rename itself when it starts a new task"; the user's own renames always win), which named a thread after the broad area of its task and put the rule only in the first brief, so threads hours later, often compacted, kept old names. A thread's title names its latest task in 3 to 6 words: the brief says so (brief.rs), and every message its own orchestrator sends it through `ghostex agents send` ends with `thread_title_reminder` naming its current title, so it renames itself with `ghostex orchestrator rename-self` (`selfRename`, `titleSource: "thread"`) before it starts a task the title does not describe. The orchestrator's own `ghostex orchestrator rename` stays as a quiet tool (`titleSource: "orchestrator"`), which the user approved for renaming the threads that already exist; the orchestrator does not rename threads on its own. Either way the title is written straight to the session, never typed into the agent as `/rename`, so the agent's auto-naming stays out of it and `keeps_its_given_title` keeps it. A thread the user renamed through a rename request (the sidebar's Rename, `ghostex rename-command` or `request-session-rename`, which leave `pendingAgentTitleRequestTitleSource: "user"`) is refused, keeps its name and gets no reminder. `ghostex rename-session` is a plain title write: it records `titleSource: "user"` (route_http/sessions.rs `with_direct_title_as_users`) but no rename request, so a thread renamed that way still renames itself (2026-11-25 correction; this note used to list `rename-session` as leaving the request mark, which it never did).
/// SEE-ALSO: server/src/coordinators/title.rs (`keeps_its_given_title`), server/src/agents/fork.rs (`request_session_rename`, where a user rename is recorded), server/src/ghostex_cli/coordinator/threads.rs (`rename`), server/src/coordinators/role.md.
pub fn rename_thread(
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> Result<(Value, (String, String)), DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return Err(DomainStateError::bad_request(
            "Renaming a thread needs projectId and sessionId.",
        ));
    };
    let self_rename = params.get("selfRename").and_then(Value::as_bool) == Some(true);
    let coordinator = (text("coordinatorProjectId"), text("coordinatorSessionId"));
    if !self_rename && (coordinator.0.is_none() || coordinator.1.is_none()) {
        return Err(DomainStateError::bad_request(
            "Renaming a thread needs the coordinator's coordinatorProjectId and coordinatorSessionId.",
        ));
    }
    let title = text("title")
        .filter(|title| !title.chars().any(char::is_control))
        .filter(|title| title.chars().count() <= THREAD_TITLE_MAX_CHARS)
        .ok_or_else(|| {
            DomainStateError::bad_request(format!(
                "Give the thread a one-line title of 1 to {THREAD_TITLE_MAX_CHARS} characters."
            ))
        })?;
    // The computer a rename came from, said by gxserver for a connected computer's call
    // (route_http/sessions.rs), never by the caller.
    let peer_server = text(super::SENDER_SERVER_ID_PARAM);
    if peer_server.is_some() && self_rename {
        return Err(DomainStateError::bad_request(
            "A thread renames itself on its own computer.",
        ));
    }
    // A thread of a coordinator on this computer; another computer never renames one of those,
    // whatever else the session carries (security review of #996, finding 4).
    let local_record = read_thread(db, &project_id, &session_id)?;
    if peer_server.is_some() && local_record.is_some() {
        return Err(DomainStateError::not_found(
            "That session is not a thread of this coordinator, so it was not renamed.",
        ));
    }
    let local_thread = match peer_server {
        Some(_) => None,
        None => local_record.filter(|thread| {
            self_rename
                || (coordinator.0.as_deref() == Some(thread.coordinator_project_id.as_str())
                    && coordinator.1.as_deref() == Some(thread.coordinator_session_id.as_str()))
        }),
    };
    // CDXC:Coordinators 2026-12-13 FIX:
    // GitHub #1604: both `coordinator rename` and `coordinator rename-self` previously refused a
    // coordinator (including a newly created successor) because coordinators live in `coordinators`,
    // not `coordinator_threads`. A coordinator on this computer may rename itself (via
    // `selfRename: true` or matching `coordinatorProjectId/SessionId == target`).
    let self_coordinator = peer_server.is_none()
        && local_thread.is_none()
        && read_coordinator(db, &project_id, &session_id)?.is_some()
        && (self_rename
            || (coordinator.0.as_deref() == Some(project_id.as_str())
                && coordinator.1.as_deref() == Some(session_id.as_str())));
    let session = repository.get_session(&project_id, &session_id)?;
    let remote_thread = local_thread.is_none()
        && !self_coordinator
        && session.as_ref().is_some_and(|session| {
            peer_may_rename(
                session,
                peer_server.as_deref(),
                self_rename,
                &coordinator,
                text("predecessorCoordinatorRef").as_deref(),
            )
        });
    if local_thread.is_none() && !self_coordinator && !remote_thread {
        return Err(DomainStateError::not_found(if self_rename {
            "This session is not a coordinator or a coordinator's thread, so rename-self does not apply."
        } else {
            "That session is not a thread of this coordinator, so it was not renamed."
        }));
    }
    let session = session
        .ok_or_else(|| DomainStateError::not_found("The thread's session no longer exists."))?;
    let current = session["title"].as_str().unwrap_or_default().to_string();
    if user_renamed(&session) {
        return Err(DomainStateError {
            code: "userRenamed",
            message: if self_rename {
                format!(
                    "The user renamed you to \"{current}\" themselves, so keep that name and do not rename yourself."
                )
            } else {
                format!(
                    "The user renamed this thread to \"{current}\" themselves, so it keeps that name. Ask the user if it should change."
                )
            },
        });
    }
    let key = (project_id.clone(), session_id.clone());
    let host_info = handled_by_host(repository.server_id.as_str());
    if current == title {
        return Ok((
            json!({
                "changed": false,
                "title": title,
                "previousTitle": current,
                "handledByHost": host_info,
            }),
            key,
        ));
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    runtime.insert(
        "titleSource".into(),
        json!(if self_coordinator {
            "orchestrator"
        } else if self_rename {
            "thread"
        } else {
            "orchestrator"
        }),
    );
    repository.update_session(
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "title": title,
            "runtimeSettings": runtime,
        })
        .as_object()
        .expect("object literal"),
    )?;
    Ok((
        json!({
            "changed": true,
            "title": title,
            "previousTitle": current,
            "handledByHost": host_info,
        }),
        key,
    ))
}

/// `/api/renameRemoteSession`: explicit title-only session rename authorized for Owner/Device/
/// LocalAgent, Chief (`SessionRole::Head` relayed from an owner-issued peer), or an owning
/// coordinator / verified successor. Never modifies `cwd`, `agentId`, launch settings, approval
/// level, or GBot ownership markers, and reports `handledByHost` so callers know which computer
/// performed the rename (GitHub #1604).
pub fn rename_remote_session(
    repository: &DomainRepository<'_>,
    _db: &rusqlite::Connection,
    params: &Map<String, Value>,
    allow_user_override: bool,
    authorized_as_head_or_owner: bool,
) -> Result<(Value, (String, String)), DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return Err(DomainStateError::bad_request(
            "Renaming a session needs projectId and sessionId.",
        ));
    };
    let title = text("title")
        .filter(|title| !title.chars().any(char::is_control))
        .filter(|title| title.chars().count() <= THREAD_TITLE_MAX_CHARS)
        .ok_or_else(|| {
            DomainStateError::bad_request(format!(
                "Give the session a one-line title of 1 to {THREAD_TITLE_MAX_CHARS} characters."
            ))
        })?;
    let session = repository
        .get_session(&project_id, &session_id)?
        .ok_or_else(|| {
            DomainStateError::not_found("That session does not exist on this computer.")
        })?;

    if !authorized_as_head_or_owner {
        // Non-owner/non-Chief remote caller must match this session's remote coordinator owner
        // (or a verified predecessor ref from an active/committed handoff).
        let peer_server = text(super::SENDER_SERVER_ID_PARAM);
        let coordinator = (text("coordinatorProjectId"), text("coordinatorSessionId"));
        let ok = peer_may_rename(
            &session,
            peer_server.as_deref(),
            false,
            &coordinator,
            text("predecessorCoordinatorRef").as_deref(),
        );
        if !ok {
            return Err(DomainStateError {
                code: "forbidden",
                message: "Only the owner, Ghostex AI (Chief), or this session's coordinator can rename it remotely.".to_string(),
            });
        }
    }

    let current = session["title"].as_str().unwrap_or_default().to_string();
    if user_renamed(&session) && !allow_user_override {
        return Err(DomainStateError {
            code: "userRenamed",
            message: format!(
                "The user renamed this session to \"{current}\" themselves, so it keeps that name."
            ),
        });
    }
    let key = (project_id.clone(), session_id.clone());
    let host_info = handled_by_host(repository.server_id.as_str());
    if current == title {
        return Ok((
            json!({
                "changed": false,
                "projectId": project_id,
                "sessionId": session_id,
                "title": title,
                "previousTitle": current,
                "handledByHost": host_info,
            }),
            key,
        ));
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    runtime.insert(
        "titleSource".into(),
        json!(if allow_user_override {
            "user"
        } else {
            "orchestrator"
        }),
    );
    repository.update_session(
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "title": title,
            "runtimeSettings": runtime,
        })
        .as_object()
        .expect("object literal"),
    )?;
    Ok((
        json!({
            "changed": true,
            "projectId": project_id,
            "sessionId": session_id,
            "title": title,
            "previousTitle": current,
            "handledByHost": host_info,
        }),
        key,
    ))
}

/// True when the user renamed this session themselves, so its name is theirs to change.
fn user_renamed(session: &Value) -> bool {
    session
        .pointer("/runtimeSettings/pendingAgentTitleRequestTitleSource")
        .and_then(Value::as_str)
        == Some("user")
}

/*
CDXC:Coordinators 2026-12-01 FIX:
GitHub #965: a thread a coordinator on another computer started here (`start-thread --computer`) could not rename itself ("This session is not a coordinator's thread"), and its coordinator could not rename it: this computer keeps no thread record for it, only the coordinator the create named (`remoteCoordinatorThreadOf`, launch_env.rs). That field now counts as the thread link for a rename. The thread itself may `rename-self` here, as a thread of a coordinator here may. Another computer (a peer, `senderServerId` set by gxserver from its token) may rename it only when the field names a coordinator on that very computer and the request names the same coordinator, so a connected computer reaches only the sessions its own coordinators started here: never this computer's own threads or sessions, never another computer's threads, and never a self rename. Its relay already passed the call on only from that coordinator's own session (connected_computers/thread_scope.rs). The user's own rename still wins (`user_renamed`).
*/
/// Whether a rename may treat `session`, which no coordinator here keeps as a thread, as the thread
/// of the coordinator on another computer that started it.
fn peer_may_rename(
    session: &Value,
    peer_server: Option<&str>,
    self_rename: bool,
    coordinator: &(Option<String>, Option<String>),
    _predecessor_ref: Option<&str>,
) -> bool {
    let Some(started_by) = super::remote_coordinator_of_session(session) else {
        return false;
    };
    match (peer_server, coordinator) {
        (None, _) => self_rename,
        (Some(server_id), (Some(project_id), Some(session_id))) => {
            if started_by
                == crate::ids::create_global_session_ref(server_id, project_id, session_id)
            {
                return true;
            }
            false
        }
        _ => false,
    }
}

/// The line `ghostex agents send` adds under an orchestrator's message to one of its threads.
pub fn thread_title_reminder(title: &str) -> String {
    let title: String = title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!(
        "Your title is \"{}\". If this message starts a task that title does not describe, rename yourself first: `ghostex coordinator rename-self \"<3 to 6 words>\"`. If it answers that the user renamed you, keep that name.",
        title.trim()
    )
}

/// The reminder for a message from `sender` to the session `session`, whose thread record (if it
/// is a thread) is `thread`: only for a thread of that very orchestrator, and never for a thread
/// the user renamed.
pub fn thread_title_reminder_for(
    thread: Option<&ThreadRecord>,
    sender: (&str, &str),
    session: &Value,
) -> Option<String> {
    let thread = thread?;
    if (
        thread.coordinator_project_id.as_str(),
        thread.coordinator_session_id.as_str(),
    ) != sender
        || user_renamed(session)
    {
        return None;
    }
    Some(thread_title_reminder(
        session["title"].as_str().unwrap_or_default(),
    ))
}

/// `/api/coordinatorThreadTitleReminder`: `{ "reminder": <text or null> }` for a message the
/// session `senderProjectId`/`senderSessionId` is about to send to `projectId`/`sessionId`.
pub fn read_thread_title_reminder(
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    let (sender_project_id, sender_session_id) = (text("senderProjectId"), text("senderSessionId"));
    let thread = read_thread(db, &project_id, &session_id)?;
    let reminder = match &thread {
        Some(_) => repository
            .get_session(&project_id, &session_id)?
            .and_then(|session| {
                thread_title_reminder_for(
                    thread.as_ref(),
                    (sender_project_id.as_str(), sender_session_id.as_str()),
                    &session,
                )
            }),
        None => None,
    };
    // Only the lines of its rules that changed since it got them, from its own coordinator
    // (thread_rules.rs, Q400 "Tell threads").
    let rules = match &thread {
        Some(record)
            if (
                record.coordinator_project_id.as_str(),
                record.coordinator_session_id.as_str(),
            ) == (sender_project_id.as_str(), sender_session_id.as_str()) =>
        {
            super::thread_rules_note(
                db,
                &(project_id.clone(), session_id.clone()),
                &(sender_project_id.clone(), sender_session_id.clone()),
            )?
        }
        _ => None,
    };
    let reminder = match (reminder, rules) {
        (Some(reminder), Some(rules)) => Some(format!("{rules}\n\n{reminder}")),
        (reminder, rules) => reminder.or(rules),
    };
    Ok(json!({ "reminder": reminder }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread() -> ThreadRecord {
        ThreadRecord {
            project_id: "P1".into(),
            session_id: "T1".into(),
            coordinator_project_id: "P1".into(),
            coordinator_session_id: "C1".into(),
            task: "task".into(),
            resolved_at: None,
            last_resolved_at: None,
            observed_working: false,
            reported_at: None,
            reported_prompt_key: None,
            last_report: None,
            last_note: None,
            last_note_at: None,
            pending_message: None,
            pending_message_at: None,
            pending_message_send_id: None,
            closed_with_coordinator_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn reminds_a_thread_of_its_own_orchestrator() {
        let session = json!({ "title": "Accounts page mockups" });
        assert_eq!(
            thread_title_reminder_for(Some(&thread()), ("P1", "C1"), &session).as_deref(),
            Some(
                "Your title is \"Accounts page mockups\". If this message starts a task that title does not describe, rename yourself first: `ghostex coordinator rename-self \"<3 to 6 words>\"`. If it answers that the user renamed you, keep that name."
            )
        );
    }

    #[test]
    fn leaves_a_user_renamed_thread_alone() {
        let session = json!({
            "title": "My name",
            "runtimeSettings": { "pendingAgentTitleRequestTitleSource": "user" },
        });
        assert_eq!(
            thread_title_reminder_for(Some(&thread()), ("P1", "C1"), &session),
            None
        );
    }

    #[test]
    fn leaves_messages_from_anyone_else_alone() {
        let session = json!({ "title": "Accounts page mockups" });
        assert_eq!(
            thread_title_reminder_for(Some(&thread()), ("P1", "C2"), &session),
            None
        );
        assert_eq!(
            thread_title_reminder_for(Some(&thread()), ("P2", "C1"), &session),
            None
        );
        assert_eq!(
            thread_title_reminder_for(None, ("P1", "C1"), &session),
            None
        );
    }
}
