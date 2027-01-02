//! Starts a sleeping Native chat while its next message is still being typed, so the message finds
//! its agent ready.
//!
//! Every client saves the box's text to gxserver while the user types (`/api/setSessionChatDraft`:
//! the first character at once, then after each pause, packages/gx-chat-core/src/composer/
//! draft_sync.rs), so the start happens here once for the desktop, the phone and the web build.
//! A chat started for nothing sleeps again after the usual idle time, counted from the last edit.
//!
//! CDXC:SessionSleep 2026-12-28 DECISION:
//! User, on "Stopping idle chats after 2 minutes. Starting a chat again takes longer here": "let's please do this i dont want this issue". So idle Native chats stop after 2 minutes (server/src/session_native_release.rs), and the wait of the next start is taken away here.
//! SEE-ALSO: server/src/session_chat_send_wake.rs (the wake a sent message does), server/src/server/session_native_release_sweep.rs (reads [`last_edit_ms`]).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde_json::Value;

use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// A chat whose start failed, or that can't be started from here, is tried once in this time, not
/// at every pause in the typing.
const TRY_AGAIN_AFTER_MS: i64 = 60_000;
/// Edits older than this no longer hold a chat (the longest idle time is far below it).
const FORGET_AFTER_MS: i64 = 60 * 60_000;
/// How long a start keeps messages to the chat waiting. A send gives up after 5 seconds.
pub(crate) const HOLD_SENDS: std::time::Duration = std::time::Duration::from_secs(4);

#[derive(Clone, Copy, Default)]
struct Typing {
    last_edit_ms: i64,
    last_try_ms: i64,
    /// New text was saved and [`draft_saved`] hasn't looked at it yet.
    starts: bool,
}

type Key = (String, String);

static TYPING: LazyLock<Mutex<HashMap<Key, Typing>>> = LazyLock::new(Default::default);

fn typing() -> std::sync::MutexGuard<'static, HashMap<Key, Typing>> {
    TYPING.lock().unwrap_or_else(|error| error.into_inner())
}

/// When the user last changed the unsent text of this chat, on any device.
pub(crate) fn last_edit_ms(project_id: &str, session_id: &str) -> Option<i64> {
    typing()
        .get(&(project_id.to_string(), session_id.to_string()))
        .map(|typing| typing.last_edit_ms)
}

/// A save changed the chat's unsent text (session_chat_queue.rs). Text Ghostex itself put there
/// doesn't count, and neither does a box saved again unchanged, which every client does when the
/// user leaves it.
pub(crate) fn text_changed(project_id: &str, session_id: &str, content: &str, client_id: &str) {
    if content.trim().is_empty() || client_id.starts_with("gxserver-") {
        return;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let mut typing = typing();
    typing.retain(|_, seen| now - seen.last_edit_ms < FORGET_AFTER_MS);
    let seen = typing
        .entry((project_id.to_string(), session_id.to_string()))
        .or_default();
    seen.last_edit_ms = now;
    seen.starts = true;
}

/// The user's own client saved the text of the box (`body` is `setSessionChatDraft`'s). Starts the
/// chat's agent when it sleeps and [`text_changed`] just saw new text.
///
/// CDXC:SessionSleep 2026-12-28 WHY:
/// The chat's send lock is held from the check until the daemon runs. A move to another computer or project and a change of agent hold it too while they put the chat to sleep, so a letter typed meanwhile can't start the old agent beside the new one, and a message sent now waits for this start instead of finding half of it. It is let go after [`HOLD_SENDS`], before a send gives up on it.
pub(crate) fn draft_saved(state: &AppState, body: &Value) {
    let text = |name: &str| {
        body.pointer(&format!("/params/{name}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let key = (text("projectId").to_string(), text("sessionId").to_string());
    let now = chrono::Utc::now().timestamp_millis();
    {
        let mut typing = typing();
        let Some(seen) = typing.get_mut(&key) else {
            return;
        };
        if !std::mem::take(&mut seen.starts) || now - seen.last_try_ms < TRY_AGAIN_AFTER_MS {
            return;
        }
    }
    let state = state.clone();
    tokio::spawn(async move {
        let lock = crate::acp::channel::session_switch_lock(&key.0, &key.1);
        let Ok(sends_wait) = lock.try_lock_owned() else {
            return;
        };
        let reader = (state.clone(), key.clone());
        let sleeps =
            tokio::task::spawn_blocking(move || sleeping_native_chat(&reader.0, &reader.1))
                .await
                .unwrap_or(false);
        if !sleeps {
            return;
        }
        if let Some(seen) = typing().get_mut(&key) {
            seen.last_try_ms = now;
        }
        // A start that fails here is not reported: the message, once sent, starts the chat again
        // and shows what is wrong.
        let wake = tokio::spawn(async move {
            crate::session_chat_send_wake::wake_sleeping_session(&state, &key.0, &key.1).await;
        });
        let _ = tokio::time::timeout(HOLD_SENDS, wake).await;
        drop(sends_wait);
    });
}

/// BLOCKING. A Native chat of this computer whose agent was stopped and has a conversation to
/// resume, while memory is not short and nothing else changes the chat.
pub(crate) fn sleeping_native_chat(state: &AppState, key: &(String, String)) -> bool {
    // Its account's sign-in is being checked, and a Claude started now would hold that up (as in
    // session_chat_send/send_http.rs).
    if crate::acp::channel::is_switching(&key.0, &key.1)
        || crate::accounts::long_token::night_cover::checks_chat(&key.0, &key.1)
    {
        return false;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(&key.0, &key.1) else {
        return false;
    };
    crate::acp::session_is_acp(&session)
        && crate::presentation::effective_lifecycle_state(&session) == "sleeping"
        && !["agentbox", "claudeCloud", "cloudBox"].iter().any(|place| {
            session
                .pointer(&format!("/runtimeSettings/{place}"))
                .is_some_and(|value| !value.is_null())
        })
        && session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.trim().is_empty())
        && !crate::memory_guard::read_pressure_level()
            .is_some_and(|level| level >= crate::memory_guard::PressureLevel::Warning)
}
