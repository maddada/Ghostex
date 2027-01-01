//! Chats an agent opened that no record links to the session that opened them.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::backfill::{sender_reference, DONE_KEY};
use crate::domain::DomainRepository;

/// `runtimeSettings` key: an agent wrote this chat's first message, and nothing here records who
/// opened it. Read by `ThreadSessions::left_out_of_search` (coordinators/user_lists.rs) alone; a
/// chat opened again from History gets a new session without it.
pub(crate) const OPENED_BY_AGENT_KEY: &str = "openedByAgent";

const MARKED_KEY: &str = "openedByAgent.marked";

/// How far into a transcript the first message is looked for.
const PREFIX_BYTES: u64 = 512 * 1024;

/// What an agent puts before the first message by itself.
const BEFORE_THE_FIRST_MESSAGE: [&str; 5] = [
    "<environment_context",
    "<permissions",
    "<user_instructions",
    "<system-reminder",
    "# AGENTS.md instructions",
];

/// Whether the first message of this Claude Code or Codex transcript came from another agent.
pub(crate) fn transcript_opened_by_agent(path: &Path) -> bool {
    transcript_opener(path).is_some()
}

/// The address of the agent that wrote the transcript's first message, which that message ends with
/// (`sender_reference`).
///
/// CDXC:SubworkerSessions 2026-12-26 WHY:
/// A worker's transcript outlives its session. Once the session is deleted, or in a folder a test copy of Ghostex worked in, the search for chats from outside Ghostex (external_sessions.rs) and Import Chats find the file and list it as a chat of the user's. The address in the first message is all that still says who opened it.
fn transcript_opener(path: &Path) -> Option<String> {
    if path.extension()? != "jsonl" {
        return None;
    }
    let file = File::open(path).ok()?;
    let message = BufReader::new(file.take(PREFIX_BYTES))
        .split(b'\n')
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_slice::<Value>(&line).ok())
        .find_map(|row| first_message(&row))?;
    sender_reference(message.trim_end()).map(str::to_string)
}

/// The text of a transcript row that is a message from outside the agent.
fn first_message(row: &Value) -> Option<String> {
    let message = [&row["message"], &row["payload"]]
        .into_iter()
        .find(|message| message["role"] == "user")?;
    if row["isMeta"] == true {
        return None;
    }
    let text = match message["content"].as_str() {
        Some(text) => text.to_string(),
        None => message["content"]
            .as_array()?
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let start = text.trim_start();
    let is_message = !start.is_empty()
        && !BEFORE_THE_FIRST_MESSAGE
            .iter()
            .any(|opener| start.starts_with(opener));
    is_message.then_some(text)
}

/// Marks the chats already here (`OPENED_BY_AGENT_KEY`), once. One from outside Ghostex is marked by
/// its transcript alone. Ghostex's own is marked only when it closed before the pass that recorded
/// subworkers ran: whatever was open then has a record, or lost it because the user took it out. For
/// the same reason one opened by a coordinator here stays the user's: its worker record is gone.
pub(crate) fn mark_chats_opened_by_agents(db: &Connection, repository: &DomainRepository<'_>) {
    let read = |key: &str| {
        db.query_row(
            "SELECT updatedAt FROM metadata WHERE key = ?1",
            [key],
            |row| row.get::<_, String>(0),
        )
        .optional()
    };
    let (Ok(None), Ok(Some(recorded_since))) = (read(MARKED_KEY), read(DONE_KEY)) else {
        return;
    };
    let Ok(sessions) = repository.list_sessions(None) else {
        return;
    };
    let threads = crate::coordinators::ThreadSessions::read(db);
    for session in &sessions {
        let text = |pointer: &str| session.pointer(pointer).and_then(Value::as_str);
        let (Some(project_id), Some(session_id), Some(path)) = (
            text("/projectId"),
            text("/sessionId"),
            text("/runtimeSettings/agentSessionPath"),
        ) else {
            continue;
        };
        let from_outside = crate::agent_data_access::is_imported_session(session)
            || text("/runtimeSettings/importedFrom").is_some();
        let key = (project_id.to_string(), session_id.to_string());
        if threads.contains(session)
            || threads.is_coordinator(&key)
            || crate::empty_session_cleanup::opened_by_the_user(session)
            || !from_outside
                && (text("/lifecycleState") != Some("stopped")
                    || crate::presentation::previous_session_closed_at(session) > recorded_since)
        {
            continue;
        }
        let Some(opener) = transcript_opener(Path::new(path)) else {
            continue;
        };
        let by_coordinator_here = opener
            .strip_prefix(repository.server_id.as_str())
            .and_then(|chat| chat.strip_prefix(':')?.split_once(':'))
            .is_some_and(|(project, chat)| {
                threads.is_coordinator(&(project.to_string(), chat.to_string()))
            });
        if !from_outside && by_coordinator_here {
            continue;
        }
        let _ = db.execute(
            &format!(
                "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{OPENED_BY_AGENT_KEY}', json('true')) WHERE projectId = ?1 AND sessionId = ?2"
            ),
            params![project_id, session_id],
        );
    }
    let _ = db.execute(
        "INSERT OR REPLACE INTO metadata (key, value, updatedAt) VALUES (?1, '1', ?2)",
        params![MARKED_KEY, crate::coordinators::now_iso()],
    );
    crate::search_names::read_closed_chats_again();
}
