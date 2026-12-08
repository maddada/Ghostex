//! The agent's answer that a short closing line followed: it stays in view with the turn's reply
//! instead of folding into "Worked for".
//!
//! CDXC:SessionChat 2026-12-08 DECISION:
//! GitHub #1416, picked "fix with a thread" in the user's GitHub triage: an agent wrote a full answer, made one small call (setting a status) and ended with a one-line message; the turn kept only that line in view and folded the answer into "Worked for 11s · 3 tool calls", so the answer vanished while the reader was reading it. When a finished turn's reply is short (one paragraph of at most [`CLOSING_MOST`] characters) and the agent's words before it are a real answer (at least [`ANSWER_LEAST`] characters) with at most [`CALLS_BETWEEN_MOST`] calls and no other words between them, the answer is drawn as part of the reply, before the closing line, and its words leave the fold (the calls stay in it and keep their count). Longer turns, where words between calls are commentary, fold as before. gxserver keeps such an answer in view in an older turn it folds (`session_chat_history.rs`), using [`is_short_closing`] and [`is_answer`].

use std::sync::Arc;

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole};

use crate::questions::exchange::is_question_tool_name;
use crate::state::ChatRow;
use crate::transcript::jsstr::js_trim;
use crate::transcript::turns::has_agent_response_content;

/// The longest closing line, in characters, that does not count as a reply of its own.
pub const CLOSING_MOST: usize = 280;
/// The shortest words, in characters, that count as an answer rather than commentary.
pub const ANSWER_LEAST: usize = 300;
/// The most calls between the answer and the closing line.
pub const CALLS_BETWEEN_MOST: usize = 2;

/// Where a row's last run of words is: the text blocks that end at its last text block.
fn last_words(blocks: &[ChatBlock]) -> Option<std::ops::Range<usize>> {
    let end = blocks.iter().rposition(
        |block| matches!(block, ChatBlock::Text { text } if !js_trim(text).is_empty()),
    )?;
    let start = blocks[..end]
        .iter()
        .rposition(|block| !matches!(block, ChatBlock::Text { .. }))
        .map_or(0, |at| at + 1);
    Some(start..end + 1)
}

fn words(blocks: &[ChatBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            ChatBlock::Text { text } => Some(js_trim(text)),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The turn's reply is only a short closing line: one paragraph of at most [`CLOSING_MOST`]
/// characters.
pub fn is_short_closing(message: &ChatMessage) -> bool {
    if message.role != ChatRole::Assistant {
        return false;
    }
    let text = words(&message.blocks);
    !text.is_empty() && !text.contains("\n\n") && text.chars().count() <= CLOSING_MOST
}

/// The row's last words are an answer, at least [`ANSWER_LEAST`] characters.
pub fn is_answer(message: &ChatMessage) -> bool {
    message.role == ChatRole::Assistant
        && last_words(&message.blocks)
            .is_some_and(|run| words(&message.blocks[run]).chars().count() >= ANSWER_LEAST)
}

/// The calls in a row between the answer and the closing line, or `None` when one asks the user.
pub fn calls_in(row: &ChatMessage) -> Option<usize> {
    calls(&row.blocks)
}

/// The calls the answer's row makes after its words.
pub fn calls_after_answer(answer: &ChatMessage) -> Option<usize> {
    let end = last_words(&answer.blocks).map_or(0, |run| run.end);
    calls(&answer.blocks[end..])
}

/// The calls the closing line's row makes before its words.
pub fn calls_before_closing(closing: &ChatMessage) -> Option<usize> {
    let start = last_words(&closing.blocks).map_or(0, |run| run.start);
    calls(&closing.blocks[..start])
}

/// The calls among `blocks`, or `None` when one of them asks the user (its card stays in view).
fn calls(blocks: &[ChatBlock]) -> Option<usize> {
    let mut count = 0;
    for block in blocks {
        if let ChatBlock::ToolCall { name, .. } = block {
            if is_question_tool_name(name) {
                return None;
            }
            count += 1;
        }
    }
    Some(count)
}

/// The index in `rows` (a finished turn's rows after the chat's tool fold) of the answer to keep in
/// view with the reply at `final_at`, when that reply is a short closing line after it.
pub(crate) fn kept_answer(rows: &[ChatRow], final_at: usize) -> Option<usize> {
    let closing = rows.get(final_at)?;
    if !is_short_closing(closing) {
        return None;
    }
    let at = rows[..final_at]
        .iter()
        .rposition(|row| has_agent_response_content(row))?;
    let answer = &rows[at];
    if !is_answer(answer) {
        return None;
    }
    let mut between = calls_after_answer(answer)? + calls_before_closing(closing)?;
    for row in &rows[at + 1..final_at] {
        if !matches!(
            row.role,
            ChatRole::Assistant | ChatRole::Reasoning | ChatRole::Tool
        ) {
            return None;
        }
        between += calls_in(row)?;
    }
    (between <= CALLS_BETWEEN_MOST).then_some(at)
}

/// The reply drawn in view: the answer's words, then the closing line, as one text.
pub(crate) fn with_answer(closing: &ChatRow, answer: &ChatMessage) -> ChatRow {
    let Some(run) = last_words(&answer.blocks) else {
        return closing.clone();
    };
    let answer_words = words(&answer.blocks[run]);
    let mut reply = ChatMessage::clone(closing);
    match reply
        .blocks
        .iter()
        .position(|block| matches!(block, ChatBlock::Text { .. }))
    {
        Some(at) => {
            if let ChatBlock::Text { text } = &mut reply.blocks[at] {
                *text = format!("{answer_words}\n\n{}", js_trim(text));
            }
        }
        None => reply
            .blocks
            .insert(0, ChatBlock::Text { text: answer_words }),
    }
    Arc::new(reply)
}

/// A row of the fold with the answer's words taken out; `None` when nothing else is left.
pub(crate) fn without_answer(row: &ChatRow) -> Option<ChatRow> {
    let Some(run) = last_words(&row.blocks) else {
        return Some(row.clone());
    };
    let mut rest = ChatMessage::clone(row);
    rest.blocks.drain(run);
    (!rest.blocks.is_empty()).then(|| Arc::new(rest))
}

/// The turn's fold rows with the kept answer's words taken out of the row `answer_id` names.
pub(crate) fn fold_without_answer(rows: Vec<ChatRow>, answer_id: Option<&str>) -> Vec<ChatRow> {
    let Some(answer_id) = answer_id else {
        return rows;
    };
    rows.into_iter()
        .filter_map(|row| {
            if row.id == answer_id {
                without_answer(&row)
            } else {
                Some(row)
            }
        })
        .collect()
}
