//! Which closed sessions have been idle long enough to drop from the database.

use std::time::Duration;

use rusqlite::{params, Connection};

use super::files::DAY;

/// CDXC:ServerDaemon 2026-11-03 DECISION:
/// User chose: a closed (stopped) session idle for 90 days is removed from the database, the way removing it from the closed sessions list does; pinned and favorite sessions are always kept. The agent's own transcript files are not touched.
pub(crate) const CLOSED_SESSION_MAX_IDLE: Duration = Duration::from_secs(90 * DAY.as_secs());

/// Up to `limit` `(projectId, sessionId)` pairs of closed, unpinned, unfavorited sessions last
/// updated before `cutoff_iso` (an RFC 3339 UTC time, the format `updatedAt` is stored in),
/// oldest first.
pub(crate) fn expired_closed_sessions(
    db: &Connection,
    cutoff_iso: &str,
    limit: usize,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = db.prepare(
        "SELECT projectId, sessionId FROM sessions
         WHERE lifecycleState = 'stopped'
           AND COALESCE(isPinned, 0) = 0
           AND COALESCE(isFavorite, 0) = 0
           AND updatedAt < ?1
         ORDER BY updatedAt ASC",
    )?;
    let mut rows = statement.query(params![cutoff_iso])?;
    let mut expired = Vec::new();
    while let Some(row) = rows.next()? {
        if expired.len() == limit {
            break;
        }
        let (project_id, session_id): (String, String) = (row.get(0)?, row.get(1)?);
        // An answer of the user's still waits in it: reopening the chat brings it back.
        if !crate::session_chat_queue_stranded::holds_user_answer(db, &project_id, &session_id)? {
            expired.push((project_id, session_id));
        }
    }
    Ok(expired)
}

/// Non-FK side tables whose rows belong strictly to one `(projectId, sessionId)` row in `sessions`.
const ORPHAN_SESSION_TABLES: &[&str] = &[
    "session_chat_draft_versions",
    "session_chat_drafts",
    "session_chat_draft_handoffs",
    "session_chat_draft_recovery",
    "session_chat_delivered_drafts",
    "session_chat_first_messages",
    "session_chat_resources",
    "session_chat_model_selections",
    "session_agent_notes",
];

/// Drops side-table rows for a session that has just been removed from `sessions`.
/// `session_chat_queue_versions` is removed only when no stranded user-answer prompts remain in
/// `session_chat_queued_prompts` for that session.
pub(crate) fn forget_session_side_tables(db: &Connection, project_id: &str, session_id: &str) {
    for table in ORPHAN_SESSION_TABLES {
        let sql = format!("DELETE FROM {table} WHERE projectId = ?1 AND sessionId = ?2");
        let _ = db.execute(&sql, params![project_id, session_id]);
    }
    let _ = db.execute(
        "DELETE FROM session_chat_queue_versions \
         WHERE projectId = ?1 AND sessionId = ?2 \
           AND NOT EXISTS ( \
             SELECT 1 FROM session_chat_queued_prompts q \
             WHERE q.projectId = session_chat_queue_versions.projectId \
               AND q.sessionId = session_chat_queue_versions.sessionId \
           )",
        params![project_id, session_id],
    );
}

/// Removes orphaned rows from non-FK session side tables whose `(projectId, sessionId)` no longer
/// exists in `sessions`. Each table checks `EXISTS` before taking a write lock.
pub(crate) fn prune_orphaned_session_rows(db: &Connection) -> usize {
    let mut removed = 0usize;
    for table in ORPHAN_SESSION_TABLES {
        let check_sql = format!(
            "SELECT EXISTS( \
               SELECT 1 FROM {table} t \
               WHERE NOT EXISTS ( \
                 SELECT 1 FROM sessions s \
                 WHERE s.projectId = t.projectId AND s.sessionId = t.sessionId \
               ) \
             )"
        );
        let has_orphans: bool = db
            .query_row(&check_sql, [], |row| row.get(0))
            .unwrap_or(false);
        if !has_orphans {
            continue;
        }
        let delete_sql = format!(
            "DELETE FROM {table} \
             WHERE NOT EXISTS ( \
               SELECT 1 FROM sessions s \
               WHERE s.projectId = {table}.projectId AND s.sessionId = {table}.sessionId \
             )"
        );
        removed += db.execute(&delete_sql, []).unwrap_or(0);
    }
    let has_queue_ver_orphans: bool = db
        .query_row(
            "SELECT EXISTS( \
               SELECT 1 FROM session_chat_queue_versions v \
               WHERE NOT EXISTS ( \
                 SELECT 1 FROM sessions s \
                 WHERE s.projectId = v.projectId AND s.sessionId = v.sessionId \
               ) \
               AND NOT EXISTS ( \
                 SELECT 1 FROM session_chat_queued_prompts q \
                 WHERE q.projectId = v.projectId AND q.sessionId = v.sessionId \
               ) \
             )",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false);
    if has_queue_ver_orphans {
        removed += db
            .execute(
                "DELETE FROM session_chat_queue_versions \
                 WHERE NOT EXISTS ( \
                   SELECT 1 FROM sessions s \
                   WHERE s.projectId = session_chat_queue_versions.projectId \
                     AND s.sessionId = session_chat_queue_versions.sessionId \
                 ) \
                 AND NOT EXISTS ( \
                   SELECT 1 FROM session_chat_queued_prompts q \
                   WHERE q.projectId = session_chat_queue_versions.projectId \
                     AND q.sessionId = session_chat_queue_versions.sessionId \
                 )",
                [],
            )
            .unwrap_or(0);
    }
    removed
}
