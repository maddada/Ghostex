//! A server copy can win the race with a pause. Keep the original name and deadline on
//! the waiting message until the server has told us which side won.

use super::{
    cancel_call, copy_name, drop_waiting, pause, shown_id, take_back, ChatContext, ChatRpcMethod,
    ChatState, Copy, Effect, RpcOutcome, CANCEL_RETRY_MS, CHECK_RETRY_MS,
};
use serde_json::json;

const TIMER: &str = "composer.unsendRecall";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum After {
    #[default]
    Countdown,
    TakeBack,
    Pause,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Recall {
    // A retry can overtake a valid reply. All requests for this copy and phase count.
    requests: Vec<u64>,
    asked_ms: i64,
    checking: bool,
    warned: bool,
    after: After,
}

/// A failed cancel is not permission to issue a replacement, restore a draft or queue
/// a second copy. Unsend and Pause can arrive during the same round trip.
pub(super) fn begin(
    state: &mut ChatState,
    context: &ChatContext,
    at: usize,
    after: After,
) -> Vec<Effect> {
    let waiting = &mut state.composer.unsend.waiting[at];
    if let Some(recall) = &mut waiting.recall {
        if after != After::Countdown {
            recall.after = after;
        }
        return Vec::new();
    }
    waiting.recall = Some(Recall {
        after,
        ..Default::default()
    });
    vec![call(state, context, at)]
}

fn call(state: &mut ChatState, context: &ChatContext, at: usize) -> Effect {
    let request_id = state.core.allocate_request_id();
    let waiting = &mut state.composer.unsend.waiting[at];
    let name = copy_name(waiting);
    let recall = waiting.recall.get_or_insert_default();
    recall.requests.push(request_id);
    recall.asked_ms = context.now_millis();
    state
        .core
        .timers
        .arm_once(TIMER, context.now_ms, CANCEL_RETRY_MS);
    if recall.checking {
        Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::HoldSessionChatAnswer,
            params: Box::new(json!({
                "op": "check", "handlesUnknown": true, "holdId": name, "sendRequestId": waiting.id,
            })),
        }
    } else {
        cancel_call(request_id, &name)
    }
}

fn warn(recall: &mut Recall) -> Option<Effect> {
    if std::mem::replace(&mut recall.warned, true) {
        return None;
    }
    Some(Effect::Toast {
        level: "warning".to_string(),
        message:
            "Couldn’t confirm the pause. The message may still send. Ghostex will check again."
                .to_string(),
    })
}

pub(super) fn retry(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if !state.core.timer_fired(TIMER) {
        return Vec::new();
    }
    let mut effects = Vec::new();
    for at in 0..state.composer.unsend.waiting.len() {
        let waiting = &mut state.composer.unsend.waiting[at];
        let Some(recall) = &mut waiting.recall else {
            continue;
        };
        if !recall.requests.is_empty() {
            // A dropped reply can outlast the copy itself. Never wait silently for it.
            let elapsed = context.now_millis() - recall.asked_ms;
            if elapsed >= CANCEL_RETRY_MS as i64 {
                effects.extend(warn(recall));
            }
            let backoff = 1 << (recall.requests.len() - 1).min(4);
            if elapsed < CHECK_RETRY_MS as i64 * backoff {
                state
                    .core
                    .timers
                    .arm_once(TIMER, context.now_ms, CANCEL_RETRY_MS);
                continue;
            }
        }
        effects.push(call(state, context, at));
    }
    effects
}

pub(super) fn settle(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    let at = state.composer.unsend.waiting.iter().position(|waiting| {
        waiting
            .recall
            .as_ref()
            .is_some_and(|r| r.requests.contains(&request_id))
    })?;
    state.core.claim_refusal();
    let waiting = &mut state.composer.unsend.waiting[at];
    let mut recall = waiting.recall.take()?;
    let result = match outcome {
        RpcOutcome::Ok { result } => Some(result),
        RpcOutcome::Err { .. } => None,
    };
    if recall.checking && result.is_some_and(|r| r["unknown"] == true) {
        let mut waiting = state.composer.unsend.waiting.remove(at);
        waiting.copy = Copy::None;
        let effects = drop_waiting(state, &waiting, false);
        let paused = crate::composer::queue_early::paused(state, Some(&waiting.id));
        crate::composer::delivery::keep_uncertain(
            state,
            context,
            super::text_of(&waiting.action),
            waiting.pending_id.is_none(),
            paused,
            crate::composer::delivery::Uncertain::Whole,
        );
        state.core.request_render();
        return Some(effects);
    }
    if recall.checking && result.is_some_and(|r| r["sent"] == true) {
        let mut waiting = state.composer.unsend.waiting.remove(at);
        waiting.copy = Copy::None;
        let mut effects = drop_waiting(state, &waiting, false);
        effects.push(Effect::Toast {
            level: "error".to_string(),
            message: "Too late. The agent already has this message.".to_string(),
        });
        state.core.request_render();
        return Some(effects);
    }
    let expired =
        matches!(waiting.copy, Copy::Kept { until_ms, .. } if until_ms <= context.now_millis());
    // After a disconnect the server may have restarted or forgotten the hold. A
    // successful cancel alone then says nothing about the durable delivery id.
    if !recall.checking
        && result.is_some_and(|r| {
            r["sent"] == true || ((expired || recall.warned) && r["cancelled"] == true)
        })
    {
        recall.requests.clear();
        recall.checking = true;
        waiting.recall = Some(recall);
        return Some(vec![call(state, context, at)]);
    }
    let stopped = result.is_some_and(|r| {
        if recall.checking {
            r["waiting"] == false && r["sent"] == false
        } else {
            r["cancelled"] == true
        }
    });
    if stopped {
        waiting.copy = Copy::Owed;
        waiting.copies_dropped += 1;
        return Some(match recall.after {
            After::Countdown => Vec::new(),
            After::TakeBack => take_back(state, vec![at]),
            After::Pause => {
                let row = shown_id(waiting);
                let id = waiting.id.clone();
                if crate::composer::queue_early::paused(state, Some(&id)) {
                    pause(state, context, &row, true)
                } else {
                    Vec::new()
                }
            }
        });
    }
    recall.requests.retain(|id| *id != request_id);
    let effects = warn(&mut recall).into_iter().collect();
    waiting.recall = Some(recall);
    let delay = if expired {
        CHECK_RETRY_MS
    } else {
        CANCEL_RETRY_MS
    };
    state.core.timers.arm_once(TIMER, context.now_ms, delay);
    Some(effects)
}
