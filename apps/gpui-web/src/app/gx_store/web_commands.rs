//! What a sidebar command does in the browser: the desktop's own `sidebar_*.rs` executor files (symlinked into this folder) in the desktop's order, then the page's parts: the sidebar's own state (the core's `SidebarUiStore`, saved to localStorage under the same keys and formats the desktop uses), a row's menu, and focus (the page opens the session in its work area).
use ghostex_gx_core as sidebar_ui;
use ghostex_gx_core::{
    Event, HoverAction, Intent, MenuItem, SectionId, SidebarMenus, SidebarUiIntent,
};
use serde_json::Value;

use super::host::now_ms;
use crate::GhostexGpuiApp;

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn section_id(value: &str) -> Option<SectionId> {
    Some(match value {
        "browser" => SectionId::Browser,
        "pinned" => SectionId::Pinned,
        "autopilot" => SectionId::Autopilot,
        "drafts" => SectionId::Drafts,
        "working" => SectionId::Working,
        "sessions" => SectionId::Sessions,
        "parked" => SectionId::Parked,
        "snoozed" => SectionId::Snoozed,
        _ => return None,
    })
}

impl GhostexGpuiApp {
    pub(super) fn gx_store_restore_sidebar_ui(&mut self) {
        let Some(storage) = local_storage() else {
            return;
        };
        let read = |key: &str| storage.get_item(key).ok().flatten();
        let mut state = self.gx_store.sidebar_ui.state().clone();
        state.collapse = sidebar_ui::collapse_state_from_storage(
            read(sidebar_ui::COLLAPSE_STORAGE_KEY).as_deref(),
            None,
            None,
        );
        state.hidden_items = sidebar_ui::hidden_items_from_storage(
            read(sidebar_ui::HIDDEN_ITEMS_STORAGE_KEY).as_deref(),
        );
        self.gx_store.sidebar_ui.restore(state);
    }

    pub(crate) fn gx_store_persist_sidebar_ui(&mut self) {
        let owed = self.gx_store.sidebar_ui.take_pending();
        if owed.is_empty() {
            return;
        }
        let Some(storage) = local_storage() else {
            return;
        };
        let state = self.gx_store.sidebar_ui.state();
        let existing = storage
            .get_item(sidebar_ui::COLLAPSE_STORAGE_KEY)
            .ok()
            .flatten();
        let _ = storage.set_item(
            sidebar_ui::COLLAPSE_STORAGE_KEY,
            &sidebar_ui::collapse_into_storage(&state.collapse, existing.as_deref()),
        );
        let _ = storage.set_item(
            sidebar_ui::HIDDEN_ITEMS_STORAGE_KEY,
            &sidebar_ui::hidden_items_into_storage(&state.hidden_items),
        );
    }

    /// The desktop's `gx_store_apply_sidebar_ui_intent`: moves the sidebar's own state, saves it, and rebuilds the list. Returns whether it moved.
    pub(crate) fn gx_store_apply_sidebar_ui_intent(
        &mut self,
        intent: SidebarUiIntent,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        let changed = self.gx_store.sidebar_ui.apply(intent).changed;
        if changed {
            self.gx_store_persist_sidebar_ui();
            self.gx_store_sidebar_state_changed(cx);
        }
        changed
    }

    fn sidebar_ui_intent(&self, command: &Value) -> Option<SidebarUiIntent> {
        let text = |key: &str| command.get(key).and_then(Value::as_str).map(str::to_string);
        match command.get("type").and_then(Value::as_str)? {
            "toggleGroup" => Some(SidebarUiIntent::ToggleGroupCollapsed {
                group_id: text("groupId")?,
            }),
            "toggleHoverActions" => Some(SidebarUiIntent::ToggleHoverActions {
                storage_id: text("groupId")?,
            }),
            "toggleProjectFolders" => Some(SidebarUiIntent::ToggleProjectFolders {
                storage_id: text("groupId")?,
            }),
            "toggleSection" => Some(SidebarUiIntent::ToggleSection {
                storage_id: text("groupId")?,
                section: section_id(command.get("section").and_then(Value::as_str)?)?,
            }),
            "toggleCoordinator" => Some(SidebarUiIntent::ToggleCoordinatorCollapsed {
                sidebar_session_id: text("sessionId")?,
            }),
            "toggleCoordinatorOlder" => Some(SidebarUiIntent::ToggleCoordinatorOlderThreads {
                sidebar_session_id: text("sessionId")?,
            }),
            "toggleMachineFold" => Some(SidebarUiIntent::ToggleMachineFold { key: text("key")? }),
            "machineNotice" => Some(SidebarUiIntent::SetMachineNoticeCollapsed {
                machine_id: text("machineId")?,
                state: text("collapsedState"),
            }),
            "selectSpace" => Some(SidebarUiIntent::SelectSpace {
                space_id: text("spaceId")?,
            }),
            "setSidebarMode" => Some(SidebarUiIntent::SetSidebarMode {
                mode: ghostex_gx_core::SidebarMode::parse(
                    command.get("mode").and_then(Value::as_str)?,
                )?,
            }),
            "toggleTagFilter" => Some(SidebarUiIntent::ToggleTagFilter { tag: text("tag")? }),
            // The panel below the Projects list (native_sidebar/extension_panel/dock.rs).
            "extensionDock" => match command.get("op").and_then(Value::as_str)? {
                "dock" => Some(SidebarUiIntent::DockExtension {
                    extension_id: text("extensionId")?,
                }),
                "undock" => Some(SidebarUiIntent::UndockExtension {
                    extension_id: text("extensionId")?,
                }),
                "select" => Some(SidebarUiIntent::SelectDockedExtension {
                    extension_id: text("extensionId")?,
                }),
                "fold" => Some(SidebarUiIntent::SetExtensionDockFolded {
                    folded: command.get("folded").and_then(Value::as_bool)?,
                }),
                "height" => Some(SidebarUiIntent::SetExtensionDockHeight {
                    height: u32::try_from(command.get("height").and_then(Value::as_u64)?).ok()?,
                }),
                _ => None,
            },
            "sidebarAction" if command["action"] == "showHidden" => {
                Some(SidebarUiIntent::ToggleShowHidden)
            }
            "sidebarAction" if command["action"] == "showAllProjects" => {
                Some(SidebarUiIntent::ToggleShowAllProjects)
            }
            "selectSession" if matches!(command["mode"].as_str(), Some("clear" | "focus")) => {
                Some(SidebarUiIntent::SetSelectedSessions {
                    session_ids: Vec::new(),
                })
            }
            _ => None,
        }
    }

    /// A sidebar command, through the desktop's own store handlers in the desktop's order (`native_sidebar/actions.rs` `dispatch_native_sidebar_ui`), each on the envelope it expects: a gxserver message wrapped as `{type: "command", message}`, a renderer command at the top level. Left out are the handlers for what a page does not have: remote machines, Keep Awake, Space Sleep's views.
    pub(crate) fn web_run_sidebar_command(&mut self, command: Value, cx: &mut gpui::Context<Self>) {
        if !self.gx_store_sidebar_list_ready() {
            return;
        }
        // The desktop's question before a Close that would stop a coordinator or a busy agent.
        if self.gx_store_ask_before_sidebar_close(&command, cx) {
            return;
        }
        if self.web_answer_session_menu(&command, cx)
            || self.run_sidebar_rail_command(&command, cx)
            || self.gx_store_run_unified_sidebar_command(&command, cx)
            || self.gx_store_run_sidebar_accounts(&command, cx)
            || self.gx_store_run_sidebar_git(&command, cx)
            || self.gx_store_run_work_mode(&command, cx)
            || self.gx_store_run_work_links(&command, cx)
            || self.gx_store_run_session_links(&command, cx)
            || self.gx_store_run_workspaces(&command, cx)
            || self.gx_store_run_autopilot(&command, cx)
            || self.gx_store_run_project_folders(&command, cx)
            || self.gx_store_run_sidebar_action(&command, cx)
            || self.gx_store_run_sidebar_lifecycle(&command, cx)
            || self.gx_store_run_sidebar_close(&command, cx)
            || self.gx_store_run_close_after_done(&command, cx)
            || self.gx_store_run_coordinator_action(&command, cx)
            || self.gx_store_run_session_edit_command(&command, cx)
            || self.gx_store_run_group_sleep(&command, cx)
            || self.gx_store_run_sidebar_fork(&command, cx)
            || self.gx_store_run_sidebar_flags(&command, cx)
            || self.gx_store_run_sidebar_modal(&command, cx)
            || self.gx_store_run_sidebar_open(&command, cx)
            || self.gx_store_run_sidebar_snooze_action(&command, cx)
            || self.gx_store_run_sidebar_snooze(&command, cx)
            || self.gx_store_run_sidebar_reload(&command, cx)
            || self.gx_store_run_sidebar_reload_set(&command, cx)
            || self.gx_store_run_sidebar_session_move(&command, cx)
            || self.gx_store_run_sidebar_order_write(&command, cx)
            || self.gx_store_run_project_move(&command, cx)
            || self.gx_store_run_collection_menu_edit(&command, cx)
            || self.gx_store_run_sidebar_space_hide(&command, cx)
            || self.gx_store_run_sidebar_batch(&command, cx)
            || self.gx_store_run_sidebar_bulk(&command, cx)
            || self.gx_store_run_sidebar_create(&command, cx)
        {
            return;
        }
        // The drawing code wraps runtime-bound messages as `{type: "command", message}`.
        let command = match command.get("type").and_then(Value::as_str) {
            Some("command") => command["message"].clone(),
            _ => command,
        };
        if let Some(intent) = self.sidebar_ui_intent(&command) {
            self.gx_store_apply_sidebar_ui_intent(intent, cx);
            // The sidebar's own state is the whole answer; a clear-selection click also focuses, below.
            if command["type"] != "selectSession" {
                return;
            }
        }
        if command["type"] == "selectSession" && command["mode"] == "focus" {
            if let Some(row_id) = command["sessionId"].as_str() {
                self.web_focus_row(row_id, cx);
            }
            return;
        }
        // Shared code that opens a chat it just made or moved (gx_store/chat_move.rs).
        if command["type"] == "focusSession" {
            // Its row may not have reached this list yet, so the id names the chat on its own.
            let row_id = command["sessionId"].as_str().unwrap_or_default();
            let session = self
                .gx_store
                .session_key_for_row(row_id)
                .or_else(|| ghostex_gx_core::SessionKey::parse_sidebar_session_id(row_id));
            if let Some(session) = session {
                self.web_open_session(session, cx);
            }
            return;
        }
        log::info!("sidebar command not handled on web: {}", command["type"]);
    }

    /// `?session=<projectId>:<sessionId>` opens that session once the list has it, and `&surface=terminal` shows its terminal: a deep link, and what the screenshot driver uses.
    pub(crate) fn web_open_linked_session(&mut self, cx: &mut gpui::Context<Self>) {
        if self.open_session.is_some() || self.linked_session_opened {
            return;
        }
        let Some(search) = web_sys::window().and_then(|window| window.location().search().ok())
        else {
            return;
        };
        let parameter = |name: &str| {
            search.trim_start_matches('?').split('&').find_map(|pair| {
                pair.strip_prefix(name)?
                    .strip_prefix('=')
                    .map(str::to_string)
            })
        };
        let Some((project_id, session_id)) = parameter("session").and_then(|value| {
            value
                .split_once(':')
                .map(|(p, s)| (p.to_string(), s.to_string()))
        }) else {
            return;
        };
        // The sidebar can be ready with a waiting placeholder. Wait for the actual session
        // so a terminal link cannot set the agent view before we know the session kind.
        // The store also includes rows hidden under a collapsed heading or coordinator.
        let session = ghostex_gx_core::SessionKey::local(project_id, session_id);
        if self
            .gx_store
            .core
            .presentation()
            .session(&session)
            .is_none()
        {
            return;
        }
        self.linked_session_opened = true;
        self.web_open_session(session, cx);
        if parameter("surface").as_deref() == Some("terminal") {
            self.web_show_terminal(true, cx);
        }
    }

    fn web_focus_row(&mut self, row_id: &str, cx: &mut gpui::Context<Self>) {
        let Some(session) = self.gx_store.session_key_for_row(row_id) else {
            return;
        };
        // A running Claude cloud session opens its claude.ai page (a new browser tab here).
        if let Some(url) = ghostex_gx_core::session_claude_cloud_page(&self.gx_store.core, &session)
        {
            self.close_device_checks(cx);
            self.open_claude_cloud_page(&session, url, cx);
            return;
        }
        self.web_open_session(session, cx);
    }

    /// Opens `session` in the work area on the surface asked for: its terminal, or its chat.
    pub(crate) fn web_open_session_in_work_area(
        &mut self,
        session: ghostex_gx_core::SessionKey,
        terminal: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.web_open_session(session, cx);
        if terminal != self.show_terminal {
            self.web_show_terminal(terminal, cx);
        }
    }

    fn web_open_session(
        &mut self,
        session: ghostex_gx_core::SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        // Opening a chat leaves the Inbox, as it turns the desktop's takeover off.
        self.inbox_open = false;
        self.inbox_takeover = None;
        // A side chat and any floating chat overlay belong to the session they were opened from,
        // so switching to another session closes them (matching desktop's pane hide/restore).
        let previous = self.open_session.clone();
        if previous.as_ref() != Some(&session) {
            self.side_chat_open = None;
            if let Some(prev) = &previous
                && let Some((_, view)) = self.native_chats.get(prev).cloned()
            {
                view.update(cx, |view, cx| view.dismiss_windows_for_hidden_pane(cx));
            }
        }
        self.open_session = Some(session.clone());
        self.web_report_shown_sessions(cx);
        let chat_view_unavailable =
            ghostex_gx_core::session_chat_view_unavailable(&self.gx_store.core, &session);
        if !chat_view_unavailable {
            let view = self.ensure_native_chat(&session, cx);
            if !self.show_terminal {
                view.update(cx, |view, cx| view.restore_windows_for_shown_pane(cx));
            }
        }
        if self.web_shows_terminal(&session) {
            self.ensure_terminal(&session, cx);
        }
        // The desktop reveals what it focuses (`gx_store_apply_sidebar_reveal`), which the web build
        // does not compile; the Unified half opens what folds the row away, so a thread opened
        // from a Workers list or a link unfolds its coordinator (CDXC:Sidebar 2026-11-09 in gx-core
        // unified_sidebar/tree.rs).
        self.gx_store_unified_reveal_session(&session, cx);
        self.gx_store_handle(
            Event::Intent(Intent::FocusSession {
                session,
                visible: None,
            }),
            cx,
        );
        self.gx_store_prune_untouched_drafts(cx);
        self.web_sync_git_active_project(cx);
        cx.notify();
    }

    fn web_answer_session_menu(&mut self, command: &Value, cx: &mut gpui::Context<Self>) -> bool {
        if command["type"] != "sessionMenu" {
            return false;
        }
        let Some(session_id) = command["sessionId"].as_str() else {
            return true;
        };
        let owner_id = command["ownerId"].as_str().unwrap_or_default();
        let action = command["action"].as_str().and_then(HoverAction::from_id);
        let store = &self.gx_store;
        // A Unified card's session may be outside this list; the Unified lists hold every one.
        let unified = store.unified_sidebar.row_menu(
            &store.core,
            &store.menu_host,
            session_id,
            action,
            now_ms(),
        );
        let items = unified
            .or_else(|| {
                let menus = SidebarMenus::new(
                    &store.core,
                    store.sidebar_list.view(),
                    &store.sidebar_list.last_inputs,
                    &store.menu_host,
                    now_ms(),
                );
                match action {
                    Some(action) => menus.row_hover_submenu(session_id, action),
                    None => menus.row_menu(session_id),
                }
                .map(|items| items.iter().map(MenuItem::to_json).collect::<Vec<Value>>())
            })
            .unwrap_or_default();
        let items = if action.is_none() {
            let items = self.with_native_sidebar_chief_rows(session_id, items, cx);
            self.gx_store_with_place_rows(session_id, items)
        } else {
            items
        };
        let panel_index = self
            .native_sidebar
            .menu
            .as_ref()
            .and_then(|menu| menu.account_panel.as_ref())
            .filter(|(owner, _)| owner == owner_id)
            .map(|(_, index)| *index);
        let Some(index) = panel_index else {
            return true;
        };
        if items.is_empty() {
            self.dismiss_native_sidebar_menu(cx);
        } else if let Some(panel) = self
            .native_sidebar
            .menu
            .as_mut()
            .and_then(|menu| menu.panels.get_mut(index))
        {
            panel.replace_items(items);
        }
        cx.notify();
        true
    }
}
