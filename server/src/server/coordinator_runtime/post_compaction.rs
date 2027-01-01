//! Reports that waited while a coordinator was compacting.

use super::*;

/// Returns saved compaction-queued turn replies that are older than (and differ from) the
/// thread's newest reply on release, preserving arrival order without duplicates.
pub(super) fn earlier_queued_replies(saved: &[String], current: Option<&str>) -> Vec<String> {
    let current_trimmed = current.map(str::trim).filter(|text| !text.is_empty());
    let mut earlier: Vec<String> = Vec::new();
    for text in saved {
        let trimmed = text.trim();
        if trimmed.is_empty() || current_trimmed == Some(trimmed) {
            continue;
        }
        if !earlier.iter().any(|existing| existing == trimmed) {
            earlier.push(trimmed.to_string());
        }
    }
    earlier
}

pub(super) fn push_unattempted(
    item: DeliveryItem,
    notes: &mut Vec<QueuedCoordinatorNote>,
    seqs: &mut HashMap<SessionKey, u64>,
) {
    match item {
        DeliveryItem::Note(note) => notes.push(note),
        DeliveryItem::Report { seq, report } if seq != u64::MAX => {
            seqs.entry(report.thread.key())
                .and_modify(|existing| *existing = (*existing).min(seq))
                .or_insert(seq);
        }
        DeliveryItem::Report { .. } => {}
    }
}

pub(super) enum BatchedPostCompactionItem {
    Note(QueuedCoordinatorNote),
    FinishedReport {
        seq: u64,
        report: PendingReport,
        message: String,
        report_key: (SessionKey, String),
        send_request_id: String,
        finished_text: Option<String>,
        saved_queued_count: usize,
        held_count: usize,
        auto_resolve_thread: bool,
        gbots_finished: Option<bool>,
    },
}

impl BatchedPostCompactionItem {
    pub(super) fn message(&self) -> &str {
        match self {
            Self::Note(note) => &note.message,
            Self::FinishedReport { message, .. } => message,
        }
    }
}

/// Resolves a worker whose finished report reached its coordinator, unless it is kept for more work.
/// `false` only when the database could not be opened.
pub(super) fn resolve_finished_thread(state: &AppState, thread: &ThreadRecord) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repo
        .get_session(&thread.project_id, &thread.session_id)
        .ok()
        .flatten();
    let title = session
        .as_ref()
        .map(coordinators::session_title_of)
        .unwrap_or_default();
    let runtime = session.as_ref().and_then(|s| s.get("runtimeSettings"));
    let finished_count = coordinators::list_work_items(&db, &thread.coordinator_key())
        .ok()
        .map(|items| {
            items
                .iter()
                .filter(|item| {
                    item.dropped_at.is_none()
                        && (item.finished_at.is_some() || item.status == "finished")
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
        let _ = set_thread_resolved(&db, &thread.project_id, &thread.session_id, true);
        coordinators::clear_read_grants(&db, &thread.project_id, &thread.session_id);
    }
    true
}

pub(super) fn republish_coordinator_panels(state: &Arc<AppState>) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    for (pid, sid) in coordinators::refresh_coordinator_panels(&db, &repo) {
        republish_session_chat(state, &pid, &sid);
    }
}

/// Whether `coordinator` still takes messages itself: open, and not handed over to another chat.
async fn still_takes_reports(state: &Arc<AppState>, coordinator: &SessionKey) -> bool {
    let (state, expected) = (state.clone(), coordinator.clone());
    tokio::task::spawn_blocking(move || {
        resolve_live_report_target(&state, &expected).as_ref() == Some(&expected)
    })
    .await
    .unwrap_or(false)
}

/// Puts a batch back for the next round.
fn put_back(
    items: Vec<BatchedPostCompactionItem>,
    notes: &mut Vec<QueuedCoordinatorNote>,
    seqs: &mut HashMap<SessionKey, u64>,
) {
    for entry in items {
        let item = match entry {
            BatchedPostCompactionItem::Note(note) => DeliveryItem::Note(note),
            BatchedPostCompactionItem::FinishedReport { seq, report, .. } => {
                DeliveryItem::Report { seq, report }
            }
        };
        push_unattempted(item, notes, seqs);
    }
}

/// Delivers accumulated post-compaction wake-worthy `Note` and `Finished` reports in arrival
/// order, combining 2+ entries into a single `send_to_coordinator` call (`Q1115`).
#[crate::one_copy]
pub(super) async fn flush_post_compaction_batch(
    state: &Arc<AppState>,
    memory: &Arc<Mutex<SupervisorMemory>>,
    coordinator: &SessionKey,
    batch: &mut Vec<BatchedPostCompactionItem>,
    unattempted_notes: &mut Vec<QueuedCoordinatorNote>,
    unattempted_seqs: &mut HashMap<SessionKey, u64>,
) -> (bool, bool) {
    if batch.is_empty() {
        return (false, false);
    }
    let items = std::mem::take(batch);
    // Later reports took time to prepare: the coordinator may have been closed or handed over since.
    if !still_takes_reports(state, coordinator).await {
        put_back(items, unattempted_notes, unattempted_seqs);
        return (false, true);
    }
    let count = items.len();
    let (wire_message, send_request_id, batch_ledger_key) = if count == 1 {
        match &items[0] {
            BatchedPostCompactionItem::Note(note) => {
                (note.message.clone(), note.send_request_id.clone(), None)
            }
            BatchedPostCompactionItem::FinishedReport {
                message,
                send_request_id,
                ..
            } => (message.clone(), send_request_id.clone(), None),
        }
    } else {
        let sections: Vec<String> = items
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                format!(
                    "--- Update {} of {} ---\n{}",
                    idx + 1,
                    count,
                    entry.message()
                )
            })
            .collect();
        let combined = format!(
            "{}{count} thread updates:\n\n{}",
            crate::session_chat_wake_recovery::BATCHED_UPDATES_START,
            sections.join("\n\n")
        );
        let ledger_key = (coordinator.clone(), combined.clone());
        let id = memory
            .lock()
            .map(|mut memory| {
                memory
                    .report_send_ids
                    .entry(ledger_key.clone())
                    .or_insert_with(|| Uuid::new_v4().to_string())
                    .clone()
            })
            .unwrap_or_else(|_| Uuid::new_v4().to_string());
        (combined, id, Some(ledger_key))
    };

    match send_to_coordinator(state, coordinator, &wire_message, &send_request_id).await {
        Ok(()) => {
            let mut held_snapshot_to_save = None;
            let mut to_settle = Vec::new();
            if let Ok(mut memory) = memory.lock() {
                if let Some(ledger_key) = batch_ledger_key {
                    memory.report_send_ids.remove(&ledger_key);
                }
                for entry in items {
                    if let BatchedPostCompactionItem::FinishedReport {
                        report,
                        report_key,
                        finished_text,
                        saved_queued_count,
                        held_count,
                        auto_resolve_thread,
                        gbots_finished,
                        ..
                    } = entry
                    {
                        memory.report_send_ids.remove(&report_key);
                        if saved_queued_count > 0 {
                            let thread_key = report.thread.key();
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
                                held_snapshot_to_save = Some((
                                    memory.held_reports.clone(),
                                    memory.held_reports_version,
                                ));
                            }
                        }
                        to_settle.push((
                            report.thread,
                            finished_text,
                            auto_resolve_thread,
                            gbots_finished,
                        ));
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
            if !to_settle.is_empty() {
                let settle_state = state.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let mut any_auto_resolved = false;
                    for (thread, finished_text, auto_resolve_thread, gbots_finished) in to_settle {
                        if let Ok(db) = open_gxserver_database(&settle_state.paths) {
                            coordinators::note_report_sent(&db, &thread.key(), true);
                        }
                        settle_report(
                            &settle_state,
                            &thread,
                            finished_text.as_deref(),
                            None,
                            false,
                        );
                        if auto_resolve_thread {
                            any_auto_resolved |= resolve_finished_thread(&settle_state, &thread);
                        }
                        if let Some(finished) = gbots_finished {
                            crate::gbots::settle_assignment_report(
                                &settle_state,
                                &thread.project_id,
                                &thread.session_id,
                                finished,
                            );
                        }
                    }
                    if any_auto_resolved {
                        republish_coordinator_panels(&settle_state);
                    }
                })
                .await;
            }
            if count >= 2 {
                let _ = state.logger.log_routine(
                    crate::logging::DiagnosticLogScenario::ServerLifecycle,
                    GxserverLogInput {
                        level: LogLevel::Info,
                        event: "coordinatorPostCompactionBatchDelivered".to_string(),
                        server_id: Some(state.metadata.server_id.clone()),
                        request_id: None,
                        client: None,
                        duration_ms: None,
                        error: None,
                        details: Some(json!({
                            "coordinatorProjectId": coordinator.0,
                            "coordinatorSessionId": coordinator.1,
                            "count": count,
                            "sendRequestId": send_request_id,
                        })),
                    },
                );
            }
            (true, false)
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
                        "batchedCount": count,
                        "sendRequestId": send_request_id,
                    })),
                },
            );
            for entry in &items {
                if let BatchedPostCompactionItem::FinishedReport { report, .. } = entry {
                    change_words(state, &report.thread.key(), |db, key| {
                        if coordinators::thread_was_told(db, key, coordinators::TELL_COMMAND) {
                            coordinators::note_report_sent(db, key, false);
                        }
                    })
                    .await;
                }
            }
            put_back(items, unattempted_notes, unattempted_seqs);
            (false, true)
        }
    }
}
