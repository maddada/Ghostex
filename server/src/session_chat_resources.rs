//! The session's resource index: every question form, page and chart its conversation held, kept
//! in the `session_chat_resources` table and sent to the chat as `resourceIndex` on its frames, so
//! the Resources pill and list cover the conversation and not only the rows the chat has loaded.
//!
//! The index is fed by the open-questions ledger (`session_chat_open_questions/`), which already
//! reads each session's transcript incrementally off every UI path, a sweep every few seconds and
//! each turn end; it is never read on a UI path. A session's first read of a long transcript is the
//! backfill: it runs on a background thread, and a stopped thread of a coordinator that has no
//! index yet is backfilled the same way (`backfill_threads`). Entries are only added or updated,
//! never dropped when a transcript is compacted or rewritten.
//!
//! A coordinator's index also lists the pages its threads posted, resolved threads included
//! (`ThreadRef`), read from each thread's own stored index.
//!
//! The user's decision and the design are on gx-chat-core's questions/resource_index.rs.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use ghostex_gx_chat_core::questions::resource_index::{merge, ResourceEntry, ThreadRef};
use rusqlite::OptionalExtension;
use serde_json::Value;

use crate::domain::{
    repository::kept_session::{json_setting, read_any_session},
    DomainRepository,
};
use crate::server::AppState;
use crate::session_chat_open_questions::ANSWERS_SENT_KEY;
use crate::storage::kept_rows::{kept, FollowedTable, KeptTable, Rows, Store};

/// How many entries a session's index keeps at most; the oldest are dropped first.
const ENTRY_LIMIT: usize = 2_000;

/// Bumped by every write to the table, so a frame's snapshot knows its cached index is stale and
/// the phone's long poll sees the change (`SessionChatQueueSnapshot::revision`).
static EPOCH: AtomicU64 = AtomicU64::new(1);

pub(crate) fn epoch() -> u64 {
    EPOCH.load(Ordering::Relaxed)
}

/// Remember empty threads too, so their first page refreshes the coordinator.
struct CachedIndex {
    entries: Arc<Vec<Value>>,
    digest: u64,
    threads: HashSet<(String, String)>,
    pages: HashSet<String>,
}

/// Frames read the index for each snapshot; the composed index (a coordinator's own entries plus
/// its threads' pages) is cached until one of its source rows changes.
fn cache() -> &'static Mutex<HashMap<(String, String), CachedIndex>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), CachedIndex>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// A session's stored entries, oldest first.
pub(crate) fn read_entries(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<ResourceEntry> {
    let text: Option<String> = db
        .query_row(
            "SELECT entriesJson FROM session_chat_resources WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![project_id, session_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    text.and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Whether the session has an index row at all (even an empty one: it was backfilled).
pub(crate) fn has_row(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> bool {
    db.query_row(
        "SELECT 1 FROM session_chat_resources WHERE projectId = ?1 AND sessionId = ?2",
        rusqlite::params![project_id, session_id],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// Whether the stored index holds a form or chart that does not say where its reply starts in the
/// transcript (an index written before offsets were kept): it is read again, so each entry can be
/// opened on its own (`read_resource`).
fn lacks_offsets(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> bool {
    read_entries(db, project_id, session_id)
        .iter()
        .any(|entry| entry.kind != "page" && entry.offset.is_none())
}

fn write_entries(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    entries: &[ResourceEntry],
) -> anyhow::Result<()> {
    let pages: Vec<&ResourceEntry> = entries
        .iter()
        .filter(|entry| entry.kind == "page" && entry.url.is_some())
        .collect();
    db.execute(
        r#"INSERT INTO session_chat_resources (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        ON CONFLICT(projectId, sessionId) DO UPDATE SET
          entriesJson = excluded.entriesJson, pagesJson = excluded.pagesJson,
          entryCount = excluded.entryCount, updatedAt = excluded.updatedAt"#,
        rusqlite::params![
            project_id,
            session_id,
            serde_json::to_string(entries)?,
            serde_json::to_string(&pages)?,
            entries.len() as i64,
            chrono::Utc::now().to_rfc3339(),
        ],
    )?;
    invalidate_session(project_id, session_id);
    crate::session_chat_queue::bump_inbox_version(project_id, session_id);
    Ok(())
}

fn invalidate_matching(affected: impl Fn(&(String, String), &CachedIndex) -> bool) {
    if let Ok(mut cache) = cache().lock() {
        // A build that started before this change may still be reading SQLite.
        EPOCH.fetch_add(1, Ordering::Relaxed);
        cache.retain(|key, index| !affected(key, index));
    }
}

/// Changes to a thread also affect any coordinator showing its pages.
pub(crate) fn invalidate_session(project_id: &str, session_id: &str) {
    let key = (project_id.to_owned(), session_id.to_owned());
    invalidate_matching(|owner, index| owner == &key || index.threads.contains(&key));
}

pub(crate) fn invalidate_page(id: &str) {
    let id = id.trim().to_ascii_lowercase();
    invalidate_matching(|_, index| index.pages.contains(&id));
}

const SETTLED_PAGES_LIMIT: usize = 2_000;

/// Synchronous in-memory settled-pages overlay populated the instant `POST /visual/<id>/answers`
/// stores answers (before async `delivery::start` / `delivery::refresh` finish). Prevents any
/// concurrent `sessionChatState` frame from emitting `status: "waiting"` for an already-answered
/// page while `session_chat_resources` is still refreshing.
fn settled_pages_overlay() -> &'static Mutex<HashMap<String, (bool, i64)>> {
    static OVERLAY: OnceLock<Mutex<HashMap<String, (bool, i64)>>> = OnceLock::new();
    OVERLAY.get_or_init(Default::default)
}

/// Records `page_id` as immediately settled (`seen_only` -> `"seen"`, else `"answered"`) and
/// invalidates the composed index cache.
pub(crate) fn note_page_answered_immediately(page_id: &str, seen_only: bool, answered_at_ms: i64) {
    let key = page_id.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    let mut evicted = None;
    if let Ok(mut map) = settled_pages_overlay().lock() {
        if map.len() >= SETTLED_PAGES_LIMIT && !map.contains_key(&key) {
            if let Some(oldest) = map
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest);
                evicted = Some(oldest);
            }
        }
        map.entry(key)
            .and_modify(|(prev_seen, prev_at)| {
                // Real answers win over seen-only.
                *prev_seen = *prev_seen && seen_only;
                *prev_at = (*prev_at).max(answered_at_ms);
            })
            .or_insert((seen_only, answered_at_ms));
    }
    invalidate_page(page_id);
    if let Some(id) = evicted {
        invalidate_page(&id);
    }
}

/// Removes `page_id` from the synchronous settled-pages overlay (used when restoring a dismissed
/// seen-only page).
pub(crate) fn forget_page_answered_immediately(page_id: &str) {
    let key = page_id.trim().to_ascii_lowercase();
    if key.is_empty() {
        return;
    }
    let removed = settled_pages_overlay()
        .lock()
        .ok()
        .is_some_and(|mut map| map.remove(&key).is_some());
    if removed {
        invalidate_page(&key);
    }
}

/// Whether `page_id` has already been settled synchronously via `POST /visual/<id>/answers`
/// (before the async transcript/open-questions refresh finishes).
pub(crate) fn is_page_answered_immediately(page_id: &str) -> bool {
    let key = page_id.trim().to_ascii_lowercase();
    if key.is_empty() {
        return false;
    }
    settled_pages_overlay()
        .lock()
        .ok()
        .is_some_and(|map| map.contains_key(&key))
}

fn snapshot_settled_pages_overlay() -> HashMap<String, (bool, i64)> {
    settled_pages_overlay()
        .lock()
        .map(|map| map.clone())
        .unwrap_or_default()
}

fn apply_immediate_page_settlement(
    entry: &mut ResourceEntry,
    overlay: &HashMap<String, (bool, i64)>,
    sent_ids: &HashSet<String>,
) {
    if entry.kind != "page" || entry.status != "waiting" {
        return;
    }
    let lower = entry.id.to_ascii_lowercase();
    if let Some(&(seen_only, answered_at_ms)) = overlay.get(&lower) {
        entry.status = if seen_only {
            "seen".to_string()
        } else {
            "answered".to_string()
        };
        if answered_at_ms > 0 {
            entry.settled_at_ms = Some(entry.settled_at_ms.unwrap_or(0).max(answered_at_ms));
        }
    } else if sent_ids.contains(&lower) {
        entry.status = "answered".to_string();
    }
}

/// Merges what the transcript was just read to hold into the session's stored index (`stored` is
/// the ledger's copy of the table, loaded on first use). Writes the table only when something
/// changed; returns `Ok(true)` when it wrote, `Ok(false)` when unchanged, and `Err(())` when
/// writing to SQLite failed (preserving the pre-write baseline in `stored` for retry).
fn merge_and_write_with(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    stored: &mut Option<Vec<ResourceEntry>>,
    read: Vec<ResourceEntry>,
    root_dir: Option<&std::path::Path>,
) -> Result<bool, ()> {
    let first = stored.is_none();
    let known = stored.get_or_insert_with(|| read_entries(db, project_id, session_id));
    let mut merged = merge(known.clone(), read, ENTRY_LIMIT);
    // Any surviving waiting page entry (carried across compaction or partial reads) that has
    // already been answered or retired on disk settles so clients clear it from Needs you.
    // Also keep `entry.thread` strictly `None` on a session's own stored rows (`thread` is only
    // stamped by `thread_pages` for pages belonging to a worker's own transcript); v2 direct
    // worker origin rides in `entry.from_thread` so older and current `gx-chat-core` builds never
    // drop coordinator-owned pages in `open_questions::indexed_waiting_at` / `all_waiting`.
    for entry in &mut merged {
        if let Some(legacy_thread) = entry.thread.take() {
            if entry.from_thread.is_none() {
                entry.from_thread = Some(legacy_thread);
            }
        }
    }
    let settled_map =
        crate::session_chat_open_questions::read_settled_timestamps(db, project_id, session_id);
    if let Some(root_dir) = root_dir {
        for entry in &mut merged {
            if entry.kind == "page" {
                if entry.status == "waiting" {
                    let moved_away =
                        crate::visual_pages::page_session_ref(root_dir, &entry.id)
                            .and_then(|sref| {
                                match crate::agent_hooks::probing::parse_global_session_ref(&sref) {
                                    (Some(pid), Some(sid)) => Some((pid, sid)),
                                    _ => None,
                                }
                            })
                            .is_some_and(|(pid, sid)| pid != project_id || sid != session_id);
                    if crate::visual_pages::page_answered(root_dir, &entry.id) {
                        entry.status = "answered".to_string();
                    } else if crate::visual_pages::is_page_retired(root_dir, &entry.id)
                        || moved_away
                        // A page this gxserver stored itself (`linked_from`) whose files are gone
                        // has nothing left to open; one a reply holds may live on another computer.
                        || (entry.linked_from.is_some()
                            && crate::visual_pages::is_page_gone(root_dir, &entry.id))
                    {
                        entry.status = "withdrawn".to_string();
                    }
                }
                let disk_answered = if entry.status == "answered" {
                    crate::visual_pages::page_answered_at_ms(root_dir, &entry.id)
                } else {
                    None
                };
                let local_settled = settled_map.get(&entry.id.to_ascii_lowercase()).copied();
                // An answered page is handled when it was answered: publishing its file again
                // takes the old page off the lists later, which is no new answer.
                entry.settled_at_ms = disk_answered.or(local_settled);
                if entry.from_thread.is_none() {
                    if let Some(from) = crate::visual_pages::page_from_thread(root_dir, &entry.id) {
                        let title = from
                            .get("title")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or_default()
                            .to_string();
                        let pid = from
                            .get("projectId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let sid = from
                            .get("sessionId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        if !title.is_empty() && !pid.is_empty() && !sid.is_empty() {
                            entry.from_thread = Some(ThreadRef {
                                title,
                                project_id: pid,
                                session_id: sid,
                                agent: String::new(),
                            });
                        }
                    }
                }
            } else {
                entry.settled_at_ms = settled_map.get(&entry.id.to_ascii_lowercase()).copied();
            }
        }
    } else {
        for entry in &mut merged {
            if let Some(&at_ms) = settled_map.get(&entry.id.to_ascii_lowercase()) {
                entry.settled_at_ms =
                    Some(entry.settled_at_ms.map_or(at_ms, |prev| prev.max(at_ms)));
            }
        }
    }
    name_page_agents(db, &mut merged);
    let unchanged = *known == merged;
    // The first read of a session also writes an empty index, so "backfilled, nothing found" is
    // told apart from "never read" (`has_row`).
    if unchanged && !(first && !has_row(db, project_id, session_id)) {
        return Ok(false);
    }
    if write_entries(db, project_id, session_id, &merged).is_ok() {
        *known = merged;
        Ok(true)
    } else {
        // Keep the pre-write baseline intact so the next refresh retries persisting to SQLite.
        if first {
            *stored = None;
        }
        Err(())
    }
}

#[cfg(test)]
fn merge_and_write(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    stored: &mut Option<Vec<ResourceEntry>>,
    read: Vec<ResourceEntry>,
) -> bool {
    merge_and_write_with(db, project_id, session_id, stored, read, None).unwrap_or(false)
}

/// Brings the session's stored index up to date with what its transcript was just read to hold,
/// and tells the session's clients (and its coordinator's, for a thread's pages) when it changed.
/// Returns `false` if writing the updated index to SQLite failed so callers can schedule a retry.
pub(crate) fn store(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    stored: &mut Option<Vec<ResourceEntry>>,
    read: Vec<ResourceEntry>,
) -> bool {
    let waiting = |entries: &Option<Vec<ResourceEntry>>| -> HashSet<String> {
        (entries.iter().flatten())
            .filter(|entry| entry.kind == "page" && entry.status == "waiting")
            .map(|entry| entry.id.clone())
            .collect()
    };
    let before = waiting(stored);
    match merge_and_write_with(
        db,
        project_id,
        session_id,
        stored,
        read,
        Some(&state.paths.root_dir),
    ) {
        Ok(changed) => {
            if changed {
                announce(state, db, project_id, session_id);
                if !waiting(stored).is_subset(&before) {
                    crate::inbox_list::hurry();
                }
            }
            true
        }
        Err(()) => false,
    }
}

/// Marks waiting `session_chat_resources` entries whose `id` is in `ids` as `"withdrawn"` (used
/// when moving open pages/forms out of a source coordinator during `coordinator import`).
pub(crate) fn mark_entries_withdrawn(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    ids: &[String],
) {
    if ids.is_empty() {
        return;
    }
    let mut entries = read_entries(db, project_id, session_id);
    let mut changed = false;
    for entry in &mut entries {
        if entry.status == "waiting"
            && ids
                .iter()
                .any(|target| target.eq_ignore_ascii_case(&entry.id))
        {
            entry.status = "withdrawn".to_string();
            changed = true;
        }
    }
    if changed {
        let _ = write_entries(db, project_id, session_id, &entries);
    }
}

/// Settles the stored waiting entries of the deleted pages `ids` and answers the chats that had one.
pub(crate) fn settle_gone_pages(
    db: &rusqlite::Connection,
    root_dir: &std::path::Path,
    ids: &[String],
) -> Vec<(String, String)> {
    if ids.is_empty() {
        return Vec::new();
    }
    let chats: Vec<(String, String)> = db
        .prepare(
            "SELECT projectId, sessionId FROM session_chat_resources
            WHERE instr(pagesJson, '\"status\":\"waiting\"') > 0",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .unwrap_or_default();
    let ids: HashSet<&str> = ids.iter().map(String::as_str).collect();
    chats
        .into_iter()
        .filter(|(project_id, session_id)| {
            let mut entries = read_entries(db, project_id, session_id);
            let waiting = entries.iter().any(|entry| {
                entry.kind == "page" && entry.status == "waiting" && ids.contains(entry.id.as_str())
            });
            if !waiting {
                return false;
            }
            repair_linked_pages(root_dir, &mut entries);
            write_entries(db, project_id, session_id, &entries).is_ok()
        })
        .collect()
}

/// Restores a withdrawn Live page entry in `session_chat_resources` back to `"waiting"` when the
/// user undoes "Withdraw page" within the 10-second Undo window.
pub(crate) fn restore_withdrawn_page(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) {
    let mut entries = read_entries(db, project_id, session_id);
    let mut changed = false;
    for entry in &mut entries {
        if entry.kind == "page"
            && entry.status == "withdrawn"
            && entry.id.eq_ignore_ascii_case(page_id)
        {
            entry.status = "waiting".to_string();
            entry.withdrawn_by_user = false;
            entry.withdraw_undo_until_ms = None;
            changed = true;
        }
    }
    if changed {
        let _ = write_entries(db, project_id, session_id, &entries);
    }
}

/// Opens the entry of a page whose answer was taken back again (visual_pages/take_back.rs), before
/// the chat's transcript is next read.
pub(crate) fn reopen_answered_page(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) {
    let mut entries = read_entries(db, project_id, session_id);
    let mut changed = false;
    for entry in &mut entries {
        if entry.kind == "page"
            && matches!(entry.status.as_str(), "answered" | "seen")
            && entry.id.eq_ignore_ascii_case(page_id)
        {
            entry.status = "waiting".to_string();
            entry.settled_at_ms = None;
            entry.answers_offset = None;
            changed = true;
        }
    }
    if changed {
        let _ = write_entries(db, project_id, session_id, &entries);
    }
}

/// Pushes a state frame to the session's open chats, and to its coordinator's when it is a thread
/// (its pages are listed there).
pub(crate) fn announce(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let mut targets = vec![(project_id.to_string(), session_id.to_string())];
    if let Ok(Some(thread)) = crate::coordinators::read_thread(db, project_id, session_id) {
        targets.push(thread.coordinator_key());
    }
    for (project, session) in targets {
        if let Ok(Some(session)) = repository.get_session(&project, &session) {
            crate::session_chat_interactive::emit_session_chat_prompt_state_frame(state, &session);
        }
    }
}

/// A waiting page this gxserver stored itself (`linked_from`) always has an address, and any waiting
/// page leaves the list once its files are deleted here (visual_pages/gone.rs).
///
/// CDXC:LivePages 2026-12-24 WHY:
/// Only a running session's chat is read again on its own, so a sleeping coordinator kept the rows written before linked pages had an address (session_chat_open_questions/unpasted_pages.rs `linked_pages`), and a tap on them still said "That question isn't in this chat any more." after the update. So the rows are put right as they are sent, too.
fn repair_linked_pages(root_dir: &std::path::Path, entries: &mut [ResourceEntry]) {
    let bases: Vec<(String, String, bool)> = entries
        .iter()
        .filter(|entry| entry.kind == "page")
        .filter_map(|entry| {
            let base = entry.url.as_deref()?.rsplit_once("/visual/")?.0;
            Some((
                entry.id.clone(),
                base.to_string(),
                entry.linked_from.is_some(),
            ))
        })
        .collect();
    for entry in entries
        .iter_mut()
        .filter(|entry| entry.kind == "page" && entry.status == "waiting")
    {
        if crate::visual_pages::has_gone_note(root_dir, &entry.id) {
            let answered = crate::visual_pages::page_answered(root_dir, &entry.id);
            entry.status = if answered { "answered" } else { "withdrawn" }.to_string();
            continue;
        }
        if entry.linked_from.is_none() {
            continue;
        }
        if crate::visual_pages::is_page_gone(root_dir, &entry.id) {
            entry.status = "withdrawn".to_string();
        } else if entry.url.is_none() {
            // Its cover's, else any page's this gxserver stored: they share its address.
            entry.url = bases
                .iter()
                .find(|(id, ..)| Some(id) == entry.linked_from.as_ref())
                .or(bases.iter().find(|(.., stored_here)| *stored_here))
                .map(|(_, base, _)| format!("{base}/visual/{}", entry.id));
        }
    }
}

/// The index a session's chat is sent: its own entries and, for a coordinator, the pages each of
/// its threads posted (resolved threads too), as JSON records.
pub(crate) fn frame_index(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Arc<Vec<Value>> {
    frame_index_with_digest(db, project_id, session_id).0
}

/// [`frame_index`] and a digest of its content, which is what the long poll's fingerprint holds:
/// the write counter above moves for a write to ANY session's index (another chat's, in the same
/// process), so a fingerprint that held it was moved by sessions it does not show. The digest
/// moves only when this session's own index (and, for a coordinator, its threads' pages) does.
pub(crate) fn frame_index_with_digest(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> (Arc<Vec<Value>>, u64) {
    let epoch = epoch();
    let key = (project_id.to_string(), session_id.to_string());
    if let Some(hit) = cache().lock().ok().and_then(|cache| {
        cache
            .get(&key)
            .map(|index| (index.entries.clone(), index.digest))
    }) {
        return hit;
    }
    let settled_map =
        crate::session_chat_open_questions::read_settled_timestamps(db, project_id, session_id);
    let overlay = snapshot_settled_pages_overlay();
    let sent_ids: HashSet<String> =
        crate::session_chat_open_questions::read_answers_sent_ids(db, project_id, session_id)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    let root_dir = crate::paths::get_gxserver_paths(None).root_dir;
    let mut own: Vec<ResourceEntry> = read_entries(db, project_id, session_id)
        .into_iter()
        .map(|mut entry| {
            // Normalize legacy coordinator-owned rows written with `thread` (`c5972a619`) on read,
            // so even sessions idle since restart never ship poisoned `thread` fields to clients.
            if let Some(legacy_thread) = entry.thread.take() {
                if entry.from_thread.is_none() {
                    entry.from_thread = Some(legacy_thread);
                }
            }
            apply_immediate_page_settlement(&mut entry, &overlay, &sent_ids);
            let local_settled = settled_map.get(&entry.id.to_ascii_lowercase()).copied();
            let overlay_or_answered_at =
                if entry.kind == "page" && matches!(entry.status.as_str(), "answered" | "seen") {
                    entry.settled_at_ms.or_else(|| {
                        (entry.status == "answered")
                            .then(|| crate::visual_pages::page_answered_at_ms(&root_dir, &entry.id))
                            .flatten()
                    })
                } else {
                    None
                };
            entry.settled_at_ms = if entry.status == "answered" {
                overlay_or_answered_at.or(local_settled)
            } else {
                [overlay_or_answered_at, local_settled]
                    .into_iter()
                    .flatten()
                    .max()
            };
            crate::visual_pages::hydrate_page_resource_entry(&root_dir, &mut entry);
            entry
        })
        .collect();
    repair_linked_pages(&root_dir, &mut own);
    name_page_agents(db, &mut own);
    let mut entries: Vec<Value> = own
        .into_iter()
        .filter_map(|entry| serde_json::to_value(entry).ok())
        .collect();
    let own_ids: HashSet<String> = entries
        .iter()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str))
        .map(str::to_ascii_lowercase)
        .collect();
    let mut sources = HashSet::new();
    let threads = thread_pages_with_overlay(
        db,
        &root_dir,
        project_id,
        session_id,
        &overlay,
        &mut sources,
    );
    let complete = threads.is_ok();
    entries.extend(
        threads
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| !is_coordinators_own(entry, &own_ids)),
    );
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for entry in &entries {
        entry.to_string().hash(&mut hasher);
    }
    let digest = hasher.finish();
    let pages = entries
        .iter()
        .filter(|entry| entry["kind"] == "page")
        .filter_map(|entry| entry["id"].as_str())
        .map(str::to_ascii_lowercase)
        .collect();
    let index = Arc::new(entries);
    if let Ok(mut cache) = cache().lock() {
        if complete && epoch == self::epoch() && db.is_autocommit() {
            cache.insert(
                key,
                CachedIndex {
                    entries: index.clone(),
                    digest,
                    threads: sources,
                    pages,
                },
            );
        }
    }
    (index, digest)
}

/// The pages the threads of coordinator `project_id`/`session_id` posted, each tagged with its
/// thread. Empty for a session that is no coordinator.
fn thread_pages(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> Vec<Value> {
    let overlay = snapshot_settled_pages_overlay();
    let root_dir = crate::paths::get_gxserver_paths(None).root_dir;
    thread_pages_with_overlay(
        db,
        &root_dir,
        project_id,
        session_id,
        &overlay,
        &mut HashSet::new(),
    )
    .unwrap_or_default()
}

/// The stored pages of every session that has an index; `None` for one without pages. Few sessions
/// have any (116 of 1,689 threads on a long-used computer), so the whole list is about a megabyte.
struct KeptPages(HashMap<(String, String), Option<Arc<str>>>);

#[derive(PartialEq)]
struct StoredPages {
    session: (String, String),
    pages: Option<Arc<str>>,
}

impl KeptTable for KeptPages {
    type Row = StoredPages;
    const TABLE: FollowedTable = FollowedTable::SessionChatResources;
    const NAME: &'static str = "session_chat_resources";
    const COLUMNS: &'static str =
        "projectId, sessionId, CASE WHEN pagesJson <> '[]' THEN pagesJson END AS pages";

    fn store() -> &'static Store<Self> {
        static STORE: Store<KeptPages> = Store::new();
        &STORE
    }

    fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredPages> {
        Ok(StoredPages {
            session: (row.get("projectId")?, row.get("sessionId")?),
            pages: row.get::<_, Option<String>>("pages")?.map(Arc::from),
        })
    }

    fn shape(rows: &Rows<StoredPages>, _before: Option<&Self>) -> Self {
        Self(
            rows.values()
                .map(|row| (row.session.clone(), row.pages.clone()))
                .collect(),
        )
    }
}

fn read_pages(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.prepare_cached(
        "SELECT pagesJson FROM session_chat_resources WHERE projectId = ?1 AND sessionId = ?2 AND pagesJson <> '[]'",
    )?
    .query_row([project_id, session_id], |row| row.get(0))
    .optional()
}

fn read_forwarded_pages(
    db: &rusqlite::Connection,
    thread: &str,
) -> rusqlite::Result<HashSet<String>> {
    let stored: Option<String> = db
        .prepare_cached("SELECT value FROM metadata WHERE key = ?1")?
        .query_row(
            [crate::visual_pages::forwarded_thread_pages_key(thread)],
            |row| row.get(0),
        )
        .optional()?;
    Ok(stored
        .and_then(|text| serde_json::from_str(&text).ok())
        .map(lower_case_ids)
        .unwrap_or_default())
}

fn read_answers_sent(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> rusqlite::Result<Option<Value>> {
    let stored: Option<Option<String>> = db
        .prepare_cached(
            "SELECT CASE WHEN json_valid(runtimeSettingsJson)
                         THEN json_extract(runtimeSettingsJson, ?3) END
             FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
        )?
        .query_row(
            rusqlite::params![project_id, session_id, format!("$.{ANSWERS_SENT_KEY}")],
            |row| Ok(row.get(0).ok().flatten()),
        )
        .optional()?;
    Ok(stored
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok()))
}

/// A list of ids in lower case, empty when it is not a list of texts.
fn lower_case_ids(ids: Value) -> HashSet<String> {
    serde_json::from_value::<Vec<String>>(ids)
        .unwrap_or_default()
        .into_iter()
        .map(|id| id.to_ascii_lowercase())
        .collect()
}

/// Fills in the agent of the threads that published `entries`, for their logo once they are closed.
fn name_page_agents(db: &rusqlite::Connection, entries: &mut [ResourceEntry]) {
    let mut agents: HashMap<(String, String), String> = HashMap::new();
    let unnamed = (entries.iter_mut())
        .filter_map(|entry| entry.from_thread.as_mut())
        .filter(|thread| thread.agent.is_empty());
    for thread in unnamed {
        let key = (thread.project_id.clone(), thread.session_id.clone());
        thread.agent = agents
            .entry(key)
            .or_insert_with_key(|(project, session)| {
                crate::inbox_deliveries::agent_of_thread(db, project, session).unwrap_or_default()
            })
            .clone();
    }
}

fn thread_pages_with_overlay(
    db: &rusqlite::Connection,
    root_dir: &std::path::Path,
    project_id: &str,
    session_id: &str,
    overlay: &HashMap<String, (bool, i64)>,
    sources: &mut HashSet<(String, String)>,
) -> rusqlite::Result<Vec<Value>> {
    // Keep even threads with no pages as dependencies. Fetch the session
    // and forwarding record only for threads whose page lists are nonempty.
    let mut pages = Vec::new();
    let coordinator = (project_id.to_string(), session_id.to_string());
    let kept = kept::<KeptPages>(db);
    for (project_id, session_id) in crate::coordinators::list_thread_keys_for(db, &coordinator)? {
        let key = (project_id, session_id);
        let stored = match &kept {
            Some(kept) => kept.0.get(&key).cloned().flatten(),
            None => read_pages(db, &key.0, &key.1)?.map(Arc::from),
        };
        sources.insert(key.clone());
        let (project_id, session_id) = key;
        let Some(mut entries) =
            stored.and_then(|text| serde_json::from_str::<Vec<ResourceEntry>>(&text).ok())
        else {
            continue;
        };
        let forwarded = read_forwarded_pages(db, &format!("{project_id}:{session_id}"))?;
        entries.retain(|entry| !is_forwarded_unpasted(entry, &forwarded));
        if entries.is_empty() {
            continue;
        }
        let session = read_any_session(db, &project_id, &session_id)?;
        let title = session
            .as_deref()
            .map(crate::coordinators::session_title_of)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "Worker".to_string());
        let sent = match &session {
            Some(session) => json_setting(&session["runtimeSettings"], ANSWERS_SENT_KEY),
            // A row this version cannot read as a chat (a newer one wrote it) still counts here.
            None => read_answers_sent(db, &project_id, &session_id)?,
        }
        .map(lower_case_ids)
        .unwrap_or_default();
        let agent = (session.as_deref())
            .and_then(|session| crate::presentation::util::session_agent_icon(None, session))
            .unwrap_or_default();
        let reference = ThreadRef {
            agent,
            title,
            project_id,
            session_id,
        };
        for mut entry in entries {
            apply_immediate_page_settlement(&mut entry, overlay, &sent);
            entry.thread = Some(reference.clone());
            pages.push(entry);
        }
    }
    repair_linked_pages(root_dir, &mut pages);
    Ok(pages
        .into_iter()
        .filter_map(|mut page| {
            crate::visual_pages::hydrate_page_resource_entry(root_dir, &mut page);
            serde_json::to_value(page).ok()
        })
        .collect())
}

/// The session's own pages that ask nothing and still wait to be looked at (lower case ids), as
/// every client lists them.
///
/// CDXC:Coordinators 2026-12-28 WHY:
/// Nine pages the user had opened on 10 December stood in Review as new again on the 28th, and each page published added one more. A session's own list of published pages holds the newest 80 (`PUBLISHED_LIMIT`), and the refresh forgot that a page was opened once it had left that list, while this index, which the Inbox reads, still had it waiting. What keeps an open is that the Inbox still lists the page.
pub(crate) fn waiting_status_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashSet<String> {
    read_entries(db, project_id, session_id)
        .into_iter()
        .filter(|entry| entry.status == "waiting" && entry.seen_only())
        .map(|entry| entry.id.to_ascii_lowercase())
        .collect()
}

/// The pages the threads of coordinator `project_id`/`session_id` published without pasting their
/// block and that still wait (lower case ids): the thread entries the coordinator's chat lifts into
/// its Inbox (gx-chat-core `resource_index::add_linked_pages`), a page that asks nothing as a status.
///
/// CDXC:Coordinators 2026-12-07 WHY:
/// User, of a status from a stopped thread that came back after every open ("WTF man please
/// fix!!"): the open was saved on the coordinator (`pageOpened`), then forgotten by the very next
/// refresh, which keeps only opens of pages the coordinator's own transcript or `ghostex show`
/// list holds (session_chat_open_questions/opened_pages.rs `opened_still_open`). A thread's own page is in
/// neither, so the refresh now also keeps opens of these.
pub(crate) fn waiting_thread_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> HashSet<String> {
    thread_pages(db, project_id, session_id)
        .into_iter()
        .filter_map(|value| serde_json::from_value::<ResourceEntry>(value).ok())
        .filter(|entry| {
            entry.kind == "page"
                && entry.status == "waiting"
                && entry.linked_from.as_deref() == Some("published")
        })
        .map(|entry| entry.id.to_ascii_lowercase())
        .collect()
}

/// Whether a thread's index entry is a page it published with `ghostex show` without pasting its
/// block (`linkedFrom: "published"`) that Ghostex already published again as its coordinator's own
/// page (visual_pages/forward.rs).
///
/// CDXC:Coordinators 2026-12-06 WHY:
/// User, of two Inbox rows for one thread page ("im getting the same one twice fam and one of them is from worker so i can't even mark it seen by clicking archive"): the coordinator's index listed the thread's unpasted page next to the coordinator's copy, and the chat lifts every unpasted entry into the Inbox (gx-chat-core `resource_index::add_linked_pages`). Its Archive could not clear it: the thread's index is only rebuilt while the thread runs, and a closed thread never runs again. The copy is the one row; the thread's entry is left out when the coordinator's index is read, so rows stored before this fix go too.
/// Whether a thread's index entry names a page the coordinator's own index already lists: a page
/// the thread published straight to the coordinator (`ghostex show` from a thread, whose record's
/// `sessionRef` is the coordinator) and then pasted in its own reply. The coordinator's entry is
/// the page's state; the thread's copy is left out.
///
/// CDXC:Coordinators 2026-12-09 WHY:
/// A thread's "Triage" question page showed Withdrawn in the coordinator's chat and left the Inbox
/// a minute after it was published, though nobody withdrew or answered it. The thread had pasted
/// the page's block in its final reply, so its own index listed the page too, as `withdrawn`
/// (the page belongs to another session, `moved_away` in `merge_and_write_with`), and the chat settles a page
/// withdrawn when any index entry for its id says so (gx-chat-core `settled_by_index`).
fn is_coordinators_own(entry: &Value, own_ids: &HashSet<String>) -> bool {
    entry
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| own_ids.contains(&id.to_ascii_lowercase()))
}

fn is_forwarded_unpasted(entry: &ResourceEntry, forwarded: &HashSet<String>) -> bool {
    entry.kind == "page"
        && entry.linked_from.as_deref() == Some("published")
        && forwarded.contains(&entry.id.to_ascii_lowercase())
}

/// Marks every composed index stale, for a change that is not a write to the table (a thread's
/// page forwarded to its coordinator, which leaves the coordinator's index).
pub(crate) fn mark_changed() {
    invalidate_matching(|_, _| true);
}

/// When each session was last checked for a missing index, so a long poll that reads the chat every
/// half second asks the table about it only now and then.
fn last_checked() -> &'static Mutex<HashMap<(String, String), std::time::Instant>> {
    static CHECKED: OnceLock<Mutex<HashMap<(String, String), std::time::Instant>>> =
        OnceLock::new();
    CHECKED.get_or_init(Default::default)
}

/// Makes sure a session that is being read has an index, and so do the threads of a coordinator
/// being read: a stopped session is never swept, and a chat opened on one must not wait for the
/// next time it runs. The reads happen on background threads; the chat is sent the index in the
/// next frame (`store` announces it).
pub(crate) fn ensure_indexed(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    const RECHECK: std::time::Duration = std::time::Duration::from_secs(30);
    let key = (project_id.to_string(), session_id.to_string());
    if let Ok(mut checked) = last_checked().lock() {
        if checked.get(&key).is_some_and(|at| at.elapsed() < RECHECK) {
            return;
        }
        checked.insert(key.clone(), std::time::Instant::now());
    }
    if !has_row(db, project_id, session_id) || lacks_offsets(db, project_id, session_id) {
        start_index(state, project_id, session_id);
    }
    if crate::coordinators::read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some()
    {
        backfill_threads(state, db, project_id, session_id);
    }
}

struct InFlightGuard((String, String));

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut flying) = in_flight().lock() {
            flying.remove(&self.0);
        }
    }
}

type IndexJob = (AppState, String, String);

type IndexQueue = std::sync::Arc<(
    std::sync::Mutex<std::collections::VecDeque<IndexJob>>,
    std::sync::Condvar,
)>;

fn index_worker_queue() -> &'static IndexQueue {
    static QUEUE: std::sync::OnceLock<IndexQueue> = std::sync::OnceLock::new();
    QUEUE.get_or_init(|| {
        let pair = std::sync::Arc::new((
            std::sync::Mutex::new(std::collections::VecDeque::<IndexJob>::new()),
            std::sync::Condvar::new(),
        ));
        // Bounded background pool prevents a 2,000-thread spawn storm when opening a large coordinator.
        for index in 0..4 {
            let worker_pair = std::sync::Arc::clone(&pair);
            let _ = std::thread::Builder::new()
                .name(format!("ghostex-resource-index-{index}"))
                .spawn(move || loop {
                    let job = {
                        let (lock, wake) = &*worker_pair;
                        let mut queue =
                            lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        loop {
                            if let Some(job) = queue.pop_front() {
                                break job;
                            }
                            queue = wake
                                .wait(queue)
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                        }
                    };
                    let (state, project_id, session_id) = job;
                    let _guard = InFlightGuard((project_id.clone(), session_id.clone()));
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        crate::session_chat_open_questions::index_only(
                            &state,
                            &project_id,
                            &session_id,
                        );
                    }))
                    .is_err()
                    {
                        eprintln!(
                            "[gxserver] Resource index worker panicked for {project_id}/{session_id}"
                        );
                    }
                });
        }
        pair
    })
}

fn start_index(state: &AppState, project_id: &str, session_id: &str) {
    let key = (project_id.to_string(), session_id.to_string());
    let started = in_flight()
        .lock()
        .map(|mut flying| flying.insert(key.clone()))
        .unwrap_or(false);
    if !started {
        return;
    }
    let (lock, wake) = &**index_worker_queue();
    if let Ok(mut queue) = lock.lock() {
        queue.push_back((state.clone(), key.0, key.1));
        wake.notify_one();
    } else if let Ok(mut flying) = in_flight().lock() {
        flying.remove(&key);
    }
}

/// The largest reply read back for one resource; a bigger one is not a form someone wrote.
const RECORD_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// The one transcript record that starts at `offset`, decoded like the chat's own reads, with its
/// position set. Reads that record alone: the cost is its own size, however long the file is.
fn read_record_at(
    path: &std::path::Path,
    decode: crate::session_chat::SessionChatLineDecoder,
    offset: u64,
) -> Option<crate::session_chat::SessionChatMessage> {
    use std::io::{BufRead, Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut line = Vec::new();
    std::io::BufReader::new(file.take(RECORD_MAX_BYTES))
        .read_until(b'\n', &mut line)
        .ok()?;
    let line = String::from_utf8(line).ok()?;
    let fallback = crate::session_chat::transcript_fallback_id(path, offset);
    let mut message = decode(line.trim_end_matches(['\n', '\r']), &fallback)?;
    message.byte_offset = Some(offset);
    Some(message)
}

/// `/api/readSessionChatResource` `{projectId, sessionId, id}`: the reply that holds a form, page
/// or chart the session's index lists, and the message that answered it, read back from the
/// transcript by the byte offsets the index kept. The chat asks for it when the reader opens a
/// resource older than the rows it has loaded, so it needs no frame to carry a body and no
/// transcript read: two seeks, whatever the file's size.
///
/// A resource that cannot be read says so (`notFound`): it is not in the index, the index has no
/// position for it yet (it is read again in the background), the transcript is gone, or the
/// record at that position is no longer the one that held it (the transcript was rewritten).
pub(crate) fn read_resource(
    repository: &DomainRepository<'_>,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    id: &str,
) -> Result<Value, crate::domain::DomainStateError> {
    let missing = |message: &str| crate::domain::DomainStateError::not_found(message.to_string());
    let entry = read_entries(db, project_id, session_id)
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| missing("That item is not in this conversation's index."))?;
    let offset = entry
        .offset
        .ok_or_else(|| missing("Ghostex has not recorded where that item sits yet."))?;
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| missing("The session no longer exists."))?;
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(&session).as_deref(),
    )
    .ok_or_else(|| missing("This session has no transcript Ghostex reads."))?;
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        crate::server::read_runtime_text(&session, "agentSessionId").as_deref(),
        crate::server::read_runtime_text(&session, "agentSessionPath").as_deref(),
    )
    .ok_or_else(|| missing("The transcript is not there any more."))?;
    let decode = crate::session_chat::session_chat_line_decoder(agent);
    let holder = read_record_at(&path, decode, offset)
        .ok_or_else(|| missing("The transcript no longer has that reply."))?;
    // The record at that position must still hold the item.
    let holds = serde_json::to_value(&holder)
        .ok()
        .and_then(|value| serde_json::from_value::<ghostex_gx_protocol::ChatMessage>(value).ok())
        .is_some_and(|message| {
            ghostex_gx_chat_core::questions::resource_index::scan_message(&message)
                .iter()
                .any(|held| held.id == id)
        });
    if !holds {
        return Err(missing(
            "The transcript has changed since that was recorded.",
        ));
    }
    let mut messages = vec![serde_json::to_value(&holder).unwrap_or_default()];
    if let Some(answers) = entry
        .answers_offset
        .and_then(|at| read_record_at(&path, decode, at))
    {
        messages.push(serde_json::to_value(&answers).unwrap_or_default());
    }
    Ok(serde_json::json!({ "id": id, "messages": messages }))
}

/// Threads being backfilled right now, so a sweep never starts the same read twice.
fn in_flight() -> &'static Mutex<HashSet<(String, String)>> {
    static IN_FLIGHT: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(Default::default)
}

/// Waits (up to five seconds) for the background index a read started on this session to finish.
#[cfg(test)]
pub(crate) fn wait_for_index_for_test(project_id: &str, session_id: &str) {
    let key = (project_id.to_string(), session_id.to_string());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while in_flight().lock().is_ok_and(|flying| flying.contains(&key))
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Builds the index of every thread of this coordinator that has none yet (a resolved or stopped
/// thread is never swept), once, on background threads.
///
/// CDXC:SessionChat 2026-11-26 WHY: the open-questions sweep calls this for every running
/// coordinator every ten seconds. It read each thread's whole record and asked for its index row
/// one by one (1,972 threads on the profiled Mac), and started a read for every thread whose
/// session is gone, which `index_only` drops without writing the index, so those were started
/// again every sweep.
/// CDXC:SessionChat 2026-12-27 WHY: the one query that replaced it still read the wide row of every
/// thread for its key, 300 MB a minute with 40 working agents (issue #2587), to find nothing nearly
/// always. Both lists now come from memory, and only a thread without an index is looked up.
pub(crate) fn backfill_threads(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) {
    let coordinator = (project_id.to_string(), session_id.to_string());
    let Ok(threads) = crate::coordinators::list_thread_keys_for(db, &coordinator) else {
        return;
    };
    let indexed = kept::<KeptPages>(db);
    for (thread_project_id, thread_session_id) in threads {
        let key = (thread_project_id, thread_session_id);
        let has_index = match &indexed {
            Some(indexed) => indexed.0.contains_key(&key),
            None => has_row(db, &key.0, &key.1),
        };
        if !has_index && session_exists(db, &key.0, &key.1) {
            start_index(state, &key.0, &key.1);
        }
    }
}

fn session_exists(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> bool {
    db.prepare_cached("SELECT 1 FROM sessions WHERE projectId = ?1 AND sessionId = ?2")
        .and_then(|mut statement| statement.exists([project_id, session_id]))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::get_gxserver_paths;
    use crate::storage::{initialize_gxserver_storage, open_gxserver_database};

    fn database() -> (tempfile::TempDir, crate::storage::GxserverDatabase) {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        initialize_gxserver_storage(&paths).expect("storage init");
        let db = open_gxserver_database(&paths).expect("open db");
        (temp, db)
    }

    fn entry(id: &str, kind: &str, status: &str, at: i64) -> ResourceEntry {
        ResourceEntry {
            id: id.to_string(),
            kind: kind.to_string(),
            title: format!("About {id}"),
            status: status.to_string(),
            at_ms: Some(at),
            url: (kind == "page").then(|| format!("http://127.0.0.1:1/visual/{id}")),
            ..ResourceEntry::default()
        }
    }

    /// The first read of a session writes its index even when it holds nothing, so a backfill is
    /// never repeated; a read that finds nothing new writes nothing.
    #[test]
    fn the_first_read_marks_the_session_backfilled_and_later_reads_write_only_changes() {
        let (_temp, db) = database();
        assert!(!has_row(&db, "p", "s"));
        let mut stored = None;
        assert!(merge_and_write(&db, "p", "s", &mut stored, Vec::new()));
        assert!(has_row(&db, "p", "s"));
        assert!(
            !merge_and_write(&db, "p", "s", &mut stored, Vec::new()),
            "a read that finds nothing new writes nothing"
        );
        let found = vec![entry("a", "form", "waiting", 1)];
        assert!(merge_and_write(&db, "p", "s", &mut stored, found.clone()));
        assert!(!merge_and_write(&db, "p", "s", &mut stored, found));
        assert_eq!(read_entries(&db, "p", "s").len(), 1);
    }

    /// A transcript that was compacted or rewritten no longer holds the old entries; the index
    /// still does, and the count survives a restart (a new ledger loads the table).
    #[test]
    fn the_index_survives_a_compaction_and_a_restart() {
        let (_temp, db) = database();
        let mut stored = None;
        let before: Vec<ResourceEntry> = (0..300)
            .map(|n| {
                entry(
                    &format!("r{n}"),
                    if n % 5 == 0 { "page" } else { "form" },
                    "answered",
                    n,
                )
            })
            .collect();
        merge_and_write(&db, "p", "s", &mut stored, before);
        // Compaction: the rewritten transcript holds only the newest 40.
        let after: Vec<ResourceEntry> = (260..300)
            .map(|n| {
                entry(
                    &format!("r{n}"),
                    if n % 5 == 0 { "page" } else { "form" },
                    "answered",
                    n,
                )
            })
            .collect();
        merge_and_write(&db, "p", "s", &mut stored, after);
        assert_eq!(
            read_entries(&db, "p", "s").len(),
            300,
            "nothing was dropped"
        );
        // A restart: a fresh ledger (nothing cached) reads the same table, and a status that moved
        // is updated in place.
        let mut restarted = None;
        let moved = vec![entry("r299", "form", "withdrawn", 299)];
        merge_and_write(&db, "p", "s", &mut restarted, moved);
        let entries = read_entries(&db, "p", "s");
        assert_eq!(entries.len(), 300);
        assert_eq!(entries.last().map(|e| e.status.as_str()), Some("withdrawn"));
    }

    /// A coordinator's frame lists its own entries and the pages (only pages) of every thread it
    /// has, resolved ones included, each with the thread it came from.
    #[test]
    fn a_coordinators_index_adds_the_pages_its_threads_posted() {
        // Ids no other test uses: the composed index is cached process-wide by project and session.
        let (_temp, db) = database();
        crate::coordinators::link_thread(&db, "cip", "ci-thread-a", "cip", "ci-coord", "task a")
            .unwrap();
        crate::coordinators::link_thread(&db, "cip", "ci-thread-b", "cip", "ci-coord", "task b")
            .unwrap();
        crate::coordinators::set_thread_resolved(&db, "cip", "ci-thread-b", true).unwrap();
        crate::coordinators::link_thread(&db, "cip", "ci-stranger", "cip", "ci-other-coord", "")
            .unwrap();
        let mut none = None;
        merge_and_write(
            &db,
            "cip",
            "ci-coord",
            &mut none,
            vec![entry("mine", "form", "answered", 1)],
        );
        let mut a = None;
        merge_and_write(
            &db,
            "cip",
            "ci-thread-a",
            &mut a,
            vec![
                entry("a-page", "page", "other", 2),
                entry("a-form", "form", "waiting", 3),
                entry("a-chart", "chart", "other", 4),
            ],
        );
        let mut b = None;
        merge_and_write(
            &db,
            "cip",
            "ci-thread-b",
            &mut b,
            vec![entry("b-page", "page", "other", 5)],
        );
        let mut other = None;
        merge_and_write(
            &db,
            "cip",
            "ci-stranger",
            &mut other,
            vec![entry("x-page", "page", "other", 6)],
        );

        let index = frame_index(&db, "cip", "ci-coord");
        let ids: Vec<&str> = index.iter().filter_map(|v| v["id"].as_str()).collect();
        assert_eq!(
            ids,
            ["mine", "a-page", "b-page"],
            "own entries, then thread pages only"
        );
        let thread_of = |id: &str| {
            index
                .iter()
                .find(|v| v["id"] == id)
                .and_then(|v| v["thread"]["sessionId"].as_str())
                .map(str::to_string)
        };
        assert_eq!(thread_of("a-page").as_deref(), Some("ci-thread-a"));
        assert_eq!(thread_of("b-page").as_deref(), Some("ci-thread-b"));
        assert_eq!(thread_of("mine"), None);
        // A thread's own chat lists its own entries and nothing else.
        assert_eq!(frame_index(&db, "cip", "ci-thread-a").len(), 3);
        assert_eq!(
            *frame_index(&db, "cip", "ci-coord"),
            *index,
            "read again, the same list"
        );
        let mut c = None;
        merge_and_write(
            &db,
            "cip",
            "ci-thread-a",
            &mut c,
            vec![entry("a-page-2", "page", "other", 7)],
        );
        assert_eq!(frame_index(&db, "cip", "ci-coord").len(), 4);
    }

    #[test]
    fn cached_page_lists_follow_a_late_link_move_and_unlink() {
        use crate::coordinators::{link_thread, unlink_thread};
        let (_temp, db) = database();
        let first = || frame_index(&db, "owner", "late-first");
        let next = || frame_index(&db, "owner", "late-next");
        assert!(first().is_empty() && next().is_empty());
        link_thread(&db, "worker", "late-source", "owner", "late-first", "task").unwrap();
        // Cache the list again before the new thread has any resources.
        assert!(first().is_empty());
        write_entries(
            &db,
            "worker",
            "late-source",
            &[entry("late-page", "page", "waiting", 1)],
        )
        .unwrap();
        assert_eq!(first()[0]["id"], "late-page");
        link_thread(&db, "worker", "late-source", "owner", "late-next", "task").unwrap();
        assert!(first().is_empty());
        assert_eq!(next()[0]["thread"]["sessionId"], "late-source");
        unlink_thread(&db, "worker", "late-source").unwrap();
        assert!(next().is_empty());
    }

    #[test]
    fn a_linked_page_stored_without_an_address_is_sent_with_its_covers() {
        let (_temp, db) = database();
        let mut cover = entry("cover", "page", "waiting", 1);
        cover.linked_from = Some("published".into());
        cover.url = Some("http://127.0.0.1:58744/visual/cover".into());
        let mut section = entry("section", "page", "waiting", 2);
        section.linked_from = Some("cover".into());
        section.url = None;
        write_entries(&db, "asleep", "linked", &[cover, section]).unwrap();
        let sent = frame_index(&db, "asleep", "linked");
        assert_eq!(sent[1]["url"], "http://127.0.0.1:58744/visual/section");
    }

    /// The open of a page that left the newest 80 is kept for as long as the Inbox lists the page.
    #[test]
    fn a_status_page_waits_until_it_is_settled_however_old_it_is() {
        let (_temp, db) = database();
        let mut old = entry("Old-Status", "page", "waiting", 1);
        old.linked_from = Some("published".into());
        old.awaits_seen = true;
        let mut asks = entry("asks", "page", "waiting", 2);
        asks.untagged_questions = true;
        let mut read = entry("read", "page", "answered", 3);
        read.awaits_seen = true;
        write_entries(&db, "statuses", "own", &[old, asks, read]).unwrap();
        assert_eq!(
            waiting_status_page_ids(&db, "statuses", "own"),
            HashSet::from(["old-status".to_string()])
        );
    }

    #[test]
    fn only_a_stored_page_whose_files_are_gone_leaves_the_list() {
        let root = tempfile::tempdir().unwrap();
        let gone = "0123456789abcdef0123456789abcdef";
        let list = || {
            let mut stored = entry(gone, "page", "waiting", 1);
            stored.linked_from = Some("published".into());
            // One a reply holds may live on another computer.
            let pasted = entry(gone, "page", "waiting", 1);
            vec![stored, pasted]
        };
        let mut entries = list();
        repair_linked_pages(root.path(), &mut entries);
        assert_eq!(entries[0].status, "waiting", "no pages folder at all");
        std::fs::create_dir_all(root.path().join("visual-pages")).unwrap();
        repair_linked_pages(root.path(), &mut entries);
        assert_eq!(entries[0].status, "withdrawn");
        assert_eq!(entries[1].status, "waiting");
    }

    #[test]
    fn cached_page_status_tracks_answers_withdrawals_undo_and_forwarding() {
        let (_temp, db) = database();
        let id = "index-cache-page";
        let mut page = entry(id, "page", "waiting", 1);
        page.linked_from = Some("published".into());
        let chat = || frame_index(&db, "icp", "ic-source");
        let parent = || frame_index(&db, "icp", "ic-parent");
        crate::coordinators::link_thread(&db, "icp", "ic-source", "icp", "ic-parent", "").unwrap();
        write_entries(&db, "icp", "ic-source", &[page]).unwrap();
        assert_eq!(chat()[0]["status"], "waiting");
        assert_eq!(parent()[0]["status"], "waiting");
        note_page_answered_immediately(id, true, 1234);
        assert_eq!(chat()[0]["status"], "seen");
        assert_eq!(parent()[0]["status"], "seen");
        forget_page_answered_immediately(id);
        assert_eq!(parent()[0]["status"], "waiting");
        mark_entries_withdrawn(&db, "icp", "ic-source", &[id.into()]);
        assert_eq!(parent()[0]["status"], "withdrawn");
        restore_withdrawn_page(&db, "icp", "ic-source", id);
        assert_eq!(parent()[0]["status"], "waiting");
        crate::visual_pages::note_forwarded_thread_pages(&db, "icp:ic-source", &[id.into()]);
        assert!(parent().is_empty());
        assert_eq!(chat()[0]["status"], "waiting");
    }

    /// The digest the long poll's fingerprint holds moves for this session's own index (and a
    /// coordinator's threads' pages), and not for a write to another session's index: the write
    /// counter moves for all of them, which woke every poller whenever any chat indexed.
    #[test]
    fn the_index_digest_moves_only_for_the_sessions_own_index() {
        // Ids no other test uses: the composed index is cached process-wide by project and session.
        let (_temp, db) = database();
        crate::coordinators::link_thread(&db, "dgp", "dg-thread", "dgp", "dg-coord", "task a")
            .unwrap();
        let digest = |session: &str| frame_index_with_digest(&db, "dgp", session).1;
        let (mine, coord) = (digest("dg-mine"), digest("dg-coord"));
        let mut other = None;
        merge_and_write(
            &db,
            "dgp",
            "dg-stranger",
            &mut other,
            vec![entry("x-page", "page", "other", 1)],
        );
        assert_eq!(
            digest("dg-mine"),
            mine,
            "another session's write is not mine"
        );
        assert_eq!(digest("dg-coord"), coord, "nor its coordinator's");
        let mut own = None;
        merge_and_write(
            &db,
            "dgp",
            "dg-mine",
            &mut own,
            vec![entry("m-form", "form", "waiting", 2)],
        );
        assert_ne!(digest("dg-mine"), mine, "its own write moves it");
        let mut thread = None;
        merge_and_write(
            &db,
            "dgp",
            "dg-thread",
            &mut thread,
            vec![entry("t-page", "page", "other", 3)],
        );
        assert_ne!(
            digest("dg-coord"),
            coord,
            "a thread's page moves its coordinator's"
        );
    }

    fn claude_line(kind: &str, uuid: &str, text: &str) -> String {
        let message = if kind == "assistant" {
            serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": text}]})
        } else {
            serde_json::json!({"role": "user", "content": text})
        };
        serde_json::json!({
            "type": kind, "uuid": uuid, "parentUuid": null, "isSidechain": false,
            "timestamp": "2026-10-30T10:00:00.000Z", "sessionId": "s", "cwd": "/x", "message": message,
        })
        .to_string()
    }

    /// The index keeps each reply's byte offset (and the answers message's), and `read_record_at`
    /// reads exactly that record back by seeking, past any amount of unrelated transcript.
    #[test]
    fn a_resource_is_read_back_by_its_offset_past_a_long_transcript() {
        use crate::session_chat::{
            read_incremental_transcript_messages, session_chat_line_decoder,
            SessionChatIncrementalState, SessionChatTranscriptAgent,
        };
        let form = "```questions\n{\"title\":\"Pick\",\"questions\":[{\"tag\":\"Q1\",\"title\":\"Which?\",\"choices\":[\"A\",\"B\"]}]}\n```";
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("t.jsonl");
        let filler = "x".repeat(20_000);
        let mut text = String::new();
        // About 20 MB of other replies before the form, then the form, more filler, the answers.
        for n in 0..1_000 {
            text.push_str(&claude_line("assistant", &format!("f{n}"), &filler));
            text.push('\n');
        }
        text.push_str(&claude_line(
            "assistant",
            "the-form",
            &format!("Here.\n\n{form}"),
        ));
        text.push('\n');
        for n in 0..50 {
            text.push_str(&claude_line("assistant", &format!("g{n}"), &filler));
            text.push('\n');
        }
        let form_id = ghostex_gx_chat_core::transcript::question_forms::form_id(
            form.trim_start_matches("```questions\n")
                .trim_end_matches("\n```"),
        );
        let answers = format!(
            "<ghostex-page-answers page=\"{form_id}\" title=\"Pick\">{{\"Which?\":\"A\"}}</ghostex-page-answers>"
        );
        text.push_str(&claude_line("user", "the-answers", &answers));
        text.push('\n');
        std::fs::write(&path, &text).unwrap();

        // The ledger reads the whole file the way a sweep does and records the offsets.
        let mut ledger = crate::session_chat_open_questions::Ledger::default();
        let mut state = SessionChatIncrementalState::default();
        let decode = session_chat_line_decoder(SessionChatTranscriptAgent::Claude);
        let read =
            read_incremental_transcript_messages(&path, &mut state, decode, None, None, None, None)
                .unwrap();
        ledger.observe(read);
        let index = ledger.index(&[], None, |_| false);
        let entry = index
            .iter()
            .find(|e| e.kind == "form")
            .expect("the form is indexed");
        assert_eq!(entry.status, "answered");
        let at = text
            .find(&claude_line(
                "assistant",
                "the-form",
                &format!("Here.\n\n{form}"),
            ))
            .unwrap() as u64;
        let answers_at = text
            .find(&claude_line("user", "the-answers", &answers))
            .unwrap() as u64;
        assert_eq!(entry.offset, Some(at));
        assert_eq!(entry.answers_offset, Some(answers_at));
        assert_eq!(
            entry.turn_end,
            Some(answers_at),
            "the next user message ends the reply's turn"
        );

        // Reading it back touches the records at those two offsets only.
        let holder = read_record_at(&path, decode, at).expect("the form's reply");
        assert!(holder.byte_offset == Some(at));
        let body = serde_json::to_value(&holder).unwrap().to_string();
        assert!(body.contains("Which?"));
        let answered = read_record_at(&path, decode, answers_at).expect("the answers");
        assert!(serde_json::to_value(&answered)
            .unwrap()
            .to_string()
            .contains("ghostex-page-answers"));
        // A position in the middle of a record reads nothing that decodes.
        assert!(read_record_at(&path, decode, at + 7).is_none());
    }

    /// Synchronous immediate page settlement prevents any `sessionChatState` frame or
    /// `open_question_count` calculation from emitting `waiting` between `POST /visual/<id>/answers`
    /// and the async transcript/resource refresh.
    #[test]
    fn immediate_page_settlement_masks_waiting_and_reverses_on_forget() {
        let page_id = "deadbeef000011112222333344445555";
        let mut entry: ResourceEntry = serde_json::from_value(serde_json::json!({
            "kind": "page",
            "id": page_id,
            "title": "Rollout check",
            "url": format!("http://127.0.0.1:58931/visual/{page_id}"),
            "status": "waiting",
            "tags": ["Q1"],
            "atMs": 1_794_358_800_000_i64,
        }))
        .unwrap();
        assert!(!is_page_answered_immediately(page_id));

        note_page_answered_immediately(page_id, false, 1_794_358_805_000);
        assert!(is_page_answered_immediately(page_id));

        let overlay = snapshot_settled_pages_overlay();
        apply_immediate_page_settlement(&mut entry, &overlay, &HashSet::new());
        assert_eq!(entry.status, "answered");
        assert_eq!(entry.settled_at_ms, Some(1_794_358_805_000));

        // Open-question count for sidebar presentation immediately excludes the settled page too.
        let session = serde_json::json!({
            "runtimeSettings": {
                "sessionChatOpenQuestions": {
                    "count": 1,
                    "ids": [page_id],
                }
            }
        });
        assert_eq!(
            crate::session_chat_open_questions::open_question_count(&session),
            0
        );

        // Monotonic inboxVersion strictly advances per session.
        let v1 = crate::session_chat_queue::current_inbox_version("p-test", "s-test");
        let v2 = crate::session_chat_queue::bump_inbox_version("p-test", "s-test");
        let v3 = crate::session_chat_queue::bump_inbox_version("p-test", "s-test");
        assert!(v2 > v1 && v3 > v2);
        // And a later gxserver run starts ahead of every version this one can reach, so a client
        // that kept a sleeping chat never takes the new run's Inbox for an old one.
        assert!(v1 > 1_700_000_000_000);

        // Forgetting restores waiting state (for Mark as unread on seen-only pages).
        forget_page_answered_immediately(page_id);
        assert!(!is_page_answered_immediately(page_id));
        assert_eq!(
            crate::session_chat_open_questions::open_question_count(&session),
            1
        );
    }
}
