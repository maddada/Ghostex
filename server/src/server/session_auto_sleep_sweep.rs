//! The Auto Sleep sweep: once a minute, and within five seconds of the setting changing, this
//! daemon sleeps its idle agent sessions that no client shows. The decision is
//! `crate::session_auto_sleep`; this file reads its inputs and performs the sleeps.
//!
//! CDXC:SessionSleep 2026-09-25 WHY:
//! Keep-awake leases live in memory, so a daemon that just started knows of none: every client's
//! "I show these sessions" report is gone until it renews (the desktop renews every minute). A
//! sweep in that window would sleep the session the user is looking at, which is the bug
//! CDXC:SessionSleep 2026-08-20 records, so the first sweep waits out one renewal and a margin.
//! The sleeps go out one at a time 350 ms apart (CDXC:SessionSleep 2026-06-27: gxserver and
//! terminal teardown are not hit concurrently), each marked `sleepTrigger: automatic` so the
//! daemon's own declines (a lease taken meanwhile, queued chat prompts, never active, background
//! work, an open question or approval) still apply.
//!
//! SEE-ALSO: server/src/session_auto_sleep.rs, server/src/session_keep_awake.rs.

use super::*;

use crate::session_auto_sleep::{
    sessions_held_by_approval, sessions_to_sleep, sweep_allowed, AutoSleepSettings,
};

/// How often the sweep runs (the runtime's `GPUI_AUTO_SLEEP_MONITOR_INTERVAL_MS`).
const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// No sweep before clients have had one renewal (60 s) to report what they show again.
const STARTUP_GRACE: Duration = Duration::from_secs(90);
/// The pacing between two sleeps (`GPUI_SIDEBAR_BULK_SLEEP_INTERVAL_MS`).
const SLEEP_PACING: Duration = Duration::from_millis(350);

pub(crate) fn start_session_auto_sleep_sweep(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut settings_rx = super::subscribe_shared_settings_changes();
    tokio::spawn(async move {
        // Wait out the startup grace once instead of waking every 5 seconds during it.
        tokio::select! {
            _ = shutdown.recv() => return,
            _ = tokio::time::sleep(STARTUP_GRACE) => {}
        }
        let mut last_sweep: Option<Instant> = None;
        let mut last_settings: Option<AutoSleepSettings> = None;
        let mut first_pass = true;
        let mut unread = HashSet::new();
        loop {
            if !first_pass {
                let wait = last_sweep
                    .map(|at| SWEEP_INTERVAL.saturating_sub(at.elapsed()))
                    .unwrap_or(SWEEP_INTERVAL);
                tokio::select! {
                    _ = shutdown.recv() => break,
                    changed = settings_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(wait) => {}
                }
            }
            first_pass = false;
            let settings = read_auto_sleep_settings(&state.paths);
            let changed = last_settings != Some(settings);
            last_settings = Some(settings);
            let due = last_sweep.is_none_or(|at| at.elapsed() >= SWEEP_INTERVAL);
            if !due && !changed {
                continue;
            }
            last_sweep = Some(Instant::now());
            if settings.idle_minutes == 0 || !nobody_unreported_watches(&state) {
                continue;
            }
            run_sweep(&state, settings, &mut unread).await;
        }
    });
}

fn read_auto_sleep_settings(paths: &GxserverPaths) -> AutoSleepSettings {
    let settings = crate::shared_settings_file::read_shared_settings(paths);
    AutoSleepSettings::from_settings(settings.as_ref())
}

fn nobody_unreported_watches(state: &AppState) -> bool {
    sweep_allowed(
        state.event_hub.viewer_count(),
        chrono::Utc::now().timestamp_millis(),
    )
}

/// `unread` holds the sessions whose screen the last sweep could not read: such a session waits one
/// more sweep, and one still unreadable then sleeps, so a broken screen can't keep it awake for good.
async fn run_sweep(
    state: &Arc<AppState>,
    settings: AutoSleepSettings,
    unread: &mut HashSet<(String, String)>,
) {
    let unread_before = std::mem::take(unread);
    let reader = state.clone();
    let targets = tokio::task::spawn_blocking(move || select_targets(&reader, settings))
        .await
        .unwrap_or_default();
    for (index, (project_id, session_id)) in targets.into_iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(SLEEP_PACING).await;
        }
        if crate::coordinators::task_wait::detail(&project_id, &session_id).is_some() {
            continue;
        }
        let reader = state.clone();
        let key = (project_id.clone(), session_id.clone());
        let read_key = key.clone();
        let waits = tokio::task::spawn_blocking(move || {
            screen_waits_for_approval(&reader, &read_key.0, &read_key.1)
        })
        .await
        .unwrap_or_default();
        if waits == Some(true) {
            continue;
        }
        if waits.is_none() && !unread_before.contains(&key) {
            unread.insert(key);
            continue;
        }
        // The app may have been opened since this sweep began.
        if !nobody_unreported_watches(state) {
            return;
        }
        let sleeper = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let mut params = Map::new();
            params.insert("projectId".into(), Value::String(project_id));
            params.insert("reason".into(), json!("autoSleep"));
            params.insert("sessionId".into(), Value::String(session_id));
            params.insert("sleepTrigger".into(), json!("automatic"));
            dispatch_zmx_lifecycle_http_blocking(
                &sleeper,
                "/api/sleepSession".to_string(),
                "auto-sleep-sweep".to_string(),
                params,
            )
        })
        .await;
    }
}

/// The sessions to sleep now, read from the same presentation snapshot every client reads.
fn select_targets(state: &AppState, settings: AutoSleepSettings) -> Vec<(String, String)> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    let Ok(snapshot) = read_cached_full_presentation_snapshot_in_sequence(state, &db, server_id)
        .map(|entry| entry.snapshot(false))
    else {
        return Vec::new();
    };
    // A coordinator's thread that still owes work stays awake, as does a chat Autopilot is about to
    // carry on, a Claude session waiting for its
    // built-in idle compaction stays awake until compaction finishes or its 1-hour cache ends,
    // and so does a chat Ghostex is about to compact itself (agents/idle_compaction.rs);
    // zmx/endpoint.rs declines them all too.
    let now_ms = chrono::Utc::now().timestamp_millis();
    let held = |project_id: &str, session_id: &str| {
        session_keep_awake::is_held_awake(project_id, session_id)
    };
    for (project_id, session_id) in sessions_held_by_approval(&snapshot, &held, settings, now_ms) {
        retire_answered_approval_card(state, &db, &repository, &project_id, &session_id);
    }
    sessions_to_sleep(&snapshot, &held, settings, now_ms)
        .into_iter()
        .filter(|(project_id, session_id)| {
            !crate::coordinators::thread_owes_work(project_id, session_id)
                && !crate::autopilot::nudge_due(project_id, session_id)
                && !repository
                    .get_session(project_id, session_id)
                    .ok()
                    .flatten()
                    .is_some_and(|session| {
                        crate::agents::claude_idle_compaction::session_waiting_for_idle_compaction(
                            &state.paths,
                            &session,
                            now_ms,
                        ) || crate::agents::idle_compaction::session_waiting_for_idle_compaction(
                            &session, now_ms,
                        ) || crate::session_approval::session_agent_waits_on_user(&session)
                    })
        })
        .collect()
}

/// BLOCKING (one screen capture). Whether the screen of a session about to sleep shows an approval;
/// `None` when the screen could not be read.
///
/// CDXC:SessionSleep 2026-12-23 WHY:
/// An approval no hook reported (one Codex's own reviewer hands to the user) is known only once something reads the screen, and with no chat open that may be nobody (the account-limit pass reads some Claude and Codex screens, other agents' none), so the sweep reads it before it stops the agent. The reading also sets the session's approval marker, which keeps it out of the next sweeps until a capture shows the prompt gone.
pub(super) fn screen_waits_for_approval(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Option<bool> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let session = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project_id, session_id)
        .ok()??;
    let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
    let screen = crate::session_chat_options::SessionChatOptionDetector::new(state)
        .detect_blocking(project_id, session_id, agent.as_deref(), true);
    screen
        .captured
        .then(|| screen.notice.is_some_and(|notice| notice.shows_approval()))
}

/// BLOCKING (one screen capture). Drops the stored approval card of a session whose screen shows
/// the agent's input box again; the next sweep then sees an ordinary idle session.
///
/// CDXC:SessionSleep 2026-12-22 WHY:
/// A waiting approval keeps a session awake (GitHub #2078), and Claude Code reports a permission prompt answered No in the terminal through no hook (CDXC:SessionChat 2026-09-25 in session_chat_interactive.rs), so its card would keep an idle session awake until the next message. The screen decides, as for a question card (`question_card_left_standing` in session_chat_queue_runtime/scheduler.rs). Only a whole capture with the input box ready retires the card: an unreadable screen keeps the session awake. An approval known only from the screen is not touched here; the stall tick rereads it every few seconds.
pub(super) fn retire_answered_approval_card(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) {
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    if !crate::session_approval::session_holds_approval_card(
        &session,
        &crate::presentation::now_iso(),
    ) {
        return;
    }
    let Some(card) = crate::agents::session_chat_prompt_setting(&session)
        .and_then(|stored| crate::session_chat::parse_stored_session_chat_prompt(&stored))
    else {
        return;
    };
    let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
    let screen = crate::session_chat_options::SessionChatOptionDetector::new(state)
        .detect_blocking(project_id, session_id, agent.as_deref(), true);
    if !screen.captured
        || screen.composer.state != crate::session_chat_composer::SessionChatComposerState::Ready
        || screen
            .notice
            .as_ref()
            .is_some_and(|notice| notice.blocks_input() || notice.is_screen_approval())
    {
        return;
    }
    crate::session_chat_interactive::retire_denied_session_chat_approval(
        state, project_id, session_id, &card,
    );
    let _ = schedule_presentation_session_delta(state, db, repository, project_id, session_id);
}
