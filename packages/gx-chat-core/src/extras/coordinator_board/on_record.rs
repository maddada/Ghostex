//! The answers from the Inbox that gxserver has not taken yet, for this device's record
//! (`composer/unsend.rs`): the chat opened again sends them again.
//!
//! CDXC:Inbox 2026-12-29 WHY:
//! An answer that met a lost connection waited in this core alone (`wait_out_answer`), while its
//! bubble was kept with the chat as a sent message. Closing the app before the connection was back
//! lost the answer, and the chat still showed it as sent. What is on the record is the call itself,
//! under the ids it had, so gxserver takes it once whether or not an earlier try arrived.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::arm_retry;
use crate::effect::Effect;
use crate::session::persistence::KeptSend;
use crate::session::sends;
use crate::state::{CardSend, ChatContext, ChatState, PendingBoardChange, PendingSend};

/// After this long the words come back instead: gxserver forgets which sends it has taken after a
/// day (server/src/session_chat_send_requests.rs), and the answer may be about something long over.
const SEND_AGAIN_FOR_MS: i64 = 12 * 60 * 60 * 1_000;

/// One answer on its way, or waiting out its Undo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnRecord {
    call: Value,
    way: Way,
    /// The card it answered, as the chat shows it: its answer, and the version it was given on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shown: Option<(String, Option<String>)>,
    /// What the reader typed, empty for a pick.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    typed: String,
    since_ms: i64,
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
    pub(crate) fn id(&self) -> String {
        let name = self.call["sendRequestId"].as_str();
        format!("answer:{}:{}", self.key(), name.unwrap_or_default())
    }

    pub(crate) fn typed(&self) -> &str {
        &self.typed
    }

    /// Without its call and words, for a record that may not hold them.
    pub(crate) fn without_words(self) -> Self {
        let key = self.key().to_string();
        Self {
            call: Value::Null,
            way: Way::Status { key, reply: true },
            shown: None,
            typed: String::new(),
            since_ms: self.since_ms,
        }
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
    let since = |bubble: &Option<String>| {
        (bubble.as_ref())
            .and_then(|id| state.pending.sends.iter().find(|entry| &entry.id == id))
            .map_or(0, |entry| entry.sent_at_ms)
    };
    let shown = |key: &str| {
        let answer = panels.board_answers.get(key)?.clone();
        Some((answer, panels.board_answer_versions.get(key).cloned()))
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
            since_ms: since(&bubble),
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
            typed: if reply {
                label.to_string()
            } else {
                String::new()
            },
            since_ms: since(&bubble),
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

/// Every unsettled answer with its bubble, oldest first.
pub(crate) fn on_their_way(state: &ChatState) -> Vec<(OnRecord, Option<KeptSend>)> {
    unsettled(state)
        .into_iter()
        .map(|(_, on_record, bubble)| (on_record, bubble.and_then(|id| row(state, &id))))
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

/// Draws the bubble of an answer that another window may still undo ([`restore`] comes after).
pub(crate) fn draw_waiting(state: &mut ChatState, row: KeptSend) {
    let id = draw(state, row);
    if let Some(entry) = state.pending.sends.iter_mut().find(|entry| entry.id == id) {
        entry.card = Some(CardSend::Undoable);
        entry.awaiting_attachments = true;
    }
}

/// Takes an answer an earlier run of this chat left behind: its bubble stands in the chat and it
/// goes again. `text` is what was typed, as the record may show it; when that is not the whole of
/// it, or it is too old, the words come back to the chat box instead.
pub(crate) fn restore(
    state: &mut ChatState,
    context: &ChatContext,
    kept: OnRecord,
    row: Option<KeptSend>,
    text: &str,
) -> Vec<Effect> {
    let known = unsettled(state)
        .iter()
        .any(|(_, on, _)| on.id() == kept.id());
    if known {
        return Vec::new();
    }
    let since = (row.as_ref()).map_or(kept.since_ms, |row| row.sent_at_ms);
    let old = since > 0 && context.now_millis() - since > SEND_AGAIN_FOR_MS;
    if old || kept.call.is_null() {
        if let Some(row) = &row {
            sends::drop_send(state, &row.id);
        }
        return crate::extras::inbox_catch_up::held::not_sent(
            text,
            crate::extras::inbox_catch_up::held::MAYBE_SENT,
        );
    }
    let bubble = row.map(|row| draw(state, row));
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
