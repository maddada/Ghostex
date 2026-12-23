//! Catch up through every project: the host (the sidebar's Inbox) opens one chat after another and
//! starts its run with `tour: {next}`, what comes after it, `null` on the last. When the run is
//! through, its pause card names the next stop; Go on closes the run and hands back to the host
//! with [`next_stop`], which opens that chat. The last one ends on the usual end card, whose Back
//! leads to the Inbox.
//!
//! CDXC:Inbox 2026-12-23 DECISION:
//! User's pick on the options page: "Project by project", where a short card names the next project
//! before its first item. A second chat of the same project follows by itself once the last answer
//! can no longer be undone, as nothing new needs naming.
//! SEE-ALSO: packages/gx-core/src/inbox_list.rs (`stops`), apps/desktop/src/app/native_inbox/tour.rs,
//! apps/mobile/app/src/inbox/tour.ts (the hosts).

use serde_json::{json, Map, Value};

use crate::effect::Effect;

/// The host action that asks for the next chat.
pub const NEXT_STOP: &str = "inboxCatchUpNext";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tour {
    /// `None` when this is the last chat.
    pub next: Option<NextStop>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NextStop {
    /// The project's name, or the chat's for another chat of this project.
    pub name: String,
    /// "1 ping, 2 finished".
    pub waits: String,
    pub same_project: bool,
}

pub(super) fn of(params: &Map<String, Value>) -> Option<Tour> {
    let tour = params.get("tour")?.as_object()?;
    let next = tour.get("next").and_then(Value::as_object).map(|next| {
        let text = |key: &str| {
            next.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        NextStop {
            name: text("name"),
            waits: text("waits"),
            same_project: next.get("sameProject") == Some(&Value::Bool(true)),
        }
    });
    Some(Tour { next })
}

pub(super) fn go_on() -> Value {
    json!({ "type": "inboxCatchUp", "op": "goOn" })
}

pub(super) fn next_stop() -> Effect {
    Effect::HostAction {
        action: NEXT_STOP.to_string(),
        params: Box::new(json!({})),
    }
}

/// The pause card between two chats: only what is next, since what was done here would read as the
/// next project's. `goAfterMs` is set when it goes on without a press.
pub(super) fn next_card(next: &NextStop, close: Value, undo_left: Option<u64>) -> Value {
    json!({
        "title": format!("Next: {}", next.name),
        "chips": [],
        "line": next.waits,
        "go": { "label": "Go on", "hint": "Go on to the next project", "command": go_on() },
        "stop": { "label": "Stop here", "hint": "Close; the rest stays in your Inbox", "command": close },
        "goAfterMs": next.same_project.then(|| undo_left.unwrap_or(0)),
    })
}
