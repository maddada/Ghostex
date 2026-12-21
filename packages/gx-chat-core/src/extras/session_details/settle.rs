//! The panel's reads: one when it comes on screen, then a slow poll while it stays there.
//!
//! CDXC:SessionDetails 2026-10-25 DECISION:
//! User (Q8): "make the update really slow and only happen for the currently shown session". A chat reads only while its panel is on screen (`visible`), every `POLL_MS`, and the poll timer is one a hidden chat holds (`session/timers.rs`). gxserver decides when Claude's breakdown is counted again (server/src/session_details/probe.rs); while a count runs the poll comes back sooner so its result shows without waiting a full period.

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::extras::session_details::state::{collapsed_key, read_collapsed};
use crate::extras::session_details::{SESSION_DETAILS_POLL, STOP_BACKGROUND_WORK_TIMEOUT};
use crate::state::{ChatContext, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// How often an open panel reads again.
const POLL_MS: f64 = 10_000.0;
/// How soon it reads again while Claude's breakdown is being counted.
const COUNTING_POLL_MS: f64 = 2_500.0;
/// How long "Stop background work" waits for gxserver's answer. gxserver answers once the commands
/// are gone, a few seconds at most, so no answer by then is a lost one.
pub const STOP_ALL_ANSWER_MS: f64 = 20_000.0;
/// How long the row keeps saying Stopping after gxserver said every command ended, while the
/// agent's own note of it has not taken them off the list yet.
const STOP_ALL_LIST_MS: f64 = 8_000.0;
/// Safety cap on consecutive progressive `afterRevision` follow-ups before falling back to polling.
const MAX_PROGRESSIVE_FOLLOWUPS: u8 = 20;

/// The panel applies to this chat: the extension is on and the chat knows its session's agent.
///
/// CDXC:SessionDetails 2026-10-25 DECISION:
/// User (Q555): every chat agent gets the panel, with Environment, Changes, Context, Skills and Tasks wherever the data exists; it was Claude's alone before. What each agent shows is decided where its data is read (server/src/session_details/agents.rs) and in `document.rs`, which leaves out a section an agent has nothing for (Q557).
pub fn enabled(state: &ChatState) -> bool {
    state.core.session_details_enabled && state.session.agent.is_some()
}

/// The session is Claude's, whose panel has every section, the breakdown and its refresh button.
pub fn claude(state: &ChatState) -> bool {
    state.session.agent.as_deref() == Some("claude")
}

fn read(
    state: &mut ChatState,
    refresh: bool,
    after_revision: Option<u64>,
    request_id: u64,
) -> Effect {
    let details = &mut state.extras.session_details;
    details.request = Some(request_id);
    details.refreshing = refresh;
    let mut params = json!({
        "breakdown": if refresh { "refresh" } else { "auto" },
        "progressive": true,
    });
    if let Some(revision) = after_revision {
        params["afterRevision"] = json!(revision);
    }
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ReadSessionDetails,
        params: Box::new(params),
    }
}

/// The panel came on screen or left it.
pub fn set_visible(
    state: &mut ChatState,
    visible: bool,
    mut next_request_id: impl FnMut() -> u64,
) -> Vec<Effect> {
    let details = &mut state.extras.session_details;
    if details.visible == visible {
        return Vec::new();
    }
    details.visible = visible;
    details.progressive_followups = 0;
    state.core.request_publish();
    if !visible {
        // The Tasks card comes back in its short form the next time the panel is shown.
        state.extras.session_details.tasks_step = 0;
        state.core.timers.cancel(SESSION_DETAILS_POLL);
        return Vec::new();
    }
    if !enabled(state) {
        return Vec::new();
    }
    // The folds are one choice for the whole app, so every opening reads them again: a fold
    // changed in another chat's panel since this one last showed comes back here too.
    let mut effects = vec![Effect::ReadStorage {
        key: collapsed_key(),
    }];
    if state.extras.session_details.request.is_none() {
        effects.push(read(state, false, None, next_request_id()));
    }
    effects
}

/// The refresh button: a read that asks Claude to count its context again.
pub fn refresh(state: &mut ChatState, mut next_request_id: impl FnMut() -> u64) -> Vec<Effect> {
    if !enabled(state) || !claude(state) {
        return Vec::new();
    }
    if state.extras.session_details.request.is_some() {
        state.extras.session_details.refresh_queued = true;
        return Vec::new();
    }
    state.extras.session_details.progressive_followups = 0;
    state.core.request_publish();
    vec![read(state, true, None, next_request_id())]
}

fn counting(data: Option<&Value>) -> bool {
    data.and_then(|data| data.pointer("/context/breakdownRunning")) == Some(&Value::Bool(true))
}

fn has_pending_sections(data: Option<&Value>) -> bool {
    data.and_then(|data| data.get("pendingSections"))
        .and_then(Value::as_array)
        .is_some_and(|sections| !sections.is_empty())
}

/// An answer to one of the panel's requests, or `None` when it was not the panel's.
pub fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
    context: &ChatContext,
    mut next_request_id: impl FnMut() -> u64,
) -> Option<Vec<Effect>> {
    if state.extras.session_details.reload_connectors_request == Some(request_id) {
        state.extras.session_details.reload_connectors_request = None;
        state.core.claim_refusal();
        state.core.request_publish();
        return Some(match outcome {
            // A busy chat shows the connectors card until its reply ends (extras/composer_cards.rs);
            // an idle one restarts at once, which its frames show.
            RpcOutcome::Ok { result } => {
                if result.get("reload").and_then(Value::as_str) == Some("notRunning") {
                    vec![Effect::Toast {
                        level: "info".to_string(),
                        message:
                            "This chat isn't running. It loads its connectors when it starts again."
                                .to_string(),
                    }]
                } else if crate::session::working::is_working(state) {
                    Vec::new()
                } else {
                    vec![Effect::Toast {
                        level: "info".to_string(),
                        message: "Reloading this chat's connectors.".to_string(),
                    }]
                }
            }
            RpcOutcome::Err { message, .. } => vec![Effect::Toast {
                level: "error".to_string(),
                message: crate::session::error_card::failure_toast_message(
                    "Connectors not reloaded",
                    message,
                ),
            }],
        });
    }
    if state.extras.session_details.stop_all_request == Some(request_id) {
        state.extras.session_details.stop_all_request = None;
        state.core.claim_refusal();
        state.core.request_publish();
        return Some(match outcome {
            RpcOutcome::Ok { result } => {
                let count = |name: &str| result.get(name).and_then(Value::as_u64).unwrap_or(0);
                let still_running = count("stillRunningCount");
                // The ones a second press would not end either (gxserver's `cannotStopCount`,
                // server/src/session_details/http.rs); an older gxserver names none.
                let cannot_stop = count("cannotStopCount").min(still_running);
                let mut effects = Vec::new();
                if still_running > 0 || count("stoppedCount") == 0 {
                    // Nothing more is coming: the row is pressable again at once.
                    end_stopping_all(state);
                } else {
                    // Every command ended; the row waits, for a short while, for the list to say so.
                    state.core.timers.arm(
                        STOP_BACKGROUND_WORK_TIMEOUT,
                        context.now_ms,
                        STOP_ALL_LIST_MS,
                    );
                }
                if still_running > cannot_stop {
                    effects.push(Effect::Toast {
                        level: "error".to_string(),
                        message: still_running_message(still_running - cannot_stop),
                    });
                }
                if cannot_stop > 0 {
                    effects.push(Effect::Toast {
                        level: "error".to_string(),
                        message: cannot_stop_message(cannot_stop),
                    });
                }
                if state.extras.session_details.visible
                    && state.extras.session_details.request.is_none()
                    && enabled(state)
                {
                    state.extras.session_details.progressive_followups = 0;
                    effects.push(read(state, false, None, next_request_id()));
                }
                effects
            }
            RpcOutcome::Err { message, .. } => {
                end_stopping_all(state);
                vec![Effect::Toast {
                    level: "error".to_string(),
                    message: crate::session::error_card::failure_toast_message(
                        "Background work not stopped",
                        message,
                    ),
                }]
            }
        });
    }
    if let Some(at) = state
        .extras
        .session_details
        .stops
        .iter()
        .position(|(id, _)| *id == request_id)
    {
        let (_, task) = state.extras.session_details.stops.remove(at);
        state.core.claim_refusal();
        state.core.request_publish();
        return Some(match outcome {
            RpcOutcome::Ok { .. } => Vec::new(),
            RpcOutcome::Err { message, .. } => {
                state
                    .extras
                    .session_details
                    .stopping
                    .retain(|id| *id != task);
                vec![Effect::Toast {
                    level: "error".to_string(),
                    message: crate::session::error_card::failure_toast_message(
                        "Background command not stopped",
                        message,
                    ),
                }]
            }
        });
    }
    if state.extras.session_details.request != Some(request_id) {
        return None;
    }
    state.core.claim_refusal();
    let details = &mut state.extras.session_details;
    details.request = None;
    details.refreshing = false;
    let ok = match outcome {
        RpcOutcome::Ok { result } => {
            details.data = Some(result.clone());
            details.error = None;
            true
        }
        // An older gxserver has no `readSessionDetails` and refuses it without a sentence.
        RpcOutcome::Err { message, .. } if !message.chars().any(char::is_alphabetic) => {
            details.error = Some(
                "Ghostex on this computer is too old for the Session details panel. Update it and try again."
                    .to_string(),
            );
            false
        }
        RpcOutcome::Err { message, .. } => {
            details.error = Some(message.clone());
            false
        }
    };
    state.core.request_publish();
    let mut effects = Vec::new();
    if state.extras.session_details.visible {
        if std::mem::take(&mut state.extras.session_details.refresh_queued) {
            state.extras.session_details.progressive_followups = 0;
            effects.push(read(state, true, None, next_request_id()));
        } else if ok
            && has_pending_sections(state.extras.session_details.data.as_ref())
            && state.extras.session_details.progressive_followups < MAX_PROGRESSIVE_FOLLOWUPS
        {
            let revision = state
                .extras
                .session_details
                .data
                .as_ref()
                .and_then(|data| data.get("revision"))
                .and_then(Value::as_u64);
            state.extras.session_details.progressive_followups += 1;
            effects.push(read(state, false, revision, next_request_id()));
        } else {
            state.extras.session_details.progressive_followups = 0;
            let delay = if counting(state.extras.session_details.data.as_ref())
                || has_pending_sections(state.extras.session_details.data.as_ref())
            {
                COUNTING_POLL_MS
            } else {
                POLL_MS
            };
            state
                .core
                .timers
                .arm(SESSION_DETAILS_POLL, context.now_ms, delay);
        }
    }
    Some(effects)
}

/// The poll timer fired: read again while the panel is still on screen.
pub fn settle_tick(state: &mut ChatState, next_request_id: impl FnOnce() -> u64) -> Vec<Effect> {
    if !state.core.timer_fired(SESSION_DETAILS_POLL)
        || !state.extras.session_details.visible
        || state.extras.session_details.request.is_some()
        || !enabled(state)
    {
        return Vec::new();
    }
    state.extras.session_details.progressive_followups = 0;
    vec![read(state, false, None, next_request_id())]
}

/// The remembered folds arrived.
pub fn settle_collapsed(state: &mut ChatState, value: Option<&str>) {
    state.extras.session_details.collapsed = read_collapsed(value);
    state.core.request_publish();
}

/// What the chat says when gxserver could not end every background command.
fn still_running_message(count: u64) -> String {
    if count == 1 {
        "1 background command is still running. Try Stop background work again.".to_string()
    } else {
        format!("{count} background commands are still running. Try Stop background work again.")
    }
}

/// What the chat says when part of a command runs in a process Ghostex does not stop, where
/// "try again" would send the user to press a button that can do no more.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// Review of GitHub #824. gxserver leaves two kinds of process alone: one named like Ghostex's own programs, and one that left the command's shell (server/src/session_details/background_stop.rs). Both stay after any number of presses, so this sentence sends the user to the agent, which can end them.
fn cannot_stop_message(count: u64) -> String {
    if count == 1 {
        "Part of 1 background command is still running, and Ghostex can't stop it. Ask Claude to stop it.".to_string()
    } else {
        format!("Parts of {count} background commands are still running, and Ghostex can't stop them. Ask Claude to stop them.")
    }
}

/// "Stop background work" is over: the row reads Stop background work again.
fn end_stopping_all(state: &mut ChatState) {
    state.extras.session_details.stopping_all = false;
    state.core.timers.cancel(STOP_BACKGROUND_WORK_TIMEOUT);
}

/// CDXC:SessionDetails 2026-11-29 WHY:
/// Review of GitHub #824: the row said "Stopping background work…" and stayed disabled until the background list emptied, which never came when a command would not end or gxserver's answer was lost. gxserver now answers only once the commands are gone or could not be ended (server/src/session_details/background_stop.rs), so the answer ends the wait when it names one still running, and this timer ends it when no answer comes (`STOP_ALL_ANSWER_MS`) or the stopped commands are slow to leave the list (`STOP_ALL_LIST_MS`).
pub fn settle_stop_all_timeout(state: &mut ChatState) {
    if !state.core.timer_fired(STOP_BACKGROUND_WORK_TIMEOUT) {
        return;
    }
    let details = &mut state.extras.session_details;
    if details.stopping_all {
        // A late answer to the request is dropped with it.
        details.stop_all_request = None;
        details.stopping_all = false;
        state.core.request_publish();
    }
}

/// Background commands asked to stop leave the list once they are no longer running.
pub fn prune_stopping(state: &mut ChatState) {
    // Watches stay on the list after a stop: it ends once nothing it could end is left.
    let has_stoppable = state
        .session
        .terminal_activity
        .as_ref()
        .and_then(|activity| activity.get("background"))
        .and_then(Value::as_object)
        .is_some_and(crate::extras::background_tasks::has_stoppable_work);
    if state.extras.session_details.stopping_all
        && state.extras.session_details.stop_all_request.is_none()
        && !has_stoppable
    {
        end_stopping_all(state);
    }
    if state.extras.session_details.stopping.is_empty() {
        return;
    }
    let running: Vec<String> = state
        .session
        .terminal_activity
        .as_ref()
        .and_then(|activity| activity.pointer("/background/tasks"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|task| task.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let pending: Vec<String> = state
        .extras
        .session_details
        .stops
        .iter()
        .map(|(_, task)| task.clone())
        .collect();
    state
        .extras
        .session_details
        .stopping
        .retain(|id| running.contains(id) || pending.contains(id));
}
