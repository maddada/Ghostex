//! Snooze for the Inbox rows that have none of their own: an approval or a secret the agent (or a
//! thread) waits on, a line of work's Done, a blocked line of work and a to-do style status under Finished.
//! Catch up offers it on their cards; a snoozed row waits under Snoozed with its Unsnooze, answers
//! and all, and comes back by itself.
//!
//! It is the forms' and pages' own snooze (`questions/later.rs`: gxserver keeps the id and its end,
//! sends both to every client and wakes the chat at the end), with an id of the row's instead of a
//! page's, so a gxserver of today keeps it too.
//!
//! CDXC:Coordinators 2026-12-23 DECISION:
//! User, on the Catch up page, picked "Snooze everything": finished items and approvals too.
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! The 2026-11-20 review of `dock_approvals` forbids an approval that waits undrawn. A snoozed one
//! is the reader's own press, stays listed under Snoozed with its answers, and its id covers what
//! is being approved: the next approval, or the same thread asking for something else, is a new row
//! that shows at once.
//!
//! CDXC:SessionStatus 2026-12-27 WHY:
//! A row an agent has stopped on (`wait_of`) is also a red dot, which gxserver draws from what the
//! session waits on, not from this list. So its Snooze tells gxserver too (`snoozeWait`,
//! server/src/session_snoozed_waits.rs): the dots go while the agent stays paused and nothing is
//! answered. A gxserver from before it refuses the call quietly and its dot stays, as before.
//! What gxserver then says of a wait (`snoozedWaits`) wins over this chat's own list: the same wait
//! is a row in the thread's chat, its coordinator's and the full Inbox, and may be put off or
//! brought back in any of them.

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::{json, Map, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::ChatState;
use crate::wire::ChatRpcMethod;

const PREFIX: &str = "inbox-row:";

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether `row` is one this snoozes: a row Catch up walks that brings no Snooze of its own.
fn takes(row: &Value) -> bool {
    row["settled"] != true
        && !row["snooze"].is_array()
        && (row["note"] == true
            || matches!(
                text(row, "kind"),
                "approval" | "secret" | "threadWait" | "item" | "blocked"
            ))
}

/// The request an approval's answers name: two asking for the same command are still two.
fn request_of(value: &Value) -> Option<&str> {
    match value {
        Value::Object(fields) => match fields.get("toolUseId").and_then(Value::as_str) {
            Some(id) => Some(id),
            None => fields.values().find_map(request_of),
        },
        Value::Array(items) => items.iter().find_map(request_of),
        _ => None,
    }
}

/// The id a row is put off under: its key and what it asks (FNV-1a), so the same row asking for
/// something else is not covered. A wait's own countdown is left out, or it would never stay put.
pub(super) fn id_of(row: &Value) -> String {
    let approval = text(row, "kind") == "approval" || text(row, "waitKind") == "approval";
    let asks = if approval {
        [
            text(row, "command"),
            text(row, "preview"),
            text(row, "card"),
        ]
    } else {
        [""; 3]
    };
    let request = approval.then(|| request_of(row)).flatten();
    // A suggestion that something joined since is one the user has not put off.
    let raised = Some(text(row, "raisedAt")).filter(|at| !at.is_empty());
    let hash = [text(row, "key"), text(row, "title")]
        .into_iter()
        .chain(asks)
        .chain(request)
        .chain(raised)
        .flat_map(|part| part.bytes().chain(std::iter::once(0)))
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{PREFIX}{hash:016x}")
}

/// The Snooze menu's lengths for `row`, its own first, else this module's; `null` for a row that
/// cannot wait (one already settled).
pub fn choices(row: &Value) -> Value {
    if row["snooze"].is_array() {
        return row["snooze"].clone();
    }
    if !takes(row) {
        return Value::Null;
    }
    let mut command = json!({ "type": "snoozeQuestion", "id": id_of(row) });
    let wait = wait_of(row);
    if wait.is_object() {
        command["wait"] = wait;
    }
    super::work_cards::snooze_choices(command)
}

/// The agent's wait `row` stands for, as gxserver knows it: this chat's own card (`{}`), a secret
/// request or a thread's wait; `null` for a row no agent has stopped on.
fn wait_of(row: &Value) -> Value {
    match text(row, "kind") {
        "approval" => json!({}),
        "secret" => json!({ "secret": row["requestId"] }),
        "threadWait" => json!({
            "thread": {
                "serverId": text(&row["open"], "serverId"),
                "projectId": text(&row["open"], "projectId"),
                "sessionId": text(&row["open"], "sessionId"),
            },
            "card": text(row, "card"),
        }),
        _ => Value::Null,
    }
}

/// What gxserver calls the wait [`wait_of`] gave, in `snoozedWaits`.
fn wait_name(wait: &Value) -> Option<String> {
    wait.as_object()?;
    Some(if let Some(secret) = wait["secret"].as_str() {
        format!("secret:{secret}")
    } else if wait["thread"].is_object() {
        thread_name(
            text(&wait["thread"], "projectId"),
            text(&wait["thread"], "sessionId"),
        )
    } else {
        "card".to_string()
    })
}

fn thread_name(project_id: &str, session_id: &str) -> String {
    format!("thread:{project_id}:{session_id}")
}

/// When gxserver says the wait is back, 0 for one brought back by hand; `None` when it says
/// nothing of it.
fn told(state: &ChatState, name: &str) -> Option<i64> {
    state.session.snoozed_waits.as_ref()?.get(name)?.as_i64()
}

/// When `id` is back while it is put off: by what gxserver says of its `wait`, else by this chat's
/// own list.
fn put_off(state: &ChatState, id: &str, wait: &Value, now_ms: i64) -> Option<i64> {
    match wait_name(wait).and_then(|name| told(state, &name)) {
        Some(back) => Some(back),
        None => crate::questions::later::later_ids_at(state, now_ms)
            .contains(id)
            .then(|| crate::questions::later::later_until(state, id))
            .flatten(),
    }
    .filter(|back| *back > now_ms)
}

/// The rows of `threads` whose wait is snoozed marked so (`snoozed`), which the Workers pill and
/// panel no longer count as waiting on the user; `None` with nothing to mark.
pub(super) fn quiet_threads(state: &ChatState, threads: &Value, now_ms: i64) -> Option<Value> {
    let snoozed = |row: &Value| {
        thread_is_snoozed(
            state,
            text(row, "projectId"),
            text(row, "sessionId"),
            now_ms,
        )
    };
    let rows = threads["threads"].as_array().or(threads.as_array())?;
    if !rows.iter().any(snoozed) {
        return None;
    }
    let mut threads = threads.clone();
    let rows = if threads.is_array() {
        threads.as_array_mut()
    } else {
        threads["threads"].as_array_mut()
    };
    for row in rows.into_iter().flatten() {
        if snoozed(row) {
            row["snoozed"] = json!(true);
            row["dismissed"] = json!(super::relayed_approvals::thread_is_dismissed(
                state,
                text(row, "projectId"),
                text(row, "sessionId"),
            ));
        }
    }
    Some(threads)
}

/// Whether the Work panel's `row` stands for a thread's wait or a blocked line of work that is
/// snoozed. `snoozed` are the Inbox's Snoozed rows.
pub(super) fn board_row_is_quiet(
    state: &ChatState,
    row: &Value,
    snoozed: &[Value],
    now_ms: i64,
) -> bool {
    let thread = &row["waitThread"];
    let reference = text(row, "ref");
    (thread.is_object()
        && thread_is_snoozed(
            state,
            text(thread, "projectId"),
            text(thread, "sessionId"),
            now_ms,
        ))
        || snoozed.iter().any(|line| match text(line, "kind") {
            "threadWait" | "blocked" => {
                text(line, "key") == text(row, "key")
                    || !reference.is_empty()
                        && (text(line, "itemRef") == reference
                            || text(&line["reply"], "item") == reference)
            }
            _ => false,
        })
}

/// Whether all this thread waits on is off the user's list: snoozed, or dismissed here.
pub(super) fn thread_is_snoozed(
    state: &ChatState,
    project_id: &str,
    session_id: &str,
    now_ms: i64,
) -> bool {
    told(state, &thread_name(project_id, session_id)).is_some_and(|back| back > now_ms)
        || super::relayed_approvals::thread_is_dismissed(state, project_id, session_id)
}

/// Snooze for the question card the agent waits on, which is no row of the dock
/// (`inbox_catch_up::items`).
pub(super) fn card_choices(id: &str) -> Value {
    super::work_cards::snooze_choices(
        json!({ "type": "snoozeQuestion", "id": card_id(id), "wait": {} }),
    )
}

/// The question card `id` while it is snoozed: when it comes back and its Unsnooze.
pub(super) fn card_snoozed(state: &ChatState, id: &str, now_ms: i64) -> Option<(i64, Value)> {
    let id = card_id(id);
    let back = put_off(state, &id, &json!({}), now_ms)?;
    Some((
        back,
        json!({ "type": "questionForLater", "id": id, "later": false, "wait": {} }),
    ))
}

fn card_id(id: &str) -> String {
    id_of(&json!({ "key": id }))
}

/// `snoozeQuestion {id, wait?, length}`: puts the row off, and the agent's wait it stands for.
pub(crate) fn snooze(
    state: &mut ChatState,
    command: &Value,
    length: SnoozeFor,
    now_ms: i64,
) -> Vec<Effect> {
    let mut effects =
        crate::questions::later::snooze_at(state, text(command, "id"), length, now_ms);
    if length.ends_at(now_ms).is_ok() {
        effects.extend(tell_wait(state, &command["wait"], Some(length), now_ms));
    }
    effects
}

/// `questionForLater {id, later: false, wait?}`: the row is back, and its dots.
pub(crate) fn unsnooze(state: &mut ChatState, action: &UserAction, now_ms: i64) -> Vec<Effect> {
    let id = action.param("id").and_then(Value::as_str);
    let mut effects = crate::questions::later::set(state, id.unwrap_or_default(), false);
    let wait = action.param("wait").cloned().unwrap_or(Value::Null);
    effects.extend(tell_wait(state, &wait, None, now_ms));
    effects
}

/// Tells gxserver the agent's wait is snoozed for `length`, or no longer (`None`).
fn tell_wait(
    state: &mut ChatState,
    wait: &Value,
    length: Option<SnoozeFor>,
    now_ms: i64,
) -> Option<Effect> {
    let name = wait_name(wait)?;
    if let Some(waits) = state.session.snoozed_waits.as_mut() {
        let back = length.and_then(|length| length.ends_at(now_ms).ok());
        waits[name] = json!(back.unwrap_or(0));
    }
    let mut params = Map::from_iter([
        ("kind".to_string(), json!("snoozeWait")),
        ("later".to_string(), json!(length.is_some())),
        ("projectId".to_string(), json!(state.identity.project_id)),
        ("sessionId".to_string(), json!(state.identity.session_id)),
    ]);
    if let Some(length) = length {
        length.write(&mut params, now_ms);
    }
    if wait["secret"].is_string() {
        params.insert("secret".to_string(), wait["secret"].clone());
    }
    if wait["thread"].is_object() {
        let thread = &wait["thread"];
        params.insert("all".to_string(), json!(true));
        params.insert("projectId".to_string(), thread["projectId"].clone());
        params.insert("sessionId".to_string(), thread["sessionId"].clone());
        // As an answer to the thread's card goes (`relayed_approvals::answer`), but it needs none.
        let card = Some(text(wait, "card")).filter(|card| !card.is_empty());
        params.insert(
            "relayedFrom".to_string(),
            json!({
                "projectId": state.identity.project_id,
                "sessionId": state.identity.session_id,
                "thread": thread,
                "key": card.unwrap_or("wait"),
                "label": "Snooze",
            }),
        );
    }
    let request_id = state.core.allocate_request_id();
    state.extras.panels.snooze_wait_calls.insert(request_id);
    Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(Value::Object(params)),
    })
}

/// The answer to a [`tell_wait`]; whether `request_id` was one. A refusal says nothing: the row's
/// own snooze, sent with it, reports a computer that can't be reached.
pub(super) fn settle(state: &mut ChatState, request_id: u64, refused: bool) -> bool {
    if !state.extras.panels.snooze_wait_calls.remove(&request_id) {
        return false;
    }
    if refused {
        state.core.claim_refusal();
    }
    true
}

/// A suggestion card's Tomorrow: away until this time tomorrow, under Snoozed meanwhile.
pub(super) fn later(row: &Value) -> Value {
    json!({
        "label": ghostex_gx_protocol::suggestion_types::TOMORROW,
        "command": { "type": "snoozeQuestion", "id": id_of(row), "hours": 24 },
    })
}

/// Moves the rows put off here from `rows` to `snoozed` (when each comes back, the row), with
/// their Unsnooze and the time left in the age's place.
pub(super) fn split(
    state: &ChatState,
    rows: Vec<Value>,
    snoozed: &mut Vec<(i64, Value)>,
    now_ms: i64,
) -> Vec<Value> {
    let told_any = (state.session.snoozed_waits.as_ref())
        .and_then(Value::as_object)
        .is_some_and(|waits| !waits.is_empty());
    if !told_any && !crate::questions::later::has_any_later_until(state) {
        return rows;
    }
    rows.into_iter()
        .filter_map(|mut row| {
            if !takes(&row) {
                return Some(row);
            }
            let id = id_of(&row);
            let wait = wait_of(&row);
            let Some(back) = put_off(state, &id, &wait, now_ms) else {
                return Some(row);
            };
            row["snooze"] = Value::Null;
            row["age"] = json!(super::work_cards::back_in(back, now_ms));
            let mut unsnooze = json!({ "type": "questionForLater", "id": id, "later": false });
            if wait.is_object() {
                unsnooze["wait"] = wait;
            }
            row["unsnooze"] = unsnooze;
            snoozed.push((back, row));
            None
        })
        .collect()
}
