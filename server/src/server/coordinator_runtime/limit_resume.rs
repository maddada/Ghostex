//! One line for the threads that went on after a usage limit, once they are ready.

use super::*;

/// How long a resumed-after-limit thread waits to coalesce with sibling threads resuming at the
/// same reset so the coordinator gets one grouped message instead of one per thread.
const LIMIT_RESUME_COALESCE_MS: i64 = 3_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ResumedThreadNotice {
    pub(super) key: SessionKey,
    pub(super) title: String,
    pub(super) global_ref: String,
}

#[derive(Clone, Debug)]
pub(super) struct PendingLimitResume {
    first_at: i64,
    pub(super) threads: Vec<ResumedThreadNotice>,
}

fn pending_limit_resumes(
) -> &'static std::sync::OnceLock<Mutex<HashMap<SessionKey, PendingLimitResume>>> {
    static PENDING: std::sync::OnceLock<Mutex<HashMap<SessionKey, PendingLimitResume>>> =
        std::sync::OnceLock::new();
    &PENDING
}

fn limit_resumes_map() -> &'static Mutex<HashMap<SessionKey, PendingLimitResume>> {
    pending_limit_resumes().get_or_init(|| Mutex::new(HashMap::new()))
}

/// Records that an open coordinator thread resumed automatically after its usage limit reset, so
/// its coordinator hears once (grouped if several threads resume together) as soon as the
/// coordinator can receive messages.
pub(crate) fn note_thread_resumed_after_limit(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
) {
    let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let Ok(Some(thread)) = coordinators::read_thread(db, project_id, session_id) else {
        return;
    };
    if thread.is_resolved() || thread.closed_with_coordinator_at.is_some() {
        return;
    }
    let coordinator = thread.coordinator_key();
    let title = session["title"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Thread")
        .to_string();
    let global_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        project_id,
        session_id,
    );
    let entry = ResumedThreadNotice {
        key: (project_id.to_string(), session_id.to_string()),
        title,
        global_ref,
    };
    if let Ok(mut pending) = limit_resumes_map().lock() {
        let batch = pending
            .entry(coordinator.clone())
            .or_insert_with(|| PendingLimitResume {
                first_at: now_ms(),
                threads: Vec::new(),
            });
        if !batch
            .threads
            .iter()
            .any(|existing| existing.key == entry.key)
        {
            batch.threads.push(entry);
        }
    }
    crate::server::request_report_retry(&coordinator);
}

pub(super) fn format_limit_resume_line(threads: &[ResumedThreadNotice]) -> String {
    match threads {
        [only] => format!(
            "Ghostex: your thread \"{}\" ({}) resumed after the usage-limit reset and is working again. Its report will arrive when it finishes.",
            only.title, only.global_ref,
        ),
        many => {
            let list = many
                .iter()
                .map(|thread| format!("\"{}\" ({})", thread.title, thread.global_ref))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "Ghostex: {} of your threads resumed after the usage-limit reset and are working again: {}. Their reports will arrive when they finish.",
                many.len(),
                list,
            )
        }
    }
}

pub(super) enum NoteOwner {
    SameCoordinator,
    MovedTo(SessionKey),
    UnownedOrResolved,
    DbError,
}

pub(super) fn live_note_owner(
    db: &rusqlite::Connection,
    thread: &QueuedNoteThread,
    expected: &SessionKey,
) -> NoteOwner {
    let current = match thread {
        QueuedNoteThread::Local((project_id, session_id)) => {
            match coordinators::read_thread(db, project_id, session_id) {
                Ok(Some(row)) if !row.is_resolved() && row.closed_with_coordinator_at.is_none() => {
                    Some(row.coordinator_key())
                }
                Ok(_) => None,
                Err(_) => return NoteOwner::DbError,
            }
        }
        QueuedNoteThread::Remote(key) => match coordinators::read_remote_thread(db, key) {
            Ok(Some(row)) if row.resolved_at.is_none() => Some(row.coordinator_key()),
            Ok(_) => None,
            Err(_) => return NoteOwner::DbError,
        },
    };
    match current {
        Some(owner) if owner == *expected => NoteOwner::SameCoordinator,
        Some(owner) => NoteOwner::MovedTo(owner),
        None => NoteOwner::UnownedOrResolved,
    }
}

pub(super) fn ready_limit_resume_lines(
    db: &rusqlite::Connection,
    now: i64,
) -> HashMap<SessionKey, Vec<ResumedThreadNotice>> {
    let wait_ms = coordinators::test_scaled(LIMIT_RESUME_COALESCE_MS);
    let thread_keys: Vec<SessionKey> = {
        let Ok(pending) = limit_resumes_map().lock() else {
            return HashMap::new();
        };
        if pending.is_empty() {
            return HashMap::new();
        }
        let mut keys = Vec::new();
        for batch in pending.values() {
            for thread in &batch.threads {
                if !keys.contains(&thread.key) {
                    keys.push(thread.key.clone());
                }
            }
        }
        keys
    };
    // Re-check live thread ownership outside the mutex so SQLite I/O never blocks other callers.
    let mut owners: HashMap<SessionKey, Option<SessionKey>> = HashMap::new();
    for key in thread_keys {
        if let Ok(record) = coordinators::read_thread(db, &key.0, &key.1) {
            let live_owner = record
                .filter(|row| !row.is_resolved() && row.closed_with_coordinator_at.is_none())
                .map(|row| row.coordinator_key());
            owners.insert(key, live_owner);
        }
    }
    let Ok(mut pending) = limit_resumes_map().lock() else {
        return HashMap::new();
    };
    let mut moved: Vec<(SessionKey, i64, ResumedThreadNotice)> = Vec::new();
    for (bucket_coord, batch) in pending.iter_mut() {
        let first_at = batch.first_at;
        let mut kept = Vec::with_capacity(batch.threads.len());
        for notice in std::mem::take(&mut batch.threads) {
            match owners.get(&notice.key) {
                Some(Some(owner)) if owner == bucket_coord => kept.push(notice),
                Some(Some(owner)) => moved.push((owner.clone(), first_at, notice)),
                Some(None) => {}
                None => kept.push(notice),
            }
        }
        batch.threads = kept;
    }
    for (new_coord, first_at, notice) in moved {
        let batch = pending
            .entry(new_coord)
            .or_insert_with(|| PendingLimitResume {
                first_at,
                threads: Vec::new(),
            });
        batch.first_at = batch.first_at.min(first_at);
        if !batch
            .threads
            .iter()
            .any(|existing| existing.key == notice.key)
        {
            batch.threads.push(notice);
        }
    }
    pending.retain(|_, batch| !batch.threads.is_empty());
    pending
        .iter()
        .filter(|(_, batch)| !batch.threads.is_empty() && now - batch.first_at >= wait_ms)
        .map(|(coordinator, batch)| (coordinator.clone(), batch.threads.clone()))
        .collect()
}

pub(super) fn requeue_limit_resume_threads(
    moved: Vec<(SessionKey, ResumedThreadNotice)>,
    now: i64,
) {
    let mut wake_coords = Vec::new();
    if let Ok(mut pending) = limit_resumes_map().lock() {
        for (new_coord, notice) in moved {
            let batch = pending
                .entry(new_coord.clone())
                .or_insert_with(|| PendingLimitResume {
                    first_at: now,
                    threads: Vec::new(),
                });
            if !batch
                .threads
                .iter()
                .any(|existing| existing.key == notice.key)
            {
                batch.threads.push(notice);
            }
            if !wake_coords.contains(&new_coord) {
                wake_coords.push(new_coord);
            }
        }
    }
    for coord in wake_coords {
        crate::server::request_report_retry(&coord);
    }
}

pub(super) fn ack_limit_resume_threads(coordinator: &SessionKey, delivered_keys: &[SessionKey]) {
    if let Ok(mut pending) = limit_resumes_map().lock() {
        let remove_entry = if let Some(batch) = pending.get_mut(coordinator) {
            batch
                .threads
                .retain(|thread| !delivered_keys.contains(&thread.key));
            batch.threads.is_empty()
        } else {
            false
        };
        if remove_entry {
            pending.remove(coordinator);
        }
    }
}
