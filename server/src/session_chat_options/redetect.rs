use super::*;

/*
CDXC:AgentScreenDetection 2026-09-05 WHY:
Optimistic option controls need fresh evidence even when a CLI refuses a change and its footer stays the same.
Post-delivery probes start immediately, then cover slower repaints at 150ms, 2s and 6s; captured option state is republished even when unchanged so the client can settle or undo its pending selection.
*/
pub(crate) fn schedule_session_chat_option_redetect(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    agent: Option<&str>,
) -> bool {
    if crate::session_chat_options::session_chat_option_agent(agent).is_none()
        && !crate::acp::family_options::is_acp_option_agent(agent)
    {
        return false;
    }
    let detector = SessionChatOptionDetector::new(state);
    let followers = state.session_chat_followers.clone();
    let event_hub = state.event_hub.clone();
    let paths = state.paths.clone();
    let server_id = state.metadata.server_id.clone();
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    let agent = agent.map(str::to_string);
    tokio::spawn(async move {
        let cached = detector.cached(&project_id, &session_id);
        let mut published = cached.options;
        // CDXC:AgentScreenDetection 2026-08-19: this probe re-reads the
        // screen anyway, so a notice that appeared or cleared with the dispatch
        // rides the same frame instead of waiting for the ~30s follower probe.
        let mut published_notice = crate::session_chat_notice::resolve_session_chat_terminal_notice(
            &project_id,
            &session_id,
            cached.notice,
        );
        let mut published_activity = cached.activity;
        let mut published_fleet = cached.fleet;
        let mut published_tasks = cached.tasks;
        let mut published_workflows = cached.workflows;
        let mut published_prompt = cached.prompt;
        let mut published_agent_gone = cached.agent_gone;
        /*
        CDXC:SessionChat 2026-09-10 WHY:
        Starts empty so the first probe publishes the rows this send created:
        the send worker's own capture has usually filled a command's output
        before this burst begins, and nothing else ever pushes it to an open
        chat — the row used to appear only when switching views forced a read.
        */
        let mut published_app_commands = String::new();
        for delay_ms in crate::session_chat_options::SESSION_CHAT_OPTION_REDETECT_DELAYS_MS {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            let detection = detector
                .detect(&project_id, &session_id, agent.as_deref(), true)
                .await;
            let notice = crate::session_chat_notice::resolve_session_chat_terminal_notice(
                &project_id,
                &session_id,
                detection.notice,
            );
            let notice_changed = detection.captured
                && !crate::session_chat_notice::same_session_chat_terminal_notice(
                    notice.as_ref(),
                    published_notice.as_ref(),
                );
            let options_changed = detection
                .options
                .as_ref()
                .is_some_and(|detected| !detected.same_selection(published.as_ref()));
            let options_refreshed = detection.captured && detection.options.is_some();
            let activity_changed = detection.captured
                && !crate::session_chat_terminal_activity::same_session_chat_terminal_activity(
                    detection.activity.as_ref(),
                    published_activity.as_ref(),
                );
            let fleet_changed = detection.fleet_observed
                && !crate::session_chat_agent_fleet::same_session_chat_agent_fleet(
                    detection.fleet.as_ref(),
                    published_fleet.as_ref(),
                );
            // Disk-backed, so no capture gate: the store is authoritative on its own.
            let tasks_changed = !crate::session_chat_agent_tasks::same_session_chat_agent_tasks(
                detection.tasks.as_ref(),
                published_tasks.as_ref(),
            );
            let workflows_changed =
                !crate::session_chat_claude_workflow_cards::same_session_chat_workflows(
                    detection.workflows.as_ref(),
                    published_workflows.as_ref(),
                );
            let prompt_changed = detection.captured && detection.prompt != published_prompt;
            let agent_gone_changed =
                detection.captured && detection.agent_gone != published_agent_gone;
            let app_commands = crate::session_chat_app_command::session_chat_app_commands_identity(
                &project_id,
                &session_id,
            );
            let app_commands_changed = app_commands != published_app_commands;
            if !options_changed
                && !options_refreshed
                && !notice_changed
                && !activity_changed
                && !fleet_changed
                && !tasks_changed
                && !workflows_changed
                && !prompt_changed
                && !app_commands_changed
                && !agent_gone_changed
            {
                continue;
            }
            published_app_commands = app_commands;
            if options_changed || options_refreshed {
                published = detection.options;
            }
            if notice_changed {
                published_notice = notice;
            }
            if activity_changed {
                published_activity = detection.activity;
            }
            if fleet_changed {
                published_fleet = detection.fleet;
            }
            if tasks_changed {
                published_tasks = detection.tasks;
            }
            if workflows_changed {
                published_workflows = detection.workflows;
            }
            if prompt_changed {
                published_prompt = detection.prompt;
            }
            if agent_gone_changed {
                published_agent_gone = detection.agent_gone;
            }
            emit_session_chat_options_state_frame(
                &followers,
                &event_hub,
                &paths,
                &server_id,
                &project_id,
                &session_id,
                published.as_ref(),
                crate::session_chat::SessionChatScreenState {
                    prompt: published_prompt.as_ref(),
                    notice: published_notice.as_ref(),
                    activity: published_activity.as_ref(),
                    fleet: published_fleet.as_ref(),
                    tasks: published_tasks.as_ref(),
                    workflows: published_workflows.as_ref(),
                    probed: detection.attempted,
                    agent_gone: published_agent_gone,
                },
            );
        }
    });
    true
}

/// Screen-derived fields that survive when a session is not running (sleeping/stopped):
/// memory-guard / stopped-threads / night-cover / removed-account / sleeping-at-its-limit notices, and on-disk Claude/Antigravity workflow
/// cards. Kept identical to the non-running branch in `session_chat_read.rs` so state frames and
/// one-shot sleeping snapshots never blank cards the initial HTTP read shows.
pub(crate) struct NonRunningScreenState {
    pub(crate) notice: Option<crate::session_chat_notice::SessionChatTerminalNotice>,
    pub(crate) workflows: Option<crate::session_chat_claude_workflow_cards::SessionChatWorkflows>,
}

pub(crate) fn read_non_running_screen_state(
    session: &Value,
    project_id: &str,
    session_id: &str,
) -> NonRunningScreenState {
    let agent = crate::session_chat_follower::session_chat_display_agent_for_session(session);
    let agent_session_path = read_runtime_text(session, "agentSessionPath");
    let stopped_card =
        crate::session_chat_notice::session_chat_watchdog_notice(project_id, session_id)
            .filter(|notice| notice.kind == crate::memory_guard::NOTICE_KIND)
            .or_else(|| crate::memory_guard::card_from_record(session))
            .or_else(|| crate::coordinators::stopped_threads_card(project_id, session_id));
    let notice = stopped_card
        .or_else(|| crate::accounts::long_token::night_cover::card(project_id, session_id))
        .or_else(|| crate::accounts::removed_account::card(project_id, session_id))
        .or_else(|| crate::accounts::next_model::asleep_card(project_id, session_id));
    let workflows = if agent.as_deref() == Some("claude") {
        crate::session_chat_claude_workflow_cards::read_session_chat_workflows(
            agent_session_path.as_deref(),
        )
    } else if matches!(
        agent.as_deref(),
        Some("antigravity" | "antigravity-cli" | "agy")
    ) {
        crate::session_chat_antigravity_fleet::read_antigravity_helper_cards(session)
    } else {
        None
    };
    NonRunningScreenState { notice, workflows }
}

/*
CDXC:SessionChat 2026-12-30 WHY:
GitHub #3525: a sleeping coordinator has no running transcript follower task (`entry.task = None`),
so gating `sessionChatState` frames on `entry.task` dropped every `republish_session_chat` update
while the coordinator slept. Questions from worker threads appeared in the Inbox immediately while
the coordinator's open chat stayed stale until the coordinator woke up (and PR #3504's
`inboxDeliveries` cards and answered checkmarks were similarly dropped). Any subscribed or
lingering entry (`entry.wanted()`) now receives state frames: a live follower emits as before, and
a sleeping/stopped entry emits into its active stream generation (`emit_sequenced_if_active`, never
under `epoch == 0`) while preserving non-running cards and `screenProbed: true`.
*/
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_session_chat_options_state_frame(
    followers: &Arc<Mutex<HashMap<String, SessionChatFollowerEntry>>>,
    event_hub: &GxserverEventHub,
    paths: &GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    detected: Option<&crate::session_chat_options::SessionChatDetectedOptions>,
    screen: crate::session_chat::SessionChatScreenState<'_>,
) {
    let (stream, task_alive) = {
        let Ok(followers) = followers.lock() else {
            return;
        };
        let Some(entry) = followers.get(&session_observer_key(project_id, session_id)) else {
            return;
        };
        if !entry.wanted() {
            return;
        }
        let task_alive = entry.task.as_ref().is_some_and(|task| !task.is_finished());
        (entry.stream.clone(), task_alive)
    };
    let Ok(db) = open_gxserver_database(paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, server_id);
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    let _ = crate::coordinators::build_missing_coordinator_panels(&db, &repository);
    let followable = is_session_chat_followable_session(&session);
    let prompt = crate::agents::session_chat_prompt_setting(&session)
        .as_deref()
        .and_then(crate::session_chat::parse_stored_session_chat_prompt)
        // This frame replaces the client's card, so it carries the reason too: opening a chat
        // probes the screen, and its frame took the reason off a card that already waited.
        .map(|prompt| crate::stop_asking::with_why(paths, &session, prompt));
    // OMP's terminal card for a bash hook card answered in the terminal that no screen reading has
    // shown yet (CDXC:SessionChat 2026-11-26 in session_chat_notice/classify.rs). Every producer
    // that restates the session through this frame (send-queue updates, probes, coordinators)
    // carries it, since the frame replaces the client's notice.
    let derived_notice = if followable {
        screen
            .notice
            .is_none()
            .then(|| {
                crate::session_chat_notice::with_omp_hook_terminal_notice(
                    crate::session_chat_composer::session_chat_composer_agent_id(&session)
                        .as_deref(),
                    crate::agents::session_chat_prompt_setting(&session).as_deref(),
                    None,
                )
            })
            .flatten()
    } else {
        None
    };
    let non_running =
        (!followable).then(|| read_non_running_screen_state(&session, project_id, session_id));
    let screen = if let Some(non_running) = non_running.as_ref() {
        crate::session_chat::SessionChatScreenState {
            prompt: None,
            notice: non_running.notice.as_ref(),
            activity: None,
            fleet: None,
            tasks: None,
            workflows: non_running.workflows.as_ref(),
            probed: true,
            agent_gone: false,
        }
    } else {
        crate::session_chat::SessionChatScreenState {
            notice: screen.notice.or(derived_notice.as_ref()),
            ..screen
        }
    };
    let working = session_chat_hook_working(&session);
    let status = if working {
        crate::session_chat::SessionChatStatus::Working
    } else {
        crate::session_chat::SessionChatStatus::Ready
    };
    let agent_session_id = read_runtime_text(&session, "agentSessionId");
    let queue =
        crate::session_chat_queue::read_session_chat_frame_snapshot(paths, project_id, session_id);
    let build_frame = |epoch: i64, seq: i64| {
        let mut frame = crate::session_chat::build_session_chat_prompt_state_frame(
            project_id,
            session_id,
            epoch,
            seq,
            status,
            prompt.as_ref(),
            agent_session_id.as_deref(),
            GXSERVER_PROTOCOL_VERSION,
            server_id,
            working,
            detected,
            screen,
            Some(&queue),
        );
        // The local-command rows a screen probe just refined ride the same
        // frame the probe publishes, or an open chat never sees them.
        if let Value::Object(map) = &mut frame {
            crate::session_chat_app_command::insert_session_chat_app_commands(
                map, project_id, session_id,
            );
            crate::coordinators::insert_coordinator_threads(map, project_id, session_id);
            crate::side_chats::insert_side_chats(map, project_id, session_id);
            crate::secret_requests::insert_secret_requests(map, project_id, session_id, true);
            crate::session_snoozed_waits::insert_snoozed_waits(map, project_id, session_id);
            crate::owner_asks::insert_owner_asks(map, project_id, session_id, true);
            crate::session_needs_you::insert_needs_you(map, project_id, session_id);
            crate::session_branch_change::insert_branch_change(map, project_id, session_id);
            crate::coordinators::insert_relayed_answers(map, project_id, session_id);
            crate::autopilot::insert_chat_autopilot(map, project_id, session_id);
            crate::collab_shim::insert_chat_collab(map, project_id, session_id);
            crate::agent_message_deliveries::insert_agent_message_deliveries(
                map,
                project_id,
                session_id,
                crate::agent_message_deliveries::DeliveriesFrame::State,
            );
        }
        frame
    };
    // Same seq discipline as the prompt frame: take the epoch and the seq and
    // publish as one step, because the follower task publishes into the SAME
    // counter and can start a new generation in between
    // (CDXC:AgentScreenDetection 2026-08-24).
    if task_alive {
        stream.emit_sequenced(
            |seq| {
                let (epoch, _) = stream.current();
                build_frame(epoch, seq)
            },
            |frame| event_hub.broadcast(frame),
        );
    } else {
        stream.emit_sequenced_if_active(build_frame, |frame| event_hub.broadcast(frame));
    }
}
