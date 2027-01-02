//! A list that begins inside a turn, whose prompt is still to come (`session/older_rows.rs`).
//!
//! CDXC:SessionChat 2027-01-02 WHY: a finished turn is one line and its reply, and every pass finds
//! it by its prompt. Without one its last steps stood in the list as rows of their own, and folded
//! into that line as soon as the prompt came, a moment after the chat had opened. So the passes get
//! a prompt that stands in for it and is never drawn: the line is there from the start, and what the
//! real one brings are words in it (how long, how many calls) and rows above it.

use std::sync::Arc;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource};

use crate::state::ChatRow;
use crate::transcript::transcript::TranscriptProjection;
use crate::transcript::turns::RenderItem;

/// The id of the prompt that stands in, which is the turn's line's too.
const STAND_IN: &str = "turn-start";

/// Whether this is the prompt that stands in.
pub(crate) fn stands_in(message: &ChatMessage) -> bool {
    message.id == STAND_IN && message.source == ChatSource::Client
}

/// Puts a prompt above `rows`, which begin inside a turn. It has no time, as nobody knows it.
pub(crate) fn put(rows: &mut Vec<ChatRow>) {
    let prompt = ChatMessage {
        id: STAND_IN.to_string(),
        role: ChatRole::User,
        blocks: vec![ChatBlock::Text {
            text: "Prompt".to_string(),
        }],
        async_questions: None,
        timestamp: None,
        source: ChatSource::Client,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: None,
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    };
    rows.insert(0, Arc::new(prompt));
}

/// Takes it out again. Only the line of its turn still names it.
pub(crate) fn take_out(projection: &mut TranscriptProjection) {
    let drawn = |item: &RenderItem| !matches!(item, RenderItem::Message(row) if stands_in(row));
    projection.items.retain(drawn);
    projection.normalized.retain(|row| !stands_in(row));
    projection.rendered.retain(|row| !stands_in(row));
    projection
        .prompt_turns
        .retain(|turn| !stands_in(&turn.user));
    projection.live_ids.retain(|id| id != STAND_IN);
}
