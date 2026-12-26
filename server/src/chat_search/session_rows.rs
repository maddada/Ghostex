//! The chats the indexer reads: every agent session row, without going through the settings text of
//! the ones that did not change.

use std::collections::HashMap;

use rusqlite::{params, Connection};

/// The rows' names and times. Each half is answered by an index alone (the primary key's and
/// `idx_sessions_lifecycle_updated`), and one statement reads both from the same moment.
const NAMES_AND_TIMES_SQL: &str = "
    SELECT 0, rowid, projectId, sessionId FROM sessions
    UNION ALL
    SELECT 1, rowid, lifecycleState, updatedAt FROM sessions";

#[derive(PartialEq, Eq)]
pub(super) struct SessionRow {
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) updated_at: String,
    pub(super) live: bool,
}

/// Whether a session belongs in the index, as of `updated_at`.
struct Checked {
    updated_at: String,
    listed: bool,
}

/// Lists the sessions the index covers, remembering what it found out about each one.
///
/// CDXC:Sessions 2026-12-26 WHY:
/// Any change to any session makes the indexer list all of them again, up to every 2 seconds while agents work. Whether a row belongs in the index is in its settings JSON, and `updatedAt` is stored behind that text, so one query over the table read every closed chat's settings each time: 1.4 GB a minute with 4,500 closed chats (issue #2587). Names and times now come from indexes, and a row itself is read only when it is new or its `updatedAt` moved. Only two things about a row are remembered, its kind and its `externalSession` mark. Both are set when it is created or through `update_session`, which moves `updatedAt`; the narrow writes that leave `updatedAt` alone (`json_set` of one key) never touch them, and a new one that did would have to move it.
/// Rows are remembered by name, never by rowid: `VACUUM` gives rows new rowids (storage/maintenance.rs).
#[derive(Default)]
pub(super) struct ListedSessions {
    outside_chats: bool,
    checked: HashMap<(String, String), Checked>,
}

impl ListedSessions {
    /// Every agent session row, newest first, with only the columns the sweep compares. While Read
    /// chats from outside Ghostex is off, conversations imported from outside Ghostex are left out
    /// (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs). Returns `None` if any row fails
    /// to read so a partial list is never cached or used to prune deletions.
    pub(super) fn read(&mut self, db: &Connection, outside_chats: bool) -> Option<Vec<SessionRow>> {
        if self.outside_chats != outside_chats {
            self.checked.clear();
            self.outside_chats = outside_chats;
        }
        // The list and the rows read for it below come from the same moment.
        let snapshot = db.unchecked_transaction().ok()?;
        let mut names = HashMap::new();
        let mut times = Vec::new();
        {
            let mut statement = snapshot.prepare_cached(NAMES_AND_TIMES_SQL).ok()?;
            let mut rows = statement.query([]).ok()?;
            while let Some(row) = rows.next().ok()? {
                let rowid: i64 = row.get(1).ok()?;
                let pair: (String, String) = (row.get(2).ok()?, row.get(3).ok()?);
                if row.get::<_, i64>(0).ok()? == 0 {
                    names.insert(rowid, pair);
                } else {
                    times.push((rowid, pair));
                }
            }
        }
        let mut checked = HashMap::with_capacity(times.len());
        let mut listed_rows = Vec::with_capacity(times.len());
        {
            let mut belongs = snapshot
                .prepare_cached(
                    "SELECT kind = 'agent'
                            AND (?3 OR json_type(runtimeSettingsJson, '$.externalSession') IS NOT 'true')
                     FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
                )
                .ok()?;
            for (rowid, (lifecycle, updated_at)) in times {
                let name = names.remove(&rowid)?;
                let listed = match self.checked.get(&name) {
                    Some(known) if known.updated_at == updated_at => known.listed,
                    _ => belongs
                        .query_row(params![name.0, name.1, outside_chats], |row| row.get(0))
                        .ok()?,
                };
                if listed {
                    listed_rows.push(SessionRow {
                        project_id: name.0.clone(),
                        session_id: name.1.clone(),
                        updated_at: updated_at.clone(),
                        live: matches!(lifecycle.as_str(), "running" | "sleeping"),
                    });
                }
                checked.insert(name, Checked { updated_at, listed });
            }
        }
        snapshot.commit().ok()?;
        self.checked = checked;
        listed_rows.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.project_id.cmp(&b.project_id))
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        Some(listed_rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Closed chats must not cost more reading as they pile up (issue #2587), and the list must stay
    /// the one a query over the whole table gives, through every kind of change.
    #[test]
    fn lists_the_same_chats_as_the_whole_table_from_indexes_alone() {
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
        let mut listed = ListedSessions::default();
        let mut check = |outside_chats: bool, expected: usize| {
            let rows: Vec<_> = listed
                .read(&db, outside_chats)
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
            "VACUUM",
        ] {
            db.execute_batch(change).expect(change);
            check(false, whole_table(false).len());
        }

        let plan = db
            .prepare(&format!("EXPLAIN QUERY PLAN {NAMES_AND_TIMES_SQL}"))
            .expect("plan")
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("plan text");
        let scans: Vec<_> = plan
            .iter()
            .filter(|step| step.contains("sessions"))
            .collect();
        assert_eq!(scans.len(), 2, "{plan:?}");
        assert!(
            scans.iter().all(|step| step.contains("COVERING INDEX")),
            "{plan:?}"
        );
    }
}
