//! The rules a thread works by (its brief's fixed part: the goal, the user's standing instructions
//! and Ghostex's thread rules), recorded when it is linked, so the coordinator's next message to a
//! running thread carries only the lines that changed since.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User (Q400 "Tell threads"): running threads learn when their rules change: the coordinator's next message to the thread carries only the changed lines, the same way it carries the title reminder. Before, standing instructions reached only threads started after the change.
//! SEE-ALSO: server/src/coordinators/rename.rs (`read_thread_title_reminder`, which adds it), server/src/coordinators/brief.rs (`thread_brief`).

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};

use super::brief::{thread_brief_with_custom, BriefContext, WorkerBriefCustom};
use super::records::{now_iso, read_coordinator, sql_error, SessionKey};
use crate::domain::DomainStateError;

/// `{ "<projectId>:<sessionId>": "<rules text>" }`: what each running thread was last given.
const THREAD_RULES_KEY: &str = "coordinatorThreadRules";

/// The rules part of a thread's brief for a coordinator with this goal and these instructions.
pub fn thread_rules_text(goal: &str, instructions: &str, owns_ticket: bool) -> String {
    thread_brief_with_custom(
        &BriefContext {
            goal,
            instructions,
            worktree: false,
        },
        &WorkerBriefCustom {
            custom_mode: false,
            worker_rules: "",
            work_items: true,
            inbox_and_pages: true,
            owns_ticket,
        },
        "",
    )
    .trim()
    .to_string()
}

fn read_all(db: &Connection) -> Result<Value, DomainStateError> {
    Ok(db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [THREAD_RULES_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({})))
}

/// Writes the records, keeping only threads that are still open.
fn write_all(db: &Connection, mut records: Value) -> Result<(), DomainStateError> {
    let mut statement = db
        .prepare("SELECT projectId, sessionId FROM coordinator_threads WHERE resolvedAt IS NULL")
        .map_err(sql_error)?;
    let open: HashSet<String> = statement
        .query_map([], |row| {
            Ok(format!(
                "{}:{}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .map_err(sql_error)?
        .collect::<Result<_, _>>()
        .map_err(sql_error)?;
    if let Some(map) = records.as_object_mut() {
        map.retain(|key, _| open.contains(key));
    }
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![THREAD_RULES_KEY, records.to_string(), now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// The rules thread `thread` works by now, from its coordinator's record.
fn current_rules(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    let owns_ticket = super::v2_rollout::is_coordinator_v2(db, coordinator);
    Ok(read_coordinator(db, &coordinator.0, &coordinator.1)?
        .map(|record| thread_rules_text(&record.goal, &record.instructions, owns_ticket)))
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
    let mut records = read_all(db)?;
    records[format!("{}:{}", thread.0, thread.1).as_str()] = json!(rules);
    write_all(db, records)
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
    let key = format!("{}:{}", thread.0, thread.1);
    let mut records = read_all(db)?;
    let before = records
        .get(&key)
        .and_then(Value::as_str)
        .map(str::to_string);
    if before.as_deref() == Some(rules.as_str()) {
        return Ok(None);
    }
    records[key.as_str()] = json!(rules);
    write_all(db, records)?;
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
