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

#[derive(Clone, Copy, Default)]
struct Typing {
    last_edit_ms: i64,
    last_try_ms: i64,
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

/// The user's own client saved the text of the box (`body` is `setSessionChatDraft`'s). Starts the
/// chat's agent when it sleeps; nothing for text Ghostex itself put there, or a box just emptied.
pub(crate) fn draft_saved(state: &AppState, body: &Value) {
    let text = |name: &str| {
        body.pointer(&format!("/params/{name}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    if text("content").trim().is_empty() || text("clientId").starts_with("gxserver-") {
        return;
    }
    let key = (text("projectId").to_string(), text("sessionId").to_string());
    let now = chrono::Utc::now().timestamp_millis();
    {
        let mut typing = typing();
        typing.retain(|_, seen| now - seen.last_edit_ms < FORGET_AFTER_MS);
        let seen = typing.entry(key.clone()).or_default();
        seen.last_edit_ms = now;
        if now - seen.last_try_ms < TRY_AGAIN_AFTER_MS {
            return;
        }
    }
    let state = state.clone();
    tokio::spawn(async move {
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
        let _ = crate::session_chat_send_wake::wake_session(&state, &key.0, &key.1).await;
    });
}

/// BLOCKING. A Native chat of this computer whose agent was stopped and has a conversation to
/// resume, while memory is not short.
fn sleeping_native_chat(state: &AppState, key: &Key) -> bool {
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
