//! The connected computers' sessions in the tray menu, below this computer's, as the app's menu bar
//! list showed them. Each computer is read in the background: the tray reads its status every few
//! seconds and must never wait on a slow tunnel, so a status answers with the last read and starts
//! the next one when that is old.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, OnceLock},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::connected_computers::ConnectedComputer;

/// A computer read this long ago is read again.
const READ_EVERY: Duration = Duration::from_secs(5);
/// A computer that did not answer is asked again after this long.
const RETRY_AFTER: Duration = Duration::from_secs(15);
/// At most this many computers are listed.
const MAX_COMPUTERS: usize = 8;

/// What one computer's last read gave, already grouped for the tray menu so every 2.5 s poll
/// does not clone and re-group unchanged remote rows.
#[derive(Clone)]
pub(super) enum Read {
    Grouped(super::status::Grouped),
    /// Why it could not be read, as the menu says it.
    Unavailable(&'static str),
}

struct Entry {
    at: Instant,
    read: Option<Read>,
    reading: bool,
    /// Broadcast mode as `read`'s titles were masked under (tray/broadcast.rs).
    broadcast: bool,
}

fn cache() -> MutexGuard<'static, HashMap<String, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The connected computers with their last read, starting a new read of each one that is due.
/// A computer not read yet is left out until its first read lands.
pub(super) fn connected() -> Vec<(ConnectedComputer, Read)> {
    let computers: Vec<ConnectedComputer> = crate::connected_computers::list()
        .into_iter()
        .take(MAX_COMPUTERS)
        .collect();
    let mut entries = cache();
    entries.retain(|server_id, _| {
        computers
            .iter()
            .any(|computer| computer.server_id == *server_id)
    });
    let mut listed = Vec::new();
    let broadcast = super::broadcast::broadcast_on();
    for computer in computers {
        let entry = entries
            .entry(computer.server_id.clone())
            .or_insert_with(|| Entry {
                at: Instant::now(),
                read: None,
                reading: false,
                broadcast,
            });
        // A read whose titles were masked for the other Broadcast mode state is not shown: the
        // computer waits for its next read, as one not read yet does.
        if entry.broadcast != broadcast {
            entry.read = None;
            entry.broadcast = broadcast;
        }
        let due = match &entry.read {
            None => true,
            Some(Read::Grouped(_)) => entry.at.elapsed() >= READ_EVERY,
            Some(Read::Unavailable(_)) => entry.at.elapsed() >= RETRY_AFTER,
        };
        if due && !entry.reading {
            entry.reading = true;
            let reading = computer.clone();
            tokio::task::spawn_blocking(move || {
                let broadcast = super::broadcast::broadcast_on();
                let read = read(&reading);
                if let Some(entry) = cache().get_mut(&reading.server_id) {
                    *entry = Entry {
                        at: Instant::now(),
                        read: Some(read),
                        reading: false,
                        broadcast,
                    };
                }
            });
        }
        if let Some(read) = entry.read.clone() {
            listed.push((computer, read));
        }
    }
    listed
}

/// One computer's projects and open sessions, asked of that computer directly.
fn read(computer: &ConnectedComputer) -> Read {
    if computer.waiting_message().is_some() {
        return Read::Unavailable("Waiting for approval");
    }
    // A computer registers its address only while Agent access is on for it (Settings > Devices).
    if !computer.agent_access {
        return Read::Unavailable("Agent access is off");
    }
    let list = |key: &str, answer: Option<Value>| answer?.get(key)?.as_array().cloned();
    let projects = list(
        "projects",
        crate::server::remote_rpc(computer, "/api/listProjects", json!({ "slim": true })),
    );
    let sessions = list(
        "sessions",
        crate::server::remote_rpc(
            computer,
            "/api/listSessions",
            json!({ "includeStopped": false, "slim": true }),
        ),
    );
    match (projects, sessions) {
        (Some(projects), Some(sessions)) => {
            let now = chrono::Utc::now().timestamp_millis();
            let rows =
                crate::live_activity::runtime::rows_only_of_remote(&projects, &sessions, now);
            Read::Grouped(super::status::grouped(&rows))
        }
        _ => Read::Unavailable("Can't be reached right now"),
    }
}
