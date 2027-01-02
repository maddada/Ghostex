use crate::app::helpers::*;
use crate::app::model::*;
use crate::*;

pub(super) struct RemoteOpen {
    pub(super) pane: Option<WorkspacePaneId>,
    pub(super) placement: AgentsWorkspaceNewTerminalPlacement,
    pub(super) workspace_restore: bool,
}

impl GhostexGpuiApp {
    // The peer grant has no terminal or attachSessionMetadata. A presentation
    // row contains the title and icon the native chat tab needs.
    pub(super) fn open_linked_chat(
        &mut self,
        reference: &GpuiRemoteAttachSessionReference,
        keep: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = GpuiRemoteAttachSessionKey::from(reference);
        let Some(target) = self.gpui_remote_gxserver_chat_target(&key.remote_machine_id) else {
            return;
        };
        let generation = self.gx_store.remote.linked_open_generation.wrapping_add(1);
        self.gx_store.remote.linked_open_generation = generation;
        self.swap_agents_workspace_to_project_id(
            Some(gpui_remote_scoped_project_id(
                &key.remote_machine_id,
                &key.project_id,
            )),
            cx,
        );
        self.set_sidebar_gxserver_remote_attach_focus_state(&key, cx);
        if let Some(&session) = self.remote_attach_sessions.get(&key)
            && self.native_chat_views.contains_key(&session)
            && self.agents_workspace.session(session).is_some_and(|tab| {
                tab.presentation_state != TerminalSessionPresentationState::Sleeping
            })
            && let Some(pane) = self.agents_workspace.pane_id_for_session(session)
        {
            self.agents_workspace.select_tab(pane, session);
            if !keep {
                self.focus_shell_target(ShellFocusTarget::AgentsPane(pane), cx);
            }
            self.scroll_workspace_pane_active_tab(pane);
            self.reconcile_agents_pane_surfaces(cx);
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let result = crate::app::gx_store::gx_rpc(
                Some(target.clone()),
                "/api/readPresentationSnapshot",
                serde_json::json!({ "probe": true, "iconRefs": true }),
            )
            .await;
            let row = result
                .as_ref()
                .ok()
                .and_then(|v| v["snapshot"]["sessions"].as_array())
                .and_then(|rows| {
                    rows.iter().find(|r| {
                        r["projectId"] == key.project_id && r["sessionId"] == key.session_id
                    })
                });
            let metadata =
                row.map(|row| serde_json::json!({"attach":{"session":row,"title":row["title"]}}));
            let supported = metadata
                .as_ref()
                .and_then(|meta| meta["attach"].as_object())
                .and_then(gpui_workspace_attach_agent_icon)
                .and_then(crate::app::session_chat_surfaces::session_chat_agent_for_icon)
                .is_some();
            let mut wake =
                supported && !keep && row.is_some_and(|r| r["lifecycleState"] == "sleeping");
            let wake_error = if wake {
                if !this
                    .update(cx, |app, _| {
                        app.gx_store.remote.linked_open_generation == generation
                            && app.remote_attach_request_is_focused(&key)
                    })
                    .unwrap_or(false)
                {
                    return;
                }
                match crate::app::gx_store::gx_rpc(
                    Some(target),
                    "/api/wakeSession",
                    serde_json::json!({"projectId":key.project_id,"sessionId":key.session_id}),
                )
                .await
                {
                    // An imported transcript opens without a provider. The first
                    // message starts it when the server supports continuation.
                    Ok(reply)
                        if reply["attach"]["restoreBlocked"]["reason"]
                            == RESTORE_BLOCKED_READ_ONLY_IMPORT =>
                    {
                        wake = false;
                        None
                    }
                    Ok(reply) => reply["attach"]
                        .as_object()
                        .ok_or_else(|| "Could not wake the chat.".to_owned())
                        .and_then(gpui_validate_local_workspace_attach_not_restore_blocked)
                        .err(),
                    Err(error) => Some(error.message),
                }
            } else {
                None
            };
            let _ = this.update(cx, |app, cx| {
                if app.gx_store.remote.linked_open_generation != generation
                    || !app.remote_attach_request_is_focused(&key)
                {
                    return;
                }
                if let Some(reason) = wake_error {
                    app.dispatch_gpui_sidebar_toast("warning", "Chat unavailable", &reason, cx);
                    return;
                }
                let Some(metadata) = metadata else {
                    app.dispatch_gpui_sidebar_toast(
                        "warning",
                        "Chat unavailable",
                        "Check the computer link and Agent access, then try again.",
                        cx,
                    );
                    return;
                };
                if !supported {
                    app.offer_link_access(&key.remote_machine_id, cx);
                    return;
                }
                if wake
                    && let Some(&id) = app.remote_attach_sessions.get(&key)
                    && let Some(tab) = app
                        .agents_workspace
                        .terminal_sessions
                        .iter_mut()
                        .find(|tab| tab.id == id)
                {
                    tab.set_presentation_state_with_startup_eligibility(
                        TerminalSessionPresentationState::Mounting,
                        false,
                    );
                }
                let workspace = GpuiWorkspaceTerminalSessionKey::Remote(key.clone());
                app.pending_agents_chat_launch_follow_view
                    .remove(&workspace);
                app.pending_agents_chat_launch_intents
                    .insert(workspace.clone());
                app.show_pending_agents_chat_launch(
                    workspace,
                    &metadata,
                    app.agents_workspace.focused_pane,
                    keep,
                    cx,
                );
            });
        })
        .detach();
    }
    pub(crate) fn request_gpui_remote_attach_terminal_open(
        &mut self,
        reference: GpuiRemoteAttachSessionReference,
        requested_pane_id: Option<WorkspacePaneId>,
        workspace_restore: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if crate::app::gx_store::linked::server(&reference.remote_machine_id).is_some() {
            self.open_linked_chat(&reference, workspace_restore, cx);
            return true;
        }
        // A Cloud Box has no connect state of its own: it is ready once its address is known
        // (gx_store/cloud_boxes.rs), and a stopped one wakes only on a send (Q1013).
        if gpui_is_cloud_box_machine(&reference.remote_machine_id)
            && self
                .gpui_remote_gxserver_request_target(&reference.remote_machine_id)
                .is_none()
        {
            self.dispatch_gpui_sidebar_toast(
                "info",
                "Cloud box stopped",
                "This cloud box is stopped. Send a message in its chat to wake it.",
                cx,
            );
            return false;
        }
        if !gpui_is_cloud_box_machine(&reference.remote_machine_id)
            && self
                .remote_machine_connect_states
                .get(&reference.remote_machine_id)
                .map(String::as_str)
                != Some(GpuiRemoteGxserverConnectState::Connected.wire_status_state())
        {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "Reconnect that computer from the sidebar, then try again.",
                cx,
            );
            return false;
        }
        let Some(target) = self.gpui_remote_gxserver_request_target(&reference.remote_machine_id)
        else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "Reconnect that computer from the sidebar, then try again.",
                cx,
            );
            return false;
        };
        let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
        let Some(config) = gpui_remote_attach_machine_config(
            settings_snapshot.object(),
            reference.remote_machine_id.as_str(),
        ) else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                "Remote action unavailable",
                "This computer's connection details are missing. Add them in Settings > Devices, then try again.",
                cx,
            );
            return false;
        };
        self.begin_gpui_remote_attach_terminal_open(
            reference,
            config,
            target,
            RemoteOpen {
                pane: requested_pane_id,
                placement: AgentsWorkspaceNewTerminalPlacement::Tab,
                workspace_restore,
            },
            cx,
        );
        true
    }

    pub(super) fn begin_gpui_remote_attach_terminal_open(
        &mut self,
        reference: GpuiRemoteAttachSessionReference,
        config: GpuiRemoteMachineConfig,
        target: GpuiRemoteGxserverRequestTarget,
        open: RemoteOpen,
        cx: &mut gpui::Context<Self>,
    ) {
        let RemoteOpen {
            pane: requested_pane_id,
            placement,
            workspace_restore,
        } = open;
        let key = GpuiRemoteAttachSessionKey::from(&reference);
        /*
        A remote sidebar click or restored native placeholder activates the
        owning machine-scoped workspace before lookup. The same path then
        focuses a live SSH attachment or re-arms the existing canonical tab.
        */
        self.swap_agents_workspace_to_project_id(
            Some(gpui_remote_scoped_project_id(
                key.remote_machine_id.as_str(),
                key.project_id.as_str(),
            )),
            cx,
        );
        self.set_sidebar_gxserver_remote_attach_focus_state(&key, cx);
        support_logs::append(
            support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.remoteAttach.openRequested",
            serde_json::json!({
                "machineId": key.remote_machine_id,
                "projectId": key.project_id,
                "sessionId": key.session_id,
            }),
        );
        // A session that already has a tab is focused or re-armed in place, never split again.
        let placement = if self.remote_attach_sessions.contains_key(&key) {
            AgentsWorkspaceNewTerminalPlacement::Tab
        } else {
            placement
        };
        // The marks moved above, in this same frame, for this same key, so the tab's focus below
        // must not send the store a second, identical tab selection.
        if self.focus_existing_gpui_remote_attach_terminal(&key, true, cx) {
            return;
        }
        self.show_rearming_gpui_remote_attach_tab(&key, cx);
        let open_chat_early = placement == AgentsWorkspaceNewTerminalPlacement::Tab
            && self
                .pending_agents_chat_launch_intents
                .contains(&GpuiWorkspaceTerminalSessionKey::Remote(key.clone()));
        let preview_pane_id = requested_pane_id.unwrap_or(self.agents_workspace.focused_pane);
        // Only a session whose row can't tell waits for its computer to describe it.
        let open_chat_early =
            open_chat_early && !self.show_remote_chat_from_row(&key, preview_pane_id, cx);
        self.prepare_gpui_remote_attach_request(
            reference,
            config,
            target,
            super::attach_request::RemoteAttachRequestIntent::Open {
                workspace_restore,
                requested_pane_id,
                placement,
                preview_pane_id: open_chat_early.then_some(preview_pane_id),
            },
            cx,
        );
    }

    /// Selects the tab a remote session already owns while its SSH client is re-armed in the
    /// background (a restored tab with no runtime, a sleeping one, or a chat tab still mounting).
    ///
    /// CDXC:RemoteMachines 2026-09-27 WHY:
    /// Such a click used to change nothing on screen until `/api/wakeSession` answered over the tunnel, which takes from a few milliseconds to several seconds, so a second click in that gap dropped the first open and the session never switched. The tab is selected in the click's own frame, as a local restored tab is (CDXC:FocusRouting 2026-07-11), and the prepared plan re-arms this same tab when it lands (`open_gpui_remote_attach_terminal`). The keep-view intent is left for that re-arm to consume.
    pub(super) fn show_rearming_gpui_remote_attach_tab(
        &mut self,
        key: &GpuiRemoteAttachSessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session_id) = self.remote_attach_sessions.get(key).copied() else {
            return;
        };
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(session_id) else {
            return;
        };
        self.agents_workspace.select_tab(pane_id, session_id);
        if !self.pending_keep_view_remote_focus.contains(key) {
            self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
        }
        self.scroll_workspace_pane_active_tab(pane_id);
        self.persist_shell_layout_state();
        cx.notify();
    }

    /// Consumes the keep-view intent parked for this remote session by the native open action.
    ///
    /// CDXC:Workarea 2026-09-20 WHY:
    /// A remote attach armed to keep the view must not pull the keyboard out of it. The view panel
    /// itself no longer goes anywhere when a session opens, so this only decides focus now.
    fn take_remote_keep_view_focus(&mut self, key: &GpuiRemoteAttachSessionKey) -> bool {
        self.pending_keep_view_remote_focus.remove(key)
    }

    /// Selects the live tab of a remote session, when it has one. `marks_moved` says the caller
    /// already moved the sidebar focus to this session in this frame
    /// (`begin_gpui_remote_attach_terminal_open`), so it is not sent again.
    pub(crate) fn focus_existing_gpui_remote_attach_terminal(
        &mut self,
        key: &GpuiRemoteAttachSessionKey,
        marks_moved: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let Some(session_id) = self.remote_attach_sessions.get(key).copied() else {
            return false;
        };
        let Some(pane_id) = self.agents_workspace.pane_id_for_session(session_id) else {
            /*
            CDXC:RemoteMachines 2026-07-30:
            The mapped tab lives in the remote project's own workspace model.
            While another project's model is live its absence proves nothing;
            forgetting the mapping here would strand the parked tab and stack a
            duplicate attach tab on every click.
            */
            if self.agents_workspace_project_id.as_deref()
                == Some(
                    gpui_remote_scoped_project_id(
                        key.remote_machine_id.as_str(),
                        key.project_id.as_str(),
                    )
                    .as_str(),
                )
            {
                self.remote_attach_sessions.remove(key);
            }
            return false;
        };
        // A sleeping tab still has a mapping, but Resume must prepare a new attach plan
        // so the remote wakeSession request runs before this same tab is re-armed.
        if self
            .agents_workspace
            .session(session_id)
            .is_some_and(|session| {
                session.presentation_state == TerminalSessionPresentationState::Sleeping
            })
            || self.agents_tab_selected_local_runtime_missing(pane_id, session_id)
            || (self.agents_chat_mode_sessions.contains(&session_id)
                && self
                    .agents_workspace
                    .session(session_id)
                    .is_some_and(|session| {
                        session.presentation_state == TerminalSessionPresentationState::Mounting
                    }))
        {
            /*
            Parking a workspace drops local attach clients, so a restored
            remote tab keeps Running presentation with no live SSH client.
            Report "not existing" so the open path re-arms this same tab with a
            freshly prepared SSH attach payload instead of focusing dead
            content.
            */
            return false;
        }
        self.agents_workspace.select_tab(pane_id, session_id);
        self.activate_preferred_agents_chat_launch_intent(session_id, cx);
        if self.take_remote_keep_view_focus(key) {
            // Keep-view focus: the tab is selected, but the keyboard stays where it is.
        } else {
            self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
            self.request_agents_session_text_focus_handoff(
                AgentsTerminalBodyMountSlotId {
                    pane_id,
                    session_id,
                },
                cx,
            );
        }
        self.scroll_workspace_pane_active_tab(pane_id);
        self.persist_shell_layout_state();
        if !marks_moved {
            self.set_sidebar_gxserver_remote_attach_focus_state(key, cx);
        }
        self.reconcile_preferred_agents_chat_launch_intents(cx);
        cx.notify();
        true
    }

    pub(crate) fn open_gpui_remote_attach_terminal(
        &mut self,
        reference: GpuiRemoteAttachSessionReference,
        plan: GpuiRemoteAttachTerminalPlan,
        requested_pane_id: Option<WorkspacePaneId>,
        placement: AgentsWorkspaceNewTerminalPlacement,
        intent: GpuiRemoteAttachOpenIntent,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = GpuiRemoteAttachSessionKey::from(&reference);
        /*
        SSH plan preparation runs in the background, so by the time it
        completes the user may have focused something else. Mirror the local
        attach completion guard: only materialize the terminal while this
        remote session still owns the published presentation focus, instead
        of yanking the workspace back to the remote project.
        */
        let scoped_session_id = gpui_remote_scoped_session_id(
            key.remote_machine_id.as_str(),
            key.project_id.as_str(),
            key.session_id.as_str(),
        );
        if intent == GpuiRemoteAttachOpenIntent::AttachExistingSession
            && self
                .sidebar_gxserver_presentation_focus_state
                .focused_session_id
                .as_deref()
                != Some(scoped_session_id.as_str())
        {
            return;
        }
        /*
        CDXC:RemoteMachines 2026-07-30:
        Activate the remote project's own Agents workspace model before any
        tab lookup or creation. The per-project layout swap (2026-07-23)
        parks the outgoing model and clears the one-shot startup launch
        payload source, so mounting the SSH attach tab into whichever project
        happened to be live let a trailing project switch destroy the tab
        before it mounted. Swapping first makes the mount deterministic and
        turns the follow-up focus-state swap into a same-project no-op.
        */
        self.swap_agents_workspace_to_project_id(
            Some(gpui_remote_scoped_project_id(
                key.remote_machine_id.as_str(),
                key.project_id.as_str(),
            )),
            cx,
        );
        /*
        The sidebar projection is the display-title authority for both local
        and remote workspaces. Attach metadata is still needed before the
        sidebar has published a row, but it must not overwrite a projected
        display/primary/terminal/alias title when re-arming a restored tab.
        */
        let projected_tab_session = self
            .sidebar_gxserver_presentation_focus_state
            .active_project_tab_sessions
            .as_deref()
            .and_then(|sessions| {
                sessions.iter().find(|session| {
                    session.key == GpuiWorkspaceTerminalSessionKey::Remote(key.clone())
                })
            });
        let tab_title = projected_tab_session
            .map(|session| session.title.clone())
            .unwrap_or_else(|| plan.title.clone());
        let tab_agent_icon = projected_tab_session
            .and_then(|session| session.agent_icon)
            .or(plan.agent_icon);
        if self.focus_existing_gpui_remote_attach_terminal(&key, false, cx) {
            return;
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        let env_vars = gpui_remote_ssh_terminal_environment(plan.askpass.as_ref());
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let env_vars = Vec::new();
        let payload = AgentsTerminalExplicitLaunchPayload {
            working_directory: None,
            command: Some(plan.terminal_command),
            env_vars,
            initial_input: None,
            wait_after_command: false,
        };
        if payload.validate_launch_strings().is_err() {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                crate::app::remote_conn::attach_request::REMOTE_OPEN_FAILED_TITLE,
                "Ghostex couldn't open the remote terminal.",
                cx,
            );
            return;
        }
        let resolved_requested_pane_id =
            requested_pane_id.unwrap_or(self.agents_workspace.focused_pane);
        if let Some(existing_session_id) = self.remote_attach_sessions.get(&key).copied() {
            if let Some(existing_pane_id) = self
                .agents_workspace
                .pane_id_for_session(existing_session_id)
            {
                /*
                The live-tab case already returned through
                focus_existing_gpui_remote_attach_terminal above, so this
                mapped tab is a restored one whose SSH attach client was
                dropped when its workspace was parked. Re-arm the same tab
                with the freshly prepared attach payload — the identical
                reuse path local sessions take after a restart — instead of
                stacking a duplicate attach tab.
                */
                let Some(placed_pane_id) = self
                    .agents_workspace
                    .place_existing_session_for_new_terminal(
                        existing_pane_id,
                        requested_pane_id.unwrap_or(existing_pane_id),
                        existing_session_id,
                        placement,
                    )
                else {
                    self.dispatch_gpui_sidebar_toast(
                        "warning",
                        crate::app::remote_conn::attach_request::REMOTE_OPEN_FAILED_TITLE,
                        "Ghostex couldn't place the remote terminal in the requested pane.",
                        cx,
                    );
                    return;
                };
                let runtime_session_id = self
                    .agents_terminal_runtime_sessions
                    .ensure_runtime_session_id(existing_session_id);
                let mount_slot_id = AgentsTerminalBodyMountSlotId {
                    pane_id: placed_pane_id,
                    session_id: existing_session_id,
                };
                self.agents_terminal_launch_payload_source
                    .insert_explicit_payload_for_mount_slot(
                        runtime_session_id,
                        mount_slot_id,
                        payload.clone(),
                    );
                if let Some(session) = self
                    .agents_workspace
                    .terminal_sessions
                    .iter_mut()
                    .find(|session| session.id == existing_session_id)
                {
                    session.title = tab_title.clone();
                    session.agent_icon = tab_agent_icon;
                    session.set_presentation_state_with_startup_eligibility(
                        TerminalSessionPresentationState::Running,
                        false,
                    );
                }
                #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
                if let Some(askpass) = plan.askpass {
                    self.remote_attach_askpass_scripts
                        .insert(key.clone(), askpass);
                }
                self.agents_workspace
                    .select_tab(placed_pane_id, existing_session_id);
                self.activate_preferred_agents_chat_launch_intent(existing_session_id, cx);
                if self.take_remote_keep_view_focus(&key) {
                    // Keep-view focus: the tab is re-armed, but the keyboard stays where it is.
                } else {
                    self.focus_shell_target(ShellFocusTarget::AgentsPane(placed_pane_id), cx);
                    self.request_agents_session_text_focus_handoff(mount_slot_id, cx);
                }
                self.scroll_workspace_pane_active_tab(placed_pane_id);
                self.persist_shell_layout_state();
                self.set_sidebar_gxserver_remote_attach_focus_state(&key, cx);
                support_logs::append(
                    support_logs::GpuiSupportLog::TerminalFocus,
                    "gpui.remoteAttach.terminalOpened",
                    serde_json::json!({
                        "machineId": key.remote_machine_id,
                        "mode": "rearmedRestoredTab",
                        "sessionId": key.session_id,
                    }),
                );
                cx.notify();
                return;
            }
            self.remote_attach_sessions.remove(&key);
        }
        let created = match placement {
            AgentsWorkspaceNewTerminalPlacement::Tab => {
                self.agents_workspace.add_running_session_to_pane(
                    resolved_requested_pane_id,
                    tab_title.clone(),
                    tab_agent_icon,
                )
            }
            AgentsWorkspaceNewTerminalPlacement::SplitRight => self
                .agents_workspace
                .split_mounting_session_to_right_of_pane(resolved_requested_pane_id),
            AgentsWorkspaceNewTerminalPlacement::SplitBelow => self
                .agents_workspace
                .split_mounting_session_below_pane(resolved_requested_pane_id),
            AgentsWorkspaceNewTerminalPlacement::BottomRow => self
                .agents_workspace
                .resolve_action_pane_id(resolved_requested_pane_id)
                .map(|resolved_pane_id| {
                    self.agents_workspace.focus_pane(resolved_pane_id);
                    self.agents_workspace.append_mounting_session_bottom_row()
                }),
        };
        let Some((pane_id, session_id)) = created else {
            self.dispatch_gpui_sidebar_toast(
                "warning",
                crate::app::remote_conn::attach_request::REMOTE_OPEN_FAILED_TITLE,
                "Ghostex couldn't create a pane for the remote terminal.",
                cx,
            );
            return;
        };
        if let Some(session) = self
            .agents_workspace
            .terminal_sessions
            .iter_mut()
            .find(|session| session.id == session_id)
        {
            session.title = tab_title;
            session.agent_icon = tab_agent_icon;
            session.set_presentation_state_with_startup_eligibility(
                TerminalSessionPresentationState::Running,
                false,
            );
        }
        let runtime_session_id = self
            .agents_terminal_runtime_sessions
            .ensure_runtime_session_id(session_id);
        let mount_slot_id = AgentsTerminalBodyMountSlotId {
            pane_id,
            session_id,
        };
        self.agents_terminal_launch_payload_source
            .insert_explicit_payload_for_mount_slot(runtime_session_id, mount_slot_id, payload);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(askpass) = plan.askpass {
            self.remote_attach_askpass_scripts
                .insert(key.clone(), askpass);
        }
        self.remote_attach_sessions.insert(key.clone(), session_id);
        self.activate_preferred_agents_chat_launch_intent(session_id, cx);
        if self.take_remote_keep_view_focus(&key) {
            // Keep-view focus: the tab is created, but the keyboard stays where it is.
        } else {
            self.focus_shell_target(ShellFocusTarget::AgentsPane(pane_id), cx);
            self.request_agents_session_text_focus_handoff(mount_slot_id, cx);
        }
        self.scroll_workspace_pane_active_tab(pane_id);
        self.persist_shell_layout_state();
        self.set_sidebar_gxserver_remote_attach_focus_state(&key, cx);
        support_logs::append(
            support_logs::GpuiSupportLog::TerminalFocus,
            "gpui.remoteAttach.terminalOpened",
            serde_json::json!({
                "machineId": key.remote_machine_id,
                "mode": "createdRunningAttachTab",
                "sessionId": key.session_id,
            }),
        );
        cx.notify();
    }
}
