//! Empryo and Antigravity coordinators: their role, and what a thread's screen waits on.

use super::*;

#[derive(Default)]
pub(super) struct EmpryoRoleCheck {
    checked_at: i64,
    retyped: usize,
}

/// A running session whose agent is Empryo.
pub(super) fn is_running_empryo(session: &Value) -> bool {
    effective_lifecycle_state(session) == "running"
        && crate::session_chat_follower::session_chat_agent_for_session(session).as_deref()
            == Some("empryo")
}

/// How often an Empryo coordinator's role is checked on its screen, and how often it is typed
/// again before the supervisor gives up on that coordinator.
const EMPRYO_ROLE_CHECK_EVERY_MS: i64 = 30_000;
const EMPRYO_ROLE_RETYPES: usize = 3;

/// Probes running Antigravity coordinators through the 5s detector cache on every supervisor tick,
/// independent of whether any thread reports are pending, so a quota-hit coordinator triggers its
/// single Grok Bot alert even when idle with zero open threads.
pub(super) fn probe_antigravity_coordinators(
    state: &AppState,
    coordinators: &[coordinators::CoordinatorKeyLifecycle],
    sessions: &mut coordinators::TickSessionCache<'_>,
) {
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
    for coordinator in coordinators {
        if matches!(
            coordinator.lifecycle_state.as_deref(),
            None | Some("stopped")
        ) {
            continue;
        }
        let Some(session) = sessions.get(&coordinator.key) else {
            continue;
        };
        if effective_lifecycle_state(&session) != "running" {
            continue;
        }
        let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
        if agent.as_deref() == Some("antigravity") {
            let rev_before = crate::presentation::presentation_revision_write_generation();
            let write_before = crate::domain::sessions_write_generation();
            detector.detect_blocking(
                &coordinator.key.0,
                &coordinator.key.1,
                agent.as_deref(),
                false,
            );
            if crate::presentation::presentation_revision_write_generation() != rev_before
                || crate::domain::sessions_write_generation() != write_before
            {
                sessions.invalidate(&coordinator.key);
            }
        }
    }
}

/// CDXC:Coordinators 2026-10-07 WHY:
/// Empryo 3.9.1-beta sets `/agent` on the window's current chat only: a first window draws its input box before its engine has restored the tab, and the restore (or another window joining the engine) writes the tab back without the agent, so a coordinator queued its `/agent ghostex-coordinator` line, saw it accepted, and still ran without its role (seen live 2026-10-07). The engine records the tab's profile in its session's `meta.json` (and logs `"agent":null` after every turn of a tab without one), which a narrow window's border cannot show (it shortens the `as ghostex-coordinator` segment to a glyph or drops it), so the role is read there, not off the border. An idle coordinator without it gets the line again, a few times at most, typed straight into its terminal: never through the chat queue, which piled duplicates behind a busy coordinator and drew a chat row for every one (seen live 2026-10-07).
pub(super) fn repair_empryo_coordinator_roles(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coordinators: &[coordinators::CoordinatorKeyLifecycle],
    sessions: &mut coordinators::TickSessionCache<'_>,
    memory: &mut SupervisorMemory,
) {
    let now = now_ms();
    let keys: HashSet<SessionKey> = coordinators
        .iter()
        .map(|coordinator| coordinator.key.clone())
        .collect();
    memory.empryo_roles.retain(|key, _| keys.contains(key));
    let Some(command) = coordinators::coordinator_role_queued_command("empryo") else {
        return;
    };
    for coordinator in coordinators {
        if matches!(
            coordinator.lifecycle_state.as_deref(),
            None | Some("stopped")
        ) {
            continue;
        }
        let key = &coordinator.key;
        let check = memory.empryo_roles.entry(key.clone()).or_default();
        if now - check.checked_at < EMPRYO_ROLE_CHECK_EVERY_MS {
            continue;
        }
        check.checked_at = now;
        let Some(session) = sessions.get(key) else {
            continue;
        };
        if !is_running_empryo(&session) {
            continue;
        }
        let Some(agent) = crate::session_chat_pi_models::empryo_session_log(repository, &session)
            .and_then(|log| crate::session_chat_empryo_tabs::empryo_tab_agent(&log))
        else {
            continue;
        };
        if agent.as_deref() == Some(coordinators::EMPRYO_COORDINATOR_AGENT_NAME) {
            check.retyped = 0;
            continue;
        }
        if check.retyped >= EMPRYO_ROLE_RETYPES
            || crate::session_chat_queue::session_has_pending_session_chat_queue(db, &key.0, &key.1)
            || memory
                .transcript_gates
                .entry(key.clone())
                .or_default()
                .is_working(&session)
        {
            continue;
        }
        // The send clears the input box first, so a box holding the user's unsent text is left
        // alone until it is empty; one holding only the role command (a send that typed it but
        // was never submitted) is retyped. A capture without a cursor (wmx) cannot tell a tip
        // from typed text, so there only that leftover command counts.
        let idle = crate::zmx::read_zmx_session_history_capture_vt(repository, &key.0, &key.1)
            .is_ok_and(|screen| {
                crate::session_chat_composer::empryo_composer_busy(&screen.text) == Some(false)
                    && crate::session_chat_composer::session_chat_composer_input(
                        "empryo",
                        &screen.text,
                    )
                    .is_some_and(|input| {
                        (input.text_is_empty() && !input.text_unreadable())
                            || input.text.trim() == command.trim()
                    })
            });
        if !idle || coordinators::ensure_empryo_coordinator_agent_file(&state.paths).is_err() {
            continue;
        }
        let steps = crate::session_chat_send::build_session_chat_message_steps(
            Some("empryo"),
            &command,
            &[],
            false,
        );
        if crate::session_chat_send::enqueue_session_write_sequence(
            &session,
            &key.0,
            &key.1,
            "coordinator-role",
            steps,
        )
        .is_ok()
        {
            check.retyped += 1;
        }
    }
}

/// CDXC:Coordinators 2026-10-07 WHY:
/// The coordinator supervisor counts an Empryo thread's turns (working, finished, final message) from its own tab's transcript instead of hooks, scoped to Empryo.
/// Empryo 3.9.1-beta runs every window of a repository on one engine, which runs the hooks of all of them in the first window's process with that window's session id and no tab, so a thread whose window joined another's engine never reported a turn, and the first window's hooks spoke for its neighbours' turns too (seen live 2026-10-07).
/// Its own tab's transcript (session_chat_empryo_mirror.rs) is exact: an open turn is work, and a turn that ended after the thread's last report is a finished turn to report; an older one was reported already.
/// A question or approval panel on its screen reads as waiting even while its turn is open, since the turn that asked stays open until it is answered.
pub(super) fn empryo_thread_state(
    db: &rusqlite::Connection,
    memory: &mut SupervisorMemory,
    thread: &mut ThreadRecord,
    session: &Value,
    hook_state: ThreadState,
) -> ThreadState {
    if hook_state == ThreadState::Waiting && coordinators::waits_on_screen(session) {
        return ThreadState::Waiting;
    }
    let lifecycle = memory
        .transcript_gates
        .entry(thread.key())
        .or_default()
        .lifecycle(session);
    let Some(lifecycle) = lifecycle else {
        // No turn yet: its brief is still on its way in.
        return ThreadState::Working;
    };
    if lifecycle.state == crate::session_chat::SessionChatTurnLifecycleState::Working {
        return ThreadState::Working;
    }
    if hook_state == ThreadState::Waiting {
        return ThreadState::Waiting;
    }
    let reported = thread.reported_at.as_deref().and_then(parse_iso_ms_opt);
    let new_turn = match (lifecycle.timestamp, reported) {
        (Some(ended), Some(reported)) => ended > reported,
        (_, None) => true,
        (None, Some(_)) => false,
    };
    if new_turn && !thread.observed_working {
        let _ = set_thread_observed_working(db, &thread.project_id, &thread.session_id);
        thread.observed_working = true;
    }
    ThreadState::Finished
}

/// Records what the chat's cached screen reading of every running open thread waits on, for
/// every surface that classifies threads (see `ThreadScreenWait`).
///
/// CDXC:Coordinators 2026-10-06 WHY:
/// The screen reading is refreshed only while something follows the session (a viewer, a send, a chat read), so an Empryo thread nobody watched showed its approval panel for over a minute while its coordinator still saw it working (live check, card agent-bo-95422941). For a working thread whose agent asks only on its screen (Empryo, Cursor, Freebuff), the tick refreshes that reading through the detector's own cache lifetime, at most one capture per thread every few seconds; every other thread is read from the cache alone, as before, but for one capture after its stored card was over (`needs_new_reading`).
pub(super) fn refresh_thread_screen_waits(
    state: &AppState,
    sessions: &mut coordinators::TickSessionCache<'_>,
    threads: &[(String, String)],
) {
    let generated_at = crate::presentation::now_iso();
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
    // CDXC:Coordinators 2026-12-05 WHY: a thread a coordinator on another computer watches
    // (remote_relay.rs) usually has nobody looking at it here, and only a look fills the screen
    // reading its card is built from, so this pass reads its screen itself (the detector's own
    // cache keeps that to one read every few seconds, and only while that computer asks).
    let watched = coordinators::watched_peer_threads();
    let waits = threads
        .iter()
        .filter(|(project_id, session_id)| {
            let key = (project_id.clone(), session_id.clone());
            let Some(session) = sessions
                .get(&key)
                .filter(|session| effective_lifecycle_state(session) == "running")
            else {
                return false;
            };
            let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
            // Answered since it was last read (`note_card_over`): nothing else may look for a while.
            let outdated = !crate::acp::session_is_acp(&session)
                && crate::session_chat_options::cached_session_chat_screen_state(
                    state, project_id, session_id,
                )
                .read_at
                .is_some_and(|at| coordinators::needs_new_reading(&key, at));
            // Probe Antigravity threads (which surface permission pickers and quota banners only on
            // screen) as well as screen-only agents, bounded by the detector's own 5s cache TTL.
            if (crate::session_chat_options::session_chat_questions_only_on_screen(
                agent.as_deref(),
            ) && crate::presentation::presentation_activity(&session, &generated_at)
                == "working")
                || agent.as_deref() == Some("antigravity")
                || watched.contains(&key)
                || outdated
            {
                let rev_before = crate::presentation::presentation_revision_write_generation();
                let write_before = crate::domain::sessions_write_generation();
                detector.detect_blocking(project_id, session_id, agent.as_deref(), outdated);
                if crate::presentation::presentation_revision_write_generation() != rev_before
                    || crate::domain::sessions_write_generation() != write_before
                {
                    sessions.invalidate(&key);
                }
            }
            true
        })
        .filter_map(|(project_id, session_id)| {
            let screen = crate::session_chat_options::cached_session_chat_screen_state(
                state, project_id, session_id,
            );
            coordinators::ThreadScreenWait::from_screen(
                screen.notice.as_ref(),
                screen.prompt.as_ref(),
                &crate::ids::create_global_session_ref(
                    state.metadata.server_id.as_str(),
                    project_id,
                    session_id,
                ),
            )
            .map(|wait| {
                let key = (project_id.clone(), session_id.clone());
                (key, wait, screen.read_at)
            })
        })
        .collect::<Vec<_>>();
    // Asked last, so an answer given while the screens were read counts.
    let waits = waits
        .into_iter()
        .filter(|(key, wait, read_at)| {
            !read_at.is_some_and(|at| coordinators::is_from_before_answer(key, wait, at))
        })
        .map(|(key, wait, _)| (key, wait))
        .collect();
    coordinators::replace_thread_screen_waits(waits);
}
