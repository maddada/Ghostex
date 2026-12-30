//! What a turn that closes with a bare `ok` really ended with, when a message Ghostex or another
//! agent sent (a thread's report, a note) reached the agent in the middle of it: the `ok` answers
//! that message, and the agent's words before it are the turn's reply.
//!
//! CDXC:SessionChat 2026-12-30 WHY: GitHub #3376: a report that lands while a coordinator works on the user's message is the newest prompt of that turn, and the coordinator is told to answer it with "ok". Read by that newest prompt alone, the user's answer was stored as already seen (no dot, no notification), a notification had only "ok" to show, and a collapsed older turn kept only "ok" in view.
//! SEE-ALSO: `without_note_turns_after` in packages/gx-chat-core/src/session/appended_notes.rs, which leaves the same `ok` out of the chat.

use std::collections::HashSet;

use ghostex_gx_chat_core::protocol::{ChatMessage, ChatRole};
use ghostex_gx_chat_core::session::appended_notes::{is_acknowledgement, is_real_reply};
use ghostex_gx_chat_core::transcript::noise::{
    is_command_output_turn, is_command_turn, suppressed_turn_label, INTERRUPTED_LABEL,
};
use ghostex_gx_chat_core::transcript::turns::{is_settled_reply, passed_over_before_wake};

use crate::coordinators::is_internal_coordinator_wake_text;
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use crate::session_chat_fork_stitch::FORK_BOUNDARY_MESSAGE_ID_PREFIX;
use crate::session_chat_history::chat_row;

/// The turn a closing `ok` ended, read back from it.
#[derive(Debug, PartialEq)]
pub(crate) struct AckedTurn {
    /// The agent's newest words before the `ok` that say more, by their place in the rows.
    pub(crate) answer: Option<usize>,
    /// The turn answers a message the user wrote, so its end is news for the user.
    pub(crate) users: bool,
    /// That message, by its place in the rows, where the rows at hand hold it.
    pub(crate) asked: Option<usize>,
    /// A message that is not the user's reached the agent in the turn, or opened it.
    pub(crate) internal: bool,
}

/// The turn that the bare acknowledgement (or another last reply) at `at` closes. It runs back past every message
/// `is_internal` accepts that reached the agent while it worked, up to the one that opened it.
///
/// `since_ms` is when the agent started to work, where that is known: a reply written after it
/// had no turn end of its own yet, so the turn it answers is still this one, even where the rows
/// read as if the next message had opened a new one. `more_before`: the chat holds rows before
/// these, so what the oldest of them joined is not known.
pub(crate) fn turn_before_ack(
    rows: &[SessionChatMessage],
    at: usize,
    since_ms: Option<i64>,
    more_before: bool,
    is_internal: impl Fn(&str) -> bool,
) -> AckedTurn {
    let mut answer = None;
    let mut internal = false;
    // The message read last opened a turn of its own after the reply that comes next.
    let mut opened = false;
    // The row read last is one the chat keeps out of its turns, such as a background task's end,
    // which wakes an agent that had finished.
    let mut woken = false;
    for index in (0..at).rev() {
        let message = &rows[index];
        if message.queued || message.role == SessionChatRole::System {
            if message.id.starts_with(FORK_BOUNDARY_MESSAGE_ID_PREFIX) {
                opened = true;
                break;
            }
            continue;
        }
        let Some(row) = chat_row(message) else {
            continue;
        };
        if suppressed_turn_label(&row).as_deref() == Some(INTERRUPTED_LABEL) {
            // The user stopped the turn before this one: no answer is owed there.
            opened = true;
            break;
        }
        // What a command the user typed answers is theirs too, though it is no bubble.
        let command = is_command_turn(&row);
        if !command && passed_over_before_wake(&row) {
            woken = true;
            continue;
        }
        let unannounced = since_ms
            .zip(message.timestamp)
            .map(|(since, written)| written >= since);
        if std::mem::take(&mut woken) && unannounced == Some(false) && is_settled_reply(&row) {
            opened = true;
            break;
        }
        if opened {
            if unannounced != Some(true) {
                break;
            }
            opened = false;
            answer = None;
        }
        match row.role {
            ChatRole::User if !command && is_internal(&text(message)) => {
                internal = true;
                opened = opens_own_turn(rows, index, &row, more_before);
            }
            ChatRole::User => {
                return AckedTurn {
                    answer,
                    users: true,
                    asked: (!command).then_some(index),
                    internal,
                }
            }
            ChatRole::Assistant if answer.is_none() && is_real_reply(&row) => answer = Some(index),
            _ => {}
        }
    }
    // A turn that began before the rows at hand may be the user's: never taken for seen.
    AckedTurn {
        answer,
        users: !opened,
        asked: None,
        internal,
    }
}

/// The ids of the replies among `rows` that the chat shows in place of a closing `ok`, so a
/// collapsed turn keeps them in view. An `ok` in a turn no such message reached is the reply.
pub(crate) fn answers_before_acks(rows: &[SessionChatMessage]) -> HashSet<String> {
    (0..rows.len())
        .filter(|at| is_ack(&rows[*at]))
        .filter_map(|at| {
            let turn = turn_before_ack(rows, at, None, true, is_internal_coordinator_wake_text);
            turn.answer.filter(|_| turn.internal)
        })
        .map(|at| rows[at].id.clone())
        .collect()
}

/// Whether `message` is the agent's bare acknowledgement, told apart from a longer row by its size
/// before anything of it is read.
fn is_ack(message: &SessionChatMessage) -> bool {
    message.role == SessionChatRole::Assistant
        && !message.queued
        && message.blocks.iter().map(length).sum::<usize>() <= 32
        && !text(message).is_empty()
        && chat_row(message).is_some_and(|row| is_acknowledgement(&row))
}

fn length(block: &SessionChatBlock) -> usize {
    match block {
        SessionChatBlock::Text { text } => text.len(),
        _ => usize::from(u8::MAX),
    }
}

/// Whether the message at `index` reached an agent that had finished its reply, by the rows alone.
fn opens_own_turn(
    rows: &[SessionChatMessage],
    index: usize,
    row: &ChatMessage,
    more_before: bool,
) -> bool {
    let turn = |message: &SessionChatMessage| {
        message
            .turn_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
    };
    // Codex stamps every row of one running turn with its id.
    if turn(&rows[index]).is_some_and(|id| {
        rows[..index]
            .iter()
            .rev()
            .take(64)
            .any(|earlier| turn(earlier).as_ref() == Some(&id))
    }) {
        return false;
    }
    rows[..index]
        .iter()
        .rev()
        .filter(|before| !before.queued && before.role != SessionChatRole::System)
        .filter_map(chat_row)
        .find(|before| {
            is_command_turn(before)
                || is_command_output_turn(before)
                || !passed_over_before_wake(before)
        })
        .map_or(!more_before, |before| {
            // A command that printed its answer has run, like a finished reply; one still without
            // is what the agent works on.
            (is_settled_reply(&before) || is_command_output_turn(&before))
                // OMP stamps a message typed mid-response before that response's end.
                && !matches!((row.timestamp, before.timestamp), (Some(typed), Some(reply)) if typed < reply)
        })
}

fn text(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "Ghostex thread report: finished its turn.";

    /// One row per entry, a second apart: `u` a message, `a` the agent's words, `t` its call's
    /// result.
    fn rows(entries: &[(&str, &str)]) -> Vec<SessionChatMessage> {
        entries
            .iter()
            .enumerate()
            .map(|(at, (kind, text))| {
                let (role, block) = match *kind {
                    "u" => ("user", serde_json::json!({"type": "text", "text": text})),
                    "a" => (
                        "assistant",
                        serde_json::json!({"type": "text", "text": text}),
                    ),
                    _ => (
                        "tool",
                        serde_json::json!({"type": "tool-result", "output": text, "callId": "c"}),
                    ),
                };
                serde_json::from_value(serde_json::json!({
                    "id": format!("row{at}"), "role": role, "source": "transcript",
                    "timestamp": at as i64 * 1_000, "byteOffset": at * 100, "blocks": [block],
                }))
                .expect("row")
            })
            .collect()
    }

    /// The answer the closing `ok` stands after and whether its turn is the user's, for an agent
    /// that started to work at row `since`.
    fn read(entries: &[(&str, &str)], since: usize, more: bool) -> (Option<String>, bool) {
        let rows = rows(entries);
        let turn = turn_before_ack(
            &rows,
            rows.len() - 1,
            Some(since as i64 * 1_000),
            more,
            is_internal_coordinator_wake_text,
        );
        (turn.answer.map(|at| text(&rows[at])), turn.users)
    }

    /// GitHub #1192 and #3376: an answer to the user was lost behind the "ok" to a message that
    /// joined its turn, and stored as already seen.
    #[test]
    fn an_answer_a_report_joined_stays_the_users() {
        let answer = Some("It is 12.".to_string());
        let deploy = "<command-name>/deploy</command-name>\n<command-message>deploy</command-message>\n<command-args></command-args>";
        let skill = "<ghostex-system>\nUse the skill.\n</ghostex-system>\n\n/session-wrap the day";
        for asked in ["How many?", deploy, skill] {
            let turn = [
                ("u", REPORT),
                ("a", "ok"),
                ("u", asked),
                ("t", "x"),
                ("a", "It is 12."),
                ("t", "x"),
                ("u", REPORT),
                ("a", "ok"),
            ];
            assert_eq!(read(&turn, 2, false), (answer.clone(), true), "{asked}");
        }
        // The report landed before the agent's first row on the command.
        let turn = [
            ("u", REPORT),
            ("a", "ok"),
            ("u", deploy),
            ("u", REPORT),
            ("a", "It is 12."),
            ("t", "x"),
            ("a", "ok"),
        ];
        assert_eq!(read(&turn, 3, false), (answer.clone(), true));
        // The report came right after the answer, and the agent never stopped in between.
        let turn = [
            ("u", "How many?"),
            ("a", "It is 12."),
            ("u", REPORT),
            ("a", "ok"),
        ];
        assert_eq!(read(&turn, 0, false), (answer.clone(), true));
        // An approval in the middle starts the clock again.
        let turn = [
            ("u", "How many?"),
            ("a", "It is 12."),
            ("t", "x"),
            ("t", "x"),
            ("u", REPORT),
            ("a", "ok"),
        ];
        assert_eq!(read(&turn, 3, false), (answer, true));
        // What the oldest report joined is out of reach.
        let turn = [("u", REPORT), ("t", "x"), ("a", "ok")];
        assert!(read(&turn, 0, true).1);
    }

    #[test]
    fn a_report_alone_is_not_the_users() {
        let turn = [
            ("u", "How many?"),
            ("a", "It is 12."),
            ("u", REPORT),
            ("t", "x"),
            ("a", "ok"),
        ];
        assert_eq!(read(&turn, 2, false), (None, false));
        assert!(!read(&[("u", REPORT), ("t", "x"), ("a", "ok")], 0, false).1);
        // A background task's end woke the agent after its answer was announced.
        let turn = [
            ("u", "How many?"), ("a", "It is 12."),
            ("u", "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Build done</summary>\n</task-notification>"),
            ("t", "x"), ("u", REPORT), ("a", "ok"),
        ];
        assert_eq!(read(&turn, 2, false), (None, false));
        // `/context` printed its own answer before the report came.
        let turn = [
            ("u", REPORT), ("a", "ok"),
            ("u", "<command-name>/context</command-name>\n<command-message>context</command-message>\n<command-args></command-args>"),
            ("u", "<local-command-stdout>41k of 200k</local-command-stdout>"), ("u", REPORT), ("a", "ok"),
        ];
        assert!(!read(&turn, 4, false).1);
        // The user stopped the turn the report came after.
        let turn = [
            ("u", "How many?"),
            ("t", "x"),
            ("u", "[Request interrupted by user]"),
            ("u", REPORT),
            ("a", "ok"),
        ];
        assert!(!read(&turn, 3, false).1);
    }
}
