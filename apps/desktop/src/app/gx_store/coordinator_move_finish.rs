//! Coordinators whose move lost its connection half way: when a computer connects, this app asks
//! every computer it is connected to what is unfinished between them, and goes on with it
//! (coordinator_carry.rs). It also tells workers on a third computer where their coordinator is.

use std::collections::HashMap;
use std::time::Duration;

use ghostex_gx_core::MachineId;
use serde_json::{Value, json};

use super::GxRpcError;
use super::coordinator_carry::{Between, Side, is_missing};
use super::coordinator_move::{ask_step, not_connected};
use super::git::calls::Remote;
use crate::GhostexGpuiApp;

/// A computer that just connected answers what the window needs first.
const AFTER_CONNECTING: Duration = Duration::from_secs(5);
/// Until the sidebar has heard what the last step changed.
const UNTIL_LISTED: Duration = Duration::from_secs(2);
/// How long what couldn't be finished waits for the next try.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct MovesLeft {
    running: bool,
    /// Another computer connected meanwhile.
    again: bool,
}

/// A computer, and how it is asked.
struct Computer<R> {
    name: String,
    remote: R,
}

/// A computer and what it answered to `list`.
struct Listed<R> {
    name: String,
    remote: R,
    list: Value,
}

impl<R> Listed<R> {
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
fn is_something<R>(old: &Listed<R>, new: &Listed<R>) -> bool {
    let copies = |of: &Listed<R>| of.rows("copies").next().is_some();
    // A copy that sleeps and hasn't told yet what it did.
    let tells = |of: &Listed<R>, other: &Listed<R>| {
        of.rows("asleep")
            .any(|row| row["other"]["serverId"].as_str() == Some(other.server_id()))
    };
    // Its coordinator is on the new one, and they still have to follow.
    let follow = (new.rows("crews")).any(|crew| crew["serverId"].as_str() == Some(old.server_id()));
    old.has("released", new)
        || new.has("received", old)
        || follow
        || (copies(old) && copies(new))
        || tells(old, new)
        || tells(new, old)
}

/// Answers whether something is left for another time. A computer that gives no answer now, as right
/// after its connection was lost, may have any step of a move still to do.
async fn finish<R: Clone>(
    computers: Vec<Computer<R>>,
    ask_step: &impl AsyncFn(R, Value) -> Result<Value, GxRpcError>,
    wait: &impl AsyncFn(Duration),
) -> bool {
    let mut listed = Vec::new();
    let mut left = false;
    for Computer { name, remote } in computers {
        let list = ask_step(remote.clone(), json!({ "action": "list" })).await;
        left |= is_missing(&list);
        // One from before coordinators could move has none.
        if let Ok(list) = list {
            listed.push(Listed { name, remote, list });
        }
    }
    let by_server: HashMap<&str, &R> = listed
        .iter()
        .map(|computer| (computer.server_id(), &computer.remote))
        .collect();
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
                wait: async |time| wait(time).await,
            };
            left |= between.finish_what_was_left(&old.name).await;
        }
    }
    for home in &listed {
        for coordinator in home.rows("arrived") {
            left |= tell_workers(home.server_id(), coordinator, &by_server, ask_step).await;
        }
    }
    left
}

fn chat_ref(server: &str, chat: &Value) -> String {
    let [project, session] =
        ["projectId", "sessionId"].map(|key| chat[key].as_str().unwrap_or_default());
    format!("{server}:{project}:{session}")
}

/// Its workers on other computers name it as it is called now, where those are connected. Answers
/// whether one of them gave no answer.
async fn tell_workers<R: Clone>(
    home: &str,
    coordinator: &Value,
    by_server: &HashMap<&str, &R>,
    ask_step: &impl AsyncFn(R, Value) -> Result<Value, GxRpcError>,
) -> bool {
    let mut left = false;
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
            left |= is_missing(&ask_step((*remote).clone(), follow).await);
        }
    }
    left
}

impl GhostexGpuiApp {
    /// This computer and those connected to it now.
    fn computers_for_moves(&self) -> Vec<Computer<Remote>> {
        let others = self.gx_store.remote.machine_ids();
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
                    // The workers this app is bringing now: it comes here again after the last one.
                    let brings = this.gx_store.coordinator_crews_on_the_way > 0;
                    this.gx_store.coordinator_moves_left.running = !brings;
                    (!brings).then(|| this.computers_for_moves())
                }) else {
                    return;
                };
                let Some(computers) = computers else {
                    return;
                };
                let alone = computers.len() < 2;
                let wait = async |time| executor.timer(time).await;
                let left = !alone && finish(computers, &ask_step, &wait).await;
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
                    (false, false) => {
                        executor.timer(UNTIL_LISTED).await;
                        let _ = this.update(cx, |this, cx| {
                            // Meanwhile another pass may have begun, which says it then.
                            if !this.gx_store.coordinator_moves_left.running {
                                this.coordinator_moves_are_finished(cx);
                            }
                        });
                        return;
                    }
                };
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(server: &str, unfinished: Value, copies: Value) -> Listed<()> {
        Listed {
            name: server.to_string(),
            remote: (),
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
        let mut asleep = nothing();
        asleep.list["asleep"] = json!([{ "id": "a", "other": { "serverId": "S1a" } }]);
        assert!(is_something(&listed("S1a", json!([]), json!([])), &asleep));
        let copy = || json!([{ "id": "a", "line": [] }]);
        assert!(is_something(
            &listed("S1a", json!([]), copy()),
            &listed("S2b", json!([]), copy())
        ));
    }

    #[test]
    fn a_move_is_finished_once_the_lost_computer_answers_again() {
        use std::cell::{Cell, RefCell};

        for silent in ["S1a", "S2b"] {
            let connected = Cell::new(false);
            let asked = RefCell::new(Vec::new());
            let ask = async |server: &'static str, step: Value| {
                let action = step["action"].as_str().unwrap_or_default().to_string();
                if server == silent && !connected.get() {
                    return Err(not_connected());
                }
                asked.borrow_mut().push(format!("{server} {action}"));
                let closed = asked.borrow().iter().any(|step| step == "S1a close");
                Ok(match (server, action.as_str()) {
                    (_, "list") if closed => json!({ "serverId": server }),
                    ("S1a", "list") => json!({ "serverId": server, "unfinished": [{
                        "moveId": "m1", "side": "old", "state": "released", "seal": "s",
                        "projectId": "P1", "sessionId": "G1", "counts": {},
                        "other": { "serverId": "S2b", "projectId": "P1", "sessionId": "G9" },
                    }] }),
                    ("S2b", "list") => json!({ "serverId": server, "unfinished": [{
                        "moveId": "m1", "side": "new", "state": "received",
                        "projectId": "P1", "sessionId": "G9", "other": { "serverId": "S1a" },
                    }] }),
                    (_, "handOver") => json!({ "key": "the key" }),
                    (_, "mail") => json!({ "messages": [] }),
                    _ => json!({}),
                })
            };
            let pass = || {
                let computers = ["S1a", "S2b"].map(|server| Computer {
                    name: server.to_string(),
                    remote: server,
                });
                futures::executor::block_on(finish(computers.into(), &ask, &async |_| {}))
            };
            assert!(pass(), "{silent} is silent, so it is tried again");
            assert!(!asked.borrow().iter().any(|step| step == "S2b open"));
            connected.set(true);
            assert!(!pass(), "{silent} is back, and it is finished");
            let asked = asked.borrow();
            for step in ["S2b open", "S1a close"] {
                assert_eq!(asked.iter().filter(|it| *it == step).count(), 1, "{step}");
            }
        }
    }
}
