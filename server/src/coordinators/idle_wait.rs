//! A coordinator's thread that ended its turn and sits idle although something waits for it: task
//! notifications its agent queued and never took, or a last message saying it waits on a
//! background job that no longer runs. The supervisor (server/coordinator_runtime/) keeps one
//! `IdleWatch` per idle thread: after 10 minutes without a new turn it nudges the thread and
//! reports to its coordinator, again every 10 minutes until a new turn starts, and 10 minutes after
//! the nudge the thread counts as stuck (the red dot, a notification and the not-moving sound,
//! through the same quiet map as stall.rs).
//!
//! CDXC:Coordinators 2026-11-06 DECISION:
//! A thread (G7h13, 2026-11-05) ended its turn with "The Linux check and both watchers are still running in the background; I'll pick up the result when it lands." Its three jobs were stopped ten minutes later (Auto Sleep slept the session, see CDXC:SessionStatus 2026-11-06 in session_chat_terminal_activity/types.rs), their notifications sat queued in its transcript, and it stayed idle for three hours while the stall watch, which covers only working threads, said nothing. User, through the coordinator: an idle thread that has queued, undelivered task notifications or harness rows, or ended its last turn saying it waits on a background job, and has had no new turn for 10 minutes, gets the stall treatment: Ghostex nudges it ("Your background job looks finished: read its result and carry on.") and reports to the coordinator, again every 10 minutes until it moves, with the red dot after the nudge. A thread whose screen still shows its background work running is left alone for (b): its job has not finished, and Claude Code hands it the result itself when it does.
//!
//! CDXC:Coordinators 2026-11-06 DECISION:
//! User, of a board that showed three threads as "parked" while one was put to sleep mid-command and another had stopped after "Now opening the fold.": "why is board not up to date?? what can we do to avoid this please?". Two more things leave a thread owing work after its turn: (c) its last message, which carries no handover marker, ends saying what it does next ("Now opening the fold."), so the agent stopped mid-task; (d) its transcript's newest turn never ended (the agent was put to sleep or died mid-turn, or a restart cut it off). Both get the same rounds as (a) and (b), with their own nudge, and while one holds, Auto Sleep leaves the thread awake and the board shows it under In progress with what it owes instead of as parked (board.rs, panel.rs).

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};

use serde_json::Value;

use super::idle_progress::IdleProgress;
use super::records::ThreadRecord;
use super::stall::{test_scaled, SessionQuiet};
use crate::session_details::OwnScript;

/// One round of idleness: nudged and reported after one, reported again after each further one.
pub const IDLE_ROUND_MS: i64 = 10 * 60_000;
/// Rounds before an idle thread counts as stuck (10 minutes after its nudge).
pub const IDLE_STUCK_ROUNDS: u32 = 2;
/// How often one idle thread's transcript tail is read.
const IDLE_CHECK_EVERY_MS: i64 = 60_000;
/// How much of a Claude transcript's end is read for queued notifications.
const RAW_TAIL_BYTES: u64 = 256 * 1024;
/// How much of the end of a last message is read for "I wait on a background job".
const LAST_WORDS_CHARS: usize = 600;

/// One round as it runs: `IDLE_ROUND_MS`, shortened only on a debug test server.
pub fn idle_round_ms() -> i64 {
    test_scaled(IDLE_ROUND_MS)
}

/// The message Ghostex sends an idle thread at its first round, when a background job waits.
pub const IDLE_NUDGE_MESSAGE: &str =
    "Ghostex: your background job looks finished: read its result and carry on.";

/// The message Ghostex sends a thread that stopped mid-task or whose turn was cut off.
pub const IDLE_CARRY_ON_MESSAGE: &str =
    "Ghostex: your last turn stopped before your task was done: carry on where you left off, or say you're finished.";

/// The same for a thread on another computer.
pub const REMOTE_CARRY_ON_MESSAGE: &str =
    "You stopped before finishing your task. Carry on from where you left off.";

/// Whether a prompt is the reminder of a finished job (`IDLE_NUDGE_MESSAGE`).
pub fn is_job_reminder_text(text: &str) -> bool {
    text.trim_start().starts_with(IDLE_NUDGE_MESSAGE)
}

/// Whether a prompt is one of the reminders Ghostex sends a thread by itself.
pub fn is_reminder_text(text: &str) -> bool {
    is_job_reminder_text(text)
        || super::is_ask_for_a_word(text)
        || text.trim_start().starts_with(IDLE_CARRY_ON_MESSAGE)
        || text.trim_start().starts_with(REMOTE_CARRY_ON_MESSAGE)
        || super::stall::is_stall_nudge_text(text)
}

/// Why an idle thread is watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleWaitReason {
    /// Task notifications (or other harness rows) its agent queued and never took.
    Queued(usize),
    /// Its last message says it waits on a background job, and none shows as running.
    SaidWaiting,
    /// Its last message ends saying what it does next: the agent stopped mid-task.
    SaidCarryingOn,
    /// Its transcript's newest turn never ended: the agent was put to sleep, died or was
    /// restarted mid-turn.
    TurnCutOff,
    /// Its last message says it waits on a background job that still runs, or that it said so again
    /// when reminded: nothing is wrong. Shown on the board, never reported or nudged.
    JobRunning,
}

impl IdleWaitReason {
    /// The nudge Ghostex sends at the first round.
    pub fn nudge_message(self) -> &'static str {
        match self {
            Self::Queued(_) | Self::SaidWaiting | Self::JobRunning => IDLE_NUDGE_MESSAGE,
            Self::SaidCarryingOn | Self::TurnCutOff => IDLE_CARRY_ON_MESSAGE,
        }
    }

    /// The word the board and the Workers rows carry for it (`unfinished`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued(_) => "queued",
            Self::SaidWaiting => "waitsOnJob",
            Self::SaidCarryingOn => "carriesOn",
            Self::TurnCutOff => "cutOff",
            Self::JobRunning => "jobRunning",
        }
    }
}

/// A report a watch says is due: when the idle stretch began (its turn's end), which round this
/// is, and why.
#[derive(Clone, Debug)]
pub struct IdleDue {
    pub since: i64,
    pub round: u32,
    pub reason: IdleWaitReason,
}

/// One idle thread's clock, from the end of the turn its last report came from.
///
/// CDXC:Coordinators 2026-11-12 WHY:
/// GitHub #554: the rounds a watch had reported, and the outage it held through, lived only here, so after a gxserver restart a thread already reported idle was reported for the same round again, and nudged a second time when that round was its first (reproduced on a test server: one restart repeated "idle for 1 minutes" with its nudge, the next repeated "still idle"). Its clock already survived (it counts from the thread's `reportedAt`); its progress is now kept on the thread's row too (idle_progress.rs), read when a watch starts (`resume`) and saved when it changes (`unsaved`), so a restart picks up at the next round.
pub struct IdleWatch {
    since: i64,
    /// The last moment the clock was held while offline: rounds count from here when it is later
    /// than `since` (CDXC:OfflineHold in network_status).
    held_at: i64,
    path: super::delivery::ThreadTranscriptPath,
    checked_at: Option<i64>,
    reason: Option<IdleWaitReason>,
    reported_rounds: u32,
    /// Held on the last observation: the progress is not saved while the clock moves with an
    /// outage, only once it is back.
    holding: bool,
    /// The progress the thread's row holds for this stretch.
    saved: IdleProgress,
    waits: WaitedJobs,
}

/// What an idle stretch saw of the jobs its thread waits on.
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User ("Do it"): "A reminder the thread answered with nothing changed is not repeated until something changes (a job really ends, a new message, the item's due time)." Every answer ends a turn and so starts a new idle stretch, which is why the ten-minute round began again each time (G0sr9, three reminders in half an hour). A stretch that began with the answer to the job reminder, still saying it waits, is quiet until a job seen running in it ends; a new message starts another stretch by itself, and a due date is told to its coordinator (active_pipeline.rs).
#[derive(Default)]
struct WaitedJobs {
    /// The scripts of its own seen at the last look.
    last: HashSet<OwnScript>,
    /// Those seen at two looks: one that comes and goes between looks is no job.
    lasting: HashSet<OwnScript>,
    /// Any job was seen running.
    ran: bool,
    /// One of its own scripts ended while it waited.
    ended: bool,
}

impl WaitedJobs {
    /// The reason a look gives, after what the stretch saw before it. `answered` says the stretch
    /// began with the thread's answer to the job reminder.
    fn settle(&mut self, look: IdleLook, answered: bool) -> Option<IdleWaitReason> {
        if let Some(scripts) = look.scripts {
            self.ended |= self.lasting.iter().any(|script| !scripts.contains(script));
            self.lasting = self.last.intersection(&scripts).cloned().collect();
            self.last = scripts;
        }
        match look.reason {
            Some(IdleWaitReason::JobRunning) if self.ended => Some(IdleWaitReason::SaidWaiting),
            Some(IdleWaitReason::JobRunning) => {
                self.ran = true;
                look.reason
            }
            Some(IdleWaitReason::SaidWaiting) if answered && !self.ran && !self.ended => {
                Some(IdleWaitReason::JobRunning)
            }
            reason => reason,
        }
    }
}

/// One look at an idle session.
struct IdleLook {
    reason: Option<IdleWaitReason>,
    /// The scripts of its own that run, when the look asked for them.
    scripts: Option<HashSet<OwnScript>>,
}

impl From<Option<IdleWaitReason>> for IdleLook {
    fn from(reason: Option<IdleWaitReason>) -> Self {
        Self {
            reason,
            scripts: None,
        }
    }
}

impl IdleWatch {
    pub fn new(since: i64) -> Self {
        Self {
            since,
            held_at: 0,
            path: Default::default(),
            checked_at: None,
            reason: None,
            reported_rounds: 0,
            holding: false,
            saved: IdleProgress::fresh(since),
            waits: WaitedJobs::default(),
        }
    }

    /// A watch for the stretch since `since` that picks up the progress its thread's row kept, when
    /// that progress belongs to this stretch (a later turn's end starts a new one).
    pub fn resume(since: i64, saved: Option<IdleProgress>) -> Self {
        let mut watch = Self::new(since);
        if let Some(saved) = saved.filter(|saved| saved.since == since) {
            watch.held_at = saved.clock_from;
            watch.reported_rounds = saved.reported_rounds;
            watch.saved = saved;
        }
        watch
    }

    /// The progress to save on the thread's row, when it differs from what the row holds and the
    /// clock is not held by an outage right now.
    pub fn unsaved(&self) -> Option<IdleProgress> {
        let progress = IdleProgress {
            since: self.since,
            clock_from: self.clock_from(),
            reported_rounds: self.reported_rounds,
        };
        (!self.holding && progress != self.saved).then_some(progress)
    }

    /// The thread's row now holds `progress`.
    pub fn note_saved(&mut self, progress: IdleProgress) {
        if progress.since == self.since {
            self.saved = progress;
        }
    }

    pub fn since(&self) -> i64 {
        self.since
    }

    /// BLOCKING (a transcript tail read), at most every `IDLE_CHECK_EVERY_MS`. Returns the report
    /// due now, if any. `turn_open` says the transcript's newest turn never ended, `answered` that
    /// it was the answer to the job reminder.
    pub fn observe(
        &mut self,
        session: &Value,
        thread: &ThreadRecord,
        turn_open: bool,
        answered: bool,
        now: i64,
    ) -> Option<IdleDue> {
        if crate::network_status::session_offline(session)
            || crate::owner_asks::waits_for_user(session)
        {
            self.hold(now);
            return None;
        }
        self.holding = false;
        if self
            .checked_at
            .is_none_or(|checked| now - checked >= test_scaled(IDLE_CHECK_EVERY_MS))
        {
            self.checked_at = Some(now);
            let look = idle_look(
                session,
                thread.last_report.as_deref(),
                turn_open,
                answered,
                &mut self.path,
            );
            self.reason = self.waits.settle(look, answered);
        }
        if matches!(
            self.reason,
            Some(IdleWaitReason::Queued(_) | IdleWaitReason::TurnCutOff)
        ) {
            super::task_wait::cancel(&thread.project_id, &thread.session_id);
        } else if super::task_wait::active(session) {
            self.hold(now);
            return None;
        }
        // A job that still runs hands the thread its result itself. The rounds count from its end,
        // so the first report after it still carries the nudge.
        if self.reason == Some(IdleWaitReason::JobRunning) {
            self.hold(now);
            return None;
        }
        let reason = self.reason?;
        let round = self.round(now);
        (round > self.reported_rounds).then(|| IdleDue {
            since: self.clock_from(),
            round,
            reason,
        })
    }

    /// The computer (or the agent's API) is offline, or its job runs: a nudge could not help, so the
    /// idle clock starts again from the last held moment.
    pub fn hold(&mut self, now: i64) {
        self.held_at = self.held_at.max(now);
        self.reported_rounds = 0;
        self.holding = true;
    }

    /// Where the rounds count from: the turn's end, or the end of an outage after it.
    fn clock_from(&self) -> i64 {
        self.since.max(self.held_at)
    }

    fn round(&self, now: i64) -> u32 {
        ((now - self.clock_from()).max(0) / idle_round_ms()) as u32
    }

    /// Why it is watched, as last checked, while something waits for it.
    pub fn reason(&self) -> Option<IdleWaitReason> {
        self.reason
    }

    pub fn mark_reported(&mut self, round: u32) {
        self.reported_rounds = self.reported_rounds.max(round);
    }

    /// What the sidebar, the board and `coordinator status` show, while something waits for it.
    pub fn view(&self, now: i64) -> Option<SessionQuiet> {
        self.reason
            .filter(|reason| *reason != IdleWaitReason::JobRunning)?;
        let round = self.round(now);
        Some(SessionQuiet {
            last_output_at: Some(self.since),
            quiet_since: self.clock_from(),
            stalled: round >= 1,
            stuck: round >= IDLE_STUCK_ROUNDS,
        })
    }
}

/// BLOCKING. Why an idle session should be taking a new turn, if anything says so, judged by its
/// last words (a thread's are its last report). `turn_open` says the transcript's newest turn never
/// ended. Autopilot reads every covered session this way (server/autopilot_runtime.rs).
pub fn session_idle_reason(
    session: &Value,
    last: Option<&str>,
    turn_open: bool,
    path: &mut super::delivery::ThreadTranscriptPath,
) -> Option<IdleWaitReason> {
    idle_look(session, last, turn_open, false, path).reason
}

/// `answered`: `last` answers the job reminder, so "nothing has finished" says it waits too.
fn idle_look(
    session: &Value,
    last: Option<&str>,
    turn_open: bool,
    answered: bool,
    path: &mut super::delivery::ThreadTranscriptPath,
) -> IdleLook {
    let says_it_waits = |last: &str| {
        says_it_waits(last) || (answered && super::reminder_answer_has_nothing_new(last))
    };
    let queued = queued_harness_rows(session, path);
    if queued > 0 {
        return Some(IdleWaitReason::Queued(queued)).into();
    }
    if !turn_open && super::task_wait::active(session) {
        return Some(IdleWaitReason::JobRunning).into();
    }
    let background_runs =
        crate::presentation::session_background_work_detected_at(session).is_some();
    // Its job still runs: Claude Code hands it the result when it ends.
    if background_runs {
        return last
            .is_some_and(says_it_waits)
            .then_some(IdleWaitReason::JobRunning)
            .into();
    }
    if turn_open {
        return Some(IdleWaitReason::TurnCutOff).into();
    }
    let waits = last.is_some_and(says_it_waits);
    if !waits && !last.is_some_and(says_it_carries_on) {
        return None.into();
    }
    // A Native chat's job, or one Codex left running, shows in no terminal footer.
    if crate::session_details::agent_job_runs(session) {
        return waits.then_some(IdleWaitReason::JobRunning).into();
    }
    if !waits {
        return Some(IdleWaitReason::SaidCarryingOn).into();
    }
    let scripts = own_scripts(session, path);
    IdleLook {
        reason: Some(if scripts.is_empty() {
            IdleWaitReason::SaidWaiting
        } else {
            IdleWaitReason::JobRunning
        }),
        scripts: Some(scripts),
    }
}

/// BLOCKING. Whether a script the session started outside its agent's own list still runs.
pub(super) fn own_script_runs(session: &Value) -> bool {
    !own_scripts(session, &mut Default::default()).is_empty()
}

/// BLOCKING. The scripts the session started outside its agent's own list that still run
/// (session_details/own_scripts.rs).
fn own_scripts(
    session: &Value,
    path: &mut super::delivery::ThreadTranscriptPath,
) -> HashSet<OwnScript> {
    super::delivery::resolve_thread_transcript_local(session, path);
    let (Ok(zmx_name), Some(transcript)) =
        (crate::zmx::provider_zmx_session_name(session), path.file())
    else {
        return HashSet::new();
    };
    crate::session_details::running_own_scripts(&zmx_name, transcript)
}

/// Whether a coordinator's thread has no work left: it is marked done, or every work item it was
/// attached to is finished. A session that is no thread, or a thread without items, has not.
pub fn thread_work_is_closed(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> bool {
    let Ok(Some(thread)) = super::records::read_thread(db, project_id, session_id) else {
        return false;
    };
    if thread.is_resolved() {
        return true;
    }
    let items = super::work::list_work_items(db, &thread.coordinator_key()).unwrap_or_default();
    let mut attached = items
        .iter()
        .filter(|item| item.dropped_at.is_none() && item.has_thread(project_id, session_id))
        .peekable();
    attached.peek().is_some()
        && attached.all(|item| item.finished_at.is_some() || item.status == "finished")
}

/// The handover markers a thread's final report opens its sections with (✅ 🚀 📣 🛫 🔄 ⏸️ 📦
/// 🧪 ⚠️ 🛑 💡 ❓): a message with any of them is a report, not a turn that stopped mid-task.
const HANDOVER_MARKERS: [char; 12] = [
    '\u{2705}',
    '\u{1f680}',
    '\u{1f4e3}',
    '\u{1f6eb}',
    '\u{1f504}',
    '\u{23f8}',
    '\u{1f4e6}',
    '\u{1f9ea}',
    '\u{26a0}',
    '\u{1f6d1}',
    '\u{1f4a1}',
    '\u{2753}',
];

/// Whether a last message stops mid-task: it carries no handover marker and its last sentence
/// says what the agent does next ("Now opening the fold.", "Let me check the log:", "Next I'll
/// run the tests.").
pub fn says_it_carries_on(message: &str) -> bool {
    if message.contains(HANDOVER_MARKERS) {
        return false;
    }
    let Some(line) = message
        .lines()
        .map(str::trim)
        .rev()
        .find(|line| !line.is_empty())
    else {
        return false;
    };
    // Its last sentence: a line of several ends at its last full stop before the end.
    let body = line
        .trim_end_matches(['.', '!', ':', '\u{2026}'])
        .trim_end();
    let sentence = body
        .rfind(". ")
        .map(|at| &body[at + 2..])
        .unwrap_or(body)
        .trim()
        .trim_start_matches(['-', '*'])
        .trim()
        .to_lowercase();
    if sentence.starts_with("let me know") || sentence.contains('?') {
        return false;
    }
    // A colon at the very end announces the command or read that never came.
    if line.ends_with(':') {
        return true;
    }
    const STARTS: [&str; 14] = [
        "now ",
        "next ",
        "next,",
        "then ",
        "let me ",
        "let's ",
        "i'll ",
        "i will ",
        "i'm going to ",
        "i am going to ",
        "going to ",
        "continuing",
        "moving on",
        "on to ",
    ];
    STARTS.iter().any(|start| sentence.starts_with(start))
}

/// The sections of a handover report that say work goes on after the turn: 🔄 In progress and
/// 🛫 Kicked off.
const ONGOING_MARKERS: [char; 2] = ['\u{1f504}', '\u{1f6eb}'];

/// The text of a handover report's ongoing sections (`ONGOING_MARKERS`): from a line that opens
/// with one of them to the next line that opens with any handover marker.
fn ongoing_sections(message: &str) -> String {
    let mut ongoing = false;
    let mut text = String::new();
    for line in message.lines() {
        let opening = line
            .trim_start()
            .trim_start_matches(['#', '>', ' '])
            .chars()
            .next();
        if let Some(marker) = opening.filter(|ch| HANDOVER_MARKERS.contains(ch)) {
            ongoing = ONGOING_MARKERS.contains(&marker);
        }
        if ongoing {
            text.push_str(line);
            text.push('\n');
        }
    }
    text
}

/// Whether the end of a last message says the thread waits on a background job.
///
/// CDXC:Coordinators 2026-11-08 WHY:
/// Coordinator: "Ghostex's parked-thread watcher just reported THIS thread as 'still idle 70
/// minutes … waits on a background job' and showed the user a red dot + notification, but you had
/// finished … (your last turn mentioned a background job that had long finished). A thread that's
/// done/closed (or whose last turn is a finished report) must never be marked not moving or
/// notify." The thread (G5yb5) had ended its turn at 12:08 UTC with a finished report about
/// making restarts check for background jobs; its last 600 characters held "background job" and
/// "still running" in its ⚠️ Read this and 🧪 Untested sections, which describe work, not a job it
/// waits on. A message carrying handover markers is a report, so only its 🔄 In progress and
/// 🛫 Kicked off sections can say it waits on a job (as `says_it_carries_on` already treats a
/// report as finished); an unmarked message is read as before. A done or closed thread is not
/// watched at all (`supervise` in server/coordinator_runtime/supervise.rs).
///
/// CDXC:Coordinators 2026-12-24 WHY:
/// A finished thread (G6w60) was reminded three times of jobs that had ended long before: its words "A Flow test copy …, from another thread, is still running there" and then its own answer "Both background jobs had already finished" held the same phrases. Words about a job that ended, or about someone else's, wait on nothing.
pub fn says_it_waits(message: &str) -> bool {
    if message.contains(HANDOVER_MARKERS) {
        let ongoing = ongoing_sections(message);
        return !ongoing.trim().is_empty() && says_it_waits_unmarked(&ongoing);
    }
    says_it_waits_unmarked(message)
}

fn says_it_waits_unmarked(message: &str) -> bool {
    const PHRASES: [&str; 16] = [
        "in the background",
        "background job",
        "background task",
        "background shell",
        "background build",
        "background run",
        "still running",
        "still runs",
        "watcher",
        "when it lands",
        "when it finishes",
        "once it finishes",
        "when it completes",
        "once it completes",
        "pick up the result",
        "check back",
    ];
    let chars: Vec<char> = message.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(LAST_WORDS_CHARS)..]
        .iter()
        .collect::<String>()
        .to_lowercase();
    // "I didn't start anything in the background" waits on nothing: a phrase counts only when the
    // words of its sentence before it hold no negation.
    PHRASES.iter().any(|phrase| {
        tail.match_indices(phrase).any(|(at, _)| {
            let before = &tail[..at];
            let sentence = before
                .rfind(['.', '!', '?', '\n'])
                .map_or(before, |end| &before[end + 1..]);
            let whole = part_around(&tail, at, &['.', '!', '?', '\n']);
            let clause = part_around(&tail, at, &['.', '!', '?', '\n', ',', ';', ':']);
            if is_someone_elses_job(whole) || (names_a_job(phrase) && says_the_job_ended(clause)) {
                return false;
            }
            let words: Vec<&str> = sentence
                .split(|c: char| !c.is_alphanumeric() && c != '\'')
                .filter(|word| !word.is_empty())
                .collect();
            !words.iter().any(|word| {
                matches!(*word, "not" | "no" | "never" | "nothing" | "without")
                    || word.ends_with("n't")
            })
        })
    })
}

/// The stretch of `text` between two of `ends` that holds the byte `at`.
fn part_around<'a>(text: &'a str, at: usize, ends: &[char]) -> &'a str {
    let from = text[..at].rfind(ends).map_or(0, |end| end + 1);
    let to = text[at..].find(ends).map_or(text.len(), |end| at + end);
    &text[from..to]
}

/// A phrase that only names a job, so the rest of its clause says how the job is doing.
fn names_a_job(phrase: &str) -> bool {
    phrase.starts_with("background ") || matches!(phrase, "in the background" | "watcher")
}

fn is_someone_elses_job(sentence: &str) -> bool {
    [
        "another thread",
        "another agent",
        "another session",
        "someone else",
    ]
    .iter()
    .any(|owner| sentence.contains(owner))
}

/// "Both background jobs had already finished", not "once the background job has finished" and not
/// "the first background job finished, the second is still running".
fn says_the_job_ended(sentence: &str) -> bool {
    let mut ended = false;
    for word in sentence.split(|c: char| !c.is_alphanumeric() && c != '\'') {
        match word {
            "when" | "once" | "until" | "till" | "after" | "if" | "unless" | "still" | "not"
            | "never" | "waiting" | "wait" => return false,
            _ if word.ends_with("n't") => return false,
            "finished" | "ended" | "completed" | "exited" => ended = true,
            _ => {}
        }
    }
    ended
}

/// BLOCKING. Task notifications (and other harness rows) a Claude thread queued after its last
/// turn and never took: `queue-operation` `enqueue` rows that no user or assistant row follows.
/// Other agents keep no such queue in their transcript, so they read as none.
fn queued_harness_rows(session: &Value, path: &mut super::delivery::ThreadTranscriptPath) -> usize {
    let Some(agent) = super::delivery::resolve_thread_transcript_local(session, path) else {
        return 0;
    };
    if agent != crate::session_chat::SessionChatTranscriptAgent::Claude {
        return 0;
    }
    let Some(path) = path.file() else {
        return 0;
    };
    type QueuedRowsCache = crate::lru_map::LruMap<
        std::path::PathBuf,
        (crate::session_chat::TranscriptFileVersion, usize),
    >;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<QueuedRowsCache>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(crate::lru_map::LruMap::new(512)));
    let Ok(version) = crate::session_chat::read_transcript_file_version(path) else {
        return 0;
    };
    if let Ok(mut cache) = cache.lock() {
        if let Some((cached_version, pending)) = cache.get(path) {
            if *cached_version == version {
                return *pending;
            }
        }
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return 0;
    };
    let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    let start = length.saturating_sub(RAW_TAIL_BYTES);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return 0;
    }
    let mut bytes = Vec::with_capacity((length - start) as usize);
    if file.take(length - start).read_to_end(&mut bytes).is_err() {
        return 0;
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    // A read that starts mid-file starts mid-line.
    if start > 0 {
        lines.next();
    }
    let mut pending = 0;
    for line in lines {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match row.get("type").and_then(Value::as_str) {
            Some("user" | "assistant") => pending = 0,
            Some("queue-operation")
                if row.get("operation").and_then(Value::as_str) == Some("enqueue")
                    && row
                        .get("content")
                        .and_then(Value::as_str)
                        .is_some_and(|content| content.contains("<task-notification>")) =>
            {
                pending += 1;
            }
            _ => {}
        }
    }
    if crate::session_chat::read_transcript_file_version(path)
        .ok()
        .as_ref()
        == Some(&version)
        && length == version.size
    {
        if let Ok(mut cache) = cache.lock() {
            cache.insert(path.to_path_buf(), (version, pending));
        }
    }
    pending
}

#[cfg(test)]
mod offline_tests {
    use super::*;

    const MIN: i64 = 60_000;

    #[test]
    fn an_outage_restarts_the_idle_clock() {
        let mut watch = IdleWatch::new(0);
        watch.reason = Some(IdleWaitReason::SaidWaiting);
        watch.mark_reported(1);
        // Offline from minute 5 to minute 60: never stalled meanwhile.
        for minute in 5..=60 {
            watch.hold(minute * MIN);
            assert!(!watch.view(minute * MIN).expect("watched").stalled);
        }
        // The round already reported belongs to the stretch before.
        assert_eq!(watch.reported_rounds, 0);
        assert_eq!(watch.round(69 * MIN), 0);
        assert_eq!(watch.round(70 * MIN), 1);
        assert_eq!(watch.view(70 * MIN).expect("watched").quiet_since, 60 * MIN);
        // Its identity stays the turn's end, so the supervisor keeps this watch.
        assert_eq!(watch.since(), 0);
    }
}

#[cfg(test)]
mod waited_job_tests {
    use super::*;

    fn look(reason: IdleWaitReason, scripts: &[i64]) -> IdleLook {
        IdleLook {
            reason: Some(reason),
            scripts: Some(
                scripts
                    .iter()
                    .map(|pid| OwnScript::Process(*pid, "start".to_string()))
                    .collect(),
            ),
        }
    }
    use IdleWaitReason::{JobRunning, Queued, SaidCarryingOn, SaidWaiting, TurnCutOff};

    #[test]
    fn a_thread_is_reminded_once_a_script_it_waits_on_ends() {
        // G0sr9's two scripts: the watcher (1) and the one waiting for Mac16 (2).
        let mut jobs = WaitedJobs::default();
        for _ in 0..200 {
            assert_eq!(
                jobs.settle(look(JobRunning, &[1, 2]), false),
                Some(JobRunning)
            );
        }
        assert_eq!(
            jobs.settle(look(JobRunning, &[1]), false),
            Some(SaidWaiting)
        );
        assert_eq!(
            jobs.settle(look(JobRunning, &[1]), false),
            Some(SaidWaiting)
        );
        // Its answer starts a new stretch with the watcher alone.
        let mut jobs = WaitedJobs::default();
        assert_eq!(jobs.settle(look(JobRunning, &[1]), true), Some(JobRunning));
        assert_eq!(jobs.settle(look(JobRunning, &[1]), true), Some(JobRunning));
        assert_eq!(jobs.settle(look(SaidWaiting, &[]), true), Some(SaidWaiting));
    }

    #[test]
    fn a_script_seen_once_is_no_job_that_ended() {
        let mut jobs = WaitedJobs::default();
        assert_eq!(
            jobs.settle(look(JobRunning, &[1, 7]), false),
            Some(JobRunning)
        );
        assert_eq!(jobs.settle(look(JobRunning, &[1]), false), Some(JobRunning));
    }

    #[test]
    fn an_answered_reminder_is_not_repeated_but_a_stuck_thread_is_still_found() {
        let settle = |reason, answered| WaitedJobs::default().settle(look(reason, &[]), answered);
        assert_eq!(settle(SaidWaiting, false), Some(SaidWaiting));
        assert_eq!(settle(SaidWaiting, true), Some(JobRunning));
        for reason in [Queued(1), TurnCutOff, SaidCarryingOn] {
            assert_eq!(settle(reason, true), Some(reason));
        }
    }

    #[test]
    fn the_rounds_count_from_the_end_of_the_job() {
        const MIN: i64 = 60_000;
        let mut watch = IdleWatch::new(0);
        watch.reason = Some(JobRunning);
        watch.hold(180 * MIN);
        watch.reason = Some(SaidWaiting);
        assert_eq!(watch.round(189 * MIN), 0);
        assert_eq!(watch.round(190 * MIN), 1);
    }
}

#[cfg(test)]
mod native_job_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn words_about_a_job_that_ended_or_is_not_its_own_wait_on_nothing() {
        // G6w60's last words before each of its three reminders, 2026-12-24.
        for words in [
            "It is done with the screen, and its message reached this computer directly, which was also a test.\n\nA Flow test copy called \"spaces\", from another thread, is still running there on its own hidden display. It isn't mine, so I'm leaving it alone.\n\nNothing is needed from you, and W920 stays closed.",
            "Both background jobs had already finished. They were only waiting for the last Freefall builds, and those all passed (server, desktop and web) before I merged.\n\nNothing of mine is still running, there are no open questions for you, and all my changes are committed.",
            "There's nothing to carry on with. I checked this a moment ago: both background jobs ended normally, their builds passed, and nothing of mine is still running.",
        ] {
            assert!(!says_it_waits(words), "{words}");
        }
        for words in [
            "The Linux check and both watchers are still running in the background; I'll pick up the result when it lands.",
            "The first background job finished, the second is still running.",
            "The background job hasn't finished yet.",
            "I'll carry on once the background build has finished.",
            "The background job hasn't started: it waits for a build slot, and I pick up the result when it lands.",
        ] {
            assert!(says_it_waits(words), "{words}");
        }
    }

    /// G0510, 2026-12-24: a Native chat whose job waited in the build queue was told it "looks
    /// finished".
    #[test]
    fn a_native_chats_running_job_is_not_called_finished() {
        let folder = tempfile::tempdir().expect("folder");
        let transcript = folder.path().join("thread.jsonl");
        let at = |second: u32| format!("2026-12-24T07:19:{second:02}.000Z");
        let words = "The build waits for a slot in the background; I'll read it when it finishes.";
        let mut rows = vec![
            json!({"type": "user", "uuid": "u1", "timestamp": at(0), "message": {"role": "user", "content": "Build it"}}),
            json!({"type": "assistant", "uuid": "a1", "timestamp": at(1), "message": {"id": "m1", "role": "assistant", "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "build-slot cargo test", "description": "Build", "run_in_background": true}}]}}),
            json!({"type": "user", "uuid": "r1", "timestamp": at(2), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "Command running in background with ID: bgtiqtqyz."}]}, "toolUseResult": {"backgroundTaskId": "bgtiqtqyz"}}),
            json!({"type": "assistant", "uuid": "a2", "timestamp": at(3), "message": {"id": "m2", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": words}]}}),
        ];
        let write = |rows: &[Value]| {
            let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
            std::fs::write(&transcript, text).expect("transcript");
        };
        write(&rows);
        let session = json!({
            "projectId": "p-native-job", "sessionId": "s-native-job", "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": {
                "agentName": "claude", "nonCliMode": true, "agentSessionPath": transcript,
                "agentActivity": {"activity": "idle"},
            },
        });
        let reason = |session: &Value| {
            session_idle_reason(session, Some(words), false, &mut Default::default())
        };
        assert_eq!(reason(&session), Some(IdleWaitReason::JobRunning));
        // It ended and its result was taken: waiting for it now is worth a reminder, as before.
        rows.push(json!({"type": "user", "uuid": "n1", "timestamp": at(10), "origin": {"kind": "task-notification"}, "message": {"role": "user", "content": "<task-notification>\n<task-id>bgtiqtqyz</task-id>\n<status>completed</status>\n</task-notification>"}}));
        rows.push(json!({"type": "assistant", "uuid": "a3", "timestamp": at(12), "message": {"id": "m3", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": words}]}}));
        write(&rows);
        assert_eq!(reason(&session), Some(IdleWaitReason::SaidWaiting));
    }
}
