//! What the supervisor remembers between ticks, its waits, and holding still while offline.

use super::*;

pub(super) const TICK: Duration = Duration::from_secs(2);
/// How long a changed card waits for others changing with it before the pass it wakes.
pub(super) const CARD_WAKE_GATHER: Duration = Duration::from_millis(200);
/// A thread must stay out of work this long before its turn counts as finished: hooks and title
/// observation can dip between tool calls.
pub(super) const FINISH_STABILITY_MS: i64 = 4_000;
/// Waits after a failed delivery, doubled per failure up to the last value.
pub(in crate::server) const RETRY_DELAYS_MS: [i64; 4] = [10_000, 20_000, 40_000, 60_000];
/// A message handed to a thread is reported undelivered only once it is this old...
pub(in crate::server) const UNDELIVERED_MIN_AGE_MS: i64 = 60_000;
/// ...and the thread has sat idle without it this long: a busy thread takes a message typed during
/// its turn at its next input boundary, and a starting one once its input box appears.
pub(in crate::server) const UNDELIVERED_IDLE_MS: i64 = 20_000;
/// How often one thread's transcript is read for a pending message.
pub(super) const DELIVERY_CHECK_EVERY_MS: i64 = 6_000;
/// How long an open thread's session stays closed before it is reported closed and marked done.
pub(super) const CLOSED_GRACE_MS: i64 = 60_000;

#[derive(Default)]
pub(in crate::server) struct SupervisorMemory {
    /// When each thread was first seen out of work since it last worked.
    pub(super) not_working_since: HashMap<SessionKey, i64>,
    /// When each open thread's session was first seen closed (`CLOSED_GRACE_MS`).
    pub(super) stopped_since: HashMap<SessionKey, i64>,
    /// Coordinators with a delivery running right now.
    pub(super) in_flight: HashSet<SessionKey>,
    /// Each coordinator's run of failed deliveries.
    pub(super) retry: HashMap<SessionKey, FailureStreak>,
    pub(super) transcript_gates: HashMap<SessionKey, SessionChatTranscriptGate>,
    /// Transcript gates for coordinator sessions themselves (kept separate from open thread keys).
    pub(super) coordinator_transcript_gates: HashMap<SessionKey, SessionChatTranscriptGate>,
    /// Each thread's transcript file, resolved once for the pending-message check.
    pub(super) transcript_paths: HashMap<SessionKey, coordinators::ThreadTranscriptPath>,
    /// When each thread's pending message was last looked for in its transcript.
    pub(super) delivery_checked_at: HashMap<SessionKey, i64>,
    /// Since when a thread has been idle without its pending message (sent at, since).
    pub(super) undelivered_idle_since: HashMap<SessionKey, (String, i64)>,
    /// The `sendRequestId` of each report still waiting to reach its coordinator, by coordinator
    /// and report text, so a retried report is the same send to gxserver's send ledger.
    pub(super) report_send_ids: HashMap<(SessionKey, String), String>,
    /// Empryo coordinators: when their role was last checked, and how often it was typed again.
    pub(super) empryo_roles: HashMap<SessionKey, EmpryoRoleCheck>,
    /// Each working thread's output clock, for its "no new output" report (coordinators/stall.rs).
    pub(super) stalls: HashMap<SessionKey, coordinators::StallWatch>,
    /// Each idle thread's clock, for its "idle though a background job waits" report
    /// (coordinators/idle_wait.rs).
    pub(super) idle_waits: HashMap<SessionKey, coordinators::IdleWatch>,
    /// Each thread's stretch of work, for its "too much for one worker" report
    /// (coordinators/long_task.rs).
    pub(super) long_tasks: HashMap<SessionKey, coordinators::LongTaskWatch>,
    /// When each working thread's transcript was last read for the line it is on.
    pub(super) activity_read_at: HashMap<SessionKey, i64>,
    /// What each open thread's transcript last said about its newest turn.
    pub(super) turns: HashMap<SessionKey, TurnReading>,
    /// In-between no-result thread reports held until the thread's next real report, close, or
    /// long idle (GitHub #809, coordinators/held_reports.rs).
    pub(super) held_reports: HashMap<SessionKey, Vec<coordinators::HeldThreadReport>>,
    /// Monotonic version of `held_reports` so concurrent delivery tasks never overwrite a newer
    /// persisted snapshot with an older one.
    pub(super) held_reports_version: u64,
    /// Finished turn replies saved while a thread's coordinator was compacting so a later turn
    /// before compaction finishes cannot replace and lose an earlier queued turn's report
    /// (GitHub #810).
    pub(super) compaction_queued_replies: HashMap<SessionKey, Vec<String>>,
    /// Automatic compaction state and queued report order per coordinator (GitHub #810,
    /// server/coordinator_compaction.rs).
    pub(in crate::server) compactions: CoordinatorCompactionTracker,
    /// The outage the supervisor is holding through (since when this computer is offline).
    pub(super) offline_since: Option<i64>,
    /// Coordinators whose threads were working, or whose reports waited, during that outage.
    pub(super) held_coordinators: HashSet<SessionKey>,
    /// The one line each of them gets once the network is back, until it is delivered.
    pub(super) back_lines: HashMap<SessionKey, String>,
}

/// Follows the network for the supervisor: true while this computer is offline. When it comes
/// back, every coordinator held meanwhile is owed one line saying so.
///
/// CDXC:OfflineHold 2026-11-07 WHY:
/// During the 2026-11-07 outage one thread was nudged and reported to its coordinator 9 times, none of which could help. While offline, the threads' clocks are held (stall.rs, idle_wait.rs) and nothing is typed into a coordinator, whose agent could not answer either; reports are worked out from the threads' states on every tick, so a held one goes out once the network is back. Each held coordinator then hears once, not once per thread per round.
pub(super) fn follow_network(
    memory: &mut SupervisorMemory,
    offline_since: Option<i64>,
    now: i64,
) -> bool {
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
pub(super) fn back_line(offline_since: i64, back_at: i64) -> String {
    format!(
        "Ghostex: this computer was offline from {} to {} ({}). Nudges and not-moving reports for your threads were held meanwhile; their clocks start again now, and any held reports follow.",
        crate::network_status::local_clock(offline_since),
        crate::network_status::local_clock(back_at),
        crate::network_status::outage_length(back_at - offline_since),
    )
}

pub(in crate::server) enum ReportKind {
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
    /// Busy on one task for long with parts of it left (coordinators/long_task.rs).
    LongTask {
        due: coordinators::LongTaskDue,
    },
    /// Its session stopped unexpectedly and was restarted, or could not be (session_self_heal.rs).
    SelfHeal {
        report: crate::session_self_heal::HealReport,
    },
    /// A worker that sits idle without a word (coordinators/worker_words.rs): its wait is over and it
    /// is asked, or it was asked and did not answer.
    WithoutAWord {
        overdue: coordinators::Overdue,
    },
    /// Held in-between update(s) flushed because the thread stayed idle with no follow-up turn
    /// (GitHub #809, coordinators/held_reports.rs).
    HeldIdleFlush,
}

pub(in crate::server) struct PendingReport {
    pub(in crate::server) thread: ThreadRecord,
    pub(in crate::server) kind: ReportKind,
    pub(super) sender: MessageSender,
    pub(super) session: Option<Value>,
}

pub(in crate::server) enum DeliveryItem {
    Note(QueuedCoordinatorNote),
    Report { seq: u64, report: PendingReport },
}

impl DeliveryItem {
    pub(super) fn seq(&self) -> u64 {
        match self {
            Self::Note(note) => note.seq,
            Self::Report { seq, .. } => *seq,
        }
    }
}

pub(in crate::server) struct Delivery {
    pub(super) coordinator: SessionKey,
    /// Reports and queued thread notes interleaved in true arrival order.
    pub(in crate::server) items: Vec<DeliveryItem>,
    /// The network is back: said first (`follow_network`).
    pub(super) back_line: Option<String>,
    /// Threads that resumed automatically after a usage-limit reset: said once per burst.
    pub(super) limit_resume_threads: Vec<ResumedThreadNotice>,
    /// Q1115: true when this round drains queued updates released after compaction on a
    /// Coordinator v2, so 2+ wake-worthy `Note` / `Finished` updates go out as one combined turn.
    pub(super) batch_post_compaction: bool,
}

#[derive(Default)]
pub(in crate::server) struct TickOutput {
    pub(in crate::server) deliveries: Vec<Delivery>,
    pub(super) compactions: Vec<CompactionStart>,
    pub(super) version_notes: Vec<coordinators::VersionNote>,
    pub(super) conversion_followups: Vec<coordinators::ConversionFollowup>,
    pub(super) active_sends: Vec<PendingActiveSend>,
    /// Inbox answers to workers' question cards (coordinators/worker_question_ping.rs).
    pub(super) question_answers: Vec<coordinators::QuestionAnswerDelivery>,
    /// Coordinators whose workers a scout looks at now (scout.rs).
    pub(super) looks: Vec<scout::Look>,
}

pub(in crate::server) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(super) fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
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
