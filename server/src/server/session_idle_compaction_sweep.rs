//! The idle compaction pass: once a minute this daemon sends the compact command to its long
//! Antigravity, OpenCode and Grok chats that have sat idle for 25 minutes (the rules and the
//! user's decision: `crate::agents::idle_compaction`). The command goes the way a coordinator's
//! message does (`carry_on_compaction::send_like_coordinator`), so the chat shows the compaction
//! as it shows one the user asked for, and a message sent meanwhile waits until it ends.
//!
//! CDXC:AgentProviders 2026-11-30 WHY:
//! A send to an agent's terminal app clears whatever sits on its input line first (session_chat_queue_runtime/send.rs), which is right for a message the user sends and wrong for a command nobody asked for: text typed in the terminal and left there would be gone when the user comes back. So a Terminal-based chat is compacted only when its input box reads empty on a styled capture; a box that cannot be read counts as holding text. OpenCode takes sends through its own service and a Native chat through its channel, so neither has an input line to lose.
//! SEE-ALSO: server/src/agents/idle_compaction.rs, server/src/server/session_native_release_sweep.rs and session_auto_sleep_sweep.rs (the stops that wait for this pass).

use super::*;

use crate::agents::idle_compaction::{
    context_tokens, idle_since_ms, idle_timing, sent_at, IdleCompactAgent, IdleCompactionSettings,
    IdleTiming, SENT_AT_KEY,
};

/// How often the pass runs.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// No pass before the sessions' activity has settled after a start.
const STARTUP_GRACE: Duration = Duration::from_secs(90);
/// The pacing between two sends.
const SEND_PACING: Duration = Duration::from_millis(350);

/// A chat to compact now.
struct Target {
    project_id: String,
    session_id: String,
    agent: IdleCompactAgent,
    tokens: u64,
    threshold: u64,
}

pub(crate) fn start_session_idle_compaction_sweep(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let scaled = |time: Duration| {
            Duration::from_millis(crate::coordinators::test_scaled(time.as_millis() as i64) as u64)
        };
        tokio::select! {
            _ = shutdown.recv() => return,
            _ = tokio::time::sleep(scaled(STARTUP_GRACE)) => {}
        }
        let mut clock = crate::ticks::steady_interval(scaled(SWEEP_INTERVAL));
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            run_sweep(&state).await;
        }
    });
}

async fn run_sweep(state: &Arc<AppState>) {
    let reader = state.clone();
    let targets = tokio::task::spawn_blocking(move || select_targets(&reader))
        .await
        .unwrap_or_default();
    for (index, target) in targets.into_iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(SEND_PACING).await;
        }
        // The mark goes on first, so an automatic sleep that looks while the command is on its way
        // leaves the agent running.
        if !set_sent_mark(state, &target, true) {
            continue;
        }
        let sent = crate::carry_on_compaction::send_like_coordinator(
            state,
            &target.project_id,
            &target.session_id,
            target.agent.command(),
        )
        .await;
        if sent.is_err() {
            // Nothing was compacted: the next pass may try again while the chat is still due.
            set_sent_mark(state, &target, false);
        }
        log_send(state, &target, sent.err());
    }
}

/// Puts the sent mark on the session, or takes it off. `false` when it could not be written.
fn set_sent_mark(state: &AppState, target: &Target, sent: bool) -> bool {
    let now = crate::domain::now_iso();
    crate::session_chat_compacting::SessionChatCompactingPublisher::new(state).publish_marker(
        &target.project_id,
        &target.session_id,
        SENT_AT_KEY,
        sent.then_some(now.as_str()),
    )
}

fn log_send(state: &AppState, target: &Target, error: Option<String>) {
    let _ = state.logger.log_routine(
        DiagnosticLogScenario::ServerLifecycle,
        GxserverLogInput {
            level: if error.is_some() {
                LogLevel::Warn
            } else {
                LogLevel::Info
            },
            event: if error.is_some() {
                "idleCompactFailed"
            } else {
                "idleCompactSent"
            }
            .to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: error.map(|error| error.chars().take(300).collect()),
            details: Some(json!({
                "projectId": target.project_id,
                "sessionId": target.session_id,
                "agent": target.agent.agent_id(),
                "command": target.agent.command(),
                "tokens": target.tokens,
                "threshold": target.threshold,
            })),
        },
    );
}

/// What the presentation row says about compacting a chat: awake, idle, nothing pending, and a
/// conversation to compact. The pass adds what the row cannot say.
fn row_allows_compaction(row: &Value) -> bool {
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    let non_empty = |key: &str| text(key).is_some_and(|value| !value.trim().is_empty());
    let flag = |key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
    if text("lifecycleState") != Some("running")
        || !matches!(text("activity"), Some("idle" | "attention"))
        || text("kind") != Some("agent")
        || !flag("hasEverBeenActive")
    {
        return false;
    }
    // Chats that do not run on this computer are not typed into from here.
    if ["agentbox", "claudeCloud", "cloudBox"]
        .iter()
        .any(|key| row.get(*key).is_some_and(|value| !value.is_null()))
    {
        return false;
    }
    if flag("switchingHostMode") || flag("switchToNativeQueued") {
        return false;
    }
    if flag("awaitingApproval")
        || ghostex_gx_protocol::session_has_question(
            row.get("pendingQuestionCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            flag("awaitingAnswer"),
        )
    {
        return false;
    }
    if non_empty("backgroundWorkDetectedAt")
        || non_empty("delayedSendDeadlineAt")
        || row
            .get("delayedSendRemainingMs")
            .is_some_and(|value| !value.is_null())
        || flag("sendWhenAgentStopsActive")
        || flag("sendWhenAllProjectSessionsStopActive")
    {
        return false;
    }
    let count = |key: &str| row.get(key).and_then(Value::as_i64).unwrap_or(0);
    count("queuedPromptCount") - count("queuedPromptFailedCount") <= 0
        && text("coordinatorThreadState") != Some("working")
}

/// BLOCKING (a styled capture of the session's screen). Whether the input box of a Terminal-based
/// chat's agent reads empty; a box that cannot be read does not.
fn terminal_input_reads_empty(session: &Value, agent: IdleCompactAgent) -> bool {
    let Ok(zmx_name) = crate::zmx::provider_zmx_session_name(session) else {
        return false;
    };
    crate::zmx::read_zmx_session_screen_capture_vt(&zmx_name)
        .ok()
        .filter(|capture| !capture.truncated)
        .and_then(|capture| {
            crate::session_chat_composer::session_chat_composer_input(
                agent.agent_id(),
                &capture.text,
            )
        })
        .is_some_and(|input| input.is_empty())
}

/// BLOCKING. The chats to compact now, read from the same presentation snapshot every client reads.
fn select_targets(state: &AppState) -> Vec<Target> {
    let settings = IdleCompactionSettings::read(&state.paths);
    if !settings.any_enabled() {
        return Vec::new();
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    let Ok(sessions) = repository.list_presentation_sessions() else {
        return Vec::new();
    };
    let Ok(snapshot) = read_presentation_snapshot_in_sequence(state, &db, server_id, sessions)
    else {
        return Vec::new();
    };
    let rows = snapshot
        .get("sessions")
        .and_then(|sessions| sessions.get("rows").or(Some(sessions)))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut targets = Vec::new();
    for row in &rows {
        let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
        if text("lifecycleState").as_deref() != Some("running") {
            continue;
        }
        let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId")) else {
            continue;
        };
        let Ok(Some(session)) = repository.get_session(&project_id, &session_id) else {
            continue;
        };
        let Some(agent) = IdleCompactAgent::of_session(&session) else {
            continue;
        };
        // A chat Ghostex already sent the command to is left alone until its size reads small
        // again, which takes the mark off (CDXC:AgentProviders 2026-11-30 in idle_compaction.rs).
        if sent_at(&session).is_some() {
            if context_tokens(&state.paths, &repository, &session, agent)
                .is_some_and(|tokens| tokens < settings.min_tokens)
            {
                crate::session_chat_compacting::SessionChatCompactingPublisher::new(state)
                    .publish_marker(&project_id, &session_id, SENT_AT_KEY, None);
            }
            continue;
        }
        if !settings.enabled(agent) || !row_allows_compaction(row) {
            continue;
        }
        let Some(idle_since) = idle_since_ms(&session) else {
            continue;
        };
        if idle_timing(idle_since, now_ms) != IdleTiming::Due {
            continue;
        }
        let key = (project_id.clone(), session_id.clone());
        if crate::coordinators::thread_owes_work(&project_id, &session_id)
            || coordinator_compaction::is_holding_reports(&key)
            || crate::acp::channel::is_switching(&project_id, &session_id)
            || crate::connectors::waiting_connector_card(&session).is_some()
            // `attention` is a finished turn nobody has opened yet; anything else under that name
            // is a turn still waiting on the user.
            || (text("activity").as_deref() == Some("attention")
                && !crate::session_status::is_turn_complete_attention(
                    session.pointer("/runtimeSettings/agentActivity"),
                ))
            || crate::agents::session_chat_prompt_setting(&session).is_some()
            || crate::session_approval::session_awaits_answer(&session)
            || crate::session_chat_compacting::session_chat_compacting_detected_at(&session)
                .is_some()
            || crate::session_chat_queue::session_has_pending_session_chat_queue(
                &db,
                &project_id,
                &session_id,
            )
            || crate::session_self_heal::daemon_lost(&project_id, &session_id)
            || crate::network_status::session_offline(&session)
            || crate::accounts::reset_used::waits_at_usage_limit(state, &session)
        {
            continue;
        }
        // A turn its channel still reports, whatever the stored activity says.
        if crate::acp::channel::channel_state(&project_id, &session_id).is_some_and(|channel| {
            channel.get("working").and_then(Value::as_bool) == Some(true)
                || channel.get("compacting").and_then(Value::as_bool) == Some(true)
        }) {
            continue;
        }
        let Some(tokens) = context_tokens(&state.paths, &repository, &session, agent)
            .filter(|tokens| *tokens >= settings.min_tokens)
        else {
            continue;
        };
        if agent.sends_through_terminal()
            && !crate::acp::session_is_non_cli(&session)
            && !terminal_input_reads_empty(&session, agent)
        {
            continue;
        }
        targets.push(Target {
            project_id,
            session_id,
            agent,
            tokens,
            threshold: settings.min_tokens,
        });
    }
    targets
}
