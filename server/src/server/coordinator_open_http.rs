//! `/api/openCoordinatorThread`: a row of a coordinator's Threads panel was clicked.
//!
//! CDXC:Coordinators 2026-10-08 WHY:
//! The user: "when I click on this session in the threads list ... it's not opening it". Most of a coordinator's threads are resolved and their sessions closed (`stopped`), and a closed session has no live terminal or chat to open, so the click must resume it first. Each client used to decide that on its own: the desktop and the phone woke a `stopped` row and the web build never did, so a click there showed a dead transcript. gxserver now decides once for every client: it checks the thread belongs to the coordinator whose chat asks, resumes its session when it is closed (the same `/api/wakeSession` `ghostex coordinator reopen` uses), and only then does the chat core ask its host to focus it. Opening a thread does not reopen its task: the thread stays resolved, so the coordinator is not sent its reports again (`ghostex coordinator reopen` does that on purpose).
//! SEE-ALSO: packages/gx-chat-core/src/extras/coordinator_threads.rs (`open_thread`, the call and the focus that follows), apps/desktop/src/app/session_chat_fork_branches.rs, apps/gpui-web/src/app/chat_host.rs and apps/mobile/app/src/chat/native/NativeChatScreen.tsx (the focus).

use super::*;

use crate::coordinators::{list_remote_threads_for, read_thread};

pub(crate) async fn handle_open_coordinator_thread_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: Value,
) -> RoutedResponse {
    let worker_state = state.clone();
    let worker_endpoint = endpoint_path.clone();
    let worker_request_id = request_id.clone();
    match tokio::task::spawn_blocking(move || {
        let wake_request_id = worker_request_id.clone();
        handle_domain_http_blocking(
            &worker_state,
            worker_endpoint,
            worker_request_id,
            &body,
            |repository, db, params, _| {
                open_thread(&worker_state, repository, db, params, wake_request_id)
            },
        )
    })
    .await
    {
        Ok(response) => response,
        Err(error) => domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError::corrupt_state(format!("openCoordinatorThread failed: {error}")),
        ),
    }
}

fn param<'a>(params: &'a Map<String, Value>, key: &str) -> Result<&'a str, DomainStateError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))
}

/// `projectId`/`sessionId` name the coordinator (the chat that asks), `threadProjectId`/
/// `threadSessionId` the thread. Answers `{projectId, sessionId, resumed}` for the thread. With `read` (added 2026-12-28) no agent is
/// started.
fn open_thread(
    state: &AppState,
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
    request_id: String,
) -> std::result::Result<Value, DomainStateError> {
    let coordinator = (
        param(params, "projectId")?.to_string(),
        param(params, "sessionId")?.to_string(),
    );
    // The jump from an Inbox item to its sender (gx-chat-core extras/inbox_sender.rs): a closed one
    // comes back asleep, to be read; the next message sent to it starts its agent.
    let read = params.get("read") == Some(&Value::Bool(true));
    let project_id = param(params, "threadProjectId")?;
    let session_id = param(params, "threadSessionId")?;
    let server_id = params
        .get("threadServerId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|server_id| !server_id.is_empty() && *server_id != repository.server_id);
    let local = match server_id {
        Some(_) => None,
        None => read_thread(db, project_id, session_id)?
            .filter(|thread| thread.coordinator_key() == coordinator)
            .map(|thread| (thread.project_id, thread.session_id))
            .or_else(|| {
                crate::agents::lead_links::read_lead_link(db, project_id, session_id)
                    .ok()
                    .flatten()
                    .filter(|link| link.lead_key() == coordinator)
                    .map(|link| (link.project_id, link.session_id))
            })
            .or_else(|| {
                crate::agents::subworker_links::is_subworker_under(
                    db,
                    "",
                    project_id,
                    session_id,
                    &coordinator,
                )
                .then(|| (project_id.to_string(), session_id.to_string()))
            }),
    };
    let Some((thread_project_id, thread_session_id)) = local else {
        // A subworker on another computer.
        if let Some(subworker) = crate::agents::subworker_links::list_subworker_links(db)
            .into_iter()
            .find(|link| {
                link.is_remote()
                    && link.project_id == project_id
                    && link.session_id == session_id
                    && server_id.is_none_or(|server_id| link.server_id == server_id)
                    && crate::agents::subworker_links::is_subworker_under(
                        db,
                        &link.server_id,
                        project_id,
                        session_id,
                        &coordinator,
                    )
            })
        {
            return open_remote_thread(
                subworker.server_id,
                subworker.project_id,
                subworker.session_id,
                subworker.state == "closed",
                read,
            );
        }
        // A client that sends no server id (the phone, an older build) still finds a thread on
        // another computer by its ids.
        let remote = list_remote_threads_for(db, &coordinator)?
            .into_iter()
            .find(|thread| {
                thread.project_id == project_id
                    && thread.session_id == session_id
                    && server_id.is_none_or(|server_id| thread.server_id == server_id)
            })
            .ok_or_else(|| {
                DomainStateError::not_found("That session is not a thread of this coordinator.")
            })?;
        let closed = remote.state() == "closed";
        return open_remote_thread(
            remote.server_id,
            remote.project_id,
            remote.session_id,
            closed,
            read,
        );
    };
    let session = repository
        .get_session(&thread_project_id, &thread_session_id)?
        .ok_or_else(|| DomainStateError::not_found("That thread's session no longer exists."))?;
    let closed = session.get("lifecycleState").and_then(Value::as_str) == Some("stopped");
    if closed {
        let mut wake = Map::new();
        wake.insert("projectId".into(), json!(thread_project_id));
        wake.insert("sessionId".into(), json!(thread_session_id));
        if read {
            wake.insert("asleep".into(), json!(true));
        }
        let woken = dispatch_zmx_lifecycle_http_blocking(
            state,
            "/api/wakeSession".to_string(),
            request_id,
            wake,
        );
        if !woken.response.status().is_success() {
            return Err(DomainStateError::corrupt_state(
                "The thread's session could not be resumed. Try `ghostex coordinator reopen` for it.",
            ));
        }
    } else if crate::coordinators::waits_only_on_bare_attention(&session) {
        /*
        CDXC:Coordinators 2026-12-03 WHY:
        User (thread G9owk): "I see approval needed here but it doesn't actually show any approval when I click on that when I go to the other thread there's no approval there". A thread in attention with no card, question, screen prompt or usage limit is reported as "waiting for someone to look at its screen" and listed in Needs you as "Approval needed", and nothing cleared it: the phone opens a thread from that row through this endpoint, which never acknowledged it (its sidebar and terminal taps do), so the row stayed after the user had looked and found nothing. Opening the thread is that look, so it acknowledges the attention the way a sidebar click does, on every client. A thread with a stored card, a question or a screen prompt keeps waiting: those are read from their own records, not from this attention.
        */
        let mut acknowledge = Map::new();
        acknowledge.insert("projectId".into(), json!(thread_project_id));
        acknowledge.insert("sessionId".into(), json!(thread_session_id));
        acknowledge.insert("event".into(), json!("acknowledge"));
        let _ = crate::server::dispatch_agent_http_blocking(
            state,
            "/api/updateAgentActivity".to_string(),
            format!("open-thread-seen-{}", uuid::Uuid::new_v4()),
            acknowledge,
        );
    }
    Ok(json!({
        "projectId": thread_project_id,
        "sessionId": thread_session_id,
        "resumed": closed && !read,
    }))
}

/// A thread on another computer: resumed there through this computer's connection to it when its
/// session is closed, then answered with its computer's `serverId`, which the host opens it on.
///
/// CDXC:RemoteMachines 2026-11-04 WHY:
/// The Workers list now lists a coordinator's threads on other computers (coordinators/panel.rs), and a click must open the session on the computer that runs it, as the sidebar's nested row does. The same rule as a local thread: a closed one is resumed first, so it never opens as a dead transcript.
fn open_remote_thread(
    server_id: String,
    project_id: String,
    session_id: String,
    closed: bool,
    read: bool,
) -> std::result::Result<Value, DomainStateError> {
    if closed {
        let computer = crate::connected_computers::find(&server_id)
            .filter(|computer| computer.agent_access)
            .ok_or_else(|| {
                DomainStateError::not_found(
                    "That worker's computer isn't connected. Connect it in Settings › Devices and try again.",
                )
            })?;
        let woken = super::coordinator_remote_runtime::remote_rpc(
            &computer,
            "/api/wakeSession",
            json!({ "projectId": project_id, "sessionId": session_id, "asleep": read }),
        );
        if woken.is_none() {
            return Err(DomainStateError::corrupt_state(format!(
                "The worker's session on {} could not be resumed.",
                computer.name
            )));
        }
    }
    Ok(json!({
        "serverId": server_id,
        "projectId": project_id,
        "sessionId": session_id,
        "resumed": closed && !read,
    }))
}
