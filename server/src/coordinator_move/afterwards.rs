//! A copy that lost against the one the user started meanwhile, because its computer was away and
//! went on working (ledger.rs `overrule`). It stops first; then it hands over what it was told and
//! did since it came to be, until the other one has it:
//! - one message that names it: what it was told and by whom, what it answered, its notes, work
//!   and asks,
//! - the workers it started, which report to the other one from then on,
//! - what still waits in its queue and its box, as it is, but not what came with the move: the
//!   other one had that itself.
//!
//! Then its chat closes, as after any move.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! Nothing of it is merged into the other one's goal, notes or work. Both may have changed the same
//! line, and only the coordinator can say which one is right: it reads what happened. Who said a
//! thing is named before its words, because a yes counts only from the user: theirs is what
//! gxserver recorded as theirs when it was sent (session_chat_send/sender_mark.rs), never what
//! merely reads like it.

use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use ghostex_gx_chat_core::session::appended_notes::{
    without_added_notes, SYSTEM_CLOSE, SYSTEM_OPEN,
};
use ghostex_gx_chat_core::transcript::agent_message::parse_inter_agent_message;

use super::durable::{self, Step};
use super::leaving::{self, Late};
use super::ledger::{self, Lineage, Place};
use super::workers::{self, Worker};
use super::{internal, parcel, refuse, Key, Result, Shown};
use crate::coordinators::{self, MessageSender};
use crate::domain::DomainRepository;
use crate::joined_chat::switch;
use crate::server::{read_session_text, AppState};
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use crate::session_chat_native_watch;
use crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_SENDING;
use crate::session_needs_you::NeedsYouRecord;

/// One per copy that was put to sleep, named after it.
const LEFT: &str = "coordinatorMoveLeft:";
/// What came into the queue and the box here with one move, by message: a hash of its words.
const CAME: &str = "coordinatorMoveCame:";
/// What was in the box, among those.
const TYPED: &str = "typed";
/// The message that names what it did, among its messages.
const NAMED: &str = "between";
/// How much of one thing that was said comes along, and how many of them: the newest.
const SAID_CHARS: usize = 800;
const SAID_COUNT: usize = 40;

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Left {
    project_id: String,
    session_id: String,
    /// The chat of the copy that goes on.
    to: Value,
    /// When this copy began, as its rows write times.
    since: String,
    until: String,
    workers: Vec<Worker>,
    /// The messages the other copy has.
    brought: Vec<String>,
    /// Its chat is closed here, the last thing to do.
    closed: bool,
}

impl Left {
    fn key(&self) -> Key {
        (self.project_id.clone(), self.session_id.clone())
    }

    fn has_brought(&self, id: &str) -> bool {
        self.brought.iter().any(|brought| brought == id)
    }

    fn write(&self, db: &Connection, id: &str) -> Result<()> {
        coordinators::write_metadata(db, &format!("{LEFT}{id}"), &json!(self))
    }

    /// Its open workers since it began, and those are the other copy's now.
    fn take_workers(
        &mut self,
        db: &Connection,
        server_id: &str,
        shown: &HashMap<Key, Shown>,
        only_new: bool,
    ) -> Result<()> {
        let key = self.key();
        for worker in workers::read(db, server_id, &key, shown)? {
            let known = self
                .workers
                .iter()
                .any(|known| name(known) == name(&worker));
            if worker.is_open() && !known && (!only_new || worker.began_after(&self.since)) {
                self.workers.push(worker);
            }
        }
        workers::let_go(db, server_id, &key, &Place::of(&self.to))
    }
}

fn name(worker: &Worker) -> String {
    let place = (&worker.server_id, &worker.project_id, &worker.session_id);
    crate::ids::create_global_session_ref(place.0, place.1, place.2)
}

/// Remembers the messages `came` (id and words) that were put into the queue here with the move
/// `move_id`, and what was put into the box. The computer they are from had them itself, and may
/// have sent them since.
pub(super) fn note_came(
    db: &Connection,
    move_id: &str,
    came: &[(String, String)],
    typed: Option<&str>,
) -> Result<()> {
    let typed = typed.map(|text| (TYPED.to_string(), text.to_string()));
    if came.is_empty() && typed.is_none() {
        return Ok(());
    }
    let row = format!("{CAME}{move_id}");
    let mut all = coordinators::read_metadata(db, &row)?;
    for (id, text) in came.iter().cloned().chain(typed) {
        all[id] = json!(parcel::hash(text.as_bytes()));
    }
    coordinators::write_metadata(db, &row, &all)
}

/// In the write that puts the copy in the chat `key` to sleep: writes down what it leaves and lets
/// its workers go. `shown` is what those here show.
pub(super) fn keep(
    step: &Step<'_>,
    server_id: &str,
    key: &Key,
    to: &Place,
    shown: &HashMap<Key, Shown>,
) -> Result<()> {
    let (_, session) = parcel::row(step, server_id, key)?;
    if !Lineage::is_live(step, key)? {
        // Its workers since the first time are written down before they are let go too.
        return match of_chat(step, key)? {
            Some(id) => take_the_rest(step, server_id, &id, shown),
            None => workers::let_go(step, server_id, key, to),
        };
    }
    let id = Lineage::here(step, server_id, key)?.id;
    let since = match ledger::find(step, &id)? {
        Some(row) => row.updated_at,
        // It never moved itself: all of it is its own.
        None => read_session_text(&session, "createdAt").unwrap_or_else(coordinators::now_iso),
    };
    let mut left = Left {
        project_id: key.0.clone(),
        session_id: key.1.clone(),
        to: to.to_value(),
        since,
        until: coordinators::now_iso(),
        ..Left::default()
    };
    left.take_workers(step, server_id, shown, true)?;
    left.write(step, &id)
}

pub(super) fn of(db: &Connection, id: &str) -> Result<Option<Left>> {
    let left = coordinators::read_metadata(db, &format!("{LEFT}{id}"))?;
    match left["sessionId"].is_string() {
        true => serde_json::from_value(left).map(Some).map_err(internal),
        false => Ok(None),
    }
}

/// The name of the copy in the chat `key` that was put to sleep.
fn of_chat(db: &Connection, key: &Key) -> Result<Option<String>> {
    for id in all(db)? {
        if of(db, &id)?.is_some_and(|left| left.key() == *key) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn all(db: &Connection) -> Result<Vec<String>> {
    let mut statement = db
        .prepare_cached("SELECT key FROM metadata WHERE key LIKE ?1 ORDER BY key")
        .map_err(internal)?;
    let names = statement
        .query_map([format!("{LEFT}%")], |row| row.get::<_, String>(0))
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    let ids = names.iter().filter_map(|name| name.strip_prefix(LEFT));
    Ok(ids.map(str::to_string).collect())
}

/// The copies here that still have something to hand over or aren't closed yet, and to which
/// computer. One that was done may have something again, such as a worker that was only just being
/// made.
pub(super) fn waiting(db: &Connection, server_id: &str) -> Result<Vec<Value>> {
    let mut waiting = Vec::new();
    for id in all(db)? {
        let Some(left) = of(db, &id)? else {
            continue;
        };
        let to_close = !left.closed && is_there(db, server_id, &left)?;
        if to_close || has_more(db, server_id, &id, &left)? {
            waiting.push(json!({ "id": id, "other": left.to }));
        }
    }
    Ok(waiting)
}

/// Its chat, which the user may have deleted.
fn is_there(db: &Connection, server_id: &str, left: &Left) -> Result<bool> {
    let session =
        DomainRepository::new(db, server_id).get_session(&left.project_id, &left.session_id)?;
    Ok(session.is_some())
}

fn has_more(db: &Connection, server_id: &str, id: &str, left: &Left) -> Result<bool> {
    if !is_there(db, server_id, left)? {
        return Ok(false);
    }
    let key = left.key();
    let not_named = !left.has_brought(NAMED);
    if not_named || (left.workers.iter()).any(|worker| !left.has_brought(&message_of(worker))) {
        return Ok(true);
    }
    let since = workers::read(db, server_id, &key, &HashMap::new())?;
    if since.iter().any(Worker::is_open) {
        return Ok(true);
    }
    // One that nobody knows yet whether it was sent is still to come.
    Ok(still_here(db, server_id, id, &key).map_or(true, |late| {
        late.iter().any(|late| !left.has_brought(&late.id))
    }))
}

/// Before the copy `id` hands over: its agent is gone, so nothing it does comes after that, and
/// the workers it started since it was put to sleep are written down too. Putting it to sleep may
/// have failed the first time. Nothing to do for a move that isn't such a copy.
pub(super) async fn stop(state: &Arc<AppState>, id: &str) -> Result<()> {
    let (worker, wanted) = (state.clone(), id.to_string());
    let left = switch::blocking(move || of(&*switch::open(&worker)?, &wanted)).await?;
    let Some(left) = left else {
        return Ok(());
    };
    let key = left.key();
    if !left.closed {
        let _ = switch::lifecycle(state, "/api/sleepSession", &key.0, &key.1).await;
    }
    let (worker, wanted) = (state.clone(), id.to_string());
    switch::blocking(move || {
        let db = switch::open(&worker)?;
        let (_, session) = parcel::row(&db, &worker.metadata.server_id, &key)?;
        if !crate::zmx::proven_stopped(&crate::zmx::provider_zmx_session_name(&session)?) {
            return Err(refuse("Its agent is still running here."));
        }
        put_back(&worker, &db, &wanted, &session)
    })
    .await?;
    let shown = leaving::shown_by_workers(state, &left.key()).await?;
    let (worker, id) = (state.clone(), id.to_string());
    switch::blocking(move || {
        durable::write(&*switch::open(&worker)?, |step| {
            let server_id = worker.metadata.server_id.as_str();
            take_the_rest(step, server_id, &id, &shown)
        })
    })
    .await
}

/// What the agent of the copy `id`, which is gone, was given in its last moment and never recorded
/// waits in its queue again, so the other copy gets it. Not what came with the move: the other one
/// had that itself.
pub(super) fn put_back(state: &AppState, db: &Connection, id: &str, session: &Value) -> Result<()> {
    let came = coordinators::read_metadata(db, &format!("{CAME}{id}"))?;
    let is_in = |text: &str| {
        let words = json!(parcel::hash(text.as_bytes()));
        came.as_object()
            .is_some_and(|came| came.values().any(|came| *came == words))
    };
    // It is followed as it was sent, with Ghostex's notes under it.
    let had = |text: &str| is_in(text) || is_in(&without_added_notes(text));
    let paused = leaving::was_stopped_by_user(session);
    session_chat_native_watch::put_back(state, db, session, paused, had, || true).map(|_| ())
}

/// The workers that were linked to the copy `id` after it was put to sleep.
pub(super) fn take_the_rest(
    step: &Step<'_>,
    server_id: &str,
    id: &str,
    shown: &HashMap<Key, Shown>,
) -> Result<()> {
    let Some(mut left) = of(step, id)? else {
        return Ok(());
    };
    left.take_workers(step, server_id, shown, false)?;
    left.write(step, id)
}

/// The other copy has the messages `mail`. Answers whether that is all of it, and then the chat
/// here closes, as after any move. One that only slept looked like a second coordinator: what the
/// user wrote to it was passed on to the other one, but its own chat said "Not sent" after a while
/// and offered to send it again.
pub(super) async fn finish(state: &Arc<AppState>, id: String, mail: Vec<String>) -> Result<bool> {
    let (worker, wanted) = (state.clone(), id.clone());
    let (all, to_close) = switch::blocking(move || {
        let db = switch::open(&worker)?;
        let server_id = worker.metadata.server_id.as_str();
        if !told(&worker, &db, &wanted, &mail)? {
            return Ok((false, None));
        }
        Ok((
            true,
            match of(&db, &wanted)? {
                Some(left) if !left.closed && is_there(&db, server_id, &left)? => Some(left.key()),
                _ => None,
            },
        ))
    })
    .await?;
    let Some(key) = to_close else {
        return Ok(all);
    };
    leaving::close_row(state, &key).await?;
    let worker = state.clone();
    switch::blocking(move || note_closed(&*switch::open(&worker)?, &id)).await?;
    Ok(true)
}

/// The chat of the copy `id` is closed, so nothing is left to do for it.
pub(super) fn note_closed(db: &Connection, id: &str) -> Result<()> {
    durable::write(db, |step| {
        let Some(mut left) = of(step, id)? else {
            return Ok(());
        };
        left.closed = true;
        left.write(step, id)
    })
}

/// Whether the messages `mail` are all of it: a message or a worker may have come since. When they
/// are, its row lets go of everything (`leaving::gone`).
pub(super) fn told(state: &AppState, db: &Connection, id: &str, mail: &[String]) -> Result<bool> {
    let server_id = state.metadata.server_id.as_str();
    durable::write(db, |step| {
        let Some(mut left) = of(step, id)? else {
            return Ok(true);
        };
        for brought in mail {
            if !left.has_brought(brought) {
                left.brought.push(brought.clone());
            }
        }
        left.write(step, id)?;
        if has_more(step, server_id, id, &left)? {
            return Ok(false);
        }
        let key = left.key();
        if let Some(row) = ledger::not_here(step, &key)? {
            if is_there(step, server_id, &left)? {
                leaving::gone(state, step, &key, &row.id, &row.other)?;
            }
        }
        Ok(true)
    })
}

/// What the copy hands over and the other one doesn't have yet, in the form of late messages
/// (arriving.rs `deliver`).
pub(super) fn messages(
    state: &AppState,
    db: &Connection,
    id: &str,
    left: &Left,
) -> Result<Vec<Value>> {
    let key = left.key();
    let (_, session) = parcel::row(db, &state.metadata.server_id, &key)?;
    let mut messages = Vec::new();
    if !left.has_brought(NAMED) {
        let text = named(state, db, &key, &session, left)?;
        messages.push(json!({ "id": NAMED, "text": text, "images": [] }));
    }
    for worker in &left.workers {
        messages.push(json!({
            "id": message_of(worker), "text": "", "images": [], "workers": [worker],
        }));
    }
    messages.retain(|message| !left.has_brought(message["id"].as_str().unwrap_or_default()));
    let late = still_here(db, &state.metadata.server_id, id, &key)?;
    let late = late.into_iter().filter(|late| !left.has_brought(&late.id));
    messages.extend(late.map(Late::carried));
    Ok(messages)
}

fn message_of(worker: &Worker) -> String {
    format!("worker:{}", name(worker))
}

/// What waits in the queue and the box of the copy `id`, but what it was given with its move and
/// never changed: the other copy had that itself, and may have sent it since.
fn still_here(db: &Connection, server_id: &str, id: &str, key: &Key) -> Result<Vec<Late>> {
    let queue = crate::session_chat_queue::read_snapshot(db, &key.0, &key.1)?.queue;
    if (queue.iter()).any(|prompt| prompt.state == SESSION_CHAT_QUEUE_STATE_SENDING) {
        // Nobody knows yet whether its agent has that one.
        return Err(refuse("A message is still on its way to it here."));
    }
    // Cut off by a restart: its agent may have it already.
    let unsure = queue.iter().filter(|prompt| prompt.after_restart);
    let unsure: Vec<(&str, &str)> = unsure
        .map(|prompt| (prompt.id.as_str(), prompt.text.trim()))
        .collect();
    let came = coordinators::read_metadata(db, &format!("{CAME}{id}"))?;
    let mut waiting = leaving::waiting(db, key, &[], None)?;
    waiting.retain(|late| {
        let name = match late.is_typed() {
            true => TYPED,
            false => late.id.as_str(),
        };
        came.get(name) != Some(&json!(parcel::hash(late.text.as_bytes())))
    });
    if !unsure.is_empty() {
        let (_, session) = parcel::row(db, server_id, key)?;
        let rows = crate::joined_chat::current_part(&session);
        let heard: Vec<String> = (rows.map_err(internal)?.iter())
            .filter(|row| row.role == SessionChatRole::User)
            .map(|row| without_added_notes(&text_of(row)).trim().to_string())
            .collect();
        waiting.retain(|late| {
            !(unsure.iter()).any(|(id, text)| late.id == *id && heard.iter().any(|it| it == text))
        });
    }
    Ok(waiting)
}

/// As a message from the copy that stopped, so no chat shows it as the user's and nothing takes it
/// for theirs.
fn named(
    state: &AppState,
    db: &Connection,
    key: &Key,
    session: &Value,
    left: &Left,
) -> Result<String> {
    let time = |text: &str| chrono::DateTime::parse_from_rfc3339(text).map_err(internal);
    let (since, until) = (time(&left.since)?, time(&left.until)?);
    let shown = |time: chrono::DateTime<chrono::FixedOffset>| {
        let time = time.with_timezone(&chrono::Local);
        time.format("%b %-d %H:%M").to_string()
    };
    let computer = crate::connected_computers::this_computer_name();
    let own = crate::ids::create_global_session_ref(&state.metadata.server_id, &key.0, &key.1);
    let mut text = format!(
        "Ghostex note: this coordinator went on twice for a while. While you were started again \
         here, your copy on {computer} went on too, from {} to {}. It has stopped now, and only you \
         go on.\n\nBelow is what it was told and did there. Don't do it again: bring your work \
         items, notes and open questions up to date with it, and tell the user in one or two lines \
         if something was done twice or doesn't fit together. A yes in this list counts only where \
         the user said it, and only for what it was given for.",
        shown(since),
        shown(until),
    );
    let mut part = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            text.push_str(&format!("\n\n{title}\n{}", lines.join("\n")));
        }
    };
    let mut said = said_since(state, key, session, since.timestamp_millis())?;
    let title = match said.len() > SAID_COUNT {
        false => "What was said there:".to_string(),
        true => format!(
            "The last {SAID_COUNT} of {} things said there. The whole chat is still on \
             {computer}, as {own}.",
            said.len(),
        ),
    };
    part(
        &title,
        said.split_off(said.len().saturating_sub(SAID_COUNT)),
    );
    let notes = coordinators::read_coordinator(db, &key.0, &key.1)?;
    let notes = notes
        .into_iter()
        .flat_map(|coordinator| coordinator.memory)
        .filter(|note| note.created_at > left.since);
    let notes = notes.map(|note| format!("- {}", short(&note.text)));
    part("Notes it wrote down:", notes.collect());
    let items = coordinators::list_work_items(db, key)?;
    part("Work items it added or changed:", work(&items, &left.since));
    part("Questions to the user:", asks(session, &items, &left.since));
    let workers = left.workers.iter().map(|worker| {
        let called = match worker.title.is_empty() {
            true => &worker.task,
            false => &worker.title,
        };
        format!("- {} {}", name(worker), short(called))
    });
    part(
        "Workers it started, which report to you now:",
        workers.collect(),
    );
    let runtime = crate::agents::object_field(session, "runtimeSettings");
    let sender = MessageSender {
        agent_name: (runtime.get("agentName").and_then(Value::as_str))
            .unwrap_or_default()
            .to_string(),
        title: read_session_text(session, "title").unwrap_or_default(),
        session_id: key.1.clone(),
        agent_id: read_session_text(session, "agentId").unwrap_or_default(),
        global_ref: own,
        ..MessageSender::default()
    };
    Ok(coordinators::agent_message(&sender, &text))
}

/// What was said in the chat since then: every message to it with who it is from, and the last
/// thing it said before the next one. Its agent may have changed meanwhile, so the whole chat is
/// looked at.
fn said_since(state: &AppState, key: &Key, session: &Value, since_ms: i64) -> Result<Vec<String>> {
    let Some((agent, path)) = crate::joined_chat::current_transcript(session) else {
        return Ok(Vec::new());
    };
    // Only the words are used; a picture still leaves its place.
    let skip = crate::session_chat::DecodePictures::Skip;
    let mut rows =
        crate::joined_chat::rows_with_pictures(agent, &path, true, skip).map_err(internal)?;
    let first = rows
        .iter()
        .position(|row| row.timestamp.is_some_and(|time| time >= since_ms));
    let rows = match first {
        Some(first) => rows.split_off(first),
        // An agent that writes no times: what it has is from after the move.
        None => {
            let part = crate::joined_chat::current_part(session).map_err(internal)?;
            part.into_iter()
                .filter(|row| row.timestamp.is_none())
                .collect()
        }
    };
    let is_users = |words: &str| {
        crate::session_chat_send::sender_mark::is_user_send(&state.paths, &key.0, &key.1, words)
    };
    let mut said: Vec<(SessionChatRole, String)> = Vec::new();
    for row in &rows {
        let text = text_of(row);
        let picture = |block: &SessionChatBlock| matches!(block, SessionChatBlock::ImageRef { .. });
        let line = match row.role {
            SessionChatRole::User => match came(&text, row.blocks.iter().any(picture), is_users) {
                Some(line) => line,
                None => continue,
            },
            SessionChatRole::Assistant if !text.trim().is_empty() => {
                said.pop_if(|(role, _)| *role == SessionChatRole::Assistant);
                format!("- It answered: {}", short(&text))
            }
            _ => continue,
        };
        said.push((row.role, line));
    }
    Ok(said.into_iter().map(|(_, line)| line).collect())
}

/// One message to it: its words, and that a picture came with it or was all of it. The picture
/// doesn't come along, and nobody can open that chat again to see it.
pub(super) fn came(text: &str, picture: bool, is_users: impl Fn(&str) -> bool) -> Option<String> {
    match (text.trim().is_empty(), picture) {
        (true, false) => None,
        (true, true) => Some("- It was sent a picture without words. It didn't come along: ask for it if you need it".into()),
        (false, false) => Some(heard(text, is_users)),
        (false, true) => Some(format!(
            "{} (with a picture that didn't come along: ask for it if you need it)",
            heard(text, is_users)
        )),
    }
}

/// The words of one message to it, with who it is from. That is looked for in the whole message,
/// before it is cut: an agent's name stands at its end.
pub(super) fn heard(text: &str, is_users: impl Fn(&str) -> bool) -> String {
    let words = without_added_notes(text);
    let words = words.trim();
    if words.is_empty() {
        let note = text.replace(SYSTEM_OPEN, "").replace(SYSTEM_CLOSE, "");
        return format!("- Ghostex noted: {}", short(&note));
    }
    if let Some(parts) = coordinators::split_agent_message(words) {
        let from = short(parts.reply_to);
        return format!("- {from} (another agent) said: {}", short(parts.body));
    }
    if let Some(message) = parse_inter_agent_message(words) {
        return format!("- Another agent said: {}", short(&message.body));
    }
    match is_users(words) {
        true => format!("- The user said: {}", short(words)),
        // Also an answer to a question of its own, which stands with that question.
        false => format!(
            "- It was told, and Ghostex can't say by whom: {}",
            short(words)
        ),
    }
}

fn text_of(message: &SessionChatMessage) -> String {
    let texts = message.blocks.iter().filter_map(|block| match block {
        SessionChatBlock::Text { text } => Some(text.as_str()),
        _ => None,
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// In one line, cut when it is long (the whole chat stays on its computer), and with nothing in it
/// that Ghostex or a chat would act on.
fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = match line.char_indices().nth(SAID_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    };
    coordinators::thread_words(&line)
}

fn work(items: &[coordinators::WorkItem], since: &str) -> Vec<String> {
    let changed = items.iter().filter(|item| item.updated_at.as_str() > since);
    changed
        .map(|item| {
            let is = match (&item.dropped_at, &item.finished_at) {
                (Some(_), _) => "dropped",
                (_, Some(_)) => "done",
                _ => item.status.as_str(),
            };
            let now = match item.now.is_empty() {
                true => String::new(),
                false => format!(": {}", short(&item.now)),
            };
            // Its numbers may name something else in the other copy by now.
            let (title, number) = (short(&item.title), item.number);
            format!("- \"{title}\" ({is}, W{number} there){now}")
        })
        .collect()
}

fn answered(title: &str, answer: &str) -> String {
    format!(
        "- \"{}\": the user answered \"{}\"",
        short(title),
        short(answer)
    )
}

/// How the question `title` of a work item was settled. Not all of it is the user's: the
/// coordinator's own `item ask --done` writes "Done" as well, and Ghostex writes the other two
/// (coordinators/work.rs "settle" and `settle_answered_items_with`).
pub(super) fn settled(title: &str, answer: &str) -> String {
    let how = match answer.trim() {
        "Done" => "marked done there, and Ghostex can't say by whom",
        "Skipped" => "skipped, without an answer",
        "Answered in the chat" => "answered in the chat there; only what the user said counts",
        answer => return answered(title, answer),
    };
    format!("- \"{}\": {how}", short(title))
}

fn asks(session: &Value, items: &[coordinators::WorkItem], since: &str) -> Vec<String> {
    let open = |title: &str| {
        format!(
            "- \"{}\": not answered yet. Ask it here if you still need it.",
            short(title)
        )
    };
    let mut asks = Vec::new();
    let record = NeedsYouRecord::of(session);
    for ask in record.settled.iter().filter(|ask| ask.at.as_str() > since) {
        asks.push(match (ask.outcome.as_str(), ask.answer.as_str()) {
            ("answered", "") => answered(&ask.title, "Done"),
            ("answered", answer) => answered(&ask.title, answer),
            (outcome, _) => format!("- \"{}\": {outcome}, without an answer", short(&ask.title)),
        });
    }
    for ask in record
        .open
        .iter()
        .filter(|ask| ask.asked_at.as_str() > since)
    {
        asks.push(open(&ask.title));
    }
    for ask in items.iter().flat_map(|item| &item.asks) {
        match &ask.settled_at {
            Some(at) if at.as_str() > since && !ask.withdrawn && !ask.answered.is_empty() => {
                asks.push(settled(&ask.text, &ask.answered));
            }
            None if ask.asked_at.as_str() > since => asks.push(open(&ask.text)),
            _ => {}
        }
    }
    asks
}
