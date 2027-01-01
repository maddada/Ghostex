//! Inbox hold: while the pointer (on the phone, a finger) is on the Inbox's list, its rows keep
//! the places they had when it arrived. A row that arrives meanwhile waits behind a "N new" pill
//! drawn over the list, so it never moves a row under the pointer; a click on the pill shows the
//! rows it holds. A row that goes (answered, dismissed, snoozed) goes at once, and a row that stays
//! still shows its newest words. The renderers keep the keys they hold (they alone know where the
//! pointer is) and ask this for the rows to draw.
//!
//! CDXC:Coordinators 2026-12-09 DECISION:
//! Issue #1479 ("Inbox items move while you click, so you click the wrong one"), work item W146:
//! "while the pointer is over the Inbox list, hold reorders. New items wait behind a '2 new' pill
//! that never shifts the list; clicking the pill shows them. Desktop, web and phone (on the phone:
//! hold while a finger is on the list)". It holds the pings and the Statuses rows.
//!
//! CDXC:Coordinators 2026-12-09 SEE-ALSO: apps/desktop/src/app/native_chat/inbox_hold.rs (desktop
//! and web) and apps/mobile/app/src/chat/native/cards/inboxHold.ts (the phone, the same rule in
//! TypeScript, since its core answers over a bridge and a touch needs the answer at once).

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// A row's key, "" for a row without one (never held back).
fn key(row: &Value) -> &str {
    row["key"].as_str().unwrap_or_default()
}

/// The keys of `rows`, in order: what a renderer holds when the pointer arrives, and again when
/// the pill is clicked.
pub fn held_keys<'a>(rows: impl IntoIterator<Item = &'a Value>) -> Vec<String> {
    rows.into_iter()
        .map(key)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .collect()
}

/// The rows to draw while `held` is held, by their places in `live`: the live rows it knows, in its
/// order (so a row that moved up or down keeps its place), and how many live rows it does not know
/// yet (the pill's count). A row without a key always shows, after the held ones.
pub fn held_places<'a>(
    held: &[String],
    live: impl IntoIterator<Item = &'a Value>,
) -> (Vec<usize>, usize) {
    let known: HashSet<&str> = held.iter().map(String::as_str).collect();
    let mut place_of: HashMap<&str, usize> = HashMap::new();
    let mut unnamed = Vec::new();
    let mut waiting = 0;
    for (place, row) in live.into_iter().enumerate() {
        match key(row) {
            "" => unnamed.push(place),
            key if known.contains(key) => {
                place_of.entry(key).or_insert(place);
            }
            _ => waiting += 1,
        }
    }
    let mut shown: Vec<usize> = (held.iter())
        .filter_map(|held| place_of.get(held.as_str()).copied())
        .collect();
    shown.extend(unnamed);
    (shown, waiting)
}

/// A Statuses section's bulk presses (Queue all, Dismiss all, Clear all, Mark all seen) reach only the
/// rows it draws (`drawn`): one that waits behind the pill stays.
pub fn only_drawn<'a>(section: &mut Value, drawn: impl IntoIterator<Item = &'a Value>) {
    let (mut statuses, mut pages) = (HashSet::new(), HashSet::new());
    for row in drawn {
        statuses.extend(row["statusId"].as_str());
        pages.extend(row["pageId"].as_str());
    }
    for (ids, drawn) in [("statusIds", statuses), ("pageIds", pages)] {
        for all in ["queueAll", "markAllRead"] {
            let named = (section.get_mut(all))
                .and_then(|all| all.get_mut("command")?.get_mut(ids)?.as_array_mut());
            if let Some(named) = named {
                named.retain(|id| id.as_str().is_some_and(|id| drawn.contains(id)));
            }
        }
    }
}

/// The pill's words: "1 new", "2 new".
pub fn new_label(waiting: usize) -> String {
    format!("{waiting} new")
}
