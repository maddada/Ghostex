//! Send request ids: a chat send that is retried reaches the agent once.

use std::{
    collections::HashMap,
    future::Future,
    sync::{
        atomic::{AtomicI64, Ordering},
        Mutex, OnceLock,
    },
    time::Duration,
};

use axum::{
    body::{to_bytes, Body},
    http::{header::CONTENT_LENGTH, Response, StatusCode},
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use tokio::sync::watch;

use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::protocol::rpc_success;
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

mod busy;
#[cfg(test)]
mod tests;
use busy::Failure;

tokio::task_local! {
    // A generated id identifies this attempt, but an older client cannot reuse it
    // on a retry. Keep matching those retries against the held text.
    static CLIENT_NAMED_SEND: bool;
}

pub(crate) fn client_named_send() -> bool {
    CLIENT_NAMED_SEND.try_with(|named| *named).unwrap_or(false)
}

/// The RPC param (and result field) that names one send.
pub(crate) const SEND_REQUEST_ID_PARAM: &str = "sendRequestId";
/// A moved chat keeps the original request id across computers. Only a client-supplied
/// id distinguishes a new message from an old client's retry of the same words.
pub(crate) const GENERATED_ID_PARAM: &str = "generatedSendRequestId";
const MAX_SEND_REQUEST_ID_CHARS: usize = 128;
/// How long, and how many per session, sends are remembered.
const RETENTION_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_ROWS_PER_SESSION: i64 = 500;
const PRUNE_EVERY_MS: i64 = 10 * 60 * 1000;
/// A repeated id waits this long for the attempt it repeats; a send with images waits up to 40s
/// for a starting agent before it types.
const IN_FLIGHT_WAIT: Duration = Duration::from_secs(120);
const RESPONSE_MAX_BYTES: usize = 16 * 1024 * 1024;

const STATE_SENDING: &str = "sending";
const STATE_SENT: &str = "sent";
const STATE_REFUSED: &str = "refused";
const STATE_TAKEN_BACK: &str = "takenBack";

/// Refusal for an id whose attempt was cut off by a gxserver restart and that the agent's
/// transcript does not show: it may still be in the agent's hands, so it is never typed again.
pub(crate) const SEND_OUTCOME_UNKNOWN: &str = "sendOutcomeUnknown";

/// Refusal for an id whose message its person took back (`take_back`). The words may go under another id.
pub(crate) const SEND_TAKEN_BACK: &str = "sendTakenBack";

/// Response extension naming the send, for the send-failure log.
#[derive(Clone)]
pub(crate) struct SendRequestIdExtension(pub String);

/// One send: the session it goes to and the id its client (or gxserver) gave it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SendRequestKey {
    pub project_id: String,
    pub session_id: String,
    pub send_request_id: String,
}

impl SendRequestKey {
    pub(crate) fn new(project_id: &str, session_id: &str, send_request_id: &str) -> Self {
        Self {
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            send_request_id: send_request_id.to_string(),
        }
    }
}

/// What the ledger says about an id when a send with it arrives.
pub(crate) enum Begin {
    /// Nothing with this id reached the agent: send now, then settle the attempt.
    Send(Attempt),
    /// An earlier attempt went through; this is the result it answered.
    Sent(Value),
    /// The same id is being sent right now; the receiver turns true when it settles.
    InFlight(watch::Receiver<bool>),
    /// An attempt was being sent when gxserver stopped.
    Interrupted { since_ms: i64, needles: Vec<String> },
    /// Its person edited or removed the message before any copy of it came.
    TakenBack,
}

/// What became of a wish to take a message back.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TakeBack {
    /// Nothing went out under its id, and nothing will.
    Done,
    /// It is being typed right now.
    InFlight,
    /// It went out, or was cut off by a restart: the row says which, and no copy is typed again either way.
    TooLate,
}

/// How an attempt ended.
pub(crate) enum Outcome {
    /// It went through; the result a repeated id answers with.
    Sent(Value),
    /// Refused before anything was submitted, so the same id may try again.
    Refused,
    /// Failed in a way that does not prove nothing was submitted: the row stays `sending`, and a
    /// repeated id is settled against the transcript like an attempt a restart cut off.
    Uncertain,
}

/// Error codes the send paths raise only before anything reaches the agent (or, for an agent that
/// kept the message in its input box, after the send cleared it or left it unsubmitted).
pub(crate) fn submitted_nothing(code: &str) -> bool {
    matches!(
        code,
        "invalidParams"
            | "badRequest"
            | "invalidState"
            | "notFound"
            | "composerNotReady"
            | "promptWaiting"
            | "composerNotCleared"
            | "sendCancelled"
            | "accountRecoveryNotReady"
            | "agentBusy"
            | "dependencyUnavailable"
            | "sessionInputFailed"
            | "sessionStarting"
            | "forbidden"
    )
}

/// A send the ledger let through. Settling records its outcome; dropping it unsettled (a panic)
/// leaves the row `sending`, which the next attempt treats as interrupted.
pub(crate) struct Attempt {
    key: SendRequestKey,
    paths: GxserverPaths,
    done: watch::Sender<bool>,
}

impl Attempt {
    /// Records that it was sent, in the caller's own transaction: with the queue row it became, so
    /// a restart between the two can't leave a sent message that reads as interrupted. `settle`
    /// follows with the whole answer.
    pub(crate) fn sent_with(
        &self,
        db: &Connection,
        answer: &Value,
    ) -> Result<(), DomainStateError> {
        self.write(db, Some(answer)).map_err(sql_error)?;
        Ok(())
    }

    /// Records how the attempt ended.
    pub(crate) fn settle(self, outcome: Outcome) {
        let result = match &outcome {
            Outcome::Sent(result) => Some(result),
            Outcome::Refused => None,
            Outcome::Uncertain => return,
        };
        if let Ok(db) = open_gxserver_database(&self.paths) {
            let _ = self.write(&db, result);
        }
    }

    pub(crate) async fn settle_wait(self, outcome: Outcome) {
        let result = match outcome {
            Outcome::Sent(result) => Some(result),
            Outcome::Refused => None,
            Outcome::Uncertain => return,
        };
        // A permanent error leaves the existing sending row for transcript reconciliation.
        // Never turn a missing receipt into a request to submit the message again.
        let _ = self
            .ledger(move |attempt, db| {
                attempt
                    .write(db, result.as_ref())
                    .map_err(Failure::sql("settle"))
            })
            .await;
    }

    /// `None` is a refusal.
    fn write(&self, db: &Connection, result: Option<&Value>) -> rusqlite::Result<usize> {
        db.execute(
            r#"
            UPDATE session_chat_send_requests
            SET state = ?4, response = ?5, updatedAtMs = ?6
            WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3
            "#,
            params![
                self.key.project_id,
                self.key.session_id,
                self.key.send_request_id,
                if result.is_some() {
                    STATE_SENT
                } else {
                    STATE_REFUSED
                },
                result.map(Value::to_string),
                now_ms(),
            ],
        )
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        in_flight_sends()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.key);
        let _ = self.done.send(true);
    }
}

fn in_flight_sends() -> &'static Mutex<HashMap<SendRequestKey, watch::Receiver<bool>>> {
    static IN_FLIGHT: OnceLock<Mutex<HashMap<SendRequestKey, watch::Receiver<bool>>>> =
        OnceLock::new();
    IN_FLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Looks the id up and, when nothing with it reached the agent, claims it for a new attempt.
pub(crate) fn begin(
    paths: &GxserverPaths,
    key: &SendRequestKey,
    endpoint: &str,
    needles: &[String],
) -> Result<Begin, DomainStateError> {
    let attempt = match reserve_attempt(paths, key) {
        Ok(a) => a,
        Err(waiting) => return Ok(Begin::InFlight(waiting)),
    };
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    let existing = claim(&db, key, endpoint, needles, None).map_err(|failure| failure.error)?;
    Ok(existing.unwrap_or(Begin::Send(attempt)))
}

/// Wait for the ledger separately from the agent. A queued delivery that already checked the
/// transcript can explicitly reclaim an interrupted attempt.
pub(crate) async fn begin_wait(
    paths: &GxserverPaths,
    key: &SendRequestKey,
    endpoint: &'static str,
    needles: &[String],
    retry_since: Option<i64>,
) -> Result<Begin, DomainStateError> {
    let attempt = match reserve_attempt(paths, key) {
        Ok(a) => a,
        Err(waiting) => return Ok(Begin::InFlight(waiting)),
    };
    attempt
        .claim_wait(endpoint.into(), needles.to_vec(), retry_since)
        .await
}

impl Attempt {
    async fn claim_wait(
        self,
        endpoint: String,
        needles: Vec<String>,
        retry_since: Option<i64>,
    ) -> Result<Begin, DomainStateError> {
        let (attempt, existing) = self
            .ledger(move |attempt, db| claim(db, &attempt.key, &endpoint, &needles, retry_since))
            .await?;
        Ok(existing.unwrap_or(Begin::Send(attempt)))
    }
}

fn claim(
    db: &Connection,
    key: &SendRequestKey,
    endpoint: &str,
    needles: &[String],
    retry_since: Option<i64>,
) -> Result<Option<Begin>, Failure> {
    prune(db, key)?;
    let row = db
        .query_row(
            r#"
            SELECT state, response, needles, createdAtMs FROM session_chat_send_requests
            WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3
            "#,
            params![key.project_id, key.session_id, key.send_request_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()
        .map_err(Failure::sql("lookup"))?;
    match row {
        Some((state, response, _, _)) if state == STATE_SENT => Ok(Some(Begin::Sent(
            response
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_else(|| json!({})),
        ))),
        Some((state, _, stored_needles, since_ms))
            if state == STATE_SENDING && retry_since != Some(since_ms) =>
        {
            Ok(Some(Begin::Interrupted {
                since_ms,
                needles: serde_json::from_str(&stored_needles).unwrap_or_default(),
            }))
        }
        Some((state, ..)) if state == STATE_TAKEN_BACK => Ok(Some(Begin::TakenBack)),
        _ => {
            start_attempt(db, key, endpoint, needles)?;
            Ok(None)
        }
    }
}

/// Refuses every send that comes with this id from here on, unless one went out before: a copy can still be on its way
/// over a connection the client gave up on. The id is reserved as for a send, so whichever comes first wins.
pub(crate) fn take_back(
    paths: &GxserverPaths,
    key: &SendRequestKey,
) -> Result<TakeBack, DomainStateError> {
    let Ok(_reserved) = reserve_attempt(paths, key) else {
        return Ok(TakeBack::InFlight);
    };
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    let written = db
        .execute(
            r#"
            INSERT INTO session_chat_send_requests (
              projectId, sessionId, sendRequestId, endpoint, state, createdAtMs, updatedAtMs
            ) VALUES (?1, ?2, ?3, '', ?4, ?5, ?5)
            ON CONFLICT (projectId, sessionId, sendRequestId) DO UPDATE SET
              state = excluded.state, updatedAtMs = excluded.updatedAtMs
            WHERE state IN (?4, ?6)
            "#,
            params![
                key.project_id,
                key.session_id,
                key.send_request_id,
                STATE_TAKEN_BACK,
                now_ms(),
                STATE_REFUSED,
            ],
        )
        .map_err(sql_error)?;
    Ok(if written > 0 {
        TakeBack::Done
    } else {
        TakeBack::TooLate
    })
}

/// Claims an id whose earlier attempt was interrupted, for a send the user asked for again
/// knowing it may have arrived (a queued prompt they retried after a restart).
pub(crate) fn begin_again(
    paths: &GxserverPaths,
    key: &SendRequestKey,
    endpoint: &str,
    needles: &[String],
) -> Result<Begin, DomainStateError> {
    let attempt = match reserve_attempt(paths, key) {
        Ok(a) => a,
        Err(waiting) => return Ok(Begin::InFlight(waiting)),
    };
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    start_attempt(&db, key, endpoint, needles).map_err(|failure| failure.error)?;
    Ok(Begin::Send(attempt))
}

fn start_attempt(
    db: &Connection,
    key: &SendRequestKey,
    endpoint: &str,
    needles: &[String],
) -> Result<(), Failure> {
    let now = now_ms();
    // A handoff can commit after routing but before the id is claimed.
    // Reserve against the same SQLite snapshot as the retirement check.
    let claimed=db.execute(
        r#"
        INSERT INTO session_chat_send_requests (
          projectId, sessionId, sendRequestId, endpoint, state, needles, response,
          createdAtMs, updatedAtMs
        )
        SELECT ?1, ?2, ?3, ?4, 'sending', ?5, NULL, ?6, ?6
        WHERE ?4 NOT IN ('/api/sendSessionChatMessage','/api/queueSessionChatPrompt','queuedPromptDelivery')
        OR NOT EXISTS(SELECT 1 FROM role_handoffs WHERE sourceProjectId=?1 AND sourceSessionId=?2 AND state='committed')
        ON CONFLICT (projectId, sessionId, sendRequestId) DO UPDATE SET
          endpoint = excluded.endpoint, state = 'sending', needles = excluded.needles,
          response = NULL, createdAtMs = excluded.createdAtMs, updatedAtMs = excluded.updatedAtMs
        "#,
        params![
            key.project_id,
            key.session_id,
            key.send_request_id,
            endpoint,
            json!(needles).to_string(),
            now,
        ],
    )
    .map_err(Failure::sql("claim"))?;
    if claimed == 0 {
        return Err(DomainStateError {
            code: "targetRetired",
            message: "The coordinator changed. Retry the same request at the verified successor."
                .into(),
        }
        .into());
    }
    Ok(())
}

// The guard drops on a ledger hit or error as well as after an actual
// send. Only the same request ID waits for this database lookup.
fn reserve_attempt(
    paths: &GxserverPaths,
    key: &SendRequestKey,
) -> Result<Attempt, watch::Receiver<bool>> {
    let mut in_flight = in_flight_sends()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(done) = in_flight.get(key) {
        return Err(done.clone());
    }
    let (done, waiting) = watch::channel(false);
    in_flight.insert(key.clone(), waiting);
    Ok(Attempt {
        key: key.clone(),
        paths: paths.clone(),
        done,
    })
}

/// Whether a send with this id is being typed right now, so nobody can say yet how it ends.
pub(crate) fn in_flight(key: &SendRequestKey) -> bool {
    in_flight_sends()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains_key(key)
}

/// Whether a send with this id already went out or is going out now: a caller retrying an
/// interrupting send uses it to skip the interrupt the first attempt already made.
pub(crate) fn was_attempted(paths: &GxserverPaths, key: &SendRequestKey) -> bool {
    if in_flight(key) {
        return true;
    }
    // A failed lookup is never proof of a fresh send. Do not repeat the interrupt or
    // forward an old id to another session while its first receipt cannot be read.
    let Ok(db) = open_gxserver_database(paths) else {
        return true;
    };
    db.query_row(
        r#"
        SELECT state FROM session_chat_send_requests
        WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3
        "#,
        params![key.project_id, key.session_id, key.send_request_id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_or(true, |state| {
        state.is_some_and(|state| state != STATE_REFUSED)
    })
}

/// When the attempt behind this id began (ms), for a replay that must be judged by the time of the
/// original send (coordinators/reopen.rs).
pub(crate) fn send_request_created_ms(paths: &GxserverPaths, key: &SendRequestKey) -> Option<i64> {
    let db = open_gxserver_database(paths).ok()?;
    db.query_row(
        r#"
        SELECT createdAtMs FROM session_chat_send_requests
        WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3
        "#,
        params![key.project_id, key.session_id, key.send_request_id],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// The result stored for a settled send, as a replay of it answers.
pub(crate) fn stored_send_result(
    paths: &GxserverPaths,
    key: &SendRequestKey,
) -> Option<Map<String, Value>> {
    let db = open_gxserver_database(paths).ok()?;
    let text: String = db
        .query_row(
            r#"
            SELECT response FROM session_chat_send_requests
            WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3 AND state = 'sent'
            "#,
            params![key.project_id, key.session_id, key.send_request_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()?;
    serde_json::from_str::<Value>(&text)
        .ok()?
        .as_object()
        .cloned()
}

/// What is on disk about an id: its answer, or `None` in it for an attempt that was cut off.
/// Nothing for one that was refused or never came; an error when that can't be read.
pub(crate) fn on_disk(
    paths: &GxserverPaths,
    key: &SendRequestKey,
) -> Result<Option<Option<Value>>, DomainStateError> {
    let db = open_gxserver_database(paths).map_err(internal_error)?;
    let row: Option<(String, Option<String>)> = db
        .query_row(
            r#"
            SELECT state, response FROM session_chat_send_requests
            WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3
            "#,
            params![key.project_id, key.session_id, key.send_request_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sql_error)?;
    Ok(match row {
        Some((state, response)) if state == STATE_SENT => Some(Some(
            (response.and_then(|text| serde_json::from_str(&text).ok())).unwrap_or_default(),
        )),
        Some((state, _)) if state == STATE_SENDING => Some(None),
        _ => None,
    })
}

/// Settles an interrupted attempt the transcript proved arrived.
pub(crate) fn mark_sent(paths: &GxserverPaths, key: &SendRequestKey, result: &Value) {
    if let Ok(db) = open_gxserver_database(paths) {
        let _ = db.execute(
            r#"
            UPDATE session_chat_send_requests SET state = 'sent', response = ?4, updatedAtMs = ?5
            WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3
            "#,
            params![
                key.project_id,
                key.session_id,
                key.send_request_id,
                result.to_string(),
                now_ms()
            ],
        );
    }
}

/// Settles an interrupted attempt the transcript proved arrived, unless another replay of it
/// settled it first: then that replay's stored answer stands and is returned, so two replays
/// running at once answer the same.
///
/// CDXC:SessionChat 2026-11-11 FIX:
/// GitHub #554 (a comment of its author's): two replays of a send cut off by a restart both saw it unsettled, and the second one's plain "recovered" answer overwrote what the first stored, the thread reopen it had recorded included (session_chat_send/send_reopen.rs). Only nothing was delivered twice; the answers differed. The first settle wins now.
pub(crate) fn mark_recovered(paths: &GxserverPaths, key: &SendRequestKey, result: &Value) -> Value {
    let Ok(db) = open_gxserver_database(paths) else {
        return result.clone();
    };
    let changed = db
        .execute(
            r#"
            UPDATE session_chat_send_requests SET state = 'sent', response = ?4, updatedAtMs = ?5
            WHERE projectId = ?1 AND sessionId = ?2 AND sendRequestId = ?3 AND state <> 'sent'
            "#,
            params![
                key.project_id,
                key.session_id,
                key.send_request_id,
                result.to_string(),
                now_ms()
            ],
        )
        .unwrap_or(0);
    if changed > 0 {
        return result.clone();
    }
    stored_send_result(paths, key)
        .map(Value::Object)
        .unwrap_or_else(|| result.clone())
}

/// Whether the session's transcript records a user turn carrying the text since the interrupted
/// attempt began. False when it cannot tell (no text to match, no transcript yet).
pub(crate) async fn interrupted_send_arrived(
    paths: &GxserverPaths,
    server_id: &str,
    key: &SendRequestKey,
    since_ms: i64,
    needles: &[String],
) -> bool {
    interrupted_send_recorded(paths, server_id, key, since_ms, needles).await == Some(true)
}

/// As `interrupted_send_arrived`, with `None` where it cannot tell.
#[crate::one_copy]
pub(crate) async fn interrupted_send_recorded(
    paths: &GxserverPaths,
    server_id: &str,
    key: &SendRequestKey,
    since_ms: i64,
    needles: &[String],
) -> Option<bool> {
    if needles.is_empty() {
        return None;
    }
    let paths = paths.clone();
    let server_id = server_id.to_string();
    let key = key.clone();
    let needles = needles.to_vec();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let session = DomainRepository::new(&db, server_id.as_str())
            .get_session(&key.project_id, &key.session_id)
            .ok()??;
        crate::coordinators::transcript_records_message(
            &session,
            &needles,
            since_ms,
            &mut Default::default(),
        )
    })
    .await
    .ok()
    .flatten()
}

/// CDXC:SessionChat 2026-10-05 WHY:
/// A retried send must never deliver the same message twice. Every send RPC (`sendSessionChatMessage`, `queueSessionChatPrompt`, `answerSessionChatPrompt`) carries a client-made `sendRequestId`, and gxserver keeps a persisted ledger of the ids it took per session (24 hours, newest 500). A repeated id returns the first attempt's result with `duplicate: true` instead of typing again; a repeat that arrives while the first attempt still runs waits for it; an attempt a refusal ended (nothing was submitted) may run again under the same id. The attempt runs in its own task, so a client that drops the connection mid-send cannot cut it off and leave its retry guessing. An attempt a gxserver restart cut off is settled against the agent's transcript: shown means sent, otherwise the retry is refused with `sendOutcomeUnknown` rather than typed again, because the agent may still have it. A client that sends no id (older desktop, phone or CLI builds) gets one generated here, which names the send in the result and the failure log but cannot recognise that client's own retries.
pub(crate) async fn send_once<F, Fut>(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    send: F,
) -> RoutedResponse
where
    F: FnOnce(AppState, String, String, Value) -> Fut + Send + 'static,
    Fut: Future<Output = RoutedResponse> + Send + 'static,
{
    let Ok(params) = read_domain_rpc_params(body) else {
        return send(state.clone(), endpoint_path, request_id, body.clone()).await;
    };
    let project_id = trimmed(&params, "projectId");
    let session_id = trimmed(&params, "sessionId");
    if project_id.is_empty() || session_id.is_empty() {
        return send(state.clone(), endpoint_path, request_id, body.clone()).await;
    }
    let (send_request_id, client_named) = match read_send_request_id(&params) {
        Ok(Some(id)) => (
            id,
            params.get(GENERATED_ID_PARAM).and_then(Value::as_bool) != Some(true),
        ),
        Ok(None) => (uuid::Uuid::new_v4().to_string(), false),
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let mut body = body.clone();
    body["params"][SEND_REQUEST_ID_PARAM] = json!(send_request_id);
    let key = SendRequestKey::new(&project_id, &session_id, &send_request_id);
    let needles = params
        .get("text")
        .and_then(Value::as_str)
        .map(crate::coordinators::delivery_needles)
        .unwrap_or_default();
    let attempt = loop {
        match reserve_attempt(&state.paths, &key) {
            Ok(attempt) => break attempt,
            Err(mut done) => {
                if tokio::time::timeout(IN_FLIGHT_WAIT, done.wait_for(|done| *done))
                    .await
                    .is_err()
                {
                    return with_send_request_id(
                        domain_error_response(
                            endpoint_path,
                            request_id,
                            DomainStateError {
                                code: "sendInProgress",
                                message: "This message is still being sent. Read the chat before sending it again.".to_string(),
                            },
                        ),
                        &send_request_id,
                    );
                }
            }
        }
    };
    let task_state = state.clone();
    let task_endpoint = endpoint_path.clone();
    let task_request_id = request_id.clone();
    let id = send_request_id.clone();
    // Start the detached task before the first database wait. A disconnect while claiming
    // the id must not strand a 'sending' row without anyone left to dispatch it.
    let caller = crate::audit::current_caller();
    let attempt_task = tokio::spawn(crate::audit::within_caller(caller, async move {
        let begun = attempt
            .claim_wait(task_endpoint.clone(), needles, None)
            .await;
        match begun {
            Err(error) => with_send_request_id(
                domain_error_response(task_endpoint, task_request_id, error),
                &id,
            ),
            Ok(Begin::Send(attempt)) => {
                let response = CLIENT_NAMED_SEND
                    .scope(
                        client_named,
                        send(task_state, task_endpoint, task_request_id, body),
                    )
                    .await;
                let (response, outcome) = name_send_in_response(response, &id).await;
                attempt.settle_wait(outcome).await;
                response
            }
            Ok(Begin::Sent(result)) => replay(task_endpoint, task_request_id, result, &id),
            Ok(Begin::TakenBack) => with_send_request_id(
                domain_error_response(task_endpoint, task_request_id, taken_back()),
                &id,
            ),
            Ok(Begin::InFlight(_)) => unreachable!(),
            Ok(Begin::Interrupted { since_ms, needles }) => {
                if interrupted_send_arrived(
                    &task_state.paths,
                    task_state.metadata.server_id.as_str(),
                    &key,
                    since_ms,
                    &needles,
                )
                .await
                {
                    let result = mark_recovered(
                        &task_state.paths,
                        &key,
                        &json!({ "queued": true, "recoveredAfterRestart": true }),
                    );
                    return replay(task_endpoint, task_request_id, result, &id);
                }
                with_send_request_id(
                    domain_error_response(
                        task_endpoint,
                        task_request_id,
                        DomainStateError {
                            code: SEND_OUTCOME_UNKNOWN,
                            message: "Ghostex restarted while this message was being sent. Check the chat, then send it again if it isn't there.".to_string(),
                        },
                    ),
                    &id,
                )
            }
        }
    }));
    match attempt_task.await {
        Ok(response) => response,
        Err(_) => with_send_request_id(
            domain_error_response(
                endpoint_path,
                request_id,
                DomainStateError {
                    code: "internalError",
                    message:
                        "The send stopped unexpectedly. Read the chat before sending it again."
                            .to_string(),
                },
            ),
            &send_request_id,
        ),
    }
}

pub(crate) fn taken_back() -> DomainStateError {
    DomainStateError {
        code: SEND_TAKEN_BACK,
        message: "You took this message back before it arrived.".to_string(),
    }
}

/// The client's `sendRequestId`, if it sent one.
pub(crate) fn read_send_request_id(
    params: &Map<String, Value>,
) -> Result<Option<String>, DomainStateError> {
    match params.get(SEND_REQUEST_ID_PARAM) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id))
            if !id.trim().is_empty() && id.trim().chars().count() <= MAX_SEND_REQUEST_ID_CHARS =>
        {
            Ok(Some(id.trim().to_string()))
        }
        Some(_) => Err(DomainStateError {
            code: "invalidParams",
            message: format!(
                "sendRequestId must be a string of 1 to {MAX_SEND_REQUEST_ID_CHARS} characters."
            ),
        }),
    }
}

/// Puts the id on the response (in `result` on success, beside `error` on a refusal) and
/// returns how the attempt ended.
#[crate::one_copy]
async fn name_send_in_response(
    routed: RoutedResponse,
    send_request_id: &str,
) -> (RoutedResponse, Outcome) {
    let RoutedResponse {
        endpoint_path,
        response,
    } = routed;
    let (mut parts, body) = response.into_parts();
    let succeeded = parts.status.is_success();
    let bytes = to_bytes(body, RESPONSE_MAX_BYTES).await.unwrap_or_default();
    let mut envelope: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let mut result = None;
    let mut refused = false;
    if let Some(object) = envelope.as_object_mut() {
        if succeeded {
            if let Some(Value::Object(fields)) = object.get_mut("result") {
                fields.insert(SEND_REQUEST_ID_PARAM.to_string(), json!(send_request_id));
            }
            result = object.get("result").cloned();
        } else {
            refused = object
                .get("error")
                .and_then(Value::as_str)
                .is_some_and(submitted_nothing);
            object.insert(SEND_REQUEST_ID_PARAM.to_string(), json!(send_request_id));
        }
    }
    let bytes = if envelope.is_null() {
        bytes.to_vec()
    } else {
        envelope.to_string().into_bytes()
    };
    parts.headers.remove(CONTENT_LENGTH);
    parts
        .extensions
        .insert(SendRequestIdExtension(send_request_id.to_string()));
    (
        RoutedResponse {
            endpoint_path,
            response: Response::from_parts(parts, Body::from(bytes)),
        },
        if succeeded {
            // A success without a result object still counts as sent.
            Outcome::Sent(result.unwrap_or_else(|| json!({})))
        } else if refused {
            Outcome::Refused
        } else {
            Outcome::Uncertain
        },
    )
}

fn replay(
    endpoint_path: String,
    request_id: String,
    mut result: Value,
    send_request_id: &str,
) -> RoutedResponse {
    if let Some(fields) = result.as_object_mut() {
        fields.insert(SEND_REQUEST_ID_PARAM.to_string(), json!(send_request_id));
        fields.insert("duplicate".to_string(), json!(true));
    }
    let mut response = routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    );
    response
        .response
        .extensions_mut()
        .insert(SendRequestIdExtension(send_request_id.to_string()));
    response
}

fn with_send_request_id(mut response: RoutedResponse, send_request_id: &str) -> RoutedResponse {
    response
        .response
        .extensions_mut()
        .insert(SendRequestIdExtension(send_request_id.to_string()));
    response
}

fn prune(db: &Connection, key: &SendRequestKey) -> Result<(), Failure> {
    static LAST_PRUNED_MS: AtomicI64 = AtomicI64::new(0);
    let now = now_ms();
    if now - LAST_PRUNED_MS.load(Ordering::Relaxed) >= PRUNE_EVERY_MS {
        LAST_PRUNED_MS.store(now, Ordering::Relaxed);
        db.execute(
            "DELETE FROM session_chat_send_requests WHERE updatedAtMs < ?1",
            params![now - RETENTION_MS],
        )
        .map_err(Failure::sql("expire"))?;
    }
    db.execute(
        r#"
        DELETE FROM session_chat_send_requests
        WHERE projectId = ?1 AND sessionId = ?2 AND state <> 'sending'
          AND sendRequestId NOT IN (
            SELECT sendRequestId FROM session_chat_send_requests
            WHERE projectId = ?1 AND sessionId = ?2
            ORDER BY updatedAtMs DESC LIMIT ?3
          )
        "#,
        params![key.project_id, key.session_id, MAX_ROWS_PER_SESSION],
    )
    .map_err(Failure::sql("prune"))?;
    Ok(())
}

fn trimmed(params: &Map<String, Value>, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn internal_error(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: error.to_string(),
    }
}

fn sql_error(error: rusqlite::Error) -> DomainStateError {
    internal_error(format!("SQLite gxserver state error: {error}"))
}
