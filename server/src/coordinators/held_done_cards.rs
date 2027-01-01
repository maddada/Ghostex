//! Finished cards the completion gate holds back while the rest of their task is open
//! (completion_gate.rs), remembered until nothing holds them any more.
//!
//! CDXC:Coordinators 2026-12-24 WHY:
//! GitHub #2130: a held card was only ever shown as part of the card the last piece posts. When that piece was dropped, moved to Later, closed from the board or closed with `--no-status`, no card came and the finished piece's report never reached the Inbox. The hold now lives in SQLite metadata, and every change to the coordinator's work items asks the gate again (server/coordinator_held_cards.rs).

use std::collections::HashSet;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::completion_gate::{assess_item_done_gate, is_finished_item, CompletionGateOutcome};
use super::records::{now_iso, sql_error, SessionKey};
use super::work::{item_number_of, WorkItem};
use crate::domain::DomainStateError;

/// What a held Finished card needs besides its work item.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HeldDoneCard {
    /// The finished item's number.
    pub item: i64,
    pub headline: String,
    pub note: String,
    /// The thread that did the work, by name.
    pub thread: String,
}

/// A held card nothing holds any more: post it as `gate` says.
pub struct ReleasedDoneCard {
    pub card: HeldDoneCard,
    pub item: WorkItem,
    pub gate: CompletionGateOutcome,
}

fn metadata_key(key: &SessionKey) -> String {
    format!("heldDoneCards:{}:{}", key.0, key.1)
}

fn read(db: &Connection, key: &SessionKey) -> Vec<HeldDoneCard> {
    super::playbook::read_metadata(db, &metadata_key(key))
        .ok()
        .and_then(|value| serde_json::from_value(value.get("cards")?.clone()).ok())
        .unwrap_or_default()
}

fn write(db: &Connection, key: &SessionKey, cards: &[HeldDoneCard]) {
    if cards.is_empty() {
        let _ = db.execute("DELETE FROM metadata WHERE key = ?1", [metadata_key(key)]);
    } else {
        let _ = super::playbook::write_metadata(db, &metadata_key(key), &json!({ "cards": cards }));
    }
}

/// The item numbers a consolidated card speaks for.
fn covered_numbers(gate: &CompletionGateOutcome) -> HashSet<i64> {
    match gate {
        CompletionGateOutcome::PostConsolidated { pieces, .. } => pieces
            .iter()
            .filter_map(|piece| item_number_of(&piece.reference))
            .collect(),
        _ => HashSet::new(),
    }
}

pub fn hold_done_card(db: &Connection, key: &SessionKey, card: HeldDoneCard) {
    let mut cards = read(db, key);
    cards.retain(|held| held.item != card.item);
    cards.push(card);
    write(db, key, &cards);
}

/// Moves held Finished cards from `from` to `to` inside the caller's write transaction,
/// replacing any stale row at `to` and removing `from`'s row.
pub fn carry_held_done_cards(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    let from_key = metadata_key(from);
    let to_key = metadata_key(to);
    db.execute("DELETE FROM metadata WHERE key = ?1", [&to_key])
        .map_err(sql_error)?;
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) \
         SELECT ?2, value, ?3 FROM metadata WHERE key = ?1",
        rusqlite::params![&from_key, &to_key, now_iso()],
    )
    .map_err(sql_error)?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [&from_key])
        .map_err(sql_error)?;
    Ok(())
}

/// Item `number` just finished with a card (or a page) of its own that also speaks for the pieces
/// `gate` rolls up, so none of them is held any more.
pub fn settle_held_done_cards(
    db: &Connection,
    key: &SessionKey,
    number: i64,
    gate: &CompletionGateOutcome,
) {
    let cards = read(db, key);
    if cards.is_empty() {
        return;
    }
    let covered = covered_numbers(gate);
    let left: Vec<HeldDoneCard> = cards
        .iter()
        .filter(|held| held.item != number && !covered.contains(&held.item))
        .cloned()
        .collect();
    if left.len() != cards.len() {
        write(db, key, &left);
    }
}

/// Takes out the held cards nothing holds any more, the last finished first, one per task. A held
/// item that was dropped or reopened since has nothing to show and is forgotten.
pub fn take_released_done_cards(db: &Connection, key: &SessionKey) -> Vec<ReleasedDoneCard> {
    let cards = read(db, key);
    if cards.is_empty() {
        return Vec::new();
    }
    let Ok(items) = super::work::list_work_items(db, key) else {
        return Vec::new();
    };
    let mut waiting: Vec<(HeldDoneCard, &WorkItem)> = cards
        .iter()
        .filter_map(|card| {
            let item = items.iter().find(|item| item.number == card.item)?;
            is_finished_item(item).then(|| (card.clone(), item))
        })
        .collect();
    waiting.sort_by(|left, right| right.1.finished_at.cmp(&left.1.finished_at));
    let mut covered: HashSet<i64> = HashSet::new();
    let mut left: Vec<HeldDoneCard> = Vec::new();
    let mut released = Vec::new();
    for (card, item) in waiting {
        if covered.contains(&card.item) {
            continue;
        }
        let gate = assess_item_done_gate(&items, card.item, false);
        if matches!(gate, CompletionGateOutcome::HoldMidstep { .. }) {
            left.push(card);
            continue;
        }
        covered.extend(covered_numbers(&gate));
        released.push(ReleasedDoneCard {
            card,
            item: item.clone(),
            gate,
        });
    }
    if left.len() != cards.len() {
        write(db, key, &left);
    }
    released
}
