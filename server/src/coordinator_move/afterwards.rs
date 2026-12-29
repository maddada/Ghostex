//! A copy that lost against the one the user started meanwhile, because its computer was away and
//! went on working (ledger.rs `overrule`). It stops first; then it hands over what it was told and
//! did since it came to be, until the other one has it:
//! - what still waits in its queue and its box, as it is,
//! - the workers it started, which report to the other one from then on,
//! - one message that names the rest: what it was told, what it answered, its notes, work and asks.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! Nothing of it is merged into the other one's goal, notes or work. Both may have changed the same
//! line, and only the coordinator can say which one is right: it reads what happened.

use std::sync::Arc;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::durable::{self, Step};
use super::ledger::{self, Lineage, Place};
use super::workers::{self, Worker};
use super::{internal, leaving, parcel, refuse, Key, Result};
use crate::coordinators;
use crate::joined_chat::{lead_in, switch};
use crate::server::AppState;
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};
use crate::session_needs_you::NeedsYouRecord;

/// One per copy that hasn't handed over yet, named after it.
const LEFT: &str = "coordinatorMoveLeft:";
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
    /// The computer of the copy that goes on.
    to: String,
    /// When this copy began, as its rows write times.
    since: String,
    until: String,
    workers: Vec<Worker>,
}

/// In the write that puts the copy in the chat `key` to sleep, before its workers are let go. Not
/// for one that sleeps already: what it left is written down.
pub(super) fn keep(step: &Step<'_>, server_id: &str, key: &Key, to: &Place) -> Result<()> {
    if !Lineage::is_live(step, key)? {
        return Ok(());
    }
    let id = Lineage::here(step, server_id, key)?.id;
    // One that never moved itself has everything since it was made to tell; its chat has it.
    let Some(row) = ledger::find(step, &id)? else {
        return Ok(());
    };
    let mut workers = workers::read(step, server_id, key, &Default::default())?;
    workers.retain(|worker| worker.is_open() && worker.began_after(&row.updated_at));
    let left = Left {
        project_id: key.0.clone(),
        session_id: key.1.clone(),
        to: to.server_id.clone(),
        since: row.updated_at,
        until: coordinators::now_iso(),
        workers,
    };
    coordinators::write_metadata(step, &format!("{LEFT}{id}"), &json!(left))
}

pub(super) fn of(db: &Connection, id: &str) -> Result<Option<Left>> {
    let left = coordinators::read_metadata(db, &format!("{LEFT}{id}"))?;
    match left["sessionId"].is_string() {
        true => serde_json::from_value(left).map(Some).map_err(internal),
        false => Ok(None),
    }
}

/// The copies here that still have something to hand over, and to which computer.
pub(super) fn waiting(db: &Connection) -> Result<Vec<Value>> {
    let mut statement = db
        .prepare_cached("SELECT key FROM metadata WHERE key LIKE ?1 ORDER BY key")
        .map_err(internal)?;
    let names = statement
        .query_map([format!("{LEFT}%")], |row| row.get::<_, String>(0))
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    let mut waiting = Vec::new();
    for name in names {
        let id = name.trim_start_matches(LEFT);
        if let Some(left) = of(db, id)? {
            waiting.push(json!({ "id": id, "other": { "serverId": left.to } }));
        }
    }
    Ok(waiting)
}

/// Before the copy `id` hands over: its agent is gone, so nothing it does comes after that. Putting
/// it to sleep may have failed the first time. Nothing to do for a move that isn't such a copy.
pub(super) async fn stop(state: &Arc<AppState>, id: &str) -> Result<()> {
    let (worker, wanted) = (state.clone(), id.to_string());
    let left = switch::blocking(move || of(&*switch::open(&worker)?, &wanted)).await?;
    let Some(left) = left else {
        return Ok(());
    };
    let slept = switch::lifecycle(
        state,
        "/api/sleepSession",
        &left.project_id,
        &left.session_id,
    );
    let _ = slept.await;
    let worker = state.clone();
    switch::blocking(move || {
        let db = switch::open(&worker)?;
        let key = (left.project_id, left.session_id);
        let (_, session) = parcel::row(&db, &worker.metadata.server_id, &key)?;
        match crate::zmx::proven_stopped(&crate::zmx::provider_zmx_session_name(&session)?) {
            true => Ok(()),
            false => Err(refuse("Its agent is still running here.")),
        }
    })
    .await
}

/// The other copy has the messages `mail`. Not over while one waits here that isn't in it.
pub(super) fn told(db: &Connection, id: &str, mail: &[String]) -> Result<()> {
    durable::write(db, |step| {
        let Some(left) = of(step, id)? else {
            return Ok(());
        };
        let here = leaving::waiting_here(step, &(left.project_id, left.session_id))?;
        let has = |message: &Value| mail.iter().any(|id| message["id"] == **id);
        if !here.iter().all(has) {
            return Err(leaving::mail_waits());
        }
        step.execute(
            "DELETE FROM metadata WHERE key = ?1",
            params![format!("{LEFT}{id}")],
        )
        .map_err(internal)?;
        Ok(())
    })
}

/// What the copy hands over, in the form of late messages (arriving.rs `deliver`).
pub(super) fn messages(state: &AppState, db: &Connection, left: &Left) -> Result<Vec<Value>> {
    let key = (left.project_id.clone(), left.session_id.clone());
    let (_, session) = parcel::row(db, &state.metadata.server_id, &key)?;
    let mut messages = vec![json!({
        "id": NAMED,
        "text": named(state, db, &key, &session, left)?,
        "images": [],
        "workers": left.workers,
    })];
    for mut message in leaving::waiting_here(db, &key)? {
        // What waited before the move waits at the other copy too.
        message["unlessThere"] = json!(true);
        messages.push(message);
    }
    Ok(messages)
}

fn named(
    state: &AppState,
    db: &Connection,
    key: &Key,
    session: &Value,
    left: &Left,
) -> Result<String> {
    let since = chrono::DateTime::parse_from_rfc3339(&left.since).map_err(internal)?;
    let at = |time: chrono::DateTime<chrono::Utc>| {
        let time = time.with_timezone(&chrono::Local);
        time.format("%b %-d %H:%M").to_string()
    };
    let until = chrono::DateTime::parse_from_rfc3339(&left.until).map_err(internal)?;
    let computer = crate::connected_computers::this_computer_name();
    let mut text = format!(
        "Ghostex note: this coordinator went on twice for a while. While you were started again \
         here, your copy on {computer} went on too, from {} to {}. It has stopped now, and only you \
         go on.\n\nBelow is what it was told and did there. Don't do it again: bring your work \
         items, notes and open questions up to date with it, and tell the user in one or two lines \
         if something was done twice or doesn't fit together.",
        at(since.to_utc()),
        at(until.to_utc()),
    );
    let mut part = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            text.push_str(&format!("\n\n{title}\n{}", lines.join("\n")));
        }
    };
    let mut spoken = said_since(session, since.timestamp_millis())?;
    let title = match spoken.len() > SAID_COUNT {
        false => "What was said there:".to_string(),
        true => format!(
            "The last {SAID_COUNT} of {} things said there. The whole chat is still on \
             {computer}, as {}.",
            spoken.len(),
            crate::ids::create_global_session_ref(&state.metadata.server_id, &key.0, &key.1),
        ),
    };
    part(
        &title,
        spoken.split_off(spoken.len().saturating_sub(SAID_COUNT)),
    );
    let notes = coordinators::read_coordinator(db, &key.0, &key.1)?;
    let notes = notes
        .into_iter()
        .flat_map(|coordinator| coordinator.memory)
        .filter(|note| note.created_at.as_str() > left.since.as_str());
    part(
        "Notes it wrote down:",
        notes
            .map(|note| format!("- {}", short(&note.text)))
            .collect(),
    );
    part(
        "Work items it added or changed:",
        work(db, key, &left.since)?,
    );
    part("Questions to the user:", asks(session, &left.since));
    let workers = left.workers.iter().map(|worker| {
        let named = match worker.title.is_empty() {
            true => &worker.task,
            false => &worker.title,
        };
        let place = (&worker.server_id, &worker.project_id, &worker.session_id);
        let chat = crate::ids::create_global_session_ref(place.0, place.1, place.2);
        format!("- {chat} {}", short(named))
    });
    part(
        "Workers it started, which report to you now:",
        workers.collect(),
    );
    Ok(text)
}

/// What was said in the chat since then: every message to it, and the last thing it said before the
/// next one.
fn said_since(session: &Value, since_ms: i64) -> Result<Vec<String>> {
    // Since the move its agent has a conversation of its own.
    let rows = crate::joined_chat::current_part(session).map_err(internal)?;
    let rows = rows
        .iter()
        .filter(|row| row.timestamp.is_none_or(|time| time >= since_ms));
    let mut said: Vec<(SessionChatRole, String)> = Vec::new();
    for row in rows {
        let Some(line) = line_of(row) else {
            continue;
        };
        if row.role == SessionChatRole::Assistant {
            said.pop_if(|(role, _)| *role == SessionChatRole::Assistant);
        }
        said.push((row.role, line));
    }
    Ok(said.into_iter().map(|(_, line)| line).collect())
}

fn line_of(message: &SessionChatMessage) -> Option<String> {
    let texts = message.blocks.iter().filter_map(|block| match block {
        SessionChatBlock::Text { text } => Some(text.as_str()),
        _ => None,
    });
    let text = texts.collect::<Vec<_>>().join("\n");
    let text = lead_in::without_lead_in(&text).unwrap_or(text);
    let who = match message.role {
        SessionChatRole::User => "It was told",
        SessionChatRole::Assistant => "It answered",
        _ => return None,
    };
    (!text.trim().is_empty()).then(|| format!("- {who}: {}", short(&text)))
}

/// In one line, cut when it is long: the whole chat stays on its computer.
fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(SAID_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn work(db: &Connection, key: &Key, since: &str) -> Result<Vec<String>> {
    let mut statement = db
        .prepare(
            "SELECT itemNumber, title, status, nowLine, finishedAt, droppedAt \
             FROM coordinator_work_items WHERE coordinatorProjectId = ?1 \
             AND coordinatorSessionId = ?2 AND updatedAt > ?3 ORDER BY itemNumber",
        )
        .map_err(internal)?;
    let rows = statement
        .query_map(params![key.0, key.1, since], |row| {
            let (number, title, status, now): (i64, String, String, String) =
                (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
            let (finished, dropped): (Option<String>, Option<String>) = (row.get(4)?, row.get(5)?);
            let is = match (dropped, finished) {
                (Some(_), _) => "dropped",
                (_, Some(_)) => "done",
                _ => status.as_str(),
            };
            let now = match now.is_empty() {
                true => String::new(),
                false => format!(": {}", short(&now)),
            };
            // Its numbers may name something else in the other copy by now.
            Ok(format!(
                "- \"{}\" ({is}, W{number} there){now}",
                short(&title)
            ))
        })
        .map_err(internal)?;
    rows.collect::<rusqlite::Result<_>>().map_err(internal)
}

fn asks(session: &Value, since: &str) -> Vec<String> {
    let record = NeedsYouRecord::of(session);
    let settled = record.settled.iter().filter(|ask| ask.at.as_str() > since);
    let settled = settled.map(|ask| {
        let answer = match ask.answer.is_empty() {
            true => &ask.outcome,
            false => &ask.answer,
        };
        format!("- \"{}\": {}", short(&ask.title), short(answer))
    });
    let open = record
        .open
        .iter()
        .filter(|ask| ask.asked_at.as_str() > since);
    let open = open.map(|ask| {
        format!(
            "- \"{}\": not answered yet. Ask it here if you still need it.",
            short(&ask.title)
        )
    });
    settled.chain(open).collect()
}
