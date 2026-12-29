//! Chat search: every message of every agent chat (the user's prompts and the agent's replies,
//! every agent, Native and Terminal chats alike, every project, closed sessions too), searchable
//! as you type.
//!
//! gxserver holds no messages of its own: a chat is the agent's transcript file, which the chat
//! reads through the agent's decoder. The indexer (`indexer.rs`) reads each session's transcript
//! with that same decoder, only the bytes it grew by, and keeps the words in FTS5 indexes in its own
//! database in the state folder (`store.rs`, `rebuild.rs`), folded as `fold.rs` says. A query (`query.rs`) reads the newest
//! matching messages and returns one result per chat, each with a snippet.
//!
//! CDXC:Sessions 2026-11-27 DECISION:
//! User: "i don't care about searching session files anymore. i wanna make the search work like
//! [the other agent GUI]'s where it searches all the chats suuuper fast. we need to show chat
//! search here in this ui [the Sessions search] so it's not something separate". So the index is
//! built from the chats Ghostex runs, Native ones included, not from the agents' history folders
//! (packages/find), and each result names the session it opens.
//! SEE-ALSO: server/src/session_chat_open_questions/ (the same transcript resolution and
//! incremental reads), server/src/ghostex_cli/sessions/search.rs (`ghostex sessions search`).

mod fold;
mod indexer;
mod pass;
mod preview;
mod query;
mod rebuild;
mod session_rows;
mod store;

pub(crate) use fold::short_words;
pub(crate) use indexer::lower_thread_priority;

use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Condvar, Mutex, OnceLock, PoisonError,
};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;
use crate::server::AppState;

/// `/api/searchChats`: `ghostex sessions search`. The Sessions search asks through
/// `/api/listPreviousSessions` with `chatSearch` (`matches_for_sessions_list`).
pub(crate) const SEARCH_ENDPOINT: &str = "/api/searchChats";

/// `/api/readChatPreview`: the messages the search's preview shows (preview.rs).
pub(crate) const PREVIEW_ENDPOINT: &str = "/api/readChatPreview";

/// CDXC:Sessions 2026-11-27 WHY:
/// The Sessions search (desktop and phone) matches what was said in each chat, so the index starts
/// with gxserver and backfills in the background (throttled, low priority): the first search
/// then finds every chat instead of waiting for a backfill to begin.
const START_WITH_GXSERVER: bool = true;

#[derive(Default)]
struct Status {
    started_at: Option<Instant>,
    /// Sessions the running full pass has checked, out of how many.
    checked: usize,
    total: usize,
    /// Whether one full pass (the backfill) has finished.
    complete: bool,
    last_full_pass: Option<Duration>,
}

fn status() -> &'static Mutex<Status> {
    static STATUS: OnceLock<Mutex<Status>> = OnceLock::new();
    STATUS.get_or_init(Default::default)
}

fn note_progress(checked: usize, total: usize) {
    if let Ok(mut status) = status().lock() {
        status.checked = checked;
        status.total = total;
    }
}

fn note_full_sweep(took: Duration) {
    if let Ok(mut status) = status().lock() {
        status.complete = true;
        status.last_full_pass = Some(took);
    }
}

/// Dirty generation + condvar for waking the chat-search indexer when transcripts or sessions
/// actually change instead of scanning SQLite unconditionally every 2 seconds while idle.
static DIRTY_GEN: AtomicU64 = AtomicU64::new(1);

fn dirty_signal() -> &'static (Mutex<u64>, Condvar) {
    static SIGNAL: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();
    SIGNAL.get_or_init(|| (Mutex::new(1), Condvar::new()))
}

pub(crate) fn notify_dirty() {
    let (lock, cv) = dirty_signal();
    let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let next = *guard + 1;
    *guard = next;
    DIRTY_GEN.store(next, Ordering::Release);
    cv.notify_one();
}

pub(super) fn dirty_generation() -> u64 {
    DIRTY_GEN.load(Ordering::Acquire)
}

pub(super) fn wait_dirty(seen_gen: u64, timeout: Duration) -> u64 {
    let (lock, cv) = dirty_signal();
    let guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *guard > seen_gen {
        return *guard;
    }
    let (guard, _) = cv
        .wait_timeout(guard, timeout)
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard
}
pub(crate) fn start_with_gxserver(state: &Arc<AppState>) {
    if START_WITH_GXSERVER {
        ensure_started(state);
    }
}

/// Starts the indexer thread once.
pub(crate) fn ensure_started(state: &Arc<AppState>) {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    if let Ok(mut status) = status().lock() {
        status.started_at = Some(Instant::now());
    }
    let state = state.clone();
    let _ = std::thread::Builder::new()
        .name("chat-search-index".to_string())
        .spawn(move || {
            for attempt in 0..5 {
                match indexer::Indexer::new(state.clone()) {
                    Ok(indexer) => return indexer.run(),
                    Err(error) => eprintln!("[chat-search] index unavailable: {error}"),
                }
                std::thread::sleep(Duration::from_secs(2 << attempt));
            }
        });
}

fn reader_slot() -> &'static Mutex<Option<Connection>> {
    static READER: OnceLock<Mutex<Option<Connection>>> = OnceLock::new();
    READER.get_or_init(Default::default)
}

/// Locks the shared read connection and opens it lazily *while holding the lock*, eliminating the
/// TOCTOU window where `while_no_search_reads` could clear the slot between open and query.
fn lock_reader(state: &AppState) -> std::sync::MutexGuard<'_, Option<Connection>> {
    let mut slot = reader_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.is_none() {
        *slot = store::open_reader(&store::database_file(&state.paths)).ok();
    }
    slot
}

/// Runs `swap` while no search has the index open, and the next one opens it again.
fn while_no_search_reads<T>(_state: &AppState, swap: impl FnOnce() -> T) -> T {
    let mut slot = reader_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = None;
    swap()
}

/// Set by `ghostex sessions search`: a coordinator's workers are searched too.
pub(crate) const WITH_WORKERS_PARAM: &str = "withWorkers";

/// How long the sessions a search leaves out are kept. A search runs at every key press, and reading
/// them again for each took longer than most searches; a client also drops the workers it knows.
const LEFT_OUT_KEPT_FOR: Duration = Duration::from_secs(5);

/// The sessions a search leaves out (`ThreadSessions::left_out_of_search`). Everyone who does not ask
/// for the workers gets none, so phones and desktops from before this stop showing them as well.
fn left_out(paths: &GxserverPaths, domain: &Connection) -> Arc<HashSet<(String, String)>> {
    type Kept = (Instant, std::path::PathBuf, Arc<HashSet<(String, String)>>);
    static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
    // Held while reading, so key presses that come meanwhile wait for the one read.
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, file, sessions)) = kept.as_ref() {
        if at.elapsed() < LEFT_OUT_KEPT_FOR && *file == paths.state_db_file {
            return sessions.clone();
        }
    }
    let Ok(sessions) = crate::coordinators::ThreadSessions::all_left_out_of_search(domain) else {
        return Default::default();
    };
    let sessions = Arc::new(sessions);
    *kept = Some((
        Instant::now(),
        paths.state_db_file.clone(),
        sessions.clone(),
    ));
    sessions
}

/// Answers `/api/searchChats`: `{ query, projectId?, limit?, withWorkers? }` to `{ results, terms, index,
/// tookMs }`. Each result names the session it opens (`projectId`, `sessionId`, `title`,
/// `lifecycleState`, `agentId`), the message (`messageId`, `messageAtMs`, `source`: `user` or
/// `assistant`), a one-line `snippet` that starts near the match, how many of the newest
/// messages matched (`hits`) and the match `quality` the results are ranked by. Clients highlight
/// `terms` in the snippet themselves. Blocking.
pub(crate) fn search(
    state: &Arc<AppState>,
    domain: &Connection,
    params: &Map<String, Value>,
) -> Value {
    ensure_started(state);
    let started = Instant::now();
    let text = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let project_id = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(query::DEFAULT_LIMIT, |limit| {
            (limit as usize).clamp(1, query::MAX_LIMIT)
        });
    let request = query::Query {
        text,
        project_id,
        limit,
        outside_chats: crate::agent_data_access::outside_chats_allowed(&state.paths),
        left_out: if params.get(WITH_WORKERS_PARAM).and_then(Value::as_bool) == Some(true) {
            Default::default()
        } else {
            left_out(&state.paths, domain)
        },
    };
    let results = lock_reader(state)
        .as_ref()
        .map(|index| query::search(index, domain, &request))
        .unwrap_or_default();
    json!({
        "results": results,
        "terms": ghostex_gx_core::text_search::terms(&request.text),
        "index": index_status(),
        "tookMs": started.elapsed().as_secs_f64() * 1000.0,
    })
}

/// Answers `/api/readChatPreview` (preview.rs). A chat with nothing in the index yet answers no
/// messages. Blocking.
pub(crate) fn preview(
    state: &Arc<AppState>,
    domain: &Connection,
    params: &Map<String, Value>,
) -> Value {
    let id = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let shown = query::session_is_shown(
        domain,
        id("projectId"),
        id("sessionId"),
        crate::agent_data_access::outside_chats_allowed(&state.paths),
    );
    let found = if shown {
        lock_reader(state)
            .as_ref()
            .and_then(|index| preview::read(index, params).ok().flatten())
    } else {
        None
    };
    found.unwrap_or_else(|| json!({ "messages": [], "earlier": false, "later": false }))
}

/// The chats whose words match a Sessions list query, for `/api/listPreviousSessions` with
/// `chatSearch: true` (clients that leave it out, such as older phones, get the list as before).
/// Each entry is a `search` result: `projectId`, `sessionId`, `snippet`, `source`, `quality`...
/// Blocking.
pub(crate) fn matches_for_sessions_list(
    state: &Arc<AppState>,
    domain: &Connection,
    params: &Map<String, Value>,
) -> Vec<Value> {
    if params.get("chatSearch").and_then(Value::as_bool) != Some(true) {
        return Vec::new();
    }
    let text = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if text.is_empty() {
        return Vec::new();
    }
    ensure_started(state);
    let request = query::Query {
        text,
        project_id: params
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        limit: query::MAX_LIMIT,
        outside_chats: crate::agent_data_access::outside_chats_allowed(&state.paths),
        left_out: left_out(&state.paths, domain),
    };
    lock_reader(state)
        .as_ref()
        .map(|index| query::search(index, domain, &request))
        .unwrap_or_default()
}

/// How far the index is: `ready` once every chat has been read at least once.
fn index_status() -> Value {
    let Ok(status) = status().lock() else {
        return json!({});
    };
    json!({
        "ready": status.complete,
        "checkedSessions": status.checked,
        "totalSessions": status.total,
        "lastFullPassMs": status.last_full_pass.map(|took| took.as_millis() as u64),
        "runningForMs": status.started_at.map(|at| at.elapsed().as_millis() as u64),
    })
}
