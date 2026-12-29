//! The answers from the Inbox that gxserver has not taken yet, on this device's record: the chat
//! opened again sends them again.
//!
//! CDXC:Inbox 2026-12-29 WHY:
//! An answer that met a lost connection waited in this core alone (`wait_out_answer`), while its
//! bubble was kept with the chat as a sent message. Closing the app before the connection was back
//! lost the answer, and the chat still showed it as sent. What is on the record is the call itself,
//! under the ids it had, so gxserver takes it once whether or not an earlier try arrived.
//!
//! Every window of the chat writes the same record, so each reads it first and changes only its own
//! answers in it ([`merged`]). An answer another window can still undo is only read here, and looked
//! up again when its Undo is over: written back, it would outlive that Undo and go out.

use ghostex_gx_protocol::answer_note::note_beside;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::arm_retry;
use crate::composer::storage::UNSEND_STORE;
use crate::effect::Effect;
use crate::event::{Event, StorageKey};
use crate::extras::inbox_catch_up::held;
use crate::session::persistence::KeptSend;
use crate::session::sends;
use crate::state::{CardSend, ChatContext, ChatState, PendingBoardChange, PendingSend};

/// After this long the words come back instead: gxserver forgets which sends it has taken after a
/// day (server/src/session_chat_send_requests.rs), and the answer may be about something long over.
const SEND_AGAIN_FOR_MS: i64 = 12 * 60 * 60 * 1_000;
/// How long after an Undo is over its answer is looked up: the window it was given in has sent it
/// by then, or is gone.
const LOOK_AGAIN_AFTER_MS: i64 = 4_000;
/// The longest a record can make an answer wait, should the clock have been set back.
const LONGEST_WAIT_MS: i64 = 64_000;
const LATER_TIMER: &str = "extras.answersLater";

/// One answer on its way, or waiting out its Undo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnRecord {
    call: Value,
    way: Way,
    /// The card it answered, as the chat shows it: its answer, and the version it was given on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shown: Option<(String, Option<String>)>,
    /// What the reader typed, or the note beside a pick. Empty for a pick alone.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    typed: String,
}

/// An answer on the record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: String,
    pressed_ms: i64,
    /// When it is looked at again, while it can be undone.
    #[serde(default)]
    until_ms: i64,
    /// Without it only `typed` is left, as the record may show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer: Option<OnRecord>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    typed: String,
    /// Its bubble.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    row: Option<KeptSend>,
}

/// This window's side of the record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnswersRecord {
    asked: bool,
    read: bool,
    /// A read is out that a write follows.
    merging: bool,
    /// The answers this window put on the record or took over from it: id, card, press, and
    /// whether it has its bubble there.
    own: Vec<Own>,
    /// Those another window may still undo.
    later: Vec<Entry>,
    looking: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Own {
    id: String,
    key: String,
    pressed_ms: i64,
    row: bool,
}

/// What a call's answer is settled by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Way {
    Recent {
        key: String,
        change: bool,
        thread: String,
    },
    Status {
        key: String,
        reply: bool,
    },
    #[serde(rename_all = "camelCase")]
    Board {
        key: String,
        label: String,
        text: String,
        reply: bool,
        /// Recorded; this is the message that follows.
        message: bool,
        delivery_id: Option<String>,
    },
}

impl OnRecord {
    fn key(&self) -> &str {
        match &self.way {
            Way::Recent { key, .. } | Way::Status { key, .. } | Way::Board { key, .. } => key,
        }
    }

    /// Tells one answer on the record from another, and an answer's record from its message.
    fn id(&self) -> String {
        let name = self.call["sendRequestId"].as_str();
        format!("{}:{}", self.key(), name.unwrap_or_default())
    }

    /// As gxserver's copy `hold` of it goes, which this call then replaces.
    pub(crate) fn held_as(mut self, hold: &str) -> Self {
        self.call["heldAs"] = hold.into();
        self
    }
}

/// The unsettled answers, each with its bubble's id: the ones whose call is out or waits to go
/// again.
fn unsettled(state: &ChatState) -> Vec<(u64, OnRecord, Option<String>)> {
    let panels = &state.extras.panels;
    let shown = |key: &str| {
        let answer = panels.board_answers.get(key)?.clone();
        Some((answer, panels.board_answer_versions.get(key).cloned()))
    };
    // Whether a Take back waits for the queued answer `request` to arrive. One that was pressed
    // after that Take back waits behind it.
    let taken_back = |request: u64, key: &str| {
        let calls = &panels.status_note_calls;
        let own = calls.iter().position(|(_, id, _)| *id == request);
        let status = key.strip_prefix("status-note:").unwrap_or_default();
        calls.iter().enumerate().any(|(at, (id, _, call))| {
            call["op"] == "restore"
                && id.eq_ignore_ascii_case(status)
                && own.is_none_or(|own| own < at)
        })
    };
    let change = |request: u64, change: &PendingBoardChange, call: &Value| {
        let (way, typed, bubble) = match change {
            PendingBoardChange::RecentReply {
                key,
                words,
                change,
                bubble,
                thread,
            } => (
                Way::Recent {
                    key: key.clone(),
                    change: *change,
                    thread: thread.clone(),
                },
                words.clone(),
                bubble.clone(),
            ),
            // Pressed Take back since: told again after a restart, it would be queued once more.
            PendingBoardChange::AnswerSuggestion {
                key, queued: true, ..
            } if taken_back(request, key) => return None,
            PendingBoardChange::AnswerSuggestion {
                key,
                reply_text,
                bubble,
                ..
            } => (
                Way::Status {
                    key: key.clone(),
                    reply: reply_text.is_some(),
                },
                reply_text.clone().unwrap_or_default(),
                bubble.clone(),
            ),
            _ => return None,
        };
        let on_record = OnRecord {
            call: call.clone(),
            shown: match &way {
                Way::Status { key, .. } => shown(key),
                _ => None,
            },
            way,
            typed,
        };
        Some((request, on_record, bubble))
    };
    let board = |request: u64,
                 (key, label, text, reply, message): (&str, &str, &str, bool, bool),
                 call: &Value| {
        let bubbles = &panels.board_answer_bubbles;
        let bubble = bubbles.get(&super::attempt(key, text)).cloned().flatten();
        let on_record = OnRecord {
            call: call.clone(),
            way: Way::Board {
                key: key.to_string(),
                label: label.to_string(),
                text: text.to_string(),
                reply,
                message,
                delivery_id: panels.board_answer_delivery_ids.get(key).cloned(),
            },
            shown: shown(key),
            typed: match (panels.board_answer_notes.get(key), reply) {
                (Some(note), _) => note.clone(),
                (None, true) => label.to_string(),
                (None, false) => note_beside(text, label).unwrap_or_default().to_string(),
            },
        };
        (request, on_record, bubble)
    };
    let calls = &panels.board_answer_calls;
    let mut all: Vec<(u64, OnRecord, Option<String>)> = Vec::new();
    all.extend(
        (panels.board_change_requests.iter())
            .filter_map(|(request, pending)| change(*request, pending, calls.get(request)?)),
    );
    all.extend(
        (panels.board_changes_waiting.iter())
            .filter_map(|(pending, call, request)| change(*request, pending, call)),
    );
    all.extend((panels.board_answer_requests.iter()).filter_map(
        |(request, (key, label, text, reply))| {
            Some(board(
                *request,
                (key, label, text, *reply, false),
                calls.get(request)?,
            ))
        },
    ));
    all.extend(
        (panels.board_answer_sends.iter()).filter_map(|(request, (key, label, reply))| {
            let call = calls.get(request)?;
            let text = call["text"].as_str().unwrap_or_default();
            Some(board(*request, (key, label, text, *reply, true), call))
        }),
    );
    all.extend((panels.board_answer_waiting.iter()).map(
        |(key, label, text, reply, message, call, request)| {
            let text = match message {
                true => call["text"].as_str().unwrap_or_default(),
                false => text,
            };
            board(*request, (key, label, text, *reply, *message), call)
        },
    ));
    // In the order they were asked for.
    all.sort_by_key(|(request, ..)| *request);
    all
}

/// The answers of the calls `requests`: what would go on the record once they are out.
pub(crate) fn of_requests(state: &ChatState, requests: &[u64]) -> Vec<Option<OnRecord>> {
    let all = unsettled(state);
    (requests.iter())
        .map(|request| {
            (all.iter())
                .find(|(of, ..)| of == request)
                .map(|(_, on_record, _)| on_record.clone())
        })
        .collect()
}

/// The bubble `id` for the record.
pub(crate) fn row(state: &ChatState, id: &str) -> Option<KeptSend> {
    let sends = &state.pending.sends;
    (sends.iter())
        .find(|entry| entry.id == id)
        .map(KeptSend::of)
}

/// The bubbles of the unsettled answers, which the record keeps, not the chat's own copy.
pub(crate) fn bubbles_on_their_way(state: &ChatState) -> Vec<String> {
    let panels = &state.extras.panels;
    if panels.board_answer_calls.is_empty()
        && panels.board_changes_waiting.is_empty()
        && panels.board_answer_waiting.is_empty()
    {
        return Vec::new();
    }
    unsettled(state)
        .into_iter()
        .filter_map(|(.., bubble)| bubble)
        .collect()
}

fn record_key(state: &ChatState) -> StorageKey {
    StorageKey {
        store: UNSEND_STORE.to_string(),
        suffix: format!("{}:answers", state.identity.session_key),
    }
}

fn masked(text: &str) -> String {
    crate::composer::secret_like::mask_key_fragments(text).unwrap_or_else(|| text.to_string())
}

/// What this window has to say on the record: its answers that wait out their Undo, and those
/// gxserver has not taken yet.
fn own_entries(state: &ChatState, now: i64) -> Vec<Entry> {
    let own = &state.extras.panels.answers_record.own;
    let on_their_way = unsettled(state).into_iter().map(|(_, answer, bubble)| {
        let row = bubble.and_then(|id| row(state, &id));
        (answer, row, 0)
    });
    held::waiting_on_record(state)
        .into_iter()
        .map(|(answer, row, until_ms)| (answer, row, until_ms + LOOK_AGAIN_AFTER_MS))
        .chain(on_their_way)
        .map(|(answer, row, until_ms)| {
            let id = answer.id();
            // The message that follows a card's record has an id of its own and the same press.
            let pressed = (own.iter().find(|own| own.id == id))
                .or_else(|| own.iter().find(|own| own.key == answer.key()));
            let typed = masked(&answer.typed);
            // Words the record may not hold can't go out again: the reader gets them back masked.
            let whole = typed == answer.typed
                && row.as_ref().is_none_or(|row| masked(&row.text) == row.text);
            Entry {
                id,
                pressed_ms: pressed.map_or(now, |own| own.pressed_ms),
                until_ms,
                typed,
                row: row.filter(|_| whole),
                answer: whole.then_some(answer),
            }
        })
        .collect()
}

fn own_of(entries: &[Entry]) -> Vec<Own> {
    (entries.iter())
        .map(|entry| Own {
            id: entry.id.clone(),
            key: entry
                .answer
                .as_ref()
                .map_or(&entry.id[..], OnRecord::key)
                .to_string(),
            pressed_ms: entry.pressed_ms,
            row: entry.row.is_some(),
        })
        .collect()
}

/// The record with this window's answers as they are now: another window's stay as they stand.
fn merged(stored: Vec<Entry>, had: &[Own], now: Vec<Entry>) -> Vec<Entry> {
    let mine = |id: &str| had.iter().any(|own| own.id == id) || now.iter().any(|e| e.id == id);
    let mut merged: Vec<Entry> = (stored.into_iter())
        .filter(|entry| !mine(&entry.id))
        .collect();
    merged.extend(now);
    merged
}

/// Reads the record when the chat opens, looks again when an Undo elsewhere is over, and writes it
/// when this window's answers changed. Runs after every other family, whose settling changes them.
pub fn settle_record(state: &mut ChatState, event: &Event, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    let now = context.now_millis();
    let key = record_key(state);
    match event {
        Event::ComposerBootRead(_) if !state.extras.panels.answers_record.asked => {
            state.extras.panels.answers_record.asked = true;
            effects.push(Effect::ReadStorage { key: key.clone() });
        }
        Event::StorageLoaded { key: read, value } if *read == key => {
            let stored: Vec<Entry> = (value.as_deref())
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default();
            effects.extend(loaded(state, context, stored));
        }
        _ => {}
    }
    let record = &mut state.extras.panels.answers_record;
    if state.core.timer_fired(LATER_TIMER) && !record.later.is_empty() {
        record.looking = true;
        effects.push(Effect::ReadStorage { key: key.clone() });
    }
    if !state.extras.panels.answers_record.merging && has_changed(state, now) {
        state.extras.panels.answers_record.merging = true;
        effects.push(Effect::ReadStorage { key });
    }
    effects
}

fn has_changed(state: &ChatState, now: i64) -> bool {
    let panels = &state.extras.panels;
    let idle = panels.answers_record.own.is_empty()
        && panels.inbox_catch_up.held.is_empty()
        && panels.board_answer_calls.is_empty()
        && panels.board_changes_waiting.is_empty()
        && panels.board_answer_waiting.is_empty();
    !idle && own_of(&own_entries(state, now)) != panels.answers_record.own
}

fn loaded(state: &mut ChatState, context: &ChatContext, stored: Vec<Entry>) -> Vec<Effect> {
    let now = context.now_millis();
    let mut effects = Vec::new();
    let record = &mut state.extras.panels.answers_record;
    let first = !std::mem::replace(&mut record.read, true);
    if std::mem::take(&mut record.looking) {
        for entry in std::mem::take(&mut record.later) {
            if stored.iter().any(|still| still.id == entry.id) {
                effects.extend(take_over(state, context, entry));
            } else if let Some(row) = &entry.row {
                // Undone, or sent by the window it was given in.
                sends::drop_send(state, &row.id);
            }
        }
    }
    if first {
        let known = unsettled(state);
        let known = |id: &str| known.iter().any(|(_, answer, _)| answer.id() == id);
        let entries: Vec<Entry> = (stored.iter())
            .filter(|entry| !known(&entry.id))
            .cloned()
            .collect();
        let mut wait = 0;
        for entry in entries {
            let left = (entry.until_ms - now).min(LONGEST_WAIT_MS);
            if left <= 0 {
                effects.extend(take_over(state, context, entry));
                continue;
            }
            if let Some(row) = &entry.row {
                draw_waiting(state, row.clone());
            }
            wait = wait.max(left);
            state.extras.panels.answers_record.later.push(entry);
        }
        if wait > 0 {
            let timers = &mut state.core.timers;
            timers.arm(LATER_TIMER, context.now_ms, wait as f64);
        }
    }
    let entries = own_entries(state, now);
    let own = own_of(&entries);
    let record = &mut state.extras.panels.answers_record;
    let merges = std::mem::take(&mut record.merging) || own != record.own;
    if merges {
        let had = std::mem::replace(&mut record.own, own);
        let value = merged(stored.clone(), &had, entries);
        if value != stored {
            effects.push(Effect::WriteStorage {
                key: record_key(state),
                value: (!value.is_empty())
                    .then(|| serde_json::to_string(&value).unwrap_or_default()),
                durable: true,
            });
        }
    }
    effects
}

/// Draws the bubble of an answer that another window may still undo.
fn draw_waiting(state: &mut ChatState, row: KeptSend) {
    let id = draw(state, row);
    if let Some(entry) = state.pending.sends.iter_mut().find(|entry| entry.id == id) {
        entry.card = Some(CardSend::Undoable);
        entry.awaiting_attachments = true;
    }
}

/// Takes an answer an earlier run of this chat left behind: its bubble stands in the chat and it
/// goes again. One that is too old, or whose words the record could not hold, comes back to the
/// chat box instead.
fn take_over(state: &mut ChatState, context: &ChatContext, entry: Entry) -> Vec<Effect> {
    state.extras.panels.answers_record.own.push(Own {
        id: entry.id.clone(),
        key: (entry.answer.as_ref())
            .map_or(&entry.id[..], OnRecord::key)
            .to_string(),
        pressed_ms: entry.pressed_ms,
        row: entry.row.is_some(),
    });
    let old = context.now_millis() - entry.pressed_ms > SEND_AGAIN_FOR_MS;
    let Some(kept) = entry.answer.filter(|_| !old) else {
        if let Some(row) = &entry.row {
            sends::drop_send(state, &row.id);
        }
        return held::not_sent(&entry.typed, held::MAYBE_SENT);
    };
    let bubble = entry.row.map(|row| draw(state, row));
    let panels = &mut state.extras.panels;
    let key = kept.key().to_string();
    if let Some((answer, version)) = kept.shown {
        panels.board_answers.entry(key.clone()).or_insert(answer);
        if let Some(version) = version {
            (panels.board_answer_versions)
                .entry(key.clone())
                .or_insert(version);
        }
    }
    match kept.way {
        Way::Recent { change, thread, .. } => {
            let words = kept.typed;
            let reply = PendingBoardChange::RecentReply {
                key,
                words,
                change,
                bubble,
                thread,
            };
            panels.board_changes_waiting.push((reply, kept.call, 0));
        }
        Way::Status { reply, .. } => {
            let answer = PendingBoardChange::AnswerSuggestion {
                key,
                previous_answer: None,
                previous_version: None,
                reply_text: reply.then_some(kept.typed),
                bubble,
                queued: kept.call["op"] == "do",
            };
            panels.board_changes_waiting.push((answer, kept.call, 0));
        }
        Way::Board {
            label,
            text,
            reply,
            message,
            delivery_id,
            ..
        } => {
            if let Some(id) = delivery_id {
                panels.board_answer_delivery_ids.insert(key.clone(), id);
            }
            // The note that went with a pick as one text, for an older gxserver.
            if reply && kept.typed != label {
                panels.board_answer_notes.insert(key.clone(), kept.typed);
            }
            (panels.board_answer_bubbles).insert(super::attempt(&key, &text), bubble);
            (panels.board_answer_waiting).push((key, label, text, reply, message, kept.call, 0));
        }
    }
    arm_retry(state, context);
    state.core.request_publish();
    Vec::new()
}

/// Puts the bubble back where it stood, unless the chat's own copy did.
fn draw(state: &mut ChatState, row: KeptSend) -> String {
    let id = row.id.clone();
    let sends = &mut state.pending.sends;
    sends.retain(|entry| entry.id != id);
    let entry = PendingSend {
        card: Some(CardSend::OnItsWay),
        ..row.echo()
    };
    let at = (sends.iter())
        .position(|other| other.sent_at_ms > entry.sent_at_ms)
        .unwrap_or(sends.len());
    sends.insert(at, entry);
    state.messages.new_composition_identity();
    id
}
