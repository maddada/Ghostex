//! Autopilot's decision log: one line per thing it saw and what it did, kept 30 days, read by
//! Settings > Autopilot (the log and the summary) and `ghostex autopilot log`.

use std::io::Write;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths::GxserverPaths;

const LOG_FILE: &str = "autopilot-log.jsonl";
const KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// The log is trimmed of old lines when it grows past this many bytes.
const TRIM_OVER_BYTES: u64 = 4 * 1024 * 1024;
/// Hard cap kept after a trim (leaving 1 MiB headroom below `TRIM_OVER_BYTES` so busy 30-day
/// windows never rewrite the log on every append; Q1709, 2026-12-16).
const MAX_KEPT_BYTES: usize = 3 * 1024 * 1024;

/// What happened after a decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// It acted.
    Done,
    /// It tried and the action failed.
    Failed,
    /// It left the session for the user, with a note.
    Parked,
    /// The supervisor looked at the session and it needs nothing, from it or the user.
    Fine,
    /// It held everything while this computer was offline, or carried on once it was back (a
    /// line about the computer, not a session: CDXC:OfflineHold in network_status).
    Waited,
    /// Its answer was for a card that was already answered, closed or replaced when it arrived,
    /// so the answer path sent nothing. Not a failure: the work went on without it.
    ///
    /// CDXC:Autopilot 2026-12-16 WHY: These were logged as failures, 286 in two days in one project (GitHub #1701), mostly approvals a permission rule or the user had answered in the same moment. The answer is bound to its card (`toolUseId`, `promptTool`, `noticeDetectedAt`) and refused for any other, so nothing reaches a newer card; only the log was wrong. An older gxserver reading the log skips these lines.
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub at: String,
    pub project_id: String,
    pub session_id: String,
    /// The session's title and its project's name when it was logged.
    pub title: String,
    pub project: String,
    /// What Autopilot saw, in plain words.
    pub saw: String,
    /// What it did.
    pub did: String,
    /// The rule that decided it (`parked-job-finished`, `hung`, `frozen`, `limit`, `ended`).
    pub rule: String,
    pub outcome: Outcome,
    /// Why it did it, in the user's words, for the chat's "Autopilot did" rows; empty on lines
    /// without one (and on lines older gxservers wrote).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// What the command it was about does, in plain words ("delete a folder outside the project");
    /// empty when there are none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub step: String,
}

fn lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

fn at_ms(entry: &LogEntry) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&entry.at)
        .map(|at| at.timestamp_millis())
        .unwrap_or_default()
}

/// Whether Autopilot is on, was turned on before, or did anything here.
pub(crate) fn used_before(paths: &GxserverPaths) -> bool {
    let config = super::read_config(paths);
    config.enabled || config.enabled_at.is_some() || paths.app_state_dir.join(LOG_FILE).is_file()
}

/// Adds a line, and trims lines older than 30 days once the file grows.
pub fn append(paths: &GxserverPaths, entry: &LogEntry) {
    let _guard = lock().lock().unwrap_or_else(PoisonError::into_inner);
    let _ = std::fs::create_dir_all(&paths.app_state_dir);
    let path = paths.app_state_dir.join(LOG_FILE);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{}", serde_json::to_string(entry).unwrap_or_default());
    }
    super::card::note_action(paths, entry);
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > TRIM_OVER_BYTES) {
        let cutoff = chrono::Utc::now().timestamp_millis() - KEEP_MS;
        let recent: Vec<String> = read_all_unlocked(paths)
            .into_iter()
            .filter(|entry| at_ms(entry) >= cutoff)
            .map(|entry| serde_json::to_string(&entry).unwrap_or_default())
            .collect();
        let mut kept = Vec::new();
        let mut kept_bytes = 0usize;
        for line in recent.into_iter().rev() {
            let line_bytes = line.len() + 1;
            if !kept.is_empty() && kept_bytes + line_bytes > MAX_KEPT_BYTES {
                break;
            }
            kept_bytes += line_bytes;
            kept.push(line);
        }
        kept.reverse();
        let body = if kept.is_empty() {
            String::new()
        } else {
            kept.join("\n") + "\n"
        };
        let temp = path.with_extension("jsonl.tmp");
        if std::fs::write(&temp, &body).is_ok() {
            let _ = std::fs::rename(&temp, &path);
        } else {
            let _ = std::fs::remove_file(&temp);
            let _ = std::fs::write(&path, &body);
        }
    }
}

pub(super) fn read_all_unlocked(paths: &GxserverPaths) -> Vec<LogEntry> {
    std::fs::read_to_string(paths.app_state_dir.join(LOG_FILE))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<LogEntry>(line).ok())
        .collect()
}

/// Every line of the last 30 days, newest first.
pub fn read_recent(paths: &GxserverPaths, limit: usize) -> Vec<LogEntry> {
    let _guard = lock().lock().unwrap_or_else(PoisonError::into_inner);
    let cutoff = chrono::Utc::now().timestamp_millis() - KEEP_MS;
    let mut entries: Vec<LogEntry> = read_all_unlocked(paths)
        .into_iter()
        .filter(|entry| at_ms(entry) >= cutoff)
        .collect();
    entries.reverse();
    entries.truncate(limit);
    entries
}

/// The summary since `since_ms`: actions taken, sessions kept moving, failures and parked ones.
pub fn summary(paths: &GxserverPaths, since_ms: i64) -> Value {
    let _guard = lock().lock().unwrap_or_else(PoisonError::into_inner);
    let entries: Vec<LogEntry> = read_all_unlocked(paths)
        .into_iter()
        .filter(|entry| at_ms(entry) >= since_ms)
        .collect();
    let count = |outcome: Outcome| entries.iter().filter(|e| e.outcome == outcome).count();
    let mut moved: Vec<(String, String)> = entries
        .iter()
        .filter(|e| e.outcome == Outcome::Done)
        .map(|e| (e.project_id.clone(), e.session_id.clone()))
        .collect();
    moved.sort();
    moved.dedup();
    let parked: Vec<Value> = entries
        .iter()
        .rev()
        .filter(|e| e.outcome == Outcome::Parked)
        .take(20)
        .map(|e| json!({ "title": e.title, "project": e.project, "note": e.saw, "at": e.at, "projectId": e.project_id, "sessionId": e.session_id }))
        .collect();
    json!({
        "actions": count(Outcome::Done),
        "failed": count(Outcome::Failed),
        "stale": count(Outcome::Stale),
        "parkedCount": count(Outcome::Parked),
        "keptMoving": moved.len(),
        "parked": parked,
    })
}
