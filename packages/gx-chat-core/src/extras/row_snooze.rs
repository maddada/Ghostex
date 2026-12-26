//! Snooze for the Inbox rows that have none of their own: an approval the agent (or a thread)
//! waits on, a line of work's Done, a blocked line of work and a to-do style status under Finished.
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

use serde_json::{json, Value};

use crate::state::ChatState;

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
                "approval" | "threadWait" | "item" | "blocked"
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
fn id_of(row: &Value) -> String {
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
    super::work_cards::snooze_choices(json!({ "type": "snoozeQuestion", "id": id_of(row) }))
}

/// A suggestion card's Later: away until this time tomorrow, under Snoozed meanwhile.
pub(super) fn later(row: &Value) -> Value {
    json!({
        "label": ghostex_gx_protocol::suggestion_types::LATER,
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
    if !crate::questions::later::has_any_later_until(state) {
        return rows;
    }
    let later = crate::questions::later::later_ids_at(state, now_ms);
    rows.into_iter()
        .filter_map(|mut row| {
            if !takes(&row) {
                return Some(row);
            }
            let id = id_of(&row);
            let back = later
                .contains(&id)
                .then(|| crate::questions::later::later_until(state, &id))
                .flatten()
                .filter(|back| *back > now_ms);
            let Some(back) = back else {
                return Some(row);
            };
            row["snooze"] = Value::Null;
            row["age"] = json!(super::work_cards::back_in(back, now_ms));
            row["unsnooze"] = json!({ "type": "questionForLater", "id": id, "later": false });
            snoozed.push((back, row));
            None
        })
        .collect()
}
