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
/// How long a chat that was only just listed again is waited for.
#[cfg(not(ghostex_web))]
const ROW_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

impl GhostexGpuiApp {
    /// Scrolls the chat of `session`, which was just opened, to what was going on at `at` (epoch
    /// ms) and marks it for a moment, and gives it the way back to the Inbox item it was opened from.
    /// The chat's core waits for its messages and loads older ones by itself.
    pub(crate) fn show_moment_once_open(
        &mut self,
        session: ghostex_gx_core::SessionKey,
        at: Option<i64>,
        back: Option<crate::app::native_chat::item_sender::WayBack>,
        cx: &mut gpui::Context<Self>,
    ) {
        if at.is_none() && back.is_none() {
            return;
        }
        // In the window that takes the chat, which can be another one.
        let row_id = session.to_sidebar_session_id();
        self.run_in_session_window(&row_id, cx, move |app, cx| {
            app.wait_to_show_moment(session, at, back, cx);
        });
    }

    fn wait_to_show_moment(
        &mut self,
        session: ghostex_gx_core::SessionKey,
        at: Option<i64>,
        back: Option<crate::app::native_chat::item_sender::WayBack>,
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
                        if back.is_some() {
                            chat.set_way_back(back.clone(), cx);
                        }
                        if let Some(at) = at {
                            chat.invoke(
                                serde_json::json!({
                                    "type": "sentHistoryJump",
                                    "messageId": "",
                                    "timestamp": at,
                                    "mark": true,
                                }),
                                cx,
                            );
                        }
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

    /// The chat that sent a Live page, from the page window's menu (window/visual_page_modal/sender.rs):
    /// where the page was sent, without waking it. The page's own chat published it; `open` names the
    /// worker a coordinator's chat got it from, and when.
    #[cfg(not(ghostex_web))]
    pub(crate) fn open_page_sender(
        &mut self,
        remote: Option<crate::app::helpers::GpuiRemoteProjectReference>,
        (project_id, session_id): (String, String),
        open: serde_json::Value,
        beside: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = SessionKey {
            machine: match remote {
                Some(remote) => MachineId::Remote(remote.remote_machine_id),
                None => MachineId::Local,
            },
            project_id,
            session_id,
        };
        self.open_inbox_sender(session, open, None, beside, cx);
    }

    /// The chat that sent an item of the Inbox of every project, where it was sent, without waking
    /// it. `session` lists the item; `open` is the item's `openThread`, or only its time when that
    /// chat sent it itself. `key` is the item to come back to.
    pub(crate) fn open_inbox_sender(
        &mut self,
        session: SessionKey,
        open: serde_json::Value,
        key: Option<String>,
        beside: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let field = |name: &str| open[name].as_str().unwrap_or_default().to_string();
        let (server_id, thread) = (field("serverId"), field("sessionId"));
        let at = open["at"].as_i64();
        let back = key.map(|key| crate::app::native_chat::item_sender::WayBack {
            chat: String::new(),
            key,
            title: open["back"]["title"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        });
        // `None` inside is this computer.
        let target = match session.machine.remote_id() {
            None => Some(None),
            Some(machine_id) => self
                .gpui_remote_gxserver_request_target(machine_id)
                .map(Some),
        };
        // A closed chat is listed again first, asleep.
        let (opened, endpoint, params) = if thread.is_empty() {
            let params = json!({
                "projectId": session.project_id,
                "sessionId": session.session_id,
                "asleep": true,
            });
            (Some(session), "/api/wakeSession", params)
        } else {
            let project_id = field("projectId");
            let machine = if server_id.is_empty() {
                Some(session.machine.clone())
            } else {
                let store = self.gx_store.core.presentation();
                store.machine_for_server_session(&server_id, &project_id, &thread)
            };
            let params = json!({
                "projectId": session.project_id,
                "sessionId": session.session_id,
                "threadServerId": server_id,
                "threadProjectId": project_id,
                "threadSessionId": thread,
                "read": true,
            });
            let opened = machine.map(|machine| SessionKey {
                machine,
                project_id,
                session_id: thread,
            });
            (opened, "/api/openCoordinatorThread", params)
        };
        let (Some(opened), Some(target)) = (opened, target) else {
            self.gx_store_create_toast(
                "warning",
                "Couldn't open the chat",
                Some(
                    "Ghostex here isn't connected to its computer. Connect to it, then try again.",
                ),
                cx,
            );
            return;
        };
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(target, endpoint, params).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(_) => {
                    let row_id = opened.to_sidebar_session_id();
                    this.show_moment_once_open(opened.clone(), at, back, cx);
                    #[cfg(ghostex_web)]
                    {
                        this.note_row_click(&row_id, beside);
                        this.web_open_session_in_work_area(opened, false, cx);
                    }
                    #[cfg(not(ghostex_web))]
                    this.open_chat_to_read(row_id, beside, cx);
                }
                Err(_) => this.gx_store_create_toast(
                    "warning",
                    "Couldn't open the chat",
                    Some("It may have been deleted."),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Opens a chat to be read, as a click on its row would, once its row is here: one that was
    /// closed was only just listed again.
    #[cfg(not(ghostex_web))]
    pub(crate) fn open_chat_to_read(
        &mut self,
        row_id: String,
        beside: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let session = SessionKey::parse_sidebar_session_id(&row_id);
        cx.spawn(async move |this, cx| {
            let started = web_time::Instant::now();
            loop {
                let opened = this.update(cx, |this, cx| {
                    let rows = this.gx_store.core.presentation();
                    let coming = session.as_ref().is_some_and(|session| {
                        rows.loaded_live(&session.machine).is_some()
                            && rows.session(session).is_none()
                    });
                    if coming && started.elapsed() < ROW_WAIT {
                        return false;
                    }
                    this.note_row_click(&row_id, beside);
                    if this.focus_session_to_read(&row_id, cx) {
                        let row = row_id.clone();
                        this.run_in_session_window(&row_id, cx, move |app, cx| {
                            app.reveal_sidebar_session(&row, cx);
                        });
                    } else {
                        this.gx_store_create_toast(
                            "warning",
                            "Couldn't open the chat",
                            Some("It may have been deleted."),
                            cx,
                        );
                    }
                    true
                });
                if !matches!(opened, Ok(false)) {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
            }
        })
        .detach();
    }

    /// The way back from a chat opened from an Inbox item: the chat that lists the item, with the
    /// item's card open again, or its row marked when it has none (`backToInboxItem`,
    /// native_chat/item_sender.rs).
    pub(crate) fn back_to_inbox_item(
        &mut self,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let field = |name: &str| message[name].as_str().unwrap_or_default().to_string();
        let (chat, key) = (field("chat"), field("key"));
        // An item of the Inbox of every project is on that page.
        if chat.is_empty() {
            self.show_inbox_page(cx);
            return self.open_in_inbox_run(ghostex_gx_core::InboxStepId(key), cx);
        }
        let Some(session) = SessionKey::parse_sidebar_session_id(&chat) else {
            return;
        };
        self.note_row_click(&chat, false);
        #[cfg(ghostex_web)]
        self.web_open_session_in_work_area(session.clone(), false, cx);
        #[cfg(not(ghostex_web))]
        self.focus_session_to_read(&chat, cx);
        self.run_in_session_window(&chat, cx, move |app, cx| {
            app.wait_to_return_to_inbox_item(session, key, cx);
        });
    }

    fn wait_to_return_to_inbox_item(
        &mut self,
        session: SessionKey,
        key: String,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let started = web_time::Instant::now();
            loop {
                let shown = this.update(cx, |this, cx| {
                    let Some(chat) = this.open_chat_of(&session) else {
                        return false;
                    };
                    chat.update(cx, |chat, cx| chat.return_to_inbox_item(&key, cx))
                });
                if !matches!(shown, Ok(false)) || started.elapsed() >= MOMENT_WAIT {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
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
