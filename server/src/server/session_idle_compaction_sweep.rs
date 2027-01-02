//! The idle compaction pass: once a minute this daemon sends the compact command to its long
//! Antigravity, OpenCode and Grok chats that have sat idle for 25 minutes, and to its long Native
//! Claude chats on a 1-hour cache that have sat idle for 52 (the rules and the
//! user's decision: `crate::agents::idle_compaction`). The command goes the way a coordinator's
//! message does (`carry_on_compaction::send_compaction`), so the chat shows the compaction
//! as it shows one the user asked for, and a message sent meanwhile waits until it ends.
//!
//! CDXC:AgentProviders 2026-11-30 WHY:
//! A send to an agent's terminal app clears whatever sits on its input line first (session_chat_queue_runtime/send.rs), which is right for a message the user sends and wrong for a command nobody asked for: text typed in the terminal and left there would be gone when the user comes back. So a Terminal-based chat is compacted only when its input box reads empty on a styled capture; a box that cannot be read counts as holding text. OpenCode takes sends through its own service and a Native chat through its channel, so neither has an input line to lose.
//! Each pass also lists the chats it would compact once they are due, which is what an automatic sleep waits for (`idle_compaction::set_waiting`), and a chat is judged again right before its command goes out: a pass reads every chat first and sends afterwards, one at a time, so text typed or a message sent in between must still stop it.
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! Quick Compact starts a chat's summary at 65% of Claude's own compaction point (about 239K tokens), and this pass compacts from 200K, so 53 of 63 idle compactions from 27 to 30 December had no summary ready and kept the chat busy for its whole writing, with anything the user sent meanwhile waiting. A Native Claude chat's host is now asked for the summary first and writes it beside the chat; the command follows at the next pass that finds it ready. It is one summary either way, read from the same warm cache.
//!
//! CDXC:SessionSleep 2027-01-01 WHY:
//! A Native Claude chat sleeps until then (the user's decision: `RELEASED_AT_KEY` in agents/idle_compaction.rs), so the pass before the one that compacts it starts its agent. The start holds the chat's send lock as the start ahead of a typed message does (session_draft_start.rs): a message sent at that moment waits for this start instead of beginning a second one. Nothing here puts the chat back to sleep: it leaves the list of chats to wait for once it is compacted, written to or too late, and the idle release then stops it like any other.
//! SEE-ALSO: server/src/agents/idle_compaction.rs, server/src/acp/driver_claude_background_compaction.rs (`prepare_now`), server/src/server/session_native_release_sweep.rs and session_auto_sleep_sweep.rs (the stops that wait for this pass).

use super::*;

use crate::agents::idle_compaction::{
    context_tokens, released_by_ghostex, sent_at, turn_mark, turn_mark_expired, window_is_over,
    write_turn_mark, IdleClock, IdleCompactAgent, IdleCompactionSettings, IdleTiming, SENT_AT_KEY,
};

/// How often the pass runs.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// No pass before the sessions' activity has settled after a start. Shorter than the 90 seconds
/// the automatic sleeps wait, so the first list of chats to wait for is there before they look.
const STARTUP_GRACE: Duration = Duration::from_secs(60);
/// The pacing between two sends.
const SEND_PACING: Duration = Duration::from_millis(350);

/// How long a summary may take before its command goes out without it. Claude then waits for the
/// rest of it (acp/claude_in_place_compaction.rs).
const SUMMARY_WAIT: Duration = Duration::from_secs(4 * 60);

/// The idle stretch each sleeping chat was last started for (`IdleClock::turn_ended_ms`), so it is
/// started once for it, however that start ended.
pub(super) type Started = std::collections::HashMap<(String, String), i64>;

/// What a pass found to do.
#[derive(Default)]
struct Found {
    /// To compact now.
    due: Vec<Candidate>,
    /// Asleep, with their compaction due at the next pass: to start now.
    asleep: Vec<Candidate>,
}

/// A chat the pass would compact.
struct Candidate {
    project_id: String,
    session_id: String,
    agent: IdleCompactAgent,
    tokens: u64,
    threshold: u64,
    /// The stored session the verdict was read from, for the compaction turn's mark.
    session: Value,
    turn_ended_ms: i64,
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
        let mut started = Started::new();
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            run_sweep(&state, &mut started).await;
        }
    });
}

/// A pause between reading the chats and sending, on a debug test server only
/// (`GXSERVER_TEST_IDLE_COMPACT_GAP_MS`), so a test can type or send in the gap a busy pass has.
fn test_gap() -> Option<Duration> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("GXSERVER_TEST_IDLE_COMPACT_GAP_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis)
}

pub(super) async fn run_sweep(state: &Arc<AppState>, started: &mut Started) {
    let reader = state.clone();
    let found = tokio::task::spawn_blocking(move || read_chats(&reader, None))
        .await
        .unwrap_or_default();
    for (index, picked) in found.due.into_iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(SEND_PACING).await;
        }
        if let Some(gap) = test_gap() {
            tokio::time::sleep(gap).await;
        }
        // Judged again now: the first reading is as old as every send before this one.
        let reader = state.clone();
        let key = (picked.project_id.clone(), picked.session_id.clone());
        let Some(target) = tokio::task::spawn_blocking(move || read_chats(&reader, Some(&key)))
            .await
            .ok()
            .and_then(|mut found| found.due.pop())
        else {
            continue;
        };
        // A Claude that is still starting, or whose host is gone, gets nothing: the command would
        // wait in the chat's queue, in sight, and start the agent for itself.
        if target.agent == IdleCompactAgent::Claude
            && crate::acp::channel::live(&target.project_id, &target.session_id, "send").is_none()
        {
            continue;
        }
        if summary_is_under_way(&target).await {
            continue;
        }
        // The marks go on first, so an automatic sleep that looks while the command is on its way
        // leaves the agent running, and the turn the command starts is known as Ghostex's own.
        if !set_marks(state, &target, true) {
            continue;
        }
        let sent = crate::carry_on_compaction::send_compaction(
            state,
            &target.project_id,
            &target.session_id,
            target.agent.command(),
            crate::chat_compactions::idle_cause(target.agent.agent_id()),
        )
        .await;
        if sent.is_err() {
            // Nothing was compacted: the next pass may try again while the chat is still due.
            set_marks(state, &target, false);
        }
        log_send(state, &target, sent.err());
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    started.retain(|_, turn_ended_ms| now_ms - *turn_ended_ms < 24 * 60 * 60_000);
    for picked in found.asleep {
        let key = (picked.project_id.clone(), picked.session_id.clone());
        if started.get(&key) == Some(&picked.turn_ended_ms) {
            continue;
        }
        if start_agent(state, &key).await {
            started.insert(key, picked.turn_ended_ms);
        }
        tokio::time::sleep(SEND_PACING).await;
    }
}

/// Starts the agent of a chat that sleeps until its compaction. `false` when it was left alone: a
/// message or another change of the chat is under way, or it is no longer the chat that was picked.
async fn start_agent(state: &Arc<AppState>, key: &(String, String)) -> bool {
    let lock = crate::acp::channel::session_switch_lock(&key.0, &key.1);
    let Ok(sends_wait) = lock.try_lock_owned() else {
        return false;
    };
    // One limit for the checks and the start: a send waits only a little longer for the lock.
    let let_go_at = tokio::time::Instant::now() + crate::session_draft_start::HOLD_SENDS;
    let (reader, asked) = (state.clone(), key.clone());
    let checks = tokio::task::spawn_blocking(move || {
        crate::session_draft_start::sleeping_native_chat(&reader, &asked)
            && !read_chats(&reader, Some(&asked)).asleep.is_empty()
    });
    if !matches!(
        tokio::time::timeout_at(let_go_at, checks).await,
        Ok(Ok(true))
    ) {
        return false;
    }
    let (state, key) = (state.clone(), key.clone());
    let wake = tokio::spawn(async move {
        use crate::session_chat_send_wake::{wake_for_compaction, WakeOutcome};
        // A start that fails is only logged: the next message starts the chat again and shows what
        // is wrong.
        let error = match wake_for_compaction(&state, &key.0, &key.1).await {
            WakeOutcome::Woke | WakeOutcome::AlreadyWaking => None,
            WakeOutcome::Blocked(reason) | WakeOutcome::Failed(reason) => Some(reason),
        };
        log_start(&state, &key, error);
    });
    let _ = tokio::time::timeout_at(let_go_at, wake).await;
    drop(sends_wait);
    true
}

/// Whether a Native Claude chat's summary is being written beside it now, so its command waits for
/// a later pass. Asks the chat's host, which starts one where none is ready. A host from an earlier
/// Ghostex, one whose Claude cannot take a summary over, and one that could not write it compact
/// the usual way.
async fn summary_is_under_way(target: &Candidate) -> bool {
    const ASK: &str = "prepare_compaction";
    let (project, session) = (&target.project_id, &target.session_id);
    if target.agent != IdleCompactAgent::Claude
        || crate::acp::channel::live(project, session, ASK).is_none()
    {
        return false;
    }
    let asked =
        crate::acp::channel::request(project, session, ASK, json!({}), Duration::from_secs(10));
    let Ok(answer) = asked.await else {
        return false;
    };
    answer["state"] == "preparing"
        && u128::from(answer["forMs"].as_u64().unwrap_or(0)) < SUMMARY_WAIT.as_millis()
}

/// Puts the sent mark and the compaction turn's mark on the session, or takes both off. `false`
/// when the sent mark could not be written.
fn set_marks(state: &AppState, target: &Candidate, sent: bool) -> bool {
    let now = crate::domain::now_iso();
    let turn = sent.then(|| turn_mark(&target.session, &now));
    write_turn_mark(
        &state.paths,
        &target.project_id,
        &target.session_id,
        turn.as_ref(),
    );
    crate::session_chat_compacting::SessionChatCompactingPublisher::new(state).publish_marker(
        &target.project_id,
        &target.session_id,
        SENT_AT_KEY,
        sent.then_some(now.as_str()),
    )
}

fn log_send(state: &AppState, target: &Candidate, error: Option<String>) {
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

fn log_start(state: &AppState, key: &(String, String), error: Option<String>) {
    let _ = state.logger.log_routine(
        DiagnosticLogScenario::ServerLifecycle,
        GxserverLogInput {
            level: if error.is_some() {
                LogLevel::Warn
            } else {
                LogLevel::Info
            },
            event: "idleCompactStartedAgent".to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: error.map(|error| error.chars().take(300).collect()),
            details: Some(json!({ "projectId": key.0, "sessionId": key.1 })),
        },
    );
}

/// What a sleeping chat's row says about starting its agent only to compact it: the user did not
/// put it away, and the start itself would set nothing going, neither a message that failed before
/// nor a wait for an account (accounts/asleep.rs wakes that one).
fn row_allows_start(row: &Value, session: &Value, now_ms: i64) -> bool {
    let lifecycle = crate::domain::SessionLifecycleFields::from_session(session);
    row.get("isParked").and_then(Value::as_bool) != Some(true)
        && !crate::session_lifecycle::is_snoozed_by_clock(&lifecycle, now_ms)
        && row
            .get("queuedPromptCount")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            == 0
        && session.pointer("/runtimeSettings/accountRecovery/status")
            != Some(&Value::String("waiting".to_string()))
}

/// BLOCKING (the conversation's file and the account's folder). Whether a stopped chat would come
/// back just as it is: conversation and folder are there, and so is its account.
fn comes_back_as_it_is(repository: &DomainRepository<'_>, session: &Value) -> bool {
    let Some(project) = session
        .get("projectId")
        .and_then(Value::as_str)
        .and_then(|id| repository.get_project(id).ok().flatten())
    else {
        return false;
    };
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    !crate::chat_import::is_read_only_import(session)
        && text(session, "cwd")
            .or_else(|| text(&project, "path"))
            .is_some_and(|folder| std::path::Path::new(&folder).is_dir())
        && crate::session_chat_start_failure::conversation_is_written(session)
        && crate::accounts::wake_account::starts_as_it_is(repository, &project, session)
}

/// What the presentation row says about compacting a chat: idle, nothing pending, and a
/// conversation to compact. `chat_qualifies` adds what the row cannot say.
pub(super) fn row_allows_compaction(row: &Value) -> bool {
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    let non_empty = |key: &str| text(key).is_some_and(|value| !value.trim().is_empty());
    let flag = |key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
    if !matches!(text("activity"), Some("idle" | "attention"))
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
            crate::presentation::non_todo_pending_question_count(row),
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

/// BLOCKING. Every reason a chat is left alone, apart from how long it has been idle: the size
/// it must have, then whatever would make a command typed into it unwelcome or lost. The cheap
/// readings come first.
#[allow(clippy::too_many_arguments)]
fn chat_qualifies(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    row: &Value,
    session: &Value,
    agent: IdleCompactAgent,
    settings: &IdleCompactionSettings,
) -> Option<u64> {
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    let (project_id, session_id) = (text("projectId")?, text("sessionId")?);
    if !settings.enabled(agent) || !row_allows_compaction(row) {
        return None;
    }
    let key = (project_id.to_string(), session_id.to_string());
    if crate::coordinators::thread_owes_work(project_id, session_id)
        || crate::agents::lead_links::session_owes_lead_work(db, project_id, session_id)
        || coordinator_compaction::is_holding_reports(&key)
        || crate::acp::channel::is_switching(project_id, session_id)
        || crate::connectors::waiting_connector_card(session).is_some()
        // `attention` is a finished turn nobody has opened yet; anything else under that name
        // is a turn still waiting on the user.
        || (text("activity") == Some("attention")
            && !crate::session_status::is_turn_complete_attention(
                session.pointer("/runtimeSettings/agentActivity"),
            ))
        || crate::agents::session_chat_prompt_setting(session).is_some()
        || crate::session_approval::session_awaits_answer(session)
        || crate::session_chat_compacting::session_chat_compacting_detected_at(session).is_some()
        || crate::session_chat_queue::session_has_pending_session_chat_queue(
            db, project_id, session_id,
        )
        || crate::session_self_heal::daemon_lost(project_id, session_id)
        || crate::network_status::session_offline(session)
        || crate::accounts::reset_used::waits_at_usage_limit(state, session)
    {
        return None;
    }
    // A turn its channel still reports, whatever the stored activity says.
    if crate::acp::channel::channel_state(project_id, session_id).is_some_and(|channel| {
        channel.get("working").and_then(Value::as_bool) == Some(true)
            || channel.get("compacting").and_then(Value::as_bool) == Some(true)
    }) {
        return None;
    }
    // Coordinators, active leads and sessions with a standing role share a pass when their agent
    // supports `/compact`.
    // (coordinator_compaction.rs) so incoming reports are held cleanly and Antigravity/Claude
    // coordinators never run two overlapping idle-compaction loops (CDXC:Coordinators 2026-12-27 Q1135 RT-2).
    if crate::carry_on_compaction::compact_command(session).is_some()
        && (crate::coordinators::read_coordinator(db, project_id, session_id)
            .ok()
            .flatten()
            .is_some()
            || crate::agents::lead_links::is_lead(db, project_id, session_id)
            || crate::agents::lead_links::has_remote_links_of_lead(db, project_id, session_id)
            || crate::agents::standing_role::read_standing_role(db, project_id, session_id)
                .is_some())
    {
        return None;
    }
    let min_tokens = settings.min_tokens_of(db, session, agent)?;
    let tokens = context_tokens(&state.paths, repository, session, agent)
        .filter(|tokens| *tokens >= min_tokens)?;
    // Claude compacts an idle chat only on a 1-hour cache: on the 5-minute one the cache is long
    // gone by then, so a compaction would re-read the whole chat at full price.
    if agent.needs_one_hour_cache()
        && !crate::carry_on_compaction::has_one_hour_cache(repository, session)
    {
        return None;
    }
    if agent.sends_through_terminal()
        && !crate::acp::session_is_non_cli(session)
        && !terminal_input_reads_empty(session, agent)
    {
        return None;
    }
    Some(tokens)
}

/// BLOCKING. Reads the chats from the same presentation snapshot every client reads and returns
/// the ones to compact now, and the sleeping ones to start for theirs. With `only`, it judges that
/// one chat again and changes nothing else; without, it looks at every chat, keeps the marks in
/// order and renews the list of chats an automatic sleep waits for.
fn read_chats(state: &AppState, only: Option<&(String, String)>) -> Found {
    let settings = IdleCompactionSettings::read(&state.paths);
    let whole_pass = only.is_none();
    let mut waiting = std::collections::HashSet::new();
    if !settings.any_enabled() {
        if whole_pass {
            crate::agents::idle_compaction::set_waiting(waiting);
        }
        return Found::default();
    }
    let mut found = Found::default();
    // Nothing is started while a downgrade puts the chats to sleep.
    let starts = !crate::session_chat_queue_hold::any();
    'read: {
        let Ok(db) = open_gxserver_database(&state.paths) else {
            break 'read;
        };
        let server_id = state.metadata.server_id.as_str();
        let repository = DomainRepository::new(&db, server_id);
        let Ok(snapshot) =
            read_cached_full_presentation_snapshot_in_sequence(state, &db, server_id)
                .map(|entry| entry.snapshot(false))
        else {
            break 'read;
        };
        let rows = snapshot
            .get("sessions")
            .and_then(|sessions| sessions.get("rows").or(Some(sessions)))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let now_ms = chrono::Utc::now().timestamp_millis();
        for row in &rows {
            let text = |key: &str| row.get(key).and_then(Value::as_str).map(str::to_string);
            let asleep = match text("lifecycleState").as_deref() {
                Some("running") => false,
                Some("sleeping") if starts => true,
                _ => continue,
            };
            // Most chats sleep, and only a Native Claude one within its window can matter here.
            if asleep
                && (!crate::session_native_release::is_native_chat(row)
                    || window_is_over(
                        text("meaningfulActivityAt").as_deref(),
                        IdleCompactAgent::Claude,
                        now_ms,
                    ))
            {
                continue;
            }
            let (Some(project_id), Some(session_id)) = (text("projectId"), text("sessionId"))
            else {
                continue;
            };
            if only.is_some_and(|(p, s)| p != &project_id || s != &session_id) {
                continue;
            }
            let Ok(Some(session)) = repository.get_session(&project_id, &session_id) else {
                continue;
            };
            let Some(agent) = IdleCompactAgent::of_session(&session) else {
                continue;
            };
            if asleep
                && !(agent.sleeps_until_due()
                    && released_by_ghostex(&session)
                    && row_allows_start(row, &session, now_ms))
            {
                continue;
            }
            // A compaction turn's mark nothing used: no turn of that send can still end.
            if whole_pass && turn_mark_expired(&session, now_ms) {
                write_turn_mark(&state.paths, &project_id, &session_id, None);
            }
            // A chat Ghostex already sent the command to is left alone until its size reads small
            // again, which takes the mark off (CDXC:AgentProviders 2026-11-30 in idle_compaction.rs).
            if sent_at(&session).is_some() {
                if whole_pass
                    && !asleep
                    && context_tokens(&state.paths, &repository, &session, agent).is_some_and(
                        |tokens| {
                            settings
                                .min_tokens_of(&db, &session, agent)
                                .is_none_or(|min_tokens| tokens < min_tokens)
                        },
                    )
                {
                    crate::session_chat_compacting::SessionChatCompactingPublisher::new(state)
                        .publish_marker(&project_id, &session_id, SENT_AT_KEY, None);
                }
                continue;
            }
            let Some(clock) = IdleClock::of_session(&session) else {
                continue;
            };
            let timing = clock.timing(agent, now_ms);
            if timing == IdleTiming::TooLate || (asleep && timing == IdleTiming::Early) {
                continue;
            }
            let Some(tokens) =
                chat_qualifies(state, &db, &repository, row, &session, agent, &settings)
            else {
                continue;
            };
            // Until then a chat may sleep, if it would come back just as it is.
            let may_sleep = agent.sleeps_until_due()
                && (asleep || timing == IdleTiming::Early)
                && comes_back_as_it_is(&repository, &session);
            if asleep && !may_sleep {
                continue;
            }
            if asleep || !may_sleep {
                waiting.insert((project_id.clone(), session_id.clone()));
            }
            let list = match timing {
                _ if asleep => &mut found.asleep,
                IdleTiming::Due => &mut found.due,
                _ => continue,
            };
            list.push(Candidate {
                project_id,
                session_id,
                agent,
                tokens,
                threshold: settings
                    .min_tokens_of(&db, &session, agent)
                    .unwrap_or_default(),
                session,
                turn_ended_ms: clock.turn_ended_ms(),
            });
        }
    }
    if whole_pass {
        crate::agents::idle_compaction::set_waiting(waiting);
    }
    found
}
