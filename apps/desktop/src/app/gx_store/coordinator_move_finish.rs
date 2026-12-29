//! Coordinators whose move lost its connection half way: when a computer connects, this app asks
//! every computer it is connected to what is unfinished between them, and goes on with it
//! (coordinator_carry.rs). It also tells workers on a third computer where their coordinator is.

use std::collections::HashMap;
use std::time::Duration;

use ghostex_gx_core::MachineId;
use serde_json::{Value, json};

use super::coordinator_carry::{Between, Side};
use super::coordinator_move::{ask_step, not_connected};
use super::git::calls::Remote;
use crate::GhostexGpuiApp;

/// A computer that just connected answers what the window needs first.
const AFTER_CONNECTING: Duration = Duration::from_secs(5);
/// How long what couldn't be finished waits for the next try.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct MovesLeft {
    running: bool,
    /// Another computer connected meanwhile.
    again: bool,
}

struct Computer {
    name: String,
    remote: Remote,
}

/// A computer and what it answered to `list`.
struct Listed {
    name: String,
    remote: Remote,
    list: Value,
}

impl Listed {
    fn server_id(&self) -> &str {
        self.list["serverId"].as_str().unwrap_or_default()
    }

    fn rows(&self, name: &str) -> impl Iterator<Item = &Value> {
        self.list[name].as_array().into_iter().flatten()
    }

    fn has(&self, state: &str, other: &Self) -> bool {
        self.rows("unfinished").any(|row| {
            row["state"] == state && row["other"]["serverId"].as_str() == Some(other.server_id())
        })
    }
}

/// Whether anything between the two may have to be done, with `old` the one a coordinator leaves.
fn is_something(old: &Listed, new: &Listed) -> bool {
    let copies = |of: &Listed| of.rows("copies").next().is_some();
    old.has("released", new) || new.has("received", old) || (copies(old) && copies(new))
}

/// Answers whether something is left for another time.
async fn finish(computers: Vec<Computer>, executor: &gpui::BackgroundExecutor) -> bool {
    let mut listed = Vec::new();
    for Computer { name, remote } in computers {
        // One without an answer, or from before coordinators could move, has nothing to finish now.
        if let Ok(list) = ask_step(remote.clone(), json!({ "action": "list" })).await {
            listed.push(Listed { name, remote, list });
        }
    }
    let by_server: HashMap<&str, &Remote> = listed
        .iter()
        .map(|computer| (computer.server_id(), &computer.remote))
        .collect();
    let mut left = false;
    for old in &listed {
        for new in &listed {
            if old.server_id() == new.server_id() || !is_something(old, new) {
                continue;
            }
            let between = Between {
                ask: async |side, step| {
                    let remote = match &side {
                        Side::Old => Some(&old.remote),
                        Side::New => Some(&new.remote),
                        Side::At(server) => by_server.get(server.as_str()).copied(),
                    };
                    match remote {
                        Some(remote) => ask_step(remote.clone(), step).await,
                        None => Err(not_connected()),
                    }
                },
                wait: async |time| executor.timer(time).await,
            };
            left |= between.finish_what_was_left(&old.name).await;
        }
    }
    for home in &listed {
        for coordinator in home.rows("arrived") {
            tell_workers(home.server_id(), coordinator, &by_server).await;
        }
    }
    left
}

fn chat_ref(server: &str, chat: &Value) -> String {
    let [project, session] =
        ["projectId", "sessionId"].map(|key| chat[key].as_str().unwrap_or_default());
    format!("{server}:{project}:{session}")
}

/// Its workers on other computers name it as it is called now, where those are connected.
async fn tell_workers(home: &str, coordinator: &Value, by_server: &HashMap<&str, &Remote>) {
    let before = &coordinator["other"];
    let from = chat_ref(before["serverId"].as_str().unwrap_or_default(), before);
    let to = chat_ref(home, coordinator);
    for worker in coordinator["workers"].as_array().into_iter().flatten() {
        let server = worker["serverId"].as_str().unwrap_or_default();
        if let Some(remote) = by_server.get(server) {
            let follow = json!({
                "action": "follow", "from": from, "to": to,
                "projectId": worker["projectId"], "sessionId": worker["sessionId"],
            });
            // Told again the next time.
            let _ = ask_step((*remote).clone(), follow).await;
        }
    }
}

impl GhostexGpuiApp {
    /// This computer and those connected to it now.
    fn computers_for_moves(&self) -> Vec<Computer> {
        let others = self.gx_store.remote.clients.keys();
        let machines = others.map(|id| MachineId::Remote(id.clone()));
        std::iter::once(MachineId::Local)
            .chain(machines)
            .filter_map(|machine| {
                Some(Computer {
                    remote: self.gx_store_chat_move_remote(&machine)?,
                    name: self.computer_called(&machine),
                })
            })
            .collect()
    }

    /// Goes on with what is unfinished between the connected computers, until nothing is left.
    pub(super) fn finish_coordinator_moves(&mut self, cx: &mut gpui::Context<Self>) {
        // A web page is connected to its own computer only.
        if cfg!(ghostex_web) {
            return;
        }
        let moves = &mut self.gx_store.coordinator_moves_left;
        if std::mem::replace(&mut moves.running, true) {
            moves.again = true;
            return;
        }
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut pause = AFTER_CONNECTING;
            loop {
                executor.timer(pause).await;
                let Ok(computers) = this.update(cx, |this, _| {
                    this.gx_store.coordinator_moves_left.again = false;
                    this.computers_for_moves()
                }) else {
                    return;
                };
                let alone = computers.len() < 2;
                let left = !alone && finish(computers, &executor).await;
                let Ok(again) = this.update(cx, |this, _| {
                    let moves = &mut this.gx_store.coordinator_moves_left;
                    moves.running = left || moves.again;
                    moves.again
                }) else {
                    return;
                };
                pause = match (again, left) {
                    (true, _) => AFTER_CONNECTING,
                    (false, true) => TRY_AGAIN_AFTER,
                    (false, false) => return,
                };
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(server: &str, unfinished: Value, copies: Value) -> Listed {
        Listed {
            name: server.to_string(),
            remote: None,
            list: json!({ "serverId": server, "unfinished": unfinished, "copies": copies }),
        }
    }

    #[test]
    fn computers_with_nothing_between_them_are_left_alone() {
        let row = |state: &str, other: &str| json!([{ "moveId": "m1", "state": state, "other": { "serverId": other } }]);
        let nothing = || listed("S2b", json!([]), json!([]));
        assert!(!is_something(
            &listed("S1a", json!([]), json!([])),
            &nothing()
        ));
        // Its agent just stopped, and the app that carries it is at it.
        assert!(!is_something(
            &listed("S1a", row("packed", "S2b"), json!([])),
            &nothing()
        ));
        assert!(is_something(
            &listed("S1a", row("released", "S2b"), json!([])),
            &nothing()
        ));
        assert!(!is_something(
            &listed("S1a", row("released", "S3c"), json!([])),
            &nothing()
        ));
        assert!(is_something(
            &nothing(),
            &listed("S1a", row("received", "S2b"), json!([]))
        ));
        let copy = || json!([{ "id": "a", "line": [] }]);
        assert!(is_something(
            &listed("S1a", json!([]), copy()),
            &listed("S2b", json!([]), copy())
        ));
    }
}
