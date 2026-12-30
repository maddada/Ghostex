//! A chat's open Live pages go with it to another computer (joined_chat/open_asks.rs), and the
//! copy that stays behind hands what is sent from it to the page there.
//!
//! CDXC:LivePages 2026-12-25 WHY:
//! The page itself moves, not only its answer: the computers of a chat that moved are often not
//! connected to each other (the app carried it), so an answer given here could have no way there.
//! With the page there, the question is in that computer's Inbox and its own "first answer wins"
//! holds, so a window still open here can never answer it a second time.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::answers::{reply, ANSWERS_BODY_MAX_BYTES};
use super::store::{edit_record, is_page_id, read_page, read_record, write_moved_page};
use super::VISUAL_PAGE_ROUTE_PREFIX;
use crate::joined_chat::moved_away::Elsewhere;
use crate::server::{AppState, RoutedResponse};

/// On the record of a page that moved: `{ serverId, computer }`.
const MOVED_TO: &str = "movedTo";
/// On the record of a page that came here with its chat.
const MOVED_IN: &str = "movedIn";
/// What a record says about files or chats of the computer it leaves.
const LOCAL_FIELDS: [&str; 17] = [
    MOVED_TO,
    MOVED_IN,
    "sourcePath",
    "sourceModifiedMs",
    "indexedQuestionTags",
    "indexedHtmlLen",
    "indexedHtmlMtimeSecs",
    "indexedHtmlMtimeNanos",
    "replyToSessionRef",
    "fromThread",
    "answerDeliveries",
    "thumbnailAt",
    "thumbnailAnswered",
    "thumbnailDarkTransparent",
    "thumbnailLightTransparent",
    "thumbnailOutdated",
    "importedFromSessionRef",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CarriedPage {
    pub(crate) id: String,
    record: Value,
    html: String,
}

impl CarriedPage {
    pub(crate) fn bytes(&self) -> usize {
        self.html.len() + self.record.to_string().len()
    }
}

/// Whether an answer sent from one of these pages has not reached its chat yet.
pub(crate) fn answer_on_its_way(state_dir: &Path, ids: &[String]) -> bool {
    ids.iter()
        .filter_map(|id| read_record(state_dir, id))
        .filter_map(|record| record["answerDeliveries"].as_object().cloned())
        .flat_map(|jobs| jobs.into_iter().map(|(_, job)| job))
        .any(|job| job["failure"].is_null())
}

/// The pages of `ids` that still wait for the user in the chat `chat_ref`.
pub(crate) fn open_pages(state_dir: &Path, ids: &[String], chat_ref: &str) -> Vec<CarriedPage> {
    ids.iter()
        .filter_map(|id| {
            let mut record = read_record(state_dir, id)?;
            if record["sessionRef"].as_str() != Some(chat_ref)
                || !record["answeredAt"].is_null()
                || !record["retiredAt"].is_null()
            {
                return None;
            }
            let html = String::from_utf8(read_page(state_dir, id)?).ok()?;
            let fields = record.as_object_mut()?;
            fields.retain(|key, _| !LOCAL_FIELDS.contains(&key.as_str()));
            Some(CarriedPage {
                id: id.clone(),
                record,
                html,
            })
        })
        .collect()
}

/// Whether [`place`] would store it.
pub(crate) fn can_place(state_dir: &Path, page: &CarriedPage) -> std::io::Result<()> {
    if !is_page_id(&page.id) || !page.record.is_object() {
        return Err(std::io::Error::other("a page of the chat is damaged"));
    }
    // Written over only is what a move left here: the copy of a chat that went and comes back, or
    // of a move that did not finish.
    if read_record(state_dir, &page.id)
        .is_some_and(|known| known[MOVED_TO].is_null() && known[MOVED_IN].is_null())
    {
        return Err(std::io::Error::other("another page here has its address"));
    }
    Ok(())
}

/// Stores a page that came with its chat, under its own id, so the chat's links still open it.
/// It is on the disk when this returns: the computer it left forgets it soon after.
pub(crate) fn place(state_dir: &Path, page: CarriedPage, chat_ref: &str) -> std::io::Result<()> {
    can_place(state_dir, &page)?;
    let CarriedPage {
        id,
        mut record,
        html,
    } = page;
    record["sessionRef"] = json!(chat_ref);
    record[MOVED_IN] = json!(true);
    write_moved_page(state_dir, &id, record, &html)
}

/// The pages of a closed chat belong to the chat that restored it, with their questions still open:
/// its answers, sent or taken back and sent again, go there. `from` and `to` are project and session.
pub(crate) fn carry_to_restored_chat(
    db: &rusqlite::Connection,
    from: (&str, &str),
    to: (&str, &str),
) {
    let Some(state_dir) = db.path().map(Path::new).and_then(Path::parent) else {
        return;
    };
    let (closed, restored) = (
        format!(":{}:{}", from.0, from.1),
        format!(":{}:{}", to.0, to.1),
    );
    for entry in crate::session_chat_resources::read_entries(db, from.0, from.1) {
        if entry.kind != "page" {
            continue;
        }
        let point_at_restored = |record: &mut Value| {
            let mut moved = false;
            for key in ["sessionRef", "replyToSessionRef"] {
                let chat = record[key]
                    .as_str()
                    .and_then(|chat| chat.strip_suffix(&closed));
                if let Some(server) = chat {
                    record[key] = json!(format!("{server}{restored}"));
                    moved = true;
                }
            }
            if let Some(server) = record
                .pointer("/fromThread/globalRef")
                .and_then(Value::as_str)
                .and_then(|chat| chat.strip_suffix(&closed))
                .map(str::to_string)
            {
                if let Some(from) = record.get_mut("fromThread").and_then(Value::as_object_mut) {
                    from.insert(
                        "globalRef".to_string(),
                        json!(format!("{server}{restored}")),
                    );
                    from.insert("projectId".to_string(), json!(to.0));
                    from.insert("sessionId".to_string(), json!(to.1));
                    moved = true;
                }
            }
            if let Some(server) = record
                .pointer("/changeRequest/targetRef")
                .and_then(Value::as_str)
                .and_then(|chat| chat.strip_suffix(&closed))
                .map(str::to_string)
            {
                record["changeRequest"]["targetRef"] = json!(format!("{server}{restored}"));
                moved = true;
            }
            moved
        };
        edit_record(state_dir, &entry.id, point_at_restored);
        super::gone::edit(state_dir, &entry.id, point_at_restored);
    }
}

/// The page is with its chat on another computer now.
pub(crate) fn note_moved(state_dir: &Path, id: &str, to: &Elsewhere) {
    edit_record(state_dir, id, |record| {
        record["sessionRef"] = json!(to.chat_ref());
        record[MOVED_TO] = json!({ "serverId": to.server_id, "computer": to.computer });
        true
    });
}

/// The page id of a route that sends something from a page to its chat.
fn sending_page(path: &str) -> Option<&str> {
    let (id, suffix) = path
        .strip_prefix(VISUAL_PAGE_ROUTE_PREFIX)?
        .split_at_checked(32)?;
    (is_page_id(id) && matches!(suffix, "/answers" | "/card" | "/hold" | "/request-changes"))
        .then_some(id)
}

/// Whether a request must ask [`pass_on`] first.
pub(crate) fn may_have_moved(path: &str) -> bool {
    sending_page(path).is_some()
}

/// Hands what was sent from a page to where its chat is. Gives the body back when that is here.
/// A refusal leaves the page open with what the user picked in it.
pub(crate) async fn pass_on(
    state: &Arc<AppState>,
    path: &str,
    body: Body,
) -> Result<RoutedResponse, Body> {
    let Some(record) = sending_page(path).and_then(|id| read_record(&state.paths.root_dir, id))
    else {
        return Err(body);
    };
    // The page keeps trying while it is open and says `waitsFor` meanwhile (theme.rs `again`).
    let refused = |waits_for: String, then: &str| {
        Ok(reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "ok": false, "error": format!("{waits_for} {then}"), "waitsFor": waits_for }),
        ))
    };
    let owner = record["sessionRef"].as_str().unwrap_or_default();
    if let (Some(project), Some(session)) =
        crate::agent_hooks::probing::parse_global_session_ref(owner)
    {
        if crate::joined_chat::computer::is_moving(&project, &session) {
            return refused(
                "This chat is moving to another computer.".to_string(),
                "Send again in a moment.",
            );
        }
    }
    let Some(server_id) = record[MOVED_TO]["serverId"].as_str().map(str::to_string) else {
        return Err(body);
    };
    let computer = record[MOVED_TO]["computer"]
        .as_str()
        .unwrap_or("another computer");
    let Ok(bytes) = axum::body::to_bytes(body, ANSWERS_BODY_MAX_BYTES).await else {
        return Ok(reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!({ "ok": false, "error": "The answers are larger than 1 MiB." }),
        ));
    };
    let port = state.config.listeners.local.port;
    let route = path.to_string();
    let answered = tokio::task::spawn_blocking(move || {
        let there = crate::connected_computers::find(&server_id)
            .filter(|there| there.agent_access && there.waiting.is_none())?;
        let url = format!(
            "{}{}{server_id}{route}",
            there.base_url,
            super::computer::PEER
        );
        there.check_listener(&url).ok()?;
        let answer = crate::http_agent::answering_agent()
            .post(&url)
            .header("authorization", format!("Bearer {}", there.token()))
            .header(super::computer::PORT, port.to_string())
            .config()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .send(bytes.as_ref())
            .ok()?;
        let status = answer.status();
        Some((status, crate::http_agent::read_json::<Value>(answer).ok()?))
    })
    .await
    .ok()
    .flatten();
    match answered {
        Some((status, answer)) => Ok(reply(status, answer)),
        None => refused(
            format!("This chat is on {computer} now, and {computer} can't be reached from here."),
            &format!(
                "Nothing was sent. Answer it on {computer}, or send again when both are connected."
            ),
        ),
    }
}
