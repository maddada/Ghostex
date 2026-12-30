//! Coordinator > Move Coordinator…: a coordinator goes to another computer with everything it
//! keeps, and is never on two of them.
//!
//! The computers don't talk to each other: the user's app, connected to both, carries it, as it
//! does an ordinary chat (joined_chat/computer.rs). ledger.rs says how far a move is and holds the
//! one rule about the key; durable.rs makes the writes behind it survive a power cut.

mod afterwards;
mod arriving;
mod code;
mod crew;
mod crew_arriving;
mod crew_leaving;
mod durable;
mod http;
mod leaving;
mod ledger;
mod limits;
mod look;
mod parcel;
mod records;
mod workers;

use rusqlite::Connection;

pub(crate) use crew::{followers_on_their_way, STAYS_KEY};
pub(crate) use http::{handle, ENDPOINT};
pub(crate) use leaving::hold_again;
pub(crate) use limits::{on_their_way, refused, still_takes_messages};
pub(crate) use workers::Shown;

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

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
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
/// The key may leave only while the agent is stopped, so every start asks here, from the moment the
/// chat is packed: first of all, and once more inside the start gate of its terminal
/// (zmx/launch.rs), because a start changes accounts and writes its command in between. The
/// hand-over looks for a running agent under that same gate. `movedTo` alone comes too late, and is
/// read only for a row whose provider is gone (joined_chat/moved_away.rs).
/// A move that nothing holds any more can't give its key away, so the start ends it and goes on.
pub(crate) fn start_refusal(db: &Connection, key: &Key) -> Result<Option<String>> {
    // Again after ending one: the chat may have been packed anew in between.
    while let Some(found) = ledger::open_move(db, key)? {
        if !found.is_over(now_ms()) {
            return Ok(Some(whereabouts(&found)));
        }
        durable::write(db, |step| ledger::end(step, &found.id))?;
        leaving::sends_go_on(&found.id);
    }
    Ok(ledger::not_here(db, key)?.map(|found| whereabouts(&found)))
}

fn whereabouts(found: &ledger::Move) -> String {
    use ledger::State;
    let computer = parcel::elsewhere(&found.other).computer;
    let it = found.called();
    match found.state {
        State::Received => format!("This {it} hasn't arrived here yet."),
        State::Refused => format!("This {it} didn't come to this computer."),
        State::Packed | State::Released => format!("This {it} is moving to {computer}."),
        _ => format!("This {it} is on {computer} now. Open it there."),
    }
}

/// Refuses a change to what the coordinator `key` keeps while it isn't here. For what starts
/// inside gxserver, such as an import after a yes: no request names it there ([`limits`]).
pub(crate) fn refuse_away(db: &Connection, key: &Key) -> Result<()> {
    let open = ledger::open_move(db, key)?;
    // One that nothing holds any more can't leave (`start_refusal`).
    let away = match open.filter(|found| !found.is_over(now_ms())) {
        None => ledger::not_here(db, key)?,
        open => open,
    };
    match away {
        None => Ok(()),
        Some(found) => Err(refuse(whereabouts(&found))),
    }
}

/// Refuses to delete what may be the only whole copy of a coordinator: one chat, or with no
/// `session_id` everything in the project.
pub(crate) fn check_removal(
    db: &Connection,
    project_id: &str,
    session_id: Option<&str>,
) -> Result<()> {
    let now = now_ms();
    let going = ledger::open_moves(db)?.into_iter().find(|found| {
        found.key.0 == project_id
            && session_id.is_none_or(|session_id| found.key.1 == session_id)
            && !found.is_over(now)
    });
    match going {
        None => Ok(()),
        // The way out when the old computer never comes back is to drop the move
        // (`ledger::refuse_for_good`).
        Some(found) if found.state == ledger::State::Received => Err(refuse(format!(
            "A {} from {} is on its way into this project. Finish that move or drop it first.",
            found.called(),
            found.other.computer
        ))),
        Some(found) => Err(refuse(format!(
            "A {} here is moving to {}. Wait until the move is done.",
            found.called(),
            found.other.computer
        ))),
    }
}

/// At gxserver's start: a coordinator that was packed when it stopped goes on here, because the
/// key never left. One whose key did leave stays where it is until an app says what became of it.
pub(crate) fn settle_at_start(db: &Connection) -> Result<usize> {
    durable::write(db, ledger::end_of_earlier_runs)
}

#[cfg(test)]
#[path = "steps_tests.rs"]
mod steps_tests;
