//! What a chat's settings say about its questions and pages.

use rusqlite::OptionalExtension;
use serde_json::Value;

use crate::domain::repository::kept_session::{json_setting, kept_session};

/// The list or map a chat's settings hold under `key`.
///
/// CDXC:Coordinators 2026-12-27 WHY:
/// Every hook event asks for up to nine of them, and each query read the whole row of the chat again, 24 MB a minute with 40 working agents (issue #2587). The chat in memory follows every write.
pub(super) fn read_setting(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
) -> Option<Value> {
    if let Some(session) = kept_session(db, project_id, session_id) {
        return json_setting(&session["runtimeSettings"], key);
    }
    let sql = format!(
        "SELECT json_extract(runtimeSettingsJson, '$.{key}') FROM sessions WHERE projectId = ?1 AND sessionId = ?2"
    );
    let text: Option<String> = db
        .prepare_cached(&sql)
        .and_then(|mut statement| {
            statement
                .query_row([project_id, session_id], |row| row.get(0))
                .optional()
        })
        .ok()
        .flatten()
        .flatten();
    serde_json::from_str(&text?).ok()
}
