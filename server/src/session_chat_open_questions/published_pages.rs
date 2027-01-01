//! Pages the agent published or linked in this chat.

use super::*;

/// Where the pages opened through a link on this session's published cover page are kept (page
/// ids): they answer to this session and wait like the cover's own card until answered or marked
/// as read, though no reply holds them (`note_linked_page`).
pub(super) const LINKED_KEY: &str = "sessionChatLinkedPages";
/// How many linked pages a session keeps at most; the oldest are dropped first.
const LINKED_LIMIT: usize = 200;
/// Where pages published by this session via `ghostex show` are kept (page ids), so gxserver can
/// still put one in Needs you if the agent never pasted its ```visual block, and refuse duplicate
/// question tags across same-turn publishes (work-items review Card 2).
pub(super) const PUBLISHED_KEY: &str = "sessionChatPublishedPages";
/// Unpasted `ghostex show` page ids we have already notified the user about, persisted so a
/// gxserver restart never re-rings old pages and the 10-second sweep can notify once per page
/// even when a turn-end hook was missed (Q673).
pub(super) const PUBLISHED_NOTIFIED_KEY: &str = "sessionChatPublishedPagesNotified";
/// How many published pages a session keeps at most; the oldest are dropped first.
pub(super) const PUBLISHED_LIMIT: usize = 80;

/// Whether `tag` on a published page with anchor time `anchor_ms` is withdrawn, superseded by a
/// later chat ask, or answered in plain user words.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PublishedTagStatus {
    Open,
    Withdrawn,
    Superseded,
    AnsweredInWords,
}

pub(super) fn published_tag_status(
    tag: &str,
    anchor_ms: Option<i64>,
    tag_times: &TranscriptTagTimes,
    cli_withdrawn: &HashMap<String, i64>,
) -> PublishedTagStatus {
    let upper = tag.trim().to_ascii_uppercase();
    if let Some(&w) = cli_withdrawn.get(&upper) {
        if anchor_ms.is_none_or(|a| w >= a) {
            return PublishedTagStatus::Withdrawn;
        }
    }
    if let Some(&w) = tag_times.withdrawn.get(&upper) {
        if time_at_or_after(w, anchor_ms) {
            return PublishedTagStatus::Withdrawn;
        }
    }
    if let Some(&asked) = tag_times.asked.get(&upper) {
        if matches!((asked, anchor_ms), (Some(a), Some(an)) if a > an) {
            return PublishedTagStatus::Superseded;
        }
    }
    if let Some(&said) = tag_times.said.get(&upper) {
        if strict_time_at_or_after(said, anchor_ms) {
            return PublishedTagStatus::AnsweredInWords;
        }
    }
    PublishedTagStatus::Open
}

/// Whether `id` is a page that was answered, retired or deleted.
pub(super) fn page_is_over(root: &std::path::Path, id: &str) -> bool {
    crate::visual_pages::page_id_of(id).is_some()
        && (crate::visual_pages::is_page_retired(root, id)
            || crate::visual_pages::page_answered(root, id))
}

/// Updates the session's `LINKED_KEY` (and `OPENED_KEY` when `awaits_seen`) on an existing SQLite
/// connection without opening a second connection or calling `refresh`. Safe to call inside an
/// active transaction (skips pre-commit prompt-state emission when `!db.is_autocommit()`).
pub(crate) fn note_linked_page_on_db(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    page_id: &str,
    awaits_seen: bool,
) -> bool {
    let mut changed = false;
    let mut linked = read_id_list(db, project_id, session_id, LINKED_KEY);
    if !linked
        .iter()
        .any(|known| known.eq_ignore_ascii_case(page_id))
    {
        linked.push(page_id.to_string());
        if linked.len() > LINKED_LIMIT {
            linked.drain(..linked.len() - LINKED_LIMIT);
        }
        if write_id_list(state, db, project_id, session_id, LINKED_KEY, &linked).is_err() {
            return false;
        }
        changed = true;
    }
    if awaits_seen {
        let mut opened = read_opened_page_ids(db, project_id, session_id);
        if !opened
            .iter()
            .any(|known| known.eq_ignore_ascii_case(page_id))
        {
            opened.push(page_id.to_string());
            if opened.len() > OPENED_LIMIT {
                opened.drain(..opened.len() - OPENED_LIMIT);
            }
            let _ = write_id_list(state, db, project_id, session_id, OPENED_KEY, &opened);
            changed = true;
        }
    }
    changed
}

/// A reader opened `page_id` through a link on a cover page `session_ref` published, and the page
/// answers to that session (visual_pages/file_page.rs `page_for_cover_link`, where the decision
/// lives): the session lists it from now on, as opened (a page that asks nothing leaves the count
/// once opened, as any page does), until its answers or its Mark as read come back. Nothing reaches
/// the agent. Blocking.
pub(crate) fn note_linked_page(
    state: &AppState,
    session_ref: &str,
    page_id: &str,
    awaits_seen: bool,
) {
    let (Some(project_id), Some(session_id)) =
        crate::agent_hooks::probing::parse_global_session_ref(session_ref)
    else {
        return;
    };
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    if note_linked_page_on_db(state, &db, &project_id, &session_id, page_id, awaits_seen) {
        refresh(state, &project_id, &session_id, None);
    }
}

/// Compensates in SQLite when `visual_pages::repoint_page_session` fails post-commit during
/// coordinator import/handoff, restoring the page onto `source` (matching its unchanged
/// `<id>.json` `sessionRef` on disk) instead of stranding it off both Inboxes.
pub(crate) fn restore_failed_page_move_on_db(
    state: &AppState,
    db: &rusqlite::Connection,
    source: &(String, String),
    dest: &(String, String),
    page_id: &str,
    linked_awaits_seen: Option<bool>,
) {
    let _ = crate::coordinators::in_write_transaction(db, |db| {
        let dest_key = if linked_awaits_seen.is_some() {
            LINKED_KEY
        } else {
            PUBLISHED_KEY
        };
        let mut dest_ids = read_id_list(db, &dest.0, &dest.1, dest_key);
        let dest_before = dest_ids.len();
        dest_ids.retain(|known| !known.eq_ignore_ascii_case(page_id));
        if dest_ids.len() != dest_before {
            let _ = write_id_list_changed(state, db, &dest.0, &dest.1, dest_key, &dest_ids);
        }
        if linked_awaits_seen == Some(true) {
            let mut opened = read_opened_page_ids(db, &dest.0, &dest.1);
            let before = opened.len();
            opened.retain(|known| !known.eq_ignore_ascii_case(page_id));
            if opened.len() != before {
                remove_timestamp_entry(db, &dest.0, &dest.1, OPENED_AT_KEY, page_id);
                let _ = write_id_list_changed(state, db, &dest.0, &dest.1, OPENED_KEY, &opened);
            }
        }
        let mut removed = read_removed_ids(db, &source.0, &source.1);
        let removed_before = removed.len();
        removed.retain(|known| !known.eq_ignore_ascii_case(page_id));
        if removed.len() != removed_before {
            remove_timestamp_entry(db, &source.0, &source.1, REMOVED_AT_KEY, page_id);
            let _ = write_id_list_changed(state, db, &source.0, &source.1, REMOVED_KEY, &removed);
        }
        if let Some(awaits_seen) = linked_awaits_seen {
            note_linked_page_on_db(state, db, &source.0, &source.1, page_id, awaits_seen);
        } else {
            let mut src_pub = read_id_list(db, &source.0, &source.1, PUBLISHED_KEY);
            if !src_pub
                .iter()
                .any(|known| known.eq_ignore_ascii_case(page_id))
            {
                src_pub.push(page_id.to_string());
                let _ =
                    write_id_list_changed(state, db, &source.0, &source.1, PUBLISHED_KEY, &src_pub);
            }
        }
        crate::session_chat_resources::restore_withdrawn_page(db, &source.0, &source.1, page_id);
        crate::session_chat_resources::invalidate_session(&source.0, &source.1);
        crate::session_chat_resources::invalidate_session(&dest.0, &dest.1);
        Ok(())
    });
}

pub(super) fn published_tags_cache(
) -> &'static Mutex<HashMap<(String, String), HashMap<String, bool>>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, String), HashMap<String, bool>>>> =
        OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Cached tag states (`tag -> settled`) for pages published by `(project_id, session_id)` via
/// `ghostex show`, read without DB access inside `WorkContext::wait`.
pub(crate) fn cached_published_page_tags(
    project_id: &str,
    session_id: &str,
) -> HashMap<String, bool> {
    published_tags_cache()
        .lock()
        .ok()
        .and_then(|cache| {
            cache
                .get(&(project_id.to_string(), session_id.to_string()))
                .cloned()
        })
        .unwrap_or_default()
}

/// Page ids opened through cover-page links on `(project_id, session_id)`.
pub(crate) fn read_linked_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, LINKED_KEY)
}

/// Drops `ids` from `key`'s `sessionChatPublishedPages` (used when moving or retiring superseded
/// pages off a source coordinator during `coordinator import`) without touching disk records.
pub(crate) fn forget_published_pages(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &(String, String),
    ids: &[String],
) {
    if ids.is_empty() {
        return;
    }
    let mut published = read_id_list(db, &key.0, &key.1, PUBLISHED_KEY);
    let before = published.len();
    published.retain(|known| {
        !ids.iter()
            .any(|drop_id| known.eq_ignore_ascii_case(drop_id))
    });
    if published.len() != before {
        let _ = write_id_list(state, db, &key.0, &key.1, PUBLISHED_KEY, &published);
        if db.is_autocommit() {
            let _ = published_page_tags(&state.paths.root_dir, db, key);
        }
    }
}

/// Page ids published by `(project_id, session_id)` via `ghostex show`.
pub(crate) fn read_published_page_ids(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<String> {
    read_id_list(db, project_id, session_id, PUBLISHED_KEY)
}

/// A page that came from another chat of its person: with the chat from another computer
/// (joined_chat/open_asks.rs), or from the coordinator before this one (coordinators/import.rs).
/// They were told about it there, so it is listed here without another notification.
pub(crate) fn note_moved_in_page(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &(String, String),
    page_id: &str,
) {
    note_published_page(state, db, key, page_id);
    let changed = crate::coordinators::in_write_transaction(db, |db| {
        let mut notified = read_id_list(db, &key.0, &key.1, PUBLISHED_NOTIFIED_KEY);
        notified.push(page_id.to_string());
        Ok(
            write_id_list_changed(state, db, &key.0, &key.1, PUBLISHED_NOTIFIED_KEY, &notified)
                .unwrap_or(false),
        )
    })
    .unwrap_or(false);
    if changed && db.is_autocommit() {
        emit_id_list_changed(state, db, &key.0, &key.1);
    }
}

/// Records `page_id` as published by `key` via `ghostex show` and updates the cached tag map.
pub(crate) fn note_published_page(
    state: &AppState,
    db: &rusqlite::Connection,
    key: &(String, String),
    page_id: &str,
) {
    // One write transaction for the read, append and write: Lead workers publish into their
    // Lead's list at the same time, and a plain read-then-write let one drop the other's page.
    let changed = crate::coordinators::in_write_transaction(db, |db| {
        let mut published = read_id_list(db, &key.0, &key.1, PUBLISHED_KEY);
        let mut wrote = false;
        if !published
            .iter()
            .any(|known| known.eq_ignore_ascii_case(page_id))
        {
            published.push(page_id.to_string());
            if published.len() > PUBLISHED_LIMIT {
                // Drop already-settled, removed, retired, or repointed pages before trimming active
                // ones so importing/publishing several active pages never evicts a live page.
                let removed: HashSet<String> = read_id_list(db, &key.0, &key.1, REMOVED_KEY)
                    .into_iter()
                    .map(|id| id.to_ascii_lowercase())
                    .collect();
                let retired: HashSet<String> =
                    crate::visual_pages::read_retired_page_ids(db, &key.0, &key.1)
                        .into_iter()
                        .map(|id| id.to_ascii_lowercase())
                        .collect();
                let root = &state.paths.root_dir;
                let mut excess = published.len() - PUBLISHED_LIMIT;
                published.retain(|known| {
                    if excess == 0 || known.eq_ignore_ascii_case(page_id) {
                        return true;
                    }
                    let lower = known.to_ascii_lowercase();
                    let inactive = removed.contains(&lower)
                        || retired.contains(&lower)
                        || match crate::visual_pages::read_published_page_summary(
                            root, known, &key.0, &key.1,
                        ) {
                            crate::visual_pages::PublishedPageSummaryRead::Found(summary) => {
                                summary.answered
                            }
                            crate::visual_pages::PublishedPageSummaryRead::NotApplicable => true,
                            // Retain candidates whose record or HTML read transiently failed so we
                            // never evict an active page ahead of later settled candidates.
                            crate::visual_pages::PublishedPageSummaryRead::ReadFailed => false,
                        };
                    if inactive {
                        excess -= 1;
                        false
                    } else {
                        true
                    }
                });
                if published.len() > PUBLISHED_LIMIT {
                    published.drain(..published.len() - PUBLISHED_LIMIT);
                }
            }
            wrote = write_id_list_changed(state, db, &key.0, &key.1, PUBLISHED_KEY, &published)
                .unwrap_or(false);
        }
        Ok(wrote)
    })
    .unwrap_or(false);
    if changed && db.is_autocommit() {
        emit_id_list_changed(state, db, &key.0, &key.1);
    }
    if db.is_autocommit() {
        let _ = published_page_tags(&state.paths.root_dir, db, key);
    }
}

/// Question tags on unretired pages published by `key` via `ghostex show`, and on the sections
/// opened through their links:
/// `TAG -> (answered, page_id, page_title)`. Refreshes the in-memory `published_tags_cache`.
pub(crate) fn published_page_tags(
    root_dir: &Path,
    db: &rusqlite::Connection,
    key: &(String, String),
) -> HashMap<String, (bool, String, String)> {
    let ids = read_published_page_ids(db, &key.0, &key.1);
    let cli_withdrawn = read_withdrawn_tags(db, &key.0, &key.1);
    let ledger_key = crate::server::session_observer_key(&key.0, &key.1);
    let tag_times = ledgers()
        .lock()
        .ok()
        .and_then(|map| map.get(&ledger_key).cloned())
        .and_then(|entry| entry.try_lock().ok().map(|ledger| ledger.tag_times.clone()))
        .unwrap_or_default();
    let mut out: HashMap<String, (bool, String, String)> = HashMap::new();
    let mut simple: HashMap<String, bool> = HashMap::new();
    for id in ids {
        let Some(summary) =
            crate::visual_pages::published_page_summary(root_dir, &id, &key.0, &key.1)
        else {
            continue;
        };
        if summary.retired && !summary.answered {
            continue;
        }
        let anchor_ms = summary.imported_ms.or(summary.created_ms);
        for tag in summary.tags {
            let upper = tag.to_ascii_uppercase();
            let settled = summary.answered
                || published_tag_status(&upper, anchor_ms, &tag_times, &cli_withdrawn)
                    != PublishedTagStatus::Open;
            simple.insert(upper.clone(), settled);
            out.insert(upper, (settled, summary.id.clone(), summary.title.clone()));
        }
    }
    // The sections opened through links on those pages ask under tags of this chat too.
    for id in read_linked_page_ids(db, &key.0, &key.1) {
        let Some(summary) = crate::visual_pages::linked_page_summary(root_dir, &id, &key.0, &key.1)
        else {
            continue;
        };
        for tag in summary.tags {
            let settled = summary.answered
                || published_tag_status(&tag, summary.created_ms, &tag_times, &cli_withdrawn)
                    != PublishedTagStatus::Open;
            simple.entry(tag.clone()).or_insert(settled);
            out.entry(tag)
                .or_insert_with(|| (settled, id.clone(), summary.title.clone()));
        }
    }
    if let Ok(mut cache) = published_tags_cache().lock() {
        if simple.is_empty() {
            cache.remove(key);
        } else {
            cache.insert(key.clone(), simple);
        }
    }
    out
}
