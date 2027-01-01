//! The web build's `GhostexGpuiApp`: the fields and methods the shared drawing code reads, with the browser's answer behind each. Same type name as the desktop's so the shared files compile unchanged.
use gpui::{AnyElement, Context, IntoElement, WindowHandle, div};
use serde_json::Value;

use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::native_sidebar::state::NativeSidebarState;
use crate::app::titlebar::account_usage::{GpuiAccountUsageMeter, GpuiAccountUsageMeterHost};
use crate::*;

/// Stand-in for the desktop's native modal host window; the browser build opens no child windows.
pub(crate) struct GpuiAppModalHostWindow;

impl gpui::Render for GpuiAppModalHostWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl GpuiAppModalHostWindow {
    pub(crate) fn refresh_project_view_scope_options(
        &mut self,
        _changed: &[(&str, Value)],
        _cx: &mut Context<Self>,
    ) {
    }
}

pub(crate) struct GhostexGpuiApp {
    pub(crate) native_sidebar: NativeSidebarState,
    pub(crate) swipe_keys: crate::app::swipe_keys::SwipeKeys,
    pub(crate) gx_store: crate::app::gx_store::GxStoreHost,
    pub(crate) sidebar_width: f32,
    /// The page's draggable dividers (`web_host/resize.rs`).
    pub(crate) web_resize: crate::app::web_host::resize::WebResize,
    /// The header's arrows (`web_host/page_history.rs`).
    pub(crate) page_history: crate::app::web_host::page_history::WebPageHistory,
    pub(crate) navigation_history_state: crate::app::web_host::GpuiNavigationHistoryState,
    /// The header's ⋯ menu (`web_host/header_menu.rs`).
    pub(crate) header_menu: crate::app::web_host::header_menu::WebHeaderMenu,
    /// The user's own choice; what the page draws is `sidebar_layout_collapsed`.
    pub(crate) sidebar_collapsed: bool,
    /// The docked sidebar is left out because the window is too narrow (`sync_web_narrow_window`
    /// in app/floating_reveal/). Worked out each frame; `sidebar_collapsed` is untouched.
    pub(crate) sidebar_hidden_for_narrow_window: bool,
    /// The header's Session details button: each chat's choice for this page (the page has no
    /// settings file, so it starts closed), where it was painted (the floating card opens under
    /// it), and when a click on the chat last closed that card.
    pub(crate) session_details_choices:
        crate::app::native_chat::session_details::SessionDetailsChoices,
    pub(crate) session_details_button_bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Where the header's ⋯, which has Work in it, was painted, which the Work panel's floating card opens under.
    pub(crate) work_button_bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
    /// Where the rail's buttons were painted (app/sidebar_rail/).
    pub(crate) sidebar_rail: crate::app::sidebar_rail::SidebarRailState,
    /// The hidden sidebar floating over the work area (app/floating_reveal/).
    pub(crate) web_reveal: crate::app::floating_reveal::WebFloatingReveal,
    pub(crate) session_details_dismissed_at: Option<crate::app::window::menu_press::MenuClosed>,
    pub(crate) sidebar_usage_visible: bool,
    pub(crate) gpui_reduce_motion_enabled: bool,
    pub(crate) app_modal_window: Option<WindowHandle<GpuiAppModalHostWindow>>,
    /// Whether a focused session row is drawn unfocused because a browser tab owns focus; always false until the web build has browser tabs.
    pub(crate) snapshot_browser_focus: bool,
    /// The session the work area shows.
    pub(crate) open_session: Option<ghostex_gx_core::SessionKey>,
    /// The keep-awake lease on the open session (`gx_store/terminal_lifecycle/shown_sessions.rs`).
    pub(crate) shown_sessions:
        crate::app::gx_store::terminal_lifecycle::shown_sessions::WebShownSessions,
    /// The chat grid lease on the chat the page shows (`gx_store/terminal_lifecycle/chat_grid_claims.rs`).
    pub(crate) chat_grid_claims:
        crate::app::gx_store::terminal_lifecycle::chat_grid_claims::WebChatGridClaims,
    /// Every chat opened in this page, with the shell id its view was given.
    pub(crate) terminals:
        HashMap<ghostex_gx_core::SessionKey, Entity<crate::terminal_element::TerminalView>>,
    /// Whether the work area shows the open session's terminal instead of its chat.
    pub(crate) show_terminal: bool,
    pub(crate) linked_session_opened: bool,
    /// The presentation each chat last published, handed back as `initialPresentation` when its view is made again.
    pub(crate) chat_presentations: HashMap<ghostex_gx_core::SessionKey, Value>,
    pub(crate) next_chat_id: u64,
    pub(crate) paused_chats: std::collections::HashSet<ghostex_gx_core::SessionKey>,
    pub(crate) native_chats: HashMap<
        ghostex_gx_core::SessionKey,
        (
            TerminalSessionId,
            Entity<crate::app::native_chat::state::NativeChatView>,
        ),
    >,
    pub(crate) notification_feed_state: crate::notification_feed::GpuiNotificationFeedState,
    /// Toasts and the page's other stand-ins for the desktop's app-level services (`web_host/`).
    pub(crate) web_host: crate::app::web_host::WebHostState,
    /// Toasts with a button, waiting in the centred notice modal (the desktop's notice_modal_host.rs).
    pub(crate) app_notices: crate::app::notice_modal_host::AppNotices,
    /// The native dialog open over the page, under the desktop's field name so its modal files compile unchanged.
    pub(crate) native_app_modal: Option<crate::app::native_app_modal_lifecycle::NativeAppModal>,
    /// The Settings window (an overlay canvas, `web_host/settings.rs`), in its own slot as on the desktop.
    pub(crate) settings_window: Option<crate::app::native_app_modal_lifecycle::NativeAppModal>,
    /// The Git menu the header's Git button opens, as the desktop's titlebar holds it (`gx_store/git/hud.rs` writes it).
    pub(crate) titlebar_git_menu_state: Option<crate::app::model::GpuiTitlebarGitMenuState>,
    /// The Changes view (the desktop's `app/native_changes/`), a view of the side panel
    /// (`web_host/changes.rs`).
    pub(crate) native_changes: Option<Entity<crate::app::native_changes::ChangesView>>,
    pub(crate) native_changes_preset: Option<crate::app::native_changes::ChangesPreset>,
    /// The Beads view (the desktop's `app/native_beads/`), a view of the side panel
    /// (`web_host/beads.rs`).
    pub(crate) native_beads: Option<Entity<crate::app::native_beads::BeadsView>>,
    /// Each project's side panel: its open views and the one on screen (`web_host/side_panel.rs`).
    pub(crate) side_panels: crate::app::web_host::side_panel::WebSidePanels,
    /// Whether the side panel's picker has the keyboard, under the desktop's name so its picker file compiles unchanged.
    pub(crate) shell_focus: crate::app::model::ShellFocusTarget,
    pub(crate) view_picker_focus_pending: bool,
    pub(crate) view_picker_cards: std::rc::Rc<crate::app::render::view_picker::ViewPickerCards>,
    /// Extensions are installed on the computer's disk, so the page offers none of their views.
    pub(crate) extensions_snapshot: crate::app::model::WebExtensionsSnapshot,
    /// The Inbox (the desktop's `app/native_inbox/`), drawn in the work area while `inbox_open`
    /// (`web_host/inbox.rs`).
    pub(crate) inbox_takeover: Option<Entity<crate::app::native_inbox::InboxPage>>,
    pub(crate) inbox_open: bool,
    /// The Storage page (the desktop's `app/native_storage/`), drawn in the work area while
    /// `storage_open` (`web_host/storage.rs`).
    pub(crate) storage_takeover: Option<Entity<crate::app::native_storage::StoragePage>>,
    pub(crate) storage_open: bool,
    /// The Library (the desktop's `app/native_library/`), drawn in the work area while
    /// `library_open` says so, and whether with Media Gen on (`web_host/library.rs`).
    pub(crate) library_takeover: Option<Entity<crate::app::native_library::LibraryPage>>,
    pub(crate) library_open: Option<bool>,
    /// The Achievements page (the desktop's `app/native_achievements/`), drawn in the work area
    /// while `achievements_open` (`web_host/achievements.rs`).
    pub(crate) achievements_takeover:
        Option<Entity<crate::app::native_achievements::AchievementsPage>>,
    pub(crate) achievements_open: bool,
    /// The same for Live pages (`web_host/live_pages.rs`).
    pub(crate) live_pages_takeover: Option<Entity<crate::app::native_live_pages::LivePagesPage>>,
    pub(crate) live_pages_open: bool,
    /// The Beads view's Board (the desktop's `app/native_kanban/`; `web_host/kanban.rs`).
    pub(crate) native_kanban: crate::app::native_kanban::state::NativeKanbanState,
    /// Whether the Beads panel shows the Board now, so its poll runs only while it is seen.
    pub(crate) native_kanban_shown: bool,
    /// The side chat in the side panel's tab strip (`web_host/side_chat.rs`), opened by
    /// `openSideChat`, and whether its tab is the one showing.
    pub(crate) side_chat_open: Option<ghostex_gx_core::SessionKey>,
    /// How wide the side panel's tabs are.
    pub(crate) view_tabs: crate::app::helpers::even_tabs::TabStrip,
    pub(crate) side_chat_front: bool,
    /// Export's Reveal path; an export never lands on a page's disk, so it stays empty.
    pub(crate) pending_export_transcript_reveal_path: Option<String>,
    /// The agents a worktree or New Thread dialog offers (the HUD's `agents`).
    pub(crate) new_thread_picker_agents: Option<Vec<Value>>,
    /// The terminal bar's Switch Account page (`gx_store/sidebar_accounts.rs` reads it); the page has no terminal bar, so it stays empty.
    pub(crate) agents_terminal_action_bar_account_page: Option<(String, Vec<Value>)>,
    /// Remote machine tunnels; always empty in a page (`remote_conn/`).
    pub(crate) remote_gxserver_connections:
        HashMap<String, crate::app::remote_conn::GpuiRemoteGxserverConnection>,
    /// The saved settings the HUD is composed from (see `cef.rs`).
    pub(crate) sidebar_runtime_settings_snapshot: crate::cef::SidebarRuntimeSettingsSnapshot,
    /// The active project as the desktop's project snapshot carries it (a browser open reads it); set from the store's focus.
    pub(crate) latest_sidebar_project_snapshot: Option<crate::app::model::GpuiProjectSnapshot>,
    /// The desktop queues project switches behind a pane attach; the page switches at once, so this stays empty.
    pub(crate) project_switch_pending_requests: Vec<()>,
    /// Quick Access (`app/quick_access/`, the desktop's host and window).
    pub(crate) quick_access: crate::app::quick_access::host::QuickAccessHost,
    /// Action run states for Quick Access's Commands rows; the page runs no Actions, so it stays empty.
    pub(crate) sidebar_command_run_feedback_states:
        HashMap<String, crate::app::model::GpuiSidebarCommandRunFeedbackState>,
    /// The desktop gives a command pane its keyboard focus back when a dialog closes; the page has no command pane.
    pub(crate) app_modal_command_return_focus_target: Option<()>,
    /// Where the keyboard is parked while nothing is focused, so Tab and the root's other keys
    /// still reach it (`render` in shell.rs, as the desktop's handle of the same name).
    ///
    /// CDXC:FocusRouting 2026-11-12 WHY:
    /// GPUI sends a key along the focused element's path, and with nothing focused that path holds only the window's outermost element, above the `Root` that binds Tab. The desktop parks the keyboard on a handle of its own (`root_action_focus_handle`); the page had none, so Tab from "nothing focused" (a fresh page, a click on empty space) did nothing (GitHub #557).
    pub(crate) root_action_focus_handle: gpui::FocusHandle,
    /// Where the page was in each workspace it left (`gx_store/workspace_return.rs`), for the
    /// page's life: the desktop keeps the same with its window's slot.
    pub(crate) workspace_places: HashMap<String, crate::app::gx_store::WorkspacePlace>,
}

impl GhostexGpuiApp {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            root_action_focus_handle: cx.focus_handle().tab_stop(false),
            workspace_places: HashMap::new(),
            native_sidebar: NativeSidebarState::default(),
            swipe_keys: Default::default(),
            gx_store: Default::default(),
            sidebar_width: crate::app::web_host::resize::saved_sidebar_width(),
            web_resize: crate::app::web_host::resize::WebResize::saved(),
            page_history: Default::default(),
            navigation_history_state: Default::default(),
            header_menu: Default::default(),
            sidebar_collapsed: false,
            sidebar_hidden_for_narrow_window: false,
            session_details_choices: Default::default(),
            session_details_button_bounds: Rc::default(),
            work_button_bounds: Rc::default(),
            sidebar_rail: Default::default(),
            web_reveal: Default::default(),
            session_details_dismissed_at: None,
            // Pinned by default, as on the desktop (CDXC:Sidebar 2026-11-03 in shell_layout.rs).
            sidebar_usage_visible: true,
            gpui_reduce_motion_enabled: false,
            app_modal_window: None,
            snapshot_browser_focus: false,
            open_session: None,
            shown_sessions: Default::default(),
            chat_grid_claims: Default::default(),
            next_chat_id: 0,
            paused_chats: Default::default(),
            native_chats: HashMap::new(),
            native_changes: None,
            native_changes_preset: None,
            native_beads: None,
            side_panels: Default::default(),
            shell_focus: Default::default(),
            view_picker_focus_pending: false,
            view_picker_cards: Default::default(),
            extensions_snapshot: Default::default(),
            inbox_takeover: None,
            inbox_open: false,
            storage_takeover: None,
            storage_open: false,
            library_takeover: None,
            library_open: None,
            achievements_takeover: None,
            achievements_open: false,
            live_pages_takeover: None,
            live_pages_open: false,
            native_kanban: Default::default(),
            native_kanban_shown: false,
            side_chat_open: None,
            view_tabs: Default::default(),
            side_chat_front: false,
            chat_presentations: HashMap::new(),
            terminals: HashMap::new(),
            show_terminal: false,
            linked_session_opened: false,
            notification_feed_state: Default::default(),
            web_host: Default::default(),
            app_notices: Default::default(),
            native_app_modal: None,
            settings_window: None,
            titlebar_git_menu_state: None,
            pending_export_transcript_reveal_path: None,
            new_thread_picker_agents: None,
            agents_terminal_action_bar_account_page: None,
            remote_gxserver_connections: HashMap::new(),
            // The page's settings (the computer's, with `?settings=` from lib.rs on top) feed the HUD too;
            // without this a setting the sidebar reads off the HUD (its zoom) never reached the page.
            sidebar_runtime_settings_snapshot: crate::cef::SidebarRuntimeSettingsSnapshot {
                saved_settings_json: serde_json::to_string(
                    crate::shared_settings::shared_sidebar_settings_snapshot().object(),
                )
                .unwrap_or_default(),
                ..Default::default()
            },
            latest_sidebar_project_snapshot: None,
            project_switch_pending_requests: Vec::new(),
            quick_access: Default::default(),
            sidebar_command_run_feedback_states: HashMap::new(),
            app_modal_command_return_focus_target: None,
        }
    }

    pub(crate) fn account_usage_meters(&self) -> Vec<GpuiAccountUsageMeter> {
        Vec::new()
    }

    /// The page has no usage tiles, so the rail's switch opens Settings › Accounts.
    pub(crate) fn has_account_usage(&self) -> bool {
        false
    }

    pub(crate) fn render_account_usage_meter(
        &self,
        _meter: &GpuiAccountUsageMeter,
        _host: &GpuiAccountUsageMeterHost,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().into_any_element()
    }

    pub(crate) fn titlebar_notification_bell_visible(&self) -> bool {
        false
    }

    /// The page's menu has no rows for the app's panels (`MenuHost::menu_panels` is false), so
    /// there is none to offer.
    pub(crate) fn sidebar_menu_panel_offered(&self, _panel_id: &str) -> bool {
        false
    }

    pub(crate) fn render_sidebar_notification_bell(
        &self,
        _appearance: &SidebarAppearance,
        _in_sidebar: bool,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        div().into_any_element()
    }

    /// Whether the docked sidebar is out of the layout: hidden by the user, or left out of a
    /// narrow window, as on the desktop (app/sidebar_dispatch/sidebar_divider.rs).
    pub(crate) fn sidebar_layout_collapsed(&self) -> bool {
        self.sidebar_collapsed || self.sidebar_hidden_for_narrow_window
    }

    /// Toggle sidebar at the rail's top (app/sidebar_rail/render.rs): the page has no Claude to
    /// leave, so it only shows or hides the sidebar. In a narrow window it opens the sidebar over
    /// the chat, or puts it away, and leaves the user's choice alone.
    pub(crate) fn toggle_sidebar_from_user(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_hidden_for_narrow_window {
            self.web_toggle_narrow_sidebar(cx);
            return;
        }
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    pub(crate) fn render_sidebar_collapse_button(
        &self,
        _in_sidebar: Option<&SidebarAppearance>,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
    }

    /// The bell is never shown here (`titlebar_notification_bell_visible`), so neither is its
    /// dropdown, from the sidebar menu's Notifications row (native_sidebar/actions.rs) or anywhere.
    pub(crate) fn toggle_gpui_titlebar_notifications_popup_at(
        &mut self,
        _anchor: Option<gpui::Bounds<gpui::Pixels>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Runs a hotkey that acts on a chat on the one the page shows (the desktop's
    /// `focused_chat_hotkeys.rs`). False while it shows a terminal, whose keys these then stay.
    pub(crate) fn run_focused_chat_hotkey(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.web_focused_chat() else {
            return false;
        };
        if let Some(step) = crate::app::hotkeys::gpui_question_step_for_action(action_id) {
            return view.update(cx, |view, cx| {
                view.question_step_from_hotkey(step, window, cx)
            });
        }
        let invoke = |action: &str, cx: &mut Context<Self>| {
            view.update(cx, |view, cx| {
                view.invoke(serde_json::json!({ "type": action }), cx)
            });
            true
        };
        match action_id {
            "focusChatComposer" => {
                view.update(cx, |view, cx| view.focus_composer_from_hotkey(window, cx));
                true
            }
            "focusSessionInbox" => {
                view.update(cx, |view, cx| view.focus_inbox_from_hotkey(window, cx))
            }
            "openCatchUp" => view.update(cx, |view, cx| view.open_catch_up_from_hotkey(window, cx)),
            "previousChatPrompt" => {
                view.update(cx, |view, cx| view.step_prompt_from_hotkey(true, cx))
            }
            "nextChatPrompt" => view.update(cx, |view, cx| view.step_prompt_from_hotkey(false, cx)),
            "copyLastChatCodeBlock" => {
                view.update(cx, |view, cx| view.copy_last_reply_from_hotkey(true, cx))
            }
            "copyLastChatReply" => {
                view.update(cx, |view, cx| view.copy_last_reply_from_hotkey(false, cx))
            }
            "toggleChatSummaryMode" => invoke("toggleSummary", cx),
            "toggleChatFilesLinks" => invoke("filesLinks", cx),
            "readAloudLastReply" => invoke("readAloudLastReply", cx),
            "toggleChatComposerMaximized" => {
                view.update(cx, |view, cx| view.toggle_maximized(window, cx));
                true
            }
            "stashPrompt" => view.update(cx, |view, cx| view.stash_prompt_from_hotkey(cx)),
            "stashedPrompts" => {
                let Some(open) = self.web_visible_session().cloned() else {
                    return false;
                };
                self.open_app_modal_from_bridge(
                    serde_json::json!({
                        "type": "open",
                        "modal": "stashedPrompts",
                        "projectId": open.project_id,
                        "sessionId": open.to_sidebar_session_id(),
                    }),
                    cx,
                );
                true
            }
            "attachFileOrFolder" => view.update(cx, |view, cx| view.attach_from_hotkey(window, cx)),
            "toggleAgentActions" => {
                view.update(cx, |view, cx| {
                    view.toggle_more_actions_from_hotkey(window, cx)
                });
                true
            }
            _ => false,
        }
    }

    /// The desktop's `focused_chat_waiting_count` (focused_chat_hotkeys.rs, not linked here): how
    /// many items the open chat's Session Inbox lists, for Quick Access's Questions and pages
    /// group; zero while the work area shows the terminal.
    pub(crate) fn focused_chat_waiting_count(&self, cx: &gpui::App) -> u32 {
        if self.show_terminal {
            return 0;
        }
        let Some(open) = self.web_visible_session() else {
            return 0;
        };
        self.native_chats
            .get(open)
            .map_or(0, |(_, view)| view.read(cx).waiting_inbox_count())
    }

    /// Opens the model picker of the chat on screen (the desktop's `session_chat_model_picker.rs`).
    pub(crate) fn request_focused_session_model_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chat) = self.web_focused_chat() else {
            return false;
        };
        let handle = gpui::Window::window_handle(window);
        // Deferred: the window is the one handling this key.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                chat.update(cx, |chat, cx| chat.toggle_model_menu(None, window, cx));
            });
        });
        true
    }

    pub(crate) fn react_to_native_sidebar_session_click(
        &mut self,
        _sidebar_session_id: &str,
        _cx: &mut Context<Self>,
    ) -> NativeSidebarClickReaction {
        NativeSidebarClickReaction::NotApplied
    }

    pub(crate) fn gx_store_sidebar_row_focus(
        &self,
        _row_id: &str,
        _is_browser: bool,
        snapshot_focused: bool,
        snapshot_visible: bool,
    ) -> (bool, bool) {
        (snapshot_focused, snapshot_visible)
    }

    pub(crate) fn gx_store_selection_is_settling(&self) -> bool {
        false
    }

    pub(crate) fn gx_store_note_sidebar_snapshot_browser_focus(&mut self, browser_focus: bool) {
        self.snapshot_browser_focus = browser_focus;
    }

    /// The shell id of the chat the work area shows, which is the only pane this build has.
    pub(crate) fn focused_agents_or_companion_shell_session_id(&self) -> Option<TerminalSessionId> {
        let open = self.web_visible_session()?;
        self.native_chats.get(open).map(|(id, _)| *id)
    }

    /// Sleep Space needs the daemon's per-space work list, which the web store does not read yet.
    pub(crate) fn gx_store_space_sleep_plans(
        &self,
        _space_id: &str,
    ) -> Option<ghostex_gx_core::SpaceSleepPlans> {
        None
    }

    pub(crate) fn gx_store_space_sleep_has_work(
        &self,
        _plans: Option<&ghostex_gx_core::SpaceSleepPlans>,
        _scope: ghostex_gx_core::SpaceSleepScope,
    ) -> bool {
        false
    }

    // Native focus and window plumbing the browser has no counterpart for.
    pub(crate) fn reveal_floating_sessions(&mut self, _cx: &mut Context<Self>) {}
    pub(crate) fn reveal_opened_session(&mut self, _row_id: &str, _cx: &mut Context<Self>) {}

    /// Popout opens a session in a window of its own on the desktop (app/session_popup/); a page
    /// has no windows.
    pub(crate) fn open_session_popup_for_row(&mut self, _row_id: &str, _cx: &mut Context<Self>) {}

    /// Option-click opens a session in a pane beside the one in front on the desktop
    /// (app/row_open.rs); a page has one pane, so the click only shows the session.
    pub(crate) fn note_row_click(&mut self, _row_id: &str, _beside: bool) {}

    /// The desktop keeps a click on a terminal until its computer is connected (app/row_wait.rs);
    /// this build connects to no other computer.
    pub(crate) fn row_waiting_for_its_computer(&self) -> Option<&str> {
        None
    }
    pub(crate) fn row_opens_while_away(&self, _row_id: &str) -> bool {
        false
    }
    pub(crate) fn row_waits_since(&self, _then: web_time::Instant) -> bool {
        false
    }

    /// The desktop connects to a computer a coordinator's nested thread runs on before opening it
    /// (session_chat_fork_branches.rs); this build streams no other computer, so it never nests one.
    pub(crate) fn open_borrowed_thread_row_when_connected(
        &mut self,
        _sidebar_session_id: &str,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }
    pub(crate) fn reclaim_gpui_root_for_chrome_input_focus(&mut self) {}
    /// The page is one canvas: there is no native child view to take the keyboard back from.
    pub(crate) fn reclaim_gpui_root_for_native_chat_composer(&mut self, _window: &gpui::Window) {}
    pub(crate) fn drop_pending_browser_keyboard_handoff(&mut self) {}
    pub(crate) fn persist_shell_layout_state(&self) {}
    /// Session rows cannot be dragged onto panes here, so there is no pane drag to finish.
    pub(crate) fn finish_workspace_tab_drag(&mut self, _cx: &mut Context<Self>) {}
    /// The page has no Work view (the desktop's `work_view/host.rs`), so a sidebar snapshot never
    /// has one to leave.
    pub(crate) fn work_view_available(&self) -> bool {
        false
    }
    pub(crate) fn leave_work_view_if_unavailable(
        &mut self,
        _was_available: bool,
        _cx: &mut Context<Self>,
    ) {
    }
    /// The page has no view panel (the desktop's `workspace_reconcile/project_switch.rs`), so a
    /// project switch never leaves a saved view waiting to be restored.
    pub(crate) fn finish_project_view_restore(&mut self, _cx: &mut Context<Self>) {}

    // Workspaces (`gx_store/workspaces.rs`): a page is one window with nothing to save it in, so
    // its workspace lasts for the page; it has no other windows and no Settings window.
    pub(crate) fn persist_window_workspace_id(&self) {}
    /// The desktop's switch (`workspace_windows/window_workspace.rs`) for a page: remembers where
    /// the page was in the workspace it leaves, then puts back the Space, session or project it had
    /// in the one it enters (CDXC:Workspaces 2026-11-20 in gx_store/workspace_return.rs).
    pub(crate) fn switch_window_workspace(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        if let Some(outgoing) = self.gx_store_resolved_window_workspace_id() {
            let place = self.gx_store_window_workspace_place();
            self.workspace_places.insert(outgoing, place);
        }
        self.gx_store_set_window_workspace(Some(workspace_id), cx);
        let Some(incoming) = self.gx_store_resolved_window_workspace_id() else {
            return;
        };
        let place = self
            .workspace_places
            .get(&incoming)
            .cloned()
            .unwrap_or_default();
        self.gx_store_return_to_workspace_space(place.space_id.as_deref(), cx);
        let recent: Vec<String> = place.sidebar_session_id.into_iter().collect();
        // The page opens a session the way Quick Access's focusSession does (web_host/app_modal_commands.rs);
        // it has no project view to land on without one, so a project or an empty workspace
        // leaves the work area as it is.
        if let Some(ghostex_gx_core::SpaceSwitchFocus::Session { sidebar_session_id }) =
            self.gx_store_workspace_return_focus(&recent, place.group_id.as_deref())
            && let Some(session) = self.gx_store.session_key_for_row(&sidebar_session_id)
        {
            // On the surface the page shows now, as a click on its row opens it.
            let terminal = self.show_terminal;
            self.web_open_session_in_work_area(session, terminal, cx);
        }
        cx.notify();
    }
    pub(crate) fn focus_window_showing_workspace(
        &self,
        _workspace_id: &str,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }
    /// A page cannot open another window, so every workspace counts as shown and the workspace
    /// menu offers no new-window buttons.
    pub(crate) fn workspaces_shown_in_other_windows(&self, _cx: &Context<Self>) -> Vec<String> {
        self.gx_store_workspaces_state()
            .map(|state| state.workspaces.keys().cloned().collect())
            .unwrap_or_default()
    }
    pub(crate) fn other_window_showing_workspace(
        &self,
        _workspace_id: &str,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::WeakEntity<Self>> {
        None
    }
    pub(crate) fn open_workspace_in_new_window(
        &mut self,
        _workspace_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_gpui_workspace_action_toast(
            "info",
            "Not in the browser",
            "Open a workspace in a new window from the Ghostex app.",
            cx,
        );
    }
    pub(crate) fn open_workspace_settings_page(&mut self, cx: &mut Context<Self>) {
        self.dispatch_gpui_workspace_action_toast(
            "info",
            "Not in the browser",
            "Workspace settings are in the Ghostex app's Settings.",
            cx,
        );
    }
}
