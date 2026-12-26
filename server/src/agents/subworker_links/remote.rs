//! Subworkers on another computer: the opener's computer names the opener on the create, records the
//! link, and then reads and closes its subworkers there through `/api/subworkerSessions`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::{create_makes_subworker, opener_for, under_coordinator};
use crate::coordinators::{classify_thread_session, SessionKey, ThreadProgress, ThreadState};
use crate::domain::{DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::security::Principal;

/// The create's and the session's runtime setting naming the opener on another computer, as its
/// global ref there. Set only by that computer's gxserver (`mark_relayed_create`).
pub(crate) const REMOTE_SUBWORKER_KEY: &str = "remoteSubworkerOf";
/// Beside it: the opener is a coordinator or a coordinator's thread.
const REMOTE_SUBWORKER_WORKER_KEY: &str = "remoteSubworkerUnderCoordinator";

/// The subworkers here of openers on the calling computer: `{ openers: [ref], subworkers: [{ projectId,
/// sessionId }], close: [the same] }` answers `{ subworkers: [...] }`, the open ones. For a connected
/// computer's gxserver only.
pub(crate) const SUBWORKER_SESSIONS_ENDPOINT: &str = "/api/subworkerSessions";

pub(crate) struct RemoteOpener {
    pub reference: String,
    pub under_coordinator: bool,
}

/// The opener on another computer of a subworker running here.
pub(crate) fn remote_opener_of(session: &Value) -> Option<RemoteOpener> {
    let settings = session.get("runtimeSettings")?;
    let reference = settings.get(REMOTE_SUBWORKER_KEY)?.as_str()?.trim();
    (!reference.is_empty()).then(|| RemoteOpener {
        reference: reference.to_string(),
        under_coordinator: settings.get(REMOTE_SUBWORKER_WORKER_KEY) == Some(&json!("true")),
    })
}

/// Whether `session` here is a subworker of a session on the computer `server_id`.
pub(crate) fn is_subworker_of_computer(session: &Value, server_id: &str) -> bool {
    !server_id.is_empty()
        && remote_opener_of(session)
            .is_some_and(|opener| opener.reference.split(':').next() == Some(server_id))
}

/// Takes the marks off a create that did not come from a connected computer, and off one from a
/// computer naming an opener that is not its own.
pub(crate) fn clean_create_marks(caller: &Principal, body: &mut Value) {
    let own = |reference: &str| match caller {
        Principal::Peer { server_id, .. } => {
            reference.split(':').count() == 3 && reference.split(':').next() == Some(server_id)
        }
        _ => false,
    };
    let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) else {
        return;
    };
    let clean = |marks: &mut Map<String, Value>| {
        let keeps = marks
            .get(REMOTE_SUBWORKER_KEY)
            .and_then(Value::as_str)
            .is_some_and(own);
        if !keeps {
            marks.remove(REMOTE_SUBWORKER_KEY);
            marks.remove(REMOTE_SUBWORKER_WORKER_KEY);
        }
    };
    clean(params);
    if let Some(settings) = params
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        clean(settings);
    }
}

/// The marks a worktree create carries beside its runtime settings.
pub(crate) const REMOTE_SUBWORKER_PARAMS: [&str; 2] =
    [REMOTE_SUBWORKER_KEY, REMOTE_SUBWORKER_WORKER_KEY];

/// Names the opener on a create an agent here sends to another computer. Returns the new body and
/// the opener to record once that computer made the session.
pub(crate) fn mark_relayed_create(
    db: &Connection,
    server_id_here: &str,
    forwarded: &str,
    caller: &Principal,
    body: &[u8],
) -> Option<(Vec<u8>, SessionKey)> {
    if !matches!(
        forwarded,
        "/api/createAgentSession" | "/api/createWorktreeSession"
    ) {
        return None;
    }
    let mut body: Value = serde_json::from_slice(body).ok()?;
    let params = body.get_mut("params")?.as_object_mut()?;
    if !create_makes_subworker(params) {
        return None;
    }
    let repository = DomainRepository::new(db, server_id_here);
    let opener = opener_for(db, &repository, caller)?;
    let mut marks = vec![(
        REMOTE_SUBWORKER_KEY,
        create_global_session_ref(server_id_here, &opener.0, &opener.1),
    )];
    if under_coordinator(db, &repository, &opener) {
        marks.push((REMOTE_SUBWORKER_WORKER_KEY, "true".to_string()));
    }
    for (key, value) in marks {
        if forwarded == "/api/createWorktreeSession" {
            params.insert(key.to_string(), json!(value));
        } else {
            params
                .entry("runtimeSettings")
                .or_insert_with(|| json!({}))
                .as_object_mut()?
                .insert(key.to_string(), json!(value));
        }
    }
    Some((serde_json::to_vec(&body).ok()?, opener))
}

/// How long an ask to close stands. The opener's computer repeats it every 8 seconds while it holds,
/// so a lost link takes it back before a subworker picked up again could close on it.
const ASK_STANDS: Duration = Duration::from_secs(40);

/// Subworkers here their opener's computer asked to close, and until when that stands.
fn close_asks() -> &'static Mutex<HashMap<SessionKey, Instant>> {
    static ASKS: OnceLock<Mutex<HashMap<SessionKey, Instant>>> = OnceLock::new();
    ASKS.get_or_init(Mutex::default)
}

/// The subworkers to close here for other computers, which the watcher closes when it is safe.
pub(crate) fn asked_to_close() -> Vec<SessionKey> {
    let mut asks = close_asks().lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    asks.retain(|_, until| *until > now);
    asks.keys().cloned().collect()
}

/// `/api/subworkerSessions`.
pub(crate) fn handle_subworker_sessions(
    caller: &Principal,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let Principal::Peer { server_id, .. } = caller else {
        return Err(DomainStateError::bad_request(
            "Only a connected computer can read its subworkers here.",
        ));
    };
    let openers: Vec<&str> = params
        .get("openers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|reference| reference.split(':').next() == Some(server_id))
        .collect();
    let named = |list: &str| -> Vec<SessionKey> {
        params
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|subworker| {
                Some((
                    subworker.get("projectId")?.as_str()?.to_string(),
                    subworker.get("sessionId")?.as_str()?.to_string(),
                ))
            })
            .collect()
    };
    let (asked, closing) = (named("subworkers"), named("close"));
    let seen: HashMap<SessionKey, i64> = params
        .get("seen")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|subworker| {
            let text = |key: &str| Some(subworker.get(key)?.as_str()?.to_string());
            Some((
                (text("projectId")?, text("sessionId")?),
                subworker.get("seenAtMs")?.as_i64()?,
            ))
        })
        .collect();
    let now = crate::presentation::now_iso();
    let mut subworkers = Vec::new();
    for session in repository.list_sessions_excluding_stopped(None)? {
        let Some(opener) = remote_opener_of(&session) else {
            continue;
        };
        if opener.reference.split(':').next() != Some(server_id) {
            continue;
        }
        let text = |key: &str| {
            session
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let key = (text("projectId"), text("sessionId"));
        if closing.contains(&key) {
            close_asks()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key.clone(), Instant::now() + ASK_STANDS);
        }
        if let Some(seen_ms) = seen.get(&key) {
            super::seen::note_seen_there(key.clone(), *seen_ms);
        }
        if !asked.contains(&key) && !openers.contains(&opener.reference.as_str()) {
            continue;
        }
        let state = subworker_state(&session, &now);
        let mut row = json!({ "state": state.as_str() });
        if state == ThreadState::Waiting {
            row = crate::coordinators::peer_read(key.clone(), &session);
            if let Some(prompt) = crate::coordinators::waiting_prompt(&session) {
                row["promptKey"] = json!(prompt.key);
                row["promptSummary"] = json!(prompt.summary);
            }
        }
        row["opener"] = json!(opener.reference);
        row["projectId"] = json!(key.0);
        row["sessionId"] = json!(key.1);
        row["title"] = json!(text("title"));
        subworkers.push(row);
    }
    Ok(json!({ "subworkers": subworkers }))
}

/// A subworker's state: a session that ran, never `done`.
pub(crate) fn subworker_state(session: &Value, now_iso: &str) -> ThreadState {
    classify_thread_session(
        Some(session),
        ThreadProgress {
            resolved: false,
            has_run: true,
        },
        now_iso,
        false,
    )
}
