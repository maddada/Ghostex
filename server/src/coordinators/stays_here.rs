//! `/api/keepCoordinatorThreadHere`: a thread stays on this computer when its coordinator moves to
//! another one with its workers (coordinator_move/crew.rs). Its coordinator sets it (`ghostex
//! coordinator stays`), or the user in the thread's menu. Nothing else goes by it.

use serde_json::{json, Map, Value};

use super::records::{read_thread, SessionKey};
use crate::coordinator_move::STAYS_KEY;
use crate::domain::{DomainRepository, DomainStateError};

pub(crate) const ENDPOINT: &str = "/api/keepCoordinatorThreadHere";

pub(super) fn keep_thread_here(
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> Result<(Value, SessionKey), DomainStateError> {
    let text = |key: &str| {
        let value = params.get(key).and_then(Value::as_str).map(str::trim);
        value.filter(|value| !value.is_empty()).map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
        return Err(DomainStateError::bad_request(
            "Keeping a thread here needs projectId and sessionId.",
        ));
    };
    let stays = params
        .get("stays")
        .and_then(Value::as_bool)
        .ok_or_else(|| DomainStateError::bad_request("Say with stays whether it stays."))?;
    let key = (project_id, session_id);
    // A coordinator names itself (server/security_gates.rs), and marks only threads of its own.
    let coordinator = text("coordinatorProjectId").zip(text("coordinatorSessionId"));
    let its = read_thread(db, &key.0, &key.1)?.filter(|thread| {
        let named = coordinator.as_ref();
        named.is_none_or(|named| *named == thread.coordinator_key())
    });
    if its.is_none() {
        return Err(DomainStateError::not_found(
            "That session is not a thread of this coordinator on this computer.",
        ));
    }
    let session = repository
        .get_session(&key.0, &key.1)?
        .ok_or_else(|| DomainStateError::not_found("The thread's session no longer exists."))?;
    let mut runtime = crate::agents::object_field(&session, "runtimeSettings");
    let before = runtime.get(STAYS_KEY) == Some(&json!(true));
    if before != stays {
        match stays {
            true => runtime.insert(STAYS_KEY.to_string(), json!(true)),
            false => runtime.remove(STAYS_KEY),
        };
        let mut update = Map::new();
        update.insert("projectId".into(), json!(key.0));
        update.insert("sessionId".into(), json!(key.1));
        update.insert("runtimeSettings".into(), Value::Object(runtime));
        repository.update_session(&update)?;
    }
    Ok((json!({ "changed": before != stays, "stays": stays }), key))
}
