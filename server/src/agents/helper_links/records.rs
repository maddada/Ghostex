//! The `helper_links` rows (migration 0108): which session opened which helper.

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::coordinators::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HelperLink {
    /// Empty for a helper on this computer.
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

impl HelperLink {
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

fn from_row(row: &Row<'_>) -> rusqlite::Result<HelperLink> {
    Ok(HelperLink {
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

/// Every helper, oldest first. Empty when the table cannot be read.
pub(crate) fn list_helper_links(db: &Connection) -> Vec<HelperLink> {
    db.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM helper_links ORDER BY createdAt"
    ))
    .and_then(|mut statement| {
        statement
            .query_map([], from_row)?
            .collect::<Result<Vec<_>, _>>()
    })
    .unwrap_or_default()
}

pub(crate) fn read_helper_link(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<HelperLink> {
    db.query_row(
        &format!(
            "SELECT {COLUMNS} FROM helper_links WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3"
        ),
        params![server_id, project_id, session_id],
        from_row,
    )
    .optional()
    .ok()
    .flatten()
}

/// Records a helper; one already recorded keeps its opener.
pub(crate) fn add_helper_link(
    db: &Connection,
    server_id: &str,
    helper: &SessionKey,
    opener: &SessionKey,
    title: &str,
) -> Result<bool, DomainStateError> {
    if server_id.is_empty() && helper == opener {
        return Ok(false);
    }
    db.execute(
        "INSERT OR IGNORE INTO helper_links (serverId, projectId, sessionId, openerProjectId, openerSessionId, title, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![server_id, helper.0, helper.1, opener.0, opener.1, title, now_iso()],
    )
    .map(|added| added > 0)
    .map_err(sql_error)
}

pub(crate) fn remove_helper_link(
    db: &Connection,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    db.execute(
        "DELETE FROM helper_links WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![server_id, project_id, session_id],
    )
    .map(|removed| removed > 0)
    .map_err(sql_error)
}

/// What the watcher saw; `closed` also stamps `closedAt`, which a helper opened again keeps.
pub(crate) fn set_helper_state(
    db: &Connection,
    link: &HelperLink,
    state: &str,
    title: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE helper_links SET state = ?4, title = CASE WHEN ?5 = '' THEN title ELSE ?5 END, closedAt = CASE WHEN ?4 = 'closed' THEN COALESCE(closedAt, ?6) ELSE closedAt END, updatedAt = ?6 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![link.server_id, link.project_id, link.session_id, state, title, now_iso()],
    )
    .map(|_| ())
    .map_err(sql_error)
}

pub(crate) fn set_helper_reported_prompt(
    db: &Connection,
    link: &HelperLink,
    prompt_key: &str,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE helper_links SET reportedPromptKey = ?4 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![link.server_id, link.project_id, link.session_id, prompt_key],
    )
    .map(|_| ())
    .map_err(sql_error)
}

/// Moves one helper to another opener (its worker closed first).
pub(crate) fn move_helper(
    db: &Connection,
    link: &HelperLink,
    opener: &SessionKey,
) -> Result<(), DomainStateError> {
    db.execute(
        "UPDATE helper_links SET openerProjectId = ?4, openerSessionId = ?5, updatedAt = ?6 WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3",
        params![link.server_id, link.project_id, link.session_id, opener.0, opener.1, now_iso()],
    )
    .map(|_| ())
    .map_err(sql_error)
}

/// A restored session has a new id: its links follow it, on both sides.
pub(crate) fn carry_helper_links(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE helper_links SET openerProjectId = ?3, openerSessionId = ?4 WHERE openerProjectId = ?1 AND openerSessionId = ?2",
        params![from.0, from.1, to.0, to.1],
    )?;
    db.execute(
        "UPDATE OR IGNORE helper_links SET projectId = ?3, sessionId = ?4 WHERE serverId = '' AND projectId = ?1 AND sessionId = ?2",
        params![from.0, from.1, to.0, to.1],
    )?;
    Ok(())
}
