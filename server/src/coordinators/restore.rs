//! A closed session restored from Previous Sessions keeps its place among coordinators.

use rusqlite::{params, Connection, Transaction, TransactionBehavior};

use super::records::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError;

/// Moves a coordinator's metadata-stored records (guide reads/notes, control settings and direct
/// change history, v2 rollout version and release, work-item outcome metadata, standing rules,
/// held Finished cards, and drift state) from `from` to `to` inside an already-open write
/// transaction. Set `keep_confirm_tags` for in-place chat moves where open confirmation cards stay
/// attached to the chat; pass `false` for session restores where the restored session starts fresh.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// Moving a `coordinators` row to another project or session without carrying `coordinatorV2Rollout` and the other metadata-keyed coordinator records silently downgraded a v2 coordinator to v1 (missing rollout entries default to v1, GitHub #1604), and copy-only carries resurrected stale settings when moving back to an earlier key. Every path that moves a `coordinators` row (`restore.rs`, `agents/drafts.rs`, `no_project/upgrade.rs`) shares this helper so rollout and metadata state replace any stale target rows atomically with the row move.
pub fn carry_coordinator_metadata(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
    keep_confirm_tags: bool,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    // `carry_guide_records` also carries `control` + `control_direct` and propagates errors.
    super::playbook::carry_guide_records(db, from, to)?;
    super::v2_rollout::carry_rollout_records(db, from, to)?;
    super::active_pipeline::carry_item_outcomes(db, from, to)?;
    if keep_confirm_tags {
        super::standing_rules::move_standing_rules(db, from, to)?;
    } else {
        super::standing_rules::carry_standing_rules(db, from, to)?;
    }
    super::held_done_cards::carry_held_done_cards(db, from, to)?;
    super::drift::carry_coordinator_drift(db, from, to)?;
    super::work::carry_work_number_floor(db, from, to)?;
    Ok(())
}

/// Moves a session's coordinator row, thread/lead/subworker links, secret lines, and coordinator
/// metadata from `from` to `to` inside an already-open `Immediate` transaction. Callers must hold
/// `CoordinatorThreadsWriteGuard` and `RemoteThreadsWriteGuard` around the transaction and call
/// [`finish_coordinator_carry`] after committing.
pub fn carry_coordinator_in_transaction(
    transaction: &Connection,
    from: &SessionKey,
    to: &SessionKey,
    keep_confirm_tags: bool,
) -> Result<usize, DomainStateError> {
    if from == to {
        return Ok(0);
    }
    let timestamp = now_iso();
    let coordinator_moved = transaction
        .execute(
            r#"
            UPDATE coordinators SET projectId = ?3, sessionId = ?4, updatedAt = ?5
            WHERE projectId = ?1 AND sessionId = ?2
              AND NOT EXISTS (SELECT 1 FROM coordinators WHERE projectId = ?3 AND sessionId = ?4)
            "#,
            params![from.0, from.1, to.0, to.1, timestamp],
        )
        .map_err(sql_error)?;
    transaction
        .execute(
            r#"
            UPDATE coordinator_threads SET coordinatorProjectId = ?3, coordinatorSessionId = ?4
            WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2
            "#,
            params![from.0, from.1, to.0, to.1],
        )
        .map_err(sql_error)?;
    transaction
        .execute(
            r#"
            UPDATE coordinator_threads SET projectId = ?3, sessionId = ?4, updatedAt = ?5
            WHERE projectId = ?1 AND sessionId = ?2
              AND NOT EXISTS (SELECT 1 FROM coordinator_threads WHERE projectId = ?3 AND sessionId = ?4)
            "#,
            params![from.0, from.1, to.0, to.1, timestamp],
        )
        .map_err(sql_error)?;
    // CDXC:Coordinators 2026-12-05 FIX: its threads on other computers come along too; they stayed
    // on the deleted id, so a restored coordinator lost them (and its restore could not wake them).
    transaction
        .execute(
            r#"
            UPDATE coordinator_remote_threads SET coordinatorProjectId = ?3, coordinatorSessionId = ?4
            WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2
            "#,
            params![from.0, from.1, to.0, to.1],
        )
        .map_err(sql_error)?;
    if coordinator_moved > 0 {
        carry_coordinator_metadata(transaction, from, to, keep_confirm_tags)?;
    }
    // CDXC:LeadLinks 2026-11-20 FIX: Opus review of #678, finding 7: a restored lead lost every
    // link and a restored linked session left its link on the deleted id for good (agents/lead_links,
    // keyed by session like the tables above). Both sides move here, in the same transaction.
    transaction
        .execute(
            r#"
            UPDATE lead_links SET leadProjectId = ?3, leadSessionId = ?4, updatedAt = ?5
            WHERE leadProjectId = ?1 AND leadSessionId = ?2
            "#,
            params![from.0, from.1, to.0, to.1, timestamp],
        )
        .map_err(sql_error)?;
    transaction
        .execute(
            r#"
            UPDATE lead_links SET projectId = ?3, sessionId = ?4, updatedAt = ?5
            WHERE projectId = ?1 AND sessionId = ?2
              AND NOT EXISTS (SELECT 1 FROM lead_links WHERE projectId = ?3 AND sessionId = ?4)
            "#,
            params![from.0, from.1, to.0, to.1, timestamp],
        )
        .map_err(sql_error)?;
    crate::agents::subworker_links::carry_subworker_links(transaction, from, to)
        .map_err(sql_error)?;
    // CDXC:Secrets 2026-12-22 WHY: the chat's secret lines are keyed by session too, so a restored
    // chat would lose them.
    crate::secret_requests::carry_lines_to_restored_session(transaction, from, to)
        .map_err(sql_error)?;
    crate::inbox_deliveries::carry_to_restored_session(transaction, from, to).map_err(sql_error)?;
    Ok(coordinator_moved)
}

/// Invalidates in-memory caches and repoints pending secret requests after a committed coordinator
/// carry (`carry_coordinator_in_transaction` or `no_project::upgrade::rekey_rows`).
pub fn finish_coordinator_carry(from: &SessionKey, to: &SessionKey) {
    if from == to {
        return;
    }
    super::remote_threads::note_remote_threads_written();
    crate::session_chat_resources::invalidate_session(&from.0, &from.1);
    crate::session_chat_resources::invalidate_session(&to.0, &to.1);
    crate::secret_requests::repoint_coordinator(&from.0, &from.1, &to.0, &to.1);
}

/// Moves the coordinator records of a closed session onto the session that restored it: its own
/// coordinator record (goal, instructions, memory), the threads it leads, its link when it was
/// a thread itself, the record of the guide it last read (playbook/guide_reads.rs `carry_guide_records`), and
/// its v2 rollout state (v2_rollout.rs `carry_rollout_records`). Neither its record, its guide
/// records, nor its rollout state move when the restored session already has a coordinator record
/// of its own.
///
/// CDXC:Coordinators 2026-10-16 WHY: Restore makes a new session and deletes the closed one, and the coordinator tables are keyed by session with no foreign key, so a restored coordinator came back as a plain session while its record and every thread link stayed on the deleted id: the sidebar showed no crown and no threads, and thread reports had nowhere to go.
/// SEE-ALSO: server/src/previous_session_restore.rs (what the restore carries over), server/src/server/previous_session_restore_http.rs (which calls this).
pub fn carry_coordinator_to_restored_session(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    let _threads_guard = super::records::CoordinatorThreadsWriteGuard::new();
    let _remote_threads_guard = super::remote_threads::RemoteThreadsWriteGuard::new();
    let transaction =
        Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(sql_error)?;
    carry_coordinator_in_transaction(&transaction, from, to, false)?;
    transaction.commit().map_err(sql_error)?;
    drop(_threads_guard);
    drop(_remote_threads_guard);
    finish_coordinator_carry(from, to);
    Ok(())
}
