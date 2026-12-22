//! The line a finished secret request leaves in the chat ("Secret saved: SSH password"): what the
//! chat keeps once the card above the chat box is gone.
//!
//! CDXC:Secrets 2026-12-22 DECISION:
//! User: "after i answer or reject call for secret please don't show it as card above the chat box instead show it as line in the chat transcript itself like the one we show for when we change model for example but fitting design/icon". The moment a request ends (saved, declined, withdrawn by its agent, expired, or answered with an earlier save) gxserver records one line for each chat that showed its card, and for a reused answer, which showed none, in the chat that asked. Sent as `secretLines` with every chat frame and read result; the chat core places and words them. A table, not memory, so the line is there after a gxserver restart, a sleep and on every client.
//!
//! CDXC:Secrets 2026-12-22 WHY:
//! A line holds the label, the outcome and the time. Never the value or anything derived from it, and not the request's id either: that id names the secret's private file, so the line gets a random id of its own.
//! SEE-ALSO: packages/gx-chat-core/src/transcript/secret_lines.rs (placing, words), packages/gx-protocol/src/chat.rs (`SecretLine`).

use std::sync::Mutex;

use ghostex_gx_protocol::{SecretLine, SecretLineOutcome};
use rusqlite::{params, Connection};

use super::store;
use crate::paths::GxserverPaths;
use crate::storage::open_gxserver_database;

/// The chat shows at most this many lines per session (the newest).
const KEPT_LINES: i64 = 200;

/// A line and the chat it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChatSecretLine {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) line: SecretLine,
}

/// Held while finished lines are written, so a second caller that finds none waiting returns only
/// once the ones the first took are stored, and its frame carries them.
static RECORDING: Mutex<()> = Mutex::new(());

/// Stores the lines of the requests that ended since the last call. Call it before republishing a
/// chat: the frame reads them back from the table.
pub(crate) fn record_finished(paths: &GxserverPaths) {
    let _recording = RECORDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let lines = store::take_lines();
    if lines.is_empty() {
        return;
    }
    let written = open_gxserver_database(paths)
        .map_err(|error| error.to_string())
        .and_then(|db| write(&db, &lines).map_err(|error| error.to_string()));
    if written.is_err() {
        // The database was busy: the next call writes them, at the time they happened.
        store::put_lines_back(lines);
    }
}

pub(crate) fn write(db: &Connection, lines: &[ChatSecretLine]) -> rusqlite::Result<()> {
    let transaction = db.unchecked_transaction()?;
    for ChatSecretLine {
        project_id,
        session_id,
        line,
    } in lines
    {
        transaction.execute(
            "INSERT OR IGNORE INTO session_secret_lines (projectId, sessionId, lineId, label, outcome, atMs) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                project_id,
                session_id,
                line.id,
                line.label,
                line.outcome.as_str(),
                line.at_ms
            ],
        )?;
        transaction.execute(
            "DELETE FROM session_secret_lines WHERE projectId = ?1 AND sessionId = ?2 AND atMs < \
             COALESCE((SELECT atMs FROM session_secret_lines WHERE projectId = ?1 AND sessionId = ?2 \
             ORDER BY atMs DESC LIMIT 1 OFFSET ?3), 0)",
            params![project_id, session_id, KEPT_LINES - 1],
        )?;
    }
    transaction.commit()
}

/// The session's lines, oldest first.
pub(crate) fn read(db: &Connection, project_id: &str, session_id: &str) -> Vec<SecretLine> {
    let Ok(mut statement) = db.prepare_cached(
        "SELECT lineId, label, outcome, atMs FROM session_secret_lines \
         WHERE projectId = ?1 AND sessionId = ?2 ORDER BY atMs DESC, lineId DESC LIMIT ?3",
    ) else {
        return Vec::new();
    };
    let mut lines: Vec<SecretLine> = statement
        .query_map(params![project_id, session_id, KEPT_LINES], |row| {
            Ok((
                row.get::<_, String>(2)?,
                SecretLine {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    outcome: SecretLineOutcome::Unknown,
                    at_ms: row.get(3)?,
                },
            ))
        })
        .map(|rows| {
            rows.filter_map(Result::ok)
                .map(|(outcome, line)| SecretLine {
                    outcome: SecretLineOutcome::parse(&outcome),
                    ..line
                })
                .collect()
        })
        .unwrap_or_default();
    lines.reverse();
    lines
}

/// Moves a closed session's lines onto the session that restored it.
pub(crate) fn carry_to_restored_session(
    db: &Connection,
    from: &(String, String),
    to: &(String, String),
) -> rusqlite::Result<usize> {
    db.execute(
        "UPDATE OR IGNORE session_secret_lines SET projectId = ?3, sessionId = ?4 \
         WHERE projectId = ?1 AND sessionId = ?2",
        params![from.0, from.1, to.0, to.1],
    )
}
