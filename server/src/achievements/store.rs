//! The counts in SQLite.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};

use super::catalog::{
    find, Achievement, Count, Past, ACHIEVEMENTS, FULL_SET_ID, GETTING_STARTED_FIRST_STEP_IDS,
    GETTING_STARTED_STEP_IDS,
};
use crate::paths::GxserverPaths;

/// The `achievement_state` key set once the past was taken in.
const PAST_TAKEN: &str = "pastTaken";
/// How the Getting started card was left.
pub(super) const CARD_FOLDED: &str = "card.folded";
pub(super) const CARD_REMOVED: &str = "card.removed";
pub(super) const CARD_SHOWN: &str = "card.shown";
const CARD_FIRST_STEPS_DONE: &str = "card.firstStepsDone";
const CARD_ALL_STEPS_DONE: &str = "card.allStepsDone";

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

/// How many of the 9 Getting started + Going further steps are earned (0..=9).
pub(crate) fn getting_started_steps_done(db: &Connection) -> usize {
    let standings = read(db).unwrap_or_default();
    getting_started_progress_from(&standings).0
}

/// `(steps_done, part)` for `getting_started.action` telemetry.
pub(super) fn getting_started_progress(db: &Connection) -> (usize, &'static str) {
    let standings = read(db).unwrap_or_default();
    getting_started_progress_from(&standings)
}

fn getting_started_progress_from(standings: &HashMap<String, Standing>) -> (usize, &'static str) {
    let is_earned = |id: &str| {
        standings
            .get(id)
            .is_some_and(|standing| standing.earned_at.is_some())
    };
    let steps_done = GETTING_STARTED_STEP_IDS
        .iter()
        .copied()
        .filter(|id| is_earned(id))
        .count();
    let part = if GETTING_STARTED_FIRST_STEP_IDS
        .iter()
        .copied()
        .all(is_earned)
    {
        "going_further"
    } else {
        "getting_started"
    };
    (steps_done, part)
}

fn main_earned_count(db: &Connection) -> usize {
    let standings = read(db).unwrap_or_default();
    ACHIEVEMENTS
        .iter()
        .filter(|entry| entry.is_main())
        .filter(|entry| {
            standings
                .get(entry.id)
                .is_some_and(|standing| standing.earned_at.is_some())
        })
        .count()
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
            crate::telemetry::achievement_earned(
                entry.id,
                entry.telemetry_tier(),
                entry.group.telemetry_name(),
                entry.is_getting_started_step(),
                earned_ids(db).len(),
                main_earned_count(db),
            );
            if entry.is_getting_started_step() {
                settle_getting_started_milestones(db)?;
            }
        }
    }
    Ok(())
}

/// Emit `getting_started.action` completion milestones once per install when the 6 first steps
/// or all 9 Getting started steps are completed (never when all steps came from the past).
fn settle_getting_started_milestones(db: &Connection) -> rusqlite::Result<()> {
    let standings = read(db)?;
    let is_earned = |id: &str| {
        standings
            .get(id)
            .is_some_and(|standing| standing.earned_at.is_some())
    };
    let any_new = |ids: &[&str]| {
        ids.iter().any(|id| {
            standings
                .get(*id)
                .is_some_and(|standing| standing.earned_at.is_some() && !standing.from_past)
        })
    };
    let (steps_done, part) = getting_started_progress_from(&standings);
    let total_earned = earned_ids(db).len();
    if GETTING_STARTED_FIRST_STEP_IDS
        .iter()
        .copied()
        .all(is_earned)
        && any_new(GETTING_STARTED_FIRST_STEP_IDS)
        && state(db, CARD_FIRST_STEPS_DONE)?.is_none()
    {
        set_state(db, CARD_FIRST_STEPS_DONE, "1")?;
        crate::telemetry::getting_started(
            "first_steps_completed",
            None,
            total_earned,
            steps_done,
            part,
        );
    }
    if GETTING_STARTED_STEP_IDS.iter().copied().all(is_earned)
        && any_new(GETTING_STARTED_STEP_IDS)
        && state(db, CARD_ALL_STEPS_DONE)?.is_none()
    {
        set_state(db, CARD_ALL_STEPS_DONE, "1")?;
        crate::telemetry::getting_started("completed", None, total_earned, steps_done, part);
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
    // If all 6 or all 9 steps were already done in the past, mark those milestones silently
    // so they are never falsely reported as newly completed later.
    let standings = read(db)?;
    let is_earned = |id: &str| {
        standings
            .get(id)
            .is_some_and(|standing| standing.earned_at.is_some())
    };
    if GETTING_STARTED_FIRST_STEP_IDS
        .iter()
        .copied()
        .all(is_earned)
    {
        set_state(db, CARD_FIRST_STEPS_DONE, "1")?;
    }
    if GETTING_STARTED_STEP_IDS.iter().copied().all(is_earned) {
        set_state(db, CARD_ALL_STEPS_DONE, "1")?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::achievements::catalog::{
        ACHIEVEMENTS, ACHIEVEMENT_ACTIONS, ACHIEVEMENT_GROUPS, ACHIEVEMENT_IDS, ACHIEVEMENT_TIERS,
        GETTING_STARTED_ACTIONS, GETTING_STARTED_FIRST_STEP_IDS, GETTING_STARTED_PARTS,
        GETTING_STARTED_STEP_IDS,
    };

    #[test]
    fn catalog_tables_stay_in_sync_and_sorted() {
        let mut ids: Vec<&str> = ACHIEVEMENTS.iter().map(|entry| entry.id).collect();
        ids.sort();
        assert_eq!(ids, ACHIEVEMENT_IDS);

        let mut past_ids: Vec<&str> = ACHIEVEMENTS
            .iter()
            .filter(|entry| entry.past.is_some())
            .map(|entry| entry.id)
            .collect();
        past_ids.sort();
        assert_eq!(past_ids, GETTING_STARTED_STEP_IDS);
        assert_eq!(GETTING_STARTED_FIRST_STEP_IDS.len(), 6);
        assert_eq!(GETTING_STARTED_STEP_IDS.len(), 9);

        for entry in ACHIEVEMENTS {
            assert!(ACHIEVEMENT_TIERS.contains(&entry.telemetry_tier()));
            assert!(ACHIEVEMENT_GROUPS.contains(&entry.group.telemetry_name()));
        }
        for table in [
            ACHIEVEMENT_IDS,
            ACHIEVEMENT_TIERS,
            ACHIEVEMENT_GROUPS,
            ACHIEVEMENT_ACTIONS,
            GETTING_STARTED_FIRST_STEP_IDS,
            GETTING_STARTED_STEP_IDS,
            GETTING_STARTED_PARTS,
            GETTING_STARTED_ACTIONS,
        ] {
            let mut sorted = table.to_vec();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted, table);
        }
    }

    #[test]
    fn getting_started_milestones_record_once_and_reject_client_spoofing() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).unwrap();
        let db = crate::storage::open_gxserver_database(&paths).unwrap();

        // Client endpoint must reject server-only milestone actions.
        let mut bad = serde_json::Map::new();
        bad.insert("card".into(), serde_json::json!("completed"));
        assert!(crate::achievements::handle_achievements_http(&paths, &bad).is_err());
        let mut bad_first = serde_json::Map::new();
        bad_first.insert("card".into(), serde_json::json!("first_steps_completed"));
        assert!(crate::achievements::handle_achievements_http(&paths, &bad_first).is_err());

        // Earn all 6 first steps -> marks CARD_FIRST_STEPS_DONE once.
        take_past(&db, &paths).unwrap();
        assert!(state(&db, CARD_FIRST_STEPS_DONE).unwrap().is_none());
        assert!(state(&db, CARD_ALL_STEPS_DONE).unwrap().is_none());
        for id in GETTING_STARTED_FIRST_STEP_IDS {
            let entry = find(id).unwrap();
            let before = standing(&db, id).unwrap();
            settle(&db, entry, entry.needed, before, false).unwrap();
        }
        assert_eq!(
            state(&db, CARD_FIRST_STEPS_DONE).unwrap().as_deref(),
            Some("1")
        );
        assert!(state(&db, CARD_ALL_STEPS_DONE).unwrap().is_none());
        assert_eq!(getting_started_progress(&db), (6, "going_further"));

        // Earn the remaining 3 steps -> marks CARD_ALL_STEPS_DONE once.
        for id in ["full-crew", "head-in-the-clouds", "mixed-crew"] {
            let entry = find(id).unwrap();
            let before = standing(&db, id).unwrap();
            settle(&db, entry, entry.needed, before, false).unwrap();
        }
        assert_eq!(
            state(&db, CARD_ALL_STEPS_DONE).unwrap().as_deref(),
            Some("1")
        );
        assert_eq!(getting_started_progress(&db), (9, "going_further"));
    }
}
