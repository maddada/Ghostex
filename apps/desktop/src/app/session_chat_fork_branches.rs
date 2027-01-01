//! The chat branch switcher's `selectForkBranch` host action.
//!
//! CDXC:SessionFork 2026-09-18 SEE-ALSO:
//! GPUI chat's strip is `apps/desktop/src/app/native_chat/fork_branches.rs` and the rows come from
//! `packages/gx-chat-core/src/menus/picker/fork_branches.rs`. This action must keep waking a
//! stopped branch before focusing it.

use crate::*;
use ghostex_gx_core::MachineId;
use std::time::Duration;

/// How long an open waits for a just-made remote session's row before it opens without it.
const REMOTE_ROW_WAIT: Duration = Duration::from_secs(10);

impl GhostexGpuiApp {
    /*
    CDXC:SessionFork 2026-09-03:
    A fork's ancestor is usually STOPPED: forking kills the source's provider and Previous Sessions
    hides the row. A stopped row is not in the live presentation, so focusing it alone finds no
    session and the click does nothing. Wake it first: `/api/wakeSession` has no lifecycle guard,
    respawns the provider with the row's saved agent resume command, marks the SAME registry row
    running, and broadcasts its presentation delta before it answers, so the follow-up focus
    resolves. Reviving in place keeps the family edge intact; a Previous-Sessions-style restore
    would create a new row and remove the parent both leaves point at.
    */
    pub(crate) fn select_session_chat_fork_branch(
        &mut self,
        session_id: TerminalSessionId,
        message: &serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        let field = |name: &str| {
            message
                .get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        let (Some(project_id), Some(branch_session_id)) = (field("projectId"), field("sessionId"))
        else {
            return;
        };
        // A relayed card's Open terminal (CDXC:Coordinators 2026-12-05 in gx-chat-core
        // extras/relayed_approvals.rs) opens the thread on its terminal.
        let terminal = field("view").as_deref() == Some("terminal");
        // The family is derived by the daemon that owns this chat, so a remote session's branches
        // live on that same machine and take its tunnel.
        // A Cloud Box start names the box's machine (`cloudbox:<boxId>`) the new session is on.
        // CDXC:RemoteMachines 2026-11-04 WHY: a coordinator's worker on another computer than the
        // coordinator's names that computer's gxserver (`serverId`, server/coordinator_open_http.rs),
        // which may be this computer itself when the coordinator runs elsewhere. Without a machine
        // for it the click must not open a session of the same ids on the coordinator's computer.
        let on_server = match field("serverId") {
            Some(server_id) => {
                match self.machine_for_server_session(&server_id, &project_id, &branch_session_id) {
                    // Its rows are the copy kept from the last run: connect, then open it.
                    Some(MachineId::Remote(machine_id))
                        if self
                            .gx_store
                            .core
                            .presentation()
                            .loaded_live(&MachineId::Remote(machine_id.clone()))
                            .is_none() =>
                    {
                        self.open_worker_once_connected(
                            session_id,
                            machine_id,
                            message.clone(),
                            cx,
                        );
                        return;
                    }
                    Some(machine) => Some(machine),
                    None => {
                        self.dispatch_gpui_app_modal_toast(
                            "warning",
                            crate::app::remote_conn::attach_request::REMOTE_OPEN_FAILED_TITLE,
                            "Ghostex here isn't connected to the computer it runs on. Connect to it from the sidebar, then try again.",
                            cx,
                        );
                        return;
                    }
                }
            }
            None => None,
        };
        let remote_machine_id = match (
            on_server,
            field("machineId"),
            self.workspace_terminal_key_for_shell_session(session_id),
        ) {
            (Some(MachineId::Local), _, _) => None,
            (Some(MachineId::Remote(machine_id)), _, _) => Some(machine_id),
            (None, Some(machine_id), _) => Some(machine_id),
            (None, None, Some(GpuiWorkspaceTerminalSessionKey::Remote(key))) => {
                Some(key.remote_machine_id)
            }
            _ => None,
        };
        let sidebar_session_id = match &remote_machine_id {
            Some(machine_id) => {
                gpui_remote_scoped_session_id(machine_id, &project_id, &branch_session_id)
            }
            None => gpui_combined_presentation_session_id(&project_id, &branch_session_id),
        };
        // Opened for an Inbox item it sent (gx-chat-core extras/inbox_sender.rs): where that was, and
        // the way back to the item. It opens as a click on its sidebar row does.
        if let Some(session) =
            ghostex_gx_core::SessionKey::parse_sidebar_session_id(&sidebar_session_id)
        {
            let asked_in = self.workspace_terminal_session_key(session_id);
            let back = crate::app::native_chat::item_sender::WayBack::of(message, asked_in);
            self.show_moment_once_open(session, message["at"].as_i64(), back, cx);
        }
        if message["read"] == true {
            self.open_chat_to_read(sidebar_session_id, message["beside"] == true, cx);
            return;
        }
        if message["inPlace"] == true {
            self.chat_goes_on_in_its_worktree(session_id, sidebar_session_id, cx);
            return;
        }
        if field("lifecycleState").as_deref() != Some("stopped") {
            self.focus_session_chat_fork_branch(&sidebar_session_id, terminal, cx);
            return;
        }
        let remote = remote_machine_id
            .as_deref()
            .and_then(|machine_id| self.gpui_remote_gxserver_request_target(machine_id));
        if remote_machine_id.is_some() && remote.is_none() {
            self.report_session_chat_fork_branch_failure(cx);
            return;
        }
        let params = serde_json::json!({
            "projectId": project_id,
            "sessionId": branch_session_id,
        });
        cx.spawn(async move |this, cx| {
            let woken = cx
                .background_executor()
                .spawn(async move {
                    let response = match remote {
                        Some(target) => gpui_remote_gxserver_post_typed_operation(
                            &target,
                            "/api/wakeSession",
                            &params,
                            Duration::from_secs(60),
                        ),
                        None => gxserver_post_typed_operation(
                            "/api/wakeSession",
                            &params,
                            Duration::from_secs(60),
                        ),
                    };
                    matches!(response, Ok((status, _)) if (200..300).contains(&status))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if woken {
                    this.focus_session_chat_fork_branch(&sidebar_session_id, terminal, cx);
                } else {
                    this.report_session_chat_fork_branch_failure(cx);
                }
            });
        })
        .detach();
    }

    /// A relayed card's Open terminal, after its thread was focused in Terminal: a tab that was
    /// already open keeps its own view on a focus (workspace_events.rs), so one showing Chat
    /// switches to its terminal, the way its own card's Open terminal (`switchToTerminal`) does. A
    /// tab the focus is still opening already opens in Terminal. Relayed cards are only for threads
    /// on this computer (server/src/coordinators/relay.rs `track_approvals`).
    fn show_coordinator_thread_terminal(&mut self, row_id: &str, cx: &mut gpui::Context<Self>) {
        let Some(session) = ghostex_gx_core::SessionKey::parse_sidebar_session_id(row_id) else {
            return;
        };
        let key = crate::app::model::GpuiLocalWorkspaceSessionKey {
            project_id: session.project_id,
            session_id: session.session_id,
        };
        let Some(shell) = self.local_workspace_session_mappings.get(&key).copied() else {
            return;
        };
        if self.agents_chat_mode_sessions.contains(&shell) {
            if self.ask_and_switch_non_cli_session_to_terminal(shell, false, cx) {
                return;
            }
            self.toggle_agents_session_chat_mode(shell, cx);
        }
    }

    /// The same route the Find Prompts modal takes: the Rust store owns focus (gx_store/activation_focus.rs) and the reveal
    /// expands and scrolls the containers holding the row.
    ///
    /// CDXC:RemoteMachines 2026-11-16 WHY:
    /// A session another computer has only just made (a new chat moved into a worktree there, a woken branch) can be named here before that computer's row for it reaches this app. Opened then, the remote open found no agent for the row and built a terminal tab instead of Chat View (`plan_remote_focus` reads the agent from the machine's live rows), and the store could not place the focus on a row it did not hold, so the workspace could fall back to the old project and go blank (Brewed Bytes on Discord, 2026-11-15). The open waits for the row, as briefly as it takes to arrive.
    fn focus_session_chat_fork_branch(
        &mut self,
        sidebar_session_id: &str,
        terminal: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.remote_session_row_not_listed_yet(sidebar_session_id) {
            self.focus_remote_session_once_listed(
                sidebar_session_id.to_string(),
                terminal,
                None,
                cx,
            );
            return;
        }
        self.focus_listed_session_chat_fork_branch(sidebar_session_id, terminal, cx);
    }

    /// The first message of the new chat in `draft` made a worktree, and the chat goes on there. The
    /// window goes along only while the user is on that chat (CDXC:FocusRouting 2026-12-28 in
    /// gx_store/create/asked_from.rs).
    fn chat_goes_on_in_its_worktree(
        &mut self,
        draft: TerminalSessionId,
        sidebar_session_id: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let on_it = self.gx_store_user_is_on_chat(draft, cx);
        // Read now: in Flow the chat gets a new id with its worktree.
        let key = self.workspace_terminal_key_for_shell_session(draft);
        if !self.islands_go_on_in_place(draft, &sidebar_session_id, cx) || !on_it {
            return;
        }
        if self.remote_session_row_not_listed_yet(&sidebar_session_id) {
            let from = (key, self.gx_store_asked_from().in_its_place());
            self.focus_remote_session_once_listed(sidebar_session_id, false, Some(from), cx);
            return;
        }
        self.focus_listed_session_chat_fork_branch(&sidebar_session_id, false, cx);
    }

    /// Whether `sidebar_session_id` is a session on a connected remote computer whose live rows
    /// don't hold it yet.
    fn remote_session_row_not_listed_yet(&self, sidebar_session_id: &str) -> bool {
        let Some(session) =
            ghostex_gx_core::SessionKey::parse_remote_scoped_session_id(sidebar_session_id)
        else {
            return false;
        };
        let presentation = self.gx_store.core.presentation();
        presentation.loaded_live(&session.machine).is_some()
            && presentation.session(&session).is_none()
    }

    fn gx_store_lists_chat(&self, chat: &crate::GpuiWorkspaceTerminalSessionKey) -> bool {
        use crate::GpuiWorkspaceTerminalSessionKey::{Local, Remote};
        let session = match chat {
            Local(key) => ghostex_gx_core::SessionKey::local(&key.project_id, &key.session_id),
            Remote(key) => ghostex_gx_core::SessionKey::remote(
                &key.remote_machine_id,
                &key.project_id,
                &key.session_id,
            ),
        };
        let rows = self.gx_store.core.presentation();
        rows.session(&session).is_some()
    }

    /// Opens the remote session once its row has arrived, or after `REMOTE_ROW_WAIT` as before.
    /// With `from`, the draft it was (if it still had a row) and where the user was, only for a user
    /// who is still there by then. The draft's row may go before the new one arrives, and another
    /// chat comes in front by itself: that is not the user leaving.
    fn focus_remote_session_once_listed(
        &mut self,
        sidebar_session_id: String,
        terminal: bool,
        mut from: Option<(
            Option<crate::GpuiWorkspaceTerminalSessionKey>,
            crate::app::gx_store::AskedFrom,
        )>,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let started = std::time::Instant::now();
            let created =
                ghostex_gx_core::SessionKey::parse_sidebar_session_id(&sidebar_session_id);
            let mut moved = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let Ok((waiting, left)) = this.update(cx, |this, _| {
                    let mut left = false;
                    if let (Some((draft, asked)), Some(created)) = (from.as_mut(), &created)
                        && !this.gx_store_still_where_asked(&*asked, created)
                    {
                        left = moved
                            || draft
                                .as_ref()
                                .is_some_and(|draft| this.gx_store_lists_chat(draft));
                        moved = true;
                        this.gx_store_moved_by_itself(asked);
                    }
                    let waiting = this.remote_session_row_not_listed_yet(&sidebar_session_id);
                    (waiting, left)
                }) else {
                    return;
                };
                if left {
                    return;
                }
                if !waiting || started.elapsed() >= REMOTE_ROW_WAIT {
                    let _ = this.update(cx, |this, cx| {
                        this.focus_listed_session_chat_fork_branch(
                            &sidebar_session_id,
                            terminal,
                            cx,
                        )
                    });
                    return;
                }
            }
        })
        .detach();
    }

    fn focus_listed_session_chat_fork_branch(
        &mut self,
        sidebar_session_id: &str,
        terminal: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let focused = if terminal {
            self.dispatch_gpui_command_palette_session_focus_in_terminal(sidebar_session_id, cx)
        } else {
            self.dispatch_gpui_command_palette_session_focus(sidebar_session_id, cx)
        };
        if focused {
            // In the window the focus went to (workspace_windows/session_routing.rs).
            let row_id = sidebar_session_id.to_string();
            self.run_in_session_window(sidebar_session_id, cx, move |app, cx| {
                app.reveal_sidebar_session(&row_id, cx);
                if terminal {
                    app.show_coordinator_thread_terminal(&row_id, cx);
                }
            });
        } else {
            self.report_session_chat_fork_branch_failure(cx);
        }
    }

    /// The machine a session of the gxserver `server_id` is on: this computer, a remote machine
    /// the store holds rows of (its live stream named that server, or its last-seen copy holds the
    /// session, `PresentationStore::machine_for_server_session`), else a machine this app
    /// registered under that server id (remote_conn/connected_computers.rs).
    ///
    /// CDXC:RemoteMachines 2026-11-04 WHY:
    /// The first version matched only a live stream's server id. After a restart the app had not connected to Windows again, so its rows were the last-seen copy with no server id, and this app had not registered Windows either: the only registration was the one the Windows app made when it connected to this computer (`ghostex computers` then names it by Windows' own name, M7-DESKTOP). So the lookup found nothing and said "Its computer isn't connected" for a computer that was.
    fn machine_for_server_session(
        &self,
        server_id: &str,
        project_id: &str,
        session_id: &str,
    ) -> Option<MachineId> {
        self.gx_store
            .core
            .presentation()
            .machine_for_server_session(server_id, project_id, session_id)
            .or_else(|| {
                crate::app::remote_conn::connected_computers::gpui_remote_machine_for_server_id(
                    server_id,
                )
                .map(MachineId::Remote)
            })
    }

    /// Settings > Accounts of the computer that keeps the account of `sign_in`, with its sign-in
    /// started (gx-chat-core extras/relayed_approvals.rs `sign_in_of`): the one it names, else
    /// `chat`, the coordinator's own. Connects to that computer first when it is not connected;
    /// `failed` runs when this app can't.
    pub(crate) fn open_accounts_of_thread_computer(
        &mut self,
        chat: MachineId,
        sign_in: &serde_json::Value,
        failed: impl FnOnce(&mut Self, &mut gpui::Context<Self>) + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        let field = |name: &str| sign_in[name].as_str().map(str::trim).unwrap_or_default();
        let account = Some(field("accountId").to_string()).filter(|account| !account.is_empty());
        let machine = match field("serverId") {
            "" => Some(chat),
            server => {
                self.machine_for_server_session(server, field("projectId"), field("sessionId"))
            }
        };
        match machine {
            Some(MachineId::Local) => {
                self.open_gpui_settings_accounts_on(account.as_deref(), None, true, None, cx)
            }
            Some(MachineId::Remote(machine)) => self.once_remote_machine_live(
                machine.clone(),
                move |this, live, cx| {
                    if !live {
                        failed(this, cx);
                        return;
                    }
                    this.open_gpui_settings_accounts_on(
                        account.as_deref(),
                        Some(&machine),
                        true,
                        None,
                        cx,
                    )
                },
                cx,
            ),
            None => failed(self, cx),
        }
    }

    /// A worker on a machine this app holds only last run's rows of: connects to it, then opens
    /// the worker (`when_remote_machine_live`).
    fn open_worker_once_connected(
        &mut self,
        session_id: TerminalSessionId,
        machine_id: String,
        message: serde_json::Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.when_remote_machine_live(
            machine_id,
            move |this, cx| this.select_session_chat_fork_branch(session_id, &message, cx),
            cx,
        );
    }

    /// A click on a coordinator's thread row nested from another computer whose rows are last
    /// run's copy: connects to that computer, then focuses the row once it is live. `false` when
    /// the row's computer is live (or is this one), and the click goes on as usual; also while it is
    /// being connected, when the click is kept as on any other row (app/row_wait.rs).
    ///
    /// CDXC:RemoteMachines 2026-11-04 WHY:
    /// The nested row sits in this computer's live group, so the sidebar's guard for a stale machine's rows (`group.is_stale`) does not stop its click, which then focused a session on a computer the app was not connected to. It now takes the Workers list's path.
    pub(crate) fn open_borrowed_thread_row_when_connected(
        &mut self,
        sidebar_session_id: &str,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(key) = ghostex_gx_core::SessionKey::parse_sidebar_session_id(sidebar_session_id)
        else {
            return false;
        };
        let Some(machine_id) = key.machine.remote_id() else {
            return false;
        };
        if self
            .gx_store
            .core
            .presentation()
            .loaded_live(&key.machine)
            .is_some()
            || self.is_connecting_to(machine_id)
        {
            return false;
        }
        let row = sidebar_session_id.to_string();
        self.when_remote_machine_live(
            machine_id.to_string(),
            move |this, cx| {
                this.dispatch_native_sidebar_ui(
                    serde_json::json!({"type": "selectSession", "sessionId": row, "mode": "focus"}),
                    cx,
                );
                let _ = this.react_to_native_sidebar_session_click(&row, cx);
            },
            cx,
        );
        true
    }

    /// Runs `then` once `machine_id`'s rows come from a live stream, connecting it first; after 30
    /// seconds it says the computer isn't connected instead ([`Self::once_remote_machine_live`]).
    fn when_remote_machine_live(
        &mut self,
        machine_id: String,
        then: impl FnOnce(&mut Self, &mut gpui::Context<Self>) + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        self.once_remote_machine_live(
            machine_id.clone(),
            move |this, live, cx| {
                if live {
                    then(this, cx);
                    return;
                }
                let label = this
                    .gx_store
                    .remote
                    .tabs()
                    .iter()
                    .find(|tab| tab.machine_id == machine_id)
                    .map_or_else(|| machine_id.clone(), |tab| tab.label.clone());
                this.dispatch_gpui_app_modal_toast(
                    "warning",
                    &format!("{label} isn't connected"),
                    &format!(
                        "This worker runs on {label}. Connect to it from the sidebar, then try again."
                    ),
                    cx,
                );
            },
            cx,
        );
    }

    /// Runs `then` with `true` once `machine_id`'s rows come from a live stream, at once when they
    /// do already, connecting it first (the machine tab's connect button) unless an attempt is
    /// already running; with `false` when it did not connect within 30 seconds.
    fn once_remote_machine_live(
        &mut self,
        machine_id: String,
        then: impl FnOnce(&mut Self, bool, &mut gpui::Context<Self>) + 'static,
        cx: &mut gpui::Context<Self>,
    ) {
        let machine = MachineId::Remote(machine_id.clone());
        if self
            .gx_store
            .core
            .presentation()
            .loaded_live(&machine)
            .is_some()
        {
            then(self, true, cx);
            return;
        }
        let connecting = self
            .remote_machine_connect_states
            .get(machine_id.as_str())
            .is_some_and(|state| {
                matches!(
                    state.as_str(),
                    "connecting" | "downloadingRemoteServerPackage" | "installing"
                )
            });
        if !connecting {
            self.remote_reconnect_from_sidebar(&machine_id, cx);
        }
        cx.spawn(async move |this, cx| {
            let started = std::time::Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let Ok(live) = this.update(cx, |this, _| {
                    this.gx_store
                        .core
                        .presentation()
                        .loaded_live(&machine)
                        .is_some()
                }) else {
                    return;
                };
                if live {
                    let _ = this.update(cx, |this, cx| then(this, true, cx));
                    return;
                }
                if started.elapsed() >= Duration::from_secs(30) {
                    let _ = this.update(cx, |this, cx| then(this, false, cx));
                    return;
                }
            }
        })
        .detach();
    }

    fn report_session_chat_fork_branch_failure(&mut self, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_app_modal_toast(
            "warning",
            "Could not open that branch",
            "The session could not be resumed. Try again from the sidebar.",
            cx,
        );
    }
}
