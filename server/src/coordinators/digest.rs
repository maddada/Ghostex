//! Passive coordinator event digest, worker thread turn self-action tracking, and forwarded
//! thread-ask echo suppression (Coordinators v2).
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! Worker push notes (`ghostex coordinator note`), worker self-managed work-item updates
//! (`item now/step/wait/done`), directly published worker Live pages, and user answers routed
//! straight back to a live worker thread should not wake an idle coordinator. Each event is kept
//! here as a one-line summary and delivered inside `<ghostex-system>` on the coordinator's next
//! natural wake-up (`session_chat_queue_runtime/send.rs`), the same passive pattern used by
//! `session_chat_dismissed.rs`.
//!
//! ## Lock order & rollback safety
//!
//! Global coordinator write lock order:
//! `session_needs_you::write_lock() -> presentation_event_sequence -> SQLite BEGIN IMMEDIATE`.
//!
//! - `coordinatorDigest:*` and `coordinatorUnlinkedPages:*` live solely in SQLite `metadata` (no
//!   parallel in-memory shadow state) and serialize read-modify-write via
//!   [`super::playbook::in_write_transaction`] (SQLite `BEGIN IMMEDIATE`, joining an active
//!   caller transaction when `!db.is_autocommit()`), matching `left_over_points.rs` and
//!   `playbook/guide_reads.rs`. Avoid process-global mutexes around SQLite I/O here: holding a
//!   Rust `Mutex` across SQLite writes inverts with `transfer_coordinator_digests`, which runs
//!   inside handoff / Chief `BEGIN IMMEDIATE` transactions.
//! - Because all transfer writes run inside SQLite's transaction with no in-memory mirror, a
//!   rolled-back handoff or Chief transaction leaves source and destination digest state intact.
//! - Pure in-memory leaf locks in this module (`self_actions_store()`, `forwarded_echoes()`)
//!   never touch SQLite or take any other lock while held.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::playbook::in_write_transaction;
use super::records::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError;

const DIGEST_KEY_PREFIX: &str = "coordinatorDigest";
const DIGEST_MAX_LINES: usize = 40;
/// Raised from 240 to 420 so direct page-answer digests can carry compact `Qtag: pick` summaries
/// without truncating them mid-pair (CDXC:Coordinators 2026-12-09, W151 Q1061 A).
const DIGEST_LINE_MAX_CHARS: usize = 420;
const UNLINKED_PAGES_KEY_PREFIX: &str = "coordinatorUnlinkedPages";
const UNLINKED_PAGES_MAX: usize = 25;
const UNLINKED_PAGE_TTL_SECS: i64 = 24 * 3600;
const UNLINKED_THREAD_TITLE_MAX_CHARS: usize = 50;
const UNLINKED_PAGE_TITLE_MAX_CHARS: usize = 90;
const SELF_ACTION_TTL_MS: i64 = 6 * 3600 * 1_000;
/// Keep a consumed `item done` self-action remembered briefly so a thread's short wrap-up turn
/// ("nothing to push", "branch deleted") does not wake its v2 coordinator right after finishing
/// (`Q1095 persist-self-actions`).
const RECENT_DONE_TTL_MS: i64 = 15 * 60 * 1_000;
const SELF_ACTIONS_METADATA_KEY: &str = "coordinators.threadSelfActions.v1";
const FORWARDED_ECHO_TTL: Duration = Duration::from_secs(120);

fn digest_key(coordinator: &SessionKey) -> String {
    format!("{DIGEST_KEY_PREFIX}:{}:{}", coordinator.0, coordinator.1)
}

fn clean_line(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe = super::thread_words(&collapsed);
    let mut out = String::new();
    for (idx, ch) in safe.chars().enumerate() {
        if idx >= DIGEST_LINE_MAX_CHARS {
            out.push('\u{2026}');
            break;
        }
        out.push(ch);
    }
    out
}

fn read_lines(db: &Connection, coordinator: &SessionKey) -> Result<Vec<String>, DomainStateError> {
    Ok(db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [digest_key(coordinator)],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .unwrap_or_default())
}

fn write_lines(
    db: &Connection,
    coordinator: &SessionKey,
    lines: &[String],
) -> Result<(), DomainStateError> {
    let key = digest_key(coordinator);
    if lines.is_empty() {
        db.execute("DELETE FROM metadata WHERE key = ?1", [key])
    } else {
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                key,
                serde_json::to_string(lines).unwrap_or_else(|_| "[]".to_string()),
                now_iso()
            ],
        )
    }
    .map(|_| ())
    .map_err(sql_error)
}

fn transfer_digest_lines(
    db: &Connection,
    source: &SessionKey,
    dest: &SessionKey,
    dry_run: bool,
) -> Result<usize, DomainStateError> {
    let src_lines = read_lines(db, source)?;
    if src_lines.is_empty() {
        return Ok(0);
    }
    let mut dst_lines = read_lines(db, dest)?;
    let mut added = 0usize;
    for line in src_lines {
        if !dst_lines.contains(&line) {
            dst_lines.push(line);
            added += 1;
        }
    }
    if dst_lines.len() > DIGEST_MAX_LINES {
        let drop = dst_lines.len() - DIGEST_MAX_LINES;
        dst_lines.drain(0..drop);
    }
    if !dry_run {
        write_lines(db, dest, &dst_lines)?;
        write_lines(db, source, &[])?;
    }
    Ok(added)
}

fn transfer_unlinked_pages(
    db: &Connection,
    source: &SessionKey,
    dest: &SessionKey,
    dry_run: bool,
) -> Result<usize, DomainStateError> {
    if super::v2_rollout::is_coordinator_v2(db, dest) {
        return Ok(0);
    }
    let src_pages = read_unlinked_pages(db, source)?;
    if src_pages.is_empty() {
        return Ok(0);
    }
    let mut dst_pages = read_unlinked_pages(db, dest)?;
    let mut added = 0usize;
    for page in src_pages {
        if !dst_pages
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(&page.id))
        {
            dst_pages.push(page);
            added += 1;
        }
    }
    if dst_pages.len() > UNLINKED_PAGES_MAX {
        let drop = dst_pages.len() - UNLINKED_PAGES_MAX;
        dst_pages.drain(0..drop);
    }
    if !dry_run {
        write_unlinked_pages(db, dest, &dst_pages)?;
        write_unlinked_pages(db, source, &[])?;
    }
    Ok(added)
}

/// Moves unconsumed passive digest lines, finished workers' open points (left_over_points.rs) and
/// unlinked Live page reminders from `source` to `dest` without duplicating identical lines or
/// page IDs. Returns `(digest_lines_moved, unlinked_pages_moved)`.
///
/// When `dry_run` is false, executes inside SQLite `BEGIN IMMEDIATE` (or joins the caller's active
/// write transaction via [`in_write_transaction`]) so concurrent digest writes serialize cleanly
/// without ABBA lock inversion and transaction rollback leaves source/dest unchanged.
pub fn transfer_coordinator_digests(
    db: &Connection,
    source: &SessionKey,
    dest: &SessionKey,
    dry_run: bool,
) -> (usize, usize) {
    if source == dest {
        return (0, 0);
    }
    if dry_run {
        let digest_moved = transfer_digest_lines(db, source, dest, true).unwrap_or(0);
        let pages_moved = transfer_unlinked_pages(db, source, dest, true).unwrap_or(0);
        return (digest_moved, pages_moved);
    }
    in_write_transaction(db, |db| {
        super::move_left_over_points(db, source, dest);
        let digest_moved = transfer_digest_lines(db, source, dest, false)?;
        let pages_moved = transfer_unlinked_pages(db, source, dest, false)?;
        Ok((digest_moved, pages_moved))
    })
    .unwrap_or((0, 0))
}

/// Appends one passive summary line for `coordinator`, never waking it. Delivered inside
/// `<ghostex-system>` with the coordinator's next message.
pub fn record_coordinator_digest(db: &Connection, coordinator: &SessionKey, line: &str) {
    let line = clean_line(line);
    if line.is_empty() {
        return;
    }
    let _ = in_write_transaction(db, |db| {
        let mut lines = read_lines(db, coordinator)?;
        if lines.last().is_some_and(|last| last == &line) {
            return Ok(());
        }
        lines.push(line);
        if lines.len() > DIGEST_MAX_LINES {
            lines.drain(..lines.len() - DIGEST_MAX_LINES);
        }
        write_lines(db, coordinator, &lines)
    });
}

/// Undelivered passive digest lines for `coordinator`, oldest first.
pub fn untold_coordinator_digest(db: &Connection, coordinator: &SessionKey) -> Vec<String> {
    read_lines(db, coordinator).unwrap_or_default()
}

/// Removes `told` lines once their `<ghostex-system>` block has been delivered.
pub fn forget_coordinator_digest(db: &Connection, coordinator: &SessionKey, told: &[String]) {
    if told.is_empty() {
        return;
    }
    let _ = in_write_transaction(db, |db| {
        let mut lines = read_lines(db, coordinator)?;
        if lines.is_empty() {
            return Ok(());
        }
        let before = lines.len();
        let mut remaining_to_drop = told.to_vec();
        lines.retain(|line| {
            if let Some(pos) = remaining_to_drop.iter().position(|t| t == line) {
                remaining_to_drop.remove(pos);
                false
            } else {
                true
            }
        });
        if lines.len() != before {
            write_lines(db, coordinator, &lines)?;
        }
        Ok(())
    });
}

/// Maximum passive digest lines included on the first message right after compaction so up to 40
/// stale auto-handled lines do not pile onto fresh rules and memory (CDXC:Coordinators 2026-12-27
/// Q1139 RT-3).
pub const POST_COMPACT_DIGEST_MAX_LINES: usize = 8;

/// Formats passive digest lines into one compact block for `<ghostex-system>`.
pub fn format_coordinator_digest(lines: &[String]) -> Option<String> {
    if lines.is_empty() {
        return None;
    }
    let mut out = String::from("Handled automatically since your last turn (no action needed):");
    for line in lines {
        out.push_str("\n- ");
        out.push_str(line);
    }
    Some(out)
}

/// Formats passive digest lines capped to the newest `max_lines` entries, noting how many older
/// auto-handled lines were omitted when the queue exceeds the cap.
pub fn format_coordinator_digest_capped(lines: &[String], max_lines: usize) -> Option<String> {
    if lines.is_empty() {
        return None;
    }
    if lines.len() <= max_lines {
        return format_coordinator_digest(lines);
    }
    let omitted = lines.len() - max_lines;
    let tail = &lines[omitted..];
    let mut out = String::from("Handled automatically since your last turn (no action needed):");
    out.push_str(&format!(
        "\n- ({omitted} earlier auto-handled updates omitted after compaction)"
    ));
    for line in tail {
        out.push_str("\n- ");
        out.push_str(line);
    }
    Some(out)
}

/// One direct worker-published Live page waiting for the v2 coordinator to link in a chat reply.
///
/// CDXC:Coordinators 2026-12-09 DECISION (W151, Q1060):
/// Direct worker Live pages previously rode inside the one-shot "Handled automatically (no action
/// needed)" digest and disappeared as soon as any message was sent (even if compaction dropped the
/// note or a 240-char clip cut off the `/visual/<id>` URL). They now live here as a separate
/// sticky `<ghostex-system>` block that never wakes an idle coordinator, never clips the URL, and
/// clears only once an assistant reply cites the page id, the page is answered/seen/retired, a
/// same-file publish supersedes it, or 24 hours pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPageLink {
    pub id: String,
    pub title: String,
    pub thread_title: String,
    pub bucket: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requested: bool,
    pub recorded_at: String,
}

fn unlinked_pages_key(coordinator: &SessionKey) -> String {
    format!(
        "{UNLINKED_PAGES_KEY_PREFIX}:{}:{}",
        coordinator.0, coordinator.1
    )
}

fn clip_safe_label(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe = super::thread_words(&collapsed);
    let mut out = String::new();
    for (idx, ch) in safe.chars().enumerate() {
        if idx >= max_chars {
            out.push('\u{2026}');
            break;
        }
        out.push(ch);
    }
    out
}

fn read_unlinked_pages(
    db: &Connection,
    coordinator: &SessionKey,
) -> Result<Vec<PendingPageLink>, DomainStateError> {
    Ok(db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            [unlinked_pages_key(coordinator)],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(sql_error)?
        .and_then(|text| serde_json::from_str::<Vec<PendingPageLink>>(&text).ok())
        .unwrap_or_default())
}

fn write_unlinked_pages(
    db: &Connection,
    coordinator: &SessionKey,
    entries: &[PendingPageLink],
) -> Result<(), DomainStateError> {
    let key = unlinked_pages_key(coordinator);
    if entries.is_empty() {
        db.execute("DELETE FROM metadata WHERE key = ?1", [key])
    } else {
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                key,
                serde_json::to_string(entries).unwrap_or_else(|_| "[]".to_string()),
                now_iso()
            ],
        )
    }
    .map(|_| ())
    .map_err(sql_error)
}

/// Records a direct worker-published Live page as pending a `[Title](url)` link in `coordinator`'s
/// next chat reply, replacing any earlier entry with the same `id` or non-empty `source`.
pub fn record_unlinked_coordinator_page(
    db: &Connection,
    coordinator: &SessionKey,
    mut entry: PendingPageLink,
) {
    let id = entry.id.trim().to_ascii_lowercase();
    let url = entry.url.trim().to_string();
    if id.is_empty() || url.is_empty() {
        return;
    }
    entry.id = id.clone();
    entry.url = url;
    entry.title = clip_safe_label(&entry.title, UNLINKED_PAGE_TITLE_MAX_CHARS);
    if entry.title.is_empty() {
        entry.title = "Live page".to_string();
    }
    entry.thread_title = clip_safe_label(&entry.thread_title, UNLINKED_THREAD_TITLE_MAX_CHARS);
    entry.bucket = clip_safe_label(&entry.bucket, 64);
    entry.source = entry
        .source
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if entry.recorded_at.trim().is_empty() {
        entry.recorded_at = now_iso();
    }
    let _ = in_write_transaction(db, |db| {
        let mut entries = read_unlinked_pages(db, coordinator)?;
        entries.retain(|existing| {
            if existing.id.eq_ignore_ascii_case(&id) {
                return false;
            }
            if let (Some(new_src), Some(old_src)) =
                (entry.source.as_deref(), existing.source.as_deref())
            {
                if old_src == new_src {
                    return false;
                }
            }
            true
        });
        entries.push(entry);
        if entries.len() > UNLINKED_PAGES_MAX {
            entries.drain(..entries.len() - UNLINKED_PAGES_MAX);
        }
        write_unlinked_pages(db, coordinator, &entries)
    });
}

/// Removes `ids` from `coordinator`'s sticky unlinked Live pages list (called when a page is
/// retired, replaced, or answered directly).
pub fn forget_unlinked_coordinator_pages(
    db: &Connection,
    coordinator: &SessionKey,
    ids: &[String],
) {
    if ids.is_empty() {
        return;
    }
    let drop_set: HashSet<String> = ids
        .iter()
        .map(|id| id.trim().to_ascii_lowercase())
        .filter(|id| !id.is_empty())
        .collect();
    if drop_set.is_empty() {
        return;
    }
    let _ = in_write_transaction(db, |db| {
        let mut entries = read_unlinked_pages(db, coordinator)?;
        if entries.is_empty() {
            return Ok(());
        }
        let before = entries.len();
        entries.retain(|entry| !drop_set.contains(&entry.id.to_ascii_lowercase()));
        if entries.len() != before {
            write_unlinked_pages(db, coordinator, &entries)?;
        }
        Ok(())
    });
}

fn unlinked_page_expired(recorded_at: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
    chrono::DateTime::parse_from_rfc3339(recorded_at)
        .ok()
        .is_some_and(|at| {
            now.signed_duration_since(at.with_timezone(&chrono::Utc))
                .num_seconds()
                > UNLINKED_PAGE_TTL_SECS
        })
}

/// Returns active sticky unlinked worker Live pages for `coordinator`, pruning any that are
/// retired, answered, opened/dismissed/seen, superseded by a newer publish from the same source,
/// non-waiting in `session_chat_resources`, cited by `incoming_text` (e.g. page answers being
/// delivered right now), older than 24h, or (when `session` is provided) already cited by page id
/// in an assistant reply in the transcript.
///
/// CDXC:Coordinators 2026-12-12 DECISION (Q1114 `honest-digest-no-wake`):
/// Recheck settled/opened/superseded/already-cited page IDs right before appending the sticky
/// `Unlinked Live pages` prompt so stale queued prompts never nag for pages already handled.
fn prune_unlinked_pages_inner(
    gxserver_state_dir: &Path,
    db: &Connection,
    coordinator: &SessionKey,
    session: Option<&Value>,
    incoming_text: Option<&str>,
) -> Vec<PendingPageLink> {
    let entries = read_unlinked_pages(db, coordinator).unwrap_or_default();
    if entries.is_empty() {
        return Vec::new();
    }
    let resource_entries =
        crate::session_chat_resources::read_entries(db, &coordinator.0, &coordinator.1);
    let mut resource_status: HashMap<String, String> = HashMap::new();
    let mut newest_by_source: HashMap<String, (i64, String)> = HashMap::new();
    for entry in resource_entries
        .into_iter()
        .filter(|entry| entry.kind == "page" && entry.thread.is_none())
    {
        let lower_id = entry.id.to_ascii_lowercase();
        resource_status.insert(lower_id.clone(), entry.status);
        if let Some(src) = entry.source.as_deref().filter(|s| !s.trim().is_empty()) {
            let at = entry.at_ms.unwrap_or(0);
            let slot = newest_by_source
                .entry(src.to_string())
                .or_insert_with(|| (at, lower_id.clone()));
            if at > slot.0 || (at == slot.0 && lower_id != slot.1) {
                *slot = (at, lower_id);
            }
        }
    }
    let removed_ids: HashSet<String> = crate::session_chat_open_questions::read_removed_page_ids(
        db,
        &coordinator.0,
        &coordinator.1,
    )
    .into_iter()
    .map(|id| id.to_ascii_lowercase())
    .collect();
    let opened_ids: HashSet<String> = crate::session_chat_open_questions::read_opened_page_ids(
        db,
        &coordinator.0,
        &coordinator.1,
    )
    .into_iter()
    .map(|id| id.to_ascii_lowercase())
    .collect();
    let incoming_lower = incoming_text
        .map(|text| text.to_ascii_lowercase())
        .unwrap_or_default();
    let assistant_texts: Vec<String> = session
        .and_then(super::drift::transcript_tail)
        .map(|messages| {
            messages
                .iter()
                .filter(|message| {
                    !message.queued
                        && message.role == crate::session_chat::SessionChatRole::Assistant
                })
                .map(|message| super::drift::text_of(message).to_ascii_lowercase())
                .filter(|text| !text.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let now = chrono::Utc::now();
    let mut drop_ids: Vec<String> = Vec::new();
    let mut kept: Vec<PendingPageLink> = Vec::with_capacity(entries.len());
    for entry in entries {
        let lower_id = entry.id.to_ascii_lowercase();
        let superseded = entry.source.as_deref().is_some_and(|src| {
            newest_by_source
                .get(src)
                .is_some_and(|(_, newest_id)| newest_id != &lower_id)
        });
        let settled = crate::visual_pages::is_page_retired(gxserver_state_dir, &entry.id)
            || crate::visual_pages::page_answered(gxserver_state_dir, &entry.id)
            || removed_ids.contains(&lower_id)
            || opened_ids.contains(&lower_id)
            || superseded
            || resource_status
                .get(&lower_id)
                .is_some_and(|status| status != "waiting")
            || (!incoming_lower.is_empty() && incoming_lower.contains(&lower_id))
            || assistant_texts
                .iter()
                .any(|reply| reply.contains(&lower_id))
            || unlinked_page_expired(&entry.recorded_at, now);
        if settled {
            drop_ids.push(entry.id);
        } else {
            kept.push(entry);
        }
    }
    if !drop_ids.is_empty() {
        forget_unlinked_coordinator_pages(db, coordinator, &drop_ids);
    }
    kept
}

/// Active unlinked direct worker Live pages for `status` and `compaction_summary` (pruned of
/// retired, answered, seen/removed, non-waiting, and expired pages).
pub fn list_unlinked_coordinator_pages(
    gxserver_state_dir: &Path,
    db: &Connection,
    coordinator: &SessionKey,
) -> Vec<PendingPageLink> {
    prune_unlinked_pages_inner(gxserver_state_dir, db, coordinator, None, None)
}

/// Formats active sticky unlinked worker Live pages into a dedicated `<ghostex-system>` block.
/// Clips only thread and page titles; never truncates the `/visual/<id>` URL.
pub fn format_unlinked_pages_note(entries: &[PendingPageLink]) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let mut out = String::from(
        "Unlinked Live pages from your threads (include each [Title](url) link on one line in your next reply; never re-publish the file):",
    );
    for entry in entries {
        let thread = if entry.thread_title.trim().is_empty() {
            "worker".to_string()
        } else {
            clip_safe_label(&entry.thread_title, UNLINKED_THREAD_TITLE_MAX_CHARS)
        };
        let title = {
            let clipped = clip_safe_label(&entry.title, UNLINKED_PAGE_TITLE_MAX_CHARS);
            if clipped.is_empty() {
                "Live page".to_string()
            } else {
                clipped
            }
        };
        let bucket = clip_safe_label(&entry.bucket, 64);
        let meta = match (bucket.is_empty(), entry.requested) {
            (true, true) => "requested".to_string(),
            (true, false) => String::new(),
            (false, true) => format!("{bucket}, requested"),
            (false, false) => bucket,
        };
        let meta_part = if meta.is_empty() {
            String::new()
        } else {
            format!(" ({meta})")
        };
        out.push_str(&format!(
            "\n- Thread \"{thread}\" published \"{title}\"{meta_part}: {}",
            entry.url.trim()
        ));
    }
    Some(out)
}

/// Sticky `<ghostex-system>` note listing direct worker Live pages that `coordinator` has not yet
/// linked in a reply. Never cleared on send; clears only when cited in an assistant reply,
/// settled/retired, superseded by a republish, or older than 24h.
pub(crate) fn pending_unlinked_pages_note(
    state: &crate::server::AppState,
    db: &Connection,
    coordinator: &SessionKey,
    session: Option<&Value>,
    incoming_text: Option<&str>,
) -> Option<String> {
    let entries = prune_unlinked_pages_inner(
        &state.paths.root_dir,
        db,
        coordinator,
        session,
        incoming_text,
    );
    format_unlinked_pages_note(&entries)
}

/// Inbox-facing actions a worker thread performed directly during its current turn.
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User picked `persist-self-actions` (Q1095) after the 74-hour `Ghostex PM v2` audit showed two
/// quiet-finish leaks: (1) keeping self-actions in RAM only lost them whenever `gxserver` restarted
/// during a rebuild, waking the coordinator on every in-flight worker finish; (2) deleting the
/// entry on turn 1 let a worker's short wrap-up turn ("nothing to push") wake the coordinator right
/// after `item done`. Entries now persist in SQLite `metadata` (`coordinators.threadSelfActions.v1`)
/// with epoch timestamps, and consumed `item done` records stay for `RECENT_DONE_TTL_MS` so quiet
/// post-done wrap-up turns stay silent unless a new open item or blocker appears.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThreadTurnSelfAction {
    pub updated_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_at_ms: Option<i64>,
    pub item_done_ref: Option<String>,
    pub item_done_title: Option<String>,
    pub item_done_summary: Option<String>,
    pub item_done_landed: Option<String>,
    /// Actual Inbox placement recorded when `item done` completed (for example `"unread in
    /// Finished (S9)"`, `"filed quietly in Recent (S11)"`, `"covered by open Live page in Pings"`,
    /// or `"held mid-step in In progress"`), so the passive digest never lies with hardcoded
    /// `"status posted"` (`Q1114` `honest-digest-no-wake`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_done_delivery: Option<String>,
    pub status_pages: Vec<(String, String)>,
    pub question_pages: Vec<(String, String, Vec<String>)>,
    pub asks: Vec<(String, String, String, bool)>,
    pub status_notes: Vec<String>,
    pub wake_requested: bool,
}

impl ThreadTurnSelfAction {
    /// True when the worker opened a direct user question (page or ping) without finishing its item.
    pub fn waiting_on_direct_user_input(&self) -> bool {
        self.item_done_ref.is_none() && (!self.question_pages.is_empty() || !self.asks.is_empty())
    }

    /// True when the worker already posted a status page or status note to Statuses this turn.
    pub fn posted_status_to_inbox(&self) -> bool {
        !self.status_pages.is_empty() || !self.status_notes.is_empty()
    }

    fn is_active(&self, now_ms: i64) -> bool {
        self.consumed_at_ms.is_none()
            && now_ms.saturating_sub(self.updated_at_ms) < SELF_ACTION_TTL_MS
    }

    fn is_recent_done(&self, now_ms: i64) -> bool {
        self.consumed_at_ms
            .is_some_and(|at| now_ms.saturating_sub(at) < RECENT_DONE_TTL_MS)
            && self.item_done_ref.is_some()
            && !self.wake_requested
    }

    fn keep_in_store(&self, now_ms: i64) -> bool {
        self.is_active(now_ms) || self.is_recent_done(now_ms)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedSelfActionEntry {
    project_id: String,
    session_id: String,
    action: ThreadTurnSelfAction,
}

#[derive(Default)]
struct SelfActionsStore {
    paths: Option<crate::paths::GxserverPaths>,
    map: HashMap<SessionKey, ThreadTurnSelfAction>,
}

fn self_actions_store() -> &'static Mutex<SelfActionsStore> {
    static STORE: OnceLock<Mutex<SelfActionsStore>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn now_epoch_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn save_self_actions_snapshot(
    paths: &crate::paths::GxserverPaths,
    map: &HashMap<SessionKey, ThreadTurnSelfAction>,
    now_ms: i64,
) {
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return;
    };
    let mut entries: Vec<PersistedSelfActionEntry> = map
        .iter()
        .filter(|(_, action)| action.keep_in_store(now_ms))
        .map(
            |((project_id, session_id), action)| PersistedSelfActionEntry {
                project_id: project_id.clone(),
                session_id: session_id.clone(),
                action: action.clone(),
            },
        )
        .collect();
    entries.sort_by(|a, b| (&a.project_id, &a.session_id).cmp(&(&b.project_id, &b.session_id)));
    let _ = if entries.is_empty() {
        db.execute(
            "DELETE FROM metadata WHERE key = ?1",
            [SELF_ACTIONS_METADATA_KEY],
        )
    } else {
        let Ok(raw) = serde_json::to_string(&entries) else {
            return;
        };
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![SELF_ACTIONS_METADATA_KEY, raw, now_iso()],
        )
    };
}

/// Loads persisted worker self-actions at supervisor startup and binds SQLite persistence to
/// `paths`, so a `gxserver` restart never forgets an in-flight `item done` or direct ask.
pub fn load_thread_self_actions(paths: &crate::paths::GxserverPaths) {
    let now_ms = now_epoch_ms();
    let loaded: HashMap<SessionKey, ThreadTurnSelfAction> =
        crate::storage::open_gxserver_database(paths)
            .ok()
            .and_then(|db| {
                db.query_row(
                    "SELECT value FROM metadata WHERE key = ?1",
                    [SELF_ACTIONS_METADATA_KEY],
                    |row| row.get::<_, String>(0),
                )
                .ok()
            })
            .and_then(|raw| serde_json::from_str::<Vec<PersistedSelfActionEntry>>(&raw).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| entry.action.keep_in_store(now_ms))
            .map(|entry| ((entry.project_id, entry.session_id), entry.action))
            .collect();
    let mut store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    store.paths = Some(paths.clone());
    for (key, action) in loaded {
        store.map.entry(key).or_insert(action);
    }
}

fn update_self_action(thread: &SessionKey, f: impl FnOnce(&mut ThreadTurnSelfAction)) {
    let (snapshot_paths, snapshot_map, now_ms) = {
        let mut store = self_actions_store()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now_ms = now_epoch_ms();
        store.map.retain(|_, entry| entry.keep_in_store(now_ms));
        let entry = store.map.entry(thread.clone()).or_default();
        if entry.consumed_at_ms.is_some() {
            *entry = ThreadTurnSelfAction::default();
        }
        entry.updated_at_ms = now_ms;
        entry.consumed_at_ms = None;
        f(entry);
        (store.paths.clone(), store.map.clone(), now_ms)
    };
    if let Some(paths) = snapshot_paths {
        save_self_actions_snapshot(&paths, &snapshot_map, now_ms);
    }
}

pub fn note_thread_item_done(
    thread: &SessionKey,
    item_ref: &str,
    title: &str,
    summary: &str,
    landed: &str,
    wake: bool,
) {
    update_self_action(thread, |entry| {
        entry.item_done_ref = Some(item_ref.to_string());
        entry.item_done_title = Some(title.to_string());
        entry.item_done_summary = Some(summary.to_string());
        entry.item_done_landed = Some(landed.to_string());
        entry.item_done_delivery = None;
        if wake {
            entry.wake_requested = true;
        }
    });
}

/// Records the true Inbox placement produced by a worker thread's `item done` so the supervisor's
/// passive digest accurately reports where the result landed (`Q1114` `honest-digest-no-wake`).
pub fn note_thread_item_done_delivery(thread: &SessionKey, delivery: &str) {
    let trimmed = delivery.trim();
    if trimmed.is_empty() {
        return;
    }
    update_self_action(thread, |entry| {
        entry.item_done_delivery = Some(trimmed.to_string());
    });
}

pub fn note_thread_page_published(
    thread: &SessionKey,
    page_id: &str,
    title: &str,
    awaits_seen: bool,
    asks: bool,
    tags: &[String],
) {
    update_self_action(thread, |entry| {
        if awaits_seen || !asks {
            entry
                .status_pages
                .push((page_id.to_string(), title.to_string()));
        } else {
            entry
                .question_pages
                .push((page_id.to_string(), title.to_string(), tags.to_vec()));
        }
    });
}

pub fn note_thread_ask_opened(
    thread: &SessionKey,
    item_ref: &str,
    tag: &str,
    title: &str,
    holds: bool,
) {
    update_self_action(thread, |entry| {
        entry.asks.push((
            item_ref.to_string(),
            tag.to_string(),
            title.to_string(),
            holds,
        ));
    });
}

pub fn note_thread_status_posted(thread: &SessionKey, title: &str) {
    update_self_action(thread, |entry| {
        entry.status_notes.push(title.to_string());
    });
}

pub fn peek_thread_published_status_page(thread: &SessionKey) -> bool {
    let store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now_ms = now_epoch_ms();
    store
        .map
        .get(thread)
        .is_some_and(|entry| entry.is_active(now_ms) && !entry.status_pages.is_empty())
}

/// True when the worker already published any Live page (status or question) this turn.
pub fn peek_thread_published_any_page(thread: &SessionKey) -> bool {
    let store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now_ms = now_epoch_ms();
    store.map.get(thread).is_some_and(|entry| {
        entry.is_active(now_ms)
            && (!entry.status_pages.is_empty() || !entry.question_pages.is_empty())
    })
}

/// Question Live page ids the worker published directly this turn (still inside `SELF_ACTION_TTL_MS`).
pub fn peek_thread_published_question_page_ids(thread: &SessionKey) -> Vec<String> {
    let store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now_ms = now_epoch_ms();
    store
        .map
        .get(thread)
        .filter(|entry| entry.is_active(now_ms))
        .map(|entry| {
            entry
                .question_pages
                .iter()
                .map(|(id, _, _)| id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// True when the worker already updated the user's Inbox this turn (called `item done`, posted a
/// `StatusNote`, or published any status or question Live page) so the Stop guard should neither
/// force an extra worker turn nor wrap the final reply into a duplicate fallback status page
/// (CDXC:Coordinators 2026-12-09 in stop_guard.rs).
pub fn peek_thread_handled_status(thread: &SessionKey) -> bool {
    let store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now_ms = now_epoch_ms();
    store.map.get(thread).is_some_and(|entry| {
        entry.is_active(now_ms)
            && (entry.item_done_ref.is_some()
                || !entry.status_pages.is_empty()
                || !entry.question_pages.is_empty()
                || !entry.status_notes.is_empty())
    })
}

/// Whether `thread` finished its item or asked the user in its current turn: that is its word for
/// the turn (worker_words.rs), read without taking the turn's self-actions.
pub fn peek_thread_finished_or_asked(thread: &SessionKey) -> bool {
    let store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now_ms = now_epoch_ms();
    store.map.get(thread).is_some_and(|entry| {
        entry.is_active(now_ms)
            && (entry.item_done_ref.is_some()
                || !entry.question_pages.is_empty()
                || !entry.asks.is_empty())
    })
}

/// Whether `thread`'s current turn finished an item (`item done`) or asked to wake its coordinator
/// (`--wake`), read without taking the turn's self-actions, so a held in-progress reply cannot skip
/// the wake or the waiters that completion unblocks.
pub fn peek_thread_turn_needs_delivery(thread: &SessionKey) -> bool {
    let store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now_ms = now_epoch_ms();
    store.map.get(thread).is_some_and(|entry| {
        entry.is_active(now_ms) && (entry.wake_requested || entry.item_done_ref.is_some())
    })
}

pub fn take_thread_self_actions(thread: &SessionKey) -> Option<ThreadTurnSelfAction> {
    let (taken, snapshot_paths, snapshot_map, now_ms) = {
        let mut store = self_actions_store()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now_ms = now_epoch_ms();
        let taken = match store.map.get_mut(thread) {
            Some(entry) if entry.is_active(now_ms) => {
                let copy = entry.clone();
                if entry.item_done_ref.is_some() && !entry.wake_requested {
                    entry.consumed_at_ms = Some(now_ms);
                } else {
                    store.map.remove(thread);
                }
                Some(copy)
            }
            _ => None,
        };
        if taken.is_some() {
            store.map.retain(|_, entry| entry.keep_in_store(now_ms));
            (taken, store.paths.clone(), store.map.clone(), now_ms)
        } else {
            (None, None, HashMap::new(), now_ms)
        }
    };
    if let Some(paths) = snapshot_paths {
        save_self_actions_snapshot(&paths, &snapshot_map, now_ms);
    }
    taken
}

/// If `thread` recently completed an item cleanly via `item done` (consumed within
/// `RECENT_DONE_TTL_MS`), returns `(item_ref, summary)` so a follow-up wrap-up turn ("nothing to
/// push") stays quiet on v2 coordinators when the thread has no new open work item.
pub fn recent_thread_done_ref(thread: &SessionKey) -> Option<(String, String)> {
    let store = self_actions_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now_ms = now_epoch_ms();
    let entry = store.map.get(thread)?;
    if !entry.is_recent_done(now_ms) {
        return None;
    }
    Some((
        entry.item_done_ref.clone()?,
        entry.item_done_summary.clone().unwrap_or_default(),
    ))
}

/// Clears any remembered `recent_done` marker for `thread` when new work starts on it.
pub fn clear_thread_recent_done(thread: &SessionKey) {
    let (snapshot_paths, snapshot_map, now_ms) = {
        let mut store = self_actions_store()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if store
            .map
            .get(thread)
            .is_some_and(|entry| entry.consumed_at_ms.is_some())
        {
            store.map.remove(thread);
            (store.paths.clone(), store.map.clone(), now_epoch_ms())
        } else {
            (None, HashMap::new(), 0)
        }
    };
    if let Some(paths) = snapshot_paths {
        save_self_actions_snapshot(&paths, &snapshot_map, now_ms);
    }
}

#[derive(Clone, Debug)]
struct ForwardedEcho {
    coordinator: SessionKey,
    item_ref: String,
    tag: String,
    answer: String,
    at: Instant,
}

fn forwarded_echoes() -> &'static Mutex<Vec<ForwardedEcho>> {
    static ECHOES: OnceLock<Mutex<Vec<ForwardedEcho>>> = OnceLock::new();
    ECHOES.get_or_init(Default::default)
}

/// Remembers an ask answer just forwarded directly to an open worker thread so an older client's
/// redundant `SendSessionChatMessage` (`"W7 Q12: Yes"`) does not wake the coordinator.
pub fn record_forwarded_ask_echo(
    coordinator: &SessionKey,
    item_ref: &str,
    tag: &str,
    answer: &str,
) {
    let mut list = forwarded_echoes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    list.retain(|entry| now.duration_since(entry.at) < FORWARDED_ECHO_TTL);
    list.push(ForwardedEcho {
        coordinator: coordinator.clone(),
        item_ref: item_ref.trim().to_ascii_uppercase(),
        tag: tag.trim().to_ascii_uppercase(),
        answer: answer.trim().to_string(),
        at: now,
    });
}

/// Returns true and consumes the entry when `text` is solely the redundant chat echo of a
/// thread-ask answer that was already delivered directly to its worker thread, the note on its next
/// line included.
pub fn consume_forwarded_ask_echo(coordinator: &SessionKey, text: &str) -> bool {
    let trimmed = text.trim();
    let Some((head, body)) = trimmed.split_once(':') else {
        return false;
    };
    let answer = body.trim();
    let head_upper = head.trim().to_ascii_uppercase();
    let mut list = forwarded_echoes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    list.retain(|entry| now.duration_since(entry.at) < FORWARDED_ECHO_TTL);
    let pos = list.iter().position(|entry| {
        entry.coordinator == *coordinator
            && entry.answer == answer
            && (head_upper == format!("{} {}", entry.item_ref, entry.tag)
                || head_upper == entry.tag)
    });
    if let Some(pos) = pos {
        list.remove(pos);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordinators::left_over_points::{
        keep_left_over_points, untold_left_over_points, LeftOverPoint,
    };
    use crate::paths::get_gxserver_paths;
    use crate::storage::{
        open_gxserver_database, open_gxserver_database_with_busy_timeout, run_gxserver_migrations,
    };
    use std::sync::{Arc, Barrier};

    fn make_file_db() -> (tempfile::TempDir, crate::paths::GxserverPaths) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).expect("init file db storage");
        (temp, paths)
    }

    fn pending_page(id: &str, title: &str) -> PendingPageLink {
        PendingPageLink {
            id: id.to_string(),
            title: title.to_string(),
            thread_title: "Worker".to_string(),
            bucket: "Finished".to_string(),
            url: format!("http://127.0.0.1:4311/visual/{id}"),
            source: None,
            requested: false,
            recorded_at: now_iso(),
        }
    }

    #[test]
    fn concurrent_digest_record_and_forget_do_not_abba_with_handoff_transfer() {
        let (_temp, paths) = make_file_db();
        let src: SessionKey = ("P1".to_string(), "Gsrc".to_string());
        let dst: SessionKey = ("P1".to_string(), "Gdst".to_string());
        let bystander: SessionKey = ("P1".to_string(), "Gbystander".to_string());

        let rounds = 8usize;
        // Any ABBA deadlock stalls until `busy_timeout` expires and drops the concurrent write
        // regardless of timeout length; 1s leaves ample headroom for loaded CI runners while
        // still breaking any future ABBA inversion structurally via lost-write assertions below.
        let busy_timeout = Duration::from_secs(1);
        let simulated_handoff_work = Duration::from_millis(15);

        let setup_db = open_gxserver_database(&paths).expect("setup db");
        for round in 0..rounds {
            record_coordinator_digest(&setup_db, &bystander, &format!("forget-me-{round}"));
        }
        drop(setup_db);

        let handoff_db =
            open_gxserver_database_with_busy_timeout(&paths, busy_timeout).expect("handoff db");
        let started = Instant::now();
        let mut max_round = Duration::ZERO;

        for round in 0..rounds {
            record_coordinator_digest(&handoff_db, &src, &format!("handoff-line-{round}"));

            let tx_started = Arc::new(Barrier::new(2));
            let tx_started_bg = tx_started.clone();
            let paths_bg = paths.clone();
            let bystander_bg = bystander.clone();
            let record_line = format!("concurrent-record-{round}");
            let forget_line = format!("forget-me-{round}");

            let writer = std::thread::spawn(move || {
                let db = open_gxserver_database_with_busy_timeout(&paths_bg, busy_timeout)
                    .expect("writer db");
                tx_started_bg.wait();
                if round % 2 == 0 {
                    record_coordinator_digest(&db, &bystander_bg, &record_line);
                } else {
                    forget_coordinator_digest(&db, &bystander_bg, &[forget_line]);
                }
            });

            let tx = rusqlite::Transaction::new_unchecked(
                &handoff_db,
                rusqlite::TransactionBehavior::Immediate,
            )
            .expect("begin immediate for handoff");
            tx_started.wait();
            let round_start = Instant::now();
            // Simulate handoff work inside BEGIN IMMEDIATE before digest transfer so the
            // concurrent writer reaches its digest operation while this transaction holds
            // SQLite's write lock.
            std::thread::sleep(simulated_handoff_work);
            let (moved_lines, _) = transfer_coordinator_digests(&tx, &src, &dst, false);
            assert_eq!(moved_lines, 1, "round {round} should move seeded line");
            tx.commit().expect("commit handoff");
            writer.join().expect("writer thread");

            let elapsed = round_start.elapsed();
            if elapsed > max_round {
                max_round = elapsed;
            }
        }

        let total = started.elapsed();
        let verify_db = open_gxserver_database(&paths).expect("verify db");
        let dst_lines = untold_coordinator_digest(&verify_db, &dst);
        let src_lines = untold_coordinator_digest(&verify_db, &src);
        let bystander_lines = untold_coordinator_digest(&verify_db, &bystander);

        let recorded_present = (0..rounds)
            .filter(|r| r % 2 == 0)
            .filter(|r| bystander_lines.contains(&format!("concurrent-record-{r}")))
            .count();
        let forgotten_absent = (0..rounds)
            .filter(|r| r % 2 == 1)
            .filter(|r| !bystander_lines.contains(&format!("forget-me-{r}")))
            .count();

        eprintln!(
            "[digest-lock-bench] rounds={rounds} total_ms={} max_round_ms={} dst_lines={} recorded_present={}/{} forgotten_absent={}/{}",
            total.as_millis(),
            max_round.as_millis(),
            dst_lines.len(),
            recorded_present,
            rounds / 2,
            forgotten_absent,
            rounds / 2,
        );

        assert!(src_lines.is_empty(), "source digest should be drained");
        assert_eq!(
            dst_lines.len(),
            rounds,
            "all handoff lines must land on dest"
        );
        assert_eq!(
            recorded_present,
            rounds / 2,
            "zero concurrent record_coordinator_digest writes may be lost to SQLITE_BUSY"
        );
        assert_eq!(
            forgotten_absent,
            rounds / 2,
            "zero concurrent forget_coordinator_digest writes may be lost to SQLITE_BUSY"
        );
    }

    #[test]
    fn concurrent_unlinked_pages_do_not_abba_with_handoff_transfer() {
        let (_temp, paths) = make_file_db();
        let src: SessionKey = ("P1".to_string(), "GsrcV1".to_string());
        let dst: SessionKey = ("P1".to_string(), "GdstV1".to_string());
        let bystander: SessionKey = ("P1".to_string(), "GbystanderV1".to_string());

        let rounds = 6usize;
        let busy_timeout = Duration::from_secs(1);
        let simulated_handoff_work = Duration::from_millis(15);

        let setup_db = open_gxserver_database(&paths).expect("setup db");
        for round in 0..rounds {
            record_unlinked_coordinator_page(
                &setup_db,
                &bystander,
                pending_page(&format!("drop-{round}"), "Drop me"),
            );
        }
        drop(setup_db);

        let handoff_db =
            open_gxserver_database_with_busy_timeout(&paths, busy_timeout).expect("handoff db");
        let started = Instant::now();
        let mut max_round = Duration::ZERO;

        for round in 0..rounds {
            record_unlinked_coordinator_page(
                &handoff_db,
                &src,
                pending_page(&format!("move-{round}"), "Move me"),
            );

            let tx_started = Arc::new(Barrier::new(2));
            let tx_started_bg = tx_started.clone();
            let paths_bg = paths.clone();
            let bystander_bg = bystander.clone();

            let writer = std::thread::spawn(move || {
                let db = open_gxserver_database_with_busy_timeout(&paths_bg, busy_timeout)
                    .expect("writer db");
                tx_started_bg.wait();
                if round % 2 == 0 {
                    record_unlinked_coordinator_page(
                        &db,
                        &bystander_bg,
                        pending_page(&format!("add-{round}"), "Added"),
                    );
                } else {
                    forget_unlinked_coordinator_pages(
                        &db,
                        &bystander_bg,
                        &[format!("drop-{round}")],
                    );
                }
            });

            let tx = rusqlite::Transaction::new_unchecked(
                &handoff_db,
                rusqlite::TransactionBehavior::Immediate,
            )
            .expect("begin immediate for handoff");
            tx_started.wait();
            let round_start = Instant::now();
            std::thread::sleep(simulated_handoff_work);
            let (_, moved_pages) = transfer_coordinator_digests(&tx, &src, &dst, false);
            assert_eq!(moved_pages, 1, "round {round} should move seeded page");
            tx.commit().expect("commit handoff");
            writer.join().expect("writer thread");

            let elapsed = round_start.elapsed();
            if elapsed > max_round {
                max_round = elapsed;
            }
        }

        let total = started.elapsed();
        let verify_db = open_gxserver_database(&paths).expect("verify db");
        let src_pages = read_unlinked_pages(&verify_db, &src).expect("src pages");
        let dst_pages = read_unlinked_pages(&verify_db, &dst).expect("dst pages");
        let bystander_pages = read_unlinked_pages(&verify_db, &bystander).expect("bystander pages");

        let added_present = (0..rounds)
            .filter(|r| r % 2 == 0)
            .filter(|r| bystander_pages.iter().any(|p| p.id == format!("add-{r}")))
            .count();
        let dropped_absent = (0..rounds)
            .filter(|r| r % 2 == 1)
            .filter(|r| !bystander_pages.iter().any(|p| p.id == format!("drop-{r}")))
            .count();

        eprintln!(
            "[unlinked-pages-lock-bench] rounds={rounds} total_ms={} max_round_ms={} dst_pages={} added_present={}/{} dropped_absent={}/{}",
            total.as_millis(),
            max_round.as_millis(),
            dst_pages.len(),
            added_present,
            rounds / 2,
            dropped_absent,
            rounds / 2,
        );

        assert!(
            src_pages.is_empty(),
            "source unlinked pages should be drained"
        );
        assert_eq!(dst_pages.len(), rounds);
        assert_eq!(
            added_present,
            rounds / 2,
            "zero concurrent record_unlinked_coordinator_page writes may be lost to SQLITE_BUSY"
        );
        assert_eq!(
            dropped_absent,
            rounds / 2,
            "zero concurrent forget_unlinked_coordinator_pages writes may be lost to SQLITE_BUSY"
        );
    }

    #[test]
    fn handoff_transfer_rollback_leaves_digest_points_and_pages_unchanged() {
        let mut db = Connection::open_in_memory().expect("in-memory db");
        run_gxserver_migrations(&mut db).expect("migrations");
        let src: SessionKey = ("P1".to_string(), "Gsrc".to_string());
        let dst: SessionKey = ("P1".to_string(), "Gdst".to_string());

        record_coordinator_digest(&db, &src, "src-only-1");
        record_coordinator_digest(&db, &src, "src-only-2");
        record_coordinator_digest(&db, &dst, "dst-existing");
        record_unlinked_coordinator_page(&db, &src, pending_page("p-src", "Source Page"));
        record_unlinked_coordinator_page(&db, &dst, pending_page("p-dst", "Dest Page"));
        let point = LeftOverPoint {
            worker: "Worker".to_string(),
            text: "Unasked follow-up".to_string(),
            for_coordinator: false,
            at: now_iso(),
        };
        assert!(keep_left_over_points(&db, &src, &[point.clone()]).expect("keep points"));

        {
            let tx =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .expect("begin immediate");
            let (moved_lines, moved_pages) = transfer_coordinator_digests(&tx, &src, &dst, false);
            assert_eq!(moved_lines, 2);
            assert_eq!(moved_pages, 1);
            assert!(untold_coordinator_digest(&tx, &src).is_empty());
            assert_eq!(untold_coordinator_digest(&tx, &dst).len(), 3);
            // Drop `tx` without committing to simulate a rolled-back handoff.
        }

        assert_eq!(
            untold_coordinator_digest(&db, &src),
            vec!["src-only-1".to_string(), "src-only-2".to_string()],
            "rollback must restore source digest lines"
        );
        assert_eq!(
            untold_coordinator_digest(&db, &dst),
            vec!["dst-existing".to_string()],
            "rollback must leave dest digest lines untouched"
        );
        let src_pages = read_unlinked_pages(&db, &src).expect("src pages");
        let dst_pages = read_unlinked_pages(&db, &dst).expect("dst pages");
        assert_eq!(src_pages.len(), 1);
        assert_eq!(src_pages[0].id, "p-src");
        assert_eq!(dst_pages.len(), 1);
        assert_eq!(dst_pages[0].id, "p-dst");
        let (src_points, _) = untold_left_over_points(&db, &src).expect("source points restored");
        assert_eq!(src_points, vec![point]);
        assert!(
            untold_left_over_points(&db, &dst).is_none(),
            "dest must not keep rolled-back left-over points"
        );
    }

    #[test]
    fn concurrent_digest_records_preserve_every_line_without_lost_updates() {
        let (_temp, paths) = make_file_db();
        let coord: SessionKey = ("P1".to_string(), "Gcoord".to_string());
        let threads = 4usize;
        let per_thread = 8usize;
        let barrier = Arc::new(Barrier::new(threads));

        let mut handles = Vec::new();
        for t in 0..threads {
            let paths = paths.clone();
            let coord = coord.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                let db = open_gxserver_database(&paths).expect("thread db");
                barrier.wait();
                for i in 0..per_thread {
                    record_coordinator_digest(&db, &coord, &format!("t{t}-line-{i}"));
                }
            }));
        }
        for handle in handles {
            handle.join().expect("join writer");
        }

        let db = open_gxserver_database(&paths).expect("verify db");
        let lines = untold_coordinator_digest(&db, &coord);
        assert_eq!(
            lines.len(),
            threads * per_thread,
            "every concurrent digest line must be preserved: {lines:?}"
        );
    }

    #[test]
    fn dry_run_transfer_does_not_mutate_or_block_on_active_writer() {
        let (_temp, paths) = make_file_db();
        let src: SessionKey = ("P1".to_string(), "Gsrc".to_string());
        let dst: SessionKey = ("P1".to_string(), "Gdst".to_string());

        let setup_db = open_gxserver_database(&paths).expect("setup db");
        record_coordinator_digest(&setup_db, &src, "preview-line");
        record_unlinked_coordinator_page(&setup_db, &src, pending_page("preview-page", "Preview"));
        drop(setup_db);

        let writer_db = open_gxserver_database(&paths).expect("writer db");
        let _tx = rusqlite::Transaction::new_unchecked(
            &writer_db,
            rusqlite::TransactionBehavior::Immediate,
        )
        .expect("hold write tx");

        // Use a zero busy_timeout so any write-lock acquisition while `writer_db` holds
        // `BEGIN IMMEDIATE` fails immediately with SQLITE_BUSY regardless of runner speed.
        let reader_db =
            open_gxserver_database_with_busy_timeout(&paths, Duration::ZERO).expect("reader db");
        assert!(
            rusqlite::Transaction::new_unchecked(
                &reader_db,
                rusqlite::TransactionBehavior::Immediate,
            )
            .is_err(),
            "zero busy_timeout must reject write transactions while writer holds BEGIN IMMEDIATE"
        );
        let (lines, pages) = transfer_coordinator_digests(&reader_db, &src, &dst, true);
        assert_eq!(
            (lines, pages),
            (1, 1),
            "dry-run transfer must remain read-only and never acquire SQLite's write lock"
        );
        assert_eq!(
            untold_coordinator_digest(&reader_db, &src),
            vec!["preview-line".to_string()]
        );
        assert!(untold_coordinator_digest(&reader_db, &dst).is_empty());
    }
}
