//! Sleeping chats that messages already waiting in them don't wake for a while.
//!
//! CDXC:Downgrade 2026-12-30 WHY: going back to an older Ghostex puts running Native chats to sleep, because the older version can't take over their agents (`sleep_running_native_chats_best_effort` in apps/desktop/src/go_back/downgrade.rs). A message waiting in such a chat woke it again within a second (CDXC:SessionChat 2026-10-29 in session_chat_send_wake.rs), under the version about to go. So that sleep asks for a hold. It is in memory only and ends by itself: the older version wakes the chat and sends the message, and so does this one when the downgrade comes to nothing. Pausing the messages instead would have left them paused in both.
//! Whoever wakes the chat (writing in it, Send now, Retry) ends the hold, also when that wake fails: its message is then tried again as usual.

use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// `/api/sleepSession`'s field.
const PARAM: &str = "holdQueueSeconds";
const LONGEST_SECONDS: u64 = 600;

type Holds = HashMap<(String, String), Instant>;

fn holds() -> &'static Mutex<Holds> {
    static HOLDS: OnceLock<Mutex<Holds>> = OnceLock::new();
    HOLDS.get_or_init(Default::default)
}

/// Takes the hold a sleep asks for. Call before the chat sleeps, so that no tick comes between.
pub(crate) fn note_sleep(params: &Map<String, Value>, project_id: &str, session_id: &str) {
    let seconds = params.get(PARAM).and_then(Value::as_u64).unwrap_or(0);
    let key = (project_id.to_string(), session_id.to_string());
    let now = Instant::now();
    let mut holds = holds().lock().unwrap_or_else(|held| held.into_inner());
    holds.retain(|_, until| *until > now);
    // Any other sleep ends an earlier hold.
    match seconds {
        0 => holds.remove(&key),
        _ => holds.insert(key, now + Duration::from_secs(seconds.min(LONGEST_SECONDS))),
    };
}

/// The chat is being woken.
pub(crate) fn end(project_id: &str, session_id: &str) {
    let mut holds = holds().lock().unwrap_or_else(|held| held.into_inner());
    holds.remove(&(project_id.to_string(), session_id.to_string()));
}

/// Whether any chat is held: a downgrade is under way, and nothing starts an agent by itself.
pub(crate) fn any() -> bool {
    let holds = holds().lock().unwrap_or_else(|held| held.into_inner());
    holds.values().any(|until| *until > Instant::now())
}

pub(crate) fn held(project_id: &str, session_id: &str) -> bool {
    let holds = holds().lock().unwrap_or_else(|held| held.into_inner());
    holds
        .get(&(project_id.to_string(), session_id.to_string()))
        .is_some_and(|until| *until > Instant::now())
}
