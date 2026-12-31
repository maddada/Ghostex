//! Removing a session row and everything that hangs off it: `/api/removeSession`, and the
//! storage cleanup sweep when it drops closed sessions past their age limit.

use super::*;

pub(crate) fn remove_session_row(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> std::result::Result<Value, DomainStateError> {
    // CDXC:Sessions 2026-12-31 WHY: one transaction for the row and all that hangs off it, so a
    // server that stops here leaves the chat whole or gone, never half (GitHub #3529).
    let session = {
        let _write = crate::domain::SessionsWriteGuard::new();
        crate::session_chat_queue::with_write_tx(db, |db| {
            let session = repository.remove_session(params)?;
            let project_id = value_text(&session, "projectId")?;
            let session_id = value_text(&session, "sessionId")?;
            crate::session_chat_queue_stranded::forget_queue_but_user_answers(
                db,
                &project_id,
                &session_id,
            )?;
            crate::chat_message_numbers::forget(db, &project_id, Some(&session_id));
            crate::chat_compactions::forget(db, &project_id, Some(&session_id));
            let _ = crate::agents::standing_role::clear_standing_role(db, &project_id, &session_id);
            crate::coordinators::clear_read_grants(db, &project_id, &session_id);
            Ok(session)
        })?
    };
    crate::agentbox::stop_session_box_in_background(repository, &session);
    /*
    CDXC:Drafts 2026-08-28:
    Removing a DRAFT also kills its background agent CLI. The row
    being deleted is the last thing that pointed at that zmx daemon,
    so deleting a draft would otherwise leave an orphaned CLI running
    with nothing in any sidebar able to stop it. Scoped strictly to
    drafts: removing any other session behaves exactly as it did
    before — those are sessions the user is expected to have closed
    deliberately, and changing that is not this feature's call to
    make.
    */
    crate::agents::kill_draft_session_provider(&session);
    let project_id = value_text(&session, "projectId")?;
    let session_id = value_text(&session, "sessionId")?;
    clear_after_removal(state, db, &project_id, &session_id);
    schedule_presentation_session_delta(state, db, repository, &project_id, &session_id)?;
    Ok(session)
}

/// What a removed session leaves outside its database rows. It can run again.
pub(super) fn clear_after_removal(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    // The session's own token ends with it (crate::security).
    state.security.revoke_session_token(project_id, session_id);
    crate::connectors::remove_session_connector_answers(&state.paths, project_id, session_id);
    // CDXC:Collab 2026-11-08 DECISION: User (#495): "A share ends when its chat is deleted."
    crate::collab_shim::chat_deleted(project_id, session_id);
    crate::session_chat_queue_attachments::sweep(&state.paths, db);
}

/// A plain terminal a connected computer made here and nothing started yet.
struct MadeThere {
    by: String,
    project_id: String,
    session_id: String,
    at: std::time::Instant,
}

/// Only in memory: after a restart an empty terminal stays, which harms nobody.
static MADE_THERE: std::sync::Mutex<Vec<MadeThere>> = std::sync::Mutex::new(Vec::new());

/// How long such a terminal waits for its start.
const JUST_MADE: std::time::Duration = std::time::Duration::from_secs(120);

fn made_there() -> std::sync::MutexGuard<'static, Vec<MadeThere>> {
    let mut made = MADE_THERE.lock().unwrap_or_else(|error| error.into_inner());
    made.retain(|one| one.at.elapsed() < JUST_MADE);
    made
}

fn is_plain_terminal(session: &Value) -> bool {
    session["kind"] == "terminal" && session["agentId"].as_str().unwrap_or_default().is_empty()
}

/// Remembers which connected computer made `session`, for [`remove_unstarted_terminal`]. One the
/// user made there is started as theirs, so nothing refused is ever theirs to lose.
pub(crate) fn note_made_there(caller: &crate::security::Principal, session: &Value) {
    let crate::security::Principal::Peer { server_id, .. } = caller else {
        return;
    };
    let id = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    if !caller.may_raise_level() && is_plain_terminal(session) {
        made_there().push(MadeThere {
            by: server_id.clone(),
            project_id: id("projectId"),
            session_id: id("sessionId"),
            at: std::time::Instant::now(),
        });
    }
}

/// A start or an attach of the session was let through: it is no empty terminal any more.
pub(crate) fn note_started(project_id: &str, session_id: &str) {
    made_there().retain(|one| (&*one.project_id, &*one.session_id) != (project_id, session_id));
}

/// Takes back the plain terminal a refused start leaves behind. An older Ghostex on a connected
/// computer makes the terminal first, starts it with its command next, and may not remove it here.
/// Only one that computer made itself a moment ago and nothing started since: the row alone can't
/// tell, its `providerState` says `missing` while a start runs and again after the end.
pub(crate) fn remove_unstarted_terminal(
    state: &AppState,
    caller: &crate::security::Principal,
    params: &Map<String, Value>,
) -> std::result::Result<(), DomainStateError> {
    let crate::security::Principal::Peer { server_id, .. } = caller else {
        return Ok(());
    };
    let id = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    {
        let mut made = made_there();
        let Some(place) = made.iter().position(|one| {
            (&*one.by, &*one.project_id, &*one.session_id) == (&**server_id, project_id, session_id)
        }) else {
            return Ok(());
        };
        made.swap_remove(place);
    }
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Some(session) = repository.get_session(project_id, session_id)? else {
        return Ok(());
    };
    if is_plain_terminal(&session) && session["providerState"]["lifecycleState"] != "exists" {
        let ids = json!({ "projectId": project_id, "sessionId": session_id });
        remove_session_row(state, &db, &repository, ids.as_object().expect("an object"))?;
    }
    Ok(())
}
