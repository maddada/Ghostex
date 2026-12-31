//! "Update M7-Desktop?": the question before an update that ends the terminals and agents running on another computer.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! In native Windows an update of Ghostex ends what runs there (updates/ends_sessions.rs). The update window on that computer says so with the number, but an update started from another computer began without a word. So every Update button for another computer (Settings > Devices, Settings > Updates, Update all, the sidebar's computer menu, the notice cards) asks here first. That computer is read again right before, since the kept status can be half an hour old, and once more when the user says yes: if more runs by then than the question said, it asks again. A Windows computer with nothing running, and every other system, updates at once.
//! SEE-ALSO: server/src/app_update/ends_sessions.rs (the count), apps/mobile/app/src/machines/appUpdate.ts (the phone's twin of this question).
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use ghostex_gx_core::CloseConfirmation;
use serde_json::{Value, json};

use super::app_update::{
    AfterRequest, UpdateQuestion, remote_app_update, remote_machine_name, set_update_question,
};
use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::window::update_available_modal::EndingSessions;
use crate::app::window::{
    CLOSE_SESSIONS_CONFIRM_MODAL_INITIAL_HEIGHT, CLOSE_SESSIONS_CONFIRM_MODAL_WIDTH,
    CloseSessionsConfirmModalCommand, GpuiCloseSessionsConfirmModalWindow,
};
use crate::prelude::*;

/// A computer whose update waits for the user's yes, and what it would end.
pub(crate) struct RemoteUpdateQuestion {
    /// Tells its dialog from the next computer's.
    id: u64,
    machine_id: String,
    ends: EndingSessions,
}

/// What an update of the computer that sent `status` ends. `platform` is its gxserver's own system, so WSL reads as Linux, where the sessions stay. A Ghostex from before the count is known only to end some.
fn sessions_remote_update_ends(status: &Value) -> EndingSessions {
    if status["platform"] != "windows" {
        return EndingSessions::None;
    }
    match status["updateEndsSessions"].as_u64() {
        Some(0) => EndingSessions::None,
        Some(count) => EndingSessions::Some(count as usize),
        None => EndingSessions::Unknown,
    }
}

/// The dialog's words.
pub(crate) fn remote_update_question(name: &str, ends: EndingSessions) -> CloseConfirmation {
    let message = match ends {
        EndingSessions::Some(1) => ghostex_i18n::tr("1 terminal or agent is running there. The update ends it. Your chats, projects and settings stay.").to_string(),
        EndingSessions::Some(count) => ghostex_i18n::tr_args("{count} terminals and agents are running there. The update ends them. Your chats, projects and settings stay.", &[("count", &count.to_string())]),
        _ => ghostex_i18n::tr("Terminals and agents that are running there end with the update. Your chats, projects and settings stay.").to_string(),
    };
    CloseConfirmation {
        title: ghostex_i18n::tr_args("Update {name}?", &[("name", name)]),
        message,
        confirm_label: ghostex_i18n::tr("Restart and update").to_string(),
    }
}

impl GhostexGpuiApp {
    /// Updates that computer's Ghostex, after its question where the update ends more than the user was already told (`said`).
    pub(super) fn start_remote_app_update(
        &mut self,
        machine_id: String,
        said: EndingSessions,
        cx: &mut gpui::Context<Self>,
    ) {
        set_update_question(&machine_id, None);
        let keeps_sessions = remote_app_update(&machine_id)
            .and_then(|update| update.status)
            .is_some_and(|status| {
                status["platform"].is_string() && status["platform"] != "windows"
            });
        if keeps_sessions {
            self.install_remote_app_update(machine_id, cx);
            return;
        }
        self.run_remote_app_update_request(
            machine_id,
            "/api/appUpdateStatus",
            json!({}),
            AfterRequest::AskThenInstall(said),
            cx,
        );
    }

    fn install_remote_app_update(&mut self, machine_id: String, cx: &mut gpui::Context<Self>) {
        self.run_remote_app_update_request(
            machine_id,
            "/api/appUpdateInstall",
            json!({}),
            AfterRequest::Follow,
            cx,
        );
    }

    /// The computer was just read: installs when nothing unsaid would end, else asks.
    pub(super) fn ask_then_install_remote_app_update(
        &mut self,
        machine_id: String,
        said: EndingSessions,
        cx: &mut gpui::Context<Self>,
    ) {
        let ends = remote_app_update(&machine_id)
            .and_then(|update| update.status)
            .map_or(EndingSessions::Unknown, |status| {
                sessions_remote_update_ends(&status)
            });
        if !ends.more_than(said) {
            self.install_remote_app_update(machine_id, cx);
            return;
        }
        // Update was pressed twice: it is asked about already.
        if self
            .remote_update_questions
            .iter()
            .any(|question| question.machine_id == machine_id)
        {
            return;
        }
        set_update_question(&machine_id, Some(UpdateQuestion::Open));
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        self.remote_update_questions
            .push_back(RemoteUpdateQuestion {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                machine_id,
                ends,
            });
        self.show_remote_update_question(cx);
        self.publish_updates(cx);
    }

    /// Asks about the first waiting computer, unless a question is open: Update all can have several, one after the other. Whether one is open is read from the dialog itself, so a dialog that went away in any other way never holds up the next.
    fn show_remote_update_question(&mut self, cx: &mut gpui::Context<Self>) {
        while self.native_app_modal_kind() != Some(GpuiAppModalKind::RemoteUpdateConfirm) {
            let Some(question) = self.remote_update_questions.front() else {
                return;
            };
            let (id, machine_id, ends) = (question.id, question.machine_id.clone(), question.ends);
            let words = remote_update_question(&remote_machine_name(&machine_id), ends);
            let palette = self.gpui_native_dialog_palette();
            let answered = Cell::new(false);
            let host = self.native_app_modal_host(cx, move |app, command, cx| {
                // One answer per question, and a late one never takes the next computer's dialog away.
                if answered.replace(true) {
                    return;
                }
                if app
                    .remote_update_questions
                    .front()
                    .is_some_and(|open| open.id == id)
                {
                    app.release_native_app_modal_window(GpuiAppModalKind::RemoteUpdateConfirm, cx);
                }
                if matches!(command, CloseSessionsConfirmModalCommand::Close { .. }) {
                    app.start_remote_app_update(machine_id.clone(), ends, cx);
                }
            });
            self.open_native_app_modal(
                GpuiAppModalKind::RemoteUpdateConfirm,
                CLOSE_SESSIONS_CONFIRM_MODAL_WIDTH,
                CLOSE_SESSIONS_CONFIRM_MODAL_INITIAL_HEIGHT,
                move |window, cx| {
                    cx.new(|cx| {
                        GpuiCloseSessionsConfirmModalWindow::new(palette, host, words, window, cx)
                    })
                },
                cx,
            );
            if self.native_app_modal_kind() != Some(GpuiAppModalKind::RemoteUpdateConfirm) {
                // It could not open: that computer isn't updated without asking.
                self.decline_first_remote_update_question();
            }
        }
    }

    /// The first waiting computer isn't updated: Settings > Updates says so instead of "Updating…". A yes takes that back when it starts the update.
    fn decline_first_remote_update_question(&mut self) {
        if let Some(question) = self.remote_update_questions.pop_front() {
            set_update_question(&question.machine_id, Some(UpdateQuestion::Declined));
        }
    }

    /// Another dialog took the open question's place: a Cancel for every computer that waits.
    pub(crate) fn decline_remote_update_questions(&mut self, cx: &mut gpui::Context<Self>) {
        while !self.remote_update_questions.is_empty() {
            self.decline_first_remote_update_question();
        }
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.publish_updates(cx));
        });
    }

    /// The open question was answered or closed: the next computer's.
    pub(crate) fn remote_update_question_closed(&mut self, cx: &mut gpui::Context<Self>) {
        self.decline_first_remote_update_question();
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.show_remote_update_question(cx);
                app.publish_updates(cx);
            });
        });
    }
}
