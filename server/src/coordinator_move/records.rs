//! What a coordinator keeps in the database, taken from one computer and put into another: its goal,
//! notes, rules, settings, work items with their archive, and what still waits to be told to it.
//!
//! CDXC:Coordinators 2026-12-29 WHY:
//! The coordinator's records are spread over tables and metadata rows, and one forgotten row is a
//! coordinator that came without its rules, or on the old version. So both lists are written out
//! here with what stays behind and why, and a test fails when a table names coordinators and is in
//! neither. Rows go as they are, column by column, so a column added later goes along by itself.
//! The computer they come to takes only what is on its own list: a pack can't write anything else.
//!
//! SEE-ALSO: coordinators/restore.rs, which moves the same records on one computer.

use std::collections::BTreeMap;

use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params, params_from_iter, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{internal, refuse, Key, Result};
use crate::coordinators::{self, now_iso};

/// A table whose rows go along.
struct Table {
    name: &'static str,
    /// The columns that say whose row it is.
    owner: [&'static str; 2],
    /// Set anew where it goes.
    left: &'static [&'static str],
    /// Changes by itself, so it is no reason to say something changed ([`Records::seal`]).
    clocks: &'static [&'static str],
}

const OWNER: [&str; 2] = ["coordinatorProjectId", "coordinatorSessionId"];

const TABLES: [Table; 8] = [
    Table {
        name: "coordinators",
        owner: ["projectId", "sessionId"],
        left: &[],
        clocks: &["updatedAt"],
    },
    Table {
        name: "coordinator_work_items",
        owner: OWNER,
        left: &[],
        clocks: &["userSeenAt", "updatedAt"],
    },
    Table {
        name: "coordinator_work_archive",
        owner: OWNER,
        left: &[],
        clocks: &[],
    },
    Table {
        name: "coordinator_user_requests",
        owner: OWNER,
        left: &[],
        clocks: &[],
    },
    Table {
        name: "coordinator_board_items",
        owner: OWNER,
        left: &[],
        clocks: &["updatedAt"],
    },
    Table {
        name: "coordinator_coming_pages",
        owner: OWNER,
        left: &["id"],
        clocks: &[],
    },
    Table {
        name: "session_secret_lines",
        owner: ["projectId", "sessionId"],
        left: &[],
        clocks: &[],
    },
    Table {
        name: "session_inbox_deliveries",
        owner: ["projectId", "sessionId"],
        left: &[],
        clocks: &[],
    },
];

/// Tables that name a coordinator and don't go along as they are.
#[cfg(test)]
const NOT_AS_THEY_ARE: [(&str, &str); 6] = [
    ("coordinator_threads", "its workers: workers.rs"),
    ("coordinator_remote_threads", "its workers: workers.rs"),
    ("lead_links", "a lead's workers, not a coordinator's"),
    ("subworker_links", "a worker's own helpers stay with it"),
    ("role_addresses", "the address stays here and passes on"),
    ("role_handoffs", "a handoff between two chats here"),
];

/// A metadata row of its own, by its key: `{}` is the project's id, the mark between and the
/// session's.
struct Own {
    before: &'static str,
    between: char,
    after: &'static str,
}

const fn own(before: &'static str, between: char) -> Own {
    Own {
        before,
        between,
        after: "",
    }
}

const OWN: [Own; 13] = [
    own("coordinatorControl/v1/", '/'),
    Own {
        before: "coordinatorControl/v1/",
        between: '/',
        after: "/changes",
    },
    own("coordinatorAfterApprovalWaiting/v1/", '/'),
    own("coordinatorItemOutcome/v1/", '/'),
    own("coordinatorMemoryNextId/v1/", '/'),
    own("coordinatorStandingRules/v1/", '/'),
    own("coordinatorStepLines/pending/v1/", '/'),
    own("coordinatorStepLines/shown/v1/", '/'),
    own("coordinatorWorkNumberFloor:", ':'),
    own("heldDoneCards:", ':'),
    own("coordinatorDigest:", ':'),
    own("coordinatorUnlinkedPages:", ':'),
    own("coordinatorLeftOverPoints:", ':'),
];

/// Notes about which alert is still to come. A Ghostex that doesn't know one doesn't alert by it
/// either, so these are no reason to refuse a coordinator as [`newer`] does: they go in a field of
/// their own, and what isn't known there is left out. They come and go by themselves, so they are
/// no change ([`Records::seal`]).
const ALERTS: [Own; 2] = [
    // That it still owes the user "all done" (coordinators/workers_run.rs): its workers stay its
    // own, whether they follow or not.
    own("coordinatorAllDoneOwed/", '/'),
    // Which stuck workers the user was told of (coordinators/stuck_told.rs).
    own(STUCK_TOLD, '/'),
];
const STUCK_TOLD: &str = "coordinatorStuckTold/";

impl Own {
    fn key(&self, chat: &Key) -> String {
        format!(
            "{}{}{}{}{}",
            self.before, chat.0, self.between, chat.1, self.after
        )
    }

    /// The name it has in a pack.
    fn name(&self) -> String {
        format!("{}{{}}{}", self.before, self.after)
    }
}

/// Metadata rows of its own that stay behind.
#[cfg(test)]
const OWN_LEFT: [(&str, &str); 4] = [
    (
        "coordinatorDrift:",
        "how far its conversation here went from its guide; the agent there starts a new one",
    ),
    (
        "coordinatorAutoPage:",
        "which of its last replies here was made into a page; no such reply is there",
    ),
    (
        "coordinatorPendingMainImport/v1/",
        "its card asks to take over a coordinator of this computer, so it stays too and ends here",
    ),
    (
        "coordinatorHugePrompt:",
        "that its last message here looked like a huge job, for the receipt of the next worker it starts; it counts for half an hour, and the agent there starts a new conversation",
    ),
];

/// A metadata row all coordinators share, with an entry per chat under `project:session`: the
/// row's key, and the field the entries are in ("" when the row itself holds them).
///
/// What the coordinator read of its guide, its reminders and its turns belong to the conversation
/// it had here. The agent there starts a new one, so it reads the whole guide.
const SHARED: [(&str, &str); 5] = [
    ("coordinatorV2Rollout", "versions"),
    ("coordinatorV2Rollout", "releases"),
    ("coordinatorV2Rollout", "silenced"),
    ("sessionWorkTopics", ""),
    ("coordinatorFirstReplyLines", ""),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Records {
    /// By table, in the order they were written.
    pub(super) rows: BTreeMap<String, Vec<Map<String, Value>>>,
    /// The metadata rows of its own, by [`Own::name`].
    own: BTreeMap<String, String>,
    /// [`ALERTS`], by [`Own::name`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    alerts: BTreeMap<String, String>,
    /// Its entries in the shared ones, by `key/field`.
    shared: BTreeMap<String, Value>,
}

fn json_of(value: ValueRef<'_>) -> Result<Value> {
    Ok(match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => json!(number),
        ValueRef::Real(number) => json!(number),
        ValueRef::Text(text) => json!(std::str::from_utf8(text).map_err(internal)?),
        ValueRef::Blob(_) => return Err(internal("a record isn't text")),
    })
}

fn sql_of(value: &Value) -> Result<Sql> {
    Ok(match value {
        Value::Null => Sql::Null,
        Value::Bool(on) => Sql::Integer(i64::from(*on)),
        Value::Number(number) => match number.as_i64() {
            Some(number) => Sql::Integer(number),
            None => Sql::Real(number.as_f64().unwrap_or_default()),
        },
        Value::String(text) => Sql::Text(text.clone()),
        _ => return Err(internal("a record has a shape no column takes")),
    })
}

fn metadata(db: &Connection, key: &str) -> Result<Option<String>> {
    use rusqlite::OptionalExtension as _;
    db.query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
    .map_err(internal)
}

fn write_metadata(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![key, value, now_iso()],
    )
    .map_err(internal)?;
    Ok(())
}

fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    let mut statement = db
        .prepare("SELECT name FROM pragma_table_info(?1)")
        .map_err(internal)?;
    let names = statement
        .query_map([table], |row| row.get(0))
        .map_err(internal)?;
    names.collect::<rusqlite::Result<_>>().map_err(internal)
}

/// The workers in a [`STUCK_TOLD`] row, each `[server, project, session]`. None in one of another
/// shape, which a pack could hold.
fn stuck_told(row: &mut Value) -> impl Iterator<Item = &mut Value> {
    row.get_mut("workers")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
}

/// A worker of the coordinator `coordinator` has another address: what it keeps about that worker
/// names it as before. `from` is its server, project and session there; it is in the chat `to` here.
pub(super) fn name_worker(
    db: &Connection,
    coordinator: &Key,
    from: &(String, String, String),
    to: &Key,
) -> Result<()> {
    let mut statement = db
        .prepare(
            "SELECT itemNumber, threadsJson FROM coordinator_work_items \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2",
        )
        .map_err(internal)?;
    let items = statement
        .query_map(params![coordinator.0, coordinator.1], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(internal)?;
    for (number, text) in items {
        let mut threads: Value = serde_json::from_str(&text).map_err(internal)?;
        let mut found = false;
        for thread in threads.as_array_mut().into_iter().flatten() {
            let its = thread["serverId"] == from.0
                && thread["projectId"] == from.1
                && thread["sessionId"] == from.2;
            if its {
                found = true;
                thread["serverId"] = json!("");
                thread["projectId"] = json!(to.0);
                thread["sessionId"] = json!(to.1);
            }
        }
        if found {
            db.execute(
                "UPDATE coordinator_work_items SET threadsJson = ?4 WHERE coordinatorProjectId = ?1 \
                 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
                params![coordinator.0, coordinator.1, number, threads.to_string()],
            )
            .map_err(internal)?;
        }
    }
    for (table, whose, here) in [
        ("coordinator_board_items", "thread", "''"),
        ("coordinator_coming_pages", "builder", "NULL"),
    ] {
        db.execute(
            &format!(
                "UPDATE {table} SET {whose}ServerId = {here}, {whose}ProjectId = ?6, \
                 {whose}SessionId = ?7 WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
                 AND {whose}ServerId = ?3 AND {whose}ProjectId = ?4 AND {whose}SessionId = ?5"
            ),
            params![coordinator.0, coordinator.1, from.0, from.1, from.2, to.0, to.1],
        )
        .map_err(internal)?;
    }
    let told_key = own(STUCK_TOLD, '/').key(coordinator);
    if let Some(told) = metadata(db, &told_key)? {
        // Only about an alert: one that can't be read keeps no worker from following.
        if let Ok(mut all) = serde_json::from_str::<Value>(&told) {
            for worker in stuck_told(&mut all) {
                if *worker == json!(from) {
                    *worker = json!(["", to.0, to.1]);
                }
            }
            write_metadata(db, &told_key, &all.to_string())?;
        }
    }
    // What it sent to the Inbox: who sent it is written once (inbox_deliveries.rs `put`).
    db.execute(
        "UPDATE session_inbox_deliveries SET threadRef = ?4 \
         WHERE projectId = ?1 AND sessionId = ?2 AND threadRef = ?3",
        params![
            coordinator.0,
            coordinator.1,
            format!("{}:{}:{}", from.0, from.1, from.2),
            format!("{}:{}", to.0, to.1),
        ],
    )
    .map_err(internal)?;
    Ok(())
}

impl Records {
    /// Everything of the coordinator in the chat `key`. The caller holds a transaction, so it is
    /// all of one moment.
    pub(super) fn read(db: &Connection, key: &Key) -> Result<Self> {
        let mut records = Self::default();
        for table in &TABLES {
            let mut statement = db
                .prepare(&format!(
                    "SELECT * FROM {} WHERE {} = ?1 AND {} = ?2 ORDER BY rowid",
                    table.name, table.owner[0], table.owner[1]
                ))
                .map_err(internal)?;
            let names: Vec<String> = statement.column_names().map(str::to_string).collect();
            let mut found = statement.query(params![key.0, key.1]).map_err(internal)?;
            let mut rows = Vec::new();
            while let Some(row) = found.next().map_err(internal)? {
                let mut kept = Map::new();
                for (at, name) in names.iter().enumerate() {
                    if table.owner.contains(&name.as_str()) || table.left.contains(&name.as_str()) {
                        continue;
                    }
                    kept.insert(name.clone(), json_of(row.get_ref(at).map_err(internal)?)?);
                }
                rows.push(kept);
            }
            if !rows.is_empty() {
                records.rows.insert(table.name.to_string(), rows);
            }
        }
        for (list, kept) in [
            (&OWN[..], &mut records.own),
            (&ALERTS[..], &mut records.alerts),
        ] {
            for own in list {
                if let Some(value) = metadata(db, &own.key(key))? {
                    kept.insert(own.name(), value);
                }
            }
        }
        let entry = format!("{}:{}", key.0, key.1);
        for (row, field) in SHARED {
            let Some(text) = metadata(db, row)? else {
                continue;
            };
            let all: Value = serde_json::from_str(&text).map_err(internal)?;
            let entries = if field.is_empty() { &all } else { &all[field] };
            if let Some(value) = entries.get(&entry) {
                records
                    .shared
                    .insert(format!("{row}/{field}"), value.clone());
            }
        }
        Ok(records)
    }

    /// Puts them into the chat `key`, in the caller's transaction. The chat is new, so whatever it
    /// has of these already was made with its row and goes.
    pub(super) fn write(&self, db: &Connection, key: &Key) -> Result<()> {
        if let Some(name) = self
            .rows
            .keys()
            .find(|name| !TABLES.iter().any(|table| table.name == name.as_str()))
        {
            return Err(newer(name));
        }
        let notes = self.notes_not_shared(db, &key.0);
        for table in &TABLES {
            db.execute(
                &format!(
                    "DELETE FROM {} WHERE {} = ?1 AND {} = ?2",
                    table.name, table.owner[0], table.owner[1]
                ),
                params![key.0, key.1],
            )
            .map_err(internal)?;
            let known = columns(db, table.name)?;
            for row in self.rows.get(table.name).into_iter().flatten() {
                let mut names = table.owner.map(str::to_string).to_vec();
                let mut values = vec![Sql::Text(key.0.clone()), Sql::Text(key.1.clone())];
                for (name, value) in row {
                    let mine =
                        table.owner.contains(&name.as_str()) || table.left.contains(&name.as_str());
                    if mine {
                        continue;
                    }
                    if !known.contains(name) {
                        if value.is_null() || value.as_str().is_some_and(str::is_empty) {
                            continue;
                        }
                        return Err(newer(name));
                    }
                    let is_notes = table.name == "coordinators" && name == "memoryJson";
                    let value = notes.as_ref().filter(|_| is_notes).unwrap_or(value);
                    names.push(name.clone());
                    values.push(sql_of(value)?);
                }
                let places = vec!["?"; names.len()].join(", ");
                db.execute(
                    &format!(
                        "INSERT INTO {} ({}) VALUES ({places})",
                        table.name,
                        names.join(", ")
                    ),
                    params_from_iter(values),
                )
                .map_err(internal)?;
            }
        }
        for name in self.own.keys() {
            if !OWN.iter().any(|own| own.name() == *name) {
                return Err(newer(name));
            }
        }
        for (list, kept) in [(&OWN[..], &self.own), (&ALERTS[..], &self.alerts)] {
            for own in list {
                match kept.get(&own.name()) {
                    Some(value) => write_metadata(db, &own.key(key), value)?,
                    None => {
                        db.execute("DELETE FROM metadata WHERE key = ?1", [own.key(key)])
                            .map_err(internal)?;
                    }
                }
            }
        }
        let entry = format!("{}:{}", key.0, key.1);
        for (name, value) in &self.shared {
            let Some((row, field)) = SHARED
                .into_iter()
                .find(|(row, field)| format!("{row}/{field}") == *name)
            else {
                return Err(newer(name));
            };
            let mut all: Value = match metadata(db, row)? {
                Some(text) => serde_json::from_str(&text).map_err(internal)?,
                None => json!({}),
            };
            let entries = if field.is_empty() {
                &mut all
            } else {
                &mut all[field]
            };
            if entries.is_null() {
                *entries = json!({});
            }
            entries
                .as_object_mut()
                .ok_or_else(|| internal("a shared record isn't a list"))?
                .insert(entry.clone(), value.clone());
            write_metadata(db, row, &all.to_string())?;
        }
        Ok(())
    }

    /// Every text in them, such as the address of a page that is somewhere else now.
    pub(super) fn each_text(&mut self, change: &dyn Fn(&mut String)) {
        fn walk(value: &mut Value, change: &dyn Fn(&mut String)) {
            match value {
                Value::String(text) => change(text),
                Value::Array(values) => values.iter_mut().for_each(|value| walk(value, change)),
                Value::Object(fields) => {
                    fields.values_mut().for_each(|value| walk(value, change));
                }
                _ => {}
            }
        }
        for row in self.rows.values_mut().flatten() {
            row.values_mut().for_each(|value| walk(value, change));
        }
        self.own.values_mut().for_each(change);
        self.shared
            .values_mut()
            .for_each(|value| walk(value, change));
    }

    /// Names the computer of every worker they mention. Without one it means "this computer",
    /// which is another one after the move.
    pub(super) fn name_computers(&mut self, from: &str, to: &str) {
        let named = |server: &str| match server {
            "" => from.to_string(),
            server if server == to => String::new(),
            server => server.to_string(),
        };
        for row in self
            .rows
            .get_mut("coordinator_work_items")
            .into_iter()
            .flatten()
        {
            let Some(Value::String(text)) = row.get_mut("threadsJson") else {
                continue;
            };
            let Ok(mut threads) = serde_json::from_str::<Vec<Value>>(text) else {
                continue;
            };
            for thread in &mut threads {
                thread["serverId"] = json!(named(thread["serverId"].as_str().unwrap_or_default()));
            }
            *text = json!(threads).to_string();
        }
        for (table, server, session, here) in [
            (
                "coordinator_board_items",
                "threadServerId",
                "threadSessionId",
                json!(""),
            ),
            (
                "coordinator_coming_pages",
                "builderServerId",
                "builderSessionId",
                Value::Null,
            ),
        ] {
            for row in self.rows.get_mut(table).into_iter().flatten() {
                let names_one = row
                    .get(session)
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty());
                if !names_one {
                    continue;
                }
                let now = named(row.get(server).and_then(Value::as_str).unwrap_or_default());
                let now = if now.is_empty() {
                    here.clone()
                } else {
                    json!(now)
                };
                row.insert(server.to_string(), now);
            }
        }
        if let Some(told) = self.alerts.get_mut(&own(STUCK_TOLD, '/').name()) {
            if let Ok(mut all) = serde_json::from_str::<Value>(told) {
                for worker in stuck_told(&mut all) {
                    let server = named(worker[0].as_str().unwrap_or_default());
                    if let Some(its) = worker.get_mut(0) {
                        *its = json!(server);
                    }
                }
                *told = all.to_string();
            }
        }
        // `<project>:<session>` for a thread here, with its computer before it for any other.
        let sent = self.rows.get_mut("session_inbox_deliveries");
        for row in sent.into_iter().flatten() {
            let Some(Value::String(reference)) = row.get_mut("threadRef") else {
                continue;
            };
            let parts: Vec<&str> = reference.split(':').collect();
            let (server, thread) = match parts[..] {
                [project, session] => ("", format!("{project}:{session}")),
                [server, project, session] => (server, format!("{project}:{session}")),
                _ => continue,
            };
            *reference = match named(server) {
                server if server.is_empty() => thread,
                server => format!("{server}:{thread}"),
            };
        }
    }

    /// Adds the notes and rules its whole project shares (coordinators/project_shared.rs) as its
    /// own. They stay with the project here and the project there has others, so it goes on by the
    /// same ones and no other coordinator there gets new ones.
    pub(super) fn take_along_shared(&mut self, db: &Connection, key: &Key) -> Result<()> {
        // Nothing has moved yet, so what can't be read stops the move instead of staying behind.
        self.add_notes(&coordinators::try_read_shared_memory(db, &key.0)?)?;
        let mut rules = coordinators::try_read_shared_standing_rules(db, &key.0)?;
        // One that waits for a yes goes with the coordinator that has its card.
        rules.retain(|rule| rule.confirmed || rule.confirm_session_id == key.1);
        self.add_rules(rules)?;
        // Undo there would write what was changed for this project into the one there. A record that
        // can't be read undoes nothing, so it is no reason to stay.
        if let Some(kept) = self.own.get_mut("coordinatorControl/v1/{}/changes") {
            if let Ok(mut row) = serde_json::from_str(kept) {
                coordinators::drop_shared_changes(&mut row);
                *kept = row.to_string();
            }
        }
        Ok(())
    }

    fn add_notes(&mut self, notes: &[coordinators::CoordinatorMemoryNote]) -> Result<()> {
        let given_out = self.own.get("coordinatorMemoryNextId/v1/{}");
        let given_out = given_out
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|kept| kept["next"].as_u64().or_else(|| kept.as_u64()));
        let row = (self.rows.get_mut("coordinators")).and_then(|rows| rows.first_mut());
        let Some(Value::String(text)) = row.and_then(|row| row.get_mut("memoryJson")) else {
            return Err(internal("a coordinator without a place for notes"));
        };
        let mut all = notes_in(text)?;
        let number = |note: &Value| {
            let id = note["id"].as_str()?.trim().to_ascii_uppercase();
            id.strip_prefix('M')?.parse::<u64>().ok()
        };
        let mut last = (all.iter().filter_map(number).max()).max(given_out);
        let shared = coordinators::shared_memory_value(notes);
        for note in shared.as_array().into_iter().flatten() {
            let said = |note: &Value| note["text"].as_str().map(|text| text.trim().to_string());
            if all.iter().any(|it| said(it) == said(note)) {
                continue;
            }
            let next = last.unwrap_or_default() + 1;
            last = Some(next);
            let mut note = note.clone();
            note["id"] = json!(format!("M{next}"));
            all.push(note);
        }
        *text = json!(all).to_string();
        Ok(())
    }

    fn add_rules(&mut self, rules: Vec<coordinators::StandingRule>) -> Result<()> {
        if rules.is_empty() {
            return Ok(());
        }
        let kept = (self.own.entry("coordinatorStandingRules/v1/{}".to_string()))
            .or_insert_with(|| json!({ "rules": [] }).to_string());
        let mut store: Value = serde_json::from_str(kept).map_err(|_| unreadable("rules"))?;
        let mut last = store["nextId"].as_u64().unwrap_or_default();
        let own = store["rules"]
            .as_array_mut()
            .ok_or_else(|| unreadable("rules"))?;
        for mut rule in rules {
            let when = json!(rule.when);
            let has = own.iter().any(|it| {
                let text = it["text"].as_str().unwrap_or_default();
                // One nobody said yes to doesn't stand for one that holds.
                let holds = it["confirmed"] == true || !rule.confirmed;
                holds && it["when"] == when && text.eq_ignore_ascii_case(rule.text.trim())
            });
            if !has {
                last += 1;
                rule.id = format!("SR{last}");
                own.push(json!(rule));
            }
        }
        store["nextId"] = json!(last);
        *kept = store.to_string();
        Ok(())
    }

    /// Its notes without those the project `project_id` here shares already, or `None` when they
    /// go in as they are. One that ends on another day is another note.
    fn notes_not_shared(&self, db: &Connection, project_id: &str) -> Option<Value> {
        let row = self.rows.get("coordinators")?.first()?;
        let mut notes = notes_in(row.get("memoryJson")?.as_str()?).ok()?;
        let shared = coordinators::read_shared_memory(db, project_id);
        let shared = coordinators::shared_memory_value(&shared);
        let of = |note: &Value| {
            ["text", "until", "forRelease"].map(|name| {
                let text = note[name].as_str().unwrap_or_default();
                text.trim().to_string()
            })
        };
        let shared: Vec<_> = shared.as_array()?.iter().map(of).collect();
        let before = notes.len();
        notes.retain(|note| !shared.contains(&of(note)));
        (notes.len() < before).then(|| json!(json!(notes).to_string()))
    }

    /// The chat has another id there. Only a rule that still waits for the user's yes names it, for
    /// the card it asked on.
    pub(super) fn name_chat(&mut self, from: &Key, to: &Key) {
        self.edit("coordinatorStandingRules/v1/{}", |store| {
            for rule in store["rules"].as_array_mut().into_iter().flatten() {
                if rule["confirmSessionId"].as_str() == Some(from.1.as_str()) {
                    rule["confirmSessionId"] = json!(to.1);
                }
            }
        });
        // Whose rules a Start button starts, and what was answered in this chat. An answer in a
        // worker's chat keeps that chat's name, as the worker does.
        let (was, now) = (json!(from), json!(to));
        let answered = format!("{}:{}:", from.0, from.1);
        self.edit("coordinatorAfterApprovalWaiting/v1/{}", |store| {
            for card in store["cards"].as_array_mut().into_iter().flatten() {
                if card["coordinator"] == was {
                    card["coordinator"] = now.clone();
                }
                for waiting in card["waiting"].as_array_mut().into_iter().flatten() {
                    let reference = waiting["key"].as_str();
                    let reference = reference.and_then(|key| key.strip_prefix(&answered));
                    if let Some(reference) = reference.map(str::to_string) {
                        waiting["key"] = json!(format!("{}:{}:{reference}", to.0, to.1));
                    }
                }
            }
        });
    }

    /// Changes the metadata row `name`, when it is there and can be read.
    fn edit(&mut self, name: &str, change: impl FnOnce(&mut Value)) {
        let Some(text) = self.own.get_mut(name) else {
            return;
        };
        if let Ok(mut store) = serde_json::from_str::<Value>(text) {
            change(&mut store);
            *text = store.to_string();
        }
    }

    /// How much there is of each kind: what the new computer has to have before the old one lets
    /// its own go.
    pub(super) fn counts(&self) -> Value {
        let mut counts: BTreeMap<&str, usize> = self
            .rows
            .iter()
            .map(|(table, rows)| (table.as_str(), rows.len()))
            .collect();
        counts.insert("own", self.own.len());
        counts.insert("shared", self.shared.len());
        json!(counts)
    }

    /// Adds what the user would miss to `seal`, without what changes by itself.
    pub(super) fn seal(&self, seal: &mut sha2::Sha256) {
        let mut kept = self.clone();
        for table in &TABLES {
            for row in kept.rows.get_mut(table.name).into_iter().flatten() {
                row.retain(|name, _| !table.clocks.contains(&name.as_str()));
            }
        }
        kept.alerts.clear();
        sha2::Digest::update(seal, json!(kept).to_string().as_bytes());
    }
}

/// The notes in a `memoryJson`.
fn notes_in(text: &str) -> Result<Vec<Value>> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(text).map_err(|_| unreadable("notes"))
}

fn unreadable(what: &str) -> crate::domain::DomainStateError {
    refuse(format!(
        "This coordinator's {what} can't be read, so it stays here."
    ))
}

/// The app knows this answer, and the one in parcel.rs, by its first words, and names this computer
/// instead (`lacks_an_update` in apps/desktop/src/app/gx_store/coordinator_carry.rs).
fn newer(what: &str) -> crate::domain::DomainStateError {
    refuse(format!(
        "Update Ghostex on this computer first: it doesn't know \"{what}\"."
    ))
}

#[cfg(test)]
#[path = "records_tests.rs"]
mod tests;
