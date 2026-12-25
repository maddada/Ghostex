//! A chat that goes to a project when its agent is done talking: `/api/moveSessionToProject` with
//! `afterTurn: true`, which is how `ghostex projects open` takes the chat it runs in along (a move
//! stops the agent, and the agent is the one asking).
//!
//! To a project of this computer gxserver moves it (move_chat.rs). To one of another computer an
//! app that is connected to both has to carry it (joined_chat/computer.rs), so the chat's row says
//! where it goes (`goesTo`) once the turn is over, and the app that shows it takes that with
//! `takeAlong: true`, which only one gets, and carries it.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/chat_follow.rs (the app), project_chat/ (who asks).

use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_chat_core::session::appended_notes::with_system_notes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError};
use crate::server::{
    internal_rpc, queue_session_chat_prompt, schedule_presentation_session_delta, AppState,
};
use crate::storage::open_gxserver_database;

/// The runtime mark on a chat that is about to go to a project.
pub(crate) const GOES_TO_KEY: &str = "goesTo";

/// The agent's last words reach its transcript a moment after the turn-end hook.
const SETTLE_DELAY: Duration = Duration::from_millis(1_500);

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct GoesTo {
    server_id: String,
    project_id: String,
    /// What the user asked for beyond getting the project, which the agent goes on with there.
    #[serde(skip_serializing_if = "Option::is_none")]
    then: Option<String>,
    /// The agent is done, so an app may carry the chat to the other computer.
    ready: bool,
}

fn goes_to(session: &Value) -> Option<GoesTo> {
    let mark = session.pointer(&format!("/runtimeSettings/{GOES_TO_KEY}"))?;
    serde_json::from_value(mark.clone()).ok()
}

/// What the chat's row says while an app has to carry it: `{ serverId, projectId }`.
pub(crate) fn waits_to_be_carried(session: &Value) -> Option<Value> {
    let goes_to = goes_to(session).filter(|goes_to| goes_to.ready)?;
    Some(json!({ "serverId": goes_to.server_id, "projectId": goes_to.project_id }))
}

fn write(
    state: &AppState,
    session: &Value,
    goes_to: Option<&GoesTo>,
) -> Result<(), DomainStateError> {
    let internal =
        |error: String| DomainStateError::corrupt_state(format!("The chat was not saved: {error}"));
    let db = open_gxserver_database(&state.paths).map_err(|error| internal(error.to_string()))?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let mut runtime = crate::agents::object_field(session, "runtimeSettings");
    match goes_to {
        Some(goes_to) => runtime.insert(GOES_TO_KEY.to_string(), json!(goes_to)),
        None => runtime.remove(GOES_TO_KEY),
    };
    let mut update = Map::new();
    for key in ["projectId", "sessionId"] {
        update.insert(key.to_string(), session[key].clone());
    }
    update.insert("runtimeSettings".to_string(), Value::Object(runtime));
    repository.update_session(&update)?;
    let id = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    schedule_presentation_session_delta(state, &db, &repository, &id("projectId"), &id("sessionId"))
}

/// BLOCKING. The chat goes to `target`, a project of `server_id`, when its agent's turn ends.
pub(super) fn goes_after_turn(
    state: &AppState,
    session: &Value,
    server_id: &str,
    target: &str,
    then: Option<&str>,
) -> Result<Value, DomainStateError> {
    let goes_to = GoesTo {
        server_id: server_id.to_string(),
        project_id: target.to_string(),
        then: then
            .map(str::trim)
            .filter(|then| !then.is_empty())
            .map(str::to_string),
        ready: false,
    };
    write(state, session, Some(&goes_to))?;
    Ok(json!({ "moves": "afterTurn", "projectId": target, "serverId": server_id }))
}

/// BLOCKING. The app that shows the chat takes it along: `{ goesTo }`, and `null` for every other
/// one that asks.
pub(super) fn take_along(state: &AppState, session: &Value) -> Result<Value, DomainStateError> {
    let waiting = waits_to_be_carried(session);
    if waiting.is_some() {
        write(state, session, None)?;
    }
    Ok(json!({ "goesTo": waiting }))
}

/// Called beside the other turn-end observers.
pub(crate) fn observe_turn_end(state: &AppState, result: &Value) {
    let Some(session) = result.get("session") else {
        return;
    };
    if goes_to(session).is_none() || !crate::session_status::result_ended_turn(result) {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let id = |key: &str| session[key].as_str().unwrap_or_default().to_string();
    let (state, project_id, session_id) =
        (Arc::new(state.clone()), id("projectId"), id("sessionId"));
    runtime.spawn(async move {
        tokio::time::sleep(SETTLE_DELAY).await;
        go(&state, project_id, session_id).await;
    });
}

async fn go(state: &Arc<AppState>, project_id: String, session_id: String) {
    let (worker, ids) = (state.clone(), (project_id.clone(), session_id.clone()));
    let read = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&worker.paths).ok()?;
        let repository = DomainRepository::new(&db, &worker.metadata.server_id);
        let session = repository.get_session(&ids.0, &ids.1).ok()??;
        let mut goes_to = goes_to(&session)?;
        if goes_to.server_id != worker.metadata.server_id && !goes_to.ready {
            goes_to.ready = true;
            write(&worker, &session, Some(&goes_to)).ok()?;
        }
        Some(goes_to)
    });
    let Some(goes_to) = read.await.ok().flatten() else {
        return;
    };
    if goes_to.server_id != state.metadata.server_id {
        return;
    }
    // Refused when the user wrote again meanwhile: the end of that turn comes here too.
    let moved = internal_rpc(
        state,
        "/api/moveSessionToProject",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "targetProjectId": goes_to.project_id,
            "stopWorking": false,
        }),
    )
    .await;
    let (Ok(moved), Some(then)) = (moved, goes_to.then) else {
        return;
    };
    let id = |key: &str| {
        let id = moved.pointer(&format!("/session/{key}"));
        id.and_then(Value::as_str).unwrap_or_default().to_string()
    };
    let note = format!(
        "This chat is in the project now, and its folder is your working folder. Go on with what the user asked for: {then}"
    );
    let message = with_system_notes("", &[&note]);
    let _ = queue_session_chat_prompt(
        state,
        &id("projectId"),
        &id("sessionId"),
        message.trim_start(),
        true,
    );
}
