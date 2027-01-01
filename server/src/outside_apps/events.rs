//! What happens in the chats, for the apps that want to hear it: the MCP extension
//! `io.modelcontextprotocol/events` (SEP-3415, beta), asked for (`events/poll`), as a stream
//! (`events/stream`) or sent to an address (`webhooks.rs`), and the tool `wait_for_chat` for the apps that know only tools.
//!
//! An event names the chat and what happened there, never words said in it. What an app reaches is
//! looked at when an event goes out, not when the app asked for it, and nothing it is told (cursors,
//! gaps, "there is more") depends on chats it doesn't reach: a cursor is a time, not a count.

mod webhooks;

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Response, StatusCode};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use super::door::{set, Runtime};
use super::look;
use super::mcp::{wrong, Wrong};
use super::reach::Reach;
use super::send::Heard;
use super::service::now_ms;
use super::store::{Level, OutsideApp};
use super::tools::still_in;
use crate::server::AppState;

pub(super) use webhooks::{subscribe, unsubscribe};

pub(super) const EXTENSION: &str = "io.modelcontextprotocol/events";
const STREAM_KEY: &str = "io.modelcontextprotocol/subscriptionId";

const KEPT_MAX: usize = 1_000;
const PAGE: usize = 100;
/// Projects or chats one subscription may name.
const NAMED_MAX: usize = 50;
const POLL_AGAIN_MS: u64 = 15_000;

/// Streams an app may have open, and chats it may wait for, at once. Each holds a connection.
const AT_ONCE: usize = 4;
const HEARTBEAT_MS: u64 = 25_000;
/// How often a quiet stream looks whether its app is still let in.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
/// Shorter than a connection of the door lives, so a stream ends with a word.
const STREAM_LIVES: Duration = Duration::from_secs(14 * 60);

const WAITS_AT_MOST: u64 = 40;
/// An agent that shows no sign of work this long after a message has none to do.
const BEGINS_WITHIN_MS: i64 = 120_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum What {
    Finished,
    Failed,
    NeedsUser,
    Working,
}

const KINDS: [(What, &str, &str, &str); 4] = [
    (
        What::Finished,
        "chat.finished",
        "A chat finished",
        "The agent of a chat ended its turn: it is done, or it was stopped.",
    ),
    (
        What::Failed,
        "chat.failed",
        "A chat failed",
        "The agent of a chat stopped with an error.",
    ),
    (
        What::NeedsUser,
        "chat.needs_user",
        "A chat needs the user",
        "The agent of a chat waits for the user: for an answer, an approval or something else.",
    ),
    (
        What::Working,
        "chat.working",
        "A chat goes on",
        "The agent of a chat works again after it had finished or waited.",
    ),
];

#[derive(Clone, Debug)]
struct Happened {
    at_ms: i64,
    id: String,
    what: What,
    project: String,
    chat: String,
    waits_for: Option<&'static str>,
}

struct Kept {
    /// The log's clock: never goes back, and no two events have the same time.
    last_ms: i64,
    began_ms: i64,
    all: VecDeque<Happened>,
    /// The time of the newest event dropped, by project.
    dropped: HashMap<String, i64>,
}

/// The last events, in memory only.
pub(super) struct Log {
    kept: Mutex<Kept>,
    news: watch::Sender<()>,
    places: Mutex<HashMap<(String, &'static str), Arc<Semaphore>>>,
    hooks: webhooks::Hooks,
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Default for Log {
    fn default() -> Self {
        let now = now_ms();
        Self {
            kept: Mutex::new(Kept {
                last_ms: now,
                began_ms: now,
                all: VecDeque::new(),
                dropped: HashMap::new(),
            }),
            news: watch::Sender::new(()),
            places: Mutex::default(),
            hooks: webhooks::Hooks::default(),
        }
    }
}

/// What a subscription asks for.
#[derive(Clone, Debug)]
struct Wanted {
    what: What,
    projects: Vec<String>,
    /// `project:chat`.
    chats: Vec<String>,
    max_age_ms: Option<i64>,
}

impl Wanted {
    fn takes_project(&self, project: &str) -> bool {
        let named = |chat: &String| chat.split_once(':').is_some_and(|(own, _)| own == project);
        (self.projects.is_empty() || self.projects.iter().any(|own| own == project))
            && (self.chats.is_empty() || self.chats.iter().any(named))
    }

    fn takes(&self, event: &Happened) -> bool {
        let chat = format!("{}:{}", event.project, event.chat);
        event.what == self.what
            && self.takes_project(&event.project)
            && (self.chats.is_empty() || self.chats.contains(&chat))
    }
}

struct Page {
    /// Each with the position right after it.
    events: Vec<(i64, Value)>,
    cursor: i64,
    truncated: bool,
    more: bool,
}

impl Log {
    fn note(&self, what: What, project: &str, chat: &str, waits_for: Option<&'static str>) {
        if project.is_empty() || chat.is_empty() {
            return;
        }
        let mut kept = locked(&self.kept);
        kept.last_ms = now_ms().max(kept.last_ms + 1);
        let event = Happened {
            at_ms: kept.last_ms,
            id: format!("evt_{}", uuid::Uuid::new_v4().simple()),
            what,
            project: project.to_string(),
            chat: chat.to_string(),
            waits_for,
        };
        kept.all.push_back(event);
        if kept.all.len() > KEPT_MAX {
            if let Some(old) = kept.all.pop_front() {
                kept.dropped.insert(old.project, old.at_ms);
            }
        }
        drop(kept);
        self.news.send_replace(());
    }

    /// Streams, waits and webhooks look again: the user may have closed the door on their app.
    pub(super) fn wake(&self) {
        self.news.send_replace(());
    }

    /// The last thing that happened in `chat` (`project:chat`) after `since_ms`.
    fn last_since(&self, chat: &str, since_ms: i64) -> Option<What> {
        let (project, chat) = chat.split_once(':')?;
        let kept = locked(&self.kept);
        let mut later = (kept.all.iter().rev()).take_while(|event| event.at_ms > since_ms);
        later
            .find(|event| event.project == project && event.chat == chat)
            .map(|event| event.what)
    }

    /// One of an app's few places for `kind`, free again when dropped.
    fn place(&self, app_id: &str, kind: &'static str) -> Option<OwnedSemaphorePermit> {
        let mut places = locked(&self.places);
        let own = places
            .entry((app_id.to_string(), kind))
            .or_insert_with(|| Arc::new(Semaphore::new(AT_ONCE)));
        own.clone().try_acquire_owned().ok()
    }

    /// The events of `app` after `from`; from now on when there is none. Blocking.
    fn page(
        &self,
        state: &AppState,
        app: &OutsideApp,
        wanted: &Wanted,
        from: Option<i64>,
        max: usize,
    ) -> Result<Page, String> {
        let (now, truncated, found) = {
            let mut kept = locked(&self.kept);
            // What comes after this look gets a later time.
            kept.last_ms = now_ms().max(kept.last_ms);
            let now = kept.last_ms;
            let Some(from) = from else {
                return Ok(Page {
                    events: Vec::new(),
                    cursor: now,
                    truncated: false,
                    more: false,
                });
            };
            let floor = wanted.max_age_ms.map_or(i64::MIN, |age| now - age);
            let own = |project: &str| app.projects.allows(project) && wanted.takes_project(project);
            let mut lost = kept.dropped.iter();
            let truncated = from < kept.began_ms
                || from < floor
                || lost.any(|(project, at)| *at > from && own(project));
            let events = kept.all.iter().filter(|event| {
                event.at_ms > from.max(floor) && own(&event.project) && wanted.takes(event)
            });
            (now, truncated, events.cloned().collect::<Vec<_>>())
        };
        let mut page = Page {
            events: Vec::new(),
            cursor: now,
            truncated,
            more: false,
        };
        if !found.is_empty() {
            let reach = Reach::of(state, app)?;
            for event in found {
                // A chat out of reach, or deleted since.
                let Ok(row) = reach.chat(&format!("{}:{}", event.project, event.chat)) else {
                    continue;
                };
                if page.events.len() == max {
                    page.more = true;
                    page.cursor = page.events.last().map_or(now, |(at, _)| *at);
                    break;
                }
                let said = told(&reach, &event, &row);
                page.events.push((event.at_ms, said));
            }
        }
        Ok(page)
    }
}

fn name_of(what: What) -> &'static str {
    let kind = KINDS.iter().find(|kind| kind.0 == what);
    kind.map_or("", |kind| kind.1)
}

fn told(reach: &Reach<'_>, event: &Happened, row: &Value) -> Value {
    let at = chrono::DateTime::from_timestamp_millis(event.at_ms).unwrap_or_default();
    let mut data = json!({
        "chat": format!("{}:{}", event.project, event.chat),
        "title": row["title"].as_str().unwrap_or_default(),
        "project": event.project,
        "projectName": reach.project_name(&event.project).unwrap_or_default(),
    });
    if let Some(waits_for) = event.waits_for {
        data["waitsFor"] = json!(waits_for);
    }
    json!({
        "eventId": event.id,
        "name": name_of(event.what),
        "timestamp": at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "data": data,
    })
}

/// Called for every change of what a chat's agent does (`notification_feed/producer.rs`).
pub(crate) fn observe_activity(
    state: &AppState,
    previous: &str,
    next: &str,
    session: &Value,
    entered_attention: bool,
    bell: bool,
) {
    if crate::flow_agent::is_flow_chat(session) {
        return;
    }
    let mut waits_for = None;
    let what = if entered_attention {
        let now = crate::presentation::now_iso();
        let stands = crate::presentation::attention_state_with_local_lookups(session, &now, false);
        if stands["kind"] == "finished" {
            What::Finished
        } else if bell {
            return;
        } else {
            use crate::push::message::AlertKind;
            waits_for = Some(match crate::push::classify_needs_input(session) {
                AlertKind::Approval => "approval",
                AlertKind::Question => "question",
                _ => "something",
            });
            What::NeedsUser
        }
    } else if previous == "working" && next == "idle" {
        What::Finished
    } else if previous == "attention" && next == "working" {
        What::Working
    } else {
        return;
    };
    note(state, what, session, waits_for);
}

/// A chat's agent stopped with an error (`notification_feed/failure.rs`).
pub(crate) fn chat_failed(state: &AppState, session: &Value) {
    if !crate::flow_agent::is_flow_chat(session) {
        note(state, What::Failed, session, None);
    }
}

fn note(state: &AppState, what: What, session: &Value, waits_for: Option<&'static str>) {
    let id = |key: &str| session[key].as_str().unwrap_or_default();
    let log = &state.outside_apps.runtime.events;
    log.note(what, id("projectId"), id("sessionId"), waits_for);
}

fn invalid(message: impl Into<String>) -> Wrong {
    wrong(StatusCode::OK, -32602, message)
}

fn too_many(max: usize) -> Wrong {
    let mut wrong = wrong(StatusCode::OK, -32025, "ResourceExhausted");
    wrong.data = Some(json!({ "limit": "subscriptions", "max": max }));
    wrong
}

const NOT_ANY_MORE: &str = "The user doesn't let this app in any more.";

fn forbidden() -> Wrong {
    let mut wrong = wrong(StatusCode::OK, -32024, "Forbidden");
    wrong.data = Some(json!({ "reason": NOT_ANY_MORE }));
    wrong
}

/// The app as it is now, while it is let in and signed in.
fn still(runtime: &Runtime, app_id: &str) -> Result<OutsideApp, Wrong> {
    still_in(runtime, app_id, Level::Look)
        .ok()
        .filter(|app| app.is_signed_in(now_ms()))
        .ok_or_else(forbidden)
}

/// Whether the app still hears of `project`.
fn still_hears(runtime: &Runtime, app_id: &str, project: &str) -> bool {
    still(runtime, app_id).is_ok_and(|app| app.projects.allows(project))
}

pub(super) fn list() -> Value {
    let named = |what: &str| {
        json!({
            "type": "array",
            "items": { "type": "string" },
            "maxItems": NAMED_MAX,
            "description": what,
        })
    };
    let takes = json!({
        "type": "object",
        "properties": {
            "projects": named("Only these projects: ids from list_projects."),
            "chats": named("Only these chats: ids from list_chats."),
        },
        "additionalProperties": false,
    });
    let events = KINDS.iter().map(|(what, name, title, description)| {
        let mut gives = json!({
            "chat": { "type": "string", "description": "The chat's id." },
            "title": { "type": "string" },
            "project": { "type": "string", "description": "The project's id." },
            "projectName": { "type": "string" },
        });
        if *what == What::NeedsUser {
            gives["waitsFor"] =
                json!({ "type": "string", "enum": ["question", "approval", "something"] });
        }
        json!({
            "name": name,
            "title": title,
            "description": description,
            "delivery": ["poll", "push", "webhook"],
            "inputSchema": takes,
            "payloadSchema": { "type": "object", "properties": gives },
        })
    });
    json!({ "events": events.collect::<Vec<_>>() })
}

fn names(arguments: &Value, key: &str) -> Result<Vec<String>, Wrong> {
    let given = match &arguments[key] {
        Value::Null => return Ok(Vec::new()),
        Value::Array(given) => given,
        _ => return Err(invalid(format!("{key} has to be a list."))),
    };
    if given.len() > NAMED_MAX {
        return Err(invalid(format!("{key} may name {NAMED_MAX} at most.")));
    }
    let named = given.iter().map(|name| name.as_str().map(str::to_string));
    named
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| invalid(format!("{key} has to be a list of ids.")))
}

fn cursor(params: &Value) -> Result<Option<i64>, Wrong> {
    match &params["cursor"] {
        Value::Null => Ok(None),
        Value::String(given) => match given.parse::<i64>() {
            Ok(at) if at >= 0 => Ok(Some(at)),
            _ => Err(invalid("cursor isn't one of Ghostex's.")),
        },
        _ => Err(invalid("cursor isn't one of Ghostex's.")),
    }
}

/// What the request asks for, when everything it names is within the app's reach.
async fn wanted(state: &Arc<AppState>, app: &OutsideApp, params: &Value) -> Result<Wanted, Wrong> {
    let name = params["name"].as_str().unwrap_or_default();
    let Some(kind) = KINDS.iter().find(|kind| kind.1 == name) else {
        let mut unknown = wrong(StatusCode::OK, -32023, "NotFound");
        unknown.data = Some(json!({ "kind": "event" }));
        return Err(unknown);
    };
    let arguments = &params["arguments"];
    if let Some(given) = arguments.as_object() {
        if given.keys().any(|key| key != "projects" && key != "chats") {
            return Err(invalid("Only projects and chats can be named."));
        }
    } else if !arguments.is_null() {
        return Err(invalid("arguments has to be an object."));
    }
    let wanted = Wanted {
        what: kind.0,
        projects: names(arguments, "projects")?,
        chats: names(arguments, "chats")?,
        max_age_ms: params["maxAgeMs"]
            .as_u64()
            .map(|age| age.min(i64::from(u32::MAX) as u64) as i64),
    };
    if wanted.projects.is_empty() && wanted.chats.is_empty() {
        return Ok(wanted);
    }
    let (state, app) = (state.clone(), app.clone());
    let checked = move || {
        let reach = Reach::of(&state, &app)?;
        if (wanted.projects.iter()).any(|id| reach.project(id).is_none()) {
            return Err(super::reach::NO_PROJECT.to_string());
        }
        for chat in &wanted.chats {
            reach.chat(chat)?;
        }
        Ok(wanted)
    };
    tokio::task::spawn_blocking(checked)
        .await
        .unwrap_or_else(|_| Err("Try again.".into()))
        .map_err(invalid)
}

/// The page as the app may have it once it is read: the user may have closed the door on the app, or
/// taken a project away, while it was.
async fn page(
    runtime: &Arc<Runtime>,
    state: &Arc<AppState>,
    mut app: OutsideApp,
    wanted: &Wanted,
    from: Option<i64>,
    max: usize,
) -> Result<Page, Wrong> {
    loop {
        let (log, state, wanted) = (runtime.clone(), state.clone(), wanted.clone());
        let reader = app.clone();
        let read = move || {
            #[cfg(test)]
            log.begins_to_read();
            log.events.page(&state, &reader, &wanted, from, max)
        };
        let read = tokio::task::spawn_blocking(read).await;
        let now = still(runtime, &app.id)?;
        if now.projects == app.projects {
            return read
                .unwrap_or_else(|_| Err("Try again.".into()))
                .map_err(|message| wrong(StatusCode::OK, -32603, message));
        }
        app = now;
    }
}

fn working_in(runtime: &Runtime) -> Result<Arc<AppState>, Wrong> {
    let stopping = || wrong(StatusCode::OK, -32603, "Ghostex is stopping. Try again.");
    runtime.state().ok_or_else(stopping)
}

/// `events/poll`.
pub(super) async fn poll(
    runtime: &Arc<Runtime>,
    app: &OutsideApp,
    params: &Value,
) -> Result<Value, Wrong> {
    let app = still(runtime, &app.id)?;
    let state = working_in(runtime)?;
    let from = cursor(params)?;
    let wanted = wanted(&state, &app, params).await?;
    let asked = params["maxEvents"].as_u64();
    let max = asked.map_or(PAGE, |max| (max.min(KEPT_MAX as u64) as usize).max(1));
    let page = page(runtime, &state, app, &wanted, from, max).await?;
    let events: Vec<Value> = page.events.into_iter().map(|(_, event)| event).collect();
    Ok(json!({
        "events": events,
        "cursor": page.cursor.to_string(),
        "truncated": page.truncated,
        "hasMore": page.more,
        "nextPollMs": POLL_AGAIN_MS,
    }))
}

/// One subscription's stream, as its task writes it.
struct Stream {
    runtime: Arc<Runtime>,
    app_id: String,
    wanted: Wanted,
    /// The request's id, which every message carries.
    id: Value,
    heartbeat: Duration,
    out: mpsc::Sender<Line>,
}

/// One message on its way to the app, and the project an event in it is about.
struct Line {
    project: Option<String>,
    text: String,
}

impl Stream {
    /// False once nobody reads any more.
    async fn say(&self, message: Value) -> bool {
        let project = message["params"]["data"]["project"].as_str();
        let line = Line {
            project: project.map(str::to_string),
            text: format!("data: {message}\n\n"),
        };
        self.out.send(line).await.is_ok()
    }

    async fn tell(&self, method: &str, mut params: Value) -> bool {
        params["_meta"] = json!({ STREAM_KEY: self.id });
        let method = format!("notifications/events/{method}");
        self.say(json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .await
    }

    async fn active(&self, cursor: i64, truncated: bool) -> bool {
        let granted = self.heartbeat.as_millis() as u64;
        let params = json!({
            "cursor": cursor.to_string(),
            "truncated": truncated,
            "heartbeatMs": granted,
        });
        self.tell("active", params).await
    }

    async fn over(&self) {
        let result = json!({ "resultType": "complete", "_meta": { STREAM_KEY: self.id } });
        self.say(json!({ "jsonrpc": "2.0", "id": self.id, "result": result }))
            .await;
    }

    async fn shut_out(&self) {
        let error =
            json!({ "code": -32024, "message": "Forbidden", "data": { "reason": NOT_ANY_MORE } });
        if self.tell("terminated", json!({ "error": error })).await {
            self.over().await;
        }
    }

    async fn run(self, first: Page) {
        let mut news = self.runtime.events.news.subscribe();
        let ends = Instant::now() + STREAM_LIVES;
        if !self.active(first.cursor, first.truncated).await {
            return;
        }
        let (mut page, mut spoke) = (first, Instant::now());
        page.truncated = false;
        loop {
            if page.truncated && !self.active(page.cursor, true).await {
                return;
            }
            for (at, mut event) in std::mem::take(&mut page.events) {
                // The user may have closed the door on this app since the page was read.
                if still(&self.runtime, &self.app_id).is_err() {
                    break;
                }
                event["cursor"] = json!(at.to_string());
                if !self.tell("event", event).await {
                    return;
                }
                spoke = Instant::now();
            }
            if !page.more {
                if spoke.elapsed() >= self.heartbeat {
                    let params = json!({ "cursor": page.cursor.to_string() });
                    if !self.tell("heartbeat", params).await {
                        return;
                    }
                    spoke = Instant::now();
                }
                let until = Instant::now() + LOOK_AGAIN.min(self.heartbeat);
                tokio::select! {
                    _ = self.out.closed() => return,
                    _ = news.changed() => {}
                    _ = tokio::time::sleep_until(until) => {}
                }
            }
            if Instant::now() >= ends {
                return self.over().await;
            }
            let (Ok(app), Ok(state)) = (
                still(&self.runtime, &self.app_id),
                working_in(&self.runtime),
            ) else {
                return self.shut_out().await;
            };
            let from = page.cursor;
            let read = self::page(&self.runtime, &state, app, &self.wanted, Some(from), PAGE);
            match read.await {
                Ok(next) => page = next,
                Err(_) if still(&self.runtime, &self.app_id).is_err() => {
                    return self.shut_out().await;
                }
                Err(wrong) => {
                    let error = json!({ "code": wrong.code, "message": wrong.message });
                    if !self.tell("error", json!({ "error": error })).await {
                        return;
                    }
                    tokio::time::sleep(LOOK_AGAIN).await;
                }
            }
        }
    }
}

/// `events/stream`: a stream of its own for each subscription, until the app or the user ends it.
pub(super) async fn stream(
    runtime: &Arc<Runtime>,
    app: &OutsideApp,
    id: &Value,
    params: &Value,
) -> Result<Response<Body>, Wrong> {
    let app = still(runtime, &app.id)?;
    let state = working_in(runtime)?;
    let from = cursor(params)?;
    let wanted = wanted(&state, &app, params).await?;
    let place = runtime.events.place(&app.id, "streams");
    let place = place.ok_or_else(|| too_many(AT_ONCE))?;
    let app_id = app.id.clone();
    let first = page(runtime, &state, app, &wanted, from, PAGE).await?;
    let asked = params["heartbeatMs"].as_u64().unwrap_or(HEARTBEAT_MS);
    let (out, read) = mpsc::channel(16);
    let stream = Stream {
        runtime: runtime.clone(),
        app_id: app_id.clone(),
        wanted: Wanted {
            // It bounds where a stream begins, not what comes later.
            max_age_ms: None,
            ..wanted
        },
        id: id.clone(),
        heartbeat: Duration::from_millis(asked.clamp(5_000, 30_000)),
        out,
    };
    tokio::spawn(async move {
        let _place = place;
        stream.run(first).await;
    });
    // An app that reads slowly lets lines wait here, so each event is looked at as it leaves.
    let from = (read, runtime.clone(), app_id);
    let read = futures_util::stream::unfold(from, |(mut read, runtime, app_id)| async {
        loop {
            let Line { project, text } = read.recv().await?;
            if project.is_none_or(|project| still_hears(&runtime, &app_id, &project)) {
                return Some((Ok::<_, Infallible>(text), (read, runtime, app_id)));
            }
        }
    });
    let mut response = Response::new(Body::from_stream(read));
    set(&mut response, "content-type", "text/event-stream");
    set(&mut response, "cache-control", "no-store");
    set(&mut response, "x-accel-buffering", "no");
    set(&mut response, "x-content-type-options", "nosniff");
    Ok(response)
}

/// How a chat stands now, and whether something waits for the user there. Blocking.
fn stands(state: &AppState, app: &OutsideApp, chat: &str) -> Result<(Value, bool), String> {
    let row = Reach::of(state, app)?.chat(chat)?;
    let id = |key: &str| row[key].as_str().unwrap_or_default();
    let open = crate::voice_agent::open_chats(state)?.into_iter();
    let mut own = open
        .filter(|open| open.project_id == id("projectId") && open.session_id == id("sessionId"));
    Ok(own.next().map_or_else(
        || {
            (
                json!({ "chat": chat, "title": row["title"], "state": "closed" }),
                true,
            )
        },
        |open| (open.said, open.waits_on_user),
    ))
}

/// Whether what an app waits for is over.
fn is_over(
    log: &Log,
    chat: &str,
    working: bool,
    waits_on_user: bool,
    about: Option<&Heard>,
) -> bool {
    let Some(about) = about else {
        // Nothing of its own there: the chat as it stands.
        return waits_on_user || !working;
    };
    let Some(sent_ms) = about.sent_ms else {
        return !about.waits;
    };
    match log.last_since(chat, sent_ms) {
        // An older question of the chat says nothing about this turn, so it doesn't count here.
        Some(What::Finished | What::Failed | What::NeedsUser) => true,
        Some(What::Working) => false,
        None => !working && now_ms() - sent_ms > BEGINS_WITHIN_MS,
    }
}

/// The tool `wait_for_chat`: answers when the turn that the app's message began is over or needs
/// the user. Without a message of its own there, when the chat isn't working.
///
/// CDXC:OutsideApps 2026-12-30 DECISION: the security review: it takes the message, because a chat
/// that isn't working yet looks the same as one that is done, and the app would be told it is over
/// before the turn has begun. So the event log after the message decides, not how the chat looks.
pub(super) async fn wait_for_chat(
    state: &Arc<AppState>,
    app: &OutsideApp,
    arguments: &Value,
) -> Result<Value, String> {
    let runtime = &state.outside_apps.runtime;
    let place = runtime.events.place(&app.id, "waits");
    let _place = place.ok_or("You wait for several chats already. Let one of those end first.")?;
    let message = look::text(arguments, "message");
    let heard = |chat: &str| super::send::heard(&runtime.messages, &app.id, message, chat);
    let chat = match (look::text(arguments, "chat"), message) {
        (Some(chat), None) => chat.to_string(),
        (asked, Some(_)) => {
            let own = heard("").ok_or(super::send::NO_MESSAGE)?;
            if asked.is_some_and(|asked| asked != own.chat) {
                return Err("This message went to another chat.".into());
            }
            own.chat
        }
        (None, None) => return Err("Name the message or the chat.".into()),
    };
    let seconds = arguments["seconds"].as_u64().unwrap_or(WAITS_AT_MOST);
    let ends = Instant::now() + Duration::from_secs(seconds.clamp(1, WAITS_AT_MOST));
    let mut news = runtime.events.news.subscribe();
    loop {
        let now = still_in(runtime, &app.id, Level::Look)?;
        news.borrow_and_update();
        // Before the look at the chat, so a turn that begins meanwhile isn't missed.
        let about = heard(&chat);
        let (known, own) = (state.clone(), chat.clone());
        let turn = runtime.turn_to_look(&app.id).lock_owned().await;
        let looked = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            stands(&known, &now, &own)
        });
        let (mut said, waits) = looked.await.map_err(|_| "Try again.")??;
        let working = said["state"] == "working";
        let over = is_over(&runtime.events, &chat, working, waits, about.as_ref());
        if over || Instant::now() >= ends {
            // The user may have taken something away since the look.
            let now = still_in(runtime, &app.id, Level::Look)?;
            let project = chat.split_once(':').map_or("", |(project, _)| project);
            if !now.projects.allows(project) {
                return Err(super::reach::NO_CHAT.into());
            }
            said["over"] = json!(over);
            if let Some(about) = about {
                said["message"] = about.said;
            }
            return Ok(said);
        }
        let pause = if about.is_some_and(|about| about.waits) {
            Duration::from_secs(1)
        } else {
            LOOK_AGAIN
        };
        let until = ends.min(Instant::now() + pause);
        tokio::select! {
            _ = news.changed() => {}
            _ = tokio::time::sleep_until(until) => {}
        }
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
pub(super) mod tests;
