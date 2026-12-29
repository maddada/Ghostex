//! Grok takes a new level only between replies: after the user allowed the request on the card,
//! the switch waits for the reply to end.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::acp::approval::{stored_session_approval_level, AcpApprovalLevel};
use crate::server::AppState;

const LOOK_EVERY: Duration = Duration::from_secs(2);
/// A reply this long keeps its level; the next card offers the switch again.
const GIVE_UP_AFTER: Duration = Duration::from_secs(4 * 60 * 60);

fn waiting() -> &'static Mutex<HashSet<(String, String)>> {
    static WAITING: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    WAITING.get_or_init(Default::default)
}

fn stored_level(state: &AppState, key: &(String, String)) -> Option<AcpApprovalLevel> {
    super::endpoint::read_session(state, &key.0, &key.1)
        .map(|session| stored_session_approval_level(&session).unwrap_or_default())
}

/// Turns on Skip permissions once the running reply ended. Dropped when the chat's level changes
/// meanwhile, since the user then chose another one, and when gxserver restarts.
pub(super) fn raise_after_reply(state: &AppState, project_id: &str, session_id: &str) {
    let key = (project_id.to_string(), session_id.to_string());
    let lock = || waiting().lock().unwrap_or_else(|p| p.into_inner());
    if !lock().insert(key.clone()) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        let asked_at = {
            let (state, key) = (state.clone(), key.clone());
            tokio::task::spawn_blocking(move || stored_level(&state, &key))
                .await
                .ok()
                .flatten()
        };
        while started.elapsed() < GIVE_UP_AFTER {
            tokio::time::sleep(LOOK_EVERY).await;
            let (level, working) = {
                let (state, key) = (state.clone(), key.clone());
                tokio::task::spawn_blocking(move || {
                    let host = crate::acp::channel::channel_state_fresh(&key.0, &key.1);
                    (
                        stored_level(&state, &key),
                        host.and_then(|host| host.get("working").and_then(Value::as_bool)),
                    )
                })
                .await
                .unwrap_or((None, None))
            };
            if level.is_none() || level != asked_at {
                break;
            }
            if working == Some(false) {
                let raised =
                    crate::acp::channel::skip_permissions_from_card(&state, &key.0, &key.1).await;
                super::endpoint::log_raise(
                    &crate::audit::Actor::Ghostex,
                    &key.0,
                    &key.1,
                    raised.as_ref().err().map(|error| error.message.as_str()),
                );
                break;
            }
        }
        lock().remove(&key);
    });
}
