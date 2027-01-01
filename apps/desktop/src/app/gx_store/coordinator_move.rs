//! Coordinator > Move Coordinator…: opens its window (window/move_coordinator_modal.rs, with the
//! user's decision) and keeps it in step with the computers the sidebar lists. Only the desktop
//! app moves one: it is connected to both computers, and a Ghostex web page only to its own.

use std::time::Duration;

use ghostex_gx_core::{
    LOCAL_MACHINE_ID, MACHINE_STATE_CONNECTED, MachineId, RowWork, SessionKey,
    machine_state_is_busy,
};
use ghostex_i18n::{tr, tr_args};
use serde_json::{Value, json};

use super::GxRpcError;
use super::coordinator_carry::{Arrived, Between, Follower, Side, Stopped, Trip};
use super::coordinator_crew::Crew;
use super::git::calls::{self, Remote};
use super::unified_new_session::no_project_row;
use crate::GhostexGpuiApp;
use crate::app::gx_chat::session_directory::place_icon;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::{
    GpuiMoveCoordinatorModalWindow, MOVE_COORDINATOR_MODAL_INITIAL_HEIGHT,
    MOVE_COORDINATOR_MODAL_WIDTH, MoveCoordinatorCommand, MoveCoordinatorRow, MoveCoordinatorState,
};
use gpui::AppContext as _;

/// The coordinator the window is about, and how its move goes.
#[derive(Clone)]
pub(crate) struct CoordinatorMove {
    pub(super) session: SessionKey,
    pub(super) crew: Crew,
    busy: bool,
    /// What its agent is doing, which the move ends: the user is asked first.
    stops: Option<String>,
    error: Option<String>,
    /// The key is out and the connection was lost: it goes on to this computer by itself.
    on_its_way: Option<OnItsWay>,
}

#[derive(Clone)]
struct OnItsWay {
    name: String,
    computer: String,
    /// None while this app doesn't know which of its computers that is.
    machine: Option<MachineId>,
    /// The move's id once the window was opened again for it: only then it offers to start the
    /// coordinator here, not in the moment the connection is lost.
    move_id: Option<String>,
}

/// The move that took this coordinator away from here and isn't over: its id and where it goes.
fn left_here<'a>(list: &'a Value, session: &SessionKey) -> Option<(&'a str, &'a Value)> {
    let rows = list["unfinished"].as_array()?;
    let row = rows.iter().find(|row| {
        row["side"] == "old"
            && row["state"] == "released"
            && row["projectId"] == *session.project_id
            && row["sessionId"] == *session.session_id
    })?;
    Some((row["moveId"].as_str()?, &row["other"]))
}

impl CoordinatorMove {
    fn moving(&self) -> bool {
        self.busy || self.on_its_way.is_some()
    }
}

const MOVE_PATH: &str = "/api/coordinatorMove";
/// Stopping the agent, reading a long chat and carrying its files take a while.
const STEP_TIMEOUT: Duration = Duration::from_secs(180);

/// One step on one computer.
pub(super) async fn ask_step(remote: Remote, step: Value) -> Result<Value, GxRpcError> {
    let short = matches!(step["action"].as_str(), Some("renew" | "list" | "follow"));
    calls::call(remote, MOVE_PATH, step, (!short).then_some(STEP_TIMEOUT)).await
}

pub(super) fn not_connected() -> GxRpcError {
    GxRpcError::unanswered(MOVE_PATH, "That computer isn't connected.")
}

pub(super) fn machine_of(machine_id: &str) -> MachineId {
    match machine_id {
        LOCAL_MACHINE_ID => MachineId::Local,
        id => MachineId::Remote(id.to_string()),
    }
}

fn lost_on_the_way() -> String {
    tr(
        "The connection was lost on the way. It goes on by itself when both computers are connected.",
    )
    .to_string()
}

impl GhostexGpuiApp {
    pub(super) fn open_move_coordinator(
        &mut self,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        // Opened again while it is on its way: the window says so.
        let under_way = (self.gx_store.coordinator_move.take())
            .filter(|about| about.moving() && about.session == session);
        let about = under_way.unwrap_or(CoordinatorMove {
            session,
            crew: Crew::default(),
            busy: false,
            stops: None,
            error: None,
            on_its_way: None,
        });
        let state = self.move_coordinator_state(&about);
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| match command {
            MoveCoordinatorCommand::Move { machine_id, stop } => {
                app.move_coordinator_to(machine_id, stop, cx)
            }
            MoveCoordinatorCommand::Crew {
                machine_id,
                on,
                days,
            } => app.move_coordinator_crew(machine_id, on, days, cx),
            MoveCoordinatorCommand::StartHere => app.start_coordinator_here(cx),
            MoveCoordinatorCommand::Cancel => {
                app.release_native_app_modal_window(GpuiAppModalKind::MoveCoordinator, cx)
            }
        });
        self.open_native_app_modal(
            GpuiAppModalKind::MoveCoordinator,
            MOVE_COORDINATOR_MODAL_WIDTH,
            MOVE_COORDINATOR_MODAL_INITIAL_HEIGHT,
            move |window, cx| {
                cx.new(|cx| GpuiMoveCoordinatorModalWindow::new(palette, host, state, window, cx))
            },
            cx,
        );
        let looks = !about.busy;
        let session = about.session.clone();
        self.gx_store.coordinator_move = Some(about);
        if looks {
            self.look_for_coordinator_on_its_way(session, cx);
        }
    }

    /// Whether an earlier move of this coordinator still waits for the other computer. This app may
    /// have been closed since.
    fn look_for_coordinator_on_its_way(
        &mut self,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(remote) = self.gx_store_chat_move_remote(&session.machine) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let list = ask_step(remote, json!({ "action": "list" })).await;
            let Ok(list) = list else {
                return;
            };
            let Some((move_id, other)) = left_here(&list, &session) else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let [server, project, chat, computer] =
                    ["serverId", "projectId", "sessionId", "computer"]
                        .map(|name| other[name].as_str().unwrap_or_default());
                let store = this.gx_store.core.presentation();
                let machine = store.machine_for_server_session(server, project, chat);
                let on_its_way = OnItsWay {
                    name: this.coordinator_known_title(&session),
                    computer: computer.to_string(),
                    machine,
                    move_id: Some(move_id.to_string()),
                };
                if let Some(about) = (this.gx_store.coordinator_move.as_mut())
                    .filter(|about| about.session == session && !about.busy)
                {
                    about.on_its_way = Some(on_its_way);
                    about.error = Some(lost_on_the_way());
                    this.refresh_move_coordinator(cx);
                }
            });
        })
        .detach();
    }

    /// The user's word that the other computer won't come back. Should it, the copy there goes to
    /// sleep (server/src/coordinator_move/ledger.rs).
    fn start_coordinator_here(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((session, move_id)) = (self.gx_store.coordinator_move.as_ref())
            .filter(|about| !about.busy)
            .and_then(|about| {
                let move_id = about.on_its_way.as_ref()?.move_id.clone()?;
                Some((about.session.clone(), move_id))
            })
        else {
            return;
        };
        let Some(remote) = self.gx_store_chat_move_remote(&session.machine) else {
            let line = tr("That computer isn't connected.").to_string();
            self.say_move_coordinator(&session, false, None, Some(line), cx);
            return;
        };
        self.say_move_coordinator(&session, true, None, None, cx);
        cx.spawn(async move |this, cx| {
            let step = json!({ "action": "takeBack", "moveId": move_id, "forced": true });
            let result = ask_step(remote, step).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(_) => {
                    let about_it = (this.gx_store.coordinator_move.as_ref())
                        .is_some_and(|about| about.session == session);
                    if about_it {
                        this.gx_store.coordinator_move = None;
                    }
                    if about_it
                        && this.native_app_modal_kind() == Some(GpuiAppModalKind::MoveCoordinator)
                    {
                        this.remove_native_app_modal_window(cx);
                    }
                    let focus = json!({
                        "type": "focusSession", "sessionId": session.to_sidebar_session_id(),
                    });
                    this.dispatch_native_sidebar_command(focus, cx);
                }
                Err(error) => {
                    this.say_move_coordinator(&session, false, None, Some(error.message), cx);
                }
            });
        })
        .detach();
    }

    fn is_computer_connected(&self, machine: Option<&MachineId>) -> bool {
        machine.is_some_and(|machine| self.gx_store_chat_move_remote(machine).is_some())
    }

    /// The sidebar's list changed: a computer came or went, a worker finished, or a coordinator that
    /// was on its way has left.
    pub(super) fn refresh_move_coordinator(&mut self, cx: &mut gpui::Context<Self>) {
        self.say_coordinator_has_left(cx);
        if self.native_app_modal_kind() != Some(GpuiAppModalKind::MoveCoordinator) {
            return;
        }
        let Some(about) = self.gx_store.coordinator_move.clone() else {
            return;
        };
        let state = self.move_coordinator_state(&about);
        self.update_native_app_modal(
            GpuiAppModalKind::MoveCoordinator,
            cx,
            |modal: &mut GpuiMoveCoordinatorModalWindow, _, cx| modal.set_state(state, cx),
        );
    }

    /// One that lost its connection half way is no longer listed where it was, so it is on the other
    /// computer: its window has nothing more to say.
    fn say_coordinator_has_left(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((session, to)) = (self.gx_store.coordinator_move.as_ref())
            .and_then(|about| Some((about.session.clone(), about.on_its_way.clone()?)))
        else {
            return;
        };
        let store = self.gx_store.core.presentation();
        let has_left = store.loaded(&session.machine).is_some_and(|loaded| {
            (loaded.server_session(&session.project_id, &session.session_id)).is_none()
        });
        if !has_left {
            return;
        }
        self.gx_store.coordinator_move = None;
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::MoveCoordinator) {
            self.remove_native_app_modal_window(cx);
        }
        self.say_coordinator_is_there(&to.name, &to.computer, cx);
    }

    /// Nothing is left to finish between the connected computers. One that is still here was taken
    /// back.
    pub(super) fn coordinator_moves_are_finished(&mut self, cx: &mut gpui::Context<Self>) {
        self.say_coordinator_has_left(cx);
        let both = (self.gx_store.coordinator_move.as_ref()).is_some_and(|about| {
            let there = (about.on_its_way.as_ref()).and_then(|to| to.machine.as_ref());
            self.is_computer_connected(Some(&about.session.machine))
                && self.is_computer_connected(there)
        });
        // Without one of them nobody knows yet: its next connection asks again.
        if both && let Some(about) = self.gx_store.coordinator_move.as_mut() {
            about.on_its_way = None;
            about.error = None;
            self.refresh_move_coordinator(cx);
        }
    }

    fn say_coordinator_is_there(
        &mut self,
        name: &str,
        computer: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let title = tr_args(
            "{name} is on {computer} now",
            &[("name", name), ("computer", computer)],
        );
        self.receive_gpui_sidebar_toast_bridge_message(
            &json!({ "type": "toast", "level": "success", "title": title }),
            cx,
        );
    }

    fn move_coordinator_state(&self, about: &CoordinatorMove) -> MoveCoordinatorState {
        let session = &about.session;
        let rows = (self.gx_store.sidebar_list.last_inputs.host.machines)
            .iter()
            .filter(|tab| tab.fed && !tab.this_computer)
            .filter_map(|tab| {
                let machine = machine_of(&tab.machine_id);
                if machine == session.machine {
                    return None;
                }
                let online = tab.state == MACHINE_STATE_CONNECTED;
                let usable = online && self.same_project_on(session, &machine).is_some();
                let line = match (online, usable) {
                    (false, _) if machine_state_is_busy(&tab.state) => tr("Connecting…"),
                    (false, _) => tr("Offline"),
                    (true, true) => tr("Online, has this project"),
                    (true, false) => tr("This project isn't there"),
                };
                Some(MoveCoordinatorRow {
                    machine_id: tab.machine_id.clone(),
                    name: tab.label.clone(),
                    icon: place_icon(&tab.machine_id),
                    line: line.to_string(),
                    usable,
                })
            })
            .collect();
        let workers = ghostex_gx_core::coordinator_open_workers(&self.gx_store.core, session);
        MoveCoordinatorState {
            coordinator: self.coordinator_known_title(session),
            rows,
            moves: tr("The chat, goal, notes, rules, open work").to_string(),
            crew: (workers > 0).then(|| about.crew.drawn()),
            stays: match workers - workers.min(about.crew.followers().len()) {
                0 => tr("Finished work").to_string(),
                1 => tr("Finished work, and 1 worker that reports to it there").to_string(),
                count => tr_args(
                    "Finished work, and {count} workers that report to it there",
                    &[("count", &count.to_string())],
                ),
            },
            stops: about.stops.clone(),
            busy: about.moving(),
            start_here: (about.on_its_way.as_ref())
                .filter(|to| !about.busy && to.move_id.is_some())
                .filter(|to| !self.is_computer_connected(to.machine.as_ref()))
                .map(|to| {
                    tr_args(
                        "Only if {computer} won't come back. Two would work at once.",
                        &[("computer", &to.computer)],
                    )
                }),
            error: about.error.clone(),
        }
    }

    /// The name of a computer as the user knows it.
    pub(super) fn computer_called(&self, machine: &MachineId) -> String {
        match machine {
            MachineId::Local => super::machine_short_names::local_computer_name(),
            machine => self
                .coordinator_remote_computer_name(machine)
                .unwrap_or_else(|| tr("the other computer").to_string()),
        }
    }

    /// The window's Move. `stop` when it said what the move ends.
    fn move_coordinator_to(
        &mut self,
        machine_id: String,
        stop: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some((session, crew_ready)) = (self.gx_store.coordinator_move.as_ref())
            .filter(|about| !about.moving())
            .map(|about| (about.session.clone(), about.crew.ready_for(&machine_id)))
        else {
            return;
        };
        if !crew_ready {
            self.refresh_move_coordinator(cx);
            return;
        }
        let machine = machine_of(&machine_id);
        let remotes = (
            self.gx_store_chat_move_remote(&session.machine),
            self.gx_store_chat_move_remote(&machine),
            self.same_project_on(&session, &machine),
        );
        let (Some(source), Some(target), Some(to_project)) = remotes else {
            let line = tr("That computer isn't connected.").to_string();
            self.say_move_coordinator(&session, false, None, Some(line), cx);
            return;
        };
        let trip = Trip {
            project_id: session.project_id.clone(),
            session_id: session.session_id.clone(),
            to_project,
            from_name: self.computer_called(&session.machine),
            to_name: self.computer_called(&machine),
            stop,
            crew: (self.gx_store.coordinator_move.as_ref())
                .map(|about| about.crew.followers())
                .unwrap_or_default(),
        };
        self.say_move_coordinator(&session, true, None, None, cx);
        self.gx_store_say_row_work(&session, Some(RowWork::Moving), cx);
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let between = Between {
                ask: async |side, step| match side {
                    Side::Old => ask_step(source.clone(), step).await,
                    Side::New => ask_step(target.clone(), step).await,
                    // Known only to the pass that finishes what was left.
                    Side::At(_) => Err(not_connected()),
                },
                wait: async |time| executor.timer(time).await,
            };
            let result = between.carry(&trip).await;
            let arrived = result.is_ok();
            if arrived {
                // Its row comes with its gxserver's update; the focus finds it then.
                executor.timer(Duration::from_millis(400)).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.gx_store_say_row_work(&session, None, cx);
                let crew = trip.crew.clone();
                this.coordinator_move_ended(&session, &machine, result, crew, cx);
            });
        })
        .detach();
    }

    fn coordinator_move_ended(
        &mut self,
        session: &SessionKey,
        machine: &MachineId,
        result: Result<Arrived, Stopped>,
        crew: Vec<Follower>,
        cx: &mut gpui::Context<Self>,
    ) {
        match result {
            Ok(arrived) => {
                let about_it = (self.gx_store.coordinator_move.as_ref())
                    .is_some_and(|about| about.session == *session);
                let its_window = about_it
                    && self.native_app_modal_kind() == Some(GpuiAppModalKind::MoveCoordinator);
                if about_it {
                    self.gx_store.coordinator_move = None;
                }
                if its_window {
                    self.remove_native_app_modal_window(cx);
                }
                // Elsewhere by now, the user may be typing: that chat stays in front.
                let waits_for_it =
                    its_window || self.gx_store_focused_session().as_ref() == Some(session);
                let old_server = arrived.before.split(':').next().unwrap_or_default();
                let there = (
                    arrived.project_id.clone(),
                    arrived.session_id.clone(),
                    old_server.to_string(),
                );
                let now = SessionKey {
                    machine: machine.clone(),
                    project_id: arrived.project_id,
                    session_id: arrived.session_id,
                };
                if waits_for_it {
                    let focus =
                        json!({ "type": "focusSession", "sessionId": now.to_sidebar_session_id() });
                    self.dispatch_native_sidebar_command(focus, cx);
                } else {
                    let name = self.coordinator_known_title(session);
                    let computer = self.computer_called(machine);
                    self.say_coordinator_is_there(&name, &computer, cx);
                }
                if !crew.is_empty() {
                    let name = self.coordinator_known_title(session);
                    self.bring_coordinator_crew(name, session, machine, there, crew, cx);
                    return;
                }
                // Workers on a third computer hear of it, and a row that is still open closes.
                self.finish_coordinator_moves(cx);
            }
            Err(Stopped::Asks(stops)) => {
                self.say_move_coordinator(session, false, Some(stops), None, cx);
            }
            Err(Stopped::StaysThere(line)) => {
                self.say_move_coordinator(session, false, None, Some(line), cx);
            }
            Err(Stopped::OnItsWay) => {
                let on_its_way = OnItsWay {
                    name: self.coordinator_known_title(session),
                    computer: self.computer_called(machine),
                    machine: Some(machine.clone()),
                    move_id: None,
                };
                if let Some(about) = (self.gx_store.coordinator_move.as_mut())
                    .filter(|about| about.session == *session)
                {
                    about.on_its_way = Some(on_its_way);
                }
                self.say_move_coordinator(session, false, None, Some(lost_on_the_way()), cx);
                self.finish_coordinator_moves(cx);
            }
        }
    }

    /// Says in the window how the move goes. What stopped it is a notice once the window is gone.
    fn say_move_coordinator(
        &mut self,
        session: &SessionKey,
        busy: bool,
        stops: Option<String>,
        error: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let open = self.native_app_modal_kind() == Some(GpuiAppModalKind::MoveCoordinator);
        let about =
            (self.gx_store.coordinator_move.as_mut()).filter(|about| about.session == *session);
        let its_window = open && about.is_some();
        let moving = about
            .as_ref()
            .is_some_and(|about| about.on_its_way.is_some());
        if let Some(about) = about {
            about.busy = busy;
            about.stops = stops.clone();
            about.error = error.clone();
        }
        if its_window {
            self.refresh_move_coordinator(cx);
        } else if let Some(line) = error.or(stops) {
            let name = self.coordinator_known_title(session);
            let title = match moving {
                true => tr_args("{name} is still moving", &[("name", &name)]),
                false => tr_args("{name} didn't move", &[("name", &name)]),
            };
            self.receive_gpui_sidebar_toast_bridge_message(
                &json!({
                    "type": "toast", "level": "warning", "title": title, "description": line,
                }),
                cx,
            );
        }
    }

    /// The coordinator's project as `machine` has it: the same repository's main checkout, and its
    /// No project for one in No project.
    pub(super) fn same_project_on(
        &self,
        session: &SessionKey,
        machine: &MachineId,
    ) -> Option<String> {
        let store = self.gx_store.core.presentation();
        let there = store.loaded(machine)?;
        let here = match &session.machine {
            MachineId::Local => LOCAL_MACHINE_ID,
            MachineId::Remote(id) => id.as_str(),
        };
        if self.gx_store_is_no_project_target(here, &session.project_id) {
            return no_project_row(there.projects()).map(|project| project.project_id.clone());
        }
        let repo = self.gx_store_repo_key_of(&session.machine, &session.project_id)?;
        let mut same: Vec<_> = (there.projects().iter())
            .filter(|project| {
                self.gx_store_repo_key_of(machine, &project.project_id)
                    .is_some_and(|key| key == repo)
            })
            .collect();
        same.sort_by_key(|project| project.worktree.is_some());
        same.first().map(|project| project.project_id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_coordinator_that_was_given_away_can_be_started_here_again() {
        let session = SessionKey {
            machine: MachineId::Local,
            project_id: "P1".into(),
            session_id: "G1".into(),
        };
        let list = |side: &str, state: &str, chat: &str| {
            json!({ "unfinished": [{
                "moveId": "m1", "side": side, "state": state, "projectId": "P1", "sessionId": chat,
                "other": { "serverId": "S2b", "computer": "Studio PC" },
            }] })
        };
        let given_away = list("old", "released", "G1");
        let (id, to) = left_here(&given_away, &session).expect("found");
        assert_eq!((id, to["computer"].as_str()), ("m1", Some("Studio PC")));
        // Before that it goes on by itself, and the other computer's copy isn't this one.
        for other in [
            list("old", "packed", "G1"),
            list("new", "received", "G1"),
            list("old", "released", "G2"),
            json!({}),
        ] {
            assert!(left_here(&other, &session).is_none(), "{other}");
        }
    }
}
