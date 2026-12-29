//! `/visual/<id>/people`: how an open page hears of the people who answer its share link
//! (`PAGE_API` in theme.rs asks, kit/setup.js shows them), and how it says that the user saw them.

use std::{collections::hash_map::DefaultHasher, hash::Hash, hash::Hasher, sync::Arc};

use axum::{body::Body, http::StatusCode};
use serde_json::{json, Value};

use crate::server::{AppState, RoutedResponse};

use super::{
    answer_notices,
    answers::reply,
    draft_carry::newest_replacement,
    serve::VISUAL_PAGE_ROUTE_PREFIX,
    store::{is_page_id, page_exists, read_record_shared},
};

const PEOPLE_SUFFIX: &str = "/people";
const BODY_MAX_BYTES: usize = 1024;

/// Whether `GET` or `POST <path>` is a page's `/visual/<id>/people`.
pub(crate) fn is_people_route(path: &str) -> bool {
    path.starts_with(VISUAL_PAGE_ROUTE_PREFIX) && path.ends_with(PEOPLE_SUFFIX)
}

fn page_of(path: &str) -> Option<String> {
    path.strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)
        .and_then(|rest| rest.strip_suffix(PEOPLE_SUFFIX))
        .filter(|id| is_page_id(id))
        .map(str::to_string)
}

/// Changes whenever an answer comes, goes or is hidden. An entry itself is never edited, so what
/// people wrote is not gone through on every ask.
fn revision(entries: &[Value], broadcast: bool) -> String {
    let mut hasher = DefaultHasher::new();
    broadcast.hash(&mut hasher);
    for entry in entries {
        for key in ["answeredAt", "deliveryId", "from"] {
            entry[key].as_str().hash(&mut hasher);
        }
        entry["answers"]
            .as_object()
            .map(|answers| answers.len())
            .hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Whether a share link leads to page `id` or to an earlier version of it. True while the links
/// can't be read, so the page goes on asking often.
fn is_shared(state: &AppState, id: &str) -> bool {
    let root = &state.paths.root_dir;
    state.share_manager.shared_page_ids().is_none_or(|pages| {
        (pages.iter())
            .any(|shared| shared == id || newest_replacement(root, shared).as_deref() == Some(id))
    })
}

/// `GET /visual/<id>/people?after=<rev>`: `{ok, rev, asOf, shared, unseenSince}`, and with a `rev`
/// other than the asked one `outsideAnswers` as the page was served them. Answered before the auth
/// gate like the page, which has the same answers in it, and limited to that page by its id. A
/// share link leads to a server of its own that does not have this route (sharing/proxy.rs), so a
/// visitor never reads another visitor's answers.
pub(crate) async fn read(
    state: Arc<AppState>,
    path: String,
    query: Option<String>,
) -> RoutedResponse {
    let Some(id) = page_of(&path) else {
        return no_such_page();
    };
    let after = query
        .as_deref()
        .and_then(|query| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("after="))
        })
        .unwrap_or_default()
        .to_string();
    let body = tokio::task::spawn_blocking(move || {
        let root = &state.paths.root_dir;
        // Before the record: a notice comes after its answer, so what it stands for is in there.
        let told = answer_notices::newest_at(root, &id).unwrap_or_default();
        let Some(record) = read_record_shared(root, &id) else {
            return Err(page_exists(root, &id));
        };
        let entries = record["outsideAnswers"].as_array();
        let entries = entries.map(Vec::as_slice).unwrap_or_default();
        // The newest answer in it, not the clock: an answer gets its time a moment before it can be
        // read here, and would count as seen without ever being shown. Or the notice's, when an
        // older version was asked what this one no longer asks.
        let as_of = told.max(newest(entries));
        let broadcast = crate::session_chat_notice::screenshot_mode_on_at(&state.paths);
        let rev = revision(entries, broadcast);
        let mut body = json!({
            "ok": true,
            "rev": rev,
            "asOf": as_of,
            "shared": is_shared(&state, &id),
            "unseenSince": answer_notices::unseen_since(root, &id),
        });
        if after != rev {
            let shown = json!({ "outsideAnswers": entries });
            let shown = if broadcast {
                super::broadcast_mask::masked_record(shown)
            } else {
                shown
            };
            body["outsideAnswers"] = shown["outsideAnswers"].clone();
        }
        Ok(body)
    })
    .await;
    match body {
        Ok(Ok(body)) => reply(StatusCode::OK, body),
        // The page stops asking at a 404, so one that could not be read for a moment is none.
        Ok(Err(false)) => no_such_page(),
        Ok(Err(true)) | Err(_) => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"ok": false, "error": "The answers could not be read."}),
        ),
    }
}

/// `POST /visual/<id>/people` `{"seenAsOf": <asOf>}`: the user looked at what the page got then.
pub(crate) async fn note_seen(state: Arc<AppState>, path: String, body: Body) -> RoutedResponse {
    let Some(id) = page_of(&path).filter(|id| page_exists(&state.paths.root_dir, id)) else {
        return no_such_page();
    };
    let sent = match axum::body::to_bytes(body, BODY_MAX_BYTES).await {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).unwrap_or_default(),
        Err(_) => Value::Null,
    };
    let Some(as_of) = sent["seenAsOf"].as_i64() else {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"ok": false, "error": "Send {\"seenAsOf\": <ms>} as JSON."}),
        );
    };
    let _ = tokio::task::spawn_blocking(move || {
        if answer_notices::note_seen(&state.paths.root_dir, &id, as_of) {
            answer_notices::tell(&state);
        }
    })
    .await;
    reply(StatusCode::OK, json!({"ok": true}))
}

fn newest(entries: &[Value]) -> i64 {
    entries
        .iter()
        .filter_map(|entry| entry["answeredAt"].as_str())
        .filter_map(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis())
        .max()
        .unwrap_or_default()
}

fn no_such_page() -> RoutedResponse {
    reply(
        StatusCode::NOT_FOUND,
        json!({"ok": false, "error": "No such page."}),
    )
}
