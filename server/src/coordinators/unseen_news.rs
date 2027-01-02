//! The quiet dot on a coordinator: Ghostex wrote into its chat that work is finished or answered,
//! and the user has not opened the chat since.
//!
//! CDXC:Coordinators 2027-01-02 DECISION:
//! User, picking "One place at a time" (Q4070): small news stands only in the chat and no longer in the Inbox, and "a dot on the coordinator will say there's something new". It is only that dot, on the coordinator's own row while nothing louder is there: no sound, no push, no row in Notifications and no count on a header, because the blue dot stays away while workers run (CDXC:Coordinators 2026-12-28 at `SessionView::counted_tile_status`). A step ("half done") lights nothing. Opening the chat or writing to it takes the dot away, on whichever computer it is opened (gx-core `updates_read.rs`). Since 2027-01-02 it is the regular blue dot, no longer a hollow ring, and the user calls these "Updates, not News" (CDXC:SessionStatus in apps/desktop/src/app/native_sidebar/status_tooltips.rs).

use rusqlite::{params, Connection};
use serde_json::Value;

use super::SessionKey;

/// The session's runtime setting: when the oldest news the user has not seen was written.
const UNSEEN_NEWS_KEY: &str = "unseenNewsAt";

/// When the news the user has not seen was written, as the sidebar's row carries it.
pub(crate) fn unseen_news_at(session: &Value) -> Option<String> {
    session
        .pointer("/runtimeSettings")?
        .get(UNSEEN_NEWS_KEY)?
        .as_str()
        .map(str::to_string)
}

/// News of `key`'s chat was written.
pub(super) fn note(db: &Connection, key: &SessionKey) {
    let _ = db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), ?3, ?4) WHERE projectId = ?1 AND sessionId = ?2 AND json_extract(COALESCE(runtimeSettingsJson, '{}'), ?3) IS NULL",
        params![key.0, key.1, path(), crate::domain::now_iso()],
    );
}

/// The user has the chat in front of them or writes to it. Says whether a dot went away.
pub(crate) fn seen(db: &Connection, project_id: &str, session_id: &str) -> bool {
    // Read first: this runs at every report of what is on screen, and a write takes the lock.
    let waits = db
        .prepare_cached("SELECT json_extract(COALESCE(runtimeSettingsJson, '{}'), ?3) IS NOT NULL FROM sessions WHERE projectId = ?1 AND sessionId = ?2")
        .and_then(|mut row| row.query_row(params![project_id, session_id, path()], |row| row.get(0)))
        .unwrap_or(false);
    waits
        && db
            .execute(
                "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, ?3) WHERE projectId = ?1 AND sessionId = ?2",
                params![project_id, session_id, path()],
            )
            .is_ok_and(|rows| rows > 0)
}

fn path() -> String {
    format!("$.{UNSEEN_NEWS_KEY}")
}
