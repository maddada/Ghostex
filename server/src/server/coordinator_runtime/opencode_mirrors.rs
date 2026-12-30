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
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::*;
use crate::server::read_session_text;
use crate::session_chat_opencode::MirrorRefresh;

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

pub(super) fn start_opencode_mirror_refresh(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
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
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                _ = OPENCODE_MIRROR_REFRESH_WAKE.notified() => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            if stop_flag.load(Ordering::Acquire) {
                break;
            }
            let pass_state = state.clone();
            let pass_stop = stop_flag.clone();
            let _ = crate::server::blocking_background(move || {
                refresh_followed_opencode_mirrors(&pass_state, &pass_stop);
            })
            .await;
        }
    });
}

#[derive(Debug)]
pub(super) struct FollowedOpenCodeTarget {
    pub(super) conversation_id: String,
    pub(super) sessions: Vec<FollowedOpenCodeSession>,
}

#[derive(Debug)]
pub(super) struct FollowedOpenCodeSession {
    pub(super) key: SessionKey,
    pub(super) agent_id: Option<String>,
    pub(super) watched_peer_running: bool,
}

fn is_terminal_opencode_session(session: &Value) -> bool {
    let lifecycle = effective_lifecycle_state(session);
    if !matches!(lifecycle.as_str(), "running" | "sleeping") {
        return false;
    }
    read_session_text(session, "agentId")
        .is_some_and(|id| crate::opencode_turn_activity::runs_opencode(&id))
        && !crate::acp::session_is_acp(session)
}

/// Collects every terminal OpenCode conversation followed by coordinators, leads, or open local
/// subworkers, including sleeping threads whose OpenCode turn may continue without a terminal.
/// Drops the SQLite connection before any OpenCode HTTP call runs.
pub(super) fn collect_followed_opencode_targets(state: &AppState) -> Vec<FollowedOpenCodeTarget> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut sessions = coordinators::TickSessionCache::new(&db, &repository);
    let mut watched_keys: Vec<SessionKey> = Vec::new();
    let mut seen_keys: HashSet<SessionKey> = HashSet::new();
    let mut push_key = |key: SessionKey| {
        if seen_keys.insert(key.clone()) {
            watched_keys.push(key);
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
                push_key(coordinator.key);
            }
        }
    }

    if let Ok(threads) = coordinators::list_open_threads(&db) {
        for thread in threads {
            if thread.is_resolved() || thread.closed_with_coordinator_at.is_some() {
                continue;
            }
            if !alive_coordinators.contains(&thread.coordinator_key()) {
                continue;
            }
            push_key(thread.key());
        }
    }

    let watched_peers: HashSet<SessionKey> =
        coordinators::watched_peer_threads().into_iter().collect();
    for key in &watched_peers {
        push_key(key.clone());
    }

    if let Ok(lead_links) = crate::agents::lead_links::list_lead_links(&db) {
        for link in lead_links {
            push_key(link.key());
        }
    }

    for link in crate::agents::subworker_links::list_subworker_links(&db) {
        if !link.is_remote() && link.closed_at.is_none() {
            push_key(link.key());
        }
    }

    let mut by_conversation: HashMap<String, FollowedOpenCodeTarget> = HashMap::new();
    for key in watched_keys {
        let Some(session) = sessions.get(&key) else {
            continue;
        };
        if !is_terminal_opencode_session(&session) {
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

pub(super) fn refresh_followed_opencode_mirrors(state: &AppState, stop: &AtomicBool) -> usize {
    let _off = crate::server::mark_off_worker();
    let targets = collect_followed_opencode_targets(state);
    if targets.is_empty() {
        return 0;
    }
    let mut ready: Vec<(u32, FollowedOpenCodeTarget)> = Vec::with_capacity(targets.len());
    for target in targets {
        let (backed_off, failures) =
            crate::session_chat_opencode::background_retry_priority(&target.conversation_id);
        if !backed_off {
            ready.push((failures, target));
        }
    }
    // Refresh healthy conversations before previously failing/slow ones so a single stuck
    // OpenCode history never delays updates for healthy threads.
    ready.sort_by(|(left_failures, left), (right_failures, right)| {
        left_failures
            .cmp(right_failures)
            .then_with(|| left.conversation_id.cmp(&right.conversation_id))
    });
    let mut updated = 0usize;
    for (_, target) in ready {
        if stop.load(Ordering::Acquire) {
            break;
        }
        match crate::session_chat_opencode::refresh_mirror_background(&target.conversation_id) {
            Ok(MirrorRefresh::Updated) => {
                updated += 1;
                for session in &target.sessions {
                    coordinators::invalidate_thread_row(&session.key);
                }
                SUPERVISOR_OPENCODE_WAKE.notify_one();
                refresh_watched_peer_screens(state, &target.sessions, stop);
            }
            Ok(MirrorRefresh::Unchanged) => {
                refresh_watched_peer_screens(state, &target.sessions, stop);
            }
            Ok(MirrorRefresh::BackedOff) | Err(_) => {}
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
