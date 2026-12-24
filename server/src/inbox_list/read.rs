//! Looks over this computer's sessions and makes the list.
//!
//! CDXC:Inbox 2026-12-23 WHY:
//! Reading a chat costs a transcript read, and a computer can hold hundreds of sessions, so a look
//! first takes a print of what each session's Inbox is made of (its to-dos, pages, open questions,
//! approval, and a coordinator's board), all of it in memory or in the session's own row. A session
//! with none of them is never read, and one that has them is read again only when its print moved.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::to_bytes;
use ghostex_gx_chat_core::headless::{offer_of, HeadlessChat};
use serde_json::{json, Map, Value};

use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// How many chats are read at the same time.
const READS_AT_ONCE: usize = 4;
/// A chat with something snoozed, or that could not be read, is read again this often.
const RECHECK: Duration = Duration::from_secs(45);
/// How long a refused answer's words stay on its row.
const REFUSAL_SHOWN: Duration = Duration::from_secs(60);

struct Kept {
    print: u64,
    at: Instant,
    /// `{pings, finished, snoozed}`, or `None` with nothing open.
    items: Option<Value>,
    recheck: bool,
}

fn kept() -> &'static Mutex<HashMap<SessionKey, Kept>> {
    static KEPT: OnceLock<Mutex<HashMap<SessionKey, Kept>>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
}

type ItemKey = (String, String, String);

/// The items an answer is on its way for (gone from the list meanwhile), and why one came back.
#[derive(Default)]
struct Marks {
    answering: HashMap<ItemKey, u64>,
    refused: HashMap<ItemKey, (Instant, String)>,
    next: u64,
}

fn marks() -> std::sync::MutexGuard<'static, Marks> {
    static MARKS: OnceLock<Mutex<Marks>> = OnceLock::new();
    MARKS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|held| held.into_inner())
}

/// An item whose answer is on its way; dropped, it is listed again if it is still open.
pub(crate) struct Answering {
    key: ItemKey,
    number: u64,
}

impl Drop for Answering {
    fn drop(&mut self) {
        {
            let mut marks = marks();
            if marks.answering.get(&self.key) == Some(&self.number) {
                marks.answering.remove(&self.key);
            }
        }
        // The marks are let go by now: `grouped` holds the kept chats while it takes them. The chat
        // is read again even when nothing else moved its print.
        if let Ok(mut kept) = kept().lock() {
            kept.remove(&(self.key.0.clone(), self.key.1.clone()));
        }
    }
}

/// `None` when an answer for it is already on its way.
pub(crate) fn mark_answered(project_id: &str, session_id: &str, item: &str) -> Option<Answering> {
    let key = (
        project_id.to_string(),
        session_id.to_string(),
        item.to_string(),
    );
    let mut marks = marks();
    if marks.answering.contains_key(&key) {
        return None;
    }
    marks.next += 1;
    let number = marks.next;
    marks.answering.insert(key.clone(), number);
    marks.refused.remove(&key);
    Some(Answering { key, number })
}

pub(crate) fn note_refusal(answering: &Answering, words: &str) {
    marks()
        .refused
        .insert(answering.key.clone(), (Instant::now(), words.to_string()));
}

/// What of a session its Inbox is made of, and whether there can be anything in it.
fn print_of(
    state: &AppState,
    db: &rusqlite::Connection,
    session: &Value,
    now: &str,
    coordinator: bool,
    key: &SessionKey,
) -> Option<u64> {
    let (project_id, session_id) = (key.0.as_str(), key.1.as_str());
    let runtime = &session["runtimeSettings"];
    let approval = crate::session_approval::session_awaits_approval(session, now);
    let questions = crate::session_approval::session_has_question(session);
    let todos = crate::session_needs_you::has_any(session);
    let pages = crate::session_chat_resources::frame_index(db, project_id, session_id);
    let waiting = |page: &Value| page["kind"] == "page" && page["status"] == "waiting";
    let page = pages.iter().any(waiting);
    if !(approval || questions || todos || page || coordinator) {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (approval, questions).hash(&mut hasher);
    // Every field the user's own marks and the agent's questions are kept in.
    for (name, value) in runtime.as_object().into_iter().flatten() {
        if name.starts_with("sessionChat") || name == crate::session_needs_you::RUNTIME_KEY {
            name.hash(&mut hasher);
            value.to_string().hash(&mut hasher);
        }
    }
    crate::agents::session_chat_prompt_setting(session).hash(&mut hasher);
    for page in pages.iter().filter(|page| waiting(page)) {
        page.to_string().hash(&mut hasher);
    }
    crate::session_chat_options::cached_session_chat_terminal_notice(state, project_id, session_id)
        .map(|notice| notice.identity())
        .hash(&mut hasher);
    if coordinator {
        crate::coordinators::inbox_digest(key).hash(&mut hasher);
    }
    Some(hasher.finish())
}

struct Seen {
    key: SessionKey,
    title: String,
    agent: String,
    coordinator: bool,
    print: u64,
}

/// The session's chat as its own window would have it, or `None` when it cannot be read.
pub(crate) async fn chat_of(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Option<Box<HeadlessChat>> {
    let body = json!({ "params": { "projectId": project_id, "sessionId": session_id } });
    // Boxed: this read's future is large enough to run a debug build out of stack.
    let routed = Box::pin(crate::session_chat_read::handle_read_session_chat_http(
        state,
        "/api/readSessionChat".to_string(),
        uuid::Uuid::new_v4().to_string(),
        &body,
        false,
        false,
    ))
    .await;
    if !routed.response.status().is_success() {
        return None;
    }
    let bytes = to_bytes(routed.response.into_body(), 64 * 1024 * 1024)
        .await
        .ok()?;
    let ids = [
        uuid::Uuid::new_v4().as_u128(),
        uuid::Uuid::new_v4().as_u128(),
    ];
    let now = chrono::Utc::now().timestamp_millis() as f64;
    let (project_id, session_id) = (project_id.to_string(), session_id.to_string());
    tokio::task::spawn_blocking(move || {
        let answer: Value = serde_json::from_slice(&bytes).ok()?;
        HeadlessChat::read(&project_id, &session_id, &answer["result"], now, ids)
    })
    .await
    .ok()?
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The list: `{projects: [{projectId, name, muted, leftOut, unread, pings, finished, snoozed}], count}`.
pub(crate) async fn list(state: &AppState) -> Result<Value, String> {
    let (seen, projects) = crate::server::blocking_section(|| look_over(state)).await?;
    {
        let mut kept = kept()
            .lock()
            .map_err(|_| "The Inbox could not be read.".to_string())?;
        kept.retain(|key, _| seen.iter().any(|seen| seen.key == *key));
    }
    let stale: Vec<&Seen> = seen
        .iter()
        .filter(|seen| {
            kept().lock().is_ok_and(|kept| {
                kept.get(&seen.key).is_none_or(|kept| {
                    kept.print != seen.print || (kept.recheck && kept.at.elapsed() >= RECHECK)
                })
            })
        })
        .collect();
    for some in stale.chunks(READS_AT_ONCE) {
        let reads = some.iter().map(|seen| async {
            let chat = chat_of(state, &seen.key.0, &seen.key.1).await;
            let items = chat.as_ref().and_then(|chat| chat.items());
            let recheck = chat.is_none()
                || items.as_ref().is_some_and(|items| {
                    items["snoozed"]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
                });
            if let Ok(mut kept) = kept().lock() {
                kept.insert(
                    seen.key.clone(),
                    Kept {
                        print: seen.print,
                        at: Instant::now(),
                        items,
                        recheck,
                    },
                );
            }
        });
        futures_util::future::join_all(reads).await;
    }
    Ok(grouped(state, &seen, &projects))
}

/// Every session that may have something open, and the projects by id.
#[allow(clippy::type_complexity)]
fn look_over(state: &AppState) -> Result<(Vec<Seen>, Vec<(String, String)>), String> {
    let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let projects = repository
        .with_project_metadata(|projects| {
            projects
                .iter()
                .filter(|project| {
                    text(project, "visibility") != "hidden"
                        && text(project, "systemKind") != "remoteAttachCarrier"
                })
                .map(|project| {
                    let name = if crate::no_project::is_no_project_project(project) {
                        ghostex_gx_core::NO_PROJECT_NAME
                    } else {
                        text(project, "name")
                    };
                    (text(project, "projectId").to_string(), name.to_string())
                })
                .collect::<Vec<_>>()
        })
        .map_err(|error| error.message)?;
    let sessions = repository
        .list_sessions_excluding_stopped(None)
        .map_err(|error| error.message)?;
    let threads = crate::coordinators::ThreadSessions::read(&db);
    // A subworker with no coordinator above it asks here like an ordinary chat
    // (CDXC:SubworkerSessions 2026-12-24 in agents/subworker_links/mod.rs).
    let own: Vec<_> = crate::agents::subworker_links::list_subworker_links(&db)
        .into_iter()
        .filter(|link| !link.is_remote())
        .filter(|link| {
            crate::agents::subworker_links::coordinator_above(&db, &link.opener_key()).is_none()
        })
        .map(|link| link.key())
        .collect();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let seen = sessions
        .iter()
        .filter(|session| {
            !threads.contains(session)
                || own.iter().any(|(project, id)| {
                    text(session, "projectId") == project && text(session, "sessionId") == id
                })
        })
        .filter_map(|session| {
            let key = (
                text(session, "projectId").to_string(),
                text(session, "sessionId").to_string(),
            );
            projects.iter().find(|(id, _)| *id == key.0)?;
            let coordinator = threads.is_coordinator(&key);
            let print = print_of(state, &db, session, &now, coordinator, &key)?;
            Some(Seen {
                title: crate::coordinators::session_title_of(session),
                agent: text(session, "agentId").to_string(),
                coordinator,
                print,
                key,
            })
        })
        .collect();
    Ok((seen, projects))
}

fn grouped(state: &AppState, seen: &[Seen], projects: &[(String, String)]) -> Value {
    let choice = super::projects::read(&state.paths);
    let Ok(kept) = kept().lock() else {
        return json!({ "projects": [], "count": 0 });
    };
    let mut marks = marks();
    marks
        .refused
        .retain(|_, (at, _)| at.elapsed() < REFUSAL_SHOWN);
    let mut count = 0;
    let mut listed = Vec::new();
    for (project_id, name) in projects {
        let muted = choice.muted.contains(project_id);
        let left_out = choice.left_out.contains(project_id);
        let (mut pings, mut finished, mut snoozed) = (Vec::new(), Vec::new(), Vec::new());
        for seen in seen.iter().filter(|seen| seen.key.0 == *project_id) {
            let Some(items) = kept.get(&seen.key).and_then(|kept| kept.items.as_ref()) else {
                continue;
            };
            for (field, into) in [
                ("pings", &mut pings),
                ("finished", &mut finished),
                ("snoozed", &mut snoozed),
            ] {
                for item in items[field].as_array().into_iter().flatten() {
                    let key = (
                        seen.key.0.clone(),
                        seen.key.1.clone(),
                        text(item, "id").to_string(),
                    );
                    if marks.answering.contains_key(&key) {
                        continue;
                    }
                    let mut item = item.as_object().cloned().unwrap_or_else(Map::new);
                    item.insert("sessionId".into(), json!(seen.key.1));
                    item.insert("chat".into(), json!(seen.title));
                    item.insert("agent".into(), json!(seen.agent));
                    item.insert("coordinator".into(), json!(seen.coordinator));
                    item.insert(
                        "offer".into(),
                        json!(offer_print(&Value::Object(item.clone()))),
                    );
                    if let Some((_, words)) = marks.refused.get(&key) {
                        item.insert("refused".into(), json!(words));
                    }
                    into.push(Value::Object(item));
                }
            }
        }
        let known = muted || left_out;
        if pings.is_empty() && finished.is_empty() && snoozed.is_empty() && !known {
            continue;
        }
        // What waits now first (an approval names no time), then the newest.
        pings.sort_by_key(|item| std::cmp::Reverse(item["at"].as_i64().unwrap_or(i64::MAX)));
        finished.sort_by_key(|item| std::cmp::Reverse(item["at"].as_i64().unwrap_or(0)));
        let unread = pings.iter().filter(|item| item["unread"] == true).count();
        if !known {
            count += unread;
        }
        listed.push(json!({
            "projectId": project_id,
            "name": name,
            "muted": muted,
            "leftOut": left_out,
            "unread": unread,
            "pings": pings,
            "finished": finished,
            "snoozed": snoozed,
        }));
    }
    json!({ "projects": listed, "count": count })
}

/// What a row offered when it was shown, sent back with the answer to it.
pub(crate) fn offer_print(item: &Value) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    offer_of(item).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
