//! Grok takes a new level only between replies: after the user allowed the request on the card,
//! the switch waits for the reply to end.
//!
//! A pick of the user's own meanwhile, also of the level the chat already has, ends the wait
//! ([`level_was_picked`], called by every change of a level). Each wait has its own number, so the
//! loop of an ended one can neither raise the chat nor remove a newer one.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::Value;

use super::endpoint::{log_raise, raise, Raised};
use crate::acp::approval::{stored_session_approval_level, AcpApprovalLevel};
use crate::server::AppState;

pub(super) const LOOK_EVERY: Duration = Duration::from_secs(2);
/// A reply this long keeps its level; the next card offers the switch again.
pub(super) const GIVE_UP_AFTER: Duration = Duration::from_secs(4 * 60 * 60);

/// One wait: its number, and whether the chat only follows the computer ([`raise`]).
type Waits = HashMap<(String, String), (u64, bool)>;

fn waits() -> MutexGuard<'static, Waits> {
    static WAITS: OnceLock<Mutex<Waits>> = OnceLock::new();
    WAITS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Starts a wait for this chat and gives its number. `None` when one runs already, from another
/// card of the same reply: it raises the chat for both, whatever becomes of this press. A press for
/// the chat itself takes the place of one that only `follows` the computer, which a lowered
/// computer ends.
pub(super) fn begin(project_id: &str, session_id: &str, follows: bool) -> Option<u64> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut waits = waits();
    let key = (project_id.to_string(), session_id.to_string());
    if waits.get(&key).is_some_and(|(_, other)| follows || !other) {
        return None;
    }
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    waits.insert(key, (number, follows));
    Some(number)
}

/// Whether a wait that only follows the computer runs for this chat.
pub(super) fn follower_waits(project_id: &str, session_id: &str) -> bool {
    waits()
        .get(&(project_id.to_string(), session_id.to_string()))
        .is_some_and(|(_, follows)| *follows)
}

pub(super) fn still_waits(project_id: &str, session_id: &str, number: u64) -> bool {
    waits()
        .get(&(project_id.to_string(), session_id.to_string()))
        .is_some_and(|(waiting, _)| *waiting == number)
}

/// Ends this wait, and only this one.
pub(super) fn end(project_id: &str, session_id: &str, number: u64) {
    let key = (project_id.to_string(), session_id.to_string());
    let mut waits = waits();
    if waits
        .get(&key)
        .is_some_and(|(waiting, _)| *waiting == number)
    {
        waits.remove(&key);
    }
}

/// Somebody picked a level for this chat: the switch that waits for its reply is off.
pub(crate) fn level_was_picked(project_id: &str, session_id: &str) {
    waits().remove(&(project_id.to_string(), session_id.to_string()));
}

/// What one look at the chat says about its wait.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Look {
    /// The reply still runs, or its host gave no answer.
    Wait,
    Raise,
    /// The chat is gone, has another level now, or went to Plan, which the raise would end.
    Drop,
}

pub(super) fn look(
    level: Option<AcpApprovalLevel>,
    asked_at: AcpApprovalLevel,
    host: Option<&Value>,
) -> Look {
    if level != Some(asked_at) {
        return Look::Drop;
    }
    let Some(host) = host else {
        return Look::Wait;
    };
    if crate::acp::is_plan(host.get("nativeMode").and_then(Value::as_str)) {
        return Look::Drop;
    }
    match host.get("working").and_then(Value::as_bool) {
        Some(false) => Look::Raise,
        _ => Look::Wait,
    }
}

/// Turns on Skip permissions once the running reply ended. `number` is this wait's ([`begin`]) and
/// `asked_at` the level the chat had when the user pressed; `follows` as in [`raise`]. gxserver restarting ends it too.
pub(super) fn raise_after_reply(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    number: u64,
    asked_at: AcpApprovalLevel,
    follows: bool,
) {
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        while started.elapsed() < GIVE_UP_AFTER {
            tokio::time::sleep(LOOK_EVERY).await;
            if !still_waits(&project_id, &session_id, number) {
                return;
            }
            let seen = {
                let (state, project_id, session_id) =
                    (state.clone(), project_id.clone(), session_id.clone());
                tokio::task::spawn_blocking(move || {
                    let host = crate::acp::channel::channel_state_fresh(&project_id, &session_id);
                    let level = super::endpoint::read_session(&state, &project_id, &session_id)
                        .map(|session| stored_session_approval_level(&session).unwrap_or_default());
                    look(level, asked_at, host.as_ref())
                })
                .await
                .unwrap_or(Look::Wait)
            };
            match seen {
                Look::Wait => continue,
                Look::Drop => break,
                Look::Raise => {}
            }
            let raised = raise(&state, &project_id, &session_id, follows, || async {
                still_waits(&project_id, &session_id, number)
                    && (!follows
                        || super::everywhere::follows_skipping(&state, &project_id, &session_id)
                            .await)
            })
            .await;
            match raised {
                // The next reply had already begun, from a queued message.
                Raised::Failed(why) if why.contains(crate::acp::GROK_WAIT_FOR_TURN) => continue,
                // Another pick, or the computer or the project was lowered while the reply ran.
                Raised::NotWanted => {}
                Raised::Now | Raised::Saved => {
                    log_raise(
                        &crate::audit::Actor::Ghostex,
                        &project_id,
                        &session_id,
                        None,
                    );
                }
                Raised::Failed(why) => {
                    log_raise(
                        &crate::audit::Actor::Ghostex,
                        &project_id,
                        &session_id,
                        Some(&why),
                    );
                }
            }
            break;
        }
        end(&project_id, &session_id, number);
    });
}
