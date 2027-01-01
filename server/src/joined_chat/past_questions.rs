//! What Codex asked and nobody answered before another agent got the chat (GitHub #3598). Its card
//! is closed for good, and Codex's own words in that message need not name the question, so the
//! saved history says once, as text, what was asked.
//!
//! CDXC:SessionChat 2026-12-31 WHY:
//! Only a question the change of agent closed gets the line. One the user answered or skipped is
//! settled, and one Codex dropped itself by starting again never had a line. Chats from before this
//! have such questions in their history already, so it is worked out when the history is read.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};

use super::dividers::is_switch;
use super::registry::Joined;
use crate::session_chat::{
    SessionChatAsyncQuestion, SessionChatBlock, SessionChatMessage, SessionChatRole,
};
use crate::session_chat_async_questions::answer_prefix;

/// Adds the line to the questions in `rows`, a page of the saved history that ends at byte `end`.
pub(crate) fn write_out(joined: &Joined, rows: &mut [SessionChatMessage], end: u64) {
    for at in 0..rows.len() {
        let Some(mut open) = open_when_codex_left(joined, &rows[at]) else {
            continue;
        };
        let left = rows[at + 1..].iter().any(|row| went_on(&mut open, row));
        let left =
            left || (!open.is_empty() && later_in_history(joined, end, &mut open).unwrap_or(false));
        if left && !open.is_empty() {
            rows[at].blocks.push(SessionChatBlock::Text {
                text: as_text(&open),
            });
        }
    }
}

fn open_when_codex_left(
    joined: &Joined,
    row: &SessionChatMessage,
) -> Option<Vec<SessionChatAsyncQuestion>> {
    let questions = row.async_questions.as_ref()?;
    if row
        .timestamp
        .zip(joined.codex_started)
        .is_some_and(|(at, start)| at < start)
    {
        return None;
    }
    let open: Vec<_> = questions
        .iter()
        .enumerate()
        .filter(|(index, question)| {
            !joined.skipped.contains(&format!("{}:{index}", row.id))
                && !text_of(row).contains(question.title.trim())
        })
        .map(|(_, question)| question.clone())
        .collect();
    (!open.is_empty()).then_some(open)
}

/// Takes the questions `row` answers out of `open`; whether `row` is where another agent took over.
fn went_on(open: &mut Vec<SessionChatAsyncQuestion>, row: &SessionChatMessage) -> bool {
    if row.role == SessionChatRole::User {
        let text = text_of(row);
        open.retain(|question| !text.starts_with(&answer_prefix(&question.title)));
    }
    is_switch(&row.id)
}

/// The same for the rows after the page.
fn later_in_history(
    joined: &Joined,
    end: u64,
    open: &mut Vec<SessionChatAsyncQuestion>,
) -> io::Result<bool> {
    let mut file = File::open(&joined.history)?;
    file.seek(SeekFrom::Start(end))?;
    let rest = file.take(joined.history_bytes.saturating_sub(end));
    for line in BufReader::new(rest).split(b'\n') {
        if serde_json::from_slice(&line?).is_ok_and(|row| went_on(open, &row)) {
            return Ok(true);
        }
        if open.is_empty() {
            break;
        }
    }
    Ok(false)
}

fn text_of(row: &SessionChatMessage) -> String {
    row.blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn as_text(questions: &[SessionChatAsyncQuestion]) -> String {
    questions
        .iter()
        .map(|question| {
            let mut text = format!("Question from Codex: {}", question.title.trim());
            for (at, option) in question.options.iter().flatten().enumerate() {
                text.push_str(if at == 0 { "\n\n- " } else { "\n- " });
                text.push_str(option.trim());
            }
            text
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::super::{dividers, history, registry};
    use super::*;
    use serde_json::{json, Value};

    const ASKED_AT: i64 = 1_798_500_000_000;

    fn asked(id: &str, at: i64) -> SessionChatMessage {
        row(json!({
            "id": id, "role": "assistant", "source": "transcript", "timestamp": at,
            "blocks": [{ "type": "text", "text": "Meanwhile I go on." }],
            "asyncQuestions": [{ "title": format!("Which {id}?"), "options": ["One", "Two"] }],
        }))
    }

    fn row(value: Value) -> SessionChatMessage {
        serde_json::from_value(value).expect("row")
    }

    /// The history's rows as a page of `limit` reads them, with the questions written out.
    fn page(
        folder: &std::path::Path,
        rows: &[SessionChatMessage],
        skipped: Value,
        back: usize,
    ) -> String {
        let written = history::append(folder, None, rows).expect("history");
        let session = folder
            .file_name()
            .and_then(|name| name.to_str())
            .expect("name");
        registry::note_session(&json!({
            "projectId": "past-questions", "sessionId": session,
            "runtimeSettings": {
                "sessionChatAsyncQuestionsDismissed": skipped,
                "joinedChat": {
                    "history": written.path, "historyBytes": written.bytes, "since": ASKED_AT + 90,
                    "parts": [{ "agentId": "codex", "runtimeSettings": {
                        "sessionChatCodexStartedAt": "2026-12-28T23:20:00.000Z" } }],
                },
            },
        }));
        let joined = registry::for_file(&written.path).expect("joined");
        let (_, end) = history::read_page(&written.path, written.bytes, back.max(1)).expect("tail");
        let end = if back == 0 { written.bytes } else { end };
        let (mut rows, _) = history::read_page(&written.path, end, 50).expect("page");
        write_out(&joined, &mut rows, end);
        rows.iter().map(text_of).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn only_a_question_the_change_of_agent_closed_is_written_out() {
        let temp = tempfile::tempdir().expect("tempdir");
        let answer = row(json!({
            "id": "a", "role": "user", "source": "transcript", "timestamp": ASKED_AT + 5,
            "blocks": [{ "type": "text", "text": "> Which answered?\n\nOne" }],
        }));
        let rows = [
            // Codex started at 23:20 that day (`ASKED_AT` is 23:20 too), so this one it had dropped.
            asked("dropped", ASKED_AT - 86_400_000),
            asked("open", ASKED_AT + 1),
            asked("skipped", ASKED_AT + 2),
            asked("answered", ASKED_AT + 3),
            answer,
            dividers::switched(
                "Codex",
                "Antigravity",
                "antigravity",
                false,
                None,
                ASKED_AT + 90,
            ),
        ];
        // The change is on the same page, or two rows further on.
        for (name, back) in [("same", 0), ("later", 2)] {
            let text = page(&temp.path().join(name), &rows, json!(["skipped:0"]), back);
            assert_eq!(text.matches("Question from Codex").count(), 1, "{text}");
            assert!(text.contains("Question from Codex: Which open?\n\n- One\n- Two"));
        }
    }

    #[test]
    fn a_chat_that_only_moved_gets_no_line() {
        let temp = tempfile::tempdir().expect("tempdir");
        let rows = [
            asked("open", ASKED_AT + 1),
            dividers::moved("App", "Site", true, ASKED_AT + 90),
        ];
        let text = page(&temp.path().join("moved"), &rows, json!([]), 0);
        assert!(!text.contains("Question from Codex"), "{text}");
    }
}
