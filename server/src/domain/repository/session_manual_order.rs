//! Where a session lands in the Project sidebar's Manual session order when its first message is
//! sent.
//!
//! CDXC:Sidebar 2026-12-22 DECISION:
//! User: "let's please make the default for session order and pinned order manual but if i create a new session and send a message in it in a project it should be top of the sessions manual sort ok?". A session goes to the top of its project's Sessions list the moment its first message is sent, however it was made (the + button, a hotkey, a coordinator or another agent, the CLI, the phone, another computer) and however long it sat as a draft; after that nothing but a drag moves it. Done here, in the one write every session update goes through, so every client and every computer gets it.
//!
//! CDXC:Sidebar 2026-12-22 WHY:
//! "At the top" is `sidebarOrder` 0 (the lowest a stored order can be; normalize refuses negatives, and older clients and phones sort 0 first) plus `runtimeSettings.sidebarOrderAt`, the moment it was lifted, published as `sidebarOrderAt`. Rows tied at 0 sort by that moment, newest first, falling back to when they were created (ordering.rs `manual_session_cmp`, the phone's `compareForSidebarOrder`). Renumbering the project instead would change other rows that the caller of an update never publishes. A drag writes 1000, 2000, ... over the whole project, so after one the lifted row keeps the dragged place. Each session is lifted once: the marker stays.

use serde_json::{Map, Value};

use crate::agents::drafts::session_is_draft;

/// The runtime-settings key that records when the session was lifted to the top.
pub(crate) const SIDEBAR_ORDER_AT_KEY: &str = "sidebarOrderAt";

/// Lifts `next` to the top of the Manual order when this update is its first message: a draft
/// promoted, or a session that was never active becoming active. A pinned row, an update that sets
/// the order itself, and a session lifted before are left alone.
pub(super) fn lift_on_first_message(
    current: &Value,
    next: &mut Value,
    params: &Map<String, Value>,
    now_iso: &str,
) {
    if params.contains_key("sidebarOrder") || is_pinned(current) || is_pinned(next) {
        return;
    }
    if runtime_settings(current).is_some_and(|settings| settings.contains_key(SIDEBAR_ORDER_AT_KEY))
    {
        return;
    }
    let was_draft = session_is_draft(current);
    let is_draft = session_is_draft(next);
    let first_message = if was_draft {
        !is_draft
    } else {
        !has_been_active(current) && has_been_active(next)
    };
    if !first_message {
        return;
    }
    let Some(object) = next.as_object_mut() else {
        return;
    };
    // A float, as the REAL column reads back.
    object.insert("sidebarOrder".to_string(), Value::from(0.0_f64));
    let settings = object
        .entry("runtimeSettings")
        .or_insert_with(|| Value::Object(Map::new()));
    if !settings.is_object() {
        *settings = Value::Object(Map::new());
    }
    if let Some(settings) = settings.as_object_mut() {
        settings.insert(
            SIDEBAR_ORDER_AT_KEY.to_string(),
            Value::String(now_iso.to_string()),
        );
    }
}

fn is_pinned(session: &Value) -> bool {
    session.get("isPinned").and_then(Value::as_bool) == Some(true)
}

fn has_been_active(session: &Value) -> bool {
    session
        .get("lastActiveAt")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

fn runtime_settings(session: &Value) -> Option<&Map<String, Value>> {
    session.get("runtimeSettings").and_then(Value::as_object)
}
