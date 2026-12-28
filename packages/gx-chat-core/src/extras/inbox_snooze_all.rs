//! Snooze all on a section of the Inbox (Pings, Review, and Urgent in the Inbox of every project):
//! every row's own Snooze for the length picked, with one Undo. Each row moves to Snoozed exactly
//! as a single Snooze moves it and comes back with its own Unsnooze.
//!
//! CDXC:Coordinators 2026-12-27 DECISION:
//! User: "please sir snooze has to be a button (just icon button) on the header of the ping and
//! review and the urgent/blocker or whatever we call it / so i can quickly stop having a sidebar
//! filled with ping dots when i dont care", then "i saw it's thre under 3 dots for pings but not
//! there for review". A clock on those three headers, folded or not, shown when the header is pointed at as its other buttons are (`row_asks`), and Snooze all in
//! their ⋯ with the same words. Finished and Suggestions have none. Supersedes the 2026-12-07 rules
//! that Snooze all shows only while Pings is unfolded and keeps no "Snoozed N · Undo", and the
//! 2026-12-10 one that it sits only in the ⋯.
//!
//! CDXC:Coordinators 2026-12-27 WHY:
//! The rows are snoozed at once and Undo wakes them, where Dismiss all waits its Undo out
//! (`inbox_dismiss_all`): the user presses it to have the dots gone now, and a snooze can be taken
//! back. It takes what the section lists at the press, so what arrives later shows as usual.
//! What only the user may allow (`owner_asks`) can't be snoozed, by their 2026-12-26 decision in
//! server/src/owner_asks/mod.rs; it stays and the notice says so.
//! SEE-ALSO: apps/desktop/src/app/gx_store/inbox/snooze_all.rs and the phone's
//! src/inbox/snoozeAll.ts, the same press in the Inbox of every project.

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::{json, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

use super::row_snooze;

/// The button's tooltip and the ⋯ row's words.
pub const LABEL: &str = "Snooze all";

/// The last press while it can be undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnoozeAll {
    pub id: u64,
    pub label: String,
    pub stayed: String,
    pub expires_at_ms: i64,
    /// Each snoozed row's own Unsnooze.
    back: Vec<Value>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// A row and the copies grouped under it.
fn each<'a>(rows: &'a [Value]) -> impl Iterator<Item = &'a Value> {
    rows.iter().flat_map(|row| {
        std::iter::once(row).chain(row["duplicates"].as_array().into_iter().flatten())
    })
}

/// The row's own Snooze, of any length; `None` for one that can't be snoozed. `row` is a row of the
/// dock or an item of the Inbox of every project.
pub fn command_of(row: &Value) -> Option<Value> {
    (row_snooze::choices(row).as_array()?.iter())
        .map(|choice| &choice["command"])
        .find(|command| command.is_object())
        .cloned()
}

/// "3 pings", "1 item": what a section's rows are called.
fn counted(count: usize, section: &str) -> String {
    let one = if section == "pings" { "ping" } else { "item" };
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

/// The menu's first line: what the times under it apply to.
pub fn heading(count: usize, section: &str) -> String {
    match count {
        1 => format!("Snooze {} for", counted(1, section)),
        count => format!("Snooze all {count} for"),
    }
}

/// "3 pings snoozed".
pub fn done_label(count: usize, section: &str) -> String {
    format!("{} snoozed", counted(count, section))
}

/// Why some stayed; empty when none did.
pub fn stayed_label(count: usize) -> String {
    match count {
        0 => String::new(),
        1 => "1 can't be snoozed: only you can allow it.".to_string(),
        count => format!("{count} can't be snoozed: only you can allow them."),
    }
}

/// `{label, heading, choices: [{label, command}]}` for the header's button and its ⋯, `null` when
/// nothing in `rows` can be snoozed.
pub(super) fn action(section: &str, rows: &[Value]) -> Value {
    let count = each(rows).filter(|row| command_of(row).is_some()).count();
    if count == 0 {
        return Value::Null;
    }
    json!({
        "label": LABEL,
        "heading": heading(count, section),
        "choices": super::work_cards::snooze_choices(
            json!({ "type": "inboxPings", "op": "snooze", "section": section }),
        ),
    })
}

/// Snoozes every row of `section` for `length`, the same calls their own Snooze sends.
pub(super) fn press(
    state: &mut ChatState,
    context: &ChatContext,
    section: &str,
    length: SnoozeFor,
    next_request_id: &mut impl FnMut() -> u64,
) -> Vec<Effect> {
    // One refusal for the lot, not one per row.
    if let Err(message) = length.ends_at(context.now_millis()) {
        return vec![super::actions::snooze_refused(message)];
    }
    let dock = super::work_cards::dock(state, context);
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let rows: Vec<Value> = if section == super::inbox_review::REVIEW.0 {
        (list(&dock["statuses"]["rows"]).into_iter())
            .filter(super::inbox_review::is_review)
            .collect()
    } else {
        list(&dock["rows"])
    };
    let mut effects = Vec::new();
    let mut back = Vec::new();
    let mut stayed = 0;
    for row in each(&rows).filter(|row| row["settled"] != true) {
        let Some(command) = command_of(row) else {
            stayed += 1;
            continue;
        };
        let sent = match text(&command, "type") {
            "snoozeWorkAsk" => {
                back.push(json!({
                    "type": "unsnoozeWorkAsk",
                    "key": command["key"],
                    "item": command["item"],
                    "ask": command["ask"],
                }));
                super::actions::snooze_work_ask(
                    state,
                    context,
                    text(&command, "key"),
                    text(&command, "item"),
                    text(&command, "ask"),
                    length,
                    next_request_id(),
                )
                .into_iter()
                .collect()
            }
            "snoozeQuestion" => {
                back.push(json!({
                    "type": "questionForLater",
                    "id": command["id"],
                    "later": false,
                    "wait": command["wait"],
                }));
                row_snooze::snooze(state, &command, length, context.now_millis())
            }
            _ => Vec::new(),
        };
        effects.extend(sent);
    }
    if back.is_empty() {
        return effects;
    }
    state.extras.panels.inbox_snooze_all = Some(SnoozeAll {
        id: next_request_id(),
        label: done_label(back.len(), section),
        stayed: stayed_label(stayed),
        expires_at_ms: context.now_millis() + super::actions::quiet_undo_ms(context),
        back,
    });
    state.core.request_publish();
    effects
}

/// Undo on the press `id`: the Unsnooze of each row it snoozed, for the caller to run.
pub(super) fn undo(state: &mut ChatState, id: Option<u64>) -> Vec<Value> {
    let press = &mut state.extras.panels.inbox_snooze_all;
    if press.as_ref().map(|press| press.id) != id {
        return Vec::new();
    }
    let back = press.take().map(|press| press.back).unwrap_or_default();
    state.core.request_publish();
    back
}

/// The press while it can be undone, as the dock's `undoToast`, with when it ends.
pub(super) fn undo_toast(state: &ChatState, now_ms: i64) -> Option<(i64, Value)> {
    let press = (state.extras.panels.inbox_snooze_all.as_ref())
        .filter(|press| press.expires_at_ms > now_ms)?;
    Some((
        press.expires_at_ms,
        json!({
            "id": press.id,
            "label": press.label,
            "detail": press.stayed,
            "undoLabel": "Undo",
            "remainingMs": press.expires_at_ms - now_ms,
            "command": { "type": "inboxPings", "op": "undoSnooze", "id": press.id },
        }),
    ))
}
