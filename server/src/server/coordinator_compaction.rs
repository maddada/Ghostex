//! Holds what a coordinator's threads send while the coordinator compacts, and hands it over in
//! arrival order once the compaction finished and the coordinator is idle.
//!
//! CDXC:Coordinators 2026-11-29 DECISION:
//! GitHub #810 (12.5.1 triage Q212): User: "actually we can just queue incoming threads while the coordinator is compacting then send them after the compaction is done when the agent is idle".
//! Non-urgent thread reports and notes that arrive while a compaction runs wait here, whoever started it, and go out in true arrival order (capped by COMPACT_MAX_WAIT_MS so a stuck marker never holds reports forever). Urgent reports (Needs you, questions, Blocked) always bypass the queue.
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User, on coordinators compacting at 175K: "no we need to change this i dont know why we have different compaction for coordinator vs regualr please make them work the same". So a coordinator (v1, v2 or a lead) has no size or pause of its own: it compacts when any chat of its agent does, by the agent itself or by the idle pass (session_idle_compaction_sweep.rs). This replaces the sizes and short pauses of #810 and Q1116; only the queue above stays. The idle pass asks here first ([`ask_idle_compaction`]) for a session that has threads, so its command never goes out in the middle of a report's delivery and the queue is on before it does.
//! SEE-ALSO: server/src/server/session_idle_compaction_sweep.rs (when an idle chat compacts), server/src/server/coordinator_runtime/ (supervisor tick and delivery), server/src/server/coordinator_remote_runtime.rs (defers remote thread reports while compacting).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use super::coordinator_runtime::{now_ms, SupervisorMemory};
use super::session_idle_compaction_sweep::IdleCompaction;
use super::*;
use crate::coordinators::{self, SessionKey};
use crate::presentation::effective_lifecycle_state;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;

/// How long a compacting coordinator must stay idle after compaction before queued reports go out.
const COMPACT_FINISH_STABILITY_MS: i64 = 4_000;
/// Grace period after sending `/compact` when no active/compacting state was observed yet.
const COMPACT_START_GRACE_MS: i64 = 10_000;
/// How long an idle compaction waits for the coordinator to be free; the idle pass asks again.
const ASK_LIFE_MS: i64 = 30_000;
/// Hard safety cap on holding reports while waiting for a compaction to finish.
const COMPACT_MAX_WAIT_MS: i64 = 5 * 60_000;

fn finish_stability_ms() -> i64 {
    coordinators::test_scaled(COMPACT_FINISH_STABILITY_MS).max(200)
}

fn start_grace_ms() -> i64 {
    coordinators::test_scaled(COMPACT_START_GRACE_MS).max(500)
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
    /// Idle compactions the idle pass wants, until the supervisor's next tick starts them.
    asked: HashMap<SessionKey, (IdleCompaction, i64)>,
    queued_notes: HashMap<SessionKey, Vec<QueuedCoordinatorNote>>,
}

fn compaction_gate() -> &'static Mutex<CompactionGate> {
    static GATE: OnceLock<Mutex<CompactionGate>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(CompactionGate::default()))
}

/// The idle pass wants this coordinator's or lead's idle chat compacted. The supervisor starts it
/// on its next tick, once nothing is on its way to the chat and with the queue already on.
pub(super) fn ask_idle_compaction(compaction: IdleCompaction) {
    if let Ok(mut gate) = compaction_gate().lock() {
        gate.asked.insert(compaction.key(), (compaction, now_ms()));
    }
}

fn take_asked(coordinator: &SessionKey, now: i64) -> Option<IdleCompaction> {
    let (compaction, asked_at) = compaction_gate().lock().ok()?.asked.remove(coordinator)?;
    (now - asked_at < ASK_LIFE_MS).then_some(compaction)
}

/// Whether `coordinator` is currently holding incoming thread reports because compaction is running.
pub(crate) fn is_holding_reports(coordinator: &SessionKey) -> bool {
    compaction_gate()
        .lock()
        .ok()
        .is_some_and(|gate| gate.holding.contains(coordinator))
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
        gate.asked
            .retain(|key, _| active_coordinators.contains(key));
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
        /// Set when a compaction hit `max_wait_ms()` while its compacting marker was still stuck on
        /// screen; clears once the marker disappears so it does not re-enter at once.
        ignore_marker_until_cleared: bool,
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

impl CompactPhase {
    const IDLE: Self = Self::Idle {
        ignore_marker_until_cleared: false,
    };
}

impl Default for CompactPhase {
    fn default() -> Self {
        Self::IDLE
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
    /// True only while compaction is actually running (`Starting` or `Compacting`).
    holding: bool,
}

/// Per-coordinator compaction state owned by `SupervisorMemory`.
#[derive(Default)]
pub(super) struct CoordinatorCompactionTracker {
    entries: HashMap<SessionKey, CoordinatorCompactEntry>,
}

impl CoordinatorCompactionTracker {
    /// Evaluates every coordinator on this tick: starts the idle compactions the idle pass asked
    /// for, notices the ones the agent or the user started, and releases the queued reports once a
    /// compaction is done and the coordinator is idle.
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
        offline: bool,
        now: i64,
        now_iso: &str,
    ) -> Vec<IdleCompaction> {
        let mut tracked: Vec<coordinators::CoordinatorKeyLifecycle> = coordinators.to_vec();
        let mut active_keys: HashSet<SessionKey> = tracked
            .iter()
            .map(|coordinator| coordinator.key.clone())
            .collect();
        // Active leads (local or remote workers) share the same report-holding gate.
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
        self.entries.retain(|key, _| active_keys.contains(key));
        sync_gate_pruned(&active_keys);
        if tracked.is_empty() {
            return Vec::new();
        }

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

            // The ACP channel state is read at most once per coordinator per tick and reused across
            // the compaction and idle checks.
            let mut acp_state_slot: Option<Option<Value>> = None;
            let entry = self.entries.entry(key.clone()).or_default();

            // Refresh any lingering screen-owned compacting marker while we are watching a
            // compacting coordinator so completion is noticed even when nobody has its chat open.
            let refresh_session = matches!(entry.phase, CompactPhase::Compacting { .. });
            if refresh_session
                && crate::session_chat_compacting::session_chat_compacting_detected_at(&session)
                    .is_some()
            {
                crate::session_chat_compacting::refresh_compacting_marker_from_screen(
                    state, &session,
                );
            }
            let session = if refresh_session {
                sessions.invalidate(key);
                sessions.get(key).unwrap_or(session)
            } else {
                session
            };

            let compacting_now = coordinator_is_compacting(&session, &mut acp_state_slot);

            // Never hold while Idle (only Starting and Compacting hold reports).
            if entry.holding && matches!(entry.phase, CompactPhase::Idle { .. }) {
                finish_release(key, entry);
            }

            match &mut entry.phase {
                CompactPhase::Starting { started_at, .. } => {
                    // Safety valve if the spawned task somehow never called back.
                    if now - *started_at >= max_wait_ms() {
                        entry.phase = CompactPhase::Idle {
                            ignore_marker_until_cleared: compacting_now,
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
                            ignore_marker_until_cleared: compacting_now,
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
                            entry.phase = CompactPhase::IDLE;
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
                    ignore_marker_until_cleared,
                } => {
                    let asked = take_asked(key, now);
                    // A compaction the idle pass did not start (the agent's own or a /compact): hold
                    // incoming non-urgent reports until it finishes and the coordinator is idle.
                    if compacting_now {
                        if !*ignore_marker_until_cleared {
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
                    *ignore_marker_until_cleared = false;

                    let Some(compaction) = asked else {
                        continue;
                    };
                    // Something is on its way to the chat, or it works again: it is not idle any
                    // more, and the idle pass asks again if it still is.
                    if offline
                        || in_flight.contains(key)
                        || !coordinator_is_idle(
                            db,
                            transcript_gates,
                            key,
                            &session,
                            now_iso,
                            compacting_now,
                            &mut acp_state_slot,
                        )
                    {
                        continue;
                    }
                    entry.phase = CompactPhase::Starting {
                        started_at: now,
                        tokens: compaction.tokens,
                    };
                    entry.holding = true;
                    set_gate_holding(key, true);
                    starts.push(compaction);
                }
            }
        }

        starts
    }

    fn release_without_compact(&mut self, key: &SessionKey) {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.phase = CompactPhase::IDLE;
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
    pub(super) fn note_start_result(&mut self, coordinator: &SessionKey, sent: bool, now: i64) {
        let Some(entry) = self.entries.get_mut(coordinator) else {
            let _ = set_gate_holding(coordinator, false);
            return;
        };
        let tokens = match entry.phase {
            CompactPhase::Starting { tokens, .. } => Some(tokens),
            _ => return,
        };
        if sent {
            entry.phase = CompactPhase::Compacting {
                initiated_by_ghostex: true,
                started_at: now,
                before_tokens: tokens,
                saw_active: false,
                settled_idle_since: None,
            };
            entry.holding = true;
            set_gate_holding(coordinator, true);
        } else {
            entry.phase = CompactPhase::IDLE;
            finish_release(coordinator, entry);
        }
    }
}

fn finish_release(key: &SessionKey, entry: &mut CoordinatorCompactEntry) {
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
            event: "coordinatorCompactFinished".to_string(),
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

/// Sends the idle pass's compact command to a coordinator and records what came of it.
pub(super) async fn run_coordinator_compaction(
    state: Arc<AppState>,
    memory: Arc<Mutex<SupervisorMemory>>,
    start: IdleCompaction,
) {
    let coordinator = start.key();
    let sent = super::session_idle_compaction_sweep::send(&state, &start).await;
    if let Ok(mut memory) = memory.lock() {
        memory
            .compactions
            .note_start_result(&coordinator, sent, now_ms());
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
        .is_working(session)
    {
        return false;
    }
    true
}
