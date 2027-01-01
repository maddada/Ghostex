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
/// `DROPPED_KEEP_DAYS`, and prunes confirmed old `coordinatorItemOutcome` entries (Q1131).
pub fn prune(db: &Connection, key: &SessionKey) -> Result<(), DomainStateError> {
    // A finished item with an unanswered question can transfer. Until commit or cancel,
    // both sides may still need the work rows and notes, including already archived copies.
    let removed = super::playbook::in_write_transaction(db, |db| {
        match super::handoff::try_active_handoff(db, key) {
            Ok(None) => prune_in_transaction(db, key),
            Ok(Some(_)) => Ok(0),
            Err(error) => {
                eprintln!("[coordinators] skipping cleanup because the handoff could not be checked: {error}");
                Ok(0)
            }
        }
    })?;
    if removed > 0 {
        note_work_items_written();
    }
    Ok(())
}

fn prune_in_transaction(db: &Connection, key: &SessionKey) -> Result<usize, DomainStateError> {
    db.execute_batch("SAVEPOINT coordinator_prune_items")
        .map_err(sql_error)?;
    match archive_and_delete(db, key) {
        Ok(removed) => {
            db.execute_batch("RELEASE SAVEPOINT coordinator_prune_items")
                .map_err(sql_error)?;
            Ok(removed)
        }
        Err(error) => {
            let _ = db.execute_batch(
                "ROLLBACK TO SAVEPOINT coordinator_prune_items; RELEASE SAVEPOINT coordinator_prune_items",
            );
            Err(error)
        }
    }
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
               AND ((droppedAt IS NULL AND status = 'finished' AND finishedAt < ?3) \
                 OR (droppedAt < ?4 AND (finishedAt IS NULL OR finishedAt < ?3))) \
               AND CASE WHEN json_valid(asksJson) THEN json_type(asksJson) = 'array' \
                 AND NOT EXISTS (SELECT 1 FROM json_each(asksJson) ask \
                   WHERE ask.type != 'object' OR ask.value ->> '$.settledAt' IS NULL) \
                 ELSE 0 END \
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
    if let Err(error) = super::active_pipeline::prune_item_outcomes(
        db,
        key,
        &removed,
        Utc::now() - chrono::Duration::days(PRUNE_FINISHED_DAYS),
    ) {
        // The work command may already have committed. Do not invite a duplicate retry.
        eprintln!("[coordinators] could not prune old work item notes: {error}");
    }
    Ok(removed.len())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::active_pipeline::{
        bump_item_scope, carry_item_outcomes, read_item_outcome, read_item_outcomes,
        upsert_item_outcome,
    };
    use super::super::work::{
        delete_work_item, insert_new_work_item, list_work_items, write_work_item,
    };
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

    fn note(db: &Connection, owner: &SessionKey, number: i64) {
        upsert_item_outcome(
            db,
            owner,
            number,
            Some(&days_ago(20)),
            Some("phone"),
            Some("verified"),
        );
        bump_item_scope(db, owner, number, "keep this scope");
    }

    const NOTES: &str = "coordinatorItemOutcome/v1/P1/Glead";

    fn age_notes(db: &Connection) {
        let mut notes = read_item_outcomes(db, &key());
        for note in notes.values_mut() {
            note.scope_updated_at = days_ago(9);
            for milestone in &mut note.milestones {
                milestone.at = days_ago(9);
            }
        }
        db.execute(
            "UPDATE metadata SET value = ?1, updatedAt = ?2 WHERE key = ?3",
            params![serde_json::to_string(&notes).unwrap(), days_ago(8), NOTES],
        )
        .unwrap();
    }

    #[test]
    fn only_confirmed_old_outcomes_go_and_the_work_records_survive() {
        let db = db();
        for n in 1..=7 {
            add_request(&db, n, 5);
            note(&db, &key(), n);
        }
        write_work_item(&db, &key(), &item(1, 1)).unwrap();
        write_work_item(&db, &key(), &finished(2, 2, 8)).unwrap();
        write_work_item(&db, &key(), &finished(3, 3, 6)).unwrap();
        for (n, days) in [(4, 8), (5, 6)] {
            let mut dropped = item(n, n);
            dropped.dropped_at = Some(days_ago(days));
            write_work_item(&db, &key(), &dropped).unwrap();
        }
        archive_work_item(&db, &key(), &finished(6, 6, 10)).unwrap();
        // W7 has no evidence of expiry. An archive duplicate must not trump a live W1.
        archive_work_item(&db, &key(), &finished(1, 1, 10)).unwrap();
        let other = ("P1".to_string(), "Gother".to_string());
        note(&db, &other, 2);
        age_notes(&db);
        let mut expected = read_item_outcomes(&db, &key());
        expected.retain(|n, _| matches!(*n, 1 | 3 | 5 | 7));
        assert_eq!(expected.len(), 4);
        for _ in 0..2 {
            prune(&db, &key()).unwrap();
            assert_eq!(read_item_outcomes(&db, &key()), expected);
            assert_eq!(read_item_outcome(&db, &other, 2).target, "phone");
            assert_eq!(live(&db), vec![1, 3, 5]);
            assert_eq!(archived(&db), vec![1, 2, 6]);
            let requests = list_user_requests(&db, &key()).unwrap();
            assert_eq!(requests.len(), 7);
            assert!(requests.iter().all(|r| r.text == "Please fix the thing"));
        }
    }

    #[test]
    fn an_old_finish_does_not_override_a_recent_drop_or_a_reopened_item() {
        let db = db();
        let mut dropped = finished(1, 1, 10);
        dropped.dropped_at = Some(days_ago(1));
        let mut reopened = finished(2, 2, 10);
        reopened.status = "moving".to_string();
        for row in [dropped, reopened] {
            write_work_item(&db, &key(), &row).unwrap();
            note(&db, &key(), row.number);
        }
        age_notes(&db);
        prune(&db, &key()).unwrap();
        assert_eq!(live(&db), vec![1, 2]);
        assert!(archived(&db).is_empty());
        assert_eq!(read_item_outcomes(&db, &key()).len(), 2);
    }

    #[test]
    fn recent_edits_get_a_full_week_and_a_restored_item_keeps_its_notes() {
        let db = db();
        for n in 1..=2 {
            write_work_item(&db, &key(), &finished(n, n, 8)).unwrap();
            note(&db, &key(), n);
        }
        prune(&db, &key()).unwrap();
        let initial = read_item_outcome(&db, &key(), 1);
        assert_eq!(initial.scope_note, "keep this scope");
        let since = initial.expired_since.unwrap();
        let boundary = chrono::DateTime::parse_from_rfc3339(&since)
            .unwrap()
            .with_timezone(&Utc);
        write_work_item(&db, &key(), &item(2, 2)).unwrap();
        let tx = db.unchecked_transaction().unwrap();
        super::super::active_pipeline::prune_item_outcomes(&tx, &key(), &[], boundary).unwrap();
        assert_eq!(read_item_outcomes(&tx, &key()).len(), 2);
        super::super::active_pipeline::prune_item_outcomes(
            &tx,
            &key(),
            &[],
            boundary + chrono::Duration::milliseconds(1),
        )
        .unwrap();
        assert!(!read_item_outcomes(&tx, &key()).contains_key(&1));
        let restored = read_item_outcome(&tx, &key(), 2);
        assert_eq!(restored.target, "phone");
        assert!(restored.expired_since.is_none());
    }

    #[test]
    fn unpinning_does_not_expire_a_note_or_lend_it_to_the_next_item() {
        let db = db();
        let mut pin = item(1, 1);
        pin.for_thread = true;
        write_work_item(&db, &key(), &pin).unwrap();
        note(&db, &key(), 1);
        delete_work_item(&db, &key(), 1).unwrap();
        prune(&db, &key()).unwrap();
        assert_eq!(
            read_item_outcome(&db, &key(), 1).scope_note,
            "keep this scope"
        );
        let next = insert_new_work_item(&db, &key(), &mut item(0, 2)).unwrap();
        assert_eq!(next, 2);
        assert!(!read_item_outcomes(&db, &key()).contains_key(&next));
    }

    #[test]
    fn restore_can_move_notes_before_work_rows() {
        let db = db();
        let to = ("P1".to_string(), "Grestored".to_string());
        write_work_item(&db, &key(), &item(1, 1)).unwrap();
        note(&db, &key(), 1);
        carry_item_outcomes(&db, &key(), &to).unwrap();
        prune(&db, &to).unwrap();
        super::super::carry_session_work(&db, &key(), &to);
        prune(&db, &to).unwrap();
        assert_eq!(list_work_items(&db, &to).unwrap().len(), 1);
        assert_eq!(read_item_outcome(&db, &to, 1).target, "phone");
    }

    #[test]
    fn cancelling_a_handoff_keeps_the_original_and_the_successors_edits() {
        use super::super::work_requests::{
            restore_transferred_items_on_cancel, transfer_items_with_exclusions_and_numbers,
        };
        for (days, open_question) in [(1, false), (9, false), (1, true), (9, true)] {
            let db = db();
            let successor = ("P1".to_string(), "Gnext".to_string());
            let mut original = item(3, 1);
            if open_question {
                original = finished(3, 1, 12);
                original.asks.push(super::super::work::WorkAsk {
                    tag: "Q1".to_string(),
                    text: "Keep this?".to_string(),
                    asked_at: days_ago(11),
                    ..Default::default()
                });
                db.execute(
                    "INSERT INTO role_handoffs (handoffId, roleKind, sourceServerId, sourceProjectId, \
                     sourceSessionId, sourceGlobalRef, targetProjectId, targetSessionId, state, createdAt, updatedAt) \
                     VALUES ('H1', 'coordinator', 'S1', 'P1', 'Glead', 'S1:P1:Glead', 'P1', 'Gnext', 'transferred', ?1, ?1)",
                    [days_ago(days)],
                ).unwrap();
            }
            write_work_item(&db, &key(), &original).unwrap();
            note(&db, &key(), 3);
            age_notes(&db);
            transfer_items_with_exclusions_and_numbers(
                &db,
                &key(),
                &successor,
                &[],
                true,
                false,
                &Default::default(),
                &mut Default::default(),
                &days_ago(days),
                false,
                true,
            )
            .unwrap();
            assert_eq!(read_item_outcome(&db, &successor, 1).target, "phone");
            bump_item_scope(&db, &successor, 1, "successor edit");
            for _ in 0..2 {
                prune(&db, &key()).unwrap();
                prune(&db, &successor).unwrap();
                assert_eq!(read_item_outcome(&db, &key(), 3).target, "phone");
            }
            let tx = db.unchecked_transaction().unwrap();
            assert_eq!(
                restore_transferred_items_on_cancel(
                    &tx,
                    &key(),
                    &successor,
                    &[(1, 3)].into(),
                    &Default::default(),
                    &days_ago(0)
                )
                .unwrap(),
                1
            );
            tx.execute(
                "UPDATE role_handoffs SET state = 'cancelled' WHERE handoffId = 'H1'",
                [],
            )
            .unwrap();
            tx.commit().unwrap();
            prune(&db, &key()).unwrap();
            prune(&db, &successor).unwrap();
            assert_eq!(live(&db), vec![3]);
            assert_eq!(read_item_outcome(&db, &key(), 3).target, "phone");
            assert_eq!(
                read_item_outcome(&db, &successor, 1).scope_note,
                "successor edit"
            );
        }
    }

    #[test]
    fn damaged_notes_do_not_block_new_work_or_reserve_array_indices() {
        for raw in ["broken", "null", "[{}, {}, {}]"] {
            let db = db();
            db.execute(
                "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)",
                params![NOTES, raw, days_ago(8)],
            )
            .unwrap();
            let number = insert_new_work_item(&db, &key(), &mut item(0, 1)).unwrap();
            assert_eq!(number, 1);
            assert_eq!(live(&db), vec![1]);
        }
    }

    #[test]
    fn unreadable_evidence_never_clears_notes_or_fails_a_saved_command() {
        let db = db();
        note(&db, &key(), 1);
        age_notes(&db);
        db.execute_batch("ALTER TABLE coordinator_work_archive RENAME TO missing_archive")
            .unwrap();
        prune(&db, &key()).unwrap();
        assert_eq!(read_item_outcome(&db, &key(), 1).target, "phone");
        db.execute(
            "UPDATE metadata SET value = 'broken' WHERE key = ?1",
            [NOTES],
        )
        .unwrap();
        prune(&db, &key()).unwrap();
        assert_eq!(
            db.query_row("SELECT value FROM metadata WHERE key = ?1", [NOTES], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "broken"
        );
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
}
