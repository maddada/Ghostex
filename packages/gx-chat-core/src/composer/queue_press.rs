//! What Delete, Pause and Send now on a waiting message show from the press until gxserver answers.
//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User, on the page "What else can feel instant", picked "Act on a waiting message": Delete removes it, Send now moves it into the chat and Pause marks it paused, all on the press. If gxserver refuses, the message is back in its old place with the reason. Before, each waited for gxserver's answer, half a second and more on another computer.
//!
//! A press is drawn onto every queue gxserver sends until its own answer is in ([`project`]), so an
//! update from before the press can't undo it, and a refusal only has to stop drawing it.

use serde_json::{json, Value};

use crate::state::{ChatContext, ChatState, PendingSend};

/// What a paused row's status chip says, and its tooltip. gxserver words its rows with these too
/// (server/src/session_chat_queue.rs), so a press reads the same before and after its answer.
pub const PAUSED_WAIT_REASON: &str = "This stays at the bottom of the queue until you resume it.";
pub const PAUSED_WAIT_LABEL: &str = "Paused";

/// The same for a message held back by an earlier one that was not sent (`held_behind_failed` there).
pub const BEHIND_FAILED_WAIT_REASON: &str =
    "An earlier message wasn’t sent. Retry or remove it to send this one.";
pub const BEHIND_FAILED_WAIT_LABEL: &str = "Held back";

/// The labels of a message that only waits for the turn to end (server/src/session_chat_queue_runtime/wait_reason.rs).
pub const WORKING_WAIT_LABEL: &str = "Agent working";
pub const SETTLING_WAIT_LABEL: &str = "Finishing reply";

/// A queue call on its way to gxserver.
///
/// Every one answers with the whole authoritative queue, so the answer replaces the strip rather
/// than patching it (`crate::composer::send::settle_queue_mutation`).
#[derive(Clone, Debug, PartialEq)]
pub struct QueueMutation {
    pub request_id: u64,
    /// The row a remove takes out, Edit's included.
    pub removed: Option<String>,
    pub press: Option<QueuePress>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueuePress {
    prompt_id: String,
    shows: Shows,
}

#[derive(Clone, Debug, PartialEq)]
enum Shows {
    /// The row is gone, and so are its bubbles, kept here for a refusal.
    Deleted(Vec<PendingSend>),
    Paused(bool),
    /// A failed row waits again.
    Retried,
    /// Edit: its words are on their way back to the chat box, and gxserver says whether the agent
    /// had them already, so the row stays until then.
    TakenBack,
    /// The row is on its way, with the bubble drawn for it when it had none.
    Sending(Option<String>),
    /// The whole queue in the order it was dragged into; no row of its own.
    Ordered(Vec<String>),
}

pub fn delete(state: &mut ChatState, prompt_id: &str) -> QueuePress {
    let (gone, kept) = std::mem::take(&mut state.pending.sends)
        .into_iter()
        .partition(|entry| entry.queued_prompt_id.as_deref() == Some(prompt_id));
    state.pending.sends = kept;
    press(prompt_id, Shows::Deleted(gone))
}

pub fn reorder(order: Vec<String>) -> QueuePress {
    press("", Shows::Ordered(order))
}

pub fn pause(prompt_id: &str, paused: bool) -> QueuePress {
    press(prompt_id, Shows::Paused(paused))
}

pub fn retry(prompt_id: &str) -> QueuePress {
    press(prompt_id, Shows::Retried)
}

pub fn take_back(prompt_id: &str) -> QueuePress {
    press(prompt_id, Shows::TakenBack)
}

pub fn send_now(state: &mut ChatState, context: &ChatContext, prompt_id: &str) -> QueuePress {
    let row = state
        .session
        .queue_prompts
        .iter()
        .flatten()
        .find(|row| id(row) == Some(prompt_id));
    let text = row
        .and_then(|row| row.get("text").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string();
    let images: Vec<String> = row
        .and_then(|row| row.get("imagePaths").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|path| path.as_str().map(str::to_string))
        .collect();
    let drawn = state
        .pending
        .sends
        .iter()
        .any(|entry| entry.queued_prompt_id.as_deref() == Some(prompt_id));
    // A command is not recorded as a message of the user's, so its bubble would never end: it says
    // that it is going out where it waits.
    let command = text.trim_start().starts_with(['/', '!']);
    let bubble =
        (!drawn && !command && !(text.trim().is_empty() && images.is_empty())).then(|| {
            let bubble = crate::session::sends::begin_send(state, context, &text, &images);
            crate::session::sends::adopt_queued_prompt_id(state, &bubble, prompt_id);
            bubble
        });
    press(prompt_id, Shows::Sending(bubble))
}

fn press(prompt_id: &str, shows: Shows) -> QueuePress {
    QueuePress {
        prompt_id: prompt_id.to_string(),
        shows,
    }
}

fn id(row: &Value) -> Option<&str> {
    row.get("id").and_then(Value::as_str)
}

/// `queue` as the chat shows it: gxserver's rows with every unanswered press on them.
pub(crate) fn project(state: &ChatState, queue: &[Value]) -> Vec<Value> {
    let mut rows = queue.to_vec();
    let presses = state.composer.queue_mutations.iter();
    for press in presses.filter_map(|mutation| mutation.press.as_ref()) {
        if let Shows::Ordered(order) = &press.shows {
            // Rows it does not know came after the drag and stay behind the others.
            let place = |row: &Value| order.iter().position(|known| id(row) == Some(known));
            rows.sort_by_key(|row| place(row).unwrap_or(order.len()));
            continue;
        }
        let Some(at) = rows
            .iter()
            .position(|row| id(row) == Some(press.prompt_id.as_str()))
        else {
            continue;
        };
        match &press.shows {
            Shows::Deleted(_) => {
                rows.remove(at);
            }
            Shows::Sending(_) => {
                rows[at]["state"] = json!("sending");
                // What it waited for no longer holds it.
                if let Some(row) = rows[at].as_object_mut() {
                    row.remove("waitReason");
                    row.remove("waitLabel");
                }
            }
            Shows::Retried => {
                rows[at]["state"] = json!("queued");
                if let Some(row) = rows[at].as_object_mut() {
                    row.remove("errorMessage");
                    row.remove("waitReason");
                    row.remove("waitLabel");
                }
            }
            Shows::TakenBack => rows[at]["waitLabel"] = json!("Back to the chat box\u{2026}"),
            // Drawn above.
            Shows::Ordered(_) => {}
            // gxserver has it already, in the place it gave the row.
            Shows::Paused(paused) if (rows[at]["paused"] == true) == *paused => {}
            Shows::Paused(paused) => {
                // gxserver keeps the paused rows below the others; a row it moves goes last of
                // its own kind.
                let mut row = rows.remove(at);
                row["paused"] = json!(paused);
                if let Some(row) = row.as_object_mut() {
                    row.remove("waitReason");
                    row.remove("waitLabel");
                    if *paused {
                        row.insert("waitReason".into(), json!(PAUSED_WAIT_REASON));
                        row.insert("waitLabel".into(), json!(PAUSED_WAIT_LABEL));
                    }
                }
                let to = if *paused {
                    rows.len()
                } else {
                    rows.iter()
                        .position(|row| row["paused"] == true)
                        .unwrap_or(rows.len())
                };
                rows.insert(to, row);
            }
        }
    }
    rows
}

/// Whether row `prompt_id` is already sent or deleted here, so another press must not send it a
/// second time or take it from under the first. An Edit does not count: its row still shows, and
/// if the answer got lost its other buttons must go on working. gxserver refuses a press on a row
/// that has left the queue.
pub(crate) fn leaves(state: &ChatState, prompt_id: &str) -> bool {
    let presses = state.composer.queue_mutations.iter();
    presses
        .filter_map(|mutation| mutation.press.as_ref())
        .any(|press| {
            press.prompt_id == prompt_id
                && matches!(press.shows, Shows::Deleted(_) | Shows::Sending(_))
        })
}

/// Whether a delete on its way takes the answers to this form or page.
pub(crate) fn deletes_answers(state: &ChatState, page_id: &str) -> bool {
    let presses = state.composer.queue_mutations.iter();
    presses
        .filter_map(|mutation| match &mutation.press.as_ref()?.shows {
            Shows::Deleted(bubbles) => Some(bubbles),
            _ => None,
        })
        .flatten()
        .flat_map(|bubble| crate::transcript::page_answers::answers_page_ids(&bubble.text))
        .any(|answered| answered == page_id)
}

/// An answer older than the queue the chat holds: only its own press ends, and the row it took out.
pub(crate) fn redraw(state: &mut ChatState, removed: Option<&str>) {
    if let (Some(removed), Some(known)) = (removed, &mut state.session.server_queue_prompts) {
        known.retain(|row| id(row) != Some(removed));
    }
    show(state);
}

/// Draws the presses onto the queue the chat already holds, before the call goes out.
pub fn show(state: &mut ChatState) {
    let Some(shown) = (*state.session.queue_prompts).clone() else {
        return;
    };
    // What a refusal goes back to.
    let known = state.session.server_queue_prompts.get_or_insert(shown);
    let known = known.clone();
    *state.session.queue_prompts = Some(project(state, &known));
    crate::questions::inline_answers::on_server_queue_prompts(state);
    state.messages.new_composition_identity();
    state.core.request_publish();
}

/// The press is answered. The bubbles a delete took are back first: what follows a delete that
/// went through reads them, and one that did not keeps them.
pub(crate) fn answered(state: &mut ChatState, press: &QueuePress) {
    if let Shows::Deleted(bubbles) = &press.shows {
        state.pending.sends.extend(bubbles.iter().cloned());
    }
}

/// gxserver's queue is adopted. A message that still waits in it did not go into the chat after
/// all, so it leaves the chat and its row shows again, with the reason gxserver gives.
pub(crate) fn settled(state: &mut ChatState, press: &QueuePress) {
    let Shows::Sending(Some(bubble)) = &press.shows else {
        return;
    };
    let waits = state.session.queue_prompts.iter().flatten().any(|row| {
        id(row) == Some(press.prompt_id.as_str()) && row["state"].as_str() != Some("sending")
    });
    if waits {
        crate::session::sends::drop_send(state, bubble);
    }
}
