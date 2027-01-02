//! A working agent session that has gone quiet: no new transcript row (its own, or one of its
//! subagents', see subagent_output.rs) and no change on its screen
//! for a long stretch. One `StallWatch` per working session keeps its output clock. The coordinator
//! supervisor (server/coordinator_runtime/) owns its threads' watches: at 8 minutes it nudges the
//! thread and reports to its coordinator, it reports again every 8 minutes until the thread moves,
//! and 8 minutes after the nudge the thread counts as stuck. The sidebar-wide watch
//! (server/session_stall_runtime.rs) owns every other agent session, which counts as stuck at 8
//! minutes. A stuck session draws the red dot (presentation `stuckSince`), gets one notification,
//! and plays the not-moving sound; all of it clears as soon as it shows output again.
//!
//! CDXC:Coordinators 2026-11-05 WHY:
//! Issue #427 (DaveW001): a thread's command hung while it wrote test files, its transcript got no new row for about 90 minutes, and its coordinator heard nothing, because reports only arrive when a turn ends; `coordinator status` said "working" with no time to judge by.
//! The transcript alone cannot tell a hang from a long build: Claude Code writes no row while a command runs, and its screen shows only "(8s · 9 lines)" under the call (seen live 2026-11-05). So a change on the screen counts as output too, fingerprinted without what ticks on its own (spinner glyphs, the turn timer, token counts, percentages, costs, clocks); a line count, a test's dots or a new compile line still change it. A screen that changes only through noise this filter does not know reads as busy, so that session goes unreported, as before.
//! CDXC:Coordinators 2026-11-05 DECISION:
//! User, reviewing the first version (one report at 15 minutes): 8 minutes without output; at 8 minutes Ghostex nudges the thread itself ("Still working? Say what you're waiting on, or carry on.") and tells the coordinator in the same report, which does the healing (Ghostex never interrupts or reloads); the coordinator hears again every 8 minutes until the thread moves; a thread still not moving 8 minutes after the nudge gets the red dot on its sidebar and board rows, a notification and a sound of its own; and "put red dot on threads that aren't moving in general", so every other agent session gets the dot, notification and sound at 8 minutes, with no nudge or report since nobody heals it. The minutes stay a constant: no setting covers similar supervisor timings.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use super::records::SessionKey;
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use crate::session_chat_tail::SessionChatTailPage;

/// One round of quiet: a thread is nudged and reported after one, reported again after each
/// further one, and stuck after two; any other session is stuck after one.
pub const QUIET_ROUND_MS: i64 = 8 * 60_000;
/// Rounds of quiet before a coordinator's thread counts as stuck (8 minutes after its nudge).
pub const THREAD_STUCK_ROUNDS: u32 = 2;
/// Rounds of quiet before any other agent session counts as stuck.
pub const SESSION_STUCK_ROUNDS: u32 = 1;
/// One round of quiet as it runs: `QUIET_ROUND_MS`, shortened only on a debug test server.
pub fn quiet_round_ms() -> i64 {
    test_scaled(QUIET_ROUND_MS)
}

/// A timing divided by `GXSERVER_TEST_STALL_SCALE` (say 8 for one-minute rounds) in a debug build,
/// so `cargo xtask test-server` can show a whole stall in minutes. Release builds ignore it, and the
/// user's own gxserver never sees it.
pub fn test_scaled(ms: i64) -> i64 {
    if !cfg!(debug_assertions) {
        return ms;
    }
    static SCALE: OnceLock<i64> = OnceLock::new();
    let scale = *SCALE.get_or_init(|| {
        std::env::var("GXSERVER_TEST_STALL_SCALE")
            .ok()
            .and_then(|value| value.trim().parse::<i64>().ok())
            .filter(|scale| *scale > 1)
            .unwrap_or(1)
    });
    (ms / scale).max(1_000)
}

/// Whole minutes in a timing, as reports and rows say them (at least 1).
pub fn minutes_of(ms: i64) -> i64 {
    (ms / 60_000).max(1)
}

/// The message Ghostex sends a thread at its first round of quiet.
pub fn nudge_message() -> String {
    format!(
        "Ghostex: no new output from you for {}. Still working? Say what you're waiting on, or carry on.",
        ghostex_gx_protocol::plural(minutes_of(quiet_round_ms()), "minute", "minutes")
    )
}
/// Whether a message's text is Ghostex's stall nudge (`nudge_message`), whatever its minutes.
pub fn is_stall_nudge_text(text: &str) -> bool {
    text.trim_start()
        .starts_with("Ghostex: no new output from you for ")
}

/// How often one session's transcript (and, once it is quiet, its screen) is looked at.
pub(super) const STALL_CHECK_EVERY_MS: i64 = 30_000;
/// The screen is only fingerprinted once the session has been quiet this long: one that writes
/// rows needs no capture.
pub(super) const SCREEN_SAMPLE_AFTER_MS: i64 = 60_000;
/// After a nudge, what Ghostex's own message does (typed into the input box, queued on screen, a
/// row in an agent that records a message it takes mid-turn) is not the thread moving.
pub(super) const NUDGE_GRACE_MS: i64 = 90_000;
/// Rows read to learn the newest row's time.
const QUIET_TAIL_ROWS: usize = 4;
/// Rows read back to find the last row worth naming in the report.
const LAST_ROW_TAIL_ROWS: usize = 30;
const LAST_ROW_MAX_CHARS: usize = 240;

/// One working session's output clock, kept while it works.
pub struct StallWatch {
    /// The agent run it watches: its conversation and transcript, and its last launch (launch,
    /// resume, wake or reload). A different one starts the clock again (`agent_run_of`).
    run: Option<String>,
    /// When this working stint started being watched: nothing before it is known.
    watched_since: i64,
    path: super::delivery::ThreadTranscriptPath,
    /// The newest transcript write seen (file time or newest row, whichever is later).
    transcript_seen: Option<i64>,
    screen: Option<u64>,
    /// The last output counted: a transcript write (the session's own or a subagent's) or a screen
    /// change outside a nudge's grace.
    last_output_at: Option<i64>,
    checked_at: Option<i64>,
    /// The quiet stretch last reported, by when it began, and how many rounds of it were.
    reported: Option<(i64, u32)>,
    nudged_at: Option<i64>,
    /// A watch whose clock was rebuilt from the transcript (`resumed`) says nothing is due before
    /// this: until then it has not compared the screen twice, and a screen that still moves (a
    /// build printing, a spinner) is output the transcript does not show.
    quiet_until_checked: Option<i64>,
}

/// A report a watch says is due: the quiet stretch's start, which round of it this is (1 at the
/// first 8 minutes), and the transcript write it was judged against.
#[derive(Clone, Copy, Debug)]
pub struct StallDue {
    pub quiet_since: i64,
    pub round: u32,
    pub transcript_seen: Option<i64>,
}

impl StallWatch {
    pub fn new(now: i64) -> Self {
        Self {
            run: None,
            watched_since: now,
            path: Default::default(),
            transcript_seen: None,
            screen: None,
            last_output_at: None,
            checked_at: None,
            reported: None,
            nudged_at: None,
            quiet_until_checked: None,
        }
    }

    /*
    CDXC:Coordinators 2026-11-11 FIX:
    GitHub #554 ("Stall and idle clocks reset when gxserver restarts"): a watch lives only in memory, so after a restart a thread that had shown no output for an hour started a fresh 8-minute wait from the restart. A watch made for a session already working now starts its quiet clock at the transcript's last write (never before the agent's last launch or the moment the session turned working), the same evidence the watch would have counted itself, and holds any report until it has looked at the screen twice, so a screen that kept moving through the restart still counts. The idle clock needs no fix: it starts at the thread's last report, which is stored (`idle_wait_report`).
    */
    /// BLOCKING (file stats, a short transcript tail read and the subagent look of
    /// subagent_output.rs). A watch for a session first seen now, already working: its quiet clock
    /// starts at the transcript's last write (or its subagents' newest, when later) when there is
    /// one, so a gxserver restart does not restart a stretch of quiet.
    pub fn resumed(session: &Value, now: i64) -> Self {
        let mut watch = Self::new(now);
        let (transcript_at, _) = transcript_activity(session, &mut watch.path);
        let Some(written) = transcript_at.filter(|written| *written < now) else {
            return watch;
        };
        // A lead that waited on its subagents through the restart: their newest write is its
        // output too (subagent_output.rs), read beside the transcript resolved above.
        let output_at =
            super::subagent_output::newest_subagent_write(session, watch.path.file(), written)
                .unwrap_or(written);
        // Never before the session turned working (its stored activity's last change): a turn
        // that just began, its prompt not in the transcript yet, is no old stretch of quiet.
        let working_since = session
            .pointer("/runtimeSettings/agentActivity/lastChangedAt")
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
            .unwrap_or(now);
        let start = output_at
            .max(agent_launched_at(session).unwrap_or(0))
            .max(working_since)
            .min(now);
        if start < now {
            watch.run = Some(agent_run_of(session));
            watch.watched_since = start;
            watch.transcript_seen = Some(written);
            watch.quiet_until_checked = Some(now + 2 * test_scaled(STALL_CHECK_EVERY_MS));
        }
        watch
    }

    /// BLOCKING (a file stat, a short transcript tail read and, once quiet, one screen capture),
    /// at most every `STALL_CHECK_EVERY_MS`. Returns the report due now, if any.
    pub fn observe(&mut self, session: &Value, now: i64) -> Option<StallDue> {
        // CDXC:Coordinators 2026-11-06 WHY: four threads the coordinator reloaded at 06:02 and that
        // were visibly working again were reported at 06:09 as "no new output for 8 minutes (quiet
        // since 02:01:04Z)". The watch outlived the reload: it kept the transcript file it had
        // resolved before (a reload that resumes on another account writes another file), so it
        // read a file that no longer moved, and its quiet clock still started before the reload.
        // A reload, restart or wake, or a new conversation or transcript, is a new agent run: the
        // watch starts over and resolves the transcript again.
        let run = agent_run_of(session);
        if self.run.as_ref().is_some_and(|known| *known != run) {
            *self = Self::new(now);
        }
        self.run = Some(run);
        if crate::network_status::session_offline(session)
            || super::task_wait::active(session)
            || crate::owner_asks::waits_for_user(session)
        {
            self.hold(now);
            return None;
        }
        if self
            .checked_at
            .is_none_or(|checked| now - checked >= test_scaled(STALL_CHECK_EVERY_MS))
        {
            self.checked_at = Some(now);
            self.look(session, now);
        }
        if self.quiet_until_checked.is_some_and(|until| now < until) {
            return None;
        }
        let quiet_since = self.quiet_since();
        let round = self.round(now);
        let reported = match self.reported {
            Some((since, rounds)) if since == quiet_since => rounds,
            _ => 0,
        };
        (round > reported).then_some(StallDue {
            quiet_since,
            round,
            transcript_seen: self.transcript_seen,
        })
    }

    /// The computer (or the agent's API) is offline: no output can come, so this is not quiet.
    /// The clock starts again from the last held moment, the screen is compared afresh, and a nudge
    /// or report of the stretch before belongs to it. See CDXC:OfflineHold in network_status.
    pub fn hold(&mut self, now: i64) {
        self.watched_since = self.watched_since.max(now);
        self.screen = None;
        self.checked_at = None;
        self.nudged_at = None;
    }

    fn look(&mut self, session: &Value, now: i64) {
        let in_grace = self
            .nudged_at
            .is_some_and(|nudged| now - nudged < test_scaled(NUDGE_GRACE_MS));
        let (transcript_at, own_row_at) = transcript_activity(session, &mut self.path);
        if transcript_at > self.transcript_seen {
            self.transcript_seen = transcript_at;
            // The screen is compared afresh once the rows stop.
            self.screen = None;
            if !in_grace {
                self.count_output(transcript_at);
            } else if own_row_at.is_some_and(|at| self.nudged_at.is_some_and(|nudged| at > nudged))
            {
                // Its own answer to the nudge is output; the nudge's row is not.
                self.count_output(own_row_at);
            }
        }
        if now - self.quiet_since() < test_scaled(SCREEN_SAMPLE_AFTER_MS) {
            return;
        }
        // A lead waiting on its subagents writes nothing itself; their transcript writes are its
        // output (subagent_output.rs), read beside the transcript this look resolved.
        let quiet_since = self.quiet_since();
        if let Some(written) =
            super::subagent_output::newest_subagent_write(session, self.path.file(), quiet_since)
        {
            self.count_output(Some(written));
        }
        // Non-CLI (ACP / SDK) sessions have a static host log in their zmx PTY; read the host's
        // live protocol event clock (`lastEventAtMs`) instead of fingerprinting PTY text.
        if crate::acp::session_is_acp(session) {
            if let (Some(project_id), Some(session_id)) = (
                session.get("projectId").and_then(Value::as_str),
                session.get("sessionId").and_then(Value::as_str),
            ) {
                if let Some(last_event_ms) =
                    crate::acp::channel::channel_state(project_id, session_id)
                        .and_then(|st| st.get("lastEventAtMs").and_then(Value::as_i64))
                        .filter(|at| *at > 0)
                {
                    if !in_grace {
                        self.count_output(Some(last_event_ms));
                    }
                }
            }
            return;
        }
        let Some(fingerprint) = screen_fingerprint_of(session) else {
            return;
        };
        if !in_grace && self.screen.is_some_and(|previous| previous != fingerprint) {
            self.count_output(Some(now));
        }
        self.screen = Some(fingerprint);
    }

    fn count_output(&mut self, at: Option<i64>) {
        if at > self.last_output_at {
            self.last_output_at = at;
            // A nudge belongs to the quiet stretch it was sent in.
            self.nudged_at = None;
        }
    }

    /// Whole rounds of quiet so far.
    fn round(&self, now: i64) -> u32 {
        ((now - self.quiet_since()).max(0) / quiet_round_ms()) as u32
    }

    /// Since when the session has shown no output, as far as this watch knows.
    pub fn quiet_since(&self) -> i64 {
        self.watched_since.max(self.last_output_at.unwrap_or(0))
    }

    pub fn mark_reported(&mut self, quiet_since: i64, round: u32) {
        self.reported = Some((quiet_since, round));
    }

    pub fn note_nudged(&mut self, now: i64) {
        self.nudged_at = Some(now);
    }

    /// What the panel, the board, `coordinator status` and the sidebar show; `stuck_rounds` is
    /// `THREAD_STUCK_ROUNDS` or `SESSION_STUCK_ROUNDS`.
    pub fn view(&self, now: i64, stuck_rounds: u32) -> SessionQuiet {
        let round = self.round(now);
        SessionQuiet {
            last_output_at: self.last_output_at,
            quiet_since: self.quiet_since(),
            stalled: round >= 1,
            stuck: round >= stuck_rounds,
        }
    }
}

/// A working session's output clock as every surface reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionQuiet {
    pub last_output_at: Option<i64>,
    pub quiet_since: i64,
    /// Quiet for at least one round.
    pub stalled: bool,
    /// Quiet long enough for the red dot, the notification and the sound.
    pub stuck: bool,
}

/// Who keeps a session's watch: the coordinator supervisor for its threads, the sidebar-wide
/// watch for every other agent session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuietOwner {
    Threads,
    Sessions,
    /// Sessions whose terminal ended under their agent and that Ghostex could not restart
    /// (session_self_heal.rs): stuck from the moment it gave up.
    Heal,
}

type QuietMaps = HashMap<QuietOwner, HashMap<SessionKey, SessionQuiet>>;

fn quiet_maps() -> &'static Mutex<QuietMaps> {
    static QUIET: OnceLock<Mutex<QuietMaps>> = OnceLock::new();
    QUIET.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What changed in the stuck set when an owner published: the sessions that became stuck, and
/// those that stopped being stuck (moved, finished, or left the watch).
#[derive(Default)]
pub struct StuckChanges {
    pub became_stuck: Vec<SessionKey>,
    pub cleared: Vec<SessionKey>,
}

static STUCK_SESSIONS_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic generation bumped only when the stuck-session set or any stuck timestamp
/// (`session_stuck_since`) changes.
pub fn stuck_sessions_generation() -> u64 {
    STUCK_SESSIONS_GEN.load(Ordering::Acquire)
}

/// Replaces an owner's output clocks with its latest reading.
pub fn replace_session_quiet(
    owner: QuietOwner,
    quiet: HashMap<SessionKey, SessionQuiet>,
) -> StuckChanges {
    let Ok(mut maps) = quiet_maps().lock() else {
        return StuckChanges::default();
    };
    let stuck_entries = |map: &HashMap<SessionKey, SessionQuiet>| {
        map.iter()
            .filter(|(_, quiet)| quiet.stuck)
            .map(|(key, quiet)| (key.clone(), quiet.quiet_since))
            .collect::<HashMap<_, _>>()
    };
    let before_entries = maps.get(&owner).map(stuck_entries).unwrap_or_default();
    let after_entries = stuck_entries(&quiet);
    let stuck_changed = before_entries != after_entries;
    let before: HashSet<SessionKey> = before_entries.into_keys().collect();
    let after: HashSet<SessionKey> = after_entries.into_keys().collect();
    maps.insert(owner, quiet);
    if stuck_changed {
        STUCK_SESSIONS_GEN.fetch_add(1, Ordering::Release);
    }
    StuckChanges {
        became_stuck: after.difference(&before).cloned().collect(),
        cleared: before.difference(&after).cloned().collect(),
    }
}

#[cfg(test)]
pub(crate) fn set_session_quiet_for_test(
    owner: QuietOwner,
    key: SessionKey,
    quiet: Option<SessionQuiet>,
) {
    let Ok(mut maps) = quiet_maps().lock() else {
        return;
    };
    let map = maps.entry(owner).or_default();
    match quiet {
        Some(value) => {
            map.insert(key, value);
        }
        None => {
            map.remove(&key);
        }
    }
    STUCK_SESSIONS_GEN.fetch_add(1, Ordering::Release);
}

/// The latest output clock of a working session, whoever keeps it.
pub fn session_quiet(project_id: &str, session_id: &str) -> Option<SessionQuiet> {
    let key = (project_id.to_string(), session_id.to_string());
    let maps = quiet_maps().lock().ok()?;
    [QuietOwner::Heal, QuietOwner::Threads, QuietOwner::Sessions]
        .iter()
        .find_map(|owner| maps.get(owner)?.get(&key).copied())
}

/// True while the coordinator supervisor keeps this session's watch (a working thread), so the
/// sidebar-wide watch leaves it alone.
pub fn watched_as_thread(project_id: &str, session_id: &str) -> bool {
    let key = (project_id.to_string(), session_id.to_string());
    quiet_maps()
        .lock()
        .ok()
        .and_then(|maps| {
            maps.get(&QuietOwner::Threads)
                .map(|map| map.contains_key(&key))
        })
        .unwrap_or(false)
}

/// Since when a coordinator's thread is stuck by its supervisor's watch. A session Ghostex's restarts
/// gave up on (`QuietOwner::Heal`) is not one: that has told the user itself.
pub(super) fn thread_stuck_since(project_id: &str, session_id: &str) -> Option<i64> {
    let key = (project_id.to_string(), session_id.to_string());
    let maps = quiet_maps().lock().ok()?;
    let quiet_of = |owner| {
        maps.get(&owner)
            .and_then(|map| map.get(&key))
            .filter(|quiet| quiet.stuck)
    };
    if quiet_of(QuietOwner::Heal).is_some() {
        return None;
    }
    quiet_of(QuietOwner::Threads).map(|quiet| quiet.quiet_since)
}

pub(super) fn any_session_stuck() -> bool {
    quiet_maps().lock().is_ok_and(|maps| {
        maps.values()
            .flat_map(HashMap::values)
            .any(|quiet| quiet.stuck)
    })
}

/// Since when a stuck session has shown no output; `None` while it is not stuck.
pub fn session_stuck_since(project_id: &str, session_id: &str) -> Option<i64> {
    session_quiet(project_id, session_id)
        .filter(|quiet| quiet.stuck)
        .map(|quiet| quiet.quiet_since)
}

/// Whole minutes of quiet, as reports and rows say them.
pub fn quiet_minutes(quiet_since: i64, now: i64) -> i64 {
    ((now - quiet_since).max(0)) / 60_000
}

/// The words a panel or board row shows for a quiet thread.
pub fn quiet_detail(quiet: &SessionQuiet, now: i64) -> String {
    let rounds = (now - quiet.quiet_since).max(0) / quiet_round_ms();
    let minutes = minutes_of(rounds.max(1) * quiet_round_ms());
    let duration = ghostex_gx_protocol::plural(minutes, "minute", "minutes");
    if quiet.stuck {
        format!("Not moving: no new output for over {duration}")
    } else {
        format!("No new output for over {duration}")
    }
}

pub fn iso_from_ms(ms: i64) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// What names one agent run of a session: its conversation id and transcript path, and its last
/// launch, resume, wake or reload (`suppressedUntil`, which each of them stamps, see
/// server/src/session_status/model.rs).
fn agent_run_of(session: &Value) -> String {
    let runtime = |pointer: &str| {
        session
            .pointer(&format!("/runtimeSettings/{pointer}"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    format!(
        "{}|{}|{}",
        runtime("agentSessionId"),
        runtime("agentSessionPath"),
        runtime("agentActivity/suppressedUntil")
    )
}

/// When the session's agent was last launched, resumed, woken or reloaded (ms).
fn agent_launched_at(session: &Value) -> Option<i64> {
    let until = session
        .pointer("/runtimeSettings/agentActivity/suppressedUntil")
        .and_then(Value::as_str)?;
    let until = chrono::DateTime::parse_from_rfc3339(until).ok()?;
    Some(until.timestamp_millis() - crate::session_status::INITIAL_ACTIVITY_SUPPRESSION_MS)
}

/// BLOCKING. The newest transcript write: the file's modification time or its newest row's time,
/// whichever is later (a derived transcript such as OpenCode's is refreshed by the tail read).
fn transcript_activity_at(
    session: &Value,
    path: &mut super::delivery::ThreadTranscriptPath,
) -> Option<i64> {
    transcript_activity(session, path).0
}

/// BLOCKING (disk-only). `transcript_activity_at`, and the newest row the agent wrote itself (not
/// Ghostex's nudge).
fn transcript_activity(
    session: &Value,
    path: &mut super::delivery::ThreadTranscriptPath,
) -> (Option<i64>, Option<i64>) {
    let Some(agent) = super::delivery::resolve_thread_transcript_local(session, path) else {
        return (None, None);
    };
    let Some(path) = path.file() else {
        return (None, None);
    };
    let page = crate::session_chat_tail::read_session_chat_tail_page_local(
        agent,
        path,
        QUIET_TAIL_ROWS,
        None,
    )
    .ok();
    let messages: &[SessionChatMessage] = match page.as_deref() {
        Some(SessionChatTailPage::Page { messages, .. }) => messages.as_slice(),
        _ => &[],
    };
    let newest_row = messages
        .iter()
        .filter_map(|message| message.timestamp)
        .max();
    let own_row = messages
        .iter()
        .filter(|message| !is_ghostex_nudge(message))
        .filter_map(|message| message.timestamp)
        .max();
    let modified = std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64);
    (modified.max(newest_row), own_row)
}

/// BLOCKING (one screenful from the terminal daemon). `None` when the screen cannot be read.
fn screen_fingerprint_of(session: &Value) -> Option<u64> {
    let zmx_name = crate::zmx::provider_zmx_session_name(session).ok()?;
    let capture = crate::zmx::read_zmx_session_grid_capture(&zmx_name).ok()?;
    (!capture.truncated).then(|| screen_fingerprint(&capture.text))
}

/// A screen's text without what changes on its own while nothing happens.
pub(super) fn screen_fingerprint(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for line in text.lines() {
        let words = line
            .split_whitespace()
            .map(|word| {
                word.chars()
                    .filter(|ch| !is_spinner_glyph(*ch))
                    .collect::<String>()
            })
            .filter(|word| !word.is_empty() && !is_ticking_number(word))
            .collect::<Vec<_>>();
        if !words.is_empty() {
            words.join(" ").hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// Spinner frames and the blinking marks agents draw beside a running step.
fn is_spinner_glyph(ch: char) -> bool {
    matches!(
        ch,
        '·' | '✢'
            | '✳'
            | '✶'
            | '✻'
            | '✽'
            | '*'
            | '⏺'
            | '•'
            | '◦'
            | '●'
            | '○'
            | '◐'
            | '◓'
            | '◑'
            | '◒'
            | '◴'
            | '◵'
            | '◶'
            | '◷'
            | '|'
            | '/'
            | '\\'
            | '-'
    ) || ('\u{2800}'..='\u{28ff}').contains(&ch)
}

/// A number that ticks by itself on a waiting screen: a duration ("3m", "39s", "1m05s"), a token
/// count ("13.0k"), a percentage, a cost or a clock. A bare count ("9" lines, a test's "41/300")
/// is progress and is kept.
fn is_ticking_number(word: &str) -> bool {
    let word =
        word.trim_matches(|ch: char| matches!(ch, '(' | ')' | '[' | ']' | ',' | ';' | '↓' | '↑'));
    if let Some(amount) = word.strip_prefix('$') {
        return amount.starts_with(|ch: char| ch.is_ascii_digit());
    }
    if !word.starts_with(|ch: char| ch.is_ascii_digit()) {
        return false;
    }
    let split = word
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '.' || ch == ':'))
        .unwrap_or(word.len());
    let (number, suffix) = word.split_at(split);
    if number.contains(':') {
        return suffix.is_empty();
    }
    match suffix {
        "" => number.contains('.'),
        "k" | "K" | "M" | "%" => true,
        _ => is_duration(word),
    }
}

/// "39s", "3m", "1h2m", "120ms", "5mins": numbers each followed by a time unit.
fn is_duration(word: &str) -> bool {
    let mut rest = word;
    while !rest.is_empty() {
        let number = rest
            .find(|ch: char| !(ch.is_ascii_digit() || ch == '.'))
            .unwrap_or(rest.len());
        if number == 0 {
            return false;
        }
        rest = &rest[number..];
        let unit = rest
            .find(|ch: char| !ch.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        if !matches!(
            &rest[..unit],
            "ms" | "s" | "m" | "h" | "d" | "sec" | "secs" | "min" | "mins"
        ) {
            return false;
        }
        rest = &rest[unit..];
    }
    true
}

/// BLOCKING (a transcript tail read and the subagent look of subagent_output.rs). Read again right
/// before a stall report goes out, from the session as it is now: `None` when the report no longer
/// holds and is dropped (the transcript moved since the report was worded, it has a row newer than
/// the quiet time the report names, one of its subagents wrote after that time, or the agent was
/// launched, resumed or reloaded since then), else the last row worth naming, when there is one.
/// Ghostex's own nudge is no sign of life.
pub fn stall_last_row(
    session: &Value,
    transcript_seen: Option<i64>,
    quiet_since: i64,
) -> Option<Option<String>> {
    if agent_launched_at(session).is_some_and(|launched| launched > quiet_since) {
        return None;
    }
    let mut path = super::delivery::ThreadTranscriptPath::default();
    if transcript_activity_at(session, &mut path) > transcript_seen {
        return None;
    }
    let messages = transcript_tail(session, &mut path);
    if moved_after(&messages, quiet_since)
        || super::subagent_output::newest_subagent_write(session, path.file(), quiet_since)
            .is_some()
    {
        return None;
    }
    Some(messages.iter().rev().find_map(describe_row))
}

/// BLOCKING (a transcript tail read and, for a stall report, the subagent look of
/// subagent_output.rs). Whether the thread did anything after `since` (ms): its agent was
/// launched, resumed or reloaded since, or its transcript has a row of its own (not Ghostex's
/// nudge) newer than it, or, for a stall report (`kind`), one of its subagents wrote after it, as
/// the watch counts it. A late "not moving" or "idle" report names a quiet time that no longer
/// holds then (stale_report.rs).
pub(super) fn moved_since(session: &Value, kind: super::QuietReportKind, since: i64) -> bool {
    if agent_launched_at(session).is_some_and(|launched| launched > since) {
        return true;
    }
    let mut path = super::delivery::ThreadTranscriptPath::default();
    moved_after(&transcript_tail(session, &mut path), since)
        || (kind == super::QuietReportKind::Stalled
            && super::subagent_output::newest_subagent_write(session, path.file(), since).is_some())
}

fn moved_after(messages: &[SessionChatMessage], since: i64) -> bool {
    messages
        .iter()
        .filter(|message| !is_ghostex_nudge(message))
        .filter_map(|message| message.timestamp)
        .any(|at| at > since)
}

/// BLOCKING (disk-only). The newest rows of the thread's transcript, empty when it cannot be read.
fn transcript_tail(
    session: &Value,
    path: &mut super::delivery::ThreadTranscriptPath,
) -> Vec<SessionChatMessage> {
    let agent = super::delivery::resolve_thread_transcript_local(session, path);
    agent
        .zip(path.file())
        .and_then(|(agent, path)| {
            crate::session_chat_tail::read_session_chat_tail_page_local(
                agent,
                path,
                LAST_ROW_TAIL_ROWS,
                None,
            )
            .ok()
        })
        .and_then(|page| match &*page {
            SessionChatTailPage::Page { messages, .. } => Some(messages.clone()),
            SessionChatTailPage::NotFound => None,
        })
        .unwrap_or_default()
}

/// A message Ghostex typed into the thread itself (a stall or idle nudge).
pub(super) fn is_ghostex_nudge(message: &SessionChatMessage) -> bool {
    message.role == SessionChatRole::User
        && message.blocks.iter().any(|block| {
            matches!(block, SessionChatBlock::Text { text } if text.trim_start().starts_with("Ghostex:"))
        })
}

/// One line naming a transcript row: the step it ran, what it said, or what a tool returned.
pub(super) fn describe_row(message: &SessionChatMessage) -> Option<String> {
    // A message to it (the brief, a follow-up, Ghostex's nudge) says nothing about where it is.
    if message.role == SessionChatRole::User {
        return None;
    }
    let line = message.blocks.iter().rev().find_map(|block| match block {
        SessionChatBlock::ToolCall { name, input, .. } => Some(match tool_call_subject(input) {
            Some(subject) => format!("It started {name}: {subject}"),
            None => format!("It started {name}"),
        }),
        SessionChatBlock::ToolResult {
            output, is_error, ..
        } => first_line(output).map(|line| {
            if *is_error == Some(true) {
                format!("A tool failed: {line}")
            } else {
                format!("A tool returned: {line}")
            }
        }),
        SessionChatBlock::Text { text } => first_line(text).map(|line| format!("It wrote: {line}")),
        SessionChatBlock::ImageRef { .. } | SessionChatBlock::SoundRef { .. } => None,
    })?;
    let mut line = line
        .chars()
        .take(LAST_ROW_MAX_CHARS + 1)
        .collect::<String>();
    if line.chars().count() > LAST_ROW_MAX_CHARS {
        line = line.chars().take(LAST_ROW_MAX_CHARS).collect::<String>() + "…";
    }
    Some(line)
}

/// What a tool call works on: its command, file, pattern or prompt.
fn tool_call_subject(input: &Value) -> Option<String> {
    [
        "command",
        "cmd",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
        "prompt",
    ]
    .iter()
    .find_map(|key| match input.get(*key)? {
        Value::String(text) => first_line(text),
        Value::Array(parts) => first_line(
            &parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => None,
    })
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod offline_tests {
    use super::*;

    const MIN: i64 = 60_000;

    /// A working Claude session with nothing to read: no transcript, no terminal.
    fn session() -> Value {
        serde_json::json!({
            "projectId": "p-offline",
            "sessionId": "s-offline",
            "launchSettings": { "icon": "claude" },
            "runtimeSettings": { "activity": "working" },
        })
    }

    #[test]
    fn a_quiet_session_is_due_after_a_round() {
        let mut watch = StallWatch::new(0);
        assert!(watch.observe(&session(), 0).is_none());
        let due = watch
            .observe(&session(), 8 * MIN)
            .expect("due after 8 minutes");
        assert_eq!((due.quiet_since, due.round), (0, 1));
    }

    #[test]
    fn time_offline_is_not_quiet_and_the_clock_restarts_when_back() {
        let mut watch = StallWatch::new(0);
        assert!(watch.observe(&session(), 0).is_none());
        {
            let _offline = crate::network_status::simulate_offline(5 * MIN);
            for minute in (5..=95).step_by(1) {
                assert!(
                    watch.observe(&session(), minute * MIN).is_none(),
                    "nothing is due at minute {minute} while offline"
                );
                let view = watch.view(minute * MIN, THREAD_STUCK_ROUNDS);
                assert!(!view.stalled && !view.stuck, "no red dot while offline");
            }
        }
        // Back at minute 96: the clock starts from the last held moment (minute 95).
        assert!(watch.observe(&session(), 96 * MIN).is_none());
        assert!(watch.observe(&session(), 102 * MIN).is_none());
        let due = watch
            .observe(&session(), 103 * MIN)
            .expect("due 8 minutes after");
        assert_eq!((due.quiet_since, due.round), (95 * MIN, 1));
    }

    #[test]
    fn a_nudge_before_the_outage_belongs_to_the_stretch_before() {
        let mut watch = StallWatch::new(0);
        let due = watch.observe(&session(), 8 * MIN).expect("first round");
        watch.mark_reported(due.quiet_since, due.round);
        watch.note_nudged(8 * MIN);
        {
            let _offline = crate::network_status::simulate_offline(10 * MIN);
            assert!(watch.observe(&session(), 10 * MIN).is_none());
        }
        // A fresh stretch: its first round is round 1 again, so the thread is nudged anew rather
        // than reported stuck at once.
        let due = watch
            .observe(&session(), 18 * MIN)
            .expect("a new first round");
        assert_eq!((due.quiet_since, due.round), (10 * MIN, 1));
    }
}
