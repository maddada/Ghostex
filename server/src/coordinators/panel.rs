//! The `coordinatorThreads` chat field: a coordinator's threads as its chat's Threads panel reads
//! them.
//!
//! CDXC:Coordinators 2026-09-30 WHY:
//! Claude puts an Overview of the threads beside the conversation; Ghostex puts a Threads panel above the coordinator's composer, next to the Subagents and Tasks panels, so it also reaches the web build and the phone (which has no sidebar tree). The supervisor refreshes this cache every tick and republishes the coordinator's chat state when it changed; the frame builders only read the cache, because they run under the stream's emit lock and must not touch the database. Absent on a frame means unchanged (like `appCommands`), so a builder that leaves it out can never blank the panel.
//! SEE-ALSO: server/src/server/coordinator_runtime/ (refresh and republish), server/src/session_chat_follower/frames.rs and session_chat_read.rs (carry it), packages/gx-chat-core/src/extras/coordinator_threads.rs (the panel).
//!
//! CDXC:Coordinators 2026-10-07 WHY:
//! A frame carries only a summary: the threads in flight (working, or waiting on an answer or the user's approval) and the `recent` ones (active in the last two hours, which "Show recent" adds; the user's 2026-10-11 decision in the core), the total and a `revision` of the full list. With ~95 threads the whole list was ~30KB on every chat state frame. The full list, resolved threads included, is read once when the user opens the panel's "N more" row (`/api/readCoordinatorThreads`), and read again when the revision moves while it stays open, so every thread stays reachable. The two-hour boundary is decided here on every tick, so a thread ageing out changes the summary and republishes it.
//! SEE-ALSO: packages/gx-chat-core/src/extras/coordinator_threads.rs (the panel and the read), packages/gx-core/src/sidebar_view/threads.rs (`RECENT_THREAD_MS`, the sidebar's same two hours).

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::brief::report_headline;
use super::endpoint::session_title_of;
use super::kept::KeptRemoteThreads;
use super::live::{thread_live, ThreadLive};
use super::records::{
    coordinator_threads_write_generation, list_coordinator_keys_with_lifecycle,
    CoordinatorKeyLifecycle, SessionKey, ThreadRecord,
};
use super::remote_threads::{list_remote_threads, RemoteThreadRecord};
use super::session_cache::{SessionLookup, TickSessionCache};
use super::state::{
    classify_thread_session, thread_needs_user_approval, thread_wait_info, waiting_prompt,
    ThreadProgress, ThreadState,
};
use crate::domain::DomainRepository;
use crate::presentation::{effective_lifecycle_state, now_iso};
use crate::storage::kept_rows::kept;

/// How long after its last activity a thread that neither works nor waits is still listed.
const RECENT_THREAD_MS: i64 = 2 * 60 * 60 * 1000;

/// The threads active since this computer's midnight, which the Workers popover's header counts
/// ("30 today").
fn active_today(threads: &[Value], now: chrono::DateTime<chrono::Local>) -> usize {
    let Some(midnight) = now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|midnight| midnight.and_local_timezone(chrono::Local).earliest())
    else {
        return 0;
    };
    threads
        .iter()
        .filter(|row| {
            row["activeAt"]
                .as_str()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at >= midnight)
        })
        .count()
}

fn is_recent(active_at: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
    chrono::DateTime::parse_from_rfc3339(active_at)
        .is_ok_and(|at| now.signed_duration_since(at).num_milliseconds() < RECENT_THREAD_MS)
}

/// Hashes a `serde_json::Value` recursively without allocating intermediate JSON strings.
fn hash_json_value(value: &Value, hasher: &mut impl Hasher) {
    match value {
        Value::Null => 0_u8.hash(hasher),
        Value::Bool(flag) => {
            1_u8.hash(hasher);
            flag.hash(hasher);
        }
        Value::Number(number) => {
            2_u8.hash(hasher);
            number.hash(hasher);
        }
        Value::String(text) => {
            3_u8.hash(hasher);
            text.hash(hasher);
        }
        Value::Array(items) => {
            4_u8.hash(hasher);
            items.len().hash(hasher);
            for item in items {
                hash_json_value(item, hasher);
            }
        }
        Value::Object(entries) => {
            5_u8.hash(hasher);
            entries.len().hash(hasher);
            for (key, value) in entries {
                key.hash(hasher);
                hash_json_value(value, hasher);
            }
        }
    }
}

fn compute_inbox_digest(work: &Value, approvals: &Value, relayed_waits: &Value) -> u64 {
    let mut hasher = DefaultHasher::new();
    hash_json_value(work, &mut hasher);
    hash_json_value(approvals, &mut hasher);
    hash_json_value(relayed_waits, &mut hasher);
    hasher.finish()
}

/// One coordinator's cached panel: what frames carry, and what "N more" reads.
#[derive(PartialEq)]
struct CachedPanel {
    summary: Value,
    /// `chat_frame_dedupe::digest` of `summary`, worked out once per change.
    summary_digest: u64,
    /// Digest of `work`, `approvals`, and `relayedWaits` for `inbox_digest`, worked out once per
    /// change without allocating intermediate JSON strings.
    inbox_digest: u64,
    /// Every thread, in the panel's order.
    threads: Vec<Value>,
}

/// Every thread row of one coordinator's panel as last built, resolved ones included, for the
/// board's full read (board.rs).
pub fn cached_thread_rows(key: &SessionKey) -> Vec<Value> {
    panels()
        .lock()
        .ok()
        .and_then(|panels| panels.get(key).map(|panel| panel.threads.clone()))
        .unwrap_or_default()
}

/// What of a coordinator's panel its Inbox is made of, as a digest that a thread's own progress
/// does not move (inbox_list/read.rs); 0 when the session has no panel. A card that ended since the
/// panel was built moves it too ([`with_current_cards`]).
pub fn inbox_digest(key: &SessionKey) -> u64 {
    let Ok(panels) = panels().lock() else {
        return 0;
    };
    let Some(panel) = panels.get(key) else {
        return 0;
    };
    let mut hasher = DefaultHasher::new();
    let mut moved = false;
    for card in open_cards(&panel.summary) {
        if let Some(since) = super::relay::since(card) {
            moved = true;
            hash_json_value(&card["key"], &mut hasher);
            hash_json_value(&since.next.unwrap_or_default(), &mut hasher);
            since.waits.hash(&mut hasher);
        }
    }
    if !moved {
        return panel.inbox_digest;
    }
    panel.inbox_digest.hash(&mut hasher);
    hasher.finish()
}

/// Digest of a coordinator's panel summary plus any live relayed-card / Autopilot overlay, for
/// `readSessionChat`'s long-poll fingerprint (`session_chat_read.rs`); 0 when the session has no
/// panel.
pub fn panel_fingerprint_digest(key: &SessionKey) -> u64 {
    let Ok(panels) = panels().lock() else {
        return 0;
    };
    let Some(panel) = panels.get(key) else {
        return 0;
    };
    let mut hasher = DefaultHasher::new();
    panel.summary_digest.hash(&mut hasher);
    for card in open_cards(&panel.summary) {
        if let Some(since) = super::relay::since(card) {
            1u8.hash(&mut hasher);
            hash_json_value(&card["key"], &mut hasher);
            hash_json_value(&since.ended, &mut hasher);
            if let Some(next) = since.next.as_ref() {
                hash_json_value(next, &mut hasher);
            }
            since.waits.hash(&mut hasher);
        }
        if let Some(line) = crate::autopilot::relayed_card_line(
            card["projectId"].as_str().unwrap_or_default(),
            card["sessionId"].as_str().unwrap_or_default(),
        ) {
            2u8.hash(&mut hasher);
            hash_json_value(&card["key"], &mut hasher);
            hash_json_value(&line, &mut hasher);
        }
    }
    hasher.finish()
}

/// The relayed cards a panel lists as open.
fn open_cards(summary: &Value) -> impl Iterator<Item = &Value> {
    ["approvals", "relayedWaits"]
        .into_iter()
        .filter_map(|field| summary[field].as_array())
        .flatten()
        .filter(|card| card["status"] == "open")
}

fn panels() -> &'static Mutex<HashMap<SessionKey, CachedPanel>> {
    static PANELS: OnceLock<Mutex<HashMap<SessionKey, CachedPanel>>> = OnceLock::new();
    PANELS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Working first, then waiting on the user (an answer or an approval), then the rest; each newest
/// first. The first two are the panel's in-flight rows, always in the summary.
fn panel_rank(row: &Value) -> u8 {
    match (row["state"].as_str(), row["needsApproval"] == true) {
        (Some("working"), _) => 0,
        (Some("waiting"), _) | (_, true) => 1,
        _ => 2,
    }
}

fn cached_panel(
    mut threads: Vec<Value>,
    board: Value,
    work: Value,
    approvals: Value,
    lead: bool,
    v2_upgrade: Value,
    previous: Option<&CachedPanel>,
) -> CachedPanel {
    let (approvals, relayed_waits) = split_relayed_waits(approvals);
    threads.sort_by(|left, right| {
        panel_rank(left).cmp(&panel_rank(right)).then_with(|| {
            right["activeAt"]
                .as_str()
                .unwrap_or_default()
                .cmp(left["activeAt"].as_str().unwrap_or_default())
        })
    });
    let today = active_today(&threads, chrono::Local::now());
    // The summary is a function of the sorted list (and the day) alone, so an unchanged list keeps
    // it without serialising every thread again for the revision.
    if let Some(previous) = previous.filter(|previous| {
        previous.threads == threads
            && previous.summary["today"] == today
            && previous.summary["board"] == board
            && previous.summary["work"] == work
            && previous.summary["approvals"] == approvals
            && previous.summary["relayedWaits"] == relayed_waits
            && previous.summary["v2Upgrade"] == v2_upgrade
            && (previous.summary.get("lead") == Some(&Value::Bool(true))) == lead
    }) {
        return CachedPanel {
            summary: previous.summary.clone(),
            summary_digest: previous.summary_digest,
            inbox_digest: previous.inbox_digest,
            threads,
        };
    }
    let mut hasher = DefaultHasher::new();
    threads.len().hash(&mut hasher);
    for thread in &threads {
        hash_json_value(thread, &mut hasher);
    }
    let inbox_digest = compute_inbox_digest(&work, &approvals, &relayed_waits);
    let mut summary = json!({
        "threads": threads
            .iter()
            .filter(|row| panel_rank(row) < 2 || row["recent"] == true)
            .collect::<Vec<_>>(),
        "total": threads.len(),
        // CDXC:Coordinators 2026-11-14 DECISION: the Workers popover's header counts what ran today
        // beside what is live ("2 running · 1 needs you · 30 today", Q3212); see gx-chat-core
        // extras/coordinator_threads.rs.
        "today": today,
        "revision": format!("{:016x}", hasher.finish()),
        // The coordinator's board, capped per group (board.rs); it rides on this field so every
        // client that carries the Workers list carries it too.
        "board": board,
        // The coordinator's work items (work.rs): what the Work panel lists and the chat's item
        // cards are drawn from. `board` stays for clients from before them.
        "work": work,
        // The thread approval cards its chat relays, open and recently ended (relay.rs).
        "approvals": approvals,
        // The other screens a thread waits on, relayed since 2026-12-05 (account, signIn, dialog,
        // screen): apart from `approvals` so a chat core from before them, which draws an unknown
        // kind as a Permission card with no buttons, never sees them (`split_relayed_waits`).
        "relayedWaits": relayed_waits,
        // The How to use pill was removed; clients from before it went hide it on this.
        "introHidden": true,
    });
    if lead {
        // Marks an ordinary session that leads linked sessions (`lead_links`): gx-chat-core shows
        // the Workers pill and popover without coordinator-only chat chrome.
        summary["lead"] = Value::Bool(true);
    }
    if !v2_upgrade.is_null() {
        summary["v2Upgrade"] = v2_upgrade;
    }
    let summary_digest = crate::server::chat_frame_dedupe::digest(&summary);
    CachedPanel {
        summary,
        summary_digest,
        inbox_digest,
        threads,
    }
}

/*
CDXC:Coordinators 2026-12-05 WHY:
Phones from 11.2.1 to 12.6.0 and every desktop or web chat core from before the screen waits were relayed read `approvals` alone and draw any kind they don't know as a "Permission" card with no buttons, which also took the place of the Needs you row's Open. Those phones get no over-the-air update from main (11.2.1 to 11.4.0 never will), so the new kinds ride in their own field (`relayedWaits`) that only a core that can answer them reads, and an older client keeps today's cards and its Open button.
SEE-ALSO: packages/gx-chat-core/src/extras/relayed_approvals.rs (`relayed_cards`).
*/
/// Splits the relayed cards `track_approvals` gave into the kinds every client knows (Connectors,
/// permission, folder trust) and the screen waits relayed since 2026-12-05.
fn split_relayed_waits(cards: Value) -> (Value, Value) {
    let (known, waits): (Vec<Value>, Vec<Value>) = match cards {
        Value::Array(cards) => cards.into_iter().partition(every_client_knows),
        _ => (Vec::new(), Vec::new()),
    };
    (Value::Array(known), Value::Array(waits))
}

fn every_client_knows(card: &Value) -> bool {
    matches!(
        card["kind"].as_str(),
        Some("connector" | "permission" | "trust")
    )
}

/// The dedupe digest of a coordinator's thread list as a chat frame carries it, when it is the
/// panel's current summary (server/chat_frame_dedupe.rs `field_digest`). `None` while a refresh
/// holds the panels, so an event never waits on a rebuild.
pub(crate) fn coordinator_threads_digest(key: &SessionKey, value: &Value) -> Option<u64> {
    let panels = panels().try_lock().ok()?;
    let panel = panels.get(key)?;
    (panel.summary == *value).then_some(panel.summary_digest)
}

/// `/api/readCoordinatorThreads`: every thread of the coordinator, for the panel's "N more".
pub fn read_coordinator_threads(key: &SessionKey) -> Value {
    let panels = panels().lock().ok();
    match panels.as_ref().and_then(|panels| panels.get(key)) {
        Some(panel) => json!({
            "threads": panel.threads,
            "total": panel.threads.len(),
            "revision": panel.summary["revision"],
        }),
        None => json!({ "threads": [], "total": 0, "revision": "" }),
    }
}

/// The coordinators whose chat relays an open card of this thread (relay.rs), from their panels.
fn coordinators_relaying(project_id: &str, session_id: &str) -> Vec<SessionKey> {
    let Ok(panels) = panels().lock() else {
        return Vec::new();
    };
    panels
        .iter()
        .filter(|(_, panel)| {
            open_cards(&panel.summary)
                .any(|card| card["projectId"] == project_id && card["sessionId"] == session_id)
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// A thread's Autopilot line changed (or the user took its card back): every coordinator chat
/// that relays its card sends a frame with the new line (`insert_coordinator_threads`).
pub(crate) fn republish_relaying_coordinators(
    state: &crate::server::AppState,
    project_id: &str,
    session_id: &str,
) {
    for (coordinator_project, coordinator_session) in coordinators_relaying(project_id, session_id)
    {
        crate::server::republish_session_chat(state, &coordinator_project, &coordinator_session);
    }
}

/// The relayed cards' Autopilot lines as they are now: the panel keeps the line it saw at its last
/// rebuild, and a line that changed since (the user's "Leave it", Autopilot moving from
/// looking to its supervisor) is written in here, so a frame never waits for the next rebuild.
/// Unchanged lines leave the summary as it is, which keeps its digest.
fn with_current_autopilot_lines(value: &mut Value) {
    for field in ["approvals", "relayedWaits"] {
        let Some(cards) = value.get_mut(field).and_then(Value::as_array_mut) else {
            continue;
        };
        for card in cards.iter_mut().filter(|card| card["status"] == "open") {
            let line = crate::autopilot::relayed_card_line(
                card["projectId"].as_str().unwrap_or_default(),
                card["sessionId"].as_str().unwrap_or_default(),
            );
            let shown = card.get("autopilot").filter(|line| !line.is_null());
            if shown != line.as_ref() {
                match line {
                    Some(line) => card["autopilot"] = line,
                    None => {
                        if let Some(card) = card.as_object_mut() {
                            card.remove("autopilot");
                        }
                    }
                }
            }
        }
    }
}

/// The relayed cards that ended since the panel was built, as they ended, with the card their thread
/// asks instead; a thread that asks nothing any more goes on, and its line of work with it.
///
/// CDXC:Coordinators 2026-12-29 WHY:
/// User: "I keep allowing it and it still shows". The panel is built by the supervisor's pass, which can take over a minute on a busy computer, and until then every list offered Allow for a command that had already run; each further press was refused. So what became of a card is read here, as Autopilot's line is, and never waits for the pass.
fn with_current_cards(value: &mut Value) {
    fn rows<'a>(value: &'a mut Value, list: &str) -> impl Iterator<Item = &'a mut Value> {
        let rows = value.pointer_mut(list).and_then(Value::as_array_mut);
        rows.into_iter().flatten()
    }
    let mut go_on = HashMap::new();
    let mut asked = Vec::new();
    for list in ["/approvals", "/relayedWaits"] {
        for card in rows(value, list).filter(|card| card["status"] == "open") {
            let Some(since) = super::relay::since(card) else {
                continue;
            };
            if !since.waits {
                go_on.insert(super::relay::thread_key(card), since.turn_is_over);
            }
            asked.extend(since.next);
            *card = since.ended;
        }
    }
    for mut card in asked {
        super::dismissed_cards::can_be_dismissed(&mut card);
        let list = if every_client_knows(&card) {
            "approvals"
        } else {
            "relayedWaits"
        };
        if let Some(cards) = value.get_mut(list).and_then(Value::as_array_mut) {
            cards.push(card);
        }
    }
    if go_on.is_empty() {
        return;
    }
    let goes_on = |thread: &mut Value| {
        let turn_is_over = go_on.get(&super::relay::thread_key(thread));
        if let (Some(thread), Some(over)) = (thread.as_object_mut(), turn_is_over) {
            super::relay::goes_on(thread, *over);
        }
        turn_is_over.is_some()
    };
    for thread in rows(value, "/threads") {
        goes_on(thread);
    }
    // As `derive` in work.rs has it once the pass has run: left as Needs you with nobody waiting,
    // the line of work would offer Done for what still runs.
    for item in rows(value, "/work/items") {
        let (mut follows, mut at_work) = (false, None);
        for thread in rows(item, "/threads") {
            follows |= goes_on(thread);
            if at_work.is_none() && thread["state"] == "working" {
                at_work = Some(json!({
                    "kind": "thread", "label": thread["title"], "ref": thread["sessionId"],
                }));
            }
        }
        let asks = |list: &str, open: fn(&Value) -> bool| {
            item[list]
                .as_array()
                .is_some_and(|rows| rows.iter().any(open))
        };
        let waits_on_user = asks("asks", |ask| ask["open"] == true)
            || asks("threads", super::work::thread_wait_needs_user);
        if follows && item["status"] == "needs" && !waits_on_user {
            item["status"] = json!("moving");
            item["owner"] =
                at_work.unwrap_or_else(|| json!({ "kind": "coordinator", "label": "Coordinator" }));
        }
    }
}

/// Adds `coordinatorThreads` to a chat frame of a coordinator session.
/// Runs under the chat stream emit lock, so it reads only cached state (GBot desk and Chief
/// welcome refresh asynchronously in the background and republish on change).
pub fn insert_coordinator_threads(
    frame: &mut Map<String, Value>,
    project_id: &str,
    session_id: &str,
) {
    insert_coordinator_threads_inner(frame, project_id, session_id, false);
}

/// Adds `coordinatorThreads` to an HTTP `readSessionChat` response (outside the stream emit lock):
/// warms a cold GBot desk or Chief welcome cache once synchronously, then uses background refresh.
pub fn insert_coordinator_threads_for_read(
    frame: &mut Map<String, Value>,
    project_id: &str,
    session_id: &str,
) {
    insert_coordinator_threads_inner(frame, project_id, session_id, true);
}

fn insert_coordinator_threads_inner(
    frame: &mut Map<String, Value>,
    project_id: &str,
    session_id: &str,
    allow_cold_blocking: bool,
) {
    let value = panels().lock().ok().and_then(|panels| {
        panels
            .get(&(project_id.to_string(), session_id.to_string()))
            .map(|panel| panel.summary.clone())
    });
    if let Some(mut value) = value {
        with_current_cards(&mut value);
        with_current_autopilot_lines(&mut value);
        // Chief of Staff's chat says what it is for (gx-chat-core extras/document.rs).
        let paths = crate::paths::get_gxserver_paths(None);
        let chief =
            crate::chief::chief_key(&paths).is_some_and(|(chief_project, chief_session)| {
                chief_project == project_id && chief_session == session_id
            });
        if chief {
            value["chief"] = Value::Bool(true);
            // What its welcome card shows (chief/welcome.rs).
            let welcome = if allow_cold_blocking {
                crate::chief::welcome_state(&paths)
            } else {
                let republish = crate::gbots::computer_app_state()
                    .map(|state| (state, project_id.to_string(), session_id.to_string()));
                crate::chief::welcome_state_cached(&paths, republish)
            };
            if let Some(welcome) = welcome {
                value["chiefWelcome"] = welcome;
            }
        }
        // A GBot's chats carry its desk (gbots/desk.rs), drawn above the transcript.
        if let Some(state) = crate::gbots::computer_app_state() {
            let desk = if allow_cold_blocking {
                crate::gbots::gbot_chat_desk_for_read(&state, project_id, session_id)
            } else {
                crate::gbots::gbot_chat_desk_cached(&state, project_id, session_id)
            };
            if let Some(desk) = desk {
                value["gbotDesk"] = desk;
            }
        }
        frame.insert("coordinatorThreads".to_string(), value);
    }
    // An ordinary session's own work items ride beside it (session_work.rs).
    super::session_work::insert_session_work(frame, project_id, session_id);
}

/// One thread's panel row, kept while nothing it was built from has changed.
struct CachedRow {
    /// Shared with the kept threads (thread_reads.rs), so its text is in memory once.
    thread: std::sync::Arc<ThreadRecord>,
    /// A hash of the session row's stored columns, `None` when the row is gone.
    session: Option<u64>,
    row: Value,
    /// When the row's `recent` mark runs out, while it has one.
    recent_until: Option<chrono::DateTime<chrono::Utc>>,
    /// The supervisor's view of the thread it was built with (live.rs).
    live: Option<ThreadLive>,
    /// When a resolved thread's row next reads its session row again (`RESOLVED_RECHECK`).
    recheck_at: std::time::Instant,
    /// Changes exactly when `row` does (`row_generation`).
    generation: u64,
}

/// CDXC:Coordinators 2026-11-08 WHY:
/// The supervisor still read and hashed every thread's session row every two seconds to learn a
/// cached row was unchanged: on the profiled Mac about 900 of the 1,000 threads were resolved, and
/// that read was a third of the panels' cost (gxserver idled at 20% of a core). A resolved
/// thread's row is in the board's done list and the "N more" read, and its session changes only
/// when someone renames, retags or reopens it, so it reads its session row again every 30 to 40
/// seconds (spread over the threads) instead of every tick. A change to its thread record (a
/// reopen), its live state or its `recent` mark still rebuilds it on the next tick.
const RESOLVED_RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

fn resolved_recheck_at(key: &SessionKey) -> std::time::Instant {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    std::time::Instant::now()
        + RESOLVED_RECHECK
        + std::time::Duration::from_millis(hasher.finish() % 10_000)
}

/// What one coordinator's panel was last built from.
struct PanelInputs {
    /// Each local thread's row, by key and generation, in the panel's input order.
    row_ids: Vec<(SessionKey, u64)>,
    /// The threads on other computers, built fresh every tick (`build_remote_row`).
    remote_rows: Vec<Value>,
    /// The subworkers its threads opened, for their approval cards only, and its own ones, listed
    /// (`subworker_rows`).
    subworker_rows: (Vec<Value>, Vec<Value>),
    /// The very list `list_all_work_items` gave while the items are unchanged, so comparing it
    /// with the next one is a pointer comparison.
    items: Arc<Vec<super::work::WorkItem>>,
    custom_tags: Value,
    /// The coordinator's Topic (session_work.rs), shown at the top of its Work panel.
    topic: Value,
    /// When Ghostex last wrote a line into its chat (step_lines.rs).
    step_lines_at: Option<String>,
    /// The coordinator's idle floor (turns.rs): a new turn moves items in or out of In progress.
    idle_floor: chrono::DateTime<chrono::Utc>,
    /// Earliest future `snoozed_until` among open asks in `items`, so snooze expiry invalidates
    /// this cache on the next tick instead of waiting up to `PANEL_REBUILD_EVERY`.
    next_snooze_expiry: Option<chrono::DateTime<chrono::Utc>>,
    built_at: std::time::Instant,
    /// Its Being built pages, when each one's thread last reported, and whether a coordinator-held
    /// page has crossed the 24-hour stale threshold (coming_pages.rs).
    coming: (
        Vec<super::coming_pages::ComingPage>,
        Vec<(i64, Option<String>, bool)>,
    ),
    /// Coordinators v2 rollout summary (version, queued, idle, silenced, conversion links).
    v2_upgrade: Value,
    /// The threads' cards the user dismissed (dismissed_cards.rs).
    dismissed: Vec<super::dismissed_cards::DismissedCard>,
    /// A thread said something new about its card while this was built, which counted before the
    /// row that was read: the same rows can give other cards next time.
    cards_moved: bool,
}

fn next_snooze_expiry(
    items: &[super::work::WorkItem],
    now: chrono::DateTime<chrono::Utc>,
) -> Option<chrono::DateTime<chrono::Utc>> {
    items
        .iter()
        .flat_map(|item| item.asks.iter())
        .filter(|ask| ask.is_open())
        .filter_map(|ask| ask.snoozed_until.as_deref())
        .filter_map(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|at| at.with_timezone(&chrono::Utc))
        .filter(|at| *at > now)
        .min()
}

/// CDXC:Coordinators 2026-11-08 WHY:
/// Every tick sorted, summarised and rebuilt the board of every coordinator's panel, though
/// between two ticks nearly every panel is built from exactly the same rows. A panel whose rows,
/// board items, tag catalog and intro choice equal what it was last built from is kept as it is.
/// The board's groups move with the day and the relayed approval cards end after two hours
/// (board.rs, relay.rs), so a kept panel is still rebuilt at least every minute.
///
/// CDXC:Coordinators 2026-11-12 WHY:
/// A panel with any thread on another computer used to be rebuilt every tick for its rows' clock-dependent `recent` mark. On the profiled Mac that was the coordinator holding 1,142 of the 1,258 threads and 350 work items (two remote threads, both resolved), so its board, work list and panel were rebuilt every two seconds: about half of gxserver's idle CPU. The remote rows are built every tick and compared like the local ones, so a mark that runs out still rebuilds the panel on that tick. The local rows are compared by key and generation (`row_generation`) instead of being cloned and compared in full every tick.
const PANEL_REBUILD_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

fn panel_inputs() -> &'static Mutex<HashMap<SessionKey, PanelInputs>> {
    static INPUTS: OnceLock<Mutex<HashMap<SessionKey, PanelInputs>>> = OnceLock::new();
    INPUTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The last row built for each thread whose row is not cached (an open running thread, or one
/// whose session row could not be read), with its generation, so an unchanged rebuild keeps it.
fn fresh_rows() -> &'static Mutex<HashMap<SessionKey, (u64, Value)>> {
    static FRESH: OnceLock<Mutex<HashMap<SessionKey, (u64, Value)>>> = OnceLock::new();
    FRESH.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The generation of a row just built: the previous one's when the row is unchanged, a new one
/// otherwise. A panel is kept when its rows' keys and generations are what it was built from.
fn row_generation(previous: Option<(u64, &Value)>, row: &Value) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    match previous {
        Some((generation, previous)) if previous == row => generation,
        _ => NEXT.fetch_add(1, Ordering::Relaxed),
    }
}

fn rows() -> &'static Mutex<HashMap<SessionKey, CachedRow>> {
    static ROWS: OnceLock<Mutex<HashMap<SessionKey, CachedRow>>> = OnceLock::new();
    ROWS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// CDXC:Coordinators 2026-10-23 WHY:
/// Every two seconds the supervisor rebuilt every thread's row (about 300 on a long-lived install), reading and parsing each session's JSON columns and working out its title, although nearly all of them are resolved or closed threads that cannot change by themselves. A row that depends on neither the clock nor the supervisor's in-memory screen readings (a resolved thread, a session that is gone or not running, with no rename waiting on its agent) is now kept until its thread record or any stored column of its session row changes, or its two-hour `recent` mark runs out. Rows of open running threads are rebuilt every tick as before, so nothing shows later than it did.
fn row_is_stable(thread: &ThreadRecord, session: Option<&Value>) -> bool {
    let Some(session) = session else {
        return true;
    };
    // `project_session_title` shows a waiting rename for eight seconds from its request.
    if crate::presentation::util::read_runtime_text(session, "pendingAgentTitleRequestStatus")
        .as_deref()
        == Some("pending")
    {
        return false;
    }
    if crate::secret_requests::has_pending_for_session(&thread.project_id, &thread.session_id) {
        return false;
    }
    thread.is_resolved() || effective_lifecycle_state(session) != "running"
}

/// A working thread's line, from its brief: the brief's opening heading when it has one (a brief's
/// heading names the work, unlike a report's), else its first sentence after the repo line.
fn task_line(task: &str) -> String {
    let first = task.lines().map(str::trim).find(|line| !line.is_empty());
    if let Some(heading) = first.and_then(|line| line.strip_prefix('#')) {
        let heading = heading.trim_start_matches('#').trim();
        if !heading.is_empty() {
            return report_headline(heading, 140);
        }
    }
    report_headline(task_without_repo_line(task), 140)
}

/// A brief without its opening "Repo: <path> (branch)." line, which says where, not what: a
/// working thread's line in Workers and on the board names the work instead.
fn task_without_repo_line(task: &str) -> &str {
    let trimmed = task.trim_start();
    if !trimmed.starts_with("Repo:") {
        return task;
    }
    // The line ends at its first sentence (". ") or its newline, whichever comes first.
    let end = [
        trimmed.find(". ").map(|at| at + 2),
        trimmed.find('\n').map(|at| at + 1),
    ]
    .into_iter()
    .flatten()
    .min();
    match end.map(|at| &trimmed[at..]) {
        Some(rest) if !rest.trim().is_empty() => rest,
        _ => task,
    }
}

/// The most links a board card shows on its second line.
const BOARD_CARD_LINKS: usize = 3;

/// The work a thread is linked to, for its board card's second line: its open PRs, then its open
/// issues, then its open Linear tickets, as session links last read them, each with what opens it.
/// Merged, closed and finished links and links a person removed are left out, and only the first
/// few are kept.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User, of the first board: "no need to show first line or the name of the thread, no one cares
/// about that. please make this more focused on the branch/pr/issue/linear so i can click on those
/// if i wanna see". A card's second line is these links (session links, the same the sidebar's link
/// chips read), each opening its page.
fn work_links_of(session: &Value) -> Vec<Value> {
    use crate::session_links::{SessionLinkKind, SessionLinkRef};
    let links = crate::session_links::stored_session_links(session);
    let mut out: Vec<(u8, Value)> = links
        .items
        .iter()
        .filter(|item| !links.is_removed(&item.link.key()))
        .filter_map(|item| {
            let read = links
                .read
                .get(&item.link.key())
                .cloned()
                .unwrap_or(Value::Null);
            let state = read["state"].as_str().unwrap_or_default().to_string();
            // Merged, closed or finished work is not where the thread is now.
            if read["finished"] == true || matches!(state.as_str(), "merged" | "closed") {
                return None;
            }
            let url = read["url"]
                .as_str()
                .map(str::to_string)
                .or_else(|| item.url.clone())
                .or_else(|| item.link.web_url());
            let (kind, label, rank) = match &item.link {
                SessionLinkRef::Github {
                    kind: SessionLinkKind::PullRequest,
                    number,
                    ..
                } => (
                    "pr",
                    format!("#{number}"),
                    if matches!(state.as_str(), "open" | "draft" | "") {
                        0
                    } else {
                        3
                    },
                ),
                // A GitLab merge request is drawn as a PR, named the GitLab way.
                SessionLinkRef::Gitlab { number, .. } => (
                    "pr",
                    format!("!{number}"),
                    if matches!(state.as_str(), "open" | "draft" | "") {
                        0
                    } else {
                        3
                    },
                ),
                SessionLinkRef::Github { number, .. } => ("issue", format!("#{number}"), 1),
                SessionLinkRef::Linear { identifier } => ("linear", identifier.clone(), 2),
                SessionLinkRef::Jira { key } => ("jira", key.clone(), 2),
            };
            let mut link = json!({ "kind": kind, "label": label, "state": state });
            for field in ["checks", "title", "stateName"] {
                if let Some(value) = read.get(field).and_then(Value::as_str) {
                    link[field] = json!(value);
                }
            }
            if let Some(url) = url {
                link["url"] = json!(url);
            }
            Some((rank, link))
        })
        .collect();
    out.sort_by_key(|(rank, _)| *rank);
    out.into_iter()
        .take(BOARD_CARD_LINKS)
        .map(|(_, link)| link)
        .collect()
}

/// How recently a PR linked by someone else (a person, a mention) counts as the thread's work.
const BOARD_PR_RECENT_HOURS: i64 = 24;

/// The PR the board shows for a thread: an open (or draft) PR it is working on, as last read
/// (session links), the newest linked first. Its own count whenever they were linked: one it
/// opened or reported, or its branch's. One someone else linked counts only for a day after it
/// was linked. A merged or closed PR is never current work, so it shows no tag.
///
/// CDXC:Coordinators 2026-11-05 WHY:
/// The Incoming Issues Manager's row carried "PR #249 merged", a link from long ago that says
/// nothing about what it does now. The coordinator asked to count only open PRs linked recently or
/// by the thread itself.
fn pull_request_of(session: &Value) -> Option<Value> {
    use crate::session_links::{SessionLinkKind, SessionLinkRef, SessionLinkSource};
    let links = crate::session_links::stored_session_links(session);
    let now = chrono::Utc::now();
    let recent = |added_at: Option<&str>| {
        added_at
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .is_some_and(|at| now.signed_duration_since(at).num_hours() < BOARD_PR_RECENT_HOURS)
    };
    links
        .items
        .iter()
        .filter_map(|item| {
            let (SessionLinkRef::Github {
                kind: SessionLinkKind::PullRequest,
                number,
                ..
            }
            | SessionLinkRef::Gitlab { number, .. }) = &item.link
            else {
                return None;
            };
            let key = item.link.key();
            if links.is_removed(&key) {
                return None;
            }
            let own = matches!(
                item.source,
                SessionLinkSource::Branch
                    | SessionLinkSource::AgentOpened
                    | SessionLinkSource::AgentReported
            );
            if !own && !recent(item.added_at.as_deref()) {
                return None;
            }
            let read = links.read.get(&key).cloned().unwrap_or(Value::Null);
            let state = read["state"].as_str().unwrap_or("open").to_string();
            if !matches!(state.as_str(), "open" | "draft") {
                return None;
            }
            let rank = 0;
            let mut pr = json!({ "number": number, "state": state });
            for field in ["checks", "review", "url"] {
                if let Some(value) = read.get(field).and_then(Value::as_str) {
                    pr[field] = json!(value);
                }
            }
            if pr.get("url").is_none() {
                if let Some(url) = item.link.web_url() {
                    pr["url"] = json!(url);
                }
            }
            Some((rank, item.added_at.clone().unwrap_or_default(), pr))
        })
        .min_by(|left, right| left.0.cmp(&right.0).then_with(|| right.1.cmp(&left.1)))
        .map(|(_, _, pr)| pr)
}

fn build_row(
    server_id: &str,
    thread: &ThreadRecord,
    session: Option<&Value>,
    live: Option<&ThreadLive>,
    generated_at: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Value {
    let state = classify_thread_session(session, ThreadProgress::of(thread), generated_at, false);
    // The supervisor's transcript reading wins over hooks that say it stopped (live.rs).
    let state = if state == ThreadState::Finished && live.is_some_and(|live| live.working) {
        ThreadState::Working
    } else {
        state
    };
    let last_report = thread
        .last_report
        .as_deref()
        .filter(|report| !report.trim().is_empty())
        .map(|report| report_headline(report, 140));
    let report_line = last_report.clone();
    let wait_info = session.and_then(|session| thread_wait_info(session, state));
    let detail = match state {
        ThreadState::Waiting => wait_info
            .as_ref()
            .map(|info| info.summary.clone())
            .filter(|summary| !summary.is_empty())
            .or_else(|| {
                session
                    .and_then(waiting_prompt)
                    .map(|prompt| report_headline(&prompt.summary, 140))
            })
            .unwrap_or_else(|| "Waiting for an answer".to_string()),
        // What it says in the turn it is on beats its last report, and that beats the brief it
        // started from: a long-lived thread's brief is about its first task, its last report about
        // its latest one, and neither about what it is doing now.
        ThreadState::Working => live
            .and_then(|live| live.activity.clone())
            .or(last_report)
            .unwrap_or_else(|| task_line(&thread.task)),
        // A thread with no report yet says what it was given.
        _ => last_report.unwrap_or_else(|| task_line(&thread.task)),
    };
    // The session's own activity clock, as the sidebar's relative time reads it; a thread whose
    // session is gone falls back to its record's last change.
    let active_at = session
        .and_then(|session| session.get("lastActiveAt"))
        .and_then(Value::as_str)
        .unwrap_or(thread.updated_at.as_str())
        .to_string();
    let mut row = json!({
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "title": session.map(session_title_of).unwrap_or_else(|| report_headline(&thread.task, 60)),
        "state": state.as_str(),
        "detail": detail,
        "activeAt": active_at,
        // What a reference to the thread in the coordinator's chat names (the + mention's form).
        "globalRef": crate::ids::create_global_session_ref(server_id, &thread.project_id, &thread.session_id),
    });
    // Its last report on its own, which a work item pill's card in the Workers list quotes while
    // the row's line says what it is doing now (gx-chat-core extras/coordinator_threads.rs
    // `attach_items`, CDXC:Coordinators 2026-11-13).
    if let Some(report) = &report_line {
        row["lastReport"] = json!(report);
    }
    let recent = is_recent(&active_at, now);
    if recent {
        row["recent"] = json!(true);
    }
    // What its newest turn is doing and has done, for its Workers row (turn_work.rs); read only for
    // the threads the popover lists without "N more".
    if recent || matches!(state, ThreadState::Working | ThreadState::Waiting) {
        if let Some(work) = session.and_then(|session| {
            super::turn_work::turn_work(
                &(thread.project_id.clone(), thread.session_id.clone()),
                session,
            )
        }) {
            row["turnWork"] = work.to_value();
        }
    }
    // Its tag as its sidebar row shows it (a legacy favorite reads as the `favorite` tag), for its
    // board card (board.rs).
    if let Some(session) = session {
        let tag = session
            .get("sessionTag")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !tag.is_empty() {
            row["sessionTag"] = json!(tag);
        } else if session.get("isFavorite").and_then(Value::as_bool) == Some(true) {
            row["sessionTag"] = json!("favorite");
        }
    }
    // A working thread that has gone quiet says so where its detail shows (the Threads panel and
    // the board's In progress row), and a stuck one carries the board's red "Not moving" chip; see
    // coordinators/stall.rs.
    if let Some(detail) =
        crate::session_self_heal::attention_detail(&thread.project_id, &thread.session_id)
    {
        // Its terminal ended and Ghostex could not restart it (session_self_heal.rs).
        row["detail"] = json!(detail);
        row["stuck"] = json!(true);
    } else if let Some(detail) = super::task_wait::detail(&thread.project_id, &thread.session_id)
        .filter(|_| wait_info.is_none() && state != ThreadState::Waiting)
    {
        row["detail"] = json!(detail);
        row["taskWait"] = json!(detail);
    } else if live.is_some_and(|live| live.on_cloud)
        && matches!(state, ThreadState::Finished | ThreadState::Sleeping)
    {
        // A wait like the one above, so its item stays under In progress.
        let detail = "Waiting for its Claude cloud subworkers";
        row["detail"] = json!(detail);
        row["taskWait"] = json!(detail);
    } else if let Some(wait) = live
        .and_then(|live| live.waits_for.as_deref())
        .filter(|_| state == ThreadState::Finished || state == ThreadState::Sleeping)
    {
        let detail = report_headline(&format!("Waiting for {wait}"), 140);
        // It is still on its task, so its item stays under In progress (work.rs `derive`).
        row["taskWait"] = json!(detail);
        row["detail"] = json!(detail);
    } else if state == ThreadState::Working {
        if let Some(quiet) = super::stall::session_quiet(&thread.project_id, &thread.session_id)
            .filter(|quiet| quiet.stalled)
        {
            row["detail"] = json!(super::stall::quiet_detail(&quiet, now.timestamp_millis()));
            row["stalled"] = json!(true);
            if quiet.stuck {
                row["stuck"] = json!(true);
            }
            if let Some(since) = super::stall::iso_from_ms(quiet.quiet_since) {
                row["quietSince"] = json!(since);
            }
        }
    } else if super::stall::session_stuck_since(&thread.project_id, &thread.session_id).is_some() {
        // An idle thread its background job still waits for, even after its nudge (idle_wait.rs).
        row["stuck"] = json!(true);
    }
    if let Some(info) = &wait_info {
        row["waitKind"] = json!(info.kind.as_str());
        if !info.summary.is_empty() {
            row["waitSummary"] = json!(info.summary);
        }
        if let Some(resets_at) = &info.resets_at {
            row["waitResetsAt"] = json!(resets_at);
        }
        if info.auto_recover {
            row["waitAutoRecover"] = json!(true);
        }
        row["waitNeedsUser"] = json!(info.needs_user);
    }
    if state == ThreadState::Waiting && session.is_some_and(thread_needs_user_approval) {
        row["needsApproval"] = json!(true);
    }
    // The card the coordinator's chat relays, for an approval and for every other screen the
    // thread waits on (CDXC:Coordinators 2026-12-05 in relay.rs); `track_approvals` takes it off
    // the row.
    if state == ThreadState::Waiting {
        if let Some(card) = session.and_then(super::relay::relay_card_to_show) {
            row["relay"] = card;
        }
    }
    if let Some(resolved_at) = &thread.resolved_at {
        row["resolvedAt"] = json!(resolved_at);
    }
    // Why a message can't reach it, so a menu that writes to it says where the words go instead.
    match session {
        None => row["noReply"] = json!("gone"),
        Some(session) if crate::work_mode::cleaned_thread_wake_refusal(session).is_some() => {
            row["noReply"] = json!("cleanedUp");
        }
        Some(_) => {}
    }
    // What an idle or sleeping thread still owes, and since when (idle_wait.rs): the board puts it
    // under In progress with that, not under To do as parked.
    if let Some((reason, since)) = live.and_then(|live| live.unfinished) {
        if matches!(state, ThreadState::Finished | ThreadState::Sleeping) {
            row["unfinished"] = json!(reason.as_str());
            if let Some(since) = super::stall::iso_from_ms(since) {
                row["unfinishedSince"] = json!(since);
            }
        }
    }
    if let Some(started) = live
        .and_then(|live| live.turn_started_ms)
        .filter(|_| state == ThreadState::Working)
        .and_then(super::stall::iso_from_ms)
    {
        row["turnStartedAt"] = json!(started);
    }
    // A report with an Untested section says the work was not tried for real.
    if thread
        .last_report
        .as_deref()
        .is_some_and(|report| report.contains('\u{1f9ea}'))
    {
        row["untested"] = json!(true);
    }
    if let Some(pull_request) = session.and_then(pull_request_of) {
        row["pullRequest"] = pull_request;
    }
    if let Some(session) = session {
        let links = work_links_of(session);
        if !links.is_empty() {
            row["links"] = Value::Array(links);
        }
        if let Some(agent) = crate::presentation::util::session_agent_icon(None, session) {
            row["agent"] = json!(agent);
        }
    }
    if let Some(session) = session {
        if let Some(lifecycle) = session.get("lifecycleState") {
            row["lifecycleState"] = lifecycle.clone();
        }
        if let Some(marker) = crate::worktree_sessions::read_worktree_session_marker(session) {
            row["branch"] = json!(marker.branch);
            row["worktreePath"] = json!(marker.path);
        } else if let Some(cwd) = session
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            row["worktreePath"] = json!(cwd);
        }
    }
    row
}

/// One linked session row in a lead session's Workers popover (`lead_links`, migration 0084):
/// uses the same state classification, wait metadata, turn phase/stats and stall checks as
/// `build_row`, without coordinator-only approval relays or brief tasks.
fn build_lead_row(
    server_id: &str,
    link: &crate::agents::lead_links::LeadLink,
    session: Option<&Value>,
    generated_at: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Value {
    let progress = ThreadProgress {
        resolved: false,
        has_run: true,
    };
    let state = classify_thread_session(session, progress, generated_at, false);
    let wait_info = session.and_then(|session| thread_wait_info(session, state));
    let detail = match state {
        ThreadState::Waiting => wait_info
            .as_ref()
            .map(|info| info.summary.clone())
            .filter(|summary| !summary.is_empty())
            .or_else(|| {
                session
                    .and_then(waiting_prompt)
                    .map(|prompt| report_headline(&prompt.summary, 140))
            })
            .unwrap_or_else(|| "Waiting for an answer".to_string()),
        _ => String::new(),
    };
    let fallback_at = link
        .reported_at
        .as_deref()
        .or(link.owed_since.as_deref())
        .unwrap_or(link.created_at.as_str());
    let active_at = session
        .and_then(|session| session.get("lastActiveAt"))
        .and_then(Value::as_str)
        .unwrap_or(fallback_at)
        .to_string();
    let mut row = json!({
        "projectId": link.project_id,
        "sessionId": link.session_id,
        "title": session.map(session_title_of).unwrap_or_else(|| link.session_id.clone()),
        "state": state.as_str(),
        "detail": detail,
        "activeAt": active_at,
        "globalRef": crate::ids::create_global_session_ref(server_id, &link.project_id, &link.session_id),
    });
    let recent = is_recent(&active_at, now);
    if recent {
        row["recent"] = json!(true);
    }
    if recent || matches!(state, ThreadState::Working | ThreadState::Waiting) {
        if let Some(work) = session.and_then(|session| {
            super::turn_work::turn_work(
                &(link.project_id.clone(), link.session_id.clone()),
                session,
            )
        }) {
            row["turnWork"] = work.to_value();
        }
    }
    if let Some(detail) =
        crate::session_self_heal::attention_detail(&link.project_id, &link.session_id)
    {
        row["detail"] = json!(detail);
        row["stuck"] = json!(true);
    } else if state == ThreadState::Working {
        if let Some(quiet) = super::stall::session_quiet(&link.project_id, &link.session_id)
            .filter(|quiet| quiet.stalled)
        {
            row["detail"] = json!(super::stall::quiet_detail(&quiet, now.timestamp_millis()));
            row["stalled"] = json!(true);
            if quiet.stuck {
                row["stuck"] = json!(true);
            }
            if let Some(since) = super::stall::iso_from_ms(quiet.quiet_since) {
                row["quietSince"] = json!(since);
            }
        }
    } else if super::stall::session_stuck_since(&link.project_id, &link.session_id).is_some() {
        row["stuck"] = json!(true);
    }
    if let Some(info) = &wait_info {
        row["waitKind"] = json!(info.kind.as_str());
        if !info.summary.is_empty() {
            row["waitSummary"] = json!(info.summary);
        }
        if let Some(resets_at) = &info.resets_at {
            row["waitResetsAt"] = json!(resets_at);
        }
        if info.auto_recover {
            row["waitAutoRecover"] = json!(true);
        }
        row["waitNeedsUser"] = json!(info.needs_user);
    }
    if state == ThreadState::Waiting && session.is_some_and(thread_needs_user_approval) {
        row["needsApproval"] = json!(true);
    }
    if state == ThreadState::Waiting {
        if let Some(card) = session.and_then(super::relay::relay_card_to_show) {
            row["relay"] = card;
        }
    }
    if let Some(pull_request) = session.and_then(pull_request_of) {
        row["pullRequest"] = pull_request;
    }
    if let Some(session) = session {
        let links = work_links_of(session);
        if !links.is_empty() {
            row["links"] = Value::Array(links);
        }
        if let Some(agent) = crate::presentation::util::session_agent_icon(None, session) {
            row["agent"] = json!(agent);
        }
        if let Some(lifecycle) = session.get("lifecycleState") {
            row["lifecycleState"] = lifecycle.clone();
        }
        if let Some(marker) = crate::worktree_sessions::read_worktree_session_marker(session) {
            row["branch"] = json!(marker.branch);
            row["worktreePath"] = json!(marker.path);
        } else if let Some(cwd) = session
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            row["worktreePath"] = json!(cwd);
        }
    }
    row
}

/// A subworker's row in the Workers list of the session that opened it.
struct SubworkerRow {
    opener: SessionKey,
    coordinator: Option<SessionKey>,
    row: Value,
}

/// Every subworker as a Workers row, the closed ones too, so they open again from there
/// (CDXC:SubworkerSessions 2026-12-24 in agents/subworker_links/mod.rs).
fn open_subworker_rows(
    db: &Connection,
    server_id: &str,
    sessions: &mut TickSessionCache<'_>,
    generated_at: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<SubworkerRow> {
    let mut coordinators: HashMap<SessionKey, Option<SessionKey>> = HashMap::new();
    crate::agents::subworker_links::list_subworker_links(db)
        .into_iter()
        .map(|link| {
            let opener = link.opener_key();
            let coordinator = coordinators
                .entry(opener.clone())
                .or_insert_with(|| crate::agents::subworker_links::coordinator_above(db, &opener))
                .clone();
            let mut row = if link.is_remote() {
                build_remote_row(
                    &RemoteThreadRecord {
                        server_id: link.server_id,
                        project_id: link.project_id,
                        session_id: link.session_id,
                        coordinator_project_id: opener.0.clone(),
                        coordinator_session_id: opener.1.clone(),
                        task: String::new(),
                        title: link.title,
                        resolved_at: None,
                        observed_working: false,
                        reported_at: None,
                        reported_prompt_key: None,
                        last_report: None,
                        last_state: Some(link.state),
                        reported_message_id: None,
                        checked_activity_ms: None,
                        updated_at: link.updated_at,
                    },
                    now,
                )
            } else {
                let closed = link.state == "closed";
                let session = sessions.get(&link.key());
                let title = link.title.clone();
                let mut row = build_lead_row(
                    server_id,
                    &crate::agents::lead_links::LeadLink {
                        project_id: link.project_id,
                        session_id: link.session_id,
                        lead_project_id: opener.0.clone(),
                        lead_session_id: opener.1.clone(),
                        owed_since: None,
                        observed_working: false,
                        reported_at: None,
                        reported_prompt_key: None,
                        reported_quiet_since: None,
                        created_at: link.created_at,
                        reported_owed_since: None,
                        reported_reply_at: None,
                        report_marker: None,
                    },
                    session.as_deref(),
                    generated_at,
                    now,
                );
                if closed && session.is_none() && !title.is_empty() {
                    row["title"] = json!(title);
                }
                row
            };
            row["isSubworker"] = json!(true);
            leave_cloud_question_to_worker(&mut row);
            SubworkerRow {
                opener,
                coordinator,
                row,
            }
        })
        .collect()
}

/// A Claude cloud subworker's question goes to its worker with its words
/// (claude_cloud/subworker.rs), and the worker asks the user when it can't answer: no ping of its own.
/// It has no card on this computer, so its waiting reads as an approval (`thread_needs_user_approval`)
/// though there is nothing to approve here. A secret or a sign-in stays the user's.
fn leave_cloud_question_to_worker(row: &mut Value) {
    if row["agent"] == crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID
        && row["state"] == "waiting"
        && !matches!(row["waitKind"].as_str(), Some("secret" | "signIn"))
    {
        row["waitKind"] = json!("question");
        row["waitSummary"] = json!("Waiting for an answer");
        row["waitNeedsUser"] = json!(false);
        if let Some(row) = row.as_object_mut() {
            row.remove("needsApproval");
        }
    }
}

/// The rows of the subworkers `key`'s threads opened, and of its own.
fn subworker_rows_of(subworkers: &[SubworkerRow], key: &SessionKey) -> (Vec<Value>, Vec<Value>) {
    let rows = |own: bool| {
        subworkers
            .iter()
            .filter(|subworker| {
                (subworker.opener == *key) == own
                    && (own || subworker.coordinator.as_ref() == Some(key))
            })
            .map(|subworker| subworker.row.clone())
            .collect()
    };
    (rows(false), rows(true))
}

/// A thread on another computer this one is connected to, from what the remote supervisor last saw
/// of it (server/coordinator_remote_runtime.rs). `serverId` tells the panel's click to open it on
/// that computer, and `computer` names it on the row.
///
/// CDXC:RemoteMachines 2026-11-04 WHY:
/// User, of a thread this Mac's coordinator started on their Windows computer: "why dont i see that thread in the workers under you??". The Workers list read only `coordinator_threads`, the links of threads on this computer, so a coordinator's threads on other computers (`coordinator_remote_threads`, linked by `start-thread --computer`) were missing from it. They are built here from the link alone: the other computer may run an older gxserver and knows nothing of the coordinator. A thread whose computer is not connected reads asleep, as the sidebar draws it.
fn build_remote_row(thread: &RemoteThreadRecord, now: chrono::DateTime<chrono::Utc>) -> Value {
    let computer = crate::connected_computers::find(&thread.server_id)
        .map(|computer| computer.name)
        .unwrap_or_default();
    let unreachable = thread.state() == "unreachable";
    let state = if unreachable {
        "sleeping"
    } else {
        thread.state()
    };
    let detail = match state {
        _ if unreachable => "Its computer isn't connected".to_string(),
        "working" => report_headline(&thread.task, 140),
        "waiting" => "Waiting for an answer".to_string(),
        _ => thread
            .last_report
            .as_deref()
            .map(|report| report_headline(report, 140))
            .unwrap_or_default(),
    };
    let title = Some(thread.title.trim())
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| report_headline(&thread.task, 60));
    let mut row = json!({
        "serverId": thread.server_id,
        "computer": computer,
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "globalRef": format!("{}:{}:{}", thread.server_id, thread.project_id, thread.session_id),
        "title": title,
        "state": state,
        "detail": detail,
        "activeAt": thread.updated_at,
    });
    if let Some(report) = thread
        .last_report
        .as_deref()
        .filter(|report| !report.trim().is_empty())
    {
        row["lastReport"] = json!(report_headline(report, 140));
    }
    if is_recent(&thread.updated_at, now) {
        row["recent"] = json!(true);
    }
    // What it waits on, as its own computer shows it: a question card or an open page or form
    // goes to the coordinator (its report carries the page, visual_pages/forward.rs) and is no
    // "Input needed" row; only an approval needs its own chat (CDXC:Coordinators 2026-11-29 in
    // visual_pages/forward.rs). Unknown after a restart until the next pass, when the row keeps
    // the old reading.
    if state == "waiting" {
        if let Some(kind) = super::remote_thread_wait(&thread.key()) {
            row["waitKind"] = json!(kind);
            row["waitNeedsUser"] = json!(kind == "approval");
            if kind == "question" {
                row["detail"] = json!("Sent you its question");
            }
        }
    }
    // What its own computer read of the wait and the card it relays (remote_relay.rs).
    super::decorate_remote_row(&mut row, &thread.key(), unreachable);
    if let Some(resolved_at) = &thread.resolved_at {
        row["resolvedAt"] = json!(resolved_at);
    }
    if let Some(lifecycle) = match state {
        "closed" => Some("stopped"),
        "sleeping" => Some("sleeping"),
        "done" => None,
        _ => Some("running"),
    } {
        row["lifecycleState"] = json!(lifecycle);
    }
    row
}

/// When `is_recent` turns false for this row, if it is true now.
fn recent_until(row: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    if row["recent"] != true {
        return None;
    }
    let active_at = chrono::DateTime::parse_from_rfc3339(row["activeAt"].as_str()?).ok()?;
    Some(active_at.with_timezone(&chrono::Utc) + chrono::Duration::milliseconds(RECENT_THREAD_MS))
}

/// A coordinator's Being built pages with when each one's thread last reported and stale flags.
fn coming_pages_of(
    pages: Vec<super::coming_pages::ComingPage>,
    threads: &[&Arc<ThreadRecord>],
    remote: &[&RemoteThreadRecord],
    now: chrono::DateTime<chrono::Utc>,
) -> (
    Vec<super::coming_pages::ComingPage>,
    Vec<(i64, Option<String>, bool)>,
) {
    if pages.is_empty() {
        return (pages, Vec::new());
    }
    let local: HashMap<SessionKey, &ThreadRecord> = threads
        .iter()
        .map(|thread| (thread.key(), thread.as_ref()))
        .collect();
    let remote: HashMap<(String, SessionKey), &RemoteThreadRecord> = remote
        .iter()
        .map(|thread| {
            (
                (
                    thread.server_id.clone(),
                    (thread.project_id.clone(), thread.session_id.clone()),
                ),
                *thread,
            )
        })
        .collect();
    let reported = super::coming_pages::coming_pages_input(&pages, &local, &remote, now);
    (pages, reported)
}

/// How many rebuilds' changed lists `RebuildLog` keeps for callers that waited on them.
const REBUILD_LOG_LEN: usize = 32;

/// How long an idle coordinator tick may skip full panel rebuilds when no generation or expiry moves.
const PANEL_TICK_SKIP_MAX: std::time::Duration = std::time::Duration::from_secs(30);

/// Snapshot of every input generation and next wall-clock expiry after a full rebuild, used by
/// [`refresh_coordinator_panels_tick`] to skip redundant 2-second idle rebuilds.
struct PanelTickSkipState {
    db_path: String,
    db_stamp: crate::presentation::DbFileStamp,
    presentation_revision: i64,
    work_items_gen: u64,
    live_gen: u64,
    screen_waits_gen: u64,
    dirty_gen: u64,
    threads_write_gen: u64,
    sessions_write_gen: u64,
    presentation_rev_gen: u64,
    rollout_gen: u64,
    remote_thread_stamp: (i64, Option<String>),
    next_expiry: std::time::Instant,
}

/// The rebuilds that ran most recently: the request number each one started after, and the
/// panels it changed.
struct RebuildLog {
    /// Oldest first, at most `REBUILD_LOG_LEN`.
    finished: std::collections::VecDeque<(u64, Vec<SessionKey>)>,
    skip_state: Option<PanelTickSkipState>,
}

/// Counts calls to `refresh_coordinator_panels`; a rebuild that starts after call `n` was counted
/// read everything that call's caller wrote before calling.
static REBUILD_REQUESTS: AtomicU64 = AtomicU64::new(0);
/// Bumped by explicit mutation-triggered rebuilds so the periodic tick never skips them.
static PANEL_DIRTY_GEN: AtomicU64 = AtomicU64::new(1);

fn rebuild_log() -> &'static Mutex<RebuildLog> {
    static LOG: OnceLock<Mutex<RebuildLog>> = OnceLock::new();
    LOG.get_or_init(|| {
        Mutex::new(RebuildLog {
            finished: std::collections::VecDeque::new(),
            skip_state: None,
        })
    })
}

fn read_remote_thread_stamp(db: &Connection) -> (i64, Option<String>) {
    if let Some(kept) = kept::<KeptRemoteThreads>(db) {
        return (kept.all.len() as i64, kept.updated_at.clone());
    }
    db.prepare_cached("SELECT COUNT(*), MAX(updatedAt) FROM coordinator_remote_threads")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_row([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .ok()
        })
        .unwrap_or((0, None))
}

/// Periodic 2-second supervisor tick entry point: skips rebuilding every coordinator's panel when
/// no session, thread, work-item, live-state, or mutation generation moved and no working thread or
/// wall-clock expiry (`recent`, snooze, 30s safety refresh) is due.
pub fn refresh_coordinator_panels_tick(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Vec<SessionKey> {
    let mut sessions = TickSessionCache::new(db, repository);
    refresh_coordinator_panels_tick_with_sessions(db, repository, None, &mut sessions)
}

/// Marks coordinator panels dirty so the next supervisor tick rebuilds instead of skipping.
pub fn mark_coordinator_panels_dirty() {
    PANEL_DIRTY_GEN.fetch_add(1, Ordering::AcqRel);
}

fn stale_rows() -> &'static Mutex<HashSet<SessionKey>> {
    static STALE: OnceLock<Mutex<HashSet<SessionKey>>> = OnceLock::new();
    STALE.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Drops one thread's cached panel row on the next rebuild (e.g. after a background OpenCode
/// mirror update changed its transcript-derived `turnWork`) and marks panels dirty.
pub fn invalidate_thread_row(key: &SessionKey) {
    if let Ok(mut stale) = stale_rows().lock() {
        stale.insert(key.clone());
    }
    mark_coordinator_panels_dirty();
}

/// Supervisor-tick entry point sharing the tick's coordinator list and [`TickSessionCache`].
pub fn refresh_coordinator_panels_tick_with_sessions(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinators: Option<&[CoordinatorKeyLifecycle]>,
    sessions: &mut TickSessionCache<'_>,
) -> Vec<SessionKey> {
    if let Some(db_path) = db.path().filter(|path| !path.is_empty()) {
        if super::records::coordinator_threads_active_writers() == 0 {
            let now_inst = std::time::Instant::now();
            let db_stamp = crate::presentation::DbFileStamp::read(db_path);
            let work_items_gen = super::work::work_items_write_generation();
            let live_gen = super::live::live_generation();
            let screen_waits_gen = super::state::thread_screen_waits_generation();
            let dirty_gen = PANEL_DIRTY_GEN.load(Ordering::Acquire);
            let threads_write_gen = coordinator_threads_write_generation();
            let sessions_write_gen = crate::domain::sessions_write_generation();
            let presentation_rev_gen =
                crate::presentation::presentation_revision_write_generation();
            let rollout_gen = super::v2_rollout::rollout_write_generation();
            if let Ok(log) = rebuild_log().lock() {
                if let Some(skip) = log.skip_state.as_ref() {
                    if now_inst < skip.next_expiry
                        && skip.db_path == db_path
                        && skip.work_items_gen == work_items_gen
                        && skip.live_gen == live_gen
                        && skip.screen_waits_gen == screen_waits_gen
                        && skip.dirty_gen == dirty_gen
                        && skip.threads_write_gen == threads_write_gen
                        && skip.sessions_write_gen == sessions_write_gen
                        && skip.presentation_rev_gen == presentation_rev_gen
                        && skip.rollout_gen == rollout_gen
                    {
                        if skip.db_stamp == db_stamp {
                            return Vec::new();
                        }
                        let rev = crate::presentation::read_presentation_revision(db).unwrap_or(-1);
                        if rev == skip.presentation_revision
                            && read_remote_thread_stamp(db) == skip.remote_thread_stamp
                        {
                            return Vec::new();
                        }
                    }
                }
            }
        }
    }
    refresh_coordinator_panels_inner(db, repository, false, coordinators, sessions)
}

/// CDXC:Coordinators 2026-12-08 WHY:
/// Two rebuilds at once (the supervisor's tick, a `coordinatorWork` or `coordinatorBoard` change,
/// a thread's report) each took the shared row caches with `mem::take`, so the second found them
/// empty and read and rebuilt every thread's row (672 threads, 484 work items on the profiled
/// computer) while the first's work was thrown away by whichever wrote back last. Rebuilds now run
/// one at a time; a caller that waited while another ran takes the changed panels of the rebuilds
/// that started after it asked (they read what it wrote), and rebuilds itself only when none did.
/// Coordinators whose inputs did not change are already kept as they are (`PANEL_REBUILD_EVERY`).
/// Rebuilds every coordinator's panel and returns the coordinators whose panel changed.
pub fn refresh_coordinator_panels(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Vec<SessionKey> {
    let mut sessions = TickSessionCache::new(db, repository);
    refresh_coordinator_panels_inner(db, repository, true, None, &mut sessions)
}

/// The database the panels were last built from; `None` until the first rebuild after a start.
fn panels_built_from() -> &'static Mutex<Option<String>> {
    static FROM: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    FROM.get_or_init(Mutex::default)
}

/// Builds the panels when nothing has yet since gxserver started, for a reader that would take a
/// missing panel for a coordinator with nothing open (inbox_list/read.rs). Returns the coordinators
/// whose panel is new, for the caller to publish: the supervisor's first tick then finds them
/// unchanged.
pub(crate) fn build_missing_coordinator_panels(
    db: &Connection,
    repository: &DomainRepository<'_>,
) -> Vec<SessionKey> {
    let built = panels_built_from()
        .lock()
        .is_ok_and(|from| from.is_some() && from.as_deref() == db.path());
    if built {
        return Vec::new();
    }
    // As the supervisor does before its first panels: the relayed account cards list these.
    if !crate::accounts::store::loaded() {
        let _ = crate::accounts::store::read(db);
    }
    let mut sessions = TickSessionCache::new(db, repository);
    refresh_coordinator_panels_inner(db, repository, false, None, &mut sessions)
}

fn refresh_coordinator_panels_inner(
    db: &Connection,
    repository: &DomainRepository<'_>,
    explicit_mutation: bool,
    coordinators: Option<&[CoordinatorKeyLifecycle]>,
    sessions: &mut TickSessionCache<'_>,
) -> Vec<SessionKey> {
    if explicit_mutation {
        PANEL_DIRTY_GEN.fetch_add(1, Ordering::AcqRel);
    }
    let asked = REBUILD_REQUESTS.fetch_add(1, Ordering::SeqCst) + 1;
    // A rebuild that panicked leaves the log as it was, so it stays usable.
    let mut log = rebuild_log()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let covering = log
        .finished
        .iter()
        .filter(|(started_after, _)| *started_after >= asked)
        .collect::<Vec<_>>();
    // The log reaches back to this call when its oldest rebuild started before it asked.
    let complete = log
        .finished
        .front()
        .is_some_and(|(started_after, _)| *started_after < asked);
    if complete && !covering.is_empty() {
        let mut changed = covering
            .into_iter()
            .flat_map(|(_, changed)| changed.iter().cloned())
            .collect::<Vec<_>>();
        changed.sort();
        changed.dedup();
        return changed;
    }
    let started_after = REBUILD_REQUESTS.load(Ordering::SeqCst);
    // Before the stamps below, which say that the tick's own reads are no older than this.
    let read_from = chrono::Utc::now().timestamp_millis();
    let pre_db_path = db
        .path()
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let pre_work_gen = super::work::work_items_write_generation();
    let pre_live_gen = super::live::live_generation();
    let pre_screen_waits_gen = super::state::thread_screen_waits_generation();
    let pre_dirty_gen = PANEL_DIRTY_GEN.load(Ordering::Acquire);
    let pre_threads_active = super::records::coordinator_threads_active_writers();
    let pre_threads_write_gen = coordinator_threads_write_generation();
    let pre_sessions_write_gen = crate::domain::sessions_write_generation();
    let pre_presentation_rev_gen = crate::presentation::presentation_revision_write_generation();
    let pre_rollout_gen = super::v2_rollout::rollout_write_generation();
    let pre_db_stamp = pre_db_path
        .as_deref()
        .map(crate::presentation::DbFileStamp::read);
    let pre_rev = crate::presentation::read_presentation_revision(db).unwrap_or(-1);
    let pre_remote_stamp = read_remote_thread_stamp(db);
    // Ensure shared tick observations match the panel baseline before rebuilding so a concurrent
    // write (e.g. background title sync between earlier tick steps and panel rebuild) is never
    // masked by an earlier memoized session under newer skip stamps.
    let baseline_matches = sessions.revalidate_for_stamps(
        pre_db_path.as_deref(),
        pre_db_stamp.as_ref(),
        pre_sessions_write_gen,
        pre_presentation_rev_gen,
    );
    let coordinators = if baseline_matches { coordinators } else { None };
    let (changed, next_expiry) =
        rebuild_coordinator_panels(db, repository, coordinators, sessions, read_from);
    log.skip_state = next_expiry.and_then(|expiry| {
        if !db.is_autocommit()
            || pre_threads_active != 0
            || super::records::coordinator_threads_active_writers() != 0
        {
            return None;
        }
        let db_path = pre_db_path?;
        let db_stamp = pre_db_stamp?;
        Some(PanelTickSkipState {
            db_path,
            db_stamp,
            presentation_revision: pre_rev,
            work_items_gen: pre_work_gen,
            live_gen: pre_live_gen,
            screen_waits_gen: pre_screen_waits_gen,
            dirty_gen: pre_dirty_gen,
            threads_write_gen: pre_threads_write_gen,
            sessions_write_gen: pre_sessions_write_gen,
            presentation_rev_gen: pre_presentation_rev_gen,
            rollout_gen: pre_rollout_gen,
            remote_thread_stamp: pre_remote_stamp,
            next_expiry: expiry,
        })
    });
    if log.finished.len() == REBUILD_LOG_LEN {
        log.finished.pop_front();
    }
    log.finished.push_back((started_after, changed.clone()));
    changed
}

fn rebuild_coordinator_panels(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinators: Option<&[CoordinatorKeyLifecycle]>,
    sessions: &mut TickSessionCache<'_>,
    read_from: i64,
) -> (Vec<SessionKey>, Option<std::time::Instant>) {
    // Thread brief's briefs become work items once (brief_import.rs).
    super::brief_import::import_briefs_once(db);
    let owned_coordinators;
    let coordinators = match coordinators {
        Some(slice) => slice,
        None => {
            let Ok(list) = list_coordinator_keys_with_lifecycle(db) else {
                return (Vec::new(), None);
            };
            owned_coordinators = list;
            &owned_coordinators
        }
    };
    // Coordinators and their threads keep no work items of their own (session_work.rs).
    let mut not_ordinary: std::collections::HashSet<SessionKey> = coordinators
        .iter()
        .map(|coordinator| coordinator.key.clone())
        .collect();
    // From memory, with only the changed ones read again (thread_reads.rs).
    let all_threads = super::read_all_threads(db).ok();
    let threads = all_threads
        .as_ref()
        .map(super::AllThreads::ordered_shared)
        .unwrap_or_default();
    let remote_threads = list_remote_threads(db).unwrap_or_default();
    let mut board_items = super::work::list_all_work_items(db);
    super::work::load_deliveries(db);
    let topics = super::session_work::read_topics(db);
    // The Live pages each coordinator's user is waiting for (coming_pages.rs).
    let mut coming_pages = super::coming_pages::list_open_coming_pages(db);
    let rollout_store = super::v2_rollout::read_store(db);
    let chief = crate::chief::read_record(db).map(|record| record.key());
    let generated_at = now_iso();
    let now = chrono::Utc::now();
    let mut previous_rows = rows()
        .lock()
        .map(|mut rows| std::mem::take(&mut *rows))
        .unwrap_or_default();
    if let Ok(mut stale) = stale_rows().lock() {
        for key in stale.drain() {
            previous_rows.remove(&key);
        }
    }
    let mut previous_fresh = fresh_rows()
        .lock()
        .map(|mut fresh| std::mem::take(&mut *fresh))
        .unwrap_or_default();
    let mut next_rows: HashMap<SessionKey, CachedRow> = HashMap::new();
    let mut next_fresh: HashMap<SessionKey, (u64, Value)> = HashMap::new();
    // Each coordinator's threads in `threads` order, grouped once instead of scanning every thread
    // for every coordinator.
    let mut threads_of: HashMap<SessionKey, Vec<&Arc<ThreadRecord>>> = HashMap::new();
    for thread in threads.iter().copied() {
        not_ordinary.insert(thread.key());
        threads_of
            .entry(thread.coordinator_key())
            .or_default()
            .push(thread);
    }
    let mut remote_of: HashMap<SessionKey, Vec<&RemoteThreadRecord>> = HashMap::new();
    for thread in &remote_threads {
        remote_of
            .entry(thread.coordinator_key())
            .or_default()
            .push(thread);
    }
    let mut built: Vec<(
        SessionKey,
        Option<Arc<Value>>,
        Vec<(SessionKey, u64)>,
        Vec<Value>,
        chrono::DateTime<chrono::Utc>,
    )> = Vec::new();
    let subworkers = open_subworker_rows(
        db,
        repository.server_id.as_str(),
        sessions,
        &generated_at,
        now,
    );
    let mut turn_starts = super::turns::read_turn_starts(db);
    for coordinator in coordinators {
        if coordinator.lifecycle_state.is_none() {
            continue;
        }
        let key = coordinator.key.clone();
        // Stopped coordinators never start a new turn and are ineligible for v2 upgrade prompts
        // (`effective_lifecycle_state == "stopped"`), so skip reading their `sessions` row.
        let coord_session = if coordinator.lifecycle_state.as_deref() == Some("stopped") {
            None
        } else {
            match sessions.get_with_hash(&key) {
                SessionLookup::Present { session, .. } => session,
                SessionLookup::Absent => continue,
                SessionLookup::Error => None,
            }
        };
        // The coordinator's own turns, for which of its items it is on (turns.rs).
        if let Some(started) = coord_session.as_deref().and_then(|session| {
            crate::presentation::session_effective_working_started_at(session, &generated_at)
        }) {
            super::turns::note_turn_start(db, &mut turn_starts, &key, &started);
        }
        let idle_floor = super::turns::idle_floor(&turn_starts, &key, now);
        let mut row_ids: Vec<(SessionKey, u64)> = Vec::new();
        for thread in threads_of.get(&key).into_iter().flatten().copied() {
            let thread_key = thread.key();
            let live = thread_live(&thread.project_id, &thread.session_id);
            let cached = previous_rows.remove(&thread_key).filter(|cached| {
                cached.thread == *thread
                    && cached.live == live
                    && cached.recent_until.is_none_or(|until| now < until)
            });
            let cached = match cached {
                Some(cached)
                    if thread.is_resolved() && std::time::Instant::now() < cached.recheck_at =>
                {
                    row_ids.push((thread_key.clone(), cached.generation));
                    next_rows.insert(thread_key, cached);
                    continue;
                }
                other => other,
            };
            // A read error leaves the row uncached and builds it from `None`, as before.
            let (fingerprint, session) = match sessions.get_with_hash(&thread_key) {
                SessionLookup::Present { hash, session } => (Some(Some(hash)), session),
                SessionLookup::Absent => (Some(None), None),
                SessionLookup::Error => (None, None),
            };
            let previous = match (fingerprint, cached) {
                (Some(fingerprint), Some(cached)) if cached.session == fingerprint => {
                    row_ids.push((thread_key.clone(), cached.generation));
                    let recheck_at = resolved_recheck_at(&thread_key);
                    next_rows.insert(
                        thread_key,
                        CachedRow {
                            recheck_at,
                            ..cached
                        },
                    );
                    continue;
                }
                (_, cached) => cached.map(|cached| (cached.generation, cached.row)),
            };
            let previous = previous.or_else(|| previous_fresh.remove(&thread_key));
            let row = build_row(
                repository.server_id.as_str(),
                thread,
                session.as_deref(),
                live.as_ref(),
                &generated_at,
                now,
            );
            let generation = row_generation(
                previous
                    .as_ref()
                    .map(|(generation, row)| (*generation, row)),
                &row,
            );
            row_ids.push((thread_key.clone(), generation));
            match fingerprint {
                Some(fingerprint) if row_is_stable(thread, session.as_deref()) => {
                    next_rows.insert(
                        thread_key.clone(),
                        CachedRow {
                            thread: Arc::clone(thread),
                            session: fingerprint,
                            recent_until: recent_until(&row),
                            live: live.clone(),
                            recheck_at: resolved_recheck_at(&thread_key),
                            row,
                            generation,
                        },
                    );
                }
                _ => {
                    next_fresh.insert(thread_key, (generation, row));
                }
            }
        }
        let remote_rows = remote_of
            .get(&key)
            .into_iter()
            .flatten()
            .map(|thread| build_remote_row(thread, now))
            .collect::<Vec<_>>();
        built.push((key, coord_session, row_ids, remote_rows, idle_floor));
    }
    let Ok(mut panels) = panels().lock() else {
        return (Vec::new(), None);
    };
    // The sidebar's tag catalog, for the board's tag chips and its Tags menu.
    let custom_tags =
        crate::custom_session_tags::read_custom_session_tags(db).unwrap_or(Value::Null);
    let mut inputs = panel_inputs()
        .lock()
        .map(|mut inputs| std::mem::take(&mut *inputs))
        .unwrap_or_default();
    let mut next_inputs: HashMap<SessionKey, PanelInputs> = HashMap::new();
    let mut next: HashMap<SessionKey, CachedPanel> = HashMap::new();
    // Panels built from the same inputs as last time: kept, and unchanged by definition.
    let mut kept: Vec<SessionKey> = Vec::new();
    for (key, coord_session, row_ids, remote_rows, idle_floor) in built {
        let items = board_items.remove(&key).unwrap_or_default();
        let topic = super::session_work::topic_in(&topics, &key);
        let step_lines_at = super::step_lines::written_at(db, &key);
        let open_coming = super::coming_pages::prune_finished_coming_pages(
            db,
            &key,
            coming_pages.remove(&key).unwrap_or_default(),
            &items,
        );
        let local_threads = threads_of.get(&key).map(Vec::as_slice).unwrap_or_default();
        let remote_slice = remote_of.get(&key).map(Vec::as_slice).unwrap_or_default();
        let coming = coming_pages_of(open_coming, local_threads, remote_slice, now);
        let v2_upgrade = super::v2_rollout::v2_upgrade_panel_value_cached(
            &rollout_store,
            chief.as_ref(),
            &key,
            coord_session.as_deref(),
            local_threads,
            remote_slice,
            sessions,
            &generated_at,
        );
        let subworker_rows = subworker_rows_of(&subworkers, &key);
        let dismissed = super::dismissed_cards::stored(coord_session.as_deref());
        if let Some(last) = inputs.remove(&key).filter(|last| {
            panels.contains_key(&key)
                && !last.cards_moved
                && last.topic == topic
                && last.step_lines_at == step_lines_at
                && last.coming == coming
                && last.v2_upgrade == v2_upgrade
                && last.built_at.elapsed() < PANEL_REBUILD_EVERY
                && last.next_snooze_expiry.is_none_or(|expiry| now < expiry)
                && last.custom_tags == custom_tags
                && last.items == items
                && last.idle_floor == idle_floor
                && last.row_ids == row_ids
                && last.remote_rows == remote_rows
                && last.subworker_rows == subworker_rows
                && last.dismissed == dismissed
        }) {
            next_inputs.insert(key.clone(), last);
            kept.push(key);
            continue;
        }
        let mut panel_rows = row_ids
            .iter()
            .filter_map(|(thread_key, _)| {
                next_rows
                    .get(thread_key)
                    .map(|cached| cached.row.clone())
                    .or_else(|| next_fresh.get(thread_key).map(|(_, row)| row.clone()))
            })
            .collect::<Vec<_>>();
        panel_rows.extend(remote_rows.iter().cloned());
        panel_rows.extend(subworker_rows.1.iter().cloned());
        // A thread's subworker is in that thread's own Workers list; only its card shows here.
        let listed = panel_rows.len();
        panel_rows.extend(subworker_rows.0.iter().cloned());
        let mut approvals = super::relay::track_approvals(&mut panel_rows, read_from);
        let cards_moved = super::relay::any_shown_since(&panel_rows, read_from);
        if let Some(left) = super::dismissed_cards::mark(&dismissed, &mut approvals, &panel_rows) {
            super::dismissed_cards::save_pruned(db, &key, &dismissed, &left);
        }
        super::dismissed_cards::note_quiet(&key, &approvals);
        let listed_rows = panel_rows[..listed].to_vec();
        // Its board and Inbox hold a subworker only while that one needs the user (a secret, a
        // sign-in, an approval with no card).
        panel_rows
            .retain(|row| row["isSubworker"] != true || super::work::thread_wait_needs_user(row));
        let mut board =
            super::board::board_value(&panel_rows, &items, Some(super::board::SUMMARY_ROWS), now);
        super::board::add_tag_looks(&mut board, &custom_tags);
        let mut work = super::work::work_value(
            &panel_rows,
            &items,
            false,
            now,
            Some(idle_floor),
            Some(&key),
        );
        super::work::add_work_tag_looks(&mut work, &custom_tags);
        // The line at the top of its Work panel (session_work.rs).
        work["topic"] = topic.clone();
        if step_lines_at.is_some() {
            work["stepLines"] = super::step_lines::lines_value(db, &key);
        }
        // Coordinators v2: Being built holds pending Live pages PLUS every active in-progress
        // work item (and any running unattached thread) so the user sees all live work in one
        // Inbox drawer without opening the chat. Additive keys keep 11.2.1+ clients working.
        let mut being_built_entries = if coming.0.is_empty() {
            Vec::new()
        } else {
            super::coming_pages::coming_pages_value(&coming.0, &panel_rows, &coming.1, now, true)
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        let mut covered_threads: std::collections::HashSet<(String, String)> = coming
            .0
            .iter()
            .filter(|p| {
                !p.by_coordinator()
                    && p.builder_server_id.is_none()
                    && !super::coming_pages::is_stale_coordinator_page(p, now)
            })
            .map(|p| p.builder.clone())
            .collect();
        for item in work["items"].as_array().into_iter().flatten() {
            if item["status"].as_str() != Some("moving") {
                continue;
            }
            let item_ref = item["ref"].as_str().unwrap_or_default();
            // The row opens the thread doing the work: the latest one working (threads are listed
            // in the order they joined), else the latest one still waiting, else the first.
            //
            // CDXC:Coordinators 2026-12-14 DECISION: User: clicking an In progress row jumps to the worker thread implementing it, the most recent working one when there are several; with no thread the row keeps opening the message.
            let threads = item["threads"].as_array();
            let first_thread = threads.and_then(|arr| {
                arr.iter()
                    .rev()
                    .find(|t| t["state"] == "working")
                    .or_else(|| {
                        arr.iter()
                            .rev()
                            .find(|t| t["state"] == "waiting" && t["waitKind"] != "agentExited")
                    })
                    .or_else(|| arr.first())
            });
            let mut builder = json!({ "kind": "coordinator" });
            let mut already_listed = false;
            if let Some(th) = first_thread {
                let pid = th["projectId"].as_str().unwrap_or_default();
                let sid = th["sessionId"].as_str().unwrap_or_default();
                if !pid.is_empty() && !sid.is_empty() {
                    if !covered_threads.insert((pid.to_string(), sid.to_string())) {
                        already_listed = true;
                    }
                    builder = json!({
                        "kind": "thread",
                        "projectId": pid,
                        "sessionId": sid,
                    });
                    if let Some(row) = panel_rows
                        .iter()
                        .find(|r| r["projectId"] == pid && r["sessionId"] == sid)
                    {
                        for field in ["title", "agent", "globalRef", "serverId", "computer"] {
                            if let Some(val) = row.get(field).filter(|v| !v.is_null()) {
                                builder[field] = val.clone();
                            }
                        }
                    }
                }
            }
            if already_listed {
                continue;
            }
            let now_line = item["now"].as_str().unwrap_or_default().trim();
            being_built_entries.push(json!({
                "id": format!("work:{item_ref}"),
                "kind": "work",
                "itemRef": item_ref,
                "title": item["title"].as_str().unwrap_or("In progress"),
                "ask": now_line,
                "now": now_line,
                "askedAt": item["createdAt"].as_str().unwrap_or_default(),
                "state": "building",
                "why": "",
                "builder": builder,
            }));
        }
        for row in &panel_rows {
            if row["state"].as_str() != Some("working") {
                continue;
            }
            let pid = row["projectId"].as_str().unwrap_or_default();
            let sid = row["sessionId"].as_str().unwrap_or_default();
            if pid.is_empty()
                || sid.is_empty()
                || !covered_threads.insert((pid.to_string(), sid.to_string()))
            {
                continue;
            }
            let mut builder = json!({
                "kind": "thread",
                "projectId": pid,
                "sessionId": sid,
            });
            for field in ["title", "agent", "globalRef", "serverId", "computer"] {
                if let Some(val) = row.get(field).filter(|v| !v.is_null()) {
                    builder[field] = val.clone();
                }
            }
            // A working row's `detail` is what its turn is doing now (`build_row`).
            let activity = row["detail"].as_str().unwrap_or_default().trim();
            being_built_entries.push(json!({
                "id": format!("thread:{pid}:{sid}"),
                "kind": "work",
                "title": row["title"].as_str().unwrap_or("Working thread"),
                "ask": activity,
                "now": activity,
                "askedAt": row["createdAt"].as_str().unwrap_or_default(),
                "state": "building",
                "why": "",
                "builder": builder,
            }));
        }
        // A row whose worker has a Claude cloud subworker open carries the cloud mark.
        for entry in &mut being_built_entries {
            let builder = &mut entry["builder"];
            let on_cloud = builder["kind"] == "thread"
                && subworkers.iter().any(|subworker| {
                    builder["projectId"] == subworker.opener.0.as_str()
                        && builder["sessionId"] == subworker.opener.1.as_str()
                        && subworker.row["agent"] == crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID
                        && matches!(subworker.row["state"].as_str(), Some("working" | "waiting"))
                });
            if on_cloud {
                builder["claudeCloud"] = json!(true);
            }
        }
        if !being_built_entries.is_empty() {
            super::coming_pages::decorate_being_built(
                &mut being_built_entries,
                &panel_rows,
                work["items"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
            );
            work["beingBuilt"] = Value::Array(being_built_entries);
        }
        let panel = cached_panel(
            listed_rows,
            board,
            work,
            approvals,
            false,
            v2_upgrade.clone(),
            panels.get(&key),
        );
        next.insert(key.clone(), panel);
        let next_snooze_expiry = next_snooze_expiry(&items, now);
        next_inputs.insert(
            key,
            PanelInputs {
                row_ids,
                remote_rows,
                subworker_rows,
                items,
                custom_tags: custom_tags.clone(),
                topic,
                step_lines_at,
                idle_floor,
                next_snooze_expiry,
                built_at: std::time::Instant::now(),
                coming,
                v2_upgrade,
                dismissed,
                cards_moved,
            },
        );
    }
    // Lead sessions (lead_links, migration 0084, plus remote lead workers in leadRemoteLinks.v1):
    // build a Workers list (`lead: true`) and relayed approval cards for each ordinary session
    // that leads linked workers, without taking on coordinator-only Inbox/board chrome.
    let lead_links = crate::agents::lead_links::list_lead_links(db).unwrap_or_default();
    let remote_lead_links = crate::agents::lead_links::list_remote_lead_links(db);
    let mut links_by_lead: HashMap<SessionKey, Vec<&crate::agents::lead_links::LeadLink>> =
        HashMap::new();
    let mut remote_by_lead: HashMap<SessionKey, Vec<&crate::agents::lead_links::RemoteLeadLink>> =
        HashMap::new();
    let mut lead_keys: HashSet<SessionKey> = HashSet::new();
    for link in &lead_links {
        let lead_key = link.lead_key();
        if next.contains_key(&lead_key) || kept.contains(&lead_key) {
            continue;
        }
        lead_keys.insert(lead_key.clone());
        links_by_lead.entry(lead_key).or_default().push(link);
    }
    for link in &remote_lead_links {
        let lead_key = link.lead_key();
        if next.contains_key(&lead_key) || kept.contains(&lead_key) {
            continue;
        }
        lead_keys.insert(lead_key.clone());
        remote_by_lead.entry(lead_key).or_default().push(link);
    }
    for subworker in &subworkers {
        if !next.contains_key(&subworker.opener) && !kept.contains(&subworker.opener) {
            lead_keys.insert(subworker.opener.clone());
        }
    }
    for lead_key in lead_keys {
        if !sessions.exists(&lead_key) {
            continue;
        }
        let local_links = links_by_lead.remove(&lead_key).unwrap_or_default();
        let remote_links = remote_by_lead.remove(&lead_key).unwrap_or_default();
        let mut lead_rows = Vec::with_capacity(local_links.len() + remote_links.len());
        for link in local_links {
            let link_key = link.key();
            let session = sessions.get(&link_key);
            lead_rows.push(build_lead_row(
                repository.server_id.as_str(),
                link,
                session.as_deref(),
                &generated_at,
                now,
            ));
        }
        for link in remote_links {
            let computer = crate::connected_computers::find(&link.server_id)
                .map(|c| c.name)
                .unwrap_or_default();
            let title = if link.title.trim().is_empty() {
                link.session_id.clone()
            } else {
                link.title.clone()
            };
            let active_at = link
                .reported_at
                .as_deref()
                .or(link.owed_since.as_deref())
                .unwrap_or(link.created_at.as_str());
            let mut row = json!({
                "serverId": link.server_id,
                "computer": computer,
                "remote": true,
                "projectId": link.project_id,
                "sessionId": link.session_id,
                "title": title,
                "state": link.state(),
                "detail": "",
                "activeAt": active_at,
                "globalRef": crate::ids::create_global_session_ref(&link.server_id, &link.project_id, &link.session_id),
            });
            if is_recent(active_at, now) {
                row["recent"] = json!(true);
            }
            lead_rows.push(row);
        }
        lead_rows.extend(subworker_rows_of(&subworkers, &lead_key).1);
        let mut lead_approvals = super::relay::track_approvals(&mut lead_rows, read_from);
        let dismissed = super::dismissed_cards::stored(sessions.get(&lead_key).as_deref());
        if let Some(left) =
            super::dismissed_cards::mark(&dismissed, &mut lead_approvals, &lead_rows)
        {
            super::dismissed_cards::save_pruned(db, &lead_key, &dismissed, &left);
        }
        super::dismissed_cards::note_quiet(&lead_key, &lead_approvals);
        let panel = cached_panel(
            lead_rows,
            Value::Null,
            Value::Null,
            lead_approvals,
            true,
            Value::Null,
            panels.get(&lead_key),
        );
        next.insert(lead_key, panel);
    }
    // When a lead unlinks its last session, publish one empty panel (`total: 0, lead: true`) so
    // any open chat drops its Workers pill immediately; on the next tick that cleared entry is
    // dropped.
    for (key, previous) in panels.iter() {
        if !next.contains_key(key)
            && !kept.contains(key)
            && previous.summary.get("lead") == Some(&Value::Bool(true))
            && previous
                .summary
                .get("total")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                > 0
        {
            next.insert(
                key.clone(),
                cached_panel(
                    Vec::new(),
                    Value::Null,
                    Value::Null,
                    json!([]),
                    true,
                    Value::Null,
                    Some(previous),
                ),
            );
        }
    }
    // Determine whether an idle supervisor tick may safely skip rebuilding until `next_expiry`:
    // skip only when no thread is actively working and no lead links require live polling, capped
    // at `PANEL_TICK_SKIP_MAX` and bounded by the earliest `recent` or snooze expiry.
    let now_inst = std::time::Instant::now();
    let has_working = next_fresh
        .values()
        .any(|(_, row)| row["state"] == "working")
        || crate::secret_requests::has_any_pending()
        || !lead_links.is_empty()
        || !remote_lead_links.is_empty()
        || subworkers
            .iter()
            .any(|subworker| subworker.row["state"] != "closed")
        || remote_threads
            .iter()
            .any(|thread| thread.resolved_at.is_none());
    let next_expiry = if has_working {
        None
    } else {
        let mut earliest = now_inst + PANEL_TICK_SKIP_MAX;
        let clamp_utc = |earliest: &mut std::time::Instant, at: chrono::DateTime<chrono::Utc>| {
            let delta_ms = (at - now).num_milliseconds();
            if delta_ms <= 0 {
                *earliest = now_inst;
            } else {
                let target = now_inst + std::time::Duration::from_millis(delta_ms as u64);
                if target < *earliest {
                    *earliest = target;
                }
            }
        };
        for cached in next_rows.values() {
            if let Some(until) = cached.recent_until {
                clamp_utc(&mut earliest, until);
            }
        }
        for (_, row) in next_fresh.values() {
            if let Some(until) = recent_until(row) {
                clamp_utc(&mut earliest, until);
            }
        }
        for input in next_inputs.values() {
            for row in &input.remote_rows {
                if let Some(until) = recent_until(row) {
                    clamp_utc(&mut earliest, until);
                }
            }
            if let Some(expiry) = input.next_snooze_expiry {
                clamp_utc(&mut earliest, expiry);
            }
            for page in &input.coming.0 {
                if let Some(stale_at) = super::coming_pages::coordinator_page_stale_at(page) {
                    if stale_at > now {
                        clamp_utc(&mut earliest, stale_at);
                    }
                }
            }
        }
        Some(earliest)
    };
    if let Ok(mut rows) = rows().lock() {
        *rows = next_rows;
    }
    if let Ok(mut fresh) = fresh_rows().lock() {
        *fresh = next_fresh;
    }
    let mut changed = next
        .iter()
        .filter(|(key, panel)| {
            panels.get(*key).map(|cached| &cached.summary) != Some(&panel.summary)
        })
        .map(|(key, _)| key.clone())
        .collect::<Vec<_>>();
    // A coordinator that went away keeps its last panel on any open chat; nothing to republish.
    changed.sort();
    for key in kept {
        if let Some(panel) = panels.remove(&key) {
            next.insert(key, panel);
        }
    }
    *panels = next;
    if let Ok(mut from) = panels_built_from().lock() {
        *from = db.path().map(str::to_string);
    }
    if let Ok(mut inputs) = panel_inputs().lock() {
        *inputs = next_inputs;
    }
    drop(panels);
    // The items left are ordinary sessions' own (session_work.rs).
    changed.extend(super::session_work::refresh_session_work(
        db,
        board_items,
        &topics,
        not_ordinary,
    ));
    (changed, next_expiry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote_thread(last_state: Option<&str>) -> RemoteThreadRecord {
        RemoteThreadRecord {
            server_id: "S4k".to_string(),
            project_id: "P7".to_string(),
            session_id: "G2".to_string(),
            coordinator_project_id: "P1".to_string(),
            coordinator_session_id: "G1".to_string(),
            task: "Find the CPU churn".to_string(),
            title: "Windows CPU churn".to_string(),
            resolved_at: None,
            observed_working: true,
            reported_at: None,
            reported_prompt_key: None,
            last_report: None,
            last_state: last_state.map(str::to_string),
            reported_message_id: None,
            checked_activity_ms: None,
            updated_at: "2026-11-04T17:00:00.000Z".to_string(),
        }
    }

    /// A working thread's line names its work, not the repo its brief opens with.
    #[test]
    fn a_working_line_skips_the_repo_sentence() {
        assert_eq!(
            task_without_repo_line("Repo: /x (main). Page kit and drafts: fix it"),
            "Page kit and drafts: fix it"
        );
        assert_eq!(
            task_without_repo_line("Repo: /x (main).\nFix the pill"),
            "Fix the pill"
        );
        assert_eq!(task_without_repo_line("Repo: /x"), "Repo: /x");
        assert_eq!(task_without_repo_line("Fix the pill"), "Fix the pill");
        assert_eq!(
            task_line("# A page lost its text\n\nRepo: /x (main). More"),
            "A page lost its text"
        );
        assert_eq!(task_line("Repo: /x (main). Fix the pill"), "Fix the pill");
    }

    /// A coordinator's thread on another computer is a Workers row that names that computer's
    /// server, so the click opens it there, and is in flight while it works.
    #[test]
    fn a_thread_on_another_computer_is_a_workers_row() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-04T17:30:00.000Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let row = build_remote_row(&remote_thread(Some("working")), now);
        assert_eq!(row["serverId"], "S4k");
        assert_eq!(row["projectId"], "P7");
        assert_eq!(row["sessionId"], "G2");
        assert_eq!(row["title"], "Windows CPU churn");
        assert_eq!(row["state"], "working");
        assert_eq!(row["detail"], "Find the CPU churn");
        assert_eq!(row["recent"], true);
        assert_eq!(panel_rank(&row), 0);
        let panel = cached_panel(
            vec![row],
            Value::Null,
            Value::Null,
            json!([]),
            false,
            Value::Null,
            None,
        );
        assert_eq!(panel.summary["total"], 1);
        assert_eq!(panel.summary["threads"][0]["serverId"], "S4k");

        // Its computer is not connected: asleep, and the row says why.
        let away = build_remote_row(&remote_thread(Some("unreachable")), now);
        assert_eq!(away["state"], "sleeping");
        assert_eq!(away["detail"], "Its computer isn't connected");
        assert_eq!(away["lifecycleState"], "sleeping");
    }

    /// The header's "N today" counts the threads active since this computer's midnight.
    #[test]
    fn today_counts_the_threads_active_since_midnight() {
        use chrono::TimeZone as _;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 11, 14, 15, 0, 0)
            .earliest()
            .unwrap();
        let at = |hour: u32, day: u32| {
            let at = chrono::Local
                .with_ymd_and_hms(2026, 11, day, hour, 30, 0)
                .earliest()
                .unwrap();
            json!({"activeAt": at.with_timezone(&chrono::Utc).to_rfc3339()})
        };
        let threads = vec![
            at(14, 14),
            at(0, 14),
            at(23, 13),
            json!({"activeAt": "never"}),
        ];
        assert_eq!(active_today(&threads, now), 2);
    }

    /// A finished remote thread's line is its report's headline; no row carries the report's
    /// longer preview since the Workers popover stopped quoting it (turn_work.rs).
    #[test]
    fn a_finished_thread_previews_its_report() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-04T17:30:00.000Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let mut thread = remote_thread(Some("finished"));
        thread.last_report =
            Some("✅ **Done:**\n- Fixed the [pill](https://x.y/1).\n- Added a test.".to_string());
        let row = build_remote_row(&thread, now);
        assert_eq!(row["detail"], "Fixed the [pill](https://x.y/1).");
        assert!(row.get("preview").is_none());
        let working = build_remote_row(&remote_thread(Some("working")), now);
        assert!(working.get("preview").is_none());
    }

    /// Its item stays under In progress, and nobody is woken to give it an owner.
    #[test]
    fn a_worker_resting_for_the_cloud_is_still_on_its_task() {
        let now = chrono::Utc::now();
        let thread = ThreadRecord {
            project_id: "P1".into(),
            session_id: "G1".into(),
            coordinator_project_id: "P1".into(),
            coordinator_session_id: "G0".into(),
            task: "Translate the docs".into(),
            resolved_at: None,
            last_resolved_at: None,
            observed_working: false,
            reported_at: Some(now.to_rfc3339()),
            reported_prompt_key: None,
            last_report: None,
            last_note: None,
            last_note_at: None,
            pending_message: None,
            pending_message_at: None,
            pending_message_send_id: None,
            closed_with_coordinator_at: None,
            created_at: now.to_rfc3339(),
            updated_at: now.to_rfc3339(),
        };
        let session = json!({
            "projectId": "P1", "sessionId": "G1", "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": { "agentActivity": {
                "activity": "idle", "hasSeenWorking": true, "lastChangedAt": now.to_rfc3339(),
            } },
        });
        let wait = |on_cloud: bool| {
            let live = ThreadLive {
                on_cloud,
                ..Default::default()
            };
            let at = now.to_rfc3339();
            let row = build_row("S1", &thread, Some(&session), Some(&live), &at, now);
            assert_eq!(row["state"], "finished");
            row["taskWait"].clone()
        };
        assert!(wait(false).is_null());
        assert_eq!(wait(true), "Waiting for its Claude cloud subworkers");
    }

    /// Otherwise a question the worker is already answering also pings the user, and a sign-in only
    /// the user can do must still reach them.
    #[test]
    fn a_cloud_subworkers_question_is_no_ping() {
        let now = chrono::Utc::now();
        let link = crate::agents::lead_links::LeadLink {
            project_id: "P1".into(),
            session_id: "G2".into(),
            lead_project_id: "P1".into(),
            lead_session_id: "G1".into(),
            owed_since: None,
            observed_working: false,
            reported_at: None,
            reported_prompt_key: None,
            reported_quiet_since: None,
            created_at: now.to_rfc3339(),
            reported_owed_since: None,
            reported_reply_at: None,
            report_marker: None,
        };
        let waiting_row = |agent: &str| {
            let session = json!({
                "projectId": "P1",
                "sessionId": "G2",
                "agentId": agent,
                "lifecycleState": "running",
                "runtimeSettings": { "agentActivity": {
                    "activity": "attention", "hasSeenWorking": true, "isAcknowledged": false,
                    "lastChangedAt": now.to_rfc3339(),
                } },
            });
            let mut row = build_lead_row("S1", &link, Some(&session), &now.to_rfc3339(), now);
            assert_eq!(row["state"], "waiting");
            leave_cloud_question_to_worker(&mut row);
            row
        };
        let cloud = crate::claude_cloud::CLAUDE_CLOUD_AGENT_ID;
        assert!(!super::super::work::thread_wait_needs_user(&waiting_row(
            cloud
        )));
        assert!(super::super::work::thread_wait_needs_user(&waiting_row(
            "claude"
        )));
        let mut sign_in = json!({
            "agent": cloud, "state": "waiting", "waitKind": "signIn", "waitNeedsUser": true
        });
        leave_cloud_question_to_worker(&mut sign_in);
        assert!(super::super::work::thread_wait_needs_user(&sign_in));
    }

    /// A worker that told it waits is still on its task: its item stays under In progress
    /// (`work::derive` reads `taskWait`) until the wait is over.
    #[test]
    fn a_worker_that_told_it_waits_is_still_on_its_task() {
        let now = chrono::Utc::now();
        let at = now.to_rfc3339();
        let thread = ThreadRecord {
            project_id: "P1".into(),
            session_id: "G1".into(),
            coordinator_project_id: "P1".into(),
            coordinator_session_id: "G0".into(),
            task: "Make the path page".into(),
            resolved_at: None,
            last_resolved_at: None,
            observed_working: false,
            reported_at: Some(at.clone()),
            reported_prompt_key: None,
            last_report: None,
            last_note: None,
            last_note_at: None,
            pending_message: None,
            pending_message_at: None,
            pending_message_send_id: None,
            closed_with_coordinator_at: None,
            created_at: at.clone(),
            updated_at: at.clone(),
        };
        let row = |activity: &str, waits_for: Option<&str>| {
            let session = json!({
                "projectId": "P1", "sessionId": "G1", "agentId": "claude",
                "lifecycleState": "running",
                "runtimeSettings": { "agentActivity": {
                    "activity": activity, "hasSeenWorking": true, "lastChangedAt": at,
                } },
            });
            let live = ThreadLive {
                waits_for: waits_for.map(str::to_string),
                ..Default::default()
            };
            build_row("S1", &thread, Some(&session), Some(&live), &at, now)
        };
        let waits = row("idle", Some("the stones"));
        assert_eq!(waits["taskWait"], "Waiting for the stones");
        assert_eq!(waits["detail"], waits["taskWait"]);
        assert!(row("idle", None)["taskWait"].is_null(), "its wait is over");
        assert!(row("working", Some("the stones"))["taskWait"].is_null());
    }
}
