//! When a subworker's finished turn counts as seen: once the user read the chat that opened it.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use serde_json::Value;

use crate::coordinators::SessionKey;
use crate::session_status::parse_iso_ms;

fn activity_changed_ms(session: &Value) -> Option<i64> {
    session
        .pointer("/runtimeSettings/agentActivity/lastChangedAt")
        .and_then(Value::as_str)
        .and_then(parse_iso_ms)
}

/// Until when everything in the opener's chat counts as seen: when it last became idle and read.
/// `None` while it works or holds something the user has not seen.
///
/// CDXC:SubworkerSessions 2026-12-26 WHY:
/// A finished subworker folds away under its opener, whose row draws the subworker's blue dot, so an opener that was read, slept or restarted with older subworkers unseen kept a blue dot with nothing to click (the user, 2026-12-26: "blue dot is currently stuck on the sidebar"). The watcher (server/src/server/subworker_runtime.rs) therefore marks a finished turn seen once its opener was read after it, which also clears the dots that stuck before the rule. Opening the chat clears them at once (server/src/coordinators/seen_threads.rs).
pub(crate) fn opener_seen_ms(opener: &Value) -> Option<i64> {
    let activity = opener.pointer("/runtimeSettings/agentActivity")?;
    let read = activity.get("activity").and_then(Value::as_str) == Some("idle")
        && activity.get("isAcknowledged").and_then(Value::as_bool) == Some(true)
        && !crate::session_approval::session_has_question(opener);
    read.then(|| activity_changed_ms(opener)).flatten()
}

/// Whether the subworker holds a finished turn, unseen, from before `seen_ms`.
pub(crate) fn finished_before(subworker: &Value, seen_ms: i64) -> bool {
    crate::coordinators::is_finished_unseen(subworker)
        && activity_changed_ms(subworker).is_some_and(|finished| finished < seen_ms)
}

/// Subworkers here whose opener on another computer was read, and when.
fn seen_there() -> &'static Mutex<HashMap<SessionKey, i64>> {
    static SEEN: OnceLock<Mutex<HashMap<SessionKey, i64>>> = OnceLock::new();
    SEEN.get_or_init(Mutex::default)
}

pub(super) fn note_seen_there(key: SessionKey, seen_ms: i64) {
    seen_there()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, seen_ms);
}

/// Hands the notes to the watcher, once.
pub(crate) fn take_seen_there() -> HashMap<SessionKey, i64> {
    std::mem::take(&mut *seen_there().lock().unwrap_or_else(PoisonError::into_inner))
}
