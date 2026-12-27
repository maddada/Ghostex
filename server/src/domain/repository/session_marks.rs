//! What the background loops look for in every chat, closed ones too, kept in memory.
//!
//! CDXC:ServerDaemon 2026-12-27 WHY:
//! Several loops looked through the settings of every chat once a minute, to find a handful: 20 MB each
//! time with 2,300 chats, and more with every chat a person ever had. Others went through the names
//! and states of all chats up to a hundred times a minute, 30 MB (issue #2587). SQLite still decides
//! what a chat is marked with (the expressions below), but only for the chats written since.

use std::sync::Arc;

use rusqlite::{Connection, Row};

use crate::storage::kept_rows::{kept, FollowedTable, KeptTable, Rows, Store};

#[derive(PartialEq)]
pub(crate) struct SessionMarks {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) updated_at: String,
    pub(crate) lifecycle: String,
    pub(crate) agent_id: Option<String>,
    /// An agent's chat, not a plain terminal.
    pub(crate) is_agent: bool,
    /// Imported from outside Ghostex.
    pub(crate) from_outside: bool,
    /// Running or pinned.
    pub(crate) in_use: bool,
    /// Its settings name a coordinator on another computer.
    pub(crate) remote_thread: bool,
    /// Its settings hold a "needs you" status with pull requests.
    pub(crate) pull_requests: bool,
    /// It works in a worktree whose branch still has its first name.
    pub(crate) unnamed_worktree: bool,
}

/// Every chat, in the table's order. One with damaged settings has no marks from them and hides
/// nobody else's.
struct KeptSessionMarks(Arc<Vec<Arc<SessionMarks>>>);

impl KeptTable for KeptSessionMarks {
    type Row = SessionMarks;
    const TABLE: FollowedTable = FollowedTable::Sessions;
    const NAME: &'static str = "sessions";
    const COLUMNS: &'static str = "projectId, sessionId, updatedAt, lifecycleState, agentId,
        kind = 'agent' AS isAgent,
        CASE WHEN json_valid(runtimeSettingsJson)
             THEN json_type(runtimeSettingsJson, '$.externalSession') = 'true' END AS fromOutside,
        lifecycleState = 'running' OR isPinned = 1 AS inUse,
        runtimeSettingsJson LIKE '%remoteCoordinatorThreadOf%' AS remoteThread,
        runtimeSettingsJson LIKE '%\"pullRequests\"%' AS pullRequests,
        CASE WHEN json_valid(runtimeSettingsJson)
             THEN json_type(runtimeSettingsJson, '$.worktreeSession') = 'object' END AS inWorktree,
        CASE WHEN json_valid(runtimeSettingsJson)
              AND json_type(runtimeSettingsJson, '$.worktreeSession.renamedAt') = 'text'
             THEN json_extract(runtimeSettingsJson, '$.worktreeSession.renamedAt') END AS renamedAt";

    fn store() -> &'static Store<Self> {
        static STORE: Store<KeptSessionMarks> = Store::new();
        &STORE
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<SessionMarks> {
        let mark =
            |name: &str| Ok::<_, rusqlite::Error>(row.get::<_, Option<bool>>(name)? == Some(true));
        Ok(SessionMarks {
            project_id: row.get("projectId")?,
            session_id: row.get("sessionId")?,
            updated_at: row.get("updatedAt")?,
            lifecycle: row.get("lifecycleState")?,
            agent_id: row.get("agentId")?,
            is_agent: mark("isAgent")?,
            from_outside: mark("fromOutside")?,
            in_use: mark("inUse")?,
            remote_thread: mark("remoteThread")?,
            pull_requests: mark("pullRequests")?,
            // Rust's `trim`, which `read_worktree_session_marker` applies: SQLite's only strips spaces.
            unnamed_worktree: mark("inWorktree")?
                && row
                    .get::<_, Option<String>>("renamedAt")?
                    .is_none_or(|renamed_at| renamed_at.trim().is_empty()),
        })
    }

    fn shape(rows: &Rows<SessionMarks>, _before: Option<&Self>) -> Self {
        Self(Arc::new(rows.values().cloned().collect()))
    }
}

/// The marks of every chat, in the table's order.
pub(crate) fn session_marks(db: &Connection) -> rusqlite::Result<Arc<Vec<Arc<SessionMarks>>>> {
    if let Some(kept) = kept::<KeptSessionMarks>(db) {
        return Ok(Arc::clone(&kept.0));
    }
    let columns = KeptSessionMarks::COLUMNS;
    let mut statement = db.prepare(&format!("SELECT {columns} FROM sessions ORDER BY rowid"))?;
    let rows = statement.query_map([], |row| KeptSessionMarks::read(row).map(Arc::new))?;
    rows.collect::<rusqlite::Result<_>>().map(Arc::new)
}
