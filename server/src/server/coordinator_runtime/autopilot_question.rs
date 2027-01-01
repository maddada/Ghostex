//! A question Autopilot can't decide for a coordinator's thread, brought to the coordinator
//! (server/src/server/autopilot_ask.rs).

use super::*;

/// Sends `question` (one line) to the coordinator of the thread `key`, here or on the computer it
/// runs on, and wakes it: the thread stands still until someone decides.
pub(in crate::server) async fn ask_coordinator_about_thread(
    state: &Arc<AppState>,
    key: &SessionKey,
    question: &str,
) -> std::result::Result<(), DomainStateError> {
    if let Some(outcome) = super::coordinator_remote_note::forward_to_remote_coordinator(
        state,
        &key.0,
        &key.1,
        question,
        super::coordinator_remote_note::NoteWord {
            wake: true,
            kind: None,
            wait_ms: None,
        },
    )
    .await
    {
        return outcome.map(|_| ());
    }
    let (db_state, thread_key) = (state.clone(), key.clone());
    let (coordinator_key, sender) = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&db_state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, db_state.metadata.server_id.as_str());
        let thread = coordinators::read_thread(&db, &thread_key.0, &thread_key.1)?
            .ok_or_else(|| DomainStateError::not_found("That thread has no coordinator."))?;
        let session = repository
            .get_session(&thread.project_id, &thread.session_id)?
            .ok_or_else(|| DomainStateError::not_found("The thread's session no longer exists."))?;
        let coordinator_key =
            thread_note_http::coordinator_to_tell(&db_state, &db, &repository, &thread)?;
        let project = repository.get_project(&thread.project_id).ok().flatten();
        let names = agent_names(&repository);
        let sender = session_sender(&db_state, project.as_ref(), &session, &thread.key(), &names);
        Ok::<_, DomainStateError>((coordinator_key, sender))
    })
    .await
    .map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("Asking the coordinator failed: {error}"),
    })??;
    let message = agent_message(&sender, &coordinators::note_report_body(question));
    let send_request_id = Uuid::new_v4().to_string();
    match enqueue_note_if_holding(
        &coordinator_key,
        QueuedNoteThread::Local(key.clone()),
        message.clone(),
        send_request_id.clone(),
    ) {
        NoteHold::Queued => Ok(()),
        NoteHold::Full => Err(DomainStateError {
            code: "tooManyNotes",
            message: "The coordinator is compacting and already holds many notes, so the question was not sent.".to_string(),
        }),
        NoteHold::NotHolding => {
            send_to_coordinator(state, &coordinator_key, &message, &send_request_id)
                .await
                .map_err(|error| DomainStateError {
                    code: "deliveryFailed",
                    message: format!("The coordinator didn't get the question: {}", error.trim()),
                })
        }
    }
}
