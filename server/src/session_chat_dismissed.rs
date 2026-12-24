//! The questions the user dismissed (or marked read) that the session's agent has not been told of
//! yet. Dismiss sends the agent nothing at the time: each dismissal is kept here by session, and
//! the next message the agent gets anyway (the user's own, a queued one, a thread report) carries
//! them in its hidden `<ghostex-system>` note (session_chat_queue_runtime/send.rs
//! `send_ghostex_notes`, the words in gx-chat-core `session::appended_notes::dismissed_note`).
//! They are forgotten once that note is delivered.
//!
//! CDXC:SessionChat 2026-11-17 DECISION:
//! User, of "I dismissed your questions there: no need to ask them again." showing up as their
//! own bubble, twice for two dismissals, and waking the agent for nothing: "a way to just mark it
//! read or handled from outside, without telling the AI". Picked on the dismiss-quietly page:
//! A (Q3800, silent, told with the next message the agent gets anyway, never a bubble), the
//! default Dismiss silent and told later (Q3801), the phone the same (Q3802), the word stays
//! Dismiss (Q3803), and coordinator work item asks and Needs you to-dos go quiet too (Q3804).
//! With the note: "Put mark as read as the option for when there's no questions, not dismissed":
//! a row with no questions (a Needs you to-do, a page that only waits to be seen) reads Mark as
//! read, one with questions Dismiss; both are silent. Supersedes the 2026-11-10 rule that Cancel
//! (Dismiss) also tells the agent (gx-chat-core questions/later.rs `cancel`).
//! SEE-ALSO: packages/gx-chat-core/src/questions/later.rs (`cancel`, which names the dismissal),
//! server/src/coordinators/work.rs (a work item ask's cancel), server/src/session_needs_you/api.rs
//! (a to-do's cancel).

use std::sync::Mutex;

/// The dismissals not yet told, by session, in gxserver's `metadata`: a JSON list of names
/// ("\"Release plan\" (Q12 to Q14)", "W7 Q12 \"Which branch?\"").
const UNTOLD_KEY: &str = "sessionChatDismissedUntold";
/// The mark on a name the agent must hear is open again (gx-chat-core
/// `session::appended_notes::REOPENED_PREFIX`, which words the note).
const REOPENED_PREFIX: &str = "open again: ";
/// The most kept for one session; the oldest go first.
const UNTOLD_LIMIT: usize = 50;
/// A name's longest form, in characters.
const NAME_LIMIT: usize = 200;

/// One reader-writer at a time, so a dismissal recorded while a note is delivered is not lost.
static LOCK: Mutex<()> = Mutex::new(());

fn untold_key(project_id: &str, session_id: &str) -> String {
    format!("{UNTOLD_KEY}:{project_id}:{session_id}")
}

fn read(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> Vec<String> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [untold_key(project_id, session_id)],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default()
}

fn write(db: &rusqlite::Connection, project_id: &str, session_id: &str, names: &[String]) {
    let key = untold_key(project_id, session_id);
    let _ = if names.is_empty() {
        db.execute("DELETE FROM metadata WHERE key = ?1", [key])
    } else {
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                key,
                serde_json::to_string(names).unwrap_or_else(|_| "[]".to_string()),
                chrono::Utc::now().to_rfc3339()
            ],
        )
    };
}

/// Keeps `name` (the dismissed question as the agent knows it) for the session's next note.
/// Blocking.
pub(crate) fn record(db: &rusqlite::Connection, project_id: &str, session_id: &str, name: &str) {
    let name: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_LIMIT)
        .collect();
    if name.is_empty() {
        return;
    }
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut names = read(db, project_id, session_id);
    // Dismissed again before the agent heard it was open again: it still knows it as dismissed.
    let reopened = format!("{REOPENED_PREFIX}{name}");
    if names.contains(&reopened) {
        names.retain(|kept| kept != &reopened);
        write(db, project_id, session_id, &names);
        return;
    }
    if names.contains(&name) {
        return;
    }
    names.push(name);
    if names.len() > UNTOLD_LIMIT {
        names.drain(..names.len() - UNTOLD_LIMIT);
    }
    write(db, project_id, session_id, &names);
}

/// The dismissals the agent has not been told of, oldest first. Blocking.
pub(crate) fn untold(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> Vec<String> {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    read(db, project_id, session_id)
}

/// Forgets `told`, once the note naming them was delivered; any recorded since stay. Blocking.
pub(crate) fn forget(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    told: &[String],
) {
    if told.is_empty() {
        return;
    }
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut names = read(db, project_id, session_id);
    names.retain(|name| !told.contains(name));
    write(db, project_id, session_id, &names);
}

/// The withdrawals the user finalized via "Withdraw page" (after the 10-second Undo window) that
/// the agent has not been told of yet, by session, in gxserver's `metadata`: a JSON list of
/// `{pageId, title}` objects. Delivered passively inside `<ghostex-system>` on the agent's next
/// message so withdrawing a page never wakes an idle or sleeping agent.
const WITHDRAWN_PAGES_KEY: &str = "sessionChatWithdrawnPagesUntold";

fn withdrawn_pages_key(project_id: &str, session_id: &str) -> String {
    format!("{WITHDRAWN_PAGES_KEY}:{project_id}:{session_id}")
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UntoldWithdrawnPage {
    pub(crate) page_id: String,
    pub(crate) title: String,
}

fn read_withdrawn_pages(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<UntoldWithdrawnPage> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [withdrawn_pages_key(project_id, session_id)],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default()
}

fn write_withdrawn_pages(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    pages: &[UntoldWithdrawnPage],
) {
    let key = withdrawn_pages_key(project_id, session_id);
    let _ = if pages.is_empty() {
        db.execute("DELETE FROM metadata WHERE key = ?1", [key])
    } else {
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                key,
                serde_json::to_string(pages).unwrap_or_else(|_| "[]".to_string()),
                chrono::Utc::now().to_rfc3339()
            ],
        )
    };
}

/// Keeps a finalized user page withdrawal for the session's next passive system note. Blocking.
pub(crate) fn record_withdrawn_page(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    page_id: &str,
    title: &str,
) {
    let page_id = page_id.trim();
    if page_id.is_empty() {
        return;
    }
    let clean_title: String = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_LIMIT)
        .collect();
    let title = if clean_title.is_empty() {
        "Live page".to_string()
    } else {
        clean_title
    };
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut pages = read_withdrawn_pages(db, project_id, session_id);
    if pages
        .iter()
        .any(|p| p.page_id.eq_ignore_ascii_case(page_id))
    {
        return;
    }
    pages.push(UntoldWithdrawnPage {
        page_id: page_id.to_string(),
        title,
    });
    if pages.len() > UNTOLD_LIMIT {
        pages.drain(..pages.len() - UNTOLD_LIMIT);
    }
    write_withdrawn_pages(db, project_id, session_id, &pages);
}

/// Withdrawn pages the agent has not been told of yet, oldest first. Blocking.
pub(crate) fn untold_withdrawn_pages(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
) -> Vec<UntoldWithdrawnPage> {
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    read_withdrawn_pages(db, project_id, session_id)
}

/// Forgets `told` page IDs once the `<ghostex-page-withdrawn>` note naming them was delivered.
pub(crate) fn forget_withdrawn_pages(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    told_ids: &[String],
) {
    if told_ids.is_empty() {
        return;
    }
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut pages = read_withdrawn_pages(db, project_id, session_id);
    pages.retain(|p| {
        !told_ids
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&p.page_id))
    });
    write_withdrawn_pages(db, project_id, session_id, &pages);
}

/// Formats `<ghostex-page-withdrawn>` blocks for one or more withdrawn pages.
pub(crate) fn format_withdrawn_pages_note(pages: &[UntoldWithdrawnPage]) -> Option<String> {
    if pages.is_empty() {
        return None;
    }
    let blocks: Vec<String> = pages
        .iter()
        .map(|p| {
            let safe_title = p
                .title
                .replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            format!(
                "<ghostex-page-withdrawn page=\"{}\" title=\"{}\">\nThe user withdrew this page. Stop waiting for its answers. If you still need them, ask again in a new page.\n</ghostex-page-withdrawn>",
                p.page_id, safe_title
            )
        })
        .collect();
    Some(blocks.join("\n"))
}

/// CDXC:Coordinators 2026-12-09 DECISION: User (Q1034 "Make Dismiss undoable"): Mark as unread on
/// a dismissed ask in Recent brings it back and tells the agent it is open again. A dismissal the
/// agent was not told of yet is simply forgotten; one it was told of is kept, marked, for the next
/// note ("Open again, ..."). Blocking.
pub(crate) fn reopen(db: &rusqlite::Connection, project_id: &str, session_id: &str, name: &str) {
    let name: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(NAME_LIMIT)
        .collect();
    if name.is_empty() {
        return;
    }
    let _lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut names = read(db, project_id, session_id);
    // A page that asks without Q tags was named as one that only waited to be seen before
    // 2026-12-23 (`ResourceEntry::seen_only`), so its dismissal may be kept under that name.
    let marked_read = format!("{name} (marked read)");
    if names.contains(&name) || names.contains(&marked_read) {
        names.retain(|kept| kept != &name && kept != &marked_read);
    } else {
        let reopened = format!("{REOPENED_PREFIX}{name}");
        if names.contains(&reopened) {
            return;
        }
        names.push(reopened);
        if names.len() > UNTOLD_LIMIT {
            names.drain(..names.len() - UNTOLD_LIMIT);
        }
    }
    write(db, project_id, session_id, &names);
}
