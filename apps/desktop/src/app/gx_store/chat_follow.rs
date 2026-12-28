//! The window goes along with the chat it shows when that chat becomes another project's, moved by
//! its gxserver (Ask an agent in Add Project, server/src/no_project/after_turn.rs), and to a project
//! a chat links.
//!
//! Ghostex Flow keeps a moved chat open where it is by itself (app/islands/).

use std::time::Duration;

use ghostex_gx_core::protocol::GlobalSessionRef;
use ghostex_gx_core::{MachineId, ProjectKey, SessionKey, SidebarUiIntent, moved_session};
use serde_json::json;

use super::rpc::gx_rpc;
use crate::GhostexGpuiApp;

/// How long a project that was opened again may take to be listed.
const OPENED_POLL: Duration = Duration::from_millis(250);
const OPENED_POLLS: usize = 40;

impl GhostexGpuiApp {
    /// `left` had the focus and is gone. When it is another project's now, it is focused there.
    pub(super) fn gx_store_follow_moved_chat(
        &mut self,
        left: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        // Its send takes it there itself (`follow_moved_draft_chat`); going ahead of it opened the
        // project on another chat first.
        if self.draft_send_is_moving(cx) {
            return true;
        }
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

    /// A `project:` link in a chat (gx-chat-core's item_references.rs): opens the project on the
    /// computer it is on, as Quick Access does; one closed there is opened again first.
    pub(crate) fn gx_store_open_linked_project(
        &mut self,
        server_id: &str,
        project_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let store = self.gx_store.core.presentation();
        let is_its = |machine: &&MachineId| {
            let loaded = store.loaded_live(machine);
            loaded.is_some_and(|loaded| loaded.server_id == server_id)
        };
        let machine = store.machines().map(|(machine, _)| machine).find(is_its);
        // `None` inside is this computer.
        let target = machine.and_then(|machine| match machine.remote_id() {
            None => Some(None),
            Some(machine_id) => self
                .gpui_remote_gxserver_request_target(machine_id)
                .map(Some),
        });
        let (Some(machine), Some(target)) = (machine, target) else {
            self.gx_store_create_toast(
                "warning",
                "Couldn't open the project",
                Some(
                    "Ghostex here isn't connected to its computer. Connect to it, then try again.",
                ),
                cx,
            );
            return;
        };
        let project = ProjectKey {
            machine: machine.clone(),
            project_id: project_id.to_string(),
        };
        if self.show_linked_project(&project, cx) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let params = json!({ "projectId": project.project_id });
            let opened = gx_rpc(target, "/api/restoreRecentProject", params).await;
            // Its row arrives with that computer's next update.
            for _ in 0..OPENED_POLLS {
                if opened.is_err() {
                    break;
                }
                cx.background_executor().timer(OPENED_POLL).await;
                match this.update(cx, |this, cx| this.show_linked_project(&project, cx)) {
                    Ok(false) => {}
                    Ok(true) | Err(_) => return,
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.gx_store_create_toast(
                    "warning",
                    "Couldn't open the project",
                    Some("It isn't in Ghostex on that computer any more."),
                    cx,
                );
            });
        })
        .detach();
    }

    /// `false` while its computer doesn't list it.
    fn show_linked_project(&mut self, project: &ProjectKey, cx: &mut gpui::Context<Self>) -> bool {
        let loaded = self.gx_store.core.presentation().loaded(&project.machine);
        if loaded.is_none_or(|loaded| loaded.project(&project.project_id).is_none()) {
            return false;
        }
        let machine_id = match project.machine.remote_id() {
            Some(machine_id) => machine_id.to_string(),
            None => ghostex_gx_core::LOCAL_MACHINE_ID.to_string(),
        };
        self.gx_store_apply_sidebar_ui_intent(SidebarUiIntent::SelectMachine { machine_id }, cx);
        self.dispatch_gpui_menu_bar_project_activation(&project.to_workspace_project_id(), cx)
    }
}

/// How long a chat that is being opened may take to show before the moment it was opened for is
/// given up.
const MOMENT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

impl GhostexGpuiApp {
    /// Scrolls the chat of `session`, which was just opened, to what was going on at `at` (epoch
    /// ms). The chat's core waits for its messages and loads older ones by itself.
    pub(crate) fn show_moment_once_open(
        &mut self,
        session: ghostex_gx_core::SessionKey,
        at: i64,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let started = web_time::Instant::now();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                let shown = this.update(cx, |this, cx| {
                    let Some(chat) = this.open_chat_of(&session) else {
                        return false;
                    };
                    chat.update(cx, |chat, cx| {
                        chat.invoke(
                            serde_json::json!({
                                "type": "sentHistoryJump",
                                "messageId": "",
                                "timestamp": at,
                            }),
                            cx,
                        );
                    });
                    true
                });
                if !matches!(shown, Ok(false)) || started.elapsed() >= MOMENT_WAIT {
                    return;
                }
            }
        })
        .detach();
    }

    #[cfg(ghostex_web)]
    fn open_chat_of(
        &self,
        session: &ghostex_gx_core::SessionKey,
    ) -> Option<gpui::Entity<crate::app::native_chat::state::NativeChatView>> {
        self.native_chats.get(session).map(|(_, view)| view.clone())
    }

    #[cfg(not(ghostex_web))]
    fn open_chat_of(
        &self,
        session: &ghostex_gx_core::SessionKey,
    ) -> Option<gpui::Entity<crate::app::native_chat::state::NativeChatView>> {
        // In Flow a chat is a column of the strip, which no tab knows.
        if self.islands_on()
            && let Some(chat) = self.island_chat_view_of(session)
        {
            return Some(chat);
        }
        self.native_chat_view_for_shell_session(self.session_popup_shell_session(session)?)
    }
}
