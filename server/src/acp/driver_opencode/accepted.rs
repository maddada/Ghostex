//! The prompts this host handed to OpenCode that its conversation does not show yet.
//!
//! CDXC:SessionChat 2026-12-26 WHY:
//! GitHub #2286: OpenCode 2 answers a prompt once it is in the session's inbox, not once it is in the
//! conversation, and an interrupt parks what waits there: after Stop on a turn a message had been
//! sent into, or an interrupt that reached OpenCode after the message did, the message stayed in the
//! inbox of an idle session with nothing to start it (seen with OpenCode 2.6.5), while the chat had been
//! told it was accepted. So a prompt is accepted only once OpenCode holds it, and is then followed
//! until the conversation shows it:
//! - Unless the user pressed Stop, one parked in an idle session is started (`/interrupt?resume=true`, which on an idle session
//!   only runs what waits), as Claude Code runs what was sent into a turn that was stopped.
//! - One OpenCode holds nowhere goes again under its own id, once. OpenCode answers a known id with
//!   the prompt it already has, so this can't send it twice.
//! - What an idle session still has not taken after `GIVEN_UP_AFTER` is taken out of the inbox
//!   and forgotten, which `unrecordedMessages` tells gxserver: its Not sent row then can't be
//!   followed by a late copy (session_chat_native_watch.rs).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::http::OpenCodeHttp;
use super::state::OpenCodeState;
use super::{HTTP_LONG_TIMEOUT, HTTP_TIMEOUT};

const GIVEN_UP_AFTER: Duration = Duration::from_secs(8);
/// A prompt moves from the inbox to the conversation; a look in between finds it in neither.
const LOOK_AGAIN_AFTER: Duration = Duration::from_millis(250);

const NOT_KEPT: &str = "OpenCode did not keep the message, so it was not sent.";

#[derive(Clone)]
struct AcceptedPrompt {
    id: String,
    body: Value,
    started_again: bool,
    stopped: bool,
}

#[derive(Default)]
pub(super) struct AcceptedPrompts {
    waiting: Vec<AcceptedPrompt>,
    idle_since: Option<Instant>,
}

impl AcceptedPrompts {
    pub(super) fn prevent_replay(&mut self) {
        for prompt in &mut self.waiting {
            prompt.stopped = true;
        }
    }

    pub(super) fn count(&self) -> usize {
        self.waiting.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Inbox,
    Conversation,
    Nowhere,
    /// OpenCode did not say.
    Unknown,
}

fn look(http: &OpenCodeHttp, session_id: &str, id: &str) -> Place {
    let Ok(inbox) = http.session(session_id, "/inbox", "GET", None, HTTP_TIMEOUT) else {
        return Place::Unknown;
    };
    let Some(items) = inbox["data"].as_array() else {
        return Place::Unknown;
    };
    if items.iter().any(|item| item["id"] == id) {
        return Place::Inbox;
    }
    match http.request_raw(
        "GET",
        &format!("/api/session/{session_id}/message/{id}"),
        None,
        None,
        HTTP_TIMEOUT,
    ) {
        Ok((200, _)) => Place::Conversation,
        Ok((404, error)) if error["_tag"] == "MessageNotFoundError" => Place::Nowhere,
        _ => Place::Unknown,
    }
}

fn find(http: &OpenCodeHttp, session_id: &str, id: &str) -> Place {
    match look(http, session_id, id) {
        Place::Nowhere => {
            std::thread::sleep(LOOK_AGAIN_AFTER);
            look(http, session_id, id)
        }
        place => place,
    }
}

/// Hands OpenCode a prompt, and answers once OpenCode holds it.
pub(super) fn deliver(
    http: &OpenCodeHttp,
    state: &Arc<Mutex<OpenCodeState>>,
    session_id: &str,
    mut body: Value,
) -> Result<(), String> {
    let post =
        |body: &Value| http.session(session_id, "/prompt", "POST", Some(body), HTTP_LONG_TIMEOUT);
    let answer = post(&body)?;
    let Some(id) = answer["data"]["id"].as_str().map(str::to_string) else {
        return Ok(());
    };
    body["id"] = json!(id);
    let mut place = find(http, session_id, &id);
    if place == Place::Nowhere {
        post(&body)?;
        place = find(http, session_id, &id);
    }
    match place {
        Place::Nowhere => return Err(NOT_KEPT.to_string()),
        Place::Conversation => {}
        Place::Inbox | Place::Unknown => {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.accepted.idle_since = None;
            s.accepted.waiting.push(AcceptedPrompt {
                id,
                body,
                started_again: false,
                stopped: false,
            });
        }
    }
    Ok(())
}

/// Follows what was accepted; answers whether anything is still waited for.
pub(super) fn settle(http: &OpenCodeHttp, state: &Arc<Mutex<OpenCodeState>>) -> bool {
    let (session_id, waiting) = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        (s.session_id.clone(), s.accepted.waiting.clone())
    };
    let (Some(session_id), false) = (session_id, waiting.is_empty()) else {
        return false;
    };
    let places: Vec<(String, Value, bool, Place)> = waiting
        .into_iter()
        .filter_map(|prompt| {
            let AcceptedPrompt {
                id,
                body,
                started_again,
                stopped,
            } = prompt;
            let place = find(http, &session_id, &id);
            if place == Place::Conversation || stopped {
                // Resuming even one prompt runs the whole inbox. Withdraw a stopped one first.
                if withdraw(http, &session_id, &id, place) {
                    forget(state, &id);
                }
                return None;
            }
            Some((id, body, started_again, place))
        })
        .collect();
    if state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .accepted
        .waiting
        .iter()
        .any(|prompt| prompt.stopped)
    {
        return true;
    }
    if places.is_empty() {
        return false;
    }
    let runs = http
        .request("GET", "/api/session/active", None, HTTP_TIMEOUT)
        .map_or(true, |active| !active["data"][&session_id].is_null());
    let idle_for = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if runs || s.working || !s.pending_requests.is_empty() {
            s.accepted.idle_since = None;
            return true;
        }
        s.accepted
            .idle_since
            .get_or_insert_with(Instant::now)
            .elapsed()
    };
    if places
        .iter()
        .any(|(_, _, again, place)| !again && *place == Place::Inbox)
    {
        let started = http.session(
            &session_id,
            "/interrupt?resume=true",
            "POST",
            None,
            HTTP_TIMEOUT,
        );
        if started.is_ok() {
            println!("\r\n[OpenCode Native] Started a message that waited behind a stopped turn.");
        }
        // One start runs everything in the inbox.
        for (id, _, _, place) in &places {
            if *place == Place::Inbox {
                mark_started_again(state, id);
            }
        }
        return true;
    }
    for (id, body, again, place) in &places {
        if !again && *place == Place::Nowhere {
            mark_started_again(state, id);
            let _ = http.session(
                &session_id,
                "/prompt",
                "POST",
                Some(body),
                HTTP_LONG_TIMEOUT,
            );
            return true;
        }
    }
    if idle_for >= GIVEN_UP_AFTER {
        for (id, _, _, place) in &places {
            // Left in the inbox, the next prompt would take it along after its Retry.
            // Not known to be gone, it could still run: it stays followed until OpenCode answers.
            if withdraw(http, &session_id, id, *place) {
                forget(state, id);
            }
        }
    }
    state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .accepted
        .count()
        > 0
}

fn withdraw(http: &OpenCodeHttp, session_id: &str, id: &str, place: Place) -> bool {
    match place {
        Place::Inbox => http
            .session(
                session_id,
                &format!("/inbox/{id}"),
                "DELETE",
                None,
                HTTP_TIMEOUT,
            )
            .is_ok(),
        Place::Unknown => false,
        Place::Nowhere | Place::Conversation => true,
    }
}

fn forget(state: &Mutex<OpenCodeState>, id: &str) {
    state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .accepted
        .waiting
        .retain(|prompt| prompt.id != id);
}

fn mark_started_again(state: &Mutex<OpenCodeState>, id: &str) {
    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
    s.accepted.idle_since = None;
    for prompt in &mut s.accepted.waiting {
        if prompt.id == id {
            prompt.started_again = true;
        }
    }
}

#[cfg(test)]
#[path = "accepted_tests.rs"]
mod tests;
