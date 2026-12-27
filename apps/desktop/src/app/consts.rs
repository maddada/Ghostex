mod workarea;
pub(crate) use workarea::*;

// C1 wave-3 extraction: the free-standing consts/statics (theme, geometry, and protocol tables) moved verbatim out of main.rs (pure
// move, no logic changes; items made pub(crate) so main.rs and sibling
// modules can still reach them). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use crate::prelude::*;

pub(crate) const DEFAULT_BROWSER_URL: &str = "https://www.google.com";

pub(crate) const GPUI_WORKSPACE_SHELL_STATE_VERSION: u64 = 1;

pub(crate) static GPUI_APP_QUIT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

/// The daemon holds `/api/handoffSessionChatDraft` for up to 16s while the
/// agent CLI answers the Ctrl+G handshake; leave room for the round trip (and
/// an SSH tunnel) on top of that.
pub(crate) const GPUI_SESSION_CHAT_DRAFT_TRANSFER_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) const GPUI_SESSION_CHAT_QUEUE_COUNT_TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(target_os = "linux")]
pub(crate) static GPUI_LINUX_WINDOW_ICON: std::sync::OnceLock<Arc<image::RgbaImage>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
pub(crate) static GPUI_KEYBOARD_ROUTER_NEXT_WINDOW_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) static GPUI_GHOSTTY_WORKSPACE_BACKGROUND_RGB: AtomicU64 = AtomicU64::new(0x050505);

pub(crate) static GPUI_WORKSPACE_BACKGROUND_RGB: AtomicU64 = AtomicU64::new(0x050505);
pub(crate) static GPUI_TERMINAL_PADDING_BACKGROUND_RGB: AtomicU64 = AtomicU64::new(0x000000);

/// The solid colour around a running terminal whose palette keeps its own background
/// (`palette_kept_background`), or `u64::MAX` when the palette suits the look.
pub(crate) static GPUI_TERMINAL_KEPT_BACKGROUND_RGB: AtomicU64 = AtomicU64::new(u64::MAX);

pub(crate) static GPUI_TITLEBAR_BACKGROUND_RGB: AtomicU64 = AtomicU64::new(0x0e0e0e);

pub(crate) static GPUI_TITLEBAR_GRADIENT_LEFT_RGB: AtomicU64 = AtomicU64::new(0x0e0e0e);

pub(crate) static GPUI_TITLEBAR_GRADIENT_RIGHT_RGB: AtomicU64 = AtomicU64::new(0x0e0e0e);

pub(crate) static GPUI_TITLEBAR_FOREGROUND_RGB: AtomicU64 = AtomicU64::new(0xffffff);

/// CDXC:Sidebar 2026-11-06 DECISION:
/// User (PR #430's question): "always grow it by 6pt its ok". The default and reset widths are
/// 241 (was 235), so the top row keeps its Claude button with the work-area frame's 6pt gutter on.
pub(crate) const DEFAULT_SIDEBAR_WIDTH: f32 = 241.0;

/// CDXC:Sidebar 2026-09-21 DECISION:
/// User: the sidebar cannot be dragged narrower than 190px (was 150px). A saved width below it is clamped up on the next start.
#[cfg(not(target_os = "windows"))]
pub(crate) const SIDEBAR_MIN_WIDTH: f32 = 190.0;

/// CDXC:Sidebar 2026-10-05 DECISION:
/// User: "300 px min sidebar width on windows is good", then corrected: "i want 300px actual px
/// with 1.5x scaling not 450". On Windows the sidebar cannot be dragged narrower than 200 logical
/// px (300 physical px at 150% display scaling), and a saved width below it is clamped up on the
/// next start. At that width the top row holds exactly Search, Notifications and the menu button.
/// macOS and Linux keep 190px. This supersedes the 300 logical px minimum set earlier the same day.
#[cfg(target_os = "windows")]
pub(crate) const SIDEBAR_MIN_WIDTH: f32 = 200.0;

pub(crate) const SIDEBAR_MAX_WIDTH: f32 = 520.0;

pub(crate) const SIDEBAR_RESET_WIDTH: f32 = 241.0;

/*
CDXC:Sidebar 2026-09-20 DECISION:
User: the session list fades out at its bottom end only, into the usage strip and the Commands row.
The matching ramp at the top was removed; nothing shades the list under the project header. There is
still no rule under the Search row and none above the usage strip or the Commands row, so this one
ramp is the only edge the list has. Its height is screen 01's own mask (the `calc(100% - 28px)` stop
of `linear-gradient(transparent, #000 22px, #000 calc(100% - 28px), transparent)` in
docs/2026-09-19/titlebarless-workspace/shared.css). This supersedes both the 2026-09-19 rule that
framed the list with a hairline at each end and the earlier 2026-09-20 rule that faded both ends.
SEE-ALSO: apps/desktop/src/app/native_sidebar/scroll_fade.rs, apps/desktop/src/app/native_sidebar/navigation.rs.
*/
pub(crate) const SIDEBAR_LIST_BOTTOM_FADE_HEIGHT: f32 = 28.0;

/// CDXC:Workarea 2026-09-19 DECISION:
/// User: resize rails between areas (sidebar, main area, companion sidepanes, command pane, pane splits) should look like Waku's instead of 5px black gaps: one 1px line between sections, with as few double border lines as possible.
/// Every rail is therefore a 1px reserved layout sibling in its neighbours' neutral border colour, panes leave their own border off the sides that touch a rail, and hovering or dragging shows a 2px accent line. The grab area is the wider invisible strip in `render/resize_rail.rs`. This supersedes the 5px gap rails with a centred 3px hover line.
pub(crate) const SIDEBAR_DIVIDER_WIDTH: f32 = 1.0;

/// The window frame's lines in dark mode: #1C1E21 with no saturation.
///
/// CDXC:Workarea 2026-12-08 DECISION:
/// User, of the line along the window's top, the line beside the sidebar's menu button and the line round the work area and chat, measured at #1C1E21, #16191B and #2B2B2B: "please make them same color. please remove transparency from these lines so they have consistent color. i like this one #1C1E21 but make it 0 saturation." Every frame line Ghostex draws (the work area card's border, the floating sidebar's edge and border, the rail's divider beside the docked sidebar, the Linux window's frame) takes one opaque colour, #1E1E1E in dark mode and #E5E5E5 in light mode (what the light divider showed over the light work area), under glass, art and opaque themes alike, so it looks the same whatever lies behind it. The Dividers theme role (6% ink in every built-in theme) no longer paints these lines; it still paints the lines between panes. Supersedes, for these lines, the faint see-through glass divider (CDXC:Theming 2026-09-23 on `glass_divider`) and the card's 6% ink border (CDXC:Workarea 2026-11-05 on `WORK_AREA_FRAME_MARGIN`). Asked whether the line along the macOS window's top, which macOS draws itself, should stay or be matched (Q972), the user chose "Try to match it": Ghostex paints `FRAME_LINE_MAC_TOP_UNDERLAY_RGB` under it.
/// SEE-ALSO: `work_area_frame_border_color` in helpers/work_area_frame.rs, and its web stand-in in apps/gpui-web/src/app/helpers/web.rs.
pub(crate) const FRAME_LINE_DARK_RGB: u32 = 0x1e1e1e;

/// The window frame's lines in light mode (`FRAME_LINE_DARK_RGB`).
pub(crate) const FRAME_LINE_LIGHT_RGB: u32 = 0xe5e5e5;

/// macOS, dark mode, outside full screen: the colour of the window's outer point rows and
/// columns (top, left, right, bottom), under the light edge line macOS draws over them, so the
/// two mix to about `FRAME_LINE_DARK_RGB`.
///
/// CDXC:Workarea 2026-12-09 WHY:
/// macOS draws its line over the window's own top row as white at about 8.5% (measured on the user's picture: #1D1F21 over #06080B and #1F2023 over #0B0D10, 8% to 9%), so Ghostex cannot make it opaque, only choose what lies under it. Neutral #090909 under 8.5% white comes out at #1E1E1E (#1D1D1D to #1F1F1F across the measured range) over glass, art and opaque themes alike. Light mode and full screen get no such line from macOS, so they paint nothing there.
pub(crate) const FRAME_LINE_MAC_TOP_UNDERLAY_RGB: u32 = 0x090909;

/// How far a rail's invisible grab strip reaches into each neighbouring pane.
pub(crate) const RESIZE_RAIL_GRAB_REACH: f32 = 4.0;

/// The reach of a grab strip that lies on one side of its rail only, because the other side is a CEF page.
pub(crate) const RESIZE_RAIL_GRAB_ONE_SIDED_REACH: f32 = 7.0;

pub(crate) const SIDEBAR_DIVIDER_HOVER_LINE_WIDTH: f32 = 2.0;

/* A chat file link routed to Docs waits this long for the Manage surface. */
pub(crate) const PENDING_DOCS_FILE_OPEN_RETRY_INTERVAL: Duration = Duration::from_millis(120);

pub(crate) const PENDING_DOCS_FILE_OPEN_MAX_ATTEMPTS: u32 = 100;

/* A chat draft handed to the terminal waits this long for a paste-capable
terminal surface. After the attempts run out the record stays parked, where
the next focus handoff or a return to chat picks it up. */
pub(crate) const PENDING_TERMINAL_COMPOSER_INSERT_RETRY_INTERVAL: Duration =
    Duration::from_millis(120);

pub(crate) const PENDING_TERMINAL_COMPOSER_INSERT_MAX_ATTEMPTS: u32 = 50;

pub(crate) const SIDEBAR_DIVIDER_HOVER_DELAY: Duration = Duration::from_millis(50);

pub(crate) const SIDEBAR_DIVIDER_HOVER_FADE_DURATION: Duration = Duration::from_millis(180);

pub(crate) const COMMAND_ACTION_STATUS_POLL_INTERVAL: Duration = Duration::from_millis(500);

pub(crate) const CEF_DARK_PREPAINT_BACKGROUND_COLOR: u32 = 0xFF0E0E0E;

/// Matches `ghostexEditorProtocolVersion` in apps/editor/macos DaemonSupport.swift.
pub(crate) const GHOSTEX_EDITOR_PROTOCOL_VERSION: u64 = 1;

pub(crate) const GHOSTEX_EDITOR_DAEMON_POLL_INTERVAL: Duration = Duration::from_secs(2);

pub(crate) const WORKSPACE_MIN_WIDTH: f32 = 240.0;

pub(crate) const BROWSER_KEY_CONTEXT: &str = "GhostexBrowser";

pub(crate) const CEF_KEY_CONTEXT: &str = "GhostexGpuiCef";

pub(crate) const TITLEBAR_DROPDOWN_KEY_CONTEXT: &str = "GhostexGpuiTitlebarDropdown";

/// CDXC:AgentProviders 2026-09-09 DECISION:
/// Account labels and adjacent usage numbers use the exact system monospace face shown inside the chat agent icon.
/// CDXC:AgentProviders 2026-09-09 WHY:
/// macOS exposes this face to CoreText family lookup as .AppleSystemUIFontMonospaced; SF Mono returns no family and makes GPUI substitute a different font. This matches CSS ui-monospace.
#[cfg(target_os = "macos")]
pub(crate) const ACCOUNT_INDICATOR_FONT_FAMILY: &str = ".AppleSystemUIFontMonospaced";
#[cfg(not(target_os = "macos"))]
pub(crate) const ACCOUNT_INDICATOR_FONT_FAMILY: &str = "monospace";

/*
CDXC:Titlebar 2026-09-20 DECISION:
User: the window has no titlebar row any more. A header inside the workspace column takes over its
job, with no line under it: it paints the workspace background and the content fades out beneath it.
This supersedes every rule that positioned something "below the titlebar"; the header's measured
bottom edge (`workarea_header_bottom_y`) is the only anchor now, and `TITLEBAR_HEIGHT` is gone.
SEE-ALSO: apps/desktop/src/app/render/workarea_header/, apps/desktop/src/app/render/root.rs.
*/
pub(crate) const WORKAREA_HEADER_HEIGHT: f32 = 36.0;

/// CDXC:GxAir 2026-12-26 DECISION:
/// User, of the chat's name pill in Gx Air: it "is touching the top border pls fix". Its row is taller than Gx Max's, so the 30pt pill has 10pt of clear room above it and below it.
pub(crate) const GX_AIR_HEADER_HEIGHT: f32 = 50.0;

/*
CDXC:Titlebar 2026-09-20 WHY:
How far below the floating header's bottom edge the content passing under it finishes fading out.
The ramp lives in the column that owns that content, so it is only ever painted over scrolling
content, never over a pane outline or a tab bar; the decision it serves is on the header itself in
render/workarea_header/shell.rs.
*/
pub(crate) const WORKAREA_HEADER_FADE_HEIGHT: f32 = 28.0;

/// Below this workspace-column width the header drops its labels and the project half of the
/// breadcrumb, the way the mockup's narrow chat column does.
pub(crate) const WORKAREA_HEADER_COMPACT_WIDTH: f32 = 720.0;

/// The header's own left and right edge padding, matching the old titlebar inset.
pub(crate) const WORKAREA_HEADER_EDGE_PADDING: f32 = 9.0;

/*
CDXC:Titlebar 2026-09-20 WHY:
The macOS traffic lights are a window option (`traffic_light_position` in workspace_windows/open.rs), not a child of
any row, so whatever occupies the window's top-left has to leave them room: the sidebar's Search row
while the sidebar is expanded, the workarea header while it is collapsed. Both rows use the same
reserve so the sidebar toggle does not jump when the sidebar collapses. Since 2026-11-06 only the
docked sidebar outside full screen keeps it: the lights hide with the sidebar, and in full screen
macOS draws them only in the title bar that slides down (CDXC:Titlebar 2026-11-07 DECISION in
helpers/work_area_frame.rs).
Windows and Linux draw their caption buttons as trailing header children instead, so they reserve
nothing on the left.
*/
#[cfg(target_os = "macos")]
/// CDXC:Titlebar 2026-10-11 DECISION: User: move the sidebar icon away from the green macOS window button. Add 9pt to the previous 79pt reserve in both the docked sidebar and collapsed header.
/// Superseded in part by CDXC:Titlebar 2026-11-07 DECISION in helpers/work_area_frame.rs: the reserve applies only to the docked sidebar outside full screen; the collapsed header and full screen keep none, because there the window shows no lights (CDXC:Titlebar 2026-11-07 DECISION in helpers/work_area_frame.rs).
pub(crate) const WINDOW_CONTROLS_LEADING_RESERVE: f32 = 88.0;

/// CDXC:Titlebar 2026-09-23 DECISION:
/// User: on Windows and Linux the Toggle sidebar button sits at the top left of
/// the sidebar, as on macOS, from the same code; the only difference is that macOS clears its
/// traffic lights first. This is the button's window x on every OS, whichever of the docked
/// Search row or the collapsed header draws it. Off macOS it is the reveal edge strip's width, so
/// the collapsed header, which starts right of that strip, draws it flush and it does not move.
/// Superseded in part by CDXC:Titlebar 2026-11-07 DECISION in helpers/work_area_frame.rs: on macOS this is the docked x outside full screen; with the
/// sidebar hidden and in full screen the button takes the edge strip's x, as off macOS
/// (`sidebar_toggle_leading_x`).
///
/// CDXC:Titlebar 2026-11-21 DECISION:
/// User: "macOS only, in every state (docked, collapsed header, floating, Rail and Classic): move
/// the toggle sidebar button 10px left, closer to the traffic lights. Windows/Linux unchanged." The
/// button sits 10pt nearer the green light than the 88pt reserve put it; every row that clears the
/// lights for it (the docked top row, the header while the window keeps its lights, the floating
/// sidebar's row that carries them) reads this one value. Supersedes, for the toggle, the
/// 2026-10-11 9pt move away from the green light. The kanban window keeps the full reserve.
#[cfg(target_os = "macos")]
pub(crate) const SIDEBAR_TOGGLE_LEADING_X: f32 = WINDOW_CONTROLS_LEADING_RESERVE - 10.0;

#[cfg(not(target_os = "macos"))]
pub(crate) const SIDEBAR_TOGGLE_LEADING_X: f32 =
    crate::app::floating_reveal::model::FLOATING_REVEAL_EDGE_WIDTH;

/// Height of the header's own controls (buttons, split buttons, mode tabs).
pub(crate) const TITLEBAR_CONTROL_HEIGHT: f32 = 27.0;

pub(crate) const TITLEBAR_PROJECT_CONTEXT_DISABLED_REASON: &str =
    "Switch to a project to access this view";

/// Fixed square width kept only for the Linux caption-control gap; every other header button sizes
/// to its icon now.
#[cfg(target_os = "linux")]
pub(crate) const TITLEBAR_BUTTON_WIDTH: f32 = 42.0;

/*
CDXC:Titlebar 2026-09-19 DECISION:
User: the trailing titlebar icon buttons and the browser address bar buttons have no border lines
between them and no gap; each button is its icon plus 7px of padding on each side, so two
neighbouring icons sit 14px apart. The leading buttons (sidebar collapse,
update, Back, reveal session, Forward, Notifications) use the same padding so their gaps match
the right side; this supersedes the 2026-09-06 fixed 29px leading width.
*/
pub(crate) const TITLEBAR_BUTTON_HORIZONTAL_PADDING: f32 = 7.0;

/*
CDXC:Titlebar 2026-09-20 DECISION:
User: every header button carries the same corner rounding the Quick Actions split button already
had, so the sidebar toggle, Back/Forward, the reveal-session dot, the ⋯ menu and the two panel
toggles round their hover and active fills exactly like Start / Open / Commit.
*/
pub(crate) const TITLEBAR_BUTTON_RADIUS: f32 =
    crate::app::window::native_modal_kit::UI_RADIUS_SMALL;

/*
CDXC:Titlebar 2026-09-19 DECISION:
User: the mode tabs are "soft segments" (mockup style 10): today's active and hover fills with
the hairlines removed, 21px tall (22px trimmed by 1px from the top, so the bottom edge stays put)
with 6px corners, 2px apart, 12px side padding. Exit Focus and the compact view dropdown reuse
the same metrics because both are styled as a mode tab.
*/
pub(crate) const TITLEBAR_MODE_TAB_HEIGHT: f32 = 21.0;

/// Pushes the tab row down so the 1px trimmed off the tab height comes off the top edge.
pub(crate) const TITLEBAR_MODE_TAB_TOP_INSET: f32 = 1.0;

pub(crate) const TITLEBAR_MODE_TAB_RADIUS: f32 = 6.0;

pub(crate) const TITLEBAR_MODE_TAB_HORIZONTAL_PADDING: f32 = 12.0;

/*
CDXC:Titlebar 2026-09-06 DECISION:
User: Back/Forward and update stand 1px taller than TITLEBAR_CONTROL_HEIGHT at
the top and the bottom. (The same decision's shared 29px width was replaced on
2026-09-19 by TITLEBAR_BUTTON_HORIZONTAL_PADDING.)
*/
pub(crate) const TITLEBAR_LEADING_TALL_BUTTON_HEIGHT: f32 = TITLEBAR_CONTROL_HEIGHT + 2.0;

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) const TITLEBAR_WINDOW_BUTTON_WIDTH: f32 = 46.0;

pub(crate) const TITLEBAR_PROJECT_LABEL_FALLBACK: &str = "Ghostex";

pub(crate) const GPUI_PROJECT_IS_QUICK_ENV: &str = "GHOSTEX_GPUI_PROJECT_IS_QUICK";

pub(crate) const GPUI_SIDEBAR_PROJECT_CONTEXT_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_PROJECT_CONTEXT_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.activeProjectContext";

pub(crate) const GPUI_SIDEBAR_NATIVE_PROJECT_PATH_ACTION_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_NATIVE_PROJECT_PATH_ACTION_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.nativeProjectPathAction";

pub(crate) const GPUI_SIDEBAR_TITLEBAR_GIT_MENU_STATE_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_TITLEBAR_GIT_MENU_STATE_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.titlebarGitMenuState";

pub(crate) const GPUI_TITLEBAR_GIT_MENU_ROW_LABEL_MAX_CHARS: usize = 80;

pub(crate) const GPUI_TITLEBAR_GIT_MENU_BRANCH_MAX_CHARS: usize = 200;

pub(crate) const GPUI_TITLEBAR_GIT_MENU_MAX_ROWS: usize = 16;

pub(crate) const GPUI_TITLEBAR_GIT_ACTION_REFRESH_SELECTOR: &str = "refresh";

pub(crate) const GPUI_SIDEBAR_COMMAND_ACTION_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_COMMAND_ACTION_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.commandAction";

pub(crate) const GPUI_SIDEBAR_GXSERVER_FOCUS_STATE_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_GXSERVER_FOCUS_STATE_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.gxserverPresentationFocusState";

pub(crate) const GPUI_SIDEBAR_CREATE_PROJECT_AGENT_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_CREATE_PROJECT_AGENT_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.createProjectAgent";

pub(crate) const GPUI_SIDEBAR_CREATE_PROJECT_TERMINAL_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_CREATE_PROJECT_TERMINAL_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.createProjectTerminal";

pub(crate) const GPUI_SIDEBAR_WORKSPACE_TERMINAL_RENAME_COMMAND_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_WORKSPACE_TERMINAL_RENAME_COMMAND_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.workspaceTerminalRenameCommand";

pub(crate) const GPUI_SIDEBAR_WORKSPACE_TERMINAL_RENAME_COMMAND_TITLE_MAX_CHARS: usize = 120;

pub(crate) const GPUI_SIDEBAR_WORKSPACE_TERMINAL_LIFECYCLE_REQUEST_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_WORKSPACE_TERMINAL_LIFECYCLE_REQUEST_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.workspaceTerminalLifecycleRequest";

pub(crate) const GPUI_SIDEBAR_WORKSPACE_TERMINAL_LIFECYCLE_REQUEST_ID_MAX: u64 =
    9_007_199_254_740_991;

#[cfg(target_os = "windows")]
pub(crate) const GPUI_SIDEBAR_WORKSPACE_TERMINAL_TITLE_MAX_CHARS: usize = 512;

pub(crate) const GPUI_SIDEBAR_OPEN_BROWSER_URL_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_OPEN_BROWSER_URL_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.openBrowserUrl";

pub(crate) const GPUI_SIDEBAR_OPEN_BROWSER_URL_MAX_CHARS: usize = 16 * 1024;

pub(crate) const GPUI_SIDEBAR_PROJECT_BOARD_CONVERSATION_RESPONSE_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_PROJECT_BOARD_CONVERSATION_RESPONSE_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.projectBoardConversationResponse";

pub(crate) const GPUI_SIDEBAR_PROJECT_BOARD_CONVERSATION_PAYLOAD_MAX_CHARS: usize = 256 * 1024;

pub(crate) const GPUI_SIDEBAR_SESSION_STATUS_INDICATORS_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_SESSION_STATUS_INDICATORS_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.sessionStatusIndicators";

pub(crate) const GPUI_SIDEBAR_GLOBAL_ACTIONS_MESSAGE_VERSION: u64 = 1;

pub(crate) const GPUI_SIDEBAR_GLOBAL_ACTIONS_MESSAGE_TYPE: &str =
    "ghostex.gpui.sidebar.globalActions";

/*
CDXC:AgentLauncher 2026-08-01-16:00:
The tab strip draws at most this many Global Actions. The cap keeps the action
cluster from crowding out the tabs themselves on a narrow pane, and it bounds
the bridge payload the same way the status-indicator bridge bounds its rows.
Actions past the cap stay runnable from Settings and Ghostex Quick Access.
*/
pub(crate) const GPUI_TAB_STRIP_MAX_GLOBAL_ACTIONS: usize = 8;

pub(crate) const GPUI_PROJECT_CONTRACT_STRING_MAX_CHARS: usize = 512;

pub(crate) const GPUI_PROJECT_CONTRACT_PATH_MAX_CHARS: usize = 4096;

pub(crate) const GPUI_TITLEBAR_SELECTION_PROJECT_LIMIT: usize = 256;

pub(crate) const GPUI_TITLEBAR_OPEN_TARGET_SELECTIONS_SETTINGS_KEY: &str =
    "gpuiTitlebarOpenTargetByProject";

pub(crate) const GPUI_TITLEBAR_ACTION_SELECTIONS_SETTINGS_KEY: &str =
    "gpuiTitlebarActionCommandByProject";

pub(crate) const GPUI_SIDEBAR_VISIBLE_SESSION_IDS_MAX: usize = 64;

/// CDXC:Workarea 2026-09-21 WHY: This is a sanity bound on a renderer payload, not a product limit, and nothing limits how many sessions a project holds. At 128 the project's 129th session made Rust refuse every focus-state payload whole (and the persisted session mappings on the next start), so the tab list froze: no session there was chat eligible, the terminal agent bar disappeared, Chat View did nothing, and no focus stamp was ever confirmed again. Keep it far above any real project.
pub(crate) const GPUI_SIDEBAR_WORKSPACE_TAB_SESSIONS_MAX: usize = 4096;

pub(crate) const GPUI_STATUS_INDICATOR_MAX_PROJECTS: usize = 32;

pub(crate) const GPUI_STATUS_INDICATOR_MAX_SESSIONS_PER_PROJECT: usize = 16;

pub(crate) const GPUI_STATUS_INDICATOR_TITLE_MAX_CHARS: usize = 120;

pub(crate) const GPUI_STATUS_INDICATOR_ICON_DATA_URL_MAX_CHARS: usize = 700_000;

pub(crate) const GPUI_SESSION_ATTENTION_NOTIFICATION_SESSION_COOLDOWN: Duration =
    Duration::from_secs(20);

pub(crate) const GPUI_SESSION_ATTENTION_NOTIFICATION_GLOBAL_WINDOW: Duration =
    Duration::from_secs(60);

pub(crate) const GPUI_SESSION_ATTENTION_NOTIFICATION_GLOBAL_LIMIT: usize = 8;

pub(crate) const SIDEBAR_FOCUS_BORDER_HANDOFF_TIMEOUT: Duration = Duration::from_millis(350);

pub(crate) const GPUI_REMOTE_MACHINE_ID_MAX_CHARS: usize = 80;

pub(crate) const TITLEBAR_ICON_INFO: &str = "titlebar/info-circle.svg";

pub(crate) const TITLEBAR_ICON_HELP: &str = "titlebar/help-circle.svg";

pub(crate) const TITLEBAR_ICON_DEVICE_DESKTOP: &str = "titlebar/device-desktop.svg";

pub(crate) const TITLEBAR_ICON_EXTENSIONS: &str = "titlebar/puzzle.svg";

pub(crate) const TITLEBAR_ICON_DOTS: &str = "titlebar/dots.svg";

pub(crate) const TITLEBAR_ICON_GIT_COMMIT: &str = "titlebar/git-commit.svg";

pub(crate) const TITLEBAR_ICON_PLAYER_PLAY: &str = "titlebar/player-play.svg";

pub(crate) const TITLEBAR_ICON_FOLDER_OPEN: &str = "titlebar/folder-open.svg";

pub(crate) const TITLEBAR_ICON_VSCODE: &str = "titlebar/vscode.svg";

pub(crate) const TITLEBAR_ICON_CHEVRON_LEFT: &str = "titlebar/chevron-left.svg";

pub(crate) const TITLEBAR_ICON_CHEVRON_RIGHT: &str = "titlebar/chevron-right.svg";

pub(crate) const TITLEBAR_ICON_CHEVRON_DOWN: &str = "titlebar/chevron-down.svg";

pub(crate) const TITLEBAR_ICON_LAYOUT_SIDEBAR: &str = "titlebar/layout-sidebar.svg";

pub(crate) const TITLEBAR_ICON_LAYOUT_BOARD_SPLIT: &str = "titlebar/layout-board-split.svg";

pub(crate) const TITLEBAR_ICON_LAYOUT_COLUMNS: &str = "titlebar/layout-columns.svg";

pub(crate) const TITLEBAR_ICON_PANEL_BOTTOM: &str = "titlebar/panel-bottom.svg";

pub(crate) const TITLEBAR_ICON_PANEL_RIGHT: &str = "titlebar/panel-right.svg";

pub(crate) const TITLEBAR_ICON_PANEL_POP_OUT: &str = "titlebar/panel-pop-out.svg";

pub(crate) const TITLEBAR_ICON_TERMINAL: &str = "titlebar/terminal-2.svg";

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) const TITLEBAR_ICON_WINDOW_MINIMIZE: &str = "titlebar/window-minimize.svg";

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) const TITLEBAR_ICON_WINDOW_MAXIMIZE: &str = "titlebar/window-maximize.svg";

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) const TITLEBAR_ICON_WINDOW_RESTORE: &str = "titlebar/window-restore.svg";

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) const TITLEBAR_ICON_WINDOW_CLOSE: &str = "titlebar/xmark.svg";

pub(crate) const TITLEBAR_ICON_SETTINGS: &str = "titlebar/settings.svg";

pub(crate) const TITLEBAR_ICON_BOX: &str = "titlebar/box.svg";

pub(crate) const TITLEBAR_ICON_CODE: &str = "titlebar/code.svg";

pub(crate) const TITLEBAR_ICON_GIT_COMPARE: &str = "titlebar/git-compare.svg";

pub(crate) const TITLEBAR_ICON_UPLOAD: &str = "titlebar/upload.svg";

pub(crate) const TITLEBAR_ICON_STACK_PUSH: &str = "titlebar/stack-push.svg";

pub(crate) const TITLEBAR_ICON_ROCKET: &str = "titlebar/rocket.svg";

pub(crate) const TITLEBAR_ICON_GIT_PULL_REQUEST: &str = "titlebar/git-pull-request.svg";

pub(crate) const TITLEBAR_ICON_DOWNLOAD: &str = "titlebar/download.svg";

/// The top bar's Update button: a plain down arrow (CDXC:Updates 2026-12-21 in
/// app/titlebar/titlebar_buttons_misc.rs).
pub(crate) const TITLEBAR_ICON_UPDATE_BUTTON: &str = "titlebar/arrow-down.svg";

/// The Update button once a downloaded Ghostex release waits for a restart.
pub(crate) const TITLEBAR_ICON_RESTART_UPDATE: &str = "titlebar/rotate-clockwise.svg";

pub(crate) const TITLEBAR_ICON_WORLD: &str = "titlebar/world.svg";

pub(crate) const TITLEBAR_ICON_BOLT: &str = "titlebar/bolt.svg";
pub(crate) const TITLEBAR_ICON_MESSAGES: &str = "titlebar/messages.svg";

pub(crate) const TITLEBAR_ICON_FILE_TEXT: &str = "titlebar/file-text.svg";

pub(crate) const TITLEBAR_ICON_PLUS: &str = "titlebar/plus.svg";

pub(crate) const TITLEBAR_ICON_EYE_OFF: &str = "titlebar/eye-off.svg";

pub(crate) const TITLEBAR_ICON_X: &str = "titlebar/x.svg";

pub(crate) const TITLEBAR_ICON_EXTERNAL_LINK: &str = "titlebar/external-link.svg";

pub(crate) const TITLEBAR_ICON_MAXIMIZE: &str = "titlebar/maximize.svg";

pub(crate) const TITLEBAR_ICON_ARROWS_DIAGONAL: &str = "titlebar/arrows-diagonal.svg";

pub(crate) const TITLEBAR_ICON_ARROWS_DIAGONAL_MINIMIZE: &str =
    "titlebar/arrows-diagonal-minimize.svg";

// The platform backends probe quietly at launch and then as often as Settings >
// Updates > Checking for updates > Ghostex says (every hour by default, never
// while it says Only on Check now); the loop looks at that setting this often.
// The titlebar is the shared availability surface; platform-specific UI is only
// entered after the user clicks it.
pub(crate) const GPUI_UPDATE_CHECK_SETTING_TICK: Duration = Duration::from_secs(60);

pub(crate) const TITLEBAR_SIDEBAR_COLLAPSE_ICON_SIZE: f32 = 18.0;

pub(crate) const TITLEBAR_SIDEBAR_COLLAPSE_ICON_LEFT_OFFSET: f32 = 1.5;

pub(crate) const TITLEBAR_SIDEBAR_COLLAPSE_ICON_TOP_OFFSET: f32 = 0.5;

pub(crate) const TITLEBAR_UPDATE_ICON_SIZE: f32 = 14.0;

pub(crate) const TITLEBAR_UPDATE_PROGRESS_RING_SIZE: f32 = 16.0;

pub(crate) const TITLEBAR_UPDATE_PROGRESS_RING_RADIUS: f32 = 5.5;

pub(crate) const TITLEBAR_UPDATE_PROGRESS_RING_STROKE: f32 = 2.0;

pub(crate) const FIND_BAR_HEIGHT: f32 = 35.0;

pub(crate) const FIND_BAR_NAV_BUTTON_WIDTH: f32 = 42.0;

pub(crate) const FIND_BAR_CLOSE_BUTTON_WIDTH: f32 = 41.0;

pub(crate) const BROWSER_TOOLBAR_HEIGHT: f32 = 35.0;

/// CDXC:Browser 2026-09-21 DECISION:
/// User: the address bar's buttons match the look of the view tab strip's buttons above them and line up with them. They use the strip's panel-toggle metrics (`TITLEBAR_CONTROL_HEIGHT` tall, `TITLEBAR_BUTTON_HORIZONTAL_PADDING` either side of an 18px icon, `TITLEBAR_BUTTON_RADIUS` corners, a 2px gap), start at the strip's 6px leading inset and end where the strip's panel toggles end (`WORKAREA_HEADER_EDGE_PADDING` plus `WORKAREA_HEADER_PINNED_GAP`, 2026-09-24). The Docs header mirrors the same numbers in `apps/desktop/views/manage/styles.ts`.
pub(crate) const BROWSER_TOOLBAR_BUTTON_ICON_SIZE: f32 = TITLEBAR_SIDEBAR_COLLAPSE_ICON_SIZE;

pub(crate) const BROWSER_TOOLBAR_BUTTON_WIDTH: f32 =
    BROWSER_TOOLBAR_BUTTON_ICON_SIZE + 2.0 * TITLEBAR_BUTTON_HORIZONTAL_PADDING;

pub(crate) const BROWSER_TOOLBAR_LEADING_PADDING: f32 = 6.0;

pub(crate) const BROWSER_TOOLBAR_HORIZONTAL_PADDING: f32 = 12.0;

pub(crate) const BROWSER_TOOLBAR_ITEM_GAP: f32 = 2.0;

pub(crate) const BROWSER_TOOLBAR_ADDRESS_GAP: f32 = 18.0;

pub(crate) const BROWSER_TOOLBAR_ADDRESS_RIGHT_GAP: f32 = 14.0;

pub(crate) const BROWSER_ADDRESS_MINIMUM_WIDTH: f32 = 180.0;

pub(crate) const BROWSER_ADDRESS_HEIGHT: f32 = 20.0;

pub(crate) const BROWSER_TAB_BAR_HEIGHT: f32 = 28.0;

pub(crate) const BROWSER_TAB_MAX_WIDTH: f32 = 175.0;

pub(crate) const BROWSER_TAB_ICON_SIZE: f32 = 14.0;

pub(crate) const BROWSER_FAVICON_HTTP_URL_MAX_CHARS: usize = 2048;

pub(crate) const BROWSER_FAVICON_HTTP_REDIRECT_LIMIT: u32 = 3;

pub(crate) const BROWSER_FAVICON_DATA_URL_MAX_CHARS: usize = 96 * 1024;

/// The web build (apps/gpui-web) shares this file but has no favicon fetcher to read it.
#[allow(unused_imports)]
pub(crate) use crate::data_url_image::BROWSER_FAVICON_IMAGE_MAX_BYTES;

pub(crate) const BROWSER_FAVICON_IMAGE_MAX_DIMENSION: u32 = 512;

pub(crate) const BROWSER_FAVICON_IMAGE_MAX_PIXELS: u64 = 512 * 512;

pub(crate) const BROWSER_FAVICON_IMAGE_MAX_FRAMES: usize = 16;

pub(crate) const BROWSER_TAB_ACTION_BUTTON_SIZE: f32 = 42.0;

pub(crate) const BROWSER_HISTORY_MAX_ENTRIES: usize = 50;

pub(crate) const BROWSER_ADDRESS_ONLY_CEF_URL: &str = "about:blank";

pub(crate) const BROWSER_ZOOM_EPSILON: f64 = 0.001;

/// CDXC:Zoom 2026-11-10 DECISION:
/// Halved from 1.0 with the Interface scale rungs (User: "please half the steps"); the focused terminal's own zoom steps half a point, inside the same 8 to 32 point range.
pub(crate) const TERMINAL_FONT_ZOOM_STEP: f32 = 0.5;

pub(crate) const BROWSER_PROFILE_DEFAULT_ID: u64 = 1;

pub(crate) const BROWSER_PROFILE_FIRST_GENERATED_ID: u64 = 2;

pub(crate) const BROWSER_PROFILE_MAX_PROFILES: usize = 32;

pub(crate) const BROWSER_PROFILE_DEFAULT_CEF_ID: &str = "default";

pub(crate) const APP_MODAL_HOST_CEF_PROFILE_ID: &str = "app-modal";

pub(crate) const APP_MODAL_HOST_ID: &str = "ghostex-gpui-app-modal-host";

pub(crate) const APP_MODAL_HOST_WINDOW_WIDTH: f32 = 1080.0;

pub(crate) const APP_MODAL_HOST_WINDOW_HEIGHT: f32 = 760.0;

pub(crate) const APP_MODAL_HOST_COMMAND_PALETTE_WINDOW_WIDTH: f32 = 654.0 + 19.0 + 19.0;

pub(crate) const APP_MODAL_HOST_COMPACT_WINDOW_WIDTH: f32 = 760.0;

/// CDXC:Spaces 2026-09-13 DECISION:
/// User: make the New Space / Edit Space modal narrower, with every color swatch still on one line.
/// Thirteen 22px swatches with 8px gaps need 382px plus the 24px native padding on each side.
pub(crate) const APP_MODAL_HOST_SIDEBAR_SPACE_EDITOR_WINDOW_WIDTH: f32 = 480.0;

pub(crate) const APP_MODAL_HOST_SIDEBAR_SPACE_EDITOR_WINDOW_HEIGHT: f32 = 380.0;

/// CDXC:AppModal 2026-09-22 DECISION:
/// User: make the height of the Ghostex Quick Access modal 25% less. All four Quick Access tabs open on this one frame, 510px instead of the previous 680px.
pub(crate) const APP_MODAL_HOST_PREVIOUS_SESSIONS_WINDOW_HEIGHT: f32 = 510.0;

/// The Settings and Search by Prompt base frame: the Quick Access frame, 30% wider and taller; they open 10% bigger,
/// and the Settings dialog another 20% (CDXC:AppModal 2026-10-01 and CDXC:Settings 2026-10-14 in app/model/app_modal_kind.rs).
pub(crate) const APP_MODAL_HOST_SETTINGS_WINDOW_WIDTH: f32 = 900.0;

pub(crate) const APP_MODAL_HOST_SETTINGS_WINDOW_HEIGHT: f32 = 663.0;

/// CDXC:AppModal 2026-09-22 WHY:
/// Browser History used to borrow the Quick Access frame; it keeps the earlier 680px height so the Quick Access decision above does not shorten it as a side effect.
pub(crate) const APP_MODAL_HOST_BROWSER_HISTORY_WINDOW_HEIGHT: f32 = 680.0;

pub(crate) const APP_MODAL_HOST_DELAYED_SEND_WINDOW_WIDTH: f32 = 470.0;

/*
 * Session Automations must begin taller than its intrinsic React form so the
 * fixed-window scroll cap cannot clip the one-shot fit-height measurement.
 * The measured dialog immediately shrinks this bootstrap frame to an exact fit.
 */
pub(crate) const APP_MODAL_HOST_DELAYED_SEND_WINDOW_HEIGHT: f32 = 565.0;

pub(crate) const APP_MODAL_HOST_RENAME_SESSION_WINDOW_WIDTH: f32 = 570.0;

pub(crate) const APP_MODAL_HOST_MISSING_PROJECT_FOLDER_WINDOW_WIDTH: f32 = 560.0;

pub(crate) const APP_MODAL_HOST_MISSING_PROJECT_FOLDER_WINDOW_HEIGHT: f32 = 360.0;

/**
 * CDXC:AgentHooks 2026-09-15 DECISION:
 * User: the missing-hooks modal must show its content and actions without scrolling in the GPUI app.
 * Start with room for the benefits, warning, and footer instead of the missing-folder dialog's 360px frame; the one-shot content measurement fits it on open.
 */
pub(crate) const APP_MODAL_HOST_AGENT_HOOKS_REQUIRED_WINDOW_HEIGHT: f32 = 560.0;

/*
 * CDXC:TranscriptExport 2026-09-15:
 * The desktop Export dialog is native GPUI now
 * (app/window/export_transcript_modal.rs) and sizes its own window from its
 * first layout, so the modal kind's generic size table only keeps the width
 * it shares with Rename Session and the dialog's first-frame height.
 */
pub(crate) const APP_MODAL_HOST_EXPORT_TRANSCRIPT_RESULT_WINDOW_WIDTH: f32 = 570.0;

pub(crate) const APP_MODAL_HOST_EXPORT_TRANSCRIPT_RESULT_WINDOW_HEIGHT: f32 = 520.0;

/*
 * CDXC:AppModal 2026-07-26-07:20:
 * The measured Rename Session dialog is 431px tall, so the historic 428px frame
 * cropped its bottom edge by a few pixels.
 *
 * CDXC:AppModal 2026-07-28:
 * Compact modal-host dialogs now report their rendered height once per open
 * and the child window fits to it, so this constant is only the pre-measure
 * frame. It matches the measured default Rename Session dialog instead of the
 * 600px worst-case tall state; long pasted text scrolls inside the dialog via
 * the fixed-window stylesheet caps.
 */
pub(crate) const APP_MODAL_HOST_RENAME_SESSION_WINDOW_HEIGHT: f32 = 440.0;

/*
 * CDXC:AppModal 2026-07-26-07:20:
 * Every app-modal child window is a fitted, non-resizable frame. The compact
 * form and list modals below were measured against the real modal-host React
 * dialogs (rendered from the shipped bundle at the candidate window size), so
 * each window is the dialog's own footprint plus a small margin instead of the
 * shared 1080x760 Settings frame that left short forms stranded in dead space.
 * Measured dialog footprints: Add Worktree 619, Clone Repository 633, Delete
 * Worktree 505 (CSS-capped at 560), Remote Setup 311,
 * Browser Access 544, Rename Session 431. Remote Project sizes to its
 * stylesheet width and scrolls.
 */
pub(crate) const APP_MODAL_HOST_WORKTREE_WINDOW_WIDTH: f32 = 640.0;

pub(crate) const APP_MODAL_HOST_WORKTREE_WINDOW_HEIGHT: f32 = 640.0;

pub(crate) const APP_MODAL_HOST_DELETE_WORKTREE_WINDOW_HEIGHT: f32 = 600.0;

pub(crate) const APP_MODAL_HOST_REMOTE_GXSERVER_INSTALL_WINDOW_WIDTH: f32 = 560.0;

pub(crate) const APP_MODAL_HOST_REMOTE_GXSERVER_INSTALL_WINDOW_HEIGHT: f32 = 380.0;

pub(crate) const APP_MODAL_HOST_UPDATE_AVAILABLE_WINDOW_WIDTH: f32 = 640.0;

pub(crate) const APP_MODAL_HOST_UPDATE_AVAILABLE_WINDOW_HEIGHT: f32 = 560.0;

/*
 * CDXC:AddProject 2026-07-30:
 * The shared add-project dialog is a top-anchored command dialog whose browse
 * list scrolls inside itself, so it takes a fixed command-palette-style frame
 * instead of a one-shot height fit: the dialog changes height on every step
 * (machines, sources, browse list, clone destination) and a fitted frame would
 * freeze it at whichever step opened first.
 *
 * CDXC:AddProject 2026-07-31:
 * The dialog now fills this window edge to edge (search field at the top,
 * shortcut footer on the bottom edge, list scrolling in between), so the frame
 * is sized to the tallest common step instead of the old 520px box that left a
 * dead strip under the dialog's own footer. 460px fits the six-row Sources step
 * with a little slack and still gives the browse listing ~300px of scroller.
 */
pub(crate) const APP_MODAL_HOST_ADD_PROJECT_WINDOW_WIDTH: f32 = 640.0;

pub(crate) const APP_MODAL_HOST_ADD_PROJECT_WINDOW_HEIGHT: f32 = 460.0;

pub(crate) const BROWSER_ICON_CHEVRON_RIGHT: &str = "titlebar/chevron-right.svg";

pub(crate) const TITLEBAR_POPUP_COMPACT_WIDTH: f32 = 240.0;
/// Fits "iPhone 15 / 16 Pro Max  430 × 932" beside its check mark.
pub(crate) const TITLEBAR_POPUP_BROWSER_DEVICE_VIEW_WIDTH: f32 = 290.0;

pub(crate) const TITLEBAR_POPUP_GIT_WIDTH: f32 = 300.0;

pub(crate) const TITLEBAR_POPUP_EXTENSIONS_WIDTH: f32 = 340.0;

pub(crate) const TITLEBAR_POPUP_HELP_WIDTH: f32 = 380.0;

pub(crate) const TITLEBAR_POPUP_RESOURCES_WIDTH: f32 = 656.0;

/// CDXC:Notifications 2026-10-16 DECISION:
/// User: "make notifications dropdown 40px wider so Notifications title text has some more space on it's right". Supersedes the 2026-09-13 width (480, 20% under 600); the height stays at its 20% cut. The 40px goes to the title's right padding, not the header actions (render_notifications_header in window/titlebar_notifications_panel.rs).
pub(crate) const TITLEBAR_POPUP_NOTIFICATIONS_WIDTH: f32 = 520.0;

pub(crate) const TITLEBAR_POPUP_NOTIFICATIONS_MAX_HEIGHT: f32 = 520.0;

pub(crate) const TITLEBAR_POPUP_MENU_MAX_HEIGHT: f32 = 420.0;

/// Commit's menu with all its rows and Unpin, which stood half under the edge at the height above.
pub(crate) const TITLEBAR_POPUP_GIT_MENU_MAX_HEIGHT: f32 = 480.0;

pub(crate) const TITLEBAR_POPUP_READING_MENU_MAX_HEIGHT: f32 = 650.0;

pub(crate) const TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH: f32 = 5.0;

/// CDXC:Theming 2026-09-25 DECISION:
/// User: "For all these menus that drop down from the headers, we need to have a 4px gap. Right now, they are touching. We need to have a 4px gap vertically between the button itself and the menu that pops up." Every menu or panel that drops from a header button (the work area header's split buttons, ⋯ menu and panels, the sidebar's ☰ and project header buttons) opens exactly this far below the button, or this far above it when it flips upward. Supersedes the sidebar menu's 5px and the project header menus' 6px.
pub(crate) const HEADER_MENU_TRIGGER_GAP: f32 = 4.0;

pub(crate) const TITLEBAR_POPUP_MENU_ROW_HEIGHT: f32 = 34.0;

pub(crate) const TITLEBAR_POPUP_MENU_ROW_TEXT_SIZE: f32 = 13.0;

pub(crate) const TITLEBAR_POPUP_MENU_ROW_ICON_SIZE: f32 = 14.0;

/// The header menus' row padding either side (`titlebar_popup_menu_with_scroll_behavior`).
pub(crate) const TITLEBAR_POPUP_MENU_ITEM_PADDING_X: f32 = 10.0;

pub(crate) const TITLEBAR_POPUP_GIT_SECTION_LABEL_HEIGHT: f32 = 22.0;

pub(crate) const TITLEBAR_POPUP_ACTION_ROW_HEIGHT: f32 = 44.0;

pub(crate) const TITLEBAR_POPUP_EXTENSION_ROW_HEIGHT: f32 = 40.0;

pub(crate) const TITLEBAR_EXTENSION_POPUP_DEFAULT_WIDTH: f32 = 380.0;

pub(crate) const TITLEBAR_EXTENSION_POPUP_DEFAULT_HEIGHT: f32 = 560.0;

pub(crate) const TITLEBAR_POPUP_READING_HEADER_HEIGHT: f32 = 34.0;

pub(crate) const TITLEBAR_POPUP_READING_HEADER_BUTTON_TEXT_SIZE: f32 = 12.0;

pub(crate) const TITLEBAR_POPUP_READING_HEADER_BUTTON_ICON_SIZE: f32 = 16.0;

/*
CDXC:ContextMenus 2026-09-16 WHY:
Popup windows are sized before rendering, so these measurements must match the shared menu appearance: 6px panel padding plus 1px borders (14px chrome), 2px row gaps, and 1px separators with 6px vertical margins (13px).
Keep the minimum row height at 34px, including label-only context menus, so a content-sized popup never clips its final action or gains a blank scroll range.
*/
pub(crate) const TITLEBAR_POPUP_MENU_VERTICAL_CHROME: f32 = 14.0;

pub(crate) const TITLEBAR_POPUP_MENU_ITEM_GAP: f32 = 2.0;

pub(crate) const TITLEBAR_POPUP_MENU_SEPARATOR_HEIGHT: f32 = 13.0;

pub(crate) const TITLEBAR_POPUP_MENU_MIN_ITEM_HEIGHT: f32 = 34.0;

pub(crate) const TITLEBAR_POPUP_MENU_BORDER_CHROME: f32 = 2.0;

pub(crate) const TITLEBAR_POPUP_ACTION_PREVIEW_TEXT_SIZE: f32 = 11.0;

pub(crate) const TITLEBAR_ACTION_UNCONFIGURED_PREVIEW: &str = "Set the command";

pub(crate) const TITLEBAR_UPDATE_AVAILABLE_TOOLTIP: &str =
    "Update Ghostex! All your sessions will continue running.";

pub(crate) const BROWSER_ICON_RELOAD: &str = "titlebar/reload.svg";

pub(crate) const BROWSER_ICON_HOME: &str = "titlebar/home.svg";

pub(crate) const BROWSER_ICON_SEARCH: &str = "titlebar/search.svg";

pub(crate) const BROWSER_ICON_HISTORY: &str = "titlebar/history.svg";

pub(crate) const COMMAND_ICON_PLUS: &str = "titlebar/plus.svg";

pub(crate) const COMMAND_ICON_CLOCK: &str = "titlebar/clock.svg";

pub(crate) const COMMAND_ICON_CHEVRON_UP: &str = "titlebar/chevron-up.svg";

pub(crate) const COMMAND_ICON_CHEVRON_DOWN: &str = "titlebar/chevron-down.svg";

pub(crate) const COMMAND_ICON_CHEVRON_LEFT: &str = "titlebar/chevron-left.svg";

pub(crate) const COMMAND_ICON_CHEVRON_RIGHT: &str = "titlebar/chevron-right.svg";

pub(crate) const COMMAND_ICON_MOON: &str = "titlebar/moon.svg";

pub(crate) const COMMAND_ICON_XMARK: &str = "titlebar/xmark.svg";

pub(crate) const BROWSER_ICON_LOCK_FILLED: &str = "titlebar/lock-filled.svg";

pub(crate) const BROWSER_ICON_WORLD: &str = "titlebar/world.svg";

pub(crate) const BROWSER_ICON_TOOLS: &str = "titlebar/tools.svg";

/// Annotate (Agentation): a pen (CDXC:Browser 2026-11-27, titlebar/icon_button_and_browser_toolbar.rs).
pub(crate) const BROWSER_ICON_ANNOTATE: &str = "titlebar/pencil.svg";

pub(crate) const BROWSER_ICON_USER_CIRCLE: &str = "titlebar/user-circle.svg";

/// Lend to Agent (app/browser_tab_lend.rs).
pub(crate) const BROWSER_ICON_LEND: &str = "titlebar/robot.svg";

pub(crate) const BROWSER_ICON_MICROPHONE: &str = "titlebar/microphone.svg";

pub(crate) const BROWSER_ICON_CAMERA: &str = "titlebar/camera.svg";

/// Microphone/camera prompt row, sized like the toolbar it sits under.
pub(crate) const BROWSER_MEDIA_PERMISSION_BAR_HEIGHT: f32 = 36.0;

pub(crate) const BROWSER_FEEDBACK_TOOL_AGENTATION_LABEL: &str = "Agentation";

pub(crate) const BROWSER_FEEDBACK_TOOL_UNAVAILABLE_TOOLTIP: &str =
    "This site disallows using this tool";

/*
CDXC:Workarea 2026-06-22-06:24:
GPUI workspace chrome should match the macOS workspace shell constants: terminal tab bars are 36px high, workspace tabs stay in the 170-175px macOS width band, command titlebars and collapsed strips are 26px high, and divider/resize rails remain real layout siblings around 5px with 1px visual separators.

CDXC:Workarea 2026-06-22-06:24:
The command panel stores an in-memory height ratio, but its default and double-click reset derive from the shared command-pane default-height setting when that fits within the 5%-90% available-content clamp. The workarea split stores its own ratio the same way, per project, with a practical minimum on each side.

CDXC:CommandPane 2026-06-25-11:29:
GPUI command-pane initial height, missing persisted height, and double-click reset must honor the same Settings.commandsPanelDefaultHeightPx value as the macOS app. Keep the Rust side on the shared 125px default and 40px-600px setting clamp so changing the Workspace setting affects future opens/resets without rewriting explicit persisted ratios.

CDXC:Terminal 2026-06-22-23:33:
Full-width secondary terminal creation is a distinct Agents shell action from pane-local Split Below. It wraps the entire existing Agents workspace tree as the top branch, appends a selected Mounting terminal in a bottom row, and keeps startup honest without fake Running state, libghostty mount, process launch, command text, stdout/stderr, or terminal content.

CDXC:CommandPane 2026-06-22-11:15:
The far-right Agents pane overflow is a GPUI popup menu scoped to the clicked pane id. It exposes pane/layout actions only, omits per-tab close commands, dispatches GPUI actions through the root render tree, and reuses the existing placeholder-only shell mutations without overlapping GPUI panels, hidden hit regions, libghostty mounts, terminal processes, command text, or terminal content.

CDXC:CommandPane 2026-06-22-13:17:
Merge All Tabs is Agents-workspace-only parity. The pane menu and Ctrl+Shift+M flatten only the Agents split tree into one clicked or focused tab group, preserve terminal placeholder ids and presentation states, select the target pane's active session when possible, clear Focus mode because split geometry is removed, and never merge command-pane, Browser, Source, Kanban, Manage, project-editor, libghostty, process, command text, or terminal content state.

CDXC:ContextMenus 2026-06-22-11:19:
Agents tab right-click context menus are separate from the far-right pane overflow: they are GPUI popup menus scoped to the clicked pane/session ids, expose only Select Tab and Close Tab, and keep pane/layout actions out of per-tab menus.

CDXC:ContextMenus 2026-06-22-11:27:
Browser tab right-click context menus are GPUI popup menus scoped to the clicked Browser pane id and Browser tab id. They expose only Select Tab and Close Tab, reuse the existing Browser selection and close semantics, and must not include pane split/layout, toolbar, history, project-editor, overlay, hidden hit-region, or hit-test-routing behavior.

    CDXC:ContextMenus 2026-06-22-11:31:
    Command-pane tab right-click context menus are GPUI popup menus scoped to the clicked command group and command session. They expose scoped close rows while tab selection and collapsed-strip expansion stay on left-click tab activation.

    CDXC:ContextMenus 2026-06-27-05:07:
    Command-tab context menus must stay outside Action process ownership: run-start metadata, status-file polling, completion feedback, and exit cleanup own live Action status, while menu actions may only select/sleep/close the scoped tab without inspecting command text, output, paths, env, logs, status-file contents, Browser/CEF state, overlays, hidden hit regions, or hit-test routing.

    CDXC:ContextMenus 2026-06-25-14:13:
    AppKit command tabs receive panel actions in their titlebar action model, and `primaryTabContextMenuActions` keeps only per-session actions that are present in that model before Sleep/Close scopes. Keep GPUI command-tab context menus tab-scoped and leave Pin/Unpin plus Minimize on the fixed command-panel action buttons.

    CDXC:ContextMenus 2026-06-27-01:49:
    Native command-panel sessions expose only fixed panel action payloads, so Swift `primaryTabContextMenuActions` produces no Rename Session, Delayed Send, or Close After Done block for command-tab right-click. GPUI command-tab menus must start with eligible Focus only, then scoped Sleep/Close rows, while focused command-palette and modal actions keep their separate routes.

        CDXC:Browser 2026-06-22-11:38:
        Browser History uses the shared borderless app-modal child window and an independent persistent visit store. The toolbar and Browser-only keyboard shortcut open the same popup.

        CDXC:CommandPane 2026-06-22-12:09:
        Browser and command tab bars need the same sticky edge affordance as Agents when the active tab is clipped by horizontal overflow. Render the affordance as fixed-width, visible, non-interactive sibling chrome between the scrollable tab strip and the fixed control cluster; do not use overlays, hidden hit regions, hit-test routing, or synthetic coordinate routing.

        CDXC:CommandPane 2026-06-25-13:30:
        Command tabs no longer use the permanent workspace-style edge reveal. Native command chrome only shows a conditional active-tab proxy when horizontal overflow clips the active command tab.

        CDXC:FocusMode 2026-06-22-23:33:
        Cmd+T and Cmd+N parity places keyboard-created and clicked-pane new terminal/browser tabs immediately after the active tab in the target split pane. Cmd+T is shell-focus scoped: focused Agents panes in Agents mode add Mounting startup placeholders, while focused command panes add command placeholders to the focused command group. Cmd+N switches and wakes Browser because existing Browser popup and toolbar commands already select Browser through the Browser sync path.

        CDXC:FocusMode 2026-06-25-16:05:
        Cmd+D and Cmd+Shift+D are focused terminal split hotkeys in the placeholder shell. Agents focus in Agents mode creates Mounting startup placeholders to the right or below the focused Agents pane; command-pane focus must match native by treating both hotkeys as horizontal command splits beside the focused command group.

        CDXC:CommandPane 2026-06-22-13:05:
        Agents workspace tabs can be dragged into an expanded command-pane group body as a placeholder transfer. The command pane gets a command-only placeholder session with the same visible title, the Agents tab is removed only when that move would not empty the final root Agents leaf, command drops keep center grouping plus left/right horizontal splits, and no libghostty mount, real process, command text, stdout/stderr, overlay, hidden hit region, or hit-test routing is introduced.

        CDXC:CommandPane 2026-06-22-16:18:
        Agents workspace tabs can also be dragged to an expanded command-pane tab-strip boundary or end target. This creates a command-only placeholder tab with the visible Agents title at the exact requested command tab index, focuses/expands that command group, then removes the Agents source only after insertion succeeds; it never transfers libghostty state, terminal content, command text, process state, Source/Kanban/Automate/Manage surfaces, CEF state, overlays, hidden hit regions, or native/root hit-test routing.
        */
pub(crate) const WORKSPACE_SPLIT_HANDLE_THICKNESS: f32 = 1.0;

pub(crate) const WORKSPACE_BOTTOM_ROW_TOP_RATIO: f32 = 0.72;

/// CDXC:CommandPane 2026-09-14 DECISION:
/// User: chat view sidepanes and agent panes in general have a minimum width of 388px.
pub(crate) const PANE_RESIZE_MINIMUM_WIDTH: f32 = 388.0;

pub(crate) const PANE_RESIZE_MINIMUM_HEIGHT: f32 = 160.0;

pub(crate) const WORKSPACE_STATE_PLACEHOLDER_MAX_WIDTH: f32 = 460.0;

pub(crate) const SPATIAL_FOCUS_HALF_PLANE_TOLERANCE: f32 = 2.0;

pub(crate) const WORKSPACE_DROP_EDGE_BAND_FRACTION: f32 = 0.24;

pub(crate) const AGENTS_SPLIT_DROP_PREVIEW_FRACTION: f32 = 0.5;

pub(crate) const COMMAND_PANE_BODY_DROP_EDGE_BAND_FRACTION: f32 = 0.24;

pub(crate) const COMMAND_PANE_TAB_BAR_HEIGHT: f32 = 26.0;

pub(crate) const COMMAND_PANE_STRIP_HEIGHT: f32 = 26.0;

/*
CDXC:CommandPane 2026-09-14 WHY:
The collapsed strip matches the expanded leaf's 1px side edge without the former 2px group inset, so minimizing does not shift the tabs.
*/
pub(crate) const COMMAND_PANE_COLLAPSED_STRIP_LEFT_MARGIN: f32 = 1.0;

pub(crate) const COMMAND_PANE_COLLAPSED_STRIP_LEFT_EDGE_WIDTH: f32 = 1.0;

/// CDXC:CommandPane 2026-09-14 DECISION:
/// User: collapsed Expand and expanded Minimize must have the same horizontal position.
/// Match the expanded panel's outer right inset plus its stable group border inset.
pub(crate) const COMMAND_PANE_COLLAPSED_STRIP_RIGHT_MARGIN: f32 =
    COMMAND_PANE_OUTER_CONTENT_RIGHT_INSET + COMMAND_PANE_GROUP_INACTIVE_BORDER_WIDTH as f32;

/*
CDXC:CommandPane 2026-06-25-18:07:
Native floating command panels reserve the collapsed-strip footprint, then inset the expanded floating panel by 25px from the workspace edges above that footprint. Keep the inset in normal absolute layout so the floating panel does not become a full-width pinned panel clone.

CDXC:CommandPane 2026-06-25-18:19:
The reserved floating bottom footprint is plain command-panel chrome, not the interactive collapsed tab strip.
*/
pub(crate) const COMMAND_PANE_FLOATING_MARGIN: f32 = 25.0;

/*
CDXC:CommandPane 2026-06-25-18:14:
Native command-panel chrome owns the full panel frame. Keep the trailing command content inset by one logical pixel while the leading pane edge stays flush with the workspace pane boundary.
*/
pub(crate) const COMMAND_PANE_OUTER_CONTENT_RIGHT_INSET: f32 = 1.0;

/*
CDXC:CommandPane 2026-06-25-13:30:
Native command tab strips do not render a permanent decorative edge reveal. Their overflow affordance is the conditional 30px Show Active Tab proxy when the active tab is clipped below 60px visible, using a 12px reveal scroll margin.
*/
pub(crate) const COMMAND_PANE_STICKY_ACTIVE_TAB_BUTTON_SIZE: f32 = 30.0;

pub(crate) const COMMAND_PANE_STICKY_ACTIVE_TAB_ICON_SIZE: f32 = 11.0;

pub(crate) const COMMAND_PANE_ACTIVE_TAB_REVEAL_SCROLL_MARGIN: f32 = 12.0;

pub(crate) const COMMAND_PANE_ACTIVE_TAB_REVEAL_MINIMUM_VISIBLE_WIDTH: f32 = 60.0;

/*
CDXC:CommandPane 2026-06-25-13:45:
Native command tab strips keep direct horizontal scrolling native, ignore precise vertical trackpad gestures, and amplify non-precision vertical wheel ticks by 18x with a 96px minimum so mouse wheels traverse overflowing command tabs quickly.
*/
pub(crate) const COMMAND_PANE_VERTICAL_WHEEL_TAB_SCROLL_MULTIPLIER: f32 = 18.0;

pub(crate) const COMMAND_PANE_MINIMUM_DISCRETE_VERTICAL_WHEEL_TAB_SCROLL_DELTA: f32 = 96.0;

/*
CDXC:CommandPane 2026-06-25-13:50:
Native pane titlebars reserve empty command tab chrome for double-click New Terminal when a real tab/add/control was not hit. Use the native 34px preferred target width, keep the 24px minimum as an asserted contract, and route only double-clicks through terminal creation.
*/
pub(crate) const COMMAND_PANE_EMPTY_TITLEBAR_DOUBLE_CLICK_TARGET_WIDTH: f32 = 34.0;

/*
CDXC:CommandPane 2026-06-25-18:46:
Native command titlebars hide the inline New Terminal button when it would squeeze the tab viewport below the compact double-click target. Preserve at least the 56px native empty-titlebar viewport before spending 26px on the command add button.
*/
pub(crate) const COMMAND_PANE_MINIMUM_VISIBLE_TAB_VIEWPORT_WIDTH_WITH_DOUBLE_CLICK_TARGET: f32 =
    56.0;

pub(crate) const COMMAND_PANE_TAB_ADD_BUTTON_GAP: f32 = 0.0;

/*
CDXC:CommandPane 2026-06-25-13:32:
Native command tabs fit equally inside the available command tab viewport, clamped from 72px to 160px, and the collapsed command-panel bar uses the same command-role tab sizing as expanded command titlebars. Do not keep separate fixed expanded/collapsed tab widths.
*/
pub(crate) const COMMAND_PANE_TAB_MIN_WIDTH: f32 = 72.0;

pub(crate) const COMMAND_PANE_TAB_MAX_WIDTH: f32 = 160.0;

pub(crate) const COMMAND_PANE_TAB_END_DROP_TARGET_WIDTH: f32 =
    COMMAND_PANE_EMPTY_TITLEBAR_DOUBLE_CLICK_TARGET_WIDTH;

/*
CDXC:CommandPane 2026-06-25-13:25:
Native command tabs keep the compact old command typography for both active and inactive tabs: 11pt semibold text with stable light color. Do not reuse workspace-style inactive dimming or active-state font-weight changes for command chrome.
*/
pub(crate) const COMMAND_PANE_TAB_TITLE_FONT_SIZE: f32 = 11.0;

/*
CDXC:CommandPane 2026-06-25-13:11:
Native command tabs reveal the inline close affordance only while the owning tab is hovered. Keep the close frame at the native 20px size, 4px from the trailing edge, with the UI scale's small corner (it was flat until the tabs themselves were rounded, CDXC:DesignSystem 2026-12-08), and out of tab flex layout so hover does not remeasure the title.
*/
pub(crate) const COMMAND_PANE_TAB_CLOSE_SIZE: f32 = 20.0;

pub(crate) const COMMAND_PANE_TAB_CLOSE_TRAILING_PADDING: f32 = 4.0;

pub(crate) const COMMAND_PANE_TAB_CLOSE_TOP_OFFSET: f32 =
    (COMMAND_PANE_TAB_BAR_HEIGHT - COMMAND_PANE_TAB_CLOSE_SIZE) / 2.0;

pub(crate) const COMMAND_PANE_TAB_CLOSE_CORNER_RADIUS: f32 =
    crate::app::window::native_modal_kit::UI_RADIUS_SMALL;

/*
CDXC:CommandPane 2026-06-25-14:01:
Native command-tab close chrome uses the same stable #0e0e0e icon-button background and #cfcfcf stroked X as command tab-bar buttons. Render an icon inside the hover-only 20px frame instead of a lowercase text x with hover-only background.
*/
pub(crate) const COMMAND_PANE_TAB_CLOSE_ICON_SIZE: f32 = 10.0;

/*
CDXC:CommandPane 2026-06-25-14:17:
Native command tab separators are explicit 1px white/10% trailing fills on command tabs that have a following command tab. Do not rely on a right border because the last tab must not draw separator chrome.
*/
pub(crate) const COMMAND_PANE_TAB_SEPARATOR_WIDTH: f32 = 1.0;

/*
CDXC:CommandPane 2026-06-25-14:36:
Native command tabs use the AppKit pane-tab compositing base with white overlays: 13% for active command tabs and 6% for inactive command tabs. Hover reveals close chrome only; it does not brighten the tab fill. Since 2026-09-22 the base is the themed command chrome (command_pane_chrome_color) rather than the fixed #050608.

CDXC:SessionSleep 2026-06-25-14:39:
Inactive sleeping command tabs use the native parked-tab visual treatment: keep selected sleeping tabs visually selected, but reduce inactive sleeping tab fill to a 3.2% white overlay and dim its title by 48%.
*/
pub(crate) const COMMAND_PANE_TAB_ACTIVE_OVERLAY_ALPHA: f32 = 0.13;

pub(crate) const COMMAND_PANE_TAB_INACTIVE_OVERLAY_ALPHA: f32 = 0.06;

pub(crate) const COMMAND_PANE_TAB_SLEEPING_INACTIVE_OVERLAY_ALPHA: f32 = 0.032;

pub(crate) const COMMAND_PANE_TAB_TITLE_SLEEPING_INACTIVE_ALPHA_MULTIPLIER: f32 = 0.48;

/*
CDXC:SessionStatus 2026-06-25-13:18:
Native command tabs reserve a trailing status slot for working, attention, and Delayed Send. Working/attention render as 8px circular fills 9px from the trailing edge; Delayed Send renders a 14px clock centered on that slot; all status chrome is hidden while hover close chrome is visible, but title reservation stays stable.
*/
pub(crate) const COMMAND_PANE_TAB_STATUS_INDICATOR_SIZE: f32 = 8.0;

pub(crate) const COMMAND_PANE_TAB_STATUS_INDICATOR_TRAILING_PADDING: f32 = 9.0;

pub(crate) const COMMAND_PANE_TAB_STATUS_TITLE_GAP: f32 = 4.0;

pub(crate) const COMMAND_PANE_TAB_STATUS_TITLE_RESERVED_WIDTH: f32 =
    COMMAND_PANE_TAB_STATUS_INDICATOR_SIZE
        + COMMAND_PANE_TAB_STATUS_INDICATOR_TRAILING_PADDING
        + COMMAND_PANE_TAB_STATUS_TITLE_GAP;

pub(crate) const COMMAND_PANE_TAB_STATUS_INDICATOR_TOP_OFFSET: f32 =
    (COMMAND_PANE_TAB_BAR_HEIGHT - COMMAND_PANE_TAB_STATUS_INDICATOR_SIZE) / 2.0;

pub(crate) const COMMAND_PANE_TAB_DELAYED_SEND_ICON_SIZE: f32 = 14.0;

pub(crate) const COMMAND_PANE_TAB_DELAYED_SEND_ICON_TRAILING_PADDING: f32 =
    COMMAND_PANE_TAB_STATUS_INDICATOR_TRAILING_PADDING
        - ((COMMAND_PANE_TAB_DELAYED_SEND_ICON_SIZE - COMMAND_PANE_TAB_STATUS_INDICATOR_SIZE)
            / 2.0);

pub(crate) const COMMAND_PANE_TAB_DELAYED_SEND_ICON_TOP_OFFSET: f32 =
    ((COMMAND_PANE_TAB_BAR_HEIGHT - COMMAND_PANE_TAB_DELAYED_SEND_ICON_SIZE) / 2.0) - 1.0;

pub(crate) const COMMAND_PANE_TAB_TITLE_TRAILING_PADDING: f32 = 8.0;

/*
CDXC:CommandPane 2026-06-25-12:29:
Native command-panel action buttons use the full 26px command titlebar height as their button frame. Keep GPUI fixed command-panel controls square to the tab-bar height so Pin/Unpin and Minimize/Expand occupy the same normal-layout region as macOS.
*/
pub(crate) const COMMAND_PANE_CONTROL_BUTTON_SIZE: f32 = COMMAND_PANE_TAB_BAR_HEIGHT;

pub(crate) const COMMAND_PANE_CONTROL_ICON_SIZE: f32 = 14.0;

/*
CDXC:CommandPane 2026-06-25-13:47:
Command-panel action buttons are contiguous full-height 26px frames with no inter-button gap, no wrapper left border, and flat corners. Expanded and collapsed titlebars keep the visibility frame flush trailing, and both chevrons use the same asymmetric icon padding so their horizontal placement matches.
*/
pub(crate) const COMMAND_PANE_CONTROL_BUTTON_GAP: f32 = 0.0;

pub(crate) const COMMAND_PANE_CONTROL_CORNER_RADIUS: f32 = 0.0;

pub(crate) const COMMAND_PANE_CONTROL_EXPANDED_TRAILING_PADDING: f32 = 0.0;

pub(crate) const COMMAND_PANE_CONTROL_COLLAPSED_TRAILING_PADDING: f32 = 0.0;

pub(crate) const COMMAND_PANE_VISIBILITY_ICON_LEADING_PADDING: f32 = 4.0;

pub(crate) const COMMAND_PANE_SPLIT_HANDLE_THICKNESS: f32 = 1.0;

pub(crate) const COMMAND_PANE_DEFAULT_SESSION_TITLE: &str = "Command Terminal";

pub(crate) const COMMAND_PANE_DEFAULT_HEIGHT_PX: f32 = 200.0;

pub(crate) const COMMAND_PANE_MIN_DEFAULT_HEIGHT_PX: f32 = 40.0;

pub(crate) const COMMAND_PANE_MAX_DEFAULT_HEIGHT_PX: f32 = 600.0;

pub(crate) const COMMAND_PANE_MIN_HEIGHT_RATIO: f32 = 0.05;

pub(crate) const COMMAND_PANE_MAX_HEIGHT_RATIO: f32 = 0.90;

/*
CDXC:CommandPane 2026-08-16:
A right-docked command pane sizes by a workspace-width ratio instead of the
bottom pane's height ratio. The default is a constant fraction rather than a
second Settings value; the vertical resize rail and its double-click reset are
the only ways to change it, and the ratio persists per project next to
`heightRatio` so switching sides keeps both remembered sizes.
*/
pub(crate) const COMMAND_PANE_DEFAULT_WIDTH_RATIO: f32 = 0.38;

pub(crate) const COMMAND_PANE_MIN_WIDTH_RATIO: f32 = 0.10;

pub(crate) const COMMAND_PANE_MAX_WIDTH_RATIO: f32 = 0.90;

pub(crate) const GPUI_KEEP_AWAKE_POWER_CHECK_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) const GPUI_KEEP_AWAKE_LID_SLEEP_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);

pub(crate) const GPUI_KEEP_AWAKE_WORKING_SESSION_GRACE: Duration = Duration::from_secs(20 * 60);

/*
CDXC:DelayedSend 2026-06-25-15:42:
Native command terminals show an active Delayed Send countdown as a centered terminal-body badge, not only as tab chrome. Match the AppKit badge typography, color, padding, and minimum size inside the existing command body element without adding an interactive overlay.

CDXC:DelayedSend 2026-06-25-19:13:
Native `delayedSendLabelFrame` hides the terminal-body badge when the exact body is 48px wide or smaller, or 32px tall or smaller, then centers the fitted badge while clamping it to body width minus 32px and body height minus 24px. GPUI must keep that rule as exact-body geometry evidence and must not infer visibility from cached command-group bounds.

CDXC:DelayedSend 2026-06-27-00:07:
The rendered GPUI body badge must use the same exact body bounds as native during paint, not a flex overlay with minimum body dimensions. Keep the badge as private-data-safe canvas chrome inside the command body so it cannot own input or route hit testing.
*/
pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_FONT_SIZE: f32 = 23.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_LINE_HEIGHT: f32 = 30.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_FONT_FAMILY: &str = "SF Mono";

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_HORIZONTAL_PADDING: f32 = 30.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_TOTAL_HORIZONTAL_PADDING: f32 =
    COMMAND_PANE_DELAYED_SEND_BADGE_HORIZONTAL_PADDING * 2.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_MIN_HEIGHT: f32 = 58.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_CORNER_RADIUS: f32 = 12.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_MIN_BODY_WIDTH: f32 = 48.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_MIN_BODY_HEIGHT: f32 = 32.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_BODY_WIDTH_CLAMP_INSET: f32 = 32.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_BADGE_BODY_HEIGHT_CLAMP_INSET: f32 = 24.0;

pub(crate) const COMMAND_PANE_DELAYED_SEND_MIN_DELAY_MS: u64 = 1;

pub(crate) const COMMAND_PANE_DELAYED_SEND_MAX_DELAY_MS: u64 = 2_147_483_647;

pub(crate) const COMMAND_PANE_DELAYED_SEND_RESTORE_FIRE_GRACE_MS: u64 = 2_000;

pub(crate) const COMMAND_PANE_DELAYED_SEND_PERSIST_INTERVAL: Duration = Duration::from_secs(60);

pub(crate) const GPUI_AGENTS_SEND_WHEN_STOPPED_STABILITY_DURATION: Duration =
    Duration::from_secs(10);

pub(crate) const GPUI_AGENTS_SEND_WHEN_STOPPED_POLL_INTERVAL: Duration = Duration::from_millis(250);
