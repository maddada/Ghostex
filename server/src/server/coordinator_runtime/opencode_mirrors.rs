//! Keeps OpenCode chat mirror files current in a dedicated background task for every thread,
//! coordinator, lead link, and subworker coordinators supervise.
//!
//! CDXC:Coordinators 2026-12-30 WHY:
//! Reading a long OpenCode conversation fetches 200 records per page over HTTP from OpenCode's
//! service. Previously that fetch ran synchronously inside `coordinators/turn_work.rs` (under the
//! process-wide `rebuild_log()` lock and, for lead-linked sessions, under `panels()`) and inside
//! `supervise.rs` (under `SupervisorMemory`), so one long OpenCode thread held up every
//! coordinator's item changes, Inbox updates, and thread reports on that computer. All supervisor
//! and panel paths now read only the mirror files already on disk (`*_local`), while this task
//! refreshes followed OpenCode conversations sequentially off-tick with a total fetch deadline and
//! exponential backoff, waking the supervisor immediately whenever a mirror file changes.
//! Sleeping OpenCode threads stay in the watched set because OpenCode runs conversations in its
//! background service without a terminal (`session_chat_opencode/conversation.rs`) and their
//! finished turn reports would otherwise be lost.
//! SEE-ALSO: server/src/session_chat_opencode/mirror.rs, server/src/session_chat_opencode/events.rs.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::Semaphore;

use super::*;
use crate::server::read_session_text;
use crate::session_chat_opencode::MirrorRefresh;

/// Concurrent OpenCode background mirror refreshes (across distinct conversations).
const MAX_CONCURRENT_OPENCODE_REFRESHES: usize = 4;
/// Sub-limit for slow/resumable/retrying conversations so at least two slots always stay open for
/// healthy or urgent (turn-end / prompt) conversations.
const MAX_CONCURRENT_SLOW_OPENCODE_REFRESHES: usize = 2;

/// How long after a turn's end its reply, read late, is still looked at for suggestions and long
/// replies. An older one belongs to a time before this gxserver ran.
const LATE_REPLY_MS: i64 = 10 * 60_000;

/// Wakes this refresher when a caller wants an immediate off-tick OpenCode mirror check.
static OPENCODE_MIRROR_REFRESH_WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// Wakes the coordinator supervisor pass right after any OpenCode mirror file changed on disk.
static SUPERVISOR_OPENCODE_WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub(super) fn wake_opencode_mirror_refresh() {
    OPENCODE_MIRROR_REFRESH_WAKE.notify_one();
}

pub(super) async fn opencode_mirror_changed() {
    SUPERVISOR_OPENCODE_WAKE.notified().await;
}

struct InFlightGuard {
    in_flight: Arc<Mutex<HashSet<String>>>,
    conversation_id: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.in_flight
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.conversation_id);
    }
}

pub(super) fn start_opencode_mirror_refresh(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let in_flight: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let all_permits = Arc::new(Semaphore::new(MAX_CONCURRENT_OPENCODE_REFRESHES));
    let slow_permits = Arc::new(Semaphore::new(MAX_CONCURRENT_SLOW_OPENCODE_REFRESHES));
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => {
                    stop_flag.store(true, Ordering::Release);
                    break;
                }
                _ = clock.tick() => {}
                _ = crate::session_chat_opencode::events::wait_change() => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                _ = OPENCODE_MIRROR_REFRESH_WAKE.notified() => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let collect_state = state.clone();
            let targets = crate::server::blocking_background(move || {
                let _off = crate::server::mark_off_worker();
                collect_followed_opencode_targets(&collect_state)
            })
            .await
            .unwrap_or_default();
            if targets.is_empty() {
                continue;
            }
            let mut ready: Vec<(u8, u32, FollowedOpenCodeTarget)> =
                Vec::with_capacity(targets.len());
            {
                let active = in_flight.lock().unwrap_or_else(|e| e.into_inner());
                for target in targets {
                    if active.contains(&target.conversation_id) {
                        continue;
                    }
                    let (skip_now, tier, failures) =
                        crate::session_chat_opencode::background_retry_priority(
                            &target.conversation_id,
                        );
                    if !skip_now {
                        ready.push((tier, failures, target));
                    }
                }
            }
            // Refresh urgent and healthy conversations before resumable slow or retrying ones.
            ready.sort_by(|(lt, lf, left), (rt, rf, right)| {
                lt.cmp(rt)
                    .then_with(|| lf.cmp(rf))
                    .then_with(|| left.conversation_id.cmp(&right.conversation_id))
            });
            for (tier, _, target) in ready {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let slow_permit = if tier >= 2 {
                    match slow_permits.clone().try_acquire_owned() {
                        Ok(permit) => Some(permit),
                        Err(_) => continue,
                    }
                } else {
                    None
                };
                let Ok(main_permit) = all_permits.clone().try_acquire_owned() else {
                    break;
                };
                {
                    let mut active = in_flight.lock().unwrap_or_else(|e| e.into_inner());
                    if !active.insert(target.conversation_id.clone()) {
                        continue;
                    }
                }
                let task_state = state.clone();
                let task_stop = stop_flag.clone();
                let bg_stop = stop_flag.clone();
                let guard = InFlightGuard {
                    in_flight: in_flight.clone(),
                    conversation_id: target.conversation_id.clone(),
                };
                tokio::spawn(async move {
                    let _main = main_permit;
                    let _slow = slow_permit;
                    let _guard = guard;
                    let outcome = crate::server::blocking_background(move || {
                        let _off = crate::server::mark_off_worker();
                        refresh_single_target(&task_state, &target, &bg_stop)
                    })
                    .await
                    .ok();
                    if matches!(outcome, Some(MirrorRefresh::InProgress))
                        && !task_stop.load(Ordering::Acquire)
                    {
                        // Yielded mid-history after making page progress: wake the next pass so
                        // remaining pages resume cleanly once any urgent/healthy chats run.
                        OPENCODE_MIRROR_REFRESH_WAKE.notify_one();
                    }
                });
            }
        }
    });
}

#[derive(Debug)]
pub(in crate::server) struct FollowedOpenCodeTarget {
    pub(in crate::server) conversation_id: String,
    pub(super) sessions: Vec<FollowedOpenCodeSession>,
}

#[derive(Debug)]
pub(super) struct FollowedOpenCodeSession {
    pub(super) key: SessionKey,
    pub(super) agent_id: Option<String>,
    pub(super) watched_peer_running: bool,
}

fn is_terminal_opencode_session(session: &Value, allow_closed: bool) -> bool {
    let lifecycle = effective_lifecycle_state(session);
    if !allow_closed && !matches!(lifecycle.as_str(), "running" | "sleeping") {
        return false;
    }
    read_session_text(session, "agentId")
        .is_some_and(|id| crate::opencode_turn_activity::runs_opencode(&id))
        && !crate::acp::session_is_acp(session)
}

/// Collects every terminal OpenCode conversation followed by coordinators, leads, or open local
/// subworkers, including sleeping threads whose OpenCode turn may continue without a terminal and
/// recently closed coordinator threads still awaiting their final report. Exits immediately via
/// cached `session_marks` on computers without OpenCode, and drops SQLite before any HTTP runs.
pub(in crate::server) fn collect_followed_opencode_targets(
    state: &AppState,
) -> Vec<FollowedOpenCodeTarget> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok((live_opencode_keys, all_opencode_keys)) = repository.opencode_session_keys() else {
        return Vec::new();
    };
    if all_opencode_keys.is_empty() {
        return Vec::new();
    }
    let open_threads = coordinators::list_open_threads(&db).unwrap_or_default();
    let pending_closed_opencode: HashSet<SessionKey> = open_threads
        .iter()
        .filter(|thread| {
            !thread.is_resolved()
                && thread.closed_with_coordinator_at.is_none()
                && thread.observed_working
        })
        .map(ThreadRecord::key)
        .filter(|key| all_opencode_keys.contains(key) && !live_opencode_keys.contains(key))
        .collect();
    if live_opencode_keys.is_empty() && pending_closed_opencode.is_empty() {
        return Vec::new();
    }

    let mut sessions = coordinators::TickSessionCache::new(&db, &repository);
    let mut watched_keys: Vec<(SessionKey, bool)> = Vec::new();
    let mut seen_keys: HashSet<SessionKey> = HashSet::new();
    let mut push_key = |key: SessionKey, allow_closed: bool| {
        if !live_opencode_keys.contains(&key)
            && !(allow_closed && pending_closed_opencode.contains(&key))
        {
            return;
        }
        if seen_keys.insert(key.clone()) {
            watched_keys.push((key, allow_closed));
        }
    };

    let on_their_way = crate::coordinator_move::on_their_way(&db).unwrap_or_default();
    let mut alive_coordinators: HashSet<SessionKey> = HashSet::new();
    if let Ok(coordinator_keys) = coordinators::list_coordinator_keys_with_lifecycle(&db) {
        for coordinator in coordinator_keys {
            if on_their_way.contains(&coordinator.key)
                || coordinators::is_session_retired_owner(&db, &coordinator.key)
            {
                continue;
            }
            if matches!(
                coordinator.lifecycle_state.as_deref(),
                Some("running" | "sleeping")
            ) {
                alive_coordinators.insert(coordinator.key.clone());
                push_key(coordinator.key, false);
            }
        }
    }

    for thread in open_threads {
        if thread.is_resolved() || thread.closed_with_coordinator_at.is_some() {
            continue;
        }
        if !alive_coordinators.contains(&thread.coordinator_key()) {
            continue;
        }
        let allow_closed = thread.observed_working;
        push_key(thread.key(), allow_closed);
    }

    let watched_peers: HashSet<SessionKey> =
        coordinators::watched_peer_threads().into_iter().collect();
    for key in &watched_peers {
        push_key(key.clone(), false);
    }

    if let Ok(lead_links) = crate::agents::lead_links::list_lead_links(&db) {
        for link in lead_links {
            push_key(link.key(), false);
        }
    }

    for link in crate::agents::subworker_links::list_subworker_links(&db) {
        if !link.is_remote() && link.closed_at.is_none() {
            push_key(link.key(), false);
        }
    }

    let mut by_conversation: HashMap<String, FollowedOpenCodeTarget> = HashMap::new();
    for (key, allow_closed) in watched_keys {
        let Some(session) = sessions.get(&key) else {
            continue;
        };
        if !is_terminal_opencode_session(&session, allow_closed) {
            continue;
        }
        let Ok(conversation_id) = crate::session_chat_opencode::session_id(&session) else {
            continue;
        };
        let watched_peer_running =
            watched_peers.contains(&key) && effective_lifecycle_state(&session) == "running";
        let agent_id = crate::session_chat_composer::session_chat_composer_agent_id(&session);
        by_conversation
            .entry(conversation_id.clone())
            .or_insert_with(|| FollowedOpenCodeTarget {
                conversation_id,
                sessions: Vec::new(),
            })
            .sessions
            .push(FollowedOpenCodeSession {
                key,
                agent_id,
                watched_peer_running,
            });
    }

    by_conversation.into_values().collect()
}

fn refresh_single_target(
    state: &AppState,
    target: &FollowedOpenCodeTarget,
    stop: &AtomicBool,
) -> MirrorRefresh {
    match crate::session_chat_opencode::refresh_mirror_background(&target.conversation_id) {
        Ok(MirrorRefresh::Updated) => {
            for session in &target.sessions {
                coordinators::invalidate_thread_row(&session.key);
            }
            let _ =
                crate::session_chat_opencode::take_awaited_confirmation(&target.conversation_id);
            SUPERVISOR_OPENCODE_WAKE.notify_one();
            // The turn's end looked at the file before this read reached it
            // (session_chat_open_questions/refresh_session.rs).
            if crate::session_chat_opencode::covered_turn_end(&target.conversation_id)
                .is_some_and(|ended| now_ms() - ended < LATE_REPLY_MS)
            {
                for session in &target.sessions {
                    coordinators::maybe_auto_convert_long_reply(
                        state,
                        &session.key.0,
                        &session.key.1,
                    );
                }
            }
            refresh_watched_peer_screens(state, &target.sessions, stop);
            MirrorRefresh::Updated
        }
        Ok(MirrorRefresh::Unchanged) => {
            // A finished thread's report waits for this read even when it changed nothing.
            if crate::session_chat_opencode::take_awaited_confirmation(&target.conversation_id) {
                SUPERVISOR_OPENCODE_WAKE.notify_one();
            }
            refresh_watched_peer_screens(state, &target.sessions, stop);
            MirrorRefresh::Unchanged
        }
        Ok(MirrorRefresh::InProgress) => MirrorRefresh::InProgress,
        Ok(MirrorRefresh::BackedOff) | Err(_) => MirrorRefresh::BackedOff,
    }
}

pub(in crate::server) fn refresh_followed_opencode_mirrors(
    state: &AppState,
    stop: &AtomicBool,
) -> usize {
    let _off = crate::server::mark_off_worker();
    let targets = collect_followed_opencode_targets(state);
    if targets.is_empty() {
        return 0;
    }
    let mut ready: Vec<(u8, u32, FollowedOpenCodeTarget)> = Vec::with_capacity(targets.len());
    for target in targets {
        let (skip_now, tier, failures) =
            crate::session_chat_opencode::background_retry_priority(&target.conversation_id);
        if !skip_now {
            ready.push((tier, failures, target));
        }
    }
    ready.sort_by(|(lt, lf, left), (rt, rf, right)| {
        lt.cmp(rt)
            .then_with(|| lf.cmp(rf))
            .then_with(|| left.conversation_id.cmp(&right.conversation_id))
    });
    let mut updated = 0usize;
    for (_, _, target) in ready {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if matches!(
            refresh_single_target(state, &target, stop),
            MirrorRefresh::Updated
        ) {
            updated += 1;
        }
    }
    updated
}

fn refresh_watched_peer_screens(
    state: &AppState,
    sessions: &[FollowedOpenCodeSession],
    stop: &AtomicBool,
) {
    let detector = crate::session_chat_options::SessionChatOptionDetector::new(state);
    for session in sessions {
        if session.watched_peer_running && !stop.load(Ordering::Acquire) {
            detector.detect_blocking(
                &session.key.0,
                &session.key.1,
                session.agent_id.as_deref(),
                false,
            );
            coordinators::screen_was_read(state, &session.key.0, &session.key.1);
        }
    }
}
