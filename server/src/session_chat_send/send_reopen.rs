//! The `/api/sendSessionChatMessage` route's send: the plain send, plus what a message from a
//! caller means for coordinators. It reopens a done thread it is sent to (coordinators/reopen.rs)
//! and asks a coordinator Ghostex gave up on to try its reports again
//! (`request_report_retry`, server/src/server/coordinator_report_retry.rs). gxserver's own sends
//! (reports, nudges, automations) call `handle_send_session_chat_message_http` and do neither, and
//! a raw key (`key`, such as Shift+Tab's mode change) is no message, so it does neither either.

use super::*;

use axum::body::{to_bytes, Body};
use axum::http::{header::CONTENT_LENGTH, Response};

use crate::coordinators::{
    apply_reopen, caller_may_reopen, prepare_reopen, ReopenPlan, SessionKey,
};
use crate::security::Principal;
use crate::session_chat_send_requests::{send_once, SendRequestKey, SEND_REQUEST_ID_PARAM};

/// Result field: the send ran the reopen check, so a replay of it answers from the ledger as is.
const REOPEN_CHECKED: &str = "threadReopenChecked";
const RESPONSE_MAX_BYTES: usize = 16 * 1024 * 1024;

#[crate::one_copy]
pub(crate) async fn handle_send_session_chat_message_from(
    state: &AppState,
    caller: &Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    // `agents send --with-next`: held for the session's next message, not typed (with_next.rs).
    // A lead's `--with-next` note owes no turn: it rides in whatever message the session gets next,
    // usually the user's (CDXC:LeadLinks 2026-11-20 in agents/lead_links `note_lead_send_body`).
    // A coordinator's thread whose worktree was cleaned up can't run, so a message to it is refused
    // now, with what to do, instead of waiting in its queue for a wake that is refused every time
    // (CDXC:WorkMode 2026-11-20 at `cleaned_thread_wake_refusal` in work_mode/cleanup.rs).
    // Route late messages sent to a retired/handed-off owner to its verified successor BEFORE
    // `send_once` (so `sendRequestId` deduplicates against the successor) and refuse waking a
    // closed retired copy. Interactive desktop/phone user typing into a still-open backup tab
    // stays untouched.
    let is_interactive_user_composer =
        matches!(caller, Principal::Owner { .. } | Principal::Device { .. })
            && body
                .pointer("/params/via")
                .and_then(Value::as_str)
                .is_none();
    let (effective_body, route_info) =
        match resolve_handoff_send_body(state, body, is_interactive_user_composer) {
            Ok(pair) => pair,
            Err(error) => {
                return crate::server::domain_error_response(endpoint_path, request_id, error);
            }
        };
    let body = &effective_body;
    if route_info.is_some() {
        if let Some(refused) =
            crate::server::check_routed_send(state, caller, &endpoint_path, &request_id, body)
        {
            return refused;
        }
    }

    if let Some(refusal) = target_key(body).and_then(|key| cleaned_thread_refusal(state, &key)) {
        return crate::server::domain_error_response(
            endpoint_path,
            request_id,
            DomainStateError::bad_request(refusal),
        );
    }
    if let Some(held) = hold_with_next_response(state, caller, &endpoint_path, &request_id, body) {
        return attach_send_route_info(held, route_info).await;
    }
    let started_ms = chrono::Utc::now().timestamp_millis();
    let attempt_caller = caller.clone();
    let response = send_once(
        state,
        endpoint_path,
        request_id,
        body,
        move |state, endpoint_path, request_id, body| async move {
            let target = target_key(&body).filter(|_| is_message(&body));
            let plan = match &target {
                Some(key) => plan_reopen(&state, &attempt_caller, key, started_ms).await,
                None => None,
            };
            // A worker its coordinator returns to after its prompt cache expired is compacted
            // first (CDXC:Coordinators 2026-11-15 in server/src/carry_on_compaction.rs).
            let compaction = match &target {
                Some(key) => plan_worker_compaction(&state, key, &message_text(&body)).await,
                None => None,
            };
            // The user's own send is recorded now that the send ledger took it (never for a
            // replay it answers), before it is typed: its quotes check the record
            // (sender_mark.rs `note_accepted_user_send`); a refused or failed send withdraws it.
            let noted = super::sender_mark::note_accepted_user_send(&state.paths, &body);
            let raise_refusal =
                crate::connected_computers::user_acted::raise_refusal(&attempt_caller);
            let response = match &compaction {
                Some(compaction) => {
                    send_after_compaction(
                        &state,
                        endpoint_path,
                        request_id,
                        &body,
                        compaction,
                        raise_refusal.as_deref(),
                    )
                    .await
                }
                None => {
                    send_session_chat_message_attempt(
                        &state,
                        endpoint_path,
                        request_id,
                        &body,
                        raise_refusal.as_deref(),
                    )
                    .await
                }
            };
            if !response.response.status().is_success() {
                super::sender_mark::withdraw_user_send(&state.paths, noted);
                return response;
            }
            let mut fields = Map::new();
            fields.insert(REOPEN_CHECKED.to_string(), json!(true));
            if let Some(compaction) = &compaction {
                fields.insert("compactedFirst".to_string(), compaction.to_value());
            }
            if let Some(plan) = plan {
                if run_reopen(&state, plan.clone(), sent_message(&body, started_ms)).await {
                    fields.insert("reopenedThread".to_string(), json!(true));
                    fields.insert("heldReport".to_string(), json!(plan.held_report));
                }
            }
            if let Some(key) = &target {
                crate::coordinators::task_wait::cancel(&key.0, &key.1);
                crate::server::request_report_retry(key);
                // A lead's message to a session linked to it: the turn it starts is owed a report
                // (CDXC:LeadLinks 2026-11-20 in agents/lead_links/mod.rs).
                let (lead_state, lead_caller, lead_target) =
                    (state.clone(), attempt_caller.clone(), key.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(db) = open_gxserver_database(&lead_state.paths) {
                        crate::agents::lead_links::note_lead_send(&db, &lead_caller, &lead_target);
                    }
                })
                .await;
            }
            edit_result(response, |result| result.extend(fields)).await
        },
    )
    .await;
    let final_response = recover_replayed_reopen(state, caller, body, response).await;
    attach_send_route_info(final_response, route_info).await
}

/// CDXC:Coordinators 2026-11-10 WHY:
/// An attempt a gxserver restart cut off is settled by the ledger from the agent's transcript, with a stored result that never ran the reopen check. Its replay runs the check here, judged by the time the original attempt began (the ledger row's `createdAtMs`), so a Mark Done given since still wins. The held reply cannot be known after the fact, so none is returned.
async fn recover_replayed_reopen(
    state: &AppState,
    caller: &Principal,
    body: &Value,
    response: RoutedResponse,
) -> RoutedResponse {
    let (Some(target), Some(send_request_id)) = (
        target_key(body),
        body.get("params")
            .and_then(|params| params.get(SEND_REQUEST_ID_PARAM))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
    ) else {
        return response;
    };
    if !response.response.status().is_success() || !is_message(body) {
        return response;
    }
    let (response, result) = read_result(response).await;
    let unchecked = result.as_ref().is_some_and(|result| {
        result.get("duplicate") == Some(&json!(true))
            && result.get(REOPEN_CHECKED) != Some(&json!(true))
    });
    if !unchecked {
        return response;
    }
    let ledger_key = SendRequestKey::new(&target.0, &target.1, &send_request_id);
    // Replays of one recovered send take turns, so the first one's outcome is the one stored and
    // answered: a second would find the thread already reopened and store "not reopened".
    static RECOVERING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = RECOVERING.lock().await;
    if let Some(stored) =
        crate::session_chat_send_requests::stored_send_result(&state.paths, &ledger_key)
            .filter(|stored| stored.get(REOPEN_CHECKED) == Some(&json!(true)))
    {
        return edit_result(response, |result| {
            for field in [REOPEN_CHECKED, "reopenedThread", "heldReport"] {
                if let Some(value) = stored.get(field) {
                    result.insert(field.to_string(), value.clone());
                }
            }
        })
        .await;
    }
    let Some(send_ms) =
        crate::session_chat_send_requests::send_request_created_ms(&state.paths, &ledger_key)
    else {
        return response;
    };
    let mut fields = Map::new();
    fields.insert(REOPEN_CHECKED.to_string(), json!(true));
    if let Some(plan) = plan_reopen(state, caller, &target, send_ms).await {
        if run_reopen(state, plan, sent_message(body, send_ms)).await {
            fields.insert("reopenedThread".to_string(), json!(true));
            fields.insert("heldReport".to_string(), Value::Null);
        }
    }
    // Stored with the send, so the next replay answers the same without checking again.
    let mut stored = result.unwrap_or_default();
    stored.remove("duplicate");
    stored.extend(fields.clone());
    crate::session_chat_send_requests::mark_sent(&state.paths, &ledger_key, &Value::Object(stored));
    edit_result(response, |result| result.extend(fields)).await
}

async fn plan_worker_compaction(
    state: &AppState,
    key: &SessionKey,
    text: &str,
) -> Option<crate::carry_on_compaction::WorkerCompaction> {
    let (state, key, text) = (state.clone(), key.clone(), text.to_string());
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).ok()?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        crate::carry_on_compaction::plan_worker_compaction(&repository, &key, &text)
    })
    .await
    .ok()
    .flatten()
}

/// Types the compact command now, then holds the message in the worker's queue, which types it
/// once the compaction's turn ends and the input box is back.
#[crate::one_copy]
async fn send_after_compaction(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
    compaction: &crate::carry_on_compaction::WorkerCompaction,
    raise_refusal: Option<&str>,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let mut compact = params.clone();
    compact.insert("text".to_string(), json!(compaction.command));
    compact.insert(
        crate::chat_compactions::CAUSE_PARAM.to_string(),
        json!(crate::chat_compactions::WORKER),
    );
    compact.remove("imagePaths");
    compact.remove("interrupt");
    compact.remove("draftVersion");
    if let Some(id) = params.get(SEND_REQUEST_ID_PARAM).and_then(Value::as_str) {
        compact.insert(
            SEND_REQUEST_ID_PARAM.to_string(),
            json!(format!("{id}-compact")),
        );
    } else {
        compact.remove(SEND_REQUEST_ID_PARAM);
    }
    let compacted = send_session_chat_message_attempt(
        state,
        endpoint_path.clone(),
        uuid::Uuid::new_v4().to_string(),
        &json!({ "params": compact }),
        super::send_http::NOT_RAISING,
    )
    .await;
    // A worker that would not take the command gets the message the usual way.
    if !compacted.response.status().is_success() {
        return send_session_chat_message_attempt(
            state,
            endpoint_path,
            request_id,
            body,
            raise_refusal,
        )
        .await;
    }
    let target = match resolve_session_chat_send_target(state, &params, "sendSessionChatMessage") {
        Ok(target) => target,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    let text = message_text(body);
    crate::session_chat_send_wake::queue_startup_send(
        state,
        endpoint_path,
        request_id,
        &params,
        &target,
        &text,
    )
}

/// A message, not a raw key: `key` carries a keystroke with no text (send_http.rs).
fn is_message(body: &Value) -> bool {
    body.pointer("/params/key").is_none_or(Value::is_null)
}

/// What the delivery watch keeps: the message's text, its `sendRequestId` (what the sender's
/// confirmation names), and when it was sent.
fn sent_message(body: &Value, sent_ms: i64) -> Option<(String, Option<String>, i64)> {
    let send_id = body
        .get("params")
        .and_then(|params| params.get(SEND_REQUEST_ID_PARAM))
        .and_then(Value::as_str)
        .map(str::to_string);
    Some((message_text(body), send_id, sent_ms))
}

/// The refusal for a message to a cleaned-up coordinator thread, when `key` is one.
fn cleaned_thread_refusal(state: &AppState, key: &SessionKey) -> Option<String> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let session = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&key.0, &key.1)
        .ok()??;
    crate::work_mode::cleaned_thread_wake_refusal(&session)
}

fn target_key(body: &Value) -> Option<SessionKey> {
    let read = |field: &str| {
        body.pointer(&format!("/params/{field}"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some((read("projectId")?, read("sessionId")?))
}

fn message_text(body: &Value) -> String {
    body.pointer("/params/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[crate::one_copy]
async fn plan_reopen(
    state: &AppState,
    caller: &Principal,
    key: &SessionKey,
    send_ms: i64,
) -> Option<ReopenPlan> {
    let (state, caller, key) = (state.clone(), caller.clone(), key.clone());
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).ok()?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        prepare_reopen(&db, &repository, &key, send_ms, |thread| {
            caller_may_reopen(&caller, thread)
        })
        .ok()
        .flatten()
    })
    .await
    .ok()
    .flatten()
}

/// The reopen plan for the user's answers on a Live page sent to thread `key`
/// (visual_pages/delivery.rs): the page's unguessable id is its grant and the answers are the
/// user's own, so they reopen a done thread as the user's own doors do (`caller_may_reopen`).
/// CDXC:Coordinators 2026-12-08 in visual_pages/thread_answers.rs.
#[crate::one_copy]
pub(crate) async fn plan_page_answer_reopen(
    state: &AppState,
    key: &SessionKey,
    send_ms: i64,
) -> Option<ReopenPlan> {
    let (state, key) = (state.clone(), key.clone());
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).ok()?;
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        prepare_reopen(&db, &repository, &key, send_ms, |_| true)
            .ok()
            .flatten()
    })
    .await
    .ok()
    .flatten()
}

/// Reopens the thread [`plan_page_answer_reopen`] planned once the answers were sent, with the
/// delivery watch on them; true when it reopened.
#[crate::one_copy]
pub(crate) async fn apply_page_answer_reopen(
    state: &AppState,
    plan: ReopenPlan,
    message: String,
    send_request_id: String,
) -> bool {
    let send_ms = plan.send_ms;
    run_reopen(state, plan, Some((message, Some(send_request_id), send_ms))).await
}

/// Reopens the planned thread and republishes it; true when it reopened.
#[crate::one_copy]
async fn run_reopen(
    state: &AppState,
    plan: ReopenPlan,
    watch: Option<(String, Option<String>, i64)>,
) -> bool {
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return false;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let watch = watch
            .as_ref()
            .map(|(text, send_id, sent)| (text.as_str(), send_id.as_deref(), *sent));
        let reopened = apply_reopen(&db, &repository, &plan, watch).unwrap_or(false);
        if reopened {
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                &state,
                &plan.thread_key.0,
                &plan.thread_key.1,
            );
            let _ = crate::server::schedule_presentation_session_delta(
                &state,
                &db,
                &repository,
                &plan.thread_key.0,
                &plan.thread_key.1,
            );
        }
        reopened
    })
    .await
    .unwrap_or(false)
}

/// The response with its body read, and the `result` object of a success.
async fn read_result(routed: RoutedResponse) -> (RoutedResponse, Option<Map<String, Value>>) {
    let RoutedResponse {
        endpoint_path,
        response,
    } = routed;
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, RESPONSE_MAX_BYTES).await.unwrap_or_default();
    let result = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|envelope| envelope.get("result").and_then(Value::as_object).cloned());
    (
        RoutedResponse {
            endpoint_path,
            response: Response::from_parts(parts, Body::from(bytes)),
        },
        result,
    )
}

/// Changes the `result` object of a success response; anything else passes through.
async fn edit_result(
    routed: RoutedResponse,
    edit: impl FnOnce(&mut Map<String, Value>),
) -> RoutedResponse {
    let RoutedResponse {
        endpoint_path,
        response,
    } = routed;
    let (mut parts, body) = response.into_parts();
    let bytes = to_bytes(body, RESPONSE_MAX_BYTES).await.unwrap_or_default();
    let mut envelope: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let bytes = match envelope.get_mut("result").and_then(Value::as_object_mut) {
        Some(result) => {
            edit(result);
            parts.headers.remove(CONTENT_LENGTH);
            envelope.to_string().into_bytes()
        }
        None => bytes.to_vec(),
    };
    RoutedResponse {
        endpoint_path,
        response: Response::from_parts(parts, Body::from(bytes)),
    }
}
