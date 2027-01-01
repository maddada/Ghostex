//! Holding a coordinator thread's in-between turns that carry no result, so they ride along with
//! the thread's next real report instead of costing a coordinator turn each.
//!
//! CDXC:Coordinators 2026-11-29 DECISION:
//! GitHub #809 (12.5.1 triage Q211): "a thread's in-between turns shouldn't cost a coordinator turn. We'll hold reports that carry no result (nothing finished, asked or blocked) and deliver them with the thread's next real report."
//! Classification is conservative: a finished turn is held only when it carries no result signal (no Needs you, Blocked, question, approval or decision ask, PR link, finished or resolved outcome, finding, error, or recent thread note) and positively matches an in-between update (waiting on a running job or check, duplicate wakeup with no new finding, mid-task pause, or an ongoing-only handover).
//! Held reports persist in SQLite metadata with monotonic version ordering so a restart or concurrent delivery never loses or overwrites them, and are delivered with the thread's next real report, when the thread closes, after HELD_REPORT_IDLE_FLUSH_MS without background work, or after HELD_REPORT_MAX_AGE_MS whatever the background state.
//! SEE-ALSO: server/src/server/coordinator_runtime/ (holds and flushes reports), server/src/coordinators/idle_wait.rs (shared waiting and carrying-on checks).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use super::brief::{thread_words, COORDINATOR_REPORT_MAX_CHARS};
use super::records::{SessionKey, ThreadRecord};
use super::stall::test_scaled;

/// How long a thread with held in-between reports may sit idle without background work before
/// Ghostex flushes those held reports to its coordinator so nothing is ever lost.
pub const HELD_REPORT_IDLE_FLUSH_MS: i64 = 10 * 60_000;

/// Maximum age any held in-between report may wait before Ghostex flushes it, even while
/// background work still shows on the thread.
pub const HELD_REPORT_MAX_AGE_MS: i64 = 30 * 60_000;

/// Unmarked messages longer than this are treated as substantive reports and never held.
const MAX_HELD_UNMARKED_CHARS: usize = 1_200;

/// Cap per held excerpt when saved or attached to a later report.
const HELD_EXCERPT_MAX_CHARS: usize = 1_200;

/// SQLite `metadata` key where held reports persist across restarts.
const HELD_REPORTS_METADATA_KEY: &str = "coordinators.heldReports.v1";

/// Handover markers that carry a result or need attention (everything except 🔄 and 🛫).
const RESULT_HANDOVER_MARKERS: [char; 10] = [
    '\u{2705}',  // ✅ Done
    '\u{1f680}', // 🚀 Shipped
    '\u{1f4e3}', // 📣 Comms
    '\u{23f8}',  // ⏸ Parked
    '\u{1f4e6}', // 📦 Held for release
    '\u{1f9ea}', // 🧪 Untested
    '\u{26a0}',  // ⚠ Read this
    '\u{1f6d1}', // 🛑 Blocked
    '\u{1f4a1}', // 💡 Suggestions
    '\u{2753}',  // ❓ Needs you
];

/// Handover markers that only report ongoing work.
const ONGOING_HANDOVER_MARKERS: [char; 2] = [
    '\u{1f504}', // 🔄 In progress
    '\u{1f6eb}', // 🛫 Kicked off
];

/// Handover markers that signal urgent Needs you or Blocked reports.
const URGENT_HANDOVER_MARKERS: [char; 2] = [
    '\u{1f6d1}', // 🛑 Blocked
    '\u{2753}',  // ❓ Needs you
];

/// One in-between thread turn held back from waking the coordinator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldThreadReport {
    pub text: String,
    pub held_at_ms: i64,
}

impl HeldThreadReport {
    pub fn new(text: &str, held_at_ms: i64) -> Self {
        let trimmed = text.trim();
        let excerpt = if trimmed.chars().count() > HELD_EXCERPT_MAX_CHARS {
            let mut out: String = trimmed.chars().take(HELD_EXCERPT_MAX_CHARS).collect();
            out.push_str("...");
            out
        } else {
            trimmed.to_string()
        };
        Self {
            text: excerpt,
            held_at_ms,
        }
    }
}

/// How long an idle thread holds in-between reports before flushing them, scaled on test servers.
pub fn held_report_idle_flush_ms() -> i64 {
    test_scaled(HELD_REPORT_IDLE_FLUSH_MS)
}

/// Maximum age a held report may wait regardless of background work, scaled on test servers.
pub fn held_report_max_age_ms() -> i64 {
    test_scaled(HELD_REPORT_MAX_AGE_MS)
}

/// Whether a thread's message asks a question, needs a person, or reports being blocked.
/// Used both to avoid holding asks in #809 and to let urgent reports bypass the compaction queue
/// in #810.
pub fn report_needs_user_or_blocked(message: &str) -> bool {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains(URGENT_HANDOVER_MARKERS) {
        return true;
    }
    let lower = trimmed.to_lowercase();
    has_question_or_needs_you(trimmed, &lower) || has_blocked_signal(&lower)
}

/// Conservatively decides whether a finished thread turn's message carries no result and should be
/// held until the thread's next real report (or until the thread closes or goes idle long).
pub fn should_hold_finished_report(message: &str, thread: &ThreadRecord) -> bool {
    if thread.is_resolved() || has_note_since_last_report(thread) {
        return false;
    }
    should_hold_finished_text(message)
}

/// Coordinator v2 variant of [`should_hold_finished_report`] (CDXC:Coordinators 2026-12-18, Q1125
/// `quieter-worker-wakes`):
/// 1. Silent v2 `ghostex coordinator note` updates no longer defeat holding an in-progress turn.
/// 2. Explicit mid-work `In progress` / `Kicked off` worker handover replies
///    (`report_page::reply_still_working`) are held in the passive digest instead of waking the
///    coordinator whenever they carry no blocker, `Needs you`, or error/attention signal.
pub fn should_hold_finished_report_v2(message: &str, thread: &ThreadRecord) -> bool {
    if thread.is_resolved() {
        return false;
    }
    if should_hold_finished_text(message) {
        return true;
    }
    still_working_text_holds(message)
}

/// Text-only half of [`should_hold_finished_report_v2`]'s mid-work rule, shared by local and remote
/// threads: an `In progress` / `Kicked off` reply is held unless it carries a blocker, an error,
/// a PR, `Needs you`, or an explicit request for the coordinator (`Needs coordinator`, `Wake
/// coordinator`, which `reply_needs_coordinator_attention` answers).
pub fn still_working_text_holds(message: &str) -> bool {
    let lower = message.to_lowercase();
    super::report_page::reply_still_working(message)
        && !report_needs_user_or_blocked(message)
        && !has_blocker_or_error(&lower)
        && !has_pr_reference(&lower)
        && !lower.contains("needs coordinator")
        && !lower.contains("wake coordinator")
}

/// Text-only classifier shared by local and remote threads: returns true when `message` carries no
/// result signal (no result markers, PRs, questions, blockers/errors, finished outcomes, or
/// substantive findings) and positively matches an ongoing/polling/waiting or no-op turn
/// (`Q1095 hold-polling-turns` & `remote-quiet-finish`).
pub fn should_hold_finished_text(message: &str) -> bool {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains(RESULT_HANDOVER_MARKERS) {
        return false;
    }
    let has_ongoing_marker = trimmed.contains(ONGOING_HANDOVER_MARKERS);
    if !has_ongoing_marker && trimmed.chars().count() > MAX_HELD_UNMARKED_CHARS {
        return false;
    }
    let lower = trimmed.to_lowercase();
    if has_pr_reference(&lower)
        || has_question_or_needs_you(trimmed, &lower)
        || has_blocker_or_error(&lower)
        || has_finished_outcome(&lower)
        || has_substantive_finding(&lower)
    {
        return false;
    }
    has_ongoing_marker
        || super::idle_wait::says_it_waits(trimmed)
        || super::idle_wait::says_it_carries_on(trimmed)
        || has_in_between_waiting_phrase(&lower)
        || has_duplicate_or_noop_phrase(&lower)
        || is_bare_acknowledgement(&lower)
}

/// Whether a thread's answer to a reminder of Ghostex's own says only that nothing changed.
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User ("Do it"): when a thread that waits for a long-running script "answers a reminder with nothing new, it shouldn't wake the coordinator; the quiet summary with the next message is enough". Such an answer often names what finished long ago ("They passed, and I've already acted on that") or what did not happen ("no crash, no freeze"), which the general rule above reads as a result. A question, a blocker, an error, a pull request or something the thread did since still wakes the coordinator.
pub fn reminder_answer_has_nothing_new(message: &str) -> bool {
    /// ✅ 🚀 📣 📦 ⚠️ 🛑 ❓
    const NEWS_MARKERS: [char; 7] = [
        '\u{2705}',
        '\u{1f680}',
        '\u{1f4e3}',
        '\u{1f4e6}',
        '\u{26a0}',
        '\u{1f6d1}',
        '\u{2753}',
    ];
    const DID: [&str; 11] = [
        "merged",
        "pushed",
        "committed",
        "shipped",
        "deployed",
        "released",
        "installed",
        "fixed",
        "landed",
        "restarted",
        "sent",
    ];
    const NOTHING_NEW: [&str; 12] = [
        "nothing new",
        "nothing has finished",
        "nothing has changed",
        "nothing changed",
        "nothing to do",
        "nothing to carry on",
        "no new result",
        "has a new result",
        "already acted on",
        "already handled",
        "already reported",
        "still waiting",
    ];
    let lower = message.to_lowercase();
    !message.contains(NEWS_MARKERS)
        && !has_question_or_needs_you(message, &lower)
        && !has_blocked_signal(&lower)
        && !has_pr_reference(&lower)
        && !lower.contains("needs coordinator")
        && !lower.contains("wake coordinator")
        && !contains_any_word(&lower, &DID)
        && !lower
            .split(['.', '!', ',', ';', ':', '\n'])
            .filter(|clause| has_blocker_or_error(clause))
            .any(|clause| !contains_any_word(clause, &["no", "not", "never", "nothing", "without"]))
        && (NOTHING_NEW.iter().any(|phrase| lower.contains(phrase))
            || super::idle_wait::says_it_waits(message))
}

/// "Noted.", "OK, thanks.": an answer that only says the message arrived.
///
/// CDXC:Coordinators 2026-12-26 WHY:
/// A thread waiting for others (G07ct) answered each message with "Noted.", and each answer cost its coordinator a turn.
fn is_bare_acknowledgement(lower: &str) -> bool {
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .collect();
    (1..=4).contains(&words.len())
        && words.iter().all(|word| {
            matches!(
                *word,
                "noted"
                    | "ok"
                    | "okay"
                    | "understood"
                    | "acknowledged"
                    | "got"
                    | "it"
                    | "thanks"
                    | "thank"
                    | "you"
            )
        })
        && !matches!(words[..], ["it"] | ["you"] | ["got"])
}

/// True when `message` mentions an error, failure, blocker, or question/approval signal that
/// should wake a coordinator even on a follow-up turn.
pub fn reply_has_blocker_error_or_pr(message: &str) -> bool {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();
    has_blocker_or_error(&lower)
        || has_question_or_needs_you(trimmed, &lower)
        || has_pr_reference(&lower)
}

/// Attaches held in-between updates onto a real report body for the same thread.
pub fn append_held_reports(mut body: String, held: &[HeldThreadReport]) -> String {
    if held.is_empty() {
        return body;
    }
    if held.len() == 1 {
        let entry = thread_words(&held[0].text);
        body.push_str("\n\nEarlier in-between update held while the thread kept working:\n");
        body.push_str(entry.trim());
    } else {
        body.push_str("\n\nEarlier in-between updates held while the thread kept working:\n");
        for item in held {
            let entry = thread_words(&item.text);
            let single_line = entry
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !single_line.is_empty() {
                body.push_str("- ");
                body.push_str(&single_line);
                body.push('\n');
            }
        }
        while body.ends_with('\n') {
            body.pop();
        }
    }
    if body.chars().count() > COORDINATOR_REPORT_MAX_CHARS + 2_000 {
        let capped: String = body
            .chars()
            .take(COORDINATOR_REPORT_MAX_CHARS + 2_000)
            .collect();
        return format!("{capped}...");
    }
    body
}

/// Attaches finished turn replies a newer turn superseded before they were reported: queued while
/// the coordinator was compacting (GitHub #810), or a turn that ended moments before the next one
/// (GitHub #1525, `earlier_turns.rs`), so no turn's result is ever lost.
pub fn append_earlier_turns(mut body: String, earlier: &[String]) -> String {
    if earlier.is_empty() {
        return body;
    }
    if earlier.len() == 1 {
        let entry = thread_words(&earlier[0]);
        let trimmed = entry.trim();
        if !trimmed.is_empty() {
            body.push_str("\n\nAn earlier turn ended before this one and was not reported on its own. Its final message:\n\n");
            body.push_str(trimmed);
        }
    } else {
        body.push_str("\n\nEarlier turns ended before this one and were not reported on their own. Their final messages:\n");
        for item in earlier {
            let entry = thread_words(item);
            let single_line = entry
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !single_line.is_empty() {
                body.push_str("- ");
                body.push_str(&single_line);
                body.push('\n');
            }
        }
        while body.ends_with('\n') {
            body.pop();
        }
    }
    if body.chars().count() > COORDINATOR_REPORT_MAX_CHARS + 2_000 {
        let capped: String = body
            .chars()
            .take(COORDINATOR_REPORT_MAX_CHARS + 2_000)
            .collect();
        return format!("{capped}...");
    }
    body
}

/// Report body when a thread with held in-between reports has waited long enough without a
/// follow-up result that Ghostex flushes them so nothing is lost.
pub fn idle_flush_report_body(held: &[HeldThreadReport], thread_ref: &str) -> String {
    if held.len() == 1 {
        let entry = thread_words(&held[0].text);
        format!(
            "Ghostex thread report: held in-between update (the thread has been idle with no follow-up turn):\n\n{}\n\nRead its chat with: ghostex read-session-chat {thread_ref} --last 2 --format text",
            entry.trim()
        )
    } else {
        let mut lines = String::new();
        for item in held {
            let entry = thread_words(&item.text);
            let single_line = entry
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !single_line.is_empty() {
                lines.push_str("- ");
                lines.push_str(&single_line);
                lines.push('\n');
            }
        }
        format!(
            "Ghostex thread report: held in-between updates (the thread has been idle with no follow-up turn):\n\n{}\nRead its chat with: ghostex read-session-chat {thread_ref} --last 2 --format text",
            lines.trim_end()
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedHeldEntry {
    project_id: String,
    session_id: String,
    reports: Vec<HeldThreadReport>,
}

/// Loads persisted held reports at supervisor startup so a restart never loses one.
pub fn load_held_reports(
    paths: &crate::paths::GxserverPaths,
) -> HashMap<SessionKey, Vec<HeldThreadReport>> {
    crate::storage::open_gxserver_database(paths)
        .map(|db| held_reports_in(&db))
        .unwrap_or_default()
}

/// The same, on a connection the caller has: every thread's, by the thread.
pub(crate) fn held_reports_in(
    db: &rusqlite::Connection,
) -> HashMap<SessionKey, Vec<HeldThreadReport>> {
    let raw = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [HELD_REPORTS_METADATA_KEY],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(raw) = raw else {
        return HashMap::new();
    };
    serde_json::from_str::<Vec<PersistedHeldEntry>>(&raw)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| !entry.reports.is_empty())
        .map(|entry| ((entry.project_id, entry.session_id), entry.reports))
        .collect()
}

/// Serializes disk writes of held reports by monotonic version so an older concurrent snapshot can
/// never overwrite a newer one.
fn save_version_guard() -> &'static Mutex<u64> {
    static LAST_SAVED_VERSION: OnceLock<Mutex<u64>> = OnceLock::new();
    LAST_SAVED_VERSION.get_or_init(|| Mutex::new(0))
}

/// Persists a held-reports snapshot into SQLite metadata only if `version` is newer than the last
/// saved snapshot.
pub fn save_held_reports_versioned(
    paths: &crate::paths::GxserverPaths,
    held: &HashMap<SessionKey, Vec<HeldThreadReport>>,
    version: u64,
) {
    let Ok(mut last_saved) = save_version_guard().lock() else {
        return;
    };
    if version <= *last_saved {
        return;
    }
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return;
    };
    let mut entries: Vec<PersistedHeldEntry> = held
        .iter()
        .filter(|(_, reports)| !reports.is_empty())
        .map(|((project_id, session_id), reports)| PersistedHeldEntry {
            project_id: project_id.clone(),
            session_id: session_id.clone(),
            reports: reports.clone(),
        })
        .collect();
    entries.sort_by(|a, b| (&a.project_id, &a.session_id).cmp(&(&b.project_id, &b.session_id)));
    let Ok(raw) = serde_json::to_string(&entries) else {
        return;
    };
    if db
        .execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                HELD_REPORTS_METADATA_KEY,
                raw,
                chrono::Utc::now().to_rfc3339()
            ],
        )
        .is_ok()
    {
        *last_saved = version;
    }
}

fn has_note_since_last_report(thread: &ThreadRecord) -> bool {
    let Some(note_at) = thread.last_note_at.as_deref() else {
        return false;
    };
    let Some(note_ms) = parse_iso_ms(note_at) else {
        return true;
    };
    match thread.reported_at.as_deref().and_then(parse_iso_ms) {
        Some(reported_ms) => note_ms > reported_ms,
        None => true,
    }
}

fn parse_iso_ms(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn has_pr_reference(lower: &str) -> bool {
    const MARKERS: [&str; 12] = [
        "/pull/",
        "/pulls/",
        "/merge_requests/",
        "pull request #",
        "pr #",
        "opened pr",
        "opened a pr",
        "created pr",
        "created a pr",
        "merged pr",
        "pr is up",
        "pr is ready",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

fn has_question_or_needs_you(raw: &str, lower: &str) -> bool {
    let has_question_mark = raw
        .split_whitespace()
        .filter(|token| {
            let trimmed = token.trim_matches(|c: char| {
                matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'')
            });
            !trimmed.starts_with("http://") && !trimmed.starts_with("https://")
        })
        .any(|token| token.contains('?'));
    if has_question_mark {
        return true;
    }
    const WORDS: [&str; 16] = [
        "approve",
        "approval",
        "approved",
        "confirm",
        "confirmation",
        "decide",
        "decision",
        "decisions",
        "password",
        "passcode",
        "2fa",
        "otp",
        "credentials",
        "signin",
        "login",
        "authenticate",
    ];
    if contains_any_word(lower, &WORDS) {
        return true;
    }
    const PHRASES: [&str; 44] = [
        "needs you",
        "need you",
        "needs your",
        "need your",
        "waiting on you",
        "waiting on your",
        "waiting for you",
        "waiting for your",
        "wait for you",
        "wait for your",
        "until you",
        "before you",
        "once you",
        "if you want",
        "if you'd like",
        "go-ahead",
        "go ahead",
        "your call",
        "up to you",
        "your review",
        "your feedback",
        "your input",
        "your ok",
        "your okay",
        "the user",
        "user's",
        "from the coordinator",
        "coordinator to",
        "touch id",
        "face id",
        "fingerprint",
        "sign in",
        "log in",
        "sign-in",
        "log-in",
        "waiting on review",
        "waiting for review",
        "let me know",
        "please confirm",
        "please approve",
        "should i ",
        "do you want",
        "would you like",
        "which option",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase)) || lower.contains("open question")
}

fn has_blocked_signal(lower: &str) -> bool {
    const WORDS: [&str; 4] = ["blocked", "blocker", "blocking", "stuck"];
    if contains_any_word(lower, &WORDS) {
        return true;
    }
    const PHRASES: [&str; 8] = [
        "cannot proceed",
        "can't proceed",
        "unable to",
        "merge conflict",
        "need approval",
        "needs approval",
        "need permission",
        "needs permission",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase)) || lower.contains("action required")
}

fn has_blocker_or_error(lower: &str) -> bool {
    if has_blocked_signal(lower) {
        return true;
    }
    const WORDS: [&str; 14] = [
        "failed", "failing", "failure", "error", "errors", "crash", "crashed", "panic", "panicked",
        "timeout", "denied", "rejected", "broken", "aborted",
    ];
    contains_any_word(lower, &WORDS) || lower.contains("timed out")
}

fn has_finished_outcome(lower: &str) -> bool {
    const WORDS: [&str; 14] = [
        "complete",
        "completed",
        "finished",
        "resolved",
        "fixed",
        "shipped",
        "merged",
        "landed",
        "pushed",
        "committed",
        "deployed",
        "released",
        "implemented",
        "verified",
    ];
    if contains_any_word(lower, &WORDS) || has_non_future_done(lower) {
        return true;
    }
    const PHRASES: [&str; 10] = [
        "ready for review",
        "all tests pass",
        "all checks pass",
        "tests pass",
        "checks pass",
        "done:",
        "finished:",
        "shipped:",
        "blocked:",
        "complete:",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase))
}

/// Whether the word `done` appears as a completed state rather than future/negated phrasing
/// ("report once done", "when it's done", "until it is done", "not done").
fn has_non_future_done(lower: &str) -> bool {
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .collect();
    for (idx, word) in words.iter().enumerate() {
        if *word != "done" {
            continue;
        }
        let prev1 = idx.checked_sub(1).and_then(|i| words.get(i)).copied();
        let prev2 = idx.checked_sub(2).and_then(|i| words.get(i)).copied();
        let prev3 = idx.checked_sub(3).and_then(|i| words.get(i)).copied();
        let future_or_negated = matches!(
            prev1,
            Some("when" | "once" | "until" | "not" | "never" | "isn't" | "aren't" | "be")
        ) || (matches!(prev1, Some("it's" | "that's" | "they're" | "yet"))
            && matches!(prev2, Some("when" | "once" | "until" | "not" | "isn't")))
            || (matches!(prev1, Some("is" | "are" | "was" | "be"))
                && matches!(prev2, Some("it" | "that" | "this" | "not"))
                && matches!(prev3, Some("when" | "once" | "until" | "not")));
        if !future_or_negated {
            return true;
        }
    }
    false
}

/// Factual findings, diagnoses or contrast clauses ("no new updates, but ...") carry information
/// the coordinator should see rather than pure in-between noise.
fn has_substantive_finding(lower: &str) -> bool {
    const WORDS: [&str; 4] = ["finding", "findings", "discovered", "identified"];
    if contains_any_word(lower, &WORDS) {
        return true;
    }
    const PHRASES: [&str; 12] = [
        "root cause",
        "found that",
        "found the",
        "turns out",
        "caused by",
        "so the fix",
        "the fix is",
        "the fix isn't",
        "the bug is",
        ", but ",
        "; but ",
        " however",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase))
}

fn has_in_between_waiting_phrase(lower: &str) -> bool {
    const PHRASES: [&str; 35] = [
        "waiting on ",
        "waiting for ",
        "still in progress",
        "still building",
        "still compiling",
        "still testing",
        "still checking",
        "still waiting",
        "still running",
        "still processing",
        "still uploading",
        "still queued",
        "still pending",
        "checking again",
        "will check again",
        "polling ",
        "monitoring the ",
        "waiting on ci",
        "waiting for ci",
        "waiting on testflight",
        "waiting for testflight",
        "waiting on github actions",
        "waiting for github actions",
        "waiting on notarization",
        "waiting for notarization",
        "in progress on testflight",
        "in progress on github",
        "report when it",
        "report back when",
        "report once it",
        "update when it",
        "update once it",
        "will report when",
        "i'll report when",
        "will report once",
    ];
    const EXTRA_PHRASES: [&str; 3] = [
        "i'll report once",
        "i'll push and report",
        "will push and report",
    ];
    PHRASES.iter().chain(EXTRA_PHRASES.iter()).any(|phrase| {
        lower.match_indices(phrase).any(|(at, _)| {
            let before = &lower[..at];
            let sentence = before
                .rfind(['.', '!', '?', '\n'])
                .map_or(before, |end| &before[end + 1..]);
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

fn has_duplicate_or_noop_phrase(lower: &str) -> bool {
    const PHRASES: [&str; 17] = [
        "duplicate event",
        "duplicate notification",
        "duplicate wakeup",
        "duplicate wake-up",
        "duplicate message",
        "duplicate signal",
        "spurious wake",
        "earlier report stands",
        "previous report stands",
        "prior report stands",
        "report stands unchanged",
        "nothing new to report",
        "no new update",
        "no new updates",
        "nothing changed since",
        "nothing has changed",
        "no changes since",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase))
        || lower.contains("already reported")
        || lower.contains("no action needed")
}

fn contains_any_word(lower: &str, targets: &[&str]) -> bool {
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .any(|word| targets.contains(&word))
}

#[cfg(test)]
mod reminder_answer_tests {
    use super::*;

    #[test]
    fn an_answer_with_nothing_new_waits_for_the_next_report() {
        // G0sr9's answers to its three reminders, 2026-12-26.
        for text in [
            "The finished job was the wait for 417a326759's GitHub tests. They passed, and I've already acted on that, so there's nothing new to do.\n\n🔄 **In progress:**\n- The watcher on Arch is running: no crash, no freeze, and the setting is still on. The server is healthy.\n- Mac16 is still offline. The script that sends its build order is running and waits for it to wake.",
            "No job has a new result. Both of my background scripts are still running, as they should:\n\n🔄 **In progress:**\n- The watcher on Arch has seen no crash, no freeze and no change of the setting since 01:01. It runs until about 01:00 on 27 Dec.\n- The Mac16 script is still waiting, because Mac16 is offline. It sends the build order once Mac16 wakes.",
            "Nothing has finished: the watcher on Arch and the Mac16 script are both still running, and neither has anything new. Arch is quiet with the setting still on, and Mac16 is still offline.\n\n💡 **Suggestions:**\n- This reminder has now come three times, about ten minutes apart, with no finished job behind it. Ghostex may be mistaking my two long-running scripts for finished jobs. They message me on their own when something happens, so the reminder isn't needed for them.",
        ] {
            assert!(reminder_answer_has_nothing_new(text), "{text}");
        }
        for text in [
            "The build failed with a linker error. The watcher is still running.",
            "The build passed, so I merged it. The watcher is still running.",
            "Nothing new. Should I stop the watcher?",
            "✅ **Done:**\n- All three pages are checked.",
            "I'm finished.",
            "🛑 **Blocked:**\n- Mac16 is still offline.",
        ] {
            assert!(!reminder_answer_has_nothing_new(text), "{text}");
        }
    }

    #[test]
    fn a_bare_acknowledgement_wakes_nobody() {
        for text in ["Noted.", "OK, noted.", "Understood, thanks."] {
            assert!(should_hold_finished_text(text), "{text}");
        }
        for text in ["Noted: the disk is full.", "It works.", "Got two."] {
            assert!(!should_hold_finished_text(text), "{text}");
        }
    }
}
