//! A chat that went to another computer (computer.rs) stays closed here, and what is still sent to
//! it goes to where it is now.
//!
//! CDXC:SessionChat 2026-12-25 WHY:
//! In 14.2.0 anything sent to the closed row (a page's answer, another thread's message, a
//! reminder) started its agent again, so two copies of one chat ran and the moved one never heard
//! of it. Every start of a session goes through zmx/provider.rs, which refuses this row there, so
//! a new way to wake a chat needs no check of its own. A copy 14.2.0 already started again can
//! still be opened and closed: only a start is refused.

use serde_json::{json, Map, Value};

use super::computer::MOVED_TO_KEY;
use crate::domain::DomainStateError;
use crate::server::AppState;

/// Where a chat of this computer is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Elsewhere {
    pub(crate) server_id: String,
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) computer: String,
}

impl Elsewhere {
    pub(crate) fn chat_ref(&self) -> String {
        format!("{}:{}:{}", self.server_id, self.project_id, self.session_id)
    }
}

pub(crate) fn elsewhere(session: &Value) -> Option<Elsewhere> {
    let to = session
        .pointer(&format!("/runtimeSettings/{MOVED_TO_KEY}"))?
        .as_object()?;
    let text = |key: &str| super::place::text_of(to, key);
    Some(Elsewhere {
        server_id: text("serverId")?,
        project_id: text("projectId")?,
        session_id: text("sessionId")?,
        computer: text("computer").unwrap_or_else(|| "another computer".to_string()),
    })
}

/// Where the session `project_id` + `session_id` of this computer is now, when it moved away.
pub(crate) fn elsewhere_of(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Option<Elsewhere> {
    let db = super::switch::open(state).ok()?;
    let session = crate::domain::DomainRepository::new(&db, &state.metadata.server_id)
        .get_session(project_id, session_id)
        .ok()??;
    elsewhere(&session)
}

/// Why this row's agent is not started.
pub(crate) fn wake_refusal(session: &Value) -> Option<String> {
    elsewhere(session).map(|to| format!("This chat moved to {}. Open it there.", to.computer))
}

/// A chat that left is back as `here`: the closed rows it left on this computer lead to it.
pub(crate) fn came_back(
    repository: &crate::domain::DomainRepository<'_>,
    refs: &[String],
    here: &Elsewhere,
) -> Result<(), DomainStateError> {
    for old in refs {
        let parts: Vec<&str> = old.split(':').collect();
        let [server, project, session] = parts.as_slice() else {
            continue;
        };
        if *server != here.server_id {
            continue;
        }
        let Some(row) = repository
            .get_session(project, session)?
            .filter(|row| elsewhere(row).is_some())
        else {
            continue;
        };
        let mut runtime = crate::agents::object_field(&row, "runtimeSettings");
        if let Some(to) = runtime.get_mut(MOVED_TO_KEY).and_then(Value::as_object_mut) {
            to.insert("serverId".into(), json!(here.server_id));
            to.insert("projectId".into(), json!(here.project_id));
            to.insert("sessionId".into(), json!(here.session_id));
        }
        let mut update = Map::new();
        update.insert("projectId".into(), json!(project));
        update.insert("sessionId".into(), json!(session));
        update.insert("runtimeSettings".into(), Value::Object(runtime));
        repository.update_session(&update)?;
    }
    Ok(())
}

/// Sends what came for the closed row to the chat itself. `None` when the chat is here.
#[crate::one_copy]
pub(crate) async fn pass_on(
    state: &AppState,
    path: &'static str,
    params: &Map<String, Value>,
) -> Option<Result<Value, DomainStateError>> {
    let (project, session) = (
        super::place::text_of(params, "projectId")?,
        super::place::text_of(params, "sessionId")?,
    );
    let to = elsewhere_of(state, &project, &session)?;
    let refused = |why: String| {
        // One that isn't open there yet still takes messages here; they follow it.
        if crate::coordinator_move::still_takes_messages(state, &project, &session) {
            return None;
        }
        Some(Err(DomainStateError {
            code: "dependencyUnavailable",
            message: format!("This chat moved to {}{why}", to.computer),
        }))
    };
    let pictures = params
        .get("imagePaths")
        .and_then(Value::as_array)
        .is_some_and(|paths| !paths.is_empty());
    let text = params.get("text").and_then(Value::as_str).unwrap_or("");
    if pictures || text.trim().is_empty() {
        return refused(". Nothing was sent. Open it there.".to_string());
    }
    let mut body = json!({
        "projectId": to.project_id,
        "sessionId": to.session_id,
        "text": text,
    });
    if let Some(id) = params.get("sendRequestId") {
        body["sendRequestId"] = id.clone();
        if !crate::session_chat_send_requests::client_named_send() {
            body[crate::session_chat_send_requests::GENERATED_ID_PARAM] = json!(true);
        }
    }
    if to.server_id == state.metadata.server_id.as_str() {
        // It moved away and came back: its new row is on this computer.
        let state = std::sync::Arc::new(state.clone());
        return Some(
            crate::server::internal_rpc(&state, path, body)
                .await
                .map_err(DomainStateError::bad_request),
        );
    }
    match crate::server::send_to_moved_chat(&to.server_id, path, body).await {
        Some((status, answer))
            if status.is_success() && answer.pointer("/result/notSent") != Some(&json!(true)) =>
        {
            Some(Ok(answer.get("result").cloned().unwrap_or(Value::Null)))
        }
        Some((_, answer)) => {
            let why = answer["message"].as_str().unwrap_or("It was not taken.");
            refused(format!(", which did not take the message: {why}"))
        }
        None => refused(format!(
            ", and {} can't be reached from here now. Nothing was sent. Send it again when both computers are connected, or open the chat there.",
            to.computer
        )),
    }
}
