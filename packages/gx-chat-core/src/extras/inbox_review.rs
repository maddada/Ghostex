//! The Inbox's Review section: what an agent finished that the user should look at, between Pings
//! and Finished. A Live page, a pull request that is not merged, and anything an agent tagged with
//! what to check go here; news that only wants a Seen stays under Finished (`inbox_statuses`).
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User: "I have to go through a lot of ones that I just click Seen for, and I miss the one ... that
//! need my actual review". On the options pages they picked: Review as its own section (Q2480);
//! Finished's button clears only Finished and says "Mark seen", no number (Q2481); an item leaves
//! Review "when you press its button", so an opened one stays, dimmed, and its button turns from
//! Open into Approve (Q2482, supersedes for Review the 2026-12-06 Q647 rule that opening counts as
//! reading); the closed Inbox bar says how many are left to review (Q2483, supersedes for Review
//! the 2026-12-16 removal of the bar's status count); questions stay in Pings, unchanged (Q2484).
//! Then: "We really need one button to approve all ... It's just two checks", and approving means
//! go ahead (Q2485): the agents are told and merge what was waiting, once the Undo ran out.
//!
//! gxserver says it keeps the section with `needsYou.review` ({opened, clearedPages}); against one
//! that does not, nothing is for review and the Inbox reads as it did before.
//! SEE-ALSO: server/src/session_needs_you/review.rs (why an item is for review, the message),
//! apps/desktop/src/app/native_chat/inbox_statuses.rs and
//! apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx (the rows).

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// The section's id and name (`inbox_statuses::KINDS`).
pub const REVIEW: (&str, &str) = ("review", "Review");

/// What this chat did in Review before gxserver's frame says so: items opened, and items moved to
/// Finished with Nothing to check. Lower-case ids (a page's, or a status's `s3`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewState {
    pub opened: BTreeSet<String>,
    pub cleared: BTreeSet<String>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// gxserver's part of the section, `None` from one that has no Review.
fn kept(state: &ChatState) -> Option<&Value> {
    state
        .session
        .needs_you
        .as_ref()
        .map(|value| &value["review"])
        .filter(|review| review.is_object())
}

/// Whether this chat has a Review section at all.
pub fn available(state: &ChatState) -> bool {
    kept(state).is_some()
}

fn listed(state: &ChatState, key: &str, id: &str) -> bool {
    kept(state)
        .and_then(|review| review[key].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|known| known.eq_ignore_ascii_case(id))
}

fn is_opened(state: &ChatState, id: &str) -> bool {
    state
        .extras
        .panels
        .inbox_review
        .opened
        .contains(&id.to_ascii_lowercase())
        || listed(state, "opened", id)
}

fn is_cleared(state: &ChatState, id: &str) -> bool {
    state
        .extras
        .panels
        .inbox_review
        .cleared
        .contains(&id.to_ascii_lowercase())
}

/// The id a review call names a row by: its page's, or its status's.
fn row_id(row: &Value) -> &str {
    match text(row, "pageId") {
        "" => text(row, "statusId"),
        page => page,
    }
}

/// Whether a row is for review.
pub fn is_review(row: &Value) -> bool {
    row["review"].is_object()
}

/// Whether an opened page still waits in Review, instead of moving to Recent.
pub fn keeps_opened_page(state: &ChatState, id: &str) -> bool {
    available(state)
        && is_opened(state, id)
        && !is_cleared(state, id)
        && !listed(state, "clearedPages", id)
}

/// Approves `rows`: they leave Review at once, with one Undo, and the agent is told to go ahead.
pub fn approve_command(rows: &[&Value]) -> Value {
    let ids = |key: &str| -> Vec<String> {
        rows.iter()
            .map(|row| text(row, key).to_string())
            .filter(|id| !id.is_empty())
            .collect()
    };
    json!({
        "type": "markAllInboxRead",
        "pageIds": ids("pageId"),
        "todoTags": [],
        "statusIds": ids("statusId"),
        "approve": true,
        "undo": true,
    })
}

/// Puts what Review shows on a row that belongs there: `review: {why, pill, icon, what, opened,
/// button: {label, command}, open, onOpen, approve, menu}`. `button` is the row's one button:
/// Open first (`command` is `null` when opening means showing the row's own card), then Approve.
/// `onOpen` goes out along with any opening of the row.
pub fn mark(state: &ChatState, row: &mut Value, note: Option<&Value>) {
    if !available(state) {
        return;
    }
    let id = row_id(row).to_string();
    if id.is_empty() || is_cleared(state, &id) {
        return;
    }
    let (why, what) = match note {
        Some(note) => (text(note, "reviewWhy"), text(note, "review")),
        None if listed(state, "clearedPages", &id) => ("", ""),
        None => ("page", ""),
    };
    let (pill, icon) = match why {
        "" => return,
        "notMerged" => ("Not merged", "git-pull-request"),
        "page" if note.is_none() && has_pictures(state, &id) => ("Pictures", "photo"),
        "page" => ("Page", "file-text"),
        _ => ("To check", "eye"),
    };
    let opened = is_opened(state, &id);
    let open = if note.is_some() {
        row["statusAction"]["command"].clone()
    } else {
        row["open"].clone()
    };
    let on_open = json!({ "type": "inboxReview", "op": "opened", "id": id });
    let approve = json!({ "label": "Approve", "command": approve_command(&[&*row]) });
    row["review"] = json!({
        "why": why,
        "pill": pill,
        "icon": icon,
        "what": what,
        "whatLabel": "What to check",
        "opened": opened,
        "button": if opened { approve.clone() } else { json!({ "label": "Open", "command": open }) },
        "opens": !opened,
        "onOpen": if opened { Value::Null } else { on_open },
        "approve": approve,
        "menu": [
            approve,
            { "label": "Nothing to check", "command": { "type": "inboxReview", "op": "nothingToCheck", "id": id } },
        ],
    });
    // An opened one stays, dimmed, until its button is pressed.
    row["opened"] = json!(opened);
    row["unread"] = json!(!opened);
    // A card whose foot is Seen gets Approve there instead.
    if note.is_some() {
        row["buttons"] = json!([row["review"]["approve"]]);
    }
}

fn has_pictures(state: &ChatState, id: &str) -> bool {
    state
        .session
        .resource_index
        .view()
        .page_by_id_ignore_ascii_case(id)
        .is_some_and(|entry| entry.has_pictures)
}

/// The closed Inbox bar's words: how many wait in Review, opened ones included, or `null`.
pub fn bar(statuses: &[Value]) -> Value {
    let count = statuses.iter().filter(|row| is_review(row)).count();
    if count == 0 {
        return Value::Null;
    }
    json!({
        "count": count,
        "words": "to review",
        "label": format!("{count} to review"),
        "icon": "eye",
    })
}

/// Marks `id` opened here and on gxserver, once. A page's opening is told by the chat's own
/// `pageOpened`, so only its mark is kept here ([`note_page_opened`]).
fn mark_opened(state: &mut ChatState, id: &str, request_id: u64) -> Option<Effect> {
    if !available(state) || id.is_empty() || is_opened(state, id) {
        return None;
    }
    note_page_opened(state, id);
    state
        .extras
        .panels
        .board_change_requests
        .insert(request_id, crate::state::PendingBoardChange::ReviewOpened);
    Some(call(
        state,
        request_id,
        json!({ "op": "opened", "ids": [id] }),
    ))
}

/// The reader opened page `id`: it stays in Review, dimmed, from this frame on.
pub fn note_page_opened(state: &mut ChatState, id: &str) {
    if available(state) {
        state
            .extras
            .panels
            .inbox_review
            .opened
            .insert(id.to_ascii_lowercase());
        state.core.request_publish();
    }
}

/// Recent's Mark as unread: bright again.
pub fn note_unopened(state: &mut ChatState, id: &str) {
    state
        .extras
        .panels
        .inbox_review
        .opened
        .remove(&id.to_ascii_lowercase());
}

fn call(state: &ChatState, request_id: u64, mut params: Value) -> Effect {
    params["projectId"] = json!(state.identity.project_id);
    params["sessionId"] = json!(state.identity.session_id);
    params["item"] = json!("review");
    Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(params),
    }
}

/// Tells gxserver the user approved `ids`; it passes that on once the Undo ran out. Returns the
/// call and the approval's id, which its Undo names.
pub fn approve(
    state: &mut ChatState,
    context: &ChatContext,
    ids: &[String],
    request_id: u64,
) -> (Effect, String) {
    let first = ids.first().map(String::as_str).unwrap_or_default();
    let approval = format!("{}-{request_id}-{first}", context.now_millis());
    state
        .extras
        .panels
        .board_change_requests
        .insert(request_id, crate::state::PendingBoardChange::Approve);
    let effect = call(
        state,
        request_id,
        json!({ "op": "approve", "ids": ids, "approval": approval }),
    );
    (effect, approval)
}

/// The Undo of an approval: the agent is never told of it.
pub fn undo_approve(state: &mut ChatState, approval: &str, request_id: u64) -> Option<Effect> {
    if approval.is_empty() {
        return None;
    }
    state
        .extras
        .panels
        .board_change_requests
        .insert(request_id, crate::state::PendingBoardChange::UndoApprove);
    Some(call(
        state,
        request_id,
        json!({ "op": "undoApprove", "approval": approval }),
    ))
}

/// `inboxReview {op, id}`: `opened` (the row's link or card was opened) or `nothingToCheck` (it
/// moves down to Finished, and the agent hears that it needed no review).
pub fn handle(state: &mut ChatState, params: &Map<String, Value>, request_id: u64) -> Vec<Effect> {
    let field = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let id = field("id");
    if id.is_empty() || !available(state) {
        return Vec::new();
    }
    match field("op").as_str() {
        "opened" => mark_opened(state, &id, request_id).into_iter().collect(),
        "nothingToCheck" => {
            let lower = id.to_ascii_lowercase();
            if !state
                .extras
                .panels
                .inbox_review
                .cleared
                .insert(lower.clone())
            {
                return Vec::new();
            }
            state.extras.panels.board_change_requests.insert(
                request_id,
                crate::state::PendingBoardChange::NothingToCheck { id_lower: lower },
            );
            state.core.request_publish();
            vec![call(
                state,
                request_id,
                json!({ "op": "nothingToCheck", "ids": [id] }),
            )]
        }
        _ => Vec::new(),
    }
}
