//! The retained snapshot record, as it is written to and read from client storage.
//!
//! Ported from `apps/desktop/sidebar/session-chat-runtime/persistence.ts`. The record must stay
//! byte compatible with what the TypeScript wrote, because an installed Ghostex reads its own old
//! records after the switch: every number is an integer here for the same reason
//! `packages/client-storage-native/src/storage_records.rs` had to be fixed, since JavaScript writes `1`
//! where an `f64` would write `1.0`.

use serde::{Deserialize, Serialize};

use crate::effect::Effect;
use crate::session::apply::{apply_authoritative, apply_draft_agent_carriage, apply_saved_copy};
use crate::session::constants::{
    INITIAL_LIMIT, MAX_LIMIT, PERSISTED_MAX_AGE_MS, PERSISTED_MAX_RECORD_BYTES,
    STORE_PERSISTENCE_DEBOUNCE_MS, STORE_PERSISTENCE_WORKING_MS,
};
use crate::session::fold::FoldedSnapshot;
use crate::state::{ChatContext, ChatState, PendingSend};

/// One stored conversation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSnapshot {
    /// `JSON.stringify([machineId, projectId, sessionId])`, the store's own key.
    pub key: String,
    /// Epoch milliseconds, an integer.
    pub saved_at: i64,
    /// The window the next read should ask for, so a restored tail is not re-read smaller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_window: Option<u32>,
    /// The messages sent from this chat that the agent had not recorded yet ([`kept_sends`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_sends: Vec<KeptSend>,
    pub snapshot: FoldedSnapshot,
}

/// A sent message's echo, kept with the chat until the agent records it.
///
/// CDXC:SessionChat 2026-12-03 WHY: GitHub #1050. A message sent while the agent works waits in
/// the agent's own input queue, and only the core's echo showed it in the chat. The echo lived in
/// the core alone, so a chat opened again (a phone's chat screen comes back with a new core, and a
/// desktop core can be let go) had no trace of it until the agent took it in, while the terminal
/// still showed it queued. The echo is now written with the retained record and read back with
/// it; the matcher retires it as before once the agent has recorded the message
/// (`session/pending.rs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptSend {
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_paths: Vec<String>,
    pub sent_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_message_timestamp: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matching_occurrence: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matching_after_timestamp: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_prompt_id: Option<String>,
    #[serde(default)]
    pub sent_while_working: bool,
    #[serde(default)]
    pub shell_command: bool,
}

impl KeptSend {
    pub(crate) fn of(send: &PendingSend) -> Self {
        Self {
            id: send.id.clone(),
            text: send.text.clone(),
            image_paths: send.image_paths.clone(),
            sent_at_ms: send.sent_at_ms,
            after_message_id: send.after_message_id.clone(),
            after_message_timestamp: send.after_message_timestamp,
            matching_occurrence: send.matching_occurrence,
            matching_after_timestamp: send.matching_after_timestamp,
            queued_prompt_id: send.queued_prompt_id.clone(),
            sent_while_working: send.sent_while_working,
            shell_command: send.shell_command,
        }
    }

    pub(crate) fn echo(self) -> PendingSend {
        PendingSend {
            id: self.id,
            queued_prompt_id: self.queued_prompt_id,
            text: self.text,
            image_paths: self.image_paths,
            sent_at_ms: self.sent_at_ms,
            after_message_id: self.after_message_id,
            after_message_timestamp: self.after_message_timestamp,
            matching_occurrence: self.matching_occurrence,
            matching_after_timestamp: self.matching_after_timestamp,
            sent_while_working: self.sent_while_working,
            shell_command: self.shell_command,
            ..PendingSend::default()
        }
    }
}

/// How long a kept echo is read back after its send. A message the agent has not recorded by then
/// was not taken in, and a turn that long is rare.
pub(crate) const KEPT_SEND_MAX_AGE_MS: f64 = 2.0 * 60.0 * 60.0 * 1_000.0;

/// The echoes worth keeping with the chat: messages that left this chat and that no transcript row
/// shows yet. Not a send still waiting for its pictures (it has not left), nor one rebuilt from
/// gxserver's queue (`startup:`), which the queue brings back by itself, nor one the queue already
/// said it has no record of, nor the message a chat takes along into a worktree: only the move that
/// runs knows how that one ends.
pub fn kept_sends(state: &ChatState) -> Vec<KeptSend> {
    sends_to_keep(state).map(KeptSend::of).collect()
}

/// What a later write is compared by (`session/events.rs`, `kept_sends_changed`).
fn as_written(kept: &[KeptSend]) -> Vec<(String, Option<String>)> {
    kept.iter()
        .map(|send| (send.id.clone(), send.queued_prompt_id.clone()))
        .collect()
}

/// The sends [`kept_sends`] writes.
pub(crate) fn sends_to_keep(state: &ChatState) -> impl Iterator<Item = &PendingSend> {
    let moving = state.menus.draft_worktree.moving_echo();
    // An answer from the Inbox that gxserver has not taken yet is on the record of its own
    // (`extras/coordinator_board/on_record.rs`): kept here it would come back as a sent message.
    let mut answers = crate::extras::coordinator_board::bubbles_on_their_way(state);
    answers.extend(crate::extras::inbox_catch_up::elsewhere::bubbles(state));
    let sends = state.pending.sends.iter();
    sends.filter(move |send| {
        keeps(send) && moving != Some(send.id.as_str()) && !answers.contains(&send.id)
    })
}

/// Whether [`kept_sends`] keeps `send`.
pub fn keeps(send: &PendingSend) -> bool {
    !send.awaiting_attachments
        && !send.id.starts_with("startup:")
        && send.startup_delivery.as_ref().is_none_or(|delivery| {
            !matches!(
                delivery.state.as_str(),
                "failed" | crate::session::constants::DELIVERY_UNCONFIRMED
            )
        })
}

/// Puts the echoes a stored record kept back in the chat, those that are not there already.
fn restore_kept_sends(state: &mut ChatState, kept: Vec<KeptSend>, now_ms: f64) {
    let mut restored = false;
    for send in kept {
        if now_ms - send.sent_at_ms as f64 >= KEPT_SEND_MAX_AGE_MS
            || state.pending.sends.iter().any(|open| open.id == send.id)
        {
            continue;
        }
        state.pending.sends.push(send.echo());
        restored = true;
    }
    if restored {
        state.pending.sends.sort_by_key(|send| send.sent_at_ms);
        state.messages.new_composition_identity();
    }
}

/// The managed store the record lives in (`managedStore('chatSnapshots')`).
///
/// The host reads and writes it through [`crate::Effect::ReadRetainedSnapshot`] and
/// [`crate::Effect::WriteRetainedSnapshot`] rather than through [`crate::Effect::ReadStorage`],
/// for two reasons: the key is the host's to build (only it knows the machine id), and these round
/// trips are the STORE's, not an action's, so they must not join
/// [`crate::state::CoreState::publish_awaits`] and move a publish.
pub const SNAPSHOTS_STORE: &str = "chatSnapshots";

/// The store key for one session on one machine.
///
/// `JSON.stringify` of a three-string array, which is what the TypeScript wrote and what an
/// installed Ghostex already has on disk. The HOST calls this: it is the half of the identity that
/// knows the machine, the same way it builds [`crate::state::SessionIdentity::session_key`], and
/// it passes the answer back as [`crate::event::StartConfig::retained_key`] so the record's own
/// `key` field is written with the same bytes.
pub fn storage_key(machine_id: &str, project_id: &str, session_id: &str) -> String {
    serde_json::to_string(&[machine_id, project_id, session_id]).unwrap_or_default()
}

/// `readPersistedSessionChat`: the stored record, if there is one and it is still fresh.
///
/// A record that cannot be parsed is dropped rather than raised, which is the TypeScript's
/// `catch { return undefined }` around the whole read.
pub fn decode(value: Option<&str>, now_ms: f64) -> Option<StoredSnapshot> {
    let record: StoredSnapshot = serde_json::from_str(value?).ok()?;
    is_fresh(&record, now_ms).then_some(record)
}

/// `persistSessionChat`'s write, or `None` when the snapshot is over the record bound.
///
/// `None` DELETES the record, exactly as the TypeScript's `update` callback returning `undefined`
/// did: an oversized snapshot is disposable, and slicing it would leave an invalid pagination
/// cursor behind.
pub fn encode(record: &StoredSnapshot) -> Option<String> {
    write_record(
        &record.key,
        record.saved_at,
        record.requested_window,
        &record.pending_sends,
        &record.snapshot,
        false,
    )
}

/// The head of a [`StoredSnapshot`]: every field before `snapshot`, in the same order and names.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordHead<'a> {
    key: &'a str,
    saved_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    requested_window: Option<u32>,
    #[serde(skip_serializing_if = "<[KeptSend]>::is_empty")]
    pending_sends: &'a [KeptSend],
}

/// [`encode`] without a [`StoredSnapshot`] to hold the snapshot: the same bytes
/// `serde_json::to_string` writes for the record, or `None` when the snapshot is over the bound.
///
/// CDXC:SessionChat 2026-11-10 WHY: a flush cloned the whole snapshot and wrote it out three times (measured by `fits_record_bound`, measured again by `encode`, then serialized), about 16% of a hidden chat's event in the memharness soak with nine agents working. The snapshot is now written once, counted as it is written and given up at the bound, straight after the record's head; the result is byte for byte what serializing the record wrote. A snapshot whose rows' own text already passes the bound is judged too large before anything is written ([`text_units`]), and that count sizes the buffer for the rest.
fn write_record(
    key: &str,
    saved_at: i64,
    requested_window: Option<u32>,
    pending_sends: &[KeptSend],
    snapshot: &FoldedSnapshot,
    count_first: bool,
) -> Option<String> {
    let limit = PERSISTED_MAX_RECORD_BYTES / 2;
    let text = text_units(snapshot, limit);
    if text > limit {
        return None;
    }
    // A chat that was over the bound last time likely still is: it is counted first without being
    // kept, so a chat just over the bound does not copy a megabyte only to drop it.
    if count_first && !fits_record_bound(snapshot) {
        return None;
    }
    let mut head = Vec::with_capacity(text * 2);
    serde_json::to_writer(
        &mut head,
        &RecordHead {
            key,
            saved_at,
            requested_window,
            pending_sends,
        },
    )
    .ok()?;
    // `{"key":…,"savedAt":…}` loses its closing brace and takes the snapshot as its last field.
    let mut writer = Utf16Counter {
        units: 0,
        limit,
        out: Some(head),
    };
    let out = writer.out.as_mut()?;
    out.pop();
    out.extend_from_slice(b",\"snapshot\":");
    serde_json::to_writer(&mut writer, snapshot).ok()?;
    let mut out = writer.out?;
    out.push(b'}');
    String::from_utf8(out).ok()
}

/// The UTF-16 units of the rows' own text (ids, words, tool output), counted until they pass
/// `limit`.
///
/// Each of those strings is written into the record at least once and never shorter than it is
/// (an escape only lengthens it, and anything else is written as it stands), so a count over
/// `limit` means the record is over the bound too; one under it decides nothing, and the snapshot
/// is measured.
fn text_units(snapshot: &FoldedSnapshot, limit: usize) -> usize {
    let mut units = 0usize;
    for message in &snapshot.rows {
        units += row_text_units(message);
        if units > limit {
            break;
        }
    }
    units
}

/// The UTF-16 code units of a UTF-8 string ([`Utf16Counter`]'s rule).
fn utf16_units(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .map(|byte| match byte {
            0x80..=0xBF => 0,
            0xF0..=0xFF => 2,
            _ => 1,
        })
        .sum()
}

/// The hydration read the store starts as soon as it is created.
///
/// `store.ts:113`, which runs in the `RetainedSession` constructor, before anything is subscribed
/// and beside the `composer('read')` the controller waits on.
pub fn read_at_boot() -> Effect {
    Effect::ReadRetainedSnapshot
}

/// The hydration read answering.
///
/// `if (!this.disposed && !this.snapshot && stored)`: a live fold that beat the read owns the tail,
/// and the stored one is dropped rather than rolling it back. Everything after that is
/// `emitSnapshot()`, which is the same fold the host's own cached snapshot takes.
pub fn adopt(state: &mut ChatState, value: Option<&str>, context: &ChatContext) {
    let Some(mut stored) = decode(value, context.now_ms) else {
        return;
    };
    // The echoes come back even when a live fold beat the read: the live rows are what retire
    // them, and they are not in it.
    let kept = std::mem::take(&mut stored.pending_sends);
    state.messages.persisted_sends = as_written(&kept);
    restore_kept_sends(state, kept, context.now_ms);
    if state.messages.snapshot.is_some() {
        return;
    }
    state.messages.retained_saved_at_ms = stored.saved_at as f64;
    // `Math.max(SESSION_CHAT_INITIAL_LIMIT, stored.requestedWindow ?? stored.snapshot.messages.length)`.
    let window = stored
        .requested_window
        .unwrap_or(stored.snapshot.rows.len() as u32)
        .max(INITIAL_LIMIT);
    state.messages.limit = state.messages.limit.max(window).min(MAX_LIMIT);
    state.messages.position.epoch = Some(stored.snapshot.result.epoch);
    state.messages.position.seq = stored.snapshot.result.seq;
    apply_saved_copy(state, |state| {
        apply_draft_agent_carriage(state, &stored.snapshot.result);
        apply_authoritative(state, &stored.snapshot.read_result(), true, false, context);
    });
    let mut snapshot = stored.snapshot;
    crate::session::merge::share_with_list(&mut snapshot.rows, &state.messages);
    state.messages.snapshot = Some(snapshot);
    crate::session::apply::share_side_with_fold(state);
    state.messages.authoritative_revision += 1;
    // Hydration is not a fold of its own: `emitSnapshot()` does NOT call `schedulePersistence()`,
    // so the record the core has just read must not be rewritten with a fresh stamp.
    state.messages.persisted_revision = state.messages.authoritative_revision;
    crate::extras::saved_copy::painted(state, context.now_ms);
}

/// `schedulePersistence()`: stamp the fold, then debounce the write.
///
/// CDXC:SessionChat 2026-12-31 WHY: each write carries the whole record, about 950 KB in a long
/// chat, and while the agent works something changes every second. The phone passed that through
/// its main thread every second or two, for each chat it runs. The copy only has to be good when
/// the chat is opened again, so a working agent's rows are written every 15 seconds; what can't
/// wait is written as before ([`hasten`]).
///
/// The deadline is a plain field and not a row in `state.core.timers`;
/// [`crate::ChatCore::next_wake_ms`] wakes the chat for it.
pub fn schedule(state: &mut ChatState, context: &ChatContext) {
    state.messages.retained_saved_at_ms = context.now_ms;
    if state.messages.persist_due_ms.is_some() {
        return;
    }
    let soon = context.now_ms + STORE_PERSISTENCE_DEBOUNCE_MS as f64;
    let working = STORE_PERSISTENCE_WORKING_MS as f64;
    let due = match state.messages.persisted_at_ms {
        // Never further away than that, also when the clock was set back.
        Some(last) => soon.max((last + working).min(context.now_ms + working)),
        None => soon,
    };
    state.messages.persist_due_ms = Some(due);
}

/// Brings a pending write forward: at once when the chat is left (`left`), and to the usual second
/// when the agent doesn't work or a sent message it has not recorded came or went, which only this
/// record keeps.
pub fn hasten(
    state: &mut ChatState,
    left: bool,
    sends_changed: fn(&ChatState) -> bool,
    context: &ChatContext,
) {
    let Some(due) = state.messages.persist_due_ms else {
        return;
    };
    let soon = context.now_ms + STORE_PERSISTENCE_DEBOUNCE_MS as f64;
    if left {
        state.messages.persist_due_ms = Some(due.min(context.now_ms));
    } else if due > soon && (sends_changed(state) || !crate::session::working::is_working(state)) {
        state.messages.persist_due_ms = Some(soon);
    }
}

/// The debounce coming due, checked on every event the way the host's tick drives every other
/// deadline.
pub fn flush_due(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    match state.messages.persist_due_ms {
        Some(due) if context.now_ms >= due => {}
        _ => return Vec::new(),
    }
    state.messages.persist_due_ms = None;
    let Some(snapshot) = state.messages.snapshot.as_ref() else {
        return Vec::new();
    };
    state.messages.persisted_at_ms = Some(context.now_ms);
    // An oversized snapshot keeps its newest rows, or deletes the record (`None`).
    let kept = kept_sends(state);
    state.messages.persisted_sends = as_written(&kept);
    let (value, trimmed) = write_fitting_record(
        &state.messages.retained_key,
        // `Date.now()` is an integer, and the record is read back by JavaScript.
        state.messages.retained_saved_at_ms as i64,
        Some(state.messages.limit),
        &kept,
        snapshot,
        state.messages.persisted_over_bound,
    );
    state.messages.persisted_over_bound = trimmed || value.is_none();
    vec![Effect::WriteRetainedSnapshot { value }]
}

/// The record for `snapshot`, or for its newest rows when the whole of it is over the bound, and
/// whether it had to be cut. `over_last_time` skips straight to the cut.
///
/// CDXC:SessionChat 2026-12-05 DECISION: the user picked "Saved copy first" (Q569) for a chat that
/// is slow to load: it opens on its saved copy at once. A chat over the record bound used to keep
/// no copy at all, so the long chats that load slowest opened empty. Such a chat now keeps its
/// newest rows that fit; the copy says there is more before them, from the first kept row's place
/// in the transcript, so scrolling up reads the older rows from gxserver as for any page.
fn write_fitting_record(
    key: &str,
    saved_at: i64,
    requested_window: Option<u32>,
    pending_sends: &[KeptSend],
    snapshot: &FoldedSnapshot,
    over_last_time: bool,
) -> (Option<String>, bool) {
    if !over_last_time {
        if let Some(value) = write_record(
            key,
            saved_at,
            requested_window,
            pending_sends,
            snapshot,
            false,
        ) {
            return (Some(value), false);
        }
    }
    // The rows' own text is most of a record; half the bound leaves room for the rest of each row.
    let mut budget = PERSISTED_MAX_RECORD_BYTES / 4;
    for _ in 0..3 {
        let value = match newest_rows_within(snapshot, budget) {
            Cut::Whole => {
                let value = write_record(
                    key,
                    saved_at,
                    requested_window,
                    pending_sends,
                    snapshot,
                    true,
                );
                if value.is_some() {
                    return (value, false);
                }
                None
            }
            Cut::Newest(newest) => write_record(
                key,
                saved_at,
                requested_window,
                pending_sends,
                &newest,
                false,
            ),
            Cut::None => return (None, true),
        };
        if value.is_some() {
            return (value, true);
        }
        budget /= 2;
    }
    (None, true)
}

/// Which rows of a snapshot a saved copy keeps.
enum Cut {
    /// Every row's text fits.
    Whole,
    /// Only the newest rows, with the read cursor moved to the first of them.
    Newest(FoldedSnapshot),
    /// No cut keeps the cursor true.
    None,
}

/// The newest rows of `snapshot` whose own text fits `budget` UTF-16 units, with the read cursor
/// moved to the first of them; [`Cut::None`] when no cut keeps the cursor true (a row without a
/// place in its transcript, places out of order, or a cut inside one transcript line) or nothing
/// fits.
fn newest_rows_within(snapshot: &FoldedSnapshot, budget: usize) -> Cut {
    let rows = &snapshot.rows;
    let mut units = 0usize;
    let mut start = rows.len();
    for (index, message) in rows.iter().enumerate().rev() {
        units += row_text_units(message);
        if units > budget {
            break;
        }
        start = index;
    }
    // A line can hold several rows; a cut between two of them would lose the older ones, since the
    // next page reads only what comes before the line.
    while start > 0 && start < rows.len() && rows[start - 1].byte_offset == rows[start].byte_offset
    {
        start += 1;
    }
    if start == 0 {
        return Cut::Whole;
    }
    if start >= rows.len() {
        return Cut::None;
    }
    let kept = &rows[start..];
    // The cursor reads lines of this transcript file before it. A window whose own cursor is past
    // the row before the cut is not one file read in order (a forked chat's rows from the chat it
    // came from carry another file's places, behind a cursor of another kind), so it keeps none.
    let (Some(first), Some(before_cut)) = (kept[0].byte_offset, rows[start - 1].byte_offset) else {
        return Cut::None;
    };
    if snapshot.result.before_offset > before_cut || before_cut >= first {
        return Cut::None;
    }
    let mut previous = first;
    for message in kept {
        match message.byte_offset {
            Some(offset) if offset >= previous => previous = offset,
            _ => return Cut::None,
        }
    }
    let mut result = snapshot.result.clone();
    result.has_more = true;
    result.has_more_exact = Some(true);
    result.before_offset = first;
    Cut::Newest(FoldedSnapshot {
        result,
        rows: kept.to_vec(),
        extra: snapshot.extra.clone(),
    })
}

/// One row's own text in UTF-16 units: its id, its text and its tool output.
fn row_text_units(message: &crate::state::ChatRow) -> usize {
    let mut units = utf16_units(message.id.as_bytes());
    for block in &message.blocks {
        units += match block {
            ghostex_gx_protocol::chat::ChatBlock::Text { text } => utf16_units(text.as_bytes()),
            ghostex_gx_protocol::chat::ChatBlock::ToolResult { output, .. } => {
                utf16_units(output.as_bytes())
            }
            _ => 0,
        };
    }
    units
}

/// Whether a stored record is still usable, which is the read-side half of the bound.
pub fn is_fresh(record: &StoredSnapshot, now_ms: f64) -> bool {
    now_ms - (record.saved_at as f64) < PERSISTED_MAX_AGE_MS
}

/// Whether a record may be written at all.
///
/// The TypeScript measures `JSON.stringify(snapshot).length * 2`, which is the UTF-16 byte size of
/// the serialized value. A flush cuts an oversized snapshot to its newest rows that fit, with the
/// read cursor moved to the first of them, or keeps no record when no cut leaves a true cursor.
///
/// CDXC:SessionChat 2026-11-08 WHY:
/// The check serialized the whole snapshot to measure it, once a second while rows arrived. A chat scrolled far up holds tens of megabytes of rows, far over the bound, so every flush wrote out the whole transcript only to throw it away, which was a fifth of the chat worker's time per new row on a 19,000-row chat (the user's "gets slower with time until it becomes super slow"). The writer below counts as it goes and stops at the bound, so an oversized snapshot costs what the bound costs, and the answer is the same.
pub fn fits_record_bound(snapshot: &FoldedSnapshot) -> bool {
    let limit = PERSISTED_MAX_RECORD_BYTES / 2;
    let mut counter = Utf16Counter {
        units: 0,
        limit,
        out: None,
    };
    text_units(snapshot, limit) <= limit && serde_json::to_writer(&mut counter, snapshot).is_ok()
}

/// Counts the UTF-16 code units of the UTF-8 it is written, keeps it in `out` when given one,
/// and fails once the units pass `limit`.
struct Utf16Counter {
    units: usize,
    limit: usize,
    out: Option<Vec<u8>>,
}

impl std::io::Write for Utf16Counter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        // Each UTF-8 lead byte starts one character: a four-byte one (0xF0 and up) is two UTF-16
        // units, and continuation bytes (0b10xx_xxxx) add nothing, however the writes are split.
        self.units += utf16_units(bytes);
        if self.units > self.limit {
            return Err(std::io::Error::other("over the record bound"));
        }
        if let Some(out) = self.out.as_mut() {
            out.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
