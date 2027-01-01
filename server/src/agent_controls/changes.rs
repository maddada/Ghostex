//! The list of what agents changed in Ghostex: who, what, when, and an undo that puts back what was
//! there before.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};

use super::target::Target;
use super::Result;
use crate::domain::{sql_error, DomainStateError};

/// The newest this many are kept.
pub(super) const KEEP: i64 = 500;

/// Who made a change: the chat's ids and its title then.
#[derive(Clone, Debug)]
pub(crate) struct Author {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) title: String,
}

#[derive(Clone, Debug)]
pub(super) struct Change {
    pub(super) id: i64,
    at_ms: i64,
    project_id: String,
    session_id: String,
    who: String,
    pub(super) title: String,
    detail: String,
    /// `None` for one a newer Ghostex wrote.
    pub(super) target: Option<Target>,
    pub(super) before: Value,
    pub(super) after: Value,
    undone_at_ms: Option<i64>,
    undone_by: Option<String>,
}

impl Change {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        let value = |text: String| serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(Self {
            id: row.get(0)?,
            at_ms: row.get(1)?,
            project_id: row.get(2)?,
            session_id: row.get(3)?,
            who: row.get(4)?,
            title: row.get(5)?,
            detail: row.get(6)?,
            target: serde_json::from_str(&row.get::<_, String>(7)?).ok(),
            before: value(row.get(8)?),
            after: value(row.get(9)?),
            undone_at_ms: row.get(10)?,
            undone_by: row.get(11)?,
        })
    }

    pub(super) fn undone(&self) -> bool {
        self.undone_at_ms.is_some()
    }

    pub(super) fn view(&self, can_undo: bool) -> Value {
        json!({
            "id": self.id,
            "atMs": self.at_ms,
            "projectId": self.project_id,
            "sessionId": self.session_id,
            "who": self.who,
            "title": self.title,
            "detail": self.detail,
            "canUndo": can_undo,
            "undoneAtMs": self.undone_at_ms,
            "undoneBy": self.undone_by,
        })
    }
}

const COLUMNS: &str = "id, atMs, projectId, sessionId, who, title, detail, target, before, after, undoneAtMs, undoneBy";

pub(super) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Adds one change and drops the oldest past [`KEEP`]; answers its number.
pub(super) fn add(
    db: &Connection,
    author: &Author,
    title: &str,
    detail: &str,
    target: &Target,
    before: &Value,
    after: &Value,
) -> Result<i64> {
    let target = serde_json::to_string(target)
        .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
    db.execute(
        "INSERT INTO agent_changes (atMs, projectId, sessionId, who, title, detail, target, before, after) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            now_ms(),
            author.project_id,
            author.session_id,
            author.title,
            title,
            detail,
            target,
            before.to_string(),
            after.to_string()
        ],
    )
    .map_err(sql_error)?;
    let id = db.last_insert_rowid();
    db.execute("DELETE FROM agent_changes WHERE id <= ?1", [id - KEEP])
        .map_err(sql_error)?;
    Ok(id)
}

/// Newest first, since `since_ms`.
pub(super) fn list(db: &Connection, since_ms: i64, limit: usize) -> Result<Vec<Change>> {
    let mut statement = db
        .prepare(&format!(
            "SELECT {COLUMNS} FROM agent_changes WHERE atMs >= ?1 ORDER BY id DESC LIMIT ?2"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map(params![since_ms, limit as i64], Change::read)
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    Ok(rows)
}

pub(super) fn get(db: &Connection, id: i64) -> Result<Option<Change>> {
    db.query_row(
        &format!("SELECT {COLUMNS} FROM agent_changes WHERE id = ?1"),
        [id],
        Change::read,
    )
    .optional()
    .map_err(sql_error)
}

/// Whether a newer change of the same thing still stands.
pub(super) fn changed_since(db: &Connection, id: i64, target: &Target) -> Result<bool> {
    let target = serde_json::to_string(target)
        .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM agent_changes WHERE id > ?1 AND target = ?2 AND undoneAtMs IS NULL)",
        params![id, target],
        |row| row.get(0),
    )
    .map_err(sql_error)
}

pub(super) fn mark_undone(db: &Connection, id: i64, by: &str) -> Result<()> {
    db.execute(
        "UPDATE agent_changes SET undoneAtMs = ?2, undoneBy = ?3 WHERE id = ?1",
        params![id, now_ms(), by],
    )
    .map_err(sql_error)?;
    Ok(())
}
