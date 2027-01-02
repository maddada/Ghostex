//! What became of a message whose answer never came. The computer could not be reached in time, so
//! the message is a row that says "Not sent" (`composer/delivery.rs`), but a call with it had left
//! and the agent may have it. The computer is asked by the message's `sendRequestId` as soon as it
//! can be reached: one that did arrive is a sent message again, without anyone pressing anything,
//! and Edit and Remove ask first, so neither pretends to have stopped it. Their question (`takeBack`)
//! also has the computer refuse every copy that comes later; when nobody answers in time, it is
//! asked again behind their back.
//!
//! The question is the one an earlier run's messages get (`op: "check"` of
//! `holdSessionChatAnswer`, server/src/server/held_answers.rs).
//! SEE-ALSO: tests/send_over_new_connection.rs.

use serde_json::json;

use crate::composer::delivery::{self, UNSENT_PROMPT_PREFIX};
use crate::composer::send::SendPhase;
use crate::composer::submission::SubmissionMode;
use crate::composer::unsend::{hold_id, unanswered};
use crate::effect::Effect;
use crate::event::Event;
use crate::session::computer;
use crate::session::persistence::KEPT_SEND_MAX_AGE_MS;
use crate::state::{ChatContext, ChatState, Submission, UnsentSend};
use crate::wire::{ChatRpcMethod, RpcOutcome};

const ASK_TIMER: &str = "composer.askArrived";
const WISH_TIMER: &str = "composer.askArrivedWish";
/// How long Edit and Remove wait for the answer before they go ahead without it.
const WISH_WAIT_MS: f64 = 3_000.0;
/// When the question is asked again after it got no answer itself.
const ASK_AGAIN_MS: f64 = 15_000.0;
/// When it is asked again about a message that is being typed right now.
const TYPING_MS: f64 = 1_000.0;
/// When it is asked once more about a message the computer does not have: a copy that left over the
/// connection before the present one can still be on its way for that long.
const ASK_ONCE_MORE_MS: f64 = 120_000.0;
/// Calls given up on whose late answer is still listened for.
const LATE_CALLS: usize = 20;

/// What the reader pressed on the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wish {
    Edit,
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
struct Ask {
    /// The message's `sendRequestId`.
    id: String,
    request: Option<u64>,
    again_at_ms: f64,
    /// Edit or Remove waits for the answer, until this time.
    wish: Option<(Wish, f64)>,
    /// This computer's Ghostex cannot answer the question.
    over: bool,
    /// The computer said once that it does not have the message.
    denied: bool,
    /// The question that is out takes the message back as well.
    takes_back: bool,
    /// Its row is gone, and the computer has not heard yet that the message was taken back.
    gone: bool,
    tell: Tell,
}

/// What the reader, who has the words back, still hears about a message that is `gone`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tell {
    /// That the agent has it, or that the computer can't tell.
    IfArrived,
    /// The same, and also when the computer does not promise to refuse it: it may still come.
    InDoubt,
    /// Nothing: it was said already that the agent may have it.
    Told,
}

/// This file's part of the chat state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrivals {
    asks: Vec<Ask>,
    late: Vec<(u64, String)>,
}

/// The submission stops waiting for its call, whose answer may still come.
pub(super) fn given_up(state: &mut ChatState, submission: &Submission) {
    let delivers = matches!(
        submission.phases.first(),
        Some(SendPhase::SendText | SendPhase::QueueText)
    );
    let (true, Some(request), Some(id)) = (
        delivers,
        submission.request,
        submission.send_request_id.clone(),
    ) else {
        return;
    };
    let late = &mut state.composer.arrivals.late;
    late.push((request, id));
    if late.len() > LATE_CALLS {
        late.remove(0);
    }
}

/// The row is gone, and with it every question about it.
pub(super) fn forget(state: &mut ChatState, id: Option<&str>) {
    let asks = &mut state.composer.arrivals.asks;
    asks.retain(|ask| Some(ask.id.as_str()) != id);
}

fn row<'a>(state: &'a mut ChatState, id: &str) -> Option<&'a mut UnsentSend> {
    let unsent = &mut state.composer.unsent;
    unsent
        .iter_mut()
        .find(|unsent| unsent.send_request_id.as_deref() == Some(id))
}

/// Edit or Remove on a row whose message may have arrived. `None` when there is nothing to ask.
pub(super) fn ask_first(
    state: &mut ChatState,
    context: &ChatContext,
    prompt_id: &str,
    wish: Wish,
) -> Option<Vec<Effect>> {
    let echo_id = prompt_id.strip_prefix(UNSENT_PROMPT_PREFIX)?;
    let unsent = state.composer.unsent.iter();
    let id = unsent
        .filter(|unsent| unsent.uncertain && unsent.echo.id == echo_id)
        .find_map(|unsent| unsent.send_request_id.clone())?;
    let at = position(state, &id);
    if !computer::reachable(state) || state.composer.arrivals.asks[at].over {
        return Some(grant(state, context, &id, wish, Answer::None));
    }
    let ask = &mut state.composer.arrivals.asks[at];
    ask.wish = Some((wish, context.now_ms + WISH_WAIT_MS));
    ask.again_at_ms = 0.0;
    state
        .core
        .timers
        .arm(WISH_TIMER, context.now_ms, WISH_WAIT_MS);
    let words = crate::composer::delivery_words::checking(&computer::name(state));
    if let Some(delivery) = row(state, &id).and_then(|row| row.echo.startup_delivery.as_mut()) {
        delivery.error_message = Some(words);
    }
    state.messages.new_composition_identity();
    state.core.request_publish();
    Some(ask_due(state, context))
}

fn position(state: &mut ChatState, id: &str) -> usize {
    let asks = &mut state.composer.arrivals.asks;
    asks.iter().position(|ask| ask.id == id).unwrap_or_else(|| {
        asks.push(Ask {
            id: id.to_string(),
            request: None,
            again_at_ms: 0.0,
            wish: None,
            over: false,
            denied: false,
            takes_back: false,
            gone: false,
            tell: Tell::IfArrived,
        });
        asks.len() - 1
    })
}

/// The reader took back a message that the computer may have or still get: one that another computer
/// holds and did not give back, or that left once before it was held. The computer refuses it from
/// here on, and says whether that was too late.
pub(crate) fn take_back(state: &mut ChatState, id: &str) -> Vec<Effect> {
    let reachable = computer::reachable(state);
    let at = position(state, id);
    let ask = &mut state.composer.arrivals.asks[at];
    let told = ask.gone && ask.tell == Tell::Told;
    ask.gone = true;
    ask.tell = if reachable { Tell::InDoubt } else { Tell::Told };
    if reachable || told {
        return Vec::new();
    }
    vec![could_not_ask(state)]
}

/// The same for one that most likely never left, or that was taken back before the app was closed:
/// the reader hears of it only when it was too late. The computer may have its own copy, made for
/// the time of the Unsend (`composer/unsend.rs`), which goes as soon as it wakes up.
pub(crate) fn refuse_later(state: &mut ChatState, id: &str) {
    let at = position(state, id);
    state.composer.arrivals.asks[at].gone = true;
}

/// The messages the reader took back, until the computer has answered.
pub(super) fn taken_back(state: &ChatState) -> impl Iterator<Item = &str> {
    let asks = state.composer.arrivals.asks.iter();
    asks.filter(|ask| ask.gone).map(|ask| ask.id.as_str())
}

/// For a message that goes back to the chat box when its computer can't say any more, or not now,
/// whether it got it.
pub(crate) fn may_have_it(state: &ChatState) -> Effect {
    if computer::reachable(state) {
        return toast(MAY_HAVE_IT.to_string());
    }
    could_not_ask(state)
}

fn could_not_ask(state: &ChatState) -> Effect {
    toast(format!(
        "Couldn't ask {}. The agent may already have this message.",
        computer::name(state)
    ))
}

/// Asks about every message that may have arrived, once its computer can be reached.
fn ask_due(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let gone: Vec<String> = taken_back(state).map(str::to_string).collect();
    // Sent again from the chat box, it is wanted, also by a chat that is opened again before the
    // computer is there.
    let (wanted, gone): (Vec<String>, Vec<String>) =
        (gone.into_iter()).partition(|id| computer::goes_under(state, id));
    for id in wanted {
        forget(state, Some(&id));
    }
    if !computer::reachable(state) {
        return Vec::new();
    }
    let unsent = state.composer.unsent.iter();
    let mut owed: Vec<String> = unsent
        .filter(|unsent| unsent.uncertain)
        .filter_map(|unsent| unsent.send_request_id.clone())
        .collect();
    // One that waits out its Unsend under that id goes again in a moment. Only an Undo takes it back.
    let waiting = &state.composer.unsend.waiting;
    owed.extend((gone.into_iter()).filter(|id| !waiting.iter().any(|waiting| waiting.id == *id)));
    let mut effects = Vec::new();
    for id in owed {
        let at = position(state, &id);
        let ask = &state.composer.arrivals.asks[at];
        if ask.request.is_some() || ask.over || context.now_ms < ask.again_at_ms {
            continue;
        }
        let request_id = state.core.allocate_request_id();
        let mut params = json!({ "op": "check", "handlesUnknown": true, "holdId": hold_id(&id), "sendRequestId": id });
        let ask = &mut state.composer.arrivals.asks[at];
        ask.request = Some(request_id);
        ask.takes_back = ask.gone || ask.wish.is_some();
        if ask.takes_back {
            params["takeBack"] = json!(true);
        }
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::HoldSessionChatAnswer,
            params: Box::new(params),
        });
    }
    effects
}

pub(super) const MAY_HAVE_IT: &str = "The agent may already have this message.";

/// What the computer said about a message it is not known to have.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// It does not have it, and refuses it from now on.
    TakenBack,
    /// It does not have it.
    No,
    /// It can't tell: Ghostex there was restarted while the message was typed.
    Unknown,
    /// Nothing.
    None,
}

/// Edit or Remove goes ahead.
fn grant(
    state: &mut ChatState,
    context: &ChatContext,
    id: &str,
    wish: Wish,
    answer: Answer,
) -> Vec<Effect> {
    let Some(prompt_id) =
        row(state, id).map(|row| format!("{UNSENT_PROMPT_PREFIX}{}", row.echo.id))
    else {
        return Vec::new();
    };
    let ask = state.composer.arrivals.asks.iter();
    let ask = ask.filter(|ask| ask.id == id && !ask.over).cloned().next();
    let mut effects = match wish {
        Wish::Edit => delivery::give_to_box(state, context, &prompt_id),
        Wish::Remove => delivery::drop_unsent(state, &prompt_id),
    };
    match answer {
        Answer::TakenBack => another_id(state, id),
        Answer::No => {}
        Answer::Unknown => effects.push(toast(MAY_HAVE_IT.to_string())),
        Answer::None => {
            // Still owed to the computer, which hears it once it can be asked.
            state.composer.arrivals.asks.extend(ask.map(|ask| Ask {
                wish: None,
                gone: true,
                tell: Tell::Told,
                ..ask
            }));
            effects.push(could_not_ask(state));
        }
    }
    effects
}

/// The computer takes nothing more under this id: the words in the chat box go as a new message.
fn another_id(state: &mut ChatState, id: &str) {
    let failed = &mut state.composer.failed_send;
    if (failed.as_ref()).is_some_and(|failed| failed.send_request_id == id) {
        *failed = None;
    }
}

/// The same words sent after this are a new message: under the first id nothing would arrive.
fn too_late(state: &mut ChatState, id: &str) -> Effect {
    another_id(state, id);
    computer::told(state, id);
    toast(format!(
        "Too late: {} already has this message.",
        computer::name(state)
    ))
}

fn toast(message: String) -> Effect {
    Effect::Toast {
        level: "error".to_string(),
        message,
    }
}

/// The message did arrive: its row is a sent message again, and nothing else holds it. A reader who
/// has its words back hears that it was too late.
fn arrived(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    let mut asks = state.composer.arrivals.asks.iter();
    let owed = asks.any(|ask| ask.id == id && ask.gone && ask.tell != Tell::Told)
        && !computer::goes_under(state, id);
    forget(state, Some(id));
    let unsent = &mut state.composer.unsent;
    if let Some(at) = unsent
        .iter()
        .position(|unsent| unsent.send_request_id.as_deref() == Some(id))
    {
        let unsent = unsent.remove(at);
        let mut echo = unsent.echo;
        // The transcript has one sent long ago, and a queued one is a row of the queue.
        let age_ms = (context.now_millis() - echo.sent_at_ms) as f64;
        if unsent.mode != SubmissionMode::Queue && age_ms < KEPT_SEND_MAX_AGE_MS {
            echo.startup_delivery = None;
            state.pending.sends.push(echo);
        }
        state.messages.new_composition_identity();
        state.core.request_publish();
    }
    let mut effects = computer::arrived(state, id);
    if owed {
        effects.push(too_late(state, id));
    }
    effects
}

/// Another computer holds the message, so its row there is the one to draw.
pub(crate) fn held_elsewhere(state: &mut ChatState, id: &str) {
    if row(state, id).is_none() {
        return;
    }
    forget(state, Some(id));
    let unsent = &mut state.composer.unsent;
    unsent.retain(|unsent| unsent.send_request_id.as_deref() != Some(id));
    state.messages.new_composition_identity();
    state.core.request_publish();
}

fn answered(
    state: &mut ChatState,
    context: &ChatContext,
    at: usize,
    outcome: &RpcOutcome,
) -> Vec<Effect> {
    let ask = &mut state.composer.arrivals.asks[at];
    ask.request = None;
    let id = ask.id.clone();
    let wish = ask.wish;
    let taken_back = matches!(outcome, RpcOutcome::Ok { result } if result["takenBack"] == true);
    if ask.gone && (ask.takes_back || matches!(outcome, RpcOutcome::Err { .. })) {
        let again = match outcome {
            RpcOutcome::Ok { result } if result["waiting"] == true => Some(TYPING_MS),
            RpcOutcome::Err { code, .. } if unanswered(code.as_deref()) => Some(ASK_AGAIN_MS),
            _ => None,
        };
        if let Some(ms) = again {
            ask.again_at_ms = context.now_ms + ms;
        } else {
            let tell = ask.tell;
            forget(state, Some(&id));
            let says =
                |what: &str| matches!(outcome, RpcOutcome::Ok { result } if result[what] == true);
            if taken_back {
                another_id(state, &id);
            } else if tell != Tell::Told && says("sent") {
                return vec![too_late(state, &id)];
            } else if tell == Tell::InDoubt || tell == Tell::IfArrived && says("unknown") {
                return vec![toast(MAY_HAVE_IT.to_string())];
            }
        }
        return Vec::new();
    }
    match outcome {
        RpcOutcome::Ok { result } if result["sent"] == true => {
            let mut effects = arrived(state, context, &id);
            if wish.is_some() {
                effects.push(too_late(state, &id));
            }
            effects
        }
        RpcOutcome::Ok { result } if result["waiting"] == true => {
            ask.again_at_ms = context.now_ms + TYPING_MS;
            ask.wish = wish.map(|(wish, _)| (wish, context.now_ms + WISH_WAIT_MS));
            if wish.is_some() {
                let timers = &mut state.core.timers;
                timers.arm(WISH_TIMER, context.now_ms, WISH_WAIT_MS);
            }
            Vec::new()
        }
        // Asked before the press, so the message is not taken back yet (`ask_due` does it now).
        RpcOutcome::Ok { .. } if (wish.is_some() || ask.gone) && !ask.takes_back => {
            ask.again_at_ms = 0.0;
            Vec::new()
        }
        // The row stays one that may have arrived: Edit and Remove ask anew.
        RpcOutcome::Ok { result } => {
            ask.again_at_ms = if ask.denied {
                f64::INFINITY
            } else {
                context.now_ms + ASK_ONCE_MORE_MS
            };
            ask.denied = true;
            let answer = if taken_back {
                Answer::TakenBack
            } else if result["unknown"] == true {
                Answer::Unknown
            } else {
                Answer::No
            };
            wish.map(|(wish, _)| grant(state, context, &id, wish, answer))
                .unwrap_or_default()
        }
        RpcOutcome::Err { code, .. } => {
            ask.over = !unanswered(code.as_deref());
            ask.again_at_ms = context.now_ms + ASK_AGAIN_MS;
            wish.map(|(wish, _)| grant(state, context, &id, wish, Answer::None))
                .unwrap_or_default()
        }
    }
}

pub(crate) fn settle(state: &mut ChatState, event: &Event, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Event::RpcSettled {
        request_id,
        outcome,
    } = event
    {
        let arrivals = &mut state.composer.arrivals;
        if let Some(at) = arrivals.late.iter().position(|(id, _)| id == request_id) {
            let (_, id) = arrivals.late.remove(at);
            state.core.claim_refusal();
            if matches!(**outcome, RpcOutcome::Ok { .. }) {
                effects.extend(arrived(state, context, &id));
            }
        } else if let Some(at) =
            (arrivals.asks.iter()).position(|ask| ask.request == Some(*request_id))
        {
            state.core.claim_refusal();
            effects.extend(answered(state, context, at, outcome));
        }
    }
    let reachable = computer::reachable(state);
    let mut overdue = Vec::new();
    for ask in &mut state.composer.arrivals.asks {
        if !reachable {
            // Asked at once when it is back.
            ask.again_at_ms = 0.0;
        }
        if let Some((wish, until_ms)) = ask.wish {
            if !reachable || context.now_ms >= until_ms {
                overdue.push((ask.id.clone(), wish));
            }
        }
    }
    for (id, wish) in overdue {
        effects.extend(grant(state, context, &id, wish, Answer::None));
    }
    effects.extend(ask_due(state, context));
    let asks = state.composer.arrivals.asks.iter();
    let next = asks
        .filter(|ask| ask.request.is_none() && !ask.over && ask.again_at_ms > context.now_ms)
        .map(|ask| ask.again_at_ms)
        .fold(f64::INFINITY, f64::min);
    if next.is_finite() {
        let timers = &mut state.core.timers;
        timers.arm(ASK_TIMER, context.now_ms, next - context.now_ms);
    }
    effects
}
