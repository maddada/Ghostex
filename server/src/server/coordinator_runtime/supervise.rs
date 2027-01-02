//! Looks at every open thread and collects the reports that are due.

use super::*;

/// Whether the thread still waits on the prompt a report about it was worded from, read again
/// right before the report goes out.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User (Q1293, "all three"): a "waiting for an answer" report reached the coordinator after the
/// user had already answered the card in the thread, and the coordinator asked them again. The
/// report is worded on the tick and sent later (after the reports before it, or a busy
/// coordinator's retries), so it is checked again just before sending and dropped when the thread
/// stopped waiting or waits on something else by then; that something else gets its own report on
/// the next tick. The relayed card (coordinators/relay.rs) and the report's note cover a report
/// that still lands late.
pub(super) fn still_waits_on(state: &AppState, thread: &ThreadRecord, key: &str) -> bool {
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
    if effective_lifecycle_state(&session) != "running" {
        return false;
    }
    let now_iso = crate::presentation::now_iso();
    let as_run = ThreadProgress {
        resolved: false,
        has_run: true,
    };
    let waiting = classify_thread_session(Some(&session), as_run, &now_iso, false)
        == ThreadState::Waiting
        || coordinators::waits_on_screen(&session);
    waiting && waiting_report_prompt(&session).0 == key
}

/// One tick of supervision over every thread: their states, their reports, and the verdicts the
/// other surfaces read (coordinators/live.rs).
pub(super) fn supervise(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coordinator_keys: &[coordinators::CoordinatorKeyLifecycle],
    sessions: &mut coordinators::TickSessionCache<'_>,
    memory: &mut SupervisorMemory,
    threads: Vec<ThreadRecord>,
) -> TickOutput {
    crate::notification_feed::read_settled_worker_failures(state, repository);
    // One on its way to another computer hears nothing here; its threads wait as a closed one's do,
    // and report there once it is open.
    let Ok(on_their_way) = crate::coordinator_move::on_their_way(db) else {
        return TickOutput::default();
    };
    let staying: Vec<_> = coordinator_keys
        .iter()
        .filter(|coordinator| !on_their_way.contains(&coordinator.key))
        .cloned()
        .collect();
    let coordinator_keys = staying.as_slice();
    repair_empryo_coordinator_roles(state, db, repository, coordinator_keys, sessions, memory);
    probe_antigravity_coordinators(state, coordinator_keys, sessions);
    let unresolved_keys: HashSet<SessionKey> = threads
        .iter()
        .filter(|thread| !thread.is_resolved())
        .map(ThreadRecord::key)
        .collect();
    let held_before = memory.held_reports.len();
    memory
        .held_reports
        .retain(|key, _| unresolved_keys.contains(key));
    memory
        .compaction_queued_replies
        .retain(|key, _| unresolved_keys.contains(key));
    if memory.held_reports.len() != held_before {
        memory.held_reports_version = memory.held_reports_version.saturating_add(1);
        coordinators::save_held_reports_versioned(
            &state.paths,
            &memory.held_reports,
            memory.held_reports_version,
        );
    }
    // A thread its coordinator's close took with it waits for the coordinator's restore, which
    // brings it back; reporting it closed meanwhile would mark it done.
    let open = threads
        .into_iter()
        .filter(|thread| !thread.is_resolved() && thread.closed_with_coordinator_at.is_none())
        .collect::<Vec<_>>();
    let open_keys = open.iter().map(ThreadRecord::key).collect::<HashSet<_>>();
    memory
        .not_working_since
        .retain(|key, _| open_keys.contains(key));
    memory
        .stopped_since
        .retain(|key, _| open_keys.contains(key));
    memory
        .transcript_gates
        .retain(|key, _| open_keys.contains(key));
    memory
        .transcript_paths
        .retain(|key, _| open_keys.contains(key));
    memory
        .delivery_checked_at
        .retain(|key, _| open_keys.contains(key));
    memory
        .undelivered_idle_since
        .retain(|key, _| open_keys.contains(key));
    memory.stalls.retain(|key, _| open_keys.contains(key));
    memory.idle_waits.retain(|key, _| open_keys.contains(key));
    memory.long_tasks.retain(|key, _| open_keys.contains(key));
    memory
        .activity_read_at
        .retain(|key, _| open_keys.contains(key));
    memory.turns.retain(|key, _| open_keys.contains(key));
    // Before the early return below: an outage with no open thread must not count either.
    let now = now_ms();
    if crate::network_status::offline_since().is_some() {
        pause_for_outage(&mut memory.retry, now);
    }
    let offline = follow_network(memory, crate::network_status::offline_since(), now);
    let now_iso = crate::presentation::now_iso();
    let compactions = memory.compactions.tick(
        state,
        db,
        repository,
        coordinator_keys,
        sessions,
        &mut memory.coordinator_transcript_gates,
        &memory.in_flight,
        &memory.retry,
        offline,
        now,
        &now_iso,
    );
    memory
        .compactions
        .hold_for_the_user(coordinator_keys, sessions, now);
    let mut live: HashMap<SessionKey, coordinators::ThreadLive> = HashMap::new();
    let mut pending: std::collections::BTreeMap<SessionKey, Vec<PendingReport>> =
        std::collections::BTreeMap::new();
    if open.is_empty() {
        coordinators::replace_thread_live(live);
        let changes =
            coordinators::replace_session_quiet(coordinators::QuietOwner::Threads, HashMap::new());
        super::session_stall_runtime::publish_stuck_changes(
            state,
            db,
            repository,
            coordinators::QuietOwner::Threads,
            changes,
        );
        if offline {
            return TickOutput {
                deliveries: Vec::new(),
                compactions,
                ..Default::default()
            };
        }
        for coordinator in memory.back_lines.keys() {
            pending.entry(coordinator.clone()).or_default();
        }
        for coordinator in memory.compactions.coordinators_with_ready_notes() {
            pending.entry(coordinator).or_default();
        }
        let deliveries = collect_deliveries(state, db, sessions, memory, pending, now);
        return TickOutput {
            deliveries,
            compactions,
            ..Default::default()
        };
    }
    let mut coordinator_alive: HashMap<SessionKey, bool> = HashMap::new();
    let mut projects: HashMap<String, Option<Value>> = HashMap::new();
    let mut names: Option<HashMap<String, String>> = None;
    // What the workers told their coordinators, and which of them know how (worker_words.rs).
    let mut words = coordinators::words_now(db, now);
    let mut told: Option<HashSet<SessionKey>> = None;
    for mut thread in open {
        let coordinator_key = thread.coordinator_key();
        let alive = *coordinator_alive
            .entry(coordinator_key.clone())
            .or_insert_with(|| {
                !on_their_way.contains(&coordinator_key)
                    && !coordinators::is_session_retired_owner(db, &coordinator_key)
                    && sessions.get(&coordinator_key).is_some_and(|session| {
                        matches!(
                            effective_lifecycle_state(&session).as_str(),
                            "running" | "sleeping"
                        )
                    })
            });
        // A closed coordinator has nobody to report to; its threads wait until it is resumed.
        if !alive {
            continue;
        }
        let key = thread.key();
        let session = sessions.get(&key);
        let Some(session) = session else {
            memory.not_working_since.remove(&key);
            pending
                .entry(coordinator_key)
                .or_default()
                .push(PendingReport {
                    sender: closed_sender(state, &thread),
                    thread,
                    kind: ReportKind::Closed,
                    session: None,
                });
            continue;
        };
        let lifecycle = effective_lifecycle_state(&session);
        if lifecycle != "stopped" {
            memory.stopped_since.remove(&key);
        }
        if lifecycle == "stopped" {
            memory.not_working_since.remove(&key);
            // CDXC:Coordinators 2026-11-10 WHY: a coordinator's message to a thread it resolved
            // (or `coordinator reopen`) reopens it while its session is still being woken, and the
            // session reads closed until the wake ends. The tick in between reported the thread
            // closed and marked it done again, so nothing watched the turn the message started and
            // its report never reached the coordinator (GitHub #531). A thread is reported closed
            // only once its session has stayed closed for `CLOSED_GRACE_MS`.
            let since = *memory.stopped_since.entry(key.clone()).or_insert(now);
            if now - since < CLOSED_GRACE_MS {
                continue;
            }
            let project = projects
                .entry(thread.project_id.clone())
                .or_insert_with(|| repository.get_project(&thread.project_id).ok().flatten())
                .clone();
            pending
                .entry(coordinator_key)
                .or_default()
                .push(PendingReport {
                    sender: sender_for(
                        state,
                        project.as_ref(),
                        &session,
                        &thread,
                        names.get_or_insert_with(|| agent_names(repository)),
                    ),
                    thread,
                    kind: ReportKind::Closed,
                    session: Some((*session).clone()),
                });
            continue;
        }
        if !matches!(lifecycle.as_str(), "running" | "sleeping") {
            // `missing` / `unknown`: the provider has not been probed or died; nothing to report yet.
            continue;
        }
        // It is getting another agent: that it sleeps and starts for it is no turn that ended
        // (joined_chat/role.rs `settle_thread`).
        if crate::agents::draft_agent_switch_in_progress(&key.0, &key.1) {
            memory.not_working_since.remove(&key);
            memory.stalls.remove(&key);
            memory.idle_waits.remove(&key);
            continue;
        }
        // CDXC:Coordinators 2026-11-14 DECISION in coordinators/stopped_by_restart.rs (GitHub #608,
        // Q3234): a thread a restart cut off gets no nudge and no report until it works again.
        if coordinators::held_by_restart(&session) {
            if coordinators::worked_since_restart(&session) {
                coordinators::release_thread(repository, &session);
                sessions.invalidate(&key);
            } else {
                memory.not_working_since.remove(&key);
                memory.stalls.remove(&key);
                memory.idle_waits.remove(&key);
                continue;
            }
        }
        // Its terminal ended under it: the self-heal restarts it and sends the one report about it,
        // so its stale "working" hooks neither count as quiet nor end as a finished turn.
        let heal_report = crate::session_self_heal::pending_report(&key);
        if heal_report.is_some()
            || crate::session_self_heal::daemon_lost(&thread.project_id, &thread.session_id)
        {
            memory.not_working_since.remove(&key);
            memory.stalls.remove(&key);
            memory.idle_waits.remove(&key);
            if let Some(report) = heal_report {
                let project = projects
                    .entry(thread.project_id.clone())
                    .or_insert_with(|| repository.get_project(&thread.project_id).ok().flatten())
                    .clone();
                pending
                    .entry(coordinator_key)
                    .or_default()
                    .push(PendingReport {
                        sender: sender_for(
                            state,
                            project.as_ref(),
                            &session,
                            &thread,
                            names.get_or_insert_with(|| agent_names(repository)),
                        ),
                        thread,
                        kind: ReportKind::SelfHeal { report },
                        session: Some((*session).clone()),
                    });
            }
            continue;
        }
        // The supervisor reads the session's own state; "starting" is a presentation notion.
        let as_run = ThreadProgress {
            resolved: false,
            has_run: true,
        };
        let hook_state = classify_thread_session(Some(&session), as_run, &now_iso, false);
        let reported_ms = thread.reported_at.as_deref().and_then(parse_iso_ms_opt);
        let state_now = if is_running_empryo(&session) {
            empryo_thread_state(db, memory, &mut thread, &session, hook_state)
        } else if hook_state == ThreadState::Waiting && coordinators::waits_on_screen(&session) {
            ThreadState::Waiting
        } else if hook_state != ThreadState::Working
            && hook_state != ThreadState::Sleeping
            && thread.observed_working
            && crate::accounts::api_errors::failed_turn_since(&session).is_none()
            && coordinators::thread_prompt(&session).is_none()
        {
            // CDXC:Coordinators 2026-11-02 WHY: A question or permission prompt keeps the asking turn open in the transcript, so the transcript check read a Claude thread stuck on a permission prompt as working and its orchestrator got no "waiting for an answer" until someone's screen read recorded a screen wait (tester report, 2026-11-02). The stored card the hook wrote is the stronger evidence, so the transcript is not asked while one is shown.
            // Only a thread about to be reported pays for the transcript read.
            let reading = read_turn(
                memory.transcript_gates.entry(key.clone()).or_default(),
                &session,
            );
            let working = reading.open;
            memory.turns.insert(key.clone(), reading);
            if working {
                ThreadState::Working
            } else {
                hook_state
            }
        } else if hook_state == ThreadState::Finished
            && coordinators::thread_prompt(&session).is_none()
        {
            // CDXC:Coordinators 2026-11-06 WHY: a turn a Ghostex nudge, a coordinator's message or a
            // queued task notification starts after the thread's last report can run without its
            // hooks saying so (they were reset to idle by a restart or a wake, or the harness turn
            // fires none), so the board called it parked and its end was never reported. Its
            // transcript says whether a turn newer than that report is open; the read is cached
            // until the file changes, so an idle thread costs a `stat` a tick.
            let reading = read_turn(
                memory.transcript_gates.entry(key.clone()).or_default(),
                &session,
            );
            let new_turn = reading.open
                && match (reading.started_ms, reported_ms) {
                    (Some(started), Some(reported)) => started > reported,
                    (_, None) => true,
                    (None, Some(_)) => false,
                };
            memory.turns.insert(key.clone(), reading);
            if new_turn {
                ThreadState::Working
            } else {
                hook_state
            }
        } else if hook_state == ThreadState::Working
            && coordinators::thread_prompt(&session).is_none()
        {
            /*
            CDXC:Coordinators 2026-11-13 DECISION:
            Coordinator, after G2z88 was nudged again and again while idle (see CDXC:Coordinators 2026-11-13 in session_status/model.rs): "Never nudge the same session again after it answered a nudge with no new work, until something new happens (new output, a new message, its turn starts again)." A thread whose hooks still say working, but whose transcript's newest turn was started by Ghostex's stall nudge and has ended, answered the nudge and took nothing new since, so it is finished, not quiet: no second nudge and no second "no new output" report. Any new prompt (a message, a task notification) opens a new turn and makes it working again. The read is cached until the transcript changes.
            */
            let finish_decision_needs_fresh_read = memory.not_working_since.contains_key(&key)
                || memory
                    .turns
                    .get(&key)
                    .is_none_or(|reading| reading.answered_stall_nudge || !reading.open);
            let read_due = finish_decision_needs_fresh_read
                || memory
                    .activity_read_at
                    .get(&key)
                    .is_none_or(|at| now - at >= ACTIVITY_READ_EVERY_MS);
            if read_due {
                memory.activity_read_at.insert(key.clone(), now);
                let reading = read_turn(
                    memory.transcript_gates.entry(key.clone()).or_default(),
                    &session,
                );
                memory.turns.insert(key.clone(), reading);
            }
            let reading = memory.turns.get(&key);
            let answered = reading.is_some_and(|reading| reading.answered_stall_nudge);
            let open = reading.is_some_and(|reading| reading.open);
            // A turn that ended and then only Claude's idle compaction is finished too
            // (CDXC:Coordinators 2026-11-18 in coordinators/idle_compaction.rs).
            if answered || (!open && coordinators::idle_compacted_after_turn_end(&session)) {
                ThreadState::Finished
            } else {
                hook_state
            }
        } else {
            hook_state
        };
        // A working thread's line, and whether a sleeping thread's turn never ended, come from its
        // transcript too; a working one is read at most every `ACTIVITY_READ_EVERY_MS`.
        let read_due = match state_now {
            ThreadState::Working => memory
                .activity_read_at
                .get(&key)
                .is_none_or(|at| now - at >= ACTIVITY_READ_EVERY_MS),
            ThreadState::Sleeping => true,
            _ => false,
        };
        if read_due {
            memory.activity_read_at.insert(key.clone(), now);
            let reading = read_turn(
                memory.transcript_gates.entry(key.clone()).or_default(),
                &session,
            );
            memory.turns.insert(key.clone(), reading);
        }
        let turn_open = state_now != ThreadState::Working
            && memory.turns.get(&key).is_some_and(|turn| turn.open);
        if state_now != ThreadState::Working {
            memory.stalls.remove(&key);
        }
        if !matches!(state_now, ThreadState::Finished | ThreadState::Sleeping) {
            memory.idle_waits.remove(&key);
        }
        let resting = !turn_open
            && matches!(state_now, ThreadState::Finished | ThreadState::Sleeping)
            && crate::claude_cloud::waits_on_cloud_subworkers(db, repository, &key);
        let report = match state_now {
            ThreadState::Working => {
                memory.not_working_since.remove(&key);
                forget_opencode_wait(&key);
                if offline {
                    memory.held_coordinators.insert(coordinator_key.clone());
                }
                if !thread.observed_working {
                    let _ = set_thread_observed_working(db, &thread.project_id, &thread.session_id);
                }
                let stalled = memory
                    .stalls
                    .entry(key.clone())
                    .or_insert_with(|| coordinators::StallWatch::resumed(&session, now))
                    .observe(&session, now)
                    .map(|due| ReportKind::Stalled { due });
                let too_much = memory
                    .long_tasks
                    .entry(key.clone())
                    .or_insert_with(|| coordinators::LongTaskWatch::new(now))
                    .observe(now, || {
                        if !coordinators::is_coordinator_v2(db, &coordinator_key) {
                            return None;
                        }
                        let files = coordinators::files_changed(&key, &session);
                        coordinators::parts_left(
                            db,
                            &coordinator_key,
                            "",
                            &key,
                            &thread.task,
                            files,
                        )
                    });
                stalled.or(too_much.map(|due| ReportKind::LongTask { due }))
            }
            ThreadState::Waiting => {
                memory.not_working_since.remove(&key);
                let (prompt_key, mut summary) = waiting_report_prompt(&session);
                let pending_secret = crate::secret_requests::pending_for_session(
                    &thread.project_id,
                    &thread.session_id,
                )
                .into_iter()
                .next();
                if let Some(secret) = pending_secret {
                    if thread.reported_prompt_key.as_deref() == Some(prompt_key.as_str()) {
                        None
                    } else if coordinators::is_coordinator_v2(db, &coordinator_key) {
                        // A worker thread's secret card is forwarded straight into the
                        // Pings of the coordinator chat (CDXC:Secrets 2026-12-16): record a
                        // passive digest line instead of waking the v2 coordinator.
                        let thread_title = coordinators::session_title_of(&session);
                        let _ = coordinators::record_thread_report(
                            db,
                            &thread.project_id,
                            &thread.session_id,
                            None,
                            Some(&prompt_key),
                        );
                        coordinators::record_coordinator_digest(
                            db,
                            &coordinator_key,
                            &format!(
                                "Thread \"{thread_title}\" opened a secret request card (\"{}\") directly in your chat (the user answers it here; never tell them to open the worker thread)",
                                secret.label
                            ),
                        );
                        None
                    } else {
                        summary = format!(
                            "{summary}\n\nThis secret card is also open at the top of the user's Pings here in your chat. Never ask for the secret in chat or tell the user to open the worker thread to type it."
                        );
                        Some(ReportKind::Waiting {
                            key: prompt_key,
                            summary,
                        })
                    }
                } else {
                    // A card the coordinator's chat relays is the user's to answer there
                    // (coordinators/relay.rs), an approval or any other screen the thread waits on.
                    if coordinators::relay_card(&session).is_some() {
                        summary = format!("{summary}\n\n{}", coordinators::RELAYED_REPORT_NOTE);
                    } else if coordinators::question_can_become_ping(&session) {
                        summary =
                            format!("{summary}\n\n{}", coordinators::WORKER_QUESTION_REPORT_NOTE);
                    }
                    (thread.reported_prompt_key.as_deref() != Some(prompt_key.as_str())).then_some(
                        ReportKind::Waiting {
                            key: prompt_key,
                            summary,
                        },
                    )
                }
            }
            ThreadState::Finished | ThreadState::Sleeping if thread.observed_working => {
                let since = *memory.not_working_since.entry(key.clone()).or_insert(now);
                // Ghostex is still trying to get past a refused request: one report once that
                // worked or it stopped (accounts/refused_request.rs).
                (now - since >= FINISH_STABILITY_MS
                    && !crate::accounts::refused_request::recovery_pending(&session))
                .then_some(ReportKind::Finished {
                    cut_off: state_now == ThreadState::Sleeping && turn_open,
                })
            }
            ThreadState::Finished | ThreadState::Sleeping => {
                let without_a_word = words
                    .overdue
                    .get(&key)
                    .copied()
                    .filter(|_| {
                        // A chat Ghostex is compacting or retrying can't answer, and one whose
                        // cloud subworkers work has nothing to say yet.
                        !resting
                            && !crate::accounts::refused_request::recovery_pending(&session)
                            && !crate::owner_asks::waits_for_user(&session)
                            && !coordinators::task_wait::active(&session)
                            && crate::presentation::session_background_work_detected_at(&session)
                                .is_none()
                    })
                    .map(|overdue| ReportKind::WithoutAWord { overdue });
                if without_a_word.is_some() {
                    without_a_word
                } else {
                    idle_wait_report(
                        db, memory, &thread, &session, turn_open, resting, &mut told, now,
                    )
                    .or_else(|| {
                        if resting {
                            return None;
                        }
                        let (max_age_reached, idle_flush_due) = {
                            let held = memory.held_reports.get(&key)?;
                            // An answer to Ghostex's own reminder that said nothing new waits for the
                            // thread's next report (`reminder_answer_has_nothing_new`).
                            if held.is_empty()
                                || memory
                                    .turns
                                    .get(&key)
                                    .is_some_and(|turn| turn.answered_reminder)
                            {
                                return None;
                            }
                            let job_runs = memory.idle_waits.get(&key).is_some_and(|watch| {
                                watch.reason() == Some(coordinators::IdleWaitReason::JobRunning)
                            });
                            let oldest_held_at =
                                held.first().map(|item| item.held_at_ms).unwrap_or(now);
                            let last_held_at =
                                held.last().map(|item| item.held_at_ms).unwrap_or(now);
                            let max_age_reached =
                                now - oldest_held_at >= coordinators::held_report_max_age_ms();
                            let idle_flush_due = !job_runs
                                && crate::presentation::session_background_work_detected_at(
                                    &session,
                                )
                                .is_none()
                                && now - last_held_at >= coordinators::held_report_idle_flush_ms();
                            (max_age_reached, idle_flush_due)
                        };
                        if !(max_age_reached || idle_flush_due) {
                            return None;
                        }
                        // CDXC:Coordinators 2026-12-12 DECISION (`Q1095 hold-polling-turns`):
                        // On v2 coordinators, intermediate polling/in-between turns already update the
                        // passive digest when held and must not flush into a coordinator wake-up after
                        // 10/30 minutes while CI, TestFlight, or builds are still running. Prune stale
                        // held entries quietly; genuine stalls/unfinished waits still wake via
                        // `idle_wait_report` round 2+. v1 coordinators keep `HeldIdleFlush` unchanged.
                        if coordinators::is_coordinator_v2(db, &coordinator_key) {
                            memory.held_reports.remove(&key);
                            memory.held_reports_version =
                                memory.held_reports_version.saturating_add(1);
                            let snapshot = memory.held_reports.clone();
                            let version = memory.held_reports_version;
                            coordinators::save_held_reports_versioned(
                                &state.paths,
                                &snapshot,
                                version,
                            );
                            return None;
                        }
                        Some(ReportKind::HeldIdleFlush)
                    })
                }
            }
            _ => None,
        };
        let turn = memory.turns.get(&key);
        live.insert(
            key.clone(),
            coordinators::ThreadLive {
                working: state_now == ThreadState::Working,
                on_cloud: resting,
                waits_for: matches!(state_now, ThreadState::Finished | ThreadState::Sleeping)
                    .then(|| words.waits.remove(&key))
                    .flatten(),
                activity: (state_now == ThreadState::Working)
                    .then(|| {
                        turn.and_then(|turn| turn.last_words.clone().or(turn.started_by.clone()))
                    })
                    .flatten()
                    .map(|words| coordinators::report_headline(&words, 140)),
                turn_started_ms: (state_now == ThreadState::Working)
                    .then(|| turn.and_then(|turn| turn.started_ms))
                    .flatten(),
                unfinished: matches!(state_now, ThreadState::Finished | ThreadState::Sleeping)
                    .then(|| {
                        memory
                            .idle_waits
                            .get(&key)
                            .and_then(|watch| watch.reason().map(|reason| (reason, watch.since())))
                    })
                    .flatten(),
            },
        );
        let report = match report {
            Some(report) => Some(report),
            None => pending_delivery(db, memory, &thread, &session, state_now, now),
        };
        if let Some(kind) = report {
            let project = projects
                .entry(thread.project_id.clone())
                .or_insert_with(|| repository.get_project(&thread.project_id).ok().flatten())
                .clone();
            pending
                .entry(coordinator_key)
                .or_default()
                .push(PendingReport {
                    sender: sender_for(
                        state,
                        project.as_ref(),
                        &session,
                        &thread,
                        names.get_or_insert_with(|| agent_names(repository)),
                    ),
                    thread,
                    kind,
                    session: Some((*session).clone()),
                });
        }
    }
    // A thread whose working verdict changed republishes its session, so the sidebar's
    // `coordinatorThreadState` (coordinators/presentation.rs) follows without waiting for a hook.
    let flipped: Vec<SessionKey> = live
        .iter()
        .filter(|(key, entry)| {
            coordinators::thread_live(&key.0, &key.1).map(|previous| previous.working)
                != Some(entry.working)
        })
        .map(|(key, _)| key.clone())
        .collect();
    coordinators::replace_thread_live(live);
    for (project_id, session_id) in flipped {
        let _ =
            schedule_presentation_session_delta(state, db, repository, &project_id, &session_id);
    }
    let changes = coordinators::replace_session_quiet(
        coordinators::QuietOwner::Threads,
        memory
            .stalls
            .iter()
            .map(|(key, watch)| {
                (
                    key.clone(),
                    watch.view(now, coordinators::THREAD_STUCK_ROUNDS),
                )
            })
            .chain(
                memory
                    .idle_waits
                    .iter()
                    .filter_map(|(key, watch)| Some((key.clone(), watch.view(now)?))),
            )
            .collect(),
    );
    super::session_stall_runtime::publish_stuck_changes(
        state,
        db,
        repository,
        coordinators::QuietOwner::Threads,
        changes,
    );
    if offline {
        memory.held_coordinators.extend(pending.into_keys());
        return TickOutput {
            deliveries: Vec::new(),
            compactions,
            ..Default::default()
        };
    }
    for coordinator in memory.back_lines.keys() {
        pending.entry(coordinator.clone()).or_default();
    }
    for coordinator in memory.compactions.coordinators_with_ready_notes() {
        pending.entry(coordinator).or_default();
    }
    let deliveries = collect_deliveries(state, db, sessions, memory, pending, now);
    TickOutput {
        deliveries,
        compactions,
        ..Default::default()
    }
}

/// Whether a pending report is urgent (Needs you, question, approval, or Blocked) and must bypass
/// the coordinator compaction queue so the coordinator handles it without waiting.
pub(super) fn is_urgent_report(
    report: &PendingReport,
    turns: &HashMap<SessionKey, TurnReading>,
) -> bool {
    match &report.kind {
        ReportKind::Waiting { .. } => true,
        ReportKind::Finished { cut_off: false } => finished_report_reply_text(report, turns)
            .as_deref()
            .is_some_and(coordinators::report_needs_user_or_blocked),
        _ => false,
    }
}

fn collect_deliveries(
    state: &AppState,
    db: &rusqlite::Connection,
    sessions: &mut coordinators::TickSessionCache<'_>,
    memory: &mut SupervisorMemory,
    mut pending: std::collections::BTreeMap<SessionKey, Vec<PendingReport>>,
    now: i64,
) -> Vec<Delivery> {
    let mut limit_resumes = ready_limit_resume_lines(db, now);
    for coordinator in limit_resumes.keys() {
        pending.entry(coordinator.clone()).or_default();
    }
    let mut deliveries = Vec::new();
    for (coordinator, reports) in pending {
        let holding = memory.compactions.is_holding(&coordinator);
        // GitHub #810 (CDXC in coordinator_compaction.rs): queue non-urgent thread reports in
        // arrival order while this coordinator is compacting. Urgent reports (Needs you, question,
        // Blocked) bypass the compaction gate and deliver right away. Save each queued Finished
        // turn's reply text so a subsequent turn before compaction ends cannot replace and lose it.
        let reports = if holding {
            let (urgent, queueable): (Vec<_>, Vec<_>) = reports
                .into_iter()
                .partition(|report| is_urgent_report(report, &memory.turns));
            for report in &queueable {
                // An OpenCode file still behind the turn's end holds an interim line, not a reply,
                // and what this tick read of it may be older than the read that was waited for.
                if let (ReportKind::Finished { cut_off }, Some(session)) =
                    (&report.kind, report.session.as_ref())
                {
                    if opencode_conversation(session).is_some() {
                        let reported_ms = report
                            .thread
                            .reported_at
                            .as_deref()
                            .and_then(parse_iso_ms_opt)
                            .or_else(|| parse_iso_ms_opt(&report.thread.created_at));
                        if opencode_file(session, &report.thread.key(), reported_ms, *cut_off)
                            != OpenCodeFile::Current
                        {
                            continue;
                        }
                        memory.turns.remove(&report.thread.key());
                    }
                }
                if let Some(reply_text) = finished_report_reply_text(report, &memory.turns) {
                    let trimmed = reply_text.trim();
                    if !trimmed.is_empty() {
                        let saved = memory
                            .compaction_queued_replies
                            .entry(report.thread.key())
                            .or_default();
                        if saved.last().map(String::as_str) != Some(trimmed) {
                            saved.push(trimmed.to_string());
                        }
                    }
                }
            }
            memory
                .compactions
                .record_queued_threads(&coordinator, queueable.iter().map(|r| r.thread.key()));
            if urgent.is_empty() {
                continue;
            }
            urgent
        } else {
            reports
        };
        if memory.in_flight.contains(&coordinator) {
            continue;
        }
        // A coordinator whose own terminal ended hears once the self-heal brought it back.
        if crate::session_self_heal::daemon_lost(&coordinator.0, &coordinator.1) {
            continue;
        }
        // CDXC:Coordinators 2026-11-17 WHY: a coordinator at its own usage limit cannot read a
        // report, and one asleep in its turn on the limit's Retry-After took 206 of them in one
        // night. Its reports wait, worked out again on each tick as during an outage
        // (CDXC:OfflineHold above), and go out once a reset or account switch continues it.
        // CDXC:Coordinators 2026-11-22 FIX (Q4470): also pause the 10-minute give-up clock here
        // and check the account-pool safety net so a CLI dialog change never fires a false
        // "Coordinator stopped getting reports" alarm.
        if sessions.get(&coordinator).is_some_and(|session| {
            // Probe running Antigravity coordinators through the 5s detector cache so a quota
            // wall is detected (and Grok Bot alerted) even when nobody has its chat open.
            if effective_lifecycle_state(&session) == "running" {
                let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
                if agent.as_deref() == Some("antigravity") {
                    let rev_before = crate::presentation::presentation_revision_write_generation();
                    let write_before = crate::domain::sessions_write_generation();
                    crate::session_chat_options::SessionChatOptionDetector::new(state)
                        .detect_blocking(&coordinator.0, &coordinator.1, agent.as_deref(), false);
                    if crate::presentation::presentation_revision_write_generation() != rev_before
                        || crate::domain::sessions_write_generation() != write_before
                    {
                        sessions.invalidate(&coordinator);
                    }
                }
            }
            crate::accounts::reset_used::waits_at_usage_limit(state, &session)
        }) {
            pause_for_usage_limit(&mut memory.retry, &coordinator, now);
            continue;
        }
        if waits_for_retry(&mut memory.retry, &coordinator, now) {
            continue;
        }
        let (thread_seqs, queued_notes) = if holding {
            (HashMap::new(), Vec::new())
        } else {
            memory.compactions.take_ready_queue(&coordinator)
        };
        let mut rerouted_coords = Vec::new();
        let mut filtered_notes = Vec::with_capacity(queued_notes.len());
        for note in queued_notes {
            match live_note_owner(db, &note.thread, &coordinator) {
                NoteOwner::SameCoordinator | NoteOwner::DbError => filtered_notes.push(note),
                NoteOwner::MovedTo(new_coord) => {
                    memory.compactions.reroute_note(&new_coord, note);
                    if !rerouted_coords.contains(&new_coord) {
                        rerouted_coords.push(new_coord);
                    }
                }
                NoteOwner::UnownedOrResolved => {}
            }
        }
        for target in rerouted_coords {
            crate::server::request_report_retry(&target);
        }
        // After a failed round each update goes alone, so one that keeps failing holds back no other (GitHub #554).
        let batch_updates = !holding
            && !memory.retry.contains_key(&coordinator)
            && coordinators::is_coordinator_v2(db, &coordinator);
        let mut items: Vec<DeliveryItem> = filtered_notes
            .into_iter()
            .map(DeliveryItem::Note)
            .chain(reports.into_iter().map(|report| {
                let seq = thread_seqs
                    .get(&report.thread.key())
                    .copied()
                    .unwrap_or(u64::MAX);
                DeliveryItem::Report { seq, report }
            }))
            .collect();
        items.sort_by_key(DeliveryItem::seq);
        let back_line = if holding {
            None
        } else {
            memory.back_lines.get(&coordinator).cloned()
        };
        let limit_resume_threads = if holding {
            Vec::new()
        } else {
            limit_resumes.remove(&coordinator).unwrap_or_default()
        };
        if items.is_empty() && back_line.is_none() && limit_resume_threads.is_empty() {
            continue;
        }
        memory.in_flight.insert(coordinator.clone());
        deliveries.push(Delivery {
            coordinator,
            items,
            back_line,
            limit_resume_threads,
            batch_updates,
        });
    }
    deliveries
}
