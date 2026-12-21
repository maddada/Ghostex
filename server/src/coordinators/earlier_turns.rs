//! Replies of turns that ended since a thread's last report, other than its newest one.

use serde_json::Value;

use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};

/// What one transcript row means for finding where turns ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EarlierTurnRowKind {
    /// The agent's words with no tool call in the row: a turn's last reply when a prompt follows.
    Reply(String),
    /// The agent's own work inside a turn: a tool call or result, or a background job or
    /// sub-agent handing its result back (`<agent-message …>`, `<task-notification>`).
    Work,
    /// Someone or something started a turn: a message, a coordinator note, a scheduled wake-up.
    Prompt,
    /// Rows that say nothing about turns (system rows, thinking, queued prompts).
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct EarlierTurnRow {
    pub kind: EarlierTurnRowKind,
    /// The row's transcript time (ms), when it has one.
    pub at: Option<i64>,
    /// The row's id, when the reader has one (a remote `readSessionChat` row).
    pub id: Option<String>,
}

/// Rows a harness types into the session as part of the agent's own work: they never start a
/// turn of their own.
const OWN_WORK_OPENINGS: &[&str] = &[
    "<agent-message",
    "<task-notification>",
    "<teammate-message",
    "<system-reminder>",
];

/// Whether a user row's text is a background job or sub-agent handing its result back (or a
/// harness reminder) rather than something that starts a turn.
pub(crate) fn is_own_work_row_text(text: &str) -> bool {
    let text = text.trim_start();
    OWN_WORK_OPENINGS
        .iter()
        .any(|opening| text.starts_with(opening))
}

fn row_kind(role: Option<SessionChatRole>, text: &str, tool: bool) -> EarlierTurnRowKind {
    match role {
        Some(SessionChatRole::Assistant) if tool => EarlierTurnRowKind::Work,
        Some(SessionChatRole::Assistant) if !text.is_empty() => {
            EarlierTurnRowKind::Reply(text.to_string())
        }
        Some(SessionChatRole::User) if tool => EarlierTurnRowKind::Work,
        Some(SessionChatRole::User) if text.is_empty() => EarlierTurnRowKind::Other,
        Some(SessionChatRole::User) if is_own_work_row_text(text) => EarlierTurnRowKind::Work,
        Some(SessionChatRole::User) => EarlierTurnRowKind::Prompt,
        _ => EarlierTurnRowKind::Other,
    }
}

/// One local transcript message as an [`EarlierTurnRow`].
pub(crate) fn earlier_turn_row(message: &SessionChatMessage) -> EarlierTurnRow {
    if message.queued {
        return EarlierTurnRow {
            kind: EarlierTurnRowKind::Other,
            at: message.timestamp,
            id: None,
        };
    }
    let text = message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let tool = message.blocks.iter().any(|block| {
        matches!(
            block,
            SessionChatBlock::ToolCall { .. } | SessionChatBlock::ToolResult { .. }
        )
    });
    EarlierTurnRow {
        kind: row_kind(Some(message.role), &text, tool),
        at: message.timestamp,
        id: None,
    }
}

/// One message of a `readSessionChat` answer (another computer's thread) as an [`EarlierTurnRow`].
pub(crate) fn earlier_turn_row_json(message: &Value) -> EarlierTurnRow {
    let id = message
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let at = message.get("timestamp").and_then(Value::as_i64);
    if message.get("queued").and_then(Value::as_bool) == Some(true) {
        return EarlierTurnRow {
            kind: EarlierTurnRowKind::Other,
            at,
            id,
        };
    }
    let blocks = message
        .get("blocks")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let text = blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let tool = blocks.iter().any(|block| {
        matches!(
            block.get("type").and_then(Value::as_str),
            Some("tool-call" | "tool-result")
        )
    });
    let role = match message.get("role").and_then(Value::as_str) {
        Some("assistant") => Some(SessionChatRole::Assistant),
        Some("user") => Some(SessionChatRole::User),
        _ => None,
    };
    EarlierTurnRow {
        kind: row_kind(role, &text, tool),
        at,
        id,
    }
}

/// The last replies of turns that ended after `is_new` starts holding, oldest first: a reply
/// directly followed (system rows aside) by a prompt that started the next turn.
///
/// CDXC:Coordinators 2026-12-10 FIX:
/// GitHub #1525: a thread ended a turn with a finished Live page, then ended a second short turn a
/// few seconds later; the report read only the newest reply, so the first turn's report (and its
/// page) never reached the coordinator. A report now also carries the final reply of every turn
/// that ended since the last report. Only a prompt counts as a turn boundary: a sub-agent's or
/// background job's hand-back (`<agent-message …>`, `<task-notification>`) is the agent's own work
/// inside the turn (GitHub #1529), and a message folded into a running turn follows a tool row,
/// not a reply, so neither makes a mid-turn line look like a finished turn.
pub(crate) fn earlier_turn_replies(
    rows: &[EarlierTurnRow],
    is_new: impl Fn(&EarlierTurnRow) -> bool,
) -> Vec<String> {
    let mut replies = Vec::new();
    let mut last: Option<&EarlierTurnRow> = None;
    for row in rows {
        match &row.kind {
            EarlierTurnRowKind::Other => continue,
            EarlierTurnRowKind::Prompt => {
                if let Some(reply) = last.filter(|reply| is_new(reply)) {
                    if let EarlierTurnRowKind::Reply(text) = &reply.kind {
                        if !replies.contains(text) {
                            replies.push(text.clone());
                        }
                    }
                }
            }
            _ => {}
        }
        last = Some(row);
    }
    replies
}

/// The rows after the one with id `reported_id` (all rows when it is not among them, as they are
/// the newest page); `None` reported id means nothing is known to be new.
pub(crate) fn earlier_turn_replies_after_id(
    rows: &[EarlierTurnRow],
    reported_id: Option<&str>,
) -> Vec<String> {
    let Some(reported_id) = reported_id else {
        return Vec::new();
    };
    let start = rows
        .iter()
        .position(|row| row.id.as_deref() == Some(reported_id))
        .map_or(0, |index| index + 1);
    earlier_turn_replies(&rows[start..], |_| true)
}
