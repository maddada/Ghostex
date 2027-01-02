//! The user's answers that were still waiting when their chat went away: which rows of the queue
//! they are, what stays of them when the chat is deleted, and how a reopened chat gets its waiting
//! messages back. The Inbox lists the ones that stayed (inbox_list/read.rs).

use rusqlite::{params, Connection};

use crate::domain::DomainStateError;
use crate::session_chat_queue::{bump_queue_version, with_write_tx};

/// What the user answered in a waiting message, without the envelope it is sent in.
pub(crate) struct UserAnswer {
    /// The whole answer, to copy.
    pub words: String,
    /// The answer alone on one line, for a row's title.
    pub line: String,
}

/// The user's answer `text` carries, or `None` for any other message.
pub(crate) fn user_answer(text: &str) -> Option<UserAnswer> {
    use ghostex_gx_chat_core::transcript::page_answers;
    let (pages, rest) = page_answers::split_all_page_answers(text);
    let mut words = Vec::new();
    let mut line = Vec::new();
    for page in pages {
        if page.outside || page.autopilot {
            continue;
        }
        // Card previews clip long replies. Copy the complete answer, without the envelope.
        let said = |value: &serde_json::Value| match value.as_str() {
            Some(answer) => answer.to_string(),
            None => value.to_string(),
        };
        words.push(page.title);
        match page.answers.as_object() {
            Some(fields) => {
                for (name, value) in fields {
                    words.push(format!("{name}: {}", said(value)));
                    line.push(said(value));
                }
            }
            None => {
                words.push(said(&page.answers));
                line.push(said(&page.answers));
            }
        }
    }
    if crate::coordinators::answers_question(&rest)
        && crate::session_chat_queue_undelivered::agent_message_reply_to(&rest).is_none()
    {
        let replies = crate::coordinators::chat_replies(&rest);
        if replies.is_empty() {
            // "Q12: words", from a chat with no work items.
            line.extend(rest.split_once(':').map(|(_, said)| said.to_string()));
        } else {
            line.extend(replies.into_iter().map(|(_, _, said)| said));
        }
        words.push(rest);
    }
    let words = words.join("\n\n");
    if words.trim().is_empty() {
        return None;
    }
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.retain(|said| !said.trim().is_empty());
    let line = match one_line(&line.join(", ")) {
        // A picture alone.
        said if said.is_empty() => one_line(&words),
        said => said,
    };
    Some(UserAnswer { words, line })
}

fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError::corrupt_state(error.to_string())
}

/// Deletes the queue of a chat deleted for good, except the user's own answers it never got.
///
/// CDXC:Inbox 2026-12-26 DECISION: Q2982, asked what should happen to an answer whose chat is gone, the user picked "One normal row": "One line like the others, with your words in it. Copy and Remove are in its three dots." So deleting a chat keeps such an answer for the Inbox to list; it used to go with the chat without a word. Everything else in the queue still goes (`forget_session_chat_queue`).
///
/// Whatever its state: closing a chat marks what it held as Not sent, and a send cut off by the deletion never says how it went. All are put back to waiting, and paused, so nothing here ever tries to send one.
pub(crate) fn forget_queue_but_user_answers(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    with_write_tx(db, |db| {
        let rows: Vec<(String, String)> = db
            .prepare(
                "SELECT promptId, text FROM session_chat_queued_prompts
                 WHERE projectId = ?1 AND sessionId = ?2",
            )
            .and_then(|mut statement| {
                statement
                    .query_map(params![project_id, session_id], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })?
                    .collect()
            })
            .map_err(sql_error)?;
        if rows.is_empty() {
            return Ok(());
        }
        bump_queue_version(db, project_id, session_id)?;
        for (id, text) in rows {
            let sql = if user_answer(&text).is_some() {
                "UPDATE session_chat_queued_prompts
                 SET state = 'queued', errorMessage = NULL, startupSend = 0, paused = 1
                 WHERE promptId = ?1"
            } else {
                "DELETE FROM session_chat_queued_prompts WHERE promptId = ?1"
            };
            db.execute(sql, params![id]).map_err(sql_error)?;
        }
        Ok(())
    })
}

/// Closed chats that still hold an answer of the user's, for the storage cleanup to leave alone.
pub(crate) fn holds_user_answer(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> rusqlite::Result<bool> {
    let mut statement = db.prepare_cached(
        "SELECT text FROM session_chat_queued_prompts WHERE projectId = ?1 AND sessionId = ?2",
    )?;
    let mut rows = statement.query([project_id, session_id])?;
    while let Some(row) = rows.next()? {
        if user_answer(&row.get::<_, String>(0)?).is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Pauses what a chat being closed still has waiting for its next stop, and says whether there was
/// anything. What it only held for its agent is marked Not sent instead, whose Retry has to send it.
///
/// CDXC:SessionChat 2026-12-26 DECISION: a message that waited when its chat was closed comes back as waiting when the chat is opened again, "never be sent by themselves just because the chat was opened again, however old they are. The user sends or removes them." Paused is that state: it only goes out through its own Send now or Resume.
pub(crate) fn pause_waiting_messages(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    with_write_tx(db, |db| {
        let paused = db
            .execute(
                "UPDATE session_chat_queued_prompts SET paused = 1
                 WHERE projectId = ?1 AND sessionId = ?2 AND state = 'queued' AND paused = 0
                   AND startupSend = 0",
                params![project_id, session_id],
            )
            .map_err(sql_error)?;
        if paused > 0 {
            bump_queue_version(db, project_id, session_id)?;
        }
        Ok(paused > 0)
    })
}

/// A restored chat is a new row: the messages still waiting for the closed one move to it
/// (previous_session_restore.rs), before the closed row and its queue are removed. They come back
/// paused ([`pause_waiting_messages`]), also one sent to it after it was closed.
pub(crate) fn move_queue_to_restored(
    db: &Connection,
    from: (&str, &str),
    to: (&str, &str),
) -> Result<(), DomainStateError> {
    with_write_tx(db, |db| {
        // A command that is still being ended for the closed chat has its message to come.
        crate::kept_commands::follow_restored(db, from, to)?;
        let waiting: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM session_chat_queued_prompts
                 WHERE projectId = ?1 AND sessionId = ?2 AND state != 'sending'",
                params![from.0, from.1],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        if waiting == 0 {
            return Ok(());
        }
        bump_queue_version(db, from.0, from.1)?;
        let version = bump_queue_version(db, to.0, to.1)? as i64;
        db.execute(
            "UPDATE session_chat_queued_prompts
             SET projectId = ?3, sessionId = ?4, version = ?5, startupSend = 0,
                 paused = CASE WHEN state = 'queued' THEN 1 ELSE paused END
             WHERE projectId = ?1 AND sessionId = ?2 AND state != 'sending'",
            params![from.0, from.1, to.0, to.1, version],
        )
        .map_err(sql_error)?;
        Ok(())
    })
}
