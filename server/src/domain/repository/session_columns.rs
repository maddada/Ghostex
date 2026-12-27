//! Writes a changed chat back to its row.

use rusqlite::{
    params_from_iter,
    types::{Value, ValueRef},
    Connection, OptionalExtension,
};

/// The columns of `session_column_values` after the project's and the chat's id, in its order.
const COLUMNS: [&str; 30] = [
    "kind",
    "title",
    "lifecycleState",
    "providerStateJson",
    "zmxName",
    "cwd",
    "agentId",
    "commandId",
    "isPinned",
    "isFavorite",
    "sessionTag",
    "restoredFromSessionId",
    "restoredFromHistoryId",
    "launchSettingsJson",
    "runtimeSettingsJson",
    "completionRulesJson",
    "attentionRulesJson",
    "notificationRulesJson",
    "worktreeJson",
    "createdAt",
    "updatedAt",
    "lastActiveAt",
    "sidebarOrder",
    "settledAt",
    "settledOverride",
    "settledOverrideAt",
    "snoozedAt",
    "snoozedUntil",
    "isParked",
    "agentActivityJson",
];

/// Sets the columns of the chat in `values` (`session_column_values`) that are not stored like that
/// already.
///
/// CDXC:ServerDaemon 2026-12-27 WHY:
/// SQLite takes a row out of every index that has a column of the `SET` list and puts it back, the
/// same value too. Setting all of them for a new title or a hook's activity read and wrote the
/// pages of twelve indexes, 45 MB a minute of reads with 40 working agents (issue #2587). What is
/// compared is the stored value itself, so the row ends up exactly as if all had been set.
pub(super) fn write_changed_columns(db: &Connection, values: &[Value]) -> rusqlite::Result<()> {
    let (chat, values) = values.split_at(2);
    debug_assert_eq!(values.len(), COLUMNS.len());
    let changed: Option<Vec<usize>> = db
        .prepare_cached(&format!(
            "SELECT {} FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            COLUMNS.join(", ")
        ))?
        .query_row(params_from_iter(chat), |row| {
            let mut changed = Vec::new();
            for (index, value) in values.iter().enumerate() {
                if row.get_ref(index)? != ValueRef::from(value) {
                    changed.push(index);
                }
            }
            Ok(changed)
        })
        .optional()?;
    let Some(changed) = changed.filter(|changed| !changed.is_empty()) else {
        return Ok(());
    };
    let set: Vec<String> = changed
        .iter()
        .enumerate()
        .map(|(at, index)| format!("{} = ?{}", COLUMNS[*index], at + 3))
        .collect();
    db.prepare_cached(&format!(
        "UPDATE sessions SET {} WHERE projectId = ?1 AND sessionId = ?2",
        set.join(", ")
    ))?
    .execute(params_from_iter(
        chat.iter()
            .chain(changed.iter().map(|index| &values[*index])),
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        paths::get_gxserver_paths,
        storage::{initialize_gxserver_storage, open_gxserver_database},
    };

    fn pick(seed: &mut u64, below: usize) -> usize {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as usize % below
    }

    /// A value `session_column_values` could give the column.
    fn some_value(seed: &mut u64, column: &str) -> Value {
        let text = |text: &str| Value::Text(text.to_string());
        let number = pick(seed, 4);
        match column {
            "kind" => text(["agent", "terminal"][number % 2]),
            "lifecycleState" => text(["running", "stopped"][number % 2]),
            "sidebarOrder" if number > 0 => Value::Real([1.0, 1000.0, 0.5][number - 1]),
            "isPinned" | "isFavorite" | "isParked" => Value::Integer(number as i64 % 2),
            "settledOverride" if number > 0 => text(["active", "settled"][number % 2]),
            "title" | "zmxName" | "createdAt" | "updatedAt" => {
                text(["", "a", "b", "ü 'x'"][number])
            }
            "agentActivityJson" => match number {
                0 => Value::Null,
                _ => text(
                    [
                        r#"{"activity":"working","updatedAt":"1"}"#,
                        r#"{"activity":"idle","updatedAt":"2"}"#,
                        r#"{"activity":"attention","reason":"prompt"}"#,
                    ][number - 1],
                ),
            },
            column if column.ends_with("Json") => text(
                [
                    "{}",
                    r#"{"a":1,"agentSessionId":"x"}"#,
                    r#"{"a":1.0,"agentSessionId":"y","lifecycleState":"running"}"#,
                    r#"{"forkedFromSessionId":"G9","agentSessionPath":"/p"}"#,
                ][number],
            ),
            "restoredFromSessionId" | "restoredFromHistoryId" | "cwd" | "agentId" | "commandId"
                if number > 0 =>
            {
                text(["", "/w/é", "codex"][number - 1])
            }
            column if column.ends_with("At") || column == "snoozedUntil" => match number {
                0 => Value::Null,
                number => text(["", "2026-12-27T00:00:00.000Z", "2026-12-28"][number - 1]),
            },
            _ => Value::Null,
        }
    }

    fn row(db: &Connection) -> Vec<Value> {
        db.query_row("SELECT * FROM sessions WHERE sessionId = 'G1'", [], |row| {
            (0..row.as_ref().column_count())
                .map(|index| row.get(index))
                .collect()
        })
        .unwrap()
    }

    fn fork_revision(db: &Connection) -> String {
        db.query_row(
            "SELECT value FROM metadata WHERE key = 'sessionForkRevision'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    }

    /// A column that is wrongly taken for unchanged would silently lose what a chat was given.
    #[test]
    fn a_chat_ends_up_as_if_every_column_had_been_set() {
        let folder = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(folder.path().to_path_buf()));
        initialize_gxserver_storage(&paths).unwrap();
        let db = open_gxserver_database(&paths).unwrap();
        db.execute_batch(
            "INSERT INTO projects (projectId, name, createdAt, updatedAt) VALUES ('P1', 'One', '1', '1');
             INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson, zmxName, createdAt, updatedAt)
             VALUES ('P1', 'G1', 'agent', 'Chat', 'running', '{}', 'G1', '1', '1'),
                    ('P1', 'G2', 'agent', 'Chat', 'running', '{}', 'G2', '1', '1');",
        )
        .unwrap();
        let all: Vec<String> = COLUMNS
            .iter()
            .enumerate()
            .map(|(at, column)| format!("{column} = ?{}", at + 3))
            .collect();
        let set_all = format!(
            "UPDATE sessions SET {} WHERE projectId = ?1 AND sessionId = ?2",
            all.join(", ")
        );
        let mut seed = 20_261_227;
        let mut values = row(&db);
        // Stored in another order than `COLUMNS`, so every value is chosen anew first.
        values.truncate(2);
        for column in COLUMNS {
            values.push(some_value(&mut seed, column));
        }
        for _ in 0..1_500 {
            for _ in 0..pick(&mut seed, 5) {
                let index = pick(&mut seed, COLUMNS.len());
                values[index + 2] = some_value(&mut seed, COLUMNS[index]);
            }
            let revision = fork_revision(&db);
            let mut ends = Vec::new();
            for every_column in [true, false] {
                db.execute_batch("SAVEPOINT one").unwrap();
                let written = if every_column {
                    db.execute(&set_all, params_from_iter(&values)).map(|_| ())
                } else {
                    write_changed_columns(&db, &values)
                };
                let end = (written.map_err(|error| error.to_string()), row(&db));
                ends.push((end, fork_revision(&db) == revision));
                if every_column {
                    db.execute_batch("ROLLBACK TO one").unwrap();
                }
                db.execute_batch("RELEASE one").unwrap();
            }
            assert_eq!(ends[0], ends[1]);
        }
        let sound: String = db
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(sound, "ok");
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM sessions WHERE title = 'Chat'",
                [],
                |row| { row.get::<_, i64>(0) }
            )
            .unwrap(),
            1,
            "the other chat is untouched"
        );
    }
}
