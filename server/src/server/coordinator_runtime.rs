//! The coordinator supervisor: every two seconds it looks at every open thread and tells its
//! coordinator when the thread finished a turn, started waiting on an answer, or was closed.
//! Also the HTTP glue for the coordinator endpoints and coordinator creation.
//!
//! CDXC:Coordinators 2026-09-30 WHY:
//! firstmate's lesson: supervision must cost the coordinator nothing until something needs it. gxserver already knows every thread's state from agent hooks, so it watches and the coordinator only wakes for a report; the coordinator never polls, sleeps or runs `wait-for-text`. A report is marked delivered only after the send succeeded, so a restart or a coordinator busy with a question card delays a report but never loses or repeats it.
//! SEE-ALSO: server/src/coordinators/ (records, states, report text), server/src/delayed_sends.rs (the same stability-window idea for one watched agent).

use super::*;

use crate::coordinators::{
    self, agent_message, classify_thread_session, clear_thread_pending_message,
    record_thread_report, report_body, set_thread_observed_working, set_thread_resolved,
    MessageSender, SessionKey, ThreadProgress, ThreadRecord, ThreadReport, ThreadState,
};
use crate::presentation::effective_lifecycle_state;
use crate::session_chat_queue_runtime::SessionChatTranscriptGate;

use super::coordinator_compaction::{
    enqueue_note_if_holding, run_coordinator_compaction, CompactionStart,
    CoordinatorCompactionTracker, NoteHold, QueuedCoordinatorNote, QueuedNoteThread,
};
use super::coordinator_report_retry::{
    announce_round, clear_retry, init_report_retry, pause_for_outage, pause_for_usage_limit,
    record_failed_round, waits_for_retry, FailureStreak,
};

const TICK: Duration = Duration::from_secs(2);
/// A thread must stay out of work this long before its turn counts as finished: hooks and title
/// observation can dip between tool calls.
const FINISH_STABILITY_MS: i64 = 4_000;
/// Waits after a failed delivery, doubled per failure up to the last value.
pub(super) const RETRY_DELAYS_MS: [i64; 4] = [10_000, 20_000, 40_000, 60_000];
/// A message handed to a thread is reported undelivered only once it is this old...
pub(super) const UNDELIVERED_MIN_AGE_MS: i64 = 60_000;
/// ...and the thread has sat idle without it this long: a busy thread takes a message typed during
/// its turn at its next input boundary, and a starting one once its input box appears.
pub(super) const UNDELIVERED_IDLE_MS: i64 = 20_000;
/// How often one thread's transcript is read for a pending message.
const DELIVERY_CHECK_EVERY_MS: i64 = 6_000;
/// How long an open thread's session stays closed before it is reported closed and marked done.
const CLOSED_GRACE_MS: i64 = 60_000;

#[derive(Default)]
pub(super) struct SupervisorMemory {
    /// When each thread was first seen out of work since it last worked.
    not_working_since: HashMap<SessionKey, i64>,
    /// When each open thread's session was first seen closed (`CLOSED_GRACE_MS`).
    stopped_since: HashMap<SessionKey, i64>,
    /// Coordinators with a delivery running right now.
    in_flight: HashSet<SessionKey>,
    /// Each coordinator's run of failed deliveries.
    retry: HashMap<SessionKey, FailureStreak>,
    transcript_gates: HashMap<SessionKey, SessionChatTranscriptGate>,
    /// Transcript gates for coordinator sessions themselves (kept separate from open thread keys).
    coordinator_transcript_gates: HashMap<SessionKey, SessionChatTranscriptGate>,
    /// Each thread's transcript file, resolved once for the pending-message check.
    transcript_paths: HashMap<SessionKey, coordinators::ThreadTranscriptPath>,
    /// When each thread's pending message was last looked for in its transcript.
    delivery_checked_at: HashMap<SessionKey, i64>,
    /// Since when a thread has been idle without its pending message (sent at, since).
    undelivered_idle_since: HashMap<SessionKey, (String, i64)>,
    /// The `sendRequestId` of each report still waiting to reach its coordinator, by coordinator
    /// and report text, so a retried report is the same send to gxserver's send ledger.
    report_send_ids: HashMap<(SessionKey, String), String>,
    /// Empryo coordinators: when their role was last checked, and how often it was typed again.
    empryo_roles: HashMap<SessionKey, EmpryoRoleCheck>,
    /// Each working thread's output clock, for its "no new output" report (coordinators/stall.rs).
    stalls: HashMap<SessionKey, coordinators::StallWatch>,
    /// Each idle thread's clock, for its "idle though a background job waits" report
    /// (coordinators/idle_wait.rs).
    idle_waits: HashMap<SessionKey, coordinators::IdleWatch>,
    /// When each working thread's transcript was last read for the line it is on.
    activity_read_at: HashMap<SessionKey, i64>,
    /// What each open thread's transcript last said about its newest turn.
    turns: HashMap<SessionKey, TurnReading>,
    /// In-between no-result thread reports held until the thread's next real report, close, or
    /// long idle (GitHub #809, coordinators/held_reports.rs).
    held_reports: HashMap<SessionKey, Vec<coordinators::HeldThreadReport>>,
    /// Monotonic version of `held_reports` so concurrent delivery tasks never overwrite a newer
    /// persisted snapshot with an older one.
    held_reports_version: u64,
    /// Finished turn replies saved while a thread's coordinator was compacting so a later turn
    /// before compaction finishes cannot replace and lose an earlier queued turn's report
    /// (GitHub #810).
    compaction_queued_replies: HashMap<SessionKey, Vec<String>>,
    /// Automatic compaction state and queued report order per coordinator (GitHub #810,
    /// server/coordinator_compaction.rs).
    pub(super) compactions: CoordinatorCompactionTracker,
    /// The outage the supervisor is holding through (since when this computer is offline).
    offline_since: Option<i64>,
    /// Coordinators whose threads were working, or whose reports waited, during that outage.
    held_coordinators: HashSet<SessionKey>,
    /// The one line each of them gets once the network is back, until it is delivered.
    back_lines: HashMap<SessionKey, String>,
}

/// Follows the network for the supervisor: true while this computer is offline. When it comes
/// back, every coordinator held meanwhile is owed one line saying so.
///
/// CDXC:OfflineHold 2026-11-07 WHY:
/// During the 2026-11-07 outage one thread was nudged and reported to its coordinator 9 times, none of which could help. While offline, the threads' clocks are held (stall.rs, idle_wait.rs) and nothing is typed into a coordinator, whose agent could not answer either; reports are worked out from the threads' states on every tick, so a held one goes out once the network is back. Each held coordinator then hears once, not once per thread per round.
fn follow_network(memory: &mut SupervisorMemory, offline_since: Option<i64>, now: i64) -> bool {
    match (memory.offline_since, offline_since) {
        (_, Some(since)) => {
            memory.offline_since = Some(since);
            true
        }
        (Some(since), None) => {
            memory.offline_since = None;
            let line = back_line(since, now);
            for coordinator in std::mem::take(&mut memory.held_coordinators) {
                memory.back_lines.insert(coordinator, line.clone());
            }
            false
        }
        (None, None) => false,
    }
}

/// The line a held coordinator gets when the network is back.
fn back_line(offline_since: i64, back_at: i64) -> String {
    format!(
        "Ghostex: this computer was offline from {} to {} ({}). Nudges and not-moving reports for your threads were held meanwhile; their clocks start again now, and any held reports follow.",
        crate::network_status::local_clock(offline_since),
        crate::network_status::local_clock(back_at),
        crate::network_status::outage_length(back_at - offline_since),
    )
}

/// How often a working thread's transcript is read for the line it is on (the board's Moving row).
const ACTIVITY_READ_EVERY_MS: i64 = 6_000;
/// How many of a transcript's newest messages are read for a thread's newest turn and words.
const TURN_TAIL_MESSAGES: usize = 24;

/// What a thread's transcript says about its newest turn.
#[derive(Clone, Debug, Default)]
struct TurnReading {
    /// The newest turn has not ended.
    open: bool,
    /// When the newest turn started (ms), while it is open.
    started_ms: Option<i64>,
    /// Its newest assistant words in that turn (the last turn's when it ended).
    last_words: Option<String>,
    /// Timestamp (ms) of the assistant message that produced `last_words`.
    last_words_ms: Option<i64>,
    /// What started the open turn, in a few words, for a turn with no words of its own yet.
    started_by: Option<String>,
    /// The newest prompt it took is Ghostex's stall nudge: with the turn ended, it answered the
    /// nudge and nothing new came after.
    answered_stall_nudge: bool,
}

/// BLOCKING (a transcript tail read, only when the file changed since the last one).
fn read_turn(gate: &mut SessionChatTranscriptGate, session: &Value) -> TurnReading {
    use crate::session_chat::{SessionChatBlock, SessionChatRole, SessionChatTurnLifecycleState};
    let Some(tail) = gate.tail(session, TURN_TAIL_MESSAGES) else {
        return TurnReading::default();
    };
    let open = tail
        .lifecycle
        .as_ref()
        .is_some_and(|lifecycle| lifecycle.state == SessionChatTurnLifecycleState::Working);
    let started_ms = tail
        .lifecycle
        .as_ref()
        .filter(|_| open)
        .and_then(|lifecycle| lifecycle.timestamp);
    let (last_words, last_words_ms) = tail
        .messages
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::Assistant && !message.queued)
        .filter(|message| {
            started_ms.is_none_or(|started| message.timestamp.is_none_or(|at| at >= started))
        })
        .find_map(|message| {
            let text = message
                .blocks
                .iter()
                .filter_map(|block| match block {
                    SessionChatBlock::Text { text } => Some(text.trim()),
                    _ => None,
                })
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (!text.is_empty()).then_some((text, message.timestamp))
        })
        .map_or((None, None), |(text, ts)| (Some(text), ts));
    let started_by = started_ms.and_then(|started| {
        let prompt = tail
            .messages
            .iter()
            .rev()
            .filter(|message| message.role == SessionChatRole::User)
            .find(|message| message.timestamp.is_some_and(|at| at >= started))?;
        let text = prompt.blocks.iter().find_map(|block| match block {
            SessionChatBlock::Text { text } if !text.trim().is_empty() => Some(text.trim()),
            _ => None,
        })?;
        Some(if text.contains("<task-notification>") {
            "Reading a background job's result".to_string()
        } else {
            let line = text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && !line.starts_with('<'))
                .unwrap_or_default();
            format!("Picked up: {}", coordinators::report_headline(line, 120))
        })
    });
    let answered_stall_nudge = !open
        && tail
            .messages
            .iter()
            .rev()
            .filter(|message| message.role == SessionChatRole::User && !message.queued)
            .filter(|message| {
                !message
                    .blocks
                    .iter()
                    .any(|block| matches!(block, SessionChatBlock::ToolResult { .. }))
            })
            .find_map(|message| {
                message.blocks.iter().find_map(|block| match block {
                    SessionChatBlock::Text { text } if !text.trim().is_empty() => Some(text),
                    _ => None,
                })
            })
            .is_some_and(|text| coordinators::is_stall_nudge_text(text));
    TurnReading {
        open,
        started_ms,
        last_words,
        last_words_ms,
        started_by,
        answered_stall_nudge,
    }
}

enum ReportKind {
    /// Its turn ended; `cut_off` when it went to sleep (or its agent stopped) mid-turn instead.
    Finished {
        cut_off: bool,
    },
    Waiting {
        key: String,
        summary: String,
    },
    Closed,
    Undelivered {
        sent_at: String,
        excerpt: String,
        evidence: Option<String>,
    },
    /// Working with no new output (coordinators/stall.rs): the first round nudges the thread.
    Stalled {
        due: coordinators::StallDue,
    },
    /// Idle although a background job waits for it (coordinators/idle_wait.rs): the first round
    /// nudges the thread.
    IdleWaiting {
        due: coordinators::IdleDue,
    },
    /// Its session stopped unexpectedly and was restarted, or could not be (session_self_heal.rs).
    SelfHeal {
        report: crate::session_self_heal::HealReport,
    },
    /// Held in-between update(s) flushed because the thread stayed idle with no follow-up turn
    /// (GitHub #809, coordinators/held_reports.rs).
    HeldIdleFlush,
}

struct PendingReport {
    thread: ThreadRecord,
    kind: ReportKind,
    sender: MessageSender,
    session: Option<Value>,
}

enum DeliveryItem {
    Note(QueuedCoordinatorNote),
    Report { seq: u64, report: PendingReport },
}

impl DeliveryItem {
    fn seq(&self) -> u64 {
        match self {
            Self::Note(note) => note.seq,
            Self::Report { seq, .. } => *seq,
        }
    }
}

/// How long a resumed-after-limit thread waits to coalesce with sibling threads resuming at the
/// same reset so the coordinator gets one grouped message instead of one per thread.
const LIMIT_RESUME_COALESCE_MS: i64 = 3_000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ResumedThreadNotice {
    key: SessionKey,
    title: String,
    global_ref: String,
}

#[derive(Clone, Debug)]
struct PendingLimitResume {
    first_at: i64,
    threads: Vec<ResumedThreadNotice>,
}

fn pending_limit_resumes(
) -> &'static std::sync::OnceLock<Mutex<HashMap<SessionKey, PendingLimitResume>>> {
    static PENDING: std::sync::OnceLock<Mutex<HashMap<SessionKey, PendingLimitResume>>> =
        std::sync::OnceLock::new();
    &PENDING
}

fn limit_resumes_map() -> &'static Mutex<HashMap<SessionKey, PendingLimitResume>> {
    pending_limit_resumes().get_or_init(|| Mutex::new(HashMap::new()))
}

/// Records that an open coordinator thread resumed automatically after its usage limit reset, so
/// its coordinator hears once (grouped if several threads resume together) as soon as the
/// coordinator can receive messages.
pub(crate) fn note_thread_resumed_after_limit(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
) {
    let (Some(project_id), Some(session_id)) =
        (session["projectId"].as_str(), session["sessionId"].as_str())
    else {
        return;
    };
    let Ok(Some(thread)) = coordinators::read_thread(db, project_id, session_id) else {
        return;
    };
    if thread.is_resolved() || thread.closed_with_coordinator_at.is_some() {
        return;
    }
    let coordinator = thread.coordinator_key();
    let title = session["title"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("Thread")
        .to_string();
    let global_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        project_id,
        session_id,
    );
    let entry = ResumedThreadNotice {
        key: (project_id.to_string(), session_id.to_string()),
        title,
        global_ref,
    };
    if let Ok(mut pending) = limit_resumes_map().lock() {
        let batch = pending
            .entry(coordinator.clone())
            .or_insert_with(|| PendingLimitResume {
                first_at: now_ms(),
                threads: Vec::new(),
            });
        if !batch
            .threads
            .iter()
            .any(|existing| existing.key == entry.key)
        {
            batch.threads.push(entry);
        }
    }
    crate::server::request_report_retry(&coordinator);
}

fn format_limit_resume_line(threads: &[ResumedThreadNotice]) -> String {
    match threads {
        [only] => format!(
            "Ghostex: your thread \"{}\" ({}) resumed after the usage-limit reset and is working again. Its report will arrive when it finishes.",
            only.title, only.global_ref,
        ),
        many => {
            let list = many
                .iter()
                .map(|thread| format!("\"{}\" ({})", thread.title, thread.global_ref))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "Ghostex: {} of your threads resumed after the usage-limit reset and are working again: {}. Their reports will arrive when they finish.",
                many.len(),
                list,
            )
        }
    }
}

enum NoteOwner {
    SameCoordinator,
    MovedTo(SessionKey),
    UnownedOrResolved,
    DbError,
}

fn live_note_owner(
    db: &rusqlite::Connection,
    thread: &QueuedNoteThread,
    expected: &SessionKey,
) -> NoteOwner {
    let current = match thread {
        QueuedNoteThread::Local((project_id, session_id)) => {
            match coordinators::read_thread(db, project_id, session_id) {
                Ok(Some(row)) if !row.is_resolved() && row.closed_with_coordinator_at.is_none() => {
                    Some(row.coordinator_key())
                }
                Ok(_) => None,
                Err(_) => return NoteOwner::DbError,
            }
        }
        QueuedNoteThread::Remote(key) => match coordinators::read_remote_thread(db, key) {
            Ok(Some(row)) if row.resolved_at.is_none() => Some(row.coordinator_key()),
            Ok(_) => None,
            Err(_) => return NoteOwner::DbError,
        },
    };
    match current {
        Some(owner) if owner == *expected => NoteOwner::SameCoordinator,
        Some(owner) => NoteOwner::MovedTo(owner),
        None => NoteOwner::UnownedOrResolved,
    }
}

fn ready_limit_resume_lines(
    db: &rusqlite::Connection,
    now: i64,
) -> HashMap<SessionKey, Vec<ResumedThreadNotice>> {
    let wait_ms = coordinators::test_scaled(LIMIT_RESUME_COALESCE_MS);
    let thread_keys: Vec<SessionKey> = {
        let Ok(pending) = limit_resumes_map().lock() else {
            return HashMap::new();
        };
        if pending.is_empty() {
            return HashMap::new();
        }
        let mut keys = Vec::new();
        for batch in pending.values() {
            for thread in &batch.threads {
                if !keys.contains(&thread.key) {
                    keys.push(thread.key.clone());
                }
            }
        }
        keys
    };
    // Re-check live thread ownership outside the mutex so SQLite I/O never blocks other callers.
    let mut owners: HashMap<SessionKey, Option<SessionKey>> = HashMap::new();
    for key in thread_keys {
        if let Ok(record) = coordinators::read_thread(db, &key.0, &key.1) {
            let live_owner = record
                .filter(|row| !row.is_resolved() && row.closed_with_coordinator_at.is_none())
                .map(|row| row.coordinator_key());
            owners.insert(key, live_owner);
        }
    }
    let Ok(mut pending) = limit_resumes_map().lock() else {
        return HashMap::new();
    };
    let mut moved: Vec<(SessionKey, i64, ResumedThreadNotice)> = Vec::new();
    for (bucket_coord, batch) in pending.iter_mut() {
        let first_at = batch.first_at;
        let mut kept = Vec::with_capacity(batch.threads.len());
        for notice in std::mem::take(&mut batch.threads) {
            match owners.get(&notice.key) {
                Some(Some(owner)) if owner == bucket_coord => kept.push(notice),
                Some(Some(owner)) => moved.push((owner.clone(), first_at, notice)),
                Some(None) => {}
                None => kept.push(notice),
            }
        }
        batch.threads = kept;
    }
    for (new_coord, first_at, notice) in moved {
        let batch = pending
            .entry(new_coord)
            .or_insert_with(|| PendingLimitResume {
                first_at,
                threads: Vec::new(),
            });
        batch.first_at = batch.first_at.min(first_at);
        if !batch
            .threads
            .iter()
            .any(|existing| existing.key == notice.key)
        {
            batch.threads.push(notice);
        }
    }
    pending.retain(|_, batch| !batch.threads.is_empty());
    pending
        .iter()
        .filter(|(_, batch)| !batch.threads.is_empty() && now - batch.first_at >= wait_ms)
        .map(|(coordinator, batch)| (coordinator.clone(), batch.threads.clone()))
        .collect()
}

fn requeue_limit_resume_threads(moved: Vec<(SessionKey, ResumedThreadNotice)>, now: i64) {
    let mut wake_coords = Vec::new();
    if let Ok(mut pending) = limit_resumes_map().lock() {
        for (new_coord, notice) in moved {
            let batch = pending
                .entry(new_coord.clone())
                .or_insert_with(|| PendingLimitResume {
                    first_at: now,
                    threads: Vec::new(),
                });
            if !batch
                .threads
                .iter()
                .any(|existing| existing.key == notice.key)
            {
                batch.threads.push(notice);
            }
            if !wake_coords.contains(&new_coord) {
                wake_coords.push(new_coord);
            }
        }
    }
    for coord in wake_coords {
        crate::server::request_report_retry(&coord);
    }
}

fn ack_limit_resume_threads(coordinator: &SessionKey, delivered_keys: &[SessionKey]) {
    if let Ok(mut pending) = limit_resumes_map().lock() {
        let remove_entry = if let Some(batch) = pending.get_mut(coordinator) {
            batch
                .threads
                .retain(|thread| !delivered_keys.contains(&thread.key));
            batch.threads.is_empty()
        } else {
            false
        };
        if remove_entry {
            pending.remove(coordinator);
        }
    }
}

struct Delivery {
    coordinator: SessionKey,
    /// Reports and queued thread notes interleaved in true arrival order.
    items: Vec<DeliveryItem>,
    /// The network is back: said first (`follow_network`).
    back_line: Option<String>,
    /// Threads that resumed automatically after a usage-limit reset: said once per burst.
    limit_resume_threads: Vec<ResumedThreadNotice>,
    /// Q1115: true when this round drains queued updates released after compaction on a
    /// Coordinator v2, so 2+ wake-worthy `Note` / `Finished` updates go out as one combined turn.
    batch_post_compaction: bool,
}

/// One pending async wake or worker scope-update message enqueued synchronously from an HTTP
/// handler (`item delivered`, `item drop`, non-worker `item done`, `item scope`) and dispatched
/// on the supervisor loop's next tick.
#[derive(Clone, Debug)]
struct PendingActiveSend {
    target: SessionKey,
    remote_server_id: Option<String>,
    message: String,
    request_id: String,
    /// Optional `(coord, item_number, thread_key, scope_version)` recorded once delivered.
    scope_sync: Option<(SessionKey, i64, String, u32)>,
}

fn pending_active_sends() -> &'static Mutex<Vec<PendingActiveSend>> {
    static QUEUE: std::sync::OnceLock<Mutex<Vec<PendingActiveSend>>> = std::sync::OnceLock::new();
    QUEUE.get_or_init(|| Mutex::new(Vec::new()))
}

fn enqueue_active_send(item: PendingActiveSend) {
    if let Ok(mut q) = pending_active_sends().lock() {
        if q.len() < 128
            && !q
                .iter()
                .any(|existing| existing.request_id == item.request_id)
        {
            q.push(item);
        }
    }
}

/// Fires any confirmed `AfterApproval` standing rules for the v2 coordinator owning
/// `(project_id, session_id)` (either directly or as a linked worker thread), used when the owner
/// answers a Live page (`visual_pages/answers.rs`) or an Inbox/needs-you question
/// (`session_needs_you/api.rs`, W218 review M1).
pub(crate) fn notify_after_approval_for_session(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    subject_ref: &str,
    subject_title: &str,
) -> bool {
    let coord_key = if coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some()
    {
        (project_id.to_string(), session_id.to_string())
    } else if let Ok(Some(thread)) = coordinators::read_thread(db, project_id, session_id) {
        thread.coordinator_key()
    } else {
        return false;
    };
    if !coordinators::is_coordinator_v2(db, &coord_key) {
        return false;
    }
    let Some(live_target) = resolve_live_report_target_with_db(state, db, &coord_key) else {
        return false;
    };
    let clean_ref = subject_ref.trim();
    let clean_title = subject_title.trim();
    let Some(block) = coordinators::standing_rules::matching_wakeup_block(
        db,
        &coord_key,
        coordinators::RuleTrigger::AfterApproval,
        (!clean_ref.is_empty()).then_some(clean_ref),
        (!clean_title.is_empty()).then_some(clean_title),
        None,
    ) else {
        return false;
    };
    let req_suffix = if clean_ref.is_empty() {
        now_ms().to_string()
    } else {
        clean_ref.to_string()
    };
    enqueue_active_send(PendingActiveSend {
        target: live_target,
        remote_server_id: None,
        message: block,
        request_id: format!("rule-after-approval:{req_suffix}"),
        scope_sync: None,
    });
    true
}

fn take_pending_active_sends() -> Vec<PendingActiveSend> {
    pending_active_sends()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

fn active_pipeline_sweep_due(now: i64) -> bool {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_SWEEP_MS: AtomicI64 = AtomicI64::new(0);
    let interval_ms = (coordinators::unowned_pipeline_wake_ms() / 4).clamp(1_000, 30_000);
    let prev = LAST_SWEEP_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < interval_ms {
        return false;
    }
    LAST_SWEEP_MS
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

/// Runs coordinator state hygiene once per hour (5m after startup on first pass): archives
/// finished items > 7d, prunes `coordinatorItemOutcome` and stale `sessionReadGrants` > 7d, and
/// persists expired `--until`/`--for-release` memory pruning (Q1130, Q1131).
fn coordinator_hygiene_sweep_due(now: i64) -> bool {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_HYGIENE_MS: AtomicI64 = AtomicI64::new(0);
    const HYGIENE_INTERVAL_MS: i64 = 60 * 60 * 1_000;
    let prev = LAST_HYGIENE_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < HYGIENE_INTERVAL_MS {
        return false;
    }
    LAST_HYGIENE_MS
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

fn run_coordinator_hygiene_sweep(db: &rusqlite::Connection) {
    if let Ok(records) = coordinators::list_coordinators(db) {
        for coord in records {
            let key = coord.key();
            let _ = coordinators::prune(db, &key);
            // `read_coordinator` / `list_coordinators` already drops expired `--until` /
            // `--for-release` entries in memory; persist the pruned list if stored JSON still
            // holds expired entries.
            if let Ok(raw_json) = db.query_row(
                "SELECT memoryJson FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
                rusqlite::params![key.0, key.1],
                |row| row.get::<_, String>(0),
            ) {
                let stored_count = serde_json::from_str::<Value>(&raw_json)
                    .ok()
                    .and_then(|v| v.as_array().map(Vec::len))
                    .unwrap_or(0);
                if stored_count > coord.memory.len() {
                    let _ = coordinators::write_coordinator(db, &coord);
                }
            }
        }
    }
    coordinators::prune_orphaned_item_outcome_rows(db);
    coordinators::prune_stale_read_grants(db, 7);
}

/// Heuristic + explicit opt-in guard so long-lived reusable threads (installers, rebuilds, CI
/// watchers, or threads reused across multiple finished items) stay open when an item finishes
/// (Q1131).
fn is_reusable_thread(
    title: &str,
    task: &str,
    finished_item_count: usize,
    runtime_settings: Option<&Value>,
) -> bool {
    if runtime_settings
        .and_then(|rt| rt.get("reusableThread"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    if finished_item_count >= 2 {
        return true;
    }
    let lower_title = title.to_ascii_lowercase();
    let lower_task = task.to_ascii_lowercase();
    [
        "rebuild",
        "installer",
        "reusable",
        "keep open",
        "keep-open",
        "put test build",
        "brief-mac-rebuild",
    ]
    .iter()
    .any(|kw| lower_title.contains(kw) || lower_task.contains(kw))
}

/// Auto-resolves attached local and remote threads when their last active work item finishes,
/// skipping reusable/pinned threads, active threads, coordinators, and threads with unanswered
/// asks or unshown coming pages (CDXC:Coordinators 2026-12-23 Q1131 `auto-resolve-plus-prune`).
fn auto_resolve_finished_item_threads(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coord_key: &SessionKey,
    finished_item_ref: &str,
    changed_sessions: &mut Vec<SessionKey>,
) {
    let Ok(all_items) = coordinators::list_work_items(db, coord_key) else {
        return;
    };
    let Some(finished_item) = all_items
        .iter()
        .find(|item| item.reference().eq_ignore_ascii_case(finished_item_ref))
    else {
        return;
    };
    if finished_item.threads.is_empty() {
        return;
    }
    let now = crate::presentation::now_iso();
    for wt in &finished_item.threads {
        let matches_wt = |other: &coordinators::WorkThread| {
            other.server_id == wt.server_id
                && other.project_id == wt.project_id
                && other.session_id == wt.session_id
        };
        let has_other_open_item = all_items.iter().any(|item| {
            !item.reference().eq_ignore_ascii_case(finished_item_ref)
                && item.dropped_at.is_none()
                && item.finished_at.is_none()
                && item.status != "finished"
                && item.threads.iter().any(&matches_wt)
        });
        if has_other_open_item {
            continue;
        }
        let finished_count = all_items
            .iter()
            .filter(|item| {
                item.dropped_at.is_none()
                    && (item.finished_at.is_some() || item.status == "finished")
                    && item.threads.iter().any(&matches_wt)
            })
            .count();

        if wt.server_id.is_empty() {
            let tkey = (wt.project_id.clone(), wt.session_id.clone());
            if tkey == *coord_key {
                continue;
            }
            if coordinators::read_coordinator(db, &tkey.0, &tkey.1)
                .ok()
                .flatten()
                .is_some()
            {
                continue;
            }
            let Ok(Some(thread)) = coordinators::read_thread(db, &tkey.0, &tkey.1) else {
                continue;
            };
            if thread.is_resolved() || thread.coordinator_key() != *coord_key {
                continue;
            }
            let has_open_thread_ask = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.asks.iter().any(|ask| {
                        ask.is_open()
                            && !ask.withdrawn
                            && ask.from_thread.as_ref().is_some_and(&matches_wt)
                    })
            });
            if has_open_thread_ask
                || coordinators::unshown_page_title_for_thread(db, coord_key, &tkey).is_some()
            {
                continue;
            }
            let session = repository.get_session(&tkey.0, &tkey.1).ok().flatten();
            let title = session
                .as_ref()
                .map(coordinators::session_title_of)
                .unwrap_or_default();
            let runtime = session.as_ref().and_then(|s| s.get("runtimeSettings"));
            if is_reusable_thread(&title, &thread.task, finished_count, runtime) {
                continue;
            }
            let live_state = coordinators::classify_thread_live(
                session.as_ref(),
                ThreadProgress::of(&thread),
                &now,
            );
            let agent_exited = session
                .as_ref()
                .and_then(|s| s.pointer("/runtimeSettings/agentActivity/reason"))
                .and_then(Value::as_str)
                == Some("agentExited");
            if live_state == ThreadState::Working
                || (live_state == ThreadState::Waiting && !agent_exited)
            {
                continue;
            }
            if set_thread_resolved(db, &tkey.0, &tkey.1, true).unwrap_or(false) {
                coordinators::clear_read_grants(db, &tkey.0, &tkey.1);
                if !changed_sessions.contains(&tkey) {
                    changed_sessions.push(tkey);
                }
            }
        } else {
            let rkey = (
                wt.server_id.clone(),
                wt.project_id.clone(),
                wt.session_id.clone(),
            );
            let Ok(Some(remote)) = coordinators::read_remote_thread(db, &rkey) else {
                continue;
            };
            if remote.resolved_at.is_some() || remote.coordinator_key() != *coord_key {
                continue;
            }
            let has_open_thread_ask = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.asks.iter().any(|ask| {
                        ask.is_open()
                            && !ask.withdrawn
                            && ask.from_thread.as_ref().is_some_and(&matches_wt)
                    })
            });
            if has_open_thread_ask {
                continue;
            }
            if is_reusable_thread(&remote.title, &remote.task, finished_count, None) {
                continue;
            }
            if matches!(remote.last_state.as_deref(), Some("working" | "waiting")) {
                continue;
            }
            let _ = coordinators::set_remote_thread_resolved(db, &rkey, true);
        }
    }
}

#[derive(Default)]
struct TickOutput {
    deliveries: Vec<Delivery>,
    compactions: Vec<CompactionStart>,
    version_notes: Vec<coordinators::VersionNote>,
    conversion_followups: Vec<coordinators::ConversionFollowup>,
    active_sends: Vec<PendingActiveSend>,
    /// Inbox answers to workers' question cards (coordinators/worker_question_ping.rs).
    question_answers: Vec<coordinators::QuestionAnswerDelivery>,
}

pub(crate) fn start_coordinator_runtime(state: Arc<AppState>) {
    let _ = coordinators::ensure_coordinator_role_file(&state.paths);
    let mut initial_memory = SupervisorMemory::default();
    initial_memory.held_reports = coordinators::load_held_reports(&state.paths);
    coordinators::load_thread_self_actions(&state.paths);
    super::coordinator_compaction::init_compaction_note_persistence(&state.paths);
    init_report_retry(
        state.paths.clone(),
        state.metadata.server_id.as_str(),
        &mut initial_memory.retry,
    );
    let memory = Arc::new(Mutex::new(initial_memory));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut clock = crate::ticks::steady_interval(TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            let ticking = state.clone();
            let ticking_memory = memory.clone();
            let output = tokio::task::spawn_blocking(move || tick(&ticking, &ticking_memory))
                .await
                .unwrap_or_default();
            for start in output.compactions {
                tokio::spawn(run_coordinator_compaction(
                    state.clone(),
                    memory.clone(),
                    start,
                ));
            }
            for delivery in output.deliveries {
                tokio::spawn(deliver(state.clone(), memory.clone(), delivery));
            }
            for note in output.version_notes {
                tokio::spawn(coordinators::send_version_note(state.clone(), note));
            }
            for followup in output.conversion_followups {
                let followup_state = state.clone();
                tokio::spawn(async move {
                    deliver_conversion_followup(&followup_state, followup, None).await;
                });
            }
            for active in output.active_sends {
                let send_state = state.clone();
                tokio::spawn(async move {
                    deliver_active_send(&send_state, active).await;
                });
            }
            for answer in output.question_answers {
                tokio::spawn(coordinators::deliver_worker_question_answer(
                    (*state).clone(),
                    answer,
                ));
            }
        }
    });
}

async fn deliver_active_send(state: &Arc<AppState>, active: PendingActiveSend) {
    let ok = if let Some(ref server_id) = active.remote_server_id {
        let server_id = server_id.clone();
        let pid = active.target.0.clone();
        let sid = active.target.1.clone();
        let text = active.message.clone();
        let req_id = active.request_id.clone();
        tokio::task::spawn_blocking(move || {
            let Some(computer) = crate::connected_computers::find(&server_id)
                .filter(|c| c.agent_access && c.waiting.is_none())
            else {
                return false;
            };
            crate::gbots::call_computer(
                &computer,
                "/api/sendSessionChatMessage",
                json!({
                    "projectId": pid,
                    "sessionId": sid,
                    "text": text,
                    "sendRequestId": req_id,
                }),
            )
            .is_ok()
        })
        .await
        .unwrap_or(false)
    } else {
        send_to_coordinator(state, &active.target, &active.message, &active.request_id)
            .await
            .is_ok()
    };
    if ok {
        if let Some((coord, item_num, thread_key, ver)) = active.scope_sync {
            let sync_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = open_gxserver_database(&sync_state.paths) {
                    coordinators::mark_thread_scope_synced(&db, &coord, item_num, &thread_key, ver);
                }
            })
            .await;
        }
    }
}

pub(super) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn agent_names_from_projects(projects: &[Value]) -> HashMap<String, String> {
    crate::sidebar_hud::sidebar_agent_buttons_from_projects(projects)
        .as_array()
        .map(|agents| {
            agents
                .iter()
                .filter_map(|agent| {
                    let id = text(agent, "agentId");
                    let name = text(agent, "name");
                    (!id.is_empty() && !name.is_empty()).then_some((id, name))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Launcher display names by agent id ("Claude" for a custom Claude launcher), as the sidebar and
/// `ghostex agents types` show them.
pub(super) fn agent_names(repository: &DomainRepository<'_>) -> HashMap<String, String> {
    repository
        .with_project_metadata(agent_names_from_projects)
        .unwrap_or_else(|_| agent_names_from_projects(&[]))
}

fn sender_for(
    state: &AppState,
    project: Option<&Value>,
    session: &Value,
    thread: &ThreadRecord,
    names: &HashMap<String, String>,
) -> MessageSender {
    session_sender(state, project, session, &thread.key(), names)
}

/// The sender block of a report about `key`'s session (a thread, or a lead's linked session).
pub(super) fn session_sender(
    state: &AppState,
    project: Option<&Value>,
    session: &Value,
    key: &SessionKey,
    names: &HashMap<String, String>,
) -> MessageSender {
    let presentation = project.map(|project| {
        crate::presentation::project_presentation_session(
            project,
            &crate::presentation::default_group_id(&key.0),
            session,
            &crate::presentation::now_iso(),
        )
    });
    let presented = presentation.as_ref().unwrap_or(session);
    let title = presented
        .get("displayTitle")
        .or_else(|| presented.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    MessageSender {
        agent_name: names
            .get(&text(session, "agentId"))
            .cloned()
            .unwrap_or_else(|| {
                let name = text(presented, "agentName");
                if name.is_empty() {
                    text(session, "agentId")
                } else {
                    name
                }
            }),
        title,
        session_id: key.1.clone(),
        agent_id: text(session, "agentId"),
        agent_session_id: session
            .pointer("/runtimeSettings/agentSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        global_ref: crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &key.0,
            &key.1,
        ),
    }
}

/// Names any open In progress work items attached to a dead/crashed thread so its report tells
/// the coordinator right away that they dropped to Not being worked on (work-items review Card 9).
async fn dropped_items_note_for_dead_thread(
    state: &Arc<AppState>,
    coordinator: &SessionKey,
    thread_key: &SessionKey,
) -> Option<String> {
    let paths = state.paths.clone();
    let coordinator = coordinator.clone();
    let thread_key = thread_key.clone();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let items = coordinators::list_work_items(&db, &coordinator).ok()?;
        let affected: Vec<String> = items
            .iter()
            .filter(|item| {
                item.dropped_at.is_none()
                    && item.finished_at.is_none()
                    && matches!(item.status.as_str(), "moving" | "blocked")
                    && item.has_thread(&thread_key.0, &thread_key.1)
            })
            .map(|item| {
                format!(
                    "{} {}",
                    item.reference(),
                    coordinators::short_work_title(&item.title, 60)
                )
            })
            .collect();
        if affected.is_empty() {
            return None;
        }
        let first_ref = affected[0].split(' ').next().unwrap_or("W1");
        Some(format!(
            "Work item(s) dropped to Not being worked on: {}. Attach a replacement thread (`ghostex coordinator item edit {first_ref} --thread <new-ref>`), ask the user (`item ask`), or drop it (`item drop {first_ref}`).",
            affected.join("; ")
        ))
    })
    .await
    .ok()
    .flatten()
}

fn closed_sender(state: &AppState, thread: &ThreadRecord) -> MessageSender {
    MessageSender {
        title: thread
            .task
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect(),
        session_id: thread.session_id.clone(),
        global_ref: crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &thread.project_id,
            &thread.session_id,
        ),
        ..MessageSender::default()
    }
}

/// The key and words of what a waiting thread waits on, as its "waiting for an answer" report
/// names it.
pub(super) fn waiting_report_prompt(session: &Value) -> (String, String) {
    match coordinators::waiting_prompt(session) {
        Some(prompt) => (prompt.key, prompt.summary),
        None => (
            format!(
                "attention:{}",
                session
                    .pointer("/runtimeSettings/agentActivity/attentionEventId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            ),
            "It is waiting for someone to look at its screen (an approval or a prompt the chat cannot show).".to_string(),
        ),
    }
}

/// Whether the thread still waits on the prompt a report about it was worded from, read again
/// right before the report goes out.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User (Q1293, "all three"): a "waiting for an answer" report reached the coordinator after the
/// user had already answered the card in the thread, and the coordinator asked them again. The
/// report is worded on the tick and sent later (after the reports before it, or a busy
/// coordinator's retries), so it is checked again just before sending and dropped when the thread
/// stopped waiting or waits on something else by then; that something else gets its own report on
/// the next tick. The relayed card (coordinators/relay.rs) and the report's note cover a report
/// that still lands late.
fn still_waits_on(state: &AppState, thread: &ThreadRecord, key: &str) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Some(session) = repository
        .get_session(&thread.project_id, &thread.session_id)
        .ok()
        .flatten()
    else {
        return false;
    };
    if effective_lifecycle_state(&session) != "running" {
        return false;
    }
    let now_iso = crate::presentation::now_iso();
    let as_run = ThreadProgress {
        resolved: false,
        has_run: true,
    };
    let waiting = classify_thread_session(Some(&session), as_run, &now_iso, false)
        == ThreadState::Waiting
        || coordinators::waits_on_screen(&session);
    waiting && waiting_report_prompt(&session).0 == key
}

fn tick(state: &Arc<AppState>, memory: &Mutex<SupervisorMemory>) -> TickOutput {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return TickOutput::default();
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut sessions = coordinators::TickSessionCache::new(&db, &repository);
    let Ok(mut coordinator_keys) = coordinators::list_coordinator_keys_with_lifecycle(&db) else {
        return TickOutput::default();
    };
    // CDXC:Coordinators 2026-11-10 WHY: supervision watches only open threads, so only those are
    // read (51 of 1,104 rows here, instead of 3.9 MB of text); the panels below read the resolved
    // ones from memory (coordinators/thread_reads.rs).
    let Ok(threads) = crate::coordinators::list_open_threads(&db) else {
        return TickOutput::default();
    };
    // A thread here that a coordinator on another computer reads (coordinators/remote_relay.rs) is
    // read the same way, so its card and wait are this computer's own reading.
    let mut screen_keys: Vec<(String, String)> = threads
        .iter()
        .filter(|thread| !thread.is_resolved())
        .map(|thread| (thread.project_id.clone(), thread.session_id.clone()))
        .collect();
    for key in crate::coordinators::watched_peer_threads() {
        if !screen_keys.contains(&key) {
            screen_keys.push(key);
        }
    }
    if let Ok(lead_links) = crate::agents::lead_links::list_lead_links(&db) {
        for link in lead_links {
            let key = link.key();
            if !screen_keys.contains(&key) {
                screen_keys.push(key);
            }
        }
    }
    for link in crate::agents::subworker_links::list_subworker_links(&db) {
        let key = link.key();
        if !link.is_remote() && link.closed_at.is_none() && !screen_keys.contains(&key) {
            screen_keys.push(key);
        }
    }
    refresh_thread_screen_waits(state, &mut sessions, &screen_keys);
    crate::coordinators::load_audit(&state.paths);
    // The relayed account cards list the saved logins from the registry as last read
    // (accounts/store.rs `switchable`); a fresh gxserver reads it once before its first panels.
    if !crate::accounts::store::loaded() {
        let _ = crate::accounts::store::read(&db);
    }
    super::side_chat_http::refresh_side_chats(state, &db, &repository);
    let open_threads: Vec<(SessionKey, SessionKey)> = threads
        .iter()
        .filter(|thread| !thread.is_resolved())
        .map(|thread| (thread.key(), thread.coordinator_key()))
        .collect();
    let Ok(mut memory) = memory.lock() else {
        return TickOutput::default();
    };
    let mut output = supervise(
        state,
        &db,
        &repository,
        &coordinator_keys,
        &mut sessions,
        &mut memory,
        threads,
    );
    drop(memory);
    db.finish_committed_writes();
    // A worker's question card that has waited a minute becomes Pings in its coordinator's Inbox,
    // before the panels below are built, so they show on this tick.
    output.question_answers = coordinators::sweep(
        state,
        &db,
        &repository,
        &mut sessions,
        &open_threads,
        now_ms(),
    );
    // Execute any queued v1 -> v2 coordinator upgrades whose coordinator and active awake
    // helper threads have all gone idle, then deliver their stop-and-forward notes and peer syncs
    // asynchronously after the blocking tick ends.
    output.conversion_followups =
        crate::coordinators::run_ready_queued_conversions(state, &db, &repository)
            .into_iter()
            .map(|(_, followup)| followup)
            .collect();
    db.finish_committed_writes();
    let mut coordinator_keys_valid = true;
    if !output.conversion_followups.is_empty() {
        sessions.invalidate_all();
        match coordinators::list_coordinator_keys_with_lifecycle(&db) {
            Ok(reloaded) => coordinator_keys = reloaded,
            Err(_) => coordinator_keys_valid = false,
        }
    }
    let coordinators_slice = coordinator_keys_valid.then_some(coordinator_keys.as_slice());
    // Coordinators on an older minor get its "What changed" note once idle (version_upgrades.rs).
    output.version_notes = crate::coordinators::due_version_notes_with_sessions(
        &db,
        coordinators_slice,
        &mut sessions,
    );
    // Active coordinator pipeline sweep (W181, Q1119 `unowned-pipeline-wake`): wake idle v2
    // coordinators when an open Outcome Item sits unowned for >=2m or a `--until` date is due.
    output.active_sends.extend(take_pending_active_sends());
    let sweep_now = now_ms();
    if coordinator_keys_valid && active_pipeline_sweep_due(sweep_now) {
        output.active_sends.extend(collect_active_pipeline_wakes(
            state,
            &db,
            &coordinator_keys,
            &mut sessions,
            sweep_now,
        ));
    }
    if coordinator_hygiene_sweep_due(sweep_now) {
        run_coordinator_hygiene_sweep(&db);
    }
    // CDXC:Coordinators 2026-11-06 WHY: the Workers rows and the board are built after the
    // supervisor's verdicts for this tick are published (coordinators/live.rs), so a thread's
    // state reaches the board on the tick it changed, from the same reading its reports use.
    for (project_id, session_id) in
        crate::coordinators::refresh_coordinator_panels_tick_with_sessions(
            &db,
            &repository,
            coordinators_slice,
            &mut sessions,
        )
    {
        republish_session_chat(state, &project_id, &session_id);
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id);
    }
    // An ordinary session's work in short changed (coordinators/session_work.rs): its row goes
    // out again, so the extension API's listeners hear `sessionsChanged` and the Work items
    // extension redraws its list without polling.
    for (project_id, session_id) in crate::coordinators::take_summary_changes() {
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id);
    }
    output
}

/// One tick of supervision over every thread: their states, their reports, and the verdicts the
/// other surfaces read (coordinators/live.rs).
fn supervise(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coordinator_keys: &[coordinators::CoordinatorKeyLifecycle],
    sessions: &mut coordinators::TickSessionCache<'_>,
    memory: &mut SupervisorMemory,
    threads: Vec<ThreadRecord>,
) -> TickOutput {
    repair_empryo_coordinator_roles(state, db, repository, coordinator_keys, sessions, memory);
    probe_antigravity_coordinators(state, coordinator_keys, sessions);
    let unresolved_keys: HashSet<SessionKey> = threads
        .iter()
        .filter(|thread| !thread.is_resolved())
        .map(ThreadRecord::key)
        .collect();
    let held_before = memory.held_reports.len();
    memory
        .held_reports
        .retain(|key, _| unresolved_keys.contains(key));
    memory
        .compaction_queued_replies
        .retain(|key, _| unresolved_keys.contains(key));
    if memory.held_reports.len() != held_before {
        memory.held_reports_version = memory.held_reports_version.saturating_add(1);
        coordinators::save_held_reports_versioned(
            &state.paths,
            &memory.held_reports,
            memory.held_reports_version,
        );
    }
    // A thread its coordinator's close took with it waits for the coordinator's restore, which
    // brings it back; reporting it closed meanwhile would mark it done.
    let open = threads
        .into_iter()
        .filter(|thread| !thread.is_resolved() && thread.closed_with_coordinator_at.is_none())
        .collect::<Vec<_>>();
    let open_keys = open.iter().map(ThreadRecord::key).collect::<HashSet<_>>();
    memory
        .not_working_since
        .retain(|key, _| open_keys.contains(key));
    memory
        .stopped_since
        .retain(|key, _| open_keys.contains(key));
    memory
        .transcript_gates
        .retain(|key, _| open_keys.contains(key));
    memory
        .transcript_paths
        .retain(|key, _| open_keys.contains(key));
    memory
        .delivery_checked_at
        .retain(|key, _| open_keys.contains(key));
    memory
        .undelivered_idle_since
        .retain(|key, _| open_keys.contains(key));
    memory.stalls.retain(|key, _| open_keys.contains(key));
    memory.idle_waits.retain(|key, _| open_keys.contains(key));
    memory
        .activity_read_at
        .retain(|key, _| open_keys.contains(key));
    memory.turns.retain(|key, _| open_keys.contains(key));
    // Before the early return below: an outage with no open thread must not count either.
    let now = now_ms();
    if crate::network_status::offline_since().is_some() {
        pause_for_outage(&mut memory.retry, now);
    }
    let offline = follow_network(memory, crate::network_status::offline_since(), now);
    let now_iso = crate::presentation::now_iso();
    let compactions = memory.compactions.tick(
        state,
        db,
        repository,
        coordinator_keys,
        sessions,
        &mut memory.coordinator_transcript_gates,
        &memory.in_flight,
        &memory.retry,
        offline,
        now,
        &now_iso,
    );
    let mut live: HashMap<SessionKey, coordinators::ThreadLive> = HashMap::new();
    let mut pending: std::collections::BTreeMap<SessionKey, Vec<PendingReport>> =
        std::collections::BTreeMap::new();
    if open.is_empty() {
        coordinators::replace_thread_live(live);
        let changes =
            coordinators::replace_session_quiet(coordinators::QuietOwner::Threads, HashMap::new());
        super::session_stall_runtime::publish_stuck_changes(
            state,
            db,
            repository,
            coordinators::QuietOwner::Threads,
            changes,
        );
        if offline {
            return TickOutput {
                deliveries: Vec::new(),
                compactions,
                ..Default::default()
            };
        }
        for coordinator in memory.back_lines.keys() {
            pending.entry(coordinator.clone()).or_default();
        }
        for coordinator in memory.compactions.coordinators_with_ready_notes() {
            pending.entry(coordinator).or_default();
        }
        let deliveries = collect_deliveries(state, db, sessions, memory, pending, now);
        return TickOutput {
            deliveries,
            compactions,
            ..Default::default()
        };
    }
    let mut coordinator_alive: HashMap<SessionKey, bool> = HashMap::new();
    let mut projects: HashMap<String, Option<Value>> = HashMap::new();
    let mut names: Option<HashMap<String, String>> = None;
    for mut thread in open {
        let coordinator_key = thread.coordinator_key();
        let alive = *coordinator_alive
            .entry(coordinator_key.clone())
            .or_insert_with(|| {
                !coordinators::is_session_retired_owner(db, &coordinator_key)
                    && sessions.get(&coordinator_key).is_some_and(|session| {
                        matches!(
                            effective_lifecycle_state(&session).as_str(),
                            "running" | "sleeping"
                        )
                    })
            });
        // A closed coordinator has nobody to report to; its threads wait until it is resumed.
        if !alive {
            continue;
        }
        let key = thread.key();
        let session = sessions.get(&key);
        let Some(session) = session else {
            memory.not_working_since.remove(&key);
            pending
                .entry(coordinator_key)
                .or_default()
                .push(PendingReport {
                    sender: closed_sender(state, &thread),
                    thread,
                    kind: ReportKind::Closed,
                    session: None,
                });
            continue;
        };
        let lifecycle = effective_lifecycle_state(&session);
        if lifecycle != "stopped" {
            memory.stopped_since.remove(&key);
        }
        if lifecycle == "stopped" {
            memory.not_working_since.remove(&key);
            // CDXC:Coordinators 2026-11-10 WHY: a coordinator's message to a thread it resolved
            // (or `coordinator reopen`) reopens it while its session is still being woken, and the
            // session reads closed until the wake ends. The tick in between reported the thread
            // closed and marked it done again, so nothing watched the turn the message started and
            // its report never reached the coordinator (GitHub #531). A thread is reported closed
            // only once its session has stayed closed for `CLOSED_GRACE_MS`.
            let since = *memory.stopped_since.entry(key.clone()).or_insert(now);
            if now - since < CLOSED_GRACE_MS {
                continue;
            }
            let project = projects
                .entry(thread.project_id.clone())
                .or_insert_with(|| repository.get_project(&thread.project_id).ok().flatten())
                .clone();
            pending
                .entry(coordinator_key)
                .or_default()
                .push(PendingReport {
                    sender: sender_for(
                        state,
                        project.as_ref(),
                        &session,
                        &thread,
                        names.get_or_insert_with(|| agent_names(repository)),
                    ),
                    thread,
                    kind: ReportKind::Closed,
                    session: Some((*session).clone()),
                });
            continue;
        }
        if !matches!(lifecycle.as_str(), "running" | "sleeping") {
            // `missing` / `unknown`: the provider has not been probed or died; nothing to report yet.
            continue;
        }
        // It is getting another agent: that it sleeps and starts for it is no turn that ended
        // (joined_chat/role.rs `settle_thread`).
        if crate::agents::draft_agent_switch_in_progress(&key.0, &key.1) {
            memory.not_working_since.remove(&key);
            memory.stalls.remove(&key);
            memory.idle_waits.remove(&key);
            continue;
        }
        // CDXC:Coordinators 2026-11-14 DECISION in coordinators/stopped_by_restart.rs (GitHub #608,
        // Q3234): a thread a restart cut off gets no nudge and no report until it works again.
        if coordinators::held_by_restart(&session) {
            if coordinators::worked_since_restart(&session) {
                coordinators::release_thread(repository, &session);
                sessions.invalidate(&key);
            } else {
                memory.not_working_since.remove(&key);
                memory.stalls.remove(&key);
                memory.idle_waits.remove(&key);
                continue;
            }
        }
        // Its terminal ended under it: the self-heal restarts it and sends the one report about it,
        // so its stale "working" hooks neither count as quiet nor end as a finished turn.
        let heal_report = crate::session_self_heal::pending_report(&key);
        if heal_report.is_some()
            || crate::session_self_heal::daemon_lost(&thread.project_id, &thread.session_id)
        {
            memory.not_working_since.remove(&key);
            memory.stalls.remove(&key);
            memory.idle_waits.remove(&key);
            if let Some(report) = heal_report {
                let project = projects
                    .entry(thread.project_id.clone())
                    .or_insert_with(|| repository.get_project(&thread.project_id).ok().flatten())
                    .clone();
                pending
                    .entry(coordinator_key)
                    .or_default()
                    .push(PendingReport {
                        sender: sender_for(
                            state,
                            project.as_ref(),
                            &session,
                            &thread,
                            names.get_or_insert_with(|| agent_names(repository)),
                        ),
                        thread,
                        kind: ReportKind::SelfHeal { report },
                        session: Some((*session).clone()),
                    });
            }
            continue;
        }
        // The supervisor reads the session's own state; "starting" is a presentation notion.
        let as_run = ThreadProgress {
            resolved: false,
            has_run: true,
        };
        let hook_state = classify_thread_session(Some(&session), as_run, &now_iso, false);
        let reported_ms = thread.reported_at.as_deref().and_then(parse_iso_ms_opt);
        let state_now = if is_running_empryo(&session) {
            empryo_thread_state(db, memory, &mut thread, &session, hook_state)
        } else if hook_state == ThreadState::Waiting && coordinators::waits_on_screen(&session) {
            ThreadState::Waiting
        } else if hook_state != ThreadState::Working
            && hook_state != ThreadState::Sleeping
            && thread.observed_working
            && coordinators::thread_prompt(&session).is_none()
        {
            // CDXC:Coordinators 2026-11-02 WHY: A question or permission prompt keeps the asking turn open in the transcript, so the transcript check read a Claude thread stuck on a permission prompt as working and its orchestrator got no "waiting for an answer" until someone's screen read recorded a screen wait (tester report, 2026-11-02). The stored card the hook wrote is the stronger evidence, so the transcript is not asked while one is shown.
            // Only a thread about to be reported pays for the transcript read.
            let reading = read_turn(
                memory.transcript_gates.entry(key.clone()).or_default(),
                &session,
            );
            let working = reading.open;
            memory.turns.insert(key.clone(), reading);
            if working {
                ThreadState::Working
            } else {
                hook_state
            }
        } else if hook_state == ThreadState::Finished
            && coordinators::thread_prompt(&session).is_none()
        {
            // CDXC:Coordinators 2026-11-06 WHY: a turn a Ghostex nudge, a coordinator's message or a
            // queued task notification starts after the thread's last report can run without its
            // hooks saying so (they were reset to idle by a restart or a wake, or the harness turn
            // fires none), so the board called it parked and its end was never reported. Its
            // transcript says whether a turn newer than that report is open; the read is cached
            // until the file changes, so an idle thread costs a `stat` a tick.
            let reading = read_turn(
                memory.transcript_gates.entry(key.clone()).or_default(),
                &session,
            );
            let new_turn = reading.open
                && match (reading.started_ms, reported_ms) {
                    (Some(started), Some(reported)) => started > reported,
                    (_, None) => true,
                    (None, Some(_)) => false,
                };
            memory.turns.insert(key.clone(), reading);
            if new_turn {
                ThreadState::Working
            } else {
                hook_state
            }
        } else if hook_state == ThreadState::Working
            && coordinators::thread_prompt(&session).is_none()
        {
            /*
            CDXC:Coordinators 2026-11-13 DECISION:
            Coordinator, after G2z88 was nudged again and again while idle (see CDXC:Coordinators 2026-11-13 in session_status/model.rs): "Never nudge the same session again after it answered a nudge with no new work, until something new happens (new output, a new message, its turn starts again)." A thread whose hooks still say working, but whose transcript's newest turn was started by Ghostex's stall nudge and has ended, answered the nudge and took nothing new since, so it is finished, not quiet: no second nudge and no second "no new output" report. Any new prompt (a message, a task notification) opens a new turn and makes it working again. The read is cached until the transcript changes.
            */
            let finish_decision_needs_fresh_read = memory.not_working_since.contains_key(&key)
                || memory
                    .turns
                    .get(&key)
                    .is_none_or(|reading| reading.answered_stall_nudge || !reading.open);
            let read_due = finish_decision_needs_fresh_read
                || memory
                    .activity_read_at
                    .get(&key)
                    .is_none_or(|at| now - at >= ACTIVITY_READ_EVERY_MS);
            if read_due {
                memory.activity_read_at.insert(key.clone(), now);
                let reading = read_turn(
                    memory.transcript_gates.entry(key.clone()).or_default(),
                    &session,
                );
                memory.turns.insert(key.clone(), reading);
            }
            let reading = memory.turns.get(&key);
            let answered = reading.is_some_and(|reading| reading.answered_stall_nudge);
            let open = reading.is_some_and(|reading| reading.open);
            // A turn that ended and then only Claude's idle compaction is finished too
            // (CDXC:Coordinators 2026-11-18 in coordinators/idle_compaction.rs).
            if answered || (!open && coordinators::idle_compacted_after_turn_end(&session)) {
                ThreadState::Finished
            } else {
                hook_state
            }
        } else {
            hook_state
        };
        // A working thread's line, and whether a sleeping thread's turn never ended, come from its
        // transcript too; a working one is read at most every `ACTIVITY_READ_EVERY_MS`.
        let read_due = match state_now {
            ThreadState::Working => memory
                .activity_read_at
                .get(&key)
                .is_none_or(|at| now - at >= ACTIVITY_READ_EVERY_MS),
            ThreadState::Sleeping => true,
            _ => false,
        };
        if read_due {
            memory.activity_read_at.insert(key.clone(), now);
            let reading = read_turn(
                memory.transcript_gates.entry(key.clone()).or_default(),
                &session,
            );
            memory.turns.insert(key.clone(), reading);
        }
        let turn_open = state_now != ThreadState::Working
            && memory.turns.get(&key).is_some_and(|turn| turn.open);
        if state_now != ThreadState::Working {
            memory.stalls.remove(&key);
        }
        if !matches!(state_now, ThreadState::Finished | ThreadState::Sleeping) {
            memory.idle_waits.remove(&key);
        }
        let report = match state_now {
            ThreadState::Working => {
                memory.not_working_since.remove(&key);
                if offline {
                    memory.held_coordinators.insert(coordinator_key.clone());
                }
                if !thread.observed_working {
                    let _ = set_thread_observed_working(db, &thread.project_id, &thread.session_id);
                }
                memory
                    .stalls
                    .entry(key.clone())
                    .or_insert_with(|| coordinators::StallWatch::resumed(&session, now))
                    .observe(&session, now)
                    .map(|due| ReportKind::Stalled { due })
            }
            ThreadState::Waiting => {
                memory.not_working_since.remove(&key);
                let (prompt_key, mut summary) = waiting_report_prompt(&session);
                let pending_secret = crate::secret_requests::pending_for_session(
                    &thread.project_id,
                    &thread.session_id,
                )
                .into_iter()
                .next();
                if let Some(secret) = pending_secret {
                    if thread.reported_prompt_key.as_deref() == Some(prompt_key.as_str()) {
                        None
                    } else if coordinators::is_coordinator_v2(db, &coordinator_key) {
                        // A worker thread's secret card is forwarded straight above the user's
                        // chat box on the coordinator chat (CDXC:Secrets 2026-12-16): record a
                        // passive digest line instead of waking the v2 coordinator.
                        let thread_title = coordinators::session_title_of(&session);
                        let _ = coordinators::record_thread_report(
                            db,
                            &thread.project_id,
                            &thread.session_id,
                            None,
                            Some(&prompt_key),
                        );
                        coordinators::record_coordinator_digest(
                            db,
                            &coordinator_key,
                            &format!(
                                "Thread \"{thread_title}\" opened a secret request card (\"{}\") directly in your chat (the user answers it here; never tell them to open the worker thread)",
                                secret.label
                            ),
                        );
                        None
                    } else {
                        summary = format!(
                            "{summary}\n\nThis secret card is also open directly above the user's chat box here in your chat. Never ask for the secret in chat or tell the user to open the worker thread to type it."
                        );
                        Some(ReportKind::Waiting {
                            key: prompt_key,
                            summary,
                        })
                    }
                } else {
                    // A card the coordinator's chat relays is the user's to answer there
                    // (coordinators/relay.rs), an approval or any other screen the thread waits on.
                    if coordinators::relay_card(&session).is_some() {
                        summary = format!("{summary}\n\n{}", coordinators::RELAYED_REPORT_NOTE);
                    } else if coordinators::question_can_become_ping(&session) {
                        summary =
                            format!("{summary}\n\n{}", coordinators::WORKER_QUESTION_REPORT_NOTE);
                    }
                    (thread.reported_prompt_key.as_deref() != Some(prompt_key.as_str())).then_some(
                        ReportKind::Waiting {
                            key: prompt_key,
                            summary,
                        },
                    )
                }
            }
            ThreadState::Finished | ThreadState::Sleeping if thread.observed_working => {
                let since = *memory.not_working_since.entry(key.clone()).or_insert(now);
                (now - since >= FINISH_STABILITY_MS).then_some(ReportKind::Finished {
                    cut_off: state_now == ThreadState::Sleeping && turn_open,
                })
            }
            ThreadState::Finished | ThreadState::Sleeping => {
                idle_wait_report(db, memory, &thread, &session, turn_open, now).or_else(|| {
                    let (max_age_reached, idle_flush_due) = {
                        let held = memory.held_reports.get(&key)?;
                        if held.is_empty() {
                            return None;
                        }
                        let oldest_held_at =
                            held.first().map(|item| item.held_at_ms).unwrap_or(now);
                        let last_held_at = held.last().map(|item| item.held_at_ms).unwrap_or(now);
                        let max_age_reached =
                            now - oldest_held_at >= coordinators::held_report_max_age_ms();
                        let idle_flush_due =
                            crate::presentation::session_background_work_detected_at(&session)
                                .is_none()
                                && now - last_held_at >= coordinators::held_report_idle_flush_ms();
                        (max_age_reached, idle_flush_due)
                    };
                    if !(max_age_reached || idle_flush_due) {
                        return None;
                    }
                    // CDXC:Coordinators 2026-12-12 DECISION (`Q1095 hold-polling-turns`):
                    // On v2 coordinators, intermediate polling/in-between turns already update the
                    // passive digest when held and must not flush into a coordinator wake-up after
                    // 10/30 minutes while CI, TestFlight, or builds are still running. Prune stale
                    // held entries quietly; genuine stalls/unfinished waits still wake via
                    // `idle_wait_report` round 2+. v1 coordinators keep `HeldIdleFlush` unchanged.
                    if coordinators::is_coordinator_v2(db, &coordinator_key) {
                        memory.held_reports.remove(&key);
                        memory.held_reports_version = memory.held_reports_version.saturating_add(1);
                        let snapshot = memory.held_reports.clone();
                        let version = memory.held_reports_version;
                        coordinators::save_held_reports_versioned(&state.paths, &snapshot, version);
                        return None;
                    }
                    Some(ReportKind::HeldIdleFlush)
                })
            }
            _ => None,
        };
        let turn = memory.turns.get(&key);
        live.insert(
            key.clone(),
            coordinators::ThreadLive {
                working: state_now == ThreadState::Working,
                activity: (state_now == ThreadState::Working)
                    .then(|| {
                        turn.and_then(|turn| turn.last_words.clone().or(turn.started_by.clone()))
                    })
                    .flatten()
                    .map(|words| coordinators::report_headline(&words, 140)),
                turn_started_ms: (state_now == ThreadState::Working)
                    .then(|| turn.and_then(|turn| turn.started_ms))
                    .flatten(),
                unfinished: matches!(state_now, ThreadState::Finished | ThreadState::Sleeping)
                    .then(|| {
                        memory
                            .idle_waits
                            .get(&key)
                            .and_then(|watch| watch.reason().map(|reason| (reason, watch.since())))
                    })
                    .flatten(),
            },
        );
        let report = match report {
            Some(report) => Some(report),
            None => pending_delivery(db, memory, &thread, &session, state_now, now),
        };
        if let Some(kind) = report {
            let project = projects
                .entry(thread.project_id.clone())
                .or_insert_with(|| repository.get_project(&thread.project_id).ok().flatten())
                .clone();
            pending
                .entry(coordinator_key)
                .or_default()
                .push(PendingReport {
                    sender: sender_for(
                        state,
                        project.as_ref(),
                        &session,
                        &thread,
                        names.get_or_insert_with(|| agent_names(repository)),
                    ),
                    thread,
                    kind,
                    session: Some((*session).clone()),
                });
        }
    }
    // A thread whose working verdict changed republishes its session, so the sidebar's
    // `coordinatorThreadState` (coordinators/presentation.rs) follows without waiting for a hook.
    let flipped: Vec<SessionKey> = live
        .iter()
        .filter(|(key, entry)| {
            coordinators::thread_live(&key.0, &key.1).map(|previous| previous.working)
                != Some(entry.working)
        })
        .map(|(key, _)| key.clone())
        .collect();
    coordinators::replace_thread_live(live);
    for (project_id, session_id) in flipped {
        let _ =
            schedule_presentation_session_delta(state, db, repository, &project_id, &session_id);
    }
    let changes = coordinators::replace_session_quiet(
        coordinators::QuietOwner::Threads,
        memory
            .stalls
            .iter()
            .map(|(key, watch)| {
                (
                    key.clone(),
                    watch.view(now, coordinators::THREAD_STUCK_ROUNDS),
                )
            })
            .chain(
                memory
                    .idle_waits
                    .iter()
                    .filter_map(|(key, watch)| Some((key.clone(), watch.view(now)?))),
            )
            .collect(),
    );
    super::session_stall_runtime::publish_stuck_changes(
        state,
        db,
        repository,
        coordinators::QuietOwner::Threads,
        changes,
    );
    if offline {
        memory.held_coordinators.extend(pending.into_keys());
        return TickOutput {
            deliveries: Vec::new(),
            compactions,
            ..Default::default()
        };
    }
    for coordinator in memory.back_lines.keys() {
        pending.entry(coordinator.clone()).or_default();
    }
    for coordinator in memory.compactions.coordinators_with_ready_notes() {
        pending.entry(coordinator).or_default();
    }
    let deliveries = collect_deliveries(state, db, sessions, memory, pending, now);
    TickOutput {
        deliveries,
        compactions,
        ..Default::default()
    }
}

/// Reads a pending `Finished` report's newest reply text using the tick's cached `TurnReading`
/// when available (avoiding a second transcript read under the supervisor lock), falling back to
/// `finished_turn_reply` only when `last_words` is absent.
fn finished_report_reply_text(
    report: &PendingReport,
    turns: &HashMap<SessionKey, TurnReading>,
) -> Option<String> {
    if !matches!(report.kind, ReportKind::Finished { .. }) {
        return None;
    }
    let reported_ms = report
        .thread
        .reported_at
        .as_deref()
        .and_then(parse_iso_ms_opt);
    if let Some(turn) = turns.get(&report.thread.key()) {
        if let Some(words) = turn.last_words.as_deref() {
            if matches!(
                (turn.last_words_ms, reported_ms),
                (Some(written), Some(reported)) if written <= reported
            ) {
                return None;
            }
            return Some(words.to_string());
        }
    }
    report.session.as_ref().and_then(|session| {
        match crate::notification_feed::body::finished_turn_reply(session, reported_ms) {
            crate::notification_feed::body::FinishedTurnReply::New(text) => Some(text),
            _ => None,
        }
    })
}

/// Whether a pending report is urgent (Needs you, question, approval, or Blocked) and must bypass
/// the coordinator compaction queue so the coordinator handles it without waiting.
fn is_urgent_report(report: &PendingReport, turns: &HashMap<SessionKey, TurnReading>) -> bool {
    match &report.kind {
        ReportKind::Waiting { .. } => true,
        ReportKind::Finished { cut_off: false } => finished_report_reply_text(report, turns)
            .as_deref()
            .is_some_and(coordinators::report_needs_user_or_blocked),
        _ => false,
    }
}

fn collect_deliveries(
    state: &AppState,
    db: &rusqlite::Connection,
    sessions: &mut coordinators::TickSessionCache<'_>,
    memory: &mut SupervisorMemory,
    mut pending: std::collections::BTreeMap<SessionKey, Vec<PendingReport>>,
    now: i64,
) -> Vec<Delivery> {
    let mut limit_resumes = ready_limit_resume_lines(db, now);
    for coordinator in limit_resumes.keys() {
        pending.entry(coordinator.clone()).or_default();
    }
    let mut deliveries = Vec::new();
    for (coordinator, reports) in pending {
        let holding = memory.compactions.is_holding(&coordinator);
        // GitHub #810 (CDXC in coordinator_compaction.rs): queue non-urgent thread reports in
        // arrival order while this coordinator is compacting. Urgent reports (Needs you, question,
        // Blocked) bypass the compaction gate and deliver right away. Save each queued Finished
        // turn's reply text so a subsequent turn before compaction ends cannot replace and lose it.
        let reports = if holding {
            let (urgent, queueable): (Vec<_>, Vec<_>) = reports
                .into_iter()
                .partition(|report| is_urgent_report(report, &memory.turns));
            for report in &queueable {
                if let Some(reply_text) = finished_report_reply_text(report, &memory.turns) {
                    let trimmed = reply_text.trim();
                    if !trimmed.is_empty() {
                        let saved = memory
                            .compaction_queued_replies
                            .entry(report.thread.key())
                            .or_default();
                        if saved.last().map(String::as_str) != Some(trimmed) {
                            saved.push(trimmed.to_string());
                        }
                    }
                }
            }
            memory
                .compactions
                .record_queued_threads(&coordinator, queueable.iter().map(|r| r.thread.key()));
            if urgent.is_empty() {
                continue;
            }
            urgent
        } else {
            reports
        };
        if memory.in_flight.contains(&coordinator) {
            continue;
        }
        // A coordinator whose own terminal ended hears once the self-heal brought it back.
        if crate::session_self_heal::daemon_lost(&coordinator.0, &coordinator.1) {
            continue;
        }
        // CDXC:Coordinators 2026-11-17 WHY: a coordinator at its own usage limit cannot read a
        // report, and one asleep in its turn on the limit's Retry-After took 206 of them in one
        // night. Its reports wait, worked out again on each tick as during an outage
        // (CDXC:OfflineHold above), and go out once a reset or account switch continues it.
        // CDXC:Coordinators 2026-11-22 FIX (Q4470): also pause the 10-minute give-up clock here
        // and check the account-pool safety net so a CLI dialog change never fires a false
        // "Coordinator stopped getting reports" alarm.
        if sessions.get(&coordinator).is_some_and(|session| {
            // Probe running Antigravity coordinators through the 5s detector cache so a quota
            // wall is detected (and Grok Bot alerted) even when nobody has its chat open.
            if effective_lifecycle_state(&session) == "running" {
                let agent = crate::session_chat_composer::session_chat_composer_agent_id(&session);
                if agent.as_deref() == Some("antigravity") {
                    let rev_before = crate::presentation::presentation_revision_write_generation();
                    let write_before = crate::domain::sessions_write_generation();
                    crate::session_chat_options::SessionChatOptionDetector::new(state)
                        .detect_blocking(&coordinator.0, &coordinator.1, agent.as_deref(), false);
                    if crate::presentation::presentation_revision_write_generation() != rev_before
                        || crate::domain::sessions_write_generation() != write_before
                    {
                        sessions.invalidate(&coordinator);
                    }
                }
            }
            crate::accounts::reset_used::waits_at_usage_limit(state, &session)
        }) {
            pause_for_usage_limit(&mut memory.retry, &coordinator, now);
            continue;
        }
        if waits_for_retry(&mut memory.retry, &coordinator, now) {
            continue;
        }
        let (thread_seqs, queued_notes) = if holding {
            (HashMap::new(), Vec::new())
        } else {
            memory.compactions.take_ready_queue(&coordinator)
        };
        let mut rerouted_coords = Vec::new();
        let mut filtered_notes = Vec::with_capacity(queued_notes.len());
        for note in queued_notes {
            match live_note_owner(db, &note.thread, &coordinator) {
                NoteOwner::SameCoordinator | NoteOwner::DbError => filtered_notes.push(note),
                NoteOwner::MovedTo(new_coord) => {
                    memory.compactions.reroute_note(&new_coord, note);
                    if !rerouted_coords.contains(&new_coord) {
                        rerouted_coords.push(new_coord);
                    }
                }
                NoteOwner::UnownedOrResolved => {}
            }
        }
        for target in rerouted_coords {
            crate::server::request_report_retry(&target);
        }
        let batch_post_compaction = !holding
            && (!thread_seqs.is_empty() || !filtered_notes.is_empty())
            && coordinators::is_coordinator_v2(db, &coordinator);
        let mut items: Vec<DeliveryItem> = filtered_notes
            .into_iter()
            .map(DeliveryItem::Note)
            .chain(reports.into_iter().map(|report| {
                let seq = thread_seqs
                    .get(&report.thread.key())
                    .copied()
                    .unwrap_or(u64::MAX);
                DeliveryItem::Report { seq, report }
            }))
            .collect();
        items.sort_by_key(DeliveryItem::seq);
        let back_line = if holding {
            None
        } else {
            memory.back_lines.get(&coordinator).cloned()
        };
        let limit_resume_threads = if holding {
            Vec::new()
        } else {
            limit_resumes.remove(&coordinator).unwrap_or_default()
        };
        if items.is_empty() && back_line.is_none() && limit_resume_threads.is_empty() {
            continue;
        }
        memory.in_flight.insert(coordinator.clone());
        deliveries.push(Delivery {
            coordinator,
            items,
            back_line,
            limit_resume_threads,
            batch_post_compaction,
        });
    }
    deliveries
}

#[derive(Default)]
struct EmpryoRoleCheck {
    checked_at: i64,
    retyped: usize,
}

/// A running session whose agent is Empryo.
fn is_running_empryo(session: &Value) -> bool {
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
fn probe_antigravity_coordinators(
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
fn repair_empryo_coordinator_roles(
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
fn empryo_thread_state(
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

/// Returns saved compaction-queued turn replies that are older than (and differ from) the
/// thread's newest reply on release, preserving arrival order without duplicates.
fn earlier_queued_replies(saved: &[String], current: Option<&str>) -> Vec<String> {
    let current_trimmed = current.map(str::trim).filter(|text| !text.is_empty());
    let mut earlier: Vec<String> = Vec::new();
    for text in saved {
        let trimmed = text.trim();
        if trimmed.is_empty() || current_trimmed == Some(trimmed) {
            continue;
        }
        if !earlier.iter().any(|existing| existing == trimmed) {
            earlier.push(trimmed.to_string());
        }
    }
    earlier
}

fn push_unattempted(
    item: DeliveryItem,
    notes: &mut Vec<QueuedCoordinatorNote>,
    seqs: &mut HashMap<SessionKey, u64>,
) {
    match item {
        DeliveryItem::Note(note) => notes.push(note),
        DeliveryItem::Report { seq, report } if seq != u64::MAX => {
            seqs.entry(report.thread.key())
                .and_modify(|existing| *existing = (*existing).min(seq))
                .or_insert(seq);
        }
        DeliveryItem::Report { .. } => {}
    }
}

enum BatchedPostCompactionItem {
    Note(QueuedCoordinatorNote),
    FinishedReport {
        seq: u64,
        report: PendingReport,
        message: String,
        report_key: (SessionKey, String),
        send_request_id: String,
        finished_text: Option<String>,
        saved_queued_count: usize,
        held_count: usize,
        auto_resolve_thread: bool,
        gbots_finished: Option<bool>,
    },
}

impl BatchedPostCompactionItem {
    fn message(&self) -> &str {
        match self {
            Self::Note(note) => &note.message,
            Self::FinishedReport { message, .. } => message,
        }
    }
}

/// Delivers accumulated post-compaction wake-worthy `Note` and `Finished` reports in arrival
/// order, combining 2+ entries into a single `send_to_coordinator` call (`Q1115`).
async fn flush_post_compaction_batch(
    state: &Arc<AppState>,
    memory: &Arc<Mutex<SupervisorMemory>>,
    coordinator: &SessionKey,
    batch: &mut Vec<BatchedPostCompactionItem>,
    unattempted_notes: &mut Vec<QueuedCoordinatorNote>,
    unattempted_seqs: &mut HashMap<SessionKey, u64>,
) -> (bool, bool) {
    if batch.is_empty() {
        return (false, false);
    }
    let items = std::mem::take(batch);
    let count = items.len();
    let (wire_message, send_request_id, batch_ledger_key) = if count == 1 {
        match &items[0] {
            BatchedPostCompactionItem::Note(note) => {
                (note.message.clone(), note.send_request_id.clone(), None)
            }
            BatchedPostCompactionItem::FinishedReport {
                message,
                send_request_id,
                ..
            } => (message.clone(), send_request_id.clone(), None),
        }
    } else {
        let sections: Vec<String> = items
            .iter()
            .enumerate()
            .map(|(idx, entry)| {
                format!(
                    "--- Update {} of {} ---\n{}",
                    idx + 1,
                    count,
                    entry.message()
                )
            })
            .collect();
        let combined = format!(
            "Ghostex batched {count} thread updates that arrived while you were compacting:\n\n{}",
            sections.join("\n\n")
        );
        let ledger_key = (coordinator.clone(), combined.clone());
        let id = memory
            .lock()
            .map(|mut memory| {
                memory
                    .report_send_ids
                    .entry(ledger_key.clone())
                    .or_insert_with(|| Uuid::new_v4().to_string())
                    .clone()
            })
            .unwrap_or_else(|_| Uuid::new_v4().to_string());
        (combined, id, Some(ledger_key))
    };

    match send_to_coordinator(state, coordinator, &wire_message, &send_request_id).await {
        Ok(()) => {
            let mut held_snapshot_to_save = None;
            let mut to_settle = Vec::new();
            if let Ok(mut memory) = memory.lock() {
                if let Some(ledger_key) = batch_ledger_key {
                    memory.report_send_ids.remove(&ledger_key);
                }
                for entry in items {
                    if let BatchedPostCompactionItem::FinishedReport {
                        report,
                        report_key,
                        finished_text,
                        saved_queued_count,
                        held_count,
                        auto_resolve_thread,
                        gbots_finished,
                        ..
                    } = entry
                    {
                        memory.report_send_ids.remove(&report_key);
                        if saved_queued_count > 0 {
                            let thread_key = report.thread.key();
                            if let Some(saved) =
                                memory.compaction_queued_replies.get_mut(&thread_key)
                            {
                                let drain = saved_queued_count.min(saved.len());
                                saved.drain(..drain);
                                if saved.is_empty() {
                                    memory.compaction_queued_replies.remove(&thread_key);
                                }
                            }
                        }
                        if held_count > 0 {
                            let thread_key = report.thread.key();
                            if let Some(list) = memory.held_reports.get_mut(&thread_key) {
                                let drain = held_count.min(list.len());
                                list.drain(..drain);
                                if list.is_empty() {
                                    memory.held_reports.remove(&thread_key);
                                }
                                memory.held_reports_version =
                                    memory.held_reports_version.saturating_add(1);
                                held_snapshot_to_save = Some((
                                    memory.held_reports.clone(),
                                    memory.held_reports_version,
                                ));
                            }
                        }
                        to_settle.push((
                            report.thread,
                            finished_text,
                            auto_resolve_thread,
                            gbots_finished,
                        ));
                    }
                }
            }
            if let Some((snapshot, version)) = held_snapshot_to_save {
                let save_state = state.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    coordinators::save_held_reports_versioned(
                        &save_state.paths,
                        &snapshot,
                        version,
                    );
                })
                .await;
            }
            if !to_settle.is_empty() {
                let settle_state = state.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let mut any_auto_resolved = false;
                    for (thread, finished_text, auto_resolve_thread, gbots_finished) in to_settle {
                        settle_report(
                            &settle_state,
                            &thread,
                            finished_text.as_deref(),
                            None,
                            false,
                        );
                        if auto_resolve_thread {
                            if let Ok(db) = open_gxserver_database(&settle_state.paths) {
                                let _ = set_thread_resolved(
                                    &db,
                                    &thread.project_id,
                                    &thread.session_id,
                                    true,
                                );
                                any_auto_resolved = true;
                            }
                        }
                        if let Some(finished) = gbots_finished {
                            crate::gbots::settle_assignment_report(
                                &settle_state,
                                &thread.project_id,
                                &thread.session_id,
                                finished,
                            );
                        }
                    }
                    if any_auto_resolved {
                        if let Ok(db) = open_gxserver_database(&settle_state.paths) {
                            let repo = DomainRepository::new(
                                &db,
                                settle_state.metadata.server_id.as_str(),
                            );
                            for (pid, sid) in coordinators::refresh_coordinator_panels(&db, &repo) {
                                republish_session_chat(&settle_state, &pid, &sid);
                            }
                        }
                    }
                })
                .await;
            }
            if count >= 2 {
                let _ = state.logger.log_routine(
                    crate::logging::DiagnosticLogScenario::ServerLifecycle,
                    GxserverLogInput {
                        level: LogLevel::Info,
                        event: "coordinatorPostCompactionBatchDelivered".to_string(),
                        server_id: Some(state.metadata.server_id.clone()),
                        request_id: None,
                        client: None,
                        duration_ms: None,
                        error: None,
                        details: Some(json!({
                            "coordinatorProjectId": coordinator.0,
                            "coordinatorSessionId": coordinator.1,
                            "count": count,
                            "sendRequestId": send_request_id,
                        })),
                    },
                );
            }
            (true, false)
        }
        Err(error) => {
            let _ = state.logger.log_routine(
                crate::logging::DiagnosticLogScenario::ServerLifecycle,
                GxserverLogInput {
                    level: LogLevel::Warn,
                    event: "coordinatorReportDeferred".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: Some(error.chars().take(300).collect()),
                    details: Some(json!({
                        "coordinatorProjectId": coordinator.0,
                        "coordinatorSessionId": coordinator.1,
                        "batchedCount": count,
                        "sendRequestId": send_request_id,
                    })),
                },
            );
            for entry in items {
                match entry {
                    BatchedPostCompactionItem::Note(note) => unattempted_notes.push(note),
                    BatchedPostCompactionItem::FinishedReport { seq, report, .. }
                        if seq != u64::MAX =>
                    {
                        unattempted_seqs
                            .entry(report.thread.key())
                            .and_modify(|existing| *existing = (*existing).min(seq))
                            .or_insert(seq);
                    }
                    BatchedPostCompactionItem::FinishedReport { .. } => {}
                }
            }
            (false, true)
        }
    }
}

async fn deliver(state: Arc<AppState>, memory: Arc<Mutex<SupervisorMemory>>, delivery: Delivery) {
    let round_started = now_ms();
    let coordinator = delivery.coordinator.clone();
    // CDXC:Coordinators 2026-10-04 WHY: closing a thread and then its coordinator a second apart let a tick queue the thread's "closed" report while the coordinator was still open, and sending it woke the closed coordinator back up. The coordinator is checked again right before sending; a report for a closed one waits until it is resumed.
    let open_state = state.clone();
    let open_key = coordinator.clone();
    let coordinator_open =
        tokio::task::spawn_blocking(move || coordinator_is_open(&open_state, &open_key))
            .await
            .unwrap_or(false);
    let mut failed = false;
    let mut delivered_any = false;
    let mut unattempted_notes: Vec<QueuedCoordinatorNote> = Vec::new();
    let mut unattempted_seqs: HashMap<SessionKey, u64> = HashMap::new();
    if !coordinator_open && delivery.back_line.is_some() {
        // A closed coordinator hears its threads' reports when it is resumed; news of an outage
        // that ended is stale by then.
        if let Ok(mut memory) = memory.lock() {
            memory.back_lines.remove(&coordinator);
        }
    }
    if !coordinator_open && !delivery.limit_resume_threads.is_empty() {
        let keys: Vec<SessionKey> = delivery
            .limit_resume_threads
            .iter()
            .map(|thread| thread.key.clone())
            .collect();
        let check_state = state.clone();
        let expected = coordinator.clone();
        let candidates = delivery.limit_resume_threads.clone();
        let moved = tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&check_state.paths) else {
                return Vec::new();
            };
            candidates
                .into_iter()
                .filter_map(|notice| {
                    let row =
                        coordinators::read_thread(&db, &notice.key.0, &notice.key.1).ok()??;
                    if row.is_resolved() || row.closed_with_coordinator_at.is_some() {
                        return None;
                    }
                    let owner = row.coordinator_key();
                    (owner != expected).then_some((owner, notice))
                })
                .collect()
        })
        .await
        .unwrap_or_default();
        ack_limit_resume_threads(&coordinator, &keys);
        if !moved.is_empty() {
            requeue_limit_resume_threads(moved, now_ms());
        }
    }
    if let Some(line) = delivery.back_line.filter(|_| coordinator_open) {
        let ledger_key = (coordinator.clone(), line.clone());
        let send_request_id = memory
            .lock()
            .map(|mut memory| {
                memory
                    .report_send_ids
                    .entry(ledger_key.clone())
                    .or_insert_with(|| Uuid::new_v4().to_string())
                    .clone()
            })
            .unwrap_or_else(|_| Uuid::new_v4().to_string());
        match send_to_coordinator(&state, &coordinator, &line, &send_request_id).await {
            Ok(()) => {
                delivered_any = true;
                if let Ok(mut memory) = memory.lock() {
                    memory.report_send_ids.remove(&ledger_key);
                    memory.back_lines.remove(&coordinator);
                }
            }
            Err(_) => failed = true,
        }
    }
    if !failed && coordinator_open && !delivery.limit_resume_threads.is_empty() {
        let check_state = state.clone();
        let expected = coordinator.clone();
        let candidates = delivery.limit_resume_threads;
        let checked = tokio::task::spawn_blocking(move || {
            let db = open_gxserver_database(&check_state.paths).ok()?;
            let mut still_mine = Vec::new();
            let mut moved = Vec::new();
            let mut stale_keys = Vec::new();
            for notice in candidates {
                match coordinators::read_thread(&db, &notice.key.0, &notice.key.1) {
                    Ok(Some(row))
                        if !row.is_resolved() && row.closed_with_coordinator_at.is_none() =>
                    {
                        let owner = row.coordinator_key();
                        if owner == expected {
                            still_mine.push(notice);
                        } else {
                            stale_keys.push(notice.key.clone());
                            moved.push((owner, notice));
                        }
                    }
                    Ok(_) => stale_keys.push(notice.key),
                    Err(_) => return None,
                }
            }
            Some((still_mine, moved, stale_keys))
        })
        .await
        .ok()
        .flatten();
        match checked {
            None => failed = true,
            Some((still_mine, moved, stale_keys)) => {
                if !stale_keys.is_empty() {
                    ack_limit_resume_threads(&coordinator, &stale_keys);
                }
                if !moved.is_empty() {
                    requeue_limit_resume_threads(moved, now_ms());
                }
                if !still_mine.is_empty() {
                    let line = format_limit_resume_line(&still_mine);
                    let keys: Vec<SessionKey> =
                        still_mine.iter().map(|thread| thread.key.clone()).collect();
                    let ledger_key = (coordinator.clone(), line.clone());
                    let send_request_id = memory
                        .lock()
                        .map(|mut memory| {
                            memory
                                .report_send_ids
                                .entry(ledger_key.clone())
                                .or_insert_with(|| Uuid::new_v4().to_string())
                                .clone()
                        })
                        .unwrap_or_else(|_| Uuid::new_v4().to_string());
                    match send_to_coordinator(&state, &coordinator, &line, &send_request_id).await {
                        Ok(()) => {
                            delivered_any = true;
                            if let Ok(mut memory) = memory.lock() {
                                memory.report_send_ids.remove(&ledger_key);
                            }
                            ack_limit_resume_threads(&coordinator, &keys);
                        }
                        Err(_) => failed = true,
                    }
                }
            }
        }
    }
    let items = if coordinator_open && !failed {
        delivery.items
    } else {
        for item in delivery.items {
            push_unattempted(item, &mut unattempted_notes, &mut unattempted_seqs);
        }
        Vec::new()
    };
    // CDXC:Coordinators 2026-11-11 FIX:
    // GitHub #554 ("One failed report blocks every later report"): the round stopped at the first report that failed to send, so a report that keeps failing on its own held back every other thread's report to that coordinator for good. A failure now skips only that report; the round tries the next one, and stops at a second failure in a row, which says the coordinator itself is not taking messages (no point paying for every report's send then). The failed one is tried again on the next round, as before.
    let mut failed_in_a_row = 0usize;
    let mut pending_batch: Vec<BatchedPostCompactionItem> = Vec::new();
    let batch_enabled = delivery.batch_post_compaction && items.len() >= 2;
    let mut item_iter = items.into_iter();
    while let Some(item) = item_iter.next() {
        let (report_seq, report) = match item {
            DeliveryItem::Note(note) => {
                let owner = {
                    let check_state = state.clone();
                    let note_thread = note.thread.clone();
                    let expected = coordinator.clone();
                    tokio::task::spawn_blocking(move || {
                        match open_gxserver_database(&check_state.paths) {
                            Ok(db) => live_note_owner(&db, &note_thread, &expected),
                            Err(_) => NoteOwner::DbError,
                        }
                    })
                    .await
                    .unwrap_or(NoteOwner::DbError)
                };
                match owner {
                    NoteOwner::SameCoordinator => {}
                    NoteOwner::MovedTo(new_coord) => {
                        if let Ok(mut memory) = memory.lock() {
                            memory.compactions.reroute_note(&new_coord, note);
                        }
                        crate::server::request_report_retry(&new_coord);
                        continue;
                    }
                    NoteOwner::UnownedOrResolved => continue,
                    NoteOwner::DbError => {
                        unattempted_notes.push(note);
                        failed = true;
                        failed_in_a_row += 1;
                        if failed_in_a_row >= 2 {
                            break;
                        }
                        continue;
                    }
                }
                // Re-check that coordinator is still open and not retired right before sending so
                // a late note never wakes a closed/retired copy; reroute if a verified successor
                // took over mid-round.
                let live_target = {
                    let check_state = state.clone();
                    let cur = coordinator.clone();
                    tokio::task::spawn_blocking(move || {
                        resolve_live_report_target(&check_state, &cur)
                    })
                    .await
                    .ok()
                    .flatten()
                };
                let Some(send_target) = live_target else {
                    unattempted_notes.push(note);
                    break;
                };
                if batch_enabled {
                    pending_batch.push(BatchedPostCompactionItem::Note(note));
                    continue;
                }
                match send_to_coordinator(
                    &state,
                    &send_target,
                    &note.message,
                    &note.send_request_id,
                )
                .await
                {
                    Ok(()) => {
                        delivered_any = true;
                        failed_in_a_row = 0;
                    }
                    Err(_) => {
                        unattempted_notes.push(note);
                        failed = true;
                        failed_in_a_row += 1;
                        if failed_in_a_row >= 2 {
                            break;
                        }
                    }
                }
                continue;
            }
            DeliveryItem::Report { seq, report } => (seq, report),
        };
        // Preserve arrival order whenever a non-Finished report follows buffered post-compaction
        // updates by flushing the batch before preparing or sending the non-batchable report.
        if batch_enabled
            && !pending_batch.is_empty()
            && !matches!(report.kind, ReportKind::Finished { .. })
        {
            let (batch_delivered, batch_failed) = flush_post_compaction_batch(
                &state,
                &memory,
                &coordinator,
                &mut pending_batch,
                &mut unattempted_notes,
                &mut unattempted_seqs,
            )
            .await;
            if batch_delivered {
                delivered_any = true;
                failed_in_a_row = 0;
            }
            if batch_failed {
                failed = true;
                failed_in_a_row += 1;
                if failed_in_a_row >= 2 {
                    push_unattempted(
                        DeliveryItem::Report {
                            seq: report_seq,
                            report,
                        },
                        &mut unattempted_notes,
                        &mut unattempted_seqs,
                    );
                    break;
                }
            }
        }
        if let ReportKind::Waiting { key, .. } = &report.kind {
            let (check_state, thread, key) = (state.clone(), report.thread.clone(), key.clone());
            let waits =
                tokio::task::spawn_blocking(move || still_waits_on(&check_state, &thread, &key))
                    .await
                    .unwrap_or(true);
            if !waits {
                continue;
            }
        }
        // A stall report worded on the tick is dropped when the transcript moved since; its first
        // round nudges the thread before the coordinator hears of it.
        let mut stall_last_row = None;
        let mut stall_nudge = None;
        // Quiet reports can wait behind another delivery. Never mute a real result
        // or cut-off turn. Those end the wait and take the usual recovery path.
        if matches!(
            &report.kind,
            ReportKind::Stalled { .. } | ReportKind::IdleWaiting { .. }
        ) && coordinators::task_wait::detail(
            &report.thread.project_id,
            &report.thread.session_id,
        )
        .is_some()
        {
            continue;
        }
        if let ReportKind::Stalled { due } = &report.kind {
            if crate::session_self_heal::daemon_lost(
                &report.thread.project_id,
                &report.thread.session_id,
            ) {
                continue;
            }
            let (check_state, thread) = (state.clone(), report.thread.clone());
            let (seen, quiet_since) = (due.transcript_seen, due.quiet_since);
            // The session as it is now, not as the tick saw it: a reload in between changes its
            // transcript and its launch stamp.
            let row = tokio::task::spawn_blocking(move || {
                fresh_session(&check_state, &thread)
                    .and_then(|session| coordinators::stall_last_row(&session, seen, quiet_since))
            })
            .await
            .ok()
            .flatten();
            match row {
                Some(row) => stall_last_row = row,
                None => continue,
            }
            if due.round == 1 {
                let allow_heal = {
                    let check_state = state.clone();
                    let coord_pid = report.thread.coordinator_project_id.clone();
                    let coord_sid = report.thread.coordinator_session_id.clone();
                    tokio::task::spawn_blocking(move || {
                        open_gxserver_database(&check_state.paths)
                            .map(|db| {
                                let repo = DomainRepository::new(
                                    &db,
                                    check_state.metadata.server_id.as_str(),
                                );
                                coordinators::control::config(&db, &(coord_pid.clone(), coord_sid))
                                    .ok()
                                    .and_then(|c| c.auto_heal)
                                    .unwrap_or_else(|| {
                                        coordinators::coordinator_auto_heal_enabled(
                                            &check_state.paths,
                                            &repo,
                                            &coord_pid,
                                        )
                                    })
                            })
                            .unwrap_or(true)
                    })
                    .await
                    .unwrap_or(true)
                };
                if allow_heal {
                    stall_nudge = Some(nudge_thread(&state, &memory, &report.thread, due).await);
                }
            }
        }
        // An idle report is dropped when the thread started a turn since; its first round nudges
        // the thread (which wakes a sleeping one) before the coordinator hears of it.
        if let ReportKind::IdleWaiting { due } = &report.kind {
            let (check_state, thread) = (state.clone(), report.thread.clone());
            let idle = tokio::task::spawn_blocking(move || still_idle(&check_state, &thread))
                .await
                .unwrap_or(true);
            if !idle {
                continue;
            }
            if due.round == 1 {
                let allow_heal = {
                    let check_state = state.clone();
                    let coord_pid = report.thread.coordinator_project_id.clone();
                    let coord_sid = report.thread.coordinator_session_id.clone();
                    tokio::task::spawn_blocking(move || {
                        open_gxserver_database(&check_state.paths)
                            .map(|db| {
                                let repo = DomainRepository::new(
                                    &db,
                                    check_state.metadata.server_id.as_str(),
                                );
                                coordinators::control::config(&db, &(coord_pid.clone(), coord_sid))
                                    .ok()
                                    .and_then(|c| c.auto_heal)
                                    .unwrap_or_else(|| {
                                        coordinators::coordinator_auto_heal_enabled(
                                            &check_state.paths,
                                            &repo,
                                            &coord_pid,
                                        )
                                    })
                            })
                            .unwrap_or(true)
                    })
                    .await
                    .unwrap_or(true)
                };
                if allow_heal {
                    stall_nudge = Some(
                        send_nudge(
                            &state,
                            &memory,
                            &report.thread.key(),
                            due.reason.nudge_message(),
                            idle_nudge_send_key(due),
                        )
                        .await,
                    );
                }
            }
        }
        let thread_ref = report.sender.global_ref.clone();
        let mut saved_queued_replies: Vec<String> = memory
            .lock()
            .ok()
            .and_then(|memory| {
                memory
                    .compaction_queued_replies
                    .get(&report.thread.key())
                    .cloned()
            })
            .unwrap_or_default();
        let saved_queued_count = saved_queued_replies.len();
        let (body, finished_text) = match &report.kind {
            ReportKind::Finished { cut_off } => {
                use crate::notification_feed::body::{finished_turn_reply, FinishedTurnReply};
                let session = report.session.clone();
                let reported_ms = report
                    .thread
                    .reported_at
                    .as_deref()
                    .and_then(parse_iso_ms_opt);
                // Turns that ended since the last report count from the thread's start when it has
                // never reported.
                let since_ms = reported_ms.or_else(|| parse_iso_ms_opt(&report.thread.created_at));
                // A reply we already forwarded is not this turn's report.
                let (mut reply, mut unreported_earlier) = tokio::task::spawn_blocking(move || {
                    let Some(session) = session.as_ref() else {
                        return (None, Vec::new());
                    };
                    let earlier = since_ms
                        .map(|since| {
                            crate::notification_feed::body::unreported_earlier_turns(session, since)
                        })
                        .unwrap_or_default();
                    (Some(finished_turn_reply(session, reported_ms)), earlier)
                })
                .await
                .unwrap_or((None, Vec::new()));
                // CDXC:Coordinators 2026-12-18 DECISION (Q1125 `quieter-worker-wakes`):
                // 5 of 46 wakes on Ghostex PM v2 were "final message could not be read" because
                // `deliver()` read a stale session snapshot once right after `FINISH_STABILITY_MS`
                // while Claude/Codex was still flushing its final text row (or starting its next
                // turn). Retry up to twice with a fresh SQLite session read after short sleeps,
                // aborting cleanly if the thread went back to Working.
                if !*cut_off && matches!(reply, None | Some(FinishedTurnReply::Unreadable)) {
                    let mut restarted_working = false;
                    for delay_ms in [1_000_i64, 2_000_i64] {
                        tokio::time::sleep(Duration::from_millis(
                            coordinators::test_scaled(delay_ms).max(0) as u64,
                        ))
                        .await;
                        let (retry_state, retry_thread) = (state.clone(), report.thread.clone());
                        let (still_working, retried, retried_earlier) =
                            tokio::task::spawn_blocking(move || {
                                let Some(fresh) = fresh_session(&retry_state, &retry_thread) else {
                                    return (false, None, Vec::new());
                                };
                                let now = coordinators::now_iso();
                                let working = coordinators::classify_thread_live(
                                    Some(&fresh),
                                    coordinators::ThreadProgress::of(&retry_thread),
                                    &now,
                                ) == ThreadState::Working;
                                if working {
                                    return (true, None, Vec::new());
                                }
                                // Turns whose text was not flushed at the first read ride along
                                // too, or settling this report would skip them for good.
                                let earlier = since_ms
                                    .map(|since| {
                                        crate::notification_feed::body::unreported_earlier_turns(
                                            &fresh, since,
                                        )
                                    })
                                    .unwrap_or_default();
                                (
                                    false,
                                    Some(finished_turn_reply(&fresh, reported_ms)),
                                    earlier,
                                )
                            })
                            .await
                            .unwrap_or((false, None, Vec::new()));
                        if still_working {
                            restarted_working = true;
                            break;
                        }
                        if matches!(
                            retried,
                            Some(FinishedTurnReply::New(_) | FinishedTurnReply::AlreadyReported)
                        ) {
                            reply = retried;
                            for text in retried_earlier {
                                if !unreported_earlier.contains(&text) {
                                    unreported_earlier.push(text);
                                }
                            }
                            break;
                        }
                    }
                    if restarted_working {
                        continue;
                    }
                }
                // GitHub #1525 (CDXC in coordinators/earlier_turns.rs): a turn that ended moments
                // before this one rides along with this report instead of being lost.
                for text in unreported_earlier {
                    if !saved_queued_replies.contains(&text) {
                        saved_queued_replies.push(text);
                    }
                }
                // GitHub #748 (CDXC in notification_feed/body.rs): no turn ended since the last
                // report, so there is nothing to report; the mark that queued it is cleared, only
                // while no report was recorded meanwhile, so the next tick does not queue it again.
                if !*cut_off
                    && saved_queued_replies.is_empty()
                    && matches!(reply, Some(FinishedTurnReply::AlreadyReported))
                {
                    let (settle_state, thread) = (state.clone(), report.thread.clone());
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Ok(db) = open_gxserver_database(&settle_state.paths) {
                            let _ = coordinators::clear_thread_observed_working_since_report(
                                &db,
                                &thread.project_id,
                                &thread.session_id,
                                thread.reported_at.as_deref(),
                            );
                        }
                    })
                    .await;
                    let _ = state.logger.log_routine(
                        crate::logging::DiagnosticLogScenario::ServerLifecycle,
                        GxserverLogInput {
                            level: LogLevel::Info,
                            event: "coordinatorReportAlreadyDelivered".to_string(),
                            server_id: Some(state.metadata.server_id.clone()),
                            request_id: None,
                            client: None,
                            duration_ms: None,
                            error: None,
                            details: Some(json!({
                                "coordinatorProjectId": coordinator.0,
                                "coordinatorSessionId": coordinator.1,
                                "threadSessionId": report.thread.session_id,
                                "reportedAt": report.thread.reported_at,
                            })),
                        },
                    );
                    continue;
                }
                let message = match reply {
                    Some(FinishedTurnReply::New(text)) => Some(text),
                    _ => None,
                };
                let (v2_state, v2_coord) = (state.clone(), coordinator.clone());
                let coordinator_is_v2 = tokio::task::spawn_blocking(move || {
                    open_gxserver_database(&v2_state.paths)
                        .map(|db| coordinators::is_coordinator_v2(&db, &v2_coord))
                        .unwrap_or(false)
                })
                .await
                .unwrap_or(false);
                let hold_check = |text: &str| {
                    if coordinator_is_v2 {
                        coordinators::should_hold_finished_report_v2(text, &report.thread)
                    } else {
                        coordinators::should_hold_finished_report(text, &report.thread)
                    }
                };
                // A page the thread published with `ghostex show` but has not reached the
                // coordinator yet is forwarded below, and an `item done` (with or without --wake)
                // reaches its wake and waiter checks below; a held reply would leave them behind
                // until the thread's next real report.
                let v2_must_deliver = coordinator_is_v2
                    && (coordinators::peek_thread_turn_needs_delivery(&report.thread.key()) || {
                        let (pages_state, pages_thread) = (state.clone(), report.thread.clone());
                        tokio::task::spawn_blocking(move || {
                            !unforwarded_published_page_ids(
                                &pages_state,
                                &pages_thread.project_id,
                                &pages_thread.session_id,
                            )
                            .is_empty()
                        })
                        .await
                        .unwrap_or(false)
                    });
                let hold_check = |text: &str| !v2_must_deliver && hold_check(text);
                let earlier_for_hold =
                    earlier_queued_replies(&saved_queued_replies, message.as_deref());
                let has_real_earlier = earlier_for_hold.iter().any(|text| !hold_check(text));
                let slow_retry = report
                    .session
                    .as_ref()
                    .and_then(crate::accounts::api_errors::slow_retry_note);
                // A GBot's chat working on work handed to it says whose report it is ("Researcher
                // reports on A12"), server/src/gbots/assign.rs.
                let (heading_state, heading_key) = (state.clone(), report.thread.key());
                let heading = tokio::task::spawn_blocking(move || {
                    crate::gbots::assignment_report_heading(
                        &heading_state,
                        &heading_key.0,
                        &heading_key.1,
                    )
                })
                .await
                .ok()
                .flatten();
                // GitHub #809 (CDXC in coordinators/held_reports.rs): hold in-between turns that
                // carry no result so they ride along with the thread's next real report instead of
                // waking the coordinator. On v2 (Q1125 `quieter-worker-wakes`), also hold mid-work
                // `In progress` / `Kicked off` worker replies into the passive digest & In progress
                // row when they carry no blocker/error/Needs-you. Never hold when an earlier
                // compaction-queued turn carried a real result.
                if !*cut_off
                    && !has_real_earlier
                    && slow_retry.is_none()
                    && heading.is_none()
                    && message.as_deref().is_some_and(|text| {
                        hold_check(text) && !crate::visual_pages::has_page_blocks(text)
                    })
                {
                    let held_text = message.unwrap_or_default();
                    let held_at = now_ms();
                    let thread_key = report.thread.key();
                    let (held_snapshot, held_version, held_count) = memory
                        .lock()
                        .map(|mut memory| {
                            let list = memory.held_reports.entry(thread_key.clone()).or_default();
                            for earlier in &earlier_for_hold {
                                list.push(coordinators::HeldThreadReport::new(earlier, held_at));
                            }
                            list.push(coordinators::HeldThreadReport::new(&held_text, held_at));
                            let len = list.len();
                            memory.held_reports_version =
                                memory.held_reports_version.saturating_add(1);
                            if saved_queued_count > 0 {
                                if let Some(saved) =
                                    memory.compaction_queued_replies.get_mut(&thread_key)
                                {
                                    let drain = saved_queued_count.min(saved.len());
                                    saved.drain(..drain);
                                    if saved.is_empty() {
                                        memory.compaction_queued_replies.remove(&thread_key);
                                    }
                                }
                            }
                            (
                                memory.held_reports.clone(),
                                memory.held_reports_version,
                                len,
                            )
                        })
                        .unwrap_or_default();
                    let (save_state, thread, settled_text, digest_coord, sender_title) = (
                        state.clone(),
                        report.thread.clone(),
                        held_text.clone(),
                        coordinator.clone(),
                        report.sender.title.clone(),
                    );
                    let _ = tokio::task::spawn_blocking(move || {
                        coordinators::save_held_reports_versioned(
                            &save_state.paths,
                            &held_snapshot,
                            held_version,
                        );
                        if let Ok(db) = open_gxserver_database(&save_state.paths) {
                            if coordinators::is_coordinator_v2(&db, &digest_coord) {
                                let _ = coordinators::note_thread_progress(
                                    &db,
                                    &digest_coord,
                                    &thread.key(),
                                    &settled_text,
                                );
                                let excerpt = coordinators::report_headline(&settled_text, 140);
                                if !excerpt.is_empty() {
                                    coordinators::record_coordinator_digest(
                                        &db,
                                        &digest_coord,
                                        &format!(
                                            "Thread \"{sender_title}\" still in progress: {excerpt}"
                                        ),
                                    );
                                }
                            }
                        }
                        settle_report(&save_state, &thread, Some(&settled_text), None, false);
                    })
                    .await;
                    let _ = state.logger.log_routine(
                        crate::logging::DiagnosticLogScenario::ServerLifecycle,
                        GxserverLogInput {
                            level: LogLevel::Info,
                            event: "coordinatorReportHeld".to_string(),
                            server_id: Some(state.metadata.server_id.clone()),
                            request_id: None,
                            client: None,
                            duration_ms: None,
                            error: None,
                            details: Some(json!({
                                "coordinatorProjectId": coordinator.0,
                                "coordinatorSessionId": coordinator.1,
                                "threadSessionId": report.thread.session_id,
                                "heldCount": held_count,
                            })),
                        },
                    );
                    continue;
                }
                // A Live page the thread showed (pasted in its reply OR published with
                // `ghostex show` without pasting the block, Q676) becomes the coordinator's own
                // page, so the user answers it in the coordinator's Inbox (visual_pages/forward.rs,
                // CDXC:Coordinators 2026-11-29).
                let (message, page_note) = {
                    let forward_state = state.clone();
                    let coordinator_ref = crate::ids::create_global_session_ref(
                        state.metadata.server_id.as_str(),
                        &coordinator.0,
                        &coordinator.1,
                    );
                    let thread_project = report.thread.project_id.clone();
                    let thread_session = report.thread.session_id.clone();
                    let original = message.clone();
                    tokio::task::spawn_blocking(move || {
                        let text = original.as_deref().unwrap_or_default();
                        let thread_key = format!("{thread_project}:{thread_session}");
                        let extra_ids = unforwarded_published_page_ids(
                            &forward_state,
                            &thread_project,
                            &thread_session,
                        );
                        if !crate::visual_pages::has_page_blocks(text) && extra_ids.is_empty() {
                            return (original, None);
                        }
                        let (forwarded, handled) =
                            crate::visual_pages::forward_unpasted_thread_pages(
                                &forward_state,
                                &coordinator_ref,
                                text,
                                &extra_ids,
                                |id| {
                                    crate::visual_pages::stored_page(
                                        &forward_state.paths.root_dir,
                                        id,
                                    )
                                },
                                |id| {
                                    crate::visual_pages::stored_page(
                                        &forward_state.paths.root_dir,
                                        id,
                                    )
                                },
                            );
                        if !handled.is_empty() {
                            if let Ok(db) =
                                crate::storage::open_gxserver_database(&forward_state.paths)
                            {
                                crate::visual_pages::note_forwarded_thread_pages(
                                    &db,
                                    &thread_key,
                                    &handled,
                                );
                            }
                        }
                        let note = crate::visual_pages::forwarded_note(&forwarded);
                        let next_message = if forwarded.message.is_empty() {
                            original
                        } else {
                            Some(forwarded.message)
                        };
                        (next_message, note)
                    })
                    .await
                    .unwrap_or((message, None))
                };
                let body = report_body(
                    &if *cut_off {
                        ThreadReport::CutOff {
                            message: message.as_deref(),
                        }
                    } else {
                        ThreadReport::Finished {
                            message: message.as_deref(),
                        }
                    },
                    &thread_ref,
                );
                let body = match page_note {
                    Some(note) => format!("{body}\n\n{note}"),
                    None => body,
                };
                let body = match slow_retry {
                    Some(note) => format!("{body}\n\n{note}"),
                    None => body,
                };
                let smoke_leftovers = if coordinators::is_smoke_or_test_text(&report.sender.title)
                    || coordinators::is_smoke_or_test_text(&report.thread.task)
                {
                    let leftover_state = state.clone();
                    let exclude = vec![coordinator.clone(), report.thread.key()];
                    let since = report.thread.created_at.clone();
                    tokio::task::spawn_blocking(move || {
                        let db = open_gxserver_database(&leftover_state.paths).ok()?;
                        let repo =
                            DomainRepository::new(&db, leftover_state.metadata.server_id.as_str());
                        coordinators::leftover_sessions_note(&repo, &exclude, Some(&since))
                    })
                    .await
                    .ok()
                    .flatten()
                } else {
                    None
                };
                let body = match smoke_leftovers {
                    Some(note) => format!("{body}\n\n{note}"),
                    None => body,
                };
                let body = match heading {
                    Some(heading) => format!("{heading}\n\n{body}"),
                    None => body,
                };
                (body, Some(message.unwrap_or_default()))
            }
            ReportKind::Waiting { summary, .. } => {
                let mut body = report_body(&ThreadReport::Waiting { prompt: summary }, &thread_ref);
                if report
                    .session
                    .as_ref()
                    .and_then(|s| coordinators::thread_wait_info(s, ThreadState::Waiting))
                    .is_some_and(|info| info.kind == coordinators::ThreadWaitKind::AgentExited)
                {
                    if let Some(note) = dropped_items_note_for_dead_thread(
                        &state,
                        &coordinator,
                        &report.thread.key(),
                    )
                    .await
                    {
                        body = format!("{body}\n\n{note}");
                    }
                }
                (body, None)
            }
            ReportKind::Closed => {
                let mut body = report_body(&ThreadReport::Closed, &thread_ref);
                if let Some(note) =
                    dropped_items_note_for_dead_thread(&state, &coordinator, &report.thread.key())
                        .await
                {
                    body = format!("{body}\n\n{note}");
                }
                (body, None)
            }
            ReportKind::Undelivered {
                excerpt, evidence, ..
            } => (
                report_body(
                    &ThreadReport::Undelivered {
                        excerpt,
                        evidence: evidence.as_deref(),
                    },
                    &thread_ref,
                ),
                None,
            ),
            ReportKind::IdleWaiting { due } => (
                report_body(
                    &ThreadReport::IdleWaiting {
                        // Whole rounds, so a retried report is the same text (and send).
                        idle_minutes: coordinators::minutes_of(
                            i64::from(due.round) * coordinators::idle_round_ms(),
                        ),
                        idle_since: &coordinators::iso_from_ms(due.since).unwrap_or_default(),
                        reason: due.reason.into(),
                        nudge: match &stall_nudge {
                            Some(Ok(())) => coordinators::StallNudge::Sent,
                            Some(Err(error)) => coordinators::StallNudge::Failed(error),
                            None => coordinators::StallNudge::Earlier,
                        },
                        stuck: due.round >= coordinators::IDLE_STUCK_ROUNDS,
                    },
                    &thread_ref,
                ),
                None,
            ),
            ReportKind::SelfHeal {
                report: heal_report,
            } => {
                let mut body = crate::session_self_heal::report_text(heal_report, &thread_ref);
                if matches!(
                    heal_report.kind,
                    crate::session_self_heal::HealReportKind::GaveUp { .. }
                ) {
                    if let Some(note) = dropped_items_note_for_dead_thread(
                        &state,
                        &coordinator,
                        &report.thread.key(),
                    )
                    .await
                    {
                        body = format!("{body}\n\n{note}");
                    }
                }
                (body, None)
            }
            ReportKind::Stalled { due } => (
                report_body(
                    &ThreadReport::Stalled {
                        // Whole rounds, so a retried report is the same text (and send).
                        quiet_minutes: coordinators::minutes_of(
                            i64::from(due.round) * coordinators::quiet_round_ms(),
                        ),
                        quiet_since: &coordinators::iso_from_ms(due.quiet_since)
                            .unwrap_or_default(),
                        last_row: stall_last_row.as_deref(),
                        nudge: match &stall_nudge {
                            Some(Ok(())) => coordinators::StallNudge::Sent,
                            Some(Err(error)) => coordinators::StallNudge::Failed(error),
                            None => coordinators::StallNudge::Earlier,
                        },
                        stuck: due.round >= coordinators::THREAD_STUCK_ROUNDS,
                    },
                    &thread_ref,
                ),
                None,
            ),
            ReportKind::HeldIdleFlush => (String::new(), None),
        };
        let earlier_turns = earlier_queued_replies(&saved_queued_replies, finished_text.as_deref());
        let held_for_thread: Vec<coordinators::HeldThreadReport> = memory
            .lock()
            .ok()
            .and_then(|memory| memory.held_reports.get(&report.thread.key()).cloned())
            .unwrap_or_default();
        let held_count = held_for_thread.len();
        let body = if matches!(report.kind, ReportKind::HeldIdleFlush) {
            if held_for_thread.is_empty() {
                continue;
            }
            coordinators::append_earlier_turns(
                coordinators::idle_flush_report_body(&held_for_thread, &thread_ref),
                &earlier_turns,
            )
        } else {
            let body = coordinators::append_earlier_turns(body, &earlier_turns);
            coordinators::append_held_reports(body, &held_for_thread)
        };
        let message = agent_message(&report.sender, &body);
        let report_key = (coordinator.clone(), message.clone());
        let send_request_id = memory
            .lock()
            .map(|mut memory| {
                memory
                    .report_send_ids
                    .entry(report_key.clone())
                    .or_insert_with(|| Uuid::new_v4().to_string())
                    .clone()
            })
            .unwrap_or_else(|_| Uuid::new_v4().to_string());
        // Coordinators v2: evaluate whether this report was already handled directly via the
        // Inbox (self-completed `item done`, direct worker question page / `fromThread` ask, or
        // round-1 silent stall/idle nudge) so the coordinator is not woken needlessly.
        // Existing v1 coordinators keep full v1 report wake-ups until converted.
        let coord_is_v2 = open_gxserver_database(&state.paths)
            .map(|db| coordinators::is_coordinator_v2(&db, &coordinator))
            .unwrap_or(false);
        let mut extra_wake_notes: Vec<String> = Vec::new();
        let (suppress_wake, auto_resolve_thread, suppress_digest): (bool, bool, Option<String>) =
            if !coord_is_v2 {
                (false, false, None)
            } else {
                match &report.kind {
                    ReportKind::Stalled { due }
                        if due.round == 1 && matches!(stall_nudge, Some(Ok(()))) =>
                    {
                        (
                            true,
                            false,
                            Some(format!(
                                "Nudged quiet thread \"{}\" ({}); will alert if still quiet next round",
                                report.sender.title, thread_ref
                            )),
                        )
                    }
                    ReportKind::IdleWaiting { due }
                        if due.round == 1 && matches!(stall_nudge, Some(Ok(()))) =>
                    {
                        (
                            true,
                            false,
                            Some(format!(
                                "Nudged idle thread \"{}\" ({}); will alert if still idle next round",
                                report.sender.title, thread_ref
                            )),
                        )
                    }
                    ReportKind::Finished { cut_off: false } => {
                        let self_action =
                            coordinators::take_thread_self_actions(&report.thread.key());
                        let had_page_failure = body.contains("could not publish a page");
                        let reply_str = finished_text.as_deref().unwrap_or_default();
                        let needs_coord = reply_needs_coordinator_attention(
                            reply_str,
                            self_action
                                .as_ref()
                                .is_some_and(|a| a.asks.iter().any(|(_, _, _, holds)| *holds)),
                        );
                        if let Some(action) = self_action {
                            if action.waiting_on_direct_user_input()
                                && !action.wake_requested
                                && !had_page_failure
                            {
                                let mut parts = Vec::new();
                                for (_, title, tags) in &action.question_pages {
                                    parts.push(format!("page \"{title}\" ({})", tags.join(",")));
                                }
                                for (item_ref, tag, _, holds) in &action.asks {
                                    let kind = if *holds { "blocked" } else { "ping" };
                                    parts.push(format!("{item_ref} {tag} [{kind}]"));
                                }
                                (
                                    true,
                                    false,
                                    Some(format!(
                                        "Thread \"{}\" asked the user directly ({}) and waits for their answer",
                                        report.sender.title,
                                        parts.join(", ")
                                    )),
                                )
                            } else if let Some(ref done_ref) = action.item_done_ref {
                                let (
                                    unblocked_waiters,
                                    still_waiting,
                                    has_unshown_page,
                                    open_ask_tags,
                                    unblocked_details,
                                    parent_ready_note,
                                    post_merge_note,
                                ) = {
                                    let wait_state = state.clone();
                                    let coord_key = coordinator.clone();
                                    let th_key = report.thread.key();
                                    let target_ref = done_ref.clone();
                                    tokio::task::spawn_blocking(move || {
                                        let Ok(db) = open_gxserver_database(&wait_state.paths)
                                        else {
                                            return (
                                                Vec::new(),
                                                Vec::new(),
                                                false,
                                                Vec::new(),
                                                Vec::new(),
                                                None,
                                                None,
                                            );
                                        };
                                        let thread_rows =
                                            coordinators::cached_thread_rows(&coord_key);
                                        let (unblocked, waiting) =
                                            coordinators::waiters_after_item_done(
                                                &db,
                                                &coord_key,
                                                &thread_rows,
                                                &target_ref,
                                            );
                                        let items = coordinators::list_work_items(&db, &coord_key)
                                            .unwrap_or_default();
                                        let unblocked_details: Vec<String> = unblocked
                                            .iter()
                                            .map(|wref| {
                                                items
                                                    .iter()
                                                    .find(|it| {
                                                        it.reference().eq_ignore_ascii_case(wref)
                                                    })
                                                    .map(|it| format!("{wref} (\"{}\")", it.title))
                                                    .unwrap_or_else(|| wref.clone())
                                            })
                                            .collect();
                                        // CDXC:Coordinators 2026-12-13 DECISION (W181, Q1119
                                        // `unowned-pipeline-wake` + Q1120 `control-panel-workflows`):
                                        // (1) If closing `done_ref` left an open parent with 0
                                        //     remaining open children, wake the coordinator to
                                        //     advance/close that parent.
                                        // (2) If `done_ref` landed on `main` while its Outcome
                                        //     Target requires an app/device rebuild OR an
                                        //     owner-enabled Authorized Workflow enables post-merge
                                        //     rebuilds, wake the coordinator immediately so there
                                        //     is zero unowned gap after merge.
                                        let done_item = items.iter().find(|it| {
                                            it.reference().eq_ignore_ascii_case(&target_ref)
                                        });
                                        let parent_ready_note = done_item.and_then(|di| {
                                            let pnum = di.parent_number?;
                                            let parent = items.iter().find(|p| {
                                                p.number == pnum
                                                    && p.dropped_at.is_none()
                                                    && p.finished_at.is_none()
                                                    && p.status != "finished"
                                            })?;
                                            let open_sibs = items.iter().any(|s| {
                                                s.parent_number == Some(pnum)
                                                    && s.dropped_at.is_none()
                                                    && s.finished_at.is_none()
                                                    && s.status != "finished"
                                            });
                                            (!open_sibs).then(|| {
                                                format!(
                                                    "All sub-items of {} (\"{}\") are finished; advance or close {} to complete the task.",
                                                    parent.reference(),
                                                    parent.title,
                                                    parent.reference()
                                                )
                                            })
                                        });
                                        let post_merge_note = done_item.and_then(|di| {
                                            let mut blocks: Vec<String> = Vec::new();
                                            if di.landed.eq_ignore_ascii_case("main") {
                                                let meta = coordinators::read_item_outcome(
                                                    &db, &coord_key, di.number,
                                                );
                                                let parent_target =
                                                    di.parent_number.and_then(|pnum| {
                                                        let pm = coordinators::read_item_outcome(
                                                            &db, &coord_key, pnum,
                                                        );
                                                        (!pm.target.trim().is_empty())
                                                            .then_some(pm.target)
                                                    });
                                                let requested_target =
                                                    if !meta.target.trim().is_empty() {
                                                        Some(meta.target.as_str())
                                                    } else {
                                                        parent_target.as_deref()
                                                    };
                                                if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                                                    &db,
                                                    &coord_key,
                                                    coordinators::RuleTrigger::AfterMerge,
                                                    Some(&di.reference()),
                                                    Some(&di.title),
                                                    requested_target,
                                                ) {
                                                    blocks.push(block);
                                                }
                                            }
                                            if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                                                &db,
                                                &coord_key,
                                                coordinators::RuleTrigger::AfterDone,
                                                Some(&di.reference()),
                                                Some(&di.title),
                                                None,
                                            ) {
                                                blocks.push(block);
                                            }
                                            (!blocks.is_empty()).then(|| blocks.join("\n\n"))
                                        });
                                        // GitHub #1499 (Q1064): keep a worker thread open while an
                                        // ask it posted (`needs-you add`) is still unanswered,
                                        // including on the work item it just finished.
                                        let open_asks: Vec<String> = items
                                            .iter()
                                            .filter(|it| it.dropped_at.is_none())
                                            .flat_map(|it| it.asks.iter())
                                            .filter(|ask| {
                                                ask.is_open()
                                                    && ask.from_thread.as_ref().is_some_and(|ft| {
                                                        ft.project_id == th_key.0
                                                            && ft.session_id == th_key.1
                                                    })
                                            })
                                            .map(|ask| ask.tag.trim().to_string())
                                            .filter(|tag| !tag.is_empty())
                                            .collect();
                                        let unshown = coordinators::unshown_page_title_for_thread(
                                            &db, &coord_key, &th_key,
                                        )
                                        .is_some();
                                        (
                                            unblocked,
                                            waiting,
                                            unshown,
                                            open_asks,
                                            unblocked_details,
                                            parent_ready_note,
                                            post_merge_note,
                                        )
                                    })
                                    .await
                                    .unwrap_or((
                                        Vec::new(),
                                        Vec::new(),
                                        false,
                                        Vec::new(),
                                        Vec::new(),
                                        None,
                                        None,
                                    ))
                                };
                                if !unblocked_details.is_empty() {
                                    extra_wake_notes.push(format!(
                                        "Unblocked items ready to start: {}.",
                                        unblocked_details.join(", ")
                                    ));
                                }
                                if let Some(ref pnote) = parent_ready_note {
                                    extra_wake_notes.push(pnote.clone());
                                }
                                if let Some(ref mnote) = post_merge_note {
                                    extra_wake_notes.push(mnote.clone());
                                }
                                let has_waiter = !unblocked_waiters.is_empty();
                                let needs_pipeline_wake =
                                    parent_ready_note.is_some() || post_merge_note.is_some();
                                let quiet_done = !action.wake_requested
                                    && !has_waiter
                                    && !needs_pipeline_wake
                                    && !has_unshown_page
                                    && !needs_coord
                                    && !had_page_failure;
                                let auto_resolve = open_ask_tags.is_empty();
                                let summary =
                                    action.item_done_summary.as_deref().unwrap_or_default();
                                let delivery_note = action
                                    .item_done_delivery
                                    .as_deref()
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or("status posted");
                                let mut state_note = if auto_resolve {
                                    format!("{delivery_note}, auto-resolved")
                                } else {
                                    format!(
                                        "{delivery_note}, kept open for {}",
                                        open_ask_tags.join(", ")
                                    )
                                };
                                if !still_waiting.is_empty() {
                                    let waiting_parts: Vec<String> = still_waiting
                                        .iter()
                                        .map(|(wref, rem)| format!("{wref} still waits on {rem}"))
                                        .collect();
                                    state_note.push_str("; ");
                                    state_note.push_str(&waiting_parts.join(", "));
                                }
                                (
                                    quiet_done,
                                    auto_resolve,
                                    quiet_done.then(|| {
                                        format!(
                                            "Thread \"{}\" completed {done_ref} ({state_note}): {summary}",
                                            report.sender.title
                                        )
                                    }),
                                )
                            } else {
                                (false, false, None)
                            }
                        } else if let Some((recent_ref, _)) =
                            coordinators::recent_thread_done_ref(&report.thread.key())
                        {
                            // CDXC:Coordinators 2026-12-12 DECISION (`Q1095 persist-self-actions`):
                            // A worker that just completed its item cleanly and emits a short
                            // wrap-up turn ("nothing to push", "branch cleaned") without any new
                            // open work item, blocker, error, PR, or unshown page stays quiet in
                            // the passive digest instead of waking the v2 coordinator.
                            let has_open_item_or_unshown = {
                                let check_state = state.clone();
                                let coord_key = coordinator.clone();
                                let th_key = report.thread.key();
                                tokio::task::spawn_blocking(move || {
                                    let Ok(db) = open_gxserver_database(&check_state.paths) else {
                                        return true;
                                    };
                                    let items = coordinators::list_work_items(&db, &coord_key)
                                        .unwrap_or_default();
                                    let has_open = items.iter().any(|it| {
                                        it.dropped_at.is_none()
                                            && it.finished_at.is_none()
                                            && it.status != "finished"
                                            && it.has_thread(&th_key.0, &th_key.1)
                                    });
                                    let unshown = coordinators::unshown_page_title_for_thread(
                                        &db, &coord_key, &th_key,
                                    )
                                    .is_some();
                                    has_open || unshown
                                })
                                .await
                                .unwrap_or(true)
                            };
                            let quiet_followup = !has_open_item_or_unshown
                                && !needs_coord
                                && !had_page_failure
                                && !coordinators::report_needs_user_or_blocked(reply_str)
                                && !coordinators::reply_has_blocker_error_or_pr(reply_str)
                                && !crate::visual_pages::has_page_blocks(reply_str);
                            if quiet_followup {
                                let excerpt = coordinators::report_headline(reply_str, 120);
                                let line = if excerpt.is_empty() {
                                    format!(
                                        "Thread \"{}\" wrapped up after completing {recent_ref}",
                                        report.sender.title
                                    )
                                } else {
                                    format!(
                                        "Thread \"{}\" wrapped up after completing {recent_ref}: {excerpt}",
                                        report.sender.title
                                    )
                                };
                                (true, false, Some(line))
                            } else {
                                (false, false, None)
                            }
                        } else {
                            (false, false, None)
                        }
                    }
                    _ => (false, false, None),
                }
            };
        // Re-check ownership AND coordinator liveness/handoff right before sending or suppressing:
        // if the thread was adopted by another coordinator or this coordinator retired/closed
        // while this delivery was in flight, never wake a closed/retired copy.
        let (still_owned, live_target) = {
            let check_state = state.clone();
            let th_key = report.thread.key();
            let expected = coordinator.clone();
            tokio::task::spawn_blocking(move || {
                let Ok(db) = open_gxserver_database(&check_state.paths) else {
                    return (true, Some(expected));
                };
                let owned = coordinators::read_thread(&db, &th_key.0, &th_key.1)
                    .ok()
                    .flatten()
                    .is_some_and(|row| row.coordinator_key() == expected);
                let target = resolve_live_report_target_with_db(&check_state, &db, &expected);
                (owned, target)
            })
            .await
            .unwrap_or((true, Some(coordinator.clone())))
        };
        if !still_owned {
            continue;
        }
        let Some(send_target) = live_target else {
            continue;
        };
        let final_message = if !suppress_wake && !extra_wake_notes.is_empty() {
            let enriched_body = format!("{body}\n\n{}", extra_wake_notes.join("\n"));
            agent_message(&report.sender, &enriched_body)
        } else {
            message
        };
        if batch_enabled && !suppress_wake && matches!(report.kind, ReportKind::Finished { .. }) {
            let gbots_finished = match &report.kind {
                ReportKind::Finished { cut_off: false } => Some(true),
                _ => None,
            };
            pending_batch.push(BatchedPostCompactionItem::FinishedReport {
                seq: report_seq,
                report,
                message: final_message,
                report_key,
                send_request_id,
                finished_text,
                saved_queued_count,
                held_count,
                auto_resolve_thread,
                gbots_finished,
            });
            continue;
        }
        let send_outcome = if suppress_wake {
            let mut digest_lines: Vec<String> = Vec::new();
            if let Some(line) = suppress_digest {
                digest_lines.push(line);
            }
            // Never silently discard buffered held/compaction turns when wake is suppressed
            // (W181, Q1119 `remote-recovery-parity`): fold brief headlines into passive digest.
            for queued in &earlier_turns {
                let excerpt = coordinators::report_headline(queued, 140);
                if !excerpt.is_empty() {
                    digest_lines.push(format!(
                        "Earlier turn from \"{}\": {excerpt}",
                        report.sender.title
                    ));
                }
            }
            for held in &held_for_thread {
                let excerpt = coordinators::report_headline(&held.text, 140);
                if !excerpt.is_empty() {
                    digest_lines.push(format!(
                        "Earlier update from \"{}\": {excerpt}",
                        report.sender.title
                    ));
                }
            }
            if !digest_lines.is_empty() {
                let d_state = state.clone();
                let d_coord = send_target.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(db) = open_gxserver_database(&d_state.paths) {
                        for line in digest_lines {
                            coordinators::record_coordinator_digest(&db, &d_coord, &line);
                        }
                    }
                })
                .await;
            }
            Ok(())
        } else {
            send_to_coordinator(&state, &send_target, &final_message, &send_request_id).await
        };
        match send_outcome {
            Ok(()) => {
                // Only real deliveries prove the coordinator is reachable; silent v2 digest
                // completions must never reset broken-coordinator retry failure streaks
                // (W181, Q1119 `remote-recovery-parity`).
                if !suppress_wake {
                    delivered_any = true;
                    failed_in_a_row = 0;
                }
                let mut idle_progress = None;
                let mut held_snapshot_to_save = None;
                if let Ok(mut memory) = memory.lock() {
                    memory.report_send_ids.remove(&report_key);
                    if saved_queued_count > 0 {
                        let thread_key = report.thread.key();
                        if let Some(saved) = memory.compaction_queued_replies.get_mut(&thread_key) {
                            let drain = saved_queued_count.min(saved.len());
                            saved.drain(..drain);
                            if saved.is_empty() {
                                memory.compaction_queued_replies.remove(&thread_key);
                            }
                        }
                    }
                    if held_count > 0 {
                        let thread_key = report.thread.key();
                        if let Some(list) = memory.held_reports.get_mut(&thread_key) {
                            let drain = held_count.min(list.len());
                            list.drain(..drain);
                            if list.is_empty() {
                                memory.held_reports.remove(&thread_key);
                            }
                            memory.held_reports_version =
                                memory.held_reports_version.saturating_add(1);
                            held_snapshot_to_save =
                                Some((memory.held_reports.clone(), memory.held_reports_version));
                        }
                    }
                    if let ReportKind::Stalled { due } = &report.kind {
                        memory
                            .report_send_ids
                            .remove(&(report.thread.key(), nudge_send_key(due)));
                        if let Some(watch) = memory.stalls.get_mut(&report.thread.key()) {
                            watch.mark_reported(due.quiet_since, due.round);
                        }
                    }
                    if let ReportKind::IdleWaiting { due } = &report.kind {
                        memory
                            .report_send_ids
                            .remove(&(report.thread.key(), idle_nudge_send_key(due)));
                        if let Some(watch) = memory.idle_waits.get_mut(&report.thread.key()) {
                            watch.mark_reported(due.round);
                            idle_progress = watch.unsaved();
                        }
                    }
                }
                if let Some((snapshot, version)) = held_snapshot_to_save {
                    let save_state = state.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        coordinators::save_held_reports_versioned(
                            &save_state.paths,
                            &snapshot,
                            version,
                        );
                    })
                    .await;
                }
                // Saved at once, so a restart right after this report does not send it again.
                if let Some(progress) = idle_progress {
                    let (save_state, key) = (state.clone(), report.thread.key());
                    let saved = tokio::task::spawn_blocking(move || {
                        open_gxserver_database(&save_state.paths).is_ok_and(|db| {
                            coordinators::save_idle_progress(&db, &key.0, &key.1, progress).is_ok()
                        })
                    })
                    .await
                    .unwrap_or(false);
                    if saved {
                        if let Ok(mut memory) = memory.lock() {
                            if let Some(watch) = memory.idle_waits.get_mut(&report.thread.key()) {
                                watch.note_saved(progress);
                            }
                        }
                    }
                }
                if let ReportKind::SelfHeal { report: heal } = &report.kind {
                    crate::session_self_heal::ack_report(&report.thread.key(), heal.id);
                }
                // A stall, idle, self-heal or held-flush report changes nothing on the thread's record.
                if matches!(
                    report.kind,
                    ReportKind::Stalled { .. }
                        | ReportKind::IdleWaiting { .. }
                        | ReportKind::SelfHeal { .. }
                        | ReportKind::HeldIdleFlush
                ) {
                    continue;
                }
                let settle_state = state.clone();
                let thread = report.thread.clone();
                let kind_key = match &report.kind {
                    ReportKind::Waiting { key, .. } => Some(key.clone()),
                    _ => None,
                };
                let closed = matches!(report.kind, ReportKind::Closed);
                let undelivered_sent_at = match &report.kind {
                    ReportKind::Undelivered { sent_at, .. } => Some(sent_at.clone()),
                    _ => None,
                };
                let gbots_finished = match &report.kind {
                    ReportKind::Finished { cut_off: false } => Some(true),
                    ReportKind::Closed => Some(false),
                    _ => None,
                };
                let _ = tokio::task::spawn_blocking(move || {
                    match undelivered_sent_at {
                        Some(sent_at) => settle_undelivered(&settle_state, &thread, &sent_at),
                        None => settle_report(
                            &settle_state,
                            &thread,
                            finished_text.as_deref(),
                            kind_key.as_deref(),
                            closed,
                        ),
                    }
                    if auto_resolve_thread {
                        if let Ok(db) = open_gxserver_database(&settle_state.paths) {
                            let repo = DomainRepository::new(
                                &db,
                                settle_state.metadata.server_id.as_str(),
                            );
                            let session = repo
                                .get_session(&thread.project_id, &thread.session_id)
                                .ok()
                                .flatten();
                            let title = session
                                .as_ref()
                                .map(coordinators::session_title_of)
                                .unwrap_or_default();
                            let runtime = session.as_ref().and_then(|s| s.get("runtimeSettings"));
                            let finished_count =
                                coordinators::list_work_items(&db, &thread.coordinator_key())
                                    .ok()
                                    .map(|items| {
                                        items
                                            .iter()
                                            .filter(|item| {
                                                item.dropped_at.is_none()
                                                    && (item.finished_at.is_some()
                                                        || item.status == "finished")
                                                    && item.threads.iter().any(|wt| {
                                                        wt.server_id.is_empty()
                                                            && wt.project_id == thread.project_id
                                                            && wt.session_id == thread.session_id
                                                    })
                                            })
                                            .count()
                                    })
                                    .unwrap_or(0);
                            if !is_reusable_thread(&title, &thread.task, finished_count, runtime) {
                                let _ = set_thread_resolved(
                                    &db,
                                    &thread.project_id,
                                    &thread.session_id,
                                    true,
                                );
                                coordinators::clear_read_grants(
                                    &db,
                                    &thread.project_id,
                                    &thread.session_id,
                                );
                            }
                            for (pid, sid) in coordinators::refresh_coordinator_panels(&db, &repo) {
                                republish_session_chat(&settle_state, &pid, &sid);
                            }
                        }
                    }
                    if let Some(finished) = gbots_finished {
                        crate::gbots::settle_assignment_report(
                            &settle_state,
                            &thread.project_id,
                            &thread.session_id,
                            finished,
                        );
                    }
                })
                .await;
            }
            Err(error) => {
                let _ = state.logger.log_routine(
                    crate::logging::DiagnosticLogScenario::ServerLifecycle,
                    GxserverLogInput {
                        level: LogLevel::Warn,
                        event: "coordinatorReportDeferred".to_string(),
                        server_id: Some(state.metadata.server_id.clone()),
                        request_id: None,
                        client: None,
                        duration_ms: None,
                        error: Some(error.chars().take(300).collect()),
                        details: Some(json!({
                            "coordinatorProjectId": coordinator.0,
                            "coordinatorSessionId": coordinator.1,
                            "threadSessionId": report.thread.session_id,
                            "sendRequestId": send_request_id,
                        })),
                    },
                );
                if report_seq != u64::MAX {
                    unattempted_seqs
                        .entry(report.thread.key())
                        .and_modify(|existing| *existing = (*existing).min(report_seq))
                        .or_insert(report_seq);
                }
                failed = true;
                failed_in_a_row += 1;
                if failed_in_a_row >= 2 {
                    break;
                }
                continue;
            }
        }
    }
    if !pending_batch.is_empty() {
        let (batch_delivered, batch_failed) = flush_post_compaction_batch(
            &state,
            &memory,
            &coordinator,
            &mut pending_batch,
            &mut unattempted_notes,
            &mut unattempted_seqs,
        )
        .await;
        if batch_delivered {
            delivered_any = true;
        }
        if batch_failed {
            failed = true;
        }
    }
    for remaining in item_iter {
        push_unattempted(remaining, &mut unattempted_notes, &mut unattempted_seqs);
    }
    if !unattempted_notes.is_empty() || !unattempted_seqs.is_empty() {
        if let Ok(mut memory) = memory.lock() {
            memory.compactions.restore_ready_queue(
                &coordinator,
                unattempted_notes,
                unattempted_seqs,
            );
        }
    }
    let paused_for_limit = if failed {
        let check_state = state.clone();
        let check_key = coordinator.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(db) = open_gxserver_database(&check_state.paths) else {
                return false;
            };
            let repository = DomainRepository::new(&db, check_state.metadata.server_id.as_str());
            repository
                .get_session(&check_key.0, &check_key.1)
                .ok()
                .flatten()
                .is_some_and(|session| {
                    crate::accounts::reset_used::waits_at_usage_limit(&check_state, &session)
                        || crate::accounts::reset_used::session_pool_exhausted(
                            &check_state,
                            &session,
                        )
                })
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };
    let gave_up = memory.lock().ok().and_then(|mut memory| {
        memory.in_flight.remove(&coordinator);
        if failed && paused_for_limit {
            pause_for_usage_limit(&mut memory.retry, &coordinator, now_ms());
            None
        } else if failed {
            record_failed_round(
                &mut memory.retry,
                &coordinator,
                delivered_any,
                round_started,
            )
        } else if delivered_any {
            clear_retry(&mut memory.retry, &coordinator);
            memory
                .report_send_ids
                .retain(|(owner, _), _| owner != &coordinator);
            None
        } else {
            None
        }
    });
    // A round that actually reached an open coordinator with no failure ends what the row reports.
    announce_round(
        &state,
        &coordinator,
        gave_up,
        !failed && delivered_any && coordinator_open,
    )
    .await;
}

/// The send ledger key of a quiet stretch's nudge, so a report retried after a failure does not
/// type the nudge again.
fn nudge_send_key(due: &coordinators::StallDue) -> String {
    format!("nudge:{}", due.quiet_since)
}

/// The send ledger key of an idle stretch's nudge.
fn idle_nudge_send_key(due: &coordinators::IdleDue) -> String {
    format!("idle-nudge:{}", due.since)
}

/// Sends a thread a nudge the way a coordinator's message goes (typed now, taken by a busy agent
/// at its next input boundary, a sleeping one woken for it), under a stable `sendRequestId` so a
/// retried report never types it twice.
async fn send_nudge(
    state: &Arc<AppState>,
    memory: &Arc<Mutex<SupervisorMemory>>,
    key: &SessionKey,
    text: &str,
    ledger_key: String,
) -> std::result::Result<(), String> {
    // A bot's conversation (Hermes) takes no nudge (CDXC:Bots 2026-11-08, bot_projects.rs).
    let (checking, project_id) = (state.clone(), key.0.clone());
    let bot = tokio::task::spawn_blocking(move || {
        open_gxserver_database(&checking.paths).is_ok_and(|db| {
            crate::bot_projects::is_bot_conversation(
                &DomainRepository::new(&db, checking.metadata.server_id.as_str()),
                &project_id,
            )
        })
    })
    .await
    .unwrap_or(false);
    if bot {
        return Err("it is a bot's conversation, which Ghostex never nudges".to_string());
    }
    let send_request_id = memory
        .lock()
        .map(|mut memory| {
            memory
                .report_send_ids
                .entry((key.clone(), ledger_key))
                .or_insert_with(|| Uuid::new_v4().to_string())
                .clone()
        })
        .unwrap_or_else(|_| Uuid::new_v4().to_string());
    send_to_coordinator(state, key, text, &send_request_id)
        .await
        .map_err(|error| error.chars().take(200).collect())
}

/// Sends a quiet thread `nudge_message()` and starts the watch's grace for it.
async fn nudge_thread(
    state: &Arc<AppState>,
    memory: &Arc<Mutex<SupervisorMemory>>,
    thread: &ThreadRecord,
    due: &coordinators::StallDue,
) -> std::result::Result<(), String> {
    let key = thread.key();
    let sent = send_nudge(
        state,
        memory,
        &key,
        &coordinators::nudge_message(),
        nudge_send_key(due),
    )
    .await;
    if sent.is_ok() {
        if let Ok(mut memory) = memory.lock() {
            if let Some(watch) = memory.stalls.get_mut(&key) {
                watch.note_nudged(now_ms());
            }
        }
    }
    sent
}

/// The idle watch of a thread whose turn ended and was reported: its report when one is due. A
/// thread that never reported counts from its start, so a first turn cut off (a crash, a restart
/// that lost its task) is watched too (CDXC:Coordinators 2026-11-29 in session_self_heal_runtime.rs).
fn idle_wait_report(
    db: &rusqlite::Connection,
    memory: &mut SupervisorMemory,
    thread: &ThreadRecord,
    session: &Value,
    turn_open: bool,
    now: i64,
) -> Option<ReportKind> {
    let since = parse_iso_ms_opt(
        thread
            .reported_at
            .as_deref()
            .unwrap_or(thread.created_at.as_str()),
    )?;
    let key = thread.key();
    // A later report means a later turn ended: its idle clock starts there. A watch that starts
    // (a new stretch, or the first tick after a restart) picks up the rounds the thread's row kept.
    if memory
        .idle_waits
        .get(&key)
        .is_none_or(|watch| watch.since() != since)
    {
        let saved = coordinators::read_idle_progress(db, &thread.project_id, &thread.session_id)
            .ok()
            .flatten();
        let fresh = saved.as_ref().is_none_or(|saved| saved.since != since);
        let mut watch = coordinators::IdleWatch::resume(since, saved);
        // Its start may be long ago: its rounds count from the first time it is seen idle, so its
        // first report is round one with its nudge, never "still idle after the nudge" at once.
        if fresh && thread.reported_at.is_none() {
            watch.hold(now);
        }
        memory.idle_waits.insert(key.clone(), watch);
    }
    let watch = memory.idle_waits.get_mut(&key)?;
    let due = watch.observe(session, thread, turn_open, now);
    if let Some(progress) = watch.unsaved() {
        if coordinators::save_idle_progress(db, &thread.project_id, &thread.session_id, progress)
            .is_ok()
        {
            watch.note_saved(progress);
        }
    }
    due.map(|due| ReportKind::IdleWaiting { due })
}

/// BLOCKING. A thread's session row as it is now.
fn fresh_session(state: &AppState, thread: &ThreadRecord) -> Option<Value> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    repository
        .get_session(&thread.project_id, &thread.session_id)
        .ok()
        .flatten()
}

/// Whether a thread still sits between turns (not working, not waiting on someone), read again
/// right before its idle report goes out.
fn still_idle(state: &AppState, thread: &ThreadRecord) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Some(session) = repository
        .get_session(&thread.project_id, &thread.session_id)
        .ok()
        .flatten()
    else {
        return false;
    };
    let as_run = ThreadProgress {
        resolved: false,
        has_run: true,
    };
    matches!(
        // The supervisor's own transcript reading counts: a turn its hooks missed is a new turn.
        coordinators::classify_thread_live(Some(&session), as_run, &crate::presentation::now_iso(),),
        ThreadState::Finished | ThreadState::Sleeping
    )
}

fn parse_iso_ms_opt(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn settle_report(
    state: &AppState,
    thread: &ThreadRecord,
    finished_text: Option<&str>,
    prompt_key: Option<&str>,
    closed: bool,
) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    // A thread reopened while its closed report was on the way is under its coordinator again.
    let still_closed = || {
        repository
            .get_session(&thread.project_id, &thread.session_id)
            .ok()
            .flatten()
            .is_none_or(|session| effective_lifecycle_state(&session) == "stopped")
    };
    if closed {
        if still_closed() {
            let _ = set_thread_resolved(&db, &thread.project_id, &thread.session_id, true);
        }
    } else {
        let _ = record_thread_report(
            &db,
            &thread.project_id,
            &thread.session_id,
            finished_text.map(|text| {
                if text.is_empty() {
                    "(no final message)"
                } else {
                    text
                }
            }),
            prompt_key,
        );
    }
    let _ = schedule_presentation_session_delta(
        state,
        &db,
        &repository,
        &thread.project_id,
        &thread.session_id,
    );
}

/// The thread's pending message, checked against its transcript: cleared once it shows up, and
/// reported to the coordinator when the thread sits idle without it. See the CDXC:Coordinators
/// 2026-10-04 note on `watch_pending_message` in server/src/coordinators/endpoint.rs.
fn pending_delivery(
    db: &rusqlite::Connection,
    memory: &mut SupervisorMemory,
    thread: &ThreadRecord,
    session: &Value,
    state_now: ThreadState,
    now: i64,
) -> Option<ReportKind> {
    let key = thread.key();
    let (Some(excerpt), Some(sent_at)) = (
        thread.pending_message.as_deref(),
        thread.pending_message_at.as_deref(),
    ) else {
        memory.undelivered_idle_since.remove(&key);
        return None;
    };
    // A working thread is either on the message or takes it at its next input boundary, so it is
    // never reported; its transcript is still read, so a message it took clears while it works.
    let working = state_now == ThreadState::Working;
    if working {
        memory.undelivered_idle_since.remove(&key);
    }
    if memory
        .delivery_checked_at
        .get(&key)
        .is_some_and(|checked| now - checked < DELIVERY_CHECK_EVERY_MS)
    {
        return None;
    }
    memory.delivery_checked_at.insert(key.clone(), now);
    let sent_ms = parse_iso_ms_opt(sent_at).unwrap_or(now);
    let needles = coordinators::pending_message_needles(excerpt);
    let mut path = memory.transcript_paths.remove(&key).unwrap_or_default();
    // A message of only images is found by time, not text (delivery.rs `IMAGES_ONLY_PENDING_MESSAGE`).
    let recorded = if excerpt == coordinators::IMAGES_ONLY_PENDING_MESSAGE {
        coordinators::transcript_records_images_only_message(session, sent_ms, &mut path)
    } else {
        coordinators::transcript_records_message(session, &needles, sent_ms, &mut path)
    };
    memory.transcript_paths.insert(key.clone(), path);
    match recorded {
        Some(true) => {
            memory.undelivered_idle_since.remove(&key);
            let _ =
                clear_thread_pending_message(db, &thread.project_id, &thread.session_id, sent_at);
            // A turn too short for a tick to see it working still gets its report, unless that
            // turn was reported already.
            if !thread.observed_working {
                let _ = coordinators::mark_thread_working_for_message(
                    db,
                    &thread.project_id,
                    &thread.session_id,
                    sent_at,
                );
            }
            return None;
        }
        // No transcript to judge by yet: a missing message cannot be told from a slow agent.
        None => {
            memory.undelivered_idle_since.remove(&key);
            return None;
        }
        Some(false) => {}
    }
    // A question or a blocking screen is reported as waiting; the message follows its answer.
    if working || state_now == ThreadState::Waiting {
        memory.undelivered_idle_since.remove(&key);
        return None;
    }
    // Held in the thread's own queue: it goes out once the input box is ready, and a queued
    // message from another agent that fails already tells its sender.
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        db,
        &thread.project_id,
        &thread.session_id,
    );
    if let Some(row) = queue.queue.iter().find(|row| {
        coordinators::holds_message(&coordinators::normalize_delivery_text(&row.text), &needles)
    }) {
        memory.undelivered_idle_since.remove(&key);
        if row.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_FAILED {
            let _ =
                clear_thread_pending_message(db, &thread.project_id, &thread.session_id, sent_at);
        }
        return None;
    }
    let idle = memory
        .undelivered_idle_since
        .entry(key)
        .or_insert_with(|| (sent_at.to_string(), now));
    if idle.0 != sent_at {
        *idle = (sent_at.to_string(), now);
    }
    if now - sent_ms < UNDELIVERED_MIN_AGE_MS || now - idle.1 < UNDELIVERED_IDLE_MS {
        return None;
    }
    let evidence = crate::session_chat_notice::session_chat_watchdog_notice(
        &thread.project_id,
        &thread.session_id,
    )
    .map(|notice| notice.title);
    Some(ReportKind::Undelivered {
        sent_at: sent_at.to_string(),
        excerpt: excerpt.to_string(),
        evidence,
    })
}

pub(super) fn coordinator_is_open(state: &AppState, coordinator: &SessionKey) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    if coordinators::is_session_retired_owner(&db, coordinator) {
        return false;
    }
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(&coordinator.0, &coordinator.1)
        .ok()
        .flatten()
        .is_some_and(|session| {
            matches!(
                effective_lifecycle_state(&session).as_str(),
                "running" | "sleeping"
            )
        })
}

/// Resolves the live coordinator that should receive a report/note for `coordinator`: returns
/// `Some(coordinator)` when open and unretired, `Some(successor)` when `coordinator` handed off
/// to a verified open successor on this computer, or `None` when closed/retired with no local
/// successor (never waking a closed copy).
pub(super) fn resolve_live_report_target_with_db(
    state: &AppState,
    db: &rusqlite::Connection,
    coordinator: &SessionKey,
) -> Option<SessionKey> {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let server_id = state.metadata.server_id.as_str();
    if coordinators::is_session_retired_owner(db, coordinator) {
        return coordinators::resolve_verified_successor(db, &repository, server_id, coordinator)
            .filter(|s| s.same_server)
            .map(|s| (s.project_id, s.session_id));
    }
    let open = repository
        .get_session(&coordinator.0, &coordinator.1)
        .ok()
        .flatten()
        .is_some_and(|session| {
            matches!(
                effective_lifecycle_state(&session).as_str(),
                "running" | "sleeping"
            )
        });
    if open {
        return Some(coordinator.clone());
    }
    coordinators::resolve_verified_successor(db, &repository, server_id, coordinator)
        .filter(|s| s.same_server)
        .map(|s| (s.project_id, s.session_id))
}

pub(super) fn resolve_live_report_target(
    state: &AppState,
    coordinator: &SessionKey,
) -> Option<SessionKey> {
    let db = open_gxserver_database(&state.paths).ok()?;
    resolve_live_report_target_with_db(state, &db, coordinator)
}

/// Sends a final handover note to a running retired source coordinator without triggering
/// retired-owner redirection (`allowWakeRetired: true`, only called when `source_running`).
pub(crate) async fn send_handover_notice_to_running_source(
    state: &AppState,
    coordinator: &SessionKey,
    message: &str,
    send_request_id: &str,
) -> std::result::Result<(), String> {
    let body = json!({
        "params": {
            "projectId": coordinator.0,
            "sessionId": coordinator.1,
            "text": message,
            "sendRequestId": send_request_id,
            "allowWakeRetired": true,
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        return Ok(());
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Err(String::from_utf8_lossy(&bytes).to_string())
}

fn settle_undelivered(state: &AppState, thread: &ThreadRecord, sent_at: &str) {
    if let Ok(db) = open_gxserver_database(&state.paths) {
        let _ = clear_thread_pending_message(&db, &thread.project_id, &thread.session_id, sent_at);
    }
}

/// The same default delivery `ghostex agents send` uses: typed now, picked up by a busy agent at
/// its next input boundary, and a sleeping coordinator is woken for it. A report retried after a
/// failure keeps its `sendRequestId`, so one that did arrive is never typed again.
pub(crate) async fn send_to_coordinator(
    state: &AppState,
    coordinator: &SessionKey,
    message: &str,
    send_request_id: &str,
) -> std::result::Result<(), String> {
    let body = json!({
        "params": {
            "projectId": coordinator.0,
            "sessionId": coordinator.1,
            "text": message,
            "sendRequestId": send_request_id,
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        return Ok(());
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Err(String::from_utf8_lossy(&bytes).to_string())
}

/// Re-sends an open chat its current state, now carrying a refreshed Threads panel (or, for the
/// delivery watch, its settled agent messages); the same frame a queue change sends, without its
/// presentation delta.
pub(crate) fn republish_session_chat(state: &AppState, project_id: &str, session_id: &str) {
    crate::session_chat_queue::bump_inbox_version(project_id, session_id);
    let key = session_observer_key(project_id, session_id);
    let options = state
        .session_chat_option_cache
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).map(|entry| entry.value.options.clone()))
        .unwrap_or_default();
    let screen = crate::session_chat_options::cached_session_chat_screen_state(
        state, project_id, session_id,
    );
    crate::session_chat_options::emit_session_chat_options_state_frame(
        &state.session_chat_followers,
        &state.event_hub,
        &state.paths,
        &state.metadata.server_id,
        project_id,
        session_id,
        options.as_ref(),
        screen.borrow(),
    );
}

/// Records what the chat's cached screen reading of every running open thread waits on, for
/// every surface that classifies threads (see `ThreadScreenWait`).
///
/// CDXC:Coordinators 2026-10-06 WHY:
/// The screen reading is refreshed only while something follows the session (a viewer, a send, a chat read), so an Empryo thread nobody watched showed its approval panel for over a minute while its coordinator still saw it working (live check, card agent-bo-95422941). For a working thread whose agent asks only on its screen (Empryo, Cursor, Freebuff), the tick refreshes that reading through the detector's own cache lifetime, at most one capture per thread every few seconds; every other thread is read from the cache alone, as before.
fn refresh_thread_screen_waits(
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
            // Probe Antigravity threads (which surface permission pickers and quota banners only on
            // screen) as well as screen-only agents, bounded by the detector's own 5s cache TTL.
            if (crate::session_chat_options::session_chat_questions_only_on_screen(
                agent.as_deref(),
            ) && crate::presentation::presentation_activity(&session, &generated_at)
                == "working")
                || agent.as_deref() == Some("antigravity")
                || watched.contains(&key)
            {
                let rev_before = crate::presentation::presentation_revision_write_generation();
                let write_before = crate::domain::sessions_write_generation();
                detector.detect_blocking(project_id, session_id, agent.as_deref(), false);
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
            .map(|wait| ((project_id.clone(), session_id.clone()), wait))
        })
        .collect();
    coordinators::replace_thread_screen_waits(waits);
}

/// `/api/createAgentSession` with a `coordinator` object: marks the session as one that takes its
/// role from the `ghostex-coordinator` skill, so the older role channels (ZCode's SessionStart
/// pointer) leave it alone.
pub(crate) fn prepare_coordinator_create_params(
    params: &Map<String, Value>,
) -> std::result::Result<Map<String, Value>, DomainStateError> {
    let mut params = params.clone();
    if !params.get("coordinator").is_some_and(Value::is_object) {
        return Ok(params);
    }
    let skill_only_start = coordinators::coordinator_create_request(&params)?
        .is_some_and(|request| request.first_request.is_empty());
    let runtime = params
        .entry("runtimeSettings".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(runtime) = runtime.as_object_mut() {
        runtime.insert(
            coordinators::COORDINATOR_ROLE_SETTING.to_string(),
            json!(coordinators::COORDINATOR_ROLE_SKILL),
        );
        if skill_only_start {
            runtime.insert(
                coordinators::COORDINATOR_SKILL_ONLY_START_SETTING.to_string(),
                json!(true),
            );
        }
    }
    Ok(params)
}

/// Hands a just-created orchestrator its role: installs the `ghostex-coordinator` skill for its
/// agent and queues its first message (the skill line, then the create's first request) as a
/// startup send, or, when the create asked to hold it (`coordinator.holdFirstMessage`), keeps it
/// typed in the agent's box until the user starts it (session_chat_first_message.rs). A ZCode
/// orchestrator's chosen model goes first as a `/model` line and an OpenCode one's as a deferred
/// session-only model pick with its variant (GitHub #1845), because neither has a launch model flag
/// and the first message must run on the model the user picked.
pub(crate) fn start_orchestrator_role(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    family: &str,
    params: &Map<String, Value>,
) -> std::result::Result<(), DomainStateError> {
    // A saved model starts on the newest version of its family here too, as the session's own
    // launch did (agent_model_follow.rs); the switch is read from the shared settings file.
    let followed = crate::agent_model_follow::follow_saved_pick(params, Some(family), &Map::new());
    let params = followed.as_ref().map_or(params, |(followed, _)| followed);
    if let Some(Value::Object(mut selection)) =
        coordinators::coordinator_model_selection(family, params)
    {
        selection.insert("projectId".to_string(), json!(project_id));
        selection.insert("sessionId".to_string(), json!(session_id));
        crate::session_chat_model_selection::enqueue_for_caller(state, &selection, true)?;
    } else if let Some(line) = coordinators::coordinator_model_line(family, params) {
        queue_session_chat_prompt(state, project_id, session_id, &line, true)?;
    }
    let first_request = coordinators::coordinator_create_request(params)?
        .map(|request| request.first_request)
        .unwrap_or_default();
    let first_message = coordinators::orchestrator_first_message(family, &first_request);
    // New Coordinator and `ghostex coordinator create` keep it unsent until the user starts it
    // (CDXC:Coordinators 2026-11-18 in session_chat_first_message.rs).
    if crate::session_chat_first_message::create_holds_first_message(params) {
        return crate::session_chat_first_message::hold(
            state,
            project_id,
            session_id,
            &first_message,
        );
    }
    queue_session_chat_prompt(state, project_id, session_id, &first_message, true)
}

/// Queues a message in a session's chat queue and tells its viewers. A `startup_send` is a new
/// session's first message: the queue holds it until the agent's input box is up (the feedback
/// agent's brief, server/src/feedback/agent.rs, goes this way too).
pub(crate) fn queue_session_chat_prompt(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    text: &str,
    startup_send: bool,
) -> std::result::Result<(), DomainStateError> {
    let mut queue_params = Map::new();
    queue_params.insert("projectId".to_string(), json!(project_id));
    queue_params.insert("sessionId".to_string(), json!(session_id));
    queue_params.insert("text".to_string(), json!(text));
    queue_params.insert("startupSend".to_string(), json!(startup_send));
    let result = crate::session_chat_queue::handle_session_chat_queue_endpoint(
        &state.paths,
        state.metadata.server_id.as_str(),
        "/api/queueSessionChatPrompt",
        &queue_params,
    )?;
    if result.broadcast {
        crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
            state, project_id, session_id,
        );
    }
    Ok(())
}

/// `/api/promoteCoordinator`: makes an existing session a coordinator, then types its playbook
/// into the session's chat the way Enter in the chat box does (`send_playbook_now`).
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User: "when we make session into a coordinator from the sidebar then please send the message right away don't queue it". The playbook used to go into the session's chat queue, which holds it like a Tab-queued message until the agent is idle. It now goes through the same send the chat's Send and `ghostex agents send` use: typed and submitted now, picked up by a busy agent at its next input boundary (no interrupt), and a sleeping or closed session is woken and holds it as its first message. The sidebar menu and `ghostex coordinator promote` both reach this one handler. The later "playbook changed" messages (coordinators/playbook.rs) are unchanged.
/// See also the CDXC:Coordinators decision on `promote_session_to_coordinator`.
pub(crate) async fn handle_promote_coordinator_http(
    state: &AppState,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // The database handle is not Send, so it is dropped before the send below awaits.
    let promoted = {
        let db = match open_gxserver_database(&state.paths) {
            Ok(db) => db,
            Err(error) => {
                return domain_error_response(
                    endpoint_path,
                    request_id,
                    DomainStateError {
                        code: "internalError",
                        message: format!("SQLite gxserver state error: {error}"),
                    },
                );
            }
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let _identity_source =
            crate::session_identity_log::identity_write_source(format!("endpoint:{endpoint_path}"));
        promote_coordinator(state, &db, &repository, &params)
    };
    let promoted = match promoted {
        Ok(promoted) => promoted,
        Err(error) => return domain_error_response(endpoint_path, request_id, error),
    };
    // The coordinator record is committed, so a failure from here on is reported, not raised.
    // A draft promoted at first-send time (`forDraft: true`) sends its own first prompt carrying
    // `COORDINATOR_GUIDE_LINE`, so skip the extra mid-conversation playbook message.
    let playbook_error = if promoted.playbook_message.is_empty() {
        None
    } else {
        send_playbook_now(state, &promoted.key, &promoted.playbook_message)
            .await
            .err()
    };
    let (project_id, session_id) = &promoted.key;
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "ok": true,
                "globalRef": crate::ids::create_global_session_ref(state.metadata.server_id.as_str(), project_id, session_id),
                "title": promoted.title,
                // The key keeps its old name for clients that read it: the message is sent, not queued.
                "playbookQueued": playbook_error.is_none(),
                "playbookError": playbook_error,
            }),
        ),
    )
}

/// A promotion's stored record, before its playbook message is sent.
struct PromotedCoordinator {
    key: SessionKey,
    title: String,
    playbook_message: String,
}

fn promote_coordinator(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> std::result::Result<PromotedCoordinator, DomainStateError> {
    let promotion = coordinators::promote_session_to_coordinator(
        db,
        state.metadata.server_id.as_str(),
        params,
    )?;
    let (project_id, session_id) = &promotion.key;
    schedule_presentation_session_delta(state, db, repository, project_id, session_id)?;
    Ok(PromotedCoordinator {
        key: promotion.key,
        title: promotion.title,
        playbook_message: promotion.playbook_message,
    })
}

/// Sends a promoted session its playbook through the chat's own send: the default `ghostex agents
/// send` delivery (typed now, a busy agent takes it at its next input boundary, a sleeping session
/// is woken and holds it as its first message), not the chat queue.
async fn send_playbook_now(
    state: &AppState,
    key: &SessionKey,
    message: &str,
) -> std::result::Result<(), String> {
    let body = json!({
        "params": {
            "projectId": key.0,
            "sessionId": key.1,
            "text": message,
            "sendRequestId": Uuid::new_v4().to_string(),
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        Uuid::new_v4().to_string(),
        &body,
    )
    .await;
    if routed.response.status().is_success() {
        return Ok(());
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024)
        .await
        .unwrap_or_default();
    Err(String::from_utf8_lossy(&bytes).to_string())
}

pub(crate) fn handle_coordinator_http(
    state: &AppState,
    endpoint_path: &str,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> std::result::Result<Value, DomainStateError> {
    handle_coordinator_http_with_caller(state, endpoint_path, db, repository, params, false)
}

pub(crate) fn handle_coordinator_http_with_caller(
    state: &AppState,
    endpoint_path: &str,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
    owner_caller: bool,
) -> std::result::Result<Value, DomainStateError> {
    // A GBot's chat keeps what it remembers in its bot's memory (server/src/gbots/memory/ops.rs).
    if let Some(answer) = crate::gbots::gbot_coordinator_remember(state, endpoint_path, db, params)?
    {
        return Ok(answer);
    }
    // A Needs you to-do's Done, answer, Reply or Dismiss (session_needs_you/), which its dock row
    // sends as a coordinator ask's answer naming the to-do's tag.
    if let Some(answer) = crate::session_needs_you::route_board_answer(
        state,
        endpoint_path,
        db,
        repository,
        params,
        owner_caller,
    )? {
        return Ok(answer);
    }
    // An ask a thread made with `ghostex needs-you add`: once the user answers it here, the
    // thread hears the answer too (session_needs_you/thread.rs).
    let thread_ask = crate::session_needs_you::thread_ask_of(db, endpoint_path, params);
    // A Ping Ghostex filed for a worker's waiting question card (coordinators/
    // worker_question_ping.rs): checked against the card before the answer is recorded, so an
    // answer to a card that already ended is refused and the ask stays as it is.
    let _answering = thread_ask
        .as_ref()
        .and_then(|ask| coordinators::worker_question_answer_lock(state, ask));
    if let Some(ask) = thread_ask.as_ref().filter(|_| _answering.is_some()) {
        if let Some(checked) =
            coordinators::check_worker_question_answer(state, db, repository, ask, params)
        {
            checked?;
        }
    }
    // An ask takes the next free tag: the chat's ledger is read up to now first, so a form or page
    // the chat showed seconds ago is counted, not only what the last sweep read.
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("ask")
    {
        let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        crate::session_chat_open_questions::read_up_to_date(
            state,
            db,
            repository,
            text("projectId"),
            text("sessionId"),
        );
    }
    let mut output =
        coordinators::handle_coordinator_endpoint(endpoint_path, db, repository, params)?;
    // CDXC:Notifications 2026-12-23 (GitHub #2069, Q1126/Q1127): a worker filing an ask directly
    // via `coordinator item ask` alerts once from its coordinator, matching `needs-you add` and
    // 60s built-in question Pings.
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("ask")
        && output.result.get("workerScoped") == Some(&Value::Bool(true))
        && output.result.get("alreadyOpen").is_none()
    {
        let text = |v: &Value, key: &str| {
            v.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let coord = (
            text(&output.result, "coordinatorProjectId"),
            text(&output.result, "coordinatorSessionId"),
        );
        let worker = (
            params
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        let ask_title = params
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let holds = params.get("holds").and_then(Value::as_bool) == Some(true);
        let tag = output.result["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|ask| ask["open"] == true)
            .filter_map(|ask| ask["tag"].as_str())
            .max_by_key(|tag| tag.trim_start_matches('Q').parse::<u64>().unwrap_or(0))
            .unwrap_or_default()
            .to_string();
        if !coord.0.is_empty() && !coord.1.is_empty() && !ask_title.is_empty() {
            crate::notification_feed::notify_coordinator_worker_ask(
                state,
                db,
                repository,
                &coord,
                &worker,
                &tag,
                &[ask_title],
                holds,
            );
        }
    }
    if matches!(
        endpoint_path,
        "/api/coordinatorBoard" | "/api/coordinatorWork"
    ) && matches!(
        params.get("op").and_then(Value::as_str),
        Some("answer" | "reply" | "cancel" | "settle" | "snooze")
    ) {
        let coord = if output.result.get("workerScoped") == Some(&Value::Bool(true)) {
            (
                output.result["coordinatorProjectId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                output.result["coordinatorSessionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        } else {
            (
                params
                    .get("projectId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        if !coord.0.is_empty() && !coord.1.is_empty() {
            crate::notification_feed::clear_coordinator_worker_ask_if_none_open(state, db, &coord);
        }
    }
    if let Some(ask) = thread_ask {
        // The answer goes to the worker's own card, not as a message (worker_question_ping.rs).
        if let Some(forwarded) = coordinators::take_worker_question_answer(state, db, &ask, params)
        {
            if forwarded {
                if let Some(obj) = output.result.as_object_mut() {
                    obj.insert("forwardedToThread".to_string(), json!(true));
                }
            }
        } else if let Some(((project_id, session_id), reopened)) =
            crate::session_needs_you::forward_answer(db, repository, &ask, params)
        {
            if reopened {
                crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                    state,
                    &project_id,
                    &session_id,
                );
                let _ = crate::server::schedule_presentation_session_delta(
                    state,
                    db,
                    repository,
                    &project_id,
                    &session_id,
                );
            }
            republish_session_chat(state, &project_id, &session_id);
            if let Some(obj) = output.result.as_object_mut() {
                obj.insert("forwardedToThread".to_string(), json!(true));
                if reopened {
                    obj.insert("reopenedThread".to_string(), json!(true));
                }
            }
        }
    }
    // Coordinators v2: whenever a work item moves to `done` (by a worker thread or the
    // coordinator), post a silent status note (`S<n>`) into the coordinator's Statuses Inbox
    // automatically unless already done, explicitly suppressed (`noStatus: true`), the worker
    // already published a status Live page this turn, or the task only produced an open question
    // Live page that is already sitting in the user's Pings / Needs you.
    //
    // CDXC:Coordinators 2026-12-09 DECISION:
    // User (W186): "you already sent me, as a ping, as needs you, the triage live page. In that
    // case, you do not need to send me again the status that you finished creating the live page.
    // This doesn't make any sense. I can already see the live page, so you don't need to say it
    // again."
    // When `landed` is `none` (or omitted) and the work item or worker already has an active,
    // unanswered, unretired question Live page in Needs you for this task, skip the redundant
    // `Done:` status card. Real outcomes (`landed` = `main`/`app`/`release`/`phone`, work after
    // the page was answered, or items without an open question Live page Ping) still post.
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("done")
        && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        && params.get("noStatus").and_then(Value::as_bool) == Some(true)
        && output.result.get("workerScoped") == Some(&Value::Bool(true))
    {
        let caller_key = (
            params
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        coordinators::note_thread_item_done_delivery(&caller_key, "no status card (--no-status)");
    }
    if endpoint_path == "/api/coordinatorWork"
        && params.get("op").and_then(Value::as_str) == Some("done")
        && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        && params.get("noStatus").and_then(Value::as_bool) != Some(true)
        && params.get("byUser").and_then(Value::as_bool) != Some(true)
    {
        let worker_scoped = output.result.get("workerScoped") == Some(&Value::Bool(true));
        let caller_key = (
            params
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        );
        let (coord_pid, coord_sid) = if worker_scoped {
            (
                output.result["coordinatorProjectId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                output.result["coordinatorSessionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        } else {
            caller_key.clone()
        };
        let landed = output.result["landed"].as_str().unwrap_or_default().trim();
        let summary = output.result["now"]
            .as_str()
            .or_else(|| params.get("text").and_then(Value::as_str))
            .map(str::trim)
            .unwrap_or_default();
        let page_coverage = classify_done_page_coverage(
            state,
            db,
            worker_scoped,
            &caller_key,
            &coord_pid,
            &coord_sid,
            summary,
            &output.result,
        );
        let coord_key = (coord_pid.clone(), coord_sid.clone());
        let is_v2 = !coord_pid.is_empty()
            && !coord_sid.is_empty()
            && crate::coordinators::is_coordinator_v2(db, &coord_key);
        // CDXC:Coordinators 2026-12-12 DECISION (Q1105-Q1107 `server-completion-gate`,
        // `explicit-milestone-only`, `hold-subitem-done`):
        // Hold mid-step Done cards out of Inbox > Finished while the item's parent, children,
        // undone steps, or active shared-request (`R#`) siblings are still open (unless the caller
        // explicitly passed `--checkpoint` because the user asked for a mid-way check-in). When
        // the last piece finishes, post ONE consolidated Finished card covering all pieces.
        let checkpoint = params.get("checkpoint").and_then(Value::as_bool) == Some(true);
        let done_item_num = output.result["number"].as_i64().unwrap_or(0);
        let gate_outcome = if is_v2 && done_item_num > 0 {
            crate::coordinators::list_work_items(db, &coord_key)
                .map(|all_items| {
                    crate::coordinators::assess_item_done_gate(
                        &all_items,
                        done_item_num,
                        checkpoint,
                    )
                })
                .unwrap_or(crate::coordinators::CompletionGateOutcome::PostSingle)
        } else {
            crate::coordinators::CompletionGateOutcome::PostSingle
        };
        // `item done --link-purpose <purpose>=<url>`: keep what each Live page is for on its
        // record, also when this piece is held for a later consolidated Finished card.
        let declared_purposes = declared_link_purposes(&params);
        for (url, purpose) in &declared_purposes {
            if let Some(page_id) = crate::visual_pages::page_id_of(url) {
                crate::visual_pages::note_page_purpose(&state.paths.root_dir, &page_id, *purpose);
            }
        }
        // A v1 coordinator posts no cards of its own, but what an agent asks the user to check still
        // has to reach them.
        let asks_review = crate::session_needs_you::review_what_to_check(params.get("review"))
            .is_ok_and(|what| what.is_some());
        if is_v2 || asks_review {
            // CDXC:Coordinators 2026-12-12 DECISION (Q1112-Q1114 "One result per task in Inbox"):
            // User, after W22 posted both Q24 ("Choose a look for How Ghostex works") in Pings
            // and unread S11 ("Six onboarding designs ready") in Finished because `--landed main`
            // bypassed W186, while W24's AWS finding (`--landed none`) was buried in Recent:
            // "please just to keep it simple. if there's no live page, and some work was completed
            // i dont mind getting status about it. but if work is finished and i already got live
            // page about it then no need for status telling me to look at the fucking live page.
            // the live page is already in my inbox maan. it's sooo simple"
            // - Q1112 `fold-into-ping`: when an open question Live page already sits in Pings,
            //   NEVER post an unread Finished card (even if `--landed main` also landed a small
            //   fix; log any bundled side fix quietly into Recent with the open page demoted out
            //   of the footer action button).
            // - Q1113 (user note): when no Live page covers this task, completed work posts unread
            //   in Finished by default (both landed code and non-code findings like W24), staying
            //   quiet in Recent only when closing a `--landed none` item right after the user
            //   answered its ask/page (`recently_answered`, Q1093) or when `--no-status` is passed.
            // - Q1114 `demote-old-page-cta` + `honest-digest-no-wake`: demote already-answered,
            //   opened/seen, retired, or open-ping Live pages out of the footer action button into
            //   collapsed Details, and record exact Inbox placement on `ThreadTurnSelfAction`.
            if !matches!(
                gate_outcome,
                crate::coordinators::CompletionGateOutcome::HoldMidstep { .. }
            ) {
                crate::coordinators::settle_held_done_cards(
                    db,
                    &coord_key,
                    done_item_num,
                    &gate_outcome,
                );
            }
            match page_coverage {
                DonePageCoverage::StatusPage => {
                    if let Some(obj) = output.result.as_object_mut() {
                        obj.insert("statusDelivery".to_string(), json!("covered-by-page"));
                    }
                    if worker_scoped {
                        coordinators::note_thread_item_done_delivery(
                            &caller_key,
                            "covered by status Live page in Finished",
                        );
                    }
                }
                DonePageCoverage::OpenQuestionPage { page_ids }
                    if landed.is_empty() || landed.eq_ignore_ascii_case("none") =>
                {
                    let _ = page_ids;
                    if let Some(obj) = output.result.as_object_mut() {
                        obj.insert("statusDelivery".to_string(), json!("covered-by-page"));
                    }
                    if worker_scoped {
                        coordinators::note_thread_item_done_delivery(
                            &caller_key,
                            "covered by open Live page in Pings",
                        );
                    }
                }
                other_coverage => {
                    let open_question_pages: Vec<String> = match other_coverage {
                        DonePageCoverage::OpenQuestionPage { page_ids } => page_ids,
                        _ => Vec::new(),
                    };
                    let has_open_question_page = !open_question_pages.is_empty();
                    match gate_outcome {
                        crate::coordinators::CompletionGateOutcome::HoldMidstep {
                            held_for,
                            parent_ready_to_close,
                        } => {
                            if let Some(parent_ref) = parent_ready_to_close {
                                crate::coordinators::record_coordinator_digest(
                                    db,
                                    &coord_key,
                                    &format!(
                                        "All sub-items of {parent_ref} are done; close {parent_ref} to post the final Finished card."
                                    ),
                                );
                            }
                            let text_of = |key: &str| {
                                output.result[key]
                                    .as_str()
                                    .map(str::trim)
                                    .unwrap_or_default()
                                    .to_string()
                            };
                            crate::coordinators::hold_done_card(
                                db,
                                &coord_key,
                                crate::coordinators::HeldDoneCard {
                                    item: done_item_num,
                                    headline: text_of("doneHeadline"),
                                    note: text_of("doneNote"),
                                    thread: text_of("threadTitle"),
                                },
                            );
                            if let Some(obj) = output.result.as_object_mut() {
                                obj.insert("statusDelivery".to_string(), json!("held-midstep"));
                                obj.insert("heldFor".to_string(), json!(held_for));
                            }
                            if worker_scoped {
                                coordinators::note_thread_item_done_delivery(
                                    &caller_key,
                                    "held mid-step in In progress",
                                );
                            }
                        }
                        gate @ (crate::coordinators::CompletionGateOutcome::PostSingle
                        | crate::coordinators::CompletionGateOutcome::PostConsolidated {
                            ..
                        }) => {
                            let headline = output.result["doneHeadline"]
                                .as_str()
                                .or_else(|| output.result["title"].as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Completed update");
                            let note = output.result["doneNote"]
                                .as_str()
                                .or_else(|| params.get("note").and_then(Value::as_str))
                                .map(str::trim)
                                .unwrap_or_default();
                            let release = output.result["release"]
                                .as_str()
                                .map(str::trim)
                                .unwrap_or_default();
                            let item_ref = output.result["ref"].as_str().unwrap_or_default();
                            let mut links = result_link_urls(&output.result);
                            let (effective_landed, effective_release, consolidated_note) = match gate
                            {
                                crate::coordinators::CompletionGateOutcome::PostConsolidated {
                                    pieces,
                                    best_landed,
                                    best_release,
                                    extra_links,
                                } => {
                                    rolled_up_done_card(
                                        landed,
                                        release,
                                        note,
                                        &pieces,
                                        best_landed,
                                        best_release,
                                        extra_links,
                                        &mut links,
                                    )
                                }
                                _ => (landed.to_string(), release.to_string(), note.to_string()),
                            };
                            let link_purposes =
                                finished_link_purposes(state, &links, &declared_purposes);
                            let mut demoted_pages =
                                demoted_done_page_ids(state, db, &coord_pid, &coord_sid, &links);
                            for id in &open_question_pages {
                                demoted_pages.insert(id.to_ascii_lowercase());
                            }
                            let card = crate::coordinators::build_done_card(
                                headline,
                                summary,
                                &consolidated_note,
                                &effective_landed,
                                &effective_release,
                                item_ref,
                                &links,
                                &link_purposes,
                                &demoted_pages,
                            );
                            let thread_label =
                                output.result["threadTitle"].as_str().unwrap_or_default();
                            let review = crate::session_needs_you::review_what_to_check(
                                params.get("review"),
                            )
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                            // CDXC:Coordinators 2026-12-13 DECISION: after a thread posted four videos to Slack for the user and closed with `--landed none`, the finish was filed quietly in Recent and the user had to ask whether it was posted. The user approved: an outward action done for the user (a Slack or Teams post, an email sent, a file uploaded or shared, a ticket comment) finishes with `--landed posted`, which counts as a real result and posts an unread Finished card labelled "Posted" with the post's link as its button, even right after the user answered the item's ask. Triage, handoffs and answered-page wrap-ups stay `--landed none` and quiet in Recent.
                            let is_landed_none = effective_landed.is_empty()
                                || effective_landed.eq_ignore_ascii_case("none");
                            let explicit_status = params.get("postStatus").and_then(Value::as_bool)
                                == Some(true)
                                || params.get("status").and_then(Value::as_bool) == Some(true)
                                || !review.is_empty();
                            let has_external_link = links.iter().any(|u| {
                                let t = u.trim();
                                (t.starts_with("http://") || t.starts_with("https://"))
                                    && !t.contains("/visual/")
                            });
                            // CDXC:Coordinators 2026-12-13 DECISION (W181, Q1119 `non-code-finished`):
                            // User: "i want to be able to see please when work finishes even if not
                            // code related. i ask for something. i want to see it in finished
                            // please."
                            // Preserve W25 (`--landed posted` always posts unread with Posted pill
                            // and URL priority, while routine `--landed none` triage/handoff/wrap-up
                            // closures with no external link stay quiet in Recent right after the
                            // user answered the item's ask/page). Any outward link or explicit
                            // `--status` always reaches unread Finished even if `--landed none` was
                            // passed.
                            let recently_answered = is_landed_none
                                && !explicit_status
                                && !has_external_link
                                && item_recently_answered_by_user(
                                    state,
                                    db,
                                    worker_scoped,
                                    &caller_key,
                                    &coord_pid,
                                    &coord_sid,
                                    summary,
                                    &output.result,
                                );
                            let pre_seen =
                                has_open_question_page || (recently_answered && !checkpoint);
                            if let Some(status_id) =
                                crate::session_needs_you::add_auto_status_note_with_extras(
                                    state,
                                    db,
                                    repository,
                                    &coord_pid,
                                    &coord_sid,
                                    &card.title,
                                    &card.body,
                                    thread_label,
                                    "done",
                                    item_ref,
                                    crate::session_needs_you::StatusNoteExtras {
                                        availability: card.availability,
                                        details: card.details,
                                        action: card.action,
                                        pre_seen,
                                        allow_same_title: false,
                                        review,
                                        links,
                                    },
                                )
                            {
                                let delivery_tag = if has_open_question_page {
                                    "recent-side-fix"
                                } else if pre_seen {
                                    "recent"
                                } else {
                                    "status"
                                };
                                if let Some(obj) = output.result.as_object_mut() {
                                    obj.insert("statusId".to_string(), json!(status_id));
                                    obj.insert("statusDelivery".to_string(), json!(delivery_tag));
                                }
                                if worker_scoped {
                                    let digest_label = if has_open_question_page {
                                        format!(
                                            "covered by open Live page in Pings; side fix logged quietly in Recent ({status_id})"
                                        )
                                    } else if pre_seen {
                                        format!("filed quietly in Recent ({status_id})")
                                    } else {
                                        format!("unread in Finished ({status_id})")
                                    };
                                    coordinators::note_thread_item_done_delivery(
                                        &caller_key,
                                        &digest_label,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        // CDXC:Coordinators 2026-12-12 DECISION (Q1102 `smart-match-auto-close`):
        // Log any auto-closed Later twins / superseded older Release items quietly straight into
        // Inbox > Recent (pre_seen = true, zero unread badge, safe audit trail).
        if is_v2 {
            if let Some(closed_arr) = output
                .result
                .get("autoClosedLater")
                .and_then(Value::as_array)
                .filter(|arr| !arr.is_empty())
            {
                let count = closed_arr.len();
                let title = if count == 1 {
                    let item_title = closed_arr[0]
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Later item");
                    format!("Auto-closed from Later: {item_title}")
                } else {
                    format!("Auto-closed {count} covered Later items")
                };
                let body = closed_arr
                    .iter()
                    .filter_map(|row| {
                        let r = row.get("ref")?.as_str()?;
                        let t = row.get("title")?.as_str()?;
                        let why = row.get("reason")?.as_str().unwrap_or_default();
                        Some(format!("- {r} {t}: {why}"))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let item_ref = output.result["ref"].as_str().unwrap_or_default();
                let _ = crate::session_needs_you::add_auto_status_note_with_extras(
                    state,
                    db,
                    repository,
                    &coord_pid,
                    &coord_sid,
                    &title,
                    &body,
                    "",
                    "done",
                    item_ref,
                    crate::session_needs_you::StatusNoteExtras {
                        availability: String::new(),
                        details: String::new(),
                        action: None,
                        pre_seen: true,
                        allow_same_title: false,
                        ..Default::default()
                    },
                );
            }
        }
    }
    // A change that ended the last hold on a finished piece posts its card now
    // (coordinator_held_cards.rs).
    if matches!(
        endpoint_path,
        "/api/coordinatorWork" | "/api/coordinatorBoard"
    ) && params
        .get("op")
        .and_then(Value::as_str)
        .is_some_and(|op| !matches!(op, "read" | "list"))
    {
        let scoped = output.result.get("workerScoped") == Some(&Value::Bool(true));
        let text = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let coord_key = if scoped {
            (
                text(output.result.get("coordinatorProjectId")),
                text(output.result.get("coordinatorSessionId")),
            )
        } else {
            (text(params.get("projectId")), text(params.get("sessionId")))
        };
        super::coordinator_held_cards::post_released_done_cards(state, db, repository, &coord_key);
    }
    // Active coordinator hooks after `/api/coordinatorWork` (`W181`, Q1119):
    // 1. Scope-version update push + stale review Live page retirement (`scope-version-guard`).
    // 2. Wake coordinator when `delivered`, `drop`, or non-worker `done` unblocks waiting items
    //    (`unowned-pipeline-wake`).
    if endpoint_path == "/api/coordinatorWork" {
        let op = params.get("op").and_then(Value::as_str).unwrap_or_default();
        let worker_scoped = output.result.get("workerScoped") == Some(&Value::Bool(true));
        let (coord_pid, coord_sid) = if worker_scoped {
            (
                output.result["coordinatorProjectId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                output.result["coordinatorSessionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        } else {
            (
                params
                    .get("projectId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        let coord_key = (coord_pid.clone(), coord_sid.clone());
        let coord_is_v2 = !coord_pid.is_empty()
            && !coord_sid.is_empty()
            && crate::coordinators::is_coordinator_v2(db, &coord_key);
        if coord_is_v2 && output.result.get("scopeBumped") == Some(&Value::Bool(true)) {
            let item_ref = output.result["ref"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let item_num = output.result["number"].as_i64().unwrap_or(0);
            let title = output.result["title"]
                .as_str()
                .unwrap_or(&item_ref)
                .to_string();
            let scope_ver = output.result["scopeVersion"].as_u64().unwrap_or(2) as u32;
            let scope_note = output.result["scopeNote"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let retire_reviews = output.result["retireReviews"].as_bool().unwrap_or(true);
            let updated_ms = output.result["scopeUpdatedAt"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.timestamp_millis())
                .unwrap_or_else(now_ms);
            let mut item_threads: Vec<(Option<String>, String, String)> = Vec::new();
            for t in output.result["threads"].as_array().into_iter().flatten() {
                let pid = t["projectId"].as_str().unwrap_or_default().to_string();
                let sid = t["sessionId"].as_str().unwrap_or_default().to_string();
                let srv = t["serverId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if !pid.is_empty() && !sid.is_empty() {
                    item_threads.push((srv, pid, sid));
                }
            }
            if retire_reviews && !item_threads.is_empty() {
                let published = crate::session_chat_open_questions::read_published_page_ids(
                    db, &coord_pid, &coord_sid,
                );
                let mut stale_ids: Vec<String> = Vec::new();
                for id in published.into_iter().rev().take(40) {
                    let Some(page) = crate::visual_pages::published_page_metadata(
                        &state.paths.root_dir,
                        &id,
                        &coord_pid,
                        &coord_sid,
                    ) else {
                        continue;
                    };
                    if page.retired || page.answered {
                        continue;
                    }
                    let before_scope = page.created_ms.is_none_or(|ms| ms <= updated_ms);
                    let from_item_thread = item_threads.iter().any(|(_, pid, sid)| {
                        coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                    });
                    if before_scope && from_item_thread {
                        stale_ids.push(id);
                    }
                }
                if !stale_ids.is_empty() {
                    let _ = crate::visual_pages::retire_pages(state, &stale_ids);
                    if let Some(obj) = output.result.as_object_mut() {
                        obj.insert("retiredPages".to_string(), json!(stale_ids));
                    }
                }
            }
            let pushed_msg = format!(
                "<ghostex-system>\nScope updated (v{scope_ver}) for {item_ref} (\"{title}\"):\n{scope_note}\n\nStop work on superseded parts immediately, follow the updated criteria, and replace any outdated review before asking the user for approval.\n</ghostex-system>"
            );
            let mut pushed_refs: Vec<String> = Vec::new();
            for (srv, pid, sid) in item_threads {
                let tkey = match &srv {
                    Some(s) => format!("{s}:{pid}:{sid}"),
                    None => format!("{pid}:{sid}"),
                };
                pushed_refs.push(tkey.clone());
                enqueue_active_send(PendingActiveSend {
                    target: (pid, sid),
                    remote_server_id: srv,
                    message: pushed_msg.clone(),
                    request_id: format!("scope-update:{item_ref}:v{scope_ver}:{tkey}"),
                    scope_sync: (item_num > 0).then_some((
                        coord_key.clone(),
                        item_num,
                        tkey,
                        scope_ver,
                    )),
                });
            }
            if !pushed_refs.is_empty() {
                if let Some(obj) = output.result.as_object_mut() {
                    obj.insert("scopePushedTo".to_string(), json!(pushed_refs));
                }
            }
        }
        if coord_is_v2 && op == "delivered" {
            let kind = output.result["event"].as_str().unwrap_or_default();
            let event_name = output.result["name"].as_str().unwrap_or_default();
            let thread_rows = coordinators::cached_thread_rows(&coord_key);
            let unblocked =
                coordinators::waiters_after_delivered(db, &coord_key, &thread_rows, kind);
            if !unblocked.is_empty() {
                let labels: Vec<String> = unblocked
                    .iter()
                    .map(|(r, t)| format!("{r} (\"{t}\")"))
                    .collect();
                let label = if event_name.is_empty() {
                    kind.to_string()
                } else {
                    format!("{kind} ({event_name})")
                };
                enqueue_active_send(PendingActiveSend {
                    target: coord_key.clone(),
                    remote_server_id: None,
                    message: format!(
                        "Ghostex active trigger: {label} delivered. Unblocked items ready to start: {}.",
                        labels.join(", ")
                    ),
                    request_id: format!("delivered-wake:{kind}:{}", now_ms()),
                    scope_sync: None,
                });
            }
        } else if coord_is_v2 && op == "answer" && owner_caller {
            let item_ref = output.result["ref"].as_str().unwrap_or_default();
            let title = output.result["title"].as_str().unwrap_or(item_ref);
            let live_target = resolve_live_report_target_with_db(state, db, &coord_key)
                .unwrap_or_else(|| coord_key.clone());
            if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                db,
                &coord_key,
                coordinators::RuleTrigger::AfterApproval,
                (!item_ref.is_empty()).then_some(item_ref),
                (!title.is_empty()).then_some(title),
                None,
            ) {
                enqueue_active_send(PendingActiveSend {
                    target: live_target,
                    remote_server_id: None,
                    message: block,
                    request_id: format!("rule-after-approval:{item_ref}:{}", now_ms()),
                    scope_sync: None,
                });
                if let Some(obj) = output.result.as_object_mut() {
                    obj.insert("afterApprovalTriggered".to_string(), json!(true));
                }
            }
        } else if coord_is_v2
            && (op == "drop" || (op == "done" && !worker_scoped))
            && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        {
            let item_ref = output.result["ref"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let item_title = output.result["title"]
                .as_str()
                .unwrap_or(&item_ref)
                .to_string();
            let item_landed = output.result["landed"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let item_target = output.result["target"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if !item_ref.is_empty() {
                let thread_rows = coordinators::cached_thread_rows(&coord_key);
                let (unblocked, _) =
                    coordinators::waiters_after_item_done(db, &coord_key, &thread_rows, &item_ref);
                if !unblocked.is_empty() {
                    let all_items =
                        coordinators::list_work_items(db, &coord_key).unwrap_or_default();
                    let labels: Vec<String> = unblocked
                        .iter()
                        .map(|wref| {
                            all_items
                                .iter()
                                .find(|it| it.reference().eq_ignore_ascii_case(wref))
                                .map(|it| format!("{wref} (\"{}\")", it.title))
                                .unwrap_or_else(|| wref.clone())
                        })
                        .collect();
                    enqueue_active_send(PendingActiveSend {
                        target: coord_key.clone(),
                        remote_server_id: None,
                        message: format!(
                            "Ghostex active trigger: {item_ref} settled ({op}). Unblocked items ready to start: {}.",
                            labels.join(", ")
                        ),
                        request_id: format!("item-wake:{op}:{item_ref}:{}", now_ms()),
                        scope_sync: None,
                    });
                }
                if op == "done" {
                    let mut triggered: Vec<String> = Vec::new();
                    if item_landed.eq_ignore_ascii_case("main") {
                        if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                            db,
                            &coord_key,
                            coordinators::RuleTrigger::AfterMerge,
                            Some(&item_ref),
                            Some(&item_title),
                            item_target.as_deref(),
                        ) {
                            triggered.push(block);
                        }
                    }
                    if let Some(block) = coordinators::standing_rules::matching_wakeup_block(
                        db,
                        &coord_key,
                        coordinators::RuleTrigger::AfterDone,
                        Some(&item_ref),
                        Some(&item_title),
                        None,
                    ) {
                        triggered.push(block);
                    }
                    if !triggered.is_empty() {
                        if let Some(obj) = output.result.as_object_mut() {
                            obj.insert("triggeredRules".to_string(), json!(triggered));
                        }
                    }
                }
            }
        }
        if coord_is_v2
            && op == "done"
            && output.result.get("alreadyDone") != Some(&Value::Bool(true))
        {
            let finished_ref = output.result["ref"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if !finished_ref.is_empty() {
                auto_resolve_finished_item_threads(
                    db,
                    repository,
                    &coord_key,
                    &finished_ref,
                    &mut output.changed_sessions,
                );
            }
        }
        if coord_is_v2 && op == "done" {
            let checklist = coordinators::standing_rules::before_done_checklist(db, &coord_key);
            if !checklist.is_empty() {
                if let Some(obj) = output.result.as_object_mut() {
                    obj.insert("beforeDoneRules".to_string(), json!(checklist));
                }
            }
        }
    }
    for (project_id, session_id) in &output.changed_sessions {
        schedule_presentation_session_delta(state, db, repository, project_id, session_id)?;
    }
    // A board card's tag on a thread is its session's tag, so its sidebar row follows at once.
    if endpoint_path == "/api/coordinatorBoard"
        && params.get("op").and_then(Value::as_str) == Some("tag")
    {
        let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        if text("threadServerId").is_empty() && !text("threadSessionId").is_empty() {
            schedule_presentation_session_delta(
                state,
                db,
                repository,
                text("threadProjectId"),
                text("threadSessionId"),
            )?;
        }
    }
    // The orchestrator's Threads panel is a cache the supervisor rebuilds every tick; an unlinked
    // thread must leave it now, not on the next tick.
    // A board or work item change shows on the coordinator's chat now too (board.rs, work.rs).
    let board_changed = matches!(
        endpoint_path,
        "/api/coordinatorBoard" | "/api/coordinatorWork"
    ) && params
        .get("op")
        .and_then(Value::as_str)
        .is_some_and(|op| !matches!(op, "read" | "list"));
    if matches!(
        endpoint_path,
        "/api/unlinkCoordinatorThread" | "/api/linkCoordinatorThread"
    ) || board_changed
    {
        for (project_id, session_id) in
            crate::coordinators::refresh_coordinator_panels(db, repository)
        {
            republish_session_chat(state, &project_id, &session_id);
            let _ = schedule_presentation_session_delta(
                state,
                db,
                repository,
                &project_id,
                &session_id,
            );
        }
    }
    Ok(output.result)
}

/// Where a consolidated Finished card landed, its release and its note, from the pieces it speaks
/// for; their links join `links`.
#[allow(clippy::too_many_arguments)]
pub(super) fn rolled_up_done_card(
    landed: &str,
    release: &str,
    note: &str,
    pieces: &[crate::coordinators::ConsolidatedPiece],
    best_landed: String,
    best_release: String,
    extra_links: Vec<String>,
    links: &mut Vec<String>,
) -> (String, String, String) {
    for url in extra_links {
        if !links.iter().any(|existing| existing == &url) {
            links.push(url);
        }
    }
    let landed = if landed.is_empty() || landed.eq_ignore_ascii_case("none") {
        best_landed
    } else {
        landed.to_string()
    };
    let release = if release.is_empty() {
        best_release
    } else {
        release.to_string()
    };
    let lines: Vec<String> = pieces
        .iter()
        .map(|piece| {
            if piece.summary.trim().is_empty() {
                format!("- {} {}", piece.reference, piece.title)
            } else {
                format!(
                    "- {} {}: {}",
                    piece.reference,
                    piece.title,
                    piece.summary.trim()
                )
            }
        })
        .collect();
    let rolled = format!(
        "All {} parts completed:\n{}",
        pieces.len(),
        lines.join("\n")
    );
    let note = if note.is_empty() {
        rolled
    } else {
        format!("{note}\n\n{rolled}")
    };
    (landed, release, note)
}

/// How a work item finishing via `item done` is already represented by a Live page in the
/// coordinator's Inbox (`Q1112`-`Q1114`).
enum DonePageCoverage {
    /// No active Live page covers this task in the coordinator's Inbox.
    None,
    /// A status/report Live page already represents this task in Inbox > Finished.
    StatusPage,
    /// One or more active, unanswered question Live pages for this task already sit in Pings.
    OpenQuestionPage { page_ids: Vec<String> },
}

/// Classifies whether an `item done` call is already covered by a Live page in the user's Inbox:
/// either a status Live page in Finished (whatever landed), or an active unanswered question Live
/// page in Pings (whatever landed, removing the former `--landed main` bypass that caused W22's
/// S11 + Q24 and W8's S3 + Q14 duplicates).
#[allow(clippy::too_many_arguments)]
fn classify_done_page_coverage(
    state: &AppState,
    db: &rusqlite::Connection,
    worker_scoped: bool,
    caller_key: &(String, String),
    coord_pid: &str,
    coord_sid: &str,
    summary: &str,
    result: &Value,
) -> DonePageCoverage {
    if worker_scoped && coordinators::peek_thread_published_status_page(caller_key) {
        return DonePageCoverage::StatusPage;
    }
    if !coord_pid.is_empty()
        && !coord_sid.is_empty()
        && item_has_status_page(
            state,
            db,
            worker_scoped,
            caller_key,
            coord_pid,
            coord_sid,
            result,
        )
    {
        return DonePageCoverage::StatusPage;
    }
    if coord_pid.is_empty() || coord_sid.is_empty() {
        return DonePageCoverage::None;
    }
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut push_unique = |id: String| {
        if !candidate_ids
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&id))
        {
            candidate_ids.push(id);
        }
    };
    if worker_scoped {
        for id in coordinators::peek_thread_published_question_page_ids(caller_key) {
            push_unique(id);
        }
    }
    for link in result_link_urls(result) {
        for id in coordinators::extract_visual_page_ids(&link) {
            push_unique(id);
        }
    }
    for id in coordinators::extract_visual_page_ids(summary) {
        push_unique(id);
    }
    let mut threads: Vec<(String, String)> = Vec::new();
    if worker_scoped {
        threads.push(caller_key.clone());
    }
    for thread in result
        .get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pid = thread["projectId"].as_str().unwrap_or_default();
        let sid = thread["sessionId"].as_str().unwrap_or_default();
        if !pid.is_empty() && !sid.is_empty() && !threads.iter().any(|(p, s)| p == pid && s == sid)
        {
            threads.push((pid.to_string(), sid.to_string()));
        }
    }
    if !threads.is_empty() {
        let floor_ms = result
            .get("createdAt")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
            .unwrap_or_else(|| {
                chrono::Utc::now()
                    .timestamp_millis()
                    .saturating_sub(3 * 60 * 1_000)
            });
        let published =
            crate::session_chat_open_questions::read_published_page_ids(db, coord_pid, coord_sid);
        for id in published.into_iter().rev().take(30) {
            let Some(page) = crate::visual_pages::published_page_summary(
                &state.paths.root_dir,
                &id,
                coord_pid,
                coord_sid,
            ) else {
                continue;
            };
            if page.created_ms.is_some_and(|created| created >= floor_ms)
                && threads.iter().any(|(pid, sid)| {
                    coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                })
            {
                push_unique(id);
            }
        }
    }
    let open_question_ids: Vec<String> = candidate_ids
        .into_iter()
        .filter(|id| {
            coordinators::is_open_question_page_ping(
                &state.paths.root_dir,
                db,
                coord_pid,
                coord_sid,
                id,
            )
        })
        .collect();
    if open_question_ids.is_empty() {
        DonePageCoverage::None
    } else {
        DonePageCoverage::OpenQuestionPage {
            page_ids: open_question_ids,
        }
    }
}

/// Lowercase `/visual/<id>` page ids among `links` that must NOT become a Done card's primary
/// footer action button (`Q1114` `demote-old-page-cta`): any Live page that is already answered,
/// retired, opened, dismissed/removed, or currently open as a Ping in the coordinator's Inbox.
pub(super) fn demoted_done_page_ids(
    state: &AppState,
    db: &rusqlite::Connection,
    coord_pid: &str,
    coord_sid: &str,
    links: &[String],
) -> std::collections::HashSet<String> {
    let mut demoted = std::collections::HashSet::new();
    if coord_pid.is_empty() || coord_sid.is_empty() || links.is_empty() {
        return demoted;
    }
    let page_ids: Vec<String> = links
        .iter()
        .filter_map(|url| crate::visual_pages::page_id_of(url))
        .collect();
    if page_ids.is_empty() {
        return demoted;
    }
    let removed: std::collections::HashSet<String> =
        crate::session_chat_open_questions::read_removed_page_ids(db, coord_pid, coord_sid)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    let opened: std::collections::HashSet<String> =
        crate::session_chat_open_questions::read_opened_page_ids(db, coord_pid, coord_sid)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    for id in page_ids {
        let lower = id.to_ascii_lowercase();
        let is_handled_or_open_ping = removed.contains(&lower)
            || opened.contains(&lower)
            || crate::visual_pages::is_page_retired(&state.paths.root_dir, &id)
            || crate::visual_pages::page_answered(&state.paths.root_dir, &id)
            || coordinators::is_open_question_page_ping(
                &state.paths.root_dir,
                db,
                coord_pid,
                coord_sid,
                &id,
            );
        if is_handled_or_open_ping {
            demoted.insert(lower);
        }
    }
    demoted
}

/// Whether a report page (a Live page that asks nothing) already tells the user about this work
/// item: one named in the item's links or summary, or one its thread published in the
/// coordinator's chat since the item was created. Then `item done` posts no `Done:` card, whatever
/// landed.
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// User (W243 Q1201 "Only the page"): when a finished piece of work has a report page, Statuses
/// shows only the page, with no Done card; work with no page still gets its Done card. Extends the
/// W186 rule that skipped it only for a page published in the same turn or a question page.
pub(super) fn item_has_status_page(
    state: &AppState,
    db: &rusqlite::Connection,
    worker_scoped: bool,
    caller_key: &(String, String),
    coord_pid: &str,
    coord_sid: &str,
    result: &Value,
) -> bool {
    let is_report = |id: &str| {
        crate::visual_pages::published_page_summary(&state.paths.root_dir, id, coord_pid, coord_sid)
            .is_some_and(|page| page.tags.is_empty() && !page.retired)
    };
    let mut named: Vec<String> = Vec::new();
    for link in result_link_urls(result) {
        named.extend(coordinators::extract_visual_page_ids(&link));
    }
    if let Some(now_text) = result.get("now").and_then(Value::as_str) {
        named.extend(coordinators::extract_visual_page_ids(now_text));
    }
    if named.iter().any(|id| is_report(id)) {
        return true;
    }
    let mut threads: Vec<(String, String)> = Vec::new();
    if worker_scoped {
        threads.push(caller_key.clone());
    }
    for thread in result
        .get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pid = thread["projectId"].as_str().unwrap_or_default();
        let sid = thread["sessionId"].as_str().unwrap_or_default();
        if !pid.is_empty() && !sid.is_empty() {
            threads.push((pid.to_string(), sid.to_string()));
        }
    }
    if threads.is_empty() {
        return false;
    }
    let Some(floor_ms) = result
        .get("createdAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis())
    else {
        return false;
    };
    let published =
        crate::session_chat_open_questions::read_published_page_ids(db, coord_pid, coord_sid);
    published.into_iter().rev().take(40).any(|id| {
        crate::visual_pages::published_page_summary(
            &state.paths.root_dir,
            &id,
            coord_pid,
            coord_sid,
        )
        .is_some_and(|page| {
            page.tags.is_empty()
                && !page.retired
                && page.created_ms.is_some_and(|created| created >= floor_ms)
                && threads.iter().any(|(pid, sid)| {
                    coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                })
        })
    })
}

/// Extracts normalized URLs from a work-item payload's `links` array (rendered as `{url, ...}`
/// objects or plain strings) and legacy single `link` field, deduplicated in order.
fn result_link_urls(result: &Value) -> Vec<String> {
    let mut urls = Vec::new();
    let mut push = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !urls.iter().any(|existing| existing == trimmed) {
            urls.push(trimmed.to_string());
        }
    };
    if let Some(entries) = result.get("links").and_then(Value::as_array) {
        for entry in entries {
            if let Some(url) = entry
                .as_str()
                .or_else(|| entry.get("url").and_then(Value::as_str))
            {
                push(url);
            }
        }
    }
    if let Some(url) = result.get("link").and_then(Value::as_str) {
        push(url);
    }
    urls
}

/// The `linkPurposes` an `item done` declared (`[{url, purpose}]`, from `--link-purpose`), with
/// unknown purposes and non-Live-page URLs left out.
fn declared_link_purposes(
    params: &Map<String, Value>,
) -> Vec<(String, crate::coordinators::LinkPurpose)> {
    params
        .get("linkPurposes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let url = entry.get("url").and_then(Value::as_str)?.trim();
            let purpose = crate::coordinators::LinkPurpose::parse(entry.get("purpose")?.as_str()?)?;
            crate::coordinators::is_live_page_url(url).then(|| (url.to_string(), purpose))
        })
        .collect()
}

/// What each Live page among a Finished card's `links` is for: the purpose this `item done`
/// declared, else the one its publishing agent stored on the page's record. Pages with neither
/// are left out, so their button stays "Open Live page" (coordinators/link_purpose.rs).
pub(super) fn finished_link_purposes(
    state: &AppState,
    links: &[String],
    declared: &[(String, crate::coordinators::LinkPurpose)],
) -> Vec<(String, crate::coordinators::LinkPurpose)> {
    links
        .iter()
        .filter(|url| crate::coordinators::is_live_page_url(url))
        .filter_map(|url| {
            let purpose = declared
                .iter()
                .find(|(declared_url, _)| declared_url == url)
                .map(|(_, purpose)| *purpose)
                .or_else(|| {
                    let page_id = crate::visual_pages::page_id_of(url)?;
                    crate::visual_pages::page_purpose(&state.paths.root_dir, &page_id)
                })?;
            Some((url.clone(), purpose))
        })
        .collect()
}

/// Window in which a user's own answer on a work item's ask or Live page suppresses an unread
/// `--landed none --status` echo card (Q1093 `skip-recent-user-answer`).
const RECENT_USER_ANSWER_WINDOW_MS: i64 = 30 * 60 * 1_000;

/// Whether the user recently answered a question ask or Live page belonging to this work item
/// (within [`RECENT_USER_ANSWER_WINDOW_MS`]), so finishing the item with `--landed none` logs
/// quietly to Recent even when `--status` is passed.
#[allow(clippy::too_many_arguments)]
fn item_recently_answered_by_user(
    state: &AppState,
    db: &rusqlite::Connection,
    worker_scoped: bool,
    caller_key: &(String, String),
    coord_pid: &str,
    coord_sid: &str,
    summary: &str,
    result: &Value,
) -> bool {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let cutoff_ms = now_ms.saturating_sub(RECENT_USER_ANSWER_WINDOW_MS);
    let is_recent_rfc3339 = |raw: &str| {
        chrono::DateTime::parse_from_rfc3339(raw)
            .ok()
            .is_some_and(|at| at.timestamp_millis() >= cutoff_ms)
    };
    // 1. A work-item ask answered by the user (not withdrawn) within the recent window.
    if let Some(asks) = result.get("asks").and_then(Value::as_array) {
        let answered_recently = asks.iter().any(|ask| {
            ask.get("withdrawn").and_then(Value::as_bool) != Some(true)
                && ask
                    .get("answered")
                    .and_then(Value::as_str)
                    .is_some_and(|ans| !ans.trim().is_empty())
                && ask
                    .get("settledAt")
                    .and_then(Value::as_str)
                    .is_some_and(is_recent_rfc3339)
        });
        if answered_recently {
            return true;
        }
    }
    // 2. An `answer` event recorded in the item's history within the recent window.
    if let Some(history) = result.get("history").and_then(Value::as_array) {
        let answered_in_history = history.iter().any(|ev| {
            ev.get("kind").and_then(Value::as_str) == Some("answer")
                && ev
                    .get("at")
                    .and_then(Value::as_str)
                    .is_some_and(is_recent_rfc3339)
        });
        if answered_in_history {
            return true;
        }
    }
    // 3. A question Live page linked to the item or published by its thread(s) that the user
    //    answered within the recent window.
    if coord_pid.is_empty() || coord_sid.is_empty() {
        return false;
    }
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut push_unique = |id: String| {
        if !candidate_ids.iter().any(|existing| existing == &id) {
            candidate_ids.push(id);
        }
    };
    for link in result_link_urls(result) {
        for id in coordinators::extract_visual_page_ids(&link) {
            push_unique(id);
        }
    }
    for id in coordinators::extract_visual_page_ids(summary) {
        push_unique(id);
    }
    let mut threads: Vec<(String, String)> = Vec::new();
    if worker_scoped {
        threads.push(caller_key.clone());
    }
    for thread in result
        .get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pid = thread["projectId"].as_str().unwrap_or_default();
        let sid = thread["sessionId"].as_str().unwrap_or_default();
        if !pid.is_empty() && !sid.is_empty() {
            threads.push((pid.to_string(), sid.to_string()));
        }
    }
    if !threads.is_empty() {
        let floor_ms = result
            .get("createdAt")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
            .unwrap_or(cutoff_ms);
        let published =
            crate::session_chat_open_questions::read_published_page_ids(db, coord_pid, coord_sid);
        for id in published.into_iter().rev().take(40) {
            let Some(page) = crate::visual_pages::published_page_summary(
                &state.paths.root_dir,
                &id,
                coord_pid,
                coord_sid,
            ) else {
                continue;
            };
            if !page.retired
                && page.created_ms.is_some_and(|created| created >= floor_ms)
                && threads.iter().any(|(pid, sid)| {
                    coordinators::from_thread_matches(page.from_thread.as_ref(), pid, sid)
                })
            {
                push_unique(id);
            }
        }
    }
    candidate_ids.iter().any(|id| {
        crate::visual_pages::page_answered_at_ms(&state.paths.root_dir, id)
            .is_some_and(|answered_ms| answered_ms >= cutoff_ms)
    })
}

/// `/api/importCoordinatorWork`: imports a source coordinator's open work (items, active threads,
/// open asks/to-dos, pending/unread Live pages, coming pages, open suggestions, and reminder memory
/// notes) into a v2 coordinator without copying instructions, memory rules, or playbook overrides.
pub(crate) async fn handle_import_coordinator_work_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |error: DomainStateError| {
        domain_error_response(endpoint_path.clone(), request_id.clone(), error)
    };
    let params = body
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let req_str = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let (Some(project_id), Some(session_id)) = (req_str("projectId"), req_str("sessionId")) else {
        return fail(DomainStateError::bad_request(
            "Coordinator import needs destination projectId and sessionId.",
        ));
    };
    let (Some(from_project_id), Some(from_session_id)) =
        (req_str("fromProjectId"), req_str("fromSessionId"))
    else {
        return fail(DomainStateError::bad_request(
            "Coordinator import needs source fromProjectId and fromSessionId.",
        ));
    };
    let options = coordinators::ImportOptions {
        dry_run: params.get("dryRun").and_then(Value::as_bool) == Some(true),
        include_sleeping: params.get("includeSleeping").and_then(Value::as_bool) == Some(true),
        skip_sleeping: params.get("skipSleeping").and_then(Value::as_bool) == Some(true),
        no_page: params.get("noPage").and_then(Value::as_bool) == Some(true),
        no_note: params.get("noNote").and_then(Value::as_bool) == Some(true),
        include_parked: params.get("includeParked").and_then(Value::as_bool) == Some(true),
        carry_notes: params
            .get("carryNotes")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_u64)
                    .filter(|v| *v > 0)
                    .map(|v| v as usize)
                    .collect()
            })
            .unwrap_or_default(),
        carry_notes_ref: params.get("carryNotesRef").and_then(Value::as_bool) == Some(true),
        // Only the phase handler may bind an import to a durable receipt.
        handoff_id: None,
        transfer_pending: caller.is_users_own_caller()
            || matches!(caller, crate::security::Principal::Peer { .. })
                && (params.contains_key("carryNotes")
                    || params.get("carryNotesRef") == Some(&Value::Bool(true))),
    };
    if (options.carry_notes_ref || !options.carry_notes.is_empty())
        && !caller.is_users_own_caller()
        && !matches!(caller, crate::security::Principal::Peer { .. })
    {
        return fail(DomainStateError {
            code: "forbidden",
            message: "Select handoff notes on the owner's device.".into(),
        });
    }
    if options.include_sleeping && options.skip_sleeping {
        return fail(DomainStateError::bad_request(
            "Pass either includeSleeping or skipSleeping, not both.",
        ));
    }
    let caller_session: Option<(String, String)> = match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.clone(), session_id.clone())),
        _ => None,
    };
    let run_state = state.clone();
    let run_result = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        if let Some((ref cpid, ref csid)) = caller_session {
            if coordinators::read_thread(&db, cpid, csid)?.is_some() {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Worker threads cannot run coordinator import.".to_string(),
                });
            }
        }
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        coordinators::run_coordinator_import(
            &run_state,
            &db,
            &repository,
            &(from_project_id, from_session_id),
            &(project_id, session_id),
            &options,
        )
    })
    .await;

    let (mut result, old_note, moved_remote_threads) = match run_result {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => return fail(error),
        Err(error) => {
            return fail(DomainStateError {
                code: "internalError",
                message: format!("Coordinator import task failed: {error}"),
            });
        }
    };
    if !moved_remote_threads.is_empty() {
        let mut synced_count = 0usize;
        let mut unsynced_refs = Vec::new();
        for moved in moved_remote_threads {
            let thread_ref =
                crate::ids::create_global_session_ref(&moved.key.0, &moved.key.1, &moved.key.2);
            let synced =
                super::coordinator_remote_runtime::sync_moved_remote_thread_peer(moved).await;
            if synced {
                synced_count += 1;
            } else {
                unsynced_refs.push(thread_ref.clone());
            }
            if let Some(threads) = result.get_mut("threads").and_then(Value::as_array_mut) {
                for entry in threads {
                    if entry.get("ref").and_then(Value::as_str) == Some(thread_ref.as_str()) {
                        if let Some(obj) = entry.as_object_mut() {
                            obj.insert("peerSynced".to_string(), json!(synced));
                        }
                    }
                }
            }
        }
        result["remotePeersSynced"] = json!(synced_count);
        result["remotePeersUnsynced"] = json!(unsynced_refs.len());
        if !unsynced_refs.is_empty() {
            let source_ref = result
                .pointer("/from/globalRef")
                .and_then(Value::as_str)
                .unwrap_or("the previous coordinator")
                .to_string();
            let warning = format!(
                "Could not update peer tag on {} moved remote thread(s) ({}); their remote computer still names {source_ref} until reachable and re-linked.",
                unsynced_refs.len(),
                unsynced_refs.join(", "),
            );
            if let Some(warnings) = result.get_mut("warnings").and_then(Value::as_array_mut) {
                warnings.push(Value::String(warning));
            }
        }
    }
    if let Some(note) = old_note {
        let status = coordinators::deliver_old_coordinator_note(state, note).await;
        result["oldCoordinatorNotified"] = json!(status);
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

async fn deliver_conversion_followup(
    state: &Arc<AppState>,
    followup: coordinators::ConversionFollowup,
    mut result: Option<&mut Value>,
) {
    if !followup.moved_remote_threads.is_empty() {
        let mut synced_count = 0usize;
        let mut unsynced_refs = Vec::new();
        for moved in followup.moved_remote_threads {
            let thread_ref =
                crate::ids::create_global_session_ref(&moved.key.0, &moved.key.1, &moved.key.2);
            let synced =
                super::coordinator_remote_runtime::sync_moved_remote_thread_peer(moved).await;
            if synced {
                synced_count += 1;
            } else {
                unsynced_refs.push(thread_ref.clone());
            }
            if let Some(res) = result.as_deref_mut() {
                if let Some(threads) = res
                    .pointer_mut("/import/threads")
                    .and_then(Value::as_array_mut)
                {
                    for entry in threads {
                        if entry.get("ref").and_then(Value::as_str) == Some(thread_ref.as_str()) {
                            if let Some(obj) = entry.as_object_mut() {
                                obj.insert("peerSynced".to_string(), json!(synced));
                            }
                        }
                    }
                }
            }
        }
        if let Some(res) = result.as_deref_mut() {
            res["remotePeersSynced"] = json!(synced_count);
            res["remotePeersUnsynced"] = json!(unsynced_refs.len());
            if let Some(imp) = res.get_mut("import").and_then(Value::as_object_mut) {
                imp.insert("remotePeersSynced".to_string(), json!(synced_count));
                imp.insert(
                    "remotePeersUnsynced".to_string(),
                    json!(unsynced_refs.len()),
                );
            }
            if !unsynced_refs.is_empty() {
                let warning = format!(
                    "Could not update peer tag on {} moved remote thread(s) ({}); their remote computer still names {} until reachable and re-linked.",
                    unsynced_refs.len(),
                    unsynced_refs.join(", "),
                    followup.old_global_ref,
                );
                if let Some(warnings) = res
                    .pointer_mut("/import/warnings")
                    .and_then(Value::as_array_mut)
                {
                    warnings.push(Value::String(warning));
                }
            }
        }
    }
    if let Some(note) = followup.old_note {
        let status = coordinators::deliver_old_coordinator_note(state, note).await;
        if let Some(res) = result.as_deref_mut() {
            res["oldCoordinatorNotified"] = json!(status);
            if let Some(imp) = res.get_mut("import").and_then(Value::as_object_mut) {
                imp.insert("oldCoordinatorNotified".to_string(), json!(status));
            }
        }
    }
}

/// `/api/convertCoordinatorToV2`: upgrades a v1 coordinator to v2 (importing open work by default,
/// never copying v1 instructions or playbook), queues when busy unless `now: true`, syncs moved
/// remote thread peers, and delivers the stop-and-forward note to the old v1 backup.
pub(crate) async fn handle_convert_coordinator_to_v2_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |error: DomainStateError| {
        domain_error_response(endpoint_path.clone(), request_id.clone(), error)
    };
    let params = match body.get("params") {
        Some(Value::Object(map)) => map,
        Some(_) => {
            return fail(DomainStateError::bad_request(
                "Converting a coordinator expects a params object.",
            ));
        }
        None => match body.as_object() {
            Some(map) => map,
            None => {
                return fail(DomainStateError::bad_request(
                    "Converting a coordinator needs projectId and sessionId.",
                ));
            }
        },
    };
    let Some(project_id) = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return fail(DomainStateError::bad_request(
            "Converting a coordinator needs projectId and sessionId.",
        ));
    };
    let Some(session_id) = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return fail(DomainStateError::bad_request(
            "Converting a coordinator needs projectId and sessionId.",
        ));
    };
    let cancel = params.get("cancel").and_then(Value::as_bool) == Some(true);
    let import_work = if params.get("noImport").and_then(Value::as_bool) == Some(true) {
        false
    } else {
        params
            .get("importWork")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    };
    let options = coordinators::UpgradeOptions {
        now: params.get("now").and_then(Value::as_bool) == Some(true),
        import_work,
        include_sleeping: params.get("includeSleeping").and_then(Value::as_bool) == Some(true),
        skip_sleeping: params.get("skipSleeping").and_then(Value::as_bool) == Some(true),
        no_page: params.get("noPage").and_then(Value::as_bool) == Some(true),
        no_note: params.get("noNote").and_then(Value::as_bool) == Some(true),
        hold_first_message: params.get("holdFirstMessage").and_then(Value::as_bool) == Some(true),
    };
    if !cancel {
        if let Err(error) = options.validate() {
            return fail(error);
        }
    }
    let caller_session: Option<(String, String)> = match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.clone(), session_id.clone())),
        _ => None,
    };
    let run_state = state.clone();
    let run_result = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&run_state.paths)
            .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
        if let Some((ref cpid, ref csid)) = caller_session {
            if coordinators::read_thread(&db, cpid, csid)?.is_some() {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Worker threads cannot convert a coordinator to v2.".to_string(),
                });
            }
        }
        let repository = DomainRepository::new(&db, run_state.metadata.server_id.as_str());
        coordinators::request_v1_to_v2_conversion(
            &run_state,
            &db,
            &repository,
            &(project_id, session_id),
            cancel,
            &options,
        )
    })
    .await;

    let (mut result, followup) = match run_result {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => return fail(error),
        Err(error) => {
            return fail(DomainStateError {
                code: "internalError",
                message: format!("Coordinator upgrade task failed: {error}"),
            });
        }
    };
    if let Some(followup) = followup {
        deliver_conversion_followup(state, followup, Some(&mut result)).await;
    }
    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(request_id, result),
    )
}

/// `/api/sendCoordinatorThreadNote`: a thread sends its coordinator a short one-line note right
/// after a push (`ghostex coordinator note "<commit> <one line>"`), recording it on the thread row
/// (for `coordinator status`) and waking/delivering it to the coordinator immediately while
/// keeping `agents send` and raw writes refused (`coordinators/thread_messages.rs`).
pub(crate) async fn handle_send_coordinator_thread_note_http(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let fail = |error: DomainStateError| {
        domain_error_response(endpoint_path.clone(), request_id.clone(), error)
    };
    let params = match crate::domain::read_domain_rpc_params(body) {
        Ok(params) => params,
        Err(error) => return fail(error),
    };
    let param = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let (project_id, session_id) = match caller {
        crate::security::Principal::Session {
            project_id,
            session_id,
            ..
        } => {
            if let Some(given_project) = param("projectId") {
                if given_project != *project_id {
                    return fail(DomainStateError {
                        code: "forbidden",
                        message: "A session can only send coordinator notes for itself.".into(),
                    });
                }
            }
            if let Some(given_session) = param("sessionId") {
                if given_session != *session_id {
                    return fail(DomainStateError {
                        code: "forbidden",
                        message: "A session can only send coordinator notes for itself.".into(),
                    });
                }
            }
            (project_id.clone(), session_id.clone())
        }
        _ => match (param("projectId"), param("sessionId")) {
            (Some(project_id), Some(session_id)) => (project_id, session_id),
            _ => {
                return fail(DomainStateError::bad_request(
                    "Sending a coordinator note needs projectId and sessionId.",
                ));
            }
        },
    };
    let note = param("note")
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty());
    let Some(note) = note else {
        return fail(DomainStateError::bad_request(
            "Give a short one-line note (e.g. \"<commit> <what landed>\").",
        ));
    };
    if note.chars().count() > coordinators::COORDINATOR_THREAD_NOTE_MAX_CHARS {
        return fail(DomainStateError::bad_request(format!(
            "Keep the note to one line under {} characters.",
            coordinators::COORDINATOR_THREAD_NOTE_MAX_CHARS
        )));
    }
    // A thread a coordinator on another computer started sends its note there; a connected
    // computer's note is taken only for such a thread of a coordinator here (GitHub #965,
    // coordinator_remote_note.rs).
    let peer_server = match caller {
        crate::security::Principal::Peer { server_id, .. } => Some(server_id.clone()),
        _ => None,
    };
    if peer_server.is_none() {
        let forward_wake = params.get("wake").and_then(Value::as_bool) == Some(true);
        if let Some(outcome) = super::coordinator_remote_note::forward_to_remote_coordinator(
            state,
            &project_id,
            &session_id,
            &note,
            forward_wake,
        )
        .await
        {
            return match outcome {
                Ok(result) => routed_json(
                    Some(endpoint_path.clone()),
                    StatusCode::OK,
                    rpc_success(request_id.clone(), result),
                ),
                Err(error) => fail(error),
            };
        }
    }

    let note_thread = match &peer_server {
        Some(server_id) => {
            QueuedNoteThread::Remote((server_id.clone(), project_id.clone(), session_id.clone()))
        }
        None => QueuedNoteThread::Local((project_id.clone(), session_id.clone())),
    };
    let db_state = state.clone();
    let db_project = project_id.clone();
    let db_session = session_id.clone();
    let db_note = note.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&db_state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
        let repository = DomainRepository::new(&db, db_state.metadata.server_id.as_str());
        if let Some(server_id) = &peer_server {
            return super::coordinator_remote_note::prepare_peer_note(
                &db,
                &repository,
                server_id,
                &db_project,
                &db_session,
            );
        }
        let thread =
            coordinators::read_thread(&db, &db_project, &db_session)?.ok_or_else(|| {
                DomainStateError::not_found(
                "This session is not a coordinator's thread, so `coordinator note` does not apply.",
            )
            })?;
        if thread.is_resolved() {
            return Err(DomainStateError::bad_request(
                "This thread is already marked done, so its note was not sent.",
            ));
        }
        let session = repository
            .get_session(&thread.project_id, &thread.session_id)?
            .ok_or_else(|| DomainStateError::not_found("The thread's session no longer exists."))?;
        let mut coordinator_key = thread.coordinator_key();
        let coord_session = repository.get_session(&coordinator_key.0, &coordinator_key.1)?;
        let coord_retired_or_closed = coordinators::is_session_retired_owner(&db, &coordinator_key)
            || coord_session.as_ref().is_none_or(|s| {
                !matches!(effective_lifecycle_state(s).as_str(), "running" | "sleeping")
            });
        if coord_retired_or_closed {
            if let Some(succ) = coordinators::resolve_verified_successor(
                &db,
                &repository,
                db_state.metadata.server_id.as_str(),
                &coordinator_key,
            )
            .filter(|s| s.same_server)
            {
                coordinator_key = (succ.project_id, succ.session_id);
            } else if coord_session.is_none() {
                return Err(DomainStateError::not_found(
                    "The coordinator session no longer exists.",
                ));
            } else {
                return Err(DomainStateError {
                    code: "targetRetired",
                    message: "This thread's coordinator is closed or retired with no active successor, so its note did not wake the closed copy.".to_string(),
                });
            }
        }
        let project = repository.get_project(&thread.project_id).ok().flatten();
        let names = agent_names(&repository);
        let sender = session_sender(&db_state, project.as_ref(), &session, &thread.key(), &names);
        let recorded_at = coordinators::record_thread_note(
            &db,
            &thread.project_id,
            &thread.session_id,
            &db_note,
        )?;
        let coordinator_ref = crate::ids::create_global_session_ref(
            db_state.metadata.server_id.as_str(),
            &coordinator_key.0,
            &coordinator_key.1,
        );
        Ok::<_, DomainStateError>((coordinator_key, sender, recorded_at, coordinator_ref))
    })
    .await;

    let (coordinator_key, sender, recorded_at, coordinator_ref) = match prepared {
        Ok(Ok(prepared)) => prepared,
        Ok(Err(error)) => return fail(error),
        Err(error) => {
            return fail(DomainStateError {
                code: "internalError",
                message: format!("Coordinator note task failed: {error}"),
            });
        }
    };

    // Coordinators v2: push/progress notes are SILENT by default (recorded on the thread, synced
    // to its attached work item's `now` line so In progress reflects it live, and queued into the
    // coordinator's passive `<ghostex-system>` digest). Pass `wake: true` (`--wake`) only when an
    // urgent wake-up is genuinely needed.
    let coord_is_v2 = open_gxserver_database(&state.paths)
        .map(|db| coordinators::is_coordinator_v2(&db, &coordinator_key))
        .unwrap_or(false);
    let wake = !coord_is_v2 || params.get("wake").and_then(Value::as_bool) == Some(true);
    if !wake {
        let sync_state = state.clone();
        let sync_coord = coordinator_key.clone();
        let sync_thread = (project_id.clone(), session_id.clone());
        let sync_title = sender.title.clone();
        let sync_note = note.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&sync_state.paths) {
                if let Ok(items) = coordinators::list_work_items(&db, &sync_coord) {
                    if let Some(item) = items
                        .iter()
                        .filter(|it| {
                            it.dropped_at.is_none()
                                && it.finished_at.is_none()
                                && it.has_thread(&sync_thread.0, &sync_thread.1)
                        })
                        .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
                    {
                        let rows = coordinators::cached_thread_rows(&sync_coord);
                        let mut p = serde_json::Map::new();
                        p.insert("op".into(), json!("now"));
                        p.insert("item".into(), json!(item.reference()));
                        p.insert("text".into(), json!(sync_note));
                        let _ = coordinators::handle_work_request(
                            &db,
                            &sync_coord,
                            &rows,
                            &p,
                            0,
                            &Default::default(),
                        );
                    }
                }
                coordinators::record_coordinator_digest(
                    &db,
                    &sync_coord,
                    &format!("Note from \"{sync_title}\": {sync_note}"),
                );
                let repo = DomainRepository::new(&db, sync_state.metadata.server_id.as_str());
                for (pid, sid) in coordinators::refresh_coordinator_panels(&db, &repo) {
                    let _ =
                        schedule_presentation_session_delta(&sync_state, &db, &repo, &pid, &sid);
                    republish_session_chat(&sync_state, &pid, &sid);
                }
            }
        })
        .await;
        return routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(
                request_id,
                json!({
                    "ok": true,
                    "note": note,
                    "recordedAt": recorded_at,
                    "coordinatorRef": coordinator_ref,
                    "queued": false,
                    "silent": true,
                }),
            ),
        );
    }

    let body_text = coordinators::note_report_body(&note);
    let message = agent_message(&sender, &body_text);
    let send_request_id = Uuid::new_v4().to_string();
    let hold = enqueue_note_if_holding(
        &coordinator_key,
        note_thread,
        message.clone(),
        send_request_id.clone(),
    );
    if hold == NoteHold::Full {
        return fail(DomainStateError {
            code: "tooManyNotes",
            message: "Your coordinator is compacting and already holds many notes, so this one was not sent. Put it in your final report instead.".to_string(),
        });
    }
    let queued_for_compaction = hold == NoteHold::Queued;
    if !queued_for_compaction {
        if let Err(error) =
            send_to_coordinator(state, &coordinator_key, &message, &send_request_id).await
        {
            return fail(DomainStateError {
                code: "deliveryFailed",
                message: format!(
                    "Recorded the note, but could not deliver it to the coordinator: {}",
                    error.trim()
                ),
            });
        }
    }

    routed_json(
        Some(endpoint_path),
        StatusCode::OK,
        rpc_success(
            request_id,
            json!({
                "ok": true,
                "note": note,
                "recordedAt": recorded_at,
                "coordinatorRef": coordinator_ref,
                "queued": queued_for_compaction,
            }),
        ),
    )
}

/// Returns true when a worker thread's final reply signals an unhandled blocker or failure
/// that should still wake the coordinator even if the thread marked its item done.
///
/// CDXC:Coordinators 2026-12-13 FIX (W181, Q1119 `unowned-pipeline-wake`):
/// v2 workers are instructed to write plain headings (`Blocked`, `## Blocked`) without decorative
/// emojis (`brief.rs`). Recognize plain `Blocked` / `## Blocked` headings alongside bold/emoji
/// forms so real blockers always wake the coordinator.
/// Pages `thread` published with `ghostex show` that are not yet forwarded to its coordinator and
/// still wait on the user (not retired or answered).
fn unforwarded_published_page_ids(
    state: &AppState,
    thread_project: &str,
    thread_session: &str,
) -> Vec<String> {
    let thread_key = format!("{thread_project}:{thread_session}");
    crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .map(|db| {
            let already = crate::visual_pages::read_forwarded_thread_pages(&db, &thread_key);
            crate::session_chat_open_questions::read_published_page_ids(
                &db,
                thread_project,
                thread_session,
            )
            .into_iter()
            .filter(|id| !already.contains(&id.to_ascii_lowercase()))
            .filter(|id| {
                crate::visual_pages::published_page_summary(
                    &state.paths.root_dir,
                    id,
                    thread_project,
                    thread_session,
                )
                .is_some_and(|summary| !summary.retired && !summary.answered)
            })
            .collect()
        })
        .unwrap_or_default()
}

pub(super) fn reply_needs_coordinator_attention(
    reply: &str,
    already_opened_holding_ask: bool,
) -> bool {
    let lower = reply.to_ascii_lowercase();
    for line in lower.lines() {
        let trimmed = line.trim();
        let heading_body = trimmed.trim_start_matches('#').trim();
        let is_plain_blocked_heading = heading_body == "blocked"
            || heading_body.starts_with("blocked:")
            || heading_body.starts_with("blocked -");
        if !already_opened_holding_ask
            && (trimmed.starts_with("🛑")
                || trimmed.contains("**blocked")
                || is_plain_blocked_heading)
        {
            return true;
        }
        if trimmed.contains("wake coordinator") || trimmed.contains("needs coordinator") {
            return true;
        }
    }
    false
}

/// Scans idle running v2 coordinators for open Outcome Items with zero active owner (`>= 2m`) or
/// due `--until` waits, returning one-shot wake messages (deduplicated in SQLite metadata).
fn collect_active_pipeline_wakes(
    state: &AppState,
    db: &rusqlite::Connection,
    coords: &[coordinators::CoordinatorKeyLifecycle],
    sessions: &mut coordinators::TickSessionCache<'_>,
    now: i64,
) -> Vec<PendingActiveSend> {
    let v2_keys = coordinators::v2_coordinator_keys(db);
    if v2_keys.is_empty() {
        return Vec::new();
    }
    let now_utc = chrono::Utc::now();
    let now_iso_str = crate::presentation::now_iso();
    let mut sends = Vec::new();
    for coord in coords {
        if matches!(coord.lifecycle_state.as_deref(), None | Some("stopped")) {
            continue;
        }
        let coord_key = &coord.key;
        if !v2_keys.contains(coord_key) {
            continue;
        }
        if super::coordinator_compaction::is_holding_reports(coord_key) {
            continue;
        }
        let Some(session) = sessions.get(coord_key) else {
            continue;
        };
        if effective_lifecycle_state(&session) != "running" {
            continue;
        }
        if crate::accounts::reset_used::waits_at_usage_limit(state, &session) {
            continue;
        }
        // Only sweep idle coordinators (skip while actively working on a turn).
        let activity = session
            .pointer("/runtimeSettings/agentActivity/activity")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if activity == "working" {
            continue;
        }
        let Ok(items) = coordinators::list_work_items(db, coord_key) else {
            continue;
        };
        if items.is_empty() {
            continue;
        }
        let mut active_local: HashSet<SessionKey> = HashSet::new();
        if let Ok(threads) = coordinators::list_threads_for(db, &coord_key.0, &coord_key.1) {
            for th in threads {
                let th_key = th.key();
                if th.is_resolved() || &th_key == coord_key {
                    continue;
                }
                let th_sess = sessions.get(&th_key);
                let st = coordinators::classify_thread_live(
                    th_sess.as_deref(),
                    coordinators::ThreadProgress::of(&th),
                    &now_iso_str,
                );
                if matches!(
                    st,
                    coordinators::ThreadState::Working | coordinators::ThreadState::Waiting
                ) {
                    active_local.insert(th_key);
                }
            }
        }
        let mut active_remote: HashSet<(String, String, String)> = HashSet::new();
        if let Ok(rthreads) = coordinators::list_remote_threads_for(db, coord_key) {
            for rt in rthreads {
                if rt.resolved_at.is_none()
                    && rt.last_state.as_deref().is_some_and(|s| {
                        s == coordinators::ThreadState::Working.as_str()
                            || s == coordinators::ThreadState::Waiting.as_str()
                    })
                {
                    active_remote.insert(rt.key());
                }
            }
        }
        let alerts = coordinators::find_unowned_pipeline_alerts(
            &state.paths.root_dir,
            db,
            coord_key,
            &items,
            &active_local,
            &active_remote,
            now,
        );
        if !alerts.is_empty() {
            let lines: Vec<String> = alerts
                .iter()
                .map(|a| {
                    let target_part = if a.target.is_empty() {
                        String::new()
                    } else {
                        format!(" [target: {}]", a.target)
                    };
                    format!(
                        "- {} (\"{}\"){} : {}",
                        a.item_ref, a.title, target_part, a.reason
                    )
                })
                .collect();
            let sig = alerts
                .iter()
                .map(|a| a.signature.as_str())
                .collect::<Vec<_>>()
                .join("|");
            let unowned_rules = coordinators::standing_rules::matching_wakeup_block(
                db,
                coord_key,
                coordinators::RuleTrigger::WhenUnowned,
                None,
                None,
                None,
            );
            let mut msg = format!(
                "Ghostex active pipeline check: open item(s) have no active owner:\n{}\nAssign the next thread (prioritizing any requested target first), close the item, or park/wait it explicitly.",
                lines.join("\n")
            );
            if let Some(block) = unowned_rules {
                msg.push_str("\n\n");
                msg.push_str(&block);
            }
            sends.push(PendingActiveSend {
                target: coord_key.clone(),
                remote_server_id: None,
                message: msg,
                request_id: format!("pipeline-unowned:{}:{}", coord_key.1, sig),
                scope_sync: None,
            });
        }
        let due = coordinators::find_due_date_wait_alerts(db, coord_key, &items, now_utc);
        if !due.is_empty() {
            let lines: Vec<String> = due
                .iter()
                .map(|(r, t, until)| format!("- {r} (\"{t}\") due {until}"))
                .collect();
            let sig = due
                .iter()
                .map(|(r, _, u)| format!("{r}:{u}"))
                .collect::<Vec<_>>()
                .join("|");
            sends.push(PendingActiveSend {
                target: coord_key.clone(),
                remote_server_id: None,
                message: format!(
                    "Ghostex active pipeline check: scheduled wait(s) are now due:\n{}\nResume, finish, or reschedule each item.",
                    lines.join("\n")
                ),
                request_id: format!("pipeline-due:{}:{}", coord_key.1, sig),
                scope_sync: None,
            });
        }
    }
    sends
}

#[cfg(test)]
mod skill_only_start_tests {
    use super::prepare_coordinator_create_params;
    use serde_json::{json, Map, Value};

    fn prepared(coordinator: Value) -> Value {
        let params = json!({ "coordinator": coordinator });
        let params: Map<String, Value> = params.as_object().unwrap().clone();
        Value::Object(prepare_coordinator_create_params(&params).unwrap())
    }

    #[test]
    fn a_coordinator_without_a_first_request_is_marked_skill_only() {
        let params = prepared(json!({ "goal": "Ship it" }));
        assert_eq!(
            params["runtimeSettings"]["coordinatorSkillOnlyStart"],
            json!(true)
        );
    }

    #[test]
    fn a_coordinator_with_a_first_request_is_not() {
        let params = prepared(json!({ "firstRequest": "Fix the build" }));
        assert!(params["runtimeSettings"]
            .get("coordinatorSkillOnlyStart")
            .is_none());
    }
}

#[cfg(test)]
mod offline_tests {
    use super::*;

    fn key(id: &str) -> SessionKey {
        ("p".to_string(), id.to_string())
    }

    #[test]
    fn each_held_coordinator_hears_once_when_the_network_is_back() {
        let mut memory = SupervisorMemory::default();
        assert!(!follow_network(&mut memory, None, 0));
        assert!(follow_network(&mut memory, Some(1_000), 2_000));
        memory.held_coordinators.insert(key("c1"));
        memory.held_coordinators.insert(key("c2"));
        // Many offline ticks, still one line each.
        for now in (4_000..60_000).step_by(2_000) {
            assert!(follow_network(&mut memory, Some(1_000), now));
            memory.held_coordinators.insert(key("c1"));
        }
        assert!(
            memory.back_lines.is_empty(),
            "nothing is said while offline"
        );
        assert!(!follow_network(&mut memory, None, 106 * 60_000 + 1_000));
        assert_eq!(memory.back_lines.len(), 2);
        assert!(memory.held_coordinators.is_empty());
        let line = &memory.back_lines[&key("c1")];
        assert!(line.starts_with("Ghostex: this computer was offline from "));
        assert!(line.contains("(1 hour 46 minutes)"), "{line}");
        // Online ticks after that owe nothing more.
        assert!(!follow_network(&mut memory, None, 107 * 60_000));
        assert_eq!(memory.back_lines.len(), 2);
    }
}
