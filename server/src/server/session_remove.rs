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
