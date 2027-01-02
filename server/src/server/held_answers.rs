//! Answers waiting out their Undo (`/api/holdSessionChatAnswer`): while a client offers Undo on an
//! answer it has not sent yet, gxserver keeps a copy and sends it itself if the client goes away.
//!
//! CDXC:Coordinators 2026-12-23 DECISION:
//! User, on the Catch up page, picked "Undo answers": the answer waits a few seconds before it goes
//! out, so Undo can take it back. The client waits and then sends the answer as it always did,
//! naming the hold (`heldAs`), which drops the copy; Undo cancels it. Only when neither comes (the
//! app closed, the phone lost its connection) does the copy go out, a few seconds after the client
//! would have sent it, so a closed app never swallows an answer. An older gxserver has no such
//! endpoint and the client's own wait still works there.
//!
//! The copy is an ordinary request: it goes through the whole gate again (`handle_http_request_inner`)
//! with the headers it came with, so a hold lets nobody do anything they could not do directly.
//!
//! CDXC:SessionChat 2026-12-23 WHY: Unsend (packages/gx-chat-core/src/composer/unsend.rs) keeps its
//! waiting messages here the same way, for as long as the user's own number of seconds. A copy
//! lives in memory, so one a gxserver restart lost is told apart by `check`: a chat opened later
//! asks whether its message went out, and puts it back in the chat box when it did not.
//! SEE-ALSO: packages/gx-chat-core/src/extras/inbox_catch_up/held.rs (the client's side).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    http::{header, HeaderMap, Method, Request, StatusCode, Uri},
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::protocol::{rpc_error, rpc_success_of};

use super::request_once::{keep, rebuild, KeptAnswer};
use super::{routed_json, AppState, RoutedResponse};

pub(super) const HOLD_ANSWER_ENDPOINT: &str = "/api/holdSessionChatAnswer";
/// The param of the client's own request that names the hold it replaces.
pub(super) const HELD_AS_PARAM: &str = "heldAs";

/// The calls an answer can be: nothing else is ever held.
const HELD_METHODS: [&str; 6] = [
    "answerSessionChatPrompt",
    "coordinatorBoard",
    "queueSessionChatPrompt",
    "sendSessionChatMessage",
    "updateSessionChatQueuedPrompt",
    "withdrawVisualPage",
];
/// Unsend's longest wait (60 seconds, `MAX_WAIT_MS` in unsend.rs) and the time its copy adds.
const MAX_WAIT: Duration = Duration::from_secs(90);
/// How long a hold that was cancelled, or taken over, before it arrived stays refused.
const DROPPED_FOR: Duration = Duration::from_secs(60);
/// How long an answer the copy got is kept for the client's own late request.
const KEPT_FOR: Duration = Duration::from_secs(10 * 60);
const MAX_HELD: usize = 256;

type Key = [u8; 32];

/// What a waiting answer is to: its session, and the row of that chat's Inbox (`item`, empty from
/// an older client).
#[derive(PartialEq, Eq)]
struct HeldFor {
    project_id: String,
    session_id: String,
    item: String,
}

/// The param that names the Inbox row a call dismisses together with others.
const UNLESS_ANSWERED_PARAM: &str = "unlessAnswered";
/// The refusal's code: clients put the row back and say nothing (gx-chat-core dispatch/events.rs).
const ANSWERED_ELSEWHERE: &str = "answeredElsewhere";

enum Held {
    /// Waiting; the task's own number, so a cancelled hold's task finds itself replaced.
    Waiting(u64, HeldFor),
    /// The copy is going out, or went out: its answer once there is one.
    Sent {
        answer: watch::Receiver<Option<Arc<KeptAnswer>>>,
        at: Instant,
    },
    /// Dropped before the hold got here: calls travel on their own, so an Undo can overtake the
    /// hold it is for, and the late hold must not send the answer after all.
    Dropped(Instant),
}

fn holds() -> &'static Mutex<HashMap<Key, Held>> {
    static HOLDS: OnceLock<Mutex<HashMap<Key, Held>>> = OnceLock::new();
    HOLDS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn locked() -> std::sync::MutexGuard<'static, HashMap<Key, Held>> {
    let mut holds = holds()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    holds.retain(|_, held| match held {
        Held::Waiting(..) => true,
        Held::Sent { at, .. } => at.elapsed() < KEPT_FOR,
        Held::Dropped(at) => at.elapsed() < DROPPED_FOR,
    });
    holds
}

/// A hold belongs to the credentials it came with: another caller's id never finds it.
fn key(headers: &HeaderMap, id: &str) -> Option<Key> {
    if id.is_empty() || id.len() > 200 {
        return None;
    }
    let mut hasher = Sha256::new();
    let own = headers
        .get(header::AUTHORIZATION)
        .map(|value| value.as_bytes())
        .unwrap_or_default();
    for part in [own, id.as_bytes()] {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    Some(hasher.finalize().into())
}

/// Sends the copy named `key` with `send` once `wait` is over, unless it was dropped before. The same
/// hold a second time changes nothing.
fn send_after(
    key: Key,
    held_for: HeldFor,
    wait: Duration,
    send: impl std::future::Future<Output = KeptAnswer> + Send + 'static,
) -> Result<(), &'static str> {
    let number = {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    {
        let mut holds = locked();
        if holds.contains_key(&key) {
            return Ok(());
        }
        let waiting = (holds.values())
            .filter(|held| matches!(held, Held::Waiting(..)))
            .count();
        if waiting >= MAX_HELD {
            return Err("Too many answers are waiting.");
        }
        holds.insert(key, Held::Waiting(number, held_for));
    }
    tokio::spawn(async move {
        tokio::time::sleep(wait.min(MAX_WAIT)).await;
        let sender = {
            let mut holds = locked();
            if !matches!(holds.get(&key), Some(Held::Waiting(waiting, _)) if *waiting == number) {
                return;
            }
            let (sender, answer) = watch::channel(None);
            holds.insert(
                key,
                Held::Sent {
                    answer,
                    at: Instant::now(),
                },
            );
            sender
        };
        let _ = sender.send(Some(Arc::new(send.await)));
    });
    Ok(())
}

/// Undo: drops the copy named `key`. `false` when it went out already.
fn drop_copy(key: Key) -> bool {
    let mut holds = locked();
    if matches!(holds.get(&key), Some(Held::Sent { .. })) {
        return false;
    }
    holds.insert(key, Held::Dropped(Instant::now()));
    true
}

/// The copies of what was sent from a Live page (visual_pages/held.rs). They are the page's, not a
/// caller's: the page's id is what lets its routes in.
pub(crate) mod pages {
    use super::*;

    /// How many can wait for one page: its script reaches the route without a token.
    const MAX_PER_PAGE: usize = 4;

    fn key(page_id: &str, hold_id: &str) -> Key {
        let mut hasher = Sha256::new();
        for part in ["visual page", page_id, hold_id] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
        hasher.finalize().into()
    }

    fn held_for(page_id: &str, route: &str) -> HeldFor {
        HeldFor {
            project_id: String::new(),
            session_id: page_id.to_string(),
            item: route.to_string(),
        }
    }

    /// Keeps what `send` posts to the page's `route` until `wait` is over.
    pub(crate) fn hold(
        (page_id, hold_id, route): (&str, &str, &str),
        wait: Duration,
        send: impl std::future::Future<Output = axum::response::Response<Body>> + Send + 'static,
    ) -> Result<(), &'static str> {
        let waiting = (locked().values())
            .filter(|held| {
                matches!(held, Held::Waiting(_, to) if to.project_id.is_empty() && to.session_id == page_id)
            })
            .count();
        if waiting >= MAX_PER_PAGE {
            return Err("Too much is waiting for this page.");
        }
        let send = async move { keep(send.await).await };
        send_after(key(page_id, hold_id), held_for(page_id, route), wait, send)
    }

    /// Undo: `false` when it went out already.
    ///
    /// CDXC:LivePages 2026-12-28 WHY: a page's script reaches this route without a token, so what it cancels without end is not remembered without end. Past that number an Undo that overtook its own hold is forgotten, which the app's own wait survives: it never sends what was taken back, and its cancel is only for the copy.
    pub(crate) fn cancel(page_id: &str, hold_id: &str) -> bool {
        let key = key(page_id, hold_id);
        let full = {
            let holds = locked();
            !holds.contains_key(&key) && holds.len() >= 4 * MAX_HELD
        };
        full || drop_copy(key)
    }

    /// The page took what its client sent itself, so no copy for the same `route` goes out.
    pub(crate) fn landed(page_id: &str, route: &str) {
        let to = held_for(page_id, route);
        for held in locked().values_mut() {
            if matches!(held, Held::Waiting(_, waiting) if *waiting == to) {
                *held = Held::Dropped(Instant::now());
            }
        }
    }
}

/// Whether the message was taken back for good by this `check` (`takeBack`).
fn took_back(
    state: &AppState,
    params: &Value,
    send: &crate::session_chat_send_requests::SendRequestKey,
) -> Option<crate::session_chat_send_requests::TakeBack> {
    let named = [&send.project_id, &send.session_id, &send.send_request_id];
    if params["takeBack"] != true || named.iter().any(|name| name.is_empty()) {
        return None;
    }
    // One that can't be written now is answered like a `check` of an older Ghostex.
    crate::session_chat_send_requests::take_back(&state.paths, send).ok()
}

/// Do not turn an unfinished attempt into a safe cancellation after a restart.
fn check_delivery(
    paths: &crate::paths::GxserverPaths,
    send: &crate::session_chat_send_requests::SendRequestKey,
    waiting: bool,
    handles_unknown: bool,
) -> Value {
    let known = if waiting {
        Ok(None)
    } else {
        crate::session_chat_send_requests::on_disk(paths, send)
    };
    let mut answer = check_answer(waiting, &known);
    // An older client understands only waiting and sent. It would hand back a
    // possibly delivered draft if both were false. A client that knows about
    // unknown outcomes can distinguish them from a message that is still in flight.
    if !handles_unknown && answer["unknown"] == true {
        answer["waiting"] = json!(true);
    }
    answer
}

/// What a `check` says, from what the disk knows of the message (`on_disk`).
fn check_answer<E>(waiting: bool, known: &Result<Option<Option<Value>>, E>) -> Value {
    let sent = !waiting && matches!(known, Ok(Some(Some(_))));
    let mut answer = json!({ "waiting": waiting, "sent": sent });
    if !waiting && matches!(known, Ok(Some(None)) | Err(_)) {
        answer["unknown"] = json!(true);
    }
    answer
}

/// `{op: "hold", holdId, forMs, method, body, then?}` keeps a copy of an answer; `{op: "cancel",
/// holdId}` (Undo) drops it, and says `sent` when it was too late; `{op: "check", holdId,
/// sendRequestId}` says whether that message went out (`sent`) or still may (`waiting`), and drops
/// a hold that did neither, so it cannot go after the client took the message back. `unknown` beside a `sent` of false:
/// the message was cut off by a restart while it was typed, or what became of it can't be read now. With `takeBack` (Edit,
/// Remove) a message that did not go out is refused from then on whenever a copy of it comes, one that waits here is dropped, and the answer says `takenBack`;
/// an older gxserver leaves both out. `body` is the held call's own
/// params; its session is the outer one, which the client's host stamps on every call. `then` is
/// the message that follows a board answer, which the client itself sends only once the answer is
/// recorded: it goes after the copy, unless gxserver already took the answer to a thread. With
/// `leaves` the Inbox of every project leaves the answered row (`item`) out while it waits.
pub(super) fn handle(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    request_id: String,
    body_json: &Value,
) -> RoutedResponse {
    let refused = |message: &str| {
        routed_json(
            Some(HOLD_ANSWER_ENDPOINT.to_string()),
            StatusCode::BAD_REQUEST,
            rpc_error("badRequest", message, Some(request_id.clone())),
        )
    };
    let params = &body_json["params"];
    let text = |name: &str| params[name].as_str().unwrap_or_default();
    let Some(key) = key(headers, text("holdId")) else {
        return refused("holdSessionChatAnswer requires a holdId.");
    };
    let done = |result: Value| {
        routed_json(
            Some(HOLD_ANSWER_ENDPOINT.to_string()),
            StatusCode::OK,
            rpc_success_of(request_id.clone(), result),
        )
    };
    if text("op") == "cancel" {
        let cancelled = drop_copy(key);
        if cancelled {
            crate::inbox_list::put_back(&key);
        }
        return done(json!({ "cancelled": cancelled, "sent": !cancelled }));
    }
    if text("op") == "check" {
        let send = crate::session_chat_send_requests::SendRequestKey::new(
            text("projectId"),
            text("sessionId"),
            text("sendRequestId"),
        );
        // Sent here after the chat was handed off, it is in the record of the one that got it.
        let send = (!send.send_request_id.is_empty())
            .then(|| crate::session_chat_send::taken_by_successor(state, &send))
            .flatten()
            .unwrap_or(send);
        // Taken back before its time was up, the copy goes nowhere.
        if params["takeBack"] == true && matches!(locked().get(&key), Some(Held::Waiting(..))) {
            drop_copy(key);
        }
        // A chat closed right after Enter and opened again asks while its message is still being
        // typed: "not sent" there would hand the words back for a second send.
        let held = match locked().get(&key) {
            Some(Held::Waiting(..)) => true,
            Some(Held::Sent { answer, .. }) => answer.borrow().is_none(),
            _ => false,
        };
        use crate::session_chat_send_requests::TakeBack;
        let took = (!held).then(|| took_back(state, params, &send)).flatten();
        let waiting = held
            || took == Some(TakeBack::InFlight)
            || crate::session_chat_send_requests::in_flight(&send);
        let mut answer = check_delivery(
            &state.paths,
            &send,
            waiting,
            params["handlesUnknown"] == true || params["takeBack"] == true,
        );
        if took == Some(TakeBack::Done) {
            answer = json!({ "waiting": false, "sent": false, "takenBack": true });
        }
        if answer["waiting"] == false && answer["sent"] == false {
            locked().insert(key, Held::Dropped(Instant::now()));
        }
        return done(answer);
    }
    let method = text("method");
    let Some(mut inner) = params["body"].as_object().cloned() else {
        return refused("holdSessionChatAnswer requires the answer's body.");
    };
    if text("op") != "hold" || !HELD_METHODS.contains(&method) {
        return refused("holdSessionChatAnswer holds only an answer.");
    }
    let mut then = params["then"].as_object().cloned();
    for body in std::iter::once(&mut inner).chain(then.as_mut()) {
        for name in ["projectId", "sessionId"] {
            body.insert(name.to_string(), params[name].clone());
        }
    }
    let noted = inner.get("note").is_some_and(Value::is_string);
    let wait = Duration::from_millis(params["forMs"].as_u64().unwrap_or(0));
    let Some(request) = request_for(headers, method, body_json, inner) else {
        return refused("holdSessionChatAnswer could not keep this answer.");
    };
    let then =
        then.and_then(|message| request_for(headers, "sendSessionChatMessage", body_json, message));
    let held_for = HeldFor {
        project_id: text("projectId").to_string(),
        session_id: text("sessionId").to_string(),
        item: text("item").to_string(),
    };
    let state = state.clone();
    let send = async move {
        let then_state = state.clone();
        let response = match super::http_dispatch::handle_http_request_inner(state, request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let answer = keep(response).await;
        // Before the answer is given to a late request of the client's own, so the message that
        // client then sends is a repeat of this one (its `sendRequestId`).
        if let Some((then, result)) = then.zip(answer.result()) {
            // As the client itself decides it (gx-chat-core coordinator_board/answers.rs `note_lost`).
            if result["forwardedToThread"] != true || (noted && result["noteKept"] != true) {
                let _ = super::http_dispatch::handle_http_request_inner(then_state, then).await;
            }
        }
        answer
    };
    // Before the hold: an Undo that comes right behind it finds the row to put back.
    if params["leaves"] == true {
        let item = (
            held_for.project_id.clone(),
            held_for.session_id.clone(),
            held_for.item.clone(),
        );
        crate::inbox_list::leave_out(key, item, wait);
    }
    let kept = send_after(key, held_for, wait, send);
    if !matches!(locked().get(&key), Some(Held::Waiting(..))) {
        crate::inbox_list::put_back(&key);
    }
    if let Err(full) = kept {
        return refused(full);
    }
    done(json!({ "held": true }))
}

/// The held call as the request the client would have sent, its credentials included.
pub(super) fn request_for(
    headers: &HeaderMap,
    method: &str,
    body_json: &Value,
    inner: Map<String, Value>,
) -> Option<Request<Body>> {
    let mut body = body_json.as_object().cloned()?;
    body.insert("params".to_string(), Value::Object(inner));
    let mut request = Request::new(Body::from(serde_json::to_vec(&body).ok()?));
    *request.method_mut() = Method::POST;
    *request.uri_mut() = format!("/api/{method}").parse::<Uri>().ok()?;
    let mut headers = headers.clone();
    // The body's length changed, and its answer is read here, never compressed for the caller.
    for name in [
        header::CONTENT_LENGTH,
        header::TRANSFER_ENCODING,
        header::ACCEPT_ENCODING,
    ] {
        headers.remove(name);
    }
    headers.remove(super::request_once::REQUEST_ONCE_HEADER);
    *request.headers_mut() = headers;
    Some(request)
}

/// A dismissal sent together with others (`unlessAnswered` names its Inbox row) is refused while an
/// answer to that row waits out its Undo here, from any device.
///
/// CDXC:Inbox 2026-12-25 WHY: Dismiss all sends its calls eight seconds after the press. The user
/// asked that an answer sent from the phone meanwhile wins, and one still waiting out its own Undo
/// lost: the dismissal got here first and the answer was refused after it.
/// SEE-ALSO: packages/gx-chat-core/src/extras/inbox_dismiss_all.rs `tick`,
/// apps/desktop/src/app/gx_store/inbox/dismiss_all.rs, the phone's src/inbox/dismissAll.ts.
pub(super) fn answered_elsewhere(
    endpoint_path: &str,
    request_id: &str,
    body_json: &mut Value,
) -> Option<RoutedResponse> {
    let params = body_json.get_mut("params")?.as_object_mut()?;
    let item = params.remove(UNLESS_ANSWERED_PARAM)?.as_str()?.to_string();
    let text = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or_default();
    let held_for = HeldFor {
        project_id: text("projectId").to_string(),
        session_id: text("sessionId").to_string(),
        item,
    };
    let waits =
        crate::inbox_list::is_answering(&held_for.project_id, &held_for.session_id, &held_for.item)
            || (locked().values())
                .any(|held| matches!(held, Held::Waiting(_, to) if *to == held_for));
    waits.then(|| {
        routed_json(
            Some(endpoint_path.to_string()),
            StatusCode::CONFLICT,
            rpc_error(
                ANSWERED_ELSEWHERE,
                "An answer from another device is on its way.",
                Some(request_id.to_string()),
            ),
        )
    })
}

/// The client's own request took over from its copy: takes `heldAs` out of its params, drops the
/// waiting copy and answers `None`, so the request runs as usual. When the copy already went out
/// (a slow link), its answer is this request's answer instead of a second send.
pub(super) async fn claim(
    headers: &HeaderMap,
    endpoint_path: &str,
    body_json: &mut Value,
) -> Option<RoutedResponse> {
    let id = body_json
        .get_mut("params")?
        .as_object_mut()?
        .remove(HELD_AS_PARAM)?;
    let key = key(headers, id.as_str()?)?;
    let mut answer = {
        let mut holds = locked();
        match holds.get(&key) {
            Some(Held::Sent { answer, .. }) => answer.clone(),
            _ => {
                holds.insert(key, Held::Dropped(Instant::now()));
                crate::inbox_list::let_land(&key);
                return None;
            }
        }
    };
    let kept = answer.wait_for(Option::is_some).await.ok()?.clone()?;
    Some(RoutedResponse {
        endpoint_path: Some(endpoint_path.to_string()),
        response: rebuild(&kept),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_chat_send_requests as ledger;

    #[test]
    fn interrupted_hold_is_unknown_until_delivery_is_proven() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).unwrap();
        let send = ledger::SendRequestKey::new("held-test", "chat", "interrupted-hold");
        let check = || check_delivery(&paths, &send, ledger::in_flight(&send), true);
        let attempt = ledger::begin(&paths, &send, "/api/sendSessionChatMessage", &[]).unwrap();
        assert_eq!(check(), json!({"waiting":true,"sent":false}));
        // Simulate a crash after typing. Leave a durable sending row but no live attempt.
        drop(attempt);
        assert!(!ledger::in_flight(&send));
        assert_eq!(check_delivery(&paths, &send, false, false)["waiting"], true);
        assert_eq!(
            check(),
            json!({"waiting":false,"sent":false,"unknown":true})
        );
        ledger::mark_sent(&paths, &send, &json!({"recoveredAfterRestart":true}));
        assert_eq!(check(), json!({"waiting":false,"sent":true}));
    }

    /// A message a restart cut off read as "did not arrive", and so did every message while the
    /// database was locked: its Edit then sent a second copy without a word.
    #[test]
    fn a_check_says_when_nobody_can_tell_whether_the_message_arrived() {
        let none = json!({ "waiting": false, "sent": false });
        let unknown = json!({ "waiting": false, "sent": false, "unknown": true });
        let sent = Some(Some(json!({ "ok": true })));
        assert_eq!(
            check_answer::<()>(false, &Ok(sent)),
            json!({ "waiting": false, "sent": true })
        );
        assert_eq!(check_answer::<()>(false, &Ok(None)), none);
        assert_eq!(check_answer::<()>(false, &Ok(Some(None))), unknown);
        assert_eq!(check_answer(false, &Err("locked")), unknown);
        assert_eq!(
            check_answer::<()>(true, &Ok(None)),
            json!({ "waiting": true, "sent": false })
        );
    }
}
