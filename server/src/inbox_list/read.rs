//! Looks over this computer's sessions and makes the list.
//!
//! CDXC:Inbox 2026-12-23 WHY:
//! Reading a chat costs a transcript read, and a computer can hold hundreds of sessions, so a look
//! first takes a print of what each session's Inbox is made of (its to-dos, pages, open questions,
//! approval, and a coordinator's board), all of it in memory or in the session's own row. A session
//! with none of them is never read, and one that has them is read again only when its print moved.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::to_bytes;
use ghostex_gx_chat_core::headless::{offer_of, HeadlessChat};
use ghostex_gx_protocol::suggestion_ratings;
use serde_json::{json, Map, Value};

use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// How many chats are read at the same time.
const READS_AT_ONCE: usize = 4;
/// A chat with something snoozed is read again this often.
const RECHECK: Duration = Duration::from_secs(45);
/// How soon a chat that could not be read is tried again.
const RETRY: Duration = Duration::from_secs(5);
/// How long a refused answer's words stay on its row.
const REFUSAL_SHOWN: Duration = Duration::from_secs(60);

struct Kept {
    print: u64,
    at: Instant,
    /// `{pings, finished, snoozed}`, or `None` with nothing open.
    items: Option<Value>,
    /// When it is read again though its print has not moved.
    recheck: Option<Duration>,
}

impl Kept {
    /// What is kept after reading a chat: `read` is its items, `None` when it could not be read.
    ///
    /// CDXC:Inbox 2026-12-24 WHY: a chat that could not be read was kept as one with nothing open,
    /// so its rows left the list although they still waited for the user.
    fn after(read: Option<Option<Value>>, print: u64, before: Option<Kept>) -> Self {
        let recheck = match &read {
            None => Some(RETRY),
            Some(items) => items
                .as_ref()
                .and_then(|items| items["snoozed"].as_array())
                .is_some_and(|rows| !rows.is_empty())
                .then_some(RECHECK),
        };
        Self {
            print,
            at: Instant::now(),
            items: read.unwrap_or_else(|| before.and_then(|before| before.items)),
            recheck,
        }
    }

    fn is_due(&self, print: u64, age: Duration) -> bool {
        self.print != print || self.recheck.is_some_and(|recheck| age >= recheck)
    }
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
    /// Answered in their own chats and waiting out their Undo there (server/held_answers.rs), by
    /// the hold's key, and how long at most.
    held: HashMap<[u8; 32], (ItemKey, Instant)>,
}

/// How long an answer that just went out may take to show in its chat.
const LANDS: Duration = Duration::from_secs(5);

/// `item` was answered in its chat, where it can be taken back for `wait`: not listed meanwhile.
pub(crate) fn leave_out(hold: [u8; 32], item: ItemKey, wait: Duration) {
    marks()
        .held
        .insert(hold, (item, Instant::now() + wait + LANDS));
    super::hurry();
}

/// That answer goes out now.
pub(crate) fn let_land(hold: &[u8; 32]) {
    if let Some((_, until)) = marks().held.get_mut(hold) {
        *until = Instant::now() + LANDS;
    }
}

/// That answer was taken back.
pub(crate) fn put_back(hold: &[u8; 32]) {
    if marks().held.remove(hold).is_some() {
        super::hurry();
    }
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

/// Its answer is taken back: it is listed again though the answer was just sent.
pub(crate) fn unmark(project_id: &str, session_id: &str, item: &str) {
    let key = (
        project_id.to_string(),
        session_id.to_string(),
        item.to_string(),
    );
    marks().answering.remove(&key);
}

/// Whether an answer to it is on its way, waiting out its Undo or not.
pub(crate) fn is_answering(project_id: &str, session_id: &str, item: &str) -> bool {
    (marks().answering.keys())
        .any(|(project, session, id)| project == project_id && session == session_id && id == item)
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
    if crate::autopilot::never_asks(session) {
        return None;
    }
    let (project_id, session_id) = (key.0.as_str(), key.1.as_str());
    let runtime = &session["runtimeSettings"];
    let approval = crate::session_approval::session_awaits_approval(session, now);
    let questions = crate::session_approval::session_has_question(session);
    let todos = crate::session_needs_you::has_any(session);
    let pages = crate::session_chat_resources::frame_index(db, project_id, session_id);
    let waiting = |page: &Value| page["kind"] == "page" && page["status"] == "waiting";
    let page = pages.iter().any(waiting);
    // Its own, and those of the threads that show theirs here.
    let secrets = !crate::secret_requests::list_for_session(project_id, session_id).is_empty();
    if !(approval || questions || todos || page || coordinator || secrets) {
        return None;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (approval, questions).hash(&mut hasher);
    crate::secret_requests::secret_requests_identity(project_id, session_id).hash(&mut hasher);
    crate::session_snoozed_waits::snoozed_waits_identity(project_id, session_id).hash(&mut hasher);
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
#[crate::one_copy]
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
        // As the user reads it, so a secret request says it can be written back about. Whoever is
        // answering is checked when the answer comes (`answerSecretRequest`).
        true,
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

/// The unread pings of a project's chats, by session, each with the rows folded into it.
pub(crate) fn unread_pings(project_id: &str) -> Vec<(String, Vec<String>)> {
    let Ok(kept) = kept().lock() else {
        return Vec::new();
    };
    kept.iter()
        .filter(|(key, _)| key.0 == project_id)
        .filter_map(|(key, kept)| {
            let ids: Vec<String> = kept.items.as_ref()?["pings"]
                .as_array()?
                .iter()
                .filter(|item| item["unread"] == true)
                .flat_map(|item| {
                    let copies = item["copyIds"].as_array().into_iter().flatten();
                    std::iter::once(text(item, "id"))
                        .chain(copies.filter_map(Value::as_str))
                        .map(str::to_string)
                })
                .collect();
            (!ids.is_empty()).then(|| (key.1.clone(), ids))
        })
        .collect()
}

/// The list: `{projects: [{projectId, name, muted, leftOut, unread, pings, finished, snoozed,
/// suggestions, marksPingsRead}], count}`.
#[crate::one_copy]
pub(crate) async fn list(state: &AppState) -> Result<Value, String> {
    let inbox_state = state.clone();
    let (seen, projects, saved, people) =
        crate::server::blocking_section(move || look_over(&inbox_state)).await?;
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
                kept.get(&seen.key)
                    .is_none_or(|kept| kept.is_due(seen.print, kept.at.elapsed()))
            })
        })
        .collect();
    for some in stale.chunks(READS_AT_ONCE) {
        let reads = some.iter().map(|seen| async {
            let chat = chat_of(state, &seen.key.0, &seen.key.1).await;
            let read = chat.map(|chat| chat.items());
            if let Ok(mut kept) = kept().lock() {
                let before = kept.remove(&seen.key);
                kept.insert(seen.key.clone(), Kept::after(read, seen.print, before));
            }
        });
        futures_util::future::join_all(reads).await;
    }
    // Asked for once the chats are read, so an answer given meanwhile is not shown as open.
    let mut own = super::approvals::rows(state);
    for (project_id, rows) in saved {
        own.entry(project_id).or_default().extend(rows);
    }
    Ok(grouped(state, &seen, &projects, own, &people))
}

/// Every session that may have something open, and the projects by id.
#[allow(clippy::type_complexity)]
fn look_over(
    state: &AppState,
) -> Result<
    (
        Vec<Seen>,
        Vec<(String, String)>,
        HashMap<String, Vec<Value>>,
        Vec<Value>,
    ),
    String,
> {
    let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    // CDXC:Inbox 2026-12-24 WHY: a coordinator's questions reach its chat through its panel, which
    // gxserver holds in memory. Clients read this list the moment a restarted gxserver answers,
    // before the supervisor's first tick had built the panels, so every work item's question was
    // missing from the list made then.
    for (project_id, session_id) in
        crate::coordinators::build_missing_coordinator_panels(&db, &repository)
    {
        crate::server::republish_session_chat(state, &project_id, &session_id);
        let _ = crate::server::presentation_delta::schedule_presentation_session_delta(
            state,
            &db,
            &repository,
            &project_id,
            &session_id,
        );
    }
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
                        ghostex_gx_core::CHATS_NAME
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
    Ok((
        seen,
        projects,
        // A refresh also acknowledges answers already sent to live chats.
        // A failed recovery lookup must not make those sends appear to fail.
        saved_answers(&db).unwrap_or_else(|error| {
            eprintln!("Inbox could not read saved answers: {error}");
            HashMap::new()
        }),
        page_answers(state, &sessions),
    ))
}

const PAGE_ANSWERS: &str = "page-answers:";

/// The page an item of [`page_answers`] is about.
pub(crate) fn answered_page(item: &str) -> Option<&str> {
    item.strip_prefix(PAGE_ANSWERS)
}

/// One finished item per shared page whose visitors' answers the user has not seen
/// (visual_pages/answer_notices.rs). Opening its page there shows them, which takes it away.
fn page_answers(state: &AppState, sessions: &[Value]) -> Vec<Value> {
    crate::visual_pages::answer_notices(&state.paths.root_dir)
        .into_iter()
        .map(|notice| {
            let of = |session: &&Value| {
                session["projectId"] == notice["projectId"]
                    && session["sessionId"] == notice["sessionId"]
            };
            let session = sessions.iter().find(of);
            let page_id = text(&notice, "pageId");
            let mut item = json!({
                "id": format!("{PAGE_ANSWERS}{page_id}"),
                "projectId": notice["projectId"],
                "sessionId": notice["sessionId"],
                "chat": session.map(crate::coordinators::session_title_of).unwrap_or_default(),
                "agent": session.map(|session| text(session, "agentId")).unwrap_or_default(),
                "kind": "report",
                "finished": true,
                "title": format!("{} answered: {}", text(&notice, "who"), text(&notice, "title")),
                "from": "Shared page",
                "at": notice["at"],
                "unread": true,
                "page": {
                    "url": crate::visual_pages::local_page_url(state, page_id),
                    "title": notice["title"],
                    "pageId": page_id,
                },
                "read": { "type": "pageAnswersSeen", "pageId": page_id },
                "who": notice["who"],
            });
            item["offer"] = json!(offer_print(&item));
            item
        })
        .collect()
}

/// The item `answer` is about as it stands now.
pub(crate) fn page_answers_item(state: &AppState, item: &str) -> Option<Value> {
    (page_answers(state, &[]).into_iter()).find(|row| row["id"] == item)
}

/// The user's answers whose chat was deleted before it took them, one row each.
///
/// CDXC:Inbox 2026-12-26 DECISION: Q2982, the user picked "One normal row": "One line like the others, with your words in it. Copy and Remove are in its three dots." (Replaces Q2776, 2026-12-25, a taller row with its own buttons.) They are only shown: never reassign or send one.
///
/// The live chat list omits stopped chats too, so absence is checked against storage in the same read as the queue. A chat that moved to another project was not deleted: its old address leads to it, and what an older version left waiting there is not listed.
fn saved_answers(db: &rusqlite::Connection) -> rusqlite::Result<HashMap<String, Vec<Value>>> {
    let mut statement = db.prepare(
        "SELECT projectId, sessionId, promptId, text, createdAt
        FROM session_chat_queued_prompts q
        WHERE NOT EXISTS (SELECT 1 FROM sessions s WHERE s.projectId=q.projectId AND s.sessionId=q.sessionId)
        ORDER BY createdAt DESC, promptId",
    )?;
    let mut rows = statement.query([])?;
    let mut saved = HashMap::<String, Vec<Value>>::new();
    while let Some(row) = rows.next()? {
        let (project, session): (String, String) = (row.get(0)?, row.get(1)?);
        if crate::no_project::has_moved(&project, &session) {
            continue;
        }
        let words: String = row.get(3)?;
        let Some(answer) = crate::session_chat_queue_stranded::user_answer(&words) else {
            continue;
        };
        let when: String = row.get(4)?;
        let at = chrono::DateTime::parse_from_rfc3339(&when)
            .ok()
            .map(|t| t.timestamp_millis());
        let id: String = row.get(2)?;
        saved.entry(project).or_default().push(json!({
            "id": format!("saved-answer:{id}"), "sessionId":session, "kind":"savedAnswer",
            "title":format!("Not sent: {}", answer.line),
            "detail":"This chat was deleted. You can still copy your answer.",
            "at":at, "unread":false, "command":answer.words,
            "menu":[{"action":"copyCommand","label":"Copy answer"}],
            // `op: "removeAnswers"` takes the row away and brings it back.
            "removable":true
        }));
    }
    Ok(saved)
}

fn grouped(
    state: &AppState,
    seen: &[Seen],
    projects: &[(String, String)],
    // Rows that are not read from a chat.
    mut own: HashMap<String, Vec<Value>>,
    // [`page_answers`].
    people: &[Value],
) -> Value {
    let choice = super::projects::read(&state.paths);
    let Ok(kept) = kept().lock() else {
        return json!({ "projects": [], "count": 0, "restores": true, "restoresClosed": true, "takesBack": true, "waitsMs": crate::server::INBOX_MAX_WAIT_MS });
    };
    let mut marks = marks();
    marks
        .refused
        .retain(|_, (at, _)| at.elapsed() < REFUSAL_SHOWN);
    marks.held.retain(|_, (_, until)| *until > Instant::now());
    let held: HashSet<&ItemKey> = marks.held.values().map(|(item, _)| item).collect();
    // Where a request is listed under the thread that asked: in the chat it is forwarded to.
    let mut forwarded: Vec<(&str, &str)> = Vec::new();
    for seen in seen {
        let items = kept.get(&seen.key).and_then(|kept| kept.items.as_ref());
        for item in items
            .and_then(|items| items["pings"].as_array())
            .into_iter()
            .flatten()
        {
            if item["secret"]["forwarded"] == true {
                forwarded.push((&seen.key.0, text(item, "id")));
            }
        }
    }
    let mut count = 0;
    let mut listed = Vec::new();
    for (project_id, name) in projects {
        let (muted_itself, by_space) = super::mute_of(project_id, None);
        let muted = muted_itself || by_space;
        let left_out = choice.left_out.contains(project_id);
        let (mut pings, mut finished, mut snoozed) = (Vec::new(), Vec::new(), Vec::new());
        let mut suggestions = Vec::new();
        for seen in seen.iter().filter(|seen| seen.key.0 == *project_id) {
            let Some(items) = kept.get(&seen.key).and_then(|kept| kept.items.as_ref()) else {
                continue;
            };
            for (field, into) in [
                ("pings", &mut pings),
                ("finished", &mut finished),
                ("snoozed", &mut snoozed),
                ("suggestions", &mut suggestions),
            ] {
                for item in items[field].as_array().into_iter().flatten() {
                    let key = (
                        seen.key.0.clone(),
                        seen.key.1.clone(),
                        text(item, "id").to_string(),
                    );
                    if marks.answering.contains_key(&key) || held.contains(&key) {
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
        for item in people
            .iter()
            .filter(|item| item["projectId"] == **project_id)
        {
            // A page that still waits for the user has its line already, which says who answered.
            let waiting = (pings.iter_mut())
                .find(|ping: &&mut Value| ping["page"]["pageId"] == item["page"]["pageId"]);
            let key = (
                project_id.clone(),
                text(item, "sessionId").to_string(),
                text(item, "id").to_string(),
            );
            if let Some(ping) = waiting {
                ping["peopleAnswered"] = item["who"].clone();
            } else if !marks.answering.contains_key(&key) {
                finished.push(item.clone());
            }
        }
        pings.extend(own.remove(project_id).unwrap_or_default());
        pings.retain(|item| !choice.removed_answers.contains(text(item, "id")));
        // A linked session keeps its own rows here, and its request shows in its Lead's chat too,
        // maybe in another project: only that row stays, unless its project is not looked at.
        pings.retain(|item| {
            item["kind"] != "secret"
                || item["secret"]["forwarded"] == true
                || !forwarded.iter().any(|(project, id)| {
                    *id == text(item, "id")
                        && (project == project_id
                            || projects.iter().any(|(listed, _)| listed == project)
                                && super::mute_of(project, None) == (false, false)
                                && !choice.left_out.contains(*project))
                })
        });
        let known = muted || left_out;
        let nothing = pings.is_empty() && finished.is_empty() && snoozed.is_empty();
        if nothing && suggestions.is_empty() && !known {
            continue;
        }
        pings.sort_by_key(ping_order);
        // Suggestions by their rating, and inside each the newest first.
        for rows in [&mut finished, &mut suggestions] {
            // What waits for a yes to merge first (gx-chat-core extras/row_asks.rs).
            rows.sort_by_key(|item| {
                let asks = item["asksMerge"] == true;
                let rating = suggestion_ratings::rank(item["priority"].as_str().unwrap_or(""));
                let newest = std::cmp::Reverse(item["at"].as_i64().unwrap_or(0));
                (!asks, rating, newest)
            });
        }
        let unread = pings.iter().filter(|item| item["unread"] == true).count();
        if !known {
            count += unread;
        }
        listed.push(json!({
            "projectId": project_id,
            "name": name,
            "muted": muted,
            "mutedBySpace": by_space && !muted_itself,
            "leftOut": left_out,
            "unread": unread,
            "pings": pings,
            "finished": finished,
            "snoozed": snoozed,
            "suggestions": suggestions,
            "marksPingsRead": true,
        }));
    }
    // This gxserver marks a seen item unread again (`restore`, server/inbox_http.rs).
    json!({ "projects": listed, "count": count, "mutedSpaces": super::muted_spaces(), "restores": true, "restoresClosed": true, "takesBack": true, "waitsMs": crate::server::INBOX_MAX_WAIT_MS })
}

/// Secret requests first, the oldest of them first, as the chat's own Pings has them, then what
/// gxserver itself is asked for; then what waits now (an approval names no time), then the newest.
fn ping_order(item: &Value) -> (u8, i64, String) {
    let at = item["at"].as_i64();
    let (rank, at) = if item["kind"] == "secret" {
        (0, at.unwrap_or(0))
    } else if item["approvalRequest"].is_object() {
        (1, at.unwrap_or(0))
    } else {
        (2, at.map_or(i64::MIN, |at| -at))
    };
    // The chats come by what was last active, and a request in one has no time of its own: its row
    // and its Allow must not move when another chat does something.
    (rank, at, text(item, "sessionId").to_string())
}

/// What a row offered when it was shown, sent back with the answer to it.
pub(crate) fn offer_print(item: &Value) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    offer_of(item).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_that_could_not_be_read_keeps_its_rows_and_is_tried_again_soon() {
        let rows = json!({ "pings": [{ "id": "work-ask:W1:Q9" }], "finished": [], "snoozed": [] });
        let read = Kept::after(Some(Some(rows.clone())), 1, None);
        assert!(!read.is_due(1, RECHECK * 10));
        assert!(read.is_due(2, Duration::ZERO));

        let failed = Kept::after(None, 2, Some(read));
        assert_eq!(failed.items, Some(rows));
        assert!(!failed.is_due(2, Duration::ZERO));
        assert!(failed.is_due(2, RETRY));

        // Read again, and nothing is open any more.
        let empty = Kept::after(Some(None), 2, Some(failed));
        assert_eq!(empty.items, None);
        assert!(!empty.is_due(2, RECHECK * 10));
    }
}
