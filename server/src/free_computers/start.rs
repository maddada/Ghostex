//! The check every agent's start passes, on the computer the work would run on: the user's rule
//! for it, whether they are using it, and the memory and storage that stay free.

use std::sync::Arc;

use serde_json::Value;

use super::presence::now_ms;
use super::rules::{refusal, Claim, Rule, Seen};
use crate::security::Principal;
use crate::server::AppState;

/// What a start says about itself: `{ light, releaseInstall }`. A client from before this has
/// none.
pub const START_CHECK_PARAM: &str = "startCheck";

/// The error code of a refused start.
pub(crate) const NOT_FREE_CODE: &str = "computerNotFree";

/// Writes which computer's agent asks for a new session, and drops the mark from anyone else, so
/// a caller can't pass its work off as the user's own. Nor may an agent say the user has written to
/// the session, which would keep it from ever being slowed (`slow.rs`).
pub(crate) fn mark_started_from(caller: &Principal, path: &str, body: &mut Value) {
    let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) else {
        return;
    };
    let key = super::STARTED_FROM_COMPUTER_KEY;
    params.remove(key);
    if let Some(settings) = params
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        settings.remove(key);
        if matches!(caller, Principal::Peer { .. } | Principal::Session { .. }) {
            settings.remove(crate::session_chat_send::sender_mark::LAST_USER_MESSAGE_AT_KEY);
        }
    }
    let Principal::Peer { server_id, .. } = caller else {
        return;
    };
    // The worktree create takes its settings as params of their own (worktree_ops/sessions.rs).
    if path == "/api/createWorktreeSession" {
        params.insert(key.to_string(), Value::String(server_id.clone()));
        return;
    }
    if let Some(settings) = params
        .entry("runtimeSettings")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
    {
        settings.insert(key.to_string(), Value::String(server_id.clone()));
    }
}

pub(crate) fn claim(params: &Value) -> Claim {
    let flag = |key: &str| {
        params
            .pointer(&format!("/{START_CHECK_PARAM}/{key}"))
            .and_then(Value::as_bool)
            == Some(true)
    };
    Claim {
        light: flag("light"),
        release_install: flag("releaseInstall"),
    }
}

/// This computer as a start sees it.
pub(super) fn own_seen() -> Seen {
    match super::own_now() {
        Some(own) if now_ms() - own.read_at < super::peers::OLD_AFTER_MS => Seen::Reading {
            state: own.using,
            since: own.since,
            memory_free: own.readings.memory_free,
            storage_free: own.readings.storage_free,
        },
        _ => Seen::Silent,
    }
}

/// Why the create `body` asks for may not start here, or `None`.
///
/// Only agents are checked: another computer's (`Peer`), a session's own token, and a
/// coordinator's thread whoever's token carries it. What the user starts in the app, on the phone
/// or in their own terminal always starts, and so does a GBot's chat, whose computer the user
/// picked in its settings.
///
/// CDXC:FreeComputers 2026-12-23 WHY:
/// The computer being started on decides, not only the coordinator's: its reading is seconds old, and an agent that calls it directly (`agents create --computer`) passes the same check. A computer on an older Ghostex sends no `startCheck`, so it can't say a start is light and never saw this rule's words; it is held only to a rule the user chose, so its starts keep working as before.
pub(crate) fn check_create(state: &AppState, caller: &Principal, body: &Value) -> Option<String> {
    let params = body.get("params").unwrap_or(body);
    let host = match caller {
        Principal::Peer { .. } => false,
        Principal::Session { .. } => true,
        _ if params
            .get(crate::agents::codex_lean::COORDINATOR_THREAD_KEY)
            .and_then(Value::as_bool)
            == Some(true) =>
        {
            true
        }
        _ => return None,
    };
    if params.pointer("/runtimeSettings/gbotHome").is_some() {
        return None;
    }
    let own_id = state.metadata.server_id.as_str();
    let name = crate::connected_computers::this_computer_name();
    let rules = super::saved_rules(state);
    let said = params.get(START_CHECK_PARAM).is_some();
    if !host && !said && rules.chosen(own_id, &name).is_none() {
        return None;
    }
    // Nothing to ask the computer about: the usual case, a user's own computer.
    if host && rules.rule(own_id, &name, true) == Rule::Always && rules.keep_free(true) == (0, 0) {
        return None;
    }
    refusal(&rules, own_id, &name, host, &own_seen(), claim(params))
}

/// The user's rule for a computer a coordinator names, checked on the computer the coordinator
/// runs on with what the other one last said (`peers.rs`); that one checks again itself.
pub(crate) fn refusal_for(
    state: &AppState,
    server_id: &str,
    name: &str,
    claim: Claim,
) -> Option<String> {
    let host = server_id == state.metadata.server_id;
    let seen = if host {
        own_seen()
    } else {
        super::peers::last_seen(server_id)
    };
    refusal(
        &super::saved_rules(state),
        server_id,
        name,
        host,
        &seen,
        claim,
    )
}

/// Why the relay does not pass an agent's create on to another computer. Asked before it leaves,
/// so a computer on an older Ghostex, which has no check of its own, still keeps the user's rule.
pub(crate) async fn relay_refusal(
    state: &Arc<AppState>,
    caller: &Principal,
    server_id: &str,
    name: &str,
    endpoint: &str,
    body: &[u8],
) -> Option<String> {
    if !crate::coordinators::SESSION_CREATE_ENDPOINTS.contains(&endpoint)
        || matches!(caller, Principal::Owner { .. } | Principal::Device { .. })
    {
        return None;
    }
    let body: Value = serde_json::from_slice(body).ok()?;
    let params = body.get("params").unwrap_or(&body);
    if params.pointer("/runtimeSettings/gbotHome").is_some() {
        return None;
    }
    let claim = claim(params);
    super::peers::ask_if_old(state, server_id).await;
    let (state, server_id, name) = (state.clone(), server_id.to_string(), name.to_string());
    tokio::task::spawn_blocking(move || refusal_for(&state, &server_id, &name, claim))
        .await
        .ok()
        .flatten()
}
