//! Coordinator > Move Coordinator…: opens its window (window/move_coordinator_modal.rs, with the
//! user's decision) and keeps it in step with the computers the sidebar lists. Only the desktop
//! app moves one: it is connected to both computers, and a Ghostex web page only to its own.

use ghostex_gx_core::{
    LOCAL_MACHINE_ID, MACHINE_STATE_CONNECTED, MachineId, SessionKey, machine_state_is_busy,
};
use ghostex_i18n::{tr, tr_args};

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
    error: Option<String>,
}

impl GhostexGpuiApp {
    pub(super) fn open_move_coordinator(
        &mut self,
        session: SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let about = CoordinatorMove {
            session,
            busy: false,
            error: None,
        };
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
                let machine = match tab.machine_id.as_str() {
                    LOCAL_MACHINE_ID => MachineId::Local,
                    id => MachineId::Remote(id.to_string()),
                };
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
            stops: None,
            busy: about.busy,
            error: about.error.clone(),
        }
    }

    /// The window's Move.
    fn move_coordinator_to(
        &mut self,
        _machine_id: String,
        _stop: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        // W1503: the move itself comes with its server part, once the plan has its yes.
        if let Some(about) = &mut self.gx_store.coordinator_move {
            about.error = Some("Moving isn't built yet.".to_string());
        }
        self.refresh_move_coordinator(cx);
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
