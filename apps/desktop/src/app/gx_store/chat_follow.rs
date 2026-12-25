//! The window goes along with the chat it shows when that chat becomes another project's: moved by
//! its gxserver (Ask an agent in Add Project, server/src/no_project/after_turn.rs), or waiting to
//! be carried to another computer, which only an app can do.
//!
//! Ghostex Flow keeps a moved chat open where it is by itself (app/islands/).

use ghostex_gx_core::protocol::GlobalSessionRef;
use ghostex_gx_core::{MachineId, SessionKey, moved_session};
use serde_json::json;

use super::rpc::gx_rpc;
use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// `left` had the focus and is gone. When it is another project's now, it is focused there.
    pub(super) fn gx_store_follow_moved_chat(
        &mut self,
        left: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let store = self.gx_store.core.presentation();
        let now = store.loaded_live(&left.machine).and_then(|loaded| {
            moved_session(
                store,
                &GlobalSessionRef {
                    server_id: &loaded.server_id,
                    project_id: &left.project_id,
                    session_id: &left.session_id,
                },
            )
        });
        let Some(now) = now else {
            return false;
        };
        let focus = json!({ "type": "focusSession", "sessionId": now.to_sidebar_session_id() });
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| {
                this.dispatch_native_sidebar_command(focus, cx);
            });
        })
        .detach();
        true
    }

    /// The chat in front waits to be carried to a project of another computer that is connected
    /// here. Its gxserver tells one app only to do it.
    pub(super) fn gx_store_carry_waiting_chat(&mut self, cx: &mut gpui::Context<Self>) {
        let store = self.gx_store.core.presentation();
        let Some(session) = self.gx_store.core.focus().focused_session.clone() else {
            return;
        };
        let goes_to = store.session(&session).and_then(|row| row.goes_to.clone());
        let Some(goes_to) = goes_to else {
            return;
        };
        let target = store
            .machines()
            .map(|(machine, _)| machine)
            .find(|machine| {
                let loaded = store.loaded_live(machine);
                loaded.is_some_and(|loaded| loaded.server_id == goes_to.server_id)
            })
            .cloned();
        let Some(target) = target else {
            return;
        };
        let source = match session.machine.remote_id() {
            None => None,
            Some(machine_id) => match self.gpui_remote_gxserver_request_target(machine_id) {
                Some(source) => Some(source),
                None => return,
            },
        };
        let id = |machine: &MachineId| match machine.remote_id() {
            Some(machine_id) => machine_id.to_string(),
            None => ghostex_gx_core::LOCAL_MACHINE_ID.to_string(),
        };
        let name = |machine: &MachineId| match machine.remote_id() {
            Some(machine_id) => {
                crate::app::helpers::gpui_remote_machine_name_from_settings(machine_id)
                    .unwrap_or_default()
            }
            None => super::machine_short_names::local_computer_name(),
        };
        let go = json!({
            "machineId": id(&target),
            "projectId": goes_to.project_id,
            "computer": name(&target),
            "fromComputer": name(&session.machine),
            "stopWorking": false,
            // The agent asked for this computer's copy, whatever branch it is on.
            "branchesSeen": true,
        });
        let take = json!({
            "projectId": session.project_id,
            "sessionId": session.session_id,
            "takeAlong": true,
        });
        cx.spawn(async move |this, cx| {
            let taken = gx_rpc(source, "/api/moveSessionToProject", take).await;
            if !taken.is_ok_and(|taken| taken["goesTo"].is_object()) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.gx_store_move_chat(
                    session,
                    &go,
                    |app, answer, cx| {
                        app.gx_store_create_toast(
                            "error",
                            "Couldn't move the chat",
                            answer["message"].as_str(),
                            cx,
                        );
                    },
                    cx,
                );
            });
        })
        .detach();
    }
}
