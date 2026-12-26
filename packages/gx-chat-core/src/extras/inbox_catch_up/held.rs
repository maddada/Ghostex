//! Undo on Catch up's answers: an answer, Allow, Reply, Snooze or Dismiss given in the run waits
//! [`UNDO_MS`] before it goes out, and Undo drops it.
//!
//! CDXC:Coordinators 2026-12-23 DECISION:
//! User, on the Catch up page, picked "Undo answers": the answer waits a few seconds before it goes
//! out. The run moves on at once. The next answer, closing Catch up or the wait running out sends
//! it, through the same command and with the same refusals as from the Inbox; a refused one comes
//! back into the run.
//!
//! CDXC:Coordinators 2026-12-23 WHY:
//! A wait kept only here would lose the answer when the app closes inside it, so gxserver holds a
//! copy of the call for a little longer than the wait (`holdSessionChatAnswer`,
//! server/src/server/held_answers.rs) and sends it if this chat never does, with the message that
//! follows a board answer once it is recorded (`then`). The call itself is
//! found by running the command on a copy of the state, so every kind of answer is held the same
//! way. The real call names the hold (`heldAs`), which drops the copy, and goes out under the
//! copy's own `sendRequestId`: when the connection was gone for a while and the copy went out
//! first, gxserver's send ledger answers the call and its retries (`questions/unreachable_retry.rs`)
//! with the copy's result.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! A gxserver without the hold (14.1.0 and older) answers `notFound`; any other refusal comes from one that has it, and the wait goes on. The phone's clock stops in the
//! background, so an answer waiting only here is not sent when the app is closed inside the wait.
//! There the answer goes out at once, without Undo, as it did before Undo came.

use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

use super::super::coordinator_board;
use super::steps::{self, Step};
use super::Took;

/// How long an answer can be taken back.
pub const UNDO_MS: i64 = 5_000;
/// How much longer gxserver keeps its copy, for a slow link.
const COPY_GRACE_MS: i64 = 4_000;
/// An ask takes an answer only this long after it was shown, as an approval's row in the Inbox does.
pub(super) const SHOWN_GUARD_MS: i64 = 400;
const TIMER: &str = "extras.catchUpHeld";
/// An Undo gxserver did not answer goes again this often, for as long as its copy could go out.
const CANCEL_TIMER: &str = "extras.catchUpUndo";
const CANCEL_RETRY_MS: i64 = 1_000;

/// The answer waiting out its Undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The run's id of the item it answers: an ask's row key or a status's id.
    pub item: String,
    /// The command, as JSON: `UserAction` compares and clones cheaply that way.
    command: String,
    /// The holds gxserver keeps for it, one per call the command makes.
    holds: Vec<Hold>,
    /// The calls that asked for them.
    requests: Vec<u64>,
    /// Its page is marked read once the words went out (a Reply on a finished page).
    read_after: Option<String>,
    until_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Hold {
    id: String,
    /// The `sendRequestId` its copy goes out under, when the call has one.
    send_request_id: Option<String>,
    /// The same for the message that follows a board answer's record.
    message_id: Option<String>,
}

/// A copy being dropped: gxserver would still send it if the call that says so got lost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cancel {
    hold: String,
    /// The call out now; `None` while it waits to go again.
    request: Option<u64>,
    /// When the copy goes out unless it was dropped.
    until_ms: i64,
    /// The reader's Undo, not an answer that was no longer needed.
    undo: bool,
}

impl super::CatchUpState {
    /// The answer that went out as `went_as` goes on as `request_id`: a retry, or the message that
    /// follows a board answer's record.
    pub(crate) fn follow(&mut self, went_as: u64, request_id: u64) {
        for sent in &mut self.sent {
            for request in &mut sent.requests {
                if *request == went_as {
                    *request = request_id;
                }
            }
        }
    }
}

/// An answer that went out and is not settled yet, so a refusal brings its item back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    item: String,
    requests: Vec<u64>,
    /// Its family sends it again by itself while gxserver does not answer.
    retried: bool,
    read_after: Option<String>,
}

fn is_answer_call(method: &ChatRpcMethod) -> bool {
    matches!(
        method,
        ChatRpcMethod::AnswerSessionChatPrompt
            | ChatRpcMethod::CoordinatorBoard
            | ChatRpcMethod::SendSessionChatMessage
            | ChatRpcMethod::QueueSessionChatPrompt
            | ChatRpcMethod::UpdateSessionChatQueuedPrompt
            | ChatRpcMethod::WithdrawVisualPage
    )
}

/// The words the Undo line starts with: what was pressed or written.
fn said(state: &ChatState, action: &UserAction, how: &str) -> String {
    let field = |name: &str| {
        action
            .param(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|words| !words.is_empty())
    };
    match how {
        "snoozed" => "Snoozed".to_string(),
        "dismissed" => "Dismissed".to_string(),
        _ => match action.kind {
            ActionKind::InboxStatuses if field("answer") == Some("do") => {
                crate::extras::suggestion_queue::said(state).to_string()
            }
            ActionKind::QuestionsReply
            | ActionKind::InlineAnswerText
            | ActionKind::InboxStatuses => "Replied".to_string(),
            ActionKind::CoordinatorBoardAnswer
                if action.param("op").and_then(Value::as_str) == Some("reply") =>
            {
                "Replied".to_string()
            }
            _ => field("undoLabel")
                .or_else(|| field("label"))
                .map(|label| format!("Sent: {label}"))
                .unwrap_or_else(|| "Answered".to_string()),
        },
    }
}

/// Puts `action`, the answer to `item`, behind its Undo and moves the run on. `None` when there is
/// nothing to hold (it opens something, or it was refused at once): the caller runs it as usual.
pub(super) fn hold(
    state: &mut ChatState,
    context: &ChatContext,
    item: &str,
    title: &str,
    how: &str,
    action: &UserAction,
    read_after: Option<String>,
) -> Option<Vec<Effect>> {
    // What went before goes out first, so answers reach the agent in the order they were given.
    let mut effects = flush(state, context);
    let mut probe = state.clone();
    let calls: Vec<(ChatRpcMethod, Value, Option<Value>)> = run_now(&mut probe, action, context)
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::SendRpc {
                request_id,
                method,
                params,
            } if is_answer_call(&method) => {
                let then = coordinator_board::message_after(&probe, request_id);
                Some((method, *params, then))
            }
            _ => None,
        })
        .collect();
    if calls.is_empty() {
        if effects.is_empty() {
            return None;
        }
        effects.extend(run_now(state, action, context));
        return Some(effects);
    }
    let now = context.now_millis();
    let mut holds = Vec::new();
    let mut requests = Vec::new();
    for (index, (method, body, then)) in calls.into_iter().enumerate() {
        let name = |call: &Value| call["sendRequestId"].as_str().map(str::to_string);
        let send_request_id = name(&body);
        let message_id = then.as_ref().and_then(name);
        let id = format!("catch-up-{:032x}-{now}-{index}", context.random_ids[0]);
        let request_id = state.core.allocate_request_id();
        state
            .extras
            .panels
            .inbox_catch_up
            .hold_requests
            .push(request_id);
        requests.push(request_id);
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::HoldSessionChatAnswer,
            params: Box::new(json!({
                "op": "hold",
                "holdId": id,
                "item": item,
                "forMs": UNDO_MS + COPY_GRACE_MS,
                "method": method.as_str(),
                "body": body,
                "then": then,
            })),
        });
        holds.push(Hold {
            id,
            send_request_id,
            message_id,
        });
    }
    let run = &mut state.extras.panels.inbox_catch_up;
    if !run.settled.iter().any(|(settled, _)| settled == item) {
        run.settled.push((item.to_string(), how.to_string()));
    }
    run.stand_at(item);
    run.held = Some(Held {
        item: item.to_string(),
        command: serde_json::to_string(action).unwrap_or_default(),
        holds,
        requests,
        read_after,
        until_ms: now + UNDO_MS,
    });
    let words = said(state, action, how);
    let mut step = Step::new(Took::Held, vec![item.to_string()], &words, title);
    step.until_ms = Some(now + UNDO_MS);
    steps::note(state, context, step.from(Some(item.to_string())));
    state.core.timers.arm(TIMER, context.now_ms, UNDO_MS as f64);
    state.core.request_publish();
    Some(effects)
}

/// Runs `action` the way it runs from the Inbox, past [`super::intercept`].
pub(crate) fn run_now(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    state.extras.panels.inbox_catch_up.sending = true;
    let effects = crate::dispatch::actions::dispatch(state, action, context);
    state.extras.panels.inbox_catch_up.sending = false;
    effects
}

/// Sends the waiting answer now.
pub(crate) fn flush(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let Some(held) = state.extras.panels.inbox_catch_up.held.take() else {
        return Vec::new();
    };
    state.core.timers.cancel(TIMER);
    steps::went_out(state);
    state.core.request_publish();
    let Ok(action) = serde_json::from_str::<UserAction>(&held.command) else {
        return Vec::new();
    };
    let mut effects = run_now(state, &action, context);
    let mut holds = held.holds.into_iter();
    let mut requests = Vec::new();
    let mut retried = false;
    for effect in &mut effects {
        let Effect::SendRpc {
            request_id,
            method,
            params,
        } = effect
        else {
            continue;
        };
        if is_answer_call(method) {
            requests.push(*request_id);
            if let Some(hold) = holds.next() {
                params["heldAs"] = json!(hold.id);
                if let Some(id) = hold.send_request_id {
                    params["sendRequestId"] = json!(id);
                }
                coordinator_board::take_over_copy(state, *request_id, params, hold.message_id);
            }
            retried |= keep_for_retry(state, *request_id, params);
        }
    }
    // Answered meanwhile somewhere else, or no longer there: nothing went out, so neither may the
    // copy.
    for hold in holds {
        effects.push(cancel(state, hold.id, held.until_ms, false));
    }
    if !requests.is_empty() {
        state.extras.panels.inbox_catch_up.sent.push(Sent {
            item: held.item,
            requests,
            retried,
            read_after: held.read_after,
        });
    }
    effects
}

/// The families that repeat a call gxserver never answered repeat it as it went out here. Answers
/// whether `request_id` is one of theirs.
fn keep_for_retry(state: &mut ChatState, request_id: u64, params: &Value) -> bool {
    let questions = &mut state.questions;
    let form = questions
        .forms
        .values_mut()
        .filter_map(|entry| entry.send.as_mut())
        .find(|send| send.request_id == request_id)
        .map(|send| &mut send.params);
    let card = questions
        .answer_request
        .as_mut()
        .filter(|request| request.request_id == request_id)
        .map(|request| &mut request.params);
    let Some(kept) = form.or(card) else {
        return false;
    };
    *kept = params.clone();
    true
}

/// Undo on the waiting answer: it never goes out, and its item is the run's again.
pub(super) fn undo(state: &mut ChatState) -> Vec<Effect> {
    let Some(held) = state.extras.panels.inbox_catch_up.held.take() else {
        return Vec::new();
    };
    state.core.timers.cancel(TIMER);
    let run = &mut state.extras.panels.inbox_catch_up;
    run.settled.retain(|(settled, _)| *settled != held.item);
    held.holds
        .into_iter()
        .map(|hold| cancel(state, hold.id, held.until_ms, true))
        .collect()
}

fn cancel(state: &mut ChatState, hold: String, until_ms: i64, undo: bool) -> Effect {
    let request_id = state.core.allocate_request_id();
    let effect = cancel_call(request_id, &hold);
    state.extras.panels.inbox_catch_up.cancels.push(Cancel {
        hold,
        request: Some(request_id),
        until_ms: until_ms + COPY_GRACE_MS,
        undo,
    });
    effect
}

fn cancel_call(request_id: u64, hold: &str) -> Effect {
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::HoldSessionChatAnswer,
        params: Box::new(json!({ "op": "cancel", "holdId": hold })),
    }
}

/// The clocks above: the wait ran out, and an Undo that got no answer goes again.
pub(crate) fn tick(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    steps::tick(state);
    let mut effects = if state.core.timer_fired(TIMER) {
        flush(state, context)
    } else {
        Vec::new()
    };
    if state.core.timer_fired(CANCEL_TIMER) {
        for at in 0..state.extras.panels.inbox_catch_up.cancels.len() {
            if state.extras.panels.inbox_catch_up.cancels[at]
                .request
                .is_none()
            {
                let request_id = state.core.allocate_request_id();
                let cancel = &mut state.extras.panels.inbox_catch_up.cancels[at];
                cancel.request = Some(request_id);
                effects.push(cancel_call(request_id, &cancel.hold));
            }
        }
    }
    effects
}

/// gxserver's answer to a copy being dropped. Undo already put the item back, so the reader hears
/// about it only when the answer went out anyway, or may have.
fn settle_cancel(
    state: &mut ChatState,
    at: usize,
    outcome: &RpcOutcome,
    context: &ChatContext,
) -> Vec<Effect> {
    state.core.claim_refusal();
    let cancel = &mut state.extras.panels.inbox_catch_up.cancels[at];
    let lost = matches!(outcome, RpcOutcome::Err { code, .. } if unanswered(code.as_deref()));
    if lost && context.now_millis() < cancel.until_ms {
        cancel.request = None;
        state
            .core
            .timers
            .arm_once(CANCEL_TIMER, context.now_ms, CANCEL_RETRY_MS as f64);
        return Vec::new();
    }
    let cancel = state.extras.panels.inbox_catch_up.cancels.remove(at);
    let went = matches!(outcome, RpcOutcome::Ok { result } if result["sent"] == true);
    let message = match (cancel.undo, went, lost) {
        (true, true, _) => "Too late to undo. Your answer was already sent.",
        (true, _, true) => "Couldn't reach Ghostex to undo. Your answer may have been sent.",
        _ => return Vec::new(),
    };
    vec![Effect::Toast {
        level: "error".to_string(),
        message: message.to_string(),
    }]
}

/// No answer from Ghostex's service: it is away, or still starting.
fn unanswered(code: Option<&str>) -> bool {
    crate::session::reads::is_unreachable(code) || code == Some("serverStarting")
}

/// How long the waiting answer can still be taken back.
pub(super) fn left_ms(state: &ChatState, now_ms: i64) -> Option<i64> {
    state
        .extras
        .panels
        .inbox_catch_up
        .held
        .as_ref()
        .map(|held| (held.until_ms - now_ms).max(0))
}

/// The answers to the calls above. A hold's own answer changes nothing. An answer that went out is
/// still its family's to settle; a refusal only brings the item back into the run, where its card
/// says why, and a sent Reply marks its page read.
pub(crate) fn settle(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
    context: &ChatContext,
) -> Vec<Effect> {
    let cancels = &state.extras.panels.inbox_catch_up.cancels;
    if let Some(at) = cancels
        .iter()
        .position(|cancel| cancel.request == Some(request_id))
    {
        return settle_cancel(state, at, outcome, context);
    }
    let on_board = coordinator_board::is_answer_call(state, request_id);
    let more = coordinator_board::message_after(state, request_id).is_some();
    let run = &mut state.extras.panels.inbox_catch_up;
    if let Some(at) = run.hold_requests.iter().position(|id| *id == request_id) {
        run.hold_requests.remove(at);
        state.core.claim_refusal();
        let unknown = matches!(
            outcome,
            RpcOutcome::Err { code, .. }
                if matches!(code.as_deref(), Some("notFound" | "unknownEndpoint"))
        );
        let waiting = run
            .held
            .as_ref()
            .is_some_and(|held| held.requests.contains(&request_id));
        return if unknown && waiting {
            flush(state, context)
        } else {
            Vec::new()
        };
    }
    let Some(at) = run
        .sent
        .iter()
        .position(|sent| sent.requests.contains(&request_id))
    else {
        return Vec::new();
    };
    match outcome {
        // Recorded; its message goes next and settles it (`CatchUpState::follow`).
        RpcOutcome::Ok { result } if more && result["forwardedToThread"] != true => Vec::new(),
        RpcOutcome::Ok { .. } => {
            let sent = run.sent.remove(at);
            let Some(page) = sent.read_after else {
                return Vec::new();
            };
            let (effects, _) = crate::questions::later::mark_seen(state, &[page.as_str()]);
            effects
        }
        // No answer at all, and its family sends it again by itself.
        RpcOutcome::Err { code, .. }
            if (on_board && unanswered(code.as_deref()))
                || (run.sent[at].retried
                    && crate::session::reads::is_unreachable(code.as_deref())) =>
        {
            Vec::new()
        }
        RpcOutcome::Err { .. } => {
            let sent = run.sent.remove(at);
            run.settled.retain(|(settled, _)| *settled != sent.item);
            run.stand_at(&sent.item);
            steps::forget(state, &sent.item);
            state.core.request_publish();
            Vec::new()
        }
    }
}
