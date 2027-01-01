//! What finished workers left open, and work whose question is over (question_waits.rs), kept for
//! their coordinator until it has read them.
//!
//! CDXC:Coordinators 2026-12-25 DECISION:
//! User, of Inbox cards made from the last message of a worker that had closed ("not sure why i got
//! this card. and it's not easy to understand", "again another card that starts weird.. i dont get
//! this issue"): closing a thread never turns a line of its final message into a card. The lines go
//! to its coordinator, who drops what is settled and asks what is still open in plain words, with
//! choices. This supersedes Q2600 (2026-12-24, what a worker still needs "goes to the Inbox first").
//!
//! CDXC:Coordinators 2026-12-25 WHY:
//! Not lines of the digest (digest.rs): that one opens with "no action needed", cuts a line at 420
//! characters and drops its oldest at 40 lines, and these are questions nobody else holds once the
//! worker is closed. When this list is full the worker stays open instead. The note rides with the
//! coordinator's next message; one that gets none for an hour is woken once for all of them.
//! SEE-ALSO: server/src/server/finished_worker_runtime.rs (who files and who wakes),
//! server/src/session_chat_queue_runtime/send.rs (`CoordinatorNotes`).

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::card_words::repeats_title;
use super::open_points::OpenPoint;
use super::playbook::in_write_transaction;
use super::records::{now_iso, sql_error, SessionKey};
use super::work::{finish_if_only_asking, list_work_items, write_work_item, WorkAsk};
use crate::domain::DomainStateError;

const KEY_PREFIX: &str = "coordinatorLeftOverPoints:";
const MAX_KEPT: usize = 60;
/// How many one message carries; the others follow with the next.
const MAX_TOLD: usize = 12;
const POINT_MAX_CHARS: usize = 900;
/// How long the points wait for a message to ride with before the coordinator is woken.
const WAKE_AFTER_MS: i64 = 60 * 60_000;
/// How 14.2.0 ended the explanation of a card it made from a closed worker's last message.
const OLD_CARD_MARK: &str = "\", which finished and was closed. Your answer ";

/// The message that wakes a coordinator nobody writes to; the points are in the note under it.
pub const LEFT_OVER_WAKE: &str = "Ghostex active pipeline check: points are open that nobody has asked the user about. They are listed in the note with this message.";

/// One open point of a closed worker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LeftOverPoint {
    /// The worker's title, "" for a point of Ghostex's own.
    pub worker: String,
    /// The worker's own words, or Ghostex's.
    pub text: String,
    /// The worker meant it for its coordinator, not for the user.
    pub for_coordinator: bool,
    pub at: String,
}

impl LeftOverPoint {
    pub fn of(worker: &str, point: &OpenPoint) -> Self {
        Self::new(worker, &point.detail, point.for_coordinator)
    }

    /// One Ghostex found itself.
    pub(super) fn of_ghostex(text: &str) -> Self {
        Self::new("", text, false)
    }

    fn new(worker: &str, text: &str, for_coordinator: bool) -> Self {
        Self {
            worker: super::thread_words(worker.trim()),
            text: cut(&super::thread_words(
                &text.split_whitespace().collect::<Vec<_>>().join(" "),
            )),
            for_coordinator,
            at: now_iso(),
        }
    }
}

fn cut(text: &str) -> String {
    if text.chars().count() <= POINT_MAX_CHARS {
        return text.to_string();
    }
    let kept: String = text.chars().take(POINT_MAX_CHARS).collect();
    format!("{}\u{2026}", kept.trim_end())
}

fn key_of(coordinator: &SessionKey) -> String {
    format!("{KEY_PREFIX}{}:{}", coordinator.0, coordinator.1)
}

fn read(db: &Connection, coordinator: &SessionKey) -> Result<Vec<LeftOverPoint>, DomainStateError> {
    Ok(db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [key_of(coordinator)],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default())
}

fn write(
    db: &Connection,
    coordinator: &SessionKey,
    points: &[LeftOverPoint],
) -> Result<(), DomainStateError> {
    if points.is_empty() {
        db.execute("DELETE FROM metadata WHERE key = ?1", [key_of(coordinator)])
    } else {
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            params![
                key_of(coordinator),
                serde_json::to_string(points).unwrap_or_else(|_| "[]".to_string()),
                now_iso()
            ],
        )
    }
    .map(|_| ())
    .map_err(sql_error)
}

/// Keeps `points` for `coordinator`; `false`, with nothing kept, when its list has no room.
pub fn keep_left_over_points(
    db: &Connection,
    coordinator: &SessionKey,
    points: &[LeftOverPoint],
) -> Result<bool, DomainStateError> {
    in_write_transaction(db, |db| {
        let mut kept = read(db, coordinator)?;
        let new: Vec<LeftOverPoint> = points
            .iter()
            .filter(|point| {
                !kept
                    .iter()
                    .any(|known| known.worker == point.worker && known.text == point.text)
            })
            .cloned()
            .collect();
        if !new.is_empty() && kept.len() + new.len() > MAX_KEPT {
            return Ok(false);
        }
        kept.extend(new);
        write(db, coordinator, &kept)?;
        Ok(true)
    })
}

/// The points its next message tells `coordinator` about, and that note.
pub fn untold_left_over_points(
    db: &Connection,
    coordinator: &SessionKey,
) -> Option<(Vec<LeftOverPoint>, String)> {
    let mut points = read(db, coordinator).ok()?;
    let more = points.len().saturating_sub(MAX_TOLD);
    points.truncate(MAX_TOLD);
    if points.is_empty() {
        return None;
    }
    let mut note = String::from(
        "These points are open, most of them from finished threads that closed. The user has NOT been asked about them. For each: drop it if it is settled by now, do it yourself if it is yours, and ask the user only what is still theirs to decide, in your own plain words with choices (`ghostex needs-you add`), never by copying the line.",
    );
    let mut worker = None;
    for point in &points {
        if worker != Some(&point.worker) {
            note.push_str(&if point.worker.is_empty() {
                "\nFrom Ghostex:".to_string()
            } else {
                format!("\nFrom \"{}\":", point.worker)
            });
            worker = Some(&point.worker);
        }
        let whose = if point.for_coordinator {
            "(meant for you) "
        } else {
            ""
        };
        note.push_str(&format!("\n- {whose}{}", point.text));
    }
    if more > 0 {
        note.push_str(&format!("\n{more} more follow with your next message."));
    }
    Some((points, note))
}

/// Forgets `told` once their note was delivered.
pub fn forget_left_over_points(db: &Connection, coordinator: &SessionKey, told: &[LeftOverPoint]) {
    let _ = in_write_transaction(db, |db| {
        let mut kept = read(db, coordinator)?;
        kept.retain(|point| !told.contains(point));
        write(db, coordinator, &kept)
    });
}

/// Moves the untold points of `from` to `to` (a handoff, a Chief's new chat). All of them, over the
/// cap too: `from` is not read again.
pub fn move_left_over_points(db: &Connection, from: &SessionKey, to: &SessionKey) {
    if from == to {
        return;
    }
    let _ = in_write_transaction(db, |db| {
        let moved = read(db, from)?;
        if moved.is_empty() {
            return Ok(());
        }
        let mut kept = read(db, to)?;
        kept.extend(moved);
        write(db, to, &kept)?;
        write(db, from, &[])
    });
}

/// The coordinators whose oldest point has waited an hour for a message to ride with, and when that
/// point was kept.
pub fn coordinators_with_waiting_points(db: &Connection, now_ms: i64) -> Vec<(SessionKey, String)> {
    let Ok(mut statement) =
        db.prepare_cached("SELECT key, value FROM metadata WHERE key >= ?1 AND key < ?2")
    else {
        return Vec::new();
    };
    // ';' follows ':', so this is every key with the prefix, read from the index.
    let end = KEY_PREFIX.replace(':', ";");
    let Ok(rows) = statement.query_map([KEY_PREFIX, end.as_str()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter_map(|(key, value)| {
            let (project, session) = key.strip_prefix(KEY_PREFIX)?.split_once(':')?;
            let points: Vec<LeftOverPoint> = serde_json::from_str(&value).ok()?;
            let oldest = points.first()?.at.clone();
            let kept_ms = chrono::DateTime::parse_from_rfc3339(&oldest)
                .ok()?
                .timestamp_millis();
            (now_ms - kept_ms >= WAKE_AFTER_MS)
                .then(|| ((project.to_string(), session.to_string()), oldest))
        })
        .collect()
}

/// The worker's title and words in a card 14.2.0 made from its last message.
fn old_card(ask: &WorkAsk) -> Option<LeftOverPoint> {
    if !ask.is_open() {
        return None;
    }
    let (before, _) = ask.detail.rsplit_once(OLD_CARD_MARK)?;
    let (explanation, worker) = before.rsplit_once("From \"")?;
    let text = if repeats_title(&ask.text, explanation) {
        explanation.to_string()
    } else {
        format!("{} {explanation}", ask.text)
    };
    Some(LeftOverPoint::new(worker, &text, false))
}

/// Takes back the cards 14.2.0 made from closed workers' last messages and gives their lines to
/// `coordinator`. Whether it took any.
pub fn take_back_left_over_cards(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<bool, DomainStateError> {
    in_write_transaction(db, |db| {
        let mut taken = false;
        for mut item in list_work_items(db, coordinator)? {
            let points: Vec<(usize, LeftOverPoint)> = item
                .asks
                .iter()
                .enumerate()
                .filter_map(|(at, ask)| Some((at, old_card(ask)?)))
                .collect();
            if points.is_empty() {
                continue;
            }
            let words: Vec<LeftOverPoint> = points.iter().map(|(_, point)| point.clone()).collect();
            // A full list keeps the item's cards for the next start.
            if !keep_left_over_points(db, coordinator, &words)? {
                continue;
            }
            let now = now_iso();
            for (at, _) in points {
                let ask = &mut item.asks[at];
                ask.withdrawn = true;
                ask.settled_at = Some(now.clone());
                let words = format!("{} withdrawn", ask.tag);
                item.record("settle", words.trim().to_string(), &now);
            }
            finish_if_only_asking(&mut item, &now);
            write_work_item(db, coordinator, &item)?;
            taken = true;
        }
        Ok(taken)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAST_MESSAGE: &str = "Done.\n\n❓ **Needs you:**\n- **Go-ahead:** say if you want the build started. It's several separate pieces of work, starting with the shared list in Ghostex's server.\n- **Phone:** should a phone paired with one computer reach every computer in the mesh?";

    fn db() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        db
    }

    fn key() -> SessionKey {
        ("P1".to_string(), "Gcoord".to_string())
    }

    fn points() -> Vec<LeftOverPoint> {
        super::super::open_points(LAST_MESSAGE, None)
            .iter()
            .map(|point| LeftOverPoint::of("Remote map", point))
            .collect()
    }

    #[test]
    fn what_a_closed_worker_left_open_is_told_to_its_coordinator_once() {
        let db = db();
        assert!(keep_left_over_points(&db, &key(), &points()).unwrap());
        assert!(keep_left_over_points(&db, &key(), &points()).unwrap());
        // No card for the user.
        assert!(list_work_items(&db, &key()).unwrap().is_empty());
        let (told, note) = untold_left_over_points(&db, &key()).unwrap();
        assert_eq!(told.len(), 2);
        for part in [
            "NOT been asked",
            "From \"Remote map\":",
            "say if you want the build started",
        ] {
            assert!(note.contains(part), "{part}: {note}");
        }
        forget_left_over_points(&db, &key(), &told);
        assert!(untold_left_over_points(&db, &key()).is_none());
    }

    #[test]
    fn a_full_list_takes_nothing_and_a_new_coordinator_gets_it() {
        let db = db();
        let many: Vec<LeftOverPoint> = (0..MAX_KEPT)
            .map(|n| LeftOverPoint::new("Old work", &format!("Check {n}"), false))
            .collect();
        assert!(keep_left_over_points(&db, &key(), &many).unwrap());
        assert!(!keep_left_over_points(&db, &key(), &points()).unwrap());
        let next = ("P1".to_string(), "Gnext".to_string());
        move_left_over_points(&db, &key(), &next);
        assert!(untold_left_over_points(&db, &key()).is_none());
        let (told, note) = untold_left_over_points(&db, &next).unwrap();
        assert_eq!(told.len(), MAX_TOLD);
        assert!(note.contains("48 more follow"));
    }

    #[test]
    fn a_coordinator_nobody_writes_to_is_due_after_an_hour() {
        let db = db();
        assert!(keep_left_over_points(&db, &key(), &points()).unwrap());
        let now = chrono::Utc::now().timestamp_millis();
        assert!(coordinators_with_waiting_points(&db, now).is_empty());
        let due = coordinators_with_waiting_points(&db, now + WAKE_AFTER_MS);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, key());
    }

    #[test]
    fn the_cards_already_made_leave_the_inbox() {
        let db = db();
        let ask = |tag: &str, text: &str, detail: &str| WorkAsk {
            tag: tag.into(),
            text: text.into(),
            detail: detail.into(),
            asked_at: now_iso(),
            ..WorkAsk::default()
        };
        let item = super::super::work::WorkItem {
            number: 1,
            title: "Remote map".into(),
            status: "needs".into(),
            created_at: now_iso(),
            updated_at: now_iso(),
            asks: vec![
                ask("Q1", "Go-ahead: say if you want the build started", "It's several separate pieces of work. From \"Remote map\", which finished and was closed. Your answer opens it again."),
                ask("Q2", "Remote map: keep the old arrows?", "They show who connects to whom."),
            ],
            ..Default::default()
        };
        write_work_item(&db, &key(), &item).unwrap();
        assert!(take_back_left_over_cards(&db, &key()).unwrap());
        let asks = list_work_items(&db, &key()).unwrap().remove(0).asks;
        assert!(asks[0].withdrawn && asks[1].is_open());
        let (told, _) = untold_left_over_points(&db, &key()).unwrap();
        assert_eq!(told[0].worker, "Remote map");
        assert!(told[0].text.contains("several separate pieces"));
        assert!(!take_back_left_over_cards(&db, &key()).unwrap());
    }
}
