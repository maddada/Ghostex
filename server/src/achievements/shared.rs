//! Badges earned on another of the user's computers count here too.
//!
//! CDXC:Achievements 2026-12-27 WHY:
//! Settings sync carries one entry per earned badge (`always/achievement/<id>`), always `true`: two
//! computers that earned the same badge at different times then say the same thing, and no change
//! made apart is noted in Settings > Sync. A computer that hears of one writes down when it did.
//! Nothing ever takes a badge away, so a deleted entry changes nothing. Only computers that sync
//! with each other share them, over the same private link as the rest; how far a count has come
//! stays each computer's own.
//! SEE-ALSO: server/src/settings_sync/categories.rs (`ALWAYS_CATEGORY`).

use std::collections::BTreeMap;

use rusqlite::{params, Connection};
use serde_json::Value;

use super::catalog::find;
use super::store;
use crate::paths::GxserverPaths;

pub(crate) const SYNC_PREFIX: &str = "always/achievement/";

/// The badges this computer has, by synced key. Empty until its first count, so an old one is not
/// taken for new elsewhere.
pub(crate) fn synced_values(db: &Connection) -> BTreeMap<String, Value> {
    store::earned_ids(db)
        .into_iter()
        // Every computer works out the full set for itself.
        .filter(|id| *id != super::catalog::FULL_SET_ID)
        .map(|id| (format!("{SYNC_PREFIX}{id}"), Value::Bool(true)))
        .collect()
}

/// Takes over a badge another computer has. One this Ghostex does not know is left alone.
pub(crate) fn write_synced(
    db: &Connection,
    paths: &GxserverPaths,
    key: &str,
    value: Option<&Value>,
) -> rusqlite::Result<()> {
    let known = key.strip_prefix(SYNC_PREFIX).and_then(find);
    let (Some(entry), Some(Value::Bool(true))) = (known, value) else {
        return Ok(());
    };
    store::exclusively(db, paths, |db| {
        db.execute(
            "INSERT INTO achievements (id, progress, earnedAt, fromPast, noticeAt) \
             VALUES (?1, ?2, ?3, 0, ?3) \
             ON CONFLICT(id) DO UPDATE SET progress = MAX(progress, excluded.progress), \
               earnedAt = excluded.earnedAt, noticeAt = excluded.noticeAt \
             WHERE earnedAt IS NULL",
            params![entry.id, entry.needed, crate::coordinators::now_iso()],
        )?;
        store::settle_full_set(db)
    })
}
