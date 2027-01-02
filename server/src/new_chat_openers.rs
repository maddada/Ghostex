//! Who ever opened a new chat that has not started yet: each client's keep-awake id, a paired
//! phone, a linked computer, a guest, or its terminal.
//!
//! CDXC:Drafts 2026-12-29 WHY:
//! The window that made an empty new chat closes it when the user leaves it, also after a restart. Text typed in it elsewhere may be known to no gxserver: what looks like a key never leaves the phone or computer it was typed on, and words in the terminal are the agent's. So a chat that anyone but that window ever opened stays for good, and one whose openers are not known does too. A keep-awake lease only says who shows it now, and is gone after a restart.
//! It is a table and not a key in `runtimeSettings`: those are written back whole, and an older copy would take an opener out again.
//!
//! SEE-ALSO: `draft_is_unused` in empty_session_cleanup.rs, apps/desktop/src/app/gx_store/draft_arrivals.rs

use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex, MutexGuard},
};

use rusqlite::{params, Connection};

use crate::domain::{sql_error, DomainRepository, DomainStateError};

/// Written with the chat itself: every opener since is in the table.
const SINCE_IT_WAS_MADE: &str = "";
/// Someone looked at the agent's terminal.
pub(crate) const TERMINAL: &str = "terminal";

/// Project, chat and opener.
type Opened = (String, String, String);

/// What could not be written yet. Until it is, who opened that chat is not known.
fn unwritten() -> MutexGuard<'static, HashSet<Opened>> {
    static OPENED: LazyLock<Mutex<HashSet<Opened>>> = LazyLock::new(Mutex::default);
    OPENED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The chat was made in this transaction.
pub(crate) fn begin(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "INSERT OR IGNORE INTO new_chat_openers (projectId, sessionId, openedBy) VALUES (?1, ?2, ?3)",
        params![project_id, session_id, SINCE_IT_WAS_MADE],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// `opener` shows the chat. Asked again and again while it does, so it writes only what is new.
pub(crate) fn note(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    opener: &str,
) {
    let before: Vec<Opened> = unwritten().iter().cloned().collect();
    for opened in before {
        if matches!(write(db, repository, &opened), Ok(true)) {
            unwritten().remove(&opened);
        }
    }
    let opened = [project_id, session_id, opener].map(str::to_string).into();
    if write(db, repository, &opened).is_err() {
        unwritten().insert(opened);
    }
}

/// Whether the chat is in this database: one that is and has started needs no record.
fn write(
    db: &Connection,
    repository: &DomainRepository<'_>,
    (project_id, session_id, opener): &Opened,
) -> Result<bool, DomainStateError> {
    let Some(session) = repository.get_session(project_id, session_id)? else {
        return Ok(false);
    };
    if !crate::agents::session_is_draft(&session)
        || read(db, project_id, session_id)?.contains(opener)
    {
        return Ok(true);
    }
    db.execute(
        "INSERT OR IGNORE INTO new_chat_openers (projectId, sessionId, openedBy) VALUES (?1, ?2, ?3)",
        params![project_id, session_id, opener],
    )
    .map_err(sql_error)?;
    Ok(true)
}

/// [`note`] for a caller without a database at hand.
pub(crate) fn note_in(
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    opener: &str,
) {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        let opened = [project_id, session_id, opener].map(str::to_string).into();
        unwritten().insert(opened);
        return;
    };
    let repository = DomainRepository::new(&db, server_id);
    note(&db, &repository, project_id, session_id, opener);
}

/// Whether nobody but the client with the ids `own` ever opened the chat. `seen`: that client must
/// have reported it itself, or its reports, and so maybe those of others, never arrived.
pub(crate) fn only_opened_by(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    own: &[&str],
    seen: bool,
) -> bool {
    let missing = |opened: &Opened| opened.0 == project_id && opened.1 == session_id;
    if unwritten().iter().any(missing) {
        return false;
    }
    let Ok(openers) = read(db, project_id, session_id) else {
        return false;
    };
    let (start, openers): (Vec<_>, Vec<_>) = openers
        .iter()
        .map(String::as_str)
        .partition(|opener| *opener == SINCE_IT_WAS_MADE);
    !start.is_empty()
        && !(seen && openers.is_empty())
        && openers.iter().all(|opener| own.contains(opener))
}

fn read(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Vec<String>, DomainStateError> {
    let mut rows = db
        .prepare_cached(
            "SELECT openedBy FROM new_chat_openers WHERE projectId = ?1 AND sessionId = ?2",
        )
        .map_err(sql_error)?;
    let openers = rows
        .query_map(params![project_id, session_id], |row| row.get(0))
        .map_err(sql_error)?;
    openers.collect::<Result<_, _>>().map_err(sql_error)
}
