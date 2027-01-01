//! The notification about new open questions.

use super::*;

/// How old an unpasted page whose questions have no tags may be and still notify.
pub(super) const UNTAGGED_RING_MAX_AGE_MS: i64 = 10 * 60 * 1_000;

fn notification_body(newly: &[OpenAsker]) -> String {
    let count: usize = newly.iter().map(OpenAsker::count).sum();
    let waiting = match count {
        1 => "1 question is waiting for your answer".to_string(),
        count => format!("{count} questions are waiting for your answers"),
    };
    let first_title = newly
        .iter()
        .find_map(|asker| asker.form.as_ref()?.questions.first())
        .map(|question| {
            ghostex_gx_chat_core::transcript::reference_words::reference_words(
                question.title.trim(),
            )
            .into_owned()
        })
        .filter(|title| !title.is_empty());
    match first_title {
        Some(title) => format!("{waiting}: {title}"),
        None => waiting,
    }
}

pub(super) fn notify(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    newly: &[OpenAsker],
    raise_attention: bool,
) {
    notify_waiting(
        state,
        db,
        repository,
        project_id,
        session_id,
        &notification_body(newly),
        raise_attention,
    );
}

/// A turn left something new waiting on the user (`body` says what): its Finished feed row turns
/// into Needs input with `body`, and with `raise_attention` (the turn ended idle) the session is
/// raised to attention once. Open questions and Needs you to-dos (session_needs_you/) both alert
/// this way.
pub(crate) fn notify_waiting(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    body: &str,
    raise_attention: bool,
) {
    if crate::coordinators::is_v1_silenced(db, &(project_id.to_string(), session_id.to_string())) {
        return;
    }
    let body = crate::notification_feed::store::bounded_notification_body(body);
    if raise_attention {
        // The turn ended without attention, so nothing sounded yet: raise it once, the way any
        // other wait for input is raised.
        let mut params = Map::new();
        params.insert("projectId".to_string(), json!(project_id));
        params.insert("sessionId".to_string(), json!(session_id));
        params.insert("activity".to_string(), json!("attention"));
        let endpoint = "/api/updateAgentActivity";
        let Ok(output) = crate::agents::dispatch_agent_endpoint(
            repository,
            db,
            &state.paths.home_dir,
            endpoint,
            &params,
            None,
        ) else {
            return;
        };
        crate::server::log_agent_activity_transition(state, endpoint, &params, &output.result);
        crate::notification_feed::observe_agent_activity_result(
            state,
            endpoint,
            &params,
            &output.result,
        );
        let _ = crate::server::schedule_presentation_session_delta(
            state, db, repository, project_id, session_id,
        );
    }
    match crate::notification_feed::store::mark_unread_session_notification_needs_input(
        db, session_id, &body,
    ) {
        Ok(changed) if changed > 0 => {
            crate::notification_feed::broadcast_notification_feed_changed(state)
        }
        Ok(_) => {}
        Err(error) => {
            let _ = state.logger.log(GxserverLogInput {
                level: LogLevel::Warn,
                event: "notificationFeed.openQuestionsFailed".to_string(),
                server_id: Some(state.metadata.server_id.clone()),
                request_id: None,
                client: None,
                duration_ms: None,
                error: Some(error.message),
                details: Some(json!({ "sessionId": session_id })),
            });
        }
    }
}
