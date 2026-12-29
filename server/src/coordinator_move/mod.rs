//! Coordinator > Move Coordinator…: a coordinator goes to another computer with everything it
//! keeps, and is never on two of them.
//!
//! The computers don't talk to each other: the user's app, connected to both, carries it, as it
//! does an ordinary chat (joined_chat/computer.rs). ledger.rs says how far a move is and holds the
//! one rule about the key; durable.rs makes the writes behind it survive a power cut.

mod durable;
mod ledger;
mod records;
mod workers;

use rusqlite::Connection;

use crate::domain::DomainStateError;

/// A chat: its project's id and its session's.
type Key = (String, String);
type Result<T> = std::result::Result<T, DomainStateError>;

fn internal(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("This coordinator could not be moved: {error}"),
    }
}

fn refuse(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.into(),
    }
}

/// The move this chat is on, so nothing cleans it up. A failed read counts as one.
pub(crate) fn on_its_way(db: &Connection, key: &Key) -> Option<String> {
    match ledger::open_move(db, key) {
        Ok(found) => found.map(|found| found.id),
        Err(_) => Some("unknown".to_string()),
    }
}

/// Why this chat's agent doesn't start now, whatever its provider says.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// The key may leave only while the agent is stopped, so every start asks here first, from the
/// moment the chat is packed. `movedTo` alone comes too late, and is read only for a row whose
/// provider is gone (joined_chat/moved_away.rs).
pub(crate) fn start_refusal(db: &Connection, key: &Key) -> Result<Option<String>> {
    Ok(ledger::open_move(db, key)?.map(|found| match found.state {
        ledger::State::Received => "This coordinator hasn't arrived here yet.".to_string(),
        _ => format!("This coordinator is moving to {}.", found.other.computer),
    }))
}

/// Refuses to delete what may be the only whole copy of a coordinator: one chat, or with no
/// `session_id` everything in the project.
pub(crate) fn check_removal(
    db: &Connection,
    project_id: &str,
    session_id: Option<&str>,
) -> Result<()> {
    let going = ledger::open_moves(db)?.into_iter().find(|found| {
        found.key.0 == project_id && session_id.is_none_or(|session_id| found.key.1 == session_id)
    });
    match going {
        None => Ok(()),
        // The way out when the old computer never comes back is to drop the move
        // (`ledger::refuse_for_good`).
        Some(found) if found.state == ledger::State::Received => Err(refuse(format!(
            "A coordinator from {} is on its way into this project. Finish that move or drop it first.",
            found.other.computer
        ))),
        Some(found) => Err(refuse(format!(
            "A coordinator here is moving to {}. Wait until the move is done.",
            found.other.computer
        ))),
    }
}

/// At gxserver's start: a coordinator that was packed when it stopped goes on here, because the
/// key never left. One whose key did leave stays where it is until an app says what became of it.
pub(crate) fn settle_at_start(db: &Connection) -> Result<usize> {
    durable::write(db, ledger::end_of_earlier_runs)
}
