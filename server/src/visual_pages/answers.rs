use std::{sync::Arc, time::Instant};

use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderValue, Response, StatusCode},
};
use serde_json::{json, Value};

use crate::server::after_approval::{note_answer, AfterApproval, Subject};
use crate::server::{AppState, RoutedResponse};

use super::{
    delivery::{self, Delivery},
    questions::{page_questions, stored_page_questions},
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{page_exists, store_composed_answers, store_outside_answers, StoreAnswersError},
    take_back::Again,
};

pub(crate) const VISUAL_PAGE_ANSWERS_SUFFIX: &str = "/answers";
/// The page's `{answers}` body, and its `{draft}` (drafts.rs): picks and what the reader typed, not
/// files (pasted images go through the `/image` route).
///
/// CDXC:SessionChat 2026-12-05 WHY:
/// 1 MiB is about 19 hours of nonstop dictation or 36 hours of typing into one page, so no reader reaches it, while a runaway page still cannot grow a record without end. The 64 KiB it replaced was reached by a page of long notes: the draft stopped saving and Send was refused (CDXC:SessionChat 2026-12-05 DECISION in theme.rs).
pub(crate) const ANSWERS_BODY_MAX_BYTES: usize = 1024 * 1024;

/// What the reader is told when the page still holds unsent words in Ask for changes
/// (`changeUnsent`, change_send.rs).
///
/// CDXC:LivePages 2026-12-30 WHY:
/// Issue #3505: undoing "Ask for changes" on an earlier version moves those words onto its
/// replacement's `changeUnsent`, and sending regular answers from an already-open tab of the
/// replacement (or from another device) answered the page and silently erased `changeUnsent`.
/// Answering is refused with 422 (never 409, which apps treat as "already answered elsewhere")
/// until the reader sends or explicitly discards those words.
const UNSENT_CHANGE_REFUSAL: &str =
    "You have unsent words in Ask for changes. Send or discard them before answering.";
/// What the reader is told when the message their answers make is longer than a send can type
/// into the agent.
pub(super) const ANSWERS_TOO_LONG: &str =
    "Your answers are too long to send to the agent at once. Shorten the longest notes, then send again.";

/// Whether the message the agent would get is longer than a send can type into it
/// (`GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES`, which `sendSessionChatMessage` refuses past).
///
/// CDXC:SessionChat 2026-12-05 WHY:
/// A draft can hold 1 MiB, but the answers reach the agent as one message (`<ghostex-page-answers>` around the answers as pretty JSON, a few hundred bytes more for a 35-question page), and a send refuses anything over 512 KiB. Answers stored first and refused at that send left the page answered and closed and the chat with a failed card whose Retry failed again. So the message is measured, exactly, before anything is stored: Send is refused with the reason, the page stays open with the reader's text, and they can shorten it. Import answers (import.rs) and a shared link's answers (`submit_outside_answers`) are checked the same way.
pub(super) fn too_long_for_agent(message: &str) -> bool {
    message.len() > crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES
}

/// Whether `POST <path>` is a page's answers route, `/visual/<id>/answers`.
pub(crate) fn is_answers_route(path: &str) -> bool {
    path.starts_with(VISUAL_PAGE_ROUTE_PREFIX) && path.ends_with(VISUAL_PAGE_ANSWERS_SUFFIX)
}

/// `POST /visual/<id>/answers` `{"answers": <any JSON>}`: the page's `ghostex.submit(answers)`.
/// Stores the answers with the page and sends them to the session that published it.
///
/// CDXC:SessionChat 2026-11-01 DECISION: User: "No we shouldn't send right away, we should just send normally, it'll send the message after tool call finishes". This supersedes the 2026-10-11 queue-until-idle rule; the Advanced toggle keeps it available. The page still stores one answer and sends its publishing session a `<ghostex-page-answers>` message, which chat draws as the answers card.
/// CDXC:ServerApi 2026-10-11 WHY:
/// Answered before the auth gate like `GET /visual/<id>`: the page has no token, and its unguessable id is the grant. The page has an opaque origin, so it posts plain text with `Origin: null` (no preflight) and reads the reply through `Access-Control-Allow-Origin: *`; its content policy lets it reach this one URL and nothing else on gxserver. The first submission wins, so a page cannot type a stream of messages into the agent.
pub(crate) async fn submit(
    state: Arc<AppState>,
    path: String,
    body: Body,
) -> crate::server::RoutedResponse {
    submit_from(
        state,
        path,
        body,
        crate::answer_sender_log::AnswerOrigin::routine("unknown", "internal"),
    )
    .await
}

/// HTTP `POST /visual/<id>/answers`: reads optional sender/surface hints from headers or body
/// `meta`, falling back to `User-Agent` (so 11.2.1+ phones and opaque-origin pages need no CORS
/// preflight or header changes).
pub(crate) async fn submit_http(
    state: Arc<AppState>,
    path: String,
    headers: axum::http::HeaderMap,
    body: Body,
) -> crate::server::RoutedResponse {
    submit_inner(state, path, Some(headers), body, None).await
}

/// In-process page answer submit with a known caller (`Autopilot`, `AutopilotSupervisor`,
/// `VoiceAgent`, `FlowPageSeen`).
#[crate::one_copy]
pub(crate) async fn submit_from(
    state: Arc<AppState>,
    path: String,
    body: Body,
    origin: crate::answer_sender_log::AnswerOrigin,
) -> crate::server::RoutedResponse {
    submit_inner(state, path, None, body, Some(origin)).await
}

/// The same Send once more, from the start: the page it was to be handed on to is no longer untouched.
fn submit_again(
    state: Arc<AppState>,
    path: String,
    headers: Option<axum::http::HeaderMap>,
    body: axum::body::Bytes,
    explicit_origin: Option<crate::answer_sender_log::AnswerOrigin>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::server::RoutedResponse> + Send>> {
    Box::pin(submit_inner(
        state,
        path,
        headers,
        Body::from(body),
        explicit_origin,
    ))
}

#[crate::one_copy]
async fn submit_inner(
    state: Arc<AppState>,
    path: String,
    headers: Option<axum::http::HeaderMap>,
    body: Body,
    explicit_origin: Option<crate::answer_sender_log::AnswerOrigin>,
) -> crate::server::RoutedResponse {
    let Some(id) = path
        .strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)
        .and_then(|rest| rest.strip_suffix(VISUAL_PAGE_ANSWERS_SUFFIX))
        // Before the body is read: this route answers before the auth gate.
        .filter(|id| page_exists(&state.paths.root_dir, id))
        .map(str::to_string)
    else {
        return reply(
            StatusCode::NOT_FOUND,
            json!({"ok": false, "error": "No such page."}),
        );
    };
    let Ok(bytes) = axum::body::to_bytes(body, ANSWERS_BODY_MAX_BYTES).await else {
        return reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({"ok": false, "error": "The answers are larger than 1 MiB."}),
        );
    };
    let started = Instant::now();
    let body = serde_json::from_slice::<Value>(&bytes);
    if let Ok(body) = &body {
        if let Some(key) = body["retryDeliveryId"].as_str() {
            let (status, result) = delivery::retry(state, id, key.to_string()).await;
            return reply(status, result);
        }
    }
    let (answers, body_meta, taken, open, send_id) = match body {
        Ok(Value::Object(mut body)) if body.contains_key("answers") => {
            let (meta, taken) = (body.remove("meta"), body.remove("taken"));
            // The questions that wait for their Live page (cards.rs `send_but`).
            let open: Vec<String> = body
                .remove("open")
                .and_then(|open| serde_json::from_value(open).ok())
                .unwrap_or_default();
            (
                body.remove("answers").unwrap_or(Value::Null),
                meta,
                taken,
                open,
                body.remove("sendId"),
            )
        }
        _ => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"ok": false, "error": "Send {\"answers\": …} as JSON."}),
            )
        }
    };
    let origin = explicit_origin.clone().unwrap_or_else(|| {
        let empty = axum::http::HeaderMap::new();
        let headers = headers.as_ref().unwrap_or(&empty);
        crate::answer_sender_log::AnswerOrigin::from_page_http(headers, body_meta.as_ref())
    });
    let state_dir = state.paths.root_dir.clone();
    // The page may have been replaced while the reader was answering it. Autopilot reads the newest
    // version itself. A Send that leaves cards open stays on its page: that one knows its other
    // tries (cards.rs `SEND_IDS`).
    let sent_from = id;
    let id = if origin.is_autopilot() || !open.is_empty() {
        sent_from.clone()
    } else {
        let (state_dir, id) = (state_dir.clone(), sent_from.clone());
        tokio::task::spawn_blocking(move || super::draft_carry::page_to_answer(&state_dir, &id))
            .await
            .unwrap_or_else(|_| sent_from.clone())
    };
    // The message the agent will get is built once, from the record as it is when the answers are
    // stored (a card another device sent on its own a moment ago is left out of it, cards.rs), and
    // measured before anything is written. A seen-only acknowledgement on a page with no questions
    // sends nothing to the chat (`is_seen_only_answers`).
    let prepared = {
        let (state_dir, id, answers) = (state_dir.clone(), id.clone(), answers.clone());
        tokio::task::spawn_blocking(move || {
            let questions = stored_page_questions(&state_dir, &id).unwrap_or_default();
            // A page whose answer was taken back always tells its agent what changed.
            let taken_back = super::take_back::is_taken_back(&state_dir, &id);
            let seen_only = questions.is_empty() && !taken_back && is_seen_only_answers(&answers);
            (questions, seen_only, taken_back)
        })
        .await
    };
    let Ok((questions, seen_only, taken_back)) = prepared else {
        return reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"ok": false, "error": "The answers could not be saved."}),
        );
    };
    // The user is changing this answer: no agent answers in between.
    if taken_back && origin.is_autopilot() {
        return reply(
            StatusCode::CONFLICT,
            json!({"ok": false, "error": "The user took their answer back to change it."}),
        );
    }
    if !open.is_empty() {
        let sent = super::cards::submit_but(
            &state,
            &id,
            &answers,
            open,
            send_id.as_ref().and_then(Value::as_str),
            &questions,
            taken.as_ref(),
            &origin,
        );
        if let Some(reply) = sent.await {
            return reply;
        }
    }
    let checked = started.elapsed();
    let stored = {
        let state_dir = state_dir.clone();
        let id = id.clone();
        let sent_from = sent_from.clone();
        let answers = answers.clone();
        let autopilot_by = origin
            .is_autopilot()
            .then(|| origin.autopilot_label().to_string());
        tokio::task::spawn_blocking(move || {
            let (mut unchanged, mut touched, mut has_unsent_change) = (false, false, false);
            let compose = |record: &mut Value| {
                if sent_from != id
                    && !super::draft_carry::takes_answers_of(&state_dir, &sent_from, &id)
                {
                    touched = true;
                    return None;
                }
                if super::change_send::unsent_words(record).is_some() {
                    has_unsent_change = true;
                    return None;
                }
                if seen_only {
                    return Some((answers, None));
                }
                // Words that did not arrive before go along (cards.rs `words_along`).
                let answers = match answers.as_object() {
                    Some(given) => {
                        Value::Object(super::cards::words_along(record, given, &questions))
                    }
                    None => answers,
                };
                let change = match super::take_back::send_again(record, &answers, &questions) {
                    Again::First => None,
                    Again::Unchanged => {
                        unchanged = true;
                        return Some((record["answers"].clone(), None));
                    }
                    Again::Changed(change) => Some(change),
                };
                let title = record["title"].as_str().unwrap_or("Live page").to_string();
                let taken = super::taken::Taken::read(taken.as_ref(), record);
                let mut rest = super::cards::take_rest(record, &id, &answers, &questions);
                super::cards::keep_sent_words(record, &questions, &mut rest.keep);
                if rest.is_empty() && change.is_none() {
                    return Some((rest.keep, None));
                }
                let keys: Vec<(String, String)> = questions
                    .iter()
                    .map(|question| (question.key.clone(), sent_tag(&question.tag)))
                    .collect();
                let message = match autopilot_by.as_deref() {
                    Some(by) => ghostex_gx_visual::questions::page_answers_message_autopilot(
                        &id, &title, &rest.send, &keys, by,
                    ),
                    None => ghostex_gx_visual::questions::page_answers_message_tagged(
                        &id, &title, &rest.send, &keys,
                    ),
                };
                let mut message = rest.finish(taken.mark(message, &rest.send, &keys));
                if let Some(change) = change {
                    message = change.finish(message);
                    change.keep_cards(record);
                }
                if sent_from != id {
                    // As a `<ghostex-system>` block, which no app shows as the user's own words
                    // (take_back.rs `finish`).
                    message.push_str(&format!(
                        "\n\n<ghostex-system>\nThese answers were sent from the version of the page that this one replaced ({sent_from}). Both ask the same, so this page is answered: don't ask again. What else you changed on it may not have been seen.\n</ghostex-system>"
                    ));
                }
                if too_long_for_agent(&message) {
                    return None;
                }
                let mut job = Delivery::new(message, true);
                job.request = super::take_back::request_of(record);
                Some((rest.keep, Some(job)))
            };
            let stored = if sent_from == id {
                store_composed_answers(&state_dir, &id, compose)
            } else {
                super::store::store_handed_on_answers(&state_dir, &id, &sent_from, compose)
            };
            // Answered there meanwhile, by Autopilot or on another device.
            touched |= sent_from != id && matches!(stored, Err(StoreAnswersError::AlreadyAnswered(_)));
            (stored, unchanged, touched, has_unsent_change)
        })
        .await
    };
    let (stored, unchanged) = match stored {
        Ok((_, _, true, _)) => {
            return submit_again(state, path, headers, bytes, explicit_origin).await
        }
        Ok((_, _, false, true)) => {
            return reply(
                StatusCode::UNPROCESSABLE_ENTITY,
                json!({
                    "ok": false,
                    "error": UNSENT_CHANGE_REFUSAL,
                    "unsentChange": true,
                }),
            )
        }
        Ok((stored, unchanged, false, false)) => (Ok(stored), unchanged),
        Err(error) => (Err(error), false),
    };
    let record = match stored {
        Ok(Ok(Some(record))) => record,
        Ok(Ok(None)) => {
            return reply(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!({"ok": false, "error": ANSWERS_TOO_LONG}),
            )
        }
        Ok(Err(StoreAnswersError::NotFound)) => {
            return reply(
                StatusCode::NOT_FOUND,
                json!({"ok": false, "error": "No such page."}),
            )
        }
        Ok(Err(StoreAnswersError::AlreadyAnswered(answered_at))) => {
            let at_ms = chrono::DateTime::parse_from_rfc3339(&answered_at)
                .map(|dt| dt.timestamp_millis())
                .unwrap_or(0);
            crate::session_chat_resources::note_page_answered_immediately(&id, seen_only, at_ms);
            return reply(
                StatusCode::CONFLICT,
                json!({"ok": false, "error": "These answers were already sent.", "answeredAt": answered_at}),
            );
        }
        Ok(Err(StoreAnswersError::Io(error))) => {
            return reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"ok": false, "error": format!("The answers could not be saved: {error}")}),
            )
        }
        Err(_) => {
            return reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"ok": false, "error": "The answers could not be saved."}),
            )
        }
    };
    let answered_at = record["answeredAt"].clone();
    // Sent again as it was: nobody is told, and the reader hears that.
    if unchanged {
        let _ = tokio::task::spawn_blocking(move || {
            super::take_back::settled_again(&state, &id, &record);
        })
        .await;
        return reply(
            StatusCode::OK,
            json!({"ok": true, "answeredAt": answered_at, "unchanged": true, "queued": false,
                   "delivered": true, "deliveryPending": false}),
        );
    }
    note_answered(&record, &id, seen_only);
    if sent_from != id {
        note_answered(&record, &sent_from, seen_only);
    }
    // Autopilot answering for the user is not the user replying.
    if !origin.is_autopilot() {
        crate::achievements::note(&state, "first-look");
        if !seen_only {
            crate::achievements::note(&state, "talking-back");
            if is_one_word(&answers) {
                crate::achievements::note(&state, "enough-said");
            }
        }
    }
    {
        let mut details = serde_json::Map::new();
        details.insert("pageId".to_string(), json!(id));
        if let Some(title) = record.get("title").and_then(Value::as_str) {
            details.insert("pageTitle".to_string(), json!(title));
        }
        if let Some(session_ref) = record.get("sessionRef").and_then(Value::as_str) {
            details.insert("sessionRef".to_string(), json!(session_ref));
        }
        if let Some(reply_ref) = super::store::reply_session_ref(&record) {
            details.insert("replyToSessionRef".to_string(), json!(reply_ref));
        }
        details.insert("seenOnly".to_string(), json!(seen_only));
        details.insert(
            "answerKeys".to_string(),
            json!(crate::answer_sender_log::answer_keys_from_value(&answers)),
        );
        let kind = if seen_only {
            "live_page_seen"
        } else {
            "live_page"
        };
        crate::answer_sender_log::log_answer_submitted(&state, &origin, kind, details);
    }
    delivery::log_timing(
        &state,
        "visualPageAnswersSaved",
        started.elapsed(),
        json!({
            "pageId": id, "seenOnly": seen_only, "validationMs": checked.as_millis(), "storeMs": (started.elapsed() - checked).as_millis(),
        }),
    );
    if seen_only {
        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            note_flow_page_seen(&state, &record, &answers);
            mark_seen_locally(&state, &record, &id);
            delivery::log_timing(
                &state,
                "visualPageQuestionsRefreshed",
                started.elapsed(),
                json!({"pageId": id, "seenOnly": true}),
            );
        });
        return reply(
            StatusCode::OK,
            json!({"ok": true, "answeredAt": answered_at, "queued": false,
                   "delivered": true, "deliveryPending": false}),
        );
    }
    let after_approval = if origin.is_autopilot() {
        AfterApproval::None
    } else {
        note_after_approval(&state, &record, &id).await
    };
    let wait_for_idle =
        crate::session_chat_catch_up::chat_setting_enabled(&state.paths, "chatAnswersWaitForIdle");
    delivery::start(state.clone(), id.clone(), delivery::OWNER.to_string());
    let handed_from = (sent_from != id).then_some(sent_from);
    refresh_after_answers_with_source(state, record, answers, id, handed_from);
    // Existing clients use ok/answeredAt to close the page. deliveryPending describes where
    // "delivered" is an acceptance acknowledgement for those clients.
    let mut response = json!({"ok": true, "answeredAt": answered_at, "queued": wait_for_idle,
           "delivered": true, "deliveryPending": true});
    after_approval.note_in(&mut response);
    reply(StatusCode::OK, response)
}

/// Synchronously marks the page settled in the resource index overlay and bumps the owning
/// session's monotonic inboxVersion, before the reply and before any delivery or refresh starts:
/// no sessionChatState frame in between (such as a queue drain racing ahead of
/// `delivery::refresh`) can then report the page as waiting again.
pub(super) fn note_answered(record: &Value, id: &str, seen_only: bool) {
    let at_ms = record["answeredAt"]
        .as_str()
        .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
    crate::session_chat_resources::note_page_answered_immediately(id, seen_only, at_ms);
    for reference in [
        record.get("sessionRef").and_then(Value::as_str),
        super::store::reply_session_ref(record),
    ]
    .into_iter()
    .flatten()
    {
        if let (Some(project), Some(session)) =
            crate::agent_hooks::probing::parse_global_session_ref(reference)
        {
            crate::session_chat_queue::bump_inbox_version(&project, &session);
        }
    }
}

/// Starts what waits for the user's approval on this page when all they sent is a clear yes, and
/// keeps it waiting where they can see it when they held something back.
pub(super) async fn note_after_approval(
    state: &Arc<AppState>,
    record: &Value,
    id: &str,
) -> AfterApproval {
    let (state, record, id) = (state.clone(), record.clone(), id.to_string());
    tokio::task::spawn_blocking(move || {
        let reference = super::store::reply_session_ref(&record)
            .or_else(|| record["sessionRef"].as_str())
            .unwrap_or_default();
        if !reference.starts_with(&format!("{}:", state.metadata.server_id.as_str())) {
            return AfterApproval::None;
        }
        let (Some(project), Some(session)) =
            crate::agent_hooks::probing::parse_global_session_ref(reference)
        else {
            return AfterApproval::None;
        };
        let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
            return AfterApproval::None;
        };
        let questions = stored_page_questions(&state.paths.root_dir, &id).unwrap_or_default();
        let again = super::take_back::request_of(&record);
        let subject = Subject {
            reference: &id,
            title: record["title"].as_str().unwrap_or("Live page"),
            again: &again,
        };
        // What an earlier yes started is running: the agent hears of the change itself.
        if super::take_back::replaced_answers(&record).is_some_and(|before| {
            crate::coordinators::approval_on_page(before, &questions)
                == crate::coordinators::Approval::Yes
        }) {
            return AfterApproval::None;
        }
        // The record holds every answer, those of cards sent on their own too (cards.rs).
        let approval = crate::coordinators::approval_on_page(&record["answers"], &questions);
        note_answer(&state, &db, &project, &session, subject, approval)
    })
    .await
    .unwrap_or(AfterApproval::None)
}

/// Settles what waited on the answered page and brings its chat's open questions up to date, in
/// the background.
pub(super) fn refresh_after_answers(
    state: Arc<AppState>,
    record: Value,
    answers: Value,
    id: String,
) {
    refresh_after_answers_with_source(state, record, answers, id, None);
}

fn refresh_after_answers_with_source(
    state: Arc<AppState>,
    record: Value,
    answers: Value,
    id: String,
    handed_from: Option<String>,
) {
    tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        note_flow_page_seen(&state, &record, &answers);
        settle_linked_done_statuses(&state, &record, &id);
        super::card_pages::settle_answered(&state, &id);
        super::cards::drop_failed_words(&state, &id);
        if let Some(sent_from) = handed_from.as_deref() {
            settle_linked_done_statuses(&state, &record, sent_from);
            super::card_pages::settle_answered(&state, sent_from);
        }
        delivery::refresh(&state, &record);
        delivery::log_timing(
            &state,
            "visualPageQuestionsRefreshed",
            started.elapsed(),
            json!({"pageId": id}),
        );
    });
}

/// Whether the reader said something on an answered page, more than that they saw it.
pub(crate) fn has_real_answers(record: &Value) -> bool {
    record["answers"].is_object() && !is_seen_only_answers(&record["answers"])
}

/// Whether the whole page was answered with one word, typed or picked.
fn is_one_word(answers: &Value) -> bool {
    let given: Vec<&Value> = answers
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| *key != "seen")
        .map(|(_, value)| value)
        .filter(|value| match value {
            Value::Null => false,
            Value::String(text) => !text.trim().is_empty(),
            Value::Array(items) => !items.is_empty(),
            _ => true,
        })
        .collect();
    matches!(given.as_slice(), [Value::String(text)] if text.split_whitespace().count() == 1)
}

/// Whether `answers` is only a seen/archive acknowledgement with no typed reply, note, or other
/// answer.
///
/// CDXC:SessionChat 2026-12-06 DECISION:
/// User: "for every status page when i mark it seen we shouldn't send a message to the
/// coordinator. I think same for pings (needs you / asks) that don't ask any questions: if i
/// just selected archive at the bottom then we just remove the page from the dock but don't send
/// anything to the coordinator (we need to mark it as read)". A seen-only submission on a page
/// with no questions records `answeredAt` and marks the page read without sending a
/// `<ghostex-page-answers>` chat message that would wake the agent; any typed reply, note, or
/// answer keeps sending as before.
pub(super) fn is_seen_only_answers(answers: &Value) -> bool {
    let Some(map) = answers.as_object() else {
        return false;
    };
    if map.get("seen") != Some(&Value::Bool(true)) {
        return false;
    }
    map.iter().all(|(key, value)| {
        key == "seen"
            || match value {
                Value::Null => true,
                Value::String(text) => text.trim().is_empty(),
                _ => false,
            }
    })
}

/// Records a silent seen/archive on the publishing session so every client (including phones
/// already installed) drops the page from Needs you and the dock, shows it as Seen, and remembers
/// it as read without sending a chat message.
pub(super) fn mark_seen_locally(state: &AppState, record: &Value, id: &str) {
    let reference = record["sessionRef"].as_str().unwrap_or_default();
    if !reference.starts_with(&format!("{}:", state.metadata.server_id.as_str())) {
        return;
    }
    let (Some(project), Some(session)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    else {
        return;
    };
    let _ = crate::session_chat_open_questions::set_removed(state, &project, &session, id);
    settle_linked_done_statuses(state, record, id);
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let title: String = record
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace('"', "'");
        let name = if title.is_empty() {
            "an untitled form or page (marked read)".to_string()
        } else {
            format!("\"{title}\" (marked read)")
        };
        crate::session_chat_dismissed::record(&db, &project, &session, &name);
    }
    crate::session_chat_resources::invalidate_session(&project, &session);
    crate::session_chat_open_questions::refresh(state, &project, &session, None);
}

/// Immediately settles any unseen Done status cards linked to `id` (moving stale duplicate
/// cards quietly into Inbox > Recent) and clears any sticky `Unlinked Live pages` prompt for `id`
/// on the page's local publishing session (`Q1114` `cascade-settle` + `honest-digest-no-wake`).
pub(super) fn settle_linked_done_statuses(state: &AppState, record: &Value, id: &str) {
    let reference = record["sessionRef"].as_str().unwrap_or_default();
    if !reference.starts_with(&format!("{}:", state.metadata.server_id.as_str())) {
        return;
    }
    let (Some(project), Some(session)) =
        crate::agent_hooks::probing::parse_global_session_ref(reference)
    else {
        return;
    };
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let _ = crate::session_needs_you::settle_done_statuses_for_page(
        state,
        &db,
        &repository,
        &project,
        &session,
        id,
    );
    crate::coordinators::forget_unlinked_coordinator_pages(
        &db,
        &(project.clone(), session.clone()),
        &[id.to_string()],
    );
    // Answering or dismissing a page ends any pending Ask for changes on it.
    if record.get("changeRequest").is_some() {
        let _ = super::store::update_record(&state.paths.root_dir, id, |rec| {
            rec.as_object_mut()?.remove("changeRequest")?;
            Some(())
        });
    }
    super::user_actions::forget_active_change_request(&state.paths.root_dir, id, None);
    let title = record
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Live page");
    crate::coordinators::drop_page_update(&db, &(project, session), title);
}

/// Whether a page's record was published from the coordinator flow page's file (`ghostex
/// coordinator setup explain`).
fn is_flow_page(state: &AppState, record: &Value) -> bool {
    let flow_file = crate::coordinators::coordinator_flow_page_file(&state.paths.root_dir);
    record
        .get("sourcePath")
        .and_then(Value::as_str)
        .is_some_and(|source| {
            std::path::Path::new(source) == flow_file
                || std::fs::canonicalize(source).ok() == std::fs::canonicalize(&flow_file).ok()
        })
}

/// A coordinator flow page marked seen: no coordinator sends it again (coordinators/setup.rs
/// `flow_page_seen`).
pub(super) fn note_flow_page_seen(state: &AppState, record: &Value, answers: &Value) {
    if answers["seen"] != Value::Bool(true) || !is_flow_page(state, record) {
        return;
    }
    let at = record["answeredAt"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
    if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
        let _ = crate::coordinators::set_flow_page_seen(&db, Some(&at));
    }
}

/// The Inbox's Seen on a coordinator flow page: records `{"seen": true}` on the page's record
/// (and `flow_page_seen`) through `submit`, silently without sending a chat message (CDXC:SessionChat
/// 2026-12-06 DECISION). `false` for any other page, or one already answered, which Seen dismisses
/// quietly via `set_removed` (session_chat_dismissed.rs).
#[crate::one_copy]
pub(crate) async fn mark_flow_page_seen(state: &AppState, id: &str) -> bool {
    let record = {
        let state_dir = state.paths.root_dir.clone();
        let id = id.to_string();
        tokio::task::spawn_blocking(move || super::store::read_record(&state_dir, &id))
            .await
            .ok()
            .flatten()
    };
    let Some(record) = record else {
        return false;
    };
    if record.get("answeredAt").is_some_and(|at| !at.is_null()) || !is_flow_page(state, &record) {
        return false;
    }
    let routed = submit_from(
        Arc::new(state.clone()),
        format!("{VISUAL_PAGE_ROUTE_PREFIX}{id}{VISUAL_PAGE_ANSWERS_SUFFIX}"),
        Body::from(json!({"answers": {"seen": true}}).to_string()),
        crate::answer_sender_log::AnswerOrigin::routine("user", "inbox_seen"),
    )
    .await;
    routed.response.status().is_success()
}

/// Sends a `<ghostex-page-answers>` message to the session, the way the page's own Send does:
/// queued until the agent is idle when the Advanced setting asks for it, else sent normally.
/// Returns the error that kept it from the agent, if any, and whether it was queued.
pub(super) async fn deliver(
    state: &Arc<AppState>,
    project_id: String,
    session_id: String,
    message: String,
    send_request_id: String,
) -> (Option<String>, bool) {
    deliver_message(
        state,
        project_id,
        session_id,
        message,
        send_request_id,
        true,
        false,
    )
    .await
}

#[crate::one_copy]
pub(crate) async fn deliver_message(
    state: &Arc<AppState>,
    project_id: String,
    session_id: String,
    message: String,
    send_request_id: String,
    as_user: bool,
    collab: bool,
) -> (Option<String>, bool) {
    let wait_for_idle = !collab
        && crate::session_chat_catch_up::chat_setting_enabled(
            &state.paths,
            "chatAnswersWaitForIdle",
        );
    let error = if wait_for_idle {
        queue_message(
            state,
            project_id,
            session_id,
            message,
            send_request_id,
            as_user,
        )
        .await
    } else {
        // The user's own answers on a page: they settle the asks they name.
        if as_user {
            crate::session_chat_send::sender_mark::note_user_send(
                &state.paths,
                &project_id,
                &session_id,
                &message,
            );
        }
        let body = json!({"params": {
            "projectId": project_id,
            "sessionId": session_id,
            "text": message,
            "sendRequestId": send_request_id,
        }});
        let sent = crate::session_chat_send::handle_send_session_chat_message_http(
            state,
            "/api/sendSessionChatMessage".to_string(),
            send_request_id,
            &body,
        )
        .await;
        send_error(sent).await
    };
    (error, wait_for_idle)
}

/// Puts a message into the chat's queue, which the agent gets once it is idle. Returns the error
/// that kept it out, if any.
#[crate::one_copy]
pub(super) async fn queue_message(
    state: &Arc<AppState>,
    project_id: String,
    session_id: String,
    message: String,
    send_request_id: String,
    as_user: bool,
) -> Option<String> {
    // The user's own answers, queued until the agent is idle: recorded as theirs like the
    // send below, so the queued send settles what they answer (security review of #996:
    // only recorded sends act as the user's words, session_chat_queue_runtime/send.rs
    // `users_own_words`).
    if as_user {
        crate::session_chat_send::sender_mark::note_user_send(
            &state.paths,
            &project_id,
            &session_id,
            &message,
        );
    }
    let body = json!({"params": {
        "projectId": project_id,
        "sessionId": session_id,
        "text": message,
        "sendRequestId": send_request_id,
    }});
    let queue_state = state.clone();
    let queued = crate::session_chat_send_requests::send_once(
        state,
        "/api/queueSessionChatPrompt".to_string(),
        send_request_id,
        &body,
        move |_, endpoint, request_id, body| async move {
            crate::session_chat_queue_runtime::handle_session_chat_queue_http(
                &queue_state,
                endpoint,
                request_id,
                &body,
            )
            .await
        },
    )
    .await;
    send_error(queued).await
}

#[crate::one_copy]
async fn send_error(response: RoutedResponse) -> Option<String> {
    if response.response.status().is_success() {
        return None;
    }
    let bytes = to_bytes(response.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Some(String::from_utf8_lossy(&bytes).to_string())
}

/// The message the publishing agent receives.
///
/// CDXC:SessionChat 2026-10-11 SEE-ALSO:
/// The envelope is parsed by packages/gx-chat-core/src/transcript/page_answers.rs (the answers card and the page card's Answered state) and described to agents in server/src/ghostex_cli/visual_guide.md. Change them together.
pub(super) fn answers_message(id: &str, title: &str, answers: &Value) -> String {
    ghostex_gx_visual::questions::page_answers_message(id, title, answers)
}

/// The tag an answers message gives a question: none for one stored with only a placeholder
/// (`tag="auto"`, question_numbers.rs), which names nothing.
fn sent_tag(tag: &str) -> String {
    if super::question_numbers::is_placeholder(tag) {
        String::new()
    } else {
        tag.to_string()
    }
}

/// [`answers_message`] with each question's tag, read from the page's `<gx-questions>` markup
/// (`questions.rs`), so the chat's answers card can show the tags (CDXC:SessionChat 2026-11-13
/// in packages/gx-visual/src/questions.rs `page_answers_message_tagged`).
pub(crate) fn tagged_answers_message(
    state_dir: &std::path::Path,
    id: &str,
    title: &str,
    answers: &Value,
) -> String {
    let keys: Vec<(String, String)> = super::questions::page_questions(state_dir, id)
        .map(|(_, questions)| {
            questions
                .into_iter()
                .map(|question| (question.key, sent_tag(&question.tag)))
                .collect()
        })
        .unwrap_or_default();
    ghostex_gx_visual::questions::page_answers_message_tagged(id, title, answers, &keys)
}

/// Maximum sanitized length of an outside visitor's display name.
const OUTSIDE_NAME_MAX_CHARS: usize = 60;
/// Maximum length of a single string answer value from an outside visitor: as long as a send
/// can type into the agent, so a long note is limited by the exact check on the whole message
/// in `submit_outside_answers` (the 8 Ki characters this replaced refused a long note on a
/// shared review page).
const OUTSIDE_VALUE_MAX_CHARS: usize = crate::zmx::GXSERVER_ZMX_SEND_TEXT_LIMIT_BYTES;
/// Maximum number of entries in an outside answers payload.
const OUTSIDE_MAX_FIELDS: usize = 80;
/// Maximum items in a multi-select answer array from an outside visitor.
const OUTSIDE_MAX_ARRAY_ITEMS: usize = 30;

/// Sanitizes an outside visitor's name: plain text, single-line, no angle brackets or quotes,
/// collapsed whitespace, capped at 60 chars. Returns `None` if empty after sanitization.
pub(crate) fn sanitize_outside_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '<' | '>' | '"' | '\'' | '`'))
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let clipped: String = collapsed.chars().take(OUTSIDE_NAME_MAX_CHARS).collect();
    let trimmed = clipped.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Validates that `answers` is a flat JSON object whose keys correspond strictly to `questions`
/// (question keys, `<key> (note)`, `<key> · <choice> (note)`, or `Additional notes`) and whose
/// values are bounded scalar or string-array answers.
fn validate_outside_answers(
    answers: &Value,
    questions: &[super::questions::PageQuestion],
) -> Result<(), &'static str> {
    let Some(map) = answers.as_object() else {
        return Err("Answers must be a JSON object.");
    };
    if map.is_empty() {
        return Err("No answers were provided.");
    }
    if map.len() > OUTSIDE_MAX_FIELDS {
        return Err("Too many answer fields.");
    }
    let note_suffix = ghostex_gx_visual::questions::NOTE_SUFFIX;
    let notes_key = ghostex_gx_visual::questions::NOTES_KEY;
    for (key, value) in map {
        let allowed = questions.iter().any(|q| {
            key == &q.key
                || key == &format!("{}{note_suffix}", q.key)
                || (key.starts_with(&format!("{} \u{b7} ", q.key)) && key.ends_with(note_suffix))
        }) || key == notes_key
            || (key.starts_with(&format!("{notes_key} (")) && key.ends_with(')'));
        if !allowed {
            return Err("Answers include a field that does not belong to this page's questions.");
        }
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
            Value::String(text) => {
                if text.chars().count() > OUTSIDE_VALUE_MAX_CHARS {
                    return Err("An answer is too long.");
                }
            }
            Value::Array(items) => {
                if items.len() > OUTSIDE_MAX_ARRAY_ITEMS {
                    return Err("Too many selections in an answer.");
                }
                for item in items {
                    let Some(text) = item.as_str() else {
                        return Err("Multi-select answers must be plain text.");
                    };
                    if text.chars().count() > 1024 {
                        return Err("A selected answer is too long.");
                    }
                }
            }
            Value::Object(_) => {
                return Err("Nested objects are not allowed in answers.");
            }
        }
    }
    Ok(())
}

/// Submits answers from an outside visitor who opened a shared Live page via its isolated
/// share-proxy (`POST /__gx_share/answers`). Validates name and question keys strictly, saves the
/// outside submission without locking out the user, delivers a clearly labeled
/// `<ghostex-page-answers>` message to the publishing session, and refreshes open questions so
/// the user's Inbox pings with `"Answered by <name>"`.
///
/// CDXC:Sharing 2026-11-24 DECISION:
/// Outside answers go to the posting session as `<ghostex-page-answers>` tagged with `by` and
/// `source="shared-link"` (explicitly marked as outside input, not user instructions), without
/// marking the user's own send or blocking the user from answering/overriding.
pub(crate) async fn submit_outside_answers(
    state: Arc<AppState>,
    id: &str,
    raw_name: &str,
    answers: Value,
    submission_id: Option<uuid::Uuid>,
) -> Result<Value, (StatusCode, String)> {
    let Some(name) = sanitize_outside_name(raw_name) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "Please enter your name before sending your answers.".to_string(),
        ));
    };
    let state_dir = state.paths.root_dir.clone();
    let id_owned = id.to_string();
    let questions_lookup =
        tokio::task::spawn_blocking(move || page_questions(&state_dir, &id_owned))
            .await
            .map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not read the page's questions.".to_string(),
                )
            })?;
    let Some((title, questions)) = questions_lookup else {
        return Err((StatusCode::NOT_FOUND, "No such page.".to_string()));
    };
    if questions.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "This shared page has no open questions.".to_string(),
        ));
    }
    if let Err(reason) = validate_outside_answers(&answers, &questions) {
        return Err((StatusCode::BAD_REQUEST, reason.to_string()));
    }
    let keys: Vec<(String, String)> = questions
        .into_iter()
        .map(|question| (question.key, sent_tag(&question.tag)))
        .collect();
    let message = ghostex_gx_visual::questions::page_answers_message_outside(
        id, &title, &answers, &keys, &name,
    );
    if too_long_for_agent(&message) {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, ANSWERS_TOO_LONG.to_string()));
    }
    let started = Instant::now();
    let state_dir = state.paths.root_dir.clone();
    let id_owned = id.to_string();
    let name_owned = name.clone();
    let delivery_id = submission_id.unwrap_or_else(uuid::Uuid::new_v4).to_string();
    let key = delivery_id.clone();
    let outside_keys = crate::answer_sender_log::answer_keys_from_value(&answers);
    let notice_state = state.clone();
    let stored = tokio::task::spawn_blocking(move || {
        let stored = store_outside_answers(
            &state_dir,
            &id_owned,
            &name_owned,
            &answers,
            &key,
            &Delivery::new(message, false),
        );
        if let Ok((answered_at, new)) = &stored {
            super::outside_carry::forward_late(&state_dir, &id_owned);
            let at_ms = chrono::DateTime::parse_from_rfc3339(answered_at)
                .map_or(0, |at| at.timestamp_millis());
            if *new && super::answer_notices::note(&state_dir, &id_owned, &name_owned, at_ms) {
                super::answer_notices::tell(&notice_state);
            }
        }
        stored.map(|(answered_at, _)| answered_at)
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "The answers could not be saved.".to_string(),
        )
    })?;
    let answered_at = match stored {
        Ok(answered_at) => answered_at,
        Err(StoreAnswersError::NotFound) => {
            return Err((StatusCode::NOT_FOUND, "No such page.".to_string()));
        }
        Err(StoreAnswersError::AlreadyAnswered(_)) => {
            return Err((
                StatusCode::CONFLICT,
                "These answers were already sent.".to_string(),
            ));
        }
        Err(StoreAnswersError::Io(error)) => {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("The answers could not be saved: {error}"),
            ));
        }
    };
    {
        let mut details = serde_json::Map::new();
        details.insert("pageId".to_string(), json!(id));
        details.insert("answerKeys".to_string(), json!(outside_keys));
        crate::answer_sender_log::log_answer_submitted(
            &state,
            &crate::answer_sender_log::AnswerOrigin::routine("shared_link", "shared_page"),
            "shared_link",
            details,
        );
    }
    delivery::log_timing(
        &state,
        "sharedVisualPageAnswersSaved",
        started.elapsed(),
        json!({"pageId": id}),
    );
    let wait_for_idle =
        crate::session_chat_catch_up::chat_setting_enabled(&state.paths, "chatAnswersWaitForIdle");
    delivery::start(state, id.to_string(), delivery_id);
    Ok(json!({
        "ok": true, "by": name, "answeredAt": answered_at, "queued": wait_for_idle,
        "delivered": true, "deliveryPending": true,
    }))
}

pub(super) fn reply(status: StatusCode, body: Value) -> RoutedResponse {
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = status;
    for (name, value) in [
        (header::CONTENT_TYPE, "application/json"),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        response
            .headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    RoutedResponse {
        endpoint_path: None,
        response,
    }
}
