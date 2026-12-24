//! The `subworker_links` rows (migration 0108): which session opened which subworker.

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::coordinators::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SubworkerLink {
    /// Empty for a subworker on this computer.
    pub server_id: String,
    pub project_id: String,
    pub session_id: String,
    pub opener_project_id: String,
    pub opener_session_id: String,
    pub title: String,
    /// `working`, `waiting`, `finished`, `sleeping` or `closed`, as the watcher last saw it.
    pub state: String,
    pub reported_prompt_key: Option<String>,
    pub closed_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl SubworkerLink {
    pub fn key(&self) -> SessionKey {
        (self.project_id.clone(), self.session_id.clone())
    }

    pub fn opener_key(&self) -> SessionKey {
        (
            self.opener_project_id.clone(),
            self.opener_session_id.clone(),
        )
    }

    pub fn is_remote(&self) -> bool {
        !self.server_id.is_empty()
    }
}

const COLUMNS: &str = "serverId, projectId, sessionId, openerProjectId, openerSessionId, title, state, reportedPromptKey, closedAt, createdAt, updatedAt";

fn from_row(row: &Row<'_>) -> rusqlite::Result<SubworkerLink> {
    Ok(SubworkerLink {
        server_id: row.get(0)?,
        project_id: row.get(1)?,
        session_id: row.get(2)?,
        opener_project_id: row.get(3)?,
        opener_session_id: row.get(4)?,
        title: row.get(5)?,
        state: row.get(6)?,
        reported_prompt_key: row.get(7)?,
        closed_at: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

/// Every subworker, oldest first. Empty when the table cannot be read.
pub(crate) fn list_subworker_links(db: &Connection) -> Vec<SubworkerLink> {
    db.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM subworker_links ORDER BY createdAt"
    ))
    .and_then(|mut statement| {
        statement
            .query_map([], from_row)?
            .collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

/// The subworkers a session here opened, or the error that hid them.
pub(crate) fn read_subworkers_of(
    db: &Connection,
    opener: &SessionKey,
) -> rusqlite::Result<Vec<SubworkerLink>> {
    db.prepare_cached(&format!("SELECT {COLUMNS} FROM subworker_links"))?
        .query_map([], from_row)?
        .filter(|link| {
            link.as_ref()
                .map_or(true, |link| link.opener_key() == *opener)
        })
        .collect()
}

pub(crate) fn read_subworker_link(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<SubworkerLink> {
    db.query_row(
        &format!(
            "SELECT {COLUMNS} FROM subworker_links WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3"
        ),
        params![server_id, project_id, session_id],
        from_row,
    )
    .optional()
    .ok()
    .flatten()
}

/// Records a subworker; one already recorded keeps its opener.
pub(crate) fn add_subworker_link(
    db: &Connection,
    server_id: &str,
    subworker: &SessionKey,
    opener: &SessionKey,
    title: &str,
) -> Result<bool, DomainStateError> {
    insert_subworker_link(db, server_id, subworker, opener, title, None)
}

/// Records a subworker here that only folds: with `closedAt` set from the start, it never closes by
/// itself, like one opened again.
pub(super) fn add_folded_subworker_link(
    db: &Connection,
    subworker: &SessionKey,
    opener: &SessionKey,
    title: &str,
) -> Result<bool, DomainStateError> {
    insert_subworker_link(db, "", subworker, opener, title, Some(now_iso()))
}

fn insert_subworker_link(
    db: &Connection,
    server_id: &str,
    subworker: &SessionKey,
    opener: &SessionKey,
    title: &str,
    closed_at: Option<String>,
) -> Result<bool, DomainStateError> {
    if server_id.is_empty() && subworker == opener {
        return Ok(false);
    }
    db.execute(
        "INSERT OR IGNORE INTO subworker_links (serverId, projectId, sessionId, openerProjectId, openerSessionId, title, closedAt, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        params![server_id, subworker.0, subworker.1, opener.0, opener.1, title, closed_at, now_iso()],
    )
    .map(|added| added > 0)
    .map_err(sql_error)
}

pub(crate) fn remove_subworker_link(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    db.execute(
        "DELETE FROM subworker_links WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![server_id, project_id, session_id],
    )
    .map(|removed| removed > 0)
    .map_err(sql_error)
}

/// What the watcher saw; `closed` also stamps `closedAt`, which a subworker opened again keeps.
pub(crate) fn set_subworker_state(
    db: &Connection,
    link: &SubworkerLink,
    state: &str,
    title: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE subworker_links SET state = ?4, title = CASE WHEN ?5 = '' THEN title ELSE ?5 END, closedAt = CASE WHEN ?4 = 'closed' THEN COALESCE(closedAt, ?6) ELSE closedAt END, updatedAt = ?6 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![link.server_id, link.project_id, link.session_id, state, title, now_iso()],
    )
    .map(|_| ())
    .map_err(sql_error)
}

pub(crate) fn set_subworker_reported_prompt(
    db: &Connection,
    link: &SubworkerLink,
    prompt_key: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE subworker_links SET reportedPromptKey = ?4 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![link.server_id, link.project_id, link.session_id, prompt_key],
    )
    .map(|_| ())
    .map_err(sql_error)
}

/// Moves one subworker to another opener (its worker closed first).
pub(crate) fn move_subworker(
    db: &Connection,
    link: &SubworkerLink,
    opener: &SessionKey,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE subworker_links SET openerProjectId = ?4, openerSessionId = ?5, updatedAt = ?6 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![link.server_id, link.project_id, link.session_id, opener.0, opener.1, now_iso()],
    )
    .map(|_| ())
    .map_err(sql_error)
}

/// A restored session has a new id: its links follow it, on both sides.
pub(crate) fn carry_subworker_links(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE subworker_links SET openerProjectId = ?3, openerSessionId = ?4 WHERE openerProjectId = ?1 AND openerSessionId = ?2",
        params![from.0, from.1, to.0, to.1],
    )?;
    db.execute(
        "UPDATE OR IGNORE subworker_links SET projectId = ?3, sessionId = ?4 WHERE serverId = '' AND projectId = ?1 AND sessionId = ?2",
        params![from.0, from.1, to.0, to.1],
    )?;
    Ok(())
}
