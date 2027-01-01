use serde_json::{Value, json};

use crate::GhostexGpuiApp;

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(crate) struct NativeSidebarAction {
    pub(crate) command: Value,
}

impl GhostexGpuiApp {
    pub(crate) fn handle_native_sidebar_action(
        &mut self,
        action: &NativeSidebarAction,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if action
            .command
            .get("type")
            .and_then(serde_json::Value::as_str)
            == Some("renameCollection")
        {
            if let Some(id) = action.command["collectionId"].as_str() {
                self.begin_native_collection_rename(id, window, cx);
            }
        } else if action.command["type"] == "extensionPanel" {
            // A row of a sidebar extension's panel menu (extension_panel/actions.rs).
            self.run_native_sidebar_extension_panel_command(&action.command, window, cx);
        } else if action.command["type"] == "beadsMenu" {
            // A row of a Beads view menu (native_beads/menus.rs) shown with this menu.
            self.run_beads_menu_command(&action.command, window, cx);
        } else if action.command["type"] == "inboxMenu" {
            // A row of an Inbox menu (native_inbox/menus.rs) shown with this menu.
            self.run_inbox_menu_command(&action.command, cx);
        } else if action.command["type"] == ghostex_gx_core::FOLD_MENU_ROWS {
            self.fold_native_sidebar_menu_rows(cx);
        } else if action.command["type"] == "storageMenu" {
            // A row of the Storage page's right click menu (native_storage/menu.rs).
            self.run_storage_menu_command(&action.command, cx);
        } else if action.command["type"] == "libraryMenu" {
            // A row of a file's menu in the Library (native_library/actions.rs).
            self.run_library_menu_command(&action.command, window, cx);
        } else if action.command["type"] == "islandsMenu" {
            // A row of an island's menu (islands/menu.rs) shown with this menu.
            #[cfg(not(ghostex_web))]
            self.run_islands_menu_command(&action.command, window, cx);
        } else if action.command["type"] == "spaceHolds" {
            // Accounts and connectors in a Space tile's menu (flow/space_panel.rs).
            #[cfg(not(ghostex_web))]
            if let Some(space) = action.command["space"].as_str() {
                self.open_flow_space_panel(space, cx);
            }
        } else if action.command["type"] == "chief" {
            // Chief's row and menu (native_sidebar/chief.rs).
            self.run_native_sidebar_chief_command(&action.command, window, cx);
        } else if action.command["type"] == "gbots" {
            // Main Hub's GBots rows and menus (native_sidebar/gbots_rows.rs).
            self.run_native_sidebar_gbots_command(&action.command, window, cx);
        } else if action.command["type"] == "openAutopilotSettings" {
            #[cfg(not(ghostex_web))]
            self.open_gpui_settings_tab("autopilot", Some(window), cx);
        } else if action.command["type"] == "openNoProjectSettings" {
            // No project's Configure row (gx-core sidebar_menu/project.rs).
            #[cfg(not(ghostex_web))]
            self.open_gpui_settings_no_project(cx);
        } else if action.command["type"] == "openNotifications" {
            // The sidebar menu carries Notifications only while the bell is out of the row, so the
            // dropdown hangs from the menu button instead of the bell's last painted spot. The
            // bell's own anchor is left alone: it is only ever a bell's (CDXC:Notifications
            // 2026-11-21 on `toggle_gpui_titlebar_notifications_popup_at`).
            let anchor = self.native_sidebar.more_button_bounds.get();
            self.toggle_gpui_titlebar_notifications_popup_at(anchor, window, cx);
        } else if action.command["action"] == ghostex_gx_core::NEW_SPACE_ACTION
            || (action.command["type"] == "editSpace" && action.command["spaceId"].is_null())
        {
            self.open_new_space(window, cx);
        } else if action.command["type"] == "removeActiveProjects" {
            // The Active projects star's menu (active_projects.rs).
            self.remove_native_active_projects(cx);
        } else if action.command["type"] == "selectSpace" {
            // The More menu's overflowing Spaces switch with the same slide-and-fade as the row.
            if let Some(id) = action.command["spaceId"].as_str() {
                self.select_native_space(id, cx);
            }
        } else if action.command["type"] == "renameGroup" {
            if let Some(id) = action.command["groupId"].as_str() {
                self.begin_native_sidebar_rename("group", id, window, cx);
            }
        } else if action.command["type"] == "renameProject" {
            if let Some(id) = action.command["groupId"].as_str() {
                self.open_edit_project_modal(id, cx);
            }
        } else if action.command["type"] == "claudeCloudSessionAction" {
            // A Claude cloud session's Open on claude.ai and Bring to This Computer
            // (native_sidebar/claude_cloud.rs).
            self.run_native_sidebar_claude_cloud_action(&action.command, cx);
        } else if action.command["type"] == "agentboxSessionAction" {
            // A box session's Open Box Web App, Open Box Screen, Stop Box and Destroy Box
            // (native_sidebar/agentbox.rs); Destroy asks first.
            self.run_native_sidebar_agentbox_action(&action.command, cx);
        } else if action
            .command
            .get("type")
            .and_then(serde_json::Value::as_str)
            == Some("showMenu")
        {
            let coordinate = |key| {
                gpui::px(
                    action
                        .command
                        .get(key)
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0) as f32,
                )
            };
            let position = gpui::point(coordinate("x"), coordinate("y"));
            let scale = action
                .command
                .get("scale")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0) as f32;
            Self::show_native_sidebar_menu(&action.command["items"], position, scale, window, cx);
        } else {
            self.dispatch_native_sidebar_ui(action.command.clone(), cx);
        }
    }

    pub(crate) fn dispatch_native_sidebar_command(
        &mut self,
        message: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_native_sidebar_ui(json!({"type": "command", "message": message}), cx);
    }

    pub(crate) fn dispatch_native_sidebar_ui(
        &mut self,
        command: Value,
        cx: &mut gpui::Context<Self>,
    ) {
        if command["type"] == "command"
            && matches!(
                command["message"]["type"].as_str(),
                Some("createSession" | "selectProject" | "selectMachine")
            )
        {
            self.close_device_checks(cx);
        }
        // CDXC:Sidebar 2026-09-21 WHY:
        // The list is not ready yet (the launch window: the sidebar's own state has not been read
        // back; until 2026-09-25 also while the runtime had not posted the HUD), so the renderer is drawing the loading
        // skeleton and every id in this command names a row of a list nobody has seen. Dropped
        // here, once and counted, rather than let through: the planners below would each decline
        // it and the fall-through would then hand a command nobody can perform to the end of the
        // dispatch (gx_store/sidebar_runtime_route.rs).
        if !self.gx_store_sidebar_list_ready() {
            self.gx_store_drop_sidebar_command_before_ready(&command);
            return;
        }
        // What opens low in the list scrolls into view (scroll.rs).
        match command["type"].as_str() {
            Some("toggleGroup") => self.note_native_sidebar_opening(true),
            Some(
                "toggleSection"
                | "toggleCoordinator"
                | "toggleCoordinatorOlder"
                | "toggleProjectFolders"
                | "toggleMachineFold",
            ) => self.note_native_sidebar_opening(false),
            Some("collectionAction") if command["action"] == "toggle" => {
                self.note_native_sidebar_opening(false)
            }
            _ => {}
        }
        // The session menu's Open in a Popup, a desktop-only row (app/session_popup/).
        if command["type"] == "sessionAction"
            && command["action"] == crate::app::session_popup::OPEN_IN_NEW_WINDOW_ACTION
        {
            if let Some(row_id) = command["sessionId"].as_str() {
                self.open_session_popup_for_row(row_id, cx);
            }
            return;
        }
        // Move to Project (move_to_project.rs): asked once, a gxserver call of its own, then the
        // moved chat opens.
        if command["type"] == "command" && command["message"]["type"] == "moveSessionToProject" {
            self.move_native_sidebar_session_to_project(&command["message"], cx);
            return;
        }
        // Back with its project (gx_store/chat_places.rs).
        if command["type"] == "placeSession" {
            self.gx_store_place_session(&command, cx);
            return;
        }
        // Delete, whose toast has an Undo of its own (delete_chat.rs).
        if command["type"] == "command" && command["message"]["type"] == "deleteSession" {
            self.delete_native_sidebar_chat(&command, cx);
            return;
        }
        // Mark Unread on a session row or multi-selection (Q5425): sets the unseen attention dot
        // locally and reports `markUnread` to the session's daemon.
        if command["type"] == "command" && command["message"]["type"] == "markSessionUnread" {
            if let Some(session) = command["message"]["sessionId"]
                .as_str()
                .and_then(ghostex_gx_core::SessionKey::parse_sidebar_session_id)
            {
                self.gx_store_mark_session_unread(session, cx);
            }
            return;
        }
        // Undo for chat list actions (undo.rs): the reverse is read from the row as it is drawn
        // now, before the action changes it, and remembered once the action goes ahead (after a
        // Close's confirmation below).
        #[cfg(not(ghostex_web))]
        let undo = self.sidebar_undo_before(&command);
        // A Close that would stop a coordinator or a busy agent asks first, and comes back through
        // here once confirmed (gx_store/sidebar_close_confirm.rs).
        if self.gx_store_ask_before_sidebar_close(&command, cx) {
            return;
        }
        #[cfg(not(ghostex_web))]
        if let Some(undo) = undo {
            self.sidebar_undo_record(undo, cx);
        }
        // A row's context menu is built for the row the user opened, and since M4c the store
        // builds it: the panel is filled in this frame instead of after a round trip through the
        // old runtime (gx_store/sidebar_menus.rs).
        if self.gx_store_answer_session_menu(&command, cx) {
            return;
        }
        // The Unified sidebar's filter (gx_store/unified_sidebar.rs).
        if self.gx_store_run_unified_sidebar_command(&command, cx) {
            return;
        }
        // A project menu's Clone on… row (background_jobs/clone_on.rs).
        if command["type"] == ghostex_gx_core::CLONE_PROJECT_ON_MACHINE {
            self.clone_project_on_machine(&command, cx);
            return;
        }
        // A computer tile's Open screen, and its card's Turn on Remote screen
        // (app/remote_screen_state.rs).
        if command["type"] == "openRemoteScreen" {
            if let Some(machine_id) = command["machineId"].as_str() {
                self.remote_screen_open(machine_id.to_string(), cx);
            }
            return;
        }
        // The rail's Remote screen menu: Settings › Devices on its Remote screen page.
        #[cfg(not(ghostex_web))]
        if command["type"] == "connectForScreen" {
            self.connect_for_full_access(cx);
            return;
        }
        // The menu of the rail's Hey Ghostex button.
        #[cfg(not(ghostex_web))]
        if self.run_hey_ghostex_command(&command, cx) {
            self.dismiss_native_sidebar_menu(cx);
            return;
        }
        if command["type"] == "remoteScreenSettings" {
            self.route_remote(
                crate::app::window::settings_modal::SettingsOpenRequest {
                    initial_remote_section: Some("remoteScreen".into()),
                    ..Default::default()
                },
                cx,
            );
            return;
        }
        if command["type"] == "turnOnRemoteScreen" {
            if let Some(machine_id) = command["machineId"].as_str() {
                self.remote_screen_turn_on(machine_id.to_string(), cx);
            }
            return;
        }
        // A machine tab's Update item (remote_conn/app_update.rs).
        if command["type"] == "remoteAppUpdate" {
            if let Some(command) = command.as_object() {
                self.handle_remote_app_update_command(command, cx);
            }
            return;
        }
        // The launcher opening re-reads this computer's agentbox boxes for its Run in a Box page
        // (gx_store/agentbox.rs).
        if command["type"] == "agentAccounts" && command["action"] == "load" {
            self.refresh_agentbox_locations(crate::app::gx_store::AGENTBOX_STATUS_ON_OPEN, cx);
        }
        // The launcher's account pages and a row's Switch Account flyout call the daemon from here
        // and fill the panel the menu already opened (gx_store/sidebar_accounts.rs).
        if self.gx_store_run_sidebar_accounts(&command, cx) {
            return;
        }
        // Git, worktree and Export menu items (gx_store/git/actions.rs).
        if self.gx_store_run_sidebar_git(&command, cx) {
            return;
        }
        // The Issues view's briefcase and a session card's work chips (gx_store/work_mode.rs).
        if self.gx_store_run_work_mode(&command, cx) {
            return;
        }
        // The pin of a row of a pane's three dots (islands/menu.rs).
        #[cfg(not(ghostex_web))]
        if self.run_islands_menu_pin(&command, cx) {
            return;
        }
        // The rail's ⋯ menu, its pins and its icons' right-click menu (app/sidebar_rail/menu.rs).
        if self.run_sidebar_rail_command(&command, cx) {
            return;
        }
        // A link of the rail's ⋯ menu, Add link… and a link's Edit… and Remove (app/custom_links/).
        if self.run_custom_link_command(&command, cx) {
            return;
        }
        // The workspace tile's menu and a project's Move to workspace (gx_store/workspaces.rs).
        if self.gx_store_run_workspaces(&command, cx) {
            return;
        }
        // A project's Advanced > Autopilot row (gx_store/autopilot.rs).
        // A project's Folders › rows and folder rows (gx_store/project_folders.rs).
        if self.gx_store_run_project_folders(&command, cx) {
            return;
        }
        if self.gx_store_run_autopilot(&command, cx) {
            return;
        }
        // A session's Link to menu rows and a merged PR's Clean up / Keep chips (gx_store/work_links.rs).
        if self.gx_store_run_work_links(&command, cx) {
            return;
        }
        // A session link's chip, its list's remove and Link buttons (gx_store/session_links.rs).
        if self.gx_store_run_session_links(&command, cx) {
            return;
        }
        // A row on a REMOTE machine: its sleep, wake, close, fork, flags, snooze and Full Reload
        // are calls down that machine's tunnel, sent through the same function the old runtime's
        // bridge message reaches, and nothing local moves (gx_store/sidebar_remote.rs).
        if self.gx_store_run_sidebar_remote(&command, cx) {
            return;
        }
        // An action the store owns is performed here and goes no further: the old runtime resolved
        // the same ids and came straight back over the fixed native bridge, so sending it on would
        // run the action twice (gx_store/sidebar_actions.rs).
        if self.gx_store_run_sidebar_action(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_more_menu(&command, cx) {
            return;
        }
        // Sleep and wake call the daemon from here, so the command must not also reach the old
        // runtime: it would make the same call a second time (gx_store/sidebar_lifecycle.rs).
        if self.gx_store_run_sidebar_lifecycle(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_close(&command, cx) {
            return;
        }
        if self.gx_store_run_close_after_done(&command, cx) {
            return;
        }
        // An orchestrator's Goal & Instructions and Memory, a thread's Mark Thread Done and
        // Reopen Thread (gx_store/coordinator_actions.rs).
        if self.gx_store_run_coordinator_action(&command, cx) {
            return;
        }
        if self.gx_store_run_session_edit_command(&command, cx) {
            return;
        }
        if self.gx_store_run_group_sleep(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_fork(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_flags(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_modal(&command, cx) {
            return;
        }
        // The More menu's rows, a machine's Configure, the Space editor and a project header's Add
        // Worktree and History open an app modal and nothing else. Each is a RENDERER command at
        // the TOP level, which is the envelope piece 3d got wrong (gx_store/sidebar_open.rs).
        if self.gx_store_run_sidebar_open(&command, cx) {
            return;
        }
        // Snooze reads the clock and the local calendar here and posts the same two commands the
        // renderer posts; the call it sends back arrives at the arm below (gx_store/sidebar_snooze.rs).
        if self.gx_store_run_sidebar_snooze_action(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_snooze(&command, cx) {
            return;
        }
        // Full Reload is the sleep and the wake in order, ending in the lifecycle path above
        // (gx_store/sidebar_reload.rs).
        if self.gx_store_run_sidebar_reload(&command, cx) {
            return;
        }
        // A project's Full Reload and a user-made group's are that reload over a set, one row at a
        // time (gx_store/sidebar_reload.rs).
        if self.gx_store_run_sidebar_reload_set(&command, cx) {
            return;
        }
        // A drag writes an order rather than calling the daemon in the moment: the drop decides the
        // set and the order, and the message it posts edits the workspace session groups document
        // or sends the project's manual order (gx_store/sidebar_drag.rs). `moveSession` is a
        // RENDERER command and arrives at the top level; `createGroupFromSession` is wrapped.
        if self.gx_store_run_sidebar_session_move(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_order_write(&command, cx) {
            return;
        }
        // A PROJECT drag is one gesture across three documents: the project order, the collection
        // the row landed in, and a Space it was dropped on. All three are answered here, because
        // `moveGroup` joins the target's collection in the same gesture and a port that wrote only
        // the order would reorder the row and drop it out of its folder
        // (gx_store/project_docs.rs). Every payload in the family is a RENDERER command and
        // arrives at the top level, the membership menus included.
        if self.gx_store_run_project_move(&command, cx) {
            return;
        }
        // A Project Group's Rename, colour and Ungroup write the same collections document without
        // being moves, so they are answered beside them and go no further: the old runtime would
        // otherwise write and push the document a second time (gx_store/collection_menu.rs).
        if self.gx_store_run_collection_menu_edit(&command, cx) {
            return;
        }
        // A Space icon's Sleep Space names the Space's projects and awake rows, sleeps the views
        // those projects have open, and hands the rows to the bulk path below as one
        // `setSessionsSleeping` (gx_store/space_sleep.rs).
        if self.gx_store_run_sidebar_space_sleep(&command, cx) {
            return;
        }
        if self.gx_store_run_mute(&command, cx) {
            return;
        }
        // A Space menu's Hide Space and Unhide Space (gx_store/space_hide.rs).
        if self.gx_store_run_sidebar_space_hide(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_space_hide_here(&command, cx) {
            return;
        }
        // The bulk menu, a collection's lifecycle items and a project's Sleep, Wake and Close
        // resolve their set here and fan out into the per-session actions above, paced when the
        // action is a sleep (gx_store/sidebar_bulk.rs).
        if self.gx_store_run_sidebar_batch(&command, cx) {
            return;
        }
        if self.gx_store_run_sidebar_bulk(&command, cx) {
            return;
        }
        // Two of the menus' inputs live in client storage and are written by the handler this
        // command is on its way to; the cached copy is dropped so the redraw that follows reads
        // the new value instead of waiting out its second.
        self.gx_store_note_menu_host_write(&command);
        if command["type"] == "selectSession" && command["mode"] == "focus" {
            if let Some(session_id) = command["sessionId"].as_str() {
                crate::app::native_chat::diagnostics::focus_requested(session_id);
                self.navigation_history_session_clicked(session_id);
            }
            crate::support_logs::append(
                crate::support_logs::GpuiSupportLog::SidebarRefresh,
                "gpui.sidebar.focusRequested",
                json!({"sessionId": command["sessionId"]}),
            );
        }
        // A click on a row of a REMOTE machine: the store acknowledges the attention, performs the same `openRemoteSessionTerminal` the old runtime posted, and the
        // open's own tab selection moves the remote focus marks, so the command goes no further
        // (gx_store/sidebar_remote_focus.rs), for a machine this run has not streamed too.
        if let Some(plan) = self.gx_store_plan_remote_row_focus(&command) {
            self.close_device_checks(cx);
            self.gx_store_focus_remote_row(&command, &plan, cx);
            return;
        }
        // A click on a row of THIS computer: the page's half of it (the multi-selection cleared, an
        // open app modal closed) and the focus the runtime's `focusSession` used to make are both
        // performed by the store, so the five senders that post this command share ONE route with
        // no page in it (gx_store/sidebar_focus_route.rs).
        if self.gx_store_focus_local_row(&command, cx) {
            self.close_device_checks(cx);
            return;
        }
        if self.gx_store_run_sidebar_create(&command, cx) {
            return;
        }
        if self.gx_store_claim_focus_command(&command, cx) {
            return;
        }
        self.stage_agent_launch_placeholder(&command, cx);
        // The Space a `selectSpace` is LEAVING, read before the intent below moves it: the restore
        // that follows only runs when the selection really changed (gx_store/space_switch.rs).
        let space_switch = self.gx_store_space_switch_before(&command);
        // The same for a machine-picker switch (gx_store/machine_switch.rs).
        let machine_switch = self.gx_store_machine_switch_before(&command);
        // A command that moves the sidebar's own state (collapse, Space, filters, hidden items,
        // selection) moves the Rust state here, and that IS its whole answer: nothing else has an
        // arm for any of them (gx_store/sidebar_ui_commands.rs).
        let ui_only = self.gx_store_note_sidebar_command(&command, cx);
        // Close Project is focus-moving work the page used to do on the message's way past: the
        // store names the session the close focuses, from the list it draws
        // (gx_store/sidebar_close_project.rs).
        let command = self.gx_store_add_close_project_successor(command);
        // What is left has no owner, or was the sidebar's own state (gx_store/sidebar_runtime_route.rs).
        self.gx_store_note_unanswered_sidebar_command(&command, ui_only);
        // The Space the switch landed on reopens the session it was last left on, from the list the
        // intent above has just rebuilt. It posts the same `focusSession` the page posted, after
        // the page has been told, so the order of the two messages is the one the runtime used
        // to see (gx_store/space_switch.rs).
        if let Some(before) = space_switch {
            self.gx_store_restore_space_switch_focus(before, cx);
        }
        // The computer the picker switched to reopens the session it was last left on.
        if let Some(before) = machine_switch {
            self.gx_store_restore_machine_switch_focus(before, cx);
        }
    }
}
