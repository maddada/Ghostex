//! Finished and dropped work items leave the active table here: finished ones become one-line
//! archive rows (`work_requests::archive_work_item`), dropped ones are deleted.

use chrono::Utc;
use rusqlite::{params, Connection};

use super::records::{sql_error, SessionKey};
use super::work::{item_from_row, note_work_items_written, WorkItem};
use super::work_requests::{archive_work_item, mark_requests_tracked};
use crate::domain::DomainStateError;

/// Finished items older than this are archived and removed from the active table (Q1131).
pub(super) const PRUNE_FINISHED_DAYS: i64 = 7;
/// Dropped items stay this long, so `item restore` can bring one back.
const DROPPED_KEEP_DAYS: i64 = 7;

fn cutoff(days: i64) -> String {
    (Utc::now() - chrono::Duration::days(days)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Archives finished items past `PRUNE_FINISHED_DAYS` as searchable one-line summaries instead of
/// deleting them forever (work-items review Card 1), drops abandoned items past
/// `DROPPED_KEEP_DAYS`, and prunes orphaned `coordinatorItemOutcome` entries (Q1131).
pub fn prune(db: &Connection, key: &SessionKey) -> Result<(), DomainStateError> {
    db.execute_batch("SAVEPOINT coordinator_prune_items")
        .map_err(sql_error)?;
    match archive_and_delete(db, key) {
        Ok(removed) => {
            db.execute_batch("RELEASE SAVEPOINT coordinator_prune_items")
                .map_err(sql_error)?;
            if removed > 0 {
                note_work_items_written();
            }
        }
        Err(error) => {
            let _ = db.execute_batch(
                "ROLLBACK TO SAVEPOINT coordinator_prune_items; RELEASE SAVEPOINT coordinator_prune_items",
            );
            return Err(error);
        }
    }
    let mut stmt = db
        .prepare_cached(
            "SELECT itemNumber FROM coordinator_work_items \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
        )
        .map_err(sql_error)?;
    let live: std::collections::HashSet<i64> = stmt
        .query_map(params![key.0, key.1], |row| row.get::<_, i64>(0))
        .map_err(sql_error)?
        .collect::<Result<_, _>>()
        .map_err(sql_error)?;
    super::active_pipeline::prune_item_outcomes(db, key, &live);
    Ok(())
}

/// Takes the aged items out of the active table and writes their archive rows. Returns how many
/// left.
///
/// CDXC:Coordinators 2026-12-23 WHY:
/// The items were read first, copied to the archive with errors ignored, and deleted by a second statement. While another connection wrote, SQLite refused every copy at once (a statement still reading never waits for the write lock) but let the delete wait its turn, so a week of finished items went without an archive row and the Work items check named their requests as new. The delete now comes first and returns the rows: it waits for the lock, and the caller's savepoint undoes it when an archive row cannot be written.
fn archive_and_delete(db: &Connection, key: &SessionKey) -> Result<usize, DomainStateError> {
    let finished_cutoff = cutoff(PRUNE_FINISHED_DAYS);
    let removed: Vec<WorkItem> = db
        .prepare_cached(
            "DELETE FROM coordinator_work_items \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
               AND ((finishedAt IS NOT NULL AND finishedAt < ?3) \
                 OR (droppedAt IS NOT NULL AND droppedAt < ?4)) \
             RETURNING *",
        )
        .map_err(sql_error)?
        .query_map(
            params![key.0, key.1, finished_cutoff, cutoff(DROPPED_KEEP_DAYS)],
            item_from_row,
        )
        .map_err(sql_error)?
        .collect::<Result<_, _>>()
        .map_err(sql_error)?;
    for item in &removed {
        let finished = item
            .finished_at
            .as_ref()
            .is_some_and(|at| *at < finished_cutoff);
        if finished && !item.for_thread {
            archive_work_item(db, key, item)?;
        }
        mark_requests_tracked(db, key, item)?;
    }
    Ok(removed.len())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::work::{delete_work_item, list_work_items, write_work_item};
    use super::super::work_requests::{
        list_archived_items, list_user_requests, unlinked_user_requests, WorkRequestLink,
    };
    use super::*;

    fn key() -> SessionKey {
        ("P1".to_string(), "Glead".to_string())
    }

    fn db() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        db
    }

    fn days_ago(days: i64) -> String {
        (Utc::now() - chrono::Duration::days(days))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    }

    fn add_request(db: &Connection, number: i64, days: i64) {
        db.execute(
            "INSERT INTO coordinator_user_requests \
             (coordinatorProjectId, coordinatorSessionId, requestNumber, text, createdAt) \
             VALUES ('P1', 'Glead', ?1, 'Please fix the thing', ?2)",
            params![number, days_ago(days)],
        )
        .unwrap();
    }

    /// An item for `request`, not finished or dropped yet.
    fn item(number: i64, request: i64) -> WorkItem {
        WorkItem {
            number,
            title: format!("Item {number}"),
            status: "moving".to_string(),
            requests: vec![WorkRequestLink {
                id: format!("R{request}"),
                text: "Please fix the thing".to_string(),
                ..Default::default()
            }],
            created_at: days_ago(20),
            updated_at: days_ago(8),
            ..Default::default()
        }
    }

    fn finished(number: i64, request: i64, days: i64) -> WorkItem {
        WorkItem {
            status: "finished".to_string(),
            finished_at: Some(days_ago(days)),
            ..item(number, request)
        }
    }

    /// The requests the Work items check names.
    fn named(db: &Connection) -> Vec<i64> {
        let items = list_work_items(db, &key()).unwrap();
        unlinked_user_requests(db, &key(), &items)
            .iter()
            .map(|request| request.number)
            .collect()
    }

    fn live(db: &Connection) -> Vec<i64> {
        let items = list_work_items(db, &key()).unwrap();
        items.iter().map(|item| item.number).collect()
    }

    fn archived(db: &Connection) -> Vec<i64> {
        let mut numbers: Vec<i64> = list_archived_items(db, &key())
            .unwrap()
            .iter()
            .map(|item| item.number)
            .collect();
        numbers.sort();
        numbers
    }

    /// While another connection writes, the archive copies failed at once and the delete waited
    /// its turn, so finished items went without a trace and their requests came back.
    #[test]
    fn a_busy_database_never_loses_an_item_on_its_way_to_the_archive() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let mut db = Connection::open(&path).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.busy_timeout(Duration::from_secs(10)).unwrap();
        crate::storage::run_gxserver_migrations(&mut db).unwrap();
        for number in 1..=3 {
            add_request(&db, number, 6);
            write_work_item(&db, &key(), &finished(number, number, 8)).unwrap();
        }

        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let other = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            writer.execute_batch("COMMIT").unwrap();
        });
        prune(&db, &key()).unwrap();
        other.join().unwrap();

        assert!(live(&db).is_empty());
        assert_eq!(archived(&db), vec![1, 2, 3]);
        assert!(named(&db).is_empty());
    }

    /// The archive row can go too (`item restore` deletes it), and dropped items and a thread's
    /// own items never get one: the request itself remembers that it had an item.
    #[test]
    fn a_request_stays_handled_after_its_item_is_gone() {
        let db = db();
        for number in 1..=3 {
            add_request(&db, number, 6);
        }
        write_work_item(&db, &key(), &finished(1, 1, 8)).unwrap();
        let mut dropped = item(2, 2);
        dropped.dropped_at = Some(days_ago(8));
        write_work_item(&db, &key(), &dropped).unwrap();
        let mut for_thread = finished(3, 3, 8);
        for_thread.for_thread = true;
        write_work_item(&db, &key(), &for_thread).unwrap();
        assert!(named(&db).is_empty());

        prune(&db, &key()).unwrap();
        assert!(live(&db).is_empty());
        assert_eq!(archived(&db), vec![1]);
        db.execute("DELETE FROM coordinator_work_archive", [])
            .unwrap();
        assert!(named(&db).is_empty());
    }

    #[test]
    fn a_removed_item_leaves_its_request_handled() {
        let db = db();
        add_request(&db, 1, 0);
        write_work_item(&db, &key(), &item(1, 1)).unwrap();
        delete_work_item(&db, &key(), 1).unwrap();
        assert!(named(&db).is_empty());
    }

    /// The user's own skip reason survives the item's removal.
    #[test]
    fn a_skip_reason_is_kept() {
        let db = db();
        add_request(&db, 1, 6);
        super::super::work_requests::skip_user_request(&db, &key(), 1, "Only a thank you", "now")
            .unwrap();
        write_work_item(&db, &key(), &finished(1, 1, 8)).unwrap();
        prune(&db, &key()).unwrap();
        let requests = list_user_requests(&db, &key()).unwrap();
        assert_eq!(requests[0].skipped_reason, "Only a thank you");
    }

    /// Items already lost without an archive row left no link to go by: their requests are older
    /// than the archive age and stay quiet, while a recent one with no item is still named.
    #[test]
    fn old_requests_without_links_stay_quiet_and_a_recent_one_is_named() {
        let db = db();
        add_request(&db, 1, 13);
        add_request(&db, 2, 8);
        add_request(&db, 3, 6);
        add_request(&db, 4, 0);
        write_work_item(&db, &key(), &item(9, 4)).unwrap();
        add_request(&db, 5, 0);
        prune(&db, &key()).unwrap();
        assert_eq!(named(&db), vec![3, 5]);
    }

    /// Regression test: `work_prune.rs` previously queried `SELECT number` instead of
    /// `SELECT itemNumber`, silently skipping `prune_item_outcomes` on every hourly sweep.
    #[test]
    fn prune_removes_stale_item_outcomes_for_archived_and_dropped_items() {
        let db = db();
        write_work_item(&db, &key(), &item(1, 1)).unwrap();
        write_work_item(&db, &key(), &finished(2, 2, 8)).unwrap();
        super::super::active_pipeline::upsert_item_outcome(
            &db,
            &key(),
            1,
            Some("2026-12-20T00:00:00.000Z"),
            Some("active target"),
            Some("done"),
        );
        super::super::active_pipeline::upsert_item_outcome(
            &db,
            &key(),
            2,
            Some("2026-12-10T00:00:00.000Z"),
            Some("old target"),
            Some("done"),
        );
        super::super::active_pipeline::upsert_item_outcome(
            &db,
            &key(),
            99,
            Some("2026-12-10T00:00:00.000Z"),
            Some("orphan target"),
            Some("done"),
        );

        prune(&db, &key()).unwrap();

        let outcomes = super::super::active_pipeline::read_item_outcomes(&db, &key());
        assert!(outcomes.contains_key(&1), "live item outcome must be kept");
        assert!(
            !outcomes.contains_key(&2),
            "archived item outcome must be pruned"
        );
        assert!(
            !outcomes.contains_key(&99),
            "missing item outcome must be pruned"
        );
    }
}
