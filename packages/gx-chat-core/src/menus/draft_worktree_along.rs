//! What the user still writes while the first message of a new chat makes its worktree goes on with
//! the chat: the DECISION is in server/src/server/worktree_ops/draft_move_messages.rs, which takes
//! the messages. Here their bubbles and the half-typed text follow to the new chat, and a move that
//! fails gives everything back to this chat box.

use serde_json::{json, Value};

use crate::composer::actions::delete_waiting;
use crate::composer::queue::DraftVersion;
use crate::composer::storage::{draft_key, encode_stored_draft, StoredDraftRecord};
use crate::effect::Effect;
use crate::menus::draft_worktree::MoveStatus;
use crate::state::{ChatContext, ChatState};

/// Whether a message sent now goes along with the running move.
pub fn goes_along(state: &ChatState) -> bool {
    state.menus.draft_worktree.takes_messages && super::draft_worktree::moving(state)
}

/// Says so in the call that carries it, so a move that ended badly meanwhile keeps it too instead
/// of giving it to this draft's own agent.
pub fn mark(state: &ChatState, call: &mut Value) {
    if goes_along(state) {
        call["withMove"] = json!(true);
    }
}

/// Names the draft revision a start takes from the chat box, so its words don't stay behind there
/// as unsent text.
pub(crate) fn name_version(effects: &mut [Effect], version: Option<DraftVersion>) {
    for effect in effects {
        if let Effect::SendRpc { params, .. } = effect {
            if params["start"].is_object() {
                params["start"]["draftVersion"] = json!(version);
            }
        }
    }
}

/// A draft opened while its worktree is made, or after: this device was restarted or had let go of
/// it, or the first message was sent on another one. The chat goes on as if it had been there: it
/// follows the move, or gives the messages back that a failed one left in the queue.
pub(super) fn pick_up(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let tray = &state.menus.draft_worktree;
    if tray.picked_up || state.session.queue_prompts.is_none() {
        return Vec::new();
    }
    let Some(answer) = tray.answer.clone() else {
        return Vec::new();
    };
    state.menus.draft_worktree.picked_up = true;
    let running = super::draft_worktree::move_status(&answer)
        .filter(|(_, value)| value["takesMessages"] == json!(true));
    match &running {
        Some((status, value)) if status == "creating" => {
            let label = value["label"].as_str().unwrap_or_default().to_string();
            state.menus.draft_worktree.status = Some(MoveStatus::Creating { label });
            state.core.request_render();
        }
        Some((status, _)) if status == "done" => {}
        // Failed, or a restart of gxserver ended it. Without a message left there is nothing to say.
        _ if !held_rows(state).is_empty() => {}
        _ => return Vec::new(),
    }
    super::draft_worktree::follow(state, context, &answer)
}

/// The messages a move holds in this draft's queue: `(id, text)`, oldest first.
fn held_rows(state: &ChatState) -> Vec<(String, String)> {
    state
        .session
        .queue_prompts
        .iter()
        .flatten()
        .filter(|row| row["startupSend"] == json!(true) && row["paused"] == json!(true))
        .filter_map(|row| {
            Some((
                row.get("id")?.as_str()?.to_string(),
                row.get("text")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

/// How often a message that was sent is waited for before a failed move gives back what is there.
const MAX_WAITED_READS: u32 = 5;

/// The move ended, but a message of this chat or a picture in its box is still on its way. Both are
/// waited for, so what follows has all of it: `Some` until then. A move that `gives_back` also waits
/// until this chat sees the rows of its messages, which hold their words.
pub(super) fn still_leaving(
    state: &mut ChatState,
    context: &ChatContext,
    gives_back: bool,
) -> Option<Vec<Effect>> {
    if !goes_along(state) {
        return None;
    }
    // What waits out its Unsend goes now: behind the first message in the new chat's queue it can
    // still be taken back.
    let effects = crate::composer::unsend::send_now(state, context, None);
    let composer = &state.composer;
    let leaving = composer.submitting.is_some()
        || !composer.waiting.is_empty()
        || !composer.unsend.waiting.is_empty()
        || composer.pending_attachments > 0
        || gives_back && rows_missing(state);
    (leaving || !effects.is_empty()).then_some(effects)
}

fn rows_missing(state: &mut ChatState) -> bool {
    let rows = held_rows(state);
    let sent = state
        .pending
        .sends
        .iter()
        .filter_map(|entry| entry.queued_prompt_id.as_ref())
        .chain(state.menus.draft_worktree.first_row.as_ref());
    let missing = sent
        .into_iter()
        .any(|id| rows.iter().all(|row| &row.0 != id));
    let waited = &mut state.menus.draft_worktree.waited_reads;
    *waited += u32::from(missing);
    missing && *waited <= MAX_WAITED_READS
}

/// The move is done: `to` gets the bubbles of what was sent and the text of the chat box, both there
/// on its first frame, and `finish` tells gxserver the text as it is now.
pub(super) fn hand_over(
    state: &mut ChatState,
    context: &ChatContext,
    to: (&str, &str),
    first_prompt: Option<String>,
    finish: &mut Value,
) -> Vec<Effect> {
    let first = state
        .menus
        .draft_worktree
        .drawn
        .as_ref()
        .and_then(|drawn| drawn.pending_id.clone());
    let mut bubbles: Vec<(String, Option<String>)> =
        first.iter().cloned().zip([first_prompt]).collect();
    if state.menus.draft_worktree.takes_messages {
        bubbles.extend(
            state
                .pending
                .sends
                .iter()
                .filter(|entry| Some(&entry.id) != first.as_ref())
                .map(|entry| (entry.id.clone(), entry.queued_prompt_id.clone())),
        );
    }
    let bubbles = crate::composer::unsend::hand_over(state, to.0, to.1, &bubbles);
    let text = hand_over_text(state, context, to, finish);
    bubbles.into_iter().chain(text).collect()
}

/// The half-typed text, under the identity it has: gxserver and the new chat hold one draft, not
/// two that compete.
fn hand_over_text(
    state: &ChatState,
    context: &ChatContext,
    to: (&str, &str),
    finish: &mut Value,
) -> Option<Effect> {
    let version = state.composer.version.clone()?;
    let text = state.composer.text.clone();
    let secret = crate::composer::draft_sync::keeps_out_of_drafts(&text);
    if !secret {
        finish["typed"] = json!({ "content": text, "draftVersion": version });
    }
    if text.trim().is_empty() {
        return None;
    }
    let identity = &state.identity;
    let computer = identity
        .session_key
        .strip_suffix(&format!("{}:{}", identity.project_id, identity.session_id))?;
    let record = StoredDraftRecord {
        // A key never goes to disk (`composer/secret_like.rs`).
        text: if secret {
            crate::composer::secret_like::mask_key_fragments(&text).unwrap_or_default()
        } else {
            text
        },
        updated_at: Some(context.now_millis() as f64),
        version: Some(version),
        submitted: false,
        parked: false,
    };
    Some(Effect::WriteStorage {
        key: draft_key(&format!("{computer}{}:{}", to.0, to.1)),
        value: Some(encode_stored_draft(&record)),
        durable: true,
    })
}

/// The move is done, and gxserver left this chat open: someone prompted it in its own terminal
/// meanwhile, so it is a chat of its own (`ownChat`). What was sent into the move is in the new chat;
/// what is sent from now on is for this one.
pub(super) fn let_go(state: &mut ChatState) {
    let gone: Vec<String> = state
        .pending
        .sends
        .iter()
        .map(|send| send.id.clone())
        .collect();
    for id in gone {
        crate::session::sends::drop_send(state, &id);
    }
    let tray = &mut state.menus.draft_worktree;
    tray.status = None;
    tray.drawn = None;
    tray.takes_messages = false;
    tray.first_row = None;
    // The tray doesn't come back, and the finished move isn't followed again.
    tray.sent = true;
    tray.picked_up = true;
    state.core.request_render();
}

/// The move failed: the words of everything that was sent, in order. gxserver's rows and the bubbles
/// go.
pub(super) fn take_back(state: &mut ChatState) -> (Vec<String>, Vec<Effect>) {
    let rows = held_rows(state);
    let message = state.menus.draft_worktree.message.take();
    // An older gxserver has no row of the first message, and one may not have arrived here yet.
    let first_row = state.menus.draft_worktree.first_row.take();
    let first_is_here = first_row
        .as_ref()
        .is_some_and(|first| rows.iter().any(|row| &row.0 == first));
    let mut texts = Vec::new();
    let mut effects = Vec::new();
    if !first_is_here {
        texts.extend(message);
        effects.extend(first_row.iter().flat_map(|row| delete_waiting(state, row)));
    }
    for (prompt_id, text) in rows {
        effects.extend(delete_waiting(state, &prompt_id));
        texts.push(text);
    }
    let (waiting, dropped) = crate::composer::unsend::take_all_back(state);
    texts.extend(waiting);
    effects.extend(dropped);
    texts.retain(|text| !text.trim().is_empty());
    (texts, effects)
}
