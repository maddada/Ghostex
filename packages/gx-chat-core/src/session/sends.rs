//! Sending, interrupting, and the keystroke dispatch: the half of those actions that belongs to
//! family a.
//!
//! Ported from `send`, `sendKey` and `interrupt` in
//! `packages/shared/session-chat-controller/controller.ts`. The composer (family d) owns the draft,
//! the classification of what the user typed, and the gxserver call; what it must NOT do is push
//! into `state.pending` itself, because the echo's boundary, its occurrence and the marker's
//! retirement snapshot are the pending matcher's rules. These are the functions it calls instead.
//!
//! Every one of them is pure state: no effect is emitted here, so the caller keeps its own
//! `Effect::SendRpc` and decides what to do when the call fails.

use crate::session::app_commands::local_command_identities;
use crate::session::composition::compaction_records;
use crate::session::constants::{
    INTERRUPT_MARKER_COMMAND, INTERRUPT_MARKER_LABEL, PENDING_ID_PREFIX, PENDING_SEND_LIMIT,
};
use crate::session::markers::append_marker;
use crate::session::pending::assign_occurrence;
use crate::session::working::is_working;
use crate::state::{CardSend, ChatContext, ChatState, CommandMarker, PendingSend};

/// `nextSessionChatPendingSendId(now)`: `${now}-${counter}`.
///
/// One counter for echoes and markers alike, because the TypeScript's was a module variable both
/// called. Here it is state, so the ids are deterministic and the core needs no random source.
pub fn next_pending_send_id(state: &mut ChatState, now_ms: i64) -> String {
    state.pending.send_counter += 1;
    format!("{now_ms}-{}", state.pending.send_counter)
}

/// Records the optimistic echo of a chat send and answers its id.
///
/// The boundary fields are frozen here rather than at match time: `sentWhileWorking` decides
/// whether the echo reads as a new turn or as a row the agent's own queue is holding, and the
/// `after…` pair is what the matcher measures a later transcript row against.
pub fn begin_send(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    image_paths: &[String],
) -> String {
    if let Some(id) = take_leaving_card(state, text) {
        return id;
    }
    let working = is_working(state);
    let now = context.now_millis();
    let after_message_id = state.messages.list.last().map(|message| message.id.clone());
    // CDXC:SessionChat 2026-10-17 WHY: the first send of an empty chat (a new draft) had only the local send time as its boundary, and transcript stamps come off the agent's host clock. A Windows host 29 s behind the Mac whose web page sent the message recorded the prompt "before" it was sent, so the echo never matched and a second copy waited under the reply with a spinner until a reload. An empty chat has nothing earlier to confuse the echo with, so every row counts, the same skew-proof rule `begin_command_marker` follows.
    let after_message_timestamp = match state.messages.list.last() {
        Some(message) => message.timestamp,
        None => Some(i64::MIN),
    };
    let id = next_pending_send_id(state, now);
    let entry = PendingSend {
        id: id.clone(),
        queued_prompt_id: None,
        startup_delivery: None,
        text: text.to_string(),
        image_paths: image_paths.to_vec(),
        sent_at_ms: now,
        after_message_id,
        after_message_timestamp,
        matching_occurrence: None,
        matching_after_timestamp: None,
        sent_while_working: working && !steers_into_running_turn(state),
        shell_command: false,
        left_queue_at_ms: None,
        awaiting_attachments: false,
        card: None,
    };
    let entry = assign_occurrence(&state.pending.sends, entry);
    state.pending.sends.push(entry);
    if state.pending.sends.len() > PENDING_SEND_LIMIT {
        state.pending.sends = state
            .pending
            .sends
            .split_off(state.pending.sends.len() - PENDING_SEND_LIMIT);
    }
    id
}

/// The bubble of a reply given on an Inbox card, drawn at the press. `None` for a guest of a shared
/// chat, whose words reach the agent labelled with their name and so never match a bubble.
///
/// CDXC:SessionChat 2026-12-24 DECISION:
/// User: "when i click reply on a question card in the inbox of a chat then i see the card itself
/// goes away but the actual answer message that i send doesn't appear in the chat transcript for
/// like 5 secs pls fix this one". The message shows in the chat on the press, as one from the chat
/// box does. A refused one leaves the chat again, and its words come back in the Reply box.
pub fn begin_card_reply(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
) -> Option<String> {
    if crate::extras::collab::is_guest(state) {
        return None;
    }
    let id = begin_send(state, context, text, &[]);
    set_card(state, &id, Some(CardSend::OnItsWay));
    state.core.request_publish();
    Some(id)
}

fn set_card(state: &mut ChatState, pending_id: &str, card: Option<CardSend>) {
    let sends = &mut state.pending.sends;
    if let Some(entry) = sends.iter_mut().find(|entry| entry.id == pending_id) {
        entry.card = card;
    }
    state.messages.new_composition_identity();
}

/// gxserver put an answer into other words than its bubble has: the chat will record those.
fn reword_card(state: &mut ChatState, pending_id: &str, text: &str) {
    let sends = &mut state.pending.sends;
    if let Some(entry) = sends.iter_mut().find(|entry| entry.id == pending_id) {
        if entry.text != text {
            entry.text = text.to_string();
            state.messages.new_composition_identity();
        }
    }
}

/// The bubble of an answer that waits behind its Undo (`extras/inbox_catch_up/held.rs`), drawn at
/// the press like any other.
///
/// CDXC:Inbox 2026-12-28 WHY: since every answer from the Inbox waits as long as Unsend is set to,
/// its bubble was drawn when the wait was over: five seconds after the press for this user, on any
/// connection. It is the same bubble all the way, so nothing moves when the answer leaves.
pub fn hold_card(state: &mut ChatState, context: &ChatContext, text: &str) -> Option<String> {
    let id = begin_card_reply(state, context, text)?;
    hold_send(state, &id);
    set_card(state, &id, Some(CardSend::Undoable));
    Some(id)
}

/// Runs `send`, the sending of an answer whose Undo is over, with its bubbles there for it to take
/// over. Also returns the ones it did not take: nothing was sent for those.
pub fn release_cards<T>(
    state: &mut ChatState,
    bubbles: &[String],
    send: impl FnOnce(&mut ChatState) -> T,
) -> (T, Vec<String>) {
    state.pending.leaving_cards = bubbles.to_vec();
    let sent = send(state);
    (sent, std::mem::take(&mut state.pending.leaving_cards))
}

/// A waiting bubble whose answer went out as gxserver's copy of it: an echo like any other now.
pub fn card_went(state: &mut ChatState, pending_id: &str) {
    let sends = &state.pending.sends;
    let Some(entry) = sends.iter().find(|entry| entry.id == pending_id) else {
        return;
    };
    let text = entry.text.clone();
    set_card(state, pending_id, None);
    update_attaching_send(state, pending_id, &text, true);
    state.core.request_publish();
}

/// A waiting bubble whose answer gxserver sends itself, now that its Undo is over: on its way until
/// gxserver says so ([`settle_card_reply`]), so whatever brings its words first, the queue or the
/// transcript, takes it over.
pub(crate) fn card_left(state: &mut ChatState, pending_id: &str) {
    card_went(state, pending_id);
    set_card(state, pending_id, Some(CardSend::OnItsWay));
}

/// The waiting bubble that says `text`, which has now left.
fn take_leaving_card(state: &mut ChatState, text: &str) -> Option<String> {
    let sends = &state.pending.sends;
    let at = state
        .pending
        .leaving_cards
        .iter()
        .position(|id| (sends.iter()).any(|entry| entry.id == *id && entry.text == text))?;
    let id = state.pending.leaving_cards.remove(at);
    card_went(state, &id);
    Some(id)
}

/// Whether a message of the user's with exactly these words is in the chat or on its way into it.
pub fn chat_shows(state: &ChatState, text: &str) -> bool {
    use crate::session::text::normalize_pending_text;
    let words = normalize_pending_text(text);
    let composed = state
        .messages
        .composed
        .iter()
        .filter(|message| {
            // The bubble the send is about to take over is not the message itself.
            let echo = message.id.strip_prefix(PENDING_ID_PREFIX);
            !echo.is_some_and(|id| {
                state
                    .pending
                    .leaving_cards
                    .iter()
                    .any(|leaving| leaving == id)
            })
        })
        .filter(|message| matches!(message.role, ghostex_gx_protocol::ChatRole::User));
    let said = composed.flat_map(|message| message.blocks.iter()).any(|block| {
        matches!(block, ghostex_gx_protocol::ChatBlock::Text { text } if normalize_pending_text(text) == words)
    });
    let pending = &state.pending;
    said || (pending.sends.iter())
        .filter(|entry| !pending.leaving_cards.contains(&entry.id))
        .any(|entry| normalize_pending_text(&entry.text) == words)
}

/// gxserver answered the message `begin_card_reply` drew: a delivered one stays until the
/// transcript carries it, in the words gxserver gave it (`message`), a refused one goes.
pub fn settle_card_reply(
    state: &mut ChatState,
    pending_id: &str,
    answer: Result<&serde_json::Value, ()>,
) {
    match answer {
        Ok(result) => {
            if let Some(words) = result["message"].as_str().filter(|words| !words.is_empty()) {
                reword_card(state, pending_id, words);
            }
            // Without its row's id, the row is still found by the words.
            if let Some(queued) = result["queuedPromptId"].as_str() {
                set_card(state, pending_id, None);
                adopt_queued_prompt_id(state, pending_id, queued);
            }
        }
        Err(()) => drop_send(state, pending_id),
    }
    state.core.request_publish();
}

/// The bubble of a message a press somewhere else in the chat sends as call `request_id` (Mention
/// and Restart on a page being built, Mark answered). [`settle_press_message`] ends it.
pub fn begin_press_message(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    text: &str,
) {
    if let Some(bubble) = begin_card_reply(state, context, text) {
        state.pending.press_messages.insert(request_id, bubble);
    }
}

pub fn settle_press_message(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&serde_json::Value, ()>,
) {
    if let Some(bubble) = state.pending.press_messages.remove(&request_id) {
        settle_card_reply(state, &bubble, answer);
    }
}

/// CDXC:SessionChat 2026-10-22 WHY:
/// Codex takes a message sent while it works into the running turn instead of queueing it: live on 2026-10-22, Codex 0.163 recorded the chat's mid-turn send as a `UserMessage` of that turn about a second after the send, and its queued-message preview never appeared. So the echo is not marked queued and carries no play button ("Queued, click to interrupt and send"): its Escape could only interrupt the turn now answering the message (the 2026-10-22 DECISION in server/src/session_chat_send/queued_prompt_escape.rs).
pub(crate) fn steers_into_running_turn(state: &ChatState) -> bool {
    crate::extras::agents::transcript_agent([state.session.agent.as_deref(), None]) == Some("codex")
}

/// CDXC:SessionChat 2026-12-20 WHY: Native Antigravity records a mid-turn prompt as USER_INPUT
/// in the running turn. On cancellation there may never be a reply to retire its echo (#1908).
/// Keep the words until the transcript catches up, but they neither start a new turn nor sit
/// in a terminal queue that Play can release with Escape.
pub(super) fn native_antigravity_follow_up(state: &ChatState, send: &PendingSend) -> bool {
    send.sent_while_working
        && state.session.is_native()
        && send.queued_prompt_id.is_none()
        && send.startup_delivery.is_none()
        && !send.awaiting_attachments
        && crate::extras::agents::transcript_agent([state.session.agent.as_deref(), None])
            == Some("antigravity")
}

/// A `!` shell line's echo. Claude and Codex record the command as a shell row (folded into the
/// tool card by `fold_shell_commands`), so their echo is drawn as that card, still running: Claude
/// writes the row only once the command has finished, and an interactive `! aws login` would
/// otherwise show nothing at all while it waits. Other agents record the line as a plain prompt,
/// which the plain echo already matches.
pub fn begin_shell_command_send(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
) -> String {
    let id = begin_send(state, context, text, &[]);
    let records_shell_rows = matches!(
        crate::extras::agents::transcript_agent([state.session.agent.as_deref(), None]),
        Some("claude" | "codex")
    );
    if let Some(entry) = state.pending.sends.iter_mut().find(|entry| entry.id == id) {
        entry.shell_command = records_shell_rows;
    }
    id
}

/// The receipt named a queue row: the echo becomes that row's optimistic twin.
pub fn adopt_queued_prompt_id(state: &mut ChatState, pending_id: &str, queued_prompt_id: &str) {
    for entry in &mut state.pending.sends {
        if entry.id == pending_id {
            entry.queued_prompt_id = Some(queued_prompt_id.to_string());
        }
    }
    // `setPending((current) => current.map(...))`: a new array whether or not a row matched.
    state.messages.new_composition_identity();
}

/// The send failed: the echo goes, because nothing will ever replace it.
pub fn drop_send(state: &mut ChatState, pending_id: &str) {
    state.pending.sends.retain(|entry| entry.id != pending_id);
    // `setPending((current) => current.filter(...))`: a new array whether or not a row went.
    state.messages.new_composition_identity();
}

/// The echo of a send waiting for its pictures (`crate::composer::attaching`): its text as it
/// stands, and once `done` (its last picture is in and it is about to leave), an echo like any
/// other, whose occurrence is counted now, as if Enter had been pressed with the pictures in.
pub fn update_attaching_send(state: &mut ChatState, pending_id: &str, text: &str, done: bool) {
    let Some(at) = state
        .pending
        .sends
        .iter()
        .position(|entry| entry.id == pending_id)
    else {
        return;
    };
    let mut entry = state.pending.sends.remove(at);
    // Asked without this bubble, which would make an idle agent look busy.
    let working = is_working(state) && !steers_into_running_turn(state);
    entry.text = text.to_string();
    entry.awaiting_attachments = !done;
    entry.matching_occurrence = None;
    entry.matching_after_timestamp = None;
    if done {
        entry.sent_while_working = working;
        entry = assign_occurrence(&state.pending.sends, entry);
    }
    state.pending.sends.insert(at, entry);
    state.messages.new_composition_identity();
}

/// The bubble of a message waiting out its Unsend (`crate::composer::unsend`): it has not left, so
/// it is no transcript row's echo and no message of the agent's queue.
pub fn hold_send(state: &mut ChatState, pending_id: &str) {
    if let Some(entry) = state
        .pending
        .sends
        .iter_mut()
        .find(|entry| entry.id == pending_id)
    {
        entry.awaiting_attachments = true;
        entry.sent_while_working = false;
        entry.matching_occurrence = None;
        entry.matching_after_timestamp = None;
    }
    state.messages.new_composition_identity();
}

/// Drops every echo that became a queue row, for a queue row the user deleted.
pub fn drop_queued_send(state: &mut ChatState, queued_prompt_id: &str) {
    state
        .pending
        .sends
        .retain(|entry| entry.queued_prompt_id.as_deref() != Some(queued_prompt_id));
    state.messages.new_composition_identity();
}

/// Records the "Ran /x" marker for a catalog slash command and answers its stamp.
///
/// The two snapshots are the marker's whole retirement rule: the compactions already on record, so
/// a `/compact` marker retires against ITS OWN compaction rather than an earlier one, and the
/// server identities already visible, which is skew-proof where a timestamp is not.
pub fn begin_command_marker(state: &mut ChatState, context: &ChatContext, command: &str) -> i64 {
    let sent_at_ms = context.now_millis();
    let compaction_records_before = compaction_records(&state.messages.list);
    let identities: Vec<String> =
        local_command_identities(&state.session.app_commands, &state.messages.list)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
    let id = next_pending_send_id(state, sent_at_ms);
    let marker = CommandMarker {
        id,
        command: command
            .trim_matches(crate::session::text::is_js_space)
            .to_string(),
        sent_at_ms,
        label: None,
        compaction_records_before: Some(compaction_records_before),
        local_command_ids_before: identities,
    };
    state.pending.markers = append_marker(&state.pending.markers, marker);
    sent_at_ms
}

/// The command never reached the agent: its marker goes with it.
pub fn drop_command_marker(state: &mut ChatState, command: &str, sent_at_ms: i64) {
    let command = command
        .trim_matches(crate::session::text::is_js_space)
        .to_string();
    state
        .pending
        .markers
        .retain(|marker| marker.sent_at_ms != sent_at_ms || marker.command != command);
    // `setMarkers((current) => current.filter(...))`: a new array either way.
    state.messages.new_composition_identity();
}

/// Keystroke dispatch: a non-empty marker is recorded only after the write is accepted.
///
/// Multi-key setting adjustments pass an empty marker so their implementation keystrokes do not
/// become chat rows.
pub fn record_key_marker(state: &mut ChatState, context: &ChatContext, key: &str, label: &str) {
    if label
        .trim_matches(crate::session::text::is_js_space)
        .is_empty()
    {
        return;
    }
    let sent_at_ms = context.now_millis();
    let id = next_pending_send_id(state, sent_at_ms);
    let marker = CommandMarker {
        id,
        command: key.to_string(),
        sent_at_ms,
        label: Some(label.to_string()),
        compaction_records_before: None,
        local_command_ids_before: Vec::new(),
    };
    state.pending.markers = append_marker(&state.pending.markers, marker);
}

/// The local half of Escape, for the stop lane alone.
///
/// Answers whether a turn was actually interrupted, which is what the caller uses to decide between
/// the stop lane and a dialog's own cancel lane.
///
/// CDXC:SessionChat 2026-09-04 DECISION:
/// User: pressing Escape in the chat box must show an "Interrupted the agent" status row, because
/// the Escape goes to the terminal and nothing else tells the user it happened. The agent writes
/// its own interrupt row only for a turn cut off mid-response; a prompt it hands back leaves none.
pub fn begin_interrupt(state: &mut ChatState, context: &ChatContext) -> bool {
    if !is_working(state) {
        return false;
    }
    // Stop: suppress the spinner and drop optimistic echoes. The delayed server-side Enter may
    // never fire, so the echo would be a ghost bubble.
    state.session.interrupted = true;
    // Agent work Quiet: the stop outlives the flag, which clears once working settles.
    state.transcript_view.quiet_card = crate::session::working::stopped_at(state);
    // Native Antigravity has already taken the follow-up even if its transcript is late.
    let mut sends = std::mem::take(&mut state.pending.sends);
    // An answer from a card is no Enter that may never fire: it goes out, or waits behind its Undo.
    sends.retain(|send| send.card.is_some() || native_antigravity_follow_up(state, send));
    state.pending.sends = sends;
    state.messages.new_composition_identity();
    let sent_at_ms = context.now_millis();
    let id = next_pending_send_id(state, sent_at_ms);
    let marker = CommandMarker {
        id,
        command: INTERRUPT_MARKER_COMMAND.to_string(),
        sent_at_ms,
        label: Some(INTERRUPT_MARKER_LABEL.to_string()),
        compaction_records_before: None,
        local_command_ids_before: Vec::new(),
    };
    state.pending.markers = append_marker(&state.pending.markers, marker);
    true
}
