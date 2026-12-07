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

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::Connection;

use super::records::{now_iso, SessionKey};

const DIGEST_KEY_PREFIX: &str = "coordinatorDigest";
const DIGEST_MAX_LINES: usize = 40;
const DIGEST_LINE_MAX_CHARS: usize = 240;
const SELF_ACTION_TTL: Duration = Duration::from_secs(6 * 3600);
const FORWARDED_ECHO_TTL: Duration = Duration::from_secs(120);

static DIGEST_LOCK: Mutex<()> = Mutex::new(());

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

fn read_lines(db: &Connection, coordinator: &SessionKey) -> Vec<String> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [digest_key(coordinator)],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
    .unwrap_or_default()
}

fn write_lines(db: &Connection, coordinator: &SessionKey, lines: &[String]) {
    let key = digest_key(coordinator);
    let _ = if lines.is_empty() {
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
    };
}

/// Appends one passive summary line for `coordinator`, never waking it. Delivered inside
/// `<ghostex-system>` with the coordinator's next message.
pub fn record_coordinator_digest(db: &Connection, coordinator: &SessionKey, line: &str) {
    let line = clean_line(line);
    if line.is_empty() {
        return;
    }
    let _lock = DIGEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut lines = read_lines(db, coordinator);
    if lines.last().is_some_and(|last| last == &line) {
        return;
    }
    lines.push(line);
    if lines.len() > DIGEST_MAX_LINES {
        lines.drain(..lines.len() - DIGEST_MAX_LINES);
    }
    write_lines(db, coordinator, &lines);
}

/// Undelivered passive digest lines for `coordinator`, oldest first.
pub fn untold_coordinator_digest(db: &Connection, coordinator: &SessionKey) -> Vec<String> {
    let _lock = DIGEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    read_lines(db, coordinator)
}

/// Removes `told` lines once their `<ghostex-system>` block has been delivered.
pub fn forget_coordinator_digest(db: &Connection, coordinator: &SessionKey, told: &[String]) {
    if told.is_empty() {
        return;
    }
    let _lock = DIGEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut lines = read_lines(db, coordinator);
    let mut remaining_to_drop = told.to_vec();
    lines.retain(|line| {
        if let Some(pos) = remaining_to_drop.iter().position(|t| t == line) {
            remaining_to_drop.remove(pos);
            false
        } else {
            true
        }
    });
    write_lines(db, coordinator, &lines);
}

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

/// Inbox-facing actions a worker thread performed directly during its current turn.
#[derive(Clone, Debug)]
pub struct ThreadTurnSelfAction {
    pub updated_at: Instant,
    pub item_done_ref: Option<String>,
    pub item_done_title: Option<String>,
    pub item_done_summary: Option<String>,
    pub item_done_landed: Option<String>,
    pub status_pages: Vec<(String, String)>,
    pub question_pages: Vec<(String, String, Vec<String>)>,
    pub asks: Vec<(String, String, String, bool)>,
    pub status_notes: Vec<String>,
    pub wake_requested: bool,
}

impl Default for ThreadTurnSelfAction {
    fn default() -> Self {
        Self {
            updated_at: Instant::now(),
            item_done_ref: None,
            item_done_title: None,
            item_done_summary: None,
            item_done_landed: None,
            status_pages: Vec::new(),
            question_pages: Vec::new(),
            asks: Vec::new(),
            status_notes: Vec::new(),
            wake_requested: false,
        }
    }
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
}

fn self_actions_map() -> &'static Mutex<HashMap<SessionKey, ThreadTurnSelfAction>> {
    static MAP: OnceLock<Mutex<HashMap<SessionKey, ThreadTurnSelfAction>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

fn update_self_action(thread: &SessionKey, f: impl FnOnce(&mut ThreadTurnSelfAction)) {
    let mut map = self_actions_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    map.retain(|_, entry| now.duration_since(entry.updated_at) < SELF_ACTION_TTL);
    let entry = map.entry(thread.clone()).or_default();
    entry.updated_at = now;
    f(entry);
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
        if wake {
            entry.wake_requested = true;
        }
    });
}

pub fn note_thread_page_published(
    thread: &SessionKey,
    page_id: &str,
    title: &str,
    awaits_seen: bool,
    tags: &[String],
) {
    update_self_action(thread, |entry| {
        if awaits_seen || tags.is_empty() {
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
    let map = self_actions_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.get(thread).is_some_and(|entry| {
        Instant::now().duration_since(entry.updated_at) < SELF_ACTION_TTL
            && !entry.status_pages.is_empty()
    })
}

/// True when the worker already published any Live page (status or question) this turn.
pub fn peek_thread_published_any_page(thread: &SessionKey) -> bool {
    let map = self_actions_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.get(thread).is_some_and(|entry| {
        Instant::now().duration_since(entry.updated_at) < SELF_ACTION_TTL
            && (!entry.status_pages.is_empty() || !entry.question_pages.is_empty())
    })
}

/// True when the worker already updated the user's Statuses Inbox this turn (called `item done`,
/// posted a `StatusNote`, or published a status Live page) so the Stop guard should neither force
/// an extra worker turn nor wrap the final reply into a duplicate fallback status page.
pub fn peek_thread_handled_status(thread: &SessionKey) -> bool {
    let map = self_actions_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.get(thread).is_some_and(|entry| {
        Instant::now().duration_since(entry.updated_at) < SELF_ACTION_TTL
            && (entry.item_done_ref.is_some()
                || !entry.status_pages.is_empty()
                || !entry.status_notes.is_empty())
    })
}

pub fn take_thread_self_actions(thread: &SessionKey) -> Option<ThreadTurnSelfAction> {
    let mut map = self_actions_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.remove(thread)
        .filter(|entry| Instant::now().duration_since(entry.updated_at) < SELF_ACTION_TTL)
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
/// thread-ask answer that was already delivered directly to its worker thread.
pub fn consume_forwarded_ask_echo(coordinator: &SessionKey, text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\n') {
        return false;
    }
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
