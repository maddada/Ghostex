//! "Move all workers": a coordinator's workers follow it, one after the other, each with a move of
//! its own (crew_leaving.rs, crew_arriving.rs). Here is what the coordinator's new computer keeps
//! about who follows, and what a worker and its coordinator are told.
//!
//! CDXC:Coordinators 2026-12-30 DECISION:
//! User, on the page that asked to merge Move Coordinator: "it just moves them, so the agent itself
//! doesn't have to move them one by one. If there is any running, we should move them too and tell
//! them they were moved." So a running worker is stopped and goes on there, and is told. Unticked,
//! workers stay and report from where they are (workers.rs).
//!
//! CDXC:Coordinators 2026-12-30 WHY:
//! The coordinator is on the new computer already when the first worker leaves, so every stop in
//! between is one that is known: that worker is here or there, and led from there either way. The
//! list of who follows is written where the coordinator opens, in that write, so any app that sees
//! both computers can go on with it.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::durable::{self, Step};
use super::ledger::{self, Move};
use super::{internal, now_ms, refuse, Key, Result};
use crate::coordinators;

/// Set in a worker's `runtimeSettings`: it isn't among the ones that follow. Only for that; the
/// worker itself is as any other.
pub(crate) const STAYS_KEY: &str = "staysOnThisComputer";
/// In a worker's row: the folders it brought from another computer. Its history there doesn't come
/// along, so nothing else says they are its own.
pub(super) const CAME_WITH_KEY: &str = "cameWithFolders";
const FOLLOW: &str = "coordinatorCrew:";
/// How long the workers that haven't come are waited for after the last word of the app that brings
/// them. Then they count as where they are.
const FRESH_MS: i64 = 10 * 60 * 1000;
/// The most of a command line and of a last line a worker is told.
const SHOWN_CHARS: usize = 600;

/// A background command that ended with the move.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Job {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) command: Option<String>,
    /// The end of what it said.
    pub(super) said: Option<String>,
    /// It was over before Ghostex stopped it.
    pub(super) by_itself: bool,
}

/// What a worker was in the middle of when it was stopped.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Stopped {
    pub(super) turn: bool,
    pub(super) jobs: Vec<Job>,
}

impl Stopped {
    /// It had something to do, so it is started again and told. One that waited for a command is
    /// too: no notice of that command comes any more.
    pub(super) fn goes_on(&self) -> bool {
        self.turn || !self.jobs.is_empty()
    }

    /// The commands by name, for the window.
    pub(super) fn ends(&self) -> Vec<String> {
        let name = |job: &Job| {
            let line = job.command.as_deref().unwrap_or(&job.title);
            short(line.lines().next().unwrap_or_default(), 60)
        };
        self.jobs.iter().map(name).collect()
    }

    fn told(&self) -> String {
        let mut text = String::new();
        if self.turn {
            text.push_str(
                "You were in the middle of a turn, which was stopped. A command you had just run may \
                 be half done, so look first, then go on with your task.",
            );
        }
        if self.jobs.is_empty() {
            return text;
        }
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(
            "These background commands of yours ended with it, and no notice about them comes any \
             more. Start again what you still need:",
        );
        for job in &self.jobs {
            let line = job.command.as_deref().unwrap_or(&job.title);
            text.push_str(&format!("\n- `{}`", short(line, SHOWN_CHARS)));
            text.push_str(match job.by_itself {
                true => " (it was over by itself just before)",
                false => " (it still ran)",
            });
            if let Some(said) = &job.said {
                text.push_str(&format!(". Its last words: {}", short(said, SHOWN_CHARS)));
            }
        }
        text
    }
}

pub(super) fn short(text: &str, most: usize) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match words.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", words[..end].trim_end()),
        None => words,
    }
}

/// One folder of a worker, for what it is told.
pub(super) struct Folder<'a> {
    pub(super) there: &'a str,
    pub(super) here: &'a str,
    pub(super) branch: &'a str,
    pub(super) branch_there: &'a str,
    /// Why it isn't the folder it left here once (`Here::instead`).
    pub(super) instead: &'a str,
}

/// What a worker needs to know where it goes on.
pub(super) struct News<'a> {
    pub(super) from: &'a str,
    pub(super) to: &'a str,
    /// Where it works now.
    pub(super) works_in: &'a str,
    pub(super) folders: Vec<Folder<'a>>,
    pub(super) left: Vec<String>,
    pub(super) stopped: &'a Stopped,
}

impl News<'_> {
    /// Where it is and what came along, also for one that had nothing to do.
    pub(super) fn place(&self) -> String {
        let (from, to) = (self.from, self.to);
        let mut text = format!(
            "Ghostex moved you from {from} to {to}, together with your coordinator. You work in {} now.",
            self.works_in
        );
        for folder in &self.folders {
            let mut branch = format!("branch {}", folder.branch);
            if !folder.instead.is_empty() {
                branch.push_str(&format!(", a new folder: {}", folder.instead));
            } else if folder.branch != folder.branch_there {
                branch.push_str(&format!(", {} is here already", folder.branch_there));
            }
            text.push_str(&format!(
                "\n- {} is {} here ({branch}).",
                folder.there, folder.here
            ));
        }
        if !self.folders.is_empty() {
            text.push_str(
                "\nWhat you hadn't committed is there again, not committed. Paths in your earlier \
                 messages are the old ones.",
            );
        }
        if !self.left.is_empty() {
            text.push_str(&format!("\nThis didn't come along and is still on {from}:"));
            for left in &self.left {
                text.push_str(&format!("\n- {left}"));
            }
        }
        text
    }

    /// The message that starts it again; `None` for one that had nothing to do.
    pub(super) fn message(&self) -> Option<String> {
        self.stopped
            .goes_on()
            .then(|| format!("Ghostex note: {}\n\n{}", self.place(), self.stopped.told()))
    }
}

/// The worker of `row` didn't leave, or came back before it was open there. It lost its turn and its
/// commands all the same, so it is told and started again, in the write that ends the move.
pub(super) fn note_it_stays(db: &Step<'_>, row: &Move) -> Result<()> {
    if !row.is_worker() {
        return Ok(());
    }
    let stopped: Stopped =
        serde_json::from_value(row.counts["stopped"].clone()).unwrap_or_default();
    if !stopped.goes_on() {
        return Ok(());
    }
    let computer = match row.other.computer.as_str() {
        "" => "another computer",
        name => name,
    };
    let text = format!(
        "Ghostex note: you were to move to {computer} with your coordinator, and that didn't happen. \
         You are where you were, with everything you had.\n\n{}",
        stopped.told()
    );
    put_first(db, &row.key, &text)
}

/// Puts `text` in front of what waits in the chat `key`.
pub(super) fn put_first(db: &Connection, key: &Key, text: &str) -> Result<()> {
    use crate::session_chat_queue as queue;
    let put = queue::append_prompt(None, db, &key.0, &key.1, text, false, &[], None, None)?;
    queue::reorder_queue(db, &key.0, &key.1, &[put.id])
}

/// A worker that follows its coordinator, as the coordinator's new computer keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Follower {
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) title: String,
    /// Its project on the coordinator's new computer.
    to_project: String,
    /// "" while it is on its way, else `came` or `stayed`.
    state: String,
    /// Why it stayed, or its chat here.
    about: String,
}

/// Who follows the coordinator from one computer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Crew {
    pub(super) server_id: String,
    pub(super) computer: String,
    seen_ms: i64,
    pub(super) workers: Vec<Follower>,
}

impl Crew {
    pub(super) fn new(server_id: &str, computer: &str, workers: Vec<Follower>) -> Self {
        Self {
            server_id: server_id.to_string(),
            computer: computer.to_string(),
            seen_ms: now_ms(),
            workers,
        }
    }

    pub(super) fn coming(&self) -> impl Iterator<Item = &Follower> {
        self.workers.iter().filter(|worker| worker.state.is_empty())
    }

    fn names(&self) -> String {
        let names: Vec<String> = self.coming().map(|it| format!("“{}”", it.title)).collect();
        names.join(", ")
    }

    /// For the coordinator's first words on its new computer.
    pub(super) fn line(&self) -> Option<String> {
        self.coming().next()?;
        Some(format!(
            "Your workers on {} follow you to this computer, one after the other: {}. They look \
             stopped meanwhile. Start no others for their tasks: a message here says which came and \
             which stayed.",
            self.computer,
            self.names()
        ))
    }

    /// Once nobody is on the way any more.
    fn result(&self) -> String {
        let of = |state: &str| -> Vec<&Follower> {
            let of = self.workers.iter().filter(|it| it.state == state);
            of.collect()
        };
        let (came, stayed) = (of("came"), of("stayed"));
        let mut text = "Ghostex note: ".to_string();
        if !came.is_empty() {
            let came: Vec<String> = (came.iter())
                .map(|it| format!("“{}” ({})", it.title, it.about))
                .collect();
            text.push_str(&format!(
                "on this computer now, and at work again if they were: {}. Use these addresses.",
                came.join(", ")
            ));
        }
        if !stayed.is_empty() {
            let stayed: Vec<String> = (stayed.iter())
                .map(|it| format!("“{}” ({})", it.title, it.about))
                .collect();
            if !came.is_empty() {
                text.push(' ');
            }
            text.push_str(&format!(
                "Stayed on {} and still report to you: {}.",
                self.computer,
                stayed.join(", ")
            ));
        }
        text
    }
}

fn name(coordinator: &Key) -> String {
    format!("{FOLLOW}{}:{}", coordinator.0, coordinator.1)
}

fn read(db: &Connection, coordinator: &Key) -> Result<Option<Crew>> {
    let kept = coordinators::read_metadata(db, &name(coordinator))?;
    match kept.as_object().is_none_or(|map| map.is_empty()) {
        true => Ok(None),
        false => serde_json::from_value(kept).map(Some).map_err(internal),
    }
}

fn write(db: &Connection, coordinator: &Key, crew: &Crew) -> Result<()> {
    coordinators::write_metadata(db, &name(coordinator), &json!(crew))
}

/// The coordinator opens here, and `crew` follows it.
pub(super) fn begin(db: &Connection, coordinator: &Key, crew: &Crew) -> Result<()> {
    match crew.workers.is_empty() {
        true => Ok(()),
        false => write(db, coordinator, crew),
    }
}

/// Every list of followers here, by coordinator.
pub(super) fn all(db: &Connection) -> Result<Vec<(Key, Crew)>> {
    let mut statement = db
        .prepare_cached("SELECT key, value FROM metadata WHERE key >= ?1 AND key < ?2")
        .map_err(internal)?;
    let end = format!("{}~", FOLLOW.trim_end_matches(':'));
    let rows = statement
        .query_map([FOLLOW, end.as_str()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(internal)?;
    let mut found = Vec::new();
    for row in rows {
        let (key, value) = row.map_err(internal)?;
        let chat = key.strip_prefix(FOLLOW).and_then(|it| it.split_once(':'));
        let (Some((project, session)), Ok(crew)) = (chat, serde_json::from_str(&value)) else {
            continue;
        };
        found.push(((project.to_string(), session.to_string()), crew));
    }
    Ok(found)
}

/// Who is on the way to the coordinator now: nothing starts in their place, and nobody takes their
/// stop for an end. Only as long as an app is at it.
fn on_the_way(crew: &Crew) -> bool {
    crew.coming().next().is_some() && now_ms() - crew.seen_ms < FRESH_MS
}

/// The app that brings the workers is still at it.
pub(super) fn seen(db: &Connection, coordinator: &Key) -> Result<()> {
    let Some(mut crew) = read(db, coordinator)? else {
        return Ok(());
    };
    crew.seen_ms = now_ms();
    write(db, coordinator, &crew)
}

/// Why the coordinator can't start a worker or go away now.
pub(super) fn waits_for_them(db: &Connection, coordinator: &Key) -> Result<Option<String>> {
    let crew = read(db, coordinator)?.filter(on_the_way);
    Ok(crew.map(|crew| {
        format!(
            "Its workers are still on their way from {}: {}. Try again in a few minutes.",
            crew.computer,
            crew.names()
        )
    }))
}

/// The workers on other computers that are on their way here, by server, project and session.
pub(crate) fn followers_on_their_way(
    db: &Connection,
) -> std::collections::HashSet<(String, String, String)> {
    let crews = all(db).unwrap_or_default().into_iter();
    let coming = crews
        .filter(|(_, crew)| on_the_way(crew))
        .flat_map(|(_, crew)| {
            let of = |worker: &Follower| {
                (
                    crew.server_id.clone(),
                    worker.project_id.clone(),
                    worker.session_id.clone(),
                )
            };
            crew.coming().map(of).collect::<Vec<_>>()
        });
    coming.collect()
}

/// What became of a follower.
pub(super) enum Became<'a> {
    /// Its chat here.
    Came(&'a str),
    Stayed(&'a str),
}

/// The worker `worker` of `server_id` came or stays. With the last one, the coordinator is told.
/// The same twice is the same as once.
pub(super) fn settle(
    db: &Connection,
    coordinator: &Key,
    server_id: &str,
    worker: &Key,
    became: Became<'_>,
) -> Result<()> {
    let Some(mut crew) = read(db, coordinator)?.filter(|crew| crew.server_id == server_id) else {
        return Ok(());
    };
    let its = |it: &&mut Follower| it.project_id == worker.0 && it.session_id == worker.1;
    if let Some(follower) = crew.workers.iter_mut().find(its) {
        let (state, about) = match became {
            Became::Came(chat) => ("came", chat),
            Became::Stayed(why) => ("stayed", why),
        };
        // One that came didn't stay, whatever an app says that heard no answer.
        if follower.state != "came" {
            follower.state = state.to_string();
            follower.about = about.to_string();
        }
    }
    crew.seen_ms = now_ms();
    if crew.coming().next().is_some() {
        return write(db, coordinator, &crew);
    }
    put_last(db, coordinator, &crew.result())?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [name(coordinator)])
        .map_err(internal)?;
    Ok(())
}

pub(super) fn put_last(db: &Connection, key: &Key, text: &str) -> Result<()> {
    use crate::session_chat_queue as queue;
    queue::append_prompt(None, db, &key.0, &key.1, text, false, &[], None, None).map(|_| ())
}

/// Whether the worker `worker` of `server_id` is still waited for.
pub(super) fn follows(
    db: &Connection,
    coordinator: &Key,
    server_id: &str,
    worker: &Key,
) -> Result<bool> {
    let crew = read(db, coordinator)?.filter(|crew| crew.server_id == server_id);
    let its = |it: &Follower| it.project_id == worker.0 && it.session_id == worker.1;
    Ok(crew.is_some_and(|crew| crew.coming().any(its)))
}

/// The coordinator starts another worker, and no app is at the move any more: who hasn't set off
/// stays for good, or its task would be done twice.
pub(super) fn give_up(db: &Connection, coordinator: &Key) -> Result<()> {
    if read(db, coordinator)?.is_none() {
        return Ok(());
    }
    durable::write(db, |step| {
        let Some(crew) = read(step, coordinator)?.filter(|crew| !on_the_way(crew)) else {
            return Ok(());
        };
        let moves = ledger::open_moves(step)?;
        let set_off = |worker: &Key| {
            let mut coming = moves.iter().filter(|row| row.side == "new");
            coming.any(|row| {
                row.other.server_id == crew.server_id
                    && row.other.project_id == worker.0
                    && row.other.session_id == worker.1
            })
        };
        let seen_ms = crew.seen_ms;
        let late: Vec<Key> = (crew.coming())
            .map(|it| (it.project_id.clone(), it.session_id.clone()))
            .filter(|worker| !set_off(worker))
            .collect();
        for worker in late {
            let why = Became::Stayed("its move broke off and wasn't finished in time");
            settle(step, coordinator, &crew.server_id, &worker, why)?;
        }
        // No app was heard of by this: for one that is still under way, nobody waits longer.
        match read(step, coordinator)? {
            Some(crew) => write(step, coordinator, &Crew { seen_ms, ..crew }),
            None => Ok(()),
        }
    })
}

/// The app's word that a follower stays.
pub(super) fn stays(
    db: &Connection,
    coordinator: &Key,
    server_id: &str,
    worker: &Key,
    why: &str,
) -> Result<Value> {
    durable::write(db, |step| {
        let on_its_way = ledger::open_moves(step)?.into_iter().any(|row| {
            row.side == "new"
                && row.other.server_id == server_id
                && row.other.project_id == worker.0
                && row.other.session_id == worker.1
        });
        if on_its_way {
            return Err(refuse("That worker is on its way here."));
        }
        settle(step, coordinator, server_id, worker, Became::Stayed(why))
    })?;
    crate::session_chat_queue_runtime::kick_session_chat_queue();
    Ok(json!({ "stays": true }))
}

#[cfg(test)]
#[path = "crew_tests.rs"]
mod tests;
