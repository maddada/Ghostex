//! The `coordinators` and `coordinator_threads` rows (migration 0041).

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
};

use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};

use super::kept::{KeptCoordinators, KeptThreads};
use crate::domain::{repository::session_marks::session_marks, DomainStateError};
use crate::storage::kept_rows::{self, kept, KeptTable, View};

static COORDINATOR_THREADS_WRITE_GEN: AtomicU64 = AtomicU64::new(1);

/// Number of active/uncommitted writers to `coordinator_threads` (tracked via pooled connection
/// `update_hook` + `Drop`/`rollback_hook` and [`CoordinatorThreadsWriteGuard`] for explicit
/// transactions). While non-zero, thread snapshot caches bypass both fast-path reads and cache
/// admission so another WAL connection can never cache pre-commit rows under a post-write gen.
static COORDINATOR_THREADS_ACTIVE_WRITERS: AtomicUsize = AtomicUsize::new(0);

/// Monotonic in-process generation bumped whenever `coordinator_threads` is written.
pub fn coordinator_threads_write_generation() -> u64 {
    COORDINATOR_THREADS_WRITE_GEN.load(Ordering::Acquire)
}

pub(crate) fn coordinator_threads_active_writers() -> usize {
    COORDINATOR_THREADS_ACTIVE_WRITERS.load(Ordering::Acquire)
}

pub fn note_coordinator_threads_write_started() {
    COORDINATOR_THREADS_ACTIVE_WRITERS.fetch_add(1, Ordering::AcqRel);
    COORDINATOR_THREADS_WRITE_GEN.fetch_add(1, Ordering::Release);
}

pub fn note_coordinator_threads_write_finished() {
    COORDINATOR_THREADS_WRITE_GEN.fetch_add(1, Ordering::Release);
    COORDINATOR_THREADS_ACTIVE_WRITERS.fetch_sub(1, Ordering::AcqRel);
}

pub fn note_coordinator_threads_written() {
    COORDINATOR_THREADS_WRITE_GEN.fetch_add(1, Ordering::Release);
}

/// RAII guard for multi-statement transactions that write `coordinator_threads`: keeps
/// `COORDINATOR_THREADS_ACTIVE_WRITERS` non-zero until dropped strictly after `commit()` (or
/// rollback), guaranteeing no concurrent WAL reader caches pre-commit thread rows.
pub struct CoordinatorThreadsWriteGuard;

impl CoordinatorThreadsWriteGuard {
    pub fn new() -> Self {
        note_coordinator_threads_write_started();
        Self
    }
}

impl Default for CoordinatorThreadsWriteGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for CoordinatorThreadsWriteGuard {
    fn drop(&mut self) {
        note_coordinator_threads_write_finished();
    }
}

/// Lightweight coordinator identity and its session's stored `lifecycleState` (`None` if missing).
#[derive(Clone, Debug)]
pub struct CoordinatorKeyLifecycle {
    pub key: SessionKey,
    pub lifecycle_state: Option<String>,
}

/// A coordinator note never grows past this, so one careless paste cannot swallow the coordinator's memory.
pub const COORDINATOR_MEMORY_NOTE_MAX_CHARS: usize = 600;
/// Notes beyond this trigger a soft bloat/consolidation nudge (`MEM-2`).
pub const COORDINATOR_MEMORY_SOFT_WARN_NOTES: usize = 25;
/// Total UTF-8 bytes of memory notes beyond this trigger a soft bloat nudge (`MEM-2`).
pub const COORDINATOR_MEMORY_SOFT_WARN_BYTES: usize = 8 * 1024;
/// Notes beyond this are refused; the coordinator is told to forget old ones first.
pub const COORDINATOR_MEMORY_MAX_NOTES: usize = 60;
/// Standing instructions share Claude's project-instructions budget.
pub const COORDINATOR_INSTRUCTIONS_MAX_CHARS: usize = 16_000;
pub const COORDINATOR_GOAL_MAX_CHARS: usize = 400;
/// The start of a thread's last report kept for the Threads panel and `coordinator status`.
pub const COORDINATOR_THREAD_REPORT_EXCERPT_MAX_CHARS: usize = 600;
/// A thread's push/progress note (`ghostex coordinator note`) stays a short one-liner.
pub const COORDINATOR_THREAD_NOTE_MAX_CHARS: usize = 600;

pub type SessionKey = (String, String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoordinatorMemoryNote {
    /// Stable monotonic ID (`M1`, `M2` for per-coordinator notes; `PM1`, `PM2` for shared project
    /// notes) so deleting older notes never shifts IDs (`MEM-2`).
    pub id: String,
    pub text: String,
    pub created_at: String,
    /// Optional expiry date (`YYYY-MM-DD`, inclusive local day: kept through that day, expires the
    /// next day) or RFC3339 timestamp (`--until`, `MEM-4`).
    pub until: Option<String>,
    /// Optional target release version (`--for-release <ver>`): auto-expires once Ghostex runs
    /// that version or newer.
    pub for_release: Option<String>,
}

impl CoordinatorMemoryNote {
    /// Returns `true` when this memory note has passed its `--until` date/time or its
    /// `--for-release` version has already shipped on this server.
    pub fn is_expired(&self, now_iso: &str, current_version: &str) -> bool {
        if let Some(until) = self
            .until
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Ok(until_dt) = chrono::DateTime::parse_from_rfc3339(until) {
                if let Ok(now_dt) = chrono::DateTime::parse_from_rfc3339(now_iso) {
                    if now_dt > until_dt {
                        return true;
                    }
                }
            } else if let Ok(until_date) = chrono::NaiveDate::parse_from_str(until, "%Y-%m-%d") {
                // MEM-4: align date-only `--until YYYY-MM-DD` to Local date so the boundary
                // matches work-item `--until` (`kept through YYYY-MM-DD, expires next day`).
                let today = chrono::DateTime::parse_from_rfc3339(now_iso)
                    .map(|dt| dt.with_timezone(&chrono::Local).date_naive())
                    .unwrap_or_else(|_| chrono::Local::now().date_naive());
                if today > until_date {
                    return true;
                }
            }
        }
        if let Some(rel) = self
            .for_release
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let (Some(target), Some(current)) = (
                super::later_hygiene::parse_semver_token(rel),
                super::later_hygiene::parse_semver_token(current_version),
            ) {
                if current >= target {
                    return true;
                }
            }
        }
        false
    }
}

/// Formats a memory note's `--until` label with explicit local boundary semantics (`MEM-4`).
pub fn format_memory_until_badge(until: &str) -> String {
    let trimmed = until.trim();
    if let Ok(date) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        let expires = date + chrono::Duration::days(1);
        format!(
            "kept through {}, expires {}",
            date.format("%Y-%m-%d"),
            expires.format("%Y-%m-%d")
        )
    } else {
        format!("until {trimmed}")
    }
}

/// Resolves a memory note selector by stable ID (`M3`, `m3`, `PM2`, `pm2`) or bare number (`"3"`).
/// When notes carry stable IDs, a bare number `n` resolves to `M<n>` / `PM<n>` (never a 1-based
/// positional index) so forgetting `M2` never shifts `forget 3` onto `M4` (`MEM-2`). Legacy
/// notes with no stored IDs still fall back to 1-based position.
pub fn resolve_memory_selector(notes: &[CoordinatorMemoryNote], raw: &str) -> Option<usize> {
    let trimmed = raw.trim().trim_start_matches('#');
    if trimmed.is_empty() {
        return None;
    }
    if let Some(pos) = notes
        .iter()
        .position(|n| !n.id.is_empty() && n.id.eq_ignore_ascii_case(trimmed))
    {
        return Some(pos);
    }
    if let Ok(num) = trimmed.parse::<usize>() {
        if num == 0 {
            return None;
        }
        if notes.iter().any(|n| !n.id.trim().is_empty()) {
            let m_id = format!("M{num}");
            let pm_id = format!("PM{num}");
            return notes.iter().position(|n| {
                n.id.eq_ignore_ascii_case(&m_id) || n.id.eq_ignore_ascii_case(&pm_id)
            });
        }
        return num.checked_sub(1).filter(|idx| *idx < notes.len());
    }
    None
}

fn max_memory_note_id(notes: &[CoordinatorMemoryNote]) -> u64 {
    notes
        .iter()
        .filter_map(|n| {
            n.id.trim()
                .to_ascii_uppercase()
                .strip_prefix('M')
                .and_then(|s| s.parse::<u64>().ok())
        })
        .max()
        .unwrap_or(0)
        .max(notes.len() as u64)
}

fn memory_next_id_key(coord: &SessionKey) -> String {
    format!("coordinatorMemoryNextId/v1/{}/{}", coord.0, coord.1)
}

fn stored_memory_json_max_id(db: &Connection, coord: &SessionKey) -> u64 {
    db.query_row(
        "SELECT memoryJson FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
        params![coord.0, coord.1],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .map(|raw| parse_memory_with_max(&raw).1)
    .unwrap_or(0)
}

/// Monotonically advances `coordinatorMemoryNextId/v1/<pid>/<sid>` to at least `high` so a
/// forgotten, replaced, or expired highest-numbered note ID (`M5`) is never reissued to a later
/// `remember` (`MEM-2`).
pub fn record_memory_high_water(db: &Connection, coord: &SessionKey, high: u64) {
    if high == 0 || coord.0.is_empty() || coord.1.is_empty() {
        return;
    }
    let meta_key = memory_next_id_key(coord);
    let stored = super::playbook::read_metadata(db, &meta_key)
        .ok()
        .and_then(|v| v.get("next").and_then(Value::as_u64).or_else(|| v.as_u64()))
        .unwrap_or(0);
    if high > stored {
        let _ = super::playbook::write_metadata(db, &meta_key, &json!({ "next": high }));
    }
}

/// Allocates the next monotonic `M<n>` note ID for `coord`, stored in `metadata` so deleted or
/// expired IDs are never reused and existing IDs never shift (`MEM-2`).
pub fn allocate_memory_note_id(
    db: &Connection,
    coord: &SessionKey,
    existing: &[CoordinatorMemoryNote],
) -> String {
    let max_existing = max_memory_note_id(existing).max(stored_memory_json_max_id(db, coord));
    let meta_key = memory_next_id_key(coord);
    let stored = super::playbook::read_metadata(db, &meta_key)
        .ok()
        .and_then(|v| v.get("next").and_then(Value::as_u64).or_else(|| v.as_u64()))
        .unwrap_or(0);
    let next = stored.max(max_existing).saturating_add(1).max(1);
    let _ = super::playbook::write_metadata(db, &meta_key, &json!({ "next": next }));
    format!("M{next}")
}

/// Soft bloat/consolidation nudge when memory passes 25 notes or 8 KB (`MEM-2`).
pub fn memory_bloat_warning(notes: &[CoordinatorMemoryNote]) -> Option<String> {
    let count = notes.len();
    let bytes: usize = notes.iter().map(|n| n.text.len()).sum();
    if count > COORDINATOR_MEMORY_SOFT_WARN_NOTES || bytes > COORDINATOR_MEMORY_SOFT_WARN_BYTES {
        let kb = bytes as f64 / 1024.0;
        Some(format!(
            "Memory has {count} notes ({kb:.1} KB). Consider consolidating or dropping stale notes (`ghostex coordinator status memory`, then `remember --replaces M1,M2 \"...\"` or `forget M1`)."
        ))
    } else {
        None
    }
}

/// True when `text` contains a `MAJOR.MINOR.PATCH` release version token (e.g. `14.4.0`, `15.0.0`).
fn contains_semver_token(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .any(|word| {
            let trimmed = word.trim_start_matches(['v', 'V']).trim_end_matches('.');
            let mut parts = trimmed.split('.');
            match (parts.next(), parts.next(), parts.next(), parts.next()) {
                (Some(a), Some(b), Some(c), None) => {
                    !a.is_empty()
                        && !b.is_empty()
                        && !c.is_empty()
                        && a.bytes().all(|ch| ch.is_ascii_digit())
                        && b.bytes().all(|ch| ch.is_ascii_digit())
                        && c.bytes().all(|ch| ch.is_ascii_digit())
                }
                _ => false,
            }
        })
}

/// Nudges `--for-release` when a memory note mentions a release window without an expiry (`MEM-2`).
pub fn memory_release_hint(
    text: &str,
    until: Option<&str>,
    for_release: Option<&str>,
) -> Option<String> {
    if until.is_some() || for_release.is_some() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let looks_release_scoped = [
        "next release",
        "before release",
        "before next release",
        "this release",
        "upcoming release",
        "release freeze",
        "release push",
        "for the next release",
        "cut release",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
        || (contains_semver_token(&lower)
            && [
                "release", "ship", "after ", "before ", "for ", "until ", "hold",
            ]
            .iter()
            .any(|kw| lower.contains(kw)));
    looks_release_scoped.then(|| {
        "Hint: this note looks release-scoped; pass `--for-release <ver>` (or `--until YYYY-MM-DD`) so it auto-expires after that release ships."
            .to_string()
    })
}

/// Nudges `ghostex coordinator rule add` when a memory note describes a recurring habit or
/// event-triggered workflow (`MEM-3`).
pub fn memory_standing_rule_hint(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let explicit_trigger = [
        "after merge",
        "after every merge",
        "after merging",
        "after any task",
        "after done",
        "after approval",
        "before marking done",
        "before done",
        "when unowned",
        "when a task finishes",
        "on merge",
        "on release",
    ]
    .iter()
    .any(|p| lower.contains(p));
    let recurring_action = (lower.contains("always ") || lower.contains("never "))
        && [
            "rebuild",
            "merge",
            "push",
            "codex",
            "deploy",
            "notify",
            "post",
            "slack",
            "box-build",
            "cloud",
            "run ",
            "use ",
            "start ",
            "check ",
        ]
        .iter()
        .any(|w| lower.contains(w));
    (explicit_trigger || recurring_action).then(|| {
        "Hint: recurring habits and event-triggered workflows work better as Standing Rules (`ghostex coordinator rule add [--shared] --when <always|after-merge|after-done|after-approval|before-done|when-unowned> \"<rule>\"`) so Ghostex triggers and pins them automatically."
            .to_string()
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoordinatorRecord {
    pub project_id: String,
    pub session_id: String,
    pub goal: String,
    pub instructions: String,
    pub memory: Vec<CoordinatorMemoryNote>,
    pub created_at: String,
    pub updated_at: String,
}

impl CoordinatorRecord {
    pub fn key(&self) -> SessionKey {
        (self.project_id.clone(), self.session_id.clone())
    }

    pub fn memory_value(&self) -> Value {
        Value::Array(
            self.memory
                .iter()
                .map(|note| {
                    let mut obj = serde_json::Map::new();
                    if !note.id.is_empty() {
                        obj.insert("id".to_string(), json!(note.id));
                    }
                    obj.insert("text".to_string(), json!(note.text));
                    obj.insert("createdAt".to_string(), json!(note.created_at));
                    if let Some(until) = note.until.as_deref().filter(|s| !s.is_empty()) {
                        obj.insert("until".to_string(), json!(until));
                    }
                    if let Some(for_release) = note.for_release.as_deref().filter(|s| !s.is_empty())
                    {
                        obj.insert("forRelease".to_string(), json!(for_release));
                    }
                    Value::Object(obj)
                })
                .collect(),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadRecord {
    pub project_id: String,
    pub session_id: String,
    pub coordinator_project_id: String,
    pub coordinator_session_id: String,
    pub task: String,
    pub resolved_at: Option<String>,
    /// The latest Mark Done, stamped by every resolve, even of a thread already done
    /// (`resolved_at` keeps the first one). `None` for a thread resolved before migration 0075.
    pub last_resolved_at: Option<String>,
    pub observed_working: bool,
    pub reported_at: Option<String>,
    pub reported_prompt_key: Option<String>,
    pub last_report: Option<String>,
    /// The latest push/progress note sent with `ghostex coordinator note`.
    pub last_note: Option<String>,
    /// When `last_note` was recorded.
    pub last_note_at: Option<String>,
    /// The start of a message its coordinator handed it that its transcript does not show yet.
    pub pending_message: Option<String>,
    /// When that message was sent.
    pub pending_message_at: Option<String>,
    /// That message's `sendRequestId`, when its sender gave one: what its confirmation names.
    pub pending_message_send_id: Option<String>,
    /// When closing its coordinator closed it too; restoring the coordinator restores it.
    pub closed_with_coordinator_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl ThreadRecord {
    pub fn key(&self) -> SessionKey {
        (self.project_id.clone(), self.session_id.clone())
    }

    pub fn coordinator_key(&self) -> SessionKey {
        (
            self.coordinator_project_id.clone(),
            self.coordinator_session_id.clone(),
        )
    }

    pub fn is_resolved(&self) -> bool {
        self.resolved_at.is_some()
    }

    /// When the thread was last marked done: the stamp a message must not predate to reopen it.
    pub fn close_stamp(&self) -> Option<&str> {
        self.last_resolved_at
            .as_deref()
            .or(self.resolved_at.as_deref())
    }
}

/// The session's runtime setting that says which coordinator started it (`start-thread`, `agents
/// create`): `{ coordinatorProjectId, coordinatorSessionId }`. A session the user made and a
/// coordinator adopted with `coordinator link` has none.
pub const STARTED_BY_COORDINATOR_KEY: &str = "startedByCoordinator";

/// Whether `session` was started by the coordinator `coordinator` (`STARTED_BY_COORDINATOR_KEY`).
pub fn started_by_coordinator(session: &Value, coordinator: &SessionKey) -> bool {
    session
        .pointer(&format!("/runtimeSettings/{STARTED_BY_COORDINATOR_KEY}"))
        .is_some_and(|started| {
            started.get("coordinatorProjectId").and_then(Value::as_str)
                == Some(coordinator.0.as_str())
                && started.get("coordinatorSessionId").and_then(Value::as_str)
                    == Some(coordinator.1.as_str())
        })
}

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite coordinator error: {error}"),
    }
}

pub(super) fn parse_memory_with_max(text: &str) -> (Vec<CoordinatorMemoryNote>, u64) {
    let now = now_iso();
    let current_version = crate::constants::GXSERVER_VERSION;
    let raw_entries = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut max_num: u64 = 0;
    for entry in &raw_entries {
        if let Some(num) = entry
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .and_then(|s| s.to_ascii_uppercase().strip_prefix('M').map(str::to_string))
            .and_then(|n| n.parse::<u64>().ok())
        {
            max_num = max_num.max(num);
        }
    }
    let mut notes = Vec::with_capacity(raw_entries.len());
    for entry in &raw_entries {
        let Some(text) = entry.get("text").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let id = match entry
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(existing) => existing.to_ascii_uppercase(),
            None => {
                max_num = max_num.saturating_add(1).max(1);
                format!("M{max_num}")
            }
        };
        let note = CoordinatorMemoryNote {
            id,
            text: text.to_string(),
            created_at: entry
                .get("createdAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            until: entry
                .get("until")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            for_release: entry
                .get("forRelease")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        };
        if !note.is_expired(&now, current_version) {
            notes.push(note);
        }
    }
    (notes, max_num)
}

pub(super) fn parse_memory(text: &str) -> Vec<CoordinatorMemoryNote> {
    parse_memory_with_max(text).0
}

pub(super) fn coordinator_from_row(row: &Row<'_>) -> rusqlite::Result<CoordinatorRecord> {
    let memory: String = row.get("memoryJson")?;
    Ok(CoordinatorRecord {
        project_id: row.get("projectId")?,
        session_id: row.get("sessionId")?,
        goal: row.get("goal")?,
        instructions: row.get("instructions")?,
        memory: parse_memory(&memory),
        created_at: row.get("createdAt")?,
        updated_at: row.get("updatedAt")?,
    })
}

pub(super) fn thread_from_row(row: &Row<'_>) -> rusqlite::Result<ThreadRecord> {
    Ok(ThreadRecord {
        project_id: row.get("projectId")?,
        session_id: row.get("sessionId")?,
        coordinator_project_id: row.get("coordinatorProjectId")?,
        coordinator_session_id: row.get("coordinatorSessionId")?,
        task: row.get("task")?,
        resolved_at: row.get("resolvedAt")?,
        last_resolved_at: row.get("lastResolvedAt")?,
        observed_working: row.get::<_, i64>("observedWorking")? == 1,
        reported_at: row.get("reportedAt")?,
        reported_prompt_key: row.get("reportedPromptKey")?,
        last_report: row.get("lastReport")?,
        last_note: row.get("lastNote")?,
        last_note_at: row.get("lastNoteAt")?,
        pending_message: row.get("pendingMessage")?,
        pending_message_at: row.get("pendingMessageAt")?,
        pending_message_send_id: row.get("pendingMessageSendId")?,
        closed_with_coordinator_at: row.get("closedWithCoordinatorAt")?,
        created_at: row.get("createdAt")?,
        updated_at: row.get("updatedAt")?,
    })
}

pub(super) const COORDINATOR_COLUMNS: &str =
    "projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt";
pub(super) const THREAD_COLUMNS: &str = "projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, resolvedAt, lastResolvedAt, observedWorking, reportedAt, reportedPromptKey, lastReport, lastNote, lastNoteAt, pendingMessage, pendingMessageAt, pendingMessageSendId, closedWithCoordinatorAt, createdAt, updatedAt";

/// For one row by its key: inside a write transaction its own query costs less than putting the
/// whole table in order again around the rows written so far.
pub(super) fn kept_outside_a_write<T: KeptTable>(db: &Connection) -> Option<Arc<T>> {
    (kept_rows::view(db) == Some(View::Latest))
        .then(|| kept::<T>(db))
        .flatten()
}

pub fn read_coordinator(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Option<CoordinatorRecord>, DomainStateError> {
    if let Some(kept) = kept_outside_a_write::<KeptCoordinators>(db) {
        return Ok(kept.get(project_id, session_id));
    }
    db.query_row(
        &format!(
            "SELECT {COORDINATOR_COLUMNS} FROM coordinators WHERE projectId = ?1 AND sessionId = ?2"
        ),
        params![project_id, session_id],
        coordinator_from_row,
    )
    .optional()
    .map_err(sql_error)
}

/// Lightweight list of all coordinators with their session's stored `lifecycleState` (`None` if
/// the session row no longer exists). Avoids reading `goal`, `instructions`, and `memoryJson` on
/// every supervisor tick.
pub fn list_coordinator_keys_with_lifecycle(
    db: &Connection,
) -> Result<Vec<CoordinatorKeyLifecycle>, DomainStateError> {
    // The coordinators first: the chat of one that is there was there before it.
    let keys = match kept::<KeptCoordinators>(db) {
        Some(kept) => kept.keys(),
        None => list_coordinators(db)?
            .into_iter()
            .map(|coordinator| (coordinator.project_id, coordinator.session_id))
            .collect(),
    };
    let chats = session_marks(db).map_err(sql_error)?;
    let coordinating: HashSet<(&str, &str)> = keys
        .iter()
        .map(|(project_id, session_id)| (project_id.as_str(), session_id.as_str()))
        .collect();
    let lifecycles: HashMap<(&str, &str), &str> = chats
        .iter()
        .map(|chat| {
            let key = (chat.project_id.as_str(), chat.session_id.as_str());
            (key, chat.lifecycle.as_str())
        })
        .filter(|(key, _)| coordinating.contains(key))
        .collect();
    let listed = keys
        .iter()
        .map(|key| CoordinatorKeyLifecycle {
            key: key.clone(),
            lifecycle_state: lifecycles
                .get(&(key.0.as_str(), key.1.as_str()))
                .map(|lifecycle| lifecycle.to_string()),
        })
        .collect();
    Ok(listed)
}

pub fn list_coordinators(db: &Connection) -> Result<Vec<CoordinatorRecord>, DomainStateError> {
    if let Some(kept) = kept::<KeptCoordinators>(db) {
        return Ok(kept.list());
    }
    let mut statement = db
        .prepare(&format!(
            "SELECT {COORDINATOR_COLUMNS} FROM coordinators ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], coordinator_from_row)
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

pub fn insert_coordinator(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    goal: &str,
    instructions: &str,
) -> Result<(), DomainStateError> {
    let timestamp = now_iso();
    db.execute(
        r#"
        INSERT INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt)
        VALUES (?1, ?2, ?3, ?4, '[]', ?5, ?5)
        ON CONFLICT(projectId, sessionId) DO UPDATE SET
          goal = excluded.goal,
          instructions = excluded.instructions,
          updatedAt = excluded.updatedAt
        "#,
        params![project_id, session_id, goal, instructions, timestamp],
    )
    .map_err(sql_error)?;
    Ok(())
}

pub fn write_coordinator(
    db: &Connection,
    record: &CoordinatorRecord,
) -> Result<(), DomainStateError> {
    let coord_key = record.key();
    let high_water =
        stored_memory_json_max_id(db, &coord_key).max(max_memory_note_id(&record.memory));
    record_memory_high_water(db, &coord_key, high_water);
    db.execute(
        r#"
        UPDATE coordinators
        SET goal = ?3, instructions = ?4, memoryJson = ?5, updatedAt = ?6
        WHERE projectId = ?1 AND sessionId = ?2
        "#,
        params![
            record.project_id,
            record.session_id,
            record.goal,
            record.instructions,
            record.memory_value().to_string(),
            now_iso()
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

pub fn read_thread(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<Option<ThreadRecord>, DomainStateError> {
    if let Some(kept) = kept_outside_a_write::<KeptThreads>(db) {
        let key = (project_id.to_string(), session_id.to_string());
        return Ok(kept.by_key.get(&key).map(|thread| (**thread).clone()));
    }
    db.query_row(
        &format!(
            "SELECT {THREAD_COLUMNS} FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2"
        ),
        params![project_id, session_id],
        thread_from_row,
    )
    .optional()
    .map_err(sql_error)
}

pub fn list_threads(db: &Connection) -> Result<Vec<ThreadRecord>, DomainStateError> {
    let mut statement = db
        .prepare(&format!(
            "SELECT {THREAD_COLUMNS} FROM coordinator_threads ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], thread_from_row)
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// The threads that are not resolved, oldest first: the ones the supervisor watches.
pub fn list_open_threads(db: &Connection) -> Result<Vec<ThreadRecord>, DomainStateError> {
    if let Some(kept) = kept::<KeptThreads>(db) {
        return Ok(kept
            .open
            .iter()
            .map(|(_, thread)| (**thread).clone())
            .collect());
    }
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT {THREAD_COLUMNS} FROM coordinator_threads WHERE resolvedAt IS NULL ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], thread_from_row)
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// The sessions of a coordinator's threads, oldest thread first.
pub(crate) fn list_thread_keys_for(
    db: &Connection,
    coordinator: &SessionKey,
) -> rusqlite::Result<Vec<SessionKey>> {
    if let Some(kept) = kept::<KeptThreads>(db) {
        let threads = kept.by_coordinator.get(coordinator).into_iter().flatten();
        return Ok(threads
            .map(|(_, thread)| (thread.project_id.clone(), thread.session_id.clone()))
            .collect());
    }
    db.prepare_cached(
        "SELECT projectId, sessionId FROM coordinator_threads \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 ORDER BY createdAt",
    )?
    .query_map([&coordinator.0, &coordinator.1], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?
    .collect()
}

pub fn list_threads_for(
    db: &Connection,
    coordinator_project_id: &str,
    coordinator_session_id: &str,
) -> Result<Vec<ThreadRecord>, DomainStateError> {
    if let Some(kept) = kept::<KeptThreads>(db) {
        let key = (
            coordinator_project_id.to_string(),
            coordinator_session_id.to_string(),
        );
        let threads = kept.by_coordinator.get(&key).into_iter().flatten();
        return Ok(threads.map(|(_, thread)| (**thread).clone()).collect());
    }
    let mut statement = db
        .prepare(&format!(
            "SELECT {THREAD_COLUMNS} FROM coordinator_threads WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map(
            params![coordinator_project_id, coordinator_session_id],
            thread_from_row,
        )
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// Unresolved threads of one coordinator, oldest first (WK-3: keeps `readCoordinator` fast by
/// omitting hundreds of historical resolved threads unless explicitly requested).
pub fn list_open_threads_for(
    db: &Connection,
    coordinator_project_id: &str,
    coordinator_session_id: &str,
) -> Result<Vec<ThreadRecord>, DomainStateError> {
    if let Some(kept) = kept::<KeptThreads>(db) {
        let key = (
            coordinator_project_id.to_string(),
            coordinator_session_id.to_string(),
        );
        let threads = kept.by_coordinator.get(&key).into_iter().flatten();
        return Ok(threads
            .filter(|(_, thread)| !thread.is_resolved())
            .map(|(_, thread)| (**thread).clone())
            .collect());
    }
    let mut statement = db
        .prepare_cached(&format!(
            "SELECT {THREAD_COLUMNS} FROM coordinator_threads WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND resolvedAt IS NULL ORDER BY createdAt"
        ))
        .map_err(sql_error)?;
    let rows = statement
        .query_map(
            params![coordinator_project_id, coordinator_session_id],
            thread_from_row,
        )
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    Ok(rows)
}

/// Count of resolved threads of one coordinator (WK-3).
pub fn count_resolved_threads_for(
    db: &Connection,
    coordinator_project_id: &str,
    coordinator_session_id: &str,
) -> Result<usize, DomainStateError> {
    if let Some(kept) = kept::<KeptThreads>(db) {
        let key = (
            coordinator_project_id.to_string(),
            coordinator_session_id.to_string(),
        );
        return Ok(kept.by_coordinator.get(&key).map_or(0, |threads| {
            threads.iter().filter(|(_, t)| t.is_resolved()).count()
        }));
    }
    let count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM coordinator_threads WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND resolvedAt IS NOT NULL",
            params![coordinator_project_id, coordinator_session_id],
            |row| row.get(0),
        )
        .map_err(sql_error)?;
    Ok(count.max(0) as usize)
}

/// Links a session to a coordinator. A session already linked to the same coordinator keeps its
/// history (and gets the task only when it had none); linking it to another coordinator moves it
/// and reopens it. A session linked without a task was adopted as it is, so it counts as having
/// run already rather than as starting.
pub fn link_thread(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    coordinator_project_id: &str,
    coordinator_session_id: &str,
    task: &str,
) -> Result<(), DomainStateError> {
    let timestamp = now_iso();
    db.execute(
        r#"
        INSERT INTO coordinator_threads (
          projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task,
          resolvedAt, observedWorking, reportedAt, reportedPromptKey, lastReport, createdAt, updatedAt
        )
        VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0, CASE WHEN ?5 = '' THEN ?6 ELSE NULL END, NULL, NULL, ?6, ?6)
        ON CONFLICT(projectId, sessionId) DO UPDATE SET
          task = CASE WHEN coordinator_threads.task = '' THEN excluded.task ELSE coordinator_threads.task END,
          resolvedAt = CASE
            WHEN coordinator_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_threads.resolvedAt ELSE NULL END,
          closedWithCoordinatorAt = CASE
            WHEN coordinator_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_threads.closedWithCoordinatorAt ELSE NULL END,
          reportedPromptKey = CASE
            WHEN coordinator_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_threads.reportedPromptKey ELSE NULL END,
          pendingMessage = CASE
            WHEN coordinator_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_threads.pendingMessage ELSE NULL END,
          pendingMessageAt = CASE
            WHEN coordinator_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_threads.pendingMessageAt ELSE NULL END,
          pendingMessageSendId = CASE
            WHEN coordinator_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_threads.pendingMessageSendId ELSE NULL END,
          idleReportedRounds = CASE
            WHEN coordinator_threads.coordinatorProjectId = excluded.coordinatorProjectId
             AND coordinator_threads.coordinatorSessionId = excluded.coordinatorSessionId
            THEN coordinator_threads.idleReportedRounds ELSE 0 END,
          coordinatorProjectId = excluded.coordinatorProjectId,
          coordinatorSessionId = excluded.coordinatorSessionId,
          updatedAt = excluded.updatedAt
        "#,
        params![
            project_id,
            session_id,
            coordinator_project_id,
            coordinator_session_id,
            task,
            timestamp
        ],
    )
    .map_err(sql_error)?;
    note_coordinator_threads_written();
    // The previous owner knows this thread, but the new owner may have cached
    // its list before the thread existed.
    crate::session_chat_resources::invalidate_session(project_id, session_id);
    crate::session_chat_resources::invalidate_session(
        coordinator_project_id,
        coordinator_session_id,
    );
    Ok(())
}

/// Removes a session's thread record, so it is an ordinary session again. Returns whether a record
/// existed.
pub fn unlink_thread(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<bool, DomainStateError> {
    let removed = db
        .execute(
            "DELETE FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2",
            params![project_id, session_id],
        )
        .map_err(sql_error)?;
    if removed > 0 {
        note_coordinator_threads_written();
        crate::session_chat_resources::invalidate_session(project_id, session_id);
    }
    Ok(removed > 0)
}

pub fn set_thread_resolved(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    resolved: bool,
) -> Result<bool, DomainStateError> {
    let timestamp = now_iso();
    let changed = db
        .execute(
            r#"
            UPDATE coordinator_threads
            SET resolvedAt = CASE WHEN ?3 THEN COALESCE(resolvedAt, ?4) ELSE NULL END,
                lastResolvedAt = CASE WHEN ?3 THEN ?4 ELSE lastResolvedAt END,
                observedWorking = CASE WHEN ?3 THEN 0 ELSE observedWorking END,
                updatedAt = ?4
            WHERE projectId = ?1 AND sessionId = ?2
            "#,
            params![project_id, session_id, resolved, timestamp],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(changed > 0)
}

pub fn set_thread_observed_working(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET observedWorking = 1, updatedAt = ?3
        WHERE projectId = ?1 AND sessionId = ?2 AND observedWorking = 0
        "#,
            params![project_id, session_id, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
        let coordinator = db.query_row(
            "SELECT coordinatorProjectId, coordinatorSessionId FROM coordinator_threads WHERE projectId = ?1 AND sessionId = ?2",
            params![project_id, session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        );
        if let Ok(coordinator) = coordinator {
            super::workers_run::owe_all_done(db, &coordinator, true);
        }
    }
    Ok(())
}

/// Forgets that the thread was seen working, without a report: after its session stopped
/// unexpectedly and was restarted (session_self_heal.rs), its cut-off turn is not a finished one.
pub fn clear_thread_observed_working(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET observedWorking = 0, updatedAt = ?3
        WHERE projectId = ?1 AND sessionId = ?2 AND observedWorking = 1
        "#,
            params![project_id, session_id, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(())
}

/// Forgets that the thread was seen working when no turn ended since its last report (GitHub #748,
/// CDXC in notification_feed/body.rs), only while that report (`reported_at`) is still its newest:
/// a report recorded meanwhile is never undone.
pub fn clear_thread_observed_working_since_report(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    reported_at: Option<&str>,
) -> Result<(), DomainStateError> {
    let Some(reported_at) = reported_at else {
        return Ok(());
    };
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET observedWorking = 0, updatedAt = ?4
        WHERE projectId = ?1 AND sessionId = ?2 AND observedWorking = 1 AND reportedAt = ?3
        "#,
            params![project_id, session_id, reported_at, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(())
}

/// Records a delivered report: the finished turn (clears `observedWorking` and keeps the start of
/// the report) or the question that was relayed (its key, so it is relayed once).
pub fn record_thread_report(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    finished_report: Option<&str>,
    prompt_key: Option<&str>,
) -> Result<(), DomainStateError> {
    record_thread_report_at(
        db,
        project_id,
        session_id,
        finished_report,
        prompt_key,
        None,
    )
}

/// [`record_thread_report`] for a finished turn whose replies count as reported only up to
/// `reported_at`: one written after that is still news for the next report.
pub fn record_thread_report_at(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    finished_report: Option<&str>,
    prompt_key: Option<&str>,
    reported_at: Option<&str>,
) -> Result<(), DomainStateError> {
    let timestamp = now_iso();
    let changed = match finished_report {
        Some(report) => {
            let excerpt: String = report
                .chars()
                .take(COORDINATOR_THREAD_REPORT_EXCERPT_MAX_CHARS)
                .collect();
            db.execute(
                r#"
                UPDATE coordinator_threads
                SET observedWorking = 0, reportedAt = ?3, lastReport = ?4, reportedPromptKey = NULL, updatedAt = ?5
                WHERE projectId = ?1 AND sessionId = ?2
                "#,
                params![
                    project_id,
                    session_id,
                    reported_at.unwrap_or(&timestamp),
                    excerpt,
                    timestamp
                ],
            )
            .map_err(sql_error)?
        }
        None => db
            .execute(
                r#"
                UPDATE coordinator_threads
                SET reportedPromptKey = ?3, updatedAt = ?4
                WHERE projectId = ?1 AND sessionId = ?2
                "#,
                params![project_id, session_id, prompt_key, timestamp],
            )
            .map_err(sql_error)?,
    };
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(())
}

/// Records the latest push/progress note a thread sent with `ghostex coordinator note`, returning
/// its RFC 3339 timestamp.
pub fn record_thread_note(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    note: &str,
) -> Result<String, DomainStateError> {
    let timestamp = now_iso();
    let excerpt: String = note
        .chars()
        .take(COORDINATOR_THREAD_NOTE_MAX_CHARS)
        .collect();
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET lastNote = ?3, lastNoteAt = ?4, updatedAt = ?4
        WHERE projectId = ?1 AND sessionId = ?2
        "#,
            params![project_id, session_id, excerpt, timestamp],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(timestamp)
}

/// Watches a message handed to the thread until its transcript records it; a newer message
/// replaces the one being watched. `send_id` is the message's `sendRequestId`, when known.
pub fn set_thread_pending_message(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    excerpt: &str,
    sent_at: &str,
    send_id: Option<&str>,
) -> Result<(), DomainStateError> {
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET pendingMessage = ?3, pendingMessageAt = ?4, pendingMessageSendId = ?6, updatedAt = ?5
        WHERE projectId = ?1 AND sessionId = ?2
        "#,
            params![project_id, session_id, excerpt, sent_at, now_iso(), send_id],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(())
}

/// Stops watching whatever message the thread has pending: its sender saw it arrive.
pub fn drop_thread_pending_message(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Result<(), DomainStateError> {
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET pendingMessage = NULL, pendingMessageAt = NULL, pendingMessageSendId = NULL, updatedAt = ?3
        WHERE projectId = ?1 AND sessionId = ?2 AND pendingMessageAt IS NOT NULL
        "#,
            params![project_id, session_id, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(())
}

/// The watched message's sender saw it arrive: stops the watch if the watched message is the one
/// sent with `send_id`, first marking the thread seen working when it is open and has not been
/// reported on since that message was sent (a reply too fast for a supervisor tick to see is
/// reported through that mark). One conditional update, so a newer message watched meanwhile, or
/// a report recorded meanwhile, is never overwritten. Returns whether it matched.
///
/// CDXC:Coordinators 2026-11-10 WHY:
/// The confirmation used to drop whatever watch the thread had, without marking it seen working, so a reply too fast for a supervisor tick lost its report, and an older message's confirmation (a retried send) dropped a newer message's watch. It now names the send (`sendRequestId`) and changes only the watch of that send; a confirmation without one (an older CLI) changes nothing and the supervisor's own transcript check settles the watch. A matching start of the text is no identity: two messages can begin alike, or repeat.
pub fn acknowledge_thread_pending_message(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    send_id: &str,
) -> Result<bool, DomainStateError> {
    let changed = db
        .execute(
            r#"
            UPDATE coordinator_threads
            SET observedWorking = CASE
                  WHEN resolvedAt IS NULL AND (reportedAt IS NULL OR reportedAt < pendingMessageAt)
                  THEN 1 ELSE observedWorking END,
                pendingMessage = NULL, pendingMessageAt = NULL, pendingMessageSendId = NULL,
                updatedAt = ?4
            WHERE projectId = ?1 AND sessionId = ?2 AND pendingMessageSendId = ?3
            "#,
            params![project_id, session_id, send_id, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(changed > 0)
}

/// The watched message sent at `sent_at` showed up in the thread's transcript: marks the thread
/// seen working (so a turn too short for a tick to see is still reported), only while it is open
/// and has not been reported on since that message was sent. One conditional update, so a report
/// recorded meanwhile is never undone.
///
/// CDXC:Coordinators 2026-11-11 FIX:
/// GitHub #554 (a comment of its author's): the supervisor's transcript check set `observedWorking` whenever it found the message, also after the turn it started had been reported, so the next tick reported that turn a second time (or said its final message could not be read). It now changes the mark under the same rule as the sender's confirmation (`acknowledge_thread_pending_message`).
pub fn mark_thread_working_for_message(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    sent_at: &str,
) -> Result<(), DomainStateError> {
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET observedWorking = 1, updatedAt = ?4
        WHERE projectId = ?1 AND sessionId = ?2 AND observedWorking = 0
          AND resolvedAt IS NULL AND (reportedAt IS NULL OR reportedAt < ?3)
        "#,
            params![project_id, session_id, sent_at, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(())
}

/// Stops watching the message sent at `sent_at`; a newer one sent meanwhile stays watched.
pub fn clear_thread_pending_message(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    sent_at: &str,
) -> Result<(), DomainStateError> {
    let changed = db
        .execute(
            r#"
        UPDATE coordinator_threads
        SET pendingMessage = NULL, pendingMessageAt = NULL, pendingMessageSendId = NULL, updatedAt = ?4
        WHERE projectId = ?1 AND sessionId = ?2 AND pendingMessageAt = ?3
        "#,
            params![project_id, session_id, sent_at, now_iso()],
        )
        .map_err(sql_error)?;
    if changed > 0 {
        note_coordinator_threads_written();
    }
    Ok(())
}

#[cfg(test)]
mod memory_id_tests {
    use super::*;

    fn test_db() -> Connection {
        let conn = Connection::open_in_memory().expect("sqlite");
        conn.execute_batch(
            "CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL, updatedAt TEXT NOT NULL);
             CREATE TABLE coordinators (
               projectId TEXT NOT NULL,
               sessionId TEXT NOT NULL,
               goal TEXT NOT NULL DEFAULT '',
               instructions TEXT NOT NULL DEFAULT '',
               memoryJson TEXT NOT NULL DEFAULT '[]',
               createdAt TEXT NOT NULL DEFAULT '',
               updatedAt TEXT NOT NULL DEFAULT '',
               PRIMARY KEY (projectId, sessionId)
             );",
        )
        .unwrap();
        conn
    }

    fn note(id: &str, text: &str) -> CoordinatorMemoryNote {
        CoordinatorMemoryNote {
            id: id.to_string(),
            text: text.to_string(),
            created_at: String::new(),
            until: None,
            for_release: None,
        }
    }

    #[test]
    fn bare_number_resolves_stable_id_instead_of_position() {
        let notes = vec![
            note("M1", "first"),
            note("M3", "third"),
            note("M4", "fourth"),
            note("M5", "fifth"),
        ];
        assert_eq!(resolve_memory_selector(&notes, "3"), Some(1));
        assert_eq!(resolve_memory_selector(&notes, "4"), Some(2));
        assert_eq!(resolve_memory_selector(&notes, "2"), None);
        assert_eq!(resolve_memory_selector(&notes, "m3"), Some(1));

        let shared = vec![note("PM1", "s1"), note("PM3", "s3")];
        assert_eq!(resolve_memory_selector(&shared, "3"), Some(1));
        assert_eq!(resolve_memory_selector(&shared, "2"), None);
        assert_eq!(resolve_memory_selector(&shared, "pm3"), Some(1));

        let legacy = vec![note("", "a"), note("", "b")];
        assert_eq!(resolve_memory_selector(&legacy, "2"), Some(1));
    }

    #[test]
    fn forgotten_or_expired_last_legacy_note_id_is_never_reused() {
        let db = test_db();
        let coord = ("P1".to_string(), "S1".to_string());
        // Pre-migration notes with no stored `id` fields and no `coordinatorMemoryNextId` metadata.
        let legacy_json = json!([
            {"text": "n1", "createdAt": "2026-12-01T00:00:00Z"},
            {"text": "n2", "createdAt": "2026-12-01T00:00:00Z"},
            {"text": "n3", "createdAt": "2026-12-01T00:00:00Z"},
            {"text": "n4", "createdAt": "2026-12-01T00:00:00Z"},
            {"text": "n5", "createdAt": "2026-12-01T00:00:00Z"}
        ])
        .to_string();
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, memoryJson) VALUES (?1, ?2, ?3)",
            params![&coord.0, &coord.1, &legacy_json],
        )
        .unwrap();

        // Forget M5 and persist.
        let mut rec = read_coordinator(&db, &coord.0, &coord.1).unwrap().unwrap();
        assert_eq!(rec.memory.len(), 5);
        assert_eq!(rec.memory[4].id, "M5");
        rec.memory.pop();
        write_coordinator(&db, &rec).unwrap();

        // Allocating the next note ID must issue M6, never M5 again.
        let next = allocate_memory_note_id(&db, &coord, &rec.memory);
        assert_eq!(next, "M6");

        // Now test an expired last note on another coordinator with no prior metadata.
        let coord2 = ("P1".to_string(), "S2".to_string());
        let expired_json = json!([
            {"id": "M1", "text": "keep", "createdAt": "2026-12-01T00:00:00Z"},
            {"id": "M5", "text": "expired", "createdAt": "2026-12-01T00:00:00Z", "until": "2020-01-01"}
        ])
        .to_string();
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, memoryJson) VALUES (?1, ?2, ?3)",
            params![&coord2.0, &coord2.1, &expired_json],
        )
        .unwrap();
        let rec2 = read_coordinator(&db, &coord2.0, &coord2.1)
            .unwrap()
            .unwrap();
        assert_eq!(rec2.memory.len(), 1); // M5 expired in read_coordinator
                                          // Even before writing, allocate_memory_note_id checks stored memoryJson and yields M6.
        let next2 = allocate_memory_note_id(&db, &coord2, &rec2.memory);
        assert_eq!(next2, "M6");
    }
}
