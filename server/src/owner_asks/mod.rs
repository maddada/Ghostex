//! What agents ask gxserver itself for and only the user may allow (a higher daily limit of the
//! cloud boxes, a box without a known price, a project's first box) and the steps Autopilot held for them
//! (autopilot/held.rs): each stands in the Inbox of the
//! chat it belongs to as a blocked line, with its answers, until it is answered or nobody waits for
//! it any more.
//!
//! The request is the approval's (security/approvals.rs). [`sync`] decides whose Inbox shows it and
//! alerts the user once, [`tell`] gives the answer to the agents whose command no longer waits, and
//! this file holds what the chats read.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User, of the "Raise the cloud box limit?" card, which only stood over the app's window: "This
//! card has to be in my inbox for the thread, or the coordinator that owns the worker thread that
//! wants to start this work, or the thread itself. But it has to be a blocker so I can notice it,
//! and it gets a notification on my phone." So it is in the Inbox of the coordinator that owns the
//! thread, or of the chat itself when it has none; it counts as Blocked and can't be snoozed or
//! dismissed; and it alerts like every other blocker. Several threads that wait for the same share
//! one line that names them.
//! Its answers stay the owner's own click (`SecurityState::makes_owner_clicks`): neither the
//! coordinator nor any other agent can give them.
//! SEE-ALSO: packages/gx-chat-core/src/extras/owner_asks.rs (the line),
//! apps/desktop/src/app/owner_security/chat_asks.rs and apps/mobile/app/src/chat/native/cards/
//! (its buttons), server/src/inbox_list/approvals.rs (the Inbox of every project).

mod homes;
mod sync;
mod tell;

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{RwLock, RwLockReadGuard};

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};
use serde_json::{json, Map, Value};

use crate::coordinators::SessionKey;

pub(crate) use homes::{home_chat, Home};
pub(crate) use sync::{ended, sync};
pub(crate) use tell::note_read;

/// A request that waits, and the chats whose Inbox shows it (none for one a terminal asked for,
/// which stays a card). The first one alerted the user.
#[derive(Clone)]
pub(crate) struct OwnerAsk {
    pub(crate) request: ApprovalRequest,
    pub(crate) homes: Vec<Home>,
}

static ASKS: RwLock<Vec<OwnerAsk>> = RwLock::new(Vec::new());
static OWNER_ASKS_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic in-process generation bumped whenever pending owner asks change.
pub(crate) fn generation() -> u64 {
    OWNER_ASKS_GEN.load(Ordering::Acquire)
}

fn asks() -> RwLockReadGuard<'static, Vec<OwnerAsk>> {
    ASKS.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Every one that waits, oldest first.
pub(crate) fn waiting() -> Vec<OwnerAsk> {
    asks().clone()
}

fn replace(next: Vec<OwnerAsk>) -> Vec<OwnerAsk> {
    let mut asks = ASKS
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let previous = std::mem::replace(&mut *asks, next);
    OWNER_ASKS_GEN.fetch_add(1, Ordering::AcqRel);
    previous
}

/// How many stand in the chat's Inbox.
pub(crate) fn count_in(chat: &SessionKey) -> usize {
    asks()
        .iter()
        .filter(|ask| ask.homes.iter().any(|home| home.chat == *chat))
        .count()
}

/// Whether `session` waits for the user's answer to one of these. A command that waits for it shows
/// no output for as long as the user takes, so its quiet is no stall and nobody is nudged for it
/// (coordinators/stall.rs, idle_wait.rs, stale_report.rs).
pub(crate) fn waits_for_user(session: &Value) -> bool {
    let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return false;
    };
    // Its agent went on without a step Autopilot held (autopilot/held.rs).
    asks()
        .iter()
        .filter(|ask| {
            // Nor does it know of an app's message (outside_apps/send.rs).
            !matches!(
                ask.request.action,
                SensitiveAction::AutopilotHeldStep | SensitiveAction::OutsideAppMessage
            )
        })
        .any(|ask| ask.request.is_asked_by(project_id, session_id))
}

/// The same for a thread on another computer, from what that one answers about its chat.
pub(crate) fn waits_in_chat(chat: Option<&Value>) -> bool {
    chat.and_then(|chat| chat["ownerAsks"].as_array())
        .is_some_and(|rows| {
            let held = |row: &Value| {
                let action = &row["request"]["action"];
                action == "autopilotHeldStep" || action == "outsideAppMessage"
            };
            rows.iter().any(|row| !held(row))
        })
}

/// The answers a client draws as buttons; each goes through `/api/approveApprovalRequest` or
/// `/api/denyApprovalRequest` as the owner's own click.
pub(crate) fn answers(request: &ApprovalRequest) -> Vec<Value> {
    let command =
        |approve: bool| json!({ "type": "approvalRequest", "id": request.id, "approve": approve });
    let held = request.action == SensitiveAction::AutopilotHeldStep;
    let mut answers = vec![json!({
        "label": request.approve_label.as_deref().unwrap_or("Approve"),
        "tone": "primary",
        "command": command(true),
    })];
    for choice in &request.choices {
        let mut command = command(true);
        command["choice"] = json!(choice.id);
        answers.push(json!({ "label": choice.label, "command": command }));
    }
    let deny = match request.action {
        SensitiveAction::AutopilotHeldStep => "Leave it out",
        SensitiveAction::OutsideAppMessage => "Don't send",
        _ => "Deny",
    };
    answers.push(json!({ "label": deny, "command": command(false) }));
    // Buttons on its row in the full Inbox (gx-chat-core `with_roles`). Only for a held step: what
    // else the owner allows has a PIN to compare or a price to read on its card first.
    if held {
        for answer in &mut answers {
            answer["role"] = json!(match &answer["command"] {
                command if command["choice"].is_string() => "more",
                command if command["approve"] == true => "allow",
                _ => "deny",
            });
        }
    }
    answers
}

fn rows(project_id: &str, session_id: &str) -> Vec<Value> {
    let asks = asks();
    let here = |home: &&Home| home.chat.0 == project_id && home.chat.1 == session_id;
    asks.iter()
        .filter_map(|ask| Some((ask, ask.homes.iter().find(here)?)))
        .map(|(ask, home)| {
            json!({
                "id": ask.request.id,
                "createdAtMs": ask.request.created_at_ms,
                "title": ask.request.summary,
                "detail": ask.request.detail,
                "threads": home.threads,
                "answers": answers(&ask.request),
                "request": ask.request,
            })
        })
        .collect()
}

/// Adds `ownerAsks` to a chat frame or read. Always there, so an empty list takes the line away on
/// every client. A guest of the chat gets none: only the owner may answer.
pub(crate) fn insert_owner_asks(
    frame: &mut Map<String, Value>,
    project_id: &str,
    session_id: &str,
    owner_view: bool,
) {
    let rows = if owner_view {
        rows(project_id, session_id)
    } else {
        Vec::new()
    };
    frame.insert("ownerAsks".to_string(), Value::Array(rows));
}

/// A live chat frame as a guest of the chat may see it: without them.
pub(crate) fn frame_for_guest(event: crate::events::EventPayload) -> crate::events::EventPayload {
    let filled = event["ownerAsks"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty());
    if !filled {
        return event;
    }
    let mut value = (*event).clone();
    value["ownerAsks"] = json!([]);
    value.into()
}

/// Changes with what [`insert_owner_asks`] gives the chat, so a long-poller hears of it.
pub(crate) fn owner_asks_identity(project_id: &str, session_id: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for ask in asks().iter() {
        for home in &ask.homes {
            if home.chat.0 == project_id && home.chat.1 == session_id {
                (&ask.request.id, &home.threads).hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}
