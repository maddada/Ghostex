//! The rules a thread works by (its brief's fixed part: the goal, the user's standing instructions
//! and Ghostex's thread rules), recorded when it is linked, so the coordinator's next message to a
//! running thread carries only the lines that changed since.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q400 "Tell threads"): running threads learn when their rules change: the coordinator's next message to the thread carries only the changed lines, the same way it carries the title reminder. Before, standing instructions reached only threads started after the change.
//! SEE-ALSO: server/src/coordinators/rename.rs (`read_thread_title_reminder`, which adds it), server/src/coordinators/brief.rs (`thread_brief`).

use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::brief::{thread_brief, BriefContext};
use super::records::{now_iso, read_coordinator, sql_error, SessionKey};
use crate::domain::DomainStateError;

/// Legacy monolithic JSON blob in `metadata` migrated into `coordinator_thread_rule_texts` +
/// `coordinator_thread_rule_assignments` (migration 0116) to avoid ~85% verbatim duplication and
/// near-megabyte WAL rewrites per thread update.
const LEGACY_THREAD_RULES_KEY: &str = "coordinatorThreadRules";

/// The rules part of a thread's brief for a coordinator with this goal and these instructions.
pub fn thread_rules_text(goal: &str, instructions: &str) -> String {
    thread_brief(
        &BriefContext {
            goal,
            instructions,
            worktree: false,
        },
        "",
    )
    .trim()
    .to_string()
}

fn rules_hash(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// One-time lazy migration from the legacy `metadata['coordinatorThreadRules']` JSON blob into
/// the normalized content-addressed tables. Safe to call repeatedly (no-op once the legacy row is
/// gone).
fn migrate_legacy_metadata_if_present(db: &Connection) -> Result<(), DomainStateError> {
    let legacy: Option<String> = db
        .prepare_cached("SELECT value FROM metadata WHERE key = ?1")
        .map_err(sql_error)?
        .query_row([LEGACY_THREAD_RULES_KEY], |row| row.get(0))
        .optional()
        .map_err(sql_error)?;
    let Some(legacy_text) = legacy else {
        return Ok(());
    };
    let parsed = serde_json::from_str::<Value>(&legacy_text).ok();
    if let Some(entries) = parsed.as_ref().and_then(Value::as_object) {
        let mut open_stmt = db
            .prepare(
                "SELECT projectId, sessionId FROM coordinator_threads WHERE resolvedAt IS NULL",
            )
            .map_err(sql_error)?;
        let open: HashSet<(String, String)> = open_stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(sql_error)?
            .collect::<Result<_, _>>()
            .map_err(sql_error)?;
        let now = now_iso();
        let mut insert_text = db
            .prepare_cached(
                "INSERT OR IGNORE INTO coordinator_thread_rule_texts (hash, text) VALUES (?1, ?2)",
            )
            .map_err(sql_error)?;
        let mut insert_assign = db
            .prepare_cached(
                "INSERT OR IGNORE INTO coordinator_thread_rule_assignments \
                 (projectId, sessionId, textHash, updatedAt) VALUES (?1, ?2, ?3, ?4)",
            )
            .map_err(sql_error)?;
        for (key, value) in entries {
            let Some(rules) = value.as_str() else {
                continue;
            };
            let Some((project_id, session_id)) = key.split_once(':') else {
                continue;
            };
            if !open.contains(&(project_id.to_string(), session_id.to_string())) {
                continue;
            }
            let hash = rules_hash(rules);
            insert_text
                .execute(params![hash, rules])
                .map_err(sql_error)?;
            insert_assign
                .execute(params![project_id, session_id, hash, now])
                .map_err(sql_error)?;
        }
    }
    db.execute(
        "DELETE FROM metadata WHERE key = ?1",
        [LEGACY_THREAD_RULES_KEY],
    )
    .map_err(sql_error)?;
    Ok(())
}

fn read_thread_rules(
    db: &Connection,
    thread: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    migrate_legacy_metadata_if_present(db)?;
    db.prepare_cached(
        "SELECT t.text \
         FROM coordinator_thread_rule_assignments a \
         JOIN coordinator_thread_rule_texts t ON t.hash = a.textHash \
         WHERE a.projectId = ?1 AND a.sessionId = ?2",
    )
    .map_err(sql_error)?
    .query_row(params![thread.0, thread.1], |row| row.get::<_, String>(0))
    .optional()
    .map_err(sql_error)
}

fn write_thread_rules(
    db: &Connection,
    thread: &SessionKey,
    rules: &str,
) -> Result<(), DomainStateError> {
    migrate_legacy_metadata_if_present(db)?;
    let hash = rules_hash(rules);
    db.prepare_cached(
        "INSERT OR IGNORE INTO coordinator_thread_rule_texts (hash, text) VALUES (?1, ?2)",
    )
    .map_err(sql_error)?
    .execute(params![hash, rules])
    .map_err(sql_error)?;
    db.prepare_cached(
        "INSERT INTO coordinator_thread_rule_assignments (projectId, sessionId, textHash, updatedAt) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(projectId, sessionId) DO UPDATE SET \
           textHash = excluded.textHash, updatedAt = excluded.updatedAt",
    )
    .map_err(sql_error)?
    .execute(params![thread.0, thread.1, hash, now_iso()])
    .map_err(sql_error)?;
    Ok(())
}

/// Drops rule assignments for threads that are resolved or gone and removes unreferenced rule
/// text bodies. Called from the hourly coordinator hygiene sweep.
pub fn prune_thread_rules(db: &Connection) -> Result<usize, DomainStateError> {
    migrate_legacy_metadata_if_present(db)?;
    let removed_assignments = db
        .execute(
            "DELETE FROM coordinator_thread_rule_assignments \
             WHERE NOT EXISTS ( \
               SELECT 1 FROM coordinator_threads t \
               WHERE t.projectId = coordinator_thread_rule_assignments.projectId \
                 AND t.sessionId = coordinator_thread_rule_assignments.sessionId \
                 AND t.resolvedAt IS NULL \
             )",
            [],
        )
        .map_err(sql_error)?;
    let removed_texts = db
        .execute(
            "DELETE FROM coordinator_thread_rule_texts \
             WHERE NOT EXISTS ( \
               SELECT 1 FROM coordinator_thread_rule_assignments a \
               WHERE a.textHash = coordinator_thread_rule_texts.hash \
             )",
            [],
        )
        .map_err(sql_error)?;
    Ok(removed_assignments + removed_texts)
}

/// The rules thread `thread` works by now, from its coordinator's record.
fn current_rules(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    Ok(read_coordinator(db, &coordinator.0, &coordinator.1)?
        .map(|record| thread_rules_text(&record.goal, &record.instructions)))
}

/// Records the rules a just-linked thread starts with.
pub fn record_thread_rules(
    db: &Connection,
    thread: &SessionKey,
    coordinator: &SessionKey,
) -> Result<(), DomainStateError> {
    let Some(rules) = current_rules(db, coordinator)? else {
        return Ok(());
    };
    write_thread_rules(db, thread, &rules)
}

/// The lines of `new` that `old` did not have, and the lines `old` had that `new` dropped.
fn changed_lines(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
    let lines = |text: &str| -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && *line != "---")
            .map(str::to_string)
            .collect()
    };
    let (old, new) = (lines(old), lines(new));
    let old_set: HashSet<&String> = old.iter().collect();
    let new_set: HashSet<&String> = new.iter().collect();
    (
        new.iter()
            .filter(|line| !old_set.contains(line))
            .cloned()
            .collect(),
        old.iter()
            .filter(|line| !new_set.contains(line))
            .cloned()
            .collect(),
    )
}

/// The note the coordinator's next message to thread `thread` carries when its rules changed
/// since it last got them, and records the new ones; `None` when nothing changed. A thread linked
/// before the record existed gets today's rules recorded and no note.
pub fn thread_rules_note(
    db: &Connection,
    thread: &SessionKey,
    coordinator: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    let Some(rules) = current_rules(db, coordinator)? else {
        return Ok(None);
    };
    let before = read_thread_rules(db, thread)?;
    if before.as_deref() == Some(rules.as_str()) {
        return Ok(None);
    }
    write_thread_rules(db, thread, &rules)?;
    let Some(before) = before else {
        return Ok(None);
    };
    let (added, removed) = changed_lines(&before, &rules);
    if added.is_empty() && removed.is_empty() {
        return Ok(None);
    }
    let mut note = "Your rules changed since you got them (the user's standing instructions or Ghostex's rules for threads). Follow the new lines from now on:".to_string();
    for line in &added {
        note.push_str(&format!("\n{line}"));
    }
    if !removed.is_empty() {
        note.push_str("\nNo longer in effect:");
        for line in &removed {
            note.push_str(&format!("\n{line}"));
        }
    }
    Ok(Some(note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::records::{
        link_thread, set_thread_resolved, write_coordinator, CoordinatorRecord,
    };

    fn test_db() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        db
    }

    #[test]
    fn deduplicates_identical_rules_and_migrates_legacy_metadata_blob() {
        let db = test_db();
        let coord_key = ("P1".to_string(), "Gcoord".to_string());
        let now = now_iso();
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt) \
             VALUES ('P1', 'Gcoord', 'Ship SQLite optimizations', 'Keep everything rollback safe', '[]', ?1, ?1)",
            [&now],
        )
        .unwrap();
        let mut coord = CoordinatorRecord {
            project_id: "P1".to_string(),
            session_id: "Gcoord".to_string(),
            goal: "Ship SQLite optimizations".to_string(),
            instructions: "Keep everything rollback safe".to_string(),
            memory: Vec::new(),
            created_at: now.clone(),
            updated_at: now,
        };
        write_coordinator(&db, &coord).unwrap();
        for i in 1..=10 {
            let sid = format!("Gt{i}");
            link_thread(&db, "P1", &sid, "P1", "Gcoord", "work").unwrap();
        }

        // Seed legacy monolithic metadata blob for Gt1 (open) and Gdead (not open).
        let old_rules = thread_rules_text("Ship SQLite optimizations", "Old instruction");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)",
            params![
                LEGACY_THREAD_RULES_KEY,
                serde_json::json!({
                    "P1:Gt1": old_rules,
                    "P1:Gdead": old_rules,
                })
                .to_string(),
                now_iso()
            ],
        )
        .unwrap();

        // First read migrates legacy metadata, drops legacy row, and produces the diff note for Gt1.
        let note = thread_rules_note(&db, &("P1".to_string(), "Gt1".to_string()), &coord_key)
            .unwrap()
            .expect("Gt1 should receive changed-lines note");
        assert!(note.contains("Keep everything rollback safe"));
        assert!(note.contains("Old instruction"));

        let legacy_left: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM metadata WHERE key = ?1",
                [LEGACY_THREAD_RULES_KEY],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            legacy_left, 0,
            "legacy monolithic metadata row must be deleted"
        );

        // Record rules for all 10 threads sharing the same coordinator -> all 10 point to 1 hash,
        // and pruning drops the unreferenced legacy text leaving exactly 1 text row.
        for i in 1..=10 {
            let tkey = ("P1".to_string(), format!("Gt{i}"));
            record_thread_rules(&db, &tkey, &coord_key).unwrap();
        }
        let distinct_hashes: i64 = db
            .query_row(
                "SELECT COUNT(DISTINCT textHash) FROM coordinator_thread_rule_assignments",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let assign_rows: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM coordinator_thread_rule_assignments",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(distinct_hashes, 1, "all 10 threads must share 1 text hash");
        assert_eq!(assign_rows, 10);
        prune_thread_rules(&db).unwrap();
        let text_rows: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM coordinator_thread_rule_texts",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            text_rows, 1,
            "unreferenced legacy text pruned; 1 shared text remains"
        );

        // Unchanged rules return None; updated instructions return exact diff.
        assert!(
            thread_rules_note(&db, &("P1".to_string(), "Gt2".to_string()), &coord_key)
                .unwrap()
                .is_none()
        );
        coord.instructions = "Keep everything rollback safe\nRun full cloud tests".to_string();
        write_coordinator(&db, &coord).unwrap();
        let diff = thread_rules_note(&db, &("P1".to_string(), "Gt2".to_string()), &coord_key)
            .unwrap()
            .expect("Gt2 should receive new line");
        assert!(diff.contains("Run full cloud tests"));

        // Resolving all threads and pruning removes both assignments and unreferenced texts.
        for i in 1..=10 {
            set_thread_resolved(&db, "P1", &format!("Gt{i}"), true).unwrap();
        }
        let pruned = prune_thread_rules(&db).unwrap();
        assert!(pruned >= 11);
        let texts_after: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM coordinator_thread_rule_texts",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(texts_after, 0);
    }
}
