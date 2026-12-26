//! Which open asks of a coordinator's work items wait on the user, and how many: what the pink dot
//! counts.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rusqlite::Connection;

use super::{kept::KeptItems, work::WorkAsk, SessionKey};
use crate::storage::kept_rows::kept;

/// The asks of work item `item` that wait on the user: open, not snoozed and not marked as read in
/// the Inbox (`read`, the session's `readPings`), the ones its pink number counts.
fn waiting_asks<'a>(
    item: i64,
    asks: &'a [WorkAsk],
    read: &'a [String],
    now: DateTime<Utc>,
) -> impl Iterator<Item = &'a WorkAsk> + 'a {
    asks.iter().filter(move |ask| {
        ask.is_open()
            && !ask.is_snoozed(now)
            && !read.contains(&format!("work-ask:W{item}:{}", ask.tag))
    })
}

/// How many asks of a coordinator's work items wait on the user now, dropped work left out. A
/// snoozed one waits again once `snoozed_until` has passed, unless it was marked as read.
///
/// CDXC:Coordinators 2026-12-23 WHY: Finished work counts too: its open cards stay in the Inbox, so a dot that left them out said nothing waits while something did.
pub fn open_unsnoozed_ask_count(db: &Connection, key: &SessionKey) -> usize {
    if super::v2_rollout::is_v1_silenced(db, key) {
        return 0;
    }
    let mut read = None;
    if let Some(items) = super::work::kept_work_items(db, key) {
        return items
            .iter()
            .filter(|item| item.dropped_at.is_none())
            .map(|item| waiting_in(db, key, item.number, &item.asks, &mut read))
            .sum();
    }
    let Ok(mut statement) = db.prepare_cached(
        "SELECT itemNumber, asksJson FROM coordinator_work_items \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
         AND droppedAt IS NULL AND asksJson != '[]'",
    ) else {
        return 0;
    };
    let Ok(rows) = statement.query_map([&key.0, &key.1], |row| Ok((row.get(0)?, row.get(1)?)))
    else {
        return 0;
    };
    rows.flatten()
        .map(|(item, asks): (i64, String)| waiting_in(db, key, item, &parse(&asks), &mut read))
        .sum()
}

/// [`open_unsnoozed_ask_count`] for every coordinator, in one query (for snapshots).
/// A database without the table (minimal test fixture) reads as empty.
pub fn open_unsnoozed_ask_counts(db: &Connection) -> HashMap<SessionKey, usize> {
    let mut counts: HashMap<SessionKey, usize> = HashMap::new();
    if let Some(kept) = kept::<KeptItems>(db) {
        for (key, items) in &kept.by_coordinator {
            let mut read = None;
            let waiting = items
                .iter()
                .filter(|item| item.dropped_at.is_none())
                .map(|item| waiting_in(db, key, item.number, &item.asks, &mut read))
                .sum();
            if waiting > 0 && !super::v2_rollout::is_v1_silenced(db, key) {
                counts.insert(key.clone(), waiting);
            }
        }
        return counts;
    }
    let Ok(mut statement) = db.prepare_cached(
        "SELECT coordinatorProjectId, coordinatorSessionId, itemNumber, asksJson \
         FROM coordinator_work_items \
         WHERE droppedAt IS NULL AND asksJson != '[]'",
    ) else {
        return counts;
    };
    let Ok(rows) = statement.query_map([], |row| {
        Ok(((row.get(0)?, row.get(1)?), row.get(2)?, row.get(3)?))
    }) else {
        return counts;
    };
    let mut read: HashMap<SessionKey, Option<Vec<String>>> = HashMap::new();
    for (key, item, asks) in rows.flatten() {
        let (key, item, asks): (SessionKey, i64, String) = (key, item, asks);
        let read = read.entry(key.clone()).or_default();
        let waiting = waiting_in(db, &key, item, &parse(&asks), read);
        if waiting > 0 {
            if super::v2_rollout::is_v1_silenced(db, &key) {
                continue;
            }
            *counts.entry(key).or_default() += waiting;
        }
    }
    counts
}

/// The cards [`open_unsnoozed_ask_count`] counts, oldest work first, each with its item's ref.
pub(crate) fn waiting_cards(db: &Connection, key: &SessionKey) -> Vec<(String, WorkAsk)> {
    let read = crate::session_chat_open_questions::read_read_ping_keys(db, &key.0, &key.1);
    let mut cards = Vec::new();
    for item in super::list_work_items(db, key).unwrap_or_default() {
        if item.dropped_at.is_none() {
            let waiting = waiting_asks(item.number, &item.asks, &read, Utc::now());
            cards.extend(waiting.map(|ask| (item.reference(), ask.clone())));
        }
    }
    cards
}

/// Whether a card, a Needs you to-do or something only the user may allow (owner_asks/) of `session`
/// (its stored row) waits on the user now. Those of
/// a silenced v1 coordinator never do: its dot shows none, so they must not keep it awake.
pub(crate) fn inbox_waits_on_user(
    db: &Connection,
    key: &SessionKey,
    session: &serde_json::Value,
) -> bool {
    !super::v2_rollout::is_v1_silenced(db, key)
        && (crate::session_needs_you::open_count(session) > 0
            || open_unsnoozed_ask_count(db, key) > 0
            || crate::owner_asks::count_in(key) > 0)
}

fn parse(asks: &str) -> Vec<WorkAsk> {
    serde_json::from_str(asks).unwrap_or_default()
}

/// How many of the `asks` of `item` wait; `read` holds the coordinator's read asks once an
/// open one needed them.
fn waiting_in(
    db: &Connection,
    key: &SessionKey,
    item: i64,
    asks: &[WorkAsk],
    read: &mut Option<Vec<String>>,
) -> usize {
    if !asks.iter().any(WorkAsk::is_open) {
        return 0;
    }
    let read = read.get_or_insert_with(|| {
        crate::session_chat_open_questions::read_read_ping_keys(db, &key.0, &key.1)
    });
    waiting_asks(item, asks, read, Utc::now()).count()
}
