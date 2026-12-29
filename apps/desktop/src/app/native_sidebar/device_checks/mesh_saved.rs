//! The computers saved in this app, as the card and the joining see them (main_card.rs,
//! mesh_join.rs): which of them the user connected here, and what each one says about the others.
use super::mesh::{Shown, Target, call, group_of};
use super::*;
use crate::app::{
    model::GpuiRemoteGxserverRequestTarget,
    owner_security::{
        mesh_sign::{SavedNote, change_saved_note},
        re_added,
    },
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

/// What a computer that was taken out reads.
pub(super) const TOOK_OUT: &str = "You took it out. Add it back in Settings › Devices.";
/// What a saved computer reads that isn't the one it was.
pub(super) const DIFFERENT: &str =
    "It answers as a different computer. Remove it in Settings › Devices, then connect it again.";
/// How long the others are asked who is out before a computer comes in.
const ASKS_FOR: Duration = Duration::from_secs(8);

/// A computer saved in this app.
#[derive(Clone)]
pub(super) struct Saved {
    pub(super) server: String,
    /// Its entry in Settings › Devices.
    pub(super) machine: String,
    pub(super) name: String,
    /// Where it is, for two of the same name.
    pub(super) address: String,
    pub(super) laptop: Option<bool>,
    pub(super) target: Target,
    /// Connected here just now, so it may be on its way in.
    pub(super) fresh: bool,
    /// Connected here in this run of the app.
    pub(super) here: bool,
}

/// This run's part of what [`remember`] notes.
#[derive(Default)]
struct Run {
    connected: HashSet<String>,
    /// When the user last connected each.
    clicked: HashMap<String, Instant>,
    uninvited: HashSet<String>,
}

static RUN: LazyLock<Mutex<Run>> = LazyLock::new(Default::default);

fn run() -> std::sync::MutexGuard<'static, Run> {
    RUN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The user added or connected `machine` here. Every way of adding one in this app says so: an
/// entry nobody said it of came by itself.
pub(crate) fn connected_here(machine: &str, cx: &gpui::App) {
    connected_at(machine, Instant::now(), cx);
}

/// As [`connected_here`], with a click at `clicked`.
pub(super) fn connected_at(machine: &str, clicked: Instant, cx: &gpui::App) {
    {
        let mut run = run();
        let last = run.clicked.entry(machine.to_owned()).or_insert(clicked);
        *last = clicked.max(*last);
    }
    known_here(machine, cx);
}

/// When the user last connected `machine` here.
pub(super) fn last_clicked(machine: &str) -> Option<Instant> {
    run().clicked.get(machine).copied()
}

/// Whether the user connected `machine` here after `since`.
pub(super) fn connected_since(machine: &str, since: Instant) -> bool {
    last_clicked(machine).is_some_and(|at| at > since)
}

/// `machine` is one the user added, whenever that was.
pub(super) fn known_here(machine: &str, cx: &gpui::App) {
    {
        let mut run = run();
        run.uninvited.remove(machine);
        run.connected.insert(machine.to_owned());
    }
    let machine = machine.to_owned();
    note_saved(cx, move |note| {
        note.uninvited.retain(|one| *one != machine);
        if let Some(known) = &mut note.known
            && !known.contains(&machine)
        {
            known.push(machine);
        }
    });
}

/// `machine` asked to be saved here, and nobody approved that in this app.
pub(super) fn came_by_itself(machine: &str, cx: &gpui::App) {
    {
        let mut run = run();
        if run.connected.contains(machine) {
            return;
        }
        run.uninvited.insert(machine.to_owned());
    }
    let machine = machine.to_owned();
    note_saved(cx, move |note| {
        if !note.uninvited.contains(&machine) {
            note.uninvited.push(machine);
        }
    });
}

/// Kept at once, so it still holds when the app closes before the next look.
fn note_saved(cx: &gpui::App, change: impl FnOnce(&mut SavedNote) + Send + 'static) {
    cx.background_executor()
        .spawn(async move {
            if let Err(error) = change_saved_note(change) {
                log::warn!("could not note a saved computer: {error}");
            }
        })
        .detach();
}

/// Notes the computers `saved` now, and which of them came by themselves: each one that nobody
/// added in this app (`connected` in this run), whenever it turned up. The ones from before this
/// was noted count as the user's.
fn sort_out(
    note: &mut SavedNote,
    saved: &HashSet<String>,
    connected: &HashSet<String>,
    uninvited: HashSet<String>,
) {
    let new = |machine: &&String| {
        let known = note.known.as_ref();
        known.is_some_and(|known| !known.contains(machine))
    };
    let mut by_itself: Vec<String> = saved.iter().filter(new).cloned().collect();
    by_itself.extend(uninvited);
    by_itself.append(&mut note.uninvited);
    by_itself.retain(|machine| saved.contains(machine) && !connected.contains(machine));
    by_itself.sort();
    by_itself.dedup();
    note.uninvited = by_itself;
    let mut known: Vec<String> = saved.iter().cloned().collect();
    known.sort();
    note.known = Some(known);
}

/// The computers saved now that came by themselves ([`sort_out`]). Reads the OS key store.
pub(super) fn remember() -> Vec<String> {
    let Some(saved) = re_added::configured_machine_ids() else {
        return vec![];
    };
    let (connected, uninvited) = {
        let run = run();
        (run.connected.clone(), run.uninvited.clone())
    };
    match change_saved_note(|note| sort_out(note, &saved, &connected, uninvited)) {
        Ok(note) => note.uninvited,
        Err(error) => {
            log::warn!("could not note the saved computers: {error}");
            run().uninvited.iter().cloned().collect()
        }
    }
}

/// `saved` with each computer once: the entry this app knows best, and one that is connected.
pub(super) fn each_once(mut saved: Vec<Saved>) -> Vec<Saved> {
    saved.sort_by_key(|one| (!re_added::is_pinned(&one.machine), one.target.is_none()));
    let mut seen = HashSet::new();
    saved.retain(|one| seen.insert(one.server.clone()));
    saved.sort_by_key(|one| (one.name.to_lowercase(), one.server.clone()));
    saved
}

/// Whether the computer behind `status` took `server` out.
fn took_out_there(status: &Value, server: &str) -> bool {
    let blocked = status["blocked"].as_array();
    let mut blocked = blocked.into_iter().flatten();
    blocked.any(|block| block["serverId"] == server && block["why"] == "removed")
        || group_of(status).is_some_and(|mesh| {
            let mut members = mesh.members().iter();
            mesh.was_removed(server) && !members.any(|m| m.member.end.server_id == server)
        })
}

/// The computers that `status`'s computer took out or left switched off.
pub(super) fn shut_there(status: &Value, server: &str) -> bool {
    let blocked = status["blocked"].as_array();
    let mut blocked = blocked.into_iter().flatten();
    took_out_there(status, server)
        || blocked.any(|block| block["serverId"] == server && block["why"] == "off")
}

/// What the computers this app is connected to say about each other. A removal counts wherever it
/// was made, not only in the group of this computer.
#[derive(Default)]
pub(super) struct Others(Vec<(String, Value)>);

impl Others {
    pub(super) fn new<'a>(answers: impl Iterator<Item = (&'a str, &'a Value)>) -> Self {
        Self(answers.map(|(id, s)| (id.to_owned(), s.clone())).collect())
    }

    /// Asks `targets`; one that doesn't answer in time says nothing.
    pub(super) async fn ask(
        executor: &gpui::BackgroundExecutor,
        targets: &[(String, GpuiRemoteGxserverRequestTarget)],
    ) -> Self {
        let asks = targets.iter().map(async |(server, target)| {
            let params = json!({"action":"status","background":true});
            let answer = Box::pin(call(Some(target.clone()), "that computer", params));
            let late = Box::pin(executor.timer(ASKS_FOR));
            match futures::future::select(answer, late).await {
                futures::future::Either::Left((Ok(status), _)) => Some((server.clone(), status)),
                _ => None,
            }
        });
        let answers = futures::future::join_all(asks).await;
        Self(answers.into_iter().flatten().collect())
    }

    /// One of them took `server` out, or `server` says that it was taken out.
    pub(super) fn took_out(&self, server: &str) -> bool {
        self.0.iter().any(|(who, status)| {
            if who == server {
                status["wasRemoved"] == true
            } else {
                took_out_there(status, server)
            }
        })
    }

    /// Whether Agent access starts on for `server`, as far as anyone knows.
    pub(super) fn starts_on(&self, shown: &Shown, server: &str) -> bool {
        let mut others = self.0.iter().filter(|(who, _)| who != server);
        shown.starts_on(server)
            && !self.took_out(server)
            && !others.any(|(_, status)| shut_there(status, server))
    }
}

/// Where a saved computer is, short enough for a row.
fn address(machine: &Value) -> String {
    let user = text(machine, "sshUser");
    let host = text(machine, "sshHost");
    let place = if host.is_empty() {
        let code: String = text(machine, "easyConnectAddress")
            .chars()
            .take(8)
            .collect();
        format!("Easy Connect {code}")
    } else {
        host.to_owned()
    };
    if user.is_empty() {
        place
    } else {
        format!("{user}@{place}")
    }
}

impl GhostexGpuiApp {
    /// The computers saved here that have said who they are. One saved twice is in it twice
    /// ([`each_once`]).
    pub(super) fn saved_for_card(&self) -> Vec<Saved> {
        let targets = self.collect_pair_remote_targets();
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let saved = settings.object().get("remoteMachines");
        // One whose removal runs or stopped halfway is saved still, but nobody wants it.
        let removal = self.native_sidebar.checks.removal.as_ref();
        let leaving = removal.filter(|remove| remove.unfinished());
        let leaving = leaving.and_then(|remove| remove.saved_as());
        let mut out: Vec<Saved> = vec![];
        for machine in saved.and_then(Value::as_array).into_iter().flatten() {
            let id = machine["id"].as_str().unwrap_or_default();
            if id.is_empty()
                || leaving == Some(id)
                || machine["disabled"] == true
                || self.is_this_computer(id)
            {
                continue;
            }
            let server =
                crate::app::remote_conn::connected_computers::gpui_remote_machine_server_id(id)
                    .or_else(|| re_added::first_server_id(id));
            let Some(server) = server.filter(|server| !server.is_empty()) else {
                continue;
            };
            let target = targets
                .iter()
                .find(|(_, target)| target.machine_id == id)
                .map(|(_, target)| target.clone());
            let since = self.main_card.connected_for(id);
            out.push(Saved {
                name: device_name(machine).to_owned(),
                address: address(machine),
                laptop: super::main_card::is_laptop(id),
                target,
                fresh: since.is_some_and(|since| since < super::main_card::BRINGS_IN_WITHIN),
                here: since.is_some(),
                machine: id.to_owned(),
                server,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_nobody_added_here_came_by_itself_whenever_it_turns_up() {
        let set = |all: &[&str]| {
            all.iter()
                .map(|one| (*one).to_owned())
                .collect::<HashSet<_>>()
        };
        let mut note = SavedNote::default();
        // Those from before this was noted count as the user's.
        sort_out(&mut note, &set(&["old"]), &set(&[]), set(&[]));
        assert!(note.uninvited.is_empty());
        // Later in the same run: one the user added, and one that only turned up.
        let saved = set(&["old", "added", "slipped-in"]);
        sort_out(&mut note, &saved, &set(&["added"]), set(&[]));
        assert_eq!(note.uninvited, ["slipped-in"]);
        // It stays that way until the user connects it.
        sort_out(&mut note, &saved, &set(&[]), set(&[]));
        assert_eq!(note.uninvited, ["slipped-in"]);
        sort_out(&mut note, &saved, &set(&["slipped-in"]), set(&[]));
        assert!(note.uninvited.is_empty());
    }
}
