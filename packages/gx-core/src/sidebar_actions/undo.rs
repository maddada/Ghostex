//! Undo for chat list actions: the reverse of a Pin, Unpin, Park, Unpark, Snooze, Unsnooze or
//! Close, worked out from the row as the list draws it BEFORE the action runs.
//!
//! CDXC:Sidebar 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5428, picked "Build now" again on 3 Dec): "Unpin, park, snooze
//! or archive shows a short Undo, also on Cmd+Z outside text fields." Ghostex has no Archive; Close
//! is the nearest, and its Undo brings the chat back the way Reopen Closed Session does. Which
//! actions get Undo is the options page's Q5882 (user's pick: "pin, park, snooze, close").
//!
//! CDXC:Sidebar 2026-12-03 WHY:
//! The planners that run these actions keep only the NEW value (flags.rs, snooze.rs), so the old
//! one has to be read here, from the drawn row, before the dispatcher hands the action on. The
//! reverse is an ordinary list of sidebar messages that goes back through the same dispatcher,
//! so a remote row's Undo is a call down its machine's tunnel like the action was. The flags are
//! linked on the server (pinning unparks, parking unpins, domain/normalize/session.rs), so the
//! reverse of a park on a pinned row is a pin with its old place, not an unpark. A park or snooze
//! may also have put the chat to sleep; its Undo wakes a chat that was awake.

use serde_json::{json, Value};

use crate::keys::SessionKey;
use crate::sidebar_view::{SessionRow, SidebarView};

use super::resolve::drawn_row;
use super::snooze::iso_string_from_ms;

/// What an Undo puts back for one action on one row.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarUndoStep {
    /// The row the action was on.
    pub sidebar_session_id: String,
    /// The row's title, for the notice ("Parked “Fix the login bug”").
    pub title: String,
    /// The past-tense verb the notice names: Pinned, Unpinned, Parked, Unparked, Snoozed,
    /// Unsnoozed, Closed. `None` for a step that rides along with another (a tag a Park or Snooze
    /// set), which shows no notice of its own.
    pub verb: Option<&'static str>,
    /// The messages that undo it, posted in order through the sidebar's dispatcher.
    pub reverse: Vec<Value>,
    /// A Close: the session to bring back (`/api/restorePreviousSession`).
    pub reopen: Option<SessionKey>,
}

fn message_of(command: &Value) -> &Value {
    match command.get("type").and_then(Value::as_str) {
        Some("command") => command.get("message").unwrap_or(command),
        _ => command,
    }
}

fn awake(row: &SessionRow) -> bool {
    row.lifecycle_state != "sleeping" && row.lifecycle_state != "done"
}

fn pin_back(id: &str, row: &SessionRow) -> Value {
    let mut message = json!({ "type": "setSessionPinned", "sessionId": id, "pinned": true });
    if let Some(order) = row.sidebar_order {
        message["sidebarOrder"] = json!(order);
    }
    message
}

fn wake(id: &str) -> Value {
    json!({ "type": "setSessionSleeping", "sessionId": id, "sleeping": false })
}

/// The Undo of `command`, or `None` when it is not one of the list actions or changes nothing.
pub fn plan_sidebar_undo(
    view: &SidebarView,
    command: &Value,
    now_ms: i64,
) -> Option<SidebarUndoStep> {
    let message = message_of(command);
    let kind = message.get("type").and_then(Value::as_str)?;
    let id = message.get("sessionId").and_then(Value::as_str)?;
    let row = drawn_row(view, id)?;
    let flag = |key: &str| message.get(key).and_then(Value::as_bool);
    let snoozed_until = row
        .timing
        .snoozed_until_ms
        .filter(|wake_ms| *wake_ms > now_ms);
    let step = |verb: Option<&'static str>, reverse: Vec<Value>| SidebarUndoStep {
        sidebar_session_id: id.to_string(),
        title: row.display_title.clone(),
        verb,
        reverse,
        reopen: None,
    };
    match kind {
        "setSessionPinned" => {
            let pinned = flag("pinned")?;
            if row.is_chief || row.is_pinned == pinned {
                return None;
            }
            Some(match pinned {
                true if row.is_parked => step(
                    Some("Pinned"),
                    vec![json!({ "type": "setSessionParked", "sessionId": id, "parked": true })],
                ),
                true => step(
                    Some("Pinned"),
                    vec![json!({ "type": "setSessionPinned", "sessionId": id, "pinned": false })],
                ),
                false => step(Some("Unpinned"), vec![pin_back(id, row)]),
            })
        }
        "setSessionParked" => {
            let parked = flag("parked")?;
            if row.is_parked == parked {
                return None;
            }
            Some(match parked {
                true => {
                    let mut reverse = match row.is_pinned {
                        true => vec![pin_back(id, row)],
                        false => vec![
                            json!({ "type": "setSessionParked", "sessionId": id, "parked": false }),
                        ],
                    };
                    if awake(row) && !row.is_native_chat {
                        reverse.push(wake(id));
                    }
                    step(Some("Parked"), reverse)
                }
                false => step(
                    Some("Unparked"),
                    vec![json!({ "type": "setSessionParked", "sessionId": id, "parked": true })],
                ),
            })
        }
        "snoozeSession" => {
            let mut reverse = match snoozed_until {
                Some(wake_ms) => vec![json!({
                    "type": "snoozeSession",
                    "sessionId": id,
                    "snoozedUntil": iso_string_from_ms(wake_ms),
                })],
                None => vec![json!({ "type": "unsnoozeSession", "sessionId": id })],
            };
            if awake(row) && !row.is_native_chat {
                reverse.push(wake(id));
            }
            Some(step(Some("Snoozed"), reverse))
        }
        "unsnoozeSession" => {
            let wake_ms = snoozed_until?;
            Some(step(
                Some("Unsnoozed"),
                vec![json!({
                    "type": "snoozeSession",
                    "sessionId": id,
                    "snoozedUntil": iso_string_from_ms(wake_ms),
                })],
            ))
        }
        // A tag a Park or Snooze sets on the way (the "Ask for a tag" menus): undone with them.
        "setSessionTag" => {
            let tag = message.get("sessionTag").cloned().unwrap_or(Value::Null);
            let old = row.session_tag.clone().map_or(Value::Null, Value::String);
            if tag == old {
                return None;
            }
            Some(step(
                None,
                vec![json!({ "type": "setSessionTag", "sessionId": id, "sessionTag": old })],
            ))
        }
        "closeSession" => {
            if row.is_draft {
                return None;
            }
            let mut closed = step(Some("Closed"), Vec::new());
            closed.reopen = Some(SessionKey::parse_sidebar_session_id(id)?);
            Some(closed)
        }
        _ => None,
    }
}

/// The notice's words for the steps one gesture made: "Parked “Fix the login bug”" for one row,
/// "Parked 3 chats" for several with one verb, "Changed 3 chats" otherwise.
pub fn sidebar_undo_title(steps: &[SidebarUndoStep]) -> Option<String> {
    let shown: Vec<&SidebarUndoStep> = steps.iter().filter(|step| step.verb.is_some()).collect();
    let first = shown.first()?;
    let mut rows: Vec<&str> = shown
        .iter()
        .map(|step| step.sidebar_session_id.as_str())
        .collect();
    rows.sort_unstable();
    rows.dedup();
    if rows.len() == 1 {
        return Some(format!("{} “{}”", first.verb?, first.title));
    }
    let verb = match shown.iter().all(|step| step.verb == first.verb) {
        true => first.verb?,
        false => "Changed",
    };
    Some(format!("{verb} {} chats", rows.len()))
}
