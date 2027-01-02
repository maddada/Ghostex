//! Presses on a message the user just queued, before gxserver has answered for it.
//!
//! CDXC:SessionChat 2026-12-30 DECISION:
//! User: "i just tried queue then pause something to stash it but i had to wait before i could press the pause button (wasn't showing to begin with) pls fix this". The row drawn at Enter had no buttons until gxserver had answered the draft save and the queue call, two trips to another computer. Its buttons are there from the first frame now, and a press counts at once: the queue call carries the pause when it has not left yet, and a call of its own, named by the message's `sendRequestId`, follows it when it has. Delete and Edit hold the message the same way until its row can be taken out, so the agent never gets a message that was already pressed away.
//!
//! Whatever gxserver says, the press runs once more on the real row when there is one ([`advance`]):
//! an older gxserver knows neither way of holding it, and one the agent already has says so.
//! SEE-ALSO: server/src/session_chat_queue_early.rs, and `extras::suggestion_queue::press` for the
//! same on a queued suggestion.

use ghostex_gx_protocol::Tri;
use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::composer::document::QUEUEING_PROMPT_ID_PREFIX;
use crate::composer::queue_press::{PAUSED_WAIT_LABEL, PAUSED_WAIT_REASON};
use crate::composer::send::SendPhase;
use crate::document::QueuedPrompt;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState, Submission};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// How many messages queued here keep their name after gxserver answered.
const NAMES: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Paused(bool),
    Delete,
    Edit,
    SendNow,
}

impl Press {
    /// The agent must not get the message meanwhile.
    fn holds(self) -> bool {
        matches!(self, Press::Paused(true) | Press::Delete | Press::Edit)
    }
}

/// The newest press on one message.
#[derive(Clone, Debug, PartialEq)]
struct EarlyPress {
    /// The message's `sendRequestId`.
    name: String,
    press: Press,
    /// Whether gxserver was last told to hold it.
    told: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueueEarly {
    presses: Vec<EarlyPress>,
    /// The calls that hold or let go a message by its name, still unanswered.
    calls: Vec<(u64, String)>,
    /// `(row id, sendRequestId)` of the messages queued here, for a gxserver that does not name them.
    names: Vec<(String, String)>,
}

/// A queue call that gxserver has not answered.
fn queues(submission: &Submission) -> bool {
    !submission.handoff && submission.phases.contains(&SendPhase::QueueText)
}

fn submission<'a>(state: &'a ChatState, name: &str) -> Option<&'a Submission> {
    let composer = &state.composer;
    (composer.submitting.iter())
        .chain(composer.waiting.iter())
        .find(|submission| {
            queues(submission) && submission.send_request_id.as_deref() == Some(name)
        })
}

fn field<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// gxserver's own rows, without what presses draw onto them.
fn rows(state: &ChatState) -> &[Value] {
    let session = &state.session;
    (session.server_queue_prompts.as_deref())
        .or(session.queue_prompts.as_deref())
        .unwrap_or(&[])
}

/// The row gxserver has for the message `name`.
fn row_id(state: &ChatState, name: &str) -> Option<String> {
    let names = &state.composer.queue_early.names;
    (names.iter().find(|(_, own)| own == name))
        .map(|(id, _)| id.clone())
        .or_else(|| {
            (rows(state).iter())
                .find(|row| field(row, "sendRequestId") == name)
                .map(|row| field(row, "id").to_string())
        })
}

/// What a row is called from its first frame to its last, so a renderer keeps the same row when
/// gxserver's takes the place of the one drawn at Enter.
pub(crate) fn key(state: &ChatState, row: &QueuedPrompt) -> String {
    if !row.send_request_id.is_empty() {
        return row.send_request_id.clone();
    }
    let names = &state.composer.queue_early.names;
    (names.iter().find(|(id, _)| *id == row.id))
        .map_or_else(|| row.id.clone(), |(_, name)| name.clone())
}

/// Whether gxserver can pause a row, as far as its rows tell. An empty queue does not say.
pub(crate) fn can_pause(state: &ChatState) -> bool {
    state.composer.transport.update_queued_prompt
        && (state.session.queue_paused || rows(state).iter().all(|row| row.get("paused").is_some()))
}

fn press_on(state: &ChatState, name: &str) -> Option<Press> {
    let presses = &state.composer.queue_early.presses;
    (presses.iter().find(|early| early.name == name)).map(|early| early.press)
}

/// Whether the message `name` was paused or taken out before gxserver had it.
pub(crate) fn holds(state: &ChatState, name: Option<&str>) -> bool {
    name.and_then(|name| press_on(state, name))
        .is_some_and(Press::holds)
}

/// Save the latest Pause choice with a failed message. Delete and Edit also hold delivery,
/// but neither asks for a paused Retry.
pub(super) fn paused(state: &ChatState, name: Option<&str>) -> bool {
    name.and_then(|id| press_on(state, id)) == Some(Press::Paused(true))
}

/// Draws a press onto its row; `false` when the row is gone.
pub(crate) fn draw(state: &ChatState, row: &mut QueuedPrompt) -> bool {
    match press_on(state, &row.key) {
        None => {}
        Some(Press::Delete) => return false,
        Some(Press::Paused(paused)) => {
            row.paused = Tri::Value(paused);
            (row.wait_reason, row.wait_label) = if paused {
                (
                    Tri::Value(PAUSED_WAIT_REASON.to_string()),
                    Tri::Value(PAUSED_WAIT_LABEL.to_string()),
                )
            } else {
                (Tri::Absent, Tri::Absent)
            };
        }
        // On its way back to the chat box, or to the agent.
        Some(Press::Edit) => row.busy = true,
        Some(Press::SendNow) => {
            row.state = "sending".to_string();
            row.busy = true;
        }
    }
    true
}

/// Whether a message is to be paused in the queue: by the newest press on it, or as it was queued.
pub(crate) fn is_paused(state: &ChatState, message: &Submission) -> bool {
    (message.send_request_id.as_deref())
        .and_then(|name| press_on(state, name))
        .map_or(message.start_paused, |press| press == Press::Paused(true))
}

fn remember(state: &mut ChatState, name: &str, press: Press) {
    let presses = &mut state.composer.queue_early.presses;
    match presses.iter_mut().find(|early| early.name == name) {
        Some(early) => early.press = press,
        None => presses.push(EarlyPress {
            name: name.to_string(),
            press,
            told: false,
        }),
    }
    state.core.request_publish();
}

/// The message `name` goes under the id `to` from now on, and what was pressed on it with it.
pub(crate) fn rename(state: &mut ChatState, name: &str, to: &str) {
    let presses = &mut state.composer.queue_early.presses;
    if let Some(early) = presses.iter_mut().find(|early| early.name == name) {
        early.name = to.to_string();
        early.told = false;
    }
}

/// Pause on a message that still waits out its Unsend (`unsend.rs`), which leaves for the queue.
pub(crate) fn pause_waiting(state: &mut ChatState, name: &str) {
    remember(state, name, Press::Paused(true));
}

/// Resume or Send now on one that was paused there and has not left yet.
pub(crate) fn resume_waiting(state: &mut ChatState, name: &str) {
    if press_on(state, name) == Some(Press::Paused(true)) {
        forget(state, name);
    }
}

/// A message dropped on one gxserver has not answered for. `None` when that is no message of the
/// user's.
fn dropped_on(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    let name = (action.param("targetId")?.as_str()?).strip_prefix(QUEUEING_PROMPT_ID_PREFIX)?;
    if let Some(id) = row_id(state, name) {
        let mut moved = action.clone();
        moved.params.insert("targetId".to_string(), json!(id));
        return Some(crate::composer::actions::handle(state, &moved, context));
    }
    // Its place is not known yet, so nothing moves.
    submission(state, name).map(|_| Vec::new())
}

/// A press on the row of a message gxserver has not answered for. `None` when the row is no message
/// of the user's.
pub(crate) fn press(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    let Some(name) = (action.param("promptId")?.as_str()?)
        .strip_prefix(QUEUEING_PROMPT_ID_PREFIX)
        .map(str::to_string)
    else {
        return dropped_on(state, action, context);
    };
    let Some(message) = submission(state, &name) else {
        // gxserver answered between the frame the user pressed on and now.
        let id = row_id(state, &name)?;
        return Some(run(state, context, action.clone(), &id));
    };
    let call_is_out =
        message.phases.first() == Some(&SendPhase::QueueText) && message.request.is_some();
    let has_pictures = !message.image_paths.is_empty();
    let press = match action.kind {
        ActionKind::PauseQueue => {
            Press::Paused(action.param("paused").and_then(Value::as_bool) == Some(true))
        }
        ActionKind::RemoveQueue if action.param("edit") == Some(&Value::Bool(true)) => {
            // As on a row gxserver has (`actions::remove_queue`).
            if has_pictures && !state.session.queue_paused {
                state
                    .core
                    .fail(crate::composer::actions::PICTURES_NOT_EDITED, None);
                return Some(Vec::new());
            }
            if editing(state) {
                return Some(Vec::new());
            }
            Press::Edit
        }
        ActionKind::RemoveQueue => Press::Delete,
        ActionKind::SendQueue => Press::SendNow,
        _ => return Some(Vec::new()),
    };
    remember(state, &name, press);
    if call_is_out {
        return Some(tell(state, &name));
    }
    Some(Vec::new())
}

/// Whether an Edit is under way: it holds the only copy of its message, so there is one at a time.
pub(crate) fn editing(state: &ChatState) -> bool {
    state.composer.queue_edit.is_some()
        || (state.composer.queue_early.presses.iter()).any(|early| early.press == Press::Edit)
}

/// The queue call has left without the press, so a call named by the message follows it. gxserver
/// keeps one that overtakes the message.
fn tell(state: &mut ChatState, name: &str) -> Vec<Effect> {
    let presses = &mut state.composer.queue_early.presses;
    let Some(early) = presses.iter_mut().find(|early| early.name == name) else {
        return Vec::new();
    };
    let holds = early.press.holds();
    if std::mem::replace(&mut early.told, holds) == holds {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    (state.composer.queue_early.calls).push((request_id, name.to_string()));
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::UpdateSessionChatQueuedPrompt,
        params: Box::new(json!({ "sendRequestId": name, "paused": holds })),
    }]
}

/// The queue call of the message `name` leaves now: it carries the pause.
pub(crate) fn mark(state: &mut ChatState, name: Option<&str>, params: &mut Value) {
    let presses = &mut state.composer.queue_early.presses;
    let Some(early) = name.and_then(|name| presses.iter_mut().find(|early| early.name == name))
    else {
        return;
    };
    early.told = early.press.holds();
    if early.told {
        params["paused"] = json!(true);
    }
}

/// gxserver answered the queue call of the message `name`.
pub(crate) fn queued(state: &mut ChatState, name: Option<&str>, answer: &Value) {
    let (Some(name), Some(id)) = (name, answer["prompt"]["id"].as_str()) else {
        return;
    };
    let names = &mut state.composer.queue_early.names;
    names.retain(|(known, _)| known != id);
    names.push((id.to_string(), name.to_string()));
    let excess = names.len().saturating_sub(NAMES);
    names.drain(..excess);
}

/// The answer to one of [`tell`]'s calls. A refusal says nothing by itself: an older gxserver has no
/// such call, and the press still runs on the real row.
pub(crate) fn settle_call(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    let calls = &mut state.composer.queue_early.calls;
    let at = calls.iter().position(|(call, _)| *call == request_id)?;
    calls.remove(at);
    match outcome {
        RpcOutcome::Ok { result } => {
            let version = result.get("queueVersion").and_then(Value::as_u64);
            if let (Some(queue), true) = (
                result.get("queue").and_then(Value::as_array),
                version.is_some(),
            ) {
                crate::session::apply::apply_server_queue_versioned(state, queue, version, true);
            }
        }
        RpcOutcome::Err { .. } => state.core.claim_refusal(),
    }
    state.core.request_publish();
    Some(Vec::new())
}

/// The message's computer is offline. One that was not pressed away or paused is held for it and
/// goes to the agent when it is back; this one must not.
pub(crate) fn keep_from_agent(state: &mut ChatState, context: &ChatContext) -> Option<Vec<Effect>> {
    let name = state
        .composer
        .submitting
        .as_ref()?
        .send_request_id
        .clone()?;
    let press = press_on(state, &name).filter(|press| press.holds())?;
    if press == Press::Paused(true) {
        // This device keeps it, still paused (`session/computer.rs`, `hold`).
        if crate::session::computer::keeps_here(state) {
            return None;
        }
        let reason = format!(
            "{} is offline. It stays here until you press Retry, and is paused there then.",
            crate::session::computer::name(state)
        );
        return crate::composer::delivery::keep_unsent(state, context, &reason, None)
            .then(Vec::new);
    }
    let submission = state.composer.submitting.take()?;
    // A call with it may have arrived: as a row, its Remove or Edit asks the computer to take it
    // back ([`advance`]).
    if submission.tried && crate::session::computer::remote(state).is_some() {
        let reason =
            crate::composer::delivery_words::cant_reach(&crate::session::computer::name(state));
        return Some(crate::composer::send::keep_as_row(
            state, context, submission, &reason,
        ));
    }
    crate::composer::attaching::release(state, submission.attaching.as_ref());
    let mut effects: Vec<Effect> =
        (crate::composer::unsend::drop_copy(state, submission.unsend.clone()))
            .into_iter()
            .collect();
    if press == Press::Edit {
        let id = submission.send_request_id.as_deref().unwrap_or_default();
        crate::composer::unsend::hand_to_box(state, id, submission.typed_text());
        effects.push(crate::composer::send::submission_failed(
            submission.mode,
            submission.typed_text(),
        ));
    }
    state.core.request_publish();
    Some(effects)
}

/// Runs the presses whose message has a row now, and forgets those whose message went back to the
/// chat box.
pub(crate) fn advance(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    for early in state.composer.queue_early.presses.clone() {
        let name = early.name.as_str();
        // Its own call says first whether gxserver could still hold it.
        if (state.composer.queue_early.calls.iter()).any(|(_, called)| called == name) {
            continue;
        }
        if let Some(id) = row_id(state, name) {
            forget(state, name);
            effects.extend(carry_out(state, context, early.press, &id));
            continue;
        }
        let waits = submission(state, name).is_some()
            || (state.composer.unsend.waiting.iter()).any(|waiting| waiting.id == name);
        if waits {
            continue;
        }
        let unsent = (state.composer.unsent.iter())
            .find(|unsent| unsent.send_request_id.as_deref() == Some(name))
            .map(|unsent| {
                format!(
                    "{}{}",
                    crate::composer::delivery::UNSENT_PROMPT_PREFIX,
                    unsent.echo.id
                )
            });
        match (early.press, unsent) {
            // Its Retry queues it paused.
            (Press::Paused(true), Some(_)) => continue,
            (Press::Delete, Some(row)) => {
                effects.extend(crate::composer::delivery::remove_unsent(
                    state, context, &row,
                ));
            }
            (Press::Edit, Some(row)) => {
                effects.extend(crate::composer::delivery::edit_unsent(state, context, &row));
            }
            _ => {}
        }
        forget(state, name);
    }
    effects
}

fn forget(state: &mut ChatState, name: &str) {
    (state.composer.queue_early.presses).retain(|early| early.name != name);
    state.core.request_publish();
}

fn run(
    state: &mut ChatState,
    context: &ChatContext,
    mut action: UserAction,
    id: &str,
) -> Vec<Effect> {
    action.params.insert("promptId".to_string(), json!(id));
    crate::composer::actions::handle(state, &action, context)
}

fn action(kind: ActionKind, param: Option<(&str, bool)>) -> UserAction {
    let mut action = UserAction::new(kind);
    if let Some((name, value)) = param {
        action.params.insert(name.to_string(), json!(value));
    }
    action
}

/// The press, on the row gxserver has.
fn carry_out(state: &mut ChatState, context: &ChatContext, press: Press, id: &str) -> Vec<Effect> {
    let row = rows(state).iter().find(|row| field(row, "id") == id);
    let paused = row.map(|row| row.get("paused").and_then(Value::as_bool));
    let going = row.is_none_or(|row| field(row, "state") == "sending");
    match press {
        Press::Paused(false) | Press::SendNow if going => Vec::new(),
        Press::Paused(true) if going => vec![too_late("pause")],
        Press::Delete if going => vec![too_late("delete")],
        Press::Edit if going => vec![too_late("edit")],
        Press::Paused(want) => match paused.flatten() {
            Some(is) if is == want => Vec::new(),
            Some(_) => run(
                state,
                context,
                action(ActionKind::PauseQueue, Some(("paused", want))),
                id,
            ),
            None if want => {
                state.core.fail(CANNOT_PAUSE, None);
                Vec::new()
            }
            None => Vec::new(),
        },
        Press::Delete => run(state, context, action(ActionKind::RemoveQueue, None), id),
        Press::Edit => {
            let edit = action(ActionKind::RemoveQueue, Some(("edit", true)));
            let effects = run(state, context, edit, id);
            if effects.is_empty() && paused.flatten() == Some(true) {
                // It could not be edited, so it waits its turn again.
                let resume = action(ActionKind::PauseQueue, Some(("paused", false)));
                return run(state, context, resume, id);
            }
            effects
        }
        Press::SendNow => run(state, context, action(ActionKind::SendQueue, None), id),
    }
}

/// A gxserver from before a waiting message could be paused.
const CANNOT_PAUSE: &str =
    "This message can't be paused. Update Ghostex on the computer this chat runs on.";

/// The words Unsend has for the same.
fn too_late(what: &str) -> Effect {
    Effect::Toast {
        level: "error".to_string(),
        message: format!("Too late to {what}. The agent already has this message."),
    }
}
