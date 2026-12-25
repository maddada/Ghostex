//! `ghostex coordinator note` from a thread a coordinator on another computer started: the thread's
//! computer sends the note to the coordinator's computer, which delivers it to the coordinator.
//!
//! CDXC:Coordinators 2026-12-01 FIX:
//! GitHub #965: a thread started with `start-thread --computer` answered `coordinator note` with
//! "This session is not a coordinator's thread": the link lives only on the coordinator's computer
//! (`coordinator_remote_threads`), and the thread's computer keeps just the coordinator the create
//! named (`remoteCoordinatorThreadOf`, coordinators/launch_env.rs). Now the thread's gxserver, which
//! has already checked that the caller is that session (a session may only send its own note),
//! passes the note to that coordinator's computer itself, with the token that computer gave it, as a
//! GBot chat's brief goes home (gbots/computer/home.rs). The coordinator's computer takes it only
//! from a connected computer (`Principal::Peer`, its server id from its token, never from the
//! request) and only for a session it recorded as a thread one of its coordinators started on that
//! very computer, and delivers it to that coordinator alone, as a local thread's note. So a
//! connected computer can send notes only as its own sessions that are such threads: it cannot
//! reach this computer's own threads, another computer's threads, or any other session. An agent
//! here cannot relay one either (connected_computers/relay.rs `relay_forwards`). It works when the
//! thread's computer can reach the coordinator's (connected both ways); otherwise the thread is told
//! to put the note in its final report, which the coordinator's supervisor reads there.
//! SEE-ALSO: server/coordinator_runtime/thread_note_http.rs (`handle_send_coordinator_thread_note_http`),
//! connected_computers/scope.rs.

use super::*;
use crate::coordinators::{self, MessageSender, SessionKey};

/// On the thread's computer: the coordinator (its global ref on the computer that started it) of a
/// session that a coordinator on another computer started here, and that no coordinator here keeps
/// as its thread.
fn remote_coordinator_of(state: &AppState, project_id: &str, session_id: &str) -> Option<String> {
    let db = open_gxserver_database(&state.paths).ok()?;
    if coordinators::read_thread(&db, project_id, session_id)
        .ok()?
        .is_some()
    {
        return None;
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository.get_session(project_id, session_id).ok()??;
    coordinators::remote_coordinator_of_session(&session)
}

/// On the thread's computer: sends the note of such a thread to its coordinator's computer and
/// answers that computer's answer. `None` for every other session, whose note is handled here.
pub(super) async fn forward_to_remote_coordinator(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
    note: &str,
    wake: bool,
) -> Option<std::result::Result<Value, DomainStateError>> {
    let state = state.clone();
    let (project_id, session_id, note) = (
        project_id.to_string(),
        session_id.to_string(),
        note.to_string(),
    );
    tokio::task::spawn_blocking(move || {
        let coordinator_ref = remote_coordinator_of(&state, &project_id, &session_id)?;
        let server_id = coordinator_ref.split(':').next().unwrap_or_default();
        let Some(computer) = crate::connected_computers::find(server_id)
            .filter(|computer| computer.agent_access && computer.waiting.is_none())
        else {
            return Some(Err(DomainStateError {
                code: "computerNotConnected",
                message: "Your coordinator is on another computer that this one can't reach now, so the note was not sent. Put it in your final report instead: Ghostex passes that on.".to_string(),
            }));
        };
        let mut body = json!({ "projectId": project_id, "sessionId": session_id, "note": note });
        if wake {
            body["wake"] = json!(true);
        }
        Some(crate::gbots::call_computer(
            &computer,
            coordinators::THREAD_NOTE_ENDPOINT,
            body,
        ))
    })
    .await
    .ok()
    .flatten()
}

/// On the coordinator's computer: the coordinator, sender, time and coordinator ref of a note the
/// connected computer `server_id` sent for its session `project_id`/`session_id`, when that session
/// is a thread a coordinator here started on that computer.
pub(super) fn prepare_peer_note(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<(SessionKey, MessageSender, String, String), DomainStateError> {
    let key = (
        server_id.to_string(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let thread = coordinators::read_remote_thread(db, &key)?.ok_or_else(|| {
        DomainStateError::not_found(
            "That session is not a thread of a coordinator on this computer, so its note was not sent.",
        )
    })?;
    if thread.resolved_at.is_some() {
        return Err(DomainStateError::bad_request(
            "This thread is already marked done, so its note was not sent.",
        ));
    }
    let mut coordinator_key = thread.coordinator_key();
    let coord_session = repository.get_session(&coordinator_key.0, &coordinator_key.1)?;
    let coord_retired_or_closed = coordinators::is_session_retired_owner(db, &coordinator_key)
        || coord_session.as_ref().is_none_or(|s| {
            !matches!(
                crate::presentation::effective_lifecycle_state(s).as_str(),
                "running" | "sleeping"
            )
        });
    if coord_retired_or_closed {
        if let Some(succ) = coordinators::resolve_verified_successor(
            db,
            repository,
            repository.server_id.as_str(),
            &coordinator_key,
        )
        .filter(|s| s.same_server)
        {
            coordinator_key = (succ.project_id, succ.session_id);
        } else if coord_session.is_none() {
            return Err(DomainStateError::not_found(
                "The coordinator session no longer exists.",
            ));
        } else {
            return Err(DomainStateError {
                code: "targetRetired",
                message: "The remote thread's coordinator is closed or retired with no active successor, so its note did not wake the closed copy.".to_string(),
            });
        }
    }
    let computer = crate::connected_computers::find(server_id)
        .map(|computer| computer.name)
        .unwrap_or_else(|| server_id.to_string());
    let title = if thread.title.trim().is_empty() {
        "(untitled)"
    } else {
        thread.title.trim()
    };
    // As the supervisor names a thread there in its reports (coordinator_remote_runtime.rs
    // `sender_for`); what the agent is, that computer did not say.
    let sender = MessageSender {
        agent_name: String::new(),
        title: format!("{title} (on {computer})"),
        session_id: thread.session_id.clone(),
        agent_id: String::new(),
        agent_session_id: String::new(),
        global_ref: thread.global_ref(),
    };
    let coordinator_ref = crate::ids::create_global_session_ref(
        repository.server_id.as_str(),
        &coordinator_key.0,
        &coordinator_key.1,
    );
    Ok((
        coordinator_key,
        sender,
        coordinators::now_iso(),
        coordinator_ref,
    ))
}
