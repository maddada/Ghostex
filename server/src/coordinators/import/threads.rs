//! Move local and connected worker records without resetting delivery state.
use super::*;

pub(super) struct Transfer {
    pub receipt: TransferReceipt,
    pub moved_threads: Vec<Value>,
    pub moved_approvals: Vec<Value>,
    pub skipped_sleeping_threads: Vec<Value>,
    pub left_resolved_or_closed_count: usize,
    pub warnings: Vec<String>,
    pub moved_remote_threads: Vec<MovedRemoteThread>,
}
pub(super) fn transfer(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    attached_threads: &HashSet<(String, String, String)>,
    options: &ImportOptions,
    now: &str,
) -> Result<Transfer, DomainStateError> {
    let source_ref = create_global_session_ref(server_id, &source_key.0, &source_key.1);
    let dest_ref = create_global_session_ref(server_id, &dest_key.0, &dest_key.1);
    // 3. Relink qualifying local & remote threads, accounting for EVERY thread (including
    //    sleeping, resolved-but-still-open/parked, closed-with-coordinator, orphaned
    //    `startedByCoordinator` sessions, and remote threads) in `receipt`.
    let mut receipt = TransferReceipt::default();
    let mut moved_threads: Vec<Value> = Vec::new();
    let mut moved_approvals: Vec<Value> = Vec::new();
    let mut skipped_sleeping_threads: Vec<Value> = Vec::new();
    let mut left_resolved_or_closed_count: usize = 0;
    let mut warnings: Vec<String> = Vec::new();
    let mut seen_local_threads: HashSet<SessionKey> = HashSet::new();

    for thread in list_threads_for(db, &source_key.0, &source_key.1)? {
        seen_local_threads.insert(thread.key());
        let t_session = repository.get_session(&thread.project_id, &thread.session_id)?;
        let lifecycle = t_session
            .as_ref()
            .map(effective_lifecycle_state)
            .unwrap_or_else(|| "missing".to_string());
        let state_kind =
            classify_thread_session(t_session.as_ref(), ThreadProgress::of(&thread), now, false);
        let t_title = t_session
            .as_ref()
            .map(|s| session_display_title(s, &thread.session_id))
            .unwrap_or_else(|| thread.session_id.clone());
        let t_ref = create_global_session_ref(server_id, &thread.project_id, &thread.session_id);
        // A verified wait belongs to the worker under its current owner.
        // Leave the link in place until the task finishes and resume reconciles it.
        if options.handoff_id.is_some()
            && crate::coordinators::task_wait::detail(&thread.project_id, &thread.session_id)
                .is_some()
        {
            receipt.blocked.push(ReceiptEntry {
                kind: "thread".into(),
                id: t_ref,
                title: t_title,
                state: Some("waiting".into()),
                reason: "activeTaskWait".into(),
                owner: source_ref.clone(),
                recoverable: true,
                target_ref: None,
            });
            continue;
        }
        let is_attached = attached_threads.contains(&(
            String::new(),
            thread.project_id.clone(),
            thread.session_id.clone(),
        )) || attached_threads.contains(&(
            server_id.to_string(),
            thread.project_id.clone(),
            thread.session_id.clone(),
        ));
        let still_open_or_sleeping = matches!(lifecycle.as_str(), "running" | "sleeping");

        // CDXC:Coordinators 2026-12-13 FIX:
        // GitHub #1604: `--include-sleeping` previously dropped every thread with `resolvedAt` set
        // before checking whether the session was still sleeping/open (losing parked follow-up
        // threads silently). Now a resolved-but-still-open/sleeping thread moves when
        // `include_sleeping` or `include_parked` (preserving its resolved mark), and otherwise is
        // explicitly listed in `receipt.skipped` with its exact reason and owner.
        if thread.is_resolved() {
            let move_parked = still_open_or_sleeping
                && !options.skip_sleeping
                && (options.include_sleeping || options.include_parked || is_attached);
            if !move_parked {
                left_resolved_or_closed_count += 1;
                let reason = if thread.closed_with_coordinator_at.is_some() {
                    "closedWithCoordinator"
                } else if still_open_or_sleeping {
                    "resolvedButStillOpen"
                } else {
                    "resolvedAndClosed"
                };
                receipt.skipped.push(ReceiptEntry {
                    kind: "thread".to_string(),
                    id: t_ref.clone(),
                    title: t_title.clone(),
                    state: Some(lifecycle.to_string()),
                    reason: reason.to_string(),
                    owner: source_ref.clone(),
                    recoverable: still_open_or_sleeping
                        || thread.closed_with_coordinator_at.is_some(),
                    target_ref: None,
                });
                if still_open_or_sleeping {
                    skipped_sleeping_threads.push(json!({
                        "ref": t_ref,
                        "sessionId": thread.session_id,
                        "title": t_title,
                        "state": lifecycle,
                        "resolved": true,
                        "reason": reason,
                        "owner": source_ref,
                        "remote": false,
                        "attachedToOpenItem": is_attached,
                    }));
                }
                continue;
            }
            if !options.dry_run {
                transfer_thread_owner(db, source_key, dest_key, &thread.key(), None)?;
                let _ = clear_read_grants(db, &thread.project_id, &thread.session_id);
                let _ = db.execute(
                    &format!(
                        "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}', json(?3)) \
                         WHERE projectId = ?1 AND sessionId = ?2 AND json_type(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}') IS NOT NULL"
                    ),
                    params![
                        thread.project_id,
                        thread.session_id,
                        json!({
                            "coordinatorProjectId": dest_key.0,
                            "coordinatorSessionId": dest_key.1,
                        })
                        .to_string()
                    ],
                );
                keep_thread_under_coordinator(
                    repository,
                    &thread.project_id,
                    &thread.session_id,
                    now,
                )?;
            }
            moved_threads.push(json!({
                "ref": t_ref,
                "sessionId": thread.session_id,
                "title": t_title,
                "state": lifecycle,
                "resolved": true,
                "parkedFollowUp": true,
                "unreported": false,
                "attachedToOpenItem": is_attached,
                "needsApproval": false,
                "remote": false,
            }));
            receipt.moved.push(ReceiptEntry {
                kind: "thread".to_string(),
                id: t_ref.clone(),
                title: t_title,
                state: Some(lifecycle.to_string()),
                reason: "movedParkedSleepingThread".to_string(),
                owner: dest_ref.clone(),
                recoverable: true,
                target_ref: Some(t_ref),
            });
            continue;
        }

        let unreported_finished =
            state_kind == ThreadState::Finished && thread.reported_at.is_none();

        let should_move = match state_kind {
            ThreadState::Waiting | ThreadState::Working => true,
            ThreadState::Finished => unreported_finished || is_attached || options.include_sleeping,
            ThreadState::Sleeping => {
                if options.skip_sleeping {
                    false
                } else {
                    options.include_sleeping || is_attached
                }
            }
            ThreadState::Closed | ThreadState::Done => {
                left_resolved_or_closed_count += 1;
                let reason = if thread.closed_with_coordinator_at.is_some() {
                    "closedWithCoordinator"
                } else {
                    "threadClosed"
                };
                receipt.skipped.push(ReceiptEntry {
                    kind: "thread".to_string(),
                    id: t_ref,
                    title: t_title,
                    state: Some(lifecycle.to_string()),
                    reason: reason.to_string(),
                    owner: source_ref.clone(),
                    recoverable: thread.closed_with_coordinator_at.is_some(),
                    target_ref: None,
                });
                continue;
            }
        };
        if !should_move {
            skipped_sleeping_threads.push(json!({
                "ref": t_ref,
                "sessionId": thread.session_id,
                "title": t_title,
                "state": thread_state_label(state_kind),
                "reason": "sleepingThreadSkipped",
                "owner": source_ref,
                "remote": false,
                "attachedToOpenItem": is_attached,
            }));
            receipt.skipped.push(ReceiptEntry {
                kind: "thread".to_string(),
                id: t_ref,
                title: t_title,
                state: Some(thread_state_label(state_kind).to_string()),
                reason: "sleepingThreadSkipped".to_string(),
                owner: source_ref.clone(),
                recoverable: true,
                target_ref: None,
            });
            continue;
        }
        let needs_approval = state_kind == ThreadState::Waiting
            && t_session.as_ref().is_some_and(thread_needs_user_approval);
        if !options.dry_run {
            transfer_thread_owner(db, source_key, dest_key, &thread.key(), None)?;
            let _ = clear_read_grants(db, &thread.project_id, &thread.session_id);
            let _ = db.execute(
                &format!(
                    "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}', json(?3)) \
                     WHERE projectId = ?1 AND sessionId = ?2 AND json_type(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}') IS NOT NULL"
                ),
                params![
                    thread.project_id,
                    thread.session_id,
                    json!({
                        "coordinatorProjectId": dest_key.0,
                        "coordinatorSessionId": dest_key.1,
                    })
                    .to_string()
                ],
            );
            keep_thread_under_coordinator(repository, &thread.project_id, &thread.session_id, now)?;
        }
        if needs_approval {
            moved_approvals.push(json!({
                "threadRef": t_ref,
                "title": t_title,
                "state": "approval",
            }));
        }
        moved_threads.push(json!({
            "ref": t_ref,
            "sessionId": thread.session_id,
            "title": t_title,
            "state": thread_state_label(state_kind),
            "unreported": unreported_finished,
            "attachedToOpenItem": is_attached,
            "needsApproval": needs_approval,
            "remote": false,
        }));
        receipt.moved.push(ReceiptEntry {
            kind: "thread".to_string(),
            id: t_ref.clone(),
            title: t_title,
            state: Some(thread_state_label(state_kind).to_string()),
            reason: if unreported_finished {
                "movedUnreportedThread".to_string()
            } else {
                "movedThread".to_string()
            },
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: Some(t_ref),
        });
    }

    // 3b. Recover any open/sleeping orphaned threads that still carry `startedByCoordinator`
    //     pointing at `source_key` without a `coordinator_threads` row.
    for (okey, osess) in find_orphaned_started_threads(repository, source_key, &seen_local_threads)?
    {
        let lifecycle = effective_lifecycle_state(&osess);
        let still_open = matches!(lifecycle.as_str(), "running" | "sleeping");
        if !still_open {
            continue;
        }
        let o_ref = create_global_session_ref(server_id, &okey.0, &okey.1);
        let o_title = session_display_title(&osess, &okey.1);
        let should_recover = lifecycle == "running"
            || (!options.skip_sleeping && (options.include_sleeping || options.include_parked));
        if !should_recover {
            skipped_sleeping_threads.push(json!({
                "ref": o_ref,
                "sessionId": okey.1,
                "title": o_title,
                "state": lifecycle,
                "orphaned": true,
                "reason": "orphanedSleepingThreadSkipped",
                "owner": source_ref,
                "remote": false,
                "attachedToOpenItem": false,
            }));
            receipt.skipped.push(ReceiptEntry {
                kind: "thread".to_string(),
                id: o_ref,
                title: o_title,
                state: Some(lifecycle.to_string()),
                reason: "orphanedSleepingThreadSkipped".to_string(),
                owner: source_ref.clone(),
                recoverable: true,
                target_ref: None,
            });
            continue;
        }
        if !options.dry_run {
            link_thread(db, &okey.0, &okey.1, &dest_key.0, &dest_key.1, &o_title)?;
            let _ = db.execute(
                &format!(
                    "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}', json(?3)) \
                     WHERE projectId = ?1 AND sessionId = ?2"
                ),
                params![
                    okey.0,
                    okey.1,
                    json!({
                        "coordinatorProjectId": dest_key.0,
                        "coordinatorSessionId": dest_key.1,
                    })
                    .to_string()
                ],
            );
            let _ = keep_thread_under_coordinator(repository, &okey.0, &okey.1, &now);
        }
        moved_threads.push(json!({
            "ref": o_ref,
            "sessionId": okey.1,
            "title": o_title,
            "state": lifecycle,
            "orphanedRecovered": true,
            "unreported": false,
            "attachedToOpenItem": false,
            "needsApproval": false,
            "remote": false,
        }));
        receipt.moved.push(ReceiptEntry {
            kind: "thread".to_string(),
            id: o_ref.clone(),
            title: o_title,
            state: Some(lifecycle.to_string()),
            reason: "recoveredOrphanedThread".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: Some(o_ref),
        });
    }

    let mut moved_remote_count = 0usize;
    let mut moved_remote_threads: Vec<MovedRemoteThread> = Vec::new();
    for remote in list_remote_threads_for(db, source_key)? {
        let last_state = remote
            .last_state
            .as_deref()
            .unwrap_or("sleeping")
            .trim()
            .to_ascii_lowercase();
        let r_ref =
            create_global_session_ref(&remote.server_id, &remote.project_id, &remote.session_id);
        let r_title = if remote.title.trim().is_empty() {
            remote.session_id.clone()
        } else {
            remote.title.clone()
        };
        let is_attached = attached_threads.contains(&(
            remote.server_id.clone(),
            remote.project_id.clone(),
            remote.session_id.clone(),
        ));
        if remote.resolved_at.is_some() {
            let move_parked = !options.skip_sleeping
                && (options.include_sleeping || options.include_parked || is_attached)
                && last_state != "closed";
            if !move_parked {
                left_resolved_or_closed_count += 1;
                receipt.skipped.push(ReceiptEntry {
                    kind: "remoteThread".to_string(),
                    id: r_ref,
                    title: r_title,
                    state: Some(last_state),
                    reason: "resolvedRemoteThread".to_string(),
                    owner: source_ref.clone(),
                    recoverable: true,
                    target_ref: None,
                });
                continue;
            }
            if !options.dry_run {
                let key: RemoteThreadKey = (
                    remote.server_id.clone(),
                    remote.project_id.clone(),
                    remote.session_id.clone(),
                );
                transfer_thread_owner(
                    db,
                    source_key,
                    dest_key,
                    &(key.1.clone(), key.2.clone()),
                    Some(&key.0),
                )?;

                moved_remote_threads.push(MovedRemoteThread {
                    key,
                    previous_coordinator: source_key.clone(),
                    coordinator: dest_key.clone(),
                });
            }
            moved_remote_count += 1;
            moved_threads.push(json!({
                "ref": r_ref,
                "sessionId": remote.session_id,
                "serverId": remote.server_id,
                "title": r_title,
                "state": last_state,
                "resolved": true,
                "parkedFollowUp": true,
                "unreported": false,
                "attachedToOpenItem": is_attached,
                "needsApproval": false,
                "remote": true,
            }));
            receipt.moved.push(ReceiptEntry {
                kind: "remoteThread".to_string(),
                id: r_ref.clone(),
                title: r_title,
                state: Some(last_state),
                reason: "movedParkedRemoteThread".to_string(),
                owner: dest_ref.clone(),
                recoverable: true,
                target_ref: Some(r_ref),
            });
            continue;
        }
        let unreported_finished = last_state == "finished" && remote.reported_at.is_none();
        let should_move = match last_state.as_str() {
            "working" | "waiting" => true,
            "finished" => unreported_finished || is_attached || options.include_sleeping,
            "sleeping" | "unreachable" => {
                if options.skip_sleeping {
                    false
                } else {
                    options.include_sleeping || is_attached
                }
            }
            "closed" | "done" => {
                left_resolved_or_closed_count += 1;
                receipt.skipped.push(ReceiptEntry {
                    kind: "remoteThread".to_string(),
                    id: r_ref,
                    title: r_title,
                    state: Some(last_state),
                    reason: "remoteThreadClosedOrDone".to_string(),
                    owner: source_ref.clone(),
                    recoverable: false,
                    target_ref: None,
                });
                continue;
            }
            _ => options.include_sleeping || is_attached,
        };
        if !should_move {
            skipped_sleeping_threads.push(json!({
                "ref": r_ref,
                "sessionId": remote.session_id,
                "serverId": remote.server_id,
                "title": r_title,
                "state": last_state,
                "reason": "sleepingRemoteThreadSkipped",
                "owner": source_ref,
                "remote": true,
                "attachedToOpenItem": is_attached,
            }));
            receipt.skipped.push(ReceiptEntry {
                kind: "remoteThread".to_string(),
                id: r_ref,
                title: r_title,
                state: Some(last_state),
                reason: "sleepingRemoteThreadSkipped".to_string(),
                owner: source_ref.clone(),
                recoverable: true,
                target_ref: None,
            });
            continue;
        }
        if !options.dry_run {
            let key: RemoteThreadKey = (
                remote.server_id.clone(),
                remote.project_id.clone(),
                remote.session_id.clone(),
            );
            transfer_thread_owner(
                db,
                source_key,
                dest_key,
                &(key.1.clone(), key.2.clone()),
                Some(&key.0),
            )?;
            moved_remote_threads.push(MovedRemoteThread {
                key,
                previous_coordinator: source_key.clone(),
                coordinator: dest_key.clone(),
            });
        }
        moved_remote_count += 1;
        moved_threads.push(json!({
            "ref": r_ref,
            "sessionId": remote.session_id,
            "serverId": remote.server_id,
            "title": r_title,
            "state": last_state,
            "unreported": unreported_finished,
            "attachedToOpenItem": is_attached,
            "needsApproval": last_state == "waiting",
            "remote": true,
        }));
        receipt.moved.push(ReceiptEntry {
            kind: "remoteThread".to_string(),
            id: r_ref.clone(),
            title: r_title,
            state: Some(last_state),
            reason: "movedRemoteThread".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: Some(r_ref),
        });
    }
    if moved_remote_count > 0 && options.dry_run {
        warnings.push(format!(
            "Would move {moved_remote_count} remote thread(s); their remote computer's stored peer tag will be updated when reachable (offline peers keep {source_ref} until re-linked)."
        ));
    }

    Ok(Transfer {
        receipt,
        moved_threads,
        moved_approvals,
        skipped_sleeping_threads,
        left_resolved_or_closed_count,
        warnings,
        moved_remote_threads,
    })
}
