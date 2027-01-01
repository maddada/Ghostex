//! Closing a coordinator closes the threads open under it, and restoring it brings them back.

use rusqlite::{params, Connection};

use super::records::{list_threads_for, now_iso, sql_error, SessionKey, ThreadRecord};
use super::remote_threads::{list_remote_threads_for, RemoteThreadKey};
use crate::domain::{DomainRepository, DomainStateError};
use crate::presentation::effective_lifecycle_state;

/// The threads of a coordinator that are open in the sidebar, Done ones included: a session that
/// is running or asleep. These are the ones closing the coordinator closes, and the ones the close
/// confirmation counts (CDXC:Coordinators 2026-12-05 DECISION in server/coordinator_close.rs).
pub fn threads_open_under(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) -> Result<Vec<ThreadRecord>, DomainStateError> {
    Ok(list_threads_for(db, &coordinator.0, &coordinator.1)?
        .into_iter()
        .filter(|thread| thread.key() != *coordinator)
        .filter(|thread| {
            repository
                .get_session(&thread.project_id, &thread.session_id)
                .ok()
                .flatten()
                .is_some_and(|session| {
                    matches!(
                        effective_lifecycle_state(&session).as_str(),
                        "running" | "sleeping"
                    )
                })
        })
        .collect())
}

/// The threads open under a coordinator that are still mid-turn (working, or waiting on an
/// answer): the ones closing the coordinator would stop. A Done thread still running counts too.
///
/// CDXC:Coordinators 2026-12-10 FIX:
/// GitHub #1554: a main coordinator ran `ghostex coordinator resolve` on a project coordinator on another computer after each report, which closed its session and, by the 2026-12-05 close rule (server/coordinator_close.rs), every thread it had started, mid-command, five times overnight with no warning. Resolving (Mark Thread Done included) now refuses to close a coordinator's session while any of these is running and names them; `--force` closes it anyway and lists the threads it stopped. Closing a coordinator from its own Close still takes its threads with it.
/// SEE-ALSO: server/src/coordinators/endpoint.rs (`setCoordinatorThreadResolved`, `readCoordinatorRunningThreads`), server/src/ghostex_cli/coordinator/threads.rs (`set_resolved`, its check on another computer).
pub fn running_threads_under(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) -> Result<Vec<ThreadRecord>, DomainStateError> {
    let now = now_iso();
    Ok(threads_open_under(db, repository, coordinator)?
        .into_iter()
        .filter(|thread| {
            let session = repository
                .get_session(&thread.project_id, &thread.session_id)
                .ok()
                .flatten();
            let progress = super::state::ThreadProgress {
                resolved: false,
                ..super::state::ThreadProgress::of(thread)
            };
            matches!(
                super::live::classify_thread_live(session.as_ref(), progress, &now),
                super::state::ThreadState::Working | super::state::ThreadState::Waiting
            )
        })
        .collect())
}

/// Marks a thread as closed by its coordinator's close, so the restore brings it back (when it is
/// not done) and the supervisor leaves it alone until then.
pub fn mark_thread_closed_with_coordinator(
    db: &Connection,
    thread: &SessionKey,
) -> Result<(), DomainStateError> {
    let timestamp = now_iso();
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads SET closedWithCoordinatorAt = ?3, updatedAt = ?3
        WHERE projectId = ?1 AND sessionId = ?2
        "#,
            params![thread.0, thread.1, timestamp],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        super::records::note_coordinator_threads_written();
    }
    Ok(())
}

/// The threads the coordinator's last close took with it that are still not done: the ones its
/// restore brings back. The marks stay until `clear_threads_closed_with_coordinator`, so the
/// supervisor does not report them closed while the restore is still bringing them back.
pub fn threads_closed_with_coordinator(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<Vec<ThreadRecord>, DomainStateError> {
    Ok(list_threads_for(db, &coordinator.0, &coordinator.1)?
        .into_iter()
        .filter(|thread| thread.closed_with_coordinator_at.is_some() && !thread.is_resolved())
        .collect())
}

/// Clears every mark under the coordinator once its restore is done; a thread the restore could
/// not bring back is then reported to the coordinator as closed, like any other.
pub fn clear_threads_closed_with_coordinator(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<(), DomainStateError> {
    clear_threads_closed_with_coordinator_except(db, coordinator, &[])
}

/// Like [`clear_threads_closed_with_coordinator`], keeping the `closedWithCoordinatorAt` mark on
/// any thread in `retain` whose state could not be checked due to a database checkout/read failure.
pub fn clear_threads_closed_with_coordinator_except(
    db: &Connection,
    coordinator: &SessionKey,
    retain: &[SessionKey],
) -> Result<(), DomainStateError> {
    if retain.is_empty() {
        let changed = db
            .execute(
                r#"
            UPDATE coordinator_threads SET closedWithCoordinatorAt = NULL
            WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2
              AND closedWithCoordinatorAt IS NOT NULL
            "#,
                params![coordinator.0, coordinator.1],
            )
            .map_err(sql_error)?;
        if changed > 0 {
            super::records::note_coordinator_threads_written();
        }
        return Ok(());
    }
    for thread in list_threads_for(db, &coordinator.0, &coordinator.1)? {
        if thread.closed_with_coordinator_at.is_none() || retain.contains(&thread.key()) {
            continue;
        }
        let changed = db
            .execute(
                r#"
            UPDATE coordinator_threads SET closedWithCoordinatorAt = NULL
            WHERE projectId = ?1 AND sessionId = ?2
              AND closedWithCoordinatorAt IS NOT NULL
            "#,
                params![thread.project_id, thread.session_id],
            )
            .map_err(sql_error)?;
        if changed > 0 {
            super::records::note_coordinator_threads_written();
        }
    }
    Ok(())
}

/// The coordinator's threads on other computers, Done ones included: the ones closing it asks
/// their own computers to close (server/coordinator_close.rs).
pub fn remote_threads_under(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<Vec<RemoteThreadKey>, DomainStateError> {
    Ok(list_remote_threads_for(db, coordinator)?
        .into_iter()
        .map(|thread| thread.key())
        .collect())
}

/// Marks a thread on another computer as closed by its coordinator's close, so the restore wakes
/// it when it is not done.
pub fn mark_remote_thread_closed_with_coordinator(
    db: &Connection,
    thread: &RemoteThreadKey,
) -> Result<(), DomainStateError> {
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_remote_threads SET closedWithCoordinatorAt = ?4
        WHERE serverId = ?1 AND projectId = ?2 AND sessionId = ?3
        "#,
            params![thread.0, thread.1, thread.2, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        super::remote_threads::note_remote_threads_written();
    }
    Ok(())
}

/// The coordinator's threads on other computers that its last close took with it and that are
/// still not done (the ones its restore wakes), clearing every mark under it.
pub fn take_remote_threads_closed_with_coordinator(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<Vec<RemoteThreadKey>, DomainStateError> {
    let mut statement = db
        .prepare(
            r#"
            SELECT serverId, projectId, sessionId FROM coordinator_remote_threads
            WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2
              AND closedWithCoordinatorAt IS NOT NULL AND resolvedAt IS NULL
            "#,
        )
        .map_err(sql_error)?;
    let threads = statement
        .query_map(params![coordinator.0, coordinator.1], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<RemoteThreadKey>, _>>()
        .map_err(sql_error)?;
    let cleared = db
        .execute(
            r#"
        UPDATE coordinator_remote_threads SET closedWithCoordinatorAt = NULL
        WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2
          AND closedWithCoordinatorAt IS NOT NULL
        "#,
            params![coordinator.0, coordinator.1],
        )
        .map_err(sql_error)?;
    if cleared > 0 {
        super::remote_threads::note_remote_threads_written();
    }
    Ok(threads)
}
