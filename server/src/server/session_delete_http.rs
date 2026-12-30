//! `/api/deleteSession` and `/api/undoDeleteSession`: the user's Delete of a chat, its Undo, and
//! the removal once the Undo is over (crate::session_delete says what a deleted chat is until
//! then).
//!
//! CDXC:Sessions 2026-12-31 DECISION:
//! User (GitHub #3529): "please make it i need to click twice and we need to have undo in the toast".
//!
//! CDXC:Sessions 2026-12-31 WHY:
//! The rest is the choice that loses least:
//! - It is the user's click. A session's own sign-in, another computer's and a guest's are refused.
//! - A chat goes only when the app said that it showed the Undo (session_delete.rs `shown`).
//! - What goes is what Ghostex keeps of the chat. The agent's own file of the conversation stays, as it does when a closed chat is removed. So do its forks and the chat it was forked from.
//! - A turn that runs is stopped at once, as Stop does; the agent itself ends with the removal, so an Undo gives back a chat that is still open.
//! - A coordinator's threads stay open. Only a Close takes them along (coordinator_close.rs).
//! - Ghostex AI, Flow's chat, a project's main coordinator, a GBot's chat and Autopilot's supervisor can't be deleted: Ghostex keeps using them. A side chat goes with Delete in its own chat's panel.

use super::*;

use crate::security::Principal;
use crate::session_delete::{self, Key, Mark};

/// The `closeSource` of the close a removal makes; it leaves a coordinator's threads open.
pub(super) const CLOSE_SOURCE: &str = "server.chatDeleted";

/// How long a removal that didn't work waits for its next try.
const RETRY_AFTER: Duration = Duration::from_secs(20);
/// An agent that can't be stopped this often no longer keeps its chat from being removed.
const CLOSE_TRIES: u32 = 5;
/// What a restart left is removed once the server's start is over.
const AFTER_START: Duration = Duration::from_secs(5);

pub(crate) async fn handle_session_delete_http(
    state: &Arc<AppState>,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    if !caller.is_users_own_caller() {
        return domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError {
                code: "forbidden",
                message: "Only the user can delete a chat, in the Ghostex app.".to_string(),
            },
        );
    }
    // The app's second word on its Delete: the Undo stands on the screen.
    let shown = &body["params"]["undoShown"];
    let result =
        match read_domain_rpc_params(body).and_then(|params| session_delete::key_of(&params)) {
            Ok(key) if endpoint_path == session_delete::UNDO_ENDPOINT => undo(state, key).await,
            Ok(key) if shown.is_null() => delete(state, caller, key).await,
            // Never taken for a new Delete, whatever it holds.
            Ok(key) => match shown.as_i64() {
                Some(until_ms) => offered(state, key, until_ms).await,
                None => Err(DomainStateError::bad_request(
                    "undoShown is the undoUntil that the Delete was answered with.",
                )),
            },
            Err(error) => Err(error),
        };
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => domain_error_response(endpoint_path, request_id, error),
    }
}

async fn delete(
    state: &Arc<AppState>,
    caller: &Principal,
    key: Key,
) -> Result<Value, DomainStateError> {
    let (mark, new, working) = {
        let (state, key) = (Arc::clone(state), key.clone());
        blocking_section(move || mark(&state, &key)).await?
    };
    if new {
        log(state, "chatDeleteAsked", &key, Some(caller), None);
        remove_when_over(state, key.clone(), wait_until(mark));
        if working {
            stop_turn(state, &key);
        }
    }
    Ok(json!({
        "projectId": key.0,
        "sessionId": key.1,
        "undoUntil": mark.until_ms,
        "stopped": working,
    }))
}

async fn offered(
    state: &Arc<AppState>,
    key: Key,
    until_ms: i64,
) -> Result<Value, DomainStateError> {
    let state = Arc::clone(state);
    blocking_section(move || {
        let db = open(&state)?;
        session_delete::shown(&db, &key, until_ms)?;
        Ok(json!({ "projectId": key.0, "sessionId": key.1 }))
    })
    .await
}

/// Answers the mark, whether it is new, and whether the chat's agent is at work.
fn mark(state: &AppState, key: &Key) -> Result<(Mark, bool, bool), DomainStateError> {
    let db = open(state)?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repository
        .get_session(&key.0, &key.1)?
        .ok_or_else(session_delete::gone)?;
    if let Some(reason) = why_not(state, &db, &repository, key, &session) {
        return Err(DomainStateError {
            code: "conflict",
            message: reason.to_string(),
        });
    }
    crate::coordinator_move::check_removal(&db, &key.0, Some(&key.1))?;
    let (mark, new) = session_delete::mark(&db, key, now_ms())?;
    if new {
        announce(state, &db, &repository, key);
    }
    let now_iso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let working = crate::session_chat_model_selection::agent_turn_running(&session, &now_iso);
    Ok((mark, new, working))
}

/// Why this chat can't be deleted: Ghostex itself goes on using it.
fn why_not(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &Key,
    session: &Value,
) -> Option<&'static str> {
    let runtime = session.get("runtimeSettings").and_then(Value::as_object);
    let stopped = session.get("lifecycleState").and_then(Value::as_str) == Some("stopped");
    if crate::chief::chief_key(&state.paths).as_ref() == Some(key) {
        return Some("Ghostex AI's chat can't be deleted.");
    }
    if crate::flow_agent::is_flow_chat(session) {
        return Some("The chat with Flow can't be deleted.");
    }
    if crate::agents::is_gbot_chat(runtime) {
        return Some("A GBot's chat can't be deleted. Remove the GBot instead.");
    }
    if crate::autopilot::is_supervisor_session_for_paths(&state.paths, repository, session) {
        return Some("Autopilot's own chat can't be deleted.");
    }
    if crate::side_chats::parent_of(session).is_some() {
        return Some("Delete a side chat in the Side chats of its chat.");
    }
    // A closed one hands its project on when it closes.
    if !stopped && crate::coordinators::is_stored_main(db, key) {
        return Some("The main coordinator can't be deleted. Close it first.");
    }
    None
}

async fn undo(state: &Arc<AppState>, key: Key) -> Result<Value, DomainStateError> {
    {
        let (state, key) = (Arc::clone(state), key.clone());
        blocking_section(move || {
            let db = open(&state)?;
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            session_delete::unmark(&db, &key)?;
            announce(&state, &db, &repository, &key);
            Ok(())
        })
        .await?;
    }
    // Its waiting messages go on.
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok(json!({ "projectId": key.0, "sessionId": key.1 }))
}

/// Every list is told: the chat left, or is back.
fn announce(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    key: &Key,
) {
    // The chat's row is as it was, so nothing else tells the kept lists to read again.
    crate::domain::note_sessions_written();
    crate::search_names::read_closed_chats_again();
    let _ = schedule_presentation_session_delta(state, db, repository, &key.0, &key.1);
}

/// Stops the turn that runs, the way Stop does, in the background.
fn stop_turn(state: &Arc<AppState>, key: &Key) {
    let (state, key) = (Arc::clone(state), key.clone());
    tokio::spawn(async move {
        let body = json!({ "params": {
            "projectId": key.0,
            "sessionId": key.1,
            // An interrupt of Ghostex's own: Autopilot doesn't take it for the user stepping in.
            "sendRequestId": uuid::Uuid::new_v4().to_string(),
        }});
        let _ = crate::session_chat_send::handle_interrupt_session_chat_http(
            &state,
            "/api/interruptSessionChat".to_string(),
            uuid::Uuid::new_v4().to_string(),
            &body,
        )
        .await;
    });
}

/// Finishes what an earlier start left: reads the marks before any request is answered, and
/// removes each chat once its time is over.
pub(super) fn resume(state: &Arc<AppState>) {
    let left = open(state).and_then(|db| session_delete::load(&db));
    for (key, mark) in left.unwrap_or_default() {
        remove_when_over(state, key, wait_until(mark).max(AFTER_START));
    }
}

fn wait_until(mark: Mark) -> Duration {
    Duration::from_millis(u64::try_from(mark.until_ms - now_ms()).unwrap_or_default())
}

fn remove_when_over(state: &Arc<AppState>, key: Key, mut wait: Duration) {
    let state = Arc::clone(state);
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut tries = 0;
        loop {
            tokio::select! {
                // The next start goes on with it (`resume`).
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(wait) => {}
            }
            tries += 1;
            let (state, key) = (Arc::clone(&state), key.clone());
            let step =
                tokio::task::spawn_blocking(move || remove(&state, &key, now_ms(), tries)).await;
            match step {
                Ok(Step::Over) => break,
                Ok(Step::Again(after)) => wait = after,
                Err(_) => wait = RETRY_AFTER,
            }
        }
    });
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The chat is gone, or an Undo brought it back.
    Over,
    Again(Duration),
}

/// Removes a deleted chat whose Undo is over: ends its agent, then takes away the chat with all
/// that hangs off it, in one go.
pub(super) fn remove(state: &AppState, key: &Key, now: i64, tries: u32) -> Step {
    let again = Step::Again(RETRY_AFTER);
    let Ok(db) = open(state) else {
        return again;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let hidden = session_delete::is_deleted(&key.0, &key.1);
    match session_delete::begin_removal(&db, key, now) {
        Ok(true) => {}
        // Taken back, or no app offered an Undo.
        Ok(false) if !session_delete::is_deleted(&key.0, &key.1) => {
            if hidden {
                announce(state, &db, &repository, key);
            }
            return Step::Over;
        }
        // The computer's clock went back.
        Ok(false) | Err(_) => return again,
    }
    let session = match repository.get_session(&key.0, &key.1) {
        Ok(Some(session)) => session,
        // The server stopped right after its row went, or its project was removed and it with it.
        Ok(None) => {
            super::session_remove::clear_after_removal(state, &db, &key.0, &key.1);
            return match session_delete::removed(&db, key) {
                Ok(()) => Step::Over,
                Err(_) => again,
            };
        }
        Err(_) => return again,
    };
    if !close(state, key, &session) && tries < CLOSE_TRIES {
        return again;
    }
    // Its side chats can only be reached from it, so none may go on running unseen. They are forks:
    // nothing of them is deleted.
    if let Ok(chats) = repository.list_sessions(Some(&key.0)) {
        for chat in chats
            .iter()
            .filter(|chat| crate::side_chats::parent_of(chat).as_deref() == Some(key.1.as_str()))
        {
            if let Some(id) = chat.get("sessionId").and_then(Value::as_str) {
                close(state, &(key.0.clone(), id.to_string()), chat);
            }
        }
    }
    let mut params = Map::new();
    params.insert("projectId".into(), json!(key.0));
    params.insert("sessionId".into(), json!(key.1));
    params.insert("reason".into(), json!("userDeleted"));
    let removed = remove_session_row(state, &db, &repository, &params);
    if repository
        .get_session(&key.0, &key.1)
        .is_ok_and(|session| session.is_some())
    {
        return again;
    }
    crate::search_names::read_closed_chats_again();
    let error = removed.err().map(|error| error.message);
    log(state, "chatDeleted", key, None, error);
    match session_delete::removed(&db, key) {
        Ok(()) => Step::Over,
        Err(_) => again,
    }
}

/// What was deleted, and by whom, has to be traceable, so this is logged without a diagnostic area.
fn log(
    state: &AppState,
    event: &str,
    key: &Key,
    caller: Option<&Principal>,
    error: Option<String>,
) {
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: event.to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error,
        details: Some(json!({
            "projectId": key.0,
            "sessionId": key.1,
            "caller": caller.map(Principal::kind),
        })),
    });
}

/// Ends the chat's agent as Close does. Whether nothing of it runs any more.
fn close(state: &AppState, key: &Key, session: &Value) -> bool {
    if session.get("lifecycleState").and_then(Value::as_str) == Some("stopped") {
        return true;
    }
    let mut params = Map::new();
    params.insert("action".into(), json!("close"));
    params.insert("projectId".into(), json!(key.0));
    params.insert("sessionId".into(), json!(key.1));
    params.insert("closeSource".into(), json!(CLOSE_SOURCE));
    dispatch_zmx_lifecycle_http_blocking(
        state,
        "/api/transitionSession".to_string(),
        uuid::Uuid::new_v4().to_string(),
        params,
    )
    .response
    .status()
    .is_success()
}

fn open(state: &AppState) -> Result<crate::storage::GxserverDatabase, DomainStateError> {
    open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: format!("SQLite gxserver state error: {error}"),
    })
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
