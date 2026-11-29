//! Automatic compaction for busy coordinators over the user's Compact chats threshold, holding
//! incoming thread reports and notes in arrival order while the coordinator compacts and releasing
//! them once compaction finishes and the coordinator is idle.
//!
//! CDXC:Coordinators 2026-11-29 DECISION:
//! GitHub #810 (12.5.1 triage Q212): User: "actually we can just queue incoming threads while the coordinator is compacting then send them after the compaction is done when the agent is idle".
//! Busy coordinators woke every few minutes on thread reports and never reached Claude's 54-minute idle compaction, climbing past 300K context.
//! When Compact idle chats (`claudeIdleCompaction`) is on and a running coordinator's context is at or above Compact chats above (`claudeIdleCompactAbove`), Ghostex compacts it once it is idle between reports, queues thread reports and notes that arrive meanwhile, and delivers them in arrival order once compaction finishes and the coordinator is idle.
//! Turning `claudeIdleCompaction` off disables automatic coordinator compaction completely.
//! SEE-ALSO: server/src/carry_on_compaction.rs (compact command and context size), server/src/agents/claude_idle_compaction.rs (ClaudeCompaction settings), server/src/server/coordinator_runtime.rs (supervisor tick and delivery), server/src/server/coordinator_remote_runtime.rs (defers remote thread reports while compacting).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use super::coordinator_report_retry::FailureStreak;
use super::coordinator_runtime::{now_ms, SupervisorMemory};
use super::*;
use crate::coordinators::{self, SessionKey};
use crate::presentation::effective_lifecycle_state;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;

/// How long an over-threshold coordinator must stay idle before Ghostex sends its compact command.
const COORDINATOR_COMPACT_IDLE_MS: i64 = 4_000;
/// How long a compacting coordinator must stay idle after compaction before queued reports go out.
const COMPACT_FINISH_STABILITY_MS: i64 = 4_000;
/// Grace period after sending `/compact` when no active/compacting state was observed yet.
const COMPACT_START_GRACE_MS: i64 = 10_000;
/// Minimum interval before re-compacting the same coordinator when context stays above threshold.
const COORDINATOR_COMPACT_COOLDOWN_MS: i64 = 10 * 60_000;
/// Hard safety cap on holding reports while waiting for a compaction to finish.
const COMPACT_MAX_WAIT_MS: i64 = 5 * 60_000;

fn compact_idle_ms() -> i64 {
    coordinators::test_scaled(COORDINATOR_COMPACT_IDLE_MS).max(200)
}

fn finish_stability_ms() -> i64 {
    coordinators::test_scaled(COMPACT_FINISH_STABILITY_MS).max(200)
}

fn start_grace_ms() -> i64 {
    coordinators::test_scaled(COMPACT_START_GRACE_MS).max(500)
}

fn compact_cooldown_ms() -> i64 {
    coordinators::test_scaled(COORDINATOR_COMPACT_COOLDOWN_MS).max(1_000)
}

fn max_wait_ms() -> i64 {
    coordinators::test_scaled(COMPACT_MAX_WAIT_MS).max(5_000)
}

/// A thread note (`ghostex coordinator note`) that arrived while its coordinator was compacting.
#[derive(Clone, Debug)]
pub(super) struct QueuedCoordinatorNote {
    pub(super) message: String,
    pub(super) send_request_id: String,
}

/// Shared gate checked by remote thread delivery and `coordinator note` HTTP requests so nothing
/// races ahead of a compacting coordinator.
#[derive(Default)]
struct CompactionGate {
    holding: HashSet<SessionKey>,
    queued_notes: HashMap<SessionKey, Vec<QueuedCoordinatorNote>>,
}

fn compaction_gate() -> &'static Mutex<CompactionGate> {
    static GATE: OnceLock<Mutex<CompactionGate>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(CompactionGate::default()))
}

/// Whether `coordinator` is currently holding incoming thread reports for compaction.
pub(crate) fn is_holding_reports(coordinator: &SessionKey) -> bool {
    compaction_gate()
        .lock()
        .ok()
        .is_some_and(|gate| gate.holding.contains(coordinator))
}

/// Enqueues a thread note if `coordinator` is currently holding reports for compaction. Returns
/// `true` when queued (caller should not send it right now).
pub(super) fn enqueue_note_if_holding(
    coordinator: &SessionKey,
    message: String,
    send_request_id: String,
) -> bool {
    let Ok(mut gate) = compaction_gate().lock() else {
        return false;
    };
    if !gate.holding.contains(coordinator) {
        return false;
    }
    gate.queued_notes
        .entry(coordinator.clone())
        .or_default()
        .push(QueuedCoordinatorNote {
            message,
            send_request_id,
        });
    true
}

fn set_gate_holding(coordinator: &SessionKey, holding: bool) -> Vec<QueuedCoordinatorNote> {
    let Ok(mut gate) = compaction_gate().lock() else {
        return Vec::new();
    };
    if holding {
        gate.holding.insert(coordinator.clone());
        Vec::new()
    } else {
        gate.holding.remove(coordinator);
        gate.queued_notes.remove(coordinator).unwrap_or_default()
    }
}

fn sync_gate_pruned(active_coordinators: &HashSet<SessionKey>) {
    if let Ok(mut gate) = compaction_gate().lock() {
        gate.holding.retain(|key| active_coordinators.contains(key));
        gate.queued_notes
            .retain(|key, _| active_coordinators.contains(key));
    }
}

#[derive(Debug)]
enum CompactPhase {
    Idle {
        idle_since: Option<i64>,
        waiting_to_compact_since: Option<i64>,
        last_compacted_at: Option<i64>,
        worked_since_compaction: bool,
        dropped_below_threshold: bool,
        failed_until: Option<i64>,
    },
    Starting {
        started_at: i64,
        tokens: u64,
    },
    Compacting {
        initiated_by_ghostex: bool,
        started_at: i64,
        before_tokens: Option<u64>,
        saw_active: bool,
        settled_idle_since: Option<i64>,
    },
}

impl Default for CompactPhase {
    fn default() -> Self {
        Self::Idle {
            idle_since: None,
            waiting_to_compact_since: None,
            last_compacted_at: None,
            worked_since_compaction: false,
            dropped_below_threshold: false,
            failed_until: None,
        }
    }
}

#[derive(Default)]
struct CoordinatorCompactEntry {
    phase: CompactPhase,
    /// FIFO arrival order of threads that produced a report while this coordinator was held.
    queued_threads: Vec<SessionKey>,
    /// Queued thread arrival order waiting to be consumed by the next delivery round after release.
    released_threads: Vec<SessionKey>,
    /// Queued notes waiting to be delivered after compaction finishes.
    released_notes: Vec<QueuedCoordinatorNote>,
    /// Whether reports to this coordinator are currently held on this tick.
    holding: bool,
}

/// Per-coordinator compaction state owned by `SupervisorMemory`.
#[derive(Default)]
pub(super) struct CoordinatorCompactionTracker {
    entries: HashMap<SessionKey, CoordinatorCompactEntry>,
}

/// A compaction command the supervisor tick decided to launch asynchronously.
pub(super) struct CompactionStart {
    pub(super) coordinator: SessionKey,
    pub(super) command: &'static str,
    pub(super) tokens: u64,
    pub(super) threshold: u64,
}

impl CoordinatorCompactionTracker {
    /// Evaluates every coordinator on this tick, updating compaction phases, launching compactions
    /// for idle coordinators over threshold, and releasing queued reports once compaction is done
    /// and the coordinator is idle.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tick(
        &mut self,
        state: &AppState,
        db: &rusqlite::Connection,
        repository: &DomainRepository<'_>,
        transcript_gates: &mut HashMap<SessionKey, SessionChatTranscriptGate>,
        in_flight: &HashSet<SessionKey>,
        retry: &HashMap<SessionKey, FailureStreak>,
        offline: bool,
        now: i64,
        now_iso: &str,
    ) -> Vec<CompactionStart> {
        let Ok(coordinators) = coordinators::list_coordinators(db) else {
            return Vec::new();
        };
        let active_keys: HashSet<SessionKey> = coordinators
            .iter()
            .map(coordinators::CoordinatorRecord::key)
            .collect();
        self.entries.retain(|key, _| active_keys.contains(key));
        sync_gate_pruned(&active_keys);

        let settings = crate::agents::claude_idle_compaction::ClaudeCompaction::from_settings(
            crate::shared_settings_file::read_shared_settings(&state.paths).as_ref(),
        );
        let mut starts = Vec::new();

        for record in coordinators {
            let key = record.key();
            let Some(session) = repository.get_session(&key.0, &key.1).ok().flatten() else {
                self.release_without_compact(&key);
                continue;
            };
            if effective_lifecycle_state(&session) != "running" {
                self.release_without_compact(&key);
                continue;
            }
            let entry = self.entries.entry(key.clone()).or_default();

            // Refresh any lingering screen-owned compacting marker while we are watching a
            // compacting coordinator so completion is noticed even when nobody has its chat open.
            if matches!(entry.phase, CompactPhase::Compacting { .. })
                && crate::session_chat_compacting::session_chat_compacting_detected_at(&session)
                    .is_some()
            {
                crate::session_chat_compacting::refresh_compacting_marker_from_screen(
                    state, &session,
                );
            }
            let session = if matches!(entry.phase, CompactPhase::Compacting { .. }) {
                repository
                    .get_session(&key.0, &key.1)
                    .ok()
                    .flatten()
                    .unwrap_or(session)
            } else {
                session
            };

            let compacting_now = coordinator_is_compacting(&session);
            let idle_now = coordinator_is_idle(db, transcript_gates, &key, &session, now_iso);
            let tokens =
                crate::carry_on_compaction::context_tokens_in(&state.paths, repository, &session);
            let retry_waiting = retry.get(&key).is_some();

            match &mut entry.phase {
                CompactPhase::Starting { started_at, .. } => {
                    // Safety valve if the spawned task somehow never called back.
                    if now - *started_at >= max_wait_ms() {
                        entry.phase = CompactPhase::Idle {
                            idle_since: None,
                            waiting_to_compact_since: None,
                            last_compacted_at: Some(now),
                            worked_since_compaction: false,
                            dropped_below_threshold: false,
                            failed_until: Some(now + compact_cooldown_ms()),
                        };
                        finish_release(&key, entry);
                    } else {
                        entry.holding = true;
                        set_gate_holding(&key, true);
                    }
                }
                CompactPhase::Compacting {
                    initiated_by_ghostex,
                    started_at,
                    before_tokens,
                    saw_active,
                    settled_idle_since,
                } => {
                    let dropped = matches!(
                        (*before_tokens, tokens),
                        (Some(before), Some(after)) if after < before
                    );
                    if compacting_now || !idle_now {
                        *saw_active = true;
                        *settled_idle_since = None;
                        entry.holding = true;
                        set_gate_holding(&key, true);
                    } else {
                        let since = *settled_idle_since.get_or_insert(now);
                        let done = if *initiated_by_ghostex {
                            ((*saw_active || dropped) && now - since >= finish_stability_ms())
                                || (!*saw_active
                                    && now - *started_at >= start_grace_ms()
                                    && now - since >= finish_stability_ms())
                        } else {
                            now - since >= finish_stability_ms()
                        };
                        let timed_out = now - *started_at >= max_wait_ms();
                        if done || timed_out {
                            let before = *before_tokens;
                            let queued_count = entry.queued_threads.len();
                            entry.phase = CompactPhase::Idle {
                                idle_since: None,
                                waiting_to_compact_since: None,
                                last_compacted_at: Some(now),
                                worked_since_compaction: false,
                                dropped_below_threshold: tokens
                                    .is_some_and(|t| t < settings.min_tokens),
                                failed_until: None,
                            };
                            finish_release(&key, entry);
                            let _ = state.logger.log_routine(
                                DiagnosticLogScenario::ServerLifecycle,
                                GxserverLogInput {
                                    level: LogLevel::Info,
                                    event: "coordinatorAutoCompactFinished".to_string(),
                                    server_id: Some(state.metadata.server_id.clone()),
                                    request_id: None,
                                    client: None,
                                    duration_ms: None,
                                    error: None,
                                    details: Some(json!({
                                        "coordinatorProjectId": key.0,
                                        "coordinatorSessionId": key.1,
                                        "beforeTokens": before,
                                        "afterTokens": tokens,
                                        "queuedThreads": queued_count,
                                        "timedOut": timed_out,
                                    })),
                                },
                            );
                        } else {
                            entry.holding = true;
                            set_gate_holding(&key, true);
                        }
                    }
                }
                CompactPhase::Idle {
                    idle_since,
                    waiting_to_compact_since,
                    last_compacted_at,
                    worked_since_compaction,
                    dropped_below_threshold,
                    failed_until,
                } => {
                    // External compaction (manual /compact or Claude's own auto-compact): hold
                    // incoming thread reports until it finishes and the coordinator is idle.
                    if compacting_now {
                        entry.phase = CompactPhase::Compacting {
                            initiated_by_ghostex: false,
                            started_at: now,
                            before_tokens: tokens,
                            saw_active: true,
                            settled_idle_since: None,
                        };
                        entry.holding = true;
                        set_gate_holding(&key, true);
                        continue;
                    }

                    if !idle_now {
                        *idle_since = None;
                        *worked_since_compaction = true;
                    }
                    if tokens.is_some_and(|t| t < settings.min_tokens) {
                        *dropped_below_threshold = true;
                    }

                    let cooldown_ok = failed_until.is_none_or(|until| now >= until)
                        && match *last_compacted_at {
                            None => true,
                            Some(at) => {
                                *worked_since_compaction
                                    && (*dropped_below_threshold
                                        || now - at >= compact_cooldown_ms())
                            }
                        };
                    let command = crate::carry_on_compaction::compact_command(&session);
                    let over_threshold = tokens.filter(|t| *t >= settings.min_tokens);
                    let eligible = settings.idle_compaction
                        && !offline
                        && cooldown_ok
                        && command.is_some()
                        && over_threshold.is_some()
                        && !in_flight.contains(&key)
                        && !retry_waiting
                        && !crate::session_self_heal::daemon_lost(&key.0, &key.1)
                        && !crate::network_status::session_offline(&session)
                        && !crate::accounts::reset_used::waits_at_usage_limit(state, &session);

                    if !eligible {
                        *waiting_to_compact_since = None;
                        if entry.holding {
                            finish_release(&key, entry);
                        }
                        continue;
                    }

                    let (Some(command), Some(current_tokens)) = (command, over_threshold) else {
                        continue;
                    };

                    if idle_now {
                        *waiting_to_compact_since = None;
                        let since = *idle_since.get_or_insert(now);
                        if now - since >= compact_idle_ms() {
                            entry.phase = CompactPhase::Starting {
                                started_at: now,
                                tokens: current_tokens,
                            };
                            entry.holding = true;
                            set_gate_holding(&key, true);
                            starts.push(CompactionStart {
                                coordinator: key,
                                command,
                                tokens: current_tokens,
                                threshold: settings.min_tokens,
                            });
                        } else {
                            // Hold reports during the short idle-settlement window so an incoming
                            // report does not preempt compaction.
                            entry.holding = true;
                            set_gate_holding(&key, true);
                        }
                    } else {
                        // Coordinator is finishing an over-threshold turn: hold incoming reports
                        // so it gets an idle gap to compact instead of staying continuously busy.
                        let waiting_since = *waiting_to_compact_since.get_or_insert(now);
                        if now - waiting_since < max_wait_ms() {
                            entry.holding = true;
                            set_gate_holding(&key, true);
                        } else if entry.holding {
                            finish_release(&key, entry);
                        }
                    }
                }
            }
        }

        starts
    }

    fn release_without_compact(&mut self, key: &SessionKey) {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.phase = CompactPhase::default();
            if entry.holding {
                finish_release(key, entry);
            }
        } else {
            let _ = set_gate_holding(key, false);
        }
    }

    /// Whether `coordinator` is currently holding incoming thread reports for compaction.
    pub(super) fn is_holding(&self, coordinator: &SessionKey) -> bool {
        self.entries
            .get(coordinator)
            .is_some_and(|entry| entry.holding)
    }

    /// Records the arrival order of threads whose reports arrived while `coordinator` was held.
    pub(super) fn record_queued_threads(
        &mut self,
        coordinator: &SessionKey,
        thread_keys: impl IntoIterator<Item = SessionKey>,
    ) {
        let entry = self.entries.entry(coordinator.clone()).or_default();
        for thread_key in thread_keys {
            if !entry.queued_threads.contains(&thread_key) {
                entry.queued_threads.push(thread_key);
            }
        }
    }

    /// Coordinators that have queued notes ready to deliver even if no thread report is pending.
    pub(super) fn coordinators_with_ready_notes(&self) -> Vec<SessionKey> {
        self.entries
            .iter()
            .filter(|(_, entry)| !entry.holding && !entry.released_notes.is_empty())
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Takes the FIFO thread arrival order and queued notes ready for delivery to `coordinator`.
    pub(super) fn take_ready_queue(
        &mut self,
        coordinator: &SessionKey,
    ) -> (Vec<SessionKey>, Vec<QueuedCoordinatorNote>) {
        let Some(entry) = self.entries.get_mut(coordinator) else {
            return (Vec::new(), Vec::new());
        };
        (
            std::mem::take(&mut entry.released_threads),
            std::mem::take(&mut entry.released_notes),
        )
    }

    /// Restores undelivered queued notes when a delivery round failed.
    pub(super) fn restore_ready_notes(
        &mut self,
        coordinator: &SessionKey,
        mut notes: Vec<QueuedCoordinatorNote>,
    ) {
        if notes.is_empty() {
            return;
        }
        let entry = self.entries.entry(coordinator.clone()).or_default();
        notes.append(&mut entry.released_notes);
        entry.released_notes = notes;
    }

    /// Records the result of sending the compact command asynchronously.
    pub(super) fn note_start_result(
        &mut self,
        coordinator: &SessionKey,
        result: Result<(), ()>,
        now: i64,
    ) {
        let Some(entry) = self.entries.get_mut(coordinator) else {
            let _ = set_gate_holding(coordinator, false);
            return;
        };
        let tokens = match entry.phase {
            CompactPhase::Starting { tokens, .. } => Some(tokens),
            _ => return,
        };
        match result {
            Ok(()) => {
                entry.phase = CompactPhase::Compacting {
                    initiated_by_ghostex: true,
                    started_at: now,
                    before_tokens: tokens,
                    saw_active: false,
                    settled_idle_since: None,
                };
                entry.holding = true;
                set_gate_holding(coordinator, true);
            }
            Err(()) => {
                entry.phase = CompactPhase::Idle {
                    idle_since: None,
                    waiting_to_compact_since: None,
                    last_compacted_at: None,
                    worked_since_compaction: false,
                    dropped_below_threshold: false,
                    failed_until: Some(now + compact_cooldown_ms()),
                };
                finish_release(coordinator, entry);
            }
        }
    }
}

fn finish_release(key: &SessionKey, entry: &mut CoordinatorCompactEntry) {
    entry.holding = false;
    let notes = set_gate_holding(key, false);
    for thread_key in std::mem::take(&mut entry.queued_threads) {
        if !entry.released_threads.contains(&thread_key) {
            entry.released_threads.push(thread_key);
        }
    }
    entry.released_notes.extend(notes);
}

/// Sends the compact command to a coordinator and records whether compaction started.
pub(super) async fn run_coordinator_compaction(
    state: Arc<AppState>,
    memory: Arc<Mutex<SupervisorMemory>>,
    start: CompactionStart,
) {
    let CompactionStart {
        coordinator,
        command,
        tokens,
        threshold,
    } = start;
    let sent = crate::carry_on_compaction::send_like_coordinator(
        &state,
        &coordinator.0,
        &coordinator.1,
        command,
    )
    .await;
    let now = now_ms();
    match &sent {
        Ok(()) => {
            let _ = state.logger.log_routine(
                DiagnosticLogScenario::ServerLifecycle,
                GxserverLogInput {
                    level: LogLevel::Info,
                    event: "coordinatorAutoCompactStarted".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(json!({
                        "coordinatorProjectId": coordinator.0,
                        "coordinatorSessionId": coordinator.1,
                        "command": command,
                        "tokens": tokens,
                        "threshold": threshold,
                    })),
                },
            );
        }
        Err(error) => {
            let _ = state.logger.log_routine(
                DiagnosticLogScenario::ServerLifecycle,
                GxserverLogInput {
                    level: LogLevel::Warn,
                    event: "coordinatorAutoCompactFailed".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: Some(error.chars().take(300).collect()),
                    details: Some(json!({
                        "coordinatorProjectId": coordinator.0,
                        "coordinatorSessionId": coordinator.1,
                        "command": command,
                        "tokens": tokens,
                    })),
                },
            );
        }
    }
    if let Ok(mut memory) = memory.lock() {
        memory
            .compactions
            .note_start_result(&coordinator, sent.map_err(|_| ()), now);
    }
}

/// Whether the coordinator session is actively compacting right now (CLI screen marker or ACP).
fn coordinator_is_compacting(session: &Value) -> bool {
    if crate::session_chat_compacting::session_chat_compacting_detected_at(session).is_some() {
        return true;
    }
    let (Some(project_id), Some(session_id)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) else {
        return false;
    };
    crate::acp::channel::channel_state(project_id, session_id).is_some_and(|acp_state| {
        acp_state.get("compacting").and_then(Value::as_bool) == Some(true)
            || acp_state
                .pointer("/liveActivity/kind")
                .and_then(Value::as_str)
                == Some("compacting")
    })
}

/// Whether the coordinator session is genuinely idle and safe to compact or receive queued reports.
fn coordinator_is_idle(
    db: &rusqlite::Connection,
    transcript_gates: &mut HashMap<SessionKey, SessionChatTranscriptGate>,
    coordinator: &SessionKey,
    session: &Value,
    now_iso: &str,
) -> bool {
    if effective_lifecycle_state(session) != "running" {
        return false;
    }
    if coordinator_is_compacting(session) {
        return false;
    }
    let activity = crate::presentation::presentation_activity(session, now_iso);
    if activity == "working" {
        return false;
    }
    if activity == "attention" {
        let waiting_connector = crate::connectors::waiting_connector_card(session).is_some();
        let turn_complete = crate::session_status::is_turn_complete_attention(
            session.pointer("/runtimeSettings/agentActivity"),
        );
        if waiting_connector || !turn_complete {
            return false;
        }
    }
    if crate::agents::session_chat_prompt_setting(session).is_some()
        || crate::session_approval::session_awaits_answer(session)
    {
        return false;
    }
    if crate::acp::channel::channel_state(&coordinator.0, &coordinator.1).is_some_and(|acp_state| {
        acp_state.get("working").and_then(Value::as_bool) == Some(true)
            || acp_state
                .pointer("/liveActivity/kind")
                .and_then(Value::as_str)
                == Some("stream")
    }) {
        return false;
    }
    if crate::session_chat_queue::session_has_pending_session_chat_queue(
        db,
        &coordinator.0,
        &coordinator.1,
    ) {
        return false;
    }
    if transcript_gates
        .entry(coordinator.clone())
        .or_default()
        .is_working(session)
    {
        return false;
    }
    true
}
