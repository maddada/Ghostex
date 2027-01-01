//! A GBot's desk: what it is doing now, its next run, its routines, its open work, what it did
//! lately, a peek at its memory and its newest files, in one answer. `/api/gbots` op `desk`
//! (`ghostex gbots desk <bot>`), and `coordinatorThreads.gbotDesk` on each of its chats, which the
//! chat draws as a strip above the transcript that opens into the whole desk
//! (packages/gx-chat-core/src/extras/gbot_desk.rs words it).
//!
//! CDXC:GBots 2026-12-11 DECISION:
//! User (Live page "GBots vs coordinator threads", picked "GBot Desk view"): opening a GBot dropped them into a plain chat, which is why a GBot felt like a thread. Every chat of a GBot shows its desk above the transcript: live status (working, next run), its role, its routines, its open work, recent results, its newest files and a quick memory peek, so a GBot reads as a teammate with a desk rather than a coordinator thread. gxserver builds it so the desktop, the web build, the phone and the CLI all show the same desk.
//! SEE-ALSO: server/src/coordinators/panel.rs (`insert_coordinator_threads` adds it to the bot's chats), packages/gx-chat-core/src/extras/gbot_desk.rs (the words), apps/desktop/src/app/native_chat/gbot_desk.rs and apps/mobile/app/src/chat/native/cards/GbotDesk.tsx (the drawing).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local, NaiveDate};
use rusqlite::Connection;
use serde_json::{json, Value};

use super::record::{bot_for_project, color_hex, Bot};
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;
use crate::server::AppState;

/// How many rows each part of the desk shows.
const ROUTINES_MAX: usize = 6;
const OPEN_WORK_MAX: usize = 6;
const RECENT_MAX: usize = 5;
const MEMORY_PEEK_MAX: usize = 4;
const FILES_MAX: usize = 5;
/// One row's words at most.
const LINE_MAX_CHARS: usize = 160;
/// How long a desk built for a chat frame is reused.
const FRESH_FOR: Duration = Duration::from_secs(5);
/// How long a cached non-bot project lookup (`None`) is reused before checking again in the background.
const NON_BOT_FRESH_FOR: Duration = Duration::from_secs(60);

fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LINE_MAX_CHARS {
        return line;
    }
    let cut: String = line.chars().take(LINE_MAX_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// A past moment in the desk's words: "2:05 PM" today, "yesterday 2:05 PM", "Mon 2:05 PM" this week,
/// "3 Dec" before.
fn when(at: DateTime<Local>) -> String {
    let today = Local::now().date_naive();
    let day = at.date_naive();
    let days = (today - day).num_days();
    match days {
        0 => crate::clock_text::moment(&at, "{time}"),
        1 => crate::clock_text::moment(&at, "yesterday {time}"),
        2..=6 => crate::clock_text::moment(&at, "%a {time}"),
        _ => at.format("%-d %b").to_string(),
    }
}

fn when_iso(at: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| when(at.with_timezone(&Local)))
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// What its open chats are doing: `(open, working, waiting on the user)`, and the title of the
/// newest working one.
fn chat_activity(
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Result<(usize, usize, usize, Option<String>), DomainStateError> {
    let chats = super::session::bot_chats(repository, bot)?;
    let now = crate::coordinators::now_iso();
    let mut working = 0;
    let mut waiting = 0;
    let mut working_title = None;
    for chat in &chats {
        match crate::presentation::session_attributes::presentation_activity(chat, &now).as_str() {
            "working" => {
                working += 1;
                if working_title.is_none() {
                    working_title = Some(short(text(chat, "title")));
                }
            }
            "attention" => waiting += 1,
            _ => {}
        }
    }
    Ok((chats.len(), working, waiting, working_title))
}

/// Its routines, the running ones first by next run, then the paused ones.
fn routines(db: &Connection, bot_id: &str) -> (Vec<Value>, Option<Value>) {
    let mut all = crate::automations::bot_routines(db, bot_id).unwrap_or_default();
    all.sort_by(|left, right| {
        let key = |routine: &Value| {
            (
                routine["enabled"].as_bool() != Some(true),
                text(routine, "nextRunAt").to_string(),
            )
        };
        key(left).cmp(&key(right))
    });
    let next = all
        .iter()
        .find(|routine| {
            routine["enabled"].as_bool() == Some(true) && !text(routine, "nextRunAt").is_empty()
        })
        .map(|routine| {
            json!({
                "routineId": routine["id"],
                "name": routine["name"],
                "at": routine["nextRunAt"],
                "label": routine["nextLabel"],
            })
        });
    let rows = all
        .iter()
        .take(ROUTINES_MAX)
        .map(|routine| {
            let last = routine.get("lastRun").filter(|run| run.is_object());
            json!({
                "routineId": routine["id"],
                "name": routine["name"],
                "schedule": routine["scheduleSentence"],
                "paused": routine["enabled"].as_bool() != Some(true),
                "nextLabel": routine["nextLabel"],
                "lastStatus": last.map(|run| run["status"].clone()),
                "lastWhen": last.and_then(|run| when_iso(text(run, "at"))),
                "lastSummary": last
                    .map(|run| short(text(run, "summary")))
                    .filter(|summary| !summary.is_empty()),
            })
        })
        .collect();
    (rows, next)
}

/// Work handed to it that has no report yet, then its live problems.
fn open_work(db: &Connection, bot_id: &str) -> (Vec<Value>, usize) {
    let mut rows = Vec::new();
    let assignments = super::assignments::list_assignments(db, None, 400).unwrap_or_default();
    for assignment in assignments
        .iter()
        .filter(|assignment| assignment.bot_id == bot_id && assignment.is_open())
    {
        rows.push(json!({
            "kind": if assignment.is_consult() { "question" } else { "work" },
            "id": assignment.assignment_id,
            "text": short(&assignment.brief),
            "status": assignment.status,
            "chat": assignment.chat_session_key,
            "when": when_iso(&assignment.created_at),
        }));
    }
    let problems = super::problems::list_problems(db, true, 200).unwrap_or_default();
    for problem in problems.iter().filter(|problem| problem.bot_id == bot_id) {
        rows.push(json!({
            "kind": "problem",
            "id": problem.problem_id,
            "text": short(&problem.detail),
            "status": problem.status,
            "chat": problem.chat_session_key,
            "when": when_iso(&problem.created_at),
        }));
    }
    let total = rows.len();
    rows.truncate(OPEN_WORK_MAX);
    (rows, total)
}

/// The newest lines of its daily log: what each of its chats did, newest first.
fn recent(folder: &Path) -> Vec<Value> {
    let today = Local::now().date_naive();
    let mut rows = Vec::new();
    for day in super::memory::recent_log(folder, 3) {
        let date = NaiveDate::parse_from_str(text(&day, "date"), "%Y-%m-%d").ok();
        let lines = day["lines"].as_array().cloned().unwrap_or_default();
        for line in lines.iter().rev().filter_map(Value::as_str) {
            // `1:30 PM · chat title · summary` (memory/log.rs `day`).
            let mut parts = line.splitn(3, " · ");
            let time = parts.next().unwrap_or_default();
            let title = parts.next().unwrap_or_default();
            let summary = parts.next().unwrap_or_default();
            let when = match date {
                Some(date) if date == today => time.to_string(),
                Some(date) if (today - date).num_days() == 1 => format!("yesterday {time}"),
                Some(date) => format!("{} {time}", date.format("%a")),
                None => time.to_string(),
            };
            rows.push(json!({
                "title": short(title),
                "text": short(summary),
                "when": when,
            }));
            if rows.len() >= RECENT_MAX {
                return rows;
            }
        }
    }
    rows
}

/// Its newest memory notes (still true, not run out), how many it keeps and its topic notes.
fn memory_peek(folder: &Path) -> Value {
    let text =
        super::memory::read_memory_file(folder, super::folder::MEMORY_FILE).unwrap_or_default();
    let today = Local::now().date_naive();
    let mut entries: Vec<_> = super::memory::parse_memory_entries(&text)
        .into_iter()
        .filter(|entry| !entry.struck && !super::memory::memory_entry_expired(entry, today))
        .collect();
    let count = entries.len();
    entries.sort_by(|left, right| {
        right
            .date
            .cmp(&left.date)
            .then(right.start.cmp(&left.start))
    });
    let notes: Vec<Value> = entries
        .iter()
        .take(MEMORY_PEEK_MAX)
        .map(|entry| {
            json!({
                "text": short(&entry.text),
                "date": entry.date.format("%-d %b").to_string(),
            })
        })
        .collect();
    let topics: Vec<Value> = super::memory::topic_list(folder)
        .iter()
        .take(8)
        .map(|topic| json!(topic.title))
        .collect();
    json!({ "notes": notes, "count": count, "topics": topics })
}

/// Its newest files in `files/`, one folder deep.
fn files(folder: &Path) -> Vec<Value> {
    let root = folder.join(super::folder::FILES_DIR);
    let mut found: Vec<(SystemTime, String, String)> = Vec::new();
    let mut visit = |dir: &Path, prefix: &str, deeper: &mut Vec<(std::path::PathBuf, String)>| {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let relative = format!("{prefix}{name}");
            if meta.is_dir() {
                deeper.push((entry.path(), format!("{relative}/")));
            } else if let Ok(modified) = meta.modified() {
                found.push((
                    modified,
                    relative,
                    entry.path().to_string_lossy().to_string(),
                ));
            }
        }
    };
    let mut deeper = Vec::new();
    visit(&root, "", &mut deeper);
    for (dir, prefix) in std::mem::take(&mut deeper).into_iter().take(20) {
        visit(&dir, &prefix, &mut Vec::new());
    }
    found.sort_by(|left, right| right.0.cmp(&left.0));
    found
        .into_iter()
        .take(FILES_MAX)
        .map(|(modified, name, path)| {
            json!({
                "name": name,
                "path": path,
                "when": when(DateTime::<Local>::from(modified)),
            })
        })
        .collect()
}

/// The whole desk of `bot`.
pub(crate) fn build_desk(
    paths: &GxserverPaths,
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Result<Value, DomainStateError> {
    let folder = super::folder::bot_folder(paths, &bot.bot_id);
    let (open_chats, working, waiting, working_title) = chat_activity(repository, bot)?;
    let (routine_rows, next_run) = routines(db, &bot.bot_id);
    let (work_rows, work_total) = open_work(db, &bot.bot_id);
    let look = super::look::shown_look(db, &bot.bot_id);
    let status = if bot.paused_at.is_some() {
        "paused"
    } else if working > 0 {
        "working"
    } else if waiting > 0 {
        "waiting"
    } else {
        "idle"
    };
    Ok(json!({
        "botId": bot.bot_id,
        "name": bot.name,
        "title": bot.title,
        "description": short(&bot.description),
        "colorHex": color_hex(&bot.color),
        "face": look["face"],
        "status": status,
        "askModeSafety": bot.approval == "ask",
        "workingOn": working_title,
        "chats": { "open": open_chats, "working": working, "waiting": waiting },
        "nextRun": next_run,
        "routines": routine_rows,
        "openWork": work_rows,
        "openWorkTotal": work_total,
        "recent": recent(&folder),
        "memory": memory_peek(&folder),
        "files": files(&folder),
        "folder": folder.to_string_lossy(),
    }))
}

/// `/api/gbots` op `desk`: `bot`, or the caller's own bot when it is one of its chats.
pub(crate) fn desk_op(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    bot: &Bot,
) -> Result<Value, DomainStateError> {
    Ok(json!({ "desk": build_desk(&state.paths, db, repository, bot)? }))
}

struct CachedDesk {
    refreshed_at: Option<Instant>,
    desk: Option<Value>,
    refreshing: bool,
}

static DESK_CACHE: Mutex<Option<HashMap<String, CachedDesk>>> = Mutex::new(None);

fn compute_chat_desk(paths: &GxserverPaths, server_id: &str, project_id: &str) -> Option<Value> {
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let bot = bot_for_project(&db, project_id).ok()??;
    let repository = DomainRepository::new(&db, server_id);
    build_desk(paths, &db, &repository, &bot).ok()
}

fn cache_entry_stale(entry: &CachedDesk) -> bool {
    let Some(at) = entry.refreshed_at else {
        return true;
    };
    let ttl = if entry.desk.is_some() {
        FRESH_FOR
    } else {
        NON_BOT_FRESH_FOR
    };
    at.elapsed() >= ttl
}

fn spawn_desk_refresh(state: Arc<AppState>, project_id: String, session_id: Option<String>) {
    let work = move || {
        let new_desk = compute_chat_desk(&state.paths, &state.metadata.server_id, &project_id);
        let changed = {
            let mut guard = DESK_CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let cache = guard.get_or_insert_with(HashMap::new);
            let prev = cache
                .get(&project_id)
                .and_then(|entry| entry.desk.as_ref())
                .cloned();
            let changed = prev != new_desk;
            cache.retain(|key, entry| {
                key == &project_id
                    || entry.refreshing
                    || entry
                        .refreshed_at
                        .is_some_and(|at| at.elapsed() < NON_BOT_FRESH_FOR * 2)
            });
            cache.insert(
                project_id.clone(),
                CachedDesk {
                    refreshed_at: Some(Instant::now()),
                    desk: new_desk,
                    refreshing: false,
                },
            );
            changed
        };
        if changed {
            if let Some(session_id) = session_id {
                crate::server::republish_session_chat(&state, &project_id, &session_id);
            }
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(work);
    } else {
        let _ = std::thread::Builder::new()
            .name("gxserver-gbot-desk".into())
            .spawn(work);
    }
}

/// Non-blocking cache read for chat stream frame builders (`insert_coordinator_threads`, which runs
/// under the chat stream emit lock and must never open SQLite or scan disk synchronously).
/// Returns the last built desk immediately and kicks off a deduplicated background refresh when
/// stale, republishing `session_id` if the desk changed.
pub(crate) fn chat_desk_cached(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
) -> Option<Value> {
    if !super::gbots_shown() {
        return None;
    }
    let (cached, should_refresh) = {
        let mut guard = DESK_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = guard.get_or_insert_with(HashMap::new);
        let entry = cache
            .entry(project_id.to_string())
            .or_insert_with(|| CachedDesk {
                refreshed_at: None,
                desk: None,
                refreshing: false,
            });
        let stale = !entry.refreshing && cache_entry_stale(entry);
        if stale {
            entry.refreshing = true;
        }
        (entry.desk.clone(), stale)
    };
    if should_refresh {
        spawn_desk_refresh(
            state.clone(),
            project_id.to_string(),
            Some(session_id.to_string()),
        );
    }
    cached
}

/// The desk a chat of a GBot carries (`coordinatorThreads.gbotDesk`), for HTTP chat reads outside
/// the stream emit lock: warms a cold cache once synchronously so the initial open never misses
/// the desk, then uses stale-while-revalidate in the background once populated.
pub(crate) fn chat_desk_for_read(
    state: &Arc<AppState>,
    project_id: &str,
    session_id: &str,
) -> Option<Value> {
    if !super::gbots_shown() {
        return None;
    }
    let (cold, cached, should_refresh) = {
        let mut guard = DESK_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = guard.get_or_insert_with(HashMap::new);
        match cache.get_mut(project_id) {
            Some(entry) if entry.refreshed_at.is_some() => {
                let stale = !entry.refreshing && cache_entry_stale(entry);
                if stale {
                    entry.refreshing = true;
                }
                (false, entry.desk.clone(), stale)
            }
            Some(entry) if entry.refreshing => (false, entry.desk.clone(), false),
            _ => {
                cache.insert(
                    project_id.to_string(),
                    CachedDesk {
                        refreshed_at: None,
                        desk: None,
                        refreshing: true,
                    },
                );
                (true, None, false)
            }
        }
    };
    if cold {
        let desk = compute_chat_desk(&state.paths, &state.metadata.server_id, project_id);
        let mut guard = DESK_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = guard.get_or_insert_with(HashMap::new);
        cache.insert(
            project_id.to_string(),
            CachedDesk {
                refreshed_at: Some(Instant::now()),
                desk: desk.clone(),
                refreshing: false,
            },
        );
        return desk;
    }
    if should_refresh {
        spawn_desk_refresh(
            state.clone(),
            project_id.to_string(),
            Some(session_id.to_string()),
        );
    }
    cached
}

/// `ghostex gbots desk` in words.
pub fn desk_text(desk: &Value) -> String {
    let mut out = String::new();
    let name = text(desk, "name");
    let title = text(desk, "title");
    out.push_str(&if title.is_empty() {
        format!("{name}'s desk\n")
    } else {
        format!("{name}'s desk · {title}\n")
    });
    out.push_str(&format!("Now: {}\n", status_line(desk)));
    if let Some(next) = desk.get("nextRun").filter(|next| next.is_object()) {
        out.push_str(&format!(
            "Next run: {} · {}\n",
            text(next, "name"),
            text(next, "label")
        ));
    }
    let section = |out: &mut String, heading: &str, rows: &[String]| {
        if rows.is_empty() {
            return;
        }
        out.push_str(&format!("\n{heading}\n"));
        for row in rows {
            out.push_str(&format!("  - {row}\n"));
        }
    };
    let list = |key: &str| desk[key].as_array().cloned().unwrap_or_default();
    section(
        &mut out,
        "Open work",
        &list("openWork")
            .iter()
            .map(|row| {
                format!(
                    "{} {} · {}",
                    text(row, "id"),
                    text(row, "kind"),
                    text(row, "text")
                )
            })
            .collect::<Vec<_>>(),
    );
    section(
        &mut out,
        "Routines",
        &list("routines")
            .iter()
            .map(|row| {
                let mut line = format!("{} · {}", text(row, "name"), text(row, "schedule"));
                if row["paused"].as_bool() == Some(true) {
                    line.push_str(" · paused");
                } else if !text(row, "nextLabel").is_empty() {
                    line.push_str(&format!(" · next {}", text(row, "nextLabel")));
                }
                line
            })
            .collect::<Vec<_>>(),
    );
    section(
        &mut out,
        "Recent",
        &list("recent")
            .iter()
            .map(|row| {
                let summary = text(row, "text");
                if summary.is_empty() {
                    format!("{} · {}", text(row, "when"), text(row, "title"))
                } else {
                    format!("{} · {} · {summary}", text(row, "when"), text(row, "title"))
                }
            })
            .collect::<Vec<_>>(),
    );
    section(
        &mut out,
        &format!(
            "Memory ({} notes)",
            desk["memory"]["count"].as_u64().unwrap_or_default()
        ),
        &desk["memory"]["notes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|row| format!("{} · {}", text(row, "date"), text(row, "text")))
            .collect::<Vec<_>>(),
    );
    section(
        &mut out,
        "Files",
        &list("files")
            .iter()
            .map(|row| format!("{} · {}", text(row, "name"), text(row, "when")))
            .collect::<Vec<_>>(),
    );
    out
}

/// "Working on <chat>", "Waiting on you", "Idle", "Paused", as the CLI says it.
fn status_line(desk: &Value) -> String {
    match text(desk, "status") {
        "paused" => "Paused".to_string(),
        "working" => match desk.get("workingOn").and_then(Value::as_str) {
            Some(title) if !title.is_empty() => format!("Working on {title}"),
            _ => "Working".to_string(),
        },
        "waiting" => "Waiting on you".to_string(),
        _ => "Idle".to_string(),
    }
}
