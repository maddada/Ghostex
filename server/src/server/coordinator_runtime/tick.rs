//! The supervisor's clock.

use super::*;

pub(crate) fn start_coordinator_runtime(state: Arc<AppState>) {
    let _ = coordinators::ensure_coordinator_role_file(&state.paths);
    let mut initial_memory = SupervisorMemory::default();
    initial_memory.held_reports = coordinators::load_held_reports(&state.paths);
    coordinators::load_thread_self_actions(&state.paths);
    super::coordinator_compaction::init_compaction_note_persistence(&state.paths);
    init_report_retry(
        state.paths.clone(),
        state.metadata.server_id.as_str(),
        &mut initial_memory.retry,
    );
    let memory = Arc::new(Mutex::new(initial_memory));
    start_opencode_mirror_refresh(state.clone());
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
                // Several cards of one moment take one pass.
                () = coordinators::thread_card_change() => tokio::time::sleep(CARD_WAKE_GATHER).await,
                () = opencode_mirror_changed() => tokio::time::sleep(CARD_WAKE_GATHER).await,
            }
            let ticking = state.clone();
            let ticking_memory = memory.clone();
            let output = tokio::task::spawn_blocking(move || tick(&ticking, &ticking_memory))
                .await
                .unwrap_or_default();
            for start in output.compactions {
                tokio::spawn(run_coordinator_compaction(
                    state.clone(),
                    memory.clone(),
                    start,
                ));
            }
            for delivery in output.deliveries {
                tokio::spawn(deliver(state.clone(), memory.clone(), delivery));
            }
            for note in output.version_notes {
                tokio::spawn(coordinators::send_version_note(state.clone(), note));
            }
            for followup in output.conversion_followups {
                let followup_state = state.clone();
                tokio::spawn(async move {
                    deliver_conversion_followup(&followup_state, followup, None).await;
                });
            }
            for active in output.active_sends {
                let send_state = state.clone();
                tokio::spawn(async move {
                    deliver_active_send(&send_state, active).await;
                });
            }
            for look in output.looks {
                tokio::spawn(scout::run_look(state.clone(), look));
            }
            for answer in output.question_answers {
                tokio::spawn(coordinators::deliver_worker_question_answer(
                    (*state).clone(),
                    answer,
                ));
            }
        }
    });
}

pub(in crate::server) fn tick(
    state: &Arc<AppState>,
    memory: &Mutex<SupervisorMemory>,
) -> TickOutput {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return TickOutput::default();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut sessions = coordinators::TickSessionCache::new(&db, &repository);
    let Ok(mut coordinator_keys) = coordinators::list_coordinator_keys_with_lifecycle(&db) else {
        return TickOutput::default();
    };
    // CDXC:Coordinators 2026-11-10 WHY: supervision watches only open threads, so only those are
    // read (51 of 1,104 rows here, instead of 3.9 MB of text); the panels below read the resolved
    // ones from memory (coordinators/thread_reads.rs).
    let Ok(threads) = crate::coordinators::list_open_threads(&db) else {
        return TickOutput::default();
    };
    // A thread here that a coordinator on another computer reads (coordinators/remote_relay.rs) is
    // read the same way, so its card and wait are this computer's own reading.
    let mut screen_keys: Vec<(String, String)> = threads
        .iter()
        .filter(|thread| !thread.is_resolved())
        .map(|thread| (thread.project_id.clone(), thread.session_id.clone()))
        .collect();
    for key in crate::coordinators::watched_peer_threads() {
        if !screen_keys.contains(&key) {
            screen_keys.push(key);
        }
    }
    if let Ok(lead_links) = crate::agents::lead_links::list_lead_links(&db) {
        for link in lead_links {
            let key = link.key();
            if !screen_keys.contains(&key) {
                screen_keys.push(key);
            }
        }
    }
    for link in crate::agents::subworker_links::list_subworker_links(&db) {
        let key = link.key();
        if !link.is_remote() && link.closed_at.is_none() && !screen_keys.contains(&key) {
            screen_keys.push(key);
        }
    }
    refresh_thread_screen_waits(state, &mut sessions, &screen_keys);
    crate::coordinators::load_audit(&state.paths);
    // The relayed account cards list the saved logins from the registry as last read
    // (accounts/store.rs `switchable`); a fresh gxserver reads it once before its first panels.
    if !crate::accounts::store::loaded() {
        let _ = crate::accounts::store::read(&db);
    }
    super::side_chat_http::refresh_side_chats(state, &db, &repository);
    let open_threads: Vec<(SessionKey, SessionKey)> = threads
        .iter()
        .filter(|thread| !thread.is_resolved())
        .map(|thread| (thread.key(), thread.coordinator_key()))
        .collect();
    let Ok(mut memory) = memory.lock() else {
        return TickOutput::default();
    };
    let mut output = supervise(
        state,
        &db,
        &repository,
        &coordinator_keys,
        &mut sessions,
        &mut memory,
        threads,
    );
    drop(memory);
    db.finish_committed_writes();
    // A worker's question card that has waited a minute becomes Pings in its coordinator's Inbox,
    // before the panels below are built, so they show on this tick.
    output.question_answers = coordinators::sweep(
        state,
        &db,
        &repository,
        &mut sessions,
        &open_threads,
        now_ms(),
    );
    // Execute any queued v1 -> v2 coordinator upgrades whose coordinator and active awake
    // helper threads have all gone idle, then deliver their stop-and-forward notes and peer syncs
    // asynchronously after the blocking tick ends.
    output.conversion_followups =
        crate::coordinators::run_ready_queued_conversions(state, &db, &repository)
            .into_iter()
            .map(|(_, followup)| followup)
            .collect();
    db.finish_committed_writes();
    let mut coordinator_keys_valid = true;
    if !output.conversion_followups.is_empty() {
        sessions.invalidate_all();
        match coordinators::list_coordinator_keys_with_lifecycle(&db) {
            Ok(reloaded) => coordinator_keys = reloaded,
            Err(_) => coordinator_keys_valid = false,
        }
    }
    let coordinators_slice = coordinator_keys_valid.then_some(coordinator_keys.as_slice());
    // Coordinators on an older minor get its "What changed" note once idle (version_upgrades.rs).
    output.version_notes = crate::coordinators::due_version_notes_with_sessions(
        &db,
        coordinators_slice,
        &mut sessions,
    );
    // Active coordinator pipeline sweep (W181, Q1119 `unowned-pipeline-wake`): wake idle v2
    // coordinators when an open Outcome Item sits unowned for >=2m or a `--until` date is due.
    let sweep_now = now_ms();
    if coordinator_keys_valid && active_pipeline_sweep_due(sweep_now) {
        for wake in
            collect_active_pipeline_wakes(state, &db, &coordinator_keys, &mut sessions, sweep_now)
        {
            enqueue_active_send(&db, wake);
        }
    }
    if coordinator_keys_valid {
        output.looks = scout::due_looks(state, &db, &coordinator_keys, &mut sessions, sweep_now);
    }
    output.active_sends = take_due_active_sends(&db);
    if coordinator_hygiene_sweep_due(sweep_now) {
        for (project_id, session_id) in run_coordinator_hygiene_sweep(&db, &repository) {
            let _ = schedule_presentation_session_delta(
                state,
                &db,
                &repository,
                &project_id,
                &session_id,
            );
        }
    }
    if coordinator_keys_valid
        && super::coordinator_upkeep::run_when_due(
            state,
            &db,
            &repository,
            &coordinator_keys,
            sweep_now,
        )
    {
        sessions.invalidate_all();
    }
    // The one-line updates that are due go into the coordinators' chats with the panels below.
    coordinators::write_due_lines(&db, |(project_id, session_id)| {
        state
            .client_presence
            .is_session_viewed(project_id, session_id)
    });
    // CDXC:Coordinators 2026-11-06 WHY: the Workers rows and the board are built after the
    // supervisor's verdicts for this tick are published (coordinators/live.rs), so a thread's
    // state reaches the board on the tick it changed, from the same reading its reports use.
    for (project_id, session_id) in
        crate::coordinators::refresh_coordinator_panels_tick_with_sessions(
            &db,
            &repository,
            coordinators_slice,
            &mut sessions,
        )
    {
        republish_session_chat(state, &project_id, &session_id);
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id);
    }
    // A thread's card was dismissed or brought back: its red dot follows (dismissed_cards.rs).
    for (project_id, session_id) in crate::coordinators::take_quiet_changes() {
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id);
    }
    // An ordinary session's work in short changed (coordinators/session_work.rs): its row goes
    // out again, so the extension API's listeners hear `sessionsChanged` and the Work items
    // extension redraws its list without polling.
    for (project_id, session_id) in crate::coordinators::take_summary_changes() {
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id);
    }
    output
}
