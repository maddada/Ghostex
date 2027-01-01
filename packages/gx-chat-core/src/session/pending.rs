//! Optimistic pending sends: how an echo is matched with the authoritative turn that replaces it.
//!
//! Ported from `packages/core-ui/chat/session-chat-pending.ts`. Pending echoes render identically
//! to real user turns, so replacement by the real transcript turn causes no visible state change.
//!
//! The TypeScript's `afterMessageId` had three states; only two ever occurred, because both
//! constructors wrote an explicit id or an explicit `null`. `None` here is that `null`: no prior
//! row, so the boundary falls back to the send time.

use crate::state::ChatRow;
use std::borrow::Cow;
use std::collections::BTreeMap;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource, StartupDelivery};

use crate::session::appended_notes::without_notes;
use crate::session::constants::{DELIVERY_UNCONFIRMED, PENDING_ID_PREFIX};
use crate::session::text::{
    comparable_text, is_staged_path_input, normalize_pending_text, parse_command_envelope,
};
use crate::state::PendingSend;
use crate::transcript::local_command::{shell_command_message, shell_command_prompt_text};

/// `sessionChatPendingContentKey`: what two sends must agree on to be the same prompt.
///
/// CDXC:SessionChat 2026-11-08 WHY:
/// The key ignores whitespace altogether, not only its amount (#509). Codex on Windows recorded a
/// queued file-annotation message with its line breaks gone ("(lines 9–10)Comment on:" where the
/// chat sent "(lines 9–10)\nComment on:"), so the folded texts differed by one space and the queue
/// card stayed under the finished turn saying the conversation didn't show it. Two prompts that
/// differ only in where their spaces and line breaks fall are the same prompt.
/// CDXC:SessionChat 2026-11-26 WHY: punctuation and symbols are ignored too, because a Windows
/// terminal changes dashes, arrows and curly quotes on their way to the agent (#711,
/// `comparable_text`).
pub fn content_key(text: &str, image_paths: &[String]) -> String {
    let normalized = comparable_text(&shell_command_key(normalize_pending_text(text)));
    if !normalized.is_empty() {
        return format!("text:{normalized}");
    }
    let paths: Vec<&String> = image_paths.iter().filter(|path| !path.is_empty()).collect();
    if paths.is_empty() {
        return "empty".to_string();
    }
    format!(
        "images:{}",
        serde_json::to_string(&paths).unwrap_or_default()
    )
}

/// `sessionChatPendingMatchKey`: the content key under its boundary.
pub fn match_key(entry: &PendingSend) -> String {
    format!(
        "{}\0{}",
        entry.after_message_id.clone().unwrap_or("null".to_string()),
        content_key(&echo_words(entry), &entry.image_paths)
    )
}

/// An echo's words as the chat draws them: Ghostex's own instructions in a message gxserver queued
/// go, as they do from the recorded row (`shown_message`). What the user typed here stays whole,
/// also where it quotes Ghostex.
///
/// CDXC:SessionChat 2026-12-26 WHY: the recorded rows are cut when they arrive (`merge.rs`), so an
/// echo compared by its whole text never matched: a coordinator started on a request showed that
/// request twice, the second with a spinner, until its queue row had been gone for 30 seconds.
fn echo_words(entry: &PendingSend) -> Cow<'_, str> {
    match crate::transcript::internal_wake::read(&entry.text) {
        crate::transcript::ghostex_words::Words::Mixed(kept) if !quotes_ghostex(entry) => {
            Cow::Owned(kept)
        }
        _ => Cow::Borrowed(&entry.text),
    }
}

/// Whether the user typed `entry` here in words that are also Ghostex's.
fn quotes_ghostex(entry: &PendingSend) -> bool {
    entry.queued_prompt_id.is_none()
        && entry.startup_delivery.is_none()
        && crate::transcript::ghostex_words::is_the_users(&entry.text)
}

pub(crate) fn message_is_after_pending_timestamp(
    message: &ChatMessage,
    pending: &PendingSend,
) -> bool {
    let Some(stamp) = message.timestamp else {
        // Some transcripts (Grok) never carry timestamps; excluding them would strand a
        // rank-pinned bubble at the list tail forever.
        return true;
    };
    let boundary = pending
        .matching_after_timestamp
        .or(pending.after_message_timestamp)
        .unwrap_or(pending.sent_at_ms);
    match pending.after_message_timestamp {
        // The local send time: no existing record, so the comparison is inclusive.
        //
        // CDXC:SessionChat 2026-11-21 WHY:
        // Antigravity CLI records a turn's time in whole seconds (`created_at` "…T00:19:38Z"), so
        // a prompt it took 0.5 s after the send reads as 38.000 while the send was 38.121. The
        // first message a coordinator's Start delivered was recorded once, yet its echo never
        // matched and sat under the work as a second copy with a spinner. A whole-second stamp is
        // compared with the send's own second.
        None => stamp >= boundary || same_whole_second(stamp, boundary),
        // A transcript-clock boundary describes an EXISTING message, so it is exclusive.
        //
        // CDXC:SessionChat 2026-12-03 WHY: GitHub #1049. Antigravity writes every row's time in
        // whole seconds, so the prompt it records and the row the send was measured after (here
        // looked up by time, because the read no longer holds that row) can carry the same second.
        // A strict `>` left the recorded prompt out, the echo never matched, and the message
        // showed twice. A whole-second stamp counts from the boundary's own second.
        Some(_) => stamp > boundary || same_whole_second(stamp, boundary),
    }
}

/// A whole-second transcript stamp that falls in the boundary's own second: the agent wrote the
/// time without its milliseconds, so it may read as before a boundary it came after.
fn same_whole_second(stamp: i64, boundary: i64) -> bool {
    stamp % 1000 == 0 && stamp >= boundary.saturating_sub(boundary.rem_euclid(1000))
}

/// `messagesAfterPendingBoundary`.
pub fn messages_after_boundary<'a>(
    messages: &'a [ChatRow],
    pending: &PendingSend,
) -> Vec<&'a ChatMessage> {
    let Some(after_id) = pending.after_message_id.as_ref() else {
        return messages
            .iter()
            .map(|message| &**message)
            .filter(|message| message_is_after_pending_timestamp(message, pending))
            .collect();
    };
    match messages.iter().position(|message| &message.id == after_id) {
        Some(index) => messages[index + 1..]
            .iter()
            .map(|message| &**message)
            .collect(),
        // A bounded read can page the boundary out: fall back to the send time, never to an
        // arbitrary older prompt.
        None => messages
            .iter()
            .map(|message| &**message)
            .filter(|message| message_is_after_pending_timestamp(message, pending))
            .collect(),
    }
}

fn block_text(message: &ChatMessage, separator: &str) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            ChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(separator)
}

/// `!aws login` and `! aws login` run the same command: Claude records both as `aws login`.
fn shell_command_key(normalized: String) -> String {
    match normalized.strip_prefix('!') {
        Some(command) => format!("!{}", command.trim_start()),
        None => normalized,
    }
}

/// A user row's text as the composer would have sent it: a `!` command's `<bash-input>` row reads
/// as the `!` line that ran it, and a turn gxserver added a note under reads without that note
/// (`session/appended_notes.rs`).
fn user_message_text(message: &ChatMessage) -> String {
    shell_command_prompt_text(message).unwrap_or_else(|| without_notes(&block_text(message, "\n")))
}

/// The content key a recorded user row is matched by, for a host that holds only the built rows
/// (`composer::delivery::rows_reading_as`).
pub fn user_row_content_key(message: &ChatMessage) -> String {
    user_message_content_key(message)
}

/// [`user_row_content_key`] directly from a projected row JSON model without cloning its blocks or
/// deserializing a full [`ChatMessage`]. Returns `None` when the model is not a valid user row.
pub fn user_model_content_key(model: &serde_json::Value) -> Option<String> {
    if model.get("role").and_then(serde_json::Value::as_str) != Some("user") {
        return None;
    }
    model.get("id").and_then(serde_json::Value::as_str)?;
    let blocks = model.get("blocks").and_then(serde_json::Value::as_array)?;
    let mut single_text: Option<&str> = None;
    let mut joined_text: Option<String> = None;
    let mut image_paths: Vec<String> = Vec::new();
    for block in blocks {
        match block.get("type").and_then(serde_json::Value::as_str) {
            Some("text") => {
                let text = block.get("text").and_then(serde_json::Value::as_str)?;
                if let Some(joined) = joined_text.as_mut() {
                    joined.push('\n');
                    joined.push_str(text);
                } else if let Some(first) = single_text {
                    let mut buf = String::with_capacity(first.len() + 1 + text.len());
                    buf.push_str(first);
                    buf.push('\n');
                    buf.push_str(text);
                    joined_text = Some(buf);
                } else {
                    single_text = Some(text);
                }
            }
            Some("image-ref") => {
                let path = block
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .or_else(|| {
                        block
                            .get("url")
                            .and_then(serde_json::Value::as_str)
                            .filter(|value| !value.is_empty())
                    });
                if let Some(path) = path {
                    image_paths.push(path.to_string());
                }
            }
            _ => {}
        }
    }
    let raw_text: &str = joined_text.as_deref().or(single_text).unwrap_or_default();
    let text = if let Some(envelope) = parse_command_envelope(raw_text) {
        format!("{} {}", envelope.name, envelope.args)
    } else if let Some(command) = crate::transcript::local_command::shell_command_input(raw_text) {
        format!("!{command}")
    } else {
        without_notes(raw_text)
    };
    Some(content_key(&text, &image_paths))
}

fn user_message_content_key(message: &ChatMessage) -> String {
    let envelope = parse_command_envelope(&block_text(message, "\n"));
    let text = match &envelope {
        Some(envelope) => format!("{} {}", envelope.name, envelope.args),
        None => user_message_text(message),
    };
    let image_paths: Vec<String> = message
        .blocks
        .iter()
        .filter_map(|block| match block {
            ChatBlock::ImageRef { path, url, .. } => path
                .clone()
                .or_else(|| url.clone())
                .filter(|value| !value.is_empty()),
            _ => None,
        })
        .collect();
    content_key(&text, &image_paths)
}

/// ALL user messages, counted by content key.
pub fn matching_user_content_counts(messages: &[&ChatMessage]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for message in messages {
        if !matches!(message.role, ChatRole::User) {
            continue;
        }
        *counts.entry(user_message_content_key(message)).or_insert(0) += 1;
    }
    counts
}

/// CDXC:SessionChat 2026-09-19 WHY:
/// A mid-turn send parked in the agent CLI's queue can be pulled back into the terminal input,
/// edited, and resubmitted, so its original text never reaches the transcript as a user row. An
/// echo that waited for that row stayed on screen labelled Queued forever and pinned the pane in
/// the optimistic working state. The server's queued row is the authoritative stand-in from the
/// moment it appears: it is retracted when the queue releases the entry and replaced by the
/// delivered row, so the echo retires as soon as that row exists.
pub fn advanced_user_content_counts(messages: &[&ChatMessage]) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut waiting: Vec<String> = Vec::new();
    for message in messages {
        if matches!(message.role, ChatRole::User) {
            let key = user_message_content_key(message);
            if parse_command_envelope(&block_text(message, "\n")).is_some()
                || shell_command_prompt_text(message).is_some()
                || message.queued
            {
                // None needs an assistant reply to advance the turn: local and `!` commands finish
                // without one, and a queued row is owned by the server.
                *counts.entry(key).or_insert(0) += 1;
            } else {
                waiting.push(key);
            }
            continue;
        }
        for key in waiting.drain(..) {
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    counts
}

fn user_texts(messages: &[&ChatMessage], advanced: bool) -> Vec<String> {
    let mut texts = Vec::new();
    let mut waiting: Vec<String> = Vec::new();
    for message in messages {
        if matches!(message.role, ChatRole::User) {
            let text = shell_command_key(normalize_pending_text(&user_message_text(message)));
            if advanced {
                waiting.push(text);
            } else {
                texts.push(text);
            }
            continue;
        }
        if advanced {
            texts.append(&mut waiting);
        }
    }
    texts
}

/// A user-role row the chat box never sends: a background task's end, a harness note or another
/// session's message. The user's own slash command is a prompt.
///
/// CDXC:SessionChat 2026-12-03 WHY: GitHub #1050 and #1049. An echo whose words no turn shows is
/// retired by order, by the user turns that follow its send (`filter_sent_pending_sends`). Claude's
/// `<task-notification>` rows and Antigravity's background-task rows are user rows too, so during a
/// long turn with background tasks a message still waiting in the agent's own queue lost its echo
/// and vanished from the chat. Only a row that could be the message itself counts.
fn is_harness_user_row(message: &ChatMessage) -> bool {
    use crate::transcript::noise::{classify_suppressed_turn, is_command_turn};
    if classify_suppressed_turn(message).is_some() && !is_command_turn(message) {
        return true;
    }
    crate::transcript::agent_message::parse_cross_session_message(&block_text(message, "\n"))
        .is_some()
}

/// User rows as (id, normalized text); with `answered`, only those a later non-user turn follows.
/// Harness rows are neither ([`is_harness_user_row`]).
fn user_rows<'a>(messages: &[&'a ChatMessage], answered: bool) -> Vec<(&'a str, String)> {
    let mut rows = Vec::new();
    let mut waiting = Vec::new();
    for message in messages {
        if matches!(message.role, ChatRole::User) {
            if is_harness_user_row(message) {
                continue;
            }
            waiting.push((
                message.id.as_str(),
                shell_command_key(normalize_pending_text(&user_message_text(message))),
            ));
            continue;
        }
        rows.append(&mut waiting);
    }
    if !answered {
        rows.append(&mut waiting);
    }
    rows
}

/// A user turn that is the pending text typed more than once back to back.
fn repeats_pending_text(pending_text: &str, user_text: &str) -> bool {
    if pending_text.is_empty() {
        return false;
    }
    let pieces = vec![pending_text.to_string(); user_text.len() / pending_text.len() + 1];
    count_leading_pending_texts_glued(&pieces, user_text) >= 2
}

/// Every user text, normalized.
pub fn matching_user_texts(messages: &[&ChatMessage]) -> Vec<String> {
    user_texts(messages, false)
}

/// User texts that have a later non-user turn.
pub fn advanced_user_texts(messages: &[&ChatMessage]) -> Vec<String> {
    user_texts(messages, true)
}

/// CDXC:SessionChat 2026-09-03 WHY:
/// Two glue shapes reach the transcript. A rapid-send burst lands byte-adjacent ("joke" +
/// "continue"). Prompts sent while the agent is busy are parked in the agent's own queue instead,
/// and when the turn ends it pops ALL of them and submits them as ONE user row joined by newlines,
/// which the whitespace folding turns into single spaces. Requiring byte adjacency alone left both
/// echoes on screen with the Queued label forever, which also pinned the pane in the optimistic
/// working state after the reply had long landed. Every piece is trimmed, so an optional single
/// space between pieces is the only separator to allow, and it cannot make a real prefix ("hi"
/// versus "history") match.
pub fn count_leading_pending_texts_glued(pending_texts: &[String], user_text: &str) -> usize {
    let mut consumed = 0usize;
    for (index, piece) in pending_texts.iter().enumerate() {
        if piece.is_empty() {
            return 0;
        }
        if index > 0 && user_text[consumed..].starts_with(' ') {
            consumed += 1;
        }
        if !user_text[consumed..].starts_with(piece.as_str()) {
            return 0;
        }
        consumed += piece.len();
        if consumed == user_text.len() {
            return index + 1;
        }
    }
    0
}

/// Which pending entries a glued user turn already represents.
pub fn select_pending_indices_represented(
    pending: &[&PendingSend],
    user_text_list: &[String],
) -> Vec<usize> {
    let mut represented = Vec::new();
    if pending.len() < 2 || user_text_list.is_empty() {
        return represented;
    }
    let mut remaining: Vec<(usize, String)> = pending
        .iter()
        .enumerate()
        .map(|(index, entry)| (index, normalize_pending_text(&echo_words(entry))))
        .collect();
    for user_text in user_text_list {
        let texts: Vec<String> = remaining.iter().map(|(_, text)| text.clone()).collect();
        let glued = count_leading_pending_texts_glued(&texts, user_text);
        if glued < 2 {
            // 1 is an exact match: leave it to occurrence counting.
            continue;
        }
        for (index, _) in remaining.iter().take(glued) {
            represented.push(*index);
        }
        remaining = remaining.split_off(glued);
    }
    represented
}

/// Which counting mode a filter pass uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Prune: only a user text that an assistant turn has already answered consumes an echo.
    Advanced,
    /// Visibility: any matching user row hides the echo, even before the reply lands.
    Matching,
}

fn bypasses_text_matching(entry: &PendingSend) -> bool {
    entry.awaiting_attachments
        || (entry.queued_prompt_id.is_some()
            && !crate::transcript::page_answers::answers_page_ids(&entry.text).is_empty())
}

fn filter_pending_sends(
    pending: &[PendingSend],
    messages: &[ChatRow],
    mode: Mode,
) -> Vec<PendingSend> {
    // Sends waiting for attachments (`crate::composer::attaching`) and queued page-answer echoes
    // (owned by `session/answer_echoes.rs` by `queued_prompt_id` + envelope occurrence) skip
    // heuristic text/repeat matching here so unrelated sibling turns cannot drop them early.
    if pending.iter().any(bypasses_text_matching) {
        let open: Vec<PendingSend> = pending
            .iter()
            .filter(|entry| !bypasses_text_matching(entry))
            .cloned()
            .collect();
        let kept = filter_sent_pending_sends(&open, messages, mode);
        return pending
            .iter()
            .filter(|entry| {
                bypasses_text_matching(entry) || kept.iter().any(|kept| kept.id == entry.id)
            })
            .cloned()
            .collect();
    }
    filter_sent_pending_sends(pending, messages, mode)
}

fn filter_sent_pending_sends(
    pending: &[PendingSend],
    messages: &[ChatRow],
    mode: Mode,
) -> Vec<PendingSend> {
    // CDXC:SessionChat 2026-10-10 WHY: matching an echo normalizes the text of every user message in the transcript, and this runs on every event the core handles (a live update, the composer's width while a panel slides). With nothing pending the answer is always nothing, so a very long thread no longer pays for its whole history on each event.
    if pending.is_empty() {
        return Vec::new();
    }
    let counts = |rows: &[&ChatMessage]| match mode {
        Mode::Advanced => advanced_user_content_counts(rows),
        Mode::Matching => matching_user_content_counts(rows),
    };
    let texts = |rows: &[&ChatMessage]| match mode {
        Mode::Advanced => advanced_user_texts(rows),
        Mode::Matching => matching_user_texts(rows),
    };

    let mut consumed: BTreeMap<String, usize> = BTreeMap::new();
    let exact_keep: Vec<bool> = pending
        .iter()
        .map(|entry| {
            let content = content_key(&echo_words(entry), &entry.image_paths);
            let key = match_key(entry);
            let available = counts(&messages_after_boundary(messages, entry))
                .get(&content)
                .copied()
                .unwrap_or(0);
            let used = consumed.get(&key).copied().unwrap_or(0);
            let occurrence = entry
                .matching_occurrence
                .map(|value| value as usize)
                .unwrap_or(used + 1);
            consumed.insert(key, used.max(occurrence));
            occurrence > available
        })
        .collect();

    let still_open: Vec<&PendingSend> = pending
        .iter()
        .zip(&exact_keep)
        .filter(|(_, keep)| **keep)
        .map(|(entry, _)| entry)
        .collect();
    // Every echo matched its row exactly: nothing below can keep one.
    if still_open.is_empty() {
        return Vec::new();
    }
    // CDXC:SessionChat 2026-10-23 WHY: the glued match reads the text of every user message in
    // the transcript, and it can only match two echoes or more. A prompt queued behind a long turn
    // kept one echo open for the whole turn, and a 3,400-message chat paid about 35 ms of every
    // event for texts nothing read.
    let glued = if still_open.len() < 2 {
        Vec::new()
    } else {
        let all_rows: Vec<&ChatMessage> = messages.iter().map(|message| &**message).collect();
        select_pending_indices_represented(&still_open, &texts(&all_rows))
    };

    let mut embedded: Vec<usize> = Vec::new();
    for (index, entry) in still_open.iter().enumerate() {
        let pending_text = shell_command_key(normalize_pending_text(&echo_words(entry)));
        if pending_text.is_empty() {
            continue;
        }
        // The authoritative turn can prepend input that was already staged in the agent's input
        // line when the send landed, making the pending text an exact suffix rather than an exact
        // whole-turn match. Two known shapes: Codex's steering bundle (separator preserved in the
        // optimistic text), and a drag-dropped file path typed into the terminal before the send.
        // Anything else stays unconsumed so ordinary suffixes ("fun" in "jokes are fun") cannot
        // consume an echo.
        let is_steering_bundle = pending_text.contains(" --- ");
        let represented =
            texts(&messages_after_boundary(messages, entry))
                .iter()
                .any(|user_text| {
                    if user_text == &pending_text || !user_text.ends_with(&pending_text) {
                        return false;
                    }
                    if is_steering_bundle || repeats_pending_text(&pending_text, user_text) {
                        return true;
                    }
                    is_staged_path_input(&user_text[..user_text.len() - pending_text.len()])
                });
        if represented {
            embedded.push(index);
        }
    }

    /*
    CDXC:SessionChat 2026-10-08 WHY:
    An echo is matched by text, so a recorded prompt that differs from what the composer sent stranded it under the real turn forever: on 2026-10-08 a late first paste made Claude record the message twice as one prompt, and the single-message echo stayed below the answer. A repeated message is matched above; for any other difference, an echo still unmatched once two answered user turns follow its send is retired by order, taking the first of them. One turn is not enough: a send typed while an earlier one is still being answered is recorded only after that turn ends.
    CDXC:SessionChat 2026-11-08 WHY:
    A queued send whose row left the queue and that still matches no turn once its time on its way is up (`DELIVERY_UNCONFIRMED`, session/startup_sends.rs) is retired by order too, by the first user turn after its send that no echo claims, and that turn need not be answered yet to hide the card. gxserver types one queued row per idle window, so that turn is the one it typed. On #509 Codex on Windows recorded a queued file-annotation message in other words than the chat sent, and its card sat for good under a turn that had finished, saying the conversation didn't show it. Rows still in the queue or on their way keep waiting for their own text.
    */
    let pending_texts: Vec<String> = pending
        .iter()
        .map(|entry| shell_command_key(normalize_pending_text(&echo_words(entry))))
        .collect();
    let mut claimed: Vec<&str> = Vec::new();
    let mut superseded: Vec<usize> = Vec::new();
    for (index, entry) in still_open.iter().enumerate() {
        let delivered = entry
            .startup_delivery
            .as_ref()
            .is_some_and(|delivery| delivery.state == DELIVERY_UNCONFIRMED);
        if glued.contains(&index)
            || embedded.contains(&index)
            || (!delivered
                && (entry.queued_prompt_id.is_some() || entry.startup_delivery.is_some()))
        {
            continue;
        }
        let answered = !delivered || mode == Mode::Advanced;
        let rows: Vec<(&str, String)> =
            user_rows(&messages_after_boundary(messages, entry), answered)
                .into_iter()
                .filter(|(id, text)| !claimed.contains(id) && !pending_texts.contains(text))
                .collect();
        if rows.len() >= if delivered { 1 } else { 2 } {
            claimed.push(rows[0].0);
            superseded.push(index);
        }
    }

    let mut open_index: isize = -1;
    let next: Vec<PendingSend> = pending
        .iter()
        .zip(&exact_keep)
        .filter(|(_, keep)| **keep)
        .filter(|_| {
            open_index += 1;
            let at = open_index as usize;
            !glued.contains(&at) && !embedded.contains(&at) && !superseded.contains(&at)
        })
        .map(|(entry, _)| entry.clone())
        .collect();
    if next.len() == pending.len() {
        pending.to_vec()
    } else {
        next
    }
}

/// Prune rule (drop the echo): keep it through the user-only transcript phase, and prune only once
/// an assistant or other turn has landed after the matching user text. Otherwise a first turn
/// flashes the empty state before the reply arrives. A local command acknowledgment retires its
/// echo immediately, because it needs no reply.
pub fn prune_pending_sends(pending: &[PendingSend], messages: &[ChatRow]) -> Vec<PendingSend> {
    filter_pending_sends(pending, messages, Mode::Advanced)
}

/// Visibility rule (hide the echo): identical structure, but counting ALL user messages, so an
/// echo is hidden as soon as the transcript carries its user row.
pub fn visible_pending_sends(pending: &[PendingSend], messages: &[ChatRow]) -> Vec<PendingSend> {
    filter_pending_sends(pending, messages, Mode::Matching)
}

/// `assignSessionChatPendingOccurrence`: which transcript occurrence this send is waiting for.
///
/// Pruning an earlier echo must not let a later identical send reuse the same occurrence.
pub fn assign_occurrence(existing: &[PendingSend], entry: PendingSend) -> PendingSend {
    let key = match_key(&entry);
    let matching: Vec<&PendingSend> = existing
        .iter()
        .filter(|candidate| match_key(candidate) == key)
        .collect();
    let Some(first) = matching.first() else {
        return entry;
    };
    let mut previous_occurrence = 0u32;
    for (index, candidate) in matching.iter().enumerate() {
        previous_occurrence =
            previous_occurrence.max(candidate.matching_occurrence.unwrap_or(index as u32 + 1));
    }
    PendingSend {
        matching_after_timestamp: first
            .matching_after_timestamp
            .or(first.after_message_timestamp)
            .or(Some(first.sent_at_ms)),
        matching_occurrence: Some(previous_occurrence + 1),
        ..entry
    }
}

/// `sessionChatPendingSendsAsMessages`: the echoes, as transcript rows.
pub fn pending_sends_as_messages(pending: &[PendingSend]) -> Vec<ChatRow> {
    pending
        .iter()
        .filter_map(|entry| {
            let mut blocks: Vec<ChatBlock> = entry
                .image_paths
                .iter()
                .map(|path| ChatBlock::ImageRef {
                    path: Some(path.clone()),
                    url: None,
                    alt: None,
                })
                .collect();
            // Startup queue echoes and restored pending sends join after transcript filtering.
            // Words of Ghostex's own in it go as they do from the recorded row (`shown_message`).
            let plain = crate::session::appended_notes::without_system_blocks(&entry.text);
            if plain.as_deref() == Some("") && blocks.is_empty() {
                return None;
            }
            let plain = match echo_words(entry) {
                Cow::Owned(kept) => Some(kept),
                Cow::Borrowed(_) => plain,
            };
            let text = plain.as_deref().unwrap_or(&entry.text);
            if !text.trim().is_empty() {
                blocks.push(ChatBlock::Text {
                    text: text.to_owned(),
                });
            }
            // The card's Details read gxserver's own text from the echo (`composer/delivery_card.rs`).
            let worded = entry.startup_delivery.clone().map(|mut delivery| {
                delivery.error_message = delivery
                    .error_message
                    .as_deref()
                    .map(crate::composer::delivery_words::note_words);
                delivery
            });
            let startup_delivery = worded.or_else(|| {
                entry
                    .queued_prompt_id
                    .clone()
                    .map(|prompt_id| StartupDelivery {
                        prompt_id,
                        state: "queued".to_string(),
                        error_message: None,
                        wait_reason: None,
                        slow_start: None,
                    })
            });
            let echo = ChatMessage {
                id: format!("{PENDING_ID_PREFIX}{}", entry.id),
                role: ChatRole::User,
                blocks,
                async_questions: None,
                timestamp: Some(entry.sent_at_ms),
                // Lowest priority: the real transcript turn always supersedes.
                source: ChatSource::Client,
                turn_id: None,
                byte_offset: None,
                queued: startup_delivery.is_none() && entry.sent_while_working,
                deferred_work: None,
                startup_delivery,
                api_error: None,
                mention_paths: None,
                custom_message: None,
                message_number: None,
                message_ref: None,
                held_notes: None,
                user_wrote: quotes_ghostex(entry),
                compaction: None,
            };
            let command = entry
                .text
                .trim()
                .strip_prefix('!')
                .map(str::trim)
                .filter(|command| entry.shell_command && !command.is_empty());
            Some(std::sync::Arc::new(match command {
                Some(command) => shell_command_message(&echo, command, None),
                None => echo,
            }))
        })
        .collect()
}
