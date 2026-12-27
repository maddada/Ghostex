//! The small notice about a newly earned badge, one at a time and minutes apart.
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User: "let's please also stagger when a achievement was done dont show spam a bunch in the
//! sidebar we show them with few mins between better". The extras are first shown when the full
//! set is there ("extras get shown when he finishes all main ones"), so one earned before that is
//! not announced: the page shows it with the others. A badge from the past, or one another of the
//! user's computers earned, is never announced either.

use std::collections::HashMap;

use rusqlite::{params, Connection};

use super::catalog::{Achievement, ACHIEVEMENTS, FULL_SET_ID};
use super::store::{self, Standing};

/// The `achievement_state` key with the time (ms) of the last notice.
const LAST_NOTICE: &str = "notice.last";
const GAP_MS: i64 = 5 * 60 * 1000;

fn waits(entry: &Achievement, standings: &HashMap<String, Standing>) -> bool {
    standings.get(entry.id).is_some_and(|standing| {
        standing.earned_at.is_some() && !standing.from_past && !standing.noticed
    })
}

/// The next badge to tell about: the ones of the full set in the order they were earned, then the
/// full set itself, then the extras.
fn next(standings: &HashMap<String, Standing>) -> Option<&'static Achievement> {
    let first_of = |main: bool| {
        ACHIEVEMENTS
            .iter()
            .filter(|entry| entry.id != FULL_SET_ID && entry.is_main() == main)
            .filter(|entry| waits(entry, standings))
            .min_by_key(|entry| standings[entry.id].earned_at.clone())
    };
    let full = ACHIEVEMENTS.iter().find(|entry| entry.id == FULL_SET_ID)?;
    let full_told = standings
        .get(FULL_SET_ID)
        .is_some_and(|standing| standing.earned_at.is_some())
        && !waits(full, standings);
    first_of(true)
        .or_else(|| waits(full, standings).then_some(full))
        .or_else(|| full_told.then(|| first_of(false)).flatten())
}

/// Whether anything is left to tell now or after the gap.
pub(super) fn any_waiting(standings: &HashMap<String, Standing>) -> bool {
    next(standings).is_some()
}

/// The badge the asking app is to tell about now, given out once.
pub(super) fn take(
    db: &Connection,
    standings: &HashMap<String, Standing>,
) -> rusqlite::Result<Option<&'static str>> {
    let now = chrono::Utc::now().timestamp_millis();
    let last = store::state(db, LAST_NOTICE)?
        .and_then(|text| text.parse::<i64>().ok())
        .unwrap_or(0);
    // A clock set back does not hold them up for longer than the gap.
    if (0..GAP_MS).contains(&(now - last)) {
        return Ok(None);
    }
    let Some(entry) = next(standings) else {
        return Ok(None);
    };
    let at = crate::coordinators::now_iso();
    let taken = db.execute(
        "UPDATE achievements SET noticeAt = ?2 WHERE id = ?1 AND noticeAt IS NULL",
        params![entry.id, at],
    )?;
    if taken == 0 {
        return Ok(None);
    }
    if entry.id == FULL_SET_ID {
        for extra in ACHIEVEMENTS.iter().filter(|extra| !extra.is_main()) {
            db.execute(
                "UPDATE achievements SET noticeAt = ?2 \
                 WHERE id = ?1 AND noticeAt IS NULL AND earnedAt IS NOT NULL",
                params![extra.id, at],
            )?;
        }
    }
    store::set_state(db, LAST_NOTICE, &now.to_string())?;
    Ok(Some(entry.id))
}
