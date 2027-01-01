//! Delivers what is due to one coordinator.

use super::*;

enum DeliveryReplyRead {
    Ready(
        crate::notification_feed::body::FinishedTurnReply,
        Vec<String>,
    ),
    /// The OpenCode file does not hold the turn's end yet: put this report off, with the thread's
    /// `observed_working` mark kept.
    DeferOpenCodeMirror,
}

/// Reads a finished thread's reply from disk. An OpenCode thread's file is taken only once a read
/// that began after the turn's end is in it (`opencode_file`): before that even a new reply in it
/// can be an interim line, and settling it would drop the real one. The read is the background
/// refresher's, so this never holds the coordinator's `in_flight` slot on OpenCode.
fn read_finished_turn_reply_for_delivery(
    session: &Value,
    key: &SessionKey,
    reported_ms: Option<i64>,
    since_ms: Option<i64>,
    cut_off: bool,
) -> DeliveryReplyRead {
    use crate::notification_feed::body::{
        finished_turn_reply_local, unreported_earlier_turns_local, FinishedTurnReply,
    };
    match opencode_file(session, key, reported_ms.or(since_ms), cut_off) {
        OpenCodeFile::Pending => return DeliveryReplyRead::DeferOpenCodeMirror,
        // Its earlier turns stay unreported with it (`OpenCodeSettlement::Unread`).
        OpenCodeFile::GaveUp => {
            return DeliveryReplyRead::Ready(FinishedTurnReply::Unreadable, Vec::new())
        }
        OpenCodeFile::Current => {}
    }
    let reply = finished_turn_reply_local(session, reported_ms);
    let earlier = since_ms
        .map(|since| unreported_earlier_turns_local(session, since))
        .unwrap_or_default();
    DeliveryReplyRead::Ready(reply, earlier)
}

#[cfg(test)]
pub(in crate::server) fn delivery_reply_status_for_test(
    session: &Value,
    key: &SessionKey,
    reported_ms: Option<i64>,
    since_ms: Option<i64>,
    cut_off: bool,
) -> Option<crate::notification_feed::body::FinishedTurnReply> {
    match read_finished_turn_reply_for_delivery(session, key, reported_ms, since_ms, cut_off) {
        DeliveryReplyRead::Ready(reply, _) => Some(reply),
        DeliveryReplyRead::DeferOpenCodeMirror => None,
    }
}

#[crate::one_copy]
pub(super) async fn deliver(
    state: Arc<AppState>,
    memory: Arc<Mutex<SupervisorMemory>>,
    delivery: Delivery,
) {
    let round_started = now_ms();
    let coordinator = delivery.coordinator.clone();
    // CDXC:Coordinators 2026-10-04 WHY: closing a thread and then its coordinator a second apart let a tick queue the thread's "closed" report while the coordinator was still open, and sending it woke the closed coordinator back up. The coordinator is checked again right before sending; a report for a closed one waits until it is resumed.
    let open_state = state.clone();
    let open_key = coordinator.clone();
    let coordinator_open =
        tokio::task::spawn_blocking(move || coordinator_is_open(&open_state, &open_key))
            .await
            .unwrap_or(false);
    let mut failed = false;
    let mut delivered_any = false;
    let mut unattempted_notes: Vec<QueuedCoordinatorNote> = Vec::new();
    let mut unattempted_seqs: HashMap<SessionKey, u64> = HashMap::new();
    if !coordinator_open && delivery.back_line.is_some() {
        // A closed coordinator hears its threads' reports when it is resumed; news of an outage
        // that ended is stale by then.
        if let Ok(mut memory) = memory.lock() {
            memory.back_lines.remove(&coordinator);
        }
    }
    if !coordinator_open && !delivery.limit_resume_threads.is_empty() {
        let keys: Vec<SessionKey> = delivery
            .limit_resume_threads
            .iter()
            .map(|thread| thread.key.clone())
            .collect();
        let check_state = state.clone();
        let expected = coordinator.clone();
        let candidates = delivery.limit_resume_threads.clone();
        let moved = tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&check_state.paths) else {
                return Vec::new();
            };
            candidates
                .into_iter()
                .filter_map(|notice| {
                    let row =
                        coordinators::read_thread(&db, &notice.key.0, &notice.key.1).ok()??;
                    if row.is_resolved() || row.closed_with_coordinator_at.is_some() {
                        return None;
                    }
                    let owner = row.coordinator_key();
                    (owner != expected).then_some((owner, notice))
                })
                .collect()
        })
        .await
        .unwrap_or_default();
        ack_limit_resume_threads(&coordinator, &keys);
        if !moved.is_empty() {
            requeue_limit_resume_threads(moved, now_ms());
        }
    }
    if let Some(line) = delivery.back_line.filter(|_| coordinator_open) {
        let ledger_key = (coordinator.clone(), line.clone());
        let send_request_id = memory
            .lock()
            .map(|mut memory| {
                memory
                    .report_send_ids
                    .entry(ledger_key.clone())
                    .or_insert_with(|| Uuid::new_v4().to_string())
                    .clone()
            })
            .unwrap_or_else(|_| Uuid::new_v4().to_string());
        match send_to_coordinator(&state, &coordinator, &line, &send_request_id).await {
            Ok(()) => {
                delivered_any = true;
                if let Ok(mut memory) = memory.lock() {
                    memory.report_send_ids.remove(&ledger_key);
                    memory.back_lines.remove(&coordinator);
                }
            }
            Err(_) => failed = true,
        }
    }
    if !failed && coordinator_open && !delivery.limit_resume_threads.is_empty() {
        let check_state = state.clone();
        let expected = coordinator.clone();
        let candidates = delivery.limit_resume_threads;
        let checked = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&check_state.paths).ok()?;
            let mut still_mine = Vec::new();
            let mut moved = Vec::new();
            let mut stale_keys = Vec::new();
            for notice in candidates {
                match coordinators::read_thread(&db, &notice.key.0, &notice.key.1) {
                    Ok(Some(row))
                        if !row.is_resolved() && row.closed_with_coordinator_at.is_none() =>
                    {
                        let owner = row.coordinator_key();
                        if owner == expected {
                            still_mine.push(notice);
                        } else {
                            stale_keys.push(notice.key.clone());
                            moved.push((owner, notice));
                        }
                    }
                    Ok(_) => stale_keys.push(notice.key),
                    Err(_) => return None,
                }
            }
            Some((still_mine, moved, stale_keys))
        })
        .await
        .ok()
        .flatten();
        match checked {
            None => failed = true,
            Some((still_mine, moved, stale_keys)) => {
                if !stale_keys.is_empty() {
                    ack_limit_resume_threads(&coordinator, &stale_keys);
                }
                if !moved.is_empty() {
                    requeue_limit_resume_threads(moved, now_ms());
                }
                if !still_mine.is_empty() {
                    let line = format_limit_resume_line(&still_mine);
                    let keys: Vec<SessionKey> =
                        still_mine.iter().map(|thread| thread.key.clone()).collect();
                    let ledger_key = (coordinator.clone(), line.clone());
                    let send_request_id = memory
                        .lock()
                        .map(|mut memory| {
                            memory
                                .report_send_ids
                                .entry(ledger_key.clone())
                                .or_insert_with(|| Uuid::new_v4().to_string())
                                .clone()
                        })
                        .unwrap_or_else(|_| Uuid::new_v4().to_string());
                    match send_to_coordinator(&state, &coordinator, &line, &send_request_id).await {
                        Ok(()) => {
                            delivered_any = true;
                            if let Ok(mut memory) = memory.lock() {
                                memory.report_send_ids.remove(&ledger_key);
                            }
                            ack_limit_resume_threads(&coordinator, &keys);
                        }
                        Err(_) => failed = true,
                    }
                }
            }
        }
    }
    let items = if coordinator_open && !failed {
        delivery.items
    } else {
        for item in delivery.items {
            push_unattempted(item, &mut unattempted_notes, &mut unattempted_seqs);
        }
        Vec::new()
    };
    // CDXC:Coordinators 2026-11-11 FIX:
    // GitHub #554 ("One failed report blocks every later report"): the round stopped at the first report that failed to send, so a report that keeps failing on its own held back every other thread's report to that coordinator for good. A failure now skips only that report; the round tries the next one, and stops at a second failure in a row, which says the coordinator itself is not taking messages (no point paying for every report's send then). The failed one is tried again on the next round, as before.
    let mut failed_in_a_row = 0usize;
    let mut pending_batch: Vec<BatchedPostCompactionItem> = Vec::new();
    let batch_enabled = delivery.batch_updates && items.len() >= 2;
    let mut item_iter = items.into_iter();
    while let Some(item) = item_iter.next() {
        let (report_seq, report) = match item {
            DeliveryItem::Note(note) => {
                let owner = {
                    let check_state = state.clone();
                    let note_thread = note.thread.clone();
                    let expected = coordinator.clone();
                    tokio::task::spawn_blocking(move || {
                        match open_gxserver_database(&check_state.paths) {
                            Ok(db) => live_note_owner(&db, &note_thread, &expected),
                            Err(_) => NoteOwner::DbError,
                        }
                    })
                    .await
                    .unwrap_or(NoteOwner::DbError)
                };
                match owner {
                    NoteOwner::SameCoordinator => {}
                    NoteOwner::MovedTo(new_coord) => {
                        if let Ok(mut memory) = memory.lock() {
                            memory.compactions.reroute_note(&new_coord, note);
                        }
                        crate::server::request_report_retry(&new_coord);
                        continue;
                    }
                    NoteOwner::UnownedOrResolved => continue,
                    NoteOwner::DbError => {
                        unattempted_notes.push(note);
                        failed = true;
                        failed_in_a_row += 1;
                        if failed_in_a_row >= 2 {
                            break;
                        }
                        continue;
                    }
                }
                // Re-check that coordinator is still open and not retired right before sending so
                // a late note never wakes a closed/retired copy; reroute if a verified successor
                // took over mid-round.
                let live_target = {
                    let check_state = state.clone();
                    let cur = coordinator.clone();
                    tokio::task::spawn_blocking(move || {
                        resolve_live_report_target(&check_state, &cur)
                    })
                    .await
                    .ok()
                    .flatten()
                };
                let Some(send_target) = live_target else {
                    unattempted_notes.push(note);
                    break;
                };
                if batch_enabled {
                    pending_batch.push(BatchedPostCompactionItem::Note(note));
                    continue;
                }
                match send_to_coordinator(
                    &state,
                    &send_target,
                    &note.message,
                    &note.send_request_id,
                )
                .await
                {
                    Ok(()) => {
                        delivered_any = true;
                        failed_in_a_row = 0;
                    }
                    Err(_) => {
                        unattempted_notes.push(note);
                        failed = true;
                        failed_in_a_row += 1;
                        if failed_in_a_row >= 2 {
                            break;
                        }
                    }
                }
                continue;
            }
            DeliveryItem::Report { seq, report } => (seq, report),
        };
        let can_batch_report = batch_enabled
            && matches!(report.kind, ReportKind::Finished { cut_off: false })
            && memory
                .lock()
                .is_ok_and(|memory| !super::supervise::is_urgent_report(&report, &memory.turns));
        // Flush ready updates in order before sending an urgent report or a different kind of update.
        if !pending_batch.is_empty() && !can_batch_report {
            let (batch_delivered, batch_failed) = flush_post_compaction_batch(
                &state,
                &memory,
                &coordinator,
                &mut pending_batch,
                &mut unattempted_notes,
                &mut unattempted_seqs,
            )
            .await;
            if batch_delivered {
                delivered_any = true;
                failed_in_a_row = 0;
            }
            if batch_failed {
                failed = true;
                failed_in_a_row += 1;
                if failed_in_a_row >= 2 {
                    push_unattempted(
                        DeliveryItem::Report {
                            seq: report_seq,
                            report,
                        },
                        &mut unattempted_notes,
                        &mut unattempted_seqs,
                    );
                    break;
                }
            }
        }
        if let ReportKind::Waiting { key, .. } = &report.kind {
            let (check_state, thread, key) = (state.clone(), report.thread.clone(), key.clone());
            let waits =
                tokio::task::spawn_blocking(move || still_waits_on(&check_state, &thread, &key))
                    .await
                    .unwrap_or(true);
            if !waits {
                continue;
            }
        }
        // A stall report worded on the tick is dropped when the transcript moved since; its first
        // round nudges the thread before the coordinator hears of it.
        let mut stall_last_row = None;
        let mut stall_nudge = None;
        // Quiet reports can wait behind another delivery. Never mute a real result
        // or cut-off turn. Those end the wait and take the usual recovery path.
        if matches!(
            &report.kind,
            ReportKind::Stalled { .. } | ReportKind::IdleWaiting { .. }
        ) && coordinators::task_wait::detail(
            &report.thread.project_id,
            &report.thread.session_id,
        )
        .is_some()
        {
            continue;
        }
        if let ReportKind::Stalled { due } = &report.kind {
            if crate::session_self_heal::daemon_lost(
                &report.thread.project_id,
                &report.thread.session_id,
            ) {
                continue;
            }
            let (check_state, thread) = (state.clone(), report.thread.clone());
            let (seen, quiet_since) = (due.transcript_seen, due.quiet_since);
            // The session as it is now, not as the tick saw it: a reload in between changes its
            // transcript and its launch stamp.
            let row = tokio::task::spawn_blocking(move || {
                fresh_session(&check_state, &thread)
                    .and_then(|session| coordinators::stall_last_row(&session, seen, quiet_since))
            })
            .await
            .ok()
            .flatten();
            match row {
                Some(row) => stall_last_row = row,
                None => continue,
            }
            if due.round == 1 {
                let allow_heal = heal_allowed(&state, &report.thread).await;
                if allow_heal {
                    stall_nudge = Some(nudge_thread(&state, &memory, &report.thread, due).await);
                }
            }
        }
        // An idle report is dropped when the thread started a turn since; its first round nudges
        // the thread (which wakes a sleeping one) before the coordinator hears of it.
        if matches!(
            report.kind,
            ReportKind::IdleWaiting { .. } | ReportKind::WithoutAWord { .. }
        ) {
            let (check_state, thread) = (state.clone(), report.thread.clone());
            let idle = tokio::task::spawn_blocking(move || still_idle(&check_state, &thread))
                .await
                .unwrap_or(true);
            if !idle {
                continue;
            }
        }
        if let ReportKind::IdleWaiting { due } = &report.kind {
            if due.round == 1 {
                let allow_heal = heal_allowed(&state, &report.thread).await;
                if allow_heal {
                    stall_nudge = Some(
                        send_nudge(
                            &state,
                            &memory,
                            &report.thread.key(),
                            due.reason.nudge_message(),
                            idle_nudge_send_key(due),
                        )
                        .await,
                    );
                }
            }
        }
        let thread_ref = report.sender.global_ref.clone();
        let mut saved_queued_replies: Vec<String> = memory
            .lock()
            .ok()
            .and_then(|memory| {
                memory
                    .compaction_queued_replies
                    .get(&report.thread.key())
                    .cloned()
            })
            .unwrap_or_default();
        let saved_queued_count = saved_queued_replies.len();
        // Whether this worker tells its coordinator itself (coordinators/worker_words.rs).
        let mut tells = false;
        // Why the thread can't go on, when its turn ended on a refused request.
        let mut stuck: Option<String> = None;
        let (body, finished_text) = match &report.kind {
            ReportKind::Finished { cut_off } => {
                use crate::notification_feed::body::FinishedTurnReply;
                match turn_failure(&state, &memory, &report.thread).await {
                    TurnFailure::InHand => continue,
                    TurnFailure::Stuck(reason) => {
                        stuck = Some(reason);
                        change_words(&state, &report.thread.key(), coordinators::note_turn_failed)
                            .await;
                    }
                    TurnFailure::None => {}
                }
                let session = report.session.clone();
                let reported_ms = report
                    .thread
                    .reported_at
                    .as_deref()
                    .and_then(parse_iso_ms_opt);
                // Turns that ended since the last report count from the thread's start when it has
                // never reported.
                let since_ms = reported_ms.or_else(|| parse_iso_ms_opt(&report.thread.created_at));
                // A reply we already forwarded is not this turn's report.
                let is_cut_off = *cut_off;
                let read_key = report.thread.key();
                let initial_read = tokio::task::spawn_blocking(move || {
                    let Some(session) = session.as_ref() else {
                        return Some(DeliveryReplyRead::Ready(
                            FinishedTurnReply::Unreadable,
                            Vec::new(),
                        ));
                    };
                    Some(read_finished_turn_reply_for_delivery(
                        session,
                        &read_key,
                        reported_ms,
                        since_ms,
                        is_cut_off,
                    ))
                })
                .await
                .unwrap_or(None);
                let (mut reply, mut unreported_earlier) = match initial_read {
                    Some(DeliveryReplyRead::DeferOpenCodeMirror) => continue,
                    Some(DeliveryReplyRead::Ready(r, earlier)) => (Some(r), earlier),
                    None => (None, Vec::new()),
                };
                // CDXC:Coordinators 2026-12-18 DECISION (Q1125 `quieter-worker-wakes`):
                // 5 of 46 wakes on Ghostex PM v2 were "final message could not be read" because
                // `deliver()` read a stale session snapshot once right after `FINISH_STABILITY_MS`
                // while Claude/Codex was still flushing its final text row (or starting its next
                // turn). Retry up to twice with a fresh SQLite session read after short sleeps,
                // aborting cleanly if the thread went back to Working.
                if !*cut_off && matches!(reply, None | Some(FinishedTurnReply::Unreadable)) {
                    let mut restarted_working = false;
                    let mut deferred_mirror = false;
                    for delay_ms in [1_000_i64, 2_000_i64] {
                        tokio::time::sleep(Duration::from_millis(
                            coordinators::test_scaled(delay_ms).max(0) as u64,
                        ))
                        .await;
                        let (retry_state, retry_thread) = (state.clone(), report.thread.clone());
                        let (still_working, retried_read) =
                            tokio::task::spawn_blocking(move || {
                                let Some(fresh) = fresh_session(&retry_state, &retry_thread) else {
                                    return (false, None);
                                };
                                let now = coordinators::now_iso();
                                let working = coordinators::classify_thread_live(
                                    Some(&fresh),
                                    coordinators::ThreadProgress::of(&retry_thread),
                                    &now,
                                ) == ThreadState::Working;
                                if working {
                                    return (true, None);
                                }
                                // Turns whose text was not flushed at the first read ride along
                                // too, or settling this report would skip them for good.
                                let read = read_finished_turn_reply_for_delivery(
                                    &fresh,
                                    &retry_thread.key(),
                                    reported_ms,
                                    since_ms,
                                    false,
                                );
                                (false, Some(read))
                            })
                            .await
                            .unwrap_or((false, None));
                        if still_working {
                            restarted_working = true;
                            break;
                        }
                        match retried_read {
                            Some(DeliveryReplyRead::DeferOpenCodeMirror) => {
                                deferred_mirror = true;
                                break;
                            }
                            Some(DeliveryReplyRead::Ready(retried, retried_earlier))
                                if matches!(
                                    retried,
                                    FinishedTurnReply::New(_) | FinishedTurnReply::AlreadyReported
                                ) =>
                            {
                                reply = Some(retried);
                                for text in retried_earlier {
                                    if !unreported_earlier.contains(&text) {
                                        unreported_earlier.push(text);
                                    }
                                }
                                break;
                            }
                            _ => {}
                        }
                    }
                    if restarted_working || deferred_mirror {
                        continue;
                    }
                }
                // GitHub #1525 (CDXC in coordinators/earlier_turns.rs): a turn that ended moments
                // before this one rides along with this report instead of being lost.
                for text in unreported_earlier {
                    if !saved_queued_replies.contains(&text) {
                        saved_queued_replies.push(text);
                    }
                }
                // GitHub #748 (CDXC in notification_feed/body.rs): no turn ended since the last
                // report, so there is nothing to report; the mark that queued it is cleared, only
                // while no report was recorded meanwhile, so the next tick does not queue it again.
                if !*cut_off
                    && stuck.is_none()
                    && saved_queued_replies.is_empty()
                    && matches!(reply, Some(FinishedTurnReply::AlreadyReported))
                {
                    let (settle_state, thread) = (state.clone(), report.thread.clone());
                    forget_opencode_wait(&thread.key());
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Ok(db) = open_gxserver_database(&settle_state.paths) {
                            let _ = coordinators::clear_thread_observed_working_since_report(
                                &db,
                                &thread.project_id,
                                &thread.session_id,
                                thread.reported_at.as_deref(),
                            );
                        }
                    })
                    .await;
                    let _ = state.logger.log_routine(
                        crate::logging::DiagnosticLogScenario::ServerLifecycle,
                        GxserverLogInput {
                            level: LogLevel::Info,
                            event: "coordinatorReportAlreadyDelivered".to_string(),
                            server_id: Some(state.metadata.server_id.clone()),
                            request_id: None,
                            client: None,
                            duration_ms: None,
                            error: None,
                            details: Some(json!({
                                "coordinatorProjectId": coordinator.0,
                                "coordinatorSessionId": coordinator.1,
                                "threadSessionId": report.thread.session_id,
                                "reportedAt": report.thread.reported_at,
                            })),
                        },
                    );
                    continue;
                }
                let message = match reply {
                    Some(FinishedTurnReply::New(text)) => Some(text),
                    _ => None,
                };
                let (v2_state, v2_coord) = (state.clone(), coordinator.clone());
                let coordinator_is_v2 = tokio::task::spawn_blocking(move || {
                    open_gxserver_database(&v2_state.paths)
                        .map(|db| coordinators::is_coordinator_v2(&db, &v2_coord))
                        .unwrap_or(false)
                })
                .await
                .unwrap_or(false);
                // A stuck worker can't answer a question about its word: its coordinator is woken.
                if coordinator_is_v2 && !*cut_off && stuck.is_none() {
                    let (told_state, told_thread) = (state.clone(), report.thread.key());
                    tells = tokio::task::spawn_blocking(move || {
                        open_gxserver_database(&told_state.paths).is_ok_and(|db| {
                            coordinators::thread_was_told(
                                &db,
                                &told_thread,
                                coordinators::TELL_COMMAND,
                            )
                        })
                    })
                    .await
                    .unwrap_or(false);
                }
                let hold_check = |text: &str| {
                    // What such a worker's turn means is settled below, not read from its words.
                    if tells {
                        false
                    } else if coordinator_is_v2 {
                        coordinators::should_hold_finished_report_v2(text, &report.thread)
                    } else {
                        coordinators::should_hold_finished_report(text, &report.thread)
                    }
                };
                // A page the thread published with `ghostex show` but has not reached the
                // coordinator yet is forwarded below, and an `item done` (with or without --wake)
                // reaches its wake and waiter checks below; a held reply would leave them behind
                // until the thread's next real report.
                let v2_must_deliver = coordinator_is_v2
                    && (coordinators::peek_thread_turn_needs_delivery(&report.thread.key()) || {
                        let (pages_state, pages_thread) = (state.clone(), report.thread.clone());
                        tokio::task::spawn_blocking(move || {
                            !unforwarded_published_page_ids(
                                &pages_state,
                                &pages_thread.project_id,
                                &pages_thread.session_id,
                            )
                            .is_empty()
                        })
                        .await
                        .unwrap_or(false)
                    });
                let answered_reminder = memory.lock().is_ok_and(|memory| {
                    memory
                        .turns
                        .get(&report.thread.key())
                        .is_some_and(|turn| turn.answered_reminder)
                });
                let rests_on_cloud = rests_on_cloud(&state, &report.thread).await;
                let hold_check = |text: &str| {
                    !v2_must_deliver
                        && !tells
                        && (hold_check(text)
                            // Its cloud subworkers still work, so this turn is not the result
                            // (claude_cloud/subworker.rs).
                            || (rests_on_cloud && !coordinators::report_needs_user_or_blocked(text))
                            || (answered_reminder
                                && coordinators::reminder_answer_has_nothing_new(text)))
                };
                let earlier_for_hold =
                    earlier_queued_replies(&saved_queued_replies, message.as_deref());
                let has_real_earlier = earlier_for_hold.iter().any(|text| !hold_check(text));
                let slow_retry = report
                    .session
                    .as_ref()
                    .and_then(crate::accounts::api_errors::slow_retry_note);
                // A GBot's chat working on work handed to it says whose report it is ("Researcher
                // reports on A12"), server/src/gbots/assign.rs.
                let (heading_state, heading_key) = (state.clone(), report.thread.key());
                let heading = tokio::task::spawn_blocking(move || {
                    crate::gbots::assignment_report_heading(
                        &heading_state,
                        &heading_key.0,
                        &heading_key.1,
                    )
                })
                .await
                .ok()
                .flatten();
                // GitHub #809 (CDXC in coordinators/held_reports.rs): hold in-between turns that
                // carry no result so they ride along with the thread's next real report instead of
                // waking the coordinator. On v2 (Q1125 `quieter-worker-wakes`), also hold mid-work
                // `In progress` / `Kicked off` worker replies into the passive digest & In progress
                // row when they carry no blocker/error/Needs-you. Never hold when an earlier
                // compaction-queued turn carried a real result.
                if !*cut_off
                    && !has_real_earlier
                    && slow_retry.is_none()
                    && stuck.is_none()
                    && heading.is_none()
                    && message.as_deref().is_some_and(|text| {
                        hold_check(text) && !crate::visual_pages::has_page_blocks(text)
                    })
                {
                    let held_text = message.unwrap_or_default();
                    let held_at = now_ms();
                    let thread_key = report.thread.key();
                    let (held_snapshot, held_version, held_count) = memory
                        .lock()
                        .map(|mut memory| {
                            let list = memory.held_reports.entry(thread_key.clone()).or_default();
                            for earlier in &earlier_for_hold {
                                list.push(coordinators::HeldThreadReport::new(earlier, held_at));
                            }
                            list.push(coordinators::HeldThreadReport::new(&held_text, held_at));
                            let len = list.len();
                            memory.held_reports_version =
                                memory.held_reports_version.saturating_add(1);
                            if saved_queued_count > 0 {
                                if let Some(saved) =
                                    memory.compaction_queued_replies.get_mut(&thread_key)
                                {
                                    let drain = saved_queued_count.min(saved.len());
                                    saved.drain(..drain);
                                    if saved.is_empty() {
                                        memory.compaction_queued_replies.remove(&thread_key);
                                    }
                                }
                            }
                            (
                                memory.held_reports.clone(),
                                memory.held_reports_version,
                                len,
                            )
                        })
                        .unwrap_or_default();
                    let (save_state, thread, settled_text, digest_coord, sender_title) = (
                        state.clone(),
                        report.thread.clone(),
                        held_text.clone(),
                        coordinator.clone(),
                        report.sender.title.clone(),
                    );
                    let _ = tokio::task::spawn_blocking(move || {
                        coordinators::save_held_reports_versioned(
                            &save_state.paths,
                            &held_snapshot,
                            held_version,
                        );
                        if let Ok(db) = open_gxserver_database(&save_state.paths) {
                            if coordinators::is_coordinator_v2(&db, &digest_coord) {
                                let _ = coordinators::note_thread_progress(
                                    &db,
                                    &digest_coord,
                                    &thread.key(),
                                    &settled_text,
                                );
                                let excerpt = coordinators::report_headline(&settled_text, 140);
                                if !excerpt.is_empty() {
                                    coordinators::record_coordinator_digest(
                                        &db,
                                        &digest_coord,
                                        &format!(
                                            "Thread \"{sender_title}\" still in progress: {excerpt}"
                                        ),
                                    );
                                }
                            }
                        }
                        settle_report(&save_state, &thread, Some(&settled_text), None, false);
                    })
                    .await;
                    let _ = state.logger.log_routine(
                        crate::logging::DiagnosticLogScenario::ServerLifecycle,
                        GxserverLogInput {
                            level: LogLevel::Info,
                            event: "coordinatorReportHeld".to_string(),
                            server_id: Some(state.metadata.server_id.clone()),
                            request_id: None,
                            client: None,
                            duration_ms: None,
                            error: None,
                            details: Some(json!({
                                "coordinatorProjectId": coordinator.0,
                                "coordinatorSessionId": coordinator.1,
                                "threadSessionId": report.thread.session_id,
                                "heldCount": held_count,
                            })),
                        },
                    );
                    continue;
                }
                // A Live page the thread showed (pasted in its reply OR published with
                // `ghostex show` without pasting the block, Q676) becomes the coordinator's own
                // page, so the user answers it in the coordinator's Inbox (visual_pages/forward.rs,
                // CDXC:Coordinators 2026-11-29).
                let (message, page_note) = {
                    let forward_state = state.clone();
                    let coordinator_ref = crate::ids::create_global_session_ref(
                        state.metadata.server_id.as_str(),
                        &coordinator.0,
                        &coordinator.1,
                    );
                    let thread_project = report.thread.project_id.clone();
                    let thread_session = report.thread.session_id.clone();
                    let original = message.clone();
                    tokio::task::spawn_blocking(move || {
                        let text = original.as_deref().unwrap_or_default();
                        let thread_key = format!("{thread_project}:{thread_session}");
                        let extra_ids = unforwarded_published_page_ids(
                            &forward_state,
                            &thread_project,
                            &thread_session,
                        );
                        if !crate::visual_pages::has_page_blocks(text) && extra_ids.is_empty() {
                            return (original, None);
                        }
                        let (forwarded, handled) =
                            crate::visual_pages::forward_unpasted_thread_pages(
                                &forward_state,
                                &coordinator_ref,
                                text,
                                &extra_ids,
                                |id| {
                                    crate::visual_pages::stored_page(
                                        &forward_state.paths.root_dir,
                                        id,
                                    )
                                },
                                |id| {
                                    crate::visual_pages::stored_page(
                                        &forward_state.paths.root_dir,
                                        id,
                                    )
                                },
                            );
                        if !handled.is_empty() {
                            if let Ok(db) =
                                crate::storage::open_gxserver_database(&forward_state.paths)
                            {
                                crate::visual_pages::note_forwarded_thread_pages(
                                    &db,
                                    &thread_key,
                                    &handled,
                                );
                            }
                        }
                        let note = crate::visual_pages::forwarded_note(&forwarded);
                        let next_message = if forwarded.message.is_empty() {
                            original
                        } else {
                            Some(forwarded.message)
                        };
                        (next_message, note)
                    })
                    .await
                    .unwrap_or((message, None))
                };
                let body = report_body(
                    &if let Some(reason) = stuck.as_deref() {
                        ThreadReport::Stuck {
                            reason,
                            message: message.as_deref(),
                        }
                    } else if *cut_off {
                        ThreadReport::CutOff {
                            message: message.as_deref(),
                        }
                    } else {
                        ThreadReport::Finished {
                            message: message.as_deref(),
                        }
                    },
                    &thread_ref,
                );
                let body = match page_note {
                    Some(note) => format!("{body}\n\n{note}"),
                    None => body,
                };
                let body = match slow_retry {
                    Some(note) => format!("{body}\n\n{note}"),
                    None => body,
                };
                let smoke_leftovers = if coordinators::is_smoke_or_test_text(&report.sender.title)
                    || coordinators::is_smoke_or_test_text(&report.thread.task)
                {
                    let leftover_state = state.clone();
                    let opener = report.thread.key();
                    tokio::task::spawn_blocking(move || {
                        let db = open_gxserver_database(&leftover_state.paths).ok()?;
                        let repo =
                            DomainRepository::new(&db, leftover_state.metadata.server_id.as_str());
                        coordinators::leftover_sessions_note(&repo, &opener)
                    })
                    .await
                    .ok()
                    .flatten()
                } else {
                    None
                };
                let body = match smoke_leftovers {
                    Some(note) => format!("{body}\n\n{note}"),
                    None => body,
                };
                let body = match heading {
                    Some(heading) => format!("{heading}\n\n{body}"),
                    None => body,
                };
                (body, Some(message.unwrap_or_default()))
            }
            ReportKind::Waiting { summary, .. } => {
                let mut body = report_body(&ThreadReport::Waiting { prompt: summary }, &thread_ref);
                if report
                    .session
                    .as_ref()
                    .and_then(|s| coordinators::thread_wait_info(s, ThreadState::Waiting))
                    .is_some_and(|info| info.kind == coordinators::ThreadWaitKind::AgentExited)
                {
                    if let Some(note) = dropped_items_note_for_dead_thread(
                        &state,
                        &coordinator,
                        &report.thread.key(),
                    )
                    .await
                    {
                        body = format!("{body}\n\n{note}");
                    }
                }
                (body, None)
            }
            ReportKind::Closed => {
                let mut body = report_body(&ThreadReport::Closed, &thread_ref);
                if let Some(note) =
                    dropped_items_note_for_dead_thread(&state, &coordinator, &report.thread.key())
                        .await
                {
                    body = format!("{body}\n\n{note}");
                }
                (body, None)
            }
            ReportKind::LongTask { due } => (
                report_body(&ThreadReport::LongTask { why: &due.why }, &thread_ref),
                None,
            ),
            ReportKind::Undelivered {
                excerpt, evidence, ..
            } => (
                report_body(
                    &ThreadReport::Undelivered {
                        excerpt,
                        evidence: evidence.as_deref(),
                    },
                    &thread_ref,
                ),
                None,
            ),
            ReportKind::IdleWaiting { due } => (
                report_body(
                    &ThreadReport::IdleWaiting {
                        // Whole rounds, so a retried report is the same text (and send).
                        idle_minutes: coordinators::minutes_of(
                            i64::from(due.round) * coordinators::idle_round_ms(),
                        ),
                        idle_since: &coordinators::iso_from_ms(due.since).unwrap_or_default(),
                        reason: due.reason.into(),
                        nudge: match &stall_nudge {
                            Some(Ok(())) => coordinators::StallNudge::Sent,
                            Some(Err(error)) => coordinators::StallNudge::Failed(error),
                            None => coordinators::StallNudge::Earlier,
                        },
                        stuck: due.round >= coordinators::IDLE_STUCK_ROUNDS,
                    },
                    &thread_ref,
                ),
                None,
            ),
            ReportKind::SelfHeal {
                report: heal_report,
            } => {
                let mut body = crate::session_self_heal::report_text(heal_report, &thread_ref);
                if matches!(
                    heal_report.kind,
                    crate::session_self_heal::HealReportKind::GaveUp { .. }
                ) {
                    if let Some(note) = dropped_items_note_for_dead_thread(
                        &state,
                        &coordinator,
                        &report.thread.key(),
                    )
                    .await
                    {
                        body = format!("{body}\n\n{note}");
                    }
                }
                (body, None)
            }
            ReportKind::Stalled { due } => (
                report_body(
                    &ThreadReport::Stalled {
                        // Whole rounds, so a retried report is the same text (and send).
                        quiet_minutes: coordinators::minutes_of(
                            i64::from(due.round) * coordinators::quiet_round_ms(),
                        ),
                        quiet_since: &coordinators::iso_from_ms(due.quiet_since)
                            .unwrap_or_default(),
                        last_row: stall_last_row.as_deref(),
                        nudge: match &stall_nudge {
                            Some(Ok(())) => coordinators::StallNudge::Sent,
                            Some(Err(error)) => coordinators::StallNudge::Failed(error),
                            None => coordinators::StallNudge::Earlier,
                        },
                        stuck: due.round >= coordinators::THREAD_STUCK_ROUNDS,
                    },
                    &thread_ref,
                ),
                None,
            ),
            ReportKind::WithoutAWord { .. } => (
                report_body(
                    &ThreadReport::Finished {
                        message: report.thread.last_report.as_deref(),
                    },
                    &thread_ref,
                ),
                None,
            ),
            ReportKind::HeldIdleFlush => (String::new(), None),
        };
        let earlier_turns = earlier_queued_replies(&saved_queued_replies, finished_text.as_deref());
        let held_for_thread: Vec<coordinators::HeldThreadReport> = memory
            .lock()
            .ok()
            .and_then(|memory| memory.held_reports.get(&report.thread.key()).cloned())
            .unwrap_or_default();
        let held_count = held_for_thread.len();
        let body = if matches!(report.kind, ReportKind::HeldIdleFlush) {
            if held_for_thread.is_empty() {
                continue;
            }
            coordinators::append_earlier_turns(
                coordinators::idle_flush_report_body(&held_for_thread, &thread_ref),
                &earlier_turns,
            )
        } else {
            let body = coordinators::append_earlier_turns(body, &earlier_turns);
            coordinators::append_held_reports(body, &held_for_thread)
        };
        let message = agent_message(&report.sender, &body);
        let report_key = (coordinator.clone(), message.clone());
        let send_request_id = memory
            .lock()
            .map(|mut memory| {
                memory
                    .report_send_ids
                    .entry(report_key.clone())
                    .or_insert_with(|| Uuid::new_v4().to_string())
                    .clone()
            })
            .unwrap_or_else(|_| Uuid::new_v4().to_string());
        // Coordinators v2: evaluate whether this report was already handled directly via the
        // Inbox (self-completed `item done`, direct worker question page / `fromThread` ask, or
        // round-1 silent stall/idle nudge) so the coordinator is not woken needlessly.
        // Existing v1 coordinators keep full v1 report wake-ups until converted.
        let coord_is_v2 = open_gxserver_database(&state.paths)
            .map(|db| coordinators::is_coordinator_v2(&db, &coordinator))
            .unwrap_or(false);
        let mut extra_wake_notes: Vec<String> = Vec::new();
        // Read before its self-actions are taken below.
        let other_word = tells && coordinators::peek_thread_finished_or_asked(&report.thread.key());
        let (suppress_wake, auto_resolve_thread, suppress_digest): (bool, bool, Option<String>) =
            if !coord_is_v2 {
                (false, false, None)
            } else {
                match &report.kind {
                    ReportKind::Stalled { due }
                        if due.round == 1 && matches!(stall_nudge, Some(Ok(()))) =>
                    {
                        (
                            true,
                            false,
                            Some(format!(
                                "Nudged quiet thread \"{}\" ({}); will alert if still quiet next round",
                                report.sender.title, thread_ref
                            )),
                        )
                    }
                    ReportKind::IdleWaiting { due }
                        if due.round == 1 && matches!(stall_nudge, Some(Ok(()))) =>
                    {
                        (
                            true,
                            false,
                            Some(format!(
                                "Nudged idle thread \"{}\" ({}); will alert if still idle next round",
                                report.sender.title, thread_ref
                            )),
                        )
                    }
                    // A stuck thread always wakes its coordinator, whatever it did before.
                    ReportKind::Finished { cut_off: false } if stuck.is_none() => {
                        let self_action =
                            coordinators::take_thread_self_actions(&report.thread.key());
                        let had_page_failure = body.contains("could not publish a page");
                        let reply_str = finished_text.as_deref().unwrap_or_default();
                        let needs_coord = reply_needs_coordinator_attention(
                            reply_str,
                            self_action
                                .as_ref()
                                .is_some_and(|a| a.asks.iter().any(|(_, _, _, holds)| *holds)),
                        );
                        if let Some(action) = self_action {
                            if action.waiting_on_direct_user_input()
                                && !action.wake_requested
                                && !had_page_failure
                            {
                                let mut parts = Vec::new();
                                for (_, title, tags) in &action.question_pages {
                                    if tags.is_empty() {
                                        parts.push(format!("page \"{title}\""));
                                    } else {
                                        parts.push(format!("page \"{title}\" ({})", tags.join(",")));
                                    }
                                }
                                for (item_ref, tag, _, holds) in &action.asks {
                                    let kind = if *holds { "blocked" } else { "ping" };
                                    parts.push(format!("{item_ref} {tag} [{kind}]"));
                                }
                                (
                                    true,
                                    false,
                                    Some(format!(
                                        "Thread \"{}\" asked the user directly ({}) and waits for their answer",
                                        report.sender.title,
                                        parts.join(", ")
                                    )),
                                )
                            } else if let Some(ref done_ref) = action.item_done_ref {
                                let (
                                    unblocked_waiters,
                                    still_waiting,
                                    has_unshown_page,
                                    open_ask_tags,
                                    unblocked_details,
                                    parent_ready_note,
                                    post_merge_note,
                                ) = {
                                    let wait_state = state.clone();
                                    let coord_key = coordinator.clone();
                                    let th_key = report.thread.key();
                                    let target_ref = done_ref.clone();
                                    tokio::task::spawn_blocking(move || {
                                        let Ok(db) = open_gxserver_database(&wait_state.paths)
                                        else {
                                            return (
                                                Vec::new(),
                                                Vec::new(),
                                                false,
                                                Vec::new(),
                                                Vec::new(),
                                                None,
                                                None,
                                            );
                                        };
                                        let thread_rows =
                                            coordinators::cached_thread_rows(&coord_key);
                                        let (unblocked, waiting) =
                                            coordinators::waiters_after_item_done(
                                                &db,
                                                &coord_key,
                                                &thread_rows,
                                                &target_ref,
                                            );
                                        let items = coordinators::list_work_items(&db, &coord_key)
                                            .unwrap_or_default();
                                        let unblocked_details: Vec<String> = unblocked
                                            .iter()
                                            .map(|wref| {
                                                items
                                                    .iter()
                                                    .find(|it| {
                                                        it.reference().eq_ignore_ascii_case(wref)
                                                    })
                                                    .map(|it| format!("{wref} (\"{}\")", it.title))
                                                    .unwrap_or_else(|| wref.clone())
                                            })
                                            .collect();
                                        // CDXC:Coordinators 2026-12-13 DECISION (W181, Q1119
                                        // `unowned-pipeline-wake` + Q1120 `control-panel-workflows`):
                                        // (1) If closing `done_ref` left an open parent with 0
                                        //     remaining open children, wake the coordinator to
                                        //     advance/close that parent.
                                        // (2) If `done_ref` landed on `main` while its Outcome
                                        //     Target requires an app/device rebuild OR an
                                        //     owner-enabled Authorized Workflow enables post-merge
                                        //     rebuilds, wake the coordinator immediately so there
                                        //     is zero unowned gap after merge.
                                        let done_item = items.iter().find(|it| {
                                            it.reference().eq_ignore_ascii_case(&target_ref)
                                        });
                                        let parent_ready_note = done_item.and_then(|di| {
                                            let pnum = di.parent_number?;
                                            let parent = items.iter().find(|p| {
                                                p.number == pnum
                                                    && p.dropped_at.is_none()
                                                    && p.finished_at.is_none()
                                                    && p.status != "finished"
                                            })?;
                                            let open_sibs = items.iter().any(|s| {
                                                s.parent_number == Some(pnum)
                                                    && s.dropped_at.is_none()
                                                    && s.finished_at.is_none()
                                                    && s.status != "finished"
                                            });
                                            (!open_sibs).then(|| {
                                                format!(
                                                    "All sub-items of {} (\"{}\") are finished; advance or close {} to complete the task.",
                                                    parent.reference(),
                                                    parent.title,
                                                    parent.reference()
                                                )
                                            })
                                        });
                                        let post_merge_note = done_item.and_then(|di| {
                                            let mut blocks: Vec<String> = Vec::new();
                                            if di.landed.eq_ignore_ascii_case("main") {
                                                let meta = coordinators::read_item_outcome(
                                                    &db, &coord_key, di.number,
                                                );
                                                let parent_target =
                                                    di.parent_number.and_then(|pnum| {
                                                        let pm = coordinators::read_item_outcome(
                                                            &db, &coord_key, pnum,
                                                        );
                                                        (!pm.target.trim().is_empty())
                                                            .then_some(pm.target)
                                                    });
                                                let requested_target =
                                                    if !meta.target.trim().is_empty() {
                                                        Some(meta.target.as_str())
                                                    } else {
                                                        parent_target.as_deref()
                                                    };
                                                if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                                                    &db,
                                                    &coord_key,
                                                    coordinators::RuleTrigger::AfterMerge,
                                                    Some(&di.reference()),
                                                    Some(&di.title),
                                                    requested_target,
                                                ) {
                                                    blocks.push(block);
                                                }
                                            }
                                            if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                                                &db,
                                                &coord_key,
                                                coordinators::RuleTrigger::AfterDone,
                                                Some(&di.reference()),
                                                Some(&di.title),
                                                None,
                                            ) {
                                                blocks.push(block);
                                            }
                                            (!blocks.is_empty()).then(|| blocks.join("\n\n"))
                                        });
                                        // GitHub #1499 (Q1064): keep a worker thread open while an
                                        // ask it posted (`needs-you add`) is still unanswered,
                                        // including on the work item it just finished.
                                        let open_asks: Vec<String> = items
                                            .iter()
                                            .filter(|it| it.dropped_at.is_none())
                                            .flat_map(|it| it.asks.iter())
                                            .filter(|ask| {
                                                ask.is_open()
                                                    && ask.from_thread.as_ref().is_some_and(|ft| {
                                                        ft.project_id == th_key.0
                                                            && ft.session_id == th_key.1
                                                    })
                                            })
                                            .map(|ask| ask.tag.trim().to_string())
                                            .filter(|tag| !tag.is_empty())
                                            .collect();
                                        let unshown = coordinators::unshown_page_title_for_thread(
                                            &db, &coord_key, &th_key,
                                        )
                                        .is_some();
                                        (
                                            unblocked,
                                            waiting,
                                            unshown,
                                            open_asks,
                                            unblocked_details,
                                            parent_ready_note,
                                            post_merge_note,
                                        )
                                    })
                                    .await
                                    .unwrap_or((
                                        Vec::new(),
                                        Vec::new(),
                                        false,
                                        Vec::new(),
                                        Vec::new(),
                                        None,
                                        None,
                                    ))
                                };
                                if !unblocked_details.is_empty() {
                                    extra_wake_notes.push(format!(
                                        "Unblocked items ready to start: {}.",
                                        unblocked_details.join(", ")
                                    ));
                                }
                                if let Some(ref pnote) = parent_ready_note {
                                    extra_wake_notes.push(pnote.clone());
                                }
                                if let Some(ref mnote) = post_merge_note {
                                    extra_wake_notes.push(mnote.clone());
                                }
                                let has_waiter = !unblocked_waiters.is_empty();
                                let needs_pipeline_wake =
                                    parent_ready_note.is_some() || post_merge_note.is_some();
                                let quiet_done = !action.wake_requested
                                    && !has_waiter
                                    && !needs_pipeline_wake
                                    && !has_unshown_page
                                    && (tells || !needs_coord)
                                    && !had_page_failure;
                                let auto_resolve = open_ask_tags.is_empty();
                                let summary =
                                    action.item_done_summary.as_deref().unwrap_or_default();
                                let delivery_note = action
                                    .item_done_delivery
                                    .as_deref()
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or("status posted");
                                let mut state_note = if auto_resolve {
                                    format!("{delivery_note}, auto-resolved")
                                } else {
                                    format!(
                                        "{delivery_note}, kept open for {}",
                                        open_ask_tags.join(", ")
                                    )
                                };
                                if !still_waiting.is_empty() {
                                    let waiting_parts: Vec<String> = still_waiting
                                        .iter()
                                        .map(|(wref, rem)| format!("{wref} still waits on {rem}"))
                                        .collect();
                                    state_note.push_str("; ");
                                    state_note.push_str(&waiting_parts.join(", "));
                                }
                                (
                                    quiet_done,
                                    auto_resolve,
                                    quiet_done.then(|| {
                                        format!(
                                            "Thread \"{}\" completed {done_ref} ({state_note}): {summary}",
                                            report.sender.title
                                        )
                                    }),
                                )
                            } else {
                                (false, false, None)
                            }
                        } else if let Some((recent_ref, _)) =
                            coordinators::recent_thread_done_ref(&report.thread.key())
                        {
                            // CDXC:Coordinators 2026-12-12 DECISION (`Q1095 persist-self-actions`):
                            // A worker that just completed its item cleanly and emits a short
                            // wrap-up turn ("nothing to push", "branch cleaned") without any new
                            // open work item, blocker, error, PR, or unshown page stays quiet in
                            // the passive digest instead of waking the v2 coordinator.
                            let has_open_item_or_unshown = {
                                let check_state = state.clone();
                                let coord_key = coordinator.clone();
                                let th_key = report.thread.key();
                                tokio::task::spawn_blocking(move || {
                                    let Ok(db) = open_gxserver_database(&check_state.paths) else {
                                        return true;
                                    };
                                    let items = coordinators::list_work_items(&db, &coord_key)
                                        .unwrap_or_default();
                                    let has_open = items.iter().any(|it| {
                                        it.dropped_at.is_none()
                                            && it.finished_at.is_none()
                                            && it.status != "finished"
                                            && it.has_thread(&th_key.0, &th_key.1)
                                    });
                                    let has_open_ask = items
                                        .iter()
                                        .filter(|it| it.dropped_at.is_none())
                                        .flat_map(|it| it.asks.iter())
                                        .any(|ask| {
                                            ask.is_open()
                                                && ask.from_thread.as_ref().is_some_and(|ft| {
                                                    ft.project_id == th_key.0
                                                        && ft.session_id == th_key.1
                                                })
                                        });
                                    let unshown = coordinators::unshown_page_title_for_thread(
                                        &db, &coord_key, &th_key,
                                    )
                                    .is_some();
                                    has_open || has_open_ask || unshown
                                })
                                .await
                                .unwrap_or(true)
                            };
                            let quiet_followup = !has_open_item_or_unshown
                                && !had_page_failure
                                && (tells
                                    || (!needs_coord
                                        && !coordinators::report_needs_user_or_blocked(reply_str)
                                        && !coordinators::reply_has_blocker_error_or_pr(
                                            reply_str,
                                        )
                                        && !crate::visual_pages::has_page_blocks(reply_str)));
                            if quiet_followup {
                                let excerpt = coordinators::report_headline(reply_str, 120);
                                let line = if excerpt.is_empty() {
                                    format!(
                                        "Thread \"{}\" wrapped up after completing {recent_ref}",
                                        report.sender.title
                                    )
                                } else {
                                    format!(
                                        "Thread \"{}\" wrapped up after completing {recent_ref}: {excerpt}",
                                        report.sender.title
                                    )
                                };
                                // WK-4: auto-resolve eligible threads after their quiet wrap-up
                                // turn (the settle block still guards with `!is_reusable_thread`).
                                (true, true, Some(line))
                            } else {
                                (false, false, None)
                            }
                        } else {
                            (false, false, None)
                        }
                    }
                    // It was started again and told to carry on: nothing to do for anyone.
                    ReportKind::SelfHeal { report: heal }
                        if matches!(
                            heal.kind,
                            crate::session_self_heal::HealReportKind::Restarted {
                                carry_on_error: None,
                                ..
                            }
                        ) =>
                    {
                        (
                            true,
                            false,
                            Some(format!(
                                "Thread \"{}\" ({}) stopped unexpectedly; Ghostex started it again and it carries on",
                                report.sender.title, thread_ref
                            )),
                        )
                    }
                    _ => (false, false, None),
                }
            };
        let without_a_word = match &report.kind {
            ReportKind::WithoutAWord { overdue } => Some(match overdue {
                coordinators::Overdue::WaitOver => coordinators::TurnEnd::Ask,
                coordinators::Overdue::NoAnswer => coordinators::TurnEnd::Silent,
            }),
            ReportKind::Finished { cut_off: false } if tells => {
                let (answered_user, reply_to) = memory
                    .lock()
                    .ok()
                    .and_then(|memory| {
                        let turn = memory.turns.get(&report.thread.key())?;
                        Some((turn.answered_user, turn.prompt_reply_to.clone()))
                    })
                    .unwrap_or_default();
                let session = report.session.as_ref();
                let left = coordinators::TurnLeft {
                    other_word: other_word
                        || suppress_wake
                        || answered_user
                        || session.is_some_and(crate::owner_asks::waits_for_user),
                    // Its cloud subworkers work for it like a job of its own: Ghostex wakes it when
                    // they are done, and only the turn after that owes a word.
                    job_runs: session.is_some_and(|session| {
                        coordinators::task_wait::active(session)
                            || crate::presentation::session_background_work_detected_at(session)
                                .is_some()
                    }) || rests_on_cloud(&state, &report.thread).await,
                };
                Some(settle_worker_turn(&state, &report.thread, left, reply_to).await)
            }
            _ => None,
        };
        let page_failed = body.contains("could not publish a page");
        let (suppress_wake, suppress_digest) = match without_a_word {
            // What an item it finished sets off is decided above.
            Some(coordinators::TurnEnd::Told) if other_word || suppress_wake || page_failed => {
                (suppress_wake, suppress_digest)
            }
            Some(coordinators::TurnEnd::Told) => (true, None),
            Some(coordinators::TurnEnd::Ask) if !page_failed => {
                let key = report.thread.key();
                let ledger_key = format!(
                    "ask-word:{}",
                    report.thread.reported_at.as_deref().unwrap_or_default()
                );
                let asked = heal_allowed(&state, &report.thread).await
                    && send_nudge(
                        &state,
                        &memory,
                        &key,
                        &coordinators::ask_for_a_word(matches!(
                            report.kind,
                            ReportKind::WithoutAWord { .. }
                        )),
                        ledger_key.clone(),
                    )
                    .await
                    .is_ok();
                if let (true, Ok(mut memory)) = (asked, memory.lock()) {
                    memory.report_send_ids.remove(&(key.clone(), ledger_key));
                }
                if asked && matches!(report.kind, ReportKind::WithoutAWord { .. }) {
                    change_words(&state, &key, |db, key| {
                        coordinators::note_asked(db, key, now_ms())
                    })
                    .await;
                }
                (asked, None)
            }
            Some(coordinators::TurnEnd::Silent) => {
                // A report without a new turn shows what it wrote last already.
                let wrote_before = report.thread.last_report.as_deref();
                let shown = match &report.kind {
                    ReportKind::WithoutAWord { .. } => wrote_before,
                    _ => finished_text.as_deref(),
                };
                extra_wake_notes.push(coordinators::silent_note(wrote_before, shown));
                (false, None)
            }
            Some(coordinators::TurnEnd::Owed) => (false, None),
            _ => (suppress_wake, suppress_digest),
        };
        // Re-check ownership AND coordinator liveness/handoff right before sending or suppressing:
        // if the thread was adopted by another coordinator or this coordinator retired/closed
        // while this delivery was in flight, never wake a closed/retired copy.
        let (still_owned, live_target) = {
            let check_state = state.clone();
            let th_key = report.thread.key();
            let expected = coordinator.clone();
            tokio::task::spawn_blocking(move || {
                let Ok(db) = open_gxserver_database(&check_state.paths) else {
                    return (true, Some(expected));
                };
                let owned = coordinators::read_thread(&db, &th_key.0, &th_key.1)
                    .ok()
                    .flatten()
                    .is_some_and(|row| row.coordinator_key() == expected);
                let target = resolve_live_report_target_with_db(&check_state, &db, &expected);
                (owned, target)
            })
            .await
            .unwrap_or((true, Some(coordinator.clone())))
        };
        if !still_owned {
            continue;
        }
        let Some(send_target) = live_target else {
            continue;
        };
        let final_message = if !suppress_wake && !extra_wake_notes.is_empty() {
            let enriched_body = format!("{body}\n\n{}", extra_wake_notes.join("\n"));
            agent_message(&report.sender, &enriched_body)
        } else {
            message
        };
        if can_batch_report && !suppress_wake && send_target == coordinator {
            let gbots_finished = match &report.kind {
                ReportKind::Finished { cut_off: false } => Some(true),
                _ => None,
            };
            pending_batch.push(BatchedPostCompactionItem::FinishedReport {
                seq: report_seq,
                report,
                message: final_message,
                report_key,
                send_request_id,
                finished_text,
                saved_queued_count,
                held_count,
                auto_resolve_thread,
                gbots_finished,
            });
            continue;
        }
        let send_outcome = if suppress_wake {
            let mut digest_lines: Vec<String> = Vec::new();
            if let Some(line) = suppress_digest {
                digest_lines.push(line);
            }
            // Never silently discard buffered held/compaction turns when wake is suppressed
            // (W181, Q1119 `remote-recovery-parity`): fold brief headlines into passive digest.
            for queued in &earlier_turns {
                let excerpt = coordinators::report_headline(queued, 140);
                if !excerpt.is_empty() {
                    digest_lines.push(format!(
                        "Earlier turn from \"{}\": {excerpt}",
                        report.sender.title
                    ));
                }
            }
            for held in &held_for_thread {
                let excerpt = coordinators::report_headline(&held.text, 140);
                if !excerpt.is_empty() {
                    digest_lines.push(format!(
                        "Earlier update from \"{}\": {excerpt}",
                        report.sender.title
                    ));
                }
            }
            if !digest_lines.is_empty() {
                let d_state = state.clone();
                let d_coord = send_target.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(db) = open_gxserver_database(&d_state.paths) {
                        for line in digest_lines {
                            coordinators::record_coordinator_digest(&db, &d_coord, &line);
                        }
                    }
                })
                .await;
            }
            Ok(())
        } else {
            send_to_coordinator(&state, &send_target, &final_message, &send_request_id).await
        };
        match send_outcome {
            Ok(()) => {
                // Only real deliveries prove the coordinator is reachable; silent v2 digest
                // completions must never reset broken-coordinator retry failure streaks
                // (W181, Q1119 `remote-recovery-parity`).
                if !suppress_wake {
                    delivered_any = true;
                    failed_in_a_row = 0;
                }
                if without_a_word.is_some() && !suppress_wake {
                    change_words(&state, &report.thread.key(), |db, key| {
                        coordinators::note_report_sent(db, key, true)
                    })
                    .await;
                }
                let mut idle_progress = None;
                let mut held_snapshot_to_save = None;
                if let Ok(mut memory) = memory.lock() {
                    memory.report_send_ids.remove(&report_key);
                    if saved_queued_count > 0 {
                        let thread_key = report.thread.key();
                        if let Some(saved) = memory.compaction_queued_replies.get_mut(&thread_key) {
                            let drain = saved_queued_count.min(saved.len());
                            saved.drain(..drain);
                            if saved.is_empty() {
                                memory.compaction_queued_replies.remove(&thread_key);
                            }
                        }
                    }
                    if held_count > 0 {
                        let thread_key = report.thread.key();
                        if let Some(list) = memory.held_reports.get_mut(&thread_key) {
                            let drain = held_count.min(list.len());
                            list.drain(..drain);
                            if list.is_empty() {
                                memory.held_reports.remove(&thread_key);
                            }
                            memory.held_reports_version =
                                memory.held_reports_version.saturating_add(1);
                            held_snapshot_to_save =
                                Some((memory.held_reports.clone(), memory.held_reports_version));
                        }
                    }
                    if let ReportKind::Stalled { due } = &report.kind {
                        memory
                            .report_send_ids
                            .remove(&(report.thread.key(), nudge_send_key(due)));
                        if let Some(watch) = memory.stalls.get_mut(&report.thread.key()) {
                            watch.mark_reported(due.quiet_since, due.round);
                        }
                    }
                    if let ReportKind::LongTask { .. } = &report.kind {
                        if let Some(watch) = memory.long_tasks.get_mut(&report.thread.key()) {
                            watch.mark_reported();
                        }
                    }
                    if let ReportKind::IdleWaiting { due } = &report.kind {
                        memory
                            .report_send_ids
                            .remove(&(report.thread.key(), idle_nudge_send_key(due)));
                        if let Some(watch) = memory.idle_waits.get_mut(&report.thread.key()) {
                            watch.mark_reported(due.round);
                            idle_progress = watch.unsaved();
                        }
                    }
                }
                if let Some((snapshot, version)) = held_snapshot_to_save {
                    let save_state = state.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        coordinators::save_held_reports_versioned(
                            &save_state.paths,
                            &snapshot,
                            version,
                        );
                    })
                    .await;
                }
                // Saved at once, so a restart right after this report does not send it again.
                if let Some(progress) = idle_progress {
                    let (save_state, key) = (state.clone(), report.thread.key());
                    let saved = tokio::task::spawn_blocking(move || {
                        open_gxserver_database(&save_state.paths).is_ok_and(|db| {
                            coordinators::save_idle_progress(&db, &key.0, &key.1, progress).is_ok()
                        })
                    })
                    .await
                    .unwrap_or(false);
                    if saved {
                        if let Ok(mut memory) = memory.lock() {
                            if let Some(watch) = memory.idle_waits.get_mut(&report.thread.key()) {
                                watch.note_saved(progress);
                            }
                        }
                    }
                }
                if let ReportKind::SelfHeal { report: heal } = &report.kind {
                    crate::session_self_heal::ack_report(&report.thread.key(), heal.id);
                }
                // A stall, idle, long-task, self-heal or held-flush report changes nothing on the thread's record.
                if matches!(
                    report.kind,
                    ReportKind::Stalled { .. }
                        | ReportKind::IdleWaiting { .. }
                        | ReportKind::LongTask { .. }
                        | ReportKind::SelfHeal { .. }
                        | ReportKind::WithoutAWord { .. }
                        | ReportKind::HeldIdleFlush
                ) {
                    continue;
                }
                let settle_state = state.clone();
                let thread = report.thread.clone();
                let kind_key = match &report.kind {
                    ReportKind::Waiting { key, .. } => Some(key.clone()),
                    _ => None,
                };
                let closed = matches!(report.kind, ReportKind::Closed);
                let undelivered_sent_at = match &report.kind {
                    ReportKind::Undelivered { sent_at, .. } => Some(sent_at.clone()),
                    _ => None,
                };
                let gbots_finished = match &report.kind {
                    ReportKind::Finished { cut_off: false } => Some(true),
                    ReportKind::Closed => Some(false),
                    _ => None,
                };
                let _ = tokio::task::spawn_blocking(move || {
                    match undelivered_sent_at {
                        Some(sent_at) => settle_undelivered(&settle_state, &thread, &sent_at),
                        None => settle_report(
                            &settle_state,
                            &thread,
                            finished_text.as_deref(),
                            kind_key.as_deref(),
                            closed,
                        ),
                    }
                    if auto_resolve_thread {
                        if let Ok(db) = open_gxserver_database(&settle_state.paths) {
                            let repo = DomainRepository::new(
                                &db,
                                settle_state.metadata.server_id.as_str(),
                            );
                            let session = repo
                                .get_session(&thread.project_id, &thread.session_id)
                                .ok()
                                .flatten();
                            let title = session
                                .as_ref()
                                .map(coordinators::session_title_of)
                                .unwrap_or_default();
                            let runtime = session.as_ref().and_then(|s| s.get("runtimeSettings"));
                            let finished_count =
                                coordinators::list_work_items(&db, &thread.coordinator_key())
                                    .ok()
                                    .map(|items| {
                                        items
                                            .iter()
                                            .filter(|item| {
                                                item.dropped_at.is_none()
                                                    && (item.finished_at.is_some()
                                                        || item.status == "finished")
                                                    && item.threads.iter().any(|wt| {
                                                        wt.server_id.is_empty()
                                                            && wt.project_id == thread.project_id
                                                            && wt.session_id == thread.session_id
                                                    })
                                            })
                                            .count()
                                    })
                                    .unwrap_or(0);
                            if !is_reusable_thread(&title, &thread.task, finished_count, runtime) {
                                let _ = set_thread_resolved(
                                    &db,
                                    &thread.project_id,
                                    &thread.session_id,
                                    true,
                                );
                                coordinators::clear_read_grants(
                                    &db,
                                    &thread.project_id,
                                    &thread.session_id,
                                );
                            }
                            for (pid, sid) in coordinators::refresh_coordinator_panels(&db, &repo) {
                                republish_session_chat(&settle_state, &pid, &sid);
                            }
                        }
                    }
                    if let Some(finished) = gbots_finished {
                        crate::gbots::settle_assignment_report(
                            &settle_state,
                            &thread.project_id,
                            &thread.session_id,
                            finished,
                        );
                    }
                })
                .await;
            }
            Err(error) => {
                let _ = state.logger.log_routine(
                    crate::logging::DiagnosticLogScenario::ServerLifecycle,
                    GxserverLogInput {
                        level: LogLevel::Warn,
                        event: "coordinatorReportDeferred".to_string(),
                        server_id: Some(state.metadata.server_id.clone()),
                        request_id: None,
                        client: None,
                        duration_ms: None,
                        error: Some(error.chars().take(300).collect()),
                        details: Some(json!({
                            "coordinatorProjectId": coordinator.0,
                            "coordinatorSessionId": coordinator.1,
                            "threadSessionId": report.thread.session_id,
                            "sendRequestId": send_request_id,
                        })),
                    },
                );
                if report_seq != u64::MAX {
                    unattempted_seqs
                        .entry(report.thread.key())
                        .and_modify(|existing| *existing = (*existing).min(report_seq))
                        .or_insert(report_seq);
                }
                if matches!(report.kind, ReportKind::Finished { .. }) && tells {
                    change_words(&state, &report.thread.key(), |db, key| {
                        coordinators::note_report_sent(db, key, false)
                    })
                    .await;
                }
                failed = true;
                failed_in_a_row += 1;
                if failed_in_a_row >= 2 {
                    break;
                }
                continue;
            }
        }
    }
    if !pending_batch.is_empty() {
        let (batch_delivered, batch_failed) = flush_post_compaction_batch(
            &state,
            &memory,
            &coordinator,
            &mut pending_batch,
            &mut unattempted_notes,
            &mut unattempted_seqs,
        )
        .await;
        if batch_delivered {
            delivered_any = true;
        }
        if batch_failed {
            failed = true;
        }
    }
    for remaining in item_iter {
        push_unattempted(remaining, &mut unattempted_notes, &mut unattempted_seqs);
    }
    if !unattempted_notes.is_empty() || !unattempted_seqs.is_empty() {
        if let Ok(mut memory) = memory.lock() {
            memory.compactions.restore_ready_queue(
                &coordinator,
                unattempted_notes,
                unattempted_seqs,
            );
        }
    }
    let paused_for_limit = if failed {
        let check_state = state.clone();
        let check_key = coordinator.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&check_state.paths) else {
                return false;
            };
            let repository = DomainRepository::new(&db, check_state.metadata.server_id.as_str());
            repository
                .get_session(&check_key.0, &check_key.1)
                .ok()
                .flatten()
                .is_some_and(|session| {
                    crate::accounts::reset_used::waits_at_usage_limit(&check_state, &session)
                        || crate::accounts::reset_used::session_pool_exhausted(
                            &check_state,
                            &session,
                        )
                })
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };
    let gave_up = memory.lock().ok().and_then(|mut memory| {
        memory.in_flight.remove(&coordinator);
        if failed && paused_for_limit {
            pause_for_usage_limit(&mut memory.retry, &coordinator, now_ms());
            None
        } else if failed {
            record_failed_round(
                &mut memory.retry,
                &coordinator,
                delivered_any,
                round_started,
            )
        } else if delivered_any {
            clear_retry(&mut memory.retry, &coordinator);
            memory
                .report_send_ids
                .retain(|(owner, _), _| owner != &coordinator);
            None
        } else {
            None
        }
    });
    // A round that actually reached an open coordinator with no failure ends what the row reports.
    announce_round(
        &state,
        &coordinator,
        gave_up,
        !failed && delivered_any && coordinator_open,
    )
    .await;
}

/// Whether Ghostex may write to this coordinator's threads by itself when they sit still.
async fn heal_allowed(state: &Arc<AppState>, thread: &ThreadRecord) -> bool {
    let (state, coordinator) = (state.clone(), thread.coordinator_key());
    tokio::task::spawn_blocking(move || {
        open_gxserver_database(&state.paths)
            .map(|db| {
                let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
                coordinators::control::config(&db, &coordinator)
                    .ok()
                    .and_then(|config| config.auto_heal)
                    .unwrap_or_else(|| {
                        coordinators::coordinator_auto_heal_enabled(
                            &state.paths,
                            &repo,
                            &coordinator.0,
                        )
                    })
            })
            .unwrap_or(true)
    })
    .await
    .unwrap_or(true)
}

/// Whether the worker waits for its Claude cloud subworkers (claude_cloud/subworker.rs).
async fn rests_on_cloud(state: &Arc<AppState>, thread: &ThreadRecord) -> bool {
    let (state, thread) = (state.clone(), thread.key());
    tokio::task::spawn_blocking(move || {
        open_gxserver_database(&state.paths).is_ok_and(|db| {
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            crate::claude_cloud::waits_on_cloud_subworkers(&db, &repository, &thread)
        })
    })
    .await
    .unwrap_or(false)
}

/// Settles the end of a worker's turn; one that can't be saved is told to its coordinator.
async fn settle_worker_turn(
    state: &Arc<AppState>,
    thread: &ThreadRecord,
    mut left: coordinators::TurnLeft,
    reply_to: Option<String>,
) -> coordinators::TurnEnd {
    let (state, thread, coordinator) = (state.clone(), thread.key(), thread.coordinator_key());
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).ok()?;
        left.other_word = left.other_word
            || coordinators::is_past_its_work(&db, &coordinator, "", &thread, reply_to.as_deref());
        coordinators::note_turn_ended(&db, &thread, left, now_ms()).ok()
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(coordinators::TurnEnd::Silent)
}

/// Changes what is noted about a worker's words (coordinators/worker_words.rs).
pub(super) async fn change_words(
    state: &Arc<AppState>,
    thread: &SessionKey,
    change: fn(&rusqlite::Connection, &SessionKey),
) {
    let (state, thread) = (state.clone(), thread.clone());
    let _ = tokio::task::spawn_blocking(move || {
        if let Ok(db) = open_gxserver_database(&state.paths) {
            change(&db, &thread);
        }
    })
    .await;
}

/// What the thread's ended turn means when it ended on a refused request
/// (accounts/refused_request.rs).
enum TurnFailure {
    None,
    /// Recovery takes care of it: nothing to report yet.
    InHand,
    /// Nothing more happens by itself, for this reason.
    Stuck(String),
}

/// How long recovery may take to plan its next step for a refusal. Its pass runs every 30 seconds
/// and was seen to need 90.
const RECOVERY_TAKES_UP_WITHIN_MS: i64 = 5 * 60_000;

async fn turn_failure(
    state: &Arc<AppState>,
    memory: &Arc<Mutex<SupervisorMemory>>,
    thread: &ThreadRecord,
) -> TurnFailure {
    let key = (thread.project_id.clone(), thread.session_id.clone());
    let not_working_since = memory
        .lock()
        .ok()
        .and_then(|memory| memory.not_working_since.get(&key).copied());
    let (state, thread) = (state.clone(), thread.clone());
    tokio::task::spawn_blocking(move || {
        let Some(session) = fresh_session(&state, &thread) else {
            return TurnFailure::None;
        };
        if crate::accounts::refused_request::recovery_pending(&session) {
            return TurnFailure::InHand;
        }
        // The turn recovery's own try started can end between two looks at the thread, so its time
        // counts too. A refusal recovery has not taken up by then is reported, not waited for.
        let tried_at = session["runtimeSettings"]["accountRecovery"]["sentAt"]
            .as_str()
            .and_then(parse_iso_ms_opt);
        let in_hand = not_working_since
            .max(tried_at)
            .is_none_or(|since| now_ms() - since < RECOVERY_TAKES_UP_WITHIN_MS)
            && open_gxserver_database(&state.paths).is_ok_and(|db| {
                let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
                crate::accounts::refused_request::recovery_will_handle(&repository, &session)
            });
        if in_hand {
            return TurnFailure::InHand;
        }
        crate::accounts::refused_request::stuck_reason(&session)
            .map_or(TurnFailure::None, TurnFailure::Stuck)
    })
    .await
    .unwrap_or(TurnFailure::None)
}
