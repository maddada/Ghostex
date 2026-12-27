//! The counts in SQLite.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};

use super::catalog::{find, Achievement, Count, Past, ACHIEVEMENTS, FULL_SET_ID};
use crate::paths::GxserverPaths;

/// The `achievement_state` key set once the past was taken in.
const PAST_TAKEN: &str = "pastTaken";
/// How the Getting started card was left.
pub(super) const CARD_FOLDED: &str = "card.folded";
pub(super) const CARD_REMOVED: &str = "card.removed";
pub(super) const CARD_SHOWN: &str = "card.shown";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Standing {
    pub(super) progress: u32,
    pub(super) earned_at: Option<String>,
    pub(super) from_past: bool,
    /// An app told about it already.
    pub(super) noticed: bool,
}

/// One count at a time, so an achievement is earned once.
static COUNTING: Mutex<()> = Mutex::new(());
/// Ids known to be earned, so [`super::note`] stops opening the database for them.
static EARNED: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn settled(id: &str) -> bool {
    lock(&EARNED).contains(id)
}

/// The earned ids, for the daily summary (telemetry/heartbeat.rs).
pub(crate) fn earned_ids(db: &Connection) -> Vec<&'static str> {
    let standings = read(db).unwrap_or_default();
    super::ACHIEVEMENT_IDS
        .iter()
        .copied()
        .filter(|id| {
            standings
                .get(*id)
                .is_some_and(|standing| standing.earned_at.is_some())
        })
        .collect()
}

/// Counts one more `id`.
pub(super) fn note(
    db: &Connection,
    paths: &GxserverPaths,
    id: &'static str,
) -> rusqlite::Result<()> {
    let Some(entry) = find(id) else {
        return Ok(());
    };
    // What this happened to may already be on disk: the past goes in before it, so somebody who
    // did it long ago is not told they just did.
    exclusively(db, paths, |db| {
        let before = standing(db, id)?;
        settle(db, entry, before.progress.saturating_add(1), before, false)?;
        settle_full_set(db)
    })
}

/// Runs `change` as the only count at that moment, after the past was taken in.
pub(super) fn exclusively<R>(
    db: &Connection,
    paths: &GxserverPaths,
    change: impl FnOnce(&Connection) -> rusqlite::Result<R>,
) -> rusqlite::Result<R> {
    let _counting = lock(&COUNTING);
    take_past(db, paths)?;
    change(db)
}

/// Counts the badges of the full set, and earns the one for having them all.
pub(super) fn settle_full_set(db: &Connection) -> rusqlite::Result<()> {
    let standings = read(db)?;
    let earned = ACHIEVEMENTS
        .iter()
        .filter(|entry| entry.is_main())
        .filter(|entry| {
            standings
                .get(entry.id)
                .is_some_and(|standing| standing.earned_at.is_some())
        })
        .count() as u32;
    let Some(entry) = find(FULL_SET_ID) else {
        return Ok(());
    };
    let before = standings.get(FULL_SET_ID).cloned().unwrap_or_default();
    settle(db, entry, earned, before, false)
}

/// Counts again what the tables remember, and gives where everything stands.
pub(super) fn count(
    db: &Connection,
    paths: &GxserverPaths,
) -> rusqlite::Result<HashMap<String, Standing>> {
    exclusively(db, paths, |db| {
        let standings = read(db)?;
        for entry in ACHIEVEMENTS {
            let before = standings.get(entry.id).cloned().unwrap_or_default();
            if before.earned_at.is_some() {
                lock(&EARNED).insert(entry.id);
                continue;
            }
            if let Count::Sql(query) = entry.count {
                settle(db, entry, counted(db, query)?, before, false)?;
            }
        }
        settle_full_set(db)?;
        read(db)
    })
}

pub(super) fn read(db: &Connection) -> rusqlite::Result<HashMap<String, Standing>> {
    db.prepare_cached(
        "SELECT id, progress, earnedAt, fromPast, noticeAt IS NOT NULL FROM achievements",
    )?
    .query_map([], |row| {
        Ok((
            row.get(0)?,
            Standing {
                progress: row.get(1)?,
                earned_at: row.get(2)?,
                from_past: row.get(3)?,
                noticed: row.get(4)?,
            },
        ))
    })?
    .collect()
}

fn standing(db: &Connection, id: &str) -> rusqlite::Result<Standing> {
    Ok(read(db)?.remove(id).unwrap_or_default())
}

fn counted(db: &Connection, query: &str) -> rusqlite::Result<u32> {
    if !query.contains("?1") {
        return db.query_row(query, [], |row| row.get(0));
    }
    let known: Vec<&str> = crate::telemetry::taxonomy::KNOWN_AGENT_IDS
        .iter()
        .copied()
        .filter(|id| *id != crate::telemetry::taxonomy::CUSTOM_AGENT_ID)
        .collect();
    db.query_row(query, [serde_json::json!(known).to_string()], |row| {
        row.get(0)
    })
}

/// Writes `progress`, and earns the achievement once it is enough. Progress never goes down: a
/// coordinator that was closed was still started.
fn settle(
    db: &Connection,
    entry: &'static Achievement,
    progress: u32,
    before: Standing,
    from_past: bool,
) -> rusqlite::Result<()> {
    if before.earned_at.is_some() || progress <= before.progress {
        return Ok(());
    }
    let earned = progress >= entry.needed;
    db.execute(
        "INSERT INTO achievements (id, progress, earnedAt, fromPast) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(id) DO UPDATE SET progress = excluded.progress, \
           earnedAt = excluded.earnedAt, fromPast = excluded.fromPast",
        params![
            entry.id,
            progress,
            earned.then(crate::coordinators::now_iso),
            from_past && earned
        ],
    )?;
    if earned {
        lock(&EARNED).insert(entry.id);
        if !from_past {
            crate::telemetry::achievement_earned(entry.id, earned_ids(db).len());
        }
    }
    Ok(())
}

/// The first count of all: what was done before counts, and is marked as from the past. On a new
/// install there is nothing yet, so everything after it is newly earned.
fn take_past(db: &Connection, paths: &GxserverPaths) -> rusqlite::Result<()> {
    if state(db, PAST_TAKEN)?.is_some() {
        return Ok(());
    }
    let past = super::past::PastCounts::read(db, &paths.root_dir);
    for entry in ACHIEVEMENTS {
        let done = match (entry.past, &entry.count) {
            (None, _) => continue,
            (Some(Past::Counted), Count::Sql(query)) => counted(db, query)?,
            (Some(kind), _) => past.of(kind),
        };
        settle(db, entry, done, standing(db, entry.id)?, true)?;
    }
    set_state(db, PAST_TAKEN, &crate::coordinators::now_iso())
}

pub(super) fn state(db: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT value FROM achievement_state WHERE key = ?1",
        [key],
        |row| row.get(0),
    )
    .optional()
}

pub(super) fn set_state(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO achievement_state (key, value) VALUES (?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}
