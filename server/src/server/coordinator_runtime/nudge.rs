//! Nudges, and the report about a thread that sits idle.

use super::*;

/// The send ledger key of a quiet stretch's nudge, so a report retried after a failure does not
/// type the nudge again.
pub(super) fn nudge_send_key(due: &coordinators::StallDue) -> String {
    format!("nudge:{}", due.quiet_since)
}

/// The send ledger key of an idle stretch's nudge.
pub(super) fn idle_nudge_send_key(due: &coordinators::IdleDue) -> String {
    format!("idle-nudge:{}", due.since)
}

/// Sends a thread a nudge the way a coordinator's message goes (typed now, taken by a busy agent
/// at its next input boundary, a sleeping one woken for it), under a stable `sendRequestId` so a
/// retried report never types it twice.
pub(super) async fn send_nudge(
    state: &Arc<AppState>,
    memory: &Arc<Mutex<SupervisorMemory>>,
    key: &SessionKey,
    text: &str,
    ledger_key: String,
) -> std::result::Result<(), String> {
    // A bot's conversation (Hermes) takes no nudge (CDXC:Bots 2026-11-08, bot_projects.rs).
    let (checking, project_id) = (state.clone(), key.0.clone());
    let bot = tokio::task::spawn_blocking(move || {
        open_gxserver_database(&checking.paths).is_ok_and(|db| {
            crate::bot_projects::is_bot_conversation(
                &DomainRepository::new(&db, checking.metadata.server_id.as_str()),
                &project_id,
            )
        })
    })
    .await
    .unwrap_or(false);
    if bot {
        return Err("it is a bot's conversation, which Ghostex never nudges".to_string());
    }
    let send_request_id = memory
        .lock()
        .map(|mut memory| {
            memory
                .report_send_ids
                .entry((key.clone(), ledger_key))
                .or_insert_with(|| Uuid::new_v4().to_string())
                .clone()
        })
        .unwrap_or_else(|_| Uuid::new_v4().to_string());
    send_to_coordinator(state, key, text, &send_request_id)
        .await
        .map_err(|error| error.chars().take(200).collect())
}

/// Sends a quiet thread `nudge_message()` and starts the watch's grace for it.
pub(super) async fn nudge_thread(
    state: &Arc<AppState>,
    memory: &Arc<Mutex<SupervisorMemory>>,
    thread: &ThreadRecord,
    due: &coordinators::StallDue,
) -> std::result::Result<(), String> {
    let key = thread.key();
    let sent = send_nudge(
        state,
        memory,
        &key,
        &coordinators::nudge_message(),
        nudge_send_key(due),
    )
    .await;
    if sent.is_ok() {
        if let Ok(mut memory) = memory.lock() {
            if let Some(watch) = memory.stalls.get_mut(&key) {
                watch.note_nudged(now_ms());
            }
        }
    }
    sent
}

/// The idle watch of a thread whose turn ended and was reported: its report when one is due. A
/// thread that never reported counts from its start, so a first turn cut off (a crash, a restart
/// that lost its task) is watched too (CDXC:Coordinators 2026-11-29 in session_self_heal_runtime.rs).
pub(super) fn idle_wait_report(
    db: &rusqlite::Connection,
    memory: &mut SupervisorMemory,
    thread: &ThreadRecord,
    session: &Value,
    turn_open: bool,
    resting: bool,
    told: &mut Option<HashSet<SessionKey>>,
    now: i64,
) -> Option<ReportKind> {
    let since = parse_iso_ms_opt(
        thread
            .reported_at
            .as_deref()
            .unwrap_or(thread.created_at.as_str()),
    )?;
    let key = thread.key();
    // A later report means a later turn ended: its idle clock starts there. A watch that starts
    // (a new stretch, or the first tick after a restart) picks up the rounds the thread's row kept.
    if memory
        .idle_waits
        .get(&key)
        .is_none_or(|watch| watch.since() != since)
    {
        let saved = coordinators::read_idle_progress(db, &thread.project_id, &thread.session_id)
            .ok()
            .flatten();
        let fresh = saved.as_ref().is_none_or(|saved| saved.since != since);
        let mut watch = coordinators::IdleWatch::resume(since, saved);
        // Its start may be long ago: its rounds count from the first time it is seen idle, so its
        // first report is round one with its nudge, never "still idle after the nudge" at once.
        if fresh && thread.reported_at.is_none() {
            watch.hold(now);
        }
        memory.idle_waits.insert(key.clone(), watch);
    }
    let answered = memory
        .turns
        .get(&key)
        .is_some_and(|turn| turn.answered_job_reminder);
    let watch = memory.idle_waits.get_mut(&key)?;
    // Its Claude cloud subworkers work, and Ghostex wakes it when they are done
    // (claude_cloud/subworker.rs): nothing to nudge, and the idle clock starts after.
    if resting {
        watch.hold(now);
        return None;
    }
    let mut due = watch.observe(session, thread, turn_open, answered, now);
    // A worker that tells its coordinator itself is not judged by the words of its last message: it
    // named its wait, or was asked (coordinators/worker_words.rs). Its clock stands meanwhile, so
    // no red dot comes of it either.
    if matches!(
        watch.reason(),
        Some(
            coordinators::IdleWaitReason::SaidWaiting
                | coordinators::IdleWaitReason::SaidCarryingOn
        )
    ) && told
        .get_or_insert_with(|| coordinators::threads_told(db, coordinators::TELL_COMMAND))
        .contains(&key)
    {
        watch.hold(now);
        due = None;
    }
    if let Some(progress) = watch.unsaved() {
        if coordinators::save_idle_progress(db, &thread.project_id, &thread.session_id, progress)
            .is_ok()
        {
            watch.note_saved(progress);
        }
    }
    due.map(|due| ReportKind::IdleWaiting { due })
}

/// BLOCKING. A thread's session row as it is now.
pub(super) fn fresh_session(state: &AppState, thread: &ThreadRecord) -> Option<Value> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    repository
        .get_session(&thread.project_id, &thread.session_id)
        .ok()
        .flatten()
}

/// Whether a thread still sits between turns (not working, not waiting on someone), read again
/// right before its idle report goes out.
pub(super) fn still_idle(state: &AppState, thread: &ThreadRecord) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Some(session) = repository
        .get_session(&thread.project_id, &thread.session_id)
        .ok()
        .flatten()
    else {
        return false;
    };
    let as_run = ThreadProgress {
        resolved: false,
        has_run: true,
    };
    matches!(
        // The supervisor's own transcript reading counts: a turn its hooks missed is a new turn.
        coordinators::classify_thread_live(Some(&session), as_run, &crate::presentation::now_iso(),),
        ThreadState::Finished | ThreadState::Sleeping
    )
}
