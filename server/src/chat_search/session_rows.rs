//! The chats the indexer reads: every agent session row, without going through the settings text of
//! the ones that did not change.

use rusqlite::Connection;

use crate::domain::repository::session_marks::session_marks;

#[derive(PartialEq, Eq)]
pub(super) struct SessionRow {
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) updated_at: String,
    pub(super) live: bool,
}

/// Every agent session row, newest first, with only the columns the sweep compares. While Read
/// chats from outside Ghostex is off, conversations imported from outside Ghostex are left out
/// (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs). Returns `None` if the chats cannot be
/// read so a partial list is never cached or used to prune deletions.
///
/// CDXC:Sessions 2026-12-27 WHY:
/// Any change to any session makes the indexer list all of them again, up to every 2 seconds while agents work. One query over the table read every closed chat's settings each time, 1.4 GB a minute with 4,500 closed chats, and the names and times from the indexes alone were still 9 MB a minute (issue #2587). The marks in memory follow every written row (`domain::repository::session_marks`).
pub(super) fn listed_sessions(db: &Connection, outside_chats: bool) -> Option<Vec<SessionRow>> {
    let mut listed: Vec<SessionRow> = session_marks(db)
        .ok()?
        .iter()
        .filter(|chat| chat.is_agent && (outside_chats || !chat.from_outside))
        .map(|chat| SessionRow {
            project_id: chat.project_id.clone(),
            session_id: chat.session_id.clone(),
            updated_at: chat.updated_at.clone(),
            live: matches!(chat.lifecycle.as_str(), "running" | "sleeping"),
        })
        .collect();
    listed.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.project_id.cmp(&b.project_id))
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
    Some(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list must stay the one a query over the whole table gives, through every kind of change.
    #[test]
    fn lists_the_same_chats_as_the_whole_table() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).expect("storage init");
        let db = crate::storage::open_gxserver_database(&paths).expect("open db");
        db.execute_batch(
            "INSERT INTO projects (projectId, name, createdAt, updatedAt) VALUES ('P1', 'One', '1', '1');",
        )
        .expect("project");
        let add = |id: &str, kind: &str, state: &str, settings: &str, at: &str| {
            db.execute(
                "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState,
                                       providerStateJson, zmxName, runtimeSettingsJson, createdAt, updatedAt)
                 VALUES ('P1', ?1, ?2, 'Chat', ?3, '{}', ?1, ?4, ?5, ?5)",
                [id, kind, state, settings, at],
            )
            .expect("session");
        };
        add("G1", "agent", "running", "{}", "2026-12-01");
        add(
            "G2",
            "agent",
            "stopped",
            r#"{"externalSession":true}"#,
            "2026-12-02",
        );
        add("G3", "terminal", "running", "{}", "2026-12-03");
        add(
            "G4",
            "agent",
            "stopped",
            r#"{"externalSession":false}"#,
            "2026-12-03",
        );
        let whole_table = |outside_chats: bool| -> Vec<(String, String, bool)> {
            db.prepare(
                "SELECT sessionId, updatedAt, lifecycleState IN ('running', 'sleeping') FROM sessions
                 WHERE kind = 'agent'
                   AND (?1 OR json_type(runtimeSettingsJson, '$.externalSession') IS NOT 'true')
                 ORDER BY updatedAt DESC, projectId, sessionId",
            )
            .expect("query")
            .query_map([outside_chats], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("list")
        };
        let check = |outside_chats: bool, expected: usize| {
            let rows: Vec<_> = listed_sessions(&db, outside_chats)
                .expect("list")
                .into_iter()
                .map(|row| (row.session_id, row.updated_at, row.live))
                .collect();
            assert_eq!(rows, whole_table(outside_chats));
            assert_eq!(rows.len(), expected);
        };
        check(false, 2);
        check(true, 3);
        check(false, 2);
        for change in [
            "UPDATE sessions SET lifecycleState = 'stopped' WHERE sessionId = 'G1'",
            "UPDATE sessions SET kind = 'agent', updatedAt = '2026-12-04' WHERE sessionId = 'G3'",
            "UPDATE sessions SET runtimeSettingsJson = '{}', updatedAt = '2026-12-05' WHERE sessionId = 'G2'",
            "DELETE FROM sessions WHERE sessionId = 'G1'",
        ] {
            db.execute_batch(change).expect(change);
            check(false, whole_table(false).len());
        }
    }
}
