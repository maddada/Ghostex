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
use super::coordinator_carry::{Arrived, Between, Side, Stopped, Trip};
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
    session: SessionKey,
    busy: bool,
    /// What its agent is doing, which the move ends: the user is asked first.
    stops: Option<String>,
    error: Option<String>,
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

fn machine_of(machine_id: &str) -> MachineId {
    match machine_id {
        LOCAL_MACHINE_ID => MachineId::Local,
        id => MachineId::Remote(id.to_string()),
    }
}

impl GhostexGpuiApp {
    pub(super) fn open_move_coordinator(
        &mut self,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        // Opened again while it is on its way: the window says so.
        let under_way = (self.gx_store.coordinator_move.take())
            .filter(|about| about.busy && about.session == session);
        let about = under_way.unwrap_or(CoordinatorMove {
            session,
            busy: false,
            stops: None,
            error: None,
        });
        let state = self.move_coordinator_state(&about);
        let palette = self.gpui_native_dialog_palette();
        let host = self.native_app_modal_host(cx, |app, command, cx| match command {
            MoveCoordinatorCommand::Move { machine_id, stop } => {
                app.move_coordinator_to(machine_id, stop, cx)
            }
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
        self.gx_store.coordinator_move = Some(about);
    }

    /// The sidebar's list changed: a computer came or went, or a worker finished.
    pub(super) fn refresh_move_coordinator(&mut self, cx: &mut gpui::Context<Self>) {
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
            stays: match workers {
                0 => tr("Finished work").to_string(),
                1 => tr("Finished work, and 1 worker that reports to it there").to_string(),
                count => tr_args(
                    "Finished work, and {count} workers that report to it there",
                    &[("count", &count.to_string())],
                ),
            },
            stops: about.stops.clone(),
            busy: about.busy,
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
        let Some(session) = (self.gx_store.coordinator_move.as_ref())
            .filter(|about| !about.busy)
            .map(|about| about.session.clone())
        else {
            return;
        };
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
                this.coordinator_move_ended(&session, &machine, result, cx);
            });
        })
        .detach();
    }

    fn coordinator_move_ended(
        &mut self,
        session: &SessionKey,
        machine: &MachineId,
        result: Result<Arrived, Stopped>,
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
                    let title = tr_args(
                        "{name} is on {computer} now",
                        &[
                            ("name", &self.coordinator_known_title(session)),
                            ("computer", &self.computer_called(machine)),
                        ],
                    );
                    self.receive_gpui_app_toast_bridge_message(
                        &json!({ "type": "toast", "level": "success", "title": title }),
                        cx,
                    );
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
                let line = tr(
                    "The connection was lost on the way. It goes on by itself when both computers are connected.",
                );
                self.say_move_coordinator(session, false, None, Some(line.to_string()), cx);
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
        if let Some(about) = about {
            about.busy = busy;
            about.stops = stops.clone();
            about.error = error.clone();
        }
        if its_window {
            self.refresh_move_coordinator(cx);
        } else if let Some(line) = error.or(stops) {
            let title = tr_args(
                "{name} didn't move",
                &[("name", &self.coordinator_known_title(session))],
            );
            self.receive_gpui_app_toast_bridge_message(
                &json!({
                    "type": "toast", "level": "warning", "title": title, "description": line,
                }),
                cx,
            );
        }
    }

    /// The coordinator's project as `machine` has it: the same repository's main checkout, and its
    /// No project for one in No project.
    fn same_project_on(&self, session: &SessionKey, machine: &MachineId) -> Option<String> {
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
