//! Holding a coordinator thread's in-between turns that carry no result, so they ride along with
//! the thread's next real report instead of costing a coordinator turn each.
//!
//! CDXC:Coordinators 2026-11-29 DECISION:
//! GitHub #809 (12.5.1 triage Q211): "a thread's in-between turns shouldn't cost a coordinator turn. We'll hold reports that carry no result (nothing finished, asked or blocked) and deliver them with the thread's next real report."
//! Classification is conservative: a finished turn is held only when it carries no result signal (no Needs you, Blocked, question, PR link, finished or resolved outcome, error, or recent thread note) and positively matches an in-between update (waiting on a running job or check, duplicate wakeup, mid-task pause, or an ongoing-only handover).
//! Held reports persist in SQLite metadata so a restart never loses them, and are delivered with the thread's next real report, when the thread closes, or when the thread stays idle without background work for HELD_REPORT_IDLE_FLUSH_MS.
//! SEE-ALSO: server/src/server/coordinator_runtime.rs (holds and flushes reports), server/src/coordinators/idle_wait.rs (shared waiting and carrying-on checks).

use std::collections::HashMap;

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use super::brief::{without_foreign_agent_blocks, COORDINATOR_REPORT_MAX_CHARS};
use super::records::{SessionKey, ThreadRecord};
use super::stall::test_scaled;

/// How long a thread with held in-between reports may sit idle without background work before
/// Ghostex flushes those held reports to its coordinator so nothing is ever lost.
pub const HELD_REPORT_IDLE_FLUSH_MS: i64 = 10 * 60_000;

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

/// Conservatively decides whether a finished thread turn's message carries no result and should be
/// held until the thread's next real report (or until the thread closes or goes idle long).
pub fn should_hold_finished_report(message: &str, thread: &ThreadRecord) -> bool {
    let trimmed = message.trim();
    if trimmed.is_empty() || thread.is_resolved() || has_note_since_last_report(thread) {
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
    {
        return false;
    }
    has_ongoing_marker
        || super::idle_wait::says_it_waits(trimmed)
        || super::idle_wait::says_it_carries_on(trimmed)
        || has_in_between_waiting_phrase(&lower)
        || has_duplicate_or_noop_phrase(&lower)
}

/// Attaches held in-between updates onto a real report body for the same thread.
pub fn append_held_reports(mut body: String, held: &[HeldThreadReport]) -> String {
    if held.is_empty() {
        return body;
    }
    if held.len() == 1 {
        let entry = without_foreign_agent_blocks(&held[0].text);
        body.push_str("\n\nEarlier in-between update held while the thread kept working:\n");
        body.push_str(entry.trim());
    } else {
        body.push_str("\n\nEarlier in-between updates held while the thread kept working:\n");
        for item in held {
            let entry = without_foreign_agent_blocks(&item.text);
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

/// Report body when a thread with held in-between reports has sat idle long enough without a
/// follow-up turn that Ghostex flushes them so nothing is lost.
pub fn idle_flush_report_body(held: &[HeldThreadReport], thread_ref: &str) -> String {
    if held.len() == 1 {
        let entry = without_foreign_agent_blocks(&held[0].text);
        format!(
            "Ghostex thread report: held in-between update (the thread has been idle with no follow-up turn):\n\n{}\n\nRead its chat with: ghostex read-session-chat {thread_ref} --last 2 --format text",
            entry.trim()
        )
    } else {
        let mut lines = String::new();
        for item in held {
            let entry = without_foreign_agent_blocks(&item.text);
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
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return HashMap::new();
    };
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

/// Persists the current held-reports map into SQLite metadata.
pub fn save_held_reports(
    paths: &crate::paths::GxserverPaths,
    held: &HashMap<SessionKey, Vec<HeldThreadReport>>,
) {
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
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![
            HELD_REPORTS_METADATA_KEY,
            raw,
            chrono::Utc::now().to_rfc3339()
        ],
    );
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
    const PHRASES: [&str; 22] = [
        "needs you",
        "need you",
        "needs your",
        "need your",
        "waiting on you",
        "waiting on your",
        "waiting for you",
        "waiting for your",
        "waiting on the user",
        "waiting for the user",
        "waiting on review",
        "waiting for review",
        "let me know",
        "please confirm",
        "please approve",
        "should i ",
        "do you want",
        "would you like",
        "which option",
        "open question",
        "needs decision",
        "need a decision",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase))
}

fn has_blocker_or_error(lower: &str) -> bool {
    const WORDS: [&str; 18] = [
        "blocked", "blocker", "blocking", "failed", "failing", "failure", "error", "errors",
        "crash", "crashed", "panic", "panicked", "timeout", "denied", "rejected", "stuck",
        "broken", "aborted",
    ];
    if contains_any_word(lower, &WORDS) {
        return true;
    }
    const PHRASES: [&str; 10] = [
        "cannot proceed",
        "can't proceed",
        "unable to",
        "timed out",
        "merge conflict",
        "need approval",
        "needs approval",
        "need permission",
        "needs permission",
        "action required",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase))
}

fn has_finished_outcome(lower: &str) -> bool {
    const WORDS: [&str; 13] = [
        "finished",
        "completed",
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
    if contains_any_word(lower, &WORDS) {
        return true;
    }
    const PHRASES: [&str; 14] = [
        "ready for review",
        "all tests pass",
        "all checks pass",
        "tests pass",
        "checks pass",
        "task is done",
        "work is done",
        "i'm done",
        "i am done",
        "all done",
        "done:",
        "finished:",
        "shipped:",
        "blocked:",
    ];
    PHRASES.iter().any(|phrase| lower.contains(phrase))
}

fn has_in_between_waiting_phrase(lower: &str) -> bool {
    const PHRASES: [&str; 21] = [
        "waiting on ",
        "waiting for ",
        "is running",
        "are running",
        "still in progress",
        "still building",
        "still compiling",
        "still testing",
        "still checking",
        "still waiting",
        "report when it",
        "report back when",
        "report once it",
        "update when it",
        "update once it",
        "will report when",
        "i'll report when",
        "will report once",
        "i'll report once",
        "i'll push and report",
        "will push and report",
    ];
    PHRASES.iter().any(|phrase| {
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
