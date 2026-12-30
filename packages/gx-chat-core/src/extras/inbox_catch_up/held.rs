//! Undo on what is answered in the Inbox, in Catch up and on a notice: an answer, Allow, Reply,
//! Snooze or Dismiss waits before it goes out, and Undo drops it.
//!
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User: "When I answer something from the catch-up in a thread, it's not giving me the ability to undo. When I send to an agent, I need this ... If I have 5 seconds' undo, I should see a toast for 5 seconds so I can undo what I just did on a live page or on something like this. Undo is very important to me." Every answer given there waits as long as Unsend is set to (Settings > Chat, one number for the computer and the phone) and has an Undo for exactly that long; with Unsend off that is 5 seconds (`composer::unsend::answer_wait_from_settings`). Each one has its own time: the next answer, or closing Catch up, no longer sends the one before it early, and Undo takes back the newest that still waits. A refused one comes back. Supersedes the fixed 5 seconds of 2026-12-23. An agent's question answered in the open chat still never waits (composer/unsend.rs).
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
use crate::session::persistence::KeptSend;
use crate::session::sends;
use crate::state::{ChatContext, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

use super::super::coordinator_board::{self, OnRecord};
use super::steps::{self, Step};
use super::Took;

/// How long what tells no agent (Snooze, Dismiss) can at least be undone, also with Unsend set to less.
const QUIET_MS: i64 = 5_000;
/// How much longer gxserver keeps its copy, for a slow link.
const COPY_GRACE_MS: i64 = 4_000;
/// An ask takes an answer only this long after it was shown, as an approval's row in the Inbox does.
pub(super) const SHOWN_GUARD_MS: i64 = 400;
const TIMER: &str = "extras.catchUpHeld";
/// An Undo gxserver did not answer goes again this often, for as long as its copy could go out.
const CANCEL_TIMER: &str = "extras.catchUpUndo";
const CANCEL_RETRY_MS: i64 = 1_000;

/// An answer waiting out its Undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// Which press this is, so a renderer shows one notice per press.
    pub id: u64,
    /// The item it answers: an ask's row key or a status's id.
    pub item: String,
    pub from: Place,
    /// The command, as JSON: `UserAction` compares and clones cheaply that way.
    command: String,
    /// The holds gxserver keeps for it, one per call the command makes.
    holds: Vec<Hold>,
    /// The calls that asked for them.
    requests: Vec<u64>,
    /// Its page is marked read once the words went out (a Reply on a finished page).
    read_after: Option<String>,
    until_ms: i64,
    /// "Sent: Merge", and what it answered.
    words: String,
    title: String,
    /// Whether its row leaves the Inbox: words on a whole page leave its questions open.
    leaves: bool,
    /// The work card shown as answered meanwhile (`coordinator_board::answers`).
    card: Option<String>,
    /// Its messages in the chat (`session::sends::hold_card`), by their ids in `pending.sends`.
    bubbles: Vec<String>,
    /// Its calls as this device's record keeps them while it waits ([`waiting_on_record`]).
    on_record: Vec<OnRecord>,
}

/// Where an answer was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the open Catch up, whose own notice has the Undo while it is open.
    Run,
    /// On one notice's card (`solo`), which Undo opens again.
    Notice,
    /// On a row of the Inbox.
    Row,
}

/// What is about to wait.
pub(crate) struct Answer<'a> {
    pub item: &'a str,
    pub title: &'a str,
    /// "answered", "snoozed" or "dismissed".
    pub how: &'a str,
    pub action: &'a UserAction,
    pub read_after: Option<String>,
    pub from: Place,
}

/// The answers that were ticked on a row, for it to open with them after Undo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GivenBack {
    pub item: String,
    pub picks: Vec<String>,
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
    /// The typed words of an answer that found its item no longer open, empty for a pick: the
    /// reader hears that it wasn't sent once gxserver says that its copy did not go out either.
    unsent: Option<String>,
    /// That answer's messages in the chat, which stay when its copy did go out.
    bubbles: Vec<String>,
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
            ActionKind::RequestPageChanges => "Asked for changes".to_string(),
            ActionKind::InboxStatuses if field("answer") == Some("do") => {
                crate::extras::suggestion_queue::said(state).to_string()
            }
            ActionKind::RecentReply if field("undoLabel").is_none() => "Replied".to_string(),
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
                .map(str::to_string)
                .or_else(|| {
                    let picks = strings(action.param("picks"));
                    (!picks.is_empty()).then(|| picks.join(", "))
                })
                .map(|label| format!("Sent: {label}"))
                .unwrap_or_else(|| "Answered".to_string()),
        },
    }
}

fn strings(value: Option<&Value>) -> Vec<String> {
    (value.and_then(Value::as_array).into_iter().flatten())
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// What was typed in a Reply, for Undo to put back into its box.
fn typed(action: &UserAction) -> Option<&str> {
    let field = |name: &str| action.param(name).and_then(Value::as_str);
    match action.kind {
        ActionKind::QuestionsReply => field("reply"),
        ActionKind::InlineAnswerText | ActionKind::RequestPageChanges => field("text"),
        // A comment on a suggestion too (`draft_of`).
        ActionKind::InboxStatuses if matches!(field("answer"), Some("reply" | "do")) => {
            field("text")
        }
        ActionKind::CoordinatorBoardAnswer if field("op") == Some("reply") => field("label"),
        ActionKind::CoordinatorBoardAnswer => field("note"),
        ActionKind::RecentReply if field("op") == Some("reply") => field("text"),
        _ => None,
    }
    .filter(|words| !words.trim().is_empty())
}

/// The draft the words [`typed`] gives go back to, when it is not the session's one Reply draft: a
/// queued suggestion's comment stays with its own suggestion.
fn draft_of(action: &UserAction) -> Option<String> {
    let field = |name: &str| action.param(name).and_then(Value::as_str);
    (action.kind == ActionKind::InboxStatuses && field("answer") == Some("do")).then(|| {
        let key = crate::extras::inbox_statuses::note_key(field("id").unwrap_or_default());
        crate::extras::suggestion_queue::comment_key(&key)
    })
}

/// Puts an answer behind its Undo and moves the run on. `None` when there is nothing to hold (it
/// opens something, was refused at once, or the host shows no Undo outside a run): the caller runs it as
/// usual.
pub(crate) fn hold(
    state: &mut ChatState,
    context: &ChatContext,
    answer: Answer,
) -> Option<Vec<Effect>> {
    let setting = context.undo_ms.map(|ms| ms as i64);
    let quiet = answer.how != "answered";
    let wait = match setting {
        Some(ms) if quiet => ms.max(QUIET_MS),
        Some(ms) => ms,
        None => 0,
    };
    if wait == 0 && answer.from != Place::Run {
        return None;
    }
    let Answer {
        item,
        title,
        how,
        action,
        read_after,
        from,
    } = answer;
    // Run on a copy that has the answers before it, as it will find them when its turn comes.
    let mut probe = state.clone();
    for before in std::mem::take(&mut probe.extras.panels.inbox_catch_up.held) {
        if let Ok(before) = serde_json::from_str::<UserAction>(&before.command) {
            run_now(&mut probe, &before, context);
        }
    }
    let drawn_before: Vec<String> = (probe.pending.sends.iter())
        .map(|entry| entry.id.clone())
        .collect();
    let effects = run_now(&mut probe, action, context);
    if effects.is_empty() || effects.iter().any(|e| matches!(e, Effect::Toast { .. })) {
        return None;
    }
    let asked: Vec<u64> = (effects.iter())
        .filter_map(|effect| match effect {
            Effect::SendRpc {
                request_id, method, ..
            } if is_answer_call(method) => Some(*request_id),
            _ => None,
        })
        .collect();
    let mut on_record = coordinator_board::of_requests(&probe, &asked);
    let calls: Vec<(ChatRpcMethod, Value, Option<Value>)> = effects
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
    if calls.is_empty() && !quiet {
        return None;
    }
    let leaves = !super::is_listed(&probe, context, item);
    let card = (action.param("key").and_then(Value::as_str))
        .filter(|_| action.kind == ActionKind::CoordinatorBoardAnswer && wait > 0)
        .filter(|key| coordinator_board::show_answered(state, &probe, key))
        .map(str::to_string);
    let bubbles = (messages_since(&probe, &drawn_before).iter())
        .filter_map(|text| sends::hold_card(state, context, text))
        .collect();
    let now = context.now_millis();
    // Never before the one pressed earlier, also when the setting got shorter in between.
    let until_ms = (state.extras.panels.inbox_catch_up.held.last())
        .map_or(now + wait, |before| before.until_ms.max(now + wait));
    let mut effects = Vec::new();
    let mut holds = Vec::new();
    let mut requests = Vec::new();
    for (index, (method, body, then)) in calls.into_iter().enumerate() {
        if wait == 0 {
            break;
        }
        let name = |call: &Value| call["sendRequestId"].as_str().map(str::to_string);
        let send_request_id = name(&body);
        let message_id = then.as_ref().and_then(name);
        let id = format!("catch-up-{:032x}-{now}-{index}", context.random_ids[0]);
        on_record[index] = on_record[index].take().map(|answer| answer.held_as(&id));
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
                "leaves": leaves,
                "forMs": until_ms - now + COPY_GRACE_MS,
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
    let words = said(state, action, how);
    let id = state.core.allocate_request_id();
    let run = &mut state.extras.panels.inbox_catch_up;
    if from == Place::Run {
        if !run.settled.iter().any(|(settled, _)| settled == item) {
            run.settled.push((item.to_string(), how.to_string()));
        }
        run.stand_at(item);
    }
    run.given_back.retain(|given| given.item != item);
    run.held.push(Held {
        id,
        item: item.to_string(),
        from,
        command: serde_json::to_string(action).unwrap_or_default(),
        holds,
        requests,
        read_after,
        until_ms,
        words: words.clone(),
        title: title.to_string(),
        leaves,
        card,
        bubbles,
        on_record: on_record.into_iter().flatten().collect(),
    });
    if from == Place::Run {
        let mut step = Step::new(Took::Held, vec![item.to_string()], &words, title);
        step.until_ms = Some(until_ms);
        steps::note(state, context, step.from(Some(item.to_string())));
    }
    if wait == 0 {
        let last = state.extras.panels.inbox_catch_up.held.len() - 1;
        effects.extend(send_up_to(state, context, last));
    }
    arm(state, context);
    state.core.request_publish();
    Some(effects)
}

/// The messages in the chat of `probe` that are not among those `before`. Never told by the number
/// in their ids: one an earlier run of this chat sent keeps the number it had there.
pub(super) fn messages_since(probe: &ChatState, before: &[String]) -> Vec<String> {
    (probe.pending.sends.iter())
        .filter(|entry| !entry.id.starts_with("startup:") && !before.contains(&entry.id))
        .map(|entry| entry.text.clone())
        .collect()
}

/// The clock of the answer whose time ends first.
fn arm(state: &mut ChatState, context: &ChatContext) {
    match state.extras.panels.inbox_catch_up.held.first() {
        Some(next) => {
            let left = (next.until_ms - context.now_millis()).max(0);
            state.core.timers.arm(TIMER, context.now_ms, left as f64);
        }
        None => {
            state.core.timers.cancel(TIMER);
        }
    }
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

/// Sends the waiting answers up to the one at `last` now, in the order they were given.
fn send_up_to(state: &mut ChatState, context: &ChatContext, last: usize) -> Vec<Effect> {
    let waiting = &mut state.extras.panels.inbox_catch_up.held;
    let due: Vec<Held> = waiting.drain(..(last + 1).min(waiting.len())).collect();
    let sent = due
        .into_iter()
        .flat_map(|held| send(state, context, held))
        .collect();
    arm(state, context);
    state.core.request_publish();
    sent
}

fn send(state: &mut ChatState, context: &ChatContext, held: Held) -> Vec<Effect> {
    steps::went_out(state, &held.item);
    if let Some(card) = &held.card {
        coordinator_board::show_open(state, card);
    }
    let Ok(action) = serde_json::from_str::<UserAction>(&held.command) else {
        drop_bubbles(state, held.bubbles);
        return Vec::new();
    };
    let (mut effects, mut not_taken) = sends::release_cards(state, &held.bubbles, |state| {
        run_now(state, &action, context)
    });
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
    let mut unsent = (effects.is_empty() && (!held.bubbles.is_empty() || typed(&action).is_some()))
        .then(|| typed(&action).unwrap_or_default().to_string());
    for hold in holds {
        effects.push(cancel(state, hold.id, held.until_ms, false));
        if let Some(cancel) = state.extras.panels.inbox_catch_up.cancels.last_mut() {
            cancel.unsent = unsent.take();
            if cancel.unsent.is_some() {
                cancel.bubbles = std::mem::take(&mut not_taken);
            }
        }
    }
    drop_bubbles(state, not_taken);
    if let Some(words) = unsent {
        effects.extend(not_sent(&words, NO_LONGER_OPEN));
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

/// Undo on the answer `which` finds, the newest of them: it never goes out, and its item is open
/// again with what was ticked on it. `None` when none waits.
fn undo(
    state: &mut ChatState,
    context: &ChatContext,
    which: impl Fn(&Held) -> bool,
) -> Option<(Held, Vec<Effect>)> {
    let run = &mut state.extras.panels.inbox_catch_up;
    let at = run.held.iter().rposition(which)?;
    let mut held = run.held.remove(at);
    for bubble in &held.bubbles {
        sends::drop_send(state, bubble);
    }
    if let Some(card) = &held.card {
        coordinator_board::show_open(state, card);
    }
    let run = &mut state.extras.panels.inbox_catch_up;
    run.settled.retain(|(settled, _)| *settled != held.item);
    let action = serde_json::from_str::<UserAction>(&held.command).ok();
    let picks = strings(action.as_ref().and_then(|action| action.param("picks")));
    if !picks.is_empty() {
        run.given_back.push(GivenBack {
            item: held.item.clone(),
            picks,
        });
    }
    let effects = std::mem::take(&mut held.holds)
        .into_iter()
        .map(|hold| cancel(state, hold.id, held.until_ms, true))
        .collect();
    arm(state, context);
    state.core.request_publish();
    Some((held, effects))
}

/// Undo in the open run: the answer to `item`.
pub(super) fn undo_item(state: &mut ChatState, context: &ChatContext, item: &str) -> Vec<Effect> {
    undo(state, context, |held| held.item == item)
        .map(|(_, effects)| effects)
        .unwrap_or_default()
}

/// Undo on the toast of press `id`. A notice's card opens again where it was answered.
pub(super) fn undo_press(state: &mut ChatState, context: &ChatContext, id: u64) -> Vec<Effect> {
    let Some((held, mut effects)) = undo(state, context, |held| held.id == id) else {
        return vec![Effect::Toast {
            level: "error".to_string(),
            message: "Too late to undo. Your answer was already sent.".to_string(),
        }];
    };
    steps::forget(state, &held.item);
    if held.from == Place::Notice && !state.extras.panels.inbox_catch_up.open {
        effects.extend(super::solo::open(state, context, &held.item));
    }
    effects
}

/// The newest waiting answer, as the dock's `undoToast`: the line under it names what it answered. One given in the open run has that run's own notice.
pub(crate) fn undo_toast(state: &ChatState, now_ms: i64) -> Option<Value> {
    let run = &state.extras.panels.inbox_catch_up;
    let held = (run.held.iter().rev())
        .find(|held| held.from != Place::Run || !run.open)
        .filter(|held| held.until_ms > now_ms)?;
    let action = serde_json::from_str::<UserAction>(&held.command).ok();
    let typed = (action.as_ref()).and_then(|action| typed(action).map(str::to_string));
    let draft = action.as_ref().and_then(draft_of);
    Some(json!({
        "id": held.id,
        "label": held.words,
        "detail": held.title,
        "undoLabel": "Undo",
        "remainingMs": held.until_ms - now_ms,
        "endsOnTime": true,
        // `typed` goes back into the Reply box of `row`, which the renderer owns, as its `draft`.
        "command": {
            "type": "inboxCatchUp", "op": "undoHeld", "id": held.id, "typed": typed, "row": held.item, "draft": draft,
        },
    }))
}

/// What was typed for `item` and still waits, and the draft it goes back to (`draft_of`), for the
/// Undo of the open run.
pub(super) fn typed_for(state: &ChatState, item: &str) -> Option<(String, Option<String>)> {
    let held = (state.extras.panels.inbox_catch_up.held.iter()).find(|held| held.item == item)?;
    let action: UserAction = serde_json::from_str(&held.command).ok()?;
    Some((typed(&action)?.to_string(), draft_of(&action)))
}

/// The answers ticked on the row `item` when it was answered and undone.
pub(crate) fn picks_given_back(state: &ChatState, item: &str) -> Vec<String> {
    (state.extras.panels.inbox_catch_up.given_back.iter())
        .find(|given| given.item == item)
        .map(|given| given.picks.clone())
        .unwrap_or_default()
}

/// Whether an answer to `item` waits.
pub(crate) fn is_held(state: &ChatState, item: &str) -> bool {
    (state.extras.panels.inbox_catch_up.held.iter()).any(|held| held.item == item)
        || super::elsewhere::is_on_its_way(state, item)
}

/// Whether the row `item` is out of the Inbox while its answer waits.
pub(crate) fn hides(state: &ChatState, item: &str) -> bool {
    (state.extras.panels.inbox_catch_up.held.iter()).any(|held| held.leaves && held.item == item)
        || super::elsewhere::hides(state, item)
}

/// The waiting answers for this device's record, each with its bubble: without a connection
/// gxserver has no copy of them, so an app closed inside the wait would lose them. Also when each
/// can no longer be undone.
pub(crate) fn waiting_on_record(state: &ChatState) -> Vec<(OnRecord, Option<KeptSend>, i64)> {
    (state.extras.panels.inbox_catch_up.held.iter())
        .flat_map(|held| {
            let bubbles = held.bubbles.iter().map(Some).chain(std::iter::repeat(None));
            let until = std::iter::repeat(held.until_ms);
            held.on_record.iter().cloned().zip(bubbles).zip(until)
        })
        .map(|((answer, bubble), until_ms)| {
            let row = bubble.and_then(|id| coordinator_board::row(state, id));
            (answer, row, until_ms)
        })
        .collect()
}

fn drop_bubbles(state: &mut ChatState, bubbles: Vec<String>) {
    for bubble in bubbles {
        sends::drop_send(state, &bubble);
    }
}

fn cancel(state: &mut ChatState, hold: String, until_ms: i64, undo: bool) -> Effect {
    let request_id = state.core.allocate_request_id();
    let effect = cancel_call(request_id, &hold);
    state.extras.panels.inbox_catch_up.cancels.push(Cancel {
        hold,
        request: Some(request_id),
        until_ms: until_ms + COPY_GRACE_MS,
        undo,
        unsent: None,
        bubbles: Vec::new(),
    });
    effect
}

/// An answer that never left: its bubble is gone, so the reader hears why, and typed words are in
/// the chat box again (`reopen_failed_reply`, CDXC:Coordinators 2026-11-10).
pub(crate) fn not_sent(words: &str, why: &str) -> Vec<Effect> {
    let what = if words.is_empty() {
        "Answer not sent"
    } else {
        "Reply not sent"
    };
    let message = crate::session::error_card::failure_toast_message(what, why);
    let back = (!words.is_empty()).then(|| coordinator_board::reply_failed("", words, &message));
    let toast = Effect::Toast {
        level: "error".to_string(),
        message,
    };
    std::iter::once(toast).chain(back).collect()
}

fn cancel_call(request_id: u64, hold: &str) -> Effect {
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::HoldSessionChatAnswer,
        params: Box::new(json!({ "op": "cancel", "holdId": hold })),
    }
}

const NO_LONGER_OPEN: &str = "It is no longer open.";
pub(crate) const MAYBE_SENT: &str = "Couldn't reach Ghostex, so it may still arrive.";

/// The clocks above: the wait ran out, and an Undo that got no answer goes again.
pub(crate) fn tick(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    steps::tick(state);
    let mut effects = Vec::new();
    if state.core.timer_fired(TIMER) {
        let now = context.now_millis();
        let waiting = &state.extras.panels.inbox_catch_up.held;
        // The timer counts in fractions of a millisecond.
        let due = (waiting.iter())
            .take_while(|held| held.until_ms <= now + 1)
            .count();
        match due {
            0 => arm(state, context),
            due => effects.extend(send_up_to(state, context, due - 1)),
        }
    }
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
    if went {
        for bubble in &cancel.bubbles {
            sends::card_went(state, bubble);
        }
    } else {
        drop_bubbles(state, cancel.bubbles);
    }
    if let Some(words) = cancel.unsent.filter(|_| !went) {
        return not_sent(&words, if lost { MAYBE_SENT } else { NO_LONGER_OPEN });
    }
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

/// How long the newest waiting answer can still be taken back.
pub(super) fn left_ms(state: &ChatState, now_ms: i64) -> Option<i64> {
    state
        .extras
        .panels
        .inbox_catch_up
        .held
        .last()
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
    let more = coordinator_board::message_after(state, request_id).is_some()
        && matches!(outcome, RpcOutcome::Ok { result }
            if coordinator_board::message_follows(state, request_id, result));
    let run = &mut state.extras.panels.inbox_catch_up;
    if let Some(at) = run.hold_requests.iter().position(|id| *id == request_id) {
        run.hold_requests.remove(at);
        state.core.claim_refusal();
        let unknown = matches!(
            outcome,
            RpcOutcome::Err { code, .. }
                if matches!(code.as_deref(), Some("notFound" | "unknownEndpoint"))
        );
        let waiting = (run.held.iter()).position(|held| held.requests.contains(&request_id));
        return match waiting {
            Some(at) if unknown => send_up_to(state, context, at),
            _ => Vec::new(),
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
        RpcOutcome::Ok { .. } if more => Vec::new(),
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
