//! What a joined chat's new agent is told of the conversation so far. It goes out with the user's
//! next message, in Ghostex's own note block, which no chat shows.
//!
//! CDXC:SessionChat 2026-12-23 WHY:
//! It rides the message at the last step before the agent (`send_session_chat_message_locked`), so
//! a typed message, a queued one and another agent's all carry it, whichever way the agent takes
//! messages, while the queue, the draft and the sent bubble keep only the user's words.
//! It counts as told only when the agent's own transcript holds a message from the user: a send the
//! agent never took (it was still starting, its login failed) leaves it for the next one.

use std::path::Path;

use ghostex_gx_chat_core::session::appended_notes::{
    with_leading_system_notes, SYSTEM_CLOSE, SYSTEM_OPEN,
};
use serde_json::Value;

use super::record::{JoinedChat, LeadIn};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat::{SessionChatMessage, SessionChatRole};
use crate::storage::open_gxserver_database;

/// How every lead-in ends; what `without_lead_in` knows it by.
const MARK: &str =
    "The user sees one continuous chat and was not shown this note. Don't mention the file or the change unless they ask.";
/// How long a lead-in that went out is not repeated: its message may still be on its way.
const IN_FLIGHT_MS: i64 = 60_000;

/// The conversation so far for an agent that never had this chat.
pub(crate) fn for_new_agent(
    title: &str,
    from: &str,
    recent: &Path,
    whole: Option<&Path>,
) -> String {
    let mut text = format!(
        "You are taking over the chat {} from {from}. Read the conversation so far before you answer: {}",
        quoted(title),
        recent.display()
    );
    if let Some(whole) = whole {
        text.push_str(&format!(
            "\nThat file has the latest messages. The whole conversation is in {} when you need something older.",
            whole.display()
        ));
    }
    format!("{text}\n{MARK}")
}

/// The conversation up to the message a chat was forked from.
pub(crate) fn for_message_fork(title: &str, recent: &Path, whole: Option<&Path>) -> String {
    let mut text = format!(
        "This chat was forked from an earlier message of the chat {}. Read the conversation up to there before you answer: {}",
        quoted(title),
        recent.display()
    );
    if let Some(whole) = whole {
        text.push_str(&format!(
            "\nThat file has the latest messages. The whole conversation is in {} when you need something older.",
            whole.display()
        ));
    }
    format!("{text}\n{MARK}")
}

/// What an agent that had this chat before missed.
pub(crate) fn for_returning_agent(title: &str, from: &str, missed: &Path) -> String {
    format!(
        "You have the chat {} back. {from} answered while you were away. Read what was said since your last message before you answer: {}\n{MARK}",
        quoted(title),
        missed.display()
    )
}

/// The conversation so far after it moved to another project or computer with its agent's own
/// history left behind.
pub(crate) fn for_moved_chat(
    title: &str,
    from: &str,
    recent: &Path,
    whole: Option<&Path>,
) -> String {
    let mut text = format!(
        "The chat {} moved here from {from}. You work in this folder now, and changes that were not pushed stayed there. Read the conversation so far before you answer: {}",
        quoted(title),
        recent.display()
    );
    if let Some(whole) = whole {
        text.push_str(&format!(
            "\nThat file has the latest messages. The whole conversation is in {} when you need something older.",
            whole.display()
        ));
    }
    format!("{text}\n{MARK}")
}

/// Where the chat is now, for an agent that kept its conversation when the chat changed project.
pub(crate) fn for_moved_folder(title: &str, from: &str, to: &str, folder: &str) -> String {
    format!(
        "The chat {} moved from the project {from} to {to}. You work in {folder} now. Files you changed before stayed in the old folder.\n{MARK}",
        quoted(title)
    )
}

/// A lead-in that also says what the chat is (`role.rs`): `role` first, then `said`, a lead-in of
/// its own.
pub(crate) fn with_role(role: Option<String>, said: Option<String>) -> Option<String> {
    match (role, said) {
        (Some(role), Some(said)) => Some(format!("{role}\n\n{said}")),
        (Some(role), None) => Some(format!("{role}\n{MARK}")),
        (None, said) => said,
    }
}

/// `said` with one more line at its end.
pub(crate) fn with_line(said: Option<String>, line: &str) -> String {
    let said = said.unwrap_or_default();
    let told = said.strip_suffix(MARK).unwrap_or(&said).trim_end();
    format!("{told}\n{line}\n{MARK}").trim_start().to_string()
}

fn quoted(title: &str) -> String {
    format!(
        "\"{}\"",
        title
            .replace(['<', '>'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    )
}

/// `text` as the agent gets it: the waiting lead-in's note before it. `None` when nothing waits,
/// or for a command (`/compact`, `!ls`), which must start the message to run.
pub(crate) fn before_message(
    state: &AppState,
    session: &Value,
    text: &str,
) -> Result<Option<String>, DomainStateError> {
    if text.trim_start().starts_with(['/', '!']) || without_lead_in(text).is_some() {
        return Ok(None);
    }
    let Some(joined) = JoinedChat::of_session(session) else {
        return Ok(None);
    };
    let Some(lead_in) = joined.lead_in.as_ref() else {
        return Ok(None);
    };
    let now = chrono::Utc::now().timestamp_millis();
    if let Some(sent_at) = lead_in.sent_at {
        if agent_was_told(session) {
            store(state, session, None)?;
            return Ok(None);
        }
        if now - sent_at < IN_FLIGHT_MS {
            return Ok(None);
        }
    }
    let told = LeadIn {
        text: lead_in.text.clone(),
        sent_at: Some(now),
    };
    let message = with_leading_system_notes(text, &[&lead_in.text]);
    store(state, session, Some(told))?;
    Ok(Some(message))
}

/// A message sent at `since` (epoch ms) or later did not reach the agent, so the next one carries
/// the lead-in if that one did.
pub(crate) fn not_delivered(state: &AppState, project_id: &str, session_id: &str, since: i64) {
    if super::registry::history(project_id, session_id).is_none() {
        return;
    }
    let session = open_gxserver_database(&state.paths).ok().and_then(|db| {
        DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(project_id, session_id)
            .ok()
            .flatten()
    });
    let Some(session) = session else {
        return;
    };
    let lead_in = JoinedChat::of_session(&session)
        .and_then(|joined| joined.lead_in)
        .filter(|lead_in| lead_in.sent_at.is_some_and(|sent_at| sent_at >= since));
    if let Some(lead_in) = lead_in {
        let _ = store(
            state,
            &session,
            Some(LeadIn {
                sent_at: None,
                ..lead_in
            }),
        );
    }
}

/// Whether the current agent's own part of the chat holds a message from the user.
fn agent_was_told(session: &Value) -> bool {
    super::current_part(session)
        .is_ok_and(|rows| rows.iter().any(|row| row.role == SessionChatRole::User))
}

/// Writes only the lead-in, onto the row as it is now.
fn store(
    state: &AppState,
    session: &Value,
    lead_in: Option<LeadIn>,
) -> Result<(), DomainStateError> {
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let transaction =
        rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
            .map_err(crate::domain::sql_error)?;
    let repository = DomainRepository::new(&transaction, state.metadata.server_id.as_str());
    let id = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    let Some(current) = repository.get_session(project_id, session_id)? else {
        return Ok(());
    };
    let Some(mut joined) = JoinedChat::of_session(&current) else {
        return Ok(());
    };
    joined.lead_in = lead_in;
    super::write_record(&repository, &current, &joined)?;
    transaction.commit().map_err(crate::domain::sql_error)
}

/// A message's text without the lead-in's note; `None` when it has none.
pub(crate) fn without_lead_in(text: &str) -> Option<String> {
    let start = text.find(SYSTEM_OPEN)?;
    let (block, rest) = text[start + SYSTEM_OPEN.len()..].split_once(SYSTEM_CLOSE)?;
    if !block.contains(MARK) {
        return None;
    }
    let before = text[..start].trim_end();
    let rest = rest.trim_start_matches('\n');
    Some(if before.is_empty() {
        rest.to_string()
    } else {
        format!("{before}\n\n{rest}")
    })
}

/// Takes the lead-in out of every row, for chats that predate Ghostex's note block (phones back to
/// 11.2.1), the saved history and exports.
pub(crate) fn hide(rows: &mut [SessionChatMessage]) {
    for row in rows {
        if row.role != SessionChatRole::User {
            continue;
        }
        for block in &mut row.blocks {
            if let crate::session_chat::SessionChatBlock::Text { text } = block {
                if let Some(words) = without_lead_in(text) {
                    *text = words;
                }
            }
        }
    }
}
