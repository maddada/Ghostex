use crate::app::helpers::web_bridge_types::{
    SidebarGxserverBootstrap, SidebarRuntimeSettingsSnapshot,
};
use crate::app::terminal_sync::{
    GpuiRetiringTerminalViewer, GpuiTerminalChatClaimState, GpuiTerminalViewerOwner,
    GpuiTerminalViewerRecipe,
};
// C1 wave-4 extraction: the `GhostexGpuiApp` god object itself -- its 301
// (now `pub(crate)`) fields plus the three trait impls that only it can own:
// `Drop`, `EntityInputHandler`, and `Render`. Every other `impl GhostexGpuiApp`
// block lives in a sibling app/*.rs module. Pure move, no logic changes.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.
use std::cell::Cell;

use gpui::Bounds;
use gpui::Entity;
use gpui::EntityInputHandler;
use gpui::FocusHandle;
use gpui::Pixels;
use gpui::Point;
use gpui::ScrollHandle;
use gpui::UTF16Selection;
use gpui::Window;
use gpui::WindowHandle;
use gpui_component::input::InputState;

use crate::app::element::*;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::native_app_modal_lifecycle::NativeAppModal;
use crate::app::terminal_sync::GpuiEngineTerminalAnnouncedVisibility;
use crate::app::window::*;
use crate::*;

pub struct GhostexGpuiApp {
    pub(crate) parent_ns_view: *mut std::ffi::c_void,
    pub(crate) project_name: String,
    pub(crate) browser_url: String,
    pub(crate) active_mode: TitlebarMode,
    pub(crate) shell_focus: ShellFocusTarget,
    /// Since when the keys go to `shell_focus`.
    pub(crate) shell_focus_since: std::time::Instant,
    pub(crate) previous_non_command_focus: Option<ShellFocusTarget>,
    pub(crate) first_responder_target: FirstResponderTarget,
    pub(crate) first_responder_transition_suppressed_by_programmatic_focus: bool,
    #[cfg(target_os = "macos")]
    pub(crate) source_workarea_cef_menu_passthrough_active: bool,
    #[cfg(target_os = "macos")]
    pub(crate) renderer_edit_hotkey_passthrough_active: bool,
    pub(crate) programmatic_focus_depth: u32,
    pub(crate) sidebar_focus_border_handoff: Option<SidebarFocusBorderHandoff>,
    pub(crate) agents_workspace: WorkspaceModel,
    /*
    Agents split/tab topology is owned by the exact project/worktree id. The
    live model belongs to `agents_workspace_project_id`; inactive project
    models are parked instead of being destructively reconciled with another
    project's session projection.
    */
    pub(crate) agents_workspace_project_id: Option<String>,
    pub(crate) parked_agents_workspaces_by_project:
        HashMap<String, std::sync::Arc<serde_json::Value>>,
    pub(crate) parked_agents_terminal_runtimes_by_project:
        HashMap<String, ParkedAgentsTerminalRuntime>,
    /*
    CDXC:SessionChat 2026-08-26:
    The chat pages of inactive projects, parked beside their terminal owners on
    the same switch path instead of being destroyed and reloaded. Runtime-only,
    and dropped with the app because the entity owns the Chromium browser.
    */
    pub(crate) parked_agents_chat_runtimes_by_project: HashMap<String, ParkedAgentsChatRuntime>,
    /*
    CDXC:Navigation 2026-07-29:
    Leading-edge + trailing-debounce state for project switches. `until` is the
    end of the settle window opened by the switch that is currently executing,
    the queue holds at most one collapsed request per bridge kind (newest wins,
    arrival order preserved), and the scheduled flag keeps one trailing timer in
    flight instead of one per superseded click.
    */
    pub(crate) project_switch_settling_until: Option<Instant>,
    pub(crate) project_switch_pending_requests: Vec<GpuiPendingProjectSwitchRequest>,
    pub(crate) project_switch_flush_scheduled: bool,
    pub(crate) command_pane: CommandPaneModel,
    pub(crate) command_pane_auto_minimize:
        super::command_pane_auto_minimize::CommandPaneAutoMinimize,
    /*
    CDXC:CommandPane 2026-07-10:
    Command panes are per-project state like macOS `NativeProject.commandsPanel`.
    The live `command_pane` belongs to `command_pane_project_id`; inactive
    projects keep their panes parked as writer-owned shell-state JSON so a
    project switch swaps panels instead of sharing one global panel. Parking
    must never kill daemon-side gxserver sessions; only explicit tab close
    does. The epoch invalidates in-flight attach-plan completions so a
    completion from before a swap cannot mutate or kill the wrong project's
    sessions.
    */
    pub(crate) command_pane_project_id: Option<String>,
    pub(crate) parked_command_panes_by_project: HashMap<String, std::sync::Arc<serde_json::Value>>,
    pub(crate) command_pane_project_epoch: u64,
    /// The commands of chats on their way to a terminal, and those of the last moment (session_chat/run_in_terminal.rs).
    pub(crate) chat_commands: Vec<crate::app::session_chat::run_in_terminal::ChatCommand>,
    /// The main workspace window, recorded by its render so model hooks without a `Window` can
    /// defer window work onto it (`defer_in_main_window`).
    pub(crate) main_window_handle: Option<gpui::AnyWindowHandle>,
    /// The lead term this window holds while it runs the app-wide work; `None` for a window File >
    /// New Window opened (app/workspace_windows/).
    pub(crate) lead_window_term: Option<u64>,
    /// Which saved layout, focus and frame files this window reads and writes
    /// (app/workspace_windows/slots.rs).
    pub(crate) workspace_window_slot: u32,
    /// Set while this window closes with another workspace window still open, so nothing starts
    /// again in it (app/workspace_windows/).
    pub(crate) workspace_window_closing: bool,
    /// What this window still owes the workspace it shows (app/workspace_windows/workspace_landing.rs).
    pub(crate) window_workspace_landing: crate::app::workspace_windows::WindowWorkspaceLanding,
    pub(crate) project_editor_shell: ProjectEditorShellModel,
    pub(crate) project_editor_auto_sleep_epochs: ProjectEditorAutoSleepEpochs,
    pub(crate) project_editor_auto_sleep_policy: ProjectEditorAutoSleepPolicySnapshot,
    pub(crate) browser_profiles: BrowserProfileModel,
    pub(crate) browser_tabs: BrowserTabModel,
    pub(crate) browser_tabs_project_id: Option<String>,
    /// One-shot launch reload flag (`reloadBrowserTabsOnStartup`): cleared once the open
    /// project's restored local `Loaded` tabs get their CEF surfaces, the view sleeps, or the user
    /// switches projects.
    pub(crate) pending_startup_browser_reload: bool,
    /// Remote machines whose restored `Loaded` tabs are still waiting to reload on startup once
    /// their SSH tunnel and remote CEF context become ready.
    pub(crate) pending_startup_browser_remote_machines: HashSet<String>,
    /// The page on screen that another page opened, while it has stayed on screen since; see
    /// `forget_browser_tab_opener_once_hidden`.
    pub(crate) browser_tab_opener: Option<BrowserTabOpener>,
    pub(crate) browser_closed_tabs: crate::app::browser_closed_tabs::ClosedBrowserTabs,
    pub(crate) parked_browser_tabs_by_project: HashMap<String, BrowserTabModel>,
    /*
    CDXC:Browser 2026-08-26:
    The live browser pages of inactive projects, parked beside their tab models
    on the same switch path instead of being destroyed. Dropping the
    `Entity<CefSurface>` closes the Chromium browser, so a project switch that
    cleared `browser_surfaces` slept every browser tab of the project the user
    just left and reloaded its pages from scratch on the way back.
    */
    pub(crate) parked_browser_runtimes_by_project: HashMap<String, ParkedBrowserRuntime>,
    /// Per project, the tab of the last page opened for it while it was not on screen, shown when the
    /// project next is (`land_pending_parked_browser_open`). Runtime only: after a launch every page
    /// waits for a click (CDXC:Browser 2026-09-19).
    pub(crate) pending_parked_browser_opens: HashMap<String, BrowserTabId>,
    /// Per agent session, the Browser tab its last `ghostex browser open` opened, with the tab's
    /// project (browser_agent_pages.rs). Runtime only, like the pages it names.
    pub(crate) browser_agent_pages: HashMap<String, (String, BrowserTabId)>,
    /// The Browser tabs the user lent to agent sessions (browser_tab_lend.rs). Runtime only, like
    /// the pages they name.
    pub(crate) browser_tab_lends: Vec<crate::app::browser_tab_lend::BrowserTabLend>,
    /// The tabs (by project) opened while their project was not on screen whose page CEF could not
    /// make at the time (CEF or the workspace profile still starting), made by
    /// `start_waiting_parked_browser_pages` once it can, whichever tab is in front by then. Kept
    /// apart from `pending_parked_browser_opens`, which only names the tab to show. Runtime only.
    pub(crate) waiting_parked_browser_pages: HashSet<(String, BrowserTabId)>,
    pub(crate) cpu_frame_tabs: crate::app::browser_blank_page::CpuFrameTabs,
    /// The frame a page opened in the background gets (`size_background_browser_page`), with the
    /// window's scale, as of the last render. A windowless page is made at it: Chromium takes no
    /// new size for one that is hidden, which stayed 1x1 for the agent driving it.
    pub(crate) background_page_frame: Option<(Bounds<Pixels>, f32)>,
    pub(crate) browser_tabs_project_epoch: u64,
    /*
    CDXC:Browser 2026-08-26:
    Identity of the browser tab model currently mounted in the Browser workarea.
    BrowserTabIds are project-local counters, so a surface's async CEF callbacks
    capture the key that was live when the surface was created and resolve it
    back to their own model — live or parked — instead of applying a title,
    favicon, address, or load update to whichever project happens to hold the
    same tab id now.
    */
    pub(crate) browser_tabs_runtime_key: u64,
    /*
    CDXC:SessionSleep 2026-08-20:
    Last published set of local gxserver sessions this shell is actually showing
    (terminal body or chat surface). Until 2026-09-25 the sidebar runtime's Auto Sleep sweep
    decided visibility from its own click history, which could not see a
    parked terminal behind a chat surface and was wiped on a daemon reconnect;
    the shown-sessions report (gx_store/terminal_lifecycle/shown_sessions.rs) carries it now.
    */
    /*
    CDXC:TranscriptExport 2026-08-20:
    The path of the markdown file the open Export Transcript result dialog is
    describing, captured from the dialog's own open message. Reveal in Finder
    reads this instead of trusting a path posted back by the modal page, and it
    stays `None` for remote sessions because their export lives on the remote
    machine's disk, not this one.
    */
    pub(crate) pending_export_transcript_reveal_path: Option<String>,
    pub(crate) latest_sidebar_project_snapshot: Option<GpuiProjectSnapshot>,
    /*
    CDXC:Navigation 2026-08-19:
    Back/Forward availability plus their tooltips, written by the navigation
    history controller (navigation_history/controller.rs) whenever gxserver's trail changes. The render path may only read this cached
    value — see `navigation_history` for why the titlebar owns no trail state.
    */
    pub(crate) navigation_history_state: navigation_history::GpuiNavigationHistoryState,
    pub(crate) navigation_history: navigation_history::NavigationHistoryHost,
    /// The notification feed rows and unread count, written by the Rust store
    /// (gx_store/notifications/) whenever gxserver's feed changes. Render-path read only; see
    /// `notification_feed` for the ownership split.
    pub(crate) notification_feed_state: notification_feed::GpuiNotificationFeedState,
    /// Keys (`GpuiNotificationFeedItem::key`) the user explicitly marked unread while the
    /// Notifications panel is open, so closing the panel does not mark them read again.
    pub(crate) notifications_panel_kept_unread: HashSet<String>,
    /// Keys of unseen rows for which `markAllSeen` was already requested while the Notifications
    /// panel is open, so an older daemon that refuses `markAllSeen` is not retried in a loop.
    pub(crate) notifications_panel_seen_attempted: HashSet<String>,
    /// Last painted bounds of the titlebar bell, so the `openNotifications`
    /// hotkey can anchor the Notifications popup without a click.
    pub(crate) titlebar_notification_bell_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) titlebar_git_menu_state: Option<GpuiTitlebarGitMenuState>,
    // Titlebar Actions are projected from gxserver's `/api/readSidebarHud`.
    // The render path must only read this cached snapshot; the RPC runs on
    // the background executor (startup, active-project change, and the shared
    // 2s policy poll), never per frame on the main thread.
    pub(crate) titlebar_actions_snapshot: Vec<GpuiTitlebarAction>,
    /// The project whose Actions `titlebar_actions_snapshot` holds.
    pub(crate) titlebar_actions_project: Option<String>,
    /// The Actions each project had when it was last in view.
    pub(crate) titlebar_actions_seen: HashMap<String, Vec<GpuiTitlebarAction>>,
    pub(crate) titlebar_actions_refresh_in_flight: bool,
    pub(crate) project_views: crate::app::project_views::ProjectViews,
    pub(crate) parked_project_workarea_surfaces:
        Vec<crate::app::project_keep_alive::ParkedProjectWorkareaSurface>,
    /// When the armed keep-alive timer fires, and the number that tells it whether a newer timer
    /// replaced it (`ensure_project_keep_alive_expiry_scheduled`).
    pub(crate) project_keep_alive_expiry_at: Option<std::time::Instant>,
    pub(crate) project_keep_alive_expiry_generation: u64,
    pub(crate) extensions_snapshot: GpuiExtensionsSnapshot,
    pub(crate) extension_projects: HashMap<String, GpuiExtensionProjectMetadata>,
    pub(crate) extension_session_details: HashMap<String, serde_json::Value>,
    pub(crate) extensions_refresh_in_flight: bool,
    /// An extension changed while they were being read, so they are read once more.
    pub(crate) extensions_refresh_again: bool,
    pub(crate) extensions_refreshed_at: Option<std::time::Instant>,
    pub(crate) titlebar_accounts: Vec<serde_json::Value>,
    /// The order the user arranged Usage > Limits' cards in, as this computer's gxserver keeps it
    /// (`limitsOrder`); None while it hasn't answered one (an older gxserver can't save one).
    pub(crate) titlebar_limits_order: Option<Vec<String>>,
    pub(crate) titlebar_accounts_refresh_in_flight: std::collections::HashMap<String, u64>,
    pub(crate) titlebar_accounts_revision: u64,
    // Platform-neutral updater state drives the native titlebar. Sparkle owns
    // macOS delivery and Velopack owns Windows delivery; Linux only announces
    // the release. The Windows and Linux backends retain release metadata for
    // the Ghostex Update child window.
    pub(crate) updater_started: bool,
    #[allow(dead_code)] // read by the windows and linux update check paths
    pub(crate) update_checking: bool,
    /// The downgrade window's report and progress (app/downgrade_lifecycle.rs).
    pub(crate) downgrade: crate::app::downgrade_lifecycle::DowngradeUnderWay,
    /// A What's New picture made big (app/whats_new_picture.rs).
    pub(crate) whats_new_picture: Option<crate::app::whats_new_picture::ShownBig>,
    pub(crate) update_available: bool,
    pub(crate) update_downloading: bool,
    pub(crate) update_download_progress: Option<f64>,
    #[cfg(target_os = "linux")]
    pub(crate) linux_update: Option<linux_updater::LinuxUpdate>,
    /// The AppImage install copy this build runs from; only it updates itself (linux_updater.rs).
    #[cfg(target_os = "linux")]
    pub(crate) linux_appimage_install: Option<linux_updater::AppImageInstall>,
    /// The downloaded and verified AppImage of `linux_update`, waiting for Restart and update.
    #[cfg(target_os = "linux")]
    pub(crate) linux_ready_appimage: Option<(String, std::path::PathBuf)>,
    #[cfg(target_os = "windows")]
    pub(crate) windows_updater: Option<windows_updater::WindowsUpdater>,
    #[cfg(target_os = "windows")]
    pub(crate) windows_update: Option<windows_updater::WindowsUpdate>,
    #[cfg(target_os = "windows")]
    pub(crate) windows_ready_update: Option<windows_updater::WindowsReadyUpdate>,
    #[cfg(target_os = "windows")]
    pub(crate) windows_first_run_setup_state: GpuiWindowsFirstRunSetupState,
    // True while the standalone GhostexEditor daemon reports at least one
    // open editor window (polled over its unix socket). Drives the titlebar
    // "Prompt Editor" bring-to-front affordance.
    pub(crate) prompt_editor_daemon_open: bool,
    /*
    CDXC:Onboarding 2026-08-18:
    First-run onboarding markers are now persisted only after their surface is
    actually shown, so the on-disk flags can no longer dedupe the entry points
    that start onboarding (gxserver bootstrap, CEF init, daemon respawn). This
    memory-only latch owns that dedupe for the process.
    */
    pub(crate) first_run_onboarding_started: bool,
    pub(crate) active_open_target_id: Option<String>,
    pub(crate) active_action_command_id: Option<String>,
    /*
    CDXC:AgentLauncher 2026-08-27:
    Clicking the titlebar Quick Actions button now restarts a still-running
    Action's terminal, so rapid re-clicks would churn kill/create cycles. The
    button holds a short runtime-only cooldown after each terminal launch;
    nothing about it is persisted or logged.
    */
    pub(crate) titlebar_quick_action_cooldown_until: Option<std::time::Instant>,
    /*
    CDXC:Titlebar 2026-06-27-09:26:
    The GPUI titlebar Action button needs the same click-time Debug rerun decision as the shared command palette, but Rust owns that native control. Keep only command ids, active run ids, and coarse run state in memory so titlebar clicks can mirror close-on-exit failure reruns without storing command text, URLs, cwd/env, paths, status-file paths, terminal output, logs, or shell-state data.
    */
    pub(crate) sidebar_command_run_feedback_states:
        HashMap<String, GpuiSidebarCommandRunFeedbackState>,
    pub(crate) keep_awake_runtime: Option<GpuiKeepAwakeRuntime>,
    pub(crate) keep_awake_runtime_generation: u64,
    /*
    CDXC:KeepAwake 2026-06-25-23:49:
    GPUI Keep Awake automation is runtime-only. Store only the GPUI-owned caffeinate child, autostart suppression, power-rule ticker state, and active working-session count/grace state; do not persist runtime state, shell commands, probe output, session names, paths, titles, or renderer-provided power data.

    CDXC:KeepAwake 2026-06-26-00:09:
    Closed-lid prevention is a lease attached to the active GPUI Keep Awake runtime. Track only runtime ids and helper lease booleans so async helper enable/heartbeat completions can disable stale leases without storing helper paths, installer output, pmset text, commands, project data, or user content.

    CDXC:KeepAwake 2026-06-26-00:29:
    Working-session automation now uses only GPUI's safe terminal activity enums and lifecycle booleans. Cache the last observed count plus the 20-minute grace deadline in memory so Settings parity can react to Working-to-idle transitions without persisting or logging terminal titles, commands, paths, output, project data, or renderer-provided session metadata.
    */
    pub(crate) keep_awake_auto_start_suppressed: bool,
    pub(crate) keep_awake_power_ticker_active: bool,
    pub(crate) keep_awake_previous_working_session_count: usize,
    pub(crate) keep_awake_working_session_grace_until: Option<Instant>,
    /*
    CDXC:RemoteMachines 2026-06-24-14:34:
    GPUI Remote Settings reconnect owns only live SSH tunnel processes and runtime auth needed to talk to the remote gxserver. Keep remote tokens out of settings, logs, sidebar state, Browser/workarea CEF clients, and persistent progress; terminate the old tunnel before replacing it so Settings reconnect behaves like the macOS app.
    */
    /*
    CDXC:RemoteMachines 2026-08-07:
    Latest bounded connect wire state per saved machine, written at the single
    status dispatch choke point. The terminal body renders a status overlay
    from this while a surfaced remote session's machine is unreachable, so a
    restored remote tab explains itself instead of showing an empty rectangle.
    */
    pub(crate) remote_machine_connect_states: HashMap<String, String>,
    /// CDXC:RemoteMachines 2026-09-21 WHY:
    /// The already-sanitized failure summary of the same transition, which the machine tab's header
    /// draws under a machine that could not connect. Written at the same choke point and kept
    /// beside the state rather than inside it, because the state is a bounded wire word and this is
    /// free text; the sidebar page used to keep its own copy (`sidebar-page-frozen/metadata.ts`
    /// `connections`) and the store's list carried it from that publish until M4d part 2 step 3.
    pub(crate) remote_machine_status_messages: HashMap<String, String>,
    /// The computers whose update waits for its question, the one asked about now first (remote_conn/app_update_question.rs).
    pub(crate) remote_update_questions: std::collections::VecDeque<
        crate::app::remote_conn::app_update_question::RemoteUpdateQuestion,
    >,
    pub(crate) remote_gxserver_connections: HashMap<String, GpuiRemoteGxserverConnection>,
    pub(crate) remote_browser: crate::app::remote_browser::RemoteBrowserRuntime,
    pub(crate) remote_gxserver_connect_generations: HashMap<String, u64>,
    pub(crate) remote_gxserver_watchdog_probes_in_flight: HashSet<String>,
    /// When each computer's link came up or was dropped, for the remote log (helpers/remote/link_log.rs).
    pub(crate) remote_link_log: crate::app::helpers::GpuiRemoteLinkLog,
    /*
    CDXC:RemoteMachines 2026-06-24-19:54:
    Live remote presentation streams are owned by Rust beside the saved-machine tunnel. Use a runtime generation counter plus per-connection cancel flag so reconnect/disconnect prevents stale WebSocket snapshots or deltas from mutating a newer machine-scoped sidebar cache.
    */
    pub(crate) remote_gxserver_presentation_stream_generation: u64,
    /*
    CDXC:AddProject 2026-06-24-19:35:
    Remote repository clone progress is runtime-only GPUI bookkeeping keyed by the modal request id and remote gxserver job id. Store no repository URLs, remote paths, folder names, branch names, stdout/stderr, daemon bodies, SSH targets, tokens, or prompts; Rust uses this map only to poll/cancel the daemon-owned job through the live tunnel.
    */
    /*
    CDXC:RemoteMachines 2026-08-06:
    Remote attach focus state maps the bounded saved-machine/project/session
    identity to the GPUI terminal tab that owns the process-local SSH attach.
    Only that canonical identity and shell tab id cross the shell-state boundary
    so restored tabs reconcile one-to-one; SSH targets, tokens, remote paths,
    command text, titles, project/session names, logs, and runtime payloads do
    not.
    */
    pub(crate) remote_attach_sessions: HashMap<GpuiRemoteAttachSessionKey, TerminalSessionId>,
    /*
    CDXC:Workarea 2026-08-07:
    Project keys (local or machine-scoped remote) whose restored-from-disk
    Agents workspace has not yet run its one-shot resume pass. The first
    authoritative sidebar snapshot for such a project wakes the sleeping
    sessions its rendered panes actively surface, so reopening the app (or
    revisiting a restored project) resumes what the user was looking at
    instead of showing dead placeholders until a click. Consuming the key
    makes every later sleep a user decision this pass must not override.
    */
    pub(crate) startup_restore_wake_pending: HashSet<String>,
    pub(crate) remote_attach_requests:
        crate::app::remote_conn::attach_request::RemoteAttachRequests,
    // CDXC:Navigation 2026-08-07: last workarea + split ratio per canonical
    // workspace project key. See GpuiProjectViewState.
    pub(crate) project_view_states_by_project: HashMap<String, GpuiProjectViewState>,
    /// CDXC:Workarea 2026-09-20 WHY:
    /// The active project's tab strip, in the user's order. `active_mode` names which of these tabs
    /// the panel shows; an empty list and `TitlebarMode::Agents` are the same statement, that the
    /// panel is closed. Swapped with the rest of the project's view state on a project switch.
    pub(crate) open_views: Vec<TitlebarMode>,
    /// A restored project and its saved view, when the restore could not show that view: the scope
    /// it was judged by may still have been the previous project's, since a session row can swap the
    /// workspace before the project context and the sidebar HUD arrive. A launch picks up one a quit
    /// left unsettled (`GpuiShellLayoutState::unsettled_project_view_restore`).
    /// `finish_project_view_restore` settles it once both describe this project.
    pub(crate) pending_project_view_restore: Option<PendingProjectViewRestore>,
    /// Whether the open view has the whole workarea, with the sessions column folded away. Only ever
    /// true while a view is open; `agents_workspace_visible()` is the one reader that matters.
    pub(crate) view_panel_maximized: bool,
    /// CDXC:Workarea 2026-09-20 DECISION:
    /// User (screen 02): the panel toggle on a project with no tabs opens the panel onto a picker of
    /// every view it could show, instead of guessing one. The panel is open and `active_mode` is
    /// still `Agents`, which is the one state where those two disagree.
    pub(crate) view_panel_picker_open: bool,
    /// Claude is on in this window, with the layout to put back when it goes off
    /// (`app/claude_web/takeover.rs`).
    pub(crate) claude_takeover: Option<crate::app::claude_web::ClaudeTakeover>,
    /// Which of Gx Air and Gx Max this window shows (app/gx_air/).
    pub(crate) gx_air: crate::app::gx_air::GxAir,
    /// The strip of chats this window shows instead of its work area (app/islands/).
    pub(crate) islands: crate::app::islands::Islands,
    /// The Agents Hub the rail's takeover draws in the sessions column, made the first time it shows
    /// (agents_hub_modal_lifecycle.rs `agents_hub_takeover_view`).
    pub(crate) agents_hub_takeover: Option<Entity<crate::app::window::GpuiAgentsHubModalWindow>>,
    /// Usage while the rail's Usage takeover is on, made the first time it shows
    /// (app/window/usage_window/ `usage_takeover_view`).
    pub(crate) usage_takeover: Option<Entity<crate::app::window::usage_window::UsageWindowRoot>>,
    /// The Storage page while its takeover is on (app/native_storage/ `storage_takeover_view`).
    pub(crate) inbox_takeover: Option<Entity<crate::app::native_inbox::InboxPage>>,
    pub(crate) storage_takeover: Option<Entity<crate::app::native_storage::StoragePage>>,
    /// The Achievements page while its takeover is on (app/native_achievements/).
    pub(crate) achievements_takeover:
        Option<Entity<crate::app::native_achievements::AchievementsPage>>,
    /// The Live pages place while its takeover is on (app/native_live_pages/).
    pub(crate) live_pages_takeover: Option<Entity<crate::app::native_live_pages::LivePagesPage>>,
    /// One-shot startup restore of whatever Live page or Inbox card was open in front when Ghostex
    /// last closed (app/reopen_open_reading.rs).
    #[cfg(not(ghostex_web))]
    pub(crate) pending_open_reading_restore:
        Option<crate::app::reopen_open_reading::PendingReadingRestore>,
    /// Deferred Inbox item UI restore (scroll, reply text, ticks, full-page mode) when Classic
    /// mode's `inbox_takeover` has not been created yet on cold startup.
    #[cfg(not(ghostex_web))]
    pub(crate) pending_inbox_run_ui_restore:
        Option<crate::app::native_inbox::PendingInboxRunUiRestore>,
    /// The Library while its takeover is on (app/native_library/ `library_takeover_view`).
    pub(crate) library_takeover: Option<Entity<crate::app::native_library::LibraryPage>>,
    /// Where the rail's buttons were painted (app/sidebar_rail/).
    pub(crate) sidebar_rail: crate::app::sidebar_rail::SidebarRailState,
    /// The cards of `Open a view` in the view panel (render/view_picker.rs).
    pub(crate) view_picker_cards: std::rc::Rc<crate::app::render::view_picker::ViewPickerCards>,
    /// Where a tab being dragged along the view panel's strip would land, as an index into the
    /// drawn row.
    pub(crate) view_strip_drop_index: Option<usize>,
    /// The same for a page being dragged along the Browser's page row
    /// (`render/browser_page_tabs.rs`).
    pub(crate) browser_page_row_drop_index: Option<usize>,
    /// The drawn order of the strip's tabs and which are pinned. See `GpuiViewStripLayout`.
    pub(crate) view_strip_layout: GpuiViewStripLayout,
    /// The active project's extra Code windows (`app/workarea/code_windows.rs`). Swapped with the
    /// rest of the project's view state on a project switch.
    pub(crate) code_windows: CodeWindows,
    /// `codeServerNewWindowsAsTabs` as the Code pages were last built for
    /// (`apply_code_windows_setting`).
    pub(crate) code_windows_setting_on: bool,
    pub(crate) next_code_window_id: u64,
    pub(crate) code_window_handoff: Option<CodeWindowHandoff>,
    pub(crate) next_code_window_handoff_generation: u64,
    /// `docsOpenFilesAsTabs`: Files draws its open files as a tab row above the document
    /// (`native_docs/open_file_tabs.rs`) instead of the files sidebar's Open Files list.
    pub(crate) docs_open_files_as_tabs: bool,
    /// `browserPagesInViewRow`: the strip shows one Browser tab and the Browser draws its pages
    /// in a row of their own (`render/browser_page_tabs.rs`).
    pub(crate) browser_pages_in_view_row: bool,
    /// The view the active project last had open, so closing the panel and reopening it comes back
    /// to the same view. Swapped with the rest of the project's view state on a project switch.
    pub(crate) last_open_view_mode: Option<TitlebarMode>,
    // CDXC:Workarea 2026-09-12: app-wide Agents and Wide pane layouts. See GpuiViewPaneLayouts.
    pub(crate) view_pane_layouts: GpuiViewPaneLayouts,
    pub(crate) sidebar_visibility_memory: GpuiSidebarVisibilityMemory,
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    pub(crate) remote_attach_askpass_scripts:
        HashMap<GpuiRemoteAttachSessionKey, GpuiRemoteAskpassScript>,
    /*
    CDXC:CodeEditor 2026-06-24-23:17:
    GPUI Source uses a runtime-only code-server owner equivalent to macOS's shared editor process. It may hold the owned Child and current in-memory folder URL target while the app runs, but it must not persist paths, URLs, command text, stdout/stderr, tokens, page titles, or project names into shell state or support logs.

    CDXC:Workarea 2026-06-29-00:02:
    Source readiness is represented by this direct code-server runtime owner, not by a parallel sidebar proof store. Kanban, Automate, and Manage readiness likewise derives from current project URL gates and owned CEF surfaces instead of stored readiness messages.
    */
    pub(crate) source_code_server_runtime: SourceCodeServerRuntimeOwner,
    pub(crate) pending_source_file_open: Option<PendingSourceFileOpen>,
    /*
    CDXC:SessionChat 2026-08-03:
    A chat file link that routes to Docs parks its project-relative path here
    until the Manage surface exists and accepts the app-owned open script.
    In-memory only: the path is a private project fact and never reaches shell
    state or logs.
    */
    pub(crate) pending_docs_file_open: Option<String>,
    /// An agent reply waiting to open in the Docs review (JSON payload for
    /// `window.ghostexOpenDocsReview`), parked like `pending_docs_file_open`.
    pub(crate) pending_docs_review_open: Option<String>,
    /*
    CDXC:Workarea 2026-06-24-10:12:
    Source, Kanban, Automate, and Manage real CEF panes now have permanent app-owned runtime surface storage keyed by the safe workarea slot. The map owns Entity<CefSurface> plus the process-local direct runtime URL identity required to reject stale slot reuse; it must not store project names/paths, page titles, bridge payloads, file contents, tokens, cookies, shell text, or fallback navigation state, and creation is allowed only through a helper that receives a real runtime URL value.

    CDXC:Workarea 2026-06-28-17:09:
    Runtime surface ownership no longer keeps slot, URL-issuance, or owner-gate proof maps. The direct runtime URL gate is the only authority for retaining already-created project workarea CefSurface entities.

    CDXC:Workarea 2026-06-29-00:15:
    The map stores the current direct runtime URL identity only as process-local ownership metadata so Source/Kanban/Automate/Manage cannot reuse a valid-but-stale slot surface after active project changes. Do not persist, log, expose, or treat this as sidebar readiness proof.
    */
    pub(crate) project_workarea_runtime_cef_surfaces:
        HashMap<ProjectWorkareaCefSurfaceSlotKey, ProjectWorkareaRuntimeCefSurface>,
    /*
    CDXC:CefRuntime 2026-06-23-08:23:
    GPUI stores the last sidebar runtime settings snapshot it installed or sent so polling and Settings-save refreshes can no-op unchanged strict debug/beta plus saved-settings payloads and refresh their readers only when they change (since the CEF sidebar and its runtime were deleted, those readers are Rust: the store's HUD, remote reconnect, the workarea and code-server; see `refresh_sidebar_runtime_settings_if_changed`). Docs titlebar visibility and active-mode fallback use project-context availability instead of this settings snapshot.
    */
    pub(crate) sidebar_runtime_settings_snapshot: SidebarRuntimeSettingsSnapshot,
    pub(crate) system_color_scheme_is_light: bool,
    /*
    CDXC:ServerDaemon 2026-06-24-11:17:
    The GPUI sidebar gxserver bootstrap is runtime memory only and may contain the localhost base URL plus bearer token read through the existing gxserver token helper. Store only the last sidebar-sent snapshot for change detection; never persist it, log it, copy it to Browser/workarea/modal CEF clients, or derive optional project/session ids from paths, titles, shell placeholders, or fixtures.

    CDXC:ServerDaemon 2026-06-24-13:34:
    The sidebar's live active-project snapshot is now the GPUI-owned source for `initialActiveProjectId` when it carries an explicit gxserver project id. Do not use that project snapshot as a fallback source for focused or visible session ids; Worker 39 owns those separately only after real gxserver presentation session ids exist.

    CDXC:FocusRouting 2026-06-24-21:07:
    Focused and visible gxserver session ids are now a separate runtime-only GPUI state sourced only from React's gxserver presentation session ids or Rust's remote attach session references. Store raw local gxserver ids and machine-scoped remote ids only; never derive this state from terminal shell ids, titles, paths, project names, command text, logs, or persisted layout.
    */
    pub(crate) sidebar_gxserver_bootstrap: Option<SidebarGxserverBootstrap>,
    pub(crate) sidebar_gxserver_presentation_focus_state: GpuiGxserverPresentationFocusState,
    /*
    CDXC:FocusRouting 2026-06-26-06:08:
    Local sidebar session clicks need a runtime-only bridge from gxserver project/session identity to the GPUI Agents shell tab that owns the real attach process. Keep the latest focus key, map, pending attach set, and native tab lifecycle request ids process-local, prune them against the shell workspace, and store no titles, paths, commands, tokens, daemon bodies, terminal text, or persistent layout metadata here.

    CDXC:Workarea 2026-06-26-07:25:
    Mapped GPUI workspace tab Close is local-first: mutate the Rust shell immediately, then hand the close to the Rust store (gx_store/terminal_lifecycle/lifecycle_requests.rs) for best-effort gxserver cleanup (the sidebar runtime did this until 2026-09-25). Sleep/Wake still apply only from typed lifecycle results because their visible state depends on the backend transition. This mirrors macOS lifecycle ownership without logging or persisting project names, session titles, commands, paths, terminal content, or raw renderer payloads.

    CDXC:SessionTitles 2026-06-27-02:27:
    Mapped workspace rename uses this same runtime-only gxserver project/session to shell-tab map, then requires a currently mounted Running Agents Ghostty surface before sending `/rename <title>` and a real Return key. Do not store rename titles, raw renderer JSON, command text, paths, output, or fallback target choices here.
    */
    pub(crate) local_workspace_latest_focus_key: Option<GpuiLocalWorkspaceSessionKey>,
    pub(crate) local_workspace_session_mappings:
        HashMap<GpuiLocalWorkspaceSessionKey, TerminalSessionId>,
    pub(crate) local_workspace_attach_pending: HashSet<GpuiLocalWorkspaceSessionKey>,
    /// Pending attaches whose early chat (the `attachSessionMetadata` preview) has started, so a
    /// Chat intent armed while one runs starts it once (workspace_events.rs).
    pub(crate) local_workspace_attach_chat_previewed: HashSet<GpuiLocalWorkspaceSessionKey>,
    /// The terminals that could not be attached, by the card in their tab (start_failure_panes.rs).
    pub(crate) terminals_not_attached: HashMap<
        GpuiWorkspaceTerminalSessionKey,
        crate::app::native_chat::start_failure_card::StartFailurePane,
    >,
    /// Sessions whose attach gxserver refused because of their account (`accountUnavailable`),
    /// with the account id they were on then. See `local_workspace_attach_refused_still` in
    /// workspace_events.rs.
    pub(crate) local_workspace_attach_refused:
        HashMap<GpuiLocalWorkspaceSessionKey, Option<String>>,
    /*
    CDXC:SessionChat 2026-07-31:
    Session Chat view mode is a runtime-only per-shell-session flag plus a
    session-to-renderer binding. Keyed by shell TerminalSessionId because
    the binding follows a tab across pane drags. Hidden idle pages pass a
    fresh release probe before their renderer can serve another session.
    Local chat surfaces
    use the local gxserver bootstrap; remote attach chat surfaces use the
    already-owned localhost SSH tunnel for that machine.

    CDXC:SessionChat 2026-07-31:
    The set of chat-mode session ids IS persisted (bare shell session ids in
    shell-state JSON, `agentsChatModeSessions`) so each session reopens in its
    last-used view after an app restart. The CEF surfaces stay runtime-only.
    */
    pub(crate) agents_chat_mode_sessions: HashSet<TerminalSessionId>,
    /*
    CDXC:AgentScreenDetection 2026-10-06 WHY:
    Chat View admission is normally earned by a bound conversation (the agent's
    hook reporting its session id), but an agent that dies before ever reporting
    can never earn it, and its chat has exactly one thing to show: the terminal
    notice saying it died. A blocked Chat View toggle probes the session once and
    fills this set when that read carries a notice, so every dead-agent session
    opens in chat instead of telling the user to install hooks. Runtime-only.
    */
    pub(crate) agents_chat_notice_admitted_sessions: HashSet<TerminalSessionId>,
    /// Sessions with a notice-admission probe in flight, so a double click on
    /// the blocked Chat View toggle pays one probe. Runtime-only.
    pub(crate) agents_chat_notice_probe_in_flight: HashSet<TerminalSessionId>,
    /// Sessions of the current project that have rendered the terminal agent
    /// action bar. While a running session's bar data lags a switch, its bar
    /// height stays reserved so the terminal body keeps its row count
    /// (`render_terminal_agent_action_bar`). Runtime-only; cleared on project
    /// switch, because session ids are project-local.
    pub(crate) terminal_agent_bar_sessions: HashSet<TerminalSessionId>,
    /// The one terminal agent action bar whose "More actions" menu is open, by
    /// shell session id. Runtime-only, and single-valued because opening a
    /// second bar's menu closes the first, exactly like the chat composer's
    /// dropdown.
    pub(crate) agents_terminal_action_bar_menu_session: Option<TerminalSessionId>,
    /// The open ⋯ menu's "Switch Account" flyout is showing. Reset whenever
    /// the menu itself closes or moves to another session.
    pub(crate) agents_terminal_action_bar_account_submenu_open: bool,
    /// The terminal bar's dictation, made the first time the reader presses its Dictate button.
    pub(crate) terminal_dictation:
        Option<crate::app::render::terminal_agent_action_bar::TerminalDictation>,
    /// The Dictate hotkey's press waiting for its release (tap or hold).
    pub(crate) dictate_hotkey: crate::app::voice_agent::dictate_hotkey::DictateHotkey,
    /// The manager voice agent's conversation and its panel (the header's Voice button).
    pub(crate) voice_agent: crate::app::voice_agent::VoiceAgent,
    /// Freefall mode while the rail's Freefall button has it on, and its panel.
    pub(crate) freefall: crate::app::freefall::Freefall,
    /// A Claude or Codex session's flyout rows while that flyout is open: the sidebar session id
    /// the accounts were asked for, and the rows gx-core's `sessionAccounts` page last published
    /// (`gx_store/sidebar_accounts.rs`), the same rows the sidebar row's Switch Account shows.
    pub(crate) agents_terminal_action_bar_account_page: Option<(String, Vec<serde_json::Value>)>,
    /// The ⋯ menu's Skills flyout while it is open: its rows, a loading row until gxserver's
    /// skill read answers (`render/terminal_agent_action_bar/skills_flyout.rs`).
    pub(crate) agents_terminal_action_bar_skills: Option<Vec<serde_json::Value>>,
    /// The ⋯ menu's last painted bounds and the window width then, which decide the side its
    /// flyout opens on and which presses are inside the menu.
    pub(crate) agents_terminal_action_bar_menu_measure:
        super::render::terminal_agent_action_bar::TerminalBarMenuMeasure,
    /// Sessions whose current compatibility state has already been considered
    /// for the saved automatic Chat preference, together with the effective
    /// Default Agent View each one was considered under. These observations
    /// survive temporary eligibility gaps and park with their project until
    /// the shell session is removed. A session is swept again when its
    /// effective value changes, whether the user flipped the global
    /// preference or only this agent's per-agent override.
    pub(crate) agents_chat_auto_switch_observed_sessions:
        HashMap<TerminalSessionId, GpuiPreferredAgentInterface>,
    /// One-shot Chat launch requests waiting for a shell-session mapping. The
    /// mapped session enters Chat mode before any terminal focus handoff.
    pub(crate) pending_agents_chat_launch_intents: HashSet<GpuiWorkspaceTerminalSessionKey>,
    /// The launch intents above that were armed without a view: they open Chat only when the
    /// agent gxserver names for the session prefers it (`arm_default_view_chat_launch_intent`).
    pub(crate) pending_agents_chat_launch_follow_view: HashSet<GpuiWorkspaceTerminalSessionKey>,
    /// CDXC:Navigation 2026-09-11 WHY:
    /// Remote session opens travel as a native project-path action and finish
    /// asynchronously through several attach helpers with many callers, so the
    /// keep-view intent of `GpuiSidebarWorkspaceTerminalFocusMessage.keep_view`
    /// is parked here per remote key, like the Chat launch intent above, and
    /// consumed by the helper that would otherwise switch to Agents.
    pub(crate) pending_keep_view_remote_focus: HashSet<GpuiRemoteAttachSessionKey>,
    pub(crate) agents_chat_page_states: HashMap<TerminalSessionId, SessionChatPageState>,
    pub(crate) session_chat_diagnostics: super::session_chat_diagnostics::SessionChatDiagnostics,
    pub(crate) agents_chat_prewarm_scheduled: bool,
    /// Sessions whose chat is in a visible pane, as of the last chat surface reconcile.
    pub(crate) native_chat_visible_sessions: HashSet<TerminalSessionId>,
    /// Runtime generations whose document is paused because their view is hidden.
    pub(crate) session_chat_paused_generations: HashSet<u64>,
    pub(crate) native_chat_pool_pass_scheduled: bool,
    /// Tabs opened by project-header agent launches that are still waiting for their created session.
    pub(crate) agent_launch_placeholders:
        std::collections::VecDeque<super::sidebar_agent_launch_placeholder::AgentLaunchPlaceholder>,
    /// Launcher-opened chats still empty; closed once the user leaves them (new_agent_session.rs).
    pub(crate) untouched_agent_chats: Vec<super::new_agent_session::UntouchedAgentChat>,
    pub(crate) agents_chat_reconcile_scheduled: bool,
    pub(crate) native_chat_views:
        HashMap<TerminalSessionId, Entity<super::native_chat::state::NativeChatView>>,
    /// Session whose ask details panel (the named ask's, else the first open one's) should open once
    /// its chat view is visible after clicking a notification or an Inbox row
    /// (`session_chat_surfaces.rs`).
    pub(crate) pending_notification_ask_session:
        Option<(String, Option<String>, web_time::Instant)>,
    /// Session and query whose chat Find bar should open once its chat view is visible after
    /// picking a chat-text search result (`session_chat_surfaces.rs`).
    pub(crate) pending_chat_search: Option<(
        String,
        crate::app::session_chat_surfaces::ChatSearchJump,
        web_time::Instant,
    )>,
    /// The header's Session details button (session_chat/session_details.rs).
    pub(crate) session_details: super::session_chat::session_details::SessionDetailsSwitch,
    /// The header's ⋯ menu for this window (render/workarea_header/header_pins.rs).
    pub(crate) header_pins: super::render::workarea_header::header_pins::HeaderPinsState,
    /// Long jobs that outlive their dialog, behind the header's jobs button (background_jobs/).
    pub(crate) background_jobs: super::background_jobs::BackgroundJobs,
    /// The gxserver endpoint each machine's chat socket was last given.
    pub(crate) session_chat_broker_endpoints: HashMap<String, (String, String)>,
    pub(crate) session_chat_presentations:
        Vec<(GpuiWorkspaceTerminalSessionKey, serde_json::Value)>,
    pub(crate) account_switch_progress:
        HashMap<GpuiWorkspaceTerminalSessionKey, SessionAccountSwitchProgress>,
    /// Chat surfaces whose page-side composer bridge has registered.
    pub(crate) session_chat_composer_ready_sessions: HashSet<TerminalSessionId>,
    /// Last composer-content report per chat page: `true` = the page said its
    /// composer is empty, `false` = it holds draft text or attached images.
    /// Reported by the page on composer mount, on every empty↔non-empty
    /// transition, and re-asserted on composer blur (which fires when the
    /// surface is hidden). RAM eviction requires an explicit `true`: a missing
    /// entry means the state is unknown (report lost or page never loaded) and
    /// unknown must never read as "empty" to a pass that destroys pages.
    pub(crate) session_chat_composer_empty_reports: HashMap<TerminalSessionId, bool>,
    /// Text waiting for a chat box that cannot take it yet (`hold_for_session_chat_composer`).
    ///
    /// CDXC:Drafts 2026-12-05 WHY:
    /// Keyed by the chat's computer, project and session, never its `TerminalSessionId`: that number restarts in every project, and text can arrive after a project switch (a launch draft gxserver hands over while the user moves to another project), so a number key put it into the other project's chat with the same number. Being keyed this way it also needs no parking with its project.
    pub(crate) pending_session_chat_composer_insert:
        HashMap<GpuiWorkspaceTerminalSessionKey, String>,
    /// What a chat starts with, waiting for its box the same way.
    pub(crate) session_chat_openings: HashMap<
        GpuiWorkspaceTerminalSessionKey,
        crate::app::session_chat::drafts_and_attachments::ChatOpening,
    >,
    /// Keystrokes typed right after switching to a chat while its view was still mounting,
    /// drained in order into the composer once it exists.
    pub(crate) pending_session_chat_typed_keys: HashMap<
        TerminalSessionId,
        (
            std::time::Instant,
            Vec<crate::app::native_chat::state::PendingChatTypedKey>,
        ),
    >,
    /// The Storybook page whose page bridge Annotate's Send is heard on (`app/storybook.rs`).
    pub(crate) storybook_annotation_bridges: Vec<gpui::WeakEntity<CefSurface>>,
    /// Chat-to-terminal drafts waiting for the exact terminal owner to remount.
    /// Each entry names the Saved Prompts row that holds the same text, so
    /// dropping the entry (teardown, a session that never comes back) leaves a
    /// recoverable copy behind instead of destroying the draft.
    pub(crate) pending_session_terminal_composer_insert:
        HashMap<TerminalSessionId, crate::app::session_chat::GpuiSessionChatDraftHandoff>,
    pub(crate) pending_session_chat_draft_handoffs: HashSet<TerminalSessionId>,
    pub(crate) session_chat_draft_capture_in_flight: HashSet<TerminalSessionId>,
    pub(crate) pending_session_chat_received_drafts: HashMap<TerminalSessionId, serde_json::Value>,
    pub(crate) local_workspace_lifecycle_requests: HashMap<u64, GpuiLocalWorkspaceLifecycleRequest>,
    pub(crate) next_local_workspace_lifecycle_request_id: u64,
    /*
    CDXC:StatusPet 2026-06-26-04:38:
    Status indicator bridge state is runtime-only GPUI presentation input from the sidebar CEF surface. Store only parsed bounded counts, booleans, size ids, project/session ids, order, and short titles; do not persist it, log raw JSON, or use it as authority for filesystem, command, URL, token, terminal-content, or renderer side effects.

    CDXC:StatusPet 2026-06-26-05:42:
    The compact GPUI menu-bar badge must be driven from this already parsed Rust status state, not from a renderer-owned menu-bar bridge.

    CDXC:StatusPet 2026-06-26-06:05:
    The primary-click Running Agents dropdown shares this state. Only counts, hide booleans, and bounded dropdown project/session ids/titles/status/order/timestamps may cross to AppKit; focus routing stays in fixed Rust/sidebar callbacks.

    CDXC:Notifications 2026-06-26-06:56:
    GPUI macOS attention banners are derived only from this sanitized status snapshot on attention transition edges. Keep first-snapshot replay suppression, per-session/global rate state, and notification click routing in runtime memory only; never persist or log titles, ids, paths, URLs, commands, stdout/stderr, settings JSON, tokens, raw payloads, or terminal content.
    2026-09-11: the persisted notification history is gxserver's notification feed (`notification_feed_state` above is a cached copy of it); this banner path still keeps nothing.
    */
    pub(crate) sidebar_global_actions: Vec<GpuiSidebarGlobalActionState>,
    pub(crate) tab_strip_built_in_buttons: shared_settings::SharedTabStripBuiltInButtons,
    pub(crate) sidebar_session_status_indicators: GpuiSidebarSessionStatusIndicatorsState,
    pub(crate) sidebar_session_status_indicators_snapshot_seen: bool,
    pub(crate) session_attention_notification_rate_limiter:
        GpuiSessionAttentionNotificationRateLimiter,
    /// The last command-tab summary `refresh_sidebar_command_pane_sessions_if_changed` saw, so it
    /// reports only real changes.
    pub(crate) sidebar_command_pane_sessions_snapshot: String,
    /*
    Agents Delayed Send sidebar chrome crosses CEF as a sanitized list of
    combined project/session ids plus timer deadlines, labels, and remaining
    milliseconds. Cache only that display projection for bridge dedupe; never
    include terminal text, commands, paths, titles, agent prompts, or output.
    */
    pub(crate) sidebar_agents_delayed_sends_snapshot: String,
    /// The sidebar page's last-used launcher agent id, published over the native host bridge for the native New Thread picker.
    pub(crate) sidebar_primary_agent_launcher_id: Option<String>,
    /// The setup of dictation with Hex and its dialog; see app/hex_setup.rs.
    pub(crate) hex_setup: crate::app::hex_setup::HexSetup,
    /// The open native GPUI app modal, if any; see app/native_app_modal_lifecycle.rs.
    pub(crate) native_app_modal: Option<NativeAppModal>,
    /// The open app modal drawn inside this window instead, if any; see
    /// app/in_window_modal_lifecycle.rs. Never open together with `native_app_modal`.
    pub(crate) in_window_modal: Option<crate::app::in_window_modal_lifecycle::OpenInWindowModal>,
    /// One that opens as soon as this window is at hand; it counts as open.
    pub(crate) in_window_modal_opening: Option<GpuiAppModalKind>,
    /// The Settings window, in a slot of its own: opening another modal never closes it
    /// (CDXC:Settings 2026-12-05 in app/window/settings_modal/shell.rs).
    pub(crate) settings_window: Option<NativeAppModal>,
    /// Ghostex pages put aside, still running, oldest first; see app/visual_page_hidden.rs.
    pub(crate) hidden_visual_pages: Vec<crate::app::visual_page_hidden::HiddenVisualPage>,
    /// The native Automate view, created the first time the view panel shows Automate; see app/native_automate/.
    pub(crate) native_automate: Option<Entity<crate::app::native_automate::NativeAutomateView>>,
    /// The Changes view (app/native_changes/), made the first time it is drawn.
    pub(crate) native_changes: Option<Entity<crate::app::native_changes::ChangesView>>,
    /// The chat views of the view panel's side chat tabs (app/side_chat_panel/), by tab.
    pub(crate) side_panel_chats: HashMap<SideChatTabId, crate::app::side_chat_panel::SidePanelChat>,
    /// What an entry point asked the Changes view to show when it next draws.
    pub(crate) native_changes_preset: Option<crate::app::native_changes::ChangesPreset>,
    /// The Bot automations feed page, cached like Automate's (`app/native_bot_feed/host.rs`).
    pub(crate) native_bot_feed: Option<Entity<crate::app::native_bot_feed::NativeBotFeedView>>,
    /// The Work page's pending ticket open (`app/work_view/host.rs`).
    pub(crate) work_view: crate::app::work_view::WorkViewState,
    /// Cached local accounts list for Claude Cloud controls and account menus.
    pub(crate) new_thread_picker_accounts: Option<serde_json::Value>,
    /// Cached sidebar HUD agent buttons for instant one-click session drafts and dialogs.
    pub(crate) new_thread_picker_agents: Option<Vec<serde_json::Value>>,
    pub(crate) new_thread_picker_agents_refresh_in_flight: bool,
    /*
    CDXC:DelayedSend 2026-06-25-15:11:
    GPUI Delayed Send timers for command-pane terminals are runtime-owned session timers. Store only shell session ids, UTC deadlines, and cancellation generations in memory; persist only the bounded restart checkpoint described below.

    CDXC:DelayedSend 2026-06-25-16:41:
    The runtime map remains process-owned, but shell persistence may snapshot the UTC deadline plus remaining milliseconds for restart re-arm parity with macOS. Never expand that snapshot to command text, terminal content, titles, paths, runtime ids, stdout/stderr, or countdown labels.
    */
    pub(crate) command_delayed_send_timers: HashMap<CommandSessionId, GpuiCommandDelayedSendTimer>,
    pub(crate) command_delayed_send_generation: u64,
    pub(crate) command_delayed_send_countdown_ticker_active: bool,
    pub(crate) command_delayed_send_persistence_ticker_active: bool,
    /*
    CDXC:CommandPane 2026-07-04:
    Command-pane GPUI-engine terminals are local shell tabs only until their
    gxserver command-surface session has been created and attached. Keep the
    real daemon project/session identity beside the command tab id so launch
    payloads, OSC state, close cleanup, and Phase 2 restore can use the
    daemon-owned zmx session without persisting project paths, command text, or
    attach commands.
    */
    pub(crate) command_gxserver_session_mappings:
        HashMap<CommandSessionId, GpuiLocalWorkspaceSessionKey>,
    pub(crate) command_gxserver_attach_pending: HashSet<CommandSessionId>,
    /*
    CDXC:RemoteMachines 2026-08-29:
    The command-tab-scoped mirror of `command_gxserver_session_mappings` for
    remote Action tabs. It exists for the same reason the local map does: a tab
    close removes the session from the command model *before* the close cleanup
    runs, so the identity needed to close the owning session has to survive
    outside the model. Rebuilt from the incoming pane on a per-project swap,
    exactly like the local map.
    */
    pub(crate) command_remote_action_sessions:
        HashMap<CommandSessionId, GpuiRemoteAttachSessionReference>,
    /*
    CDXC:RemoteMachines 2026-08-29:
    A remote Action tab spawns its own ssh, so it owns the saved-password
    askpass helper for the lifetime of that terminal — the command-pane
    equivalent of `remote_attach_askpass_scripts`. Dropping the handle deletes
    the temp script and stops its password server, so it must outlive the
    terminal and no longer.
    */
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    pub(crate) command_remote_attach_askpass_scripts:
        HashMap<CommandSessionId, GpuiRemoteAskpassScript>,
    pub(crate) pending_command_gxserver_cleanup: HashSet<GpuiLocalWorkspaceSessionKey>,
    pub(crate) command_gxserver_cleanup_in_flight: HashSet<GpuiLocalWorkspaceSessionKey>,
    /*
    CDXC:Workarea 2026-08-01:
    Agents shell sessions that were just dragged out of the command pane and
    whose gxserver row has not finished moving from the `commands` surface to
    `workspace`. Sidebar-driven tab reconciliation deletes Agents sessions that
    are absent from the sidebar projection, and a `commands`-surface row is
    absent by definition, so these ids are held out of that prune until the
    daemon confirms the move. Runtime-only: never persisted, and cleared on
    success or after the bounded retry budget so a stuck update cannot pin a
    session out of reconciliation forever.
    */
    pub(crate) agents_sessions_pending_surface_transfer: HashSet<TerminalSessionId>,
    /*
    CDXC:Sessions 2026-06-25-15:24:
    Command Close After Done deadlines are runtime-only countdowns derived from armed command sessions that are currently done. Store only command session ids, deadlines, and cancellation generations here; the persisted shell state carries only the safe armed boolean.
    */
    pub(crate) command_close_after_done_timers:
        HashMap<CommandSessionId, GpuiCommandCloseAfterDoneTimer>,
    pub(crate) command_close_after_done_generation: u64,
    pub(crate) command_close_after_done_countdown_ticker_active: bool,
    /*
    CDXC:AgentProviders 2026-06-24-12:14:
    Startup and Settings-open hydration may both ask local gxserver for canonical agent policy. Keep only a runtime in-flight guard here so a missing daemon row is not seeded twice concurrently; the persisted values still live only in gxserver plus the central shared Settings render cache.
    */
    pub(crate) gxserver_agent_settings_reconciliation_in_flight: bool,
    /// A lower permission level is being sent again (modals/settings_save.rs).
    pub(crate) gxserver_unsent_level_retrying: bool,
    pub(crate) workspace_drop_feedback: Option<WorkspaceDropFeedback>,
    pub(crate) command_drop_feedback: Option<CommandPaneDropFeedback>,
    pub(crate) workspace_tab_drag_active: bool,
    pub(crate) command_tab_drag_active: bool,
    pub(crate) pending_command_tab_click: Option<CommandPanePendingTabClick>,
    pub(crate) browser_tab_drop_feedback: Option<BrowserDropFeedback>,
    pub(crate) browser_tab_drag_active: bool,
    pub(crate) workspace_leaf_layout_bounds: HashMap<WorkspacePaneId, Bounds<Pixels>>,
    pub(crate) browser_leaf_layout_bounds: HashMap<BrowserPaneId, Bounds<Pixels>>,
    pub(crate) command_group_layout_bounds: HashMap<CommandPaneGroupId, Bounds<Pixels>>,
    pub(crate) command_group_minimize_tooltip_visible: HashMap<CommandPaneGroupId, bool>,
    pub(crate) command_pane_layout_bounds: Option<Bounds<Pixels>>,
    pub(crate) project_editor_surface_layout_bounds: Option<ProjectEditorFocusBounds>,
    pub(crate) agents_terminal_mount_slot_bounds:
        HashMap<AgentsTerminalBodyMountSlotId, Bounds<Pixels>>,
    pub(crate) command_terminal_mount_slot_bounds:
        HashMap<CommandTerminalBodyMountSlotId, Bounds<Pixels>>,
    /*
    CDXC:Zmx 2026-07-06:
    Runtime-only zmx conditional-refresh triggers mirroring macOS
    `scheduleZmxPersistenceTerminalRefreshAfterResize` and the focus-changed
    refresh path: a trailing-edge resize debounce generation and the last
    focused terminal slot identity. Both stay out of shell-state JSON and logs.
    */
    pub(crate) zmx_persistence_resize_refresh_generation: u64,
    pub(crate) zmx_persistence_last_focused_terminal_slot:
        Option<ZmxPersistenceFocusedTerminalSlot>,
    /*
    CDXC:Zmx 2026-07-11:
    The mount-slot bounds maps above are per-render measurement state and are
    cleared at every render start, so they cannot answer "was this slot
    already surfaced with these bounds?". Using them for that (as the bounds
    hooks originally did) made every frame look like a first surfacing: one
    zmx refresh-if-stale subprocess per visible terminal slot per frame, and
    a dead resize-debounce branch. These sibling maps persist across renders
    for exactly that question; they are pruned at render start against the
    currently rendered slots so a slot that leaves and returns still gets its
    surfaced refresh. Runtime-only, never serialized or logged.
    */
    pub(crate) cef_context_initialization_waiting: bool,
    pub(crate) cef_runtime_requested: bool,
    pub(crate) app_modal_open_deferred_for_cef:
        Option<crate::app::cef_deferred_startup::GpuiAppModalOpenDeferredForCef>,
    pub(crate) agents_terminal_zmx_refresh_recorded_bounds:
        HashMap<AgentsTerminalBodyMountSlotId, Bounds<Pixels>>,
    pub(crate) command_terminal_zmx_refresh_recorded_bounds:
        HashMap<CommandTerminalBodyMountSlotId, Bounds<Pixels>>,
    /*
    CDXC:Terminal 2026-06-23-10:45:
    Terminal IME/preedit ownership uses one app-level GPUI focus handle that is focused only through mounted terminal body focus paths. The text-service state may remember only runtime slot identity and sanitized UTF-16 marked ranges, never raw typed text, preedit text, terminal content, paths, commands, output, URLs, titles, tokens, cookies, or secrets.
    */
    pub(crate) terminal_text_focus_handle: FocusHandle,
    pub(crate) terminal_text_marked_range: Option<TerminalTextMarkedRange>,
    /// The one outstanding keyboard handoff; see keyboard_owner.rs.
    /// Session and command creation, wake, and chat launch paths become type-ready through it: the request waits until the terminal surface or chat composer actually exists, then focuses it once.
    pub(crate) pending_keyboard_handoff: Option<PendingKeyboardHandoff>,
    /// When the last keyboard handoff was asked for: the focus log reports how long a switched-to chat took to take the keyboard, and how keys typed in that window were routed.
    pub(crate) keyboard_handoff_requested_at: Option<std::time::Instant>,
    /// True while the pending handoff is the one a closing modal asked for, or one that waited for a menu to close, which yields to a text field the user focused in the meantime.
    pub(crate) pending_keyboard_handoff_returns_from_modal: bool,
    /// The pending handoff was asked for while a dialog was already open.
    pub(crate) pending_keyboard_handoff_over_dialog: bool,
    /// An agent's `--show` request is being pressed by the app: the keyboard stays where it is
    /// (CDXC:SwitchRequests 2026-12-31).
    pub(crate) agent_show_press: bool,
    /// The composited terminal the keyboard router currently treats as owner, with the native root it was claimed on, so a terminal that stops rendering can be released.
    pub(crate) composited_terminal_keyboard_owner: Option<(usize, GpuiEngineTerminalEventTarget)>,
    pub(crate) agents_terminal_startup_body_slot_geometries:
        HashMap<AgentsTerminalStartupBodySlotId, AgentsTerminalStartupBodyGeometry>,
    pub(crate) agents_terminal_runtime_sessions: AgentsTerminalRuntimeSessionRegistry,
    pub(crate) agents_terminal_startup_coordinator: AgentsTerminalStartupCoordinator,
    pub(crate) agents_terminal_startup_launch_payload_source:
        AgentsTerminalStartupLaunchPayloadSource,
    pub(crate) agents_terminal_launch_payload_source: AgentsTerminalLaunchPayloadSource,
    pub(crate) command_terminal_launch_payload_source: CommandTerminalLaunchPayloadSource,
    #[cfg(target_os = "macos")]
    pub(crate) terminal_close_confirm_dialog_key: Option<TerminalCloseConfirmDialogKey>,
    pub(crate) workspace_tab_scroll_handles: HashMap<WorkspacePaneId, ScrollHandle>,
    pub(crate) browser_tab_scroll_handles: HashMap<BrowserPaneId, ScrollHandle>,
    /// The view panel has exactly one tab strip, so it needs one handle rather than a map.
    pub(crate) view_tab_scroll_handle: ScrollHandle,
    /// How wide the tabs of each strip are.
    pub(crate) tab_strips: crate::app::helpers::TabStrips,
    /// The Code view's window tab row (`render/code_window_tabs.rs`).
    pub(crate) code_window_tab_scroll_handle: ScrollHandle,
    /// The Browser's page row, and the project, page and place it last scrolled to, so it scrolls
    /// again only when the shown page or its place changes (`render/browser_page_tabs.rs`).
    pub(crate) browser_page_tab_scroll_handle: ScrollHandle,
    pub(crate) browser_page_tab_revealed: Option<(Option<String>, BrowserTabId, usize)>,
    /// The Browser's page row takes the keyboard when a page tab is clicked, as Files' tab row does.
    pub(crate) browser_page_row_focus_handle: FocusHandle,
    pub(crate) command_tab_scroll_handles: HashMap<CommandPaneGroupId, ScrollHandle>,
    pub(crate) command_collapsed_tab_scroll_handle: ScrollHandle,
    pub(crate) workspace_split_layout_metrics: HashMap<WorkspaceSplitId, SplitResizeMetrics>,
    pub(crate) command_split_layout_metrics: HashMap<CommandPaneSplitId, SplitResizeMetrics>,
    pub(crate) browser_split_layout_metrics: HashMap<BrowserSplitId, SplitResizeMetrics>,
    pub(crate) workarea_split_layout_metrics: Option<SplitResizeMetrics>,
    pub(crate) workspace_split_drag: Option<WorkspaceSplitResizeDragState>,
    pub(crate) workspace_split_hovering: Option<WorkspaceSplitId>,
    pub(crate) workspace_split_hover_visible: Option<WorkspaceSplitId>,
    pub(crate) workspace_split_hover_epoch: u64,
    pub(crate) command_split_drag: Option<CommandPaneSplitResizeDragState>,
    pub(crate) browser_split_drag: Option<BrowserSplitResizeDragState>,
    pub(crate) workarea_split_drag: Option<WorkareaSplitResizeDragState>,
    pub(crate) workarea_split_divider_hovering: bool,
    pub(crate) workarea_split_divider_hover_visible: bool,
    pub(crate) workarea_split_divider_hover_epoch: u64,
    pub(crate) hovered_command_tab: Option<CommandPaneHoverTab>,
    pub(crate) hovered_browser_tab: Option<BrowserHoverTab>,
    pub(crate) command_resize_hovering: Option<CommandPaneResizeHoverTarget>,
    pub(crate) command_resize_hover_visible: Option<CommandPaneResizeHoverTarget>,
    pub(crate) command_resize_hover_epoch: u64,
    /// macOS Reduce Motion, read at launch and updated from the accessibility display-options notification.
    pub(crate) gpui_reduce_motion_enabled: bool,
    pub(crate) command_pane_side: GpuiCommandPaneSide,
    /// The width the sidebar is drawn at this frame: `sidebar_chosen_width`, held to what the window
    /// has room for. Set by the root render, by a divider drag and by the divider's reset only.
    pub(crate) sidebar_width: f32,
    /// The width the user picked by dragging the divider or resetting it. A window that gets too
    /// narrow for it never changes it, so it comes back when there is room again.
    pub(crate) sidebar_chosen_width: f32,
    pub(crate) sidebar_collapsed: bool,
    /// The docked sidebar is left out of this frame's layout because the window is too narrow for
    /// it beside the Agents column and an open view (`sync_sidebar_hidden_for_narrow_window`).
    /// Derived each render; never saved, and `sidebar_collapsed` (the user's setting) is untouched.
    pub(crate) sidebar_hidden_for_narrow_window: bool,
    /// The main window is in full screen, as of its last render (`window_controls_shown`, `window_controls_reserved`).
    pub(crate) main_window_fullscreen: bool,
    /// A Live page has the whole window, without the lights over it, as of the last render
    /// (native_inbox/in_window.rs).
    pub(crate) window_lights_away: bool,
    /// Whether the sidebar's account usage strip is showing. Hidden by default; the Commands row's chart button is what shows and hides it.
    pub(crate) sidebar_usage_visible: bool,
    pub(crate) sidebar_drag: Option<SidebarDragState>,
    pub(crate) sidebar_divider_hovering: bool,
    pub(crate) sidebar_divider_hover_visible: bool,
    pub(crate) sidebar_divider_hover_epoch: u64,
    pub(crate) app_modal_window: Option<WindowHandle<GpuiAppModalHostWindow>>,
    pub(crate) app_modal_window_id: Rc<Cell<Option<gpui::WindowId>>>,
    pub(crate) app_modal_open_attempt_id: u64,
    pub(crate) app_modal_gxserver_hydrate: Option<GpuiAppModalGxserverHydrate>,
    pub(crate) app_modal_gxserver_hydrate_refreshing: bool,
    pub(crate) app_modal_gxserver_hydrate_resend: GpuiAppModalHydrateResend,
    pub(crate) app_modal_command_return_focus_target: Option<CommandPaneAppModalReturnFocusTarget>,
    pub(crate) plugin_settings_action_progress:
        HashMap<&'static str, component_store::ComponentStoreProgressPhase>,
    pub(crate) plugin_settings_action_errors: HashMap<&'static str, String>,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    pub(crate) cef_component_install_generation: u64,
    /*
    CDXC:AppModal 2026-08-18:
    The last-known frame and display of the main workspace window, refreshed
    from this entity's render pass and main-window bounds observer. Child
    window placement must never read the ambient
    `&mut Window` of whatever context happens to deliver the toast: gpui
    resolves `WeakEntity::update_in` through `current_window_by_entity`, which
    points at the last window that drew after this entity was touched. Any
    child popup (titlebar dropdown, app modal, or the toast panel itself) can
    win that race, which put toasts on top of the wrong window and walked the
    stack up the screen one toast at a time.
    */
    pub(crate) main_window_bounds: Bounds<Pixels>,
    pub(crate) main_window_display_id: Option<gpui::DisplayId>,
    /// The toast stack drawn inside the main window above the chat's controls
    /// (window/toast/placement.rs).
    pub(crate) app_toast_view: Option<gpui::Entity<GpuiAppToastWindow>>,
    /// The toast stack drawn above the bottom of the sidebar, or beside the rail when the sidebar
    /// is hidden (native_sidebar/toasts.rs, window/toast/placement.rs).
    pub(crate) sidebar_toast_view: Option<gpui::Entity<GpuiAppToastWindow>>,
    /// Toast ids routed into `sidebar_toast_view` instead of the main chat-area stack.
    pub(crate) sidebar_toast_ids: HashSet<String>,
    /// How long the toasts stay, and whether the pointer holds them (window/toast/stay.rs).
    pub(crate) app_toast_times: crate::app::window::toast::ToastTimes,
    pub(crate) app_toasts: Vec<GpuiAppToast>,
    pub(crate) app_toast_epoch: u64,
    pub(crate) app_toast_id_counter: u64,
    /// Toasts with a button wait here, shown in the centred notice modal (notice_modal_host.rs).
    pub(crate) app_notices: crate::app::notice_modal_host::AppNotices,
    /// The 11.0.1 security notice was asked for this run (gx_store/security_notice.rs).
    pub(crate) security_upgrade_notice_checked: bool,
    /// The Linux Easy Connect helper notice was asked for this run, and whether its Reconnect
    /// opened Connect a device over it (easy_connect_helper_notice_lifecycle.rs).
    pub(crate) easy_connect_helper_notice:
        crate::app::easy_connect_helper_notice_lifecycle::HelperNoticeRun,
    /// The card "Pick your main computer" and what it waits for.
    pub(crate) main_card: crate::app::native_sidebar::device_checks::main_card::MainCard,
    /// The open security notice's Show code was clicked: its poll asks for the live pairing code.
    pub(crate) security_notice_code_shown: bool,
    /// The open security notice's Easy Connect computer pairings, by Settings > Devices id.
    pub(crate) security_notice_computer_pairing:
        Vec<(String, crate::app::window::NoticeComputerPairing)>,
    pub(crate) agents_terminal_runtime_osc_states:
        HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState>,
    pub(crate) command_terminal_runtime_osc_states:
        HashMap<AgentsTerminalRuntimeSessionId, GpuiTerminalRuntimeOscState>,
    /*
    CDXC:Terminal 2026-07-04:
    Runtime-only GPUI-engine terminal views keyed by shell session identity.
    On every OS, sessions are claimed exactly when their queued launch payload
    is consumed. Agents, command-pane, restored, and newly launched
    terminals render the composited TerminalElement in the same body slot.
    Records are never persisted.
    */
    pub(crate) agents_gpui_engine_terminals:
        HashMap<TerminalSessionId, terminal_gpui_engine::GpuiEngineTerminalRecord>,
    pub(crate) agents_terminal_chat_claims: HashMap<TerminalSessionId, GpuiTerminalChatClaimState>,
    /// Windows: the sessions whose terminal was shown most recently, newest first.
    pub(crate) agents_terminal_warm_viewers: std::collections::VecDeque<TerminalSessionId>,
    /// The grid the latest released Agents viewer was shown at: the spawn size of a viewer whose
    /// session has none of its own yet (`GpuiTerminalViewerRecipe::grid`).
    pub(crate) agents_terminal_last_shown_grid: Option<(u16, u16)>,
    /// Why an Agents tab's terminal could not start, shown on its "Terminal startup failed" card;
    /// runtime-only, cleared when a terminal starts for that tab.
    pub(crate) agents_terminal_spawn_failures: HashMap<TerminalSessionId, GpuiTerminalSpawnFailure>,
    pub(crate) terminal_viewer_reconcile_pending: bool,
    pub(crate) retiring_gpui_terminal_viewers:
        HashMap<GpuiTerminalViewerOwner, GpuiRetiringTerminalViewer>,
    pub(crate) agents_gpui_terminal_viewer_recipes:
        HashMap<TerminalSessionId, GpuiTerminalViewerRecipe>,
    pub(crate) command_gpui_terminal_viewer_recipes:
        HashMap<CommandSessionId, GpuiTerminalViewerRecipe>,
    pub(crate) command_gpui_engine_terminals:
        HashMap<CommandSessionId, terminal_gpui_engine::GpuiEngineTerminalRecord>,
    /// Last zmx visibility claim (visible/hidden plus the announced grid)
    /// per Agents engine terminal, so parked clients rest at the daemon's
    /// wide grid instead of pinning it narrow
    /// (CDXC:Terminal 2026-09-03). Runtime-only.
    pub(crate) agents_gpui_engine_terminal_zmx_visibility:
        HashMap<TerminalSessionId, GpuiEngineTerminalAnnouncedVisibility>,
    /// Pending close confirmations for GPUI-engine slots. Kept separate from
    /// the native Ghostty close-confirm state machines because engine
    /// liveness is checked at close-request time instead of via runtime
    /// close callbacks.
    pub(crate) agents_gpui_engine_close_confirms: HashSet<AgentsTerminalBodyMountSlotId>,
    pub(crate) command_gpui_engine_close_confirms: HashSet<CommandTerminalBodyMountSlotId>,
    pub(crate) pending_terminal_paste_confirmation: Option<PendingGpuiTerminalPasteConfirmation>,
    pub(crate) terminal_paste_confirmation_dialog_open: bool,
    /*
    CDXC:Diagnostics 2026-07-04-12:40:
    Runtime-only last-logged grid per live command engine terminal, so the
    gated `native.terminal.focus` diagnostic can record spawn and every
    applied cols/rows change without per-frame log spam. A command engine
    terminal whose grid stays at a degenerate size (for example rows == 1
    while the pinned panel is expanded) renders as a visually blank body, and
    this breadcrumb is the decisive signal separating "element never rendered"
    from "element rendered with a collapsed body rectangle". Never persisted;
    numeric ids and cell counts only.
    */
    pub(crate) command_gpui_engine_grid_log_states: HashMap<CommandSessionId, (u16, u16)>,
    pub(crate) terminal_search_inputs: HashMap<AgentsTerminalRuntimeSessionId, Entity<InputState>>,
    pub(crate) terminal_search_input_subscriptions:
        HashMap<AgentsTerminalRuntimeSessionId, gpui::Subscription>,
    pub(crate) terminal_search_focus_pending: Option<AgentsTerminalRuntimeSessionId>,
    /// Live Delayed Send timers for mounted Agents terminals. Shell state keeps
    /// only stable project/session identity plus a bounded remaining-time or
    /// status-trigger checkpoint; deadlines, generations, and mount owners stay
    /// process-local.
    pub(crate) agents_delayed_send_timers: HashMap<TerminalSessionId, GpuiCommandDelayedSendTimer>,
    pub(crate) agents_send_when_stopped_watchers:
        HashMap<TerminalSessionId, GpuiAgentsSendWhenStoppedWatcher>,
    pub(crate) agents_delayed_send_generation: u64,
    pub(crate) agents_delayed_send_countdown_ticker_active: bool,
    pub(crate) agents_delayed_send_persistence_ticker_active: bool,
    pub(crate) titlebar_dropdown_focus_handle: FocusHandle,
    /// Drawn on a zero-size child of the window body row, inside the root element that owns the app's `on_action`
    /// listeners, and never focused. A menu row whose opener's focus is no longer drawn dispatches
    /// from here (see `GpuiContextMenu::popup_menu_item`).
    pub(crate) root_action_focus_handle: FocusHandle,
    /// The terminal that last had the keyboard, for Focus Last Terminal.
    pub(crate) last_keyboard_terminal: Option<GpuiEngineTerminalEventTarget>,
    pub(crate) titlebar_dropdown_previous_focus_handle: Option<FocusHandle>,
    pub(crate) titlebar_popup_menu: Option<GpuiTitlebarPopupState>,
    pub(crate) context_menu: Option<crate::app::context_menu::GpuiContextMenu>,
    pub(crate) titlebar_popup_window: Option<WindowHandle<GpuiTitlebarPopupWindow>>,
    /// The page of another computer that was asked to open outside (open_outside_notice.rs).
    pub(crate) outside_ask: Option<crate::app::open_outside_notice::OutsideAsk>,
    pub(crate) outside_asks: u64,
    /// Pages being looked for from here (helpers/remote/outside_address.rs), with their computer.
    pub(crate) outside_looks: Vec<(String, String)>,
    /// The link of another computer that was asked to open outside (open_link_outside.rs).
    pub(crate) link_outside_ask: Option<crate::app::open_link_outside::LinkOutsideAsk>,
    /// Where each Browser pane's Open Externally is, and in which window.
    pub(crate) browser_outside_buttons:
        Rc<std::cell::RefCell<HashMap<BrowserPaneId, (gpui::WindowId, Bounds<Pixels>)>>>,
    /// The zoom and the bell an open Notifications dropdown was last fitted to
    /// (`fit_open_notifications_dropdown`).
    pub(crate) notifications_dropdown_fitted: Option<(f32, Bounds<Pixels>)>,
    /// A menu dropdown drawn inside the main window instead of `titlebar_popup_window`
    /// (titlebar/in_window_popup.rs).
    pub(crate) titlebar_popup_in_window:
        Option<crate::app::titlebar::in_window_popup::InWindowTitlebarPopup>,
    /// Machine targeted by an open Resources popup (`None` = this computer).
    pub(crate) resources_popup_machine_id: Option<String>,
    /// The top bar's update button, which anchors the Updates list (titlebar/updates_menu.rs).
    pub(crate) titlebar_update_button_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// A header dropdown asked to open before its trigger button had painted (a hotkey, a menu row
    /// or the first frame); the trigger's own prepaint opens it once its bounds exist.
    pub(crate) pending_titlebar_popup_open: Option<GpuiTitlebarPopupKind>,
    pub(crate) titlebar_extension_popup_generation: u64,
    pub(crate) titlebar_extension_popup: Option<GpuiTitlebarExtensionPopupState>,
    /// Sidebar extensions' `web` blocks: their pages (extensions/web_blocks.rs).
    pub(crate) extension_web_blocks: crate::app::extensions::ExtensionWebBlocks,
    pub(crate) agent_hook_status_request_in_flight: bool,
    /// A status walk asked for while one was running (`Some(None)` = every agent), run when it ends.
    pub(crate) agent_hook_status_request_queued: Option<Option<Vec<String>>>,
    pub(crate) native_sidebar: crate::app::native_sidebar::state::NativeSidebarState,
    /// The swipe or spin of the wheel under way (app/swipe_keys.rs).
    pub(crate) swipe_keys: crate::app::swipe_keys::SwipeKeys,
    /// The native Kanban board's state; see app/native_kanban/.
    /// The native Docs view's state; see app/native_docs/.
    pub(crate) native_docs: crate::app::native_docs::state::NativeDocsState,
    /// The built-in Canvas view's drawings and dialog (app/canvas/).
    pub(crate) canvas: crate::app::canvas::CanvasState,
    pub(crate) native_kanban: crate::app::native_kanban::state::NativeKanbanState,
    /// The session whose row was clicked, until it is in place; see app/row_open.rs.
    pub(crate) row_open: Option<(ghostex_gx_core::SessionKey, crate::app::row_open::RowOpen)>,
    /// The click on a row that waits for its computer; see app/row_wait.rs.
    pub(crate) row_wait: Option<crate::app::row_wait::RowWait>,
    /// The sessions in windows of their own; see app/session_popup/.
    pub(crate) session_popups: crate::app::session_popup::SessionPopups,
    /// The side panel in a window of its own; see app/side_panel_window/.
    pub(crate) side_panel_windows: crate::app::side_panel_window::SidePanelWindows,
    /// Set when this app is a popped-out side panel's own, drawing only that panel
    /// (app/side_panel_window/instance.rs).
    pub(crate) side_panel_instance: Option<crate::app::side_panel_window::SidePanelInstance>,
    /// The Beads view (the side panel's view that was the Kanban); see app/native_beads/.
    pub(crate) native_beads: Option<gpui::Entity<crate::app::native_beads::BeadsView>>,
    pub(crate) floating_reveal: crate::app::floating_reveal::model::FloatingRevealState,
    pub(crate) ghostex_capture: crate::app::ghostex_capture::GhostexCaptureState,
    pub(crate) hey_ghostex: crate::app::hey_ghostex::HeyGhostex,
    pub(crate) panel_motion: crate::app::panel_motion::PanelMotions,
    pub(crate) gx_store: crate::app::gx_store::GxStoreHost,
    pub(crate) quick_access: crate::app::quick_access::host::QuickAccessHost,
    pub(crate) browser_surfaces: HashMap<BrowserTabId, Entity<CefSurface>>,
    pub(crate) browser_address_inputs: HashMap<BrowserPaneId, Entity<InputState>>,
    pub(crate) browser_address_input_subscriptions: HashMap<BrowserPaneId, gpui::Subscription>,
    pub(crate) browser_address_input_editing: HashSet<BrowserPaneId>,
    pub(crate) browser_find_states: HashMap<BrowserTabId, GpuiBrowserFindState>,
    pub(crate) browser_media_permission_prompts:
        HashMap<BrowserTabId, VecDeque<GpuiBrowserMediaPermissionPrompt>>,
    pub(crate) browser_media_permission_decisions: GpuiBrowserMediaPermissionDecisions,
    pub(crate) browser_find_inputs: HashMap<BrowserTabId, Entity<InputState>>,
    pub(crate) browser_find_input_subscriptions: HashMap<BrowserTabId, gpui::Subscription>,
    pub(crate) pending_browser_find_focus: Option<BrowserTabId>,
    pub(crate) pending_browser_address_focus: Option<BrowserPaneId>,
}

impl Drop for GhostexGpuiApp {
    fn drop(&mut self) {
        // Only the current lead owns Ghostex Capture's hotkeys, the process-wide targets and the
        // menu bar status item; a lead dropped after another window took over must leave the new
        // registrations alone (app/workspace_windows/).
        let lead = self.is_lead_window();
        if lead {
            self.shut_down_ghostex_capture();
        }
        #[cfg(target_os = "windows")]
        crate::navigation_history::windows_mouse::unregister(self.parent_ns_view);
        #[cfg(target_os = "windows")]
        if lead {
            unregister_gpui_windows_notification_click_target();
        }
        #[cfg(target_os = "macos")]
        if lead {
            unregister_gpui_menu_bar_status_callback_target();
            unregister_gpui_sidebar_pointer_callback_target();
            unregister_gpui_session_attention_notification_callback_target();
            unregister_gpui_accessibility_display_options_callback_target();
            unregister_gpui_workspace_power_events_callback_target();
            unregister_gpui_sparkle_updater_callback_target();
            unregister_gpui_os_integration_callback_target();
        }
        #[cfg(not(target_os = "macos"))]
        if lead {
            unregister_gpui_os_integration_callback_target();
        }
        #[cfg(target_os = "macos")]
        unregister_gpui_first_responder_callback_target(self.parent_ns_view);
        #[cfg(target_os = "macos")]
        unregister_gpui_keyboard_router_target(self.parent_ns_view);
        if lead {
            hide_gpui_menu_bar_status_item();
            crate::app_icon_badge::clear();
        }
        self.source_code_server_runtime.stop();
        self.stop_gpui_keep_awake_runtime();
        self.stop_all_gpui_remote_gxserver_connections();
    }
}

impl EntityInputHandler for GhostexGpuiApp {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<String> {
        /*
        CDXC:Terminal 2026-06-23-10:45:
        Terminal text services must not expose terminal document content back to GPUI/AppKit. IME queries may learn only sanitized selection/marked ranges and candidate bounds; raw terminal text, commands, paths, stdout/stderr, URLs, titles, tokens, cookies, and secrets stay behind the Ghostty surface boundary.
        */
        let _ = range;
        *adjusted_range = None;
        None
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<UTF16Selection> {
        self.terminal_text_service_accepts_text_input(window)
            .then_some(UTF16Selection {
                range: 0..0,
                reversed: false,
            })
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<Range<usize>> {
        if !self.terminal_text_service_accepts_text_input(window) {
            return None;
        }
        let target = self.exact_focused_terminal_text_surface_target()?;
        self.terminal_text_marked_range
            .as_ref()
            .and_then(|marked_range| {
                (marked_range.target == target).then(|| marked_range.range.clone())
            })
    }

    fn unmark_text(&mut self, window: &mut Window, _cx: &mut gpui::Context<Self>) {
        if let Some(marked_target) = self
            .terminal_text_marked_range
            .as_ref()
            .map(|marked_range| marked_range.target)
        {
            let _ = self.set_preedit_on_terminal_text_target(marked_target, b"");
            self.terminal_text_marked_range = None;
            return;
        }

        if self.terminal_text_focus_handle.is_focused(window) {
            self.clear_focused_terminal_preedit();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if !self.terminal_text_focus_handle.is_focused(window) {
            if let Some(marked_target) = self
                .terminal_text_marked_range
                .as_ref()
                .map(|marked_range| marked_range.target)
            {
                let _ = self.set_preedit_on_terminal_text_target(marked_target, b"");
            }
            self.terminal_text_marked_range = None;
            return;
        }

        /*
        CDXC:Terminal 2026-06-23-10:52:
        IME commit must clear Ghostty preedit before forwarding final committed text, matching terminal text-service behavior without retaining or logging raw composition content.
        */
        if let Some(marked_target) = self
            .terminal_text_marked_range
            .as_ref()
            .map(|marked_range| marked_range.target)
        {
            let _ = self.set_preedit_on_terminal_text_target(marked_target, b"");
            self.terminal_text_marked_range = None;
        } else {
            let _ = self.set_preedit_on_focused_terminal_surface(b"");
        }
        if !text.is_empty() {
            let _ = self.send_text_to_focused_terminal_surface(text, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) {
        if !self.terminal_text_focus_handle.is_focused(window) {
            if let Some(marked_target) = self
                .terminal_text_marked_range
                .as_ref()
                .map(|marked_range| marked_range.target)
            {
                let _ = self.set_preedit_on_terminal_text_target(marked_target, b"");
            }
            self.terminal_text_marked_range = None;
            return;
        }

        let Some(target) = self.exact_focused_terminal_text_surface_target() else {
            self.terminal_text_marked_range = None;
            return;
        };
        if self.set_preedit_on_terminal_text_target(target, new_text.as_bytes()) {
            self.terminal_text_marked_range =
                terminal_text_marked_range_for_preedit(range, new_text)
                    .map(|range| TerminalTextMarkedRange { target, range });
        } else {
            self.terminal_text_marked_range = None;
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let _ = range_utf16;
        if !self.terminal_text_service_accepts_text_input(window) {
            return None;
        }
        self.bounds_for_focused_terminal_ime_point(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> Option<usize> {
        let _ = point;
        None
    }

    fn accepts_text_input(&self, window: &mut Window, _cx: &mut gpui::Context<Self>) -> bool {
        self.terminal_text_service_accepts_text_input(window)
    }
}
