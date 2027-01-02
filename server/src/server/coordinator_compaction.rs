//! Automatic compaction for coordinators, leads and sessions with a standing role, holding
//! incoming thread reports and notes in arrival order while the coordinator compacts and releasing
//! them once compaction finishes and the coordinator is idle.
//!
//! CDXC:Coordinators 2026-11-29 DECISION:
//! GitHub #810 (12.5.1 triage Q212): User: "actually we can just queue incoming threads while the coordinator is compacting then send them after the compaction is done when the agent is idle".
//! Busy coordinators woke every few minutes on thread reports and never reached Claude's 54-minute idle compaction, climbing past 300K context.
//! When Compact idle chats (`claudeIdleCompaction`) is on and a running coordinator's context is at or above its size (`claudeCoordinatorCompactAbove` for Claude, Compact chats above for the others), Ghostex compacts it once it is idle between reports, queues non-urgent thread reports and notes that arrive while compaction is running, and delivers them in true arrival order once compaction finishes and the coordinator is idle (capped by COMPACT_MAX_WAIT_MS so a stuck marker never holds reports forever).
//! Turning `claudeIdleCompaction` off disables automatic coordinator compaction completely, and urgent reports (Needs you, questions, Blocked) always bypass the compaction queue.
//! SEE-ALSO: server/src/carry_on_compaction.rs (compact command and context size), server/src/agents/claude_idle_compaction.rs (ClaudeCompaction settings), server/src/server/coordinator_runtime/ (supervisor tick and delivery), server/src/server/coordinator_remote_runtime.rs (defers remote thread reports while compacting).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use super::coordinator_report_retry::FailureStreak;
use super::coordinator_runtime::{now_ms, SupervisorMemory};
use super::*;
use crate::coordinators::{self, SessionKey};
use crate::presentation::effective_lifecycle_state;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;

/// How long an over-threshold coordinator must stay idle before Ghostex sends its compact command
/// (also the hard-cap idle wait for Coordinator v2).
const COORDINATOR_COMPACT_IDLE_MS: i64 = 4_000;
/// CDXC:Coordinators 2026-12-13 DECISION (Q1116 `idle-opportunistic`):
/// Until it is [`COORDINATOR_COMPACT_OVERDUE_TOKENS`] over its size, wait for a natural ~50s quiet
/// pause before compacting a Coordinator v2 so active back-and-forth bursts are not interrupted
/// mid-conversation.
///
/// CDXC:Coordinators 2026-12-28 DECISION:
/// User, on a coordinator compacted at 175K while Settings said 200K: "why we compact coordinator
/// at 175k????", who then picked "Yes, at 200K as Settings shows" (Q3305) over compacting like
/// ordinary chats: a coordinator compacts in a quiet moment from the size in Settings,
/// never below it. This replaces Q1116's start at 7/8 of that size. A Claude coordinator's
/// size is a setting of its own (CDXC:AgentProviders 2027-01-02 in agents/claude_idle_compaction.rs).
const COORDINATOR_COMPACT_OPPORTUNISTIC_IDLE_MS: i64 = 50_000;
/// How far over its size a Coordinator v2 stops waiting for the ~50s pause and takes a short one.
const COORDINATOR_COMPACT_OVERDUE_TOKENS: u64 = 10_000;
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

fn opportunistic_idle_ms() -> i64 {
    coordinators::test_scaled(COORDINATOR_COMPACT_OPPORTUNISTIC_IDLE_MS).max(400)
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

/// Reads the persisted `lastCompactedAt` timestamp (epoch ms) from `role_compaction_counters` so
/// cooldown guards survive `gxserver` restarts and transient phase resets (Q1135 RT-2).
fn persisted_last_compacted_ms(db: &rusqlite::Connection, key: &SessionKey) -> Option<i64> {
    let raw = coordinators::read_compaction_counter(db, key).last_compacted_at?;
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn max_wait_ms() -> i64 {
    coordinators::test_scaled(COMPACT_MAX_WAIT_MS).max(5_000)
}

/// Monotonic arrival sequence shared by queued thread reports and queued coordinator notes so they
/// drain in true interleaved arrival order once compaction finishes.
fn next_arrival_seq() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Which thread sent a compaction-queued note, so flush re-checks live ownership.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum QueuedNoteThread {
    Local(SessionKey),
    Remote(coordinators::RemoteThreadKey),
}

/// A thread note (`ghostex coordinator note`) that arrived while its coordinator was compacting.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct QueuedCoordinatorNote {
    pub(super) seq: u64,
    pub(super) thread: QueuedNoteThread,
    pub(super) message: String,
    pub(super) send_request_id: String,
}

const COMPACTION_NOTES_METADATA_KEY: &str = "coordinators.compactionQueuedNotes.v1";

fn compaction_note_paths() -> &'static OnceLock<crate::paths::GxserverPaths> {
    static PATHS: OnceLock<crate::paths::GxserverPaths> = OnceLock::new();
    &PATHS
}

fn persist_queued_notes() {
    // Serialize writes, then snapshot the latest state. Readers never wait for SQLite.
    static WRITE: Mutex<()> = Mutex::new(());
    let Ok(_writer) = WRITE.lock() else {
        return;
    };
    let Ok(notes) = compaction_gate()
        .lock()
        .map(|gate| gate.queued_notes.clone())
    else {
        return;
    };
    let Some(paths) = compaction_note_paths().get() else {
        return;
    };
    let Ok(db) = open_gxserver_database(paths) else {
        return;
    };
    let mut rows: Vec<(SessionKey, Vec<QueuedCoordinatorNote>)> = notes
        .iter()
        .filter(|(_, list)| !list.is_empty())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    if rows.is_empty() {
        let _ = db.execute(
            "DELETE FROM metadata WHERE key = ?1",
            [COMPACTION_NOTES_METADATA_KEY],
        );
        return;
    }
    let Ok(raw) = serde_json::to_string(&rows) else {
        return;
    };
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![
            COMPACTION_NOTES_METADATA_KEY,
            raw,
            chrono::Utc::now().to_rfc3339()
        ],
    );
}

/// Loads any compaction-queued coordinator notes that survived a `gxserver` restart so they are
/// replayed on the next supervisor delivery round instead of being dropped (W181, Q1119
/// `remote-recovery-parity`).
pub(super) fn init_compaction_note_persistence(paths: &crate::paths::GxserverPaths) {
    let _ = compaction_note_paths().set(paths.clone());
    let Ok(db) = open_gxserver_database(paths) else {
        return;
    };
    let raw: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [COMPACTION_NOTES_METADATA_KEY],
            |row| row.get(0),
        )
        .ok();
    let Some(raw) = raw else {
        return;
    };
    let Ok(rows) = serde_json::from_str::<Vec<(SessionKey, Vec<QueuedCoordinatorNote>)>>(&raw)
    else {
        return;
    };
    if let Ok(mut gate) = compaction_gate().lock() {
        for (coord, list) in rows {
            if !list.is_empty() {
                gate.queued_notes.entry(coord).or_default().extend(list);
            }
        }
    }
}

/// Drains any orphaned notes restored from SQLite for a coordinator that is no longer compacting.
pub(super) fn take_recovered_notes(coordinator: &SessionKey) -> Vec<QueuedCoordinatorNote> {
    let Ok(mut gate) = compaction_gate().lock() else {
        return Vec::new();
    };
    if gate.holding.contains(coordinator) {
        return Vec::new();
    }
    let drained = gate.queued_notes.remove(coordinator).unwrap_or_default();
    if !drained.is_empty() {
        drop(gate);
        persist_queued_notes();
    }
    drained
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

/// Whether `coordinator` is currently holding incoming thread reports because compaction is running.
pub(crate) fn is_holding_reports(coordinator: &SessionKey) -> bool {
    compaction_gate()
        .lock()
        .ok()
        .is_some_and(|gate| gate.holding.contains(coordinator))
}

/// Whether something for `coordinator` waits for its compaction, or it compacts now.
pub(crate) fn compaction_holds(coordinator: &SessionKey) -> bool {
    compaction_gate().lock().map_or(true, |gate| {
        gate.holding.contains(coordinator)
            || gate
                .queued_notes
                .get(coordinator)
                .is_some_and(|notes| !notes.is_empty())
    })
}

/// The most thread notes one compacting coordinator holds; a note past it is refused, so a thread
/// (or a connected computer) cannot fill memory while the coordinator compacts (security review of
/// #996, finding 5). Each thread's report still comes when the coordinator is back.
pub(super) const MAX_QUEUED_NOTES_PER_COORDINATOR: usize = 50;

/// What happened to a thread note sent while its coordinator may be compacting.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NoteHold {
    /// The coordinator is not compacting: send the note now.
    NotHolding,
    /// Held, to go out once compaction finishes.
    Queued,
    /// The coordinator already holds [`MAX_QUEUED_NOTES_PER_COORDINATOR`] notes.
    Full,
}

/// Enqueues a thread note if `coordinator` is currently compacting.
pub(super) fn enqueue_note_if_holding(
    coordinator: &SessionKey,
    thread: QueuedNoteThread,
    message: String,
    send_request_id: String,
) -> NoteHold {
    let Ok(mut gate) = compaction_gate().lock() else {
        return NoteHold::NotHolding;
    };
    if !gate.holding.contains(coordinator) {
        return NoteHold::NotHolding;
    }
    let seq = next_arrival_seq();
    let queued = gate.queued_notes.entry(coordinator.clone()).or_default();
    // The same send again: its first answer got lost on the way to another computer.
    if queued
        .iter()
        .any(|note| note.send_request_id == send_request_id)
    {
        return NoteHold::Queued;
    }
    if queued.len() >= MAX_QUEUED_NOTES_PER_COORDINATOR {
        return NoteHold::Full;
    }
    queued.push(QueuedCoordinatorNote {
        seq,
        thread,
        message,
        send_request_id,
    });
    drop(gate);
    persist_queued_notes();
    NoteHold::Queued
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
        let removed = gate.queued_notes.remove(coordinator).unwrap_or_default();
        if !removed.is_empty() {
            drop(gate);
            persist_queued_notes();
        }
        removed
    }
}

fn sync_gate_pruned(active_coordinators: &HashSet<SessionKey>) {
    if let Ok(mut gate) = compaction_gate().lock() {
        gate.holding.retain(|key| active_coordinators.contains(key));
        let before = gate.queued_notes.len();
        gate.queued_notes
            .retain(|key, _| active_coordinators.contains(key));
        if gate.queued_notes.len() != before {
            drop(gate);
            persist_queued_notes();
        }
    }
}

#[derive(Debug)]
enum CompactPhase {
    Idle {
        idle_since: Option<i64>,
        last_compacted_at: Option<i64>,
        worked_since_compaction: bool,
        dropped_below_threshold: bool,
        failed_until: Option<i64>,
        /// Set when an external compaction hit `max_wait_ms()` while its compacting marker was
        /// still stuck on screen; clears once the marker disappears so it does not re-enter at once.
        ignore_external_until_cleared: bool,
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
            last_compacted_at: None,
            worked_since_compaction: false,
            dropped_below_threshold: false,
            failed_until: None,
            ignore_external_until_cleared: false,
        }
    }
}

#[derive(Default)]
struct CoordinatorCompactEntry {
    phase: CompactPhase,
    /// Arrival sequence of each thread that produced a report while this coordinator was compacting.
    queued_thread_seqs: HashMap<SessionKey, u64>,
    /// Released thread arrival sequences waiting for the next delivery round after compaction ends.
    released_thread_seqs: HashMap<SessionKey, u64>,
    /// Queued notes waiting to be delivered in arrival order after compaction ends.
    released_notes: Vec<QueuedCoordinatorNote>,
    /// True while compaction is actually running (`Starting` or `Compacting`), or while
    /// `user_first`.
    holding: bool,
    /// The coordinator works on a message the user typed, so reports wait for it
    /// (coordinators/user_first.rs).
    user_first: bool,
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
        coordinators: &[coordinators::CoordinatorKeyLifecycle],
        sessions: &mut coordinators::TickSessionCache<'_>,
        transcript_gates: &mut HashMap<SessionKey, SessionChatTranscriptGate>,
        in_flight: &HashSet<SessionKey>,
        retry: &HashMap<SessionKey, FailureStreak>,
        offline: bool,
        now: i64,
        now_iso: &str,
    ) -> Vec<CompactionStart> {
        let mut tracked: Vec<coordinators::CoordinatorKeyLifecycle> = coordinators.to_vec();
        let mut active_keys: HashSet<SessionKey> = tracked
            .iter()
            .map(|coordinator| coordinator.key.clone())
            .collect();
        // Active leads (local or remote workers) share the same idle compaction and report-holding
        // gate so busy Claude leads compact cleanly between worker reports.
        for lead_key in crate::agents::lead_links::list_active_lead_keys(db) {
            if active_keys.insert(lead_key.clone()) {
                let lifecycle_state = sessions
                    .get(&lead_key)
                    .map(|session| effective_lifecycle_state(&session));
                tracked.push(coordinators::CoordinatorKeyLifecycle {
                    key: lead_key,
                    lifecycle_state,
                });
            }
        }
        for key in crate::agents::standing_role::standing_role_keys(db) {
            if active_keys.insert(key.clone()) {
                let lifecycle_state = sessions
                    .get(&key)
                    .map(|session| effective_lifecycle_state(&session));
                tracked.push(coordinators::CoordinatorKeyLifecycle {
                    key,
                    lifecycle_state,
                });
            }
        }
        self.entries.retain(|key, _| active_keys.contains(key));
        sync_gate_pruned(&active_keys);
        if tracked.is_empty() {
            return Vec::new();
        }

        let shared_settings = crate::shared_settings_file::read_shared_settings(&state.paths);
        let settings = crate::agents::claude_idle_compaction::ClaudeCompaction::from_settings(
            shared_settings.as_ref(),
        );
        let agent_idle_settings =
            crate::agents::idle_compaction::IdleCompactionSettings::from_settings(
                shared_settings.as_ref(),
            );
        let mut starts = Vec::new();

        for record in &tracked {
            let key = &record.key;
            if matches!(record.lifecycle_state.as_deref(), None | Some("stopped")) {
                self.release_without_compact(key);
                continue;
            }
            let Some(session) = sessions.get(key) else {
                self.release_without_compact(key);
                continue;
            };
            if effective_lifecycle_state(&session) != "running" {
                self.release_without_compact(key);
                continue;
            }

            // Terminal Claude handles ordinary idle chats itself, but this pass also
            // compacts between reports, using the same size as the chat's launch.
            use crate::agents::idle_compaction::IdleCompactAgent;
            let agent = if crate::agents::claude_idle_compaction::is_claude_code(&session) {
                Some(IdleCompactAgent::Claude)
            } else {
                IdleCompactAgent::of_session(&session)
            };
            let (session_idle_enabled, session_min_tokens) = match agent {
                Some(agent) => {
                    let size = agent_idle_settings.min_tokens_of(db, &session, agent);
                    (
                        agent_idle_settings.enabled(agent) && size.is_some(),
                        size.unwrap_or(u64::MAX),
                    )
                }
                None => (settings.idle_compaction, settings.min_tokens),
            };

            // Fast path when idle compaction is off: skip disk/statusline/transcript reads unless
            // an outside compaction is active or this coordinator is already tracked as compacting.
            // Lazily read ACP `channel_state` at most once per coordinator per tick and reuse it
            // across compaction and idle checks.
            let mut acp_state_slot: Option<Option<Value>> = None;
            let compacting_before_refresh =
                coordinator_is_compacting(&session, &mut acp_state_slot);
            let active_entry = self.entries.get(key).is_some_and(|entry| {
                entry.holding || !matches!(entry.phase, CompactPhase::Idle { .. })
            });
            if !session_idle_enabled && !compacting_before_refresh && !active_entry {
                if let Some(entry) = self.entries.get_mut(key) {
                    if let CompactPhase::Idle {
                        ignore_external_until_cleared,
                        idle_since,
                        ..
                    } = &mut entry.phase
                    {
                        *ignore_external_until_cleared = false;
                        *idle_since = None;
                    }
                }
                continue;
            }

            let entry = self.entries.entry(key.clone()).or_default();

            // Refresh any lingering screen-owned compacting marker while we are watching a
            // compacting coordinator so completion is noticed even when nobody has its chat open.
            let refreshed_session = matches!(entry.phase, CompactPhase::Compacting { .. });
            if refreshed_session
                && crate::session_chat_compacting::session_chat_compacting_detected_at(&session)
                    .is_some()
            {
                crate::session_chat_compacting::refresh_compacting_marker_from_screen(
                    state, &session,
                );
            }
            let session = if refreshed_session {
                sessions.invalidate(key);
                sessions.get(key).unwrap_or(session)
            } else {
                session
            };

            let compacting_now = if refreshed_session {
                coordinator_is_compacting(&session, &mut acp_state_slot)
            } else {
                compacting_before_refresh
            };

            // Idle holds nothing for a compaction, only for the user's own message.
            if entry.holding
                && !entry.user_first
                && matches!(entry.phase, CompactPhase::Idle { .. })
            {
                finish_release(key, entry);
            }

            match &mut entry.phase {
                CompactPhase::Starting { started_at, .. } => {
                    // Safety valve if the spawned task somehow never called back.
                    if now - *started_at >= max_wait_ms() {
                        entry.phase = CompactPhase::Idle {
                            idle_since: None,
                            last_compacted_at: Some(now),
                            worked_since_compaction: false,
                            dropped_below_threshold: false,
                            failed_until: Some(now + compact_cooldown_ms()),
                            ignore_external_until_cleared: compacting_now,
                        };
                        finish_release(key, entry);
                    } else {
                        entry.holding = true;
                        set_gate_holding(key, true);
                    }
                }
                CompactPhase::Compacting {
                    initiated_by_ghostex,
                    started_at,
                    before_tokens,
                    saw_active,
                    settled_idle_since,
                } => {
                    // Check the hard cap FIRST so a stuck compaction marker, outside auto-compact,
                    // or a long turn after /compact can never hold reports without limit.
                    let timed_out = now - *started_at >= max_wait_ms();
                    let tokens = crate::carry_on_compaction::context_tokens_in(
                        &state.paths,
                        repository,
                        &session,
                    );
                    if timed_out {
                        let before = *before_tokens;
                        let queued_count = entry.queued_thread_seqs.len();
                        entry.phase = CompactPhase::Idle {
                            idle_since: None,
                            last_compacted_at: Some(now),
                            worked_since_compaction: false,
                            dropped_below_threshold: tokens.is_some_and(|t| t < session_min_tokens),
                            failed_until: Some(now + compact_cooldown_ms()),
                            ignore_external_until_cleared: compacting_now,
                        };
                        finish_release(key, entry);
                        if !coordinators::is_coordinator_v2(db, &key) {
                            if let Some(pinned) =
                                coordinators::standing_rules::pinned_rules_block(db, key)
                            {
                                coordinators::record_coordinator_digest(db, key, &pinned);
                            }
                        }
                        log_compact_finished(state, key, before, tokens, queued_count, true);
                        continue;
                    }

                    let idle_now = coordinator_is_idle(
                        db,
                        transcript_gates,
                        key,
                        &session,
                        now_iso,
                        compacting_now,
                        &mut acp_state_slot,
                    );
                    let dropped = matches!(
                        (*before_tokens, tokens),
                        (Some(before), Some(after)) if after < before
                    );
                    if compacting_now || !idle_now {
                        *saw_active = true;
                        *settled_idle_since = None;
                        entry.holding = true;
                        set_gate_holding(key, true);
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
                        if done {
                            let before = *before_tokens;
                            let queued_count = entry.queued_thread_seqs.len();
                            let is_v2 = coordinators::is_coordinator_v2(db, &key);
                            entry.phase = CompactPhase::Idle {
                                idle_since: None,
                                last_compacted_at: Some(now),
                                worked_since_compaction: false,
                                dropped_below_threshold: tokens
                                    .is_some_and(|t| t < session_min_tokens),
                                failed_until: None,
                                ignore_external_until_cleared: false,
                            };
                            // Persist `lastCompactedAt` so a server restart or transient session
                            // reset cannot bypass the 10-minute cooldown (Q1135 RT-2).
                            coordinators::touch_last_compacted_at(db, key);
                            // Q1115: guarantee non-hook agents (Codex) receive the live
                            // SQLite coordinator work summary on their very next turn.
                            let _ = coordinators::mark_compaction_needs_summary(db, key);
                            finish_release(key, entry);
                            // v2 coordinators receive pinned Standing Rules directly inside
                            // `rules_after_compaction()` (Q1139 RT-3); keep digest fallback for v1.
                            if !is_v2 {
                                if let Some(pinned) =
                                    coordinators::standing_rules::pinned_rules_block(db, key)
                                {
                                    coordinators::record_coordinator_digest(db, key, &pinned);
                                }
                            }
                            log_compact_finished(state, key, before, tokens, queued_count, false);
                        } else {
                            entry.holding = true;
                            set_gate_holding(key, true);
                        }
                    }
                }
                CompactPhase::Idle {
                    idle_since,
                    last_compacted_at,
                    worked_since_compaction,
                    dropped_below_threshold,
                    failed_until,
                    ignore_external_until_cleared,
                } => {
                    // External compaction (manual /compact or Claude's own auto-compact): hold
                    // incoming non-urgent reports until it finishes and the coordinator is idle.
                    if compacting_now {
                        if !*ignore_external_until_cleared {
                            let tokens = crate::carry_on_compaction::context_tokens_in(
                                &state.paths,
                                repository,
                                &session,
                            );
                            entry.phase = CompactPhase::Compacting {
                                initiated_by_ghostex: false,
                                started_at: now,
                                before_tokens: tokens,
                                saw_active: true,
                                settled_idle_since: None,
                            };
                            entry.holding = true;
                            set_gate_holding(key, true);
                        }
                        continue;
                    }
                    *ignore_external_until_cleared = false;

                    if !session_idle_enabled {
                        *idle_since = None;
                        continue;
                    }

                    let idle_now = coordinator_is_idle(
                        db,
                        transcript_gates,
                        key,
                        &session,
                        now_iso,
                        compacting_now,
                        &mut acp_state_slot,
                    );
                    if !idle_now {
                        *idle_since = None;
                        *worked_since_compaction = true;
                        continue;
                    }

                    // Cheap checks before reading context tokens from disk/statusline.
                    let retry_waiting = retry.get(key).is_some();
                    let command = crate::carry_on_compaction::compact_command(&session);
                    if offline
                        || command.is_none()
                        || in_flight.contains(key)
                        || coordinators::task_wait::holds_awake(&key.0, &key.1)
                        || crate::presentation::session_background_work_detected_at(&session)
                            .is_some()
                        || retry_waiting
                        || failed_until.is_some_and(|until| now < until)
                        || crate::session_self_heal::daemon_lost(&key.0, &key.1)
                        || crate::network_status::session_offline(&session)
                        || crate::accounts::reset_used::waits_at_usage_limit(state, &session)
                    {
                        *idle_since = None;
                        continue;
                    }

                    let tokens = crate::carry_on_compaction::context_tokens_in(
                        &state.paths,
                        repository,
                        &session,
                    );
                    let is_v2 = coordinators::is_coordinator_v2(db, &key);
                    if tokens.is_some_and(|t| t < session_min_tokens) {
                        *dropped_below_threshold = true;
                    }
                    let persisted_at = persisted_last_compacted_ms(db, key);
                    let effective_last = match (*last_compacted_at, persisted_at) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    let cooldown_ok = match effective_last {
                        None => true,
                        Some(at) => {
                            let within_persisted_cooldown =
                                persisted_at.is_some_and(|p| now - p < compact_cooldown_ms());
                            let in_memory_ok = match *last_compacted_at {
                                None => true,
                                Some(mem_at) => {
                                    *worked_since_compaction
                                        && (*dropped_below_threshold
                                            || now - mem_at >= compact_cooldown_ms())
                                }
                            };
                            !within_persisted_cooldown
                                && in_memory_ok
                                && (*dropped_below_threshold || now - at >= compact_cooldown_ms())
                        }
                    };
                    let (Some(command), Some(current_tokens)) =
                        (command, tokens.filter(|t| *t >= session_min_tokens))
                    else {
                        *idle_since = None;
                        continue;
                    };
                    if !cooldown_ok {
                        *idle_since = None;
                        continue;
                    }

                    let overdue_at =
                        session_min_tokens.saturating_add(COORDINATOR_COMPACT_OVERDUE_TOKENS);
                    let required_idle_ms = if is_v2 && current_tokens < overdue_at {
                        opportunistic_idle_ms()
                    } else {
                        compact_idle_ms()
                    };
                    let since = *idle_since.get_or_insert(now);
                    if now - since >= required_idle_ms {
                        entry.phase = CompactPhase::Starting {
                            started_at: now,
                            tokens: current_tokens,
                        };
                        entry.holding = true;
                        set_gate_holding(key, true);
                        starts.push(CompactionStart {
                            coordinator: key.clone(),
                            command,
                            tokens: current_tokens,
                            threshold: session_min_tokens,
                        });
                    }
                }
            }
        }

        starts
    }

    /// Holds the reports of each coordinator that works on a message the user typed, and lets them
    /// go once that turn is over. Runs after `tick`, whose compactions hold them on their own.
    pub(super) fn hold_for_the_user(
        &mut self,
        coordinators: &[coordinators::CoordinatorKeyLifecycle],
        sessions: &mut coordinators::TickSessionCache<'_>,
        now: i64,
    ) {
        for record in coordinators {
            let key = &record.key;
            let waits = coordinators::user_first::holds(
                key,
                || {
                    sessions.get(key).is_some_and(|session| {
                        crate::session_chat_follower::session_chat_hook_working(&session)
                    })
                },
                now,
            );
            if waits {
                let entry = self.entries.entry(key.clone()).or_default();
                entry.user_first = true;
                entry.holding = true;
                set_gate_holding(key, true);
            } else if let Some(entry) = self.entries.get_mut(key) {
                stop_holding_for_the_user(key, entry);
            }
        }
        // A session that is no coordinator any more, but still leads others, keeps its entry.
        for (key, entry) in &mut self.entries {
            if entry.user_first && !coordinators.iter().any(|record| record.key == *key) {
                stop_holding_for_the_user(key, entry);
            }
        }
    }

    fn release_without_compact(&mut self, key: &SessionKey) {
        if let Some(entry) = self.entries.get_mut(key) {
            let (prev_last, prev_worked) = match entry.phase {
                CompactPhase::Idle {
                    last_compacted_at,
                    worked_since_compaction,
                    ..
                } => (last_compacted_at, worked_since_compaction),
                _ => (None, false),
            };
            entry.phase = CompactPhase::Idle {
                idle_since: None,
                last_compacted_at: prev_last,
                worked_since_compaction: prev_worked,
                dropped_below_threshold: false,
                failed_until: None,
                ignore_external_until_cleared: false,
            };
            if entry.holding {
                finish_release(key, entry);
            }
        } else {
            let _ = set_gate_holding(key, false);
        }
    }

    /// Whether `coordinator` is currently compacting (`Starting` or `Compacting`).
    pub(super) fn is_holding(&self, coordinator: &SessionKey) -> bool {
        self.entries
            .get(coordinator)
            .is_some_and(|entry| entry.holding)
    }

    /// Records the arrival sequence of threads whose reports arrived while `coordinator` was
    /// compacting, keeping each thread's earliest arrival sequence.
    pub(super) fn record_queued_threads(
        &mut self,
        coordinator: &SessionKey,
        thread_keys: impl IntoIterator<Item = SessionKey>,
    ) {
        let entry = self.entries.entry(coordinator.clone()).or_default();
        for thread_key in thread_keys {
            entry
                .queued_thread_seqs
                .entry(thread_key)
                .or_insert_with(next_arrival_seq);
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

    /// Takes the released thread arrival sequences and queued notes ready for delivery.
    pub(super) fn take_ready_queue(
        &mut self,
        coordinator: &SessionKey,
    ) -> (HashMap<SessionKey, u64>, Vec<QueuedCoordinatorNote>) {
        let mut recovered = take_recovered_notes(coordinator);
        let Some(entry) = self.entries.get_mut(coordinator) else {
            return (HashMap::new(), recovered);
        };
        let mut notes = std::mem::take(&mut entry.released_notes);
        if !recovered.is_empty() {
            recovered.extend(notes);
            notes = recovered;
        }
        (std::mem::take(&mut entry.released_thread_seqs), notes)
    }

    /// Restores undelivered queued notes and thread arrival order when a delivery round did not
    /// attempt or failed to send them (coordinator closed, back line failed, send failure).
    pub(super) fn restore_ready_queue(
        &mut self,
        coordinator: &SessionKey,
        notes: Vec<QueuedCoordinatorNote>,
        thread_seqs: HashMap<SessionKey, u64>,
    ) {
        if notes.is_empty() && thread_seqs.is_empty() {
            return;
        }
        let entry = self.entries.entry(coordinator.clone()).or_default();
        for (thread_key, seq) in thread_seqs {
            entry
                .released_thread_seqs
                .entry(thread_key)
                .and_modify(|existing| *existing = (*existing).min(seq))
                .or_insert(seq);
        }
        if !notes.is_empty() {
            entry.released_notes.extend(notes);
            entry.released_notes.sort_by_key(|note| note.seq);
        }
    }

    /// Moves a released note onto the thread's new coordinator after adoption. If that coordinator
    /// is compacting, the note enters its compaction gate; otherwise it joins its released queue
    /// (respecting [`MAX_QUEUED_NOTES_PER_COORDINATOR`]).
    pub(super) fn reroute_note(
        &mut self,
        new_coordinator: &SessionKey,
        note: QueuedCoordinatorNote,
    ) {
        match enqueue_note_if_holding(
            new_coordinator,
            note.thread.clone(),
            note.message.clone(),
            note.send_request_id.clone(),
        ) {
            NoteHold::Queued | NoteHold::Full => {}
            NoteHold::NotHolding => {
                let entry = self.entries.entry(new_coordinator.clone()).or_default();
                if entry.released_notes.len() < MAX_QUEUED_NOTES_PER_COORDINATOR {
                    entry.released_notes.push(note);
                    entry.released_notes.sort_by_key(|item| item.seq);
                }
            }
        }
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
                    last_compacted_at: None,
                    worked_since_compaction: false,
                    dropped_below_threshold: false,
                    failed_until: Some(now + compact_cooldown_ms()),
                    ignore_external_until_cleared: false,
                };
                finish_release(coordinator, entry);
            }
        }
    }
}

fn stop_holding_for_the_user(key: &SessionKey, entry: &mut CoordinatorCompactEntry) {
    if std::mem::take(&mut entry.user_first)
        && entry.holding
        && matches!(entry.phase, CompactPhase::Idle { .. })
    {
        finish_release(key, entry);
    }
}

/// Lets go what waited for `key`, unless the user's message still holds it. The notes stay in the
/// gate until then, the one place they are saved, so a restart loses none.
fn finish_release(key: &SessionKey, entry: &mut CoordinatorCompactEntry) {
    if entry.user_first {
        return;
    }
    entry.holding = false;
    let notes = set_gate_holding(key, false);
    for (thread_key, seq) in std::mem::take(&mut entry.queued_thread_seqs) {
        entry
            .released_thread_seqs
            .entry(thread_key)
            .and_modify(|existing| *existing = (*existing).min(seq))
            .or_insert(seq);
    }
    entry.released_notes.extend(notes);
    entry.released_notes.sort_by_key(|note| note.seq);
}

fn log_compact_finished(
    state: &AppState,
    key: &SessionKey,
    before: Option<u64>,
    after: Option<u64>,
    queued_count: usize,
    timed_out: bool,
) {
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
                "afterTokens": after,
                "queuedThreads": queued_count,
                "timedOut": timed_out,
            })),
        },
    );
}

/// Sends the compact command and records what came of it.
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
    let sent = crate::carry_on_compaction::send_compaction(
        &state,
        &coordinator.0,
        &coordinator.1,
        command,
        crate::chat_compactions::COORDINATOR,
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

/// Read the coordinator's ACP channel state at most once per tick, reusing the memoized result.
fn cached_coordinator_acp_state<'a>(
    session: &Value,
    acp_state_slot: &'a mut Option<Option<Value>>,
) -> Option<&'a Value> {
    if acp_state_slot.is_none() {
        let fetched = match (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) {
            (Some(project_id), Some(session_id)) => {
                crate::acp::channel::channel_state(project_id, session_id)
            }
            _ => None,
        };
        *acp_state_slot = Some(fetched);
    }
    acp_state_slot.as_ref().and_then(Option::as_ref)
}

/// Whether the coordinator session is actively compacting right now (CLI screen marker or ACP).
fn coordinator_is_compacting(session: &Value, acp_state_slot: &mut Option<Option<Value>>) -> bool {
    if crate::session_chat_compacting::session_chat_compacting_detected_at(session).is_some() {
        return true;
    }
    cached_coordinator_acp_state(session, acp_state_slot).is_some_and(|acp_state| {
        acp_state.get("compacting").and_then(Value::as_bool) == Some(true)
            || acp_state
                .pointer("/liveActivity/kind")
                .and_then(Value::as_str)
                == Some("compacting")
    })
}

/// Whether the session is compacting right now.
pub(super) fn session_is_compacting(session: &Value) -> bool {
    coordinator_is_compacting(session, &mut None)
}

/// Whether the coordinator session is genuinely idle and safe to compact or receive queued reports.
fn coordinator_is_idle(
    db: &rusqlite::Connection,
    transcript_gates: &mut HashMap<SessionKey, SessionChatTranscriptGate>,
    coordinator: &SessionKey,
    session: &Value,
    now_iso: &str,
    compacting_now: bool,
    acp_state_slot: &mut Option<Option<Value>>,
) -> bool {
    if effective_lifecycle_state(session) != "running" {
        return false;
    }
    if compacting_now {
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
    if cached_coordinator_acp_state(session, acp_state_slot).is_some_and(|acp_state| {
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
        .is_working_local(session)
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compaction_that_ends_while_the_users_message_holds_keeps_the_notes_saved() {
        let key: SessionKey = ("user-first-notes".into(), "coordinator".into());
        let mut entry = CoordinatorCompactEntry {
            holding: true,
            user_first: true,
            ..Default::default()
        };
        set_gate_holding(&key, true);
        let thread = QueuedNoteThread::Local(("user-first-notes".into(), "thread".into()));
        let held =
            enqueue_note_if_holding(&key, thread, "The lake page is in.".into(), "n1".into());
        assert_eq!(held, NoteHold::Queued);

        // The compaction ends; the coordinator still works on the user's message.
        finish_release(&key, &mut entry);
        assert!(entry.holding && is_holding_reports(&key));
        assert!(entry.released_notes.is_empty(), "only the gate is saved");

        entry.user_first = false;
        finish_release(&key, &mut entry);
        assert!(!entry.holding && !compaction_holds(&key));
        assert_eq!(entry.released_notes.len(), 1);
    }
}
