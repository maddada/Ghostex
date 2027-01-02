// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: GhostexGpuiApp::new startup wiring

use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.
use std::cell::Cell;

use anyhow::Result;
use gpui::App;
use gpui::AppContext as _;
use gpui::Entity;
use gpui::ScrollHandle;
use gpui::Window;

use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::*;
impl GhostexGpuiApp {
    /// The app for one workspace window: a window reopened from its saved slot, the first of which
    /// runs the app-wide work, or a New Window on a fresh slot, which starts on the project it was
    /// opened from with no tabs open (app/workspace_windows/). `side_panel`: it holds one project's
    /// side panel (app/side_panel_window/), which is never Flow.
    pub(crate) fn new_workspace_window(
        window: &mut Window,
        start: &crate::app::workspace_windows::WorkspaceWindowStart,
        side_panel: bool,
        cx: &mut App,
    ) -> Result<Entity<Self>> {
        use crate::app::workspace_windows::{WorkspaceWindowStart, workspace_window_state_path};
        crate::app::os_integration::app_update_remote_control::note_app_started();
        let lead = start.lead();
        let workspace_window_slot = start.slot();
        let system_color_scheme_is_light = refresh_gpui_system_appearance(cx);
        refresh_gpui_visual_settings(&shared_settings::shared_sidebar_settings_snapshot());
        apply_gpui_component_theme(cx);
        crate::app::scrollbar_system::refresh_system_scrollbars(cx);
        #[cfg(not(target_os = "linux"))]
        crate::app::scrollbar_system::watch_system_scrollbars(cx);
        let parent = cef_parent_native_view(window)?;
        let main_window_handle =
            cfg!(target_os = "linux").then(|| gpui::Window::window_handle(window));
        let project_name = titlebar_project_label_from_latest_sidebar_snapshot(None);
        let shared_settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
        let sidebar_runtime_settings_snapshot =
            sidebar_runtime_settings_snapshot_from_shared_settings(&shared_settings_snapshot);
        /*
        Restore eagerness (Decision #3, 2026-07-02): the persisted presentation
        focus state seeds the first sidebar bootstrap so the store can
        re-materialize the previously focused running session after its first
        presentation hydrate.
        */
        let sidebar_gxserver_presentation_focus_state = match start {
            WorkspaceWindowStart::Restore { slot, .. } => {
                load_gpui_gxserver_presentation_focus_state(&workspace_window_state_path(
                    gpui_gxserver_presentation_focus_state_path(),
                    *slot,
                ))
            }
            WorkspaceWindowStart::New {
                active_project_id, ..
            } => GpuiGxserverPresentationFocusState {
                active_project_id: active_project_id.clone(),
                ..Default::default()
            },
        };
        let sidebar_gxserver_bootstrap =
            gpui_sidebar_gxserver_bootstrap(None, &sidebar_gxserver_presentation_focus_state, None);
        let command_pane_side =
            gpui_command_pane_side_from_shared_settings(&shared_settings_snapshot);
        let sidebar_width = read_sidebar_width_setting()
            .unwrap_or(DEFAULT_SIDEBAR_WIDTH)
            .clamp(sidebar_min_width(), SIDEBAR_MAX_WIDTH);
        let command_pane_initial_content_height = command_pane_content_height(window);
        let mut shell_layout_state = match start {
            WorkspaceWindowStart::Restore { slot, .. } => GpuiShellLayoutState::load_or_default(
                &workspace_window_state_path(gpui_workspace_shell_state_path(), *slot),
                command_pane_initial_content_height,
                ProjectScopedWorkareaAvailability::from_env_bridge(),
                &shared_settings_snapshot,
            ),
            WorkspaceWindowStart::New { .. } => {
                GpuiShellLayoutState::shell_default_from_shared_settings(
                    command_pane_initial_content_height,
                    &shared_settings_snapshot,
                )
            }
        };
        let sidebar_visibility_memory =
            GpuiSidebarVisibilityMemory::from_shared_settings(&shared_settings_snapshot);
        let gx_air = crate::app::gx_air::GxAir::restored(&mut shell_layout_state);
        let islands = crate::app::islands::Islands::restored(
            shell_layout_state.islands.as_ref(),
            !side_panel
                && ghostex_settings_catalog::flow::opens_windows(shared_settings_snapshot.object()),
        );
        let restored_panes = shell_layout_state
            .view_pane_layouts
            .get(islands.view_pane_layout_kind(shell_layout_state.active_mode));
        shell_layout_state
            .project_editor_shell
            .sleep_all_modes_for_launch(shell_layout_state.active_mode);
        let reload_browser_tabs_on_startup =
            shared_settings_snapshot.reload_browser_tabs_on_startup();
        if reload_browser_tabs_on_startup && shell_layout_state.active_mode == TitlebarMode::Browser
        {
            shell_layout_state
                .project_editor_shell
                .mark_mode_awake(TitlebarMode::Browser, Some(&[]));
        }
        // Claude (or Grok) comes back on with its page asleep until clicked, like every web view.
        if let Some(place) = shell_layout_state
            .claude_takeover
            .as_ref()
            .and_then(|takeover| takeover.view().web())
        {
            shell_layout_state
                .project_editor_shell
                .mark_mode_sleeping(place.mode());
        }
        let restored_sidebar_collapsed = match sidebar_visibility_memory {
            GpuiSidebarVisibilityMemory::Shared => {
                shell_layout_state
                    .view_pane_layouts
                    .shared_sidebar_collapsed
            }
            GpuiSidebarVisibilityMemory::PerView => restored_panes.sidebar_collapsed,
        };
        let restored_command_gxserver_session_mappings =
            command_gxserver_session_mappings_from_command_model(&shell_layout_state.command_pane);
        let restored_command_remote_action_sessions =
            command_remote_action_sessions_from_command_model(&shell_layout_state.command_pane);
        let command_startup_activity_restore_intents = shell_layout_state
            .command_startup_activity_restore_intents
            .clone();
        let command_delayed_send_restore_timers = shell_layout_state
            .command_delayed_send_restore_timers
            .clone();
        let agents_delayed_send_restore_intents = shell_layout_state
            .agents_delayed_send_restore_intents
            .clone();
        let pending_command_gxserver_cleanup =
            shell_layout_state.pending_command_gxserver_cleanup.clone();
        let browser_url = shell_layout_state.browser_tabs.active_address_value();
        // Gx Air opens no view of Gx Max's (app/gx_air/).
        let pending_project_view_restore = shell_layout_state
            .unsettled_project_view_restore()
            .filter(|_| !gx_air.on());
        let project_editor_auto_sleep_policy = ProjectEditorAutoSleepPolicySnapshot::read_current();
        let gpui_reduce_motion_enabled = gpui_macos_reduce_motion_enabled();
        // GPUI's own flag is what `cx.reduce_motion()` answers (the panel slides, the composer), and
        // nothing else feeds it the system setting.
        cx.set_reduce_motion(gpui_reduce_motion_enabled);
        let app_modal_window_id = Rc::new(Cell::new(None));
        let app_modal_window_id_for_app = app_modal_window_id.clone();
        let startup_restore_wake_pending = shell_layout_state
            .agents_workspace_project_id
            .iter()
            .cloned()
            .chain(
                shell_layout_state
                    .parked_agents_workspaces_by_project
                    .keys()
                    .cloned(),
            )
            .collect();
        #[cfg(target_os = "windows")]
        let windows_first_run_setup_state =
            // Only the lead runs the setup screen; another window shows the app.
            if !lead || load_gpui_first_run_onboarding_state().windows_terminal_setup_complete {
                GpuiWindowsFirstRunSetupState::Ready
            } else {
                GpuiWindowsFirstRunSetupState::Checking
            };

        let main_window_bounds = window.bounds();
        let main_window_edge = 0.0;
        let main_window_display_id = window.display(cx).map(|display| display.id());
        let app = cx.new(move |cx| {
            let mut this = Self {
                parent_ns_view: parent,
                project_name,
                browser_url,
                active_mode: shell_layout_state.active_mode,
                shell_focus: shell_layout_state.shell_focus,
                shell_focus_since: std::time::Instant::now(),
                previous_non_command_focus: shell_layout_state.previous_non_command_focus,
                first_responder_target: FirstResponderTarget::None,
                first_responder_transition_suppressed_by_programmatic_focus: false,
                #[cfg(target_os = "macos")]
                source_workarea_cef_menu_passthrough_active: false,
                #[cfg(target_os = "macos")]
                renderer_edit_hotkey_passthrough_active: false,
                programmatic_focus_depth: 0,
                sidebar_focus_border_handoff: None,
                agents_workspace: shell_layout_state.agents_workspace,
                agents_workspace_project_id: shell_layout_state.agents_workspace_project_id,
                parked_agents_workspaces_by_project: shell_layout_state
                    .parked_agents_workspaces_by_project,
                parked_agents_terminal_runtimes_by_project: HashMap::new(),
                parked_agents_chat_runtimes_by_project: HashMap::new(),
                project_switch_settling_until: None,
                project_switch_pending_requests: Vec::new(),
                project_switch_flush_scheduled: false,
                command_pane: shell_layout_state.command_pane,
                command_pane_auto_minimize: Default::default(),
                command_pane_project_id: shell_layout_state.command_pane_project_id,
                parked_command_panes_by_project: shell_layout_state.parked_command_panes_by_project,
                command_pane_project_epoch: 0,
                chat_commands: Vec::new(),
                main_window_handle,
                lead_window_term: Self::initial_lead_window_term(lead),
                workspace_window_slot,
                workspace_window_closing: false,
                window_workspace_landing: Default::default(),
                project_editor_shell: shell_layout_state.project_editor_shell,
                project_editor_auto_sleep_epochs: ProjectEditorAutoSleepEpochs::default(),
                project_editor_auto_sleep_policy,
                browser_profiles: shell_layout_state.browser_profiles,
                browser_tabs: shell_layout_state.browser_tabs,
                browser_tabs_project_id: shell_layout_state.browser_tabs_project_id,
                browser_tab_opener: None,
                browser_closed_tabs: Default::default(),
                parked_browser_tabs_by_project: shell_layout_state.parked_browser_tabs_by_project,
                parked_browser_runtimes_by_project: HashMap::new(),
                pending_parked_browser_opens: HashMap::new(),
                browser_agent_pages: HashMap::new(),
                browser_tab_lends: Vec::new(),
                waiting_parked_browser_pages: HashSet::new(),
                cpu_frame_tabs: Default::default(),
                background_page_frame: None,
                browser_tabs_project_epoch: 0,
                browser_tabs_runtime_key: 0,
                pending_export_transcript_reveal_path: None,
                latest_sidebar_project_snapshot: None,
                navigation_history_state: navigation_history::GpuiNavigationHistoryState::default(),
                navigation_history: Default::default(),
                notification_feed_state: notification_feed::GpuiNotificationFeedState::default(),
                notifications_panel_kept_unread: HashSet::new(),
                notifications_panel_seen_attempted: HashSet::new(),
                titlebar_notification_bell_bounds: Rc::new(std::cell::Cell::new(None)),
                titlebar_git_menu_state: None,
                titlebar_actions_snapshot: Vec::new(),
                titlebar_actions_project: None,
                titlebar_actions_seen: HashMap::new(),
                titlebar_actions_refresh_in_flight: false,
                project_views: crate::app::project_views::ProjectViews::default(),
                parked_project_workarea_surfaces: Vec::new(),
                project_keep_alive_expiry_at: None,
                project_keep_alive_expiry_generation: 0,
                extensions_snapshot: GpuiExtensionsSnapshot::default(),
                extension_projects: HashMap::new(),
                extension_session_details: HashMap::new(),
                extensions_refresh_in_flight: false,
                extensions_refresh_again: false,
                extensions_refreshed_at: None,
                titlebar_accounts: Vec::new(),
                titlebar_limits_order: None,
                titlebar_accounts_refresh_in_flight: Default::default(),
                titlebar_accounts_revision: 0,
                updater_started: false,
                update_checking: false,
                downgrade: Default::default(),
                whats_new_picture: None,
                update_available: false,
                update_downloading: false,
                update_download_progress: None,
                #[cfg(target_os = "linux")]
                linux_update: None,
                #[cfg(target_os = "linux")]
                linux_appimage_install: None,
                #[cfg(target_os = "linux")]
                linux_ready_appimage: None,
                #[cfg(target_os = "windows")]
                windows_updater: None,
                #[cfg(target_os = "windows")]
                windows_update: None,
                #[cfg(target_os = "windows")]
                windows_ready_update: None,
                #[cfg(target_os = "windows")]
                windows_first_run_setup_state,
                prompt_editor_daemon_open: false,
                first_run_onboarding_started: false,
                active_open_target_id: None,
                active_action_command_id: None,
                titlebar_quick_action_cooldown_until: None,
                sidebar_command_run_feedback_states: HashMap::new(),
                keep_awake_runtime: None,
                keep_awake_runtime_generation: 0,
                // A test copy can't hold it (gpui_spawn_keep_awake_caffeinate), so it doesn't try by itself.
                keep_awake_auto_start_suppressed: ghostex_owner_keys::opted_in_to_file_store(),
                keep_awake_power_ticker_active: false,
                keep_awake_previous_working_session_count: 0,
                keep_awake_working_session_grace_until: None,
                remote_machine_connect_states: HashMap::new(),
                remote_machine_status_messages: HashMap::new(),
                remote_update_questions: Default::default(),
                remote_gxserver_connections: HashMap::new(),
                remote_browser: Default::default(),
                remote_gxserver_connect_generations: HashMap::new(),
                remote_gxserver_watchdog_probes_in_flight: HashSet::new(),
                remote_link_log: Default::default(),
                remote_gxserver_presentation_stream_generation: 0,
                source_code_server_runtime: SourceCodeServerRuntimeOwner::new(),
                pending_source_file_open: None,
                pending_docs_file_open: None,
                pending_docs_review_open: None,
                startup_restore_wake_pending,
                remote_attach_requests: Default::default(),
                project_view_states_by_project: shell_layout_state.project_view_states_by_project,
                open_views: shell_layout_state.open_views,
                pending_project_view_restore,
                view_panel_maximized: shell_layout_state.view_panel_maximized,
                view_panel_picker_open: shell_layout_state.view_panel_picker_open,
                claude_takeover: shell_layout_state.claude_takeover,
                gx_air,
                islands,
                agents_hub_takeover: None,
                usage_takeover: None,
                inbox_takeover: None,
                storage_takeover: None,
                library_takeover: None,
                achievements_takeover: None,
                live_pages_takeover: None,
                #[cfg(not(ghostex_web))]
                pending_open_reading_restore: None,
                #[cfg(not(ghostex_web))]
                pending_inbox_run_ui_restore: None,
                sidebar_rail: crate::app::sidebar_rail::SidebarRailState::restored(
                    shell_layout_state.sidebar_rail_pinned_open,
                ),
                view_picker_cards: Default::default(),
                view_strip_drop_index: None,
                browser_page_row_drop_index: None,
                view_strip_layout: shell_layout_state.view_strip_layout,
                code_windows: CodeWindows::default(),
                code_windows_setting_on:
                    crate::app::workarea::code_windows::code_windows_as_tabs_enabled(),
                next_code_window_id: 1,
                code_window_handoff: None,
                next_code_window_handoff_generation: 0,
                docs_open_files_as_tabs: shared_settings_snapshot.docs_open_files_as_tabs(),
                browser_pages_in_view_row: shared_settings_snapshot.browser_pages_in_view_row(),
                pending_startup_browser_reload: reload_browser_tabs_on_startup,
                pending_startup_browser_remote_machines: HashSet::new(),
                last_open_view_mode: shell_layout_state.last_open_view_mode,
                view_pane_layouts: shell_layout_state.view_pane_layouts,
                sidebar_visibility_memory,
                remote_attach_sessions: shell_layout_state.remote_attach_sessions,
                #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
                remote_attach_askpass_scripts: HashMap::new(),
                project_workarea_runtime_cef_surfaces: HashMap::new(),
                sidebar_runtime_settings_snapshot,
                system_color_scheme_is_light,
                sidebar_gxserver_bootstrap,
                sidebar_gxserver_presentation_focus_state,
                sidebar_global_actions: Vec::new(),
                tab_strip_built_in_buttons: shared_settings_snapshot.tab_strip_built_in_buttons(),
                sidebar_session_status_indicators: GpuiSidebarSessionStatusIndicatorsState::default(
                ),
                sidebar_session_status_indicators_snapshot_seen: false,
                session_attention_notification_rate_limiter:
                    GpuiSessionAttentionNotificationRateLimiter::default(),
                local_workspace_latest_focus_key: None,
                local_workspace_session_mappings: shell_layout_state
                    .local_workspace_session_mappings,
                local_workspace_attach_pending: HashSet::new(),
                local_workspace_attach_chat_previewed: HashSet::new(),
                terminals_not_attached: HashMap::new(),
                local_workspace_attach_refused: HashMap::new(),
                agents_chat_mode_sessions: shell_layout_state.agents_chat_mode_sessions,
                agents_chat_notice_admitted_sessions: HashSet::new(),
                agents_chat_notice_probe_in_flight: HashSet::new(),
                terminal_agent_bar_sessions: HashSet::new(),
                agents_terminal_action_bar_menu_session: None,
                agents_terminal_action_bar_account_submenu_open: false,
                terminal_dictation: None,
                dictate_hotkey: Default::default(),
                voice_agent: Default::default(),
                freefall: Default::default(),
                agents_terminal_action_bar_account_page: None,
                agents_terminal_action_bar_skills: None,
                agents_terminal_action_bar_menu_measure: Default::default(),
                agents_chat_auto_switch_observed_sessions: shell_layout_state
                    .agents_chat_view_observations,
                pending_agents_chat_launch_intents: HashSet::new(),
                pending_agents_chat_launch_follow_view: HashSet::new(),
                pending_keep_view_remote_focus: HashSet::new(),
                agents_chat_page_states: HashMap::new(),
                session_chat_diagnostics: Default::default(),
                agents_chat_prewarm_scheduled: false,
                native_chat_visible_sessions: HashSet::new(),
                session_chat_paused_generations: HashSet::new(),
                native_chat_pool_pass_scheduled: false,
                agent_launch_placeholders: Default::default(),
                untouched_agent_chats: Vec::new(),
                agents_chat_reconcile_scheduled: false,
                native_chat_views: HashMap::new(),
                pending_notification_ask_session: None,
                pending_chat_search: None,
                session_details: Default::default(),
                header_pins: Default::default(),
                background_jobs: Default::default(),
                session_chat_broker_endpoints: HashMap::new(),
                session_chat_presentations: Vec::new(),
                account_switch_progress: HashMap::new(),
                session_chat_composer_ready_sessions: HashSet::new(),
                session_chat_composer_empty_reports: HashMap::new(),
                pending_session_chat_composer_insert: HashMap::new(),
                session_chat_openings: HashMap::new(),
                pending_session_chat_typed_keys: HashMap::new(),
                storybook_annotation_bridges: Vec::new(),
                pending_session_terminal_composer_insert: HashMap::new(),
                pending_session_chat_draft_handoffs: HashSet::new(),
                session_chat_draft_capture_in_flight: HashSet::new(),
                pending_session_chat_received_drafts: HashMap::new(),
                local_workspace_lifecycle_requests: HashMap::new(),
                next_local_workspace_lifecycle_request_id: 1,
                sidebar_command_pane_sessions_snapshot: String::new(),
                sidebar_agents_delayed_sends_snapshot: String::new(),
                sidebar_primary_agent_launcher_id:
                    crate::app::gx_store::read_primary_agent_launcher_id(),
                hex_setup: Default::default(),
                native_app_modal: None,
                in_window_modal: None,
                in_window_modal_opening: None,
                settings_window: None,
                hidden_visual_pages: Vec::new(),
                native_automate: None,
                native_changes: None,
                side_panel_chats: HashMap::new(),
                native_changes_preset: None,
                native_bot_feed: None,
                work_view: Default::default(),
                new_thread_picker_accounts: None,
                new_thread_picker_agents: None,
                new_thread_picker_agents_refresh_in_flight: false,
                command_delayed_send_timers: HashMap::new(),
                command_delayed_send_generation: 0,
                command_delayed_send_countdown_ticker_active: false,
                command_delayed_send_persistence_ticker_active: false,
                command_gxserver_session_mappings: restored_command_gxserver_session_mappings,
                command_gxserver_attach_pending: HashSet::new(),
                command_remote_action_sessions: restored_command_remote_action_sessions,
                #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
                command_remote_attach_askpass_scripts: HashMap::new(),
                pending_command_gxserver_cleanup,
                command_gxserver_cleanup_in_flight: HashSet::new(),
                agents_sessions_pending_surface_transfer: HashSet::new(),
                command_close_after_done_timers: HashMap::new(),
                command_close_after_done_generation: 0,
                command_close_after_done_countdown_ticker_active: false,
                gxserver_agent_settings_reconciliation_in_flight: false,
                gxserver_unsent_level_retrying: false,
                workspace_drop_feedback: None,
                command_drop_feedback: None,
                workspace_tab_drag_active: false,
                command_tab_drag_active: false,
                pending_command_tab_click: None,
                browser_tab_drop_feedback: None,
                browser_tab_drag_active: false,
                workspace_leaf_layout_bounds: HashMap::new(),
                browser_leaf_layout_bounds: HashMap::new(),
                command_group_layout_bounds: HashMap::new(),
                command_group_minimize_tooltip_visible: HashMap::new(),
                command_pane_layout_bounds: None,
                project_editor_surface_layout_bounds: None,
                agents_terminal_mount_slot_bounds: HashMap::new(),
                command_terminal_mount_slot_bounds: HashMap::new(),
                zmx_persistence_resize_refresh_generation: 0,
                zmx_persistence_last_focused_terminal_slot: None,
                cef_context_initialization_waiting: false,
                cef_runtime_requested: false,
                app_modal_open_deferred_for_cef: None,
                agents_terminal_zmx_refresh_recorded_bounds: HashMap::new(),
                command_terminal_zmx_refresh_recorded_bounds: HashMap::new(),
                terminal_text_focus_handle: cx.focus_handle().tab_stop(false),
                terminal_text_marked_range: None,
                pending_keyboard_handoff: None,
                keyboard_handoff_requested_at: None,
                pending_keyboard_handoff_returns_from_modal: false,
                pending_keyboard_handoff_over_dialog: false,
                composited_terminal_keyboard_owner: None,
                agents_terminal_startup_body_slot_geometries: HashMap::new(),
                agents_terminal_runtime_sessions: AgentsTerminalRuntimeSessionRegistry::new(),
                agents_terminal_startup_coordinator: AgentsTerminalStartupCoordinator::new(),
                agents_terminal_startup_launch_payload_source:
                    AgentsTerminalStartupLaunchPayloadSource::new_empty(),
                agents_terminal_launch_payload_source: AgentsTerminalLaunchPayloadSource::new_empty(
                ),
                command_terminal_launch_payload_source:
                    CommandTerminalLaunchPayloadSource::new_empty(),
                #[cfg(target_os = "macos")]
                terminal_close_confirm_dialog_key: None,
                workspace_tab_scroll_handles: HashMap::new(),
                browser_tab_scroll_handles: HashMap::new(),
                view_tab_scroll_handle: ScrollHandle::new(),
                tab_strips: Default::default(),
                code_window_tab_scroll_handle: ScrollHandle::new(),
                browser_page_tab_scroll_handle: ScrollHandle::new(),
                browser_page_tab_revealed: None,
                browser_page_row_focus_handle: cx.focus_handle(),
                command_tab_scroll_handles: HashMap::new(),
                command_collapsed_tab_scroll_handle: ScrollHandle::new(),
                workspace_split_layout_metrics: HashMap::new(),
                command_split_layout_metrics: HashMap::new(),
                browser_split_layout_metrics: HashMap::new(),
                workarea_split_layout_metrics: None,
                workspace_split_drag: None,
                workspace_split_hovering: None,
                workspace_split_hover_visible: None,
                workspace_split_hover_epoch: 0,
                command_split_drag: None,
                browser_split_drag: None,
                workarea_split_drag: None,
                workarea_split_divider_hovering: false,
                workarea_split_divider_hover_visible: false,
                workarea_split_divider_hover_epoch: 0,
                hovered_command_tab: None,
                hovered_browser_tab: None,
                command_resize_hovering: None,
                command_resize_hover_visible: None,
                command_resize_hover_epoch: 0,
                sidebar_usage_visible: shell_layout_state.sidebar_usage_visible,
                gpui_reduce_motion_enabled,
                command_pane_side,
                sidebar_width,
                sidebar_chosen_width: sidebar_width,
                sidebar_collapsed: restored_sidebar_collapsed,
                sidebar_hidden_for_narrow_window: false,
                main_window_fullscreen: false,
                window_lights_away: false,
                sidebar_drag: None,
                sidebar_divider_hovering: false,
                sidebar_divider_hover_visible: false,
                sidebar_divider_hover_epoch: 0,
                app_modal_window: None,
                app_modal_window_id: app_modal_window_id_for_app,
                app_modal_open_attempt_id: 0,
                app_modal_gxserver_hydrate: None,
                app_modal_gxserver_hydrate_refreshing: false,
                app_modal_gxserver_hydrate_resend: GpuiAppModalHydrateResend::Idle,
                app_modal_command_return_focus_target: None,
                plugin_settings_action_progress: HashMap::new(),
                plugin_settings_action_errors: HashMap::new(),
                #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
                cef_component_install_generation: 0,
                main_window_bounds,
                main_window_edge,
                main_window_display_id,
                app_toast_view: None,
                sidebar_toast_view: None,
                sidebar_toast_ids: HashSet::new(),
                app_toast_times: Default::default(),
                app_toasts: Vec::new(),
                app_toast_epoch: 0,
                app_toast_id_counter: 0,
                app_notices: Default::default(),
                security_upgrade_notice_checked: false,
                easy_connect_helper_notice: Default::default(),
                main_card: Default::default(),
                security_notice_code_shown: false,
                security_notice_computer_pairing: Vec::new(),
                agents_terminal_runtime_osc_states: HashMap::new(),
                command_terminal_runtime_osc_states: HashMap::new(),
                agents_gpui_engine_terminals: HashMap::new(),
                command_gpui_engine_terminals: HashMap::new(),
                agents_terminal_chat_claims: HashMap::new(),
                agents_terminal_warm_viewers: Default::default(),
                agents_terminal_last_shown_grid: None,
                agents_terminal_spawn_failures: HashMap::new(),
                terminal_viewer_reconcile_pending: false,
                retiring_gpui_terminal_viewers: HashMap::new(),
                agents_gpui_terminal_viewer_recipes: HashMap::new(),
                command_gpui_terminal_viewer_recipes: HashMap::new(),
                agents_gpui_engine_terminal_zmx_visibility: HashMap::new(),
                agents_gpui_engine_close_confirms: HashSet::new(),
                command_gpui_engine_close_confirms: HashSet::new(),
                pending_terminal_paste_confirmation: None,
                terminal_paste_confirmation_dialog_open: false,
                command_gpui_engine_grid_log_states: HashMap::new(),
                terminal_search_inputs: HashMap::new(),
                terminal_search_input_subscriptions: HashMap::new(),
                terminal_search_focus_pending: None,
                agents_delayed_send_timers: HashMap::new(),
                agents_send_when_stopped_watchers: HashMap::new(),
                agents_delayed_send_generation: 0,
                agents_delayed_send_countdown_ticker_active: false,
                agents_delayed_send_persistence_ticker_active: false,
                titlebar_dropdown_focus_handle: cx.focus_handle().tab_stop(false),
                root_action_focus_handle: cx.focus_handle().tab_stop(false),
                last_keyboard_terminal: None,
                titlebar_dropdown_previous_focus_handle: None,
                titlebar_popup_menu: None,
                context_menu: None,
                titlebar_popup_window: None,
                titlebar_popup_in_window: None,
                outside_ask: None,
                outside_asks: 0,
                outside_looks: Vec::new(),
                link_outside_ask: None,
                browser_outside_buttons: Rc::default(),
                notifications_dropdown_fitted: None,
                resources_popup_machine_id: None,
                titlebar_update_button_bounds: Rc::new(std::cell::Cell::new(None)),
                pending_titlebar_popup_open: None,
                titlebar_extension_popup_generation: 0,
                titlebar_extension_popup: None,
                extension_web_blocks: Default::default(),
                agent_hook_status_request_in_flight: false,
                agent_hook_status_request_queued: None,
                native_sidebar: Default::default(),
                swipe_keys: Default::default(),
                native_docs: Default::default(),
                canvas: Default::default(),
                native_kanban: Default::default(),
                row_open: None,
                row_wait: None,
                session_popups: Default::default(),
                side_panel_windows: crate::app::side_panel_window::SidePanelWindows::load(),
                side_panel_instance: None,
                native_beads: None,
                floating_reveal: Default::default(),
                ghostex_capture: Default::default(),
                hey_ghostex: Default::default(),
                panel_motion: Default::default(),
                gx_store: Default::default(),
                quick_access: Default::default(),
                browser_surfaces: HashMap::new(),
                browser_address_inputs: HashMap::new(),
                browser_address_input_subscriptions: HashMap::new(),
                browser_address_input_editing: HashSet::new(),
                browser_find_states: HashMap::new(),
                browser_media_permission_prompts: HashMap::new(),
                browser_media_permission_decisions: load_gpui_browser_media_permission_decisions(),
                browser_find_inputs: HashMap::new(),
                browser_find_input_subscriptions: HashMap::new(),
                pending_browser_find_focus: None,
                pending_browser_address_focus: None,
            };
            this.scroll_all_active_tab_strips();

            this
        });
        app.update(cx, move |this, cx| {
            let app = cx.weak_entity();
            cx.on_window_closed(move |cx, window_id| {
                let app = app.clone();
                if app_modal_window_id.get() != Some(window_id) {
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |this, cx| {
                            this.handle_native_app_modal_window_closed(window_id, cx);
                        });
                    });
                    return;
                }
                app_modal_window_id.set(None);
                cx.defer(move |cx| {
                    let _ = app.update(cx, |this, cx| {
                        this.handle_gpui_app_modal_window_closed(window_id, cx);
                    });
                });
            })
            .detach();
            // A window that opens on a page that sleeps focuses nothing, and its hotkeys work too.
            this.hold_unfocused_keyboard_on_root(window, cx);
            // A chat box that stops being drawn while it holds the keyboard hands it back
            // (session_chat_focus.rs, `move_keyboard_off_hidden_chat_field`).
            cx.on_focus_lost(window, |this, window, cx| {
                this.move_keyboard_off_hidden_chat_field(window, cx);
            })
            .detach();
            if lead {
                this.register_app_wide_callback_targets(cx);
            }
            #[cfg(target_os = "macos")]
            register_gpui_first_responder_callback_target(
                this.parent_ns_view,
                cx.weak_entity(),
                cx.to_async(),
            );
            #[cfg(target_os = "macos")]
            register_gpui_keyboard_router_target(
                this.parent_ns_view,
                cx.weak_entity(),
                cx.to_async(),
            );
            #[cfg(target_os = "macos")]
            cef::install_first_responder_observer(this.parent_ns_view);
            #[cfg(target_os = "windows")]
            crate::navigation_history::windows_mouse::register(
                this.parent_ns_view,
                cx.weak_entity(),
                cx.to_async(),
            );
            if lead {
                this.initialize_ghostex_capture(cx);
                this.initialize_hey_ghostex(cx);
            }
            let startup_activity_changed = this.restore_gpui_command_startup_activity_intents(
                command_startup_activity_restore_intents,
                cx,
            );
            let delayed_send_changed = this
                .restore_gpui_command_delayed_send_timers(command_delayed_send_restore_timers, cx);
            let agents_delayed_send_changed =
                this.restore_gpui_agents_delayed_sends(agents_delayed_send_restore_intents, cx);
            let command_gxserver_restore_started =
                this.restore_command_terminal_gxserver_sessions_from_shell_state(cx);
            this.retry_pending_command_gxserver_cleanup(cx);
            this.migrate_beads_layout_setting();
            if startup_activity_changed
                || delayed_send_changed
                || agents_delayed_send_changed
                || command_gxserver_restore_started
            {
                this.persist_shell_layout_state();
            }
            this.schedule_project_editor_auto_sleep_for_inactive_modes(cx);
            this.start_project_editor_auto_sleep_policy_polling(cx);
            this.start_web_page_sleep_sweep(cx);
            this.ensure_claude_cloud_page_sweep(cx);
            this.start_sidebar_hover_reveal_polling(window, cx);
            this.start_command_action_status_polling(cx);
            this.forget_browser_tab_opener_once_hidden(cx);
            this.start_command_pane_auto_minimize_polling(window, cx);
            this.start_prompt_editor_daemon_polling(cx);
            this.start_gpui_remote_gxserver_watchdog(cx);
            this.start_updates_watch(cx);
            this.islands_say_kept_out(cx);
            this.start_project_file_trust_asks(cx);
            this.sync_gx_store_transport(cx);
            this.refresh_titlebar_actions_in_background(cx);
            this.refresh_extensions_in_background(cx);
            this.start_titlebar_account_polling(cx);
            this.start_computer_load_polling(cx);
            this.start_mac_permissions_watch(lead, cx);
            // Actions still on their way to gxserver, and their sidebar rows (app/pending_actions.rs).
            crate::app::pending_actions::attach(cx.weak_entity(), cx);
            this.refresh_gpui_command_close_after_done_timers(cx);
            let settings_snapshot = shared_settings::shared_sidebar_settings_snapshot();
            this.sync_gpui_keep_awake_automation_from_settings(&settings_snapshot, cx);
            if lead {
                this.reconcile_gpui_gxserver_agent_settings_in_background(cx);
                #[cfg(not(ghostex_web))]
                this.start_reopen_open_reading(cx);
                #[cfg(all(unix, any(debug_assertions, feature = "freeze-detector")))]
                crate::app::islands::control::listen(window, cx);
            }
        });

        Ok(app)
    }
}
