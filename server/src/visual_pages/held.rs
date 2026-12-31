//! What was sent from a Live page, its answers or a request for a change, waiting out its Undo
//! (`POST /visual/<id>/hold`).
//!
//! CDXC:LivePages 2026-12-28 DECISION:
//! User: "I have 5 seconds, for example, to undo when I send the chat, but it's not giving me this option as a toast. ... If I have 5 seconds' undo, I should see a toast for 5 seconds so I can undo what I just did on a live page". Send, Send to agent and Ask for changes on a page wait as long as Unsend is set to (Settings > Chat) and the agent hears nothing before that. Supersedes "Submit still goes out at once" of 2026-12-23 (cards.rs).
//!
//! CDXC:LivePages 2026-12-28 WHY:
//! The app that took the page's answers does the waiting and then posts them as it always did, so everything an answer settles happens once, when the wait is over, and nothing has to be put back on Undo: the page was never answered. gxserver only keeps a copy for a few seconds longer and sends it if the app went away. `/answers` takes one answer per page and `/request-changes` one request per `changeId`, so the two never both arrive.
//! It is a route of its own because a gxserver without it would take a wait asked for on `/answers` as an answer to send now. Here it says 404, and the app sends at once without Undo.
//! SEE-ALSO: server/held_answers.rs (the copies), packages/gx-core/src/pending_actions.rs and the phone's chat/native/cards/pageAnswers.ts (who waits).

use std::{sync::Arc, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{HeaderMap, StatusCode},
};
use serde::Deserialize;
use serde_json::json;

use crate::server::{held_answers::pages, AppState, RoutedResponse};

use super::{
    answers::{reply, VISUAL_PAGE_ANSWERS_SUFFIX},
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{is_page_id, page_exists},
    user_actions::REQUEST_CHANGES_SUFFIX,
};

const HOLD_SUFFIX: &str = "/hold";
/// What is held is kept in memory, so it is smaller than what the page's own routes take.
const BODY_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Whether `POST <path>` is a page's hold route, `/visual/<id>/hold`.
pub(crate) fn is_hold_route(path: &str) -> bool {
    page_of(path).is_some()
}

fn page_of(path: &str) -> Option<&str> {
    path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)?
        .strip_suffix(HOLD_SUFFIX)
        .filter(|id| is_page_id(id))
}

/// `{op: "hold", holdId, forMs, route, body}`, `route` being `answers` or `request-changes` and
/// `body` the JSON text the client is going to post there, and `{op: "cancel", holdId}` (Undo),
/// which says `sent` when it was too late. With `note`, the words of the request that was taken
/// back, they are in the page's change box again.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Asked {
    op: String,
    hold_id: String,
    for_ms: u64,
    route: String,
    body: String,
    note: String,
}

pub(crate) async fn submit_http(
    state: Arc<AppState>,
    path: String,
    headers: HeaderMap,
    body: Body,
) -> RoutedResponse {
    let refused = |status, error: &str| reply(status, json!({"ok": false, "error": error}));
    // Before the body is read: this route answers before the auth gate.
    let Some(id) = page_of(&path)
        .filter(|id| page_exists(&state.paths.root_dir, id))
        .map(str::to_string)
    else {
        return refused(StatusCode::NOT_FOUND, "No such page.");
    };
    let Ok(bytes) = to_bytes(body, BODY_MAX_BYTES).await else {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "This is too large to keep.");
    };
    let asked = serde_json::from_slice::<Asked>(&bytes).unwrap_or_default();
    if asked.hold_id.is_empty() || asked.hold_id.len() > 200 {
        return refused(StatusCode::BAD_REQUEST, "A hold needs a holdId.");
    }
    if asked.op == "cancel" {
        let cancelled = pages::cancel(&id, &asked.hold_id);
        if cancelled {
            super::change_send::keep_undone(&state.paths.root_dir, &id, &asked.note);
        }
        // Answers that left cards open went out: the app shows the page as open again.
        let left_open = !cancelled
            && super::store::read_record(&state.paths.root_dir, &id)
                .is_some_and(|record| super::cards::is_left_open(&record));
        return reply(
            StatusCode::OK,
            json!({"ok": true, "sent": !cancelled, "leftOpen": left_open}),
        );
    }
    let suffix = match asked.route.as_str() {
        "answers" => VISUAL_PAGE_ANSWERS_SUFFIX,
        "request-changes" => REQUEST_CHANGES_SUFFIX,
        _ => "",
    };
    if asked.op != "hold" || suffix.is_empty() {
        return refused(StatusCode::BAD_REQUEST, "This can't be kept.");
    }
    let to = format!("{VISUAL_PAGE_ROUTE_PREFIX}{id}{suffix}");
    let send = {
        let (body, answers) = (Body::from(asked.body), asked.route == "answers");
        async move {
            // On a task of its own: storing answers is a deep future (http_dispatch.rs).
            tokio::spawn(async move {
                let body = match super::moved::pass_on(&state, &to, body).await {
                    Ok(answered) => return answered.response,
                    Err(body) => body,
                };
                if answers {
                    super::answers::submit_http(state, to, headers, body).await
                } else {
                    super::user_actions::submit_request_changes_http(state, to, body).await
                }
                .response
            })
            .await
            .unwrap_or_else(|_| {
                refused(StatusCode::INTERNAL_SERVER_ERROR, "It could not be sent.").response
            })
        }
    };
    let wait = Duration::from_millis(asked.for_ms);
    match pages::hold((&id, &asked.hold_id, &asked.route), wait, send) {
        Ok(()) => reply(StatusCode::OK, json!({"ok": true, "held": true})),
        Err(error) => refused(StatusCode::TOO_MANY_REQUESTS, error),
    }
}

/// The page took answers from a client, or explicitly refused them (422): none of its waiting
/// copies goes out after them, not even when the reader takes the answers back (take_back.rs) or
/// discards unsent change words meanwhile (issue #3505).
pub(crate) fn note_answered(path: &str, status: StatusCode) {
    let id = (path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX))
        .and_then(|rest| rest.strip_suffix(VISUAL_PAGE_ANSWERS_SUFFIX));
    if let Some(id) = id.filter(|_| {
        status.is_success()
            || status == StatusCode::CONFLICT
            || status == StatusCode::UNPROCESSABLE_ENTITY
    }) {
        pages::landed(id, "answers");
    }
}
