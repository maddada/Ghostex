use super::*;

/// The changes that are the coordinator's own and so make a card in its turn. The user's answer
/// on a card (`answer`) and the move from the board (`moved`) do not.
/// A turn that changed more items than this shows one card for them all.
pub(super) const TURN_CARDS_MAX: usize = 3;

pub(super) const TURN_KINDS: [&str; 12] = [
    "add", "now", "step", "ask", "wait", "done", "drop", "restore", "status", "edit", "thread",
    "settle",
];

pub(super) fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn at_ms(at: &str) -> Option<i64> {
    crate::jstime::parse_iso_millis_utc(at).map(|at| at as i64)
}

/// One turn of the chat: from a message of the user's (or a thread's report) to the next.
#[derive(Clone, Debug)]
pub struct Turn {
    pub(super) start_ms: i64,
    /// The message starting it.
    pub(super) id: String,
    /// The last reply of the agent's in it that has words, which its cards sit under.
    pub(super) anchor: Option<String>,
}

/// The chat's turns, read once for everything a document builds from them: the cards, the dock
/// and every row of the Work panel.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User: "sending messages is the most important part of this app and it's broken", after messages
/// sent from his coordinator's chat reached the agent 7 to 18 seconds late. Every chat runs on one
/// engine thread, which a sample of his app showed busy 40% of the time, more than half of it
/// here: the Work panel was built again on nearly every event (its kept copy ran out with every
/// minute of every one of 231 items, about three times a second), and each of its rows walked the
/// whole chat for its Show in chat, copying every reply's text to ask whether it had words. One
/// walk now serves a whole document, it copies nothing (`prose::has_prose`), and the kept panel
/// stands until a label on it really changes (`coordinator_board/kept.rs` `ages_change_at`).
/// `tests/coordinator_chat_event_cost.rs` pins both.
pub fn turns(state: &ChatState) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    for message in &state.messages.composed {
        if message.role == ChatRole::User {
            let start_ms = message
                .timestamp
                .or_else(|| turns.last().map(|turn| turn.start_ms))
                .unwrap_or(i64::MIN);
            turns.push(Turn {
                start_ms,
                id: message.id.clone(),
                anchor: None,
            });
        } else if message.role == ChatRole::Assistant {
            let Some(turn) = turns.last_mut() else {
                continue;
            };
            if crate::transcript::prose::has_prose(&message.blocks) {
                turn.anchor = Some(message.id.clone());
            }
        }
    }
    turns
}

/// What of `turns` a kept Show in chat depends on: how many there are, the first (older turns
/// loaded above it), and the newest with the reply its cards sit under. A turn before the newest
/// keeps its reply, so these four say whether any row's place in the chat moved.
pub fn turns_mark(turns: &[Turn]) -> (usize, String, String, Option<String>) {
    let id = |turn: Option<&Turn>| turn.map(|turn| turn.id.clone()).unwrap_or_default();
    (
        turns.len(),
        id(turns.first()),
        id(turns.last()),
        turns.last().and_then(|turn| turn.anchor.clone()),
    )
}

/// [`turns`] for a chat with work items, and none for any other: only their cards read them.
pub fn turns_for_work(state: &ChatState) -> Vec<Turn> {
    let has_work = crate::extras::work_source::work_of(state).is_some();
    if has_work {
        turns(state)
    } else {
        Vec::new()
    }
}

/// Cached [`turns_for_work`] output, reused while `state.messages.composed` has not moved.
#[derive(Clone, Debug)]
pub struct KeptTurns {
    compose_generation: u64,
    composed_len: usize,
    first_id: Option<String>,
    last_id: Option<String>,
    last_blocks: Option<usize>,
    last_timestamp: Option<i64>,
    last_has_prose: bool,
    turns: std::sync::Arc<Vec<Turn>>,
}

/// [`turns_for_work`], reusing `kept` while `state.messages.composed` holds.
pub fn turns_for_work_kept(
    state: &ChatState,
    kept: &mut Option<KeptTurns>,
) -> Option<std::sync::Arc<Vec<Turn>>> {
    if crate::extras::work_source::work_of(state).is_none() {
        *kept = None;
        return None;
    }
    let composed = &state.messages.composed;
    let compose_generation = state.messages.compose_generation;
    let composed_len = composed.len();
    let first_id = composed.first().map(|message| message.id.as_str());
    let last = composed.last();
    let last_id = last.map(|message| message.id.as_str());
    let last_blocks = last.map(|message| message.blocks.len());
    let last_timestamp = last.and_then(|message| message.timestamp);
    let last_has_prose = last.is_some_and(|message| {
        message.role == ChatRole::Assistant && crate::transcript::prose::has_prose(&message.blocks)
    });
    if let Some(entry) = kept.as_ref() {
        if entry.compose_generation == compose_generation
            && entry.composed_len == composed_len
            && entry.first_id.as_deref() == first_id
            && entry.last_id.as_deref() == last_id
            && entry.last_blocks == last_blocks
            && entry.last_timestamp == last_timestamp
            && entry.last_has_prose == last_has_prose
        {
            return Some(std::sync::Arc::clone(&entry.turns));
        }
    }
    let built = std::sync::Arc::new(turns(state));
    *kept = Some(KeptTurns {
        compose_generation,
        composed_len,
        first_id: first_id.map(str::to_string),
        last_id: last_id.map(str::to_string),
        last_blocks,
        last_timestamp,
        last_has_prose,
        turns: std::sync::Arc::clone(&built),
    });
    Some(built)
}

/// The turn a change at `at` happened in: the last one that started at or before it.
pub(super) fn turn_of(turns: &[Turn], at: i64) -> Option<usize> {
    let after = turns.partition_point(|turn| turn.start_ms <= at);
    after.checked_sub(1)
}
